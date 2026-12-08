"""FYO (IMAS DD 4.1.1) nested IDS to ``xarray.Dataset`` converter (lazy optional imports)."""
from __future__ import annotations

from typing import Any

_DEFAULT_DD_VERSION = "4.1.1"
_SKIP_META_KEYS = frozenset({"@context", "@id", "@type", "ids_properties", "is_about"})

# Canonical IMAS DD 4.1.1 units & long names keyed by path suffix or exact path.
_DD411_METADATA: dict[str, tuple[str, str]] = {
    "time": ("s", "Time"),
    "rho_tor_norm": ("1", "Normalized toroidal flux coordinate"),
    "rho_pol_norm": ("1", "Normalized poloidal flux coordinate"),
    "psi_norm": ("1", "Normalized poloidal flux"),
    "r": ("m", "Major radius R"),
    "z": ("m", "Vertical coordinate Z"),
    "dim1": ("m", "Grid R coordinate"),
    "dim2": ("m", "Grid Z coordinate"),
    "r0": ("m", "Vacuum toroidal field reference radius"),
    "b0": ("T", "Vacuum toroidal field at R0"),
    "psi": ("Wb", "Poloidal magnetic flux"),
    "b_field_r": ("T", "Radial magnetic field"),
    "b_field_z": ("T", "Vertical magnetic field"),
    "b_field_tor": ("T", "Toroidal magnetic field"),
    "j_tor": ("A.m^-2", "Toroidal current density"),
    "j_phi": ("A.m^-2", "Toroidal current density"),
    "j_bootstrap": ("A.m^-2", "Bootstrap current density"),
    "j_non_inductive": ("A.m^-2", "Non-inductive current density"),
    "j_parallel": ("A.m^-2", "Parallel current density"),
    "q": ("1", "Safety factor"),
    "q_95": ("1", "Safety factor at 95% normalized flux"),
    "q_axis": ("1", "On-axis safety factor"),
    "li_3": ("1", "Internal inductance li(3)"),
    "ip": ("A", "Plasma current"),
    "psi_axis": ("Wb", "Poloidal flux at magnetic axis"),
    "psi_boundary": ("Wb", "Poloidal flux at plasma boundary"),
    "pressure": ("Pa", "Total plasma pressure"),
    "f": ("T.m", "Diamagnetic function F = R * B_phi"),
    "dpressure_dpsi": ("Pa.Wb^-1", "Pressure gradient dp/dpsi"),
    "f_df_dpsi": ("T^2.m^2.Wb^-1", "FF' flux gradient F * dF/dpsi"),
    "volume": ("m^3", "Enclosed flux-surface volume"),
    "temperature": ("eV", "Temperature"),
    "t_i_average": ("eV", "Average ion temperature"),
    "density": ("m^-3", "Number density"),
    "energy": ("W.m^-3", "Volumetric energy source"),
    "total_ion_energy": ("W.m^-3", "Total ion energy source"),
    "particles": ("m^-3.s^-1", "Particle source"),
    "energy_thermal": ("J", "Thermal stored energy"),
    "power_radiated": ("W", "Total radiated power"),
    "greenwald_fraction": ("1", "Greenwald density fraction"),
    "current/data": ("A", "Coil current"),
    "voltage/data": ("V", "Coil voltage"),
}


def _require_xarray() -> tuple[Any, Any]:
    """Lazily import NumPy and xarray, guiding users to ``fylite[scientific]``."""
    try:
        import numpy as np  # type: ignore[import-not-found]
        import xarray as xr  # type: ignore[import-not-found]
    except ImportError as exc:
        raise ImportError(
            "Optional dependencies 'xarray' and 'numpy' are required for "
            "FyResult.to_xarray(). Install them with: pip install 'fylite[scientific]'"
        ) from exc
    return np, xr


def _is_number(val: Any) -> bool:
    return isinstance(val, (int, float)) and not isinstance(val, bool)


def _is_numeric_or_none_list(val: Any) -> bool:
    if not isinstance(val, list) or not val:
        return False
    return all(v is None or _is_number(v) for v in val)


def _to_float_array(seq: list[Any], np: Any) -> Any:
    return np.asarray([np.nan if v is None else float(v) for v in seq], dtype=float)


def _stack_1d_rows(rows: list[list[Any] | None], np: Any) -> Any:
    n_rows = len(rows)
    max_len = max((len(r) for r in rows if r is not None), default=0)
    out = np.full((n_rows, max_len), np.nan, dtype=float)
    for idx, row in enumerate(rows):
        if row:
            out[idx, : len(row)] = _to_float_array(row, np)
    return out


def _is_invariant_grid(rows: list[list[Any] | None], np: Any) -> bool:
    valid = [r for r in rows if r]
    if not valid:
        return False
    first = _to_float_array(valid[0], np)
    for row in valid[1:]:
        arr = _to_float_array(row, np)
        if arr.shape != first.shape:
            return False
        if not np.allclose(arr, first, atol=1e-12, rtol=1e-12, equal_nan=True):
            return False
    return True


def _strip_error_suffix(path: str) -> str:
    for suffix in ("_error_upper", "_error_lower", "_error_index"):
        if path.endswith(suffix):
            return path[: -len(suffix)]
    return path


def _meta_for_path(
    fyo_path: str,
    *,
    units: str | None = None,
    long_name: str | None = None,
) -> dict[str, Any]:
    clean = _strip_error_suffix(fyo_path)
    resolved_units = units
    resolved_name = long_name
    if resolved_units is None or resolved_name is None:
        parts = clean.split("/")
        candidates = [
            clean,
            "/".join(parts[-2:]) if len(parts) >= 2 else clean,
            parts[-1],
        ]
        if parts[-1] == "value" and len(parts) >= 2:
            candidates.append(parts[-2])
        for key in candidates:
            if key in _DD411_METADATA:
                u, ln = _DD411_METADATA[key]
                if resolved_units is None:
                    resolved_units = u
                if resolved_name is None:
                    resolved_name = ln
                break
    attrs: dict[str, Any] = {"fyo_path": fyo_path, "source_path": fyo_path}
    if resolved_units is not None:
        attrs["units"] = resolved_units
    if resolved_name is not None:
        attrs["long_name"] = resolved_name
    return attrs


def _add_var(
    data_vars: dict[str, Any],
    name: str,
    dims: tuple[str, ...],
    arr: Any,
    *,
    fyo_path: str | None = None,
    units: str | None = None,
    long_name: str | None = None,
) -> None:
    attrs = _meta_for_path(fyo_path or name, units=units, long_name=long_name)
    data_vars[name] = (dims, arr, attrs)


def _base_attrs(doc: dict[str, Any], ids_name: str) -> dict[str, Any]:
    attrs: dict[str, Any] = {"ids_name": ids_name}
    fyo_type = doc.get("@type")
    if isinstance(fyo_type, str) and fyo_type:
        attrs["fyo_type"] = fyo_type
    elif ids_name:
        attrs["fyo_type"] = f"fyo:{ids_name}"
    if isinstance(doc.get("@id"), str):
        attrs["fyo_id"] = doc["@id"]

    ids_props = doc.get("ids_properties")
    dd_version = _DEFAULT_DD_VERSION
    if isinstance(ids_props, dict):
        vp = ids_props.get("version_put")
        if isinstance(vp, dict) and isinstance(vp.get("data_dictionary"), str) and vp["data_dictionary"]:
            dd_version = vp["data_dictionary"]
        if "homogeneous_time" in ids_props:
            attrs["homogeneous_time"] = ids_props["homogeneous_time"]
    attrs["dd_version"] = dd_version

    if "fylite:psi_convention" in doc:
        attrs["fylite:psi_convention"] = doc["fylite:psi_convention"]
    return attrs


def _extract_time(
    doc: dict[str, Any], np: Any, *, slice_key: str | None = None
) -> Any | None:
    top_time = doc.get("time")
    if _is_numeric_or_none_list(top_time):
        return _to_float_array(top_time, np)
    if slice_key and isinstance(doc.get(slice_key), list) and doc[slice_key]:
        vals = []
        for idx, sl in enumerate(doc[slice_key]):
            if isinstance(sl, dict) and _is_number(sl.get("time")):
                vals.append(float(sl["time"]))
            else:
                vals.append(float(idx))
        return np.asarray(vals, dtype=float)
    return None


def _unique_labels(raw_names: list[str]) -> list[str]:
    seen: dict[str, int] = {}
    out: list[str] = []
    for name in raw_names:
        count = seen.get(name, 0)
        seen[name] = count + 1
        out.append(name if count == 0 else f"{name}#{count}")
    return out


def _collect_scalars(obj: Any, prefix: str, out: dict[str, float]) -> None:
    if isinstance(obj, dict):
        for k, v in obj.items():
            if k in _SKIP_META_KEYS:
                continue
            path = f"{prefix}/{k}" if prefix else k
            if _is_number(v):
                out[path] = float(v)
            elif isinstance(v, dict):
                _collect_scalars(v, path, out)


def _collect_1d_lists(
    obj: Any, prefix: str, exclude: frozenset[str], out: dict[str, list[Any]]
) -> None:
    if isinstance(obj, dict):
        for k, v in obj.items():
            if k in _SKIP_META_KEYS or k in exclude:
                continue
            path = f"{prefix}/{k}" if prefix else k
            if _is_numeric_or_none_list(v):
                out[path] = v
            elif isinstance(v, dict):
                _collect_1d_lists(v, path, frozenset(), out)


def _coord_len(coords: dict[str, Any], dim_name: str) -> int | None:
    val = coords.get(dim_name)
    if val is None:
        return None
    if isinstance(val, tuple):
        return len(val[1])
    return len(val)


def _setup_radial_coord(
    grid_rows: list[list[Any] | None],
    grid_name: str,
    coord_path: str,
    coords: dict[str, Any],
    np: Any,
    *,
    index_dim: str = "rho_index",
) -> str:
    """Register either a shared 1D radial coord or a time-varying 2D coord."""
    valid = [r for r in grid_rows if r]
    if not valid:
        return index_dim
    if _is_invariant_grid(grid_rows, np):
        coords[grid_name] = (
            (grid_name,),
            _to_float_array(valid[0], np),
            _meta_for_path(coord_path),
        )
        return grid_name

    arr_2d = _stack_1d_rows(grid_rows, np)
    coords[index_dim] = np.arange(arr_2d.shape[1], dtype=int)
    coords[coord_path] = (
        ("time", index_dim),
        arr_2d,
        _meta_for_path(coord_path),
    )
    return index_dim


def _pick_radial_grid(
    containers: list[dict[str, Any]],
    candidates: tuple[str, ...] = (
        "rho_tor_norm",
        "rho_pol_norm",
        "rho_tor",
        "psi_norm",
        "psi",
    ),
) -> tuple[str, list[list[Any] | None]]:
    """Pick the highest-priority radial grid present across ``profiles_1d`` dicts."""
    for nested_grid in (True, False):
        for name in candidates:
            rows: list[list[Any] | None] = []
            found = False
            for item in containers:
                src = item.get("grid") if nested_grid else item
                val = src.get(name) if isinstance(src, dict) else None
                if _is_numeric_or_none_list(val):
                    rows.append(val)
                    found = True
                else:
                    rows.append(None)
            if found:
                return name, rows
    return "rho_index", [None] * len(containers)


def _collect_slice_scalars(
    slices: list[dict[str, Any]],
    subpath: str,
    prefix: str,
    data_vars: dict[str, Any],
    np: Any,
) -> None:
    per_slice: list[dict[str, float]] = []
    keys_ordered: list[str] = []
    seen_keys: set[str] = set()
    for sl in slices:
        target = sl
        for seg in subpath.split("/"):
            target = target.get(seg) if isinstance(target, dict) else None
        scalars: dict[str, float] = {}
        if isinstance(target, dict):
            _collect_scalars(target, "", scalars)
        per_slice.append(scalars)
        for k in scalars:
            if k not in seen_keys:
                seen_keys.add(k)
                keys_ordered.append(k)

    for k in keys_ordered:
        arr = np.asarray([sc.get(k, np.nan) for sc in per_slice], dtype=float)
        full_path = f"{prefix}/{k}"
        _add_var(data_vars, full_path, ("time",), arr, fyo_path=full_path)


def _collect_slice_1d_profiles(
    slices: list[dict[str, Any]],
    *,
    p1d_getter: Any,
    prefix: str,
    exclude: frozenset[str],
    radial_dim: str,
    coords: dict[str, Any],
    data_vars: dict[str, Any],
    np: Any,
) -> None:
    per_slice: list[dict[str, list[Any]]] = []
    keys_ordered: list[str] = []
    seen_keys: set[str] = set()
    for sl in slices:
        p1d = p1d_getter(sl)
        vecs: dict[str, list[Any]] = {}
        if isinstance(p1d, dict):
            _collect_1d_lists(p1d, "", exclude, vecs)
        per_slice.append(vecs)
        for k in vecs:
            if k not in seen_keys:
                seen_keys.add(k)
                keys_ordered.append(k)

    for k in keys_ordered:
        rows = [v.get(k) for v in per_slice]
        arr = _stack_1d_rows(rows, np)
        dim_name = radial_dim
        dim_len = _coord_len(coords, radial_dim)
        if dim_len is not None and arr.shape[1] != dim_len:
            dim_name = f"{prefix}/{k}_dim"
            coords[dim_name] = np.arange(arr.shape[1], dtype=int)
        elif dim_len is None:
            coords[radial_dim] = np.arange(arr.shape[1], dtype=int)
        full_path = f"{prefix}/{k}"
        _add_var(data_vars, full_path, ("time", dim_name), arr, fyo_path=full_path)


def _extract_2d_field(val: Any, nr: int, nz: int, np: Any) -> Any | None:
    if isinstance(val, list) and val:
        if isinstance(val[0], list):
            return np.asarray(
                [[np.nan if x is None else float(x) for x in row] for row in val],
                dtype=float,
            )
        if _is_numeric_or_none_list(val) and nr > 0 and nz > 0 and len(val) == nr * nz:
            return _to_float_array(val, np).reshape((nr, nz))
    return None


def _equilibrium_to_xarray(doc: dict[str, Any], ids_name: str, np: Any, xr: Any) -> Any:
    attrs = _base_attrs(doc, ids_name)
    coords: dict[str, Any] = {}
    data_vars: dict[str, Any] = {}

    slices = [s for s in (doc.get("time_slice") or []) if isinstance(s, dict)]
    time_arr = _extract_time(doc, np, slice_key="time_slice")
    if time_arr is None:
        time_arr = np.arange(len(slices), dtype=float)
    coords["time"] = ("time", time_arr, _meta_for_path("time"))
    n_t = len(time_arr)

    vtf = doc.get("vacuum_toroidal_field")
    if isinstance(vtf, dict):
        for key in ("r0", "b0"):
            val = vtf.get(key)
            path = f"vacuum_toroidal_field/{key}"
            if _is_number(val):
                attrs[f"vacuum_toroidal_field_{key}"] = float(val)
                _add_var(data_vars, path, (), np.asarray(float(val), dtype=float), fyo_path=path)
            elif _is_numeric_or_none_list(val) and len(val) == n_t:
                _add_var(data_vars, path, ("time",), _to_float_array(val, np), fyo_path=path)

    if not slices:
        return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)

    # 1. Global quantities per time slice
    _collect_slice_scalars(
        slices, "global_quantities", "time_slice/global_quantities", data_vars, np
    )

    # 2. 1D radial profiles per time slice
    p1d_list = [
        sl.get("profiles_1d") if isinstance(sl.get("profiles_1d"), dict) else {}
        for sl in slices
    ]
    if any(p1d_list):
        grid_name, grid_rows = _pick_radial_grid(p1d_list)
        if grid_name == "rho_index":
            radial_dim = "rho_index"
        else:
            radial_dim = _setup_radial_coord(
                grid_rows,
                grid_name,
                f"time_slice/profiles_1d/{grid_name}",
                coords,
                np,
            )
        exclude = frozenset({grid_name}) if grid_name != "rho_index" else frozenset()
        _collect_slice_1d_profiles(
            slices,
            p1d_getter=lambda sl: sl.get("profiles_1d"),
            prefix="time_slice/profiles_1d",
            exclude=exclude,
            radial_dim=radial_dim,
            coords=coords,
            data_vars=data_vars,
            np=np,
        )

    # 3. 2D equilibrium profiles (profiles_2d)
    p2d_lists = [
        [e for e in (sl.get("profiles_2d") or []) if isinstance(e, dict)]
        for sl in slices
    ]
    n_grids = max((len(lst) for lst in p2d_lists), default=0)
    if n_grids > 0:
        r_rows: list[list[Any] | None] = []
        z_rows: list[list[Any] | None] = []
        for lst in p2d_lists:
            g0 = lst[0].get("grid", {}) if lst else {}
            r_rows.append(g0.get("dim1") if isinstance(g0, dict) else None)
            z_rows.append(g0.get("dim2") if isinstance(g0, dict) else None)

        if _is_invariant_grid(r_rows, np):
            r_arr = _to_float_array(next(r for r in r_rows if r), np)
            coords["r"] = ("r", r_arr, _meta_for_path("time_slice/profiles_2d/grid/dim1"))
            r_dim = "r"
        else:
            r_2d = _stack_1d_rows(r_rows, np)
            r_dim = "r_index"
            coords["r_index"] = np.arange(r_2d.shape[1], dtype=int)
            coords["time_slice/profiles_2d/grid/dim1"] = (
                ("time", "r_index"),
                r_2d,
                _meta_for_path("time_slice/profiles_2d/grid/dim1"),
            )

        if _is_invariant_grid(z_rows, np):
            z_arr = _to_float_array(next(z for z in z_rows if z), np)
            coords["z"] = ("z", z_arr, _meta_for_path("time_slice/profiles_2d/grid/dim2"))
            z_dim = "z"
        else:
            z_2d = _stack_1d_rows(z_rows, np)
            z_dim = "z_index"
            coords["z_index"] = np.arange(z_2d.shape[1], dtype=int)
            coords["time_slice/profiles_2d/grid/dim2"] = (
                ("time", "z_index"),
                z_2d,
                _meta_for_path("time_slice/profiles_2d/grid/dim2"),
            )

        max_nr = max((len(r) for r in r_rows if r), default=0)
        max_nz = max((len(z) for z in z_rows if z), default=0)

        field_names: list[str] = []
        seen_fields: set[str] = set()
        for lst in p2d_lists:
            for entry in lst:
                for k, v in entry.items():
                    if k in _SKIP_META_KEYS or k == "grid":
                        continue
                    if isinstance(v, list) and k not in seen_fields:
                        seen_fields.add(k)
                        field_names.append(k)

        multi_grid = n_grids > 1
        if multi_grid:
            coords["profiles_2d"] = np.arange(n_grids, dtype=int)

        for fname in field_names:
            shape = (n_t, n_grids, max_nr, max_nz) if multi_grid else (n_t, max_nr, max_nz)
            dims = (
                ("time", "profiles_2d", r_dim, z_dim)
                if multi_grid
                else ("time", r_dim, z_dim)
            )
            buf = np.full(shape, np.nan, dtype=float)
            has_data = False
            for t_idx, lst in enumerate(p2d_lists):
                for g_idx, entry in enumerate(lst):
                    grid = entry.get("grid", {}) if isinstance(entry.get("grid"), dict) else {}
                    nr = len(grid.get("dim1") or []) or max_nr
                    nz = len(grid.get("dim2") or []) or max_nz
                    arr2d = _extract_2d_field(entry.get(fname), nr, nz, np)
                    if arr2d is not None and arr2d.ndim == 2:
                        has_data = True
                        rr = min(arr2d.shape[0], max_nr)
                        zz = min(arr2d.shape[1], max_nz)
                        if multi_grid:
                            buf[t_idx, g_idx, :rr, :zz] = arr2d[:rr, :zz]
                        else:
                            buf[t_idx, :rr, :zz] = arr2d[:rr, :zz]
            if has_data:
                path = f"time_slice/profiles_2d/{fname}"
                _add_var(data_vars, path, dims, buf, fyo_path=path)

    # 4. Boundary outline, X-points, and strike points
    outline_r = [
        (sl.get("boundary") or {}).get("outline", {}).get("r")
        if isinstance(sl.get("boundary"), dict)
        and isinstance((sl.get("boundary") or {}).get("outline"), dict)
        else None
        for sl in slices
    ]
    outline_z = [
        (sl.get("boundary") or {}).get("outline", {}).get("z")
        if isinstance(sl.get("boundary"), dict)
        and isinstance((sl.get("boundary") or {}).get("outline"), dict)
        else None
        for sl in slices
    ]
    if any(outline_r) or any(outline_z):
        r_b = _stack_1d_rows(outline_r, np)
        z_b = _stack_1d_rows(outline_z, np)
        n_pts = max(r_b.shape[1], z_b.shape[1])
        coords["boundary_point"] = np.arange(n_pts, dtype=int)
        _add_var(
            data_vars,
            "time_slice/boundary/outline/r",
            ("time", "boundary_point"),
            r_b,
            fyo_path="time_slice/boundary/outline/r",
        )
        _add_var(
            data_vars,
            "time_slice/boundary/outline/z",
            ("time", "boundary_point"),
            z_b,
            fyo_path="time_slice/boundary/outline/z",
        )

    for pt_key in ("x_point", "strike_point"):
        pts_r = [
            [p.get("r") for p in (sl.get("boundary") or {}).get(pt_key, []) if isinstance(p, dict)]
            if isinstance(sl.get("boundary"), dict) and (sl.get("boundary") or {}).get(pt_key)
            else None
            for sl in slices
        ]
        pts_z = [
            [p.get("z") for p in (sl.get("boundary") or {}).get(pt_key, []) if isinstance(p, dict)]
            if isinstance(sl.get("boundary"), dict) and (sl.get("boundary") or {}).get(pt_key)
            else None
            for sl in slices
        ]
        if any(pts_r) or any(pts_z):
            r_pt = _stack_1d_rows(pts_r, np)
            z_pt = _stack_1d_rows(pts_z, np)
            coords[pt_key] = np.arange(max(r_pt.shape[1], z_pt.shape[1]), dtype=int)
            _add_var(
                data_vars,
                f"time_slice/boundary/{pt_key}/r",
                ("time", pt_key),
                r_pt,
                fyo_path=f"time_slice/boundary/{pt_key}/r",
            )
            _add_var(
                data_vars,
                f"time_slice/boundary/{pt_key}/z",
                ("time", pt_key),
                z_pt,
                fyo_path=f"time_slice/boundary/{pt_key}/z",
            )

    return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)


def _core_profiles_to_xarray(doc: dict[str, Any], ids_name: str, np: Any, xr: Any) -> Any:
    attrs = _base_attrs(doc, ids_name)
    coords: dict[str, Any] = {}
    data_vars: dict[str, Any] = {}

    slices = [s for s in (doc.get("profiles_1d") or []) if isinstance(s, dict)]
    time_arr = _extract_time(doc, np, slice_key="profiles_1d")
    if time_arr is None:
        time_arr = np.arange(len(slices), dtype=float)
    coords["time"] = ("time", time_arr, _meta_for_path("time"))
    n_t = len(time_arr)

    if slices:
        grid_name, grid_rows = _pick_radial_grid(slices)
        if grid_name == "rho_index":
            radial_dim = "rho_index"
        else:
            radial_dim = _setup_radial_coord(
                grid_rows,
                grid_name,
                f"profiles_1d/grid/{grid_name}",
                coords,
                np,
            )

        _collect_slice_1d_profiles(
            slices,
            p1d_getter=lambda sl: sl,
            prefix="profiles_1d",
            exclude=frozenset({"grid", "ion", "time", grid_name}),
            radial_dim=radial_dim,
            coords=coords,
            data_vars=data_vars,
            np=np,
        )
        _collect_slice_scalars(slices, "", "profiles_1d", data_vars, np)

        # Multi-species ion profiles: profiles_1d/ion/<field>(time, ion, radial_dim)
        ion_order: list[str] = []
        seen_ions: set[str] = set()
        slice_ion_maps: list[dict[str, dict[str, Any]]] = []
        ion_field_vecs: list[str] = []
        seen_ion_fields: set[str] = set()

        for sl in slices:
            ions = [i for i in (sl.get("ion") or []) if isinstance(i, dict)]
            raw_names = [
                str(ion.get("name") or ion.get("label") or f"ion_{idx}")
                for idx, ion in enumerate(ions)
            ]
            labels = _unique_labels(raw_names)
            ion_map: dict[str, dict[str, Any]] = {}
            for lbl, ion in zip(labels, ions):
                ion_map[lbl] = ion
                if lbl not in seen_ions:
                    seen_ions.add(lbl)
                    ion_order.append(lbl)
                vecs: dict[str, list[Any]] = {}
                _collect_1d_lists(ion, "", frozenset({"name", "label"}), vecs)
                for fk in vecs:
                    if fk not in seen_ion_fields:
                        seen_ion_fields.add(fk)
                        ion_field_vecs.append(fk)
            slice_ion_maps.append(ion_map)

        if ion_order and ion_field_vecs:
            coords["ion"] = np.asarray(ion_order, dtype=str)
            n_ions = len(ion_order)
            for fk in ion_field_vecs:
                rows_by_pair: list[list[Any] | None] = []
                for ion_map in slice_ion_maps:
                    for ion_lbl in ion_order:
                        ion_entry = ion_map.get(ion_lbl)
                        vecs = {}
                        if ion_entry is not None:
                            _collect_1d_lists(ion_entry, "", frozenset({"name", "label"}), vecs)
                        rows_by_pair.append(vecs.get(fk))
                stacked = _stack_1d_rows(rows_by_pair, np).reshape((n_t, n_ions, -1))
                dim_name = radial_dim
                dim_len = _coord_len(coords, radial_dim)
                if dim_len is not None and stacked.shape[2] != dim_len:
                    dim_name = f"profiles_1d/ion/{fk}_dim"
                    coords[dim_name] = np.arange(stacked.shape[2], dtype=int)
                path = f"profiles_1d/ion/{fk}"
                _add_var(data_vars, path, ("time", "ion", dim_name), stacked, fyo_path=path)

    # Top-level global_quantities if present
    gq = doc.get("global_quantities")
    if isinstance(gq, dict):
        vecs: dict[str, list[Any]] = {}
        _collect_1d_lists(gq, "global_quantities", frozenset(), vecs)
        for path, vals in vecs.items():
            if len(vals) == n_t:
                _add_var(data_vars, path, ("time",), _to_float_array(vals, np), fyo_path=path)

    return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)


def _core_sources_to_xarray(doc: dict[str, Any], ids_name: str, np: Any, xr: Any) -> Any:
    attrs = _base_attrs(doc, ids_name)
    coords: dict[str, Any] = {}
    data_vars: dict[str, Any] = {}

    sources = [s for s in (doc.get("source") or []) if isinstance(s, dict)]
    if not sources and isinstance(doc.get("profiles_1d"), list):
        sources = [{"identifier": {"name": "total"}, "profiles_1d": doc["profiles_1d"]}]
    if not sources:
        return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)

    raw_names = [
        str((s.get("identifier") or {}).get("name") or s.get("name") or f"source_{i}")
        for i, s in enumerate(sources)
    ]
    source_names = _unique_labels(raw_names)
    coords["source"] = np.asarray(source_names, dtype=str)

    time_arr = _extract_time(doc, np)
    if time_arr is None:
        first_p1d = next(
            (s.get("profiles_1d") for s in sources if isinstance(s.get("profiles_1d"), list) and s["profiles_1d"]),
            [],
        )
        time_arr = np.asarray(
            [
                float(p.get("time", i)) if isinstance(p, dict) and _is_number(p.get("time")) else float(i)
                for i, p in enumerate(first_p1d)
            ],
            dtype=float,
        )
    coords["time"] = ("time", time_arr, _meta_for_path("time"))
    n_s = len(sources)
    n_t = len(time_arr)

    all_p1d = [
        p
        for s in sources
        for p in (s.get("profiles_1d") or [])
        if isinstance(p, dict)
    ]
    grid_name, grid_rows = _pick_radial_grid(all_p1d)
    if grid_name == "rho_index" or not any(grid_rows):
        radial_dim = "rho_index"
    elif _is_invariant_grid(grid_rows, np):
        coords[grid_name] = (
            (grid_name,),
            _to_float_array(next(r for r in grid_rows if r), np),
            _meta_for_path(f"source/profiles_1d/grid/{grid_name}"),
        )
        radial_dim = grid_name
    else:
        radial_dim = "rho_index"

    field_keys: list[str] = []
    seen_fields: set[str] = set()
    per_source_slices: list[list[dict[str, list[Any]]]] = []
    for s in sources:
        p1d_list = [p for p in (s.get("profiles_1d") or []) if isinstance(p, dict)]
        s_vecs: list[dict[str, list[Any]]] = []
        for p in p1d_list:
            vecs: dict[str, list[Any]] = {}
            _collect_1d_lists(p, "", frozenset({"grid", "time", grid_name}), vecs)
            s_vecs.append(vecs)
            for k in vecs:
                if k not in seen_fields:
                    seen_fields.add(k)
                    field_keys.append(k)
        per_source_slices.append(s_vecs)

    for fk in field_keys:
        flat_rows: list[list[Any] | None] = []
        for s_vecs in per_source_slices:
            for t_idx in range(n_t):
                flat_rows.append(s_vecs[t_idx].get(fk) if t_idx < len(s_vecs) else None)
        stacked = _stack_1d_rows(flat_rows, np).reshape((n_s, n_t, -1))
        if radial_dim not in coords:
            coords[radial_dim] = np.arange(stacked.shape[2], dtype=int)
        path = f"source/profiles_1d/{fk}"
        _add_var(data_vars, path, ("source", "time", radial_dim), stacked, fyo_path=path)

    return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)


def _core_transport_to_xarray(doc: dict[str, Any], ids_name: str, np: Any, xr: Any) -> Any:
    attrs = _base_attrs(doc, ids_name)
    coords: dict[str, Any] = {}
    data_vars: dict[str, Any] = {}

    models = [m for m in (doc.get("model") or []) if isinstance(m, dict)]
    if not models and isinstance(doc.get("profiles_1d"), list):
        models = [{"identifier": {"name": "total"}, "profiles_1d": doc["profiles_1d"]}]
    if not models:
        return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)

    raw_names = [
        str((m.get("identifier") or {}).get("name") or m.get("name") or f"model_{i}")
        for i, m in enumerate(models)
    ]
    coords["model"] = np.asarray(_unique_labels(raw_names), dtype=str)

    time_arr = _extract_time(doc, np)
    if time_arr is None:
        first_p1d = next(
            (m.get("profiles_1d") for m in models if isinstance(m.get("profiles_1d"), list) and m["profiles_1d"]),
            [],
        )
        time_arr = np.asarray(
            [
                float(p.get("time", i)) if isinstance(p, dict) and _is_number(p.get("time")) else float(i)
                for i, p in enumerate(first_p1d)
            ],
            dtype=float,
        )
    coords["time"] = ("time", time_arr, _meta_for_path("time"))
    n_m = len(models)
    n_t = len(time_arr)

    all_p1d = [
        p
        for m in models
        for p in (m.get("profiles_1d") or [])
        if isinstance(p, dict)
    ]
    grid_d_rows = [
        (p.get("grid_d") or {}).get("rho_tor_norm")
        if isinstance(p.get("grid_d"), dict)
        else (p.get("grid") or {}).get("rho_tor_norm")
        if isinstance(p.get("grid"), dict)
        else None
        for p in all_p1d
    ]
    grid_v_rows = [
        (p.get("grid_v") or {}).get("rho_tor_norm")
        if isinstance(p.get("grid_v"), dict)
        else None
        for p in all_p1d
    ]

    has_d = any(_is_numeric_or_none_list(r) for r in grid_d_rows)
    has_v = any(_is_numeric_or_none_list(r) for r in grid_v_rows)
    same_dv = False
    if has_d and has_v and _is_invariant_grid(grid_d_rows, np) and _is_invariant_grid(grid_v_rows, np):
        d0 = _to_float_array(next(r for r in grid_d_rows if r), np)
        v0 = _to_float_array(next(r for r in grid_v_rows if r), np)
        same_dv = d0.shape == v0.shape and bool(np.allclose(d0, v0, atol=1e-12, rtol=1e-12))

    if has_d and _is_invariant_grid(grid_d_rows, np):
        d0 = _to_float_array(next(r for r in grid_d_rows if r), np)
        d_dim = "rho_tor_norm" if (same_dv or not has_v) else "rho_tor_norm_d"
        coords[d_dim] = (
            (d_dim,),
            d0,
            _meta_for_path("model/profiles_1d/grid_d/rho_tor_norm"),
        )
    else:
        d_dim = "rho_index"

    if same_dv:
        v_dim = d_dim
    elif has_v and _is_invariant_grid(grid_v_rows, np):
        v0 = _to_float_array(next(r for r in grid_v_rows if r), np)
        v_dim = "rho_tor_norm" if not has_d else "rho_tor_norm_v"
        coords[v_dim] = (
            (v_dim,),
            v0,
            _meta_for_path("model/profiles_1d/grid_v/rho_tor_norm"),
        )
    else:
        v_dim = d_dim

    field_keys: list[str] = []
    seen_fields: set[str] = set()
    per_model_slices: list[list[dict[str, list[Any]]]] = []
    for m in models:
        p1d_list = [p for p in (m.get("profiles_1d") or []) if isinstance(p, dict)]
        m_vecs: list[dict[str, list[Any]]] = []
        for p in p1d_list:
            vecs: dict[str, list[Any]] = {}
            _collect_1d_lists(p, "", frozenset({"grid", "grid_d", "grid_v", "time"}), vecs)
            m_vecs.append(vecs)
            for k in vecs:
                if k not in seen_fields:
                    seen_fields.add(k)
                    field_keys.append(k)
        per_model_slices.append(m_vecs)

    for fk in field_keys:
        flat_rows: list[list[Any] | None] = []
        for m_vecs in per_model_slices:
            for t_idx in range(n_t):
                flat_rows.append(m_vecs[t_idx].get(fk) if t_idx < len(m_vecs) else None)
        stacked = _stack_1d_rows(flat_rows, np).reshape((n_m, n_t, -1))
        dim_choice = v_dim if (fk.endswith("/v") or fk == "v") else d_dim
        dim_len = _coord_len(coords, dim_choice)
        if dim_len is not None and stacked.shape[2] != dim_len:
            dim_choice = f"model/profiles_1d/{fk}_dim"
            coords[dim_choice] = np.arange(stacked.shape[2], dtype=int)
        elif dim_len is None:
            coords[dim_choice] = np.arange(stacked.shape[2], dtype=int)
        path = f"model/profiles_1d/{fk}"
        _add_var(data_vars, path, ("model", "time", dim_choice), stacked, fyo_path=path)

    return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)


def _pf_active_to_xarray(doc: dict[str, Any], ids_name: str, np: Any, xr: Any) -> Any:
    attrs = _base_attrs(doc, ids_name)
    coords: dict[str, Any] = {}
    data_vars: dict[str, Any] = {}

    coils = [c for c in (doc.get("coil") or []) if isinstance(c, dict)]
    if not coils:
        return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)

    raw_names = [
        str(c.get("name") or (c.get("identifier") or {}).get("name") or f"coil_{i}")
        for i, c in enumerate(coils)
    ]
    coords["coil"] = np.asarray(_unique_labels(raw_names), dtype=str)

    time_arr = _extract_time(doc, np)
    if time_arr is None:
        for c in coils:
            for ch in ("current", "voltage"):
                sub = c.get(ch)
                if isinstance(sub, dict) and _is_numeric_or_none_list(sub.get("time")):
                    time_arr = _to_float_array(sub["time"], np)
                    break
            if time_arr is not None:
                break
    if time_arr is not None:
        coords["time"] = ("time", time_arr, _meta_for_path("time"))

    field_keys: list[str] = []
    seen_fields: set[str] = set()
    per_coil_vecs: list[dict[str, list[Any]]] = []
    for c in coils:
        vecs: dict[str, list[Any]] = {}
        _collect_1d_lists(c, "", frozenset({"name", "identifier"}), vecs)
        # Skip per-channel time axis duplicates when they match the main time axis
        filtered = {
            k: v
            for k, v in vecs.items()
            if not k.endswith("/time")
        }
        per_coil_vecs.append(filtered)
        for k in filtered:
            if k not in seen_fields:
                seen_fields.add(k)
                field_keys.append(k)

    for fk in field_keys:
        rows = [cv.get(fk) for cv in per_coil_vecs]
        stacked = _stack_1d_rows(rows, np)
        if time_arr is not None and stacked.shape[1] == len(time_arr):
            second_dim = "time"
        else:
            second_dim = f"coil/{fk}_dim"
            coords[second_dim] = np.arange(stacked.shape[1], dtype=int)
        path = f"coil/{fk}"
        _add_var(data_vars, path, ("coil", second_dim), stacked, fyo_path=path)

    return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)


def _summary_to_xarray(doc: dict[str, Any], ids_name: str, np: Any, xr: Any) -> Any:
    attrs = _base_attrs(doc, ids_name)
    coords: dict[str, Any] = {}
    data_vars: dict[str, Any] = {}

    time_arr = _extract_time(doc, np)
    if time_arr is not None:
        coords["time"] = ("time", time_arr, _meta_for_path("time"))

    vecs: dict[str, list[Any]] = {}
    _collect_1d_lists(doc, "", frozenset({"time"}), vecs)
    n_t = len(time_arr) if time_arr is not None else None

    for path, vals in vecs.items():
        arr = _to_float_array(vals, np)
        if n_t is not None and len(arr) == n_t:
            dim = "time"
        else:
            dim = f"{path}_dim"
            coords[dim] = np.arange(len(arr), dtype=int)
        _add_var(data_vars, path, (dim,), arr, fyo_path=path)

    return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)


def _generic_nested_to_xarray(doc: dict[str, Any], ids_name: str, np: Any, xr: Any) -> Any:
    attrs = _base_attrs(doc, ids_name)
    coords: dict[str, Any] = {}
    data_vars: dict[str, Any] = {}

    time_arr = _extract_time(doc, np)
    if time_arr is not None:
        coords["time"] = ("time", time_arr, _meta_for_path("time"))
    n_t = len(time_arr) if time_arr is not None else None

    def _walk(node: Any, prefix: str) -> None:
        if isinstance(node, dict):
            for k, v in node.items():
                if k in _SKIP_META_KEYS or k == "time":
                    continue
                path = f"{prefix}/{k}" if prefix else k
                if _is_numeric_or_none_list(v):
                    arr = _to_float_array(v, np)
                    if n_t is not None and len(arr) == n_t:
                        dim = "time"
                    else:
                        dim = f"{path}_dim"
                        coords[dim] = np.arange(len(arr), dtype=int)
                    _add_var(data_vars, path, (dim,), arr, fyo_path=path)
                elif isinstance(v, list) and v and all(isinstance(el, list) for el in v):
                    arr2 = np.asarray(
                        [[np.nan if x is None else float(x) for x in row] for row in v],
                        dtype=float,
                    )
                    d0, d1 = f"{path}_dim0", f"{path}_dim1"
                    coords[d0] = np.arange(arr2.shape[0], dtype=int)
                    coords[d1] = np.arange(arr2.shape[1], dtype=int)
                    _add_var(data_vars, path, (d0, d1), arr2, fyo_path=path)
                elif isinstance(v, list) and v and all(isinstance(el, dict) for el in v):
                    item_dim = k
                    labels = _unique_labels(
                        [
                            str(
                                (el.get("identifier") or {}).get("name")
                                or el.get("name")
                                or el.get("label")
                                or f"{k}_{i}"
                            )
                            for i, el in enumerate(v)
                        ]
                    )
                    coords[item_dim] = np.asarray(labels, dtype=str)
                    sub_vecs: list[dict[str, list[Any]]] = []
                    sub_scalars: list[dict[str, float]] = []
                    vec_keys: list[str] = []
                    scalar_keys: list[str] = []
                    for el in v:
                        sv: dict[str, list[Any]] = {}
                        ss: dict[str, float] = {}
                        _collect_1d_lists(el, "", frozenset({"identifier", "name", "label"}), sv)
                        _collect_scalars(el, "", ss)
                        sub_vecs.append(sv)
                        sub_scalars.append(ss)
                        for vk in sv:
                            if vk not in vec_keys:
                                vec_keys.append(vk)
                        for sk in ss:
                            if sk not in scalar_keys:
                                scalar_keys.append(sk)
                    for sk in scalar_keys:
                        arr = np.asarray([ss.get(sk, np.nan) for ss in sub_scalars], dtype=float)
                        sp = f"{path}/{sk}"
                        _add_var(data_vars, sp, (item_dim,), arr, fyo_path=sp)
                    for vk in vec_keys:
                        rows = [sv.get(vk) for sv in sub_vecs]
                        arr = _stack_1d_rows(rows, np)
                        if n_t is not None and arr.shape[1] == n_t:
                            d2 = "time"
                        else:
                            d2 = f"{path}/{vk}_dim"
                            coords[d2] = np.arange(arr.shape[1], dtype=int)
                        vp = f"{path}/{vk}"
                        _add_var(data_vars, vp, (item_dim, d2), arr, fyo_path=vp)
                elif isinstance(v, dict):
                    _walk(v, path)

    _walk(doc, "")
    return xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)


def uq_to_xarray(
    doc: dict[str, Any], ids_name: str = "uq", *, squeeze: bool = False
) -> Any:
    """Convert a DIDA UQ / multi-model envelope record into an ``xarray.Dataset``."""
    np, xr = _require_xarray()
    attrs = _base_attrs(doc, ids_name)
    coords: dict[str, Any] = {}
    data_vars: dict[str, Any] = {}

    uq_block = doc.get("uq") if isinstance(doc.get("uq"), dict) else (
        doc if "posterior_mean" in doc or "posterior_std" in doc else None
    )
    if isinstance(uq_block, dict):
        if isinstance(uq_block.get("method_label"), str):
            attrs["uq_method"] = uq_block["method_label"]
        mean_vals = uq_block.get("posterior_mean")
        n_p = len(mean_vals) if isinstance(mean_vals, list) else 0
        if n_p > 0:
            param_names = uq_block.get("parameter_names") or uq_block.get("labels")
            if isinstance(param_names, list) and len(param_names) == n_p:
                coords["parameter"] = np.asarray([str(x) for x in param_names], dtype=str)
            else:
                coords["parameter"] = np.arange(n_p, dtype=int)
            for key in (
                "posterior_mean",
                "posterior_std",
                "marginal_lower_95",
                "marginal_upper_95",
            ):
                vals = uq_block.get(key)
                if _is_numeric_or_none_list(vals) and len(vals) == n_p:
                    _add_var(
                        data_vars,
                        f"uq/{key}",
                        ("parameter",),
                        _to_float_array(vals, np),
                        fyo_path=f"uq/{key}",
                    )
            cov = uq_block.get("posterior_covariance")
            if isinstance(cov, list) and len(cov) == n_p and all(isinstance(r, list) and len(r) == n_p for r in cov):
                coords["parameter_2"] = coords["parameter"]
                cov_arr = np.asarray(
                    [[np.nan if x is None else float(x) for x in row] for row in cov],
                    dtype=float,
                )
                _add_var(
                    data_vars,
                    "uq/posterior_covariance",
                    ("parameter", "parameter_2"),
                    cov_arr,
                    fyo_path="uq/posterior_covariance",
                )

    mme = doc.get("multi_model_envelope")
    if isinstance(mme, dict):
        for prof_name, entry in mme.items():
            if not isinstance(entry, dict):
                continue
            grid_vals = entry.get("rho_tor_norm") or entry.get("x")
            first_vec = next(
                (
                    entry.get(k)
                    for k in (
                        "ensemble_mean",
                        "aleatoric_std",
                        "epistemic_std",
                        "total_std",
                        "envelope_lower_95",
                        "envelope_upper_95",
                    )
                    if _is_numeric_or_none_list(entry.get(k))
                ),
                None,
            )
            if first_vec is not None:
                dim_name = (
                    f"{prof_name}_rho_tor_norm"
                    if _is_numeric_or_none_list(grid_vals) and len(grid_vals) == len(first_vec)
                    else f"{prof_name}_index"
                )
                if _is_numeric_or_none_list(grid_vals) and len(grid_vals) == len(first_vec):
                    coords[dim_name] = (
                        (dim_name,),
                        _to_float_array(grid_vals, np),
                        _meta_for_path("rho_tor_norm"),
                    )
                else:
                    coords[dim_name] = np.arange(len(first_vec), dtype=int)
                for key in (
                    "ensemble_mean",
                    "aleatoric_std",
                    "epistemic_std",
                    "total_std",
                    "envelope_lower_95",
                    "envelope_upper_95",
                ):
                    vals = entry.get(key)
                    if _is_numeric_or_none_list(vals) and len(vals) == len(first_vec):
                        path = f"multi_model_envelope/{prof_name}/{key}"
                        _add_var(
                            data_vars,
                            path,
                            (dim_name,),
                            _to_float_array(vals, np),
                            fyo_path=path,
                        )
            weights = entry.get("normalized_weights")
            if _is_numeric_or_none_list(weights):
                m_dim = f"{prof_name}_model"
                model_ids = entry.get("model_ids")
                if isinstance(model_ids, list) and len(model_ids) == len(weights):
                    coords[m_dim] = np.asarray([str(x) for x in model_ids], dtype=str)
                else:
                    coords[m_dim] = np.arange(len(weights), dtype=int)
                path = f"multi_model_envelope/{prof_name}/normalized_weights"
                _add_var(
                    data_vars,
                    path,
                    (m_dim,),
                    _to_float_array(weights, np),
                    fyo_path=path,
                    units="1",
                )

    puq = doc.get("profiles_uq")
    if isinstance(puq, dict):
        rho_vals = puq.get("rho_n") or puq.get("rho_tor_norm")
        rho_dim = "rho_tor_norm"
        if _is_numeric_or_none_list(rho_vals):
            coords[rho_dim] = (
                (rho_dim,),
                _to_float_array(rho_vals, np),
                _meta_for_path("rho_tor_norm"),
            )
        for prof_name, entry in puq.items():
            if prof_name in ("rho_n", "rho_tor_norm") or not isinstance(entry, dict):
                continue
            for key in (
                "mean",
                "map",
                "marginal_lower",
                "marginal_upper",
                "simultaneous_lower",
                "simultaneous_upper",
            ):
                vals = entry.get(key)
                if _is_numeric_or_none_list(vals):
                    dim_here = rho_dim
                    dim_len = _coord_len(coords, rho_dim)
                    if dim_len is not None and len(vals) != dim_len:
                        dim_here = f"profiles_uq/{prof_name}_index"
                        coords[dim_here] = np.arange(len(vals), dtype=int)
                    elif dim_len is None:
                        dim_here = f"profiles_uq/{prof_name}_index"
                        coords[dim_here] = np.arange(len(vals), dtype=int)
                    path = f"profiles_uq/{prof_name}/{key}"
                    _add_var(
                        data_vars,
                        path,
                        (dim_here,),
                        _to_float_array(vals, np),
                        fyo_path=path,
                        units=entry.get("unit") if isinstance(entry.get("unit"), str) else None,
                    )

    ds = xr.Dataset(data_vars=data_vars, coords=coords, attrs=attrs)
    if squeeze and "time" in ds.dims and ds.sizes["time"] == 1:
        return ds.isel(time=0)
    return ds


def ids_to_xarray(
    doc: dict[str, Any], ids_name: str = "summary", *, squeeze: bool = False
) -> Any:
    """Convert an FYO (IMAS DD 4.1.1) document dict into an ``xarray.Dataset``."""
    np, xr = _require_xarray()

    fyo_type = str(doc.get("@type") or "").removeprefix("fyo:")
    kind = fyo_type or ids_name

    if kind == "equilibrium" or (not fyo_type and isinstance(doc.get("time_slice"), list)):
        ds = _equilibrium_to_xarray(doc, ids_name, np, xr)
    elif kind == "core_profiles" or (
        not fyo_type and isinstance(doc.get("profiles_1d"), list)
    ):
        ds = _core_profiles_to_xarray(doc, ids_name, np, xr)
    elif kind == "core_sources" or (not fyo_type and isinstance(doc.get("source"), list)):
        ds = _core_sources_to_xarray(doc, ids_name, np, xr)
    elif kind == "core_transport" or (not fyo_type and isinstance(doc.get("model"), list)):
        ds = _core_transport_to_xarray(doc, ids_name, np, xr)
    elif kind == "pf_active" or (not fyo_type and isinstance(doc.get("coil"), list)):
        ds = _pf_active_to_xarray(doc, ids_name, np, xr)
    elif kind == "summary":
        ds = _summary_to_xarray(doc, ids_name, np, xr)
    elif kind == "uq" or "posterior_mean" in doc or "multi_model_envelope" in doc:
        return uq_to_xarray(doc, ids_name=ids_name, squeeze=squeeze)
    else:
        ds = _generic_nested_to_xarray(doc, ids_name, np, xr)

    if squeeze and "time" in ds.dims and ds.sizes["time"] == 1:
        return ds.isel(time=0)
    return ds
