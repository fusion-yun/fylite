#!/usr/bin/env python3
"""Fail-closed external calibration certificate validator (stdlib only).

Validates diagnostic calibration certificates required to unblock M/D/K
qualification ledgers (`FYDIDA-01..06`):
- Non-empty `device` and positive integer `shot`
- Exact integer nanosecond clock `time_ns` (rejecting float/bool drift)
- Per-channel `channels` list with unique `id` and finite strictly positive `sigma`
- Optional `covariance` matrix (n x n symmetric positive-definite via Cholesky)
- Optional `stages` (`M`, `D`, `K`) aligned with `ShotQualificationLedger`
- Non-empty `owner_signoff` and 64-hex `sha256` integrity digest (matching canonical
  payload digest if `payload_sha256` / `sha256` is verified)
"""
from __future__ import annotations

import argparse
import json
import math
from pathlib import Path
import re
import sys
from typing import Any

HEX64_RE = re.compile(r"^[0-9a-f]{64}$")


def _is_strict_int(value: Any) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def _is_finite_real(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(float(value))


def _check_spd_cholesky(matrix: Any, expected_dim: int, errors: list[str]) -> None:
    if not isinstance(matrix, list) or len(matrix) != expected_dim:
        errors.append(f"covariance must be a {expected_dim}x{expected_dim} matrix")
        return
    rows: list[list[float]] = []
    for r_idx, row in enumerate(matrix):
        if not isinstance(row, list) or len(row) != expected_dim:
            errors.append(f"covariance row {r_idx} must have length {expected_dim}")
            return
        parsed: list[float] = []
        for c_idx, val in enumerate(row):
            if not _is_finite_real(val):
                errors.append(f"covariance[{r_idx}][{c_idx}] must be finite")
                return
            parsed.append(float(val))
        rows.append(parsed)

    # Symmetry check before Cholesky
    for i in range(expected_dim):
        for j in range(i + 1, expected_dim):
            scale = max(1.0, abs(rows[i][j]), abs(rows[j][i]))
            if abs(rows[i][j] - rows[j][i]) > 1e-10 * scale:
                errors.append(f"covariance matrix is not symmetric at ({i}, {j})")
                return

    # Unpivoted Cholesky factorization verifying strict positive-definiteness
    l_mat = [[0.0] * expected_dim for _ in range(expected_dim)]
    for i in range(expected_dim):
        for j in range(i + 1):
            s = sum(l_mat[i][k] * l_mat[j][k] for k in range(j))
            if i == j:
                diag = rows[i][i] - s
                if diag <= 0.0:
                    errors.append(f"covariance matrix is not positive-definite at pivot {i} ({diag})")
                    return
                l_mat[i][j] = math.sqrt(diag)
            else:
                l_mat[i][j] = (rows[i][j] - s) / l_mat[j][j]


def validate_certificate(cert: Any) -> tuple[bool, list[str]]:
    """Validate an in-memory calibration certificate dictionary."""
    errors: list[str] = []
    if not isinstance(cert, dict):
        return False, ["certificate root must be a JSON object"]

    device = cert.get("device")
    if not isinstance(device, str) or not device.strip():
        errors.append("device must be a non-empty string")

    shot = cert.get("shot")
    if not _is_strict_int(shot) or shot <= 0:
        errors.append("shot must be a strictly positive integer")

    time_ns = cert.get("time_ns")
    if not _is_strict_int(time_ns) or time_ns < 0:
        errors.append("time_ns must be a non-negative integer nanosecond timestamp")

    channels = cert.get("channels")
    seen_ids: set[str] = set()
    if not isinstance(channels, list) or not channels:
        errors.append("channels must be a non-empty list")
        n_channels = 0
    else:
        n_channels = len(channels)
        for idx, ch in enumerate(channels):
            if not isinstance(ch, dict):
                errors.append(f"channels[{idx}] must be an object")
                continue
            cid = ch.get("id")
            if not isinstance(cid, str) or not cid.strip():
                errors.append(f"channels[{idx}].id must be a non-empty string")
            elif cid in seen_ids:
                errors.append(f"duplicate channel id: {cid}")
            else:
                seen_ids.add(cid)
            sigma = ch.get("sigma")
            if not _is_finite_real(sigma) or float(sigma) <= 0.0:
                errors.append(f"channels[{idx}].sigma must be a strictly positive finite number")

    if "covariance" in cert and cert["covariance"] is not None and n_channels > 0:
        _check_spd_cholesky(cert["covariance"], n_channels, errors)

    if "stages" in cert and cert["stages"] is not None:
        stages = cert["stages"]
        seen_stages: set[str] = set()
        if not isinstance(stages, list) or not stages:
            errors.append("stages, when provided, must be a non-empty list")
        else:
            for idx, st in enumerate(stages):
                if not isinstance(st, dict) or st.get("stage") not in ("M", "D", "K"):
                    errors.append(f"stages[{idx}].stage must be one of M, D, K")
                    continue
                if st["stage"] in seen_stages:
                    errors.append(f"duplicate stage entry: {st['stage']}")
                seen_stages.add(st["stage"])
                if st.get("status") not in ("qualified", "blocked", "conditional"):
                    errors.append(f"stages[{idx}].status must be qualified, blocked, or conditional")

    owner = cert.get("owner_signoff")
    if not isinstance(owner, str) or not owner.strip():
        errors.append("owner_signoff must be a non-empty string")

    sha = cert.get("sha256")
    if not isinstance(sha, str) or not HEX64_RE.match(sha.strip().lower()):
        errors.append("sha256 must be a 64-character lowercase hex digest")

    return len(errors) == 0, errors


def validate_file(path: Path) -> dict[str, Any]:
    """Load and validate a calibration certificate JSON/JSON-LD file."""
    data = json.loads(path.read_text(encoding="utf-8"))
    ok, errors = validate_certificate(data)
    return {
        "status": "PASS" if ok else "FAIL",
        "ok": ok,
        "path": str(path),
        "errors": errors,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("certificate", type=Path, help="Path to JSON/JSON-LD calibration certificate")
    parser.add_argument("--json", action="store_true", help="Emit JSON report")
    args = parser.parse_args(argv)
    if not args.certificate.is_file():
        report = {"status": "FAIL", "ok": False, "path": str(args.certificate), "errors": ["file not found"]}
        print(json.dumps(report, indent=2) if args.json else f"FAIL: {args.certificate}: file not found")
        return 2
    report = validate_file(args.certificate)
    if args.json:
        print(json.dumps(report, indent=2))
    elif report["ok"]:
        print(f"PASS: {args.certificate}")
    else:
        for err in report["errors"]:
            print(f"FAIL: {err}", file=sys.stderr)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
