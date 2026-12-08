"""fylite — Python 3.14 SDK over in-process `fylite._native` (PyO3/FYO) with `fy` CLI fallback.

Public top-level verbs (six orthogonal verbs + `help`):
`run`, `data`, `list`, `validate`, `doctor`, `serve`, and `help`.
"""
from __future__ import annotations

import os
from typing import Any

from . import external, plot, tight_coupling
from .client import RETIRED_API, FyClient, has_native_backend, resolve_fy_binary
from .result import FyError, FyResult

__all__ = [
    "FyClient",
    "FyError",
    "FyResult",
    "data",
    "doctor",
    "external",
    "has_native_backend",
    "help",
    "list",
    "plot",
    "resolve_fy_binary",
    "run",
    "serve",
    "tight_coupling",
    "validate",
]


def _default_client() -> FyClient:
    return FyClient()


def run(
    target: str | os.PathLike[str],
    *args: Any,
    device: str | None = None,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    snapshot_every: float | None = None,
    resume: str | os.PathLike[str] | None = None,
    observations: str | os.PathLike[str] | None = None,
    shot: int | None = None,
    time: float | str | None = None,
    **overrides: Any,
) -> FyResult | dict[str, Any]:
    """Single calculation execution entrypoint (`fy run <target>`)."""
    return _default_client().run(
        target,
        *args,
        device=device,
        record_dir=record_dir,
        dry_run=dry_run,
        snapshot_every=snapshot_every,
        resume=resume,
        observations=observations,
        shot=shot,
        time=time,
        **overrides,
    )


def data(action: str, *args: Any, **kwargs: Any) -> Any:
    """Single data, record-loading, and device-asset entrypoint (`fy data <action>`)."""
    return _default_client().data(action, *args, **kwargs)


def list(kind: str = "devices") -> Any:  # noqa: A001 - mirrors `fy list`
    """Read-only resource discovery (`fy list <kind>`)."""
    return _default_client().list(kind)


def validate(
    *,
    device: str | dict[str, Any] | None = None,
    plan: str | os.PathLike[str] | dict[str, Any] | None = None,
    observations: str | os.PathLike[str] | dict[str, Any] | None = None,
    cert: str | os.PathLike[str] | dict[str, Any] | None = None,
    require_circuit: bool = False,
    require_magnetics: bool = False,
) -> dict[str, Any]:
    """Static pre-flight validation (`fy validate`)."""
    return _default_client().validate(
        device=device,
        plan=plan,
        observations=observations,
        cert=cert,
        require_circuit=require_circuit,
        require_magnetics=require_magnetics,
    )


def doctor() -> dict[str, Any]:
    """Runtime environment and capability check (`fy doctor --json`)."""
    return _default_client().doctor()


def serve(transport: str = "stdio") -> FyClient:
    """Persistent service / stdio bridge entrypoint (`fy serve <transport>`)."""
    return _default_client().serve(transport)


def help(topic: str | None = None) -> str:  # noqa: A001 - mirrors `fy help`
    """Return six-verbs + help usage documentation."""
    return _default_client().help(topic)


def __getattr__(name: str) -> Any:
    if name in RETIRED_API:
        raise AttributeError(
            f"fylite.{name} was retired (six verbs + help); "
            f"{RETIRED_API[name]}"
        )
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
