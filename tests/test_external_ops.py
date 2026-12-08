"""Unit tests for `fylite.external` (`fyo/spo` external operator helper)."""
from __future__ import annotations

import json
from pathlib import Path
import sys
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[1]
PYTHON_SRC = REPO_ROOT / "python"
if str(PYTHON_SRC) not in sys.path:
    sys.path.insert(0, str(PYTHON_SRC))

from fylite import external  # noqa: E402


class ExternalHelperTest(unittest.TestCase):
    def test_load_plan_write_record_and_run_cli_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            inputs_dir = tmp / "inputs"
            inputs_dir.mkdir(parents=True, exist_ok=True)
            eq_doc = {
                "@type": "fyo:equilibrium",
                "time": [0.0],
                "time_slice": [{"time": 0.0, "global_quantities": {"ip": 5.0e5}}],
            }
            (inputs_dir / "equilibrium.fyo.jsonld").write_text(
                json.dumps(eq_doc), encoding="utf-8"
            )
            plan_doc = {
                "@context": {
                    "@vocab": external.FYO_NS,
                    "fyo": external.FYO_NS,
                    "spo": external.SPO_NS,
                },
                "id": "workflow/step_1",
                "type": "spo:ComputationPlan",
                "prescribes_code": {
                    "id": "ext/test/scale_eq",
                    "type": "spo:Code",
                    "name": "scale-eq",
                    "version": "0.1.0",
                },
                "parameters": [
                    {
                        "type": "spo:ParameterSetting",
                        "sets_parameter": "ext/test/scale_eq#factor",
                        "literal_value": 2.0,
                    }
                ],
                "inputs": [
                    {
                        "type": "spo:PortBinding",
                        "binds_port": {"port_name": "equilibrium", "port_direction": "input"},
                        "bound_concretization": {
                            "type": "spo:Concretization",
                            "storage_uri": "inputs/equilibrium.fyo.jsonld",
                        },
                    }
                ],
            }
            plan_path = tmp / "plan.jsonld"
            plan_path.write_text(json.dumps(plan_doc), encoding="utf-8")

            loaded = external.load_plan(plan_path)
            self.assertEqual(loaded.code_id, "ext/test/scale_eq")
            self.assertEqual(loaded.parameters["factor"], 2.0)
            self.assertEqual(
                loaded.inputs["equilibrium"]["time_slice"][0]["global_quantities"]["ip"],
                5.0e5,
            )

            out_dir = tmp / "out"

            def handler(plan: external.ExternalPlan) -> dict[str, object]:
                out_eq = dict(plan.inputs["equilibrium"])
                ip = out_eq["time_slice"][0]["global_quantities"]["ip"]
                out_eq["time_slice"] = [
                    {"time": 0.0, "global_quantities": {"ip": ip * plan.parameters["factor"]}}
                ]
                return {"equilibrium": out_eq, "converged": True}

            rc = external.run_cli(
                handler,
                {"id": "ext/test/scale_eq", "name": "scale-eq", "version": "0.1.0"},
                ["--plan", str(plan_path), "--out-dir", str(out_dir)],
            )
            self.assertEqual(rc, 0)
            rec = json.loads((out_dir / "record.jsonld").read_text(encoding="utf-8"))
            self.assertEqual(rec["run_state"], "succeeded")
            self.assertTrue((out_dir / "equilibrium.fyo.jsonld").is_file())
            out_eq = json.loads((out_dir / "equilibrium.fyo.jsonld").read_text(encoding="utf-8"))
            self.assertEqual(out_eq["time_slice"][0]["global_quantities"]["ip"], 1.0e6)

    def test_refusal_emits_rejected_record(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            plan_path = tmp / "plan.jsonld"
            plan_path.write_text(
                json.dumps({"id": "workflow/s1", "type": "spo:ComputationPlan"}),
                encoding="utf-8",
            )
            out_dir = tmp / "out"

            def reject(_plan: external.ExternalPlan) -> dict[str, object]:
                raise external.ExternalRefusal("out of valid domain")

            rc = external.run_cli(
                reject,
                {"id": "ext/test/reject", "name": "reject"},
                ["--plan", str(plan_path), "--out-dir", str(out_dir)],
            )
            self.assertEqual(rc, 1)
            rec = json.loads((out_dir / "record.jsonld").read_text(encoding="utf-8"))
            self.assertEqual(rec["run_state"], "rejected")
            self.assertIn("refused: out of valid domain", rec["comment"])

    def test_flat_tree_encode_decode_roundtrip_and_solovev_shm_worker(self) -> None:
        import struct
        from importlib import util as importlib_util

        payload = {
            "step_id": "step_1",
            "capability_id": "ext/examples/solovev_shm",
            "parameters": {"ip_a": 1.0e6, "r0": 1.8, "b0": 2.0, "nr": 9, "nz": 9},
            "inputs": {"equilibrium": None, "tags": ["cocos17", "solovev"]},
        }
        nodes_b, names_b, f64s, ints = external.encode_flat_tree(payload)
        decoded = external.decode_flat_tree(
            nodes_b,
            names_b,
            struct.unpack(f"={len(f64s)}d", struct.pack(f"={len(f64s)}d", *f64s)) if f64s else (),
            struct.unpack(f"={len(ints)}q", struct.pack(f"={len(ints)}q", *ints)) if ints else (),
        )
        self.assertEqual(decoded["step_id"], "step_1")
        self.assertEqual(decoded["parameters"]["ip_a"], 1.0e6)
        self.assertIsNone(decoded["inputs"]["equilibrium"])
        self.assertEqual(decoded["inputs"]["tags"], ["cocos17", "solovev"])

        worker_path = REPO_ROOT / "examples" / "plugins" / "solovev_shm" / "solovev_shm_worker.py"
        spec = importlib_util.spec_from_file_location("solovev_shm_worker", worker_path)
        assert spec is not None and spec.loader is not None
        mod = importlib_util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        out = mod.solve_solovev(
            {
                "step_id": "s1",
                "parameters": {"r0": 1.8, "a": 0.45, "kappa": 1.7, "b0": 2.0, "ip_a": 1.2e6, "nr": 17, "nz": 17},
                "inputs": {},
            }
        )
        eq = out["equilibrium"]
        self.assertEqual(eq["@type"], "fyo:equilibrium")
        self.assertEqual(eq["fylite:psi_convention"], 17)
        ts0 = eq["time_slice"][0]
        gq = ts0["global_quantities"]
        self.assertAlmostEqual(gq["ip"], 1.2e6, places=3)
        self.assertGreater(gq["psi_axis"], gq["psi_boundary"])
        self.assertEqual(len(ts0["profiles_2d"][0]["psi"]), 17)

        with self.assertRaises(external.ExternalRefusal):
            mod.solve_solovev({"parameters": {"r0": 1.0, "a": 1.2}, "inputs": {}})


if __name__ == "__main__":
    unittest.main()
