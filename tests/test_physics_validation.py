"""Regression tests for the case runner's failure and evidence contracts."""

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from tools import aggregate_vv_receipts as agg
from tools import validate_physics as physics


class PhysicsValidationTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)
        self.definition = self.directory / "test.json"
        physics.write_json(self.definition, {})
        self.case = {
            "id": "test",
            "suite": "module",
            "reference": "manufactured example",
            "argv": ["run", "eq", "solovev"],
            "expect_exit": 0,
            "required_artifacts": ["record/report.json"],
            "checks": [
                {"artifact": "record/report.json", "pointer": "/error",
                 "op": "lt", "limit": 0.02},
            ],
        }

    def run_with(self, command_exit=0, error=0.01, stderr="", omit_report=False):
        def execute(command, directory, phase, timeout):
            (directory / "run.stderr").write_text(stderr, encoding="utf-8")
            if not omit_report:
                report = directory / "record" / "report.json"
                report.parent.mkdir()
                physics.write_json(report, {"error": error})
            return {"exit": command_exit, "seconds": 0.0}

        with patch.object(physics, "invoke", side_effect=execute):
            return physics.run_case(self.definition, self.case, "fy", self.directory, None)

    def test_valid_artifact(self):
        result = self.run_with()
        self.assertEqual(result["status"], "PASS")
        self.assertIn("record/report.json", result["artifacts"])

    def test_missing_artifact(self):
        self.assertEqual(self.run_with(omit_report=True)["status"], "FAIL")

    def test_bound_is_strict(self):
        result = self.run_with(error=0.02)
        self.assertEqual(result["status"], "FAIL")
        self.assertEqual(result["checks"][-1]["actual"], 0.02)

    def test_wrong_rejection_reason_fails(self):
        self.case.update(expect_exit=1, stderr_contains="invalid grid", required_artifacts=[], checks=[])
        self.assertEqual(
            self.run_with(command_exit=1, stderr="solver crashed", omit_report=True)["status"], "FAIL",
        )

    def test_unavailable_executable_is_blocked(self):
        result = physics.run_case(self.definition, self.case, "fy", self.directory, "executable absent")
        self.assertEqual(result["status"], "BLOCKED")
        self.assertEqual(result["executions"], [])

    def test_nonfinite_metric_never_passes(self):
        self.assertFalse(physics.compare({"op": "lt"}, float("-inf"), 0.02))

    def test_open_defect_maps_status_and_exit_code_3(self):
        self.case["open_defect"] = {"owner": "eq", "date": "2026-12-04", "reason": "known defect"}
        result = self.run_with(error=0.05)
        self.assertEqual(result["status"], "OPEN_DEFECT")
        summary = {"cases": [result], "counts": {"PASS": 0, "FAIL": 0, "OPEN_DEFECT": 1, "BLOCKED": 0, "STALE": 0}}
        self.assertEqual(physics.compute_exit_code(summary), 3)
        receipt = physics.build_vv_receipt(summary, tier="pr")
        self.assertEqual(receipt["schema"], "fy.vv-receipt/1")
        self.assertEqual(receipt["repo"], "fylite")
        self.assertEqual(receipt["counts"]["OPEN_DEFECT"], 1)

    def test_aggregator_five_state_and_pin_drift(self):
        base = {
            "schema": "fy.vv-receipt/1",
            "dirty": False,
            "tier": "merge",
            "generated_at": "2026-12-04T20:00:00Z",
            "upstream_pins": {},
            "counts": {"PASS": 1, "FAIL": 0, "OPEN_DEFECT": 0, "BLOCKED": 0, "STALE": 0},
            "items": [{"id": "k1", "kind": "unit", "suite": "v1_analytic", "status": "PASS", "duration_s": 0.0, "metrics": {}, "reference": "ref", "reason": None}],
        }
        k = dict(base, repo="fyKernel", commit="a" * 40)
        d = dict(base, repo="fyDIDA", commit="b" * 40, upstream_pins={"fy-kernel": "c" * 40})
        d["counts"] = {"PASS": 0, "FAIL": 0, "OPEN_DEFECT": 1, "BLOCKED": 1, "STALE": 0}
        d["items"] = [
            {"id": "d1", "kind": "integration", "suite": "v2_convergence", "status": "OPEN_DEFECT", "duration_s": 0.0, "metrics": {}, "reference": "ref", "reason": "known"},
            {"id": "d2", "kind": "qualification", "suite": "qualification", "status": "BLOCKED", "duration_s": 0.0, "metrics": {}, "reference": "ref", "reason": "missing corpus"},
        ]
        (self.directory / "kernel-vv-receipt.json").write_text(json.dumps(k), encoding="utf-8")
        (self.directory / "dida-vv-receipt.json").write_text(json.dumps(d), encoding="utf-8")
        summary, code = agg.aggregate_directory(self.directory, tier="merge")
        self.assertEqual(code, 3)
        self.assertEqual(summary["counts"], {"PASS": 1, "FAIL": 0, "OPEN_DEFECT": 1, "BLOCKED": 1, "STALE": 0})
        self.assertEqual(len(summary["pin_drift"]), 1)
        _, strict_code = agg.aggregate_directory(self.directory, tier="release", strict_release=True)
        self.assertEqual(strict_code, 4)

    def test_aggregator_merges_perf_bench_receipts(self):
        base = {
            "schema": "fy.vv-receipt/1",
            "repo": "fyKernel",
            "commit": "a" * 40,
            "dirty": False,
            "tier": "release",
            "generated_at": "2026-12-04T21:00:00Z",
            "upstream_pins": {},
            "counts": {"PASS": 1, "FAIL": 0, "OPEN_DEFECT": 0, "BLOCKED": 0, "STALE": 0},
            "items": [{"id": "k1", "kind": "unit", "suite": "v1_analytic", "status": "PASS", "duration_s": 0.0, "metrics": {}, "reference": "ref", "reason": None}],
        }
        bench = {
            "schema": "fy.vv-receipt/1",
            "repo": "fyKernel",
            "commit": "a" * 40,
            "dirty": False,
            "tier": "release",
            "generated_at": "2026-12-04T21:00:00Z",
            "upstream_pins": {},
            "counts": {"PASS": 1, "FAIL": 0, "OPEN_DEFECT": 0, "BLOCKED": 0, "STALE": 0},
            "items": [{
                "id": "kernel.perf.gs_dirichlet_65x65",
                "kind": "benchmark",
                "suite": "perf_microbench",
                "status": "PASS",
                "duration_s": 0.01,
                "metrics": {"median_us": 120.5, "p95_us": 135.0, "repeats": 100},
                "reference": "DirichletSolver",
                "reason": None,
            }],
        }
        (self.directory / "kernel-vv-receipt.json").write_text(json.dumps(base), encoding="utf-8")
        (self.directory / "kernel-bench-receipt.json").write_text(json.dumps(bench), encoding="utf-8")
        summary, code = agg.aggregate_directory(self.directory, tier="release")
        self.assertEqual(code, 0)
        self.assertEqual(summary["counts"]["PASS"], 2)
        self.assertEqual(len(summary["perf_benchmarks"]), 1)
        md = agg.render_markdown(summary)
        self.assertIn("## Performance Benchmarks", md)
        self.assertIn("kernel.perf.gs_dirichlet_65x65", md)


if __name__ == "__main__":
    unittest.main()
