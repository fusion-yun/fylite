"""Structured result and error types for the fylite Python 3.14 SDK."""
from __future__ import annotations

from dataclasses import dataclass, field
import json
import os
from pathlib import Path
from typing import Any


class FyError(RuntimeError):
    """Raised when `fy` CLI execution or a `fy serve stdio` JSON-lines call fails."""

    def __init__(
        self,
        message: str,
        *,
        returncode: int = 1,
        command: list[str] | None = None,
        stage: str | None = None,
        stderr: str = "",
        stdout: str = "",
        record: dict[str, Any] | None = None,
    ) -> None:
        super().__init__(message)
        self.returncode = returncode
        self.command = list(command or [])
        self.stage = stage
        self.stderr = stderr
        self.stdout = stdout
        self.record = record


def extract_scalars(
    record: dict[str, Any], outputs: dict[str, dict[str, Any]] | None = None
) -> dict[str, float]:
    """Extract scalar metrics from `record.jsonld` and `entry.fyo.jsonld`."""
    scalars: dict[str, float] = {}

    def _absorb_summary(container: Any) -> None:
        if isinstance(container, dict):
            summary = container.get("fylite:universal_summary")
            if isinstance(summary, dict):
                for key, value in summary.items():
                    if isinstance(value, (int, float)) and not isinstance(value, bool):
                        scalars[key] = float(value)

    _absorb_summary(record)
    if outputs and isinstance(outputs.get("entry"), dict):
        _absorb_summary(outputs["entry"].get("record"))

    has_output = record.get("has_output")
    if isinstance(has_output, list):
        for item in has_output:
            if not isinstance(item, dict):
                continue
            name = item.get("name")
            val = item.get("numeric_value")
            if (
                isinstance(name, str)
                and isinstance(val, (int, float))
                and not isinstance(val, bool)
            ):
                scalars.setdefault(name, float(val))
    return scalars


def _walk_path(doc: Any, path: str) -> Any:
    cur = doc
    for part in [p for p in path.split("/") if p]:
        if isinstance(cur, dict):
            if part not in cur:
                raise KeyError(f"path segment {part!r} not found while reading {path!r}")
            cur = cur[part]
        elif isinstance(cur, list):
            try:
                idx = int(part)
            except ValueError as exc:
                raise KeyError(
                    f"expected list index at {part!r} while reading {path!r}"
                ) from exc
            cur = cur[idx]
        else:
            raise KeyError(f"cannot traverse into scalar at {part!r} ({path!r})")
    return cur


@dataclass(slots=True)
class FyResult:
    """Result container returned by `FyClient` simulation and analysis runs."""

    mode: str
    record_dir: Path | None = None
    plan: dict[str, Any] = field(default_factory=dict)
    record: dict[str, Any] = field(default_factory=dict)
    outputs: dict[str, dict[str, Any]] = field(default_factory=dict)
    scalars: dict[str, float] = field(default_factory=dict)
    run_state: str = "unknown"
    stdout: str = ""
    stderr: str = ""

    @property
    def trust_badge(self) -> dict[str, Any] | None:
        """Return the ``fylite:trust_badge`` metadata attached to the run, if any."""
        entry = self.outputs.get("entry")
        if isinstance(entry, dict):
            entry_rec = entry.get("record")
            if isinstance(entry_rec, dict) and isinstance(entry_rec.get("fylite:trust_badge"), dict):
                return entry_rec["fylite:trust_badge"]
        badge = self.record.get("fylite:trust_badge")
        return badge if isinstance(badge, dict) else None

    def trust_summary(self) -> str:
        """Format a single-line human-readable summary of :attr:`trust_badge`."""
        badge = self.trust_badge
        if not badge:
            return "trust: unavailable"
        status = badge.get("status", "unknown")
        tier = badge.get("tier", "?")
        cons = badge.get("conservation") or {}
        conserved = str(bool(cons.get("conserved", False))).lower()
        dom = badge.get("domain") or {}
        domain = "extrapolated" if dom.get("extrapolation_flag") else "in"
        bm = badge.get("benchmark") or {}
        commit = str(
            bm.get("revalidation_commit") or bm.get("reference_kernel_commit") or "unknown"
        )[:12]
        return f"trust: [{status}] tier={tier} conserved={conserved} domain={domain} benchmark={commit}"

    @property
    def ids_names(self) -> list[str]:
        """Return the available emitted IDS document names (excluding `entry`)."""
        return sorted(name for name in self.outputs if name != "entry")

    def ids(self, name: str) -> dict[str, Any]:
        """Return a single emitted IDS JSON-LD dictionary by name."""
        if name not in self.outputs:
            available = ", ".join(sorted(self.outputs)) or "<none>"
            raise KeyError(f"IDS {name!r} not in outputs (available: {available})")
        return self.outputs[name]

    def to_numpy(self, ids_name: str = "summary", path: str = "time") -> Any:
        """Convert a vector/tensor leaf in `ids_name` to a NumPy ndarray (lazy import)."""
        try:
            import numpy as np  # type: ignore[import-not-found]
        except ImportError as exc:
            raise ImportError(
                "Optional dependency 'numpy' is required for FyResult.to_numpy(). "
                "Install it with: pip install 'fylite[scientific]'"
            ) from exc

        value = _walk_path(self.ids(ids_name), path)
        return np.asarray(value, dtype=float)

    @classmethod
    def from_record_dir(
        cls,
        record_dir: str | os.PathLike[str],
        *,
        mode: str = "loaded",
        stdout: str = "",
        stderr: str = "",
    ) -> FyResult:
        """Load a saved `fy` run directory (`plan.jsonld`, `record.jsonld`, `*.fyo.jsonld`)."""
        out_dir = Path(record_dir)
        if not out_dir.is_dir():
            raise FileNotFoundError(f"Record directory does not exist: {out_dir}")

        plan_path = out_dir / "plan.jsonld"
        rec_path = out_dir / "record.jsonld"
        plan = json.loads(plan_path.read_text(encoding="utf-8")) if plan_path.is_file() else {}
        record = json.loads(rec_path.read_text(encoding="utf-8")) if rec_path.is_file() else {}

        outputs: dict[str, dict[str, Any]] = {}
        for file in sorted(out_dir.glob("*.fyo.jsonld")):
            stem = file.name.removesuffix(".fyo.jsonld")
            outputs[stem] = json.loads(file.read_text(encoding="utf-8"))

        # Support universal-door records (e.g. `fy run diag`) that embed FYO documents
        # under `record["documents"]` and UQ/diagnostic payload under `record["record"]`.
        if not outputs and isinstance(record.get("documents"), dict):
            outputs = {
                k: v
                for k, v in record["documents"].items()
                if isinstance(v, dict)
            }

        resolved_record = record
        inner_rec = record.get("record")
        if isinstance(inner_rec, dict) and any(
            k in inner_rec
            for k in ("uq", "profiles_uq", "multi_model_envelope", "observations_fit")
        ):
            resolved_record = {**record, **inner_rec}

        run_state = record.get("run_state")
        if not run_state:
            stages = resolved_record.get("stages")
            if isinstance(stages, dict) and stages.get("converged") is True:
                run_state = "succeeded"
            else:
                run_state = "unknown"

        return cls(
            mode=mode,
            record_dir=out_dir,
            plan=plan,
            record=resolved_record,
            outputs=outputs,
            scalars=extract_scalars(resolved_record, outputs),
            run_state=str(run_state),
            stdout=stdout,
            stderr=stderr,
        )

    def to_xarray(self, ids_name: str = "summary", *, squeeze: bool = False) -> Any:
        """Convert an emitted FYO (IMAS DD 4.1.1) IDS or UQ record into an ``xarray.Dataset``."""
        from .xarray_io import ids_to_xarray, uq_to_xarray

        if ids_name == "uq" and "uq" not in self.outputs:
            for candidate in (
                self.record,
                (self.outputs.get("entry") or {}).get("record")
                if isinstance(self.outputs.get("entry"), dict)
                else None,
            ):
                if isinstance(candidate, dict) and (
                    "uq" in candidate or "multi_model_envelope" in candidate
                ):
                    return uq_to_xarray(candidate, ids_name="uq", squeeze=squeeze)

        return ids_to_xarray(self.ids(ids_name), ids_name=ids_name, squeeze=squeeze)

    def plot_equilibrium(self, **kwargs: Any) -> Any:
        """Plot 2D equilibrium flux surfaces / boundary via ``fylite.plot.plot_equilibrium``."""
        from . import plot

        return plot.plot_equilibrium(self, **kwargs)

    def plot_profiles(self, **kwargs: Any) -> Any:
        """Plot 1.5D radial profiles via ``fylite.plot.plot_radial_profiles``."""
        from . import plot

        return plot.plot_radial_profiles(self, **kwargs)

    def plot_timeseries(self, **kwargs: Any) -> Any:
        """Plot pulse scalar / coil time series via ``fylite.plot.plot_timeseries``."""
        from . import plot

        return plot.plot_timeseries(self, **kwargs)

    def plot_posterior(self, **kwargs: Any) -> Any:
        """Plot posterior mean & credible error bands via ``fylite.plot.plot_posterior_band``."""
        from . import plot

        return plot.plot_posterior_band(self, **kwargs)
