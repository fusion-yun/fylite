#!/usr/bin/env python3
"""Run and emit fy.vv-receipt/1 for all fylite:live_cross_code and migrated host items."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
if str(ROOT / "python") not in sys.path:
    sys.path.insert(0, str(ROOT / "python"))

from tools.validate_physics import VV_STATES, _git_head_and_dirty, _parse_upstream_pins

KERNEL_RECEIPT_PATH = ROOT / "fy" / "meta" / "benchmark" / "kernel-vv-receipt.json"
EQDSK_FLOAT_RE = re.compile(r"[+-]?\d+\.\d+[Ee][+-]?\d+")

LIVE_CROSS_CODE_SPECS: tuple[dict[str, str], ...] = (
    {
        "id": "benchmark/records/eq-convention-gfile-cocos-roundtrip",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "gfile_cocos_roundtrip",
        "reference": "spdata/fylite EQDSK COCOS 17 -> 1 -> 17 roundtrip on seed:solovev-eq",
    },
    {
        "id": "benchmark/records/tr-closure-lazy-plugin-resolution",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:host",
        "runner": "sdk_plugin_resolution",
        "reference": "fylite Python SDK & fy list ops operator catalog resolution",
    },
    {
        "id": "benchmark/records/eq-forward-chease-solovev",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_CHEASE_SOLOVEV_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (CHEASE Solov'ev live parity)",
        "missing_reason": "CHEASE executable / live reference missing ($FYLITE_CHEASE_SOLOVEV_REF unset)",
    },
    {
        "id": "benchmark/records/eq-forward-spectral-chease-east-live",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_CHEASE_EAST_REF",
        "reference": "fyKernel Issue #13 B2 (CHEASE NS80 EAST #137985 psi_N=0.995 live parity)",
        "missing_reason": "CHEASE NS80 EAST #137985 live output / L3 corpus missing ($FYLITE_CHEASE_EAST_REF unset)",
    },
    {
        "id": "benchmark/records/eq-inverse-freegsnke-east137985",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_FREEGSNKE_EAST_INVERSE_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (FreeGSNKE EAST #137985 inverse shape parity)",
        "missing_reason": "FreeGSNKE EAST #137985 live reference / L3 corpus missing ($FYLITE_FREEGSNKE_EAST_INVERSE_REF unset)",
    },
    {
        "id": "benchmark/records/eq-reconstruct-kefit-twin",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_KEFIT_TWIN_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (KEFIT twin live reconstruction parity)",
        "missing_reason": "KEFIT twin live reference / L3 corpus missing ($FYLITE_KEFIT_TWIN_REF unset)",
    },
    {
        "id": "benchmark/records/eq-surface-chease-fixed-boundary-east",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_CHEASE_EAST_SURFACE_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (CHEASE EAST fixed-boundary surface parity)",
        "missing_reason": "CHEASE EAST surface live reference / L3 corpus missing ($FYLITE_CHEASE_EAST_SURFACE_REF unset)",
    },
    {
        "id": "benchmark/records/mhd-vertical-freegsnke-east137985",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_FREEGSNKE_EAST_VSTAB_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (FreeGSNKE EAST #137985 vertical stability parity)",
        "missing_reason": "FreeGSNKE EAST #137985 vertical stability reference / L3 corpus missing ($FYLITE_FREEGSNKE_EAST_VSTAB_REF unset)",
    },
    {
        "id": "benchmark/records/tr-closure-dt-burn-astra",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_ASTRA_DT_BURN_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (ASTRA D-T burn live parity)",
        "missing_reason": "ASTRA D-T burn live executable / reference missing ($FYLITE_ASTRA_DT_BURN_REF unset)",
    },
    {
        "id": "benchmark/records/tr-pedestal-fast-inventory-metis",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_METIS_PEDESTAL_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (METIS fast-inventory benchmark)",
        "missing_reason": "METIS fast-inventory live reference / L3 corpus missing ($FYLITE_METIS_PEDESTAL_REF unset)",
    },
    {
        "id": "benchmark/records/tr-sources-ec-toray-cfedr",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_TORAY_CFEDR_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (TORAY CFEDR EC comparison)",
        "missing_reason": "TORAY CFEDR EC live reference / L3 corpus missing ($FYLITE_TORAY_CFEDR_REF unset)",
    },
    {
        "id": "benchmark/records/tr-sources-lh-genray",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_GENRAY_LH_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (GENRAY LH comparison)",
        "missing_reason": "GENRAY LH live executable / reference missing ($FYLITE_GENRAY_LH_REF unset)",
    },
    {
        "id": "benchmark/records/tr-sources-nbi-nubeam",
        "kind": "benchmark",
        "suite": "live_cross_code",
        "migration_target": "fylite:live_cross_code",
        "runner": "external_corpus",
        "env_var": "FYLITE_NUBEAM_NBI_REF",
        "reference": "fyKernel/docs/user/benchmark/status.md (NUBEAM steady-state NBI reference)",
        "missing_reason": "NUBEAM steady-state NBI live reference missing ($FYLITE_NUBEAM_NBI_REF unset)",
    },
)


def upstream_live_cross_code_ids(kernel_receipt_path: Path = KERNEL_RECEIPT_PATH) -> list[str]:
    """Return all benchmark IDs marked `suite == 'live_cross_code'` in kernel-vv-receipt.json."""
    data = json.loads(kernel_receipt_path.read_text(encoding="utf-8"))
    return [row["id"] for row in data.get("items", []) if row.get("suite") == "live_cross_code"]


def verify_registry_sync(kernel_receipt_path: Path = KERNEL_RECEIPT_PATH) -> None:
    """Ensure every upstream `live_cross_code` entry is registered in LIVE_CROSS_CODE_SPECS."""
    registered = {spec["id"] for spec in LIVE_CROSS_CODE_SPECS}
    upstream = set(upstream_live_cross_code_ids(kernel_receipt_path))
    missing = sorted(upstream - registered)
    if missing:
        raise ValueError(f"missing live_cross_code items from registry: {', '.join(missing)}")


def _parse_eqdsk_floats(path: Path) -> list[float]:
    lines = path.read_text(encoding="utf-8").splitlines()
    if len(lines) < 2:
        raise ValueError(f"{path}: truncated EQDSK file")
    return [float(tok) for tok in EQDSK_FLOAT_RE.findall("\n".join(lines[1:]))]


def _run_subprocess(argv: list[str], timeout: int = 120) -> subprocess.CompletedProcess[str]:
    return subprocess.run(argv, cwd=str(ROOT), capture_output=True, text=True, timeout=timeout, check=False)


def _run_gfile_cocos_roundtrip(fy_bin: Path) -> tuple[str, dict, str | None]:
    if not fy_bin.is_file():
        return "BLOCKED", {}, f"fy binary not found: {fy_bin}"
    with tempfile.TemporaryDirectory(prefix="fy-cocos-rt-") as tmpdir:
        tmp = Path(tmpdir)
        g_orig = tmp / "solovev_c17.geqdsk"
        g_c1 = tmp / "solovev_c1.geqdsk"
        g_rt = tmp / "solovev_rt17.geqdsk"
        rec_dir = tmp / "write-rec"

        write_spec = json.dumps({
            "operator": "spdata_write",
            "inputs": {"equilibrium": "seed:solovev-eq"},
            "settings": {"output": str(g_orig), "format": "geqdsk"},
        })
        res1 = _run_subprocess([str(fy_bin), "--nobanner", "run", "-c", write_spec, "--record", str(rec_dir)])
        if res1.returncode != 0 or not g_orig.is_file():
            return "FAIL", {}, f"spdata_write geqdsk failed (exit={res1.returncode}): {res1.stderr.strip()}"

        res2 = _run_subprocess([
            str(fy_bin), "--nobanner", "data", str(g_orig),
            "--from-cocos", "17", "--to-cocos", "1",
            "--device-data", "none", "--format", "geqdsk", "--output", str(g_c1),
        ])
        if res2.returncode != 0 or not g_c1.is_file():
            return "FAIL", {}, f"COCOS 17->1 failed (exit={res2.returncode}): {res2.stderr.strip()}"

        res3 = _run_subprocess([
            str(fy_bin), "--nobanner", "data", str(g_c1),
            "--from-cocos", "1", "--to-cocos", "17",
            "--device-data", "none", "--format", "geqdsk", "--output", str(g_rt),
        ])
        if res3.returncode != 0 or not g_rt.is_file():
            return "FAIL", {}, f"COCOS 1->17 failed (exit={res3.returncode}): {res3.stderr.strip()}"

        orig_vals = _parse_eqdsk_floats(g_orig)
        rt_vals = _parse_eqdsk_floats(g_rt)
        if not orig_vals or len(orig_vals) != len(rt_vals):
            return "FAIL", {"orig_len": len(orig_vals), "rt_len": len(rt_vals)}, "EQDSK float count mismatch"

        max_abs = 0.0
        max_rel = 0.0
        for a, b in zip(orig_vals, rt_vals):
            diff = abs(a - b)
            max_abs = max(max_abs, diff)
            scale = max(abs(a), abs(b), 1.0)
            max_rel = max(max_rel, diff / scale)
        metrics = {
            "compared_floats": len(orig_vals),
            "max_abs_diff": max_abs,
            "max_rel_diff": max_rel,
        }
        if not math.isfinite(max_rel) or max_rel > 1e-5:
            return "FAIL", metrics, f"COCOS 17->1->17 roundtrip max_rel_diff={max_rel:.3e} exceeds 1e-5"
        return "PASS", metrics, None


def _run_sdk_plugin_resolution(fy_bin: Path) -> tuple[str, dict, str | None]:
    if not fy_bin.is_file():
        return "BLOCKED", {}, f"fy binary not found: {fy_bin}"
    try:
        import fylite
    except ImportError as exc:
        return "FAIL", {}, f"failed to import fylite Python SDK: {exc}"

    client = fylite.FyClient(fy_bin=str(fy_bin))
    try:
        catalog = client.list("ops")
    except Exception as exc:  # noqa: BLE001
        return "FAIL", {}, f"FyClient.list('ops') failed: {exc}"

    op_names = {
        op.get("name")
        for op in (catalog.get("modules") or catalog.get("operators") or [])
        if isinstance(op, dict) and isinstance(op.get("name"), str)
    }
    required = {"transport", "fixed_boundary", "universal_pulse", "spdata_read"}
    missing = sorted(required - op_names)
    metrics = {
        "native_backend": bool(fylite.has_native_backend()),
        "operator_count": len(op_names),
    }
    if missing:
        return "FAIL", metrics, f"missing expected operators in SDK catalog: {', '.join(missing)}"
    return "PASS", metrics, None


def _run_external_corpus(spec: dict[str, str]) -> tuple[str, dict, str | None]:
    env_var = spec["env_var"]
    raw_ref = os.environ.get(env_var, "").strip()
    if not raw_ref:
        return "BLOCKED", {"env_var": env_var}, spec["missing_reason"]
    ref_path = Path(raw_ref)
    if not ref_path.exists():
        return "BLOCKED", {"env_var": env_var, "path": raw_ref}, f"{env_var} path does not exist: {raw_ref}"
    return (
        "BLOCKED",
        {"env_var": env_var, "path": raw_ref},
        f"external live parity comparator not yet enabled for corpus path: {raw_ref}",
    )


def evaluate_spec(spec: dict[str, str], fy_bin: Path | None) -> dict:
    """Evaluate a single registered live_cross_code benchmark item into a receipt item."""
    t0 = time.monotonic()
    runner = spec["runner"]
    metrics: dict = {"migration_target": spec["migration_target"]}
    if runner == "gfile_cocos_roundtrip":
        if fy_bin is None:
            status, extra, reason = "BLOCKED", {}, "no --fy executable provided"
        else:
            status, extra, reason = _run_gfile_cocos_roundtrip(fy_bin)
        metrics.update(extra)
    elif runner == "sdk_plugin_resolution":
        if fy_bin is None:
            status, extra, reason = "BLOCKED", {}, "no --fy executable provided"
        else:
            status, extra, reason = _run_sdk_plugin_resolution(fy_bin)
        metrics.update(extra)
    elif runner == "external_corpus":
        status, extra, reason = _run_external_corpus(spec)
        metrics.update(extra)
    else:
        status, reason = "FAIL", f"unknown runner {runner!r}"

    return {
        "id": spec["id"],
        "kind": spec["kind"],
        "suite": spec["suite"],
        "status": status,
        "duration_s": round(time.monotonic() - t0, 3),
        "metrics": metrics,
        "reference": spec["reference"],
        "reason": reason,
    }


def build_cross_code_receipt(
    fy_bin: Path | None,
    tier: str = "merge",
    root: Path = ROOT,
    kernel_receipt_path: Path = KERNEL_RECEIPT_PATH,
) -> dict:
    """Run all registered live_cross_code items and build a fy.vv-receipt/1 document."""
    verify_registry_sync(kernel_receipt_path)
    commit, dirty = _git_head_and_dirty(root)
    pins = _parse_upstream_pins(root / "fy" / "Cargo.toml")
    items = [evaluate_spec(spec, fy_bin) for spec in LIVE_CROSS_CODE_SPECS]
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


def compute_exit_code(receipt: dict, strict_release: bool = False) -> int:
    counts = receipt.get("counts", {})
    if counts.get("FAIL", 0) > 0 or counts.get("STALE", 0) > 0:
        return 1
    if strict_release and counts.get("BLOCKED", 0) > 0:
        return 4
    if counts.get("OPEN_DEFECT", 0) > 0:
        return 3
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fy", type=Path, default=ROOT / "target" / "release" / "fy")
    parser.add_argument("--tier", choices=("pr", "merge", "release"), default="merge")
    parser.add_argument("--receipt-out", type=Path)
    parser.add_argument("--strict-release", action="store_true")
    args = parser.parse_args()

    receipt = build_cross_code_receipt(args.fy.resolve() if args.fy else None, tier=args.tier)
    for row in receipt["items"]:
        print(f"{row['status']:8} {row['id']}")
    if args.receipt_out:
        args.receipt_out.parent.mkdir(parents=True, exist_ok=True)
        tmp = args.receipt_out.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(receipt, indent=2, allow_nan=False) + "\n", encoding="utf-8")
        tmp.replace(args.receipt_out)
        print(args.receipt_out)
    return compute_exit_code(receipt, strict_release=args.strict_release)


if __name__ == "__main__":
    raise SystemExit(main())
