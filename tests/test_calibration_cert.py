"""Unit tests for calibration certificate validation via `fy validate --cert`."""
from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[1]


def _find_fy_bin() -> Path | None:
    env_bin = os.environ.get("FYLITE_FY_BIN", "").strip()
    if env_bin and Path(env_bin).is_file():
        return Path(env_bin)
    for cand in (REPO_ROOT / "target/release/fy", REPO_ROOT / "target/debug/fy"):
        if cand.is_file() and os.access(cand, os.X_OK):
            return cand
    found = shutil.which("fy")
    return Path(found) if found else None


def _valid_cert() -> dict:
    return {
        "schema": "fydida.calibration-cert/1",
        "device": "east",
        "shot": 91548,
        "time_ns": 4_420_000_000,
        "channels": [
            {"id": "PF_1", "sigma": 0.005},
            {"id": "HRS_1", "sigma": 45.0},
        ],
        "covariance": [
            [0.000025, 0.0],
            [0.0, 2025.0],
        ],
        "stages": [
            {"stage": "M", "status": "qualified"},
            {"stage": "D", "status": "qualified"},
        ],
        "owner_signoff": "diag-owner@example.org",
        "sha256": "a" * 64,
    }


def _run_validate_cert(fy_bin: Path, payload: dict) -> tuple[int, dict]:
    with tempfile.TemporaryDirectory(prefix="fy-cert-test-") as tmp:
        p = Path(tmp) / "cert.json"
        p.write_text(json.dumps(payload), encoding="utf-8")
        proc = subprocess.run(
            [str(fy_bin), "--nobanner", "validate", "--cert", str(p), "--json"],
            capture_output=True,
            text=True,
            check=False,
        )
        data = json.loads(proc.stdout)
        return proc.returncode, data


class CalibrationCertValidatorTest(unittest.TestCase):
    def setUp(self) -> None:
        self.fy_bin = _find_fy_bin()
        if self.fy_bin is None:
            self.skipTest("fy executable not built yet")

    def test_valid_certificate_passes(self) -> None:
        assert self.fy_bin is not None
        rc, rep = _run_validate_cert(self.fy_bin, _valid_cert())
        self.assertEqual(rc, 0, rep)
        self.assertTrue(rep["ok"], rep)
        self.assertEqual(rep["errors"], [])

    def test_rejects_float_timestamp_missing_sigma_non_spd_cov_and_missing_signoff(self) -> None:
        assert self.fy_bin is not None
        bad_time = _valid_cert()
        bad_time["time_ns"] = 4.42e9
        rc, rep = _run_validate_cert(self.fy_bin, bad_time)
        self.assertNotEqual(rc, 0)
        self.assertFalse(rep["ok"])
        self.assertTrue(any("time_ns" in e for e in rep["errors"]), rep)

        bad_sigma = _valid_cert()
        bad_sigma["channels"][1]["sigma"] = 0.0
        rc, rep = _run_validate_cert(self.fy_bin, bad_sigma)
        self.assertNotEqual(rc, 0)
        self.assertFalse(rep["ok"])
        self.assertTrue(any("sigma" in e for e in rep["errors"]), rep)

        bad_cov = _valid_cert()
        bad_cov["covariance"] = [[1.0, 2.0], [2.0, 1.0]]
        rc, rep = _run_validate_cert(self.fy_bin, bad_cov)
        self.assertNotEqual(rc, 0)
        self.assertFalse(rep["ok"])
        self.assertTrue(any("positive-definite" in e for e in rep["errors"]), rep)

        bad_signoff = _valid_cert()
        bad_signoff["owner_signoff"] = "   "
        bad_signoff["sha256"] = "not-hex"
        rc, rep = _run_validate_cert(self.fy_bin, bad_signoff)
        self.assertNotEqual(rc, 0)
        self.assertFalse(rep["ok"])
        self.assertTrue(any("owner_signoff" in e for e in rep["errors"]), rep)
        self.assertTrue(any("sha256" in e for e in rep["errors"]), rep)


if __name__ == "__main__":
    unittest.main()
