"""Regression tests for the case runner's failure and evidence contracts."""

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from tools import aggregate_vv_receipts as agg
from tools import run_live_cross_code as cross_code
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

    def test_live_cross_code_registry_covers_kernel_receipt_and_emits_valid_schema(self):
        cross_code.verify_registry_sync()
        upstream_ids = set(cross_code.upstream_live_cross_code_ids())
        registered_ids = {spec["id"] for spec in cross_code.LIVE_CROSS_CODE_SPECS}
        self.assertEqual(registered_ids, upstream_ids)
        receipt = cross_code.build_cross_code_receipt(None, tier="merge")
        self.assertEqual(agg.validate_receipt(receipt, "fylite"), [])
        self.assertEqual(receipt["counts"]["BLOCKED"], len(upstream_ids))
        self.assertEqual(receipt["counts"]["FAIL"], 0)

    def test_external_cases_dir_and_fyfacts_expansion(self):
        fyfacts_dir = self.directory / "fyfacts"
        facts_root = self.directory / "managed" / "facts"
        cases_dir = self.directory / "external_cases"
        (fyfacts_dir / "scenarios" / "benchmarks").mkdir(parents=True)
        (facts_root / "device" / "demo").mkdir(parents=True)
        cases_dir.mkdir(parents=True)

        payload_path = fyfacts_dir / "scenarios" / "benchmarks" / "input.json"
        payload = {"operator": "evolve", "value": 1}
        payload_path.write_text(json.dumps(payload), encoding="utf-8")
        digest = physics.digest(payload_path)
        device_file = facts_root / "device" / "demo" / "tf.jsonld"
        device_file.write_text("{}", encoding="utf-8")

        case_def = {
            "id": "benchmark.external-demo",
            "suite": "benchmark",
            "target": "code/evolve",
            "reference": "external fyfacts benchmark contract",
            "physics": True,
            "argv": [
                "run",
                "-c",
                "{\"operator\":\"evolve\",\"inputs\":{json:scenarios/benchmarks/input.json},\"device_ref\":\"{facts_root}/device/demo/tf.jsonld\",\"root\":\"{fyfacts}\"}",
            ],
            "expect_exit": 0,
            "inputs": {"scenarios/benchmarks/input.json": digest},
            "required_artifacts": ["record/report.json"],
            "checks": [
                {"artifact": "record/report.json", "pointer": "/error", "op": "lt", "limit": 0.02},
            ],
        }
        case_file = cases_dir / "benchmark.external-demo.json"
        physics.write_json(case_file, case_def)
        loaded = physics.case_files(cases_dir)
        self.assertIn("benchmark.external-demo", loaded)

        captured_argv = []
        run_dir = self.directory / "run_ok"
        run_dir.mkdir()

        def execute(command, directory, phase, timeout):
            captured_argv.extend(command)
            report = directory / "record" / "report.json"
            report.parent.mkdir()
            physics.write_json(report, {"error": 0.005})
            return {"exit": 0, "seconds": 0.01}

        with patch.object(physics, "invoke", side_effect=execute):
            res = physics.run_case(
                case_file, case_def, "fy", run_dir, None,
                fyfacts_root=fyfacts_dir, facts_root=facts_root,
            )
        self.assertEqual(res["status"], "PASS")
        joined = " ".join(captured_argv)
        self.assertIn(str(fyfacts_dir), joined)
        self.assertIn(str(facts_root), joined)
        self.assertIn('{"operator":"evolve","value":1}', joined)

        receipt = physics.build_vv_receipt(
            {"cases": [res], "counts": {"PASS": 1, "FAIL": 0, "OPEN_DEFECT": 0, "BLOCKED": 0, "STALE": 0}},
            tier="merge",
        )
        self.assertEqual(agg.validate_receipt(receipt, "fylite"), [])
        self.assertEqual(receipt["items"][0]["suite"], "benchmark")

        run_missing = self.directory / "run_blocked"
        run_missing.mkdir()
        blocked = physics.run_case(case_file, case_def, "fy", run_missing, None, fyfacts_root=None)
        self.assertEqual(blocked["status"], "BLOCKED")
        self.assertIn("missing input", blocked["reason"])

    def test_fyfacts_internal_expansion_and_missing_blocked(self):
        internal_dir = self.directory / "internal_root"
        (internal_dir / "benchmarks" / "demo-priv").mkdir(parents=True)
        cases_dir = internal_dir / "validation-benchmarks"
        cases_dir.mkdir(parents=True)

        payload_path = internal_dir / "benchmarks" / "demo-priv" / "input.fyo.jsonld"
        payload_path.write_text('{"operator":"zerod"}', encoding="utf-8")
        digest = physics.digest(payload_path)

        case_def = {
            "id": "benchmark.internal-demo",
            "suite": "benchmark",
            "target": "code/zerod",
            "reference": "internal restricted benchmark contract",
            "physics": True,
            "argv": [
                "run",
                "{fyfacts_internal}/benchmarks/demo-priv/input.fyo.jsonld",
                "--offline",
            ],
            "expect_exit": 0,
            "inputs": {
                "{fyfacts_internal}/benchmarks/demo-priv/input.fyo.jsonld": digest,
            },
            "required_artifacts": ["record/report.json"],
            "checks": [
                {"artifact": "record/report.json", "pointer": "/ok", "op": "eq", "limit": True},
            ],
        }
        case_file = cases_dir / "benchmark.internal-demo.json"
        physics.write_json(case_file, case_def)

        captured_argv = []
        run_ok = self.directory / "internal_ok"
        run_ok.mkdir()

        def execute(command, directory, phase, timeout):
            captured_argv.extend(command)
            report = directory / "record" / "report.json"
            report.parent.mkdir()
            physics.write_json(report, {"ok": True})
            return {"exit": 0, "seconds": 0.01}

        with patch.object(physics, "invoke", side_effect=execute):
            res = physics.run_case(
                case_file, case_def, "fy", run_ok, None,
                fyfacts_internal_root=internal_dir,
            )
        self.assertEqual(res["status"], "PASS")
        self.assertIn(str(payload_path), captured_argv)

        run_missing = self.directory / "internal_blocked"
        run_missing.mkdir()
        blocked = physics.run_case(
            case_file, case_def, "fy", run_missing, None,
            fyfacts_internal_root=None,
        )
        self.assertEqual(blocked["status"], "BLOCKED")
        self.assertIn("FYFACTS_INTERNAL_ROOT", blocked["reason"])

        argv_only_case = dict(case_def, inputs={})
        run_argv_missing = self.directory / "internal_argv_blocked"
        run_argv_missing.mkdir()
        blocked_argv = physics.run_case(
            case_file, argv_only_case, "fy", run_argv_missing, None,
            fyfacts_internal_root=None,
        )
        self.assertEqual(blocked_argv["status"], "BLOCKED")
        self.assertIn("FYFACTS_INTERNAL_ROOT", blocked_argv["reason"])


if __name__ == "__main__":
    unittest.main()
