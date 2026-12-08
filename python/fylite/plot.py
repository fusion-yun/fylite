"""Optional Matplotlib quick-plotting helpers for FYO (IMAS DD 4.1.1) and UQ results."""
from __future__ import annotations

from collections.abc import Sequence
import math
import os
from pathlib import Path
from typing import Any

__all__ = [
    "plot_equilibrium",
    "plot_posterior_band",
    "plot_radial_profiles",
    "plot_timeseries",
]

_DEFAULT_RADIAL_PRIORITIES: tuple[str, ...] = (
    "profiles_1d/electrons/temperature",
    "profiles_1d/t_i_average",
    "profiles_1d/electrons/density",
    "profiles_1d/q",
    "profiles_1d/j_phi",
    "time_slice/profiles_1d/q",
    "time_slice/profiles_1d/pressure",
    "time_slice/profiles_1d/f",
)

_RADIAL_ALIASES: dict[str, tuple[str, ...]] = {
    "te": ("profiles_1d/electrons/temperature",),
    "t_e": ("profiles_1d/electrons/temperature",),
    "ti": ("profiles_1d/t_i_average",),
    "t_i": ("profiles_1d/t_i_average",),
    "ne": ("profiles_1d/electrons/density",),
    "n_e": ("profiles_1d/electrons/density",),
    "q": ("profiles_1d/q", "time_slice/profiles_1d/q"),
    "j_phi": ("profiles_1d/j_phi",),
    "pressure": ("time_slice/profiles_1d/pressure",),
    "f": ("time_slice/profiles_1d/f",),
}

_SUMMARY_ALIASES: dict[str, tuple[str, ...]] = {
    "ip": ("global_quantities/ip/value", "time_slice/global_quantities/ip"),
    "energy_thermal": ("global_quantities/energy_thermal/value",),
    "li_3": ("global_quantities/li_3/value", "time_slice/global_quantities/li_3"),
    "q_95": ("global_quantities/q_95/value", "time_slice/global_quantities/q_95"),
    "power_radiated": ("global_quantities/power_radiated/value",),
    "greenwald_fraction": ("global_quantities/greenwald_fraction/value",),
}

_LABELS: dict[str, tuple[str, str]] = {
    "profiles_1d/electrons/temperature": (r"$T_e$", "eV"),
    "profiles_1d/t_i_average": (r"$\langle T_i \rangle$", "eV"),
    "profiles_1d/electrons/density": (r"$n_e$", r"$\mathrm{m}^{-3}$"),
    "profiles_1d/q": ("q", ""),
    "profiles_1d/j_phi": (r"$j_\phi$", r"$\mathrm{A\cdot m}^{-2}$"),
    "profiles_1d/j_bootstrap": (r"$j_{\mathrm{bs}}$", r"$\mathrm{A\cdot m}^{-2}$"),
    "profiles_1d/j_non_inductive": (r"$j_{\mathrm{ni}}$", r"$\mathrm{A\cdot m}^{-2}$"),
    "time_slice/profiles_1d/q": ("q", ""),
    "time_slice/profiles_1d/pressure": ("p", "Pa"),
    "time_slice/profiles_1d/f": (r"$F = R B_\phi$", r"$\mathrm{T\cdot m}$"),
    "time_slice/profiles_1d/psi": (r"$\psi$", "Wb"),
    "time_slice/profiles_2d/psi": (r"$\psi$", "Wb"),
    "global_quantities/ip/value": (r"$I_p$", "A"),
    "global_quantities/energy_thermal/value": (r"$W_{\mathrm{th}}$", "J"),
    "global_quantities/li_3/value": (r"$\ell_i(3)$", ""),
    "global_quantities/q_95/value": (r"$q_{95}$", ""),
    "global_quantities/power_radiated/value": (r"$P_{\mathrm{rad}}$", "W"),
    "global_quantities/greenwald_fraction/value": (r"$f_{\mathrm{GW}}$", ""),
    "time_slice/global_quantities/ip": (r"$I_p$", "A"),
    "time_slice/global_quantities/li_3": (r"$\ell_i(3)$", ""),
    "time_slice/global_quantities/q_95": (r"$q_{95}$", ""),
    "coil/current/data": (r"$I_{\mathrm{coil}}$", "A"),
    "coil/voltage/data": (r"$V_{\mathrm{coil}}$", "V"),
}


def _require_plot_deps() -> tuple[Any, Any]:
    """Lazily import NumPy and Matplotlib pyplot, guiding users to ``fylite[plot]``."""
    try:
        import matplotlib.pyplot as plt  # type: ignore[import-not-found]
        import numpy as np  # type: ignore[import-not-found]
    except ImportError as exc:
        raise ImportError(
            "Optional dependencies 'matplotlib' and 'numpy' are required for "
            "fylite.plot. Install them with: pip install 'fylite[plot]'"
        ) from exc
    return np, plt


def _is_dataset(obj: Any) -> bool:
    return hasattr(obj, "data_vars") and hasattr(obj, "coords")


def _is_fyresult(obj: Any) -> bool:
    return hasattr(obj, "ids") and hasattr(obj, "outputs")


def _is_number(val: Any) -> bool:
    return isinstance(val, (int, float)) and not isinstance(val, bool)


def _to_float_array(seq: Any, np: Any) -> Any:
    if isinstance(seq, list):
        return np.asarray([np.nan if v is None else float(v) for v in seq], dtype=float)
    return np.asarray(seq, dtype=float)


def _format_label(name: str, attrs: dict[str, Any] | None = None) -> str:
    if name in _LABELS:
        lbl, unit = _LABELS[name]
        return f"{lbl} [{unit}]" if unit else lbl
    if attrs:
        ln = attrs.get("long_name") or name
        u = attrs.get("units")
        if u and u != "1":
            return f"{ln} [{u}]"
        return str(ln)
    return name


def _resolve_time_indices(
    time_arr: Any,
    *,
    time_index: int | Sequence[int],
    time: float | Sequence[float] | None,
    np: Any,
) -> list[int]:
    n_t = len(time_arr) if time_arr is not None else 0
    if n_t == 0:
        return [0]
    if time is not None:
        targets = [float(time)] if _is_number(time) else [float(t) for t in time]
        t_vec = np.asarray(time_arr, dtype=float)
        return [int(np.argmin(np.abs(t_vec - tgt))) for tgt in targets]
    if isinstance(time_index, int):
        idx = time_index if time_index >= 0 else n_t + time_index
        if idx < 0 or idx >= n_t:
            raise IndexError(f"time_index {time_index} out of range for length {n_t}")
        return [idx]
    indices: list[int] = []
    for raw in time_index:
        idx = raw if raw >= 0 else n_t + raw
        if idx < 0 or idx >= n_t:
            raise IndexError(f"time_index {raw} out of range for length {n_t}")
        indices.append(idx)
    return indices or [0]


def _maybe_save(fig: Any, save_path: str | os.PathLike[str] | None) -> None:
    if save_path is not None:
        out = Path(save_path)
        out.parent.mkdir(parents=True, exist_ok=True)
        fig.savefig(out, dpi=150, bbox_inches="tight")


def _ensure_axes_grid(
    plt: Any,
    n_panels: int,
    ncols: int,
    axes: Any,
    *,
    panel_size: tuple[float, float] = (5.4, 3.6),
) -> tuple[Any, list[Any]]:
    n_panels = max(1, n_panels)
    if axes is not None:
        arr = list(axes.flat) if hasattr(axes, "flat") else (list(axes) if isinstance(axes, (list, tuple)) else [axes])
        return arr[0].figure, arr
    cols = min(max(1, ncols), n_panels)
    rows = math.ceil(n_panels / cols)
    fig, raw_axes = plt.subplots(
        rows,
        cols,
        figsize=(panel_size[0] * cols, panel_size[1] * rows),
        squeeze=False,
    )
    flat = list(raw_axes.flat)
    for ax in flat[n_panels:]:
        ax.set_visible(False)
    return fig, flat


def _resolve_source_doc_or_ds(
    source: Any, ids_name: str
) -> tuple[Any | None, dict[str, Any] | None]:
    if _is_dataset(source):
        return source, None
    if _is_fyresult(source):
        if ids_name in source.outputs:
            return None, source.ids(ids_name)
        raise KeyError(
            f"IDS {ids_name!r} not in FyResult.outputs (available: {source.ids_names})"
        )
    if isinstance(source, dict):
        return None, source
    raise TypeError(f"Unsupported plot input type {type(source).__name__!r}")


def _resolve_ds_var(
    ds: Any,
    query: str,
    aliases: dict[str, tuple[str, ...]] | None = None,
) -> str | None:
    if query in ds.data_vars:
        return query
    if aliases and query in aliases:
        for cand in aliases[query]:
            if cand in ds.data_vars:
                return cand
    matches = [k for k in ds.data_vars if k.endswith(f"/{query}") or k == query]
    return matches[0] if matches else None


def _get_var_uncertainty_from_ds(
    ds: Any, var_name: str, np: Any, sel_kwargs: dict[str, Any] | None = None
) -> tuple[Any | None, Any | None]:
    """Return absolute ``(lower, upper)`` bounds from DS error or std fields."""
    base_da = ds[var_name]
    if sel_kwargs:
        base_da = base_da.isel(**sel_kwargs)
    vals = np.asarray(base_da.values, dtype=float)

    up_key = f"{var_name}_error_upper"
    lo_key = f"{var_name}_error_lower"
    if up_key in ds.data_vars:
        up_da = ds[up_key].isel(**sel_kwargs) if sel_kwargs else ds[up_key]
        err_up = np.abs(np.asarray(up_da.values, dtype=float))
        if lo_key in ds.data_vars:
            lo_da = ds[lo_key].isel(**sel_kwargs) if sel_kwargs else ds[lo_key]
            err_lo = np.abs(np.asarray(lo_da.values, dtype=float))
        else:
            err_lo = err_up
        return vals - err_lo, vals + err_up

    std_key = f"{var_name}_std"
    if std_key in ds.data_vars:
        std_da = ds[std_key].isel(**sel_kwargs) if sel_kwargs else ds[std_key]
        sd = np.abs(np.asarray(std_da.values, dtype=float))
        return vals - sd, vals + sd

    return None, None


def _walk_dict(doc: dict[str, Any], path: str) -> Any:
    cur: Any = doc
    for seg in [s for s in path.split("/") if s]:
        if isinstance(cur, dict) and seg in cur:
            cur = cur[seg]
        else:
            return None
    return cur


def _extract_time_from_doc(doc: dict[str, Any], np: Any, slice_key: str | None = None) -> Any:
    top_time = doc.get("time")
    if isinstance(top_time, list) and top_time:
        return _to_float_array(top_time, np)
    if slice_key and isinstance(doc.get(slice_key), list) and doc[slice_key]:
        return np.asarray(
            [
                float(sl.get("time", i)) if isinstance(sl, dict) and _is_number(sl.get("time")) else float(i)
                for i, sl in enumerate(doc[slice_key])
            ],
            dtype=float,
        )
    return np.asarray([0.0], dtype=float)


def _extract_2d_psi_from_doc(ts: dict[str, Any], np: Any) -> tuple[Any, Any, Any] | None:
    p2d_list = ts.get("profiles_2d")
    if not isinstance(p2d_list, list) or not p2d_list or not isinstance(p2d_list[0], dict):
        return None
    p2d = p2d_list[0]
    grid = p2d.get("grid")
    if not isinstance(grid, dict):
        return None
    dim1, dim2 = grid.get("dim1"), grid.get("dim2")
    psi_raw = p2d.get("psi")
    if not isinstance(dim1, list) or not isinstance(dim2, list) or not isinstance(psi_raw, list) or not psi_raw:
        return None
    r = _to_float_array(dim1, np)
    z = _to_float_array(dim2, np)
    if isinstance(psi_raw[0], list):
        psi_2d = np.asarray(
            [[np.nan if v is None else float(v) for v in row] for row in psi_raw],
            dtype=float,
        )
    elif len(psi_raw) == len(r) * len(z):
        psi_2d = _to_float_array(psi_raw, np).reshape((len(r), len(z)))
    else:
        return None
    return r, z, psi_2d


def plot_equilibrium(
    source: Any,
    *,
    time_index: int = -1,
    time: float | None = None,
    levels: int | Sequence[float] = 20,
    filled: bool = True,
    show_boundary: bool = True,
    show_axis: bool = True,
    show_xpoints: bool = True,
    show_q_profile: bool = False,
    ax: Any = None,
    cmap: str = "viridis",
    title: str | None = None,
    save_path: str | os.PathLike[str] | None = None,
    **contour_kwargs: Any,
) -> tuple[Any, Any]:
    """Plot 2D FYO equilibrium poloidal flux ``psi(R, Z)``, LCFS boundary, axis, and X/strike points.

    Gracefully degrades to boundary/axis/X-point plotting if ``profiles_2d`` is not present
    (e.g., 1.5D transport evolution runs). Accepts a ``FyResult``, ``xarray.Dataset``, or raw
    ``fyo:equilibrium`` dictionary.
    """
    np, plt = _require_plot_deps()
    ds, doc = _resolve_source_doc_or_ds(source, "equilibrium")

    # Resolve time axis & selected slice index
    if ds is not None:
        t_arr = np.asarray(ds.coords["time"].values, dtype=float) if "time" in ds.coords else None
        t_idx = _resolve_time_indices(t_arr, time_index=time_index, time=time, np=np)[0]
        t_val = float(t_arr[t_idx]) if t_arr is not None and len(t_arr) > t_idx else None

        def _slice_da(var_name: str) -> Any | None:
            if var_name not in ds.data_vars:
                return None
            da = ds[var_name]
            if "time" in da.dims:
                da = da.isel(time=t_idx)
            if "profiles_2d" in da.dims:
                da = da.isel(profiles_2d=0)
            return da

        psi_da = _slice_da("time_slice/profiles_2d/psi")
        r_2d = z_2d = psi_2d = None
        if psi_da is not None:
            psi_2d = np.asarray(psi_da.values, dtype=float)
            if "r" in psi_da.coords and "z" in psi_da.coords:
                r_2d = np.asarray(psi_da.coords["r"].values, dtype=float)
                z_2d = np.asarray(psi_da.coords["z"].values, dtype=float)
            elif "time_slice/profiles_2d/grid/dim1" in ds.coords and "time_slice/profiles_2d/grid/dim2" in ds.coords:
                r_2d = np.asarray(ds.coords["time_slice/profiles_2d/grid/dim1"].isel(time=t_idx).values, dtype=float)
                z_2d = np.asarray(ds.coords["time_slice/profiles_2d/grid/dim2"].isel(time=t_idx).values, dtype=float)

        br_da = _slice_da("time_slice/boundary/outline/r")
        bz_da = _slice_da("time_slice/boundary/outline/z")
        bound_r = np.asarray(br_da.values, dtype=float) if br_da is not None else None
        bound_z = np.asarray(bz_da.values, dtype=float) if bz_da is not None else None

        ar_da = _slice_da("time_slice/global_quantities/magnetic_axis/r")
        az_da = _slice_da("time_slice/global_quantities/magnetic_axis/z")
        axis_r = float(ar_da.values) if ar_da is not None else None
        axis_z = float(az_da.values) if az_da is not None else None

        xr_da = _slice_da("time_slice/boundary/x_point/r")
        xz_da = _slice_da("time_slice/boundary/x_point/z")
        xp_r = np.asarray(xr_da.values, dtype=float) if xr_da is not None else None
        xp_z = np.asarray(xz_da.values, dtype=float) if xz_da is not None else None

        sr_da = _slice_da("time_slice/boundary/strike_point/r")
        sz_da = _slice_da("time_slice/boundary/strike_point/z")
        sp_r = np.asarray(sr_da.values, dtype=float) if sr_da is not None else None
        sp_z = np.asarray(sz_da.values, dtype=float) if sz_da is not None else None

        q_da = _slice_da("time_slice/profiles_1d/q")
        q_vals = np.asarray(q_da.values, dtype=float) if q_da is not None else None
        q_x = None
        q_xlabel = r"$\rho_{\mathrm{tor,norm}}$"
        if q_da is not None:
            for dim_cand in q_da.dims:
                if dim_cand in q_da.coords:
                    q_x = np.asarray(q_da.coords[dim_cand].values, dtype=float)
                    if "psi" in dim_cand:
                        q_xlabel = r"$\psi_N$"
                    break
            if q_x is None:
                q_psi_da = _slice_da("time_slice/profiles_1d/fylite:q_psi_norm")
                if q_psi_da is not None and q_vals is not None and len(q_psi_da.values) == len(q_vals):
                    q_x = np.asarray(q_psi_da.values, dtype=float)
                    q_xlabel = r"$\psi_N$"
            if q_x is None and q_vals is not None:
                q_x = np.linspace(0.0, 1.0, len(q_vals))
    else:
        assert doc is not None
        slices = [s for s in (doc.get("time_slice") or []) if isinstance(s, dict)]
        if not slices:
            raise ValueError("Equilibrium document contains no `time_slice` entries")
        t_arr = _extract_time_from_doc(doc, np, slice_key="time_slice")
        t_idx = _resolve_time_indices(t_arr, time_index=time_index, time=time, np=np)[0]
        t_val = float(t_arr[t_idx]) if t_idx < len(t_arr) else None
        ts = slices[t_idx]

        p2d_res = _extract_2d_psi_from_doc(ts, np)
        r_2d, z_2d, psi_2d = p2d_res if p2d_res is not None else (None, None, None)

        outline = (ts.get("boundary") or {}).get("outline") or {}
        bound_r = _to_float_array(outline["r"], np) if isinstance(outline.get("r"), list) else None
        bound_z = _to_float_array(outline["z"], np) if isinstance(outline.get("z"), list) else None

        mag_axis = (ts.get("global_quantities") or {}).get("magnetic_axis") or {}
        axis_r = float(mag_axis["r"]) if _is_number(mag_axis.get("r")) else None
        axis_z = float(mag_axis["z"]) if _is_number(mag_axis.get("z")) else None

        xpts = (ts.get("boundary") or {}).get("x_point") or []
        xp_r = np.asarray([float(p["r"]) for p in xpts if isinstance(p, dict) and _is_number(p.get("r"))], dtype=float) if xpts else None
        xp_z = np.asarray([float(p["z"]) for p in xpts if isinstance(p, dict) and _is_number(p.get("z"))], dtype=float) if xpts else None

        spts = (ts.get("boundary") or {}).get("strike_point") or []
        sp_r = np.asarray([float(p["r"]) for p in spts if isinstance(p, dict) and _is_number(p.get("r"))], dtype=float) if spts else None
        sp_z = np.asarray([float(p["z"]) for p in spts if isinstance(p, dict) and _is_number(p.get("z"))], dtype=float) if spts else None

        p1d = ts.get("profiles_1d") or {}
        q_vals = _to_float_array(p1d["q"], np) if isinstance(p1d.get("q"), list) else None
        q_x = None
        q_xlabel = r"$\rho_{\mathrm{tor,norm}}$"
        for gk in ("rho_tor_norm", "fylite:q_psi_norm", "psi_norm", "rho_tor"):
            if isinstance(p1d.get(gk), list) and q_vals is not None and len(p1d[gk]) == len(q_vals):
                q_x = _to_float_array(p1d[gk], np)
                if "psi" in gk:
                    q_xlabel = r"$\psi_N$"
                break
        if q_x is None and q_vals is not None:
            q_x = np.linspace(0.0, 1.0, len(q_vals))

    # Build figure/axes
    if show_q_profile and ax is None:
        fig, (ax_eq, ax_q) = plt.subplots(1, 2, figsize=(11.5, 5.2))
        returned_axes: Any = (ax_eq, ax_q)
    elif ax is None:
        fig, ax_eq = plt.subplots(1, 1, figsize=(6.2, 5.5))
        ax_q = None
        returned_axes = ax_eq
    else:
        ax_eq = ax
        fig = ax_eq.figure
        ax_q = None
        returned_axes = ax_eq

    if r_2d is not None and z_2d is not None and psi_2d is not None:
        r_mesh, z_mesh = np.meshgrid(r_2d, z_2d, indexing="ij")
        if filled:
            cf = ax_eq.contourf(
                r_mesh, z_mesh, psi_2d, levels=levels, cmap=cmap, **contour_kwargs
            )
            ax_eq.contour(
                r_mesh,
                z_mesh,
                psi_2d,
                levels=levels,
                colors="k",
                linewidths=0.5,
                alpha=0.45,
            )
            fig.colorbar(cf, ax=ax_eq, label=r"$\psi$ [Wb]")
        else:
            cs = ax_eq.contour(
                r_mesh, z_mesh, psi_2d, levels=levels, cmap=cmap, **contour_kwargs
            )
            fig.colorbar(cs, ax=ax_eq, label=r"$\psi$ [Wb]")

    if show_boundary and bound_r is not None and bound_z is not None:
        mask = np.isfinite(bound_r) & np.isfinite(bound_z)
        if np.any(mask):
            rb = bound_r[mask]
            zb = bound_z[mask]
            if rb[0] != rb[-1] or zb[0] != zb[-1]:
                rb = np.append(rb, rb[0])
                zb = np.append(zb, zb[0])
            ax_eq.plot(rb, zb, color="crimson", linewidth=2.0, label="LCFS")

    if show_axis and axis_r is not None and axis_z is not None and np.isfinite(axis_r) and np.isfinite(axis_z):
        ax_eq.scatter(
            [axis_r], [axis_z], marker="+", s=90, color="white" if (psi_2d is not None and filled) else "navy",
            linewidths=2.0, zorder=5, label="Magnetic axis",
        )

    if show_xpoints:
        if xp_r is not None and xp_z is not None:
            m = np.isfinite(xp_r) & np.isfinite(xp_z)
            if np.any(m):
                ax_eq.scatter(xp_r[m], xp_z[m], marker="x", s=70, color="darkorange", linewidths=2.0, zorder=5, label="X-point")
        if sp_r is not None and sp_z is not None:
            m = np.isfinite(sp_r) & np.isfinite(sp_z)
            if np.any(m):
                ax_eq.scatter(sp_r[m], sp_z[m], marker="^", s=65, color="teal", zorder=5, label="Strike point")

    ax_eq.set_aspect("equal", adjustable="box")
    ax_eq.set_xlabel("R [m]")
    ax_eq.set_ylabel("Z [m]")
    ax_eq.grid(True, alpha=0.25)
    handles, labels = ax_eq.get_legend_handles_labels()
    if handles:
        ax_eq.legend(loc="best", fontsize=8)

    default_title = "Equilibrium" + (f" (t = {t_val:.4g} s)" if t_val is not None else "")
    ax_eq.set_title(title or default_title)

    if ax_q is not None and q_vals is not None and q_x is not None:
        m = np.isfinite(q_x) & np.isfinite(q_vals)
        ax_q.plot(q_x[m], q_vals[m], linewidth=2.0, color="tab:blue")
        ax_q.set_xlabel(q_xlabel)
        ax_q.set_ylabel("Safety factor q")
        ax_q.set_title("Safety Factor Profile")
        ax_q.grid(True, alpha=0.25)

    _maybe_save(fig, save_path)
    return fig, returned_axes


def _extract_radial_series_from_doc(
    doc: dict[str, Any],
    var_name: str,
    t_idx: int,
    np: Any,
) -> tuple[Any, Any, Any | None, Any | None] | None:
    """Extract ``(x, y, lower, upper)`` for a radial variable at slice ``t_idx`` from FYO dict."""
    candidates = [var_name]
    if var_name in _RADIAL_ALIASES:
        candidates.extend(_RADIAL_ALIASES[var_name])

    if isinstance(doc.get("time_slice"), list):
        slices = doc["time_slice"]
        ts = slices[t_idx] if t_idx < len(slices) else {}
        p1d = ts.get("profiles_1d") if isinstance(ts, dict) else None
        if not isinstance(p1d, dict):
            return None
        for cand in candidates:
            sub = cand.removeprefix("time_slice/profiles_1d/").removeprefix("profiles_1d/")
            val = _walk_dict(p1d, sub)
            if isinstance(val, list) and val:
                y = _to_float_array(val, np)
                x = None
                for gk in ("rho_tor_norm", "psi_norm", "rho_tor"):
                    if isinstance(p1d.get(gk), list) and len(p1d[gk]) == len(y):
                        x = _to_float_array(p1d[gk], np)
                        break
                if x is None:
                    x = np.linspace(0.0, 1.0, len(y))
                lo, hi = _doc_error_bounds(p1d, sub, y, np)
                return x, y, lo, hi
        return None

    if isinstance(doc.get("profiles_1d"), list):
        slices = doc["profiles_1d"]
        p1d = slices[t_idx] if t_idx < len(slices) else None
        if not isinstance(p1d, dict):
            return None
        for cand in candidates:
            sub = cand.removeprefix("profiles_1d/")
            val = _walk_dict(p1d, sub)
            if isinstance(val, list) and val:
                y = _to_float_array(val, np)
                grid = p1d.get("grid") if isinstance(p1d.get("grid"), dict) else p1d
                x = None
                for gk in ("rho_tor_norm", "rho_pol_norm", "psi_norm"):
                    if isinstance(grid.get(gk), list) and len(grid[gk]) == len(y):
                        x = _to_float_array(grid[gk], np)
                        break
                if x is None:
                    x = np.linspace(0.0, 1.0, len(y))
                lo, hi = _doc_error_bounds(p1d, sub, y, np)
                return x, y, lo, hi
    return None


def _doc_error_bounds(
    container: dict[str, Any], subpath: str, y: Any, np: Any
) -> tuple[Any | None, Any | None]:
    up = _walk_dict(container, f"{subpath}_error_upper")
    if isinstance(up, list) and len(up) == len(y):
        err_up = np.abs(_to_float_array(up, np))
        lo = _walk_dict(container, f"{subpath}_error_lower")
        err_lo = np.abs(_to_float_array(lo, np)) if isinstance(lo, list) and len(lo) == len(y) else err_up
        return y - err_lo, y + err_up
    sd = _walk_dict(container, f"{subpath}_std")
    if isinstance(sd, list) and len(sd) == len(y):
        s = np.abs(_to_float_array(sd, np))
        return y - s, y + s
    return None, None


def plot_radial_profiles(
    source: Any,
    *,
    variables: Sequence[str] | None = None,
    ids_name: str = "core_profiles",
    time_index: int | Sequence[int] = -1,
    time: float | Sequence[float] | None = None,
    show_uncertainty: bool = True,
    ncols: int = 2,
    axes: Any = None,
    title: str | None = None,
    save_path: str | os.PathLike[str] | None = None,
    **plot_kwargs: Any,
) -> tuple[Any, list[Any]]:
    """Plot 1D FYO radial profiles (e.g. ``Te``, ``Ti``, ``ne``, ``q``, ``j_phi``) across one or more time slices."""
    np, plt = _require_plot_deps()
    ds, doc = _resolve_source_doc_or_ds(source, ids_name)

    if ds is not None:
        t_arr = np.asarray(ds.coords["time"].values, dtype=float) if "time" in ds.coords else None
        indices = _resolve_time_indices(t_arr, time_index=time_index, time=time, np=np)

        if variables is not None:
            resolved_vars = [
                v for q in variables if (v := _resolve_ds_var(ds, q, _RADIAL_ALIASES)) is not None
            ]
        else:
            resolved_vars = [v for v in _DEFAULT_RADIAL_PRIORITIES if v in ds.data_vars]
            if not resolved_vars:
                resolved_vars = [
                    k
                    for k, da in ds.data_vars.items()
                    if not k.endswith(("_error_upper", "_error_lower", "_std"))
                    and any(d in da.dims for d in ("rho_tor_norm", "rho_pol_norm", "rho_tor", "psi_norm", "rho_index"))
                ][:6]

        if not resolved_vars:
            raise ValueError("No plottable 1D radial profile variables found in Dataset")

        fig, flat_axes = _ensure_axes_grid(plt, len(resolved_vars), ncols, axes)
        for ax, var_name in zip(flat_axes, resolved_vars):
            da = ds[var_name]
            r_dim = next(
                (
                    d
                    for d in da.dims
                    if d in ("rho_tor_norm", "rho_pol_norm", "rho_tor", "psi_norm", "rho_index")
                ),
                da.dims[-1],
            )
            for idx in indices:
                sel = {"time": idx} if "time" in da.dims else {}
                sub = da.isel(**sel)
                if "ion" in sub.dims:
                    sub = sub.isel(ion=0)
                if "source" in sub.dims:
                    sub = sub.isel(source=0)
                if "model" in sub.dims:
                    sub = sub.isel(model=0)
                if r_dim in sub.coords:
                    x = np.asarray(sub.coords[r_dim].values, dtype=float)
                elif f"profiles_1d/grid/{r_dim}" in ds.coords:
                    x = np.asarray(ds.coords[f"profiles_1d/grid/{r_dim}"].isel(**sel).values, dtype=float)
                else:
                    x = np.arange(len(sub.values), dtype=float)
                y = np.asarray(sub.values, dtype=float)
                lbl = f"t = {float(t_arr[idx]):.4g} s" if t_arr is not None and len(t_arr) > idx else None
                line = ax.plot(x, y, label=lbl, **plot_kwargs)[0]
                if show_uncertainty:
                    lo, hi = _get_var_uncertainty_from_ds(ds, var_name, np, sel_kwargs=sel)
                    if lo is not None and hi is not None and lo.shape == y.shape:
                        ax.fill_between(x, lo, hi, color=line.get_color(), alpha=0.22)

            ax.set_xlabel(r"$\rho_{\mathrm{tor,norm}}$")
            ax.set_ylabel(_format_label(var_name, getattr(da, "attrs", None)))
            ax.grid(True, alpha=0.25)
            if len(indices) > 1:
                ax.legend(loc="best", fontsize=8)
    else:
        assert doc is not None
        slice_key = "time_slice" if isinstance(doc.get("time_slice"), list) else "profiles_1d"
        t_arr = _extract_time_from_doc(doc, np, slice_key=slice_key)
        indices = _resolve_time_indices(t_arr, time_index=time_index, time=time, np=np)

        if variables is not None:
            cand_vars = list(variables)
        else:
            cand_vars = [
                v
                for v in _DEFAULT_RADIAL_PRIORITIES
                if _extract_radial_series_from_doc(doc, v, indices[0], np) is not None
            ]
        if not cand_vars:
            raise ValueError("No plottable 1D radial profile variables found in document")

        fig, flat_axes = _ensure_axes_grid(plt, len(cand_vars), ncols, axes)
        for ax, var_name in zip(flat_axes, cand_vars):
            canon = _RADIAL_ALIASES.get(var_name, (var_name,))[0]
            for idx in indices:
                extracted = _extract_radial_series_from_doc(doc, var_name, idx, np)
                if extracted is None:
                    continue
                x, y, lo, hi = extracted
                lbl = f"t = {float(t_arr[idx]):.4g} s" if idx < len(t_arr) else None
                line = ax.plot(x, y, label=lbl, **plot_kwargs)[0]
                if show_uncertainty and lo is not None and hi is not None:
                    ax.fill_between(x, lo, hi, color=line.get_color(), alpha=0.22)
            ax.set_xlabel(r"$\rho_{\mathrm{tor,norm}}$")
            ax.set_ylabel(_format_label(canon))
            ax.grid(True, alpha=0.25)
            if len(indices) > 1:
                ax.legend(loc="best", fontsize=8)

    if title:
        fig.suptitle(title)
    _maybe_save(fig, save_path)
    return fig, flat_axes


def _extract_timeseries_from_doc(
    doc: dict[str, Any], np: Any
) -> tuple[Any, dict[str, tuple[Any, Any | None, Any | None]]]:
    fyo_type = str(doc.get("@type") or "").removeprefix("fyo:")
    series: dict[str, tuple[Any, Any | None, Any | None]] = {}

    if fyo_type == "equilibrium" or isinstance(doc.get("time_slice"), list):
        slices = [s for s in (doc.get("time_slice") or []) if isinstance(s, dict)]
        t_arr = _extract_time_from_doc(doc, np, slice_key="time_slice")
        keys: list[str] = []
        for sl in slices:
            gq = sl.get("global_quantities")
            if isinstance(gq, dict):
                for k, v in gq.items():
                    if _is_number(v) and k not in keys:
                        keys.append(k)
        for k in keys:
            vals = np.asarray(
                [
                    float((sl.get("global_quantities") or {}).get(k, np.nan))
                    if _is_number((sl.get("global_quantities") or {}).get(k))
                    else np.nan
                    for sl in slices
                ],
                dtype=float,
            )
            series[f"time_slice/global_quantities/{k}"] = (vals, None, None)
        return t_arr, series

    if fyo_type == "pf_active" or isinstance(doc.get("coil"), list):
        coils = [c for c in (doc.get("coil") or []) if isinstance(c, dict)]
        t_arr = _extract_time_from_doc(doc, np)
        for c in coils:
            cname = str(c.get("name") or (c.get("identifier") or {}).get("name") or "coil")
            cur = c.get("current")
            if isinstance(cur, dict) and isinstance(cur.get("data"), list):
                y = _to_float_array(cur["data"], np)
                lo, hi = _doc_error_bounds(cur, "data", y, np)
                series[f"coil/{cname}/current"] = (y, lo, hi)
        return t_arr, series

    t_arr = _extract_time_from_doc(doc, np)
    gq = doc.get("global_quantities")
    if isinstance(gq, dict):
        for name, entry in gq.items():
            if isinstance(entry, dict) and isinstance(entry.get("value"), list):
                y = _to_float_array(entry["value"], np)
                lo, hi = _doc_error_bounds(entry, "value", y, np)
                series[f"global_quantities/{name}/value"] = (y, lo, hi)
    return t_arr, series


def plot_timeseries(
    source: Any,
    *,
    variables: Sequence[str] | None = None,
    ids_name: str = "summary",
    show_uncertainty: bool = True,
    ncols: int = 2,
    axes: Any = None,
    title: str | None = None,
    save_path: str | os.PathLike[str] | None = None,
    **plot_kwargs: Any,
) -> tuple[Any, list[Any]]:
    """Plot scalar or coil time series from FYO ``summary``, ``equilibrium``, or ``pf_active``."""
    np, plt = _require_plot_deps()
    ds, doc = _resolve_source_doc_or_ds(source, ids_name)

    if ds is not None:
        if "time" not in ds.coords:
            raise ValueError("Dataset does not contain a `time` coordinate")
        t_arr = np.asarray(ds.coords["time"].values, dtype=float)

        if variables is not None:
            resolved = [
                v for q in variables if (v := _resolve_ds_var(ds, q, _SUMMARY_ALIASES)) is not None
            ]
        else:
            resolved = []
            for k, da in ds.data_vars.items():
                if k.endswith(("_error_upper", "_error_lower", "_std")):
                    continue
                if da.dims == ("time",) or da.dims == ("coil", "time"):
                    vals = np.asarray(da.values, dtype=float)
                    if np.any(np.isfinite(vals)):
                        resolved.append(k)

        if not resolved:
            raise ValueError("No non-empty time-series variables found in Dataset")

        fig, flat_axes = _ensure_axes_grid(plt, len(resolved), ncols, axes)
        for ax, var_name in zip(flat_axes, resolved):
            da = ds[var_name]
            if da.dims == ("coil", "time") and "coil" in ds.coords:
                coils = [str(c) for c in ds.coords["coil"].values]
                for c_idx, cname in enumerate(coils):
                    y = np.asarray(da.isel(coil=c_idx).values, dtype=float)
                    if np.any(np.isfinite(y)):
                        ax.plot(t_arr, y, label=cname, **plot_kwargs)
                ax.legend(loc="best", fontsize=7, ncol=2)
            else:
                y = np.asarray(da.values, dtype=float)
                line = ax.plot(t_arr, y, **plot_kwargs)[0]
                if show_uncertainty:
                    lo, hi = _get_var_uncertainty_from_ds(ds, var_name, np)
                    if lo is not None and hi is not None and lo.shape == y.shape:
                        ax.fill_between(t_arr, lo, hi, color=line.get_color(), alpha=0.22)
            ax.set_xlabel("Time [s]")
            ax.set_ylabel(_format_label(var_name, getattr(da, "attrs", None)))
            ax.grid(True, alpha=0.25)
    else:
        assert doc is not None
        t_arr, all_series = _extract_timeseries_from_doc(doc, np)
        if variables is not None:
            selected: list[str] = []
            for q in variables:
                if q in all_series:
                    selected.append(q)
                elif q in _SUMMARY_ALIASES:
                    for cand in _SUMMARY_ALIASES[q]:
                        if cand in all_series:
                            selected.append(cand)
                            break
                else:
                    match = next((k for k in all_series if k.endswith(f"/{q}")), None)
                    if match:
                        selected.append(match)
        else:
            selected = [k for k, (y, _, _) in all_series.items() if np.any(np.isfinite(y))]

        if not selected:
            raise ValueError("No non-empty time-series variables found in document")

        fig, flat_axes = _ensure_axes_grid(plt, len(selected), ncols, axes)
        for ax, var_name in zip(flat_axes, selected):
            y, lo, hi = all_series[var_name]
            x = t_arr if len(t_arr) == len(y) else np.arange(len(y), dtype=float)
            line = ax.plot(x, y, **plot_kwargs)[0]
            if show_uncertainty and lo is not None and hi is not None:
                ax.fill_between(x, lo, hi, color=line.get_color(), alpha=0.22)
            ax.set_xlabel("Time [s]")
            ax.set_ylabel(_format_label(var_name))
            ax.grid(True, alpha=0.25)

    if title:
        fig.suptitle(title)
    _maybe_save(fig, save_path)
    return fig, flat_axes


def _find_uq_record(source: Any) -> dict[str, Any] | None:
    if isinstance(source, dict):
        return source
    if _is_fyresult(source):
        for cand in (
            getattr(source, "record", None),
            (source.outputs.get("entry") or {}).get("record")
            if isinstance(source.outputs.get("entry"), dict)
            else None,
        ):
            if isinstance(cand, dict) and any(
                k in cand for k in ("profiles_uq", "multi_model_envelope", "uq", "forecast")
            ):
                return cand
        return getattr(source, "record", None) or None
    return None


def _extract_obs_points(
    obs: Any, np: Any, *, require_coord: bool = False
) -> tuple[Any, Any, Any | None] | None:
    if obs is None:
        return None
    if isinstance(obs, dict):
        xs = obs.get("x") or obs.get("rho_n") or obs.get("time")
        ys = obs.get("y") or obs.get("value") or obs.get("measured")
        ss = obs.get("sigma")
        if xs is not None and ys is not None:
            return (
                _to_float_array(xs, np),
                _to_float_array(ys, np),
                _to_float_array(ss, np) if ss is not None else None,
            )
    if isinstance(obs, list) and obs:
        xs_l, ys_l, ss_l = [], [], []
        for idx, row in enumerate(obs):
            if not isinstance(row, dict):
                continue
            y_val = row.get("measured") if _is_number(row.get("measured")) else row.get("value")
            if not _is_number(y_val):
                continue
            x_val = (
                row.get("rho_n")
                if _is_number(row.get("rho_n"))
                else row.get("time_s")
                if _is_number(row.get("time_s"))
                else row.get("x")
                if _is_number(row.get("x"))
                else None
            )
            if x_val is None:
                if require_coord:
                    continue
                x_val = float(idx)
            xs_l.append(float(x_val))
            ys_l.append(float(y_val))
            if _is_number(row.get("sigma")):
                ss_l.append(float(row["sigma"]))
        if xs_l:
            return (
                np.asarray(xs_l, dtype=float),
                np.asarray(ys_l, dtype=float),
                np.asarray(ss_l, dtype=float) if len(ss_l) == len(xs_l) else None,
            )
    return None


def plot_posterior_band(
    source: Any = None,
    *,
    x: Any = None,
    mean: Any = None,
    std: Any = None,
    lower: Any = None,
    upper: Any = None,
    aleatoric_std: Any = None,
    epistemic_std: Any = None,
    profile: str | None = None,
    observations: Any = None,
    holdout: Any = None,
    sigma_levels: Sequence[float] = (1.0, 2.0),
    xlabel: str | None = None,
    ylabel: str | None = None,
    label: str = "Posterior mean",
    ax: Any = None,
    title: str | None = None,
    save_path: str | os.PathLike[str] | None = None,
    **plot_kwargs: Any,
) -> tuple[Any, Any]:
    """Plot posterior mean with ±kσ / 95% credible bands, aleatoric/epistemic split, and observations.

    Accepts explicit arrays ``(x, mean, std / lower / upper)``, a ``FyResult`` or ``dict`` from
    ``fy.run("diag/uq", ...)`` / ``fy.run("diag/assimilate", ...)`` (supporting ``profiles_uq``, ``multi_model_envelope``,
    ``uq``, ``observations_fit``, and ``observations_holdout``), or an FYO ``xarray.Dataset``.
    """
    np, plt = _require_plot_deps()

    auto_obs = False
    auto_hold = False
    sim_lower = None
    sim_upper = None
    tick_labels: list[str] | None = None

    if mean is not None:
        mean_arr = _to_float_array(mean, np)
        x_arr = _to_float_array(x, np) if x is not None else np.arange(len(mean_arr), dtype=float)
        std_arr = _to_float_array(std, np) if std is not None else None
        lo_arr = _to_float_array(lower, np) if lower is not None else None
        hi_arr = _to_float_array(upper, np) if upper is not None else None
        ale_arr = _to_float_array(aleatoric_std, np) if aleatoric_std is not None else None
        epi_arr = _to_float_array(epistemic_std, np) if epistemic_std is not None else None
    elif _is_dataset(source):
        var_name = profile
        if var_name is None:
            for cand in source.data_vars:
                if not cand.endswith(("_error_upper", "_error_lower", "_std", "_lower_95", "_upper_95")):
                    var_name = cand
                    break
        if var_name is None or var_name not in source.data_vars:
            raise ValueError(f"Profile {profile!r} not found in Dataset")
        da = source[var_name]
        if "time" in da.dims and da.sizes["time"] > 1:
            da = da.isel(time=-1)
        elif "time" in da.dims:
            da = da.isel(time=0)
        dim0 = da.dims[0]
        if dim0 in da.coords:
            coord_vals = da.coords[dim0].values
            if coord_vals.dtype.kind in ("U", "S", "O"):
                tick_labels = [str(v) for v in coord_vals]
                x_arr = np.arange(len(tick_labels), dtype=float)
            else:
                x_arr = np.asarray(coord_vals, dtype=float)
        else:
            x_arr = np.arange(da.sizes[dim0], dtype=float)
        mean_arr = np.asarray(da.values, dtype=float)
        lo_arr, hi_arr = _get_var_uncertainty_from_ds(source, var_name, np)
        std_arr = _to_float_array(std, np) if std is not None else None
        ale_arr = _to_float_array(aleatoric_std, np) if aleatoric_std is not None else None
        epi_arr = _to_float_array(epistemic_std, np) if epistemic_std is not None else None
        if ylabel is None:
            ylabel = _format_label(var_name, getattr(da, "attrs", None))
    else:
        rec = _find_uq_record(source)
        if rec is None:
            raise ValueError("Provide either explicit `mean` array or a UQ/FYO source")
        std_arr = lo_arr = hi_arr = ale_arr = epi_arr = None
        mean_arr = x_arr = None

        puq = rec.get("profiles_uq") if isinstance(rec.get("profiles_uq"), dict) else None
        mme = rec.get("multi_model_envelope") if isinstance(rec.get("multi_model_envelope"), dict) else None
        uq_block = rec.get("uq") if isinstance(rec.get("uq"), dict) else (rec if "posterior_mean" in rec else None)

        chosen_prof = profile
        if puq is not None:
            avail = [k for k, v in puq.items() if k not in ("rho_n", "rho_tor_norm") and isinstance(v, dict)]
            if chosen_prof is None and avail:
                chosen_prof = "te" if "te" in avail else avail[0]
            if chosen_prof in puq and isinstance(puq[chosen_prof], dict):
                entry = puq[chosen_prof]
                mean_arr = _to_float_array(entry["mean"], np)
                rho = puq.get("rho_n") or puq.get("rho_tor_norm")
                x_arr = _to_float_array(rho, np) if isinstance(rho, list) and len(rho) == len(mean_arr) else np.linspace(0.0, 1.0, len(mean_arr))
                if isinstance(entry.get("marginal_lower"), list):
                    lo_arr = _to_float_array(entry["marginal_lower"], np)
                if isinstance(entry.get("marginal_upper"), list):
                    hi_arr = _to_float_array(entry["marginal_upper"], np)
                if isinstance(entry.get("simultaneous_lower"), list):
                    sim_lower = _to_float_array(entry["simultaneous_lower"], np)
                if isinstance(entry.get("simultaneous_upper"), list):
                    sim_upper = _to_float_array(entry["simultaneous_upper"], np)
                if xlabel is None:
                    xlabel = r"$\rho_{\mathrm{tor,norm}}$"
                if ylabel is None:
                    ylabel = chosen_prof

        if mean_arr is None and mme is not None:
            avail = [k for k, v in mme.items() if isinstance(v, dict) and "ensemble_mean" in v]
            if chosen_prof is None and avail:
                chosen_prof = "te" if "te" in avail else avail[0]
            if chosen_prof in mme and isinstance(mme[chosen_prof], dict):
                entry = mme[chosen_prof]
                mean_arr = _to_float_array(entry["ensemble_mean"], np)
                grid = entry.get("rho_tor_norm") or entry.get("x")
                x_arr = _to_float_array(grid, np) if isinstance(grid, list) and len(grid) == len(mean_arr) else np.linspace(0.0, 1.0, len(mean_arr))
                if isinstance(entry.get("total_std"), list):
                    std_arr = _to_float_array(entry["total_std"], np)
                if isinstance(entry.get("aleatoric_std"), list):
                    ale_arr = _to_float_array(entry["aleatoric_std"], np)
                if isinstance(entry.get("epistemic_std"), list):
                    epi_arr = _to_float_array(entry["epistemic_std"], np)
                if isinstance(entry.get("envelope_lower_95"), list):
                    lo_arr = _to_float_array(entry["envelope_lower_95"], np)
                if isinstance(entry.get("envelope_upper_95"), list):
                    hi_arr = _to_float_array(entry["envelope_upper_95"], np)
                if xlabel is None:
                    xlabel = r"$\rho_{\mathrm{tor,norm}}$"
                if ylabel is None:
                    ylabel = chosen_prof

        if mean_arr is None and uq_block is not None and isinstance(uq_block.get("posterior_mean"), list):
            mean_arr = _to_float_array(uq_block["posterior_mean"], np)
            names = uq_block.get("parameter_names") or uq_block.get("labels")
            if isinstance(names, list) and len(names) == len(mean_arr):
                tick_labels = [str(n) for n in names]
            x_arr = np.arange(len(mean_arr), dtype=float)
            if isinstance(uq_block.get("posterior_std"), list):
                std_arr = _to_float_array(uq_block["posterior_std"], np)
            if isinstance(uq_block.get("marginal_lower_95"), list):
                lo_arr = _to_float_array(uq_block["marginal_lower_95"], np)
            if isinstance(uq_block.get("marginal_upper_95"), list):
                hi_arr = _to_float_array(uq_block["marginal_upper_95"], np)
            if xlabel is None:
                xlabel = "Parameter"

        if mean_arr is None:
            raise ValueError("Could not locate posterior mean / envelope data in source")

        if observations is None and isinstance(rec.get("observations_fit"), list):
            observations = rec["observations_fit"]
            auto_obs = True
        if holdout is None and isinstance(rec.get("observations_holdout"), list):
            holdout = rec["observations_holdout"]
            auto_hold = True

    if x_arr is None or mean_arr is None:
        raise ValueError("Invalid posterior inputs")

    if ax is None:
        fig, ax = plt.subplots(1, 1, figsize=(7.0, 4.5))
    else:
        fig = ax.figure

    line_color = plot_kwargs.pop("color", "tab:blue")

    if sim_lower is not None and sim_upper is not None:
        ax.fill_between(
            x_arr, sim_lower, sim_upper, color=line_color, alpha=0.12, label="Simultaneous band"
        )

    if lo_arr is not None and hi_arr is not None:
        ax.fill_between(
            x_arr, lo_arr, hi_arr, color=line_color, alpha=0.20, label="95% credible band"
        )

    if std_arr is not None:
        for idx, k in enumerate(sorted((float(s) for s in sigma_levels if s > 0), reverse=True)):
            alpha = 0.14 if idx == 0 and len(sigma_levels) > 1 else 0.28
            ax.fill_between(
                x_arr,
                mean_arr - k * std_arr,
                mean_arr + k * std_arr,
                color=line_color,
                alpha=alpha,
                label=rf"$\pm {k:g}\sigma$" + (" total" if ale_arr is not None else ""),
            )

    if ale_arr is not None:
        ax.fill_between(
            x_arr,
            mean_arr - ale_arr,
            mean_arr + ale_arr,
            color="tab:cyan",
            alpha=0.25,
            label=r"$\pm 1\sigma$ aleatoric",
        )
    elif epi_arr is not None and std_arr is None:
        ax.fill_between(
            x_arr,
            mean_arr - epi_arr,
            mean_arr + epi_arr,
            color="tab:orange",
            alpha=0.22,
            label=r"$\pm 1\sigma$ epistemic",
        )

    ax.plot(x_arr, mean_arr, color=line_color, linewidth=2.0, label=label, **plot_kwargs)

    obs_pts = _extract_obs_points(observations, np, require_coord=auto_obs)
    if obs_pts is not None:
        ox, oy, osig = obs_pts
        ax.errorbar(
            ox, oy, yerr=osig, fmt="o", color="black", markersize=5, capsize=3, label="Fit observations"
        )

    hold_pts = _extract_obs_points(holdout, np, require_coord=auto_hold)
    if hold_pts is not None:
        hx, hy, hsig = hold_pts
        ax.errorbar(
            hx, hy, yerr=hsig, fmt="s", color="crimson", markersize=5, capsize=3, label="Holdout validation"
        )

    if tick_labels is not None:
        ax.set_xticks(x_arr)
        ax.set_xticklabels(tick_labels, rotation=25, ha="right")

    ax.set_xlabel(xlabel or "Coordinate")
    ax.set_ylabel(ylabel or "Value")
    if title:
        ax.set_title(title)
    ax.grid(True, alpha=0.25)
    handles, labels = ax.get_legend_handles_labels()
    if handles:
        ax.legend(loc="best", fontsize=8)

    _maybe_save(fig, save_path)
    return fig, ax
