#!/usr/bin/env node
/**
 * Check three-repo Cargo lockfile consistency, dependency rev alignment,
 * delivery artifact lockfile integrity, and documentation single-source links.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const TOOLS_DIR = path.dirname(fileURLToPath(import.meta.url));
const FYLITE_ROOT = path.resolve(TOOLS_DIR, "..");

function resolveSibling(envName, defaultName) {
  const override = (process.env[envName] ?? "").trim();
  const cand = override ? path.resolve(override) : path.resolve(FYLITE_ROOT, "..", defaultName);
  return fs.existsSync(cand) && fs.statSync(cand).isDirectory() ? cand : null;
}

function parseCargoLockPackages(lockPath) {
  const packages = new Map();
  let current = null;
  const text = fs.readFileSync(lockPath, "utf8");
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (line === "[[package]]") {
      if (current && current.name) {
        const list = packages.get(current.name) ?? [];
        list.push(current);
        packages.set(current.name, list);
      }
      current = {};
      continue;
    }
    if (current && line.includes(" = ")) {
      const idx = line.indexOf(" = ");
      const key = line.slice(0, idx).trim();
      const val = line.slice(idx + 3).trim().replace(/^"|"$/g, "");
      if (key === "name" || key === "version" || key === "source") {
        current[key] = val;
      }
    }
  }
  if (current && current.name) {
    const list = packages.get(current.name) ?? [];
    list.push(current);
    packages.set(current.name, list);
  }
  return packages;
}

function extractGitRev(cargoTomlPath, depName) {
  const text = fs.readFileSync(cargoTomlPath, "utf8");
  const escaped = depName.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const re = new RegExp(`^\\s*${escaped}\\s*=\\s*\\{[^}]*\\brev\\s*=\\s*"([0-9a-f]{40})"`, "m");
  const m = text.match(re);
  return m ? m[1] : null;
}

function hasForbiddenRelativePath(cargoTomlPath) {
  const text = fs.readFileSync(cargoTomlPath, "utf8");
  return /^\s*[a-zA-Z0-9_-]+\s*=\s*\{[^}]*path\s*=\s*"\.\.\//m.test(text);
}

function checkCargoLocksAndManifests(errors) {
  const lockPath = path.join(FYLITE_ROOT, "Cargo.lock");
  if (!fs.existsSync(lockPath)) {
    errors.push(`missing ${lockPath}`);
    return;
  }
  const packages = parseCargoLockPackages(lockPath);
  for (const [name, expected] of [
    ["fy-kernel", 1],
    ["sp-data", 1],
    ["sp-doc", 1],
  ]) {
    const found = packages.get(name) ?? [];
    if (found.length !== expected) {
      errors.push(`Cargo.lock must contain exactly ${expected} \`${name}\` entry, found ${found.length}`);
    }
  }
  const didaEntries = packages.get("fy-dida") ?? [];
  if (didaEntries.length > 1) {
    errors.push(`Cargo.lock must contain at most 1 \`fy-dida\` entry, found ${didaEntries.length}`);
  }

  const kernelRoot = process.env.FYKERNEL_DIR || resolveSibling("FYLITE_KERNEL_DIR", "fyKernel");
  const didaRoot = resolveSibling("FYDIDA_DIR", "fyDIDA");
  const fyCargo = path.join(FYLITE_ROOT, "fy/Cargo.toml");
  const didaCargo = didaRoot ? path.join(didaRoot, "Cargo.toml") : null;
  const kernelCargo = kernelRoot ? path.join(kernelRoot, "Cargo.toml") : null;

  for (const [label, p] of [
    ["fy/Cargo.toml", fyCargo],
    ["fyDIDA/Cargo.toml", didaCargo],
    ["fyKernel/Cargo.toml", kernelCargo],
  ]) {
    if (!p) continue;
    if (!fs.existsSync(p)) {
      errors.push(`missing manifest ${label}: ${p}`);
      continue;
    }
    if (hasForbiddenRelativePath(p)) {
      errors.push(`${label} contains forbidden relative \`path = "../"\` dependency`);
    }
  }

  if (didaCargo && fs.existsSync(didaCargo) && fs.existsSync(fyCargo)) {
    for (const dep of ["fy-kernel", "sp-data"]) {
      const revFy = extractGitRev(fyCargo, dep);
      const revDida = extractGitRev(didaCargo, dep);
      if (!revFy || !revDida) {
        errors.push(`missing git rev for \`${dep}\` in fy/Cargo.toml or fyDIDA/Cargo.toml`);
      } else if (revFy !== revDida) {
        errors.push(`\`${dep}\` rev mismatch: fy/Cargo.toml=${revFy} vs fyDIDA/Cargo.toml=${revDida}`);
      }
    }
  }

  if (kernelCargo && fs.existsSync(kernelCargo) && fs.existsSync(fyCargo)) {
    const revSpDataFy = extractGitRev(fyCargo, "sp-data");
    const revSpDocKernel = extractGitRev(kernelCargo, "sp-doc");
    if (!revSpDataFy || !revSpDocKernel) {
      errors.push("missing git rev for `sp-data` in fy/Cargo.toml or `sp-doc` in fyKernel/Cargo.toml");
    } else if (revSpDataFy !== revSpDocKernel) {
      errors.push(`sp-data/sp-doc rev mismatch: fy=${revSpDataFy} vs kernel=${revSpDocKernel}`);
    }
  }
}

function checkDeliveryLockfile(errors) {
  const lockPath = path.join(FYLITE_ROOT, "releases/kernel-rc3.lock.json");
  if (!fs.existsSync(lockPath)) {
    errors.push(`missing delivery lockfile: ${lockPath}`);
    return;
  }
  let lock;
  try {
    lock = JSON.parse(fs.readFileSync(lockPath, "utf8"));
  } catch (err) {
    errors.push(`invalid JSON in ${lockPath}: ${err.message}`);
    return;
  }
  if (lock.schema !== "fylite.kernel-artifact-lock/1") {
    errors.push(`unexpected lockfile schema in ${lockPath}: ${JSON.stringify(lock.schema)}`);
  }
  if (typeof lock.tag !== "string" || !lock.tag) {
    errors.push(`lockfile ${lockPath} missing non-empty \`tag\``);
  }
  if (!Number.isInteger(lock.abi)) {
    errors.push(`lockfile ${lockPath} missing integer \`abi\``);
  }
  if (typeof lock.kernel_version !== "string" || !lock.kernel_version) {
    errors.push(`lockfile ${lockPath} missing \`kernel_version\``);
  }
  const archiveSha = lock.archive?.sha256 ?? "";
  if (!/^[0-9a-fA-F]{64}$/.test(archiveSha)) {
    errors.push(`lockfile ${lockPath} archive.sha256 must be 64 hex chars`);
  }
  const assets = new Set(
    Array.isArray(lock.assets)
      ? lock.assets.filter((a) => a && typeof a.name === "string").map((a) => a.name)
      : [],
  );
  const hasKernel = assets.has("libfylite_kernel.so") || assets.has("libfylite.so");
  const hasFy =
    assets.has("fy") ||
    [...assets].some(
      (n) => n.startsWith("fy-") && !n.endsWith(".tar.gz") && !n.endsWith(".zip") && !n.endsWith(".sha256"),
    );
  if (!hasKernel || !hasFy) {
    errors.push(`lockfile ${lockPath} missing required assets (kernel=${hasKernel}, fy=${hasFy})`);
  }
}

function checkDocsSingleSource(errors) {
  const retiredFlatDocs = [
    "index.md", "install.md", "quickstart.md", "cli.md", "python.md", "browser.md",
    "browser-app.md", "reading-results.md", "limits.md", "input-modes.md",
    "constraints.md", "forward-and-evolution.md", "reconstruction.md",
    "stability-and-control.md",
  ];
  for (const name of retiredFlatDocs) {
    const p = path.join(FYLITE_ROOT, "docs", name);
    if (fs.existsSync(p)) {
      errors.push(`retired duplicate doc file must not exist: ${path.relative(FYLITE_ROOT, p)}`);
    }
  }

  const kernelRoot = process.env.FYKERNEL_DIR || resolveSibling("FYLITE_KERNEL_DIR", "fyKernel");
  if (kernelRoot) {
    for (const rel of ["scenario", "docs/user/guide", "docs/user/reference", "docs/user/INDEX.md", "docs/user/myst.yml"]) {
      const p = path.join(kernelRoot, rel);
      if (fs.existsSync(p)) {
        errors.push(`duplicate user doc path must not exist in fyKernel: ${rel}`);
      }
    }
  }

  const guideDir = path.join(FYLITE_ROOT, "docs/guide");
  const guideFiles = fs.existsSync(guideDir)
    ? fs
        .readdirSync(guideDir)
        .filter((f) => f.endsWith(".md"))
        .sort()
        .map((f) => path.join(guideDir, f))
    : [];

  const refDir = path.join(FYLITE_ROOT, "docs/reference");
  const refFiles = fs.existsSync(refDir)
    ? fs
        .readdirSync(refDir)
        .filter((f) => f.endsWith(".md"))
        .sort()
        .map((f) => path.join(refDir, f))
    : [];

  const checkedDocs = [
    path.join(FYLITE_ROOT, "README.md"),
    path.join(FYLITE_ROOT, "CHANGELOG.md"),
    path.join(FYLITE_ROOT, "scenario/README.md"),
    path.join(FYLITE_ROOT, "docs/INDEX.md"),
    ...guideFiles,
    ...refFiles,
  ];
  const linkPat = /\[[^\]]*\]\(([^)]+)\)/g;
  for (const doc of checkedDocs) {
    if (!fs.existsSync(doc) || !fs.statSync(doc).isFile()) {
      errors.push(`expected doc file missing: ${path.relative(FYLITE_ROOT, doc)}`);
      continue;
    }
    const text = fs.readFileSync(doc, "utf8");
    for (const match of text.matchAll(linkPat)) {
      const target = match[1].split("#", 1)[0].trim();
      if (!target || target.startsWith("http://") || target.startsWith("https://") || target.startsWith("mailto:")) {
        continue;
      }
      const resolved = path.resolve(path.dirname(doc), target);
      if (!fs.existsSync(resolved)) {
        errors.push(`broken relative link in ${path.relative(FYLITE_ROOT, doc)}: ${target}`);
      }
    }
  }
}

function checkKernelReceipt(errors) {
  const retiredRevalidationPath = path.join(FYLITE_ROOT, "fy/meta/benchmark/revalidation.json");
  if (fs.existsSync(retiredRevalidationPath)) {
    errors.push(`retired duplicate benchmark snapshot must not exist: ${retiredRevalidationPath}`);
  }
  const receiptPath = path.join(FYLITE_ROOT, "fy/meta/benchmark/kernel-vv-receipt.json");
  if (!fs.existsSync(receiptPath)) {
    errors.push(`missing single-source kernel receipt: ${receiptPath}`);
    return;
  }
  let receipt;
  try {
    receipt = JSON.parse(fs.readFileSync(receiptPath, "utf8"));
  } catch (err) {
    errors.push(`invalid JSON in ${receiptPath}: ${err.message}`);
    return;
  }
  if (receipt.schema !== "fy.vv-receipt/1") {
    errors.push(`unexpected schema in ${receiptPath}: ${JSON.stringify(receipt.schema)}`);
  }
  if (receipt.repo !== "fyKernel") {
    errors.push(`unexpected repo in ${receiptPath}: ${JSON.stringify(receipt.repo)}`);
  }
  if (typeof receipt.commit !== "string" || !receipt.commit) {
    errors.push(`${receiptPath} missing non-empty commit`);
  }
  const counts = receipt.counts ?? {};
  for (const key of ["PASS", "FAIL", "OPEN_DEFECT", "BLOCKED", "STALE"]) {
    if (!Number.isInteger(counts[key]) || counts[key] < 0) {
      errors.push(`${receiptPath} counts.${key} must be a non-negative integer`);
    }
  }
}

function main() {
  const errors = [];
  checkCargoLocksAndManifests(errors);
  checkDeliveryLockfile(errors);
  checkKernelReceipt(errors);
  checkDocsSingleSource(errors);
  if (errors.length > 0) {
    for (const err of errors) {
      console.error(`FAIL: ${err}`);
    }
    process.exit(1);
  }
  console.log("PASS: three-repo lock consistency, delivery lockfile, and docs single-source checks");
}

main();
