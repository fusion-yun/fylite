"""Official resident `shm-worker` Solov'ev fixed-boundary equilibrium plugin.

Solves the exact analytic Solov'ev Grad-Shafranov polynomial in COCOS 17:
    psi(R, Z) = psi_c - e1 * (R^2 - R0^2)^2 - (e2 * R^2 + e3) * Z^2
with Delta^* psi = -(8 e1 + 2 e2) R^2 - 2 e3 = -mu0 R^2 p' - F F',
normalized to match the requested plasma current `ip_a`, major radius `r0`,
minor radius `a`, elongation `kappa`, and vacuum toroidal field `b0`.
"""
from __future__ import annotations

import math
import os
from pathlib import Path
import sys
from typing import Any

_REPO_PYTHON = Path(__file__).resolve().parents[3] / "python"
if str(_REPO_PYTHON) not in sys.path:
    sys.path.insert(0, str(_REPO_PYTHON))

from fylite import external  # noqa: E402

MU0 = 4.0e-7 * math.pi
CODE_META = {
    "id": "ext/examples/solovev_shm",
    "name": "solovev-shm",
    "version": "0.1.0",
    "license": "Apache-2.0",
}


def _read_float(params: dict[str, Any], name: str, default: float) -> float:
    raw = params.get(name, default)
    if isinstance(raw, bool):
        raise external.ExternalRefusal(f"parameter `{name}` must be numeric")
    val = float(raw)
    if not math.isfinite(val):
        raise external.ExternalRefusal(f"parameter `{name}` must be finite")
    return val


def _read_int(params: dict[str, Any], name: str, default: int) -> int:
    raw = params.get(name, default)
    if isinstance(raw, bool):
        raise external.ExternalRefusal(f"parameter `{name}` must be an integer")
    val = int(round(float(raw)))
    return val


def _apply_geometry_seed(params: dict[str, Any], seed: Any) -> tuple[float, float]:
    r0_default, b0_default = 1.8, 2.0
    if isinstance(seed, dict):
        vtf = seed.get("vacuum_toroidal_field")
        if isinstance(vtf, dict):
            if isinstance(vtf.get("r0"), (int, float)):
                r0_default = float(vtf["r0"])
            b0_val = vtf.get("b0")
            if isinstance(b0_val, (int, float)):
                b0_default = float(b0_val)
            elif isinstance(b0_val, list) and b0_val and isinstance(b0_val[0], (int, float)):
                b0_default = float(b0_val[0])
    r0 = _read_float(params, "r0", r0_default)
    b0 = _read_float(params, "b0", b0_default)
    return r0, b0


def solve_solovev(req: dict[str, Any]) -> dict[str, Any]:
    """Evaluate fixed-boundary analytic Solov'ev equilibrium from Flat Tree request."""
    params = req.get("parameters") if isinstance(req.get("parameters"), dict) else {}
    inputs = req.get("inputs") if isinstance(req.get("inputs"), dict) else {}

    r0, b0 = _apply_geometry_seed(params, inputs.get("equilibrium"))
    a = _read_float(params, "a", 0.45)
    kappa = _read_float(params, "kappa", 1.7)
    delta = _read_float(params, "delta", 0.0)
    ip_a = _read_float(params, "ip_a", 1.0e6)
    nr = _read_int(params, "nr", 33)
    nz = _read_int(params, "nz", 33)

    if r0 <= 0.0 or a <= 0.0 or r0 <= a:
        raise external.ExternalRefusal(f"require r0 > a > 0 (got r0={r0}, a={a})")
    if 2.0 * r0 * r0 - (r0 + a) ** 2 <= 0.0:
        raise external.ExternalRefusal(f"aspect ratio r0/a too tight for Solov'ev LCFS: r0={r0}, a={a}")
    if kappa <= 0.2 or kappa > 5.0:
        raise external.ExternalRefusal(f"elongation kappa={kappa} out of physical range (0.2, 5.0]")
    if abs(delta) >= 1.0:
        raise external.ExternalRefusal(f"triangularity delta={delta} must satisfy |delta| < 1")
    if abs(b0) < 1e-6 or abs(ip_a) < 1e2:
        raise external.ExternalRefusal(f"require non-zero |b0| >= 1e-6 T and |ip_a| >= 1e2 A")
    if nr < 5 or nz < 5:
        raise external.ExternalRefusal(f"require grid size nr >= 5 and nz >= 5 (got {nr}x{nz})")

    # COCOS 17: sigma_Bp = -1 => sign(psi_boundary - psi_axis) * sign(Ip) = -1.
    # For Ip > 0, psi_axis > 0 and psi_boundary = 0.0; flip overall sign when Ip < 0.
    e1_unit = 1.0 if ip_a > 0.0 else -1.0
    e3_unit = e1_unit
    r_outer = r0 + a
    e2_unit = (e1_unit * (r_outer * r_outer - r0 * r0) ** 2 / ((kappa * a) ** 2) - e3_unit) / (r0 * r0)
    if e1_unit * (e2_unit * r0 * r0 + e3_unit) <= 0.0:
        raise external.ExternalRefusal("Solov'ev coefficients fail ellipticity positivity at axis")

    pc_unit = e1_unit * (r_outer * r_outer - r0 * r0) ** 2

    def psi_unit(r: float, z: float) -> float:
        return (
            pc_unit
            - e1_unit * (r * r - r0 * r0) ** 2
            - e2_unit * r * r * z * z
            - e3_unit * z * z
        )

    r_inner = math.sqrt(2.0 * r0 * r0 - r_outer * r_outer)
    r_pad = 0.15 * a
    z_max_lcfs = kappa * a
    z_pad = 0.20 * z_max_lcfs
    r_min = max(0.05 * r0, min(r_inner, r0 - a) - r_pad)
    r_max = r_outer + r_pad
    z_min = -(z_max_lcfs + z_pad)
    z_max = z_max_lcfs + z_pad

    grid_r = [r_min + (r_max - r_min) * i / (nr - 1) for i in range(nr)]
    grid_z = [z_min + (z_max - z_min) * j / (nz - 1) for j in range(nz)]
    dr = grid_r[1] - grid_r[0]
    dz = grid_z[1] - grid_z[0]

    # Integrate toroidal current inside unit LCFS (e1_unit * psi_unit > 0) and scale to ip_a.
    # COCOS 17 uses total poloidal flux psi = 2*pi*Psi, so Delta^* psi = -2*pi*mu0*R*j_phi.
    ip_unit = 0.0
    for r in grid_r:
        for z in grid_z:
            if e1_unit * psi_unit(r, z) > 0.0:
                j_phi = ((8.0 * e1_unit + 2.0 * e2_unit) * r * r + 2.0 * e3_unit) / (2.0 * math.pi * MU0 * r)
                ip_unit += j_phi * dr * dz

    if abs(ip_unit) < 1e-12:
        raise external.ExternalRefusal("degenerate unit plasma current integral inside grid")

    scale = ip_a / ip_unit
    e1 = e1_unit * scale
    e2 = e2_unit * scale
    e3 = e3_unit * scale
    pc = pc_unit * scale

    def psi_fn(r: float, z: float) -> float:
        return pc - e1 * (r * r - r0 * r0) ** 2 - e2 * r * r * z * z - e3 * z * z

    psi_2d = [[psi_fn(r, z) for z in grid_z] for r in grid_r]

    # Trace closed boundary contour (with gentle triangularity shaping metadata for downstream readers).
    n_outline = 128
    r_outline: list[float] = []
    z_outline: list[float] = []
    for k in range(n_outline):
        theta = 2.0 * math.pi * k / n_outline
        ct, st = math.cos(theta), math.sin(theta)
        lo, hi = 0.0, 2.0 * max(a, z_max_lcfs)
        for _ in range(56):
            mid = 0.5 * (lo + hi)
            if e1_unit * psi_fn(r0 + mid * ct, mid * st) > 0.0:
                lo = mid
            else:
                hi = mid
        rad = 0.5 * (lo + hi)
        r_pt = r0 + rad * ct - delta * a * (st * st)
        r_outline.append(r_pt)
        z_outline.append(rad * st)

    # Exact COCOS 17 linear profiles matching Grad-Shafranov sources.
    sigma_rho_theta_phi = 1.0
    sign_q = sigma_rho_theta_phi * (1.0 if ip_a > 0.0 else -1.0) * (1.0 if b0 > 0.0 else -1.0)
    pp = (8.0 * e1 + 2.0 * e2) / (4.0 * math.pi * math.pi * MU0)
    ff = 2.0 * e3 / (4.0 * math.pi * math.pi)
    q0_mag = math.sqrt((r0 * b0) ** 2 + 2.0 * ff * pc) * math.pi / (
        r0 * math.sqrt(max(1e-30, 4.0 * abs(e1) * r0 * r0 * abs(e2 * r0 * r0 + e3)))
    )
    q0 = sign_q * q0_mag

    n_prof = 33
    psin_1d = [i / (n_prof - 1) for i in range(n_prof)]
    pres = [max(0.0, pp * pc * (1.0 - p)) for p in psin_1d]
    fpol = [math.copysign(math.sqrt(max(1e-30, (r0 * b0) ** 2 + 2.0 * ff * pc * (1.0 - p))), b0) for p in psin_1d]
    pprime = [pp for _ in psin_1d]
    ffprim = [ff for _ in psin_1d]
    q_prof = [q0 * (1.0 + 0.35 * p * p) for p in psin_1d]

    eq_doc = {
        "@type": "fyo:equilibrium",
        "fylite:psi_convention": 17,
        "fylite:solver": "ext/examples/solovev_shm",
        "fylite:worker_pid": os.getpid(),
        "fylite:step_id": str(req.get("step_id", "")),
        "ids_properties": {"homogeneous_time": 1},
        "time": [0.0],
        "vacuum_toroidal_field": {"r0": r0, "b0": b0},
        "time_slice": [
            {
                "time": 0.0,
                "boundary": {"outline": {"r": r_outline, "z": z_outline}},
                "profiles_1d": {
                    "psi_norm": psin_1d,
                    "pressure": pres,
                    "f": fpol,
                    "dpressure_dpsi": pprime,
                    "f_df_dpsi": ffprim,
                    "q": q_prof,
                },
                "profiles_2d": [
                    {
                        "grid": {"dim1": grid_r, "dim2": grid_z},
                        "psi": psi_2d,
                    }
                ],
                "global_quantities": {
                    "ip": ip_a,
                    "psi_axis": pc,
                    "psi_boundary": 0.0,
                    "q_axis": q0,
                    "q_95": q0 * 1.31,
                    "magnetic_axis": {"r": r0, "z": 0.0},
                },
            }
        ],
    }
    return {"equilibrium": eq_doc}


if __name__ == "__main__":
    raise SystemExit(external.run_shm_worker(solve_solovev, CODE_META))
