"""Unit & integration tests for FYO (IMAS DD 4.1.1) xarray export and fylite[plot]."""
from __future__ import annotations

import ast
import importlib.util
import json
import math
from pathlib import Path
import shutil
import sys
import tempfile
import types
import unittest
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parents[1]
PYTHON_SRC = REPO_ROOT / "python"
if str(PYTHON_SRC) not in sys.path:
    sys.path.insert(0, str(PYTHON_SRC))


def _make_mock_numpy_and_plt() -> tuple[types.ModuleType, types.ModuleType, types.ModuleType, list[dict]]:
    """Build lightweight stdlib fakes for numpy + matplotlib.pyplot so plot logic runs without wheels."""
    calls: list[dict] = []

    class FakeArray:
        def __init__(self, data: object) -> None:
            if isinstance(data, FakeArray):
                self._data = data._data
            else:
                self._data = data

        @property
        def shape(self) -> tuple[int, ...]:
            if isinstance(self._data, list):
                if self._data and isinstance(self._data[0], list):
                    return (len(self._data), len(self._data[0]))
                return (len(self._data),)
            return ()

        def __len__(self) -> int:
            return len(self._data) if isinstance(self._data, list) else 1

        def __iter__(self):
            return iter(self._data)

        def __getitem__(self, item):
            if isinstance(item, FakeArray):
                mask = item._data
                return FakeArray([v for v, m in zip(self._data, mask) if m])
            return self._data[item]

        def __float__(self) -> float:
            return float(self._data)

        def __add__(self, other):
            return self._binop(other, lambda a, b: a + b)

        def __sub__(self, other):
            return self._binop(other, lambda a, b: a - b)

        def __rsub__(self, other):
            return self._binop(other, lambda a, b: b - a)

        def __mul__(self, other):
            return self._binop(other, lambda a, b: a * b)

        def __rmul__(self, other):
            return self.__mul__(other)

        def __and__(self, other):
            o = other._data if isinstance(other, FakeArray) else other
            return FakeArray([bool(a and b) for a, b in zip(self._data, o)])

        def _binop(self, other, op):
            o = other._data if isinstance(other, FakeArray) else other
            if isinstance(self._data, list):
                if isinstance(o, list):
                    return FakeArray([op(a, b) for a, b in zip(self._data, o)])
                return FakeArray([op(a, o) for a in self._data])
            return op(self._data, o)

        def reshape(self, shape: tuple[int, int]) -> FakeArray:
            nr, nz = shape
            flat = list(self._data)
            return FakeArray([flat[i * nz : (i + 1) * nz] for i in range(nr)])

    np_mod = types.ModuleType("numpy")
    np_mod.nan = float("nan")
    np_mod.asarray = lambda seq, dtype=None: FakeArray(
        [
            [float(x) if x is not None else float("nan") for x in row]
            if isinstance(row, list)
            else (float(row) if row is not None and dtype is float else row)
            for row in seq
        ]
        if isinstance(seq, list)
        else (seq._data if isinstance(seq, FakeArray) else seq)
    )
    np_mod.arange = lambda n, dtype=None: FakeArray([float(i) if dtype is float else i for i in range(n)])
    np_mod.linspace = lambda a, b, n: FakeArray(
        [a + (b - a) * i / max(1, n - 1) for i in range(n)]
    )
    np_mod.isfinite = lambda arr: FakeArray([math.isfinite(float(x)) for x in arr]) if isinstance(arr, FakeArray) else math.isfinite(float(arr))
    np_mod.any = lambda arr: any(bool(x) for x in arr)
    np_mod.abs = lambda arr: FakeArray([abs(x) for x in arr]) if isinstance(arr, FakeArray) else abs(arr)
    np_mod.argmin = lambda arr: min(range(len(arr)), key=lambda i: arr[i])
    np_mod.append = lambda arr, val: FakeArray(list(arr) + [val])
    np_mod.meshgrid = lambda r, z, indexing="xy": (
        FakeArray([[float(rv) for _ in z] for rv in r]),
        FakeArray([[float(zv) for zv in z] for _ in r]),
    )

    class FakeLine:
        def get_color(self) -> str:
            return "tab:blue"

    class FakeAxes:
        def __init__(self, fig: FakeFigure, idx: int) -> None:
            self.figure = fig
            self._idx = idx
            self._labels: list[str] = []
            self.visible = True

        def _rec(self, kind: str, *args, **kwargs) -> None:
            calls.append({"kind": kind, "ax": self._idx, "args": args, "kwargs": kwargs})
            if "label" in kwargs and kwargs["label"]:
                self._labels.append(str(kwargs["label"]))

        def contourf(self, *args, **kwargs):
            self._rec("contourf", *args, **kwargs)
            return "cf"

        def contour(self, *args, **kwargs):
            self._rec("contour", *args, **kwargs)
            return "cs"

        def plot(self, *args, **kwargs):
            self._rec("plot", *args, **kwargs)
            return [FakeLine()]

        def scatter(self, *args, **kwargs):
            self._rec("scatter", *args, **kwargs)

        def fill_between(self, *args, **kwargs):
            self._rec("fill_between", *args, **kwargs)

        def errorbar(self, *args, **kwargs):
            self._rec("errorbar", *args, **kwargs)

        def set_aspect(self, *args, **kwargs):
            self._rec("set_aspect", *args, **kwargs)

        def set_xlabel(self, lbl):
            self._rec("set_xlabel", lbl)

        def set_ylabel(self, lbl):
            self._rec("set_ylabel", lbl)

        def set_title(self, title):
            self._rec("set_title", title)

        def set_xticks(self, ticks):
            self._rec("set_xticks", ticks)

        def set_xticklabels(self, labels, **kwargs):
            self._rec("set_xticklabels", labels, **kwargs)

        def grid(self, *args, **kwargs):
            pass

        def legend(self, *args, **kwargs):
            self._rec("legend", *args, **kwargs)

        def get_legend_handles_labels(self):
            return self._labels, self._labels

        def set_visible(self, vis: bool):
            self.visible = vis

    class FakeAxesArray:
        def __init__(self, items: list[FakeAxes]) -> None:
            self.flat = items

    class FakeFigure:
        def __init__(self, axes_list: list[FakeAxes]) -> None:
            self.axes = axes_list

        def colorbar(self, mappable, ax=None, label=None):
            calls.append({"kind": "colorbar", "label": label})

        def suptitle(self, title: str):
            calls.append({"kind": "suptitle", "title": title})

        def savefig(self, path, **kwargs):
            calls.append({"kind": "savefig", "path": str(path), "kwargs": kwargs})
            Path(path).write_bytes(b"FAKEPNG")

    plt_mod = types.ModuleType("matplotlib.pyplot")

    def _subplots(nrows=1, ncols=1, figsize=None, squeeze=True):
        fig = FakeFigure([])
        axes = [FakeAxes(fig, i) for i in range(nrows * ncols)]
        fig.axes = axes
        if squeeze:
            if nrows * ncols == 1:
                return fig, axes[0]
            if nrows == 1 or ncols == 1:
                return fig, tuple(axes)
        return fig, FakeAxesArray(axes)

    plt_mod.subplots = _subplots
    plt_mod.close = lambda fig=None: None

    mpl_mod = types.ModuleType("matplotlib")
    mpl_mod.pyplot = plt_mod
    return np_mod, mpl_mod, plt_mod, calls


class PureStdlibAndDependencyGateTest(unittest.TestCase):
    def test_import_fylite_and_plot_stay_pure_stdlib(self) -> None:
        had_np = "numpy" in sys.modules
        had_xr = "xarray" in sys.modules
        had_mpl = "matplotlib" in sys.modules

        import fylite
        from fylite import plot  # noqa: F401

        self.assertTrue(hasattr(fylite, "data"))
        self.assertTrue(hasattr(fylite, "run"))
        self.assertTrue(hasattr(fylite, "plot"))
        if not had_np:
            self.assertNotIn("numpy", sys.modules)
        if not had_xr:
            self.assertNotIn("xarray", sys.modules)
        if not had_mpl:
            self.assertNotIn("matplotlib", sys.modules)

    def test_missing_optional_deps_error_messages(self) -> None:
        from fylite import FyResult, plot

        res = FyResult(
            mode="0d-design",
            outputs={"summary": {"@type": "fyo:summary", "time": [0.0, 0.1]}},
        )
        with mock.patch.dict(sys.modules, {"xarray": None, "numpy": None}):
            with self.assertRaisesRegex(ImportError, r"fylite\[scientific\]"):
                res.to_xarray("summary")

        with mock.patch.dict(
            sys.modules, {"matplotlib": None, "matplotlib.pyplot": None, "numpy": None}
        ):
            with self.assertRaisesRegex(ImportError, r"fylite\[plot\]"):
                plot.plot_timeseries(res)

    def test_data_load_missing_dir_raises(self) -> None:
        import fylite

        with self.assertRaises(FileNotFoundError):
            fylite.data("load", "/tmp/nonexistent-fylite-record-dir-xyz-999")


@unittest.skipIf(
    importlib.util.find_spec("xarray") is None or importlib.util.find_spec("numpy") is None,
    "xarray and numpy (fylite[scientific]) are not installed in this interpreter",
)
class FyoXarrayIntegrationTest(unittest.TestCase):
    def test_evolve_15d_all_fyo_ids_to_xarray(self) -> None:
        import numpy as np
        import fylite as fy

        tmp = Path(tempfile.mkdtemp(prefix="py-sdk-fyo-xr-"))
        try:
            res = fy.run(
                "1.5d-evolve",
                device="generic-d",
                ip_a=600_000,
                t_end_s=0.04,
                dt_s=0.02,
                record_dir=tmp / "pulse",
            )
            self.assertEqual(res.run_state, "succeeded")

            # Reload via fy.data("load", ...)
            reloaded = fy.data("load", tmp / "pulse")
            self.assertEqual(reloaded.ids_names, res.ids_names)

            # 1. equilibrium (1.5D profiles + boundary + x_point + strike_point + global_quantities)
            ds_eq = reloaded.to_xarray("equilibrium")
            self.assertEqual(ds_eq.attrs["fyo_type"], "fyo:equilibrium")
            self.assertEqual(ds_eq.attrs["dd_version"], "4.1.1")
            self.assertEqual(ds_eq["time_slice/global_quantities/ip"].dims, ("time",))
            self.assertEqual(ds_eq["time_slice/global_quantities/ip"].attrs["units"], "A")
            self.assertEqual(
                ds_eq["time_slice/profiles_1d/q"].dims, ("time", "rho_tor_norm")
            )
            self.assertEqual(
                ds_eq["time_slice/boundary/outline/r"].dims, ("time", "boundary_point")
            )
            self.assertIn("time_slice/boundary/x_point/r", ds_eq.data_vars)
            self.assertIn("time_slice/boundary/strike_point/r", ds_eq.data_vars)

            # 2. core_profiles (electrons + multi-ion species)
            ds_cp = reloaded.to_xarray("core_profiles")
            self.assertEqual(ds_cp.attrs["fyo_type"], "fyo:core_profiles")
            self.assertEqual(
                ds_cp["profiles_1d/electrons/temperature"].dims,
                ("time", "rho_tor_norm"),
            )
            self.assertEqual(
                ds_cp["profiles_1d/electrons/temperature"].attrs["units"], "eV"
            )
            self.assertEqual(
                ds_cp["profiles_1d/ion/temperature"].dims,
                ("time", "ion", "rho_tor_norm"),
            )
            self.assertIn("D", list(ds_cp.coords["ion"].values))

            # 3. core_sources
            ds_cs = reloaded.to_xarray("core_sources")
            self.assertEqual(ds_cs.attrs["fyo_type"], "fyo:core_sources")
            self.assertEqual(
                ds_cs["source/profiles_1d/electrons/energy"].dims,
                ("source", "time", "rho_tor_norm"),
            )

            # 4. core_transport
            ds_ct = reloaded.to_xarray("core_transport")
            self.assertEqual(ds_ct.attrs["fyo_type"], "fyo:core_transport")
            self.assertEqual(
                ds_ct["model/profiles_1d/electrons/energy/d"].dims,
                ("model", "time", "rho_tor_norm"),
            )

            # 5. pf_active
            ds_pf = reloaded.to_xarray("pf_active")
            self.assertEqual(ds_pf.attrs["fyo_type"], "fyo:pf_active")
            self.assertEqual(ds_pf["coil/current/data"].dims, ("coil", "time"))
            self.assertEqual(ds_pf["coil/current/data"].attrs["units"], "A")

            # 6. summary (handles leading None in power_radiated cleanly)
            ds_sum = reloaded.to_xarray("summary")
            self.assertEqual(ds_sum.attrs["fyo_type"], "fyo:summary")
            self.assertIn("global_quantities/ip/value", ds_sum.data_vars)
            self.assertEqual(ds_sum["global_quantities/ip/value"].attrs["units"], "A")
            self.assertIn("global_quantities/power_radiated/value", ds_sum.data_vars)
            prad = ds_sum["global_quantities/power_radiated/value"].values
            self.assertTrue(np.isnan(prad[0]))
            self.assertTrue(np.all(np.isfinite(prad[1:])))
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_eq_solovev_2d_equilibrium_and_squeeze(self) -> None:
        import fylite as fy

        tmp = Path(tempfile.mkdtemp(prefix="py-sdk-solovev-"))
        try:
            res = fy.run("eq/solovev", nr=33, record_dir=tmp)
            self.assertEqual(res.run_state, "succeeded")

            ds = res.to_xarray("equilibrium")
            self.assertEqual(ds.attrs["fyo_type"], "fyo:equilibrium")
            self.assertEqual(ds.attrs["fylite:psi_convention"], 17)
            self.assertEqual(ds["time_slice/profiles_2d/psi"].dims, ("time", "r", "z"))
            self.assertEqual(ds["time_slice/profiles_2d/psi"].shape, (1, 33, 33))
            self.assertEqual(ds["time_slice/profiles_2d/psi"].attrs["units"], "Wb")
            self.assertIn("time_slice/profiles_1d/pressure", ds.data_vars)
            self.assertIn("time_slice/profiles_1d/q", ds.data_vars)

            ds_sq = res.to_xarray("equilibrium", squeeze=True)
            self.assertEqual(ds_sq["time_slice/profiles_2d/psi"].dims, ("r", "z"))
            self.assertEqual(ds_sq["time_slice/profiles_2d/psi"].shape, (33, 33))
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_fyo_edge_cases_flat_2d_time_varying_grid_errors_and_uq(self) -> None:
        import numpy as np
        from fylite import FyResult

        # 1. Flat 1D psi reshaped to (nr, nz), unequal boundary lengths, time-varying rho_tor_norm
        eq_doc = {
            "@type": "fyo:equilibrium",
            "ids_properties": {"homogeneous_time": 1, "version_put": {"data_dictionary": "4.1.1"}},
            "vacuum_toroidal_field": {"r0": 1.85, "b0": 5.3},
            "time_slice": [
                {
                    "time": 0.0,
                    "boundary": {"outline": {"r": [1.5, 2.0, 1.5], "z": [-0.5, 0.0, 0.5]}},
                    "profiles_1d": {"rho_tor_norm": [0.0, 0.5, 1.0], "psi": [0.9, 0.4, 0.0], "q": [1.0, 2.0, 3.5]},
                    "profiles_2d": [{"grid": {"dim1": [1.0, 2.0], "dim2": [-1.0, 0.0, 1.0]}, "psi": [1, 2, 3, 4, 5, 6]}],
                },
                {
                    "time": 0.1,
                    "boundary": {"outline": {"r": [1.5, 2.1], "z": [-0.4, 0.4]}},
                    "profiles_1d": {"rho_tor_norm": [0.0, 0.6, 1.0], "psi": [0.95, 0.45, 0.0], "q": [1.1, 2.2, 3.8]},
                    "profiles_2d": [{"grid": {"dim1": [1.0, 2.0], "dim2": [-1.0, 0.0, 1.0]}, "psi": [2, 3, 4, 5, 6, 7]}],
                },
            ],
        }
        cp_doc = {
            "@type": "fyo:core_profiles",
            "time": [0.0, 0.1],
            "profiles_1d": [
                {
                    "grid": {"rho_tor_norm": [0.0, 1.0]},
                    "electrons": {
                        "temperature": [2000.0, 100.0],
                        "temperature_error_upper": [100.0, 20.0],
                        "temperature_error_lower": [80.0, 15.0],
                    },
                    "ion": [
                        {"label": "D", "density": [5e19, 1e19]},
                        {"label": "He", "density": [2e18, 5e17]},
                    ],
                },
                {
                    "grid": {"rho_tor_norm": [0.0, 1.0]},
                    "electrons": {
                        "temperature": [2200.0, 120.0],
                        "temperature_error_upper": [110.0, 22.0],
                        "temperature_error_lower": [90.0, 18.0],
                    },
                    "ion": [{"label": "D", "density": [5.2e19, 1.1e19]}],
                },
            ],
        }
        uq_record = {
            "uq": {
                "method_label": "local_laplace",
                "parameter_names": ["te0", "ne0"],
                "posterior_mean": [3000.0, 5e19],
                "posterior_std": [120.0, 2e18],
                "marginal_lower_95": [2760.0, 4.6e19],
                "marginal_upper_95": [3240.0, 5.4e19],
            },
            "multi_model_envelope": {
                "te": {
                    "model_ids": ["mtanh/sauter", "bspline/redl"],
                    "normalized_weights": [0.7, 0.3],
                    "ensemble_mean": [2800.0, 1500.0, 200.0],
                    "aleatoric_std": [90.0, 60.0, 20.0],
                    "epistemic_std": [70.0, 40.0, 10.0],
                    "total_std": [114.0, 72.0, 22.0],
                    "envelope_lower_95": [2570.0, 1350.0, 155.0],
                    "envelope_upper_95": [3030.0, 1650.0, 245.0],
                }
            },
            "profiles_uq": {
                "rho_n": [0.0, 0.5, 1.0],
                "te": {
                    "mean": [2800.0, 1500.0, 200.0],
                    "marginal_lower": [2600.0, 1400.0, 170.0],
                    "marginal_upper": [3000.0, 1600.0, 230.0],
                },
            },
        }
        generic_doc = {
            "@type": "fyo:thomson_scattering",
            "time": [0.0, 0.1],
            "channel": [
                {"name": "TS0", "t_e": {"data": [2100.0, 2200.0], "data_error_upper": [50.0, 55.0]}},
                {"name": "TS1", "t_e": {"data": [900.0, 950.0], "data_error_upper": [30.0, 32.0]}},
            ],
        }

        res = FyResult(
            mode="test",
            record=uq_record,
            outputs={
                "equilibrium": eq_doc,
                "core_profiles": cp_doc,
                "thomson_scattering": generic_doc,
            },
        )

        ds_eq = res.to_xarray("equilibrium")
        self.assertEqual(ds_eq["time_slice/profiles_2d/psi"].shape, (2, 2, 3))
        self.assertIn("time_slice/profiles_1d/psi", ds_eq.data_vars)
        self.assertEqual(ds_eq["time_slice/profiles_1d/q"].dims, ("time", "rho_index"))
        self.assertTrue(np.isnan(ds_eq["time_slice/boundary/outline/r"].values[1, 2]))
        self.assertEqual(ds_eq.attrs["vacuum_toroidal_field_b0"], 5.3)

        all_none_summary = FyResult(
            mode="0d-design",
            outputs={
                "summary": {
                    "@type": "fyo:summary",
                    "time": [0.0, 0.1],
                    "global_quantities": {"power_radiated": {"value": [None, None]}},
                }
            },
        ).to_xarray("summary")
        self.assertTrue(np.all(np.isnan(all_none_summary["global_quantities/power_radiated/value"].values)))

        ds_cp = res.to_xarray("core_profiles")
        self.assertIn("profiles_1d/electrons/temperature_error_upper", ds_cp.data_vars)
        self.assertEqual(
            ds_cp["profiles_1d/electrons/temperature_error_upper"].attrs["units"], "eV"
        )
        self.assertEqual(list(ds_cp.coords["ion"].values), ["D", "He"])
        self.assertTrue(np.isnan(ds_cp["profiles_1d/ion/density"].values[1, 1, 0]))

        ds_uq = res.to_xarray("uq")
        self.assertEqual(ds_uq.attrs["uq_method"], "local_laplace")
        self.assertIn("uq/posterior_mean", ds_uq.data_vars)
        self.assertIn("multi_model_envelope/te/total_std", ds_uq.data_vars)
        self.assertIn("profiles_uq/te/marginal_upper", ds_uq.data_vars)

        ds_ts = res.to_xarray("thomson_scattering")
        self.assertEqual(ds_ts["channel/t_e/data"].dims, ("channel", "time"))
        self.assertEqual(list(ds_ts.coords["channel"].values), ["TS0", "TS1"])


class PlotModuleMockedAndRealTest(unittest.TestCase):
    def _sample_results(self):
        from fylite import FyResult

        eq_2d = {
            "@type": "fyo:equilibrium",
            "time": [0.0],
            "time_slice": [
                {
                    "time": 0.0,
                    "boundary": {
                        "outline": {"r": [1.5, 2.1, 1.5, 1.2], "z": [-0.5, 0.0, 0.5, 0.0]},
                        "x_point": [{"r": 1.6, "z": -0.6}],
                        "strike_point": [{"r": 1.55, "z": -0.7}],
                    },
                    "global_quantities": {"magnetic_axis": {"r": 1.7, "z": 0.0}, "ip": 600000.0},
                    "profiles_1d": {"rho_tor_norm": [0.0, 0.5, 1.0], "q": [1.05, 1.8, 3.6]},
                    "profiles_2d": [
                        {
                            "grid": {"dim1": [1.2, 1.7, 2.2], "dim2": [-0.6, 0.0, 0.6]},
                            "psi": [[0.1, 0.2, 0.1], [0.2, 0.8, 0.2], [0.1, 0.2, 0.1]],
                        }
                    ],
                }
            ],
        }
        eq_15d = {
            "@type": "fyo:equilibrium",
            "time": [0.0, 0.02],
            "time_slice": [
                {
                    "time": 0.0,
                    "boundary": {"outline": {"r": [1.5, 2.0, 1.5], "z": [-0.4, 0.0, 0.4]}},
                    "global_quantities": {"magnetic_axis": {"r": 1.75, "z": 0.0}, "ip": 5.5e5},
                    "profiles_1d": {"rho_tor_norm": [0.0, 0.5, 1.0], "q": [1.1, 1.9, 3.5]},
                },
                {
                    "time": 0.02,
                    "boundary": {"outline": {"r": [1.5, 2.0, 1.5], "z": [-0.4, 0.0, 0.4]}},
                    "global_quantities": {"magnetic_axis": {"r": 1.76, "z": 0.01}, "ip": 6.0e5},
                    "profiles_1d": {"rho_tor_norm": [0.0, 0.5, 1.0], "q": [1.05, 1.85, 3.4]},
                },
            ],
        }
        cp = {
            "@type": "fyo:core_profiles",
            "time": [0.0, 0.02],
            "profiles_1d": [
                {
                    "grid": {"rho_tor_norm": [0.0, 0.5, 1.0]},
                    "electrons": {
                        "temperature": [2800.0, 1400.0, 180.0],
                        "temperature_error_upper": [120.0, 80.0, 20.0],
                        "density": [5e19, 3.5e19, 1e19],
                    },
                    "t_i_average": [2200.0, 1100.0, 160.0],
                    "q": [1.1, 1.9, 3.5],
                },
                {
                    "grid": {"rho_tor_norm": [0.0, 0.5, 1.0]},
                    "electrons": {
                        "temperature": [3000.0, 1500.0, 200.0],
                        "temperature_error_upper": [130.0, 85.0, 22.0],
                        "density": [5.2e19, 3.7e19, 1.1e19],
                    },
                    "t_i_average": [2400.0, 1200.0, 180.0],
                    "q": [1.05, 1.85, 3.4],
                },
            ],
        }
        summary = {
            "@type": "fyo:summary",
            "time": [0.0, 0.02],
            "global_quantities": {
                "ip": {"value": [5.5e5, 6.0e5]},
                "power_radiated": {"value": [None, None]},
                "q_95": {"value": [3.5, 3.4]},
            },
        }
        uq_rec = {
            "profiles_uq": {
                "rho_n": [0.0, 0.5, 1.0],
                "te": {
                    "mean": [2900.0, 1450.0, 190.0],
                    "marginal_lower": [2750.0, 1360.0, 165.0],
                    "marginal_upper": [3050.0, 1540.0, 215.0],
                    "simultaneous_lower": [2700.0, 1320.0, 155.0],
                    "simultaneous_upper": [3100.0, 1580.0, 225.0],
                },
            },
            "multi_model_envelope": {
                "ne": {
                    "model_ids": ["mtanh", "bspline"],
                    "normalized_weights": [0.6, 0.4],
                    "ensemble_mean": [5e19, 3.6e19, 1.0e19],
                    "aleatoric_std": [1.5e18, 1.0e18, 4e17],
                    "epistemic_std": [1.0e18, 8.0e17, 2e17],
                    "total_std": [1.8e18, 1.3e18, 4.5e17],
                }
            },
            "observations_fit": [
                {"rho_n": 0.1, "measured": 2820.0, "sigma": 90.0},
                {"rho_n": 0.6, "measured": 1250.0, "sigma": 60.0},
            ],
            "observations_holdout": [
                {"rho_n": 0.45, "measured": 1520.0, "sigma": 80.0},
            ],
        }
        res_2d = FyResult(mode="eq", outputs={"equilibrium": eq_2d})
        res_pulse = FyResult(
            mode="1.5d-evolve",
            outputs={"equilibrium": eq_15d, "core_profiles": cp, "summary": summary},
            record=uq_rec,
        )
        return res_2d, res_pulse

    def test_all_four_plot_functions_with_mocked_matplotlib(self) -> None:
        from fylite import plot

        res_2d, res_pulse = self._sample_results()
        fake_np, fake_mpl, fake_plt, calls = _make_mock_numpy_and_plt()
        tmp = Path(tempfile.mkdtemp(prefix="py-plot-mock-"))

        try:
            with mock.patch.dict(
                sys.modules,
                {"numpy": fake_np, "matplotlib": fake_mpl, "matplotlib.pyplot": fake_plt},
            ):
                # 1. 2D equilibrium + q profile + save_path
                out_eq = tmp / "eq.png"
                fig, axes = res_2d.plot_equilibrium(show_q_profile=True, save_path=out_eq)
                self.assertEqual(len(axes), 2)
                self.assertTrue(out_eq.is_file())
                kinds = [c["kind"] for c in calls]
                self.assertIn("contourf", kinds)
                self.assertIn("colorbar", kinds)
                self.assertIn("scatter", kinds)

                # 2. 1.5D equilibrium graceful fallback (no profiles_2d)
                calls.clear()
                res_pulse.plot_equilibrium(filled=False)
                kinds_15d = [c["kind"] for c in calls]
                self.assertNotIn("contourf", kinds_15d)
                self.assertIn("plot", kinds_15d)

                # 3. Radial profiles (multi-time + uncertainty bands)
                calls.clear()
                fig_p, axes_p = res_pulse.plot_profiles(time_index=[0, -1])
                self.assertGreaterEqual(len(axes_p), 4)
                kinds_p = [c["kind"] for c in calls]
                self.assertIn("fill_between", kinds_p)

                # 4. Timeseries (auto-skips all-None power_radiated)
                calls.clear()
                fig_t, axes_t = res_pulse.plot_timeseries()
                plot_calls = [c for c in calls if c["kind"] == "plot"]
                self.assertEqual(len(plot_calls), 2)

                # 5. Posterior band from DIDA profiles_uq + fit/holdout errorbars
                calls.clear()
                res_pulse.plot_posterior(profile="te")
                kinds_uq = [c["kind"] for c in calls]
                self.assertIn("fill_between", kinds_uq)
                self.assertIn("errorbar", kinds_uq)

                # 6. Posterior band from multi_model_envelope (aleatoric + total)
                calls.clear()
                plot.plot_posterior_band(res_pulse.record, profile="ne")
                fill_labels = [
                    c["kwargs"].get("label", "")
                    for c in calls
                    if c["kind"] == "fill_between"
                ]
                self.assertTrue(any("aleatoric" in lbl for lbl in fill_labels))

                # 7. Posterior band from explicit arrays
                calls.clear()
                plot.plot_posterior_band(
                    x=[0.0, 0.5, 1.0],
                    mean=[10.0, 5.0, 1.0],
                    std=[1.0, 0.5, 0.2],
                    title="Explicit band",
                )
                self.assertEqual(
                    len([c for c in calls if c["kind"] == "fill_between"]), 2
                )

            # 8. If xarray is available, verify duck-typed Dataset inputs work with mocked matplotlib
            if importlib.util.find_spec("xarray") is not None and importlib.util.find_spec("numpy") is not None:
                import numpy as real_np

                ds_eq = res_2d.to_xarray("equilibrium")
                ds_cp = res_pulse.to_xarray("core_profiles")
                ds_sum = res_pulse.to_xarray("summary")
                with mock.patch.dict(
                    sys.modules,
                    {"numpy": real_np, "matplotlib": fake_mpl, "matplotlib.pyplot": fake_plt},
                ):
                    calls.clear()
                    plot.plot_equilibrium(ds_eq, show_q_profile=True)
                    plot.plot_radial_profiles(ds_cp, time_index=[0, -1])
                    plot.plot_timeseries(ds_sum)
                    plot.plot_posterior_band(ds_cp, profile="profiles_1d/electrons/temperature")
                    self.assertIn("contourf", [c["kind"] for c in calls])
                    self.assertIn("fill_between", [c["kind"] for c in calls])
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    @unittest.skipIf(
        importlib.util.find_spec("matplotlib") is None
        or importlib.util.find_spec("numpy") is None,
        "matplotlib and numpy (fylite[plot]) are not installed in this interpreter",
    )
    def test_real_matplotlib_agg_render(self) -> None:
        import matplotlib

        matplotlib.use("Agg")
        import fylite as fy

        res_2d, res_pulse = self._sample_results()
        tmp = Path(tempfile.mkdtemp(prefix="py-plot-real-"))
        try:
            p1 = tmp / "eq.png"
            p2 = tmp / "prof.png"
            p3 = tmp / "ts.png"
            p4 = tmp / "post.png"
            res_2d.plot_equilibrium(show_q_profile=True, save_path=p1)
            res_pulse.plot_profiles(time_index=[0, -1], save_path=p2)
            res_pulse.plot_timeseries(save_path=p3)
            res_pulse.plot_posterior(profile="te", save_path=p4)
            for p in (p1, p2, p3, p4):
                self.assertTrue(p.is_file() and p.stat().st_size > 1000, p)

            if importlib.util.find_spec("xarray") is not None:
                ds_eq = res_2d.to_xarray("equilibrium")
                fy.plot.plot_equilibrium(ds_eq, save_path=tmp / "eq_ds.png")
                self.assertTrue((tmp / "eq_ds.png").stat().st_size > 1000)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)


class ScenarioNotebooksAndDiagRecordTest(unittest.TestCase):
    NOTEBOOK_NAMES = (
        "01_design_0d_generic_d.ipynb",
        "02_equilibrium_2d_solovev.ipynb",
        "03_evolve_15d_generic_st.ipynb",
        "04_diag_reconstruct_uq.ipynb",
    )

    def test_diag_universal_door_record_loading(self) -> None:
        import fylite as fy

        diag_dir = REPO_ROOT / "scenario" / "diag" / "generic-d-reconstruct" / "output"
        res = fy.data("load", diag_dir, mode="diag-reconstruct")
        self.assertEqual(res.run_state, "succeeded")
        self.assertTrue(
            {"equilibrium", "core_profiles", "core_sources", "core_transport"}.issubset(
                res.ids_names
            )
        )
        self.assertIn("uq", res.record)
        self.assertIn("profiles_uq", res.record)

        if importlib.util.find_spec("xarray") is not None:
            ds_eq = res.to_xarray("equilibrium")
            self.assertEqual(ds_eq["time_slice/profiles_2d/psi"].ndim, 3)
            ds_cp = res.to_xarray("core_profiles")
            self.assertIn("profiles_1d/electrons/temperature", ds_cp.data_vars)
            ds_cs = res.to_xarray("core_sources")
            self.assertIn("source/profiles_1d/electrons/energy", ds_cs.data_vars)
            ds_ct = res.to_xarray("core_transport")
            self.assertIn("model/profiles_1d/electrons/energy/d", ds_ct.data_vars)
            ds_uq = res.to_xarray("uq")
            self.assertIn("uq/posterior_mean", ds_uq.data_vars)
            self.assertIn("profiles_uq/te/mean", ds_uq.data_vars)

    def test_scenario_notebooks_structure_syntax_and_execution(self) -> None:
        nb_dir = REPO_ROOT / "python" / "notebooks"
        self.assertTrue((nb_dir / "README.md").is_file())
        self.assertFalse((REPO_ROOT / "scenario" / "notebooks").exists())

        for name in self.NOTEBOOK_NAMES:
            path = nb_dir / name
            self.assertTrue(path.is_file(), f"Missing notebook: {path}")
            nb = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(nb.get("nbformat"), 4)
            cells = nb.get("cells") or []
            self.assertTrue(any(c.get("cell_type") == "markdown" for c in cells))
            code_cells = [c for c in cells if c.get("cell_type") == "code"]
            self.assertGreaterEqual(len(code_cells), 3)
            for idx, cell in enumerate(code_cells):
                src = "".join(cell.get("source") or [])
                ast.parse(src, filename=f"{name}#cell{idx}")

        # Execute every notebook cell end-to-end when xarray & numpy are installed
        if (
            importlib.util.find_spec("xarray") is not None
            and importlib.util.find_spec("numpy") is not None
        ):
            import numpy as real_np

            _, fake_mpl, fake_plt, calls = _make_mock_numpy_and_plt()
            with mock.patch.dict(
                sys.modules,
                {"numpy": real_np, "matplotlib": fake_mpl, "matplotlib.pyplot": fake_plt},
            ):
                for name in self.NOTEBOOK_NAMES:
                    nb = json.loads((nb_dir / name).read_text(encoding="utf-8"))
                    ns: dict[str, object] = {"__name__": "__main__"}
                    calls.clear()
                    for idx, cell in enumerate(nb["cells"]):
                        if cell.get("cell_type") == "code":
                            src = "".join(cell["source"])
                            exec(compile(src, f"{name}#cell{idx}", "exec"), ns)
                    self.assertTrue(
                        any(c["kind"] in ("plot", "contourf") for c in calls),
                        f"Notebook {name} did not invoke any plot call",
                    )


if __name__ == "__main__":
    unittest.main()
