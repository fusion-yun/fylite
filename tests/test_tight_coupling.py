import array
import ctypes
import json
import unittest

import fylite.tight_coupling as tc


def _c_addr_from_writable_mv(mv: memoryview) -> int:
    arr_type = ctypes.c_double * len(mv)
    c_arr = arr_type.from_buffer(mv)
    return ctypes.addressof(c_arr)


class TightCouplingTests(unittest.TestCase):
    def test_flat_tree_zero_copy_buffer_protocol(self) -> None:
        payload = {
            "meta": {"cocos": 17, "steps": 42},
            "profiles": [1.25, 2.5, 3.75, 5.0],
        }
        tree = tc.encode_flat_tree(payload)
        self.assertTrue(tree.validate_roundtrip())

        nodes = tree.nodes()
        names = tree.names()
        f64s = tree.f64s()
        ints = tree.ints()

        n_ptr, name_ptr, f_ptr, i_ptr = tree.segment_ptrs()
        self.assertEqual(nodes.ptr_addr, n_ptr)
        self.assertEqual(names.ptr_addr, name_ptr)
        self.assertEqual(f64s.ptr_addr, f_ptr)
        self.assertEqual(ints.ptr_addr, i_ptr)

        with (
            memoryview(nodes) as mv_nodes,
            memoryview(names) as mv_names,
            memoryview(f64s) as mv_f64s,
            memoryview(ints) as mv_ints,
        ):
            self.assertEqual(mv_nodes.format, "I")
            self.assertEqual(mv_nodes.itemsize, 4)
            self.assertEqual(mv_names.format, "B")
            self.assertEqual(mv_names.itemsize, 1)
            self.assertEqual(mv_f64s.format, "d")
            self.assertEqual(mv_f64s.itemsize, 8)
            self.assertTrue(mv_f64s.readonly)
            self.assertEqual(mv_ints.format, "q")
            self.assertEqual(mv_ints.itemsize, 8)
            self.assertEqual(list(mv_f64s), [1.25, 2.5, 3.75, 5.0])

        decoded = json.loads(tree.to_json())
        self.assertEqual(decoded["profiles"], [1.25, 2.5, 3.75, 5.0])
        self.assertEqual(decoded["meta"]["cocos"], 17)

    def test_scoped_views_expire_and_reject_leaked_exports(self) -> None:
        p_x = tc.PortSpec("x", width=2, units="eV", scale=10.0)
        p_y = tc.PortSpec("y", width=2, units="1", scale=1.0)
        captured_views: list[object] = []

        def solve_ok(inputs, outputs, _start, _dt):
            captured_views.append(inputs["x"])
            captured_views.append(outputs["y"])
            with memoryview(inputs["x"]) as mv_x, memoryview(outputs["y"]) as mv_y:
                self.assertEqual(_c_addr_from_writable_mv(mv_y), outputs["y"].ptr_addr)
                for i in range(2):
                    mv_y[i] = 2.0 * mv_x[i] + 1.0

        def eq_ok(cand, _start, _dt):
            with memoryview(cand["x"]) as mv_x, memoryview(cand["y"]) as mv_y:
                return {
                    "values": [mv_y[i] - (2.0 * mv_x[i] + 1.0) for i in range(2)],
                    "scales": [1.0, 1.0],
                    "budgets": [1e-10, 1e-10],
                }

        node = tc.CoupledNode(
            name="double_plus_one",
            inputs=[p_x],
            outputs=[p_y],
            solve=solve_ok,
            equations=eq_ok,
        )
        res = tc.solve_coupled_jfnk(
            [node],
            [p_x],
            {"x": [3.0, 4.0], "y": [0.0, 0.0]},
            check_reentrancy=True,
        )
        self.assertAlmostEqual(res["values"]["y"][0], 7.0, places=10)
        self.assertAlmostEqual(res["values"]["y"][1], 9.0, places=10)

        # Captured wrapper references expire immediately on callback return.
        self.assertGreaterEqual(len(captured_views), 2)
        for v in captured_views:
            self.assertFalse(v.is_valid())
            with self.assertRaises(BufferError):
                _ = v.ptr_addr
            with self.assertRaises(BufferError):
                memoryview(v)

        # Retaining an unreleased memoryview past callback return must fail closed.
        leaked_mvs: list[memoryview] = []

        def solve_leak(inputs, outputs, _start, _dt):
            leaked_mvs.append(memoryview(inputs["x"]))
            with memoryview(outputs["y"]) as mv_y:
                mv_y[0] = 1.0
                mv_y[1] = 1.0

        bad_node = tc.CoupledNode("leaker", [p_x], [p_y], solve=solve_leak)
        try:
            with self.assertRaises(BufferError):
                tc.solve_coupled_jfnk([bad_node], [p_x], {"x": [1.0, 2.0], "y": [0.0, 0.0]})
        finally:
            while leaked_mvs:
                leaked_mvs.pop().release()

    def test_domain_error_and_branch_changed_propagation(self) -> None:
        p_x = tc.PortSpec("x", width=2, units="eV", scale=10.0)
        p_y = tc.PortSpec("y", width=2, units="1", scale=1.0)

        def solve_domain(inputs, outputs, _s, _dt):
            with memoryview(inputs["x"]) as mv_x, memoryview(outputs["y"]) as mv_y:
                if mv_x[0] <= 0.0:
                    raise tc.DomainError("x[0] must remain positive")
                mv_y[0] = mv_x[0] ** 0.5
                mv_y[1] = mv_x[1] ** 0.5

        def eq_domain(cand, _s, _dt):
            with memoryview(cand["x"]) as mv_x, memoryview(cand["y"]) as mv_y:
                if mv_x[0] <= 0.0:
                    raise tc.DomainError("x[0] must remain positive in residual")
                return {
                    "values": [mv_y[0] - mv_x[0] ** 0.5, mv_y[1] - mv_x[1] ** 0.5],
                    "scales": [1.0, 1.0],
                    "budgets": [1e-10, 1e-10],
                }

        dom_node = tc.CoupledNode("sqrt_dom", [p_x], [p_y], solve=solve_domain, equations=eq_domain)
        with self.assertRaises(tc.DomainError):
            tc.solve_coupled_jfnk([dom_node], [p_x], {"x": [-1.0, 4.0], "y": [1.0, 2.0]})

        branch_calls = {"n": 0}

        def branch_flip() -> int:
            branch_calls["n"] += 1
            return 1 if branch_calls["n"] <= 2 else 2

        flip_node = tc.CoupledNode(
            "flip_node",
            [p_x],
            [p_y],
            solve=lambda ins, outs, _s, _dt: None,
            equations=lambda cand, _s, _dt: [0.0, 0.0],
            branch=branch_flip,
        )
        with self.assertRaises(tc.BranchChangedError):
            tc.solve_coupled_jfnk([flip_node], [p_x], {"x": [2.0, 2.0], "y": [0.0, 0.0]})

    def test_tokamak_heat_transport_turbulent_closure_jfnk_benchmark(self) -> None:
        n = 16
        dr = 1.0 / n
        te_ped = 200.0
        q_core = 8.0e4  # eV/s peaked core heating profile

        p_te_old = tc.PortSpec("te_old", width=n, units="eV", scale=1000.0)
        p_te = tc.PortSpec("te", width=n, units="eV", scale=1000.0)
        p_chi = tc.PortSpec("chi", width=n, units="m^2.s^-1", scale=2.0)

        q_aux = [q_core * max(0.1, 1.0 - ((i + 0.5) / n) ** 2) for i in range(n)]

        def heat_flux_residual(te_mv, te_old_mv, chi_mv, dt: float) -> list[float]:
            res = [0.0] * n
            for i in range(n):
                t_i = te_mv[i]
                # Left face flux (symmetry at core i == 0)
                if i == 0:
                    f_left = 0.0
                else:
                    chi_left = 0.5 * (chi_mv[i - 1] + chi_mv[i])
                    f_left = -chi_left * (t_i - te_mv[i - 1]) / dr
                # Right face flux (pedestal Dirichlet boundary at outer edge)
                if i == n - 1:
                    chi_right = chi_mv[i]
                    f_right = -chi_right * (te_ped - t_i) / (0.5 * dr)
                else:
                    chi_right = 0.5 * (chi_mv[i] + chi_mv[i + 1])
                    f_right = -chi_right * (te_mv[i + 1] - t_i) / dr
                div_q = (f_right - f_left) / dr
                res[i] = (t_i - te_old_mv[i]) + dt * (div_q - q_aux[i])
            return res

        def transport_solve(inputs, outputs, _start, dt):
            with (
                memoryview(inputs["te_old"]) as te_old_mv,
                memoryview(inputs["chi"]) as chi_mv,
                memoryview(outputs["te"]) as te_out,
            ):
                # Exact O(N) Thomas tridiagonal solve matching `heat_flux_residual` at given `chi`.
                a = [0.0] * n
                b = [0.0] * n
                c = [0.0] * n
                d = [0.0] * n
                for i in range(n):
                    dl = 0.0 if i == 0 else dt * 0.5 * (chi_mv[i - 1] + chi_mv[i]) / (dr * dr)
                    du = (
                        dt * chi_mv[i] / (0.5 * dr * dr)
                        if i == n - 1
                        else dt * 0.5 * (chi_mv[i] + chi_mv[i + 1]) / (dr * dr)
                    )
                    a[i] = -dl
                    b[i] = 1.0 + dl + du
                    c[i] = 0.0 if i == n - 1 else -du
                    d[i] = te_old_mv[i] + dt * q_aux[i] + (du * te_ped if i == n - 1 else 0.0)
                for i in range(1, n):
                    w = a[i] / b[i - 1]
                    b[i] -= w * c[i - 1]
                    d[i] -= w * d[i - 1]
                te_out[n - 1] = d[n - 1] / b[n - 1]
                for i in range(n - 2, -1, -1):
                    te_out[i] = (d[i] - c[i] * te_out[i + 1]) / b[i]

        def transport_eq(cand, _start, dt):
            with (
                memoryview(cand["te"]) as te_mv,
                memoryview(cand["te_old"]) as te_old_mv,
                memoryview(cand["chi"]) as chi_mv,
            ):
                return {
                    "values": heat_flux_residual(te_mv, te_old_mv, chi_mv, dt),
                    "scales": [1000.0] * n,
                    "budgets": [1e-9] * n,
                }

        transport_node = tc.CoupledNode(
            name="core_1d_heat_transport",
            inputs=[p_te_old, p_chi],
            outputs=[p_te],
            solve=transport_solve,
            equations=transport_eq,
            stage="transport",
        )

        # Turbulent diffusivity closure chi(Te, grad(Te)) written zero-copy into WritableF64View
        chi_zero_copy_verified = {"ok": False}

        def closure_eval_into(te_mv, chi_out_mv) -> None:
            for i in range(n):
                t_i = te_mv[i]
                if t_i <= 0.0:
                    raise tc.DomainError(f"non-positive electron temperature at cell {i}: {t_i}")
                if i == 0:
                    grad_t = abs((te_mv[1] - t_i) / dr)
                elif i == n - 1:
                    grad_t = abs((te_ped - t_i) / (0.5 * dr))
                else:
                    grad_t = abs((te_mv[i + 1] - te_mv[i - 1]) / (2.0 * dr))
                # Weak gyro-Bohm scaling chi = 0.5 + 0.35 * (Te/1000)^1.5 * max(0.1, |gradT|/1000)^0.5
                chi_out_mv[i] = 0.5 + 0.35 * ((t_i / 1000.0) ** 1.5) * (max(0.1, grad_t / 1000.0) ** 0.5)

        def closure_solve(inputs, outputs, _start, _dt):
            with memoryview(inputs["te"]) as te_mv, memoryview(outputs["chi"]) as chi_out:
                if not chi_zero_copy_verified["ok"]:
                    self.assertEqual(_c_addr_from_writable_mv(chi_out), outputs["chi"].ptr_addr)
                    try:
                        import numpy as np  # optional check if installed

                        arr = np.asarray(inputs["te"])
                        self.assertEqual(arr.__array_interface__["data"][0], inputs["te"].ptr_addr)
                    except ImportError:
                        pass
                    chi_zero_copy_verified["ok"] = True
                closure_eval_into(te_mv, chi_out)

        def closure_eq(cand, _start, _dt):
            with memoryview(cand["te"]) as te_mv, memoryview(cand["chi"]) as chi_mv:
                chi_target = array.array("d", [0.0]) * n
                closure_eval_into(te_mv, chi_target)
                return {
                    "values": [chi_mv[i] - chi_target[i] for i in range(n)],
                    "scales": [1.0] * n,
                    "budgets": [1e-11] * n,
                }

        closure_node = tc.CoupledNode(
            name="turbulence_diffusivity_closure",
            inputs=[p_te],
            outputs=[p_chi],
            solve=closure_solve,
            equations=closure_eq,
            stage="constitutive",
        )

        te_old_init = [1500.0 - 1100.0 * (((i + 0.5) / n) ** 2) for i in range(n)]
        initial = {
            "te_old": te_old_init,
            "te": list(te_old_init),
            "chi": [1.5] * n,
        }

        result = tc.solve_coupled_jfnk(
            [transport_node, closure_node],
            [p_te_old],
            initial,
            start=0.0,
            dt=0.02,
            options=tc.JfnkOptions(max_iterations=32, tolerance=1e-10),
            check_reentrancy=True,
        )

        self.assertTrue(chi_zero_copy_verified["ok"])
        self.assertLessEqual(result["max_equation_budget_ratio"], 1.0)
        self.assertLess(result["interface_defect"], 1e-8)

        te_solved = result["values"]["te"]
        chi_solved = result["values"]["chi"]
        self.assertEqual(len(te_solved), n)
        self.assertGreater(te_solved[0], te_solved[-1])
        self.assertGreater(te_solved[-1], te_ped)
        self.assertTrue(all(c > 0.5 for c in chi_solved))

        per_cb_us = (result["elapsed_ns"] / max(1, result["callback_count"])) / 1000.0
        print(
            f"[benchmark] JFNK 1D transport+closure (N={n}): "
            f"iters={result['newton_iterations']}, callbacks={result['callback_count']}, "
            f"elapsed_ms={result['elapsed_ns'] / 1e6:.2f}, us/callback={per_cb_us:.2f}, "
            f"te_core={te_solved[0]:.2f} eV, budget_ratio={result['max_equation_budget_ratio']:.2e}"
        )

    def test_official_transport_jfnk_plugin_converges(self) -> None:
        from importlib import util as importlib_util
        from pathlib import Path

        plugin_path = (
            Path(__file__).resolve().parents[1]
            / "examples"
            / "plugins"
            / "transport_jfnk_py"
            / "transport_jfnk_plugin.py"
        )
        spec = importlib_util.spec_from_file_location("transport_jfnk_plugin", plugin_path)
        assert spec is not None and spec.loader is not None
        mod = importlib_util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        solved = mod.solve_transport_jfnk(n_grid=16, dt=0.02)
        self.assertLessEqual(solved["max_equation_budget_ratio"], 1.0)
        self.assertLess(solved["interface_defect"], 1e-8)
        self.assertGreater(solved["te_ev"][0], solved["te_ev"][-1])
        self.assertGreater(solved["te_ev"][-1], 200.0)


if __name__ == "__main__":
    unittest.main()
