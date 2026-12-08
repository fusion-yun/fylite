#!/usr/bin/env node
/**
 * Verify built-in SpO `ScientificView` presets (`fy/src/cli/workflow/mod.rs`),
 * native `fy serve` backend sources (`fy/src/serve/`), canonical brand assets
 * under `docs/assets/brand/`, and full retirement of the legacy `delivery/` directory.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const TOOLS_DIR = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(TOOLS_DIR, "..");

const EXPECTED_PLOT_KINDS = new Set(["eq2d", "profile", "summary", "dida_uq", "sweep"]);

function checkAll(errors) {
  // 1. Legacy Python tools and retired delivery/ directory must not exist
  const retiredPaths = [
    "tools/eq_delivery.py",
    "tools/prepare_94048_dataset.py",
    "tools/check_frontend.py",
    "tools/check_three_repo_locks.py",
    "tools/validate_calibration_cert.py",
    "delivery",
    "fy/src/workbench",
    "tests/test_playwright_workbench.py",
    "tests/test_workbench_browser.py",
  ];
  for (const rel of retiredPaths) {
    if (fs.existsSync(path.join(ROOT, rel))) {
      errors.push(`retired legacy path must not exist: ${rel}`);
    }
  }

  // 2. Built-in SpO view catalog converged with fy/src/cli/workflow/mod.rs
  const workflowRsPath = path.join(ROOT, "fy/src/cli/workflow/mod.rs");
  let viewCount = 0;
  if (!fs.existsSync(workflowRsPath)) {
    errors.push("missing fy/src/cli/workflow/mod.rs");
  } else {
    const src = fs.readFileSync(workflowRsPath, "utf8");
    const blockMatch = src.match(/const BUILTIN_VIEWS:\s*&\[BuiltinViewSpec\]\s*=\s*&\[([\s\S]*?)\n\];/);
    if (!blockMatch) {
      errors.push("fy/src/cli/workflow/mod.rs must declare BUILTIN_VIEWS catalog");
    } else {
      const kinds = [...blockMatch[1].matchAll(/view_kind:\s*"([^"]+)"/g)].map(m => m[1]);
      const seenKinds = new Set(kinds);
      for (const kind of EXPECTED_PLOT_KINDS) {
        if (!seenKinds.has(kind)) {
          errors.push(`BUILTIN_VIEWS missing scenario view_kind '${kind}'`);
        }
      }
      viewCount = kinds.length;
    }
  }

  // 3. Native Rust fy serve backend modules
  for (const rel of [
    "fy/src/serve/mod.rs",
    "fy/src/serve/http.rs",
    "fy/src/serve/jobs.rs",
    "fy/src/serve/views.rs",
    "fy/src/serve/workspace.rs",
  ]) {
    if (!fs.existsSync(path.join(ROOT, rel))) {
      errors.push(`missing native SpWorkbench host module: ${rel}`);
    }
  }

  // 4. Canonical brand assets under docs/assets/brand/
  for (const rel of ["docs/assets/brand/favicon.png", "docs/assets/brand/icon.svg"]) {
    const p = path.join(ROOT, rel);
    if (!fs.existsSync(p) || fs.statSync(p).size === 0) {
      errors.push(`missing/empty canonical brand asset: ${rel}`);
    }
  }

  return { viewCount };
}

function main() {
  const errors = [];
  const summary = checkAll(errors);
  if (errors.length > 0) {
    for (const err of errors) {
      console.error(`FAIL: ${err}`);
    }
    process.exit(1);
  }
  console.log(
    `PASS: SpWorkbench viewer plugin & fy serve checks ok (${summary.viewCount} scenario views registered; legacy delivery/ directory retired)`,
  );
}

main();
