#!/usr/bin/env python3
"""Aggregate fyKernel, fyDIDA, and fylite fy.vv-receipt/1 files into vv-summary.{json,md}."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import sys

VV_STATES = ("PASS", "FAIL", "OPEN_DEFECT", "BLOCKED", "STALE")
RECEIPT_FILES = (
    ("fyKernel", "kernel-vv-receipt.json"),
    ("fyDIDA", "dida-vv-receipt.json"),
    ("fylite", "fylite-vv-receipt.json"),
)
BENCH_RECEIPT_FILES = (
    ("fyKernel", "kernel-bench-receipt.json"),
    ("fyDIDA", "dida-bench-receipt.json"),
)


def validate_receipt(data: dict, expected_repo: str) -> list[str]:
    errors = []
    if data.get("schema") != "fy.vv-receipt/1":
        errors.append(f"{expected_repo}: unexpected schema {data.get('schema')!r}")
    if data.get("repo") != expected_repo:
        errors.append(f"{expected_repo}: repo field is {data.get('repo')!r}")
    for key in ("commit", "tier", "generated_at"):
        if not isinstance(data.get(key), str) or not data[key]:
            errors.append(f"{expected_repo}: missing/empty {key}")
    if not isinstance(data.get("dirty"), bool):
        errors.append(f"{expected_repo}: dirty must be boolean")
    counts = data.get("counts")
    items = data.get("items")
    if not isinstance(counts, dict) or not isinstance(items, list):
        errors.append(f"{expected_repo}: counts must be object and items must be array")
        return errors
    for state in VV_STATES:
        val = counts.get(state)
        if type(val) is not int or val < 0:
            errors.append(f"{expected_repo}: counts.{state} must be non-negative int")
    actual = {state: sum(1 for row in items if row.get("status") == state) for state in VV_STATES}
    if any(row.get("status") not in VV_STATES for row in items):
        errors.append(f"{expected_repo}: item contains non-canonical status")
    if not errors and actual != {s: counts[s] for s in VV_STATES}:
        errors.append(f"{expected_repo}: counts {counts} != item tally {actual}")
    return errors


def check_cross_repo_pins(receipts: dict[str, dict]) -> list[dict]:
    drifts = []
    kernel = receipts.get("fyKernel")
    dida = receipts.get("fyDIDA")
    fylite = receipts.get("fylite")
    if kernel and dida:
        pin = dida.get("upstream_pins", {}).get("fy-kernel")
        if pin and kernel.get("commit") not in ("unknown", pin):
            drifts.append({
                "consumer": "fyDIDA",
                "upstream": "fy-kernel",
                "pinned": pin,
                "actual": kernel.get("commit"),
            })
    if kernel and fylite:
        pin = fylite.get("upstream_pins", {}).get("fy-kernel")
        if pin and kernel.get("commit") not in ("unknown", pin):
            drifts.append({
                "consumer": "fylite",
                "upstream": "fy-kernel",
                "pinned": pin,
                "actual": kernel.get("commit"),
            })
    if dida and fylite:
        pin = fylite.get("upstream_pins", {}).get("fy-dida")
        if pin and dida.get("commit") not in ("unknown", pin):
            drifts.append({
                "consumer": "fylite",
                "upstream": "fy-dida",
                "pinned": pin,
                "actual": dida.get("commit"),
            })
    return drifts


def aggregate_directory(
    receipt_dir: Path,
    tier: str = "merge",
    strict_release: bool = False,
    strict_pins: bool = False,
) -> tuple[dict, int]:
    receipts: dict[str, dict] = {}
    errors: list[str] = []
    for repo, filename in RECEIPT_FILES:
        path = receipt_dir / filename
        if not path.is_file():
            continue
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            errors.append(f"{filename}: {exc}")
            continue
        errors.extend(validate_receipt(data, repo))
        receipts[repo] = data

    if not receipts or errors:
        raise ValueError("; ".join(errors) if errors else f"no fy.vv-receipt/1 files found in {receipt_dir}")

    bench_receipts: dict[str, dict] = {}
    for repo, filename in BENCH_RECEIPT_FILES:
        path = receipt_dir / filename
        if not path.is_file():
            continue
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            errors.append(f"{filename}: {exc}")
            continue
        errors.extend(validate_receipt(data, repo))
        bench_receipts[repo] = data
    if errors:
        raise ValueError("; ".join(errors))

    totals = {state: 0 for state in VV_STATES}
    repos_summary = {}
    open_defects = []
    failures = []
    blocked_items = []
    perf_benchmarks = []
    for repo, _ in RECEIPT_FILES:
        if repo not in receipts:
            continue
        rec = receipts[repo]
        c = rec["counts"]
        for state in VV_STATES:
            totals[state] += c[state]
        repos_summary[repo] = {
            "commit": rec["commit"],
            "dirty": rec["dirty"],
            "tier": rec["tier"],
            "counts": c,
        }
        for row in rec["items"]:
            st = row["status"]
            entry = {"repo": repo, "id": row["id"], "suite": row["suite"], "reason": row.get("reason")}
            if st == "FAIL":
                failures.append(entry)
            elif st == "OPEN_DEFECT":
                open_defects.append(entry)
            elif st == "BLOCKED":
                blocked_items.append(entry)

    for repo, _ in BENCH_RECEIPT_FILES:
        if repo not in bench_receipts:
            continue
        rec = bench_receipts[repo]
        c = rec["counts"]
        for state in VV_STATES:
            totals[state] += c[state]
        if repo in repos_summary:
            for state in VV_STATES:
                repos_summary[repo]["counts"][state] += c[state]
        else:
            repos_summary[repo] = {
                "commit": rec["commit"],
                "dirty": rec["dirty"],
                "tier": rec["tier"],
                "counts": dict(c),
            }
        for row in rec["items"]:
            st = row["status"]
            metrics = row.get("metrics") or {}
            perf_benchmarks.append({
                "repo": repo,
                "id": row["id"],
                "status": st,
                "median_us": metrics.get("median_us"),
                "p95_us": metrics.get("p95_us"),
                "repeats": metrics.get("repeats"),
                "reference": row.get("reference"),
            })
            if st == "FAIL":
                failures.append({"repo": repo, "id": row["id"], "suite": row["suite"], "reason": row.get("reason")})

    pin_drifts = check_cross_repo_pins(receipts)
    if strict_pins and pin_drifts:
        totals["STALE"] += len(pin_drifts)

    summary = {
        "schema": "fy.vv-summary/1",
        "tier": tier,
        "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "counts": totals,
        "repos": repos_summary,
        "pin_drift": pin_drifts,
        "failures": failures,
        "open_defects": open_defects,
        "blocked_count": len(blocked_items),
        "perf_benchmarks": perf_benchmarks,
    }

    if totals["FAIL"] > 0:
        code = 1
    elif (strict_release or strict_pins) and (totals["BLOCKED"] > 0 or totals["STALE"] > 0):
        code = 4
    elif totals["OPEN_DEFECT"] > 0:
        code = 3
    else:
        code = 0
    return summary, code


def render_markdown(summary: dict) -> str:
    c = summary["counts"]
    lines = [
        "# Three-Repo V&V Summary (`fy.vv-summary/1`)",
        "",
        f"- **Tier**: `{summary['tier']}`",
        f"- **Generated (UTC)**: `{summary['generated_at']}`",
        f"- **Total Counts**: PASS={c['PASS']} · FAIL={c['FAIL']} · OPEN_DEFECT={c['OPEN_DEFECT']} · BLOCKED={c['BLOCKED']} · STALE={c['STALE']}",
        "",
        "## Per-Repo Breakdown",
        "",
        "| Repo | Commit | Dirty | PASS | FAIL | OPEN_DEFECT | BLOCKED | STALE |",
        "| :--- | :--- | :---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for repo, info in summary["repos"].items():
        rc = info["counts"]
        short = info["commit"][:10]
        lines.append(
            f"| `{repo}` | `{short}` | {info['dirty']} | {rc['PASS']} | {rc['FAIL']} | {rc['OPEN_DEFECT']} | {rc['BLOCKED']} | {rc['STALE']} |"
        )
    if summary["pin_drift"]:
        lines.extend(["", "## Cross-Repo Pin Drift (Local Dev / Stale Advisory)", ""])
        for d in summary["pin_drift"]:
            lines.append(
                f"- `{d['consumer']}` pins `{d['upstream']}@{d['pinned'][:10]}`, workspace HEAD is `{d['actual'][:10]}`"
            )
    if summary["failures"]:
        lines.extend(["", "## Failures", ""])
        for f in summary["failures"]:
            lines.append(f"- **[{f['repo']}]** `{f['id']}` ({f['suite']}): {f.get('reason') or 'failed'}")
    if summary.get("perf_benchmarks"):
        lines.extend([
            "",
            "## Performance Benchmarks",
            "",
            "| Repo | Benchmark | Status | Median (us) | p95 (us) | Repeats |",
            "| :--- | :--- | :---: | ---: | ---: | ---: |",
        ])
        for row in summary["perf_benchmarks"]:
            med = f"{row['median_us']:.2f}" if isinstance(row.get("median_us"), (int, float)) else "-"
            p95 = f"{row['p95_us']:.2f}" if isinstance(row.get("p95_us"), (int, float)) else "-"
            rep = row.get("repeats") if row.get("repeats") is not None else "-"
            lines.append(f"| `{row['repo']}` | `{row['id']}` | {row['status']} | {med} | {p95} | {rep} |")
    if summary["open_defects"]:
        lines.extend(["", "## Retained Open Defects (`OPEN_DEFECT`)", ""])
        for d in summary["open_defects"]:
            lines.append(f"- **[{d['repo']}]** `{d['id']}` ({d['suite']}): {d.get('reason') or ''}")
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--receipt-dir", required=True, type=Path)
    parser.add_argument("--tier", choices=("pr", "merge", "release"), default="merge")
    parser.add_argument("--strict-release", action="store_true")
    parser.add_argument("--strict-pins", action="store_true")
    args = parser.parse_args()

    try:
        summary, code = aggregate_directory(
            args.receipt_dir,
            tier=args.tier,
            strict_release=args.strict_release,
            strict_pins=args.strict_pins,
        )
    except ValueError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2

    json_out = args.receipt_dir / "vv-summary.json"
    md_out = args.receipt_dir / "vv-summary.md"
    tmp_json = json_out.with_suffix(".json.tmp")
    tmp_json.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    tmp_json.replace(json_out)
    md_out.write_text(render_markdown(summary), encoding="utf-8")
    print(f"SUMMARY: {json_out} & {md_out} (exit={code})")
    return code


if __name__ == "__main__":
    raise SystemExit(main())
