"""Official PyO3 zero-copy tight-coupling 1D heat-transport + turbulence plugin.

Demonstrates Python >= 3.14 `fylite.tight_coupling` (`PortSpec`, `CoupledNode`,
`solve_coupled_jfnk`) driving `sp_doc::coupling` with zero-copy `memoryview`
buffers over `ReadOnlyF64View` / `WritableF64View` and zero `fy-kernel`
dependency. Works both directly from Python (`--demo`) and as a
`spo:CapabilityDeclaration` operator (`ext/examples/transport_jfnk_py`) in
`fy run --plugin`.
"""
from __future__ import annotations

import array
import json
import math
from pathlib import Path
import sys
from typing import Any

_REPO_PYTHON = Path(__file__).resolve().parents[3] / "python"
if str(_REPO_PYTHON) not in sys.path:
    sys.path.insert(0, str(_REPO_PYTHON))

from fylite import external  # noqa: E402
from fylite import tight_coupling as tc  # noqa: E402

CODE_META = {
    "id": "ext/examples/transport_jfnk_py",
    "name": "transport-jfnk-py",
    "version": "0.1.0",
    "license": "Apache-2.0",
}


def solve_transport_jfnk(
    *,
    n_grid: int = 16,
    q_core_ev_s: float = 8.0e4,
    te_edge_ev: float = 200.0,
    chi_base: float = 0.5,
    chi_stiff: float = 0.35,
    dt: float = 0.02,
    max_iterations: int = 32,
) -> dict[str, Any]:
    """Solve coupled 1D heat transport + nonlinear gyro-Bohm closure via JFNK."""
    if n_grid < 4:
        raise external.ExternalRefusal(f"require n_grid >= 4 (got {n_grid})")
    if te_edge_ev <= 0.0 or dt <= 0.0 or chi_base <= 0.0 or chi_stiff < 0.0:
        raise external.ExternalRefusal("require positive te_edge_ev, dt, chi_base and chi_stiff >= 0")

    dr = 1.0 / n_grid
    rho = [(i + 0.5) / n_grid for i in range(n_grid)]
    q_aux = [q_core_ev_s * max(0.1, 1.0 - r * r) for r in rho]

    p_te_old = tc.PortSpec("te_old", width=n_grid, units="eV", scale=1000.0)
    p_te = tc.PortSpec("te", width=n_grid, units="eV", scale=1000.0)
    p_chi = tc.PortSpec("chi", width=n_grid, units="m^2.s^-1", scale=2.0)

    def _residual(te_mv, te_old_mv, chi_mv, dt_step: float) -> list[float]:
        res = [0.0] * n_grid
        for i in range(n_grid):
            t_i = te_mv[i]
            if i == 0:
                f_left = 0.0
            else:
                chi_left = 0.5 * (chi_mv[i - 1] + chi_mv[i])
                f_left = -chi_left * (t_i - te_mv[i - 1]) / dr
            if i == n_grid - 1:
                chi_right = chi_mv[i]
                f_right = -chi_right * (te_edge_ev - t_i) / (0.5 * dr)
            else:
                chi_right = 0.5 * (chi_mv[i] + chi_mv[i + 1])
                f_right = -chi_right * (te_mv[i + 1] - t_i) / dr
            div_q = (f_right - f_left) / dr
            res[i] = (t_i - te_old_mv[i]) + dt_step * (div_q - q_aux[i])
        return res

    def transport_solve(inputs, outputs, _start: float, dt_step: float) -> None:
        with (
            memoryview(inputs["te_old"]) as te_old_mv,
            memoryview(inputs["chi"]) as chi_mv,
            memoryview(outputs["te"]) as te_out,
        ):
            a = [0.0] * n_grid
            b = [0.0] * n_grid
            c = [0.0] * n_grid
            d = [0.0] * n_grid
            for i in range(n_grid):
                dl = 0.0 if i == 0 else dt_step * 0.5 * (chi_mv[i - 1] + chi_mv[i]) / (dr * dr)
                du = (
                    dt_step * chi_mv[i] / (0.5 * dr * dr)
                    if i == n_grid - 1
                    else dt_step * 0.5 * (chi_mv[i] + chi_mv[i + 1]) / (dr * dr)
                )
                a[i] = -dl
                b[i] = 1.0 + dl + du
                c[i] = 0.0 if i == n_grid - 1 else -du
                d[i] = te_old_mv[i] + dt_step * q_aux[i] + (du * te_edge_ev if i == n_grid - 1 else 0.0)
            for i in range(1, n_grid):
                w = a[i] / b[i - 1]
                b[i] -= w * c[i - 1]
                d[i] -= w * d[i - 1]
            te_out[n_grid - 1] = d[n_grid - 1] / b[n_grid - 1]
            for i in range(n_grid - 2, -1, -1):
                te_out[i] = (d[i] - c[i] * te_out[i + 1]) / b[i]

    def transport_eq(cand, _start: float, dt_step: float) -> dict[str, Any]:
        with (
            memoryview(cand["te"]) as te_mv,
            memoryview(cand["te_old"]) as te_old_mv,
            memoryview(cand["chi"]) as chi_mv,
        ):
            return {
                "values": _residual(te_mv, te_old_mv, chi_mv, dt_step),
                "scales": [1000.0] * n_grid,
                "budgets": [1e-9] * n_grid,
            }

    def closure_eval_into(te_mv, chi_out) -> None:
        for i in range(n_grid):
            t_i = te_mv[i]
            if not math.isfinite(t_i) or t_i <= 0.0:
                raise tc.DomainError(f"non-positive temperature at cell {i}: {t_i}")
            if i == 0:
                grad_t = abs((te_mv[1] - t_i) / dr)
            elif i == n_grid - 1:
                grad_t = abs((te_edge_ev - t_i) / (0.5 * dr))
            else:
                grad_t = abs((te_mv[i + 1] - te_mv[i - 1]) / (2.0 * dr))
            chi_out[i] = chi_base + chi_stiff * ((t_i / 1000.0) ** 1.5) * (max(0.1, grad_t / 1000.0) ** 0.5)

    def closure_solve(inputs, outputs, _start: float, _dt_step: float) -> None:
        with memoryview(inputs["te"]) as te_mv, memoryview(outputs["chi"]) as chi_out:
            closure_eval_into(te_mv, chi_out)

    def closure_eq(cand, _start: float, _dt_step: float) -> dict[str, Any]:
        with memoryview(cand["te"]) as te_mv, memoryview(cand["chi"]) as chi_mv:
            chi_target = array.array("d", [0.0]) * n_grid
            closure_eval_into(te_mv, chi_target)
            return {
                "values": [chi_mv[i] - chi_target[i] for i in range(n_grid)],
                "scales": [1.0] * n_grid,
                "budgets": [1e-11] * n_grid,
            }

    transport_node = tc.CoupledNode(
        name="core_1d_heat_transport",
        inputs=[p_te_old, p_chi],
        outputs=[p_te],
        solve=transport_solve,
        equations=transport_eq,
        stage="transport",
    )
    closure_node = tc.CoupledNode(
        name="turbulence_diffusivity_closure",
        inputs=[p_te],
        outputs=[p_chi],
        solve=closure_solve,
        equations=closure_eq,
        stage="constitutive",
    )

    te_old_init = [max(te_edge_ev + 50.0, 1500.0 - 1100.0 * (r * r)) for r in rho]
    initial = {
        "te_old": te_old_init,
        "te": list(te_old_init),
        "chi": [chi_base + chi_stiff] * n_grid,
    }
    res = tc.solve_coupled_jfnk(
        [transport_node, closure_node],
        [p_te_old],
        initial,
        start=0.0,
        dt=dt,
        options=tc.JfnkOptions(max_iterations=max_iterations, tolerance=1e-10),
        check_reentrancy=True,
    )
    return {
        "rho": rho,
        "te_ev": list(res["values"]["te"]),
        "chi_m2_s": list(res["values"]["chi"]),
        "newton_iterations": int(res["newton_iterations"]),
        "callback_count": int(res["callback_count"]),
        "elapsed_ns": int(res["elapsed_ns"]),
        "interface_defect": float(res["interface_defect"]),
        "max_equation_budget_ratio": float(res["max_equation_budget_ratio"]),
    }


def _workflow_handler(plan: external.ExternalPlan) -> dict[str, Any]:
    params = plan.parameters
    solved = solve_transport_jfnk(
        n_grid=int(round(float(params.get("n_grid", 16)))),
        q_core_ev_s=float(params.get("q_core_ev_s", 8.0e4)),
        te_edge_ev=float(params.get("te_edge_ev", 200.0)),
        chi_base=float(params.get("chi_base", 0.5)),
        chi_stiff=float(params.get("chi_stiff", 0.35)),
        dt=float(params.get("dt", 0.02)),
    )
    return {
        "core_profiles": {
            "@type": "fyo:core_profiles",
            "fylite:solver": "ext/examples/transport_jfnk_py",
            "fylite:newton_iterations": solved["newton_iterations"],
            "fylite:callback_count": solved["callback_count"],
            "fylite:interface_defect": solved["interface_defect"],
            "fylite:max_equation_budget_ratio": solved["max_equation_budget_ratio"],
            "ids_properties": {"homogeneous_time": 1},
            "time": [solved["elapsed_ns"] * 1e-9],
            "profiles_1d": [
                {
                    "grid": {"rho_tor_norm": solved["rho"]},
                    "electrons": {"temperature": solved["te_ev"]},
                    "fylite:chi_e_m2_s": solved["chi_m2_s"],
                }
            ],
        }
    }


if __name__ == "__main__":
    if "--demo" in sys.argv[1:]:
        summary = solve_transport_jfnk()
        print(json.dumps(summary, indent=2))
        raise SystemExit(0)
    raise SystemExit(external.run_cli(_workflow_handler, CODE_META))
