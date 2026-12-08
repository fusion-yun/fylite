#!/usr/bin/env python3
"""Verify FyLite scenario inputs against reference fyo/spo JSON-LD and HDF5 outputs."""

from __future__ import annotations

import argparse
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[1]
DEFAULT_CATALOGUE = ROOT / "scenario" / "catalogue.jsonld"
DEFAULT_FY = ROOT / "target" / "debug" / "fy"

IGNORED_KEYS = frozenset({
    "started_at",
    "ended_at",
    "finished_at",
    "created_at",
    "timestamp",
    "elapsed_ms",
    "duration_ms",
    "run_id",
    "kernel_sha256",
    "kernel_uri",
    "checksum",
    "byte_size",
    "fingerprint",
    "input_base_dir",
    "storage_uri",
    "record_id",
    "comment",
})


def load_json(path: Path) -> object:
    return json.loads(path.read_text(encoding="utf-8"))


def normalize_str(value: str) -> str:
    return re.sub(r"^run/[^/]+", "run/<RUN>", value)


def compare_values(expected, actual, path: str, rtol: float, atol: float, diffs: list[str], limit: int = 20) -> None:
    if len(diffs) >= limit:
        return

    if isinstance(expected, bool) or isinstance(actual, bool):
        if type(expected) is not type(actual) or expected != actual:
            diffs.append(f"{path}: bool mismatch expected {expected!r}, got {actual!r}")
        return

    if isinstance(expected, (int, float)) and isinstance(actual, (int, float)):
        a = float(expected)
        b = float(actual)
        if not (math.isfinite(a) and math.isfinite(b)):
            if math.isnan(a) and math.isnan(b):
                return
            if a != b:
                diffs.append(f"{path}: non-finite mismatch expected {a!r}, got {b!r}")
            return
        tol = atol + rtol * max(abs(a), abs(b))
        if abs(a - b) > tol:
            diffs.append(f"{path}: numeric mismatch expected {a!r}, got {b!r} (diff={abs(a - b):.3e} > tol={tol:.3e})")
        return

    if isinstance(expected, str) and isinstance(actual, str):
        ne = normalize_str(expected)
        na = normalize_str(actual)
        if ne != na:
            diffs.append(f"{path}: string mismatch expected {ne!r}, got {na!r}")
        return

    if type(expected) is not type(actual):
        diffs.append(f"{path}: type mismatch expected {type(expected).__name__}, got {type(actual).__name__}")
        return

    if isinstance(expected, dict):
        exp_keys = {k for k in expected if k not in IGNORED_KEYS}
        act_keys = {k for k in actual if k not in IGNORED_KEYS}
        missing = sorted(exp_keys - act_keys)
        extra = sorted(act_keys - exp_keys)
        if missing:
            diffs.append(f"{path}: missing keys {missing[:5]}")
        if extra:
            diffs.append(f"{path}: unexpected keys {extra[:5]}")
        for key in sorted(exp_keys & act_keys):
            compare_values(expected[key], actual[key], f"{path}/{key}", rtol, atol, diffs, limit)
            if len(diffs) >= limit:
                return
        return

    if isinstance(expected, list):
        if len(expected) != len(actual):
            diffs.append(f"{path}: list length mismatch expected {len(expected)}, got {len(actual)}")
            return
        for idx, (ev, av) in enumerate(zip(expected, actual)):
            compare_values(ev, av, f"{path}[{idx}]", rtol, atol, diffs, limit)
            if len(diffs) >= limit:
                return
        return

    if expected != actual:
        diffs.append(f"{path}: value mismatch expected {expected!r}, got {actual!r}")


def run_fy(fy_bin: Path, argv: list[str], cwd: Path) -> subprocess.CompletedProcess[str]:
    env = dict(os.environ)
    env["FY_NO_BANNER"] = "1"
    env["FYLITE_OFFLINE"] = "1"
    return subprocess.run(
        [str(fy_bin), "--nobanner"] + argv,
        cwd=cwd,
        env=env,
        text=True,
        capture_output=True,
    )


def hdf5_to_json(fy_bin: Path, h5_path: Path, json_out: Path) -> object:
    proc = run_fy(
        fy_bin,
        ["data", str(h5_path), "-o", str(json_out), "--format", "json"],
        ROOT,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"fy data HDF5 decode failed for {h5_path}:\n{proc.stdout}\n{proc.stderr}")
    return load_json(json_out)


def load_scenarios(catalogue_path: Path) -> list[Path]:
    cat = load_json(catalogue_path)
    base_dir = catalogue_path.parent
    paths = []
    for part in cat.get("has_part", []):
        for conc in part.get("concretized_as", []):
            uri = conc.get("storage_uri")
            if uri:
                paths.append((base_dir / uri).resolve())
    return paths


def verify_one(fy_bin: Path, spec_path: Path) -> tuple[bool, str]:
    spec = load_json(spec_path)
    scen_id = spec["id"]
    scen_dir = spec_path.parent
    tol = spec.get("tolerances", {})
    rtol = float(tol.get("rtol", 1e-6))
    atol = float(tol.get("atol", 1e-9))

    with tempfile.TemporaryDirectory(prefix="fy-scenario-") as tmp:
        out_dir = Path(tmp) / "out"
        out_dir.mkdir(parents=True, exist_ok=True)
        cmd_argv = [
            arg.replace("{repo}", str(ROOT))
            .replace("{scenario}", str(scen_dir))
            .replace("{out}", str(out_dir))
            for arg in spec["command"]
        ]
        proc = run_fy(fy_bin, cmd_argv, ROOT)
        if proc.returncode != 0:
            return False, f"execution failed (exit={proc.returncode}):\n{proc.stdout}\n{proc.stderr}"

        diffs: list[str] = []
        for idx, rel in enumerate(spec.get("outputs", [])):
            ref_file = scen_dir / "output" / rel
            act_file = out_dir / rel
            if not ref_file.is_file():
                diffs.append(f"missing reference artifact {ref_file}")
                continue
            if not act_file.is_file():
                diffs.append(f"missing generated artifact {act_file}")
                continue

            if rel.endswith(".h5"):
                ref_obj = hdf5_to_json(fy_bin, ref_file, Path(tmp) / f"ref_{idx}.json")
                act_obj = hdf5_to_json(fy_bin, act_file, Path(tmp) / f"act_{idx}.json")
            else:
                ref_text = ref_file.read_text(encoding="utf-8")
                if re.search(r"(/mnt/|/home/|/Users/)", ref_text):
                    diffs.append(f"{rel}: reference output contains host-specific absolute path")
                ref_obj = json.loads(ref_text)
                act_obj = load_json(act_file)

            compare_values(ref_obj, act_obj, rel, rtol, atol, diffs)

        if diffs:
            return False, "\n  ".join(diffs)
        return True, f"outputs={len(spec.get('outputs', []))} ({spec.get('format', 'jsonld')})"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fy", type=Path, default=DEFAULT_FY, help="Path to fy executable")
    parser.add_argument("--catalogue", type=Path, default=DEFAULT_CATALOGUE, help="Path to scenario catalogue.jsonld")
    parser.add_argument("--scenario", action="append", default=[], help="Filter scenario ID(s)")
    args = parser.parse_args()

    fy_bin = args.fy.resolve()
    if not fy_bin.is_file():
        print(f"FAIL: fy executable not found: {fy_bin}", file=sys.stderr)
        return 2

    spec_paths = load_scenarios(args.catalogue.resolve())
    if args.scenario:
        wanted = set(args.scenario)
        spec_paths = [p for p in spec_paths if load_json(p).get("id") in wanted]
    if not spec_paths:
        print("FAIL: no scenarios matched", file=sys.stderr)
        return 2

    failures = 0
    for spec_path in spec_paths:
        spec_id = load_json(spec_path).get("id", str(spec_path))
        ok, detail = verify_one(fy_bin, spec_path)
        tag = "PASS" if ok else "FAIL"
        print(f"{tag:4s} {spec_id}: {detail}")
        if not ok:
            failures += 1

    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
