"""Tests for the in-process PyO3/FYO native Python extension (`fylite._native`)."""
from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[1]
PYTHON_SRC = REPO_ROOT / "python"
if str(PYTHON_SRC) not in sys.path:
    sys.path.insert(0, str(PYTHON_SRC))


class PythonNativeExtensionTest(unittest.TestCase):
    def test_native_module_minimal_surface_and_zero_hdf5_links(self) -> None:
        had_numpy = "numpy" in sys.modules
        had_xarray = "xarray" in sys.modules
        import fylite
        from fylite import _native

        if not had_numpy:
            self.assertNotIn("numpy", sys.modules)
        if not had_xarray:
            self.assertNotIn("xarray", sys.modules)

        self.assertTrue(fylite.has_native_backend())
        exported = {
            name
            for name in dir(_native)
            if not name.startswith("__")
        }
        self.assertEqual(
            exported,
            {
                "BranchChangedError",
                "DomainError",
                "FlatSegmentView",
                "FlatTreeView",
                "ReadOnlyF64View",
                "WritableF64View",
                "capabilities",
                "compile_l1",
                "dispatch",
                "encode_flat_tree",
                "run_eq",
                "run_plan",
                "solve_coupled_jfnk",
                "validate",
            },
        )

        caps = json.loads(_native.capabilities())
        self.assertTrue(caps["ok"], caps)
        self.assertTrue(caps["diag_enabled"])
        self.assertIn("generic-d", caps["builtin_devices"])

        so_path = Path(_native.__file__)
        ldd = subprocess.run(["ldd", str(so_path)], capture_output=True, text=True, check=False)
        if ldd.returncode == 0:
            self.assertNotIn("hdf5", ldd.stdout.lower())
            self.assertNotIn("netcdf", ldd.stdout.lower())

    def test_direct_fyo_jsonld_entrypoints(self) -> None:
        from fylite import _native

        ident = json.loads(_native.dispatch(json.dumps({"operation": "identity"})))
        self.assertEqual(ident["interface_revision"], 31)

        dev_rep = json.loads(
            _native.validate(
                "device",
                "generic-d",
                json.dumps({"require_circuit": True, "require_magnetics": True}),
            )
        )
        self.assertTrue(dev_rep["ok"], dev_rep)

        bad_cert = json.dumps(
            {
                "schema": "fydida.calibration-cert/1",
                "device": "east",
                "shot": 91548,
                "time_ns": 4.42e9,
                "channels": [{"id": "PF_1", "sigma": 0.005}],
                "owner_signoff": "tester@example.org",
                "sha256": "a" * 64,
            }
        )
        cert_rep = json.loads(_native.validate("cert", bad_cert))
        self.assertFalse(cert_rep["ok"])
        self.assertTrue(any("time_ns" in e for e in cert_rep["errors"]))

        plan_json = _native.compile_l1(
            "0d-design",
            "mode",
            "generic-d",
            json.dumps({"ip_a": 600_000.0, "t_end_s": 0.05}),
        )
        plan = json.loads(plan_json)
        self.assertEqual(plan["prescribes_code"]["id"], "code/universal_pulse")

        # Pure in-memory execution (record_dir=None)
        run_res = json.loads(_native.run_plan(plan_json))
        self.assertEqual(run_res["run_state"], "succeeded", run_res)
        self.assertFalse(run_res["refused"])
        self.assertIn("summary", run_res["outputs"])
        self.assertIn("entry", run_res["outputs"])
        badge = run_res["outputs"]["entry"]["record"]["fylite:trust_badge"]
        self.assertEqual(badge["tier"], "fast")

    def test_native_vs_cli_parity_and_eq_workflows(self) -> None:
        from fylite import FyClient, FyError

        native_client = FyClient(backend="native")
        cli_client = FyClient(backend="cli")
        self.assertEqual(native_client.backend, "native")
        self.assertEqual(cli_client.backend, "cli")

        tmp = Path(tempfile.mkdtemp(prefix="py-native-parity-"))
        try:
            # 0D pulse parity (in-memory native vs CLI)
            r_nat = native_client.run("0d-design", device="generic-d", ip_a=600_000, t_end_s=0.05)
            r_cli = cli_client.run(
                "0d-design", device="generic-d", ip_a=600_000, t_end_s=0.05, record_dir=tmp / "cli0d"
            )
            self.assertEqual(r_nat.run_state, "succeeded")
            self.assertEqual(r_nat.scalars, r_cli.scalars)
            self.assertEqual(
                r_nat.trust_badge["status"],  # type: ignore[index]
                r_cli.trust_badge["status"],  # type: ignore[index]
            )

            # 1.5D pulse in-process execution
            r_15d = native_client.run("1.5d-evolve", device="generic-d", ip_a=600_000, t_end_s=0.04)
            self.assertEqual(r_15d.run_state, "succeeded")
            self.assertEqual(r_15d.trust_badge["tier"], "normal")  # type: ignore[index]

            # Native EQ Solov'ev & inspect via unified `run`
            eq_dir = tmp / "sol33"
            r_eq = native_client.run("eq/solovev", nr=33, method="uniform_fdm", record_dir=eq_dir)
            self.assertEqual(r_eq.run_state, "succeeded")
            self.assertEqual(r_eq.trust_badge["status"], "verified")  # type: ignore[index]
            self.assertIn("equilibrium", r_eq.outputs)
            self.assertTrue((eq_dir / "equilibrium.fyo.jsonld").is_file())

            insp = native_client.run("eq/inspect", eq_dir, stage="report")
            self.assertTrue(insp["verified"])
            self.assertEqual(insp["stage"]["stage"]["id"], "report")

            # Refusal handling parity
            with self.assertRaises(FyError):
                native_client.run("0d-design", device="nonexistent-device-xyz", dry_run=True)

            # Native TOML compile + in-process run without touching CLI or fy binary
            cfg_path = tmp / "case.toml"
            cfg_path.write_text(
                'mode = "0d-design"\ndevice = "generic-st"\n[plasma]\nip_a = 450000.0\n[time]\nt_end_s = 0.04\n',
                encoding="utf-8",
            )
            r_cfg = native_client.run(cfg_path)
            self.assertEqual(r_cfg.run_state, "succeeded")
            self.assertEqual(r_cfg.plan["prescribes_code"]["id"], "code/universal_pulse")

            # Verify dispatch identity + canonical work strictly in-process without fy CLI
            old_path = os.environ.get("PATH", "")
            old_fy_bin = os.environ.pop("FY_BIN", None)
            os.environ["PATH"] = "/usr/bin:/bin"
            try:
                no_cli = FyClient(backend="native")
                with no_cli.serve("stdio"):
                    ident = no_cli.identity()
                    self.assertEqual(ident["interface_revision"], 31)
                    canon = no_cli.host_call("canonical", text=json.dumps(r_cfg.plan))
                    self.assertEqual(canon["prescribes_code"]["id"], "code/universal_pulse")
                    r_mem = no_cli.run("0d-design", device="generic-d", ip_a=550_000, t_end_s=0.04)
                    self.assertEqual(r_mem.run_state, "succeeded")
            finally:
                os.environ["PATH"] = old_path
                if old_fy_bin is not None:
                    os.environ["FY_BIN"] = old_fy_bin
        finally:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    unittest.main()
