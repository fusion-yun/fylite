"""Structured result and error types for the fylite Python 3.14 SDK."""
from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path
from typing import Any


class FyError(RuntimeError):
    """Raised when `fy` CLI execution or a `fy host` JSON-lines call fails."""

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

    def to_xarray(self, ids_name: str = "summary") -> Any:
        """Convert flat numeric vectors in `ids_name` into an `xarray.Dataset` (lazy import)."""
        try:
            import numpy as np  # type: ignore[import-not-found]
            import xarray as xr  # type: ignore[import-not-found]
        except ImportError as exc:
            raise ImportError(
                "Optional dependencies 'xarray' and 'numpy' are required for "
                "FyResult.to_xarray(). Install them with: pip install 'fylite[scientific]'"
            ) from exc

        doc = self.ids(ids_name)
        coords: dict[str, Any] = {}
        data_vars: dict[str, Any] = {}
        time = doc.get("time")
        if isinstance(time, list) and all(isinstance(v, (int, float)) for v in time):
            coords["time"] = np.asarray(time, dtype=float)

        gq = doc.get("global_quantities")
        if isinstance(gq, dict) and "time" in coords:
            n_t = len(coords["time"])
            for name, entry in gq.items():
                if isinstance(entry, dict) and isinstance(entry.get("value"), list):
                    vals = entry["value"]
                    if len(vals) == n_t:
                        data_vars[name] = ("time", np.asarray(vals, dtype=float))

        for name, val in doc.items():
            if name in ("@context", "@id", "@type", "ids_properties", "time", "global_quantities"):
                continue
            if isinstance(val, list) and val and all(isinstance(x, (int, float)) for x in val):
                arr = np.asarray(val, dtype=float)
                dim = "time" if "time" in coords and len(val) == len(coords["time"]) else f"{name}_dim"
                data_vars[name] = (dim, arr)

        return xr.Dataset(data_vars=data_vars, coords=coords)
