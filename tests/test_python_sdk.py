"""Unit tests for the Python >= 3.14 thin SDK (`fylite`)."""
from __future__ import annotations

import importlib.util
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[1]
PYTHON_SRC = REPO_ROOT / "python"
if str(PYTHON_SRC) not in sys.path:
    sys.path.insert(0, str(PYTHON_SRC))


class PythonSdkTest(unittest.TestCase):
    def test_requires_python_314_and_pure_stdlib_import(self) -> None:
        self.assertGreaterEqual(sys.version_info[:2], (3, 14))
        had_numpy = "numpy" in sys.modules
        had_xarray = "xarray" in sys.modules
        import fylite  # noqa: F401

        if not had_numpy:
            self.assertNotIn("numpy", sys.modules)
        if not had_xarray:
            self.assertNotIn("xarray", sys.modules)

    def test_doctor_validate_and_discovery(self) -> None:
        import fylite

        doc = fylite.doctor()
        self.assertTrue(doc["ok"], doc)
        for slug in ("generic-d", "generic-st", "generic-iter"):
            self.assertIn(slug, doc["builtin_devices"])

        devices = fylite.list("devices")
        device_ids = {d["id"] for d in devices}
        self.assertTrue({"generic-d", "generic-st", "generic-iter"}.issubset(device_ids))

        rep = fylite.validate(
            device="generic-d", require_circuit=True, require_magnetics=True
        )
        self.assertTrue(rep["ok"], rep)

        bad = fylite.validate(device="nonexistent-device-xyz")
        self.assertFalse(bad["ok"])
        self.assertTrue(bad["errors"])

    def test_design_0d_executes_and_lazy_optional_exports(self) -> None:
        import fylite

        tmp = Path(tempfile.mkdtemp(prefix="py-sdk-0d-"))
        try:
            res = fylite.run(
                "0d-design",
                device="generic-d",
                ip_a=600_000,
                t_end_s=0.1,
                record_dir=tmp / "rec",
            )
            self.assertEqual(res.run_state, "succeeded")
            self.assertTrue(
                {
                    "summary",
                    "equilibrium",
                    "core_profiles",
                    "core_sources",
                    "core_transport",
                    "pf_active",
                }.issubset(res.outputs)
            )
            self.assertGreaterEqual(res.scalars["accepted_windows"], 1.0)
            contract = res.outputs["entry"]["record"]["fylite:scaling_closure_contract"]
            self.assertEqual(contract["fyo_interface_revision"], 31)
            self.assertEqual(contract["fyo_interface_digest"], "93c07aaf4eb4fa99")

            if importlib.util.find_spec("numpy") is None:
                with self.assertRaisesRegex(ImportError, "numpy"):
                    res.to_numpy("summary", "time")
            else:
                arr = res.to_numpy("summary", "time")
                self.assertGreater(len(arr), 1)

            if importlib.util.find_spec("xarray") is None:
                with self.assertRaisesRegex(ImportError, "xarray"):
                    res.to_xarray("summary")
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_fy_host_session_json_lines_and_error_handling(self) -> None:
        import json
        from fylite import FyClient, FyError

        dry = FyClient().run("0d-design", device="generic-d", dry_run=True)
        with FyClient().serve("stdio") as client:
            canonical = client.host_call("canonical", text=json.dumps(dry.plan))
            self.assertEqual(canonical["prescribes_code"]["id"], "code/universal_pulse")

            with self.assertRaises(FyError) as ctx:
                client.host_call("no_such_operation")
            self.assertGreaterEqual(ctx.exception.returncode, 1)

            with self.assertRaises(FyError):
                client.run("0d-design", device="missing-synthetic-device", dry_run=True)

    def test_run_config_toml_via_stdlib_tomllib(self) -> None:
        from fylite import FyClient

        tmp = Path(tempfile.mkdtemp(prefix="py-sdk-toml-"))
        try:
            cfg_path = tmp / "case.toml"
            cfg_path.write_text(
                'mode = "0d-design"\ndevice = "generic-st"\n[plasma]\nip_a = 450000.0\n',
                encoding="utf-8",
            )
            client = FyClient()
            parsed = client.data("toml", cfg_path)
            self.assertEqual(parsed["mode"], "0d-design")
            res = client.run(cfg_path, dry_run=True)
            self.assertEqual(res.run_state, "dry-run")
            self.assertEqual(res.plan["prescribes_code"]["id"], "code/universal_pulse")
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_snapshot_every_and_resume_checkpoint(self) -> None:
        import fylite

        tmp = Path(tempfile.mkdtemp(prefix="py-sdk-ckpt-"))
        try:
            first_dir = tmp / "first"
            res1 = fylite.run(
                "0d-design",
                device="generic-d",
                ip_a=600_000,
                t_end_s=0.05,
                snapshot_every=1e-9,
                record_dir=first_dir,
            )
            self.assertEqual(res1.run_state, "succeeded")
            snap_cur = first_dir / "pulse-snapshot.json"
            snap_prev = first_dir / "pulse-snapshot.previous.json"
            self.assertTrue(snap_cur.is_file(), f"missing snapshot in {first_dir}")
            snap = snap_prev if snap_prev.is_file() else snap_cur

            second_dir = tmp / "second"
            res2 = fylite.run(
                "0d-design",
                device="generic-d",
                ip_a=600_000,
                t_end_s=0.05,
                resume=snap,
                record_dir=second_dir,
            )
            self.assertEqual(res2.run_state, "succeeded")
            self.assertGreaterEqual(res2.scalars["accepted_windows"], 1.0)
            self.assertEqual(res2.scalars, res1.scalars)
            # Run IDs include wall-clock second stamps (`@id`); assert all numerical & metadata fields match bit-for-bit.
            s1 = {k: v for k, v in res1.outputs["summary"].items() if k != "@id"}
            s2 = {k: v for k, v in res2.outputs["summary"].items() if k != "@id"}
            self.assertEqual(s2, s1)

            with self.assertRaises(fylite.FyError) as ctx:
                fylite.run(
                    "0d-design",
                    device="generic-d",
                    ip_a=600_000,
                    t_end_s=0.08,
                    resume=snap,
                    record_dir=tmp / "mismatched",
                )
            self.assertIn("SHA-256 mismatch", str(ctx.exception))
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_trust_badge_and_summary(self) -> None:
        import fylite
        from fylite import FyResult

        empty = FyResult(
            mode="0d-design",
            record_dir=Path("."),
            plan={},
            record={},
            outputs={},
            run_state="dry-run",
        )
        self.assertIsNone(empty.trust_badge)
        self.assertEqual(empty.trust_summary(), "trust: unavailable")

        tmp = Path(tempfile.mkdtemp(prefix="py-sdk-trust-"))
        try:
            res = fylite.run(
                "0d-design",
                device="generic-d",
                ip_a=600_000,
                t_end_s=0.05,
                record_dir=tmp / "pulse",
            )
            badge = res.trust_badge
            self.assertIsNotNone(badge)
            assert badge is not None
            self.assertEqual(badge["schema"], "fylite.trust-badge/1")
            self.assertEqual(badge["tier"], "fast")
            self.assertIn(badge["status"], ("verified", "caution", "degraded"))
            self.assertIn("revalidation_commit", badge["benchmark"])
            summary = res.trust_summary()
            self.assertIn("trust: [", summary)
            self.assertIn("tier=fast", summary)
            self.assertIn("conserved=", summary)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_adr120_six_verbs_plus_help_surface_and_retired_hints(self) -> None:
        import fylite
        from fylite import FyClient

        self.assertEqual(
            set(fylite.__all__),
            {
                "FyClient",
                "FyError",
                "FyResult",
                "data",
                "doctor",
                "external",
                "has_native_backend",
                "help",
                "list",
                "plot",
                "resolve_fy_binary",
                "run",
                "serve",
                "tight_coupling",
                "validate",
            },
        )
        self.assertIn("six verbs + help", fylite.help())
        self.assertIn("eq/solovev", fylite.help("run"))
        self.assertIn("load", fylite.help("data"))

        client = FyClient()
        for retired in (
            "design_0d",
            "evolve_15d",
            "reconstruct",
            "run_config",
            "eq_solovev",
            "eq_reconstruct",
            "eq_inspect",
            "assimilate",
            "uq",
            "list_devices",
            "list_scenarios",
            "load_toml_config",
            "load_record",
        ):
            with self.assertRaisesRegex(AttributeError, "was retired"):
                getattr(fylite, retired)
            with self.assertRaisesRegex(AttributeError, "was retired"):
                getattr(client, retired)


if __name__ == "__main__":
    unittest.main()
