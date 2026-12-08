#!/usr/bin/env python3
"""Run the registered FyLite physics cases against one native executable."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
CASE_ROOT = ROOT / "validation" / "cases"
SUITES = ("module", "workflow", "special", "benchmark")
VV_STATES = ("PASS", "FAIL", "OPEN_DEFECT", "BLOCKED", "STALE")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, allow_nan=False) + "\n", encoding="utf-8")


def relative_path(raw):
    path = Path(raw)
    if path.is_absolute() or ".." in path.parts or path == Path("."):
        raise ValueError(f"expected a relative file path, got {raw!r}")
    return path


def resolve_input(raw, fyfacts_root=None, facts_root=None, fyfacts_internal_root=None):
    if raw.startswith("{fyfacts_internal}/"):
        if fyfacts_internal_root is None:
            return None
        rel = relative_path(raw.removeprefix("{fyfacts_internal}/"))
        candidate = fyfacts_internal_root / rel
        return candidate if candidate.is_file() else None
    if raw.startswith("{fyfacts}/"):
        if fyfacts_root is None:
            return None
        rel = relative_path(raw.removeprefix("{fyfacts}/"))
        candidate = fyfacts_root / rel
        return candidate if candidate.is_file() else None
    rel = relative_path(raw)
    for base in (fyfacts_internal_root, fyfacts_root, facts_root, ROOT):
        if base is not None:
            candidate = base / rel
            if candidate.is_file():
                return candidate
    return None


def case_files(cases_dir=None):
    cases = {}
    root_dir = cases_dir.resolve() if cases_dir is not None else CASE_ROOT
    paths = sorted(root_dir.rglob("*.json")) if cases_dir is not None else sorted(root_dir.glob("*/*.json"))
    for path in paths:
        case = read_json(path)
        case_id = case["id"]
        if not re.fullmatch(r"[a-z0-9][a-z0-9._-]*", case_id) or case_id in cases:
            raise ValueError(f"{path}: invalid or duplicate case ID {case_id!r}")
        if case["suite"] not in SUITES or (cases_dir is None and case["suite"] != path.parent.name):
            raise ValueError(f"{path}: incorrect suite")
        if not case["reference"] or not isinstance(case["reference"], str):
            raise ValueError(f"{path}: a reference is required")
        if not 0 < case.get("timeout", 180) <= 14400:
            raise ValueError(f"{path}: timeout must be within (0, 14400] seconds")
        argv = case["argv"]
        if not isinstance(argv, list) or not argv or not all(isinstance(arg, str) for arg in argv):
            raise ValueError(f"{path}: expected a nonempty argv array")
        if any(arg in ("-o", "--record") or arg.startswith("--record=") for arg in argv):
            raise ValueError(f"{path}: the runner controls --record")
        if case["expect_exit"] == 0 and not case.get("checks"):
            raise ValueError(f"{path}: a successful exit requires artifact checks")
        if case["expect_exit"] != 0 and not (case.get("stderr_contains") or case.get("checks")):
            raise ValueError(f"{path}: an expected rejection requires a reason")
        for name in case.get("required_artifacts", []) + case.get("absent_artifacts", []):
            relative_path(name)
        for name, sha256 in case.get("inputs", {}).items():
            relative_path(name)
            if not re.fullmatch(r"[a-f0-9]{64}", sha256):
                raise ValueError(f"{path}: invalid SHA-256 for {name}")
        for check in case.get("checks", []):
            relative_path(check["artifact"])
            if check["op"] not in ("eq", "lt", "le", "ge", "approx", "finite", "length", "same", "contains", "sum_approx", "product_approx"):
                raise ValueError(f"{path}: unknown check operator {check['op']!r}")
            if check["pointer"] and not check["pointer"].startswith("/"):
                raise ValueError(f"{path}: invalid JSON Pointer")
            if check["op"] == "same" or "other_artifact" in check:
                relative_path(check["other_artifact"])
                check["other_pointer"]
            elif check["op"] != "finite":
                check["limit"]
            if check["op"] in ("approx", "sum_approx", "product_approx") and check["atol"] < 0:
                raise ValueError(f"{path}: negative absolute tolerance")
        if "open_defect" in case:
            defect = case["open_defect"]
            if not isinstance(defect, dict) or not all(
                isinstance(defect.get(k), str) and defect.get(k, "").strip()
                for k in ("owner", "date", "reason")
            ):
                raise ValueError(f"{path}: open_defect requires non-empty owner, date, and reason strings")
        cases[case_id] = (path, case)
    return cases


def json_pointer(value, pointer):
    if not pointer:
        return value
    for field in pointer[1:].split("/"):
        field = field.replace("~1", "/").replace("~0", "~")
        if isinstance(value, list):
            if not re.fullmatch(r"0|[1-9][0-9]*", field):
                raise ValueError(f"invalid array index {field!r}")
            value = value[int(field)]
        else:
            value = value[field]
    return value


def is_number(value):
    return type(value) in (int, float) and math.isfinite(value)


def compare(check, actual, expected):
    match check["op"]:
        case "eq":
            return type(actual) is type(expected) and actual == expected
        case "same":
            return actual == expected
        case "finite":
            return is_number(actual)
        case "contains":
            return isinstance(actual, (str, list)) and expected in actual
        case "length":
            return isinstance(actual, (list, dict, str)) and len(actual) == expected
    if not is_number(actual) or not is_number(expected):
        return False
    match check["op"]:
        case "lt":
            return actual < expected
        case "le":
            return actual <= expected
        case "ge":
            return actual >= expected
        case "approx" | "sum_approx" | "product_approx":
            return math.isclose(actual, expected, rel_tol=check.get("rtol", 0), abs_tol=check["atol"])
    raise ValueError(f"unknown check operator {check['op']!r}")


def artifact_checks(directory, checks):
    documents = {}
    results = []

    def lookup(name, pointer):
        if name not in documents:
            documents[name] = read_json(directory / relative_path(name))
        return json_pointer(documents[name], pointer)

    for check in checks:
        result = dict(check)
        try:
            actual = lookup(check["artifact"], check["pointer"])
            expected = check.get("limit")
            if check["op"] in ("sum_approx", "product_approx"):
                terms = [actual, *(lookup(check["artifact"], p) for p in check["terms"])]
                if not all(is_number(value) for value in terms):
                    raise ValueError("calculation contains a non-finite or non-numeric term")
                actual = math.fsum(terms) if check["op"] == "sum_approx" else math.prod(terms)
            if "other_artifact" in check:
                expected = lookup(check["other_artifact"], check["other_pointer"])
                result["expected"] = {"length": len(expected)} if isinstance(expected, (list, dict)) else expected
            result["ok"] = compare(check, actual, expected)
            result["actual"] = (
                repr(actual) if isinstance(actual, float) and not math.isfinite(actual)
                else {"length": len(actual)} if isinstance(actual, (list, dict))
                else actual
            )
        except (TypeError, ValueError, KeyError, IndexError, OSError, OverflowError) as exc:
            result.update(ok=False, error=str(exc))
        results.append(result)
    return results


def invoke(command, directory, phase, timeout):
    started = time.monotonic()
    result = {"argv": command, "exit": None}
    try:
        with (
            (directory / f"{phase}.stdout").open("wb") as stdout,
            (directory / f"{phase}.stderr").open("wb") as stderr,
        ):
            completed = subprocess.run(
                command, cwd=directory, stdin=subprocess.DEVNULL, stdout=stdout,
                stderr=stderr, timeout=timeout, check=False,
                env=os.environ | {"FYLITE_OFFLINE": "1", "FY_NO_BANNER": "1"},
            )
        result["exit"] = completed.returncode
    except (OSError, subprocess.TimeoutExpired) as exc:
        result["blocked"] = str(exc)
    result["seconds"] = round(time.monotonic() - started, 3)
    return result


def coverage(fy, directory, cases):
    expected = {}
    for suite, command, field, identity in (
        ("module", "ops", "modules", "code"),
        ("workflow", "builtins", "builtins", "name"),
    ):
        run = invoke([fy, "list", command, "--json"], directory, command, 30)
        if run["exit"] != 0:
            return {"status": "BLOCKED", "reason": f"cannot read fy list {command}"}
        rows = read_json(directory / f"{command}.stdout")[field]
        if suite == "module":
            rows = [row for row in rows if row["tier"] == "public" and row["domain"] != "data"]
        expected[suite] = {row[identity]: row for row in rows}

    missing = []
    missing_variants = []
    covered = {}
    for suite, entries in expected.items():
        covered[suite] = []
        for target, row in sorted(entries.items()):
            registered = [
                case for case in cases
                if case["suite"] == suite and case.get("target") == target
            ]
            positive = any(
                case["expect_exit"] == 0 and case.get("physics", False)
                for case in registered
            )
            negative = any(case["expect_exit"] != 0 for case in registered)
            if suite == "module" and not (positive and negative):
                missing.append(f"{target}: missing qualified module positive or rejection")
            elif suite == "workflow" and not positive:
                missing.append(f"{target}: missing qualified preset execution")
            elif suite == "workflow" and row["step_count"] > 1 and not any(
                case.get("cross_step") and case.get("physics") and case["expect_exit"] == 0
                for case in registered
            ):
                missing.append(f"{target}: missing cross-step evidence")
            else:
                covered[suite].append(target)
            if suite == "module":
                for param in row.get("params", []):
                    kind = param["kind"]
                    if not kind.startswith("enum(") or not kind.endswith(")"):
                        continue
                    visited = {
                        case.get("variants", {}).get(param["name"])
                        for case in registered
                        if case["expect_exit"] == 0 and case.get("physics", False)
                    }
                    for value in sorted(set(kind[5:-1].split(",")) - visited):
                        missing_variants.append(f"{target}: {param['name']}={value}")
        for case in cases:
            if case["suite"] == suite and case.get("target") and case["target"] not in entries:
                missing.append(f"{case['id']}: unrecognised {suite} target {case['target']}")
    return {
        "status": "FAIL" if missing or missing_variants else "PASS",
        "registered": covered,
        "expected": {suite: len(rows) for suite, rows in expected.items()},
        "missing": missing,
        "missing_variants": missing_variants,
    }


def run_case(
    path, case, fy, root, identity_error,
    fyfacts_root=None, facts_root=None, fyfacts_internal_root=None,
):
    directory = root / case["id"]
    directory.mkdir()
    result = {
        "id": case["id"], "suite": case["suite"], "target": case.get("target"),
        "reference": case["reference"], "case_sha256": digest(path), "status": "BLOCKED",
        "inputs": {}, "executions": [], "checks": [],
    }
    if identity_error:
        return result | {"reason": identity_error}
    for name, expected in case.get("inputs", {}).items():
        source = resolve_input(
            name,
            fyfacts_root=fyfacts_root,
            facts_root=facts_root,
            fyfacts_internal_root=fyfacts_internal_root,
        )
        if source is None:
            if name.startswith("{fyfacts_internal}/") and fyfacts_internal_root is None:
                return result | {"reason": "case requires --fyfacts-internal (or FYFACTS_INTERNAL_ROOT)"}
            if name.startswith("{fyfacts}/") and fyfacts_root is None:
                return result | {"reason": "case requires --fyfacts (or FYFACTS_DIR)"}
            return result | {"reason": f"missing input {name}"}
        actual = digest(source)
        result["inputs"][name] = actual
        if actual != expected:
            return result | {"reason": f"input digest mismatch: {name}"}

    record = directory / "record"
    def expand_argument(arg):
        def expand_json(match):
            name = match[1]
            if name not in case.get("inputs", {}):
                raise ValueError(f"JSON argument input has no pinned digest: {name}")
            source = resolve_input(
                name,
                fyfacts_root=fyfacts_root,
                facts_root=facts_root,
                fyfacts_internal_root=fyfacts_internal_root,
            )
            if source is None:
                raise ValueError(f"missing input {name}")
            return json.dumps(read_json(source), separators=(",", ":"), allow_nan=False)

        expanded = arg.replace("{repo}", str(ROOT))
        if "{fyfacts}" in expanded:
            if fyfacts_root is None:
                raise ValueError("case requires --fyfacts (or FYFACTS_DIR)")
            expanded = expanded.replace("{fyfacts}", str(fyfacts_root))
        if "{fyfacts_internal}" in expanded:
            if fyfacts_internal_root is None:
                raise ValueError("case requires --fyfacts-internal (or FYFACTS_INTERNAL_ROOT)")
            expanded = expanded.replace("{fyfacts_internal}", str(fyfacts_internal_root))
            if arg.startswith("{fyfacts_internal}/") and not Path(expanded).exists():
                raise ValueError(f"missing internal file: {expanded}")
        if "{facts_root}" in expanded:
            if facts_root is None:
                raise ValueError("case requires --facts-root")
            expanded = expanded.replace("{facts_root}", str(facts_root))
        return re.sub(r"\{json:([^{}]+)\}", expand_json, expanded)

    try:
        args = [expand_argument(arg) for arg in case["argv"]]
    except (ValueError, OSError) as exc:
        return result | {"reason": str(exc)}
    if case["suite"] == "workflow" and case["expect_exit"] == 0:
        if args[:2] != ["run", f"builtin:{case.get('target')}"]:
            return result | {"reason": "workflow case must use fy run"}
        for phase, argv in (
            ("validate", [fy, "validate", "workflow", args[1], "--json"]),
            ("plan", [fy, "run", "plan", args[1], "--json"]),
        ):
            preflight = invoke(
                argv,
                directory, phase, case.get("timeout", 180),
            )
            result["executions"].append(preflight)
            if preflight.get("blocked"):
                return result | {"reason": preflight["blocked"]}
            if preflight["exit"] != 0:
                return result | {"status": "FAIL", "reason": f"workflow {phase} failed"}

    offline_option = ["--offline"] if (
        args[:1] == ["run"] and len(args) >= 2 and (args[1].startswith("builtin:") or args[1] == "-c")
    ) else []
    execution = invoke(
        [fy, *args, *offline_option, "--record", str(record)],
        directory, "run", case.get("timeout", 180),
    )
    result["executions"].append(execution)
    if execution.get("blocked"):
        return result | {"reason": execution["blocked"]}

    checks = result["checks"]
    checks.append({
        "check": "exit", "actual": execution["exit"], "expected": case["expect_exit"],
        "ok": execution["exit"] == case["expect_exit"],
    })
    if needle := case.get("stderr_contains"):
        stderr = (directory / "run.stderr").read_text(encoding="utf-8", errors="replace")
        checks.append({"check": "stderr", "expected": needle, "ok": needle in stderr})
    for name in case.get("required_artifacts", []):
        checks.append({"check": "required_artifact", "artifact": name, "ok": (directory / name).is_file()})
    for name in case.get("absent_artifacts", []):
        checks.append({"check": "absent_artifact", "artifact": name, "ok": not (directory / name).exists()})
    checks.extend(artifact_checks(directory, case.get("checks", [])))
    result["artifacts"] = {
        str(file.relative_to(directory)): digest(file)
        for file in sorted(directory.rglob("*")) if file.is_file()
    }
    result["status"] = "PASS" if all(check["ok"] for check in checks) else "FAIL"
    if defect := case.get("open_defect"):
        if result["status"] != "PASS" or not case.get("physics", True):
            result["status"] = "OPEN_DEFECT"
            result["open_defect"] = defect
            result["reason"] = defect.get("reason") or "known open defect"
    return result


def _git_head_and_dirty(repo_root: Path) -> tuple[str, bool]:
    commit = "unknown"
    dirty = False
    try:
        res = subprocess.run(
            ["git", "-C", str(repo_root), "rev-parse", "HEAD"],
            capture_output=True, text=True, check=False,
        )
        if res.returncode == 0 and res.stdout.strip():
            commit = res.stdout.strip()
        st = subprocess.run(
            ["git", "-C", str(repo_root), "status", "--porcelain", "--untracked-files=no"],
            capture_output=True, text=True, check=False,
        )
        if st.returncode == 0 and st.stdout.strip():
            dirty = True
    except OSError:
        pass
    return commit, dirty


def _parse_upstream_pins(cargo_toml: Path) -> dict[str, str]:
    pins: dict[str, str] = {}
    if not cargo_toml.is_file():
        return pins
    text = cargo_toml.read_text(encoding="utf-8")
    for dep in ("fy-kernel", "fy-dida", "sp-data", "sp-doc"):
        m = re.search(rf"^\s*{re.escape(dep)}\s*=\s*\{{[^}}]*\brev\s*=\s*\"([0-9a-f]{{40}})\"", text, re.M)
        if m:
            pins[dep] = m.group(1)
    return pins


def build_vv_receipt(summary: dict, tier: str = "merge", root: Path = ROOT) -> dict:
    commit, dirty = _git_head_and_dirty(root)
    pins = _parse_upstream_pins(root / "fy" / "Cargo.toml")
    items = []
    if cov := summary.get("coverage"):
        cov_status = cov.get("status", "BLOCKED")
        if cov_status not in VV_STATES:
            cov_status = "FAIL"
        items.append({
            "id": "fylite.catalog.coverage",
            "kind": "vv",
            "suite": "coverage",
            "status": cov_status,
            "duration_s": 0.0,
            "metrics": {
                "expected": cov.get("expected", {}),
                "missing": cov.get("missing", []),
                "missing_variants": cov.get("missing_variants", []),
            },
            "reference": "fy list ops/builtins catalog coverage",
            "reason": cov.get("reason") or ("; ".join(cov.get("missing", [])) or None),
        })
    for case in summary.get("cases", []):
        status = case.get("status", "FAIL")
        if status not in VV_STATES:
            status = "FAIL"
        duration = round(sum(float(ex.get("seconds", 0.0)) for ex in case.get("executions", [])), 3)
        items.append({
            "id": case["id"],
            "kind": "vv",
            "suite": case.get("suite", "module"),
            "status": status,
            "duration_s": duration,
            "metrics": {
                "target": case.get("target"),
                "checks": len(case.get("checks", [])),
            },
            "reference": case.get("reference", ""),
            "reason": case.get("reason"),
        })
    counts = {state: sum(1 for row in items if row["status"] == state) for state in VV_STATES}
    return {
        "schema": "fy.vv-receipt/1",
        "repo": "fylite",
        "commit": commit,
        "dirty": dirty,
        "tier": tier,
        "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "upstream_pins": pins,
        "counts": counts,
        "items": items,
    }


def compute_exit_code(summary: dict, strict_release: bool = False) -> int:
    counts = summary.get("counts", {})
    cov_status = summary.get("coverage", {}).get("status", "PASS")
    if counts.get("FAIL", 0) > 0 or cov_status == "FAIL":
        return 1
    if counts.get("BLOCKED", 0) > 0 or counts.get("STALE", 0) > 0 or cov_status == "BLOCKED":
        return 4 if strict_release else 1
    if counts.get("OPEN_DEFECT", 0) > 0:
        return 3
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    listing = commands.add_parser("list")
    listing.add_argument("--suite", choices=SUITES)
    running = commands.add_parser("run")
    running.add_argument("--fy", required=True, type=Path)
    running.add_argument("--tier", choices=("pr", "merge", "release"), default="merge")
    running.add_argument("--receipt-out", type=Path)
    running.add_argument("--strict-release", action="store_true")
    for subparser in (listing, running):
        subparser.add_argument("--cases-dir", type=Path, default=None)
        subparser.add_argument("--fyfacts", type=Path, default=None)
        subparser.add_argument("--fyfacts-internal", type=Path, default=None)
        subparser.add_argument("--facts-root", type=Path, default=None)
    selection = running.add_mutually_exclusive_group()
    selection.add_argument("--suite", choices=SUITES)
    selection.add_argument("--case", action="append")
    selection.add_argument("--all", action="store_true")
    selection.add_argument("--coverage-only", action="store_true")
    args = parser.parse_args()

    fyfacts_env = os.environ.get("FYFACTS_DIR", "").strip()
    fyfacts_root = args.fyfacts.resolve() if args.fyfacts else (Path(fyfacts_env).resolve() if fyfacts_env else None)
    fyfacts_internal_env = os.environ.get("FYFACTS_INTERNAL_ROOT", "").strip()
    fyfacts_internal_root = (
        args.fyfacts_internal.resolve()
        if args.fyfacts_internal
        else (Path(fyfacts_internal_env).resolve() if fyfacts_internal_env else None)
    )
    facts_root = args.facts_root.resolve() if args.facts_root else None

    try:
        cases = case_files(args.cases_dir)
        selected_cases = set(getattr(args, "case", None) or [])
        selected = sorted(
            (
                (path, case) for path, case in cases.values()
                if (not args.suite or case["suite"] == args.suite)
                and (not selected_cases or case["id"] in selected_cases)
                and (
                    args.cases_dir is not None
                    or args.suite in ("special", "benchmark")
                    or selected_cases
                    or case["suite"] not in ("special", "benchmark")
                )
            ),
            key=lambda item: (SUITES.index(item[1]["suite"]), item[1]["id"]),
        )
        if not selected:
            parser.error("no matching cases")
        if selected_cases:
            missing_ids = sorted(selected_cases - {case["id"] for _, case in selected})
            if missing_ids:
                parser.error(f"unknown case ID(s): {', '.join(missing_ids)}")
        if args.command == "list":
            for _, case in selected:
                print(f"{case['id']}\t{case['suite']}\t{case.get('target', '')}")
            return 0
    except (ValueError, TypeError, KeyError, OSError) as exc:
        parser.error(str(exc))

    out = ROOT / "target" / "validation"
    out.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="run-", dir=out))
    fy = str(args.fy.resolve())
    summary = {"schema": "fylite.physics-validation/1", "fy": {"path": fy}, "cases": []}
    error = None
    version = invoke([fy, "--version"], directory, "version", 30)
    if version["exit"] != 0:
        error = version.get("blocked", f"fy --version exited with {version['exit']}")
    else:
        summary["fy"].update(
            version=(directory / "version.stdout").read_text(encoding="utf-8").strip(),
            sha256=digest(Path(fy)),
        )
        invoke([fy, "doctor", "--json"], directory, "doctor", 30)
        try:
            checks = read_json(directory / "doctor.stdout")["checks"]
            for check in checks:
                if check["name"] in ("fy_build", "kernel_library"):
                    summary["fy"][check["name"]] = check["detail"]
        except (KeyError, TypeError, ValueError, OSError):
            pass

    if args.all or args.coverage_only:
        if error:
            summary["coverage"] = {"status": "BLOCKED", "reason": error}
        else:
            try:
                summary["coverage"] = coverage(fy, directory, [case for _, case in selected])
            except (KeyError, TypeError, ValueError, OSError) as exc:
                summary["coverage"] = {"status": "BLOCKED", "reason": f"invalid fy catalogue: {exc}"}
        coverage_result = summary["coverage"]
        print(f"{coverage_result['status']:8} coverage")
        for suite, targets in coverage_result.get("registered", {}).items():
            print(f"         {suite}: {len(targets)}/{coverage_result['expected'][suite]} registered")
    if not args.coverage_only:
        for path, case in selected:
            result = run_case(
                path, case, fy, directory, error,
                fyfacts_root=fyfacts_root,
                facts_root=facts_root,
                fyfacts_internal_root=fyfacts_internal_root,
            )
            write_json(directory / case["id"] / "result.json", result)
            summary["cases"].append(result)
            print(f"{result['status']:8} {case['id']}", flush=True)

    summary["counts"] = {
        status: sum(case["status"] == status for case in summary["cases"])
        for status in ("PASS", "FAIL", "OPEN_DEFECT", "BLOCKED", "STALE", "NOT_RUN")
    }
    report = directory / "summary.json"
    tmp_report = report.with_suffix(".tmp")
    write_json(tmp_report, summary)
    tmp_report.replace(report)
    print(report)
    if args.receipt_out:
        args.receipt_out.parent.mkdir(parents=True, exist_ok=True)
        receipt = build_vv_receipt(summary, tier=args.tier)
        tmp_vv = args.receipt_out.with_suffix(".json.tmp")
        write_json(tmp_vv, receipt)
        tmp_vv.replace(args.receipt_out)
        print(args.receipt_out)
    return compute_exit_code(summary, strict_release=args.strict_release)


if __name__ == "__main__":
    raise SystemExit(main())
