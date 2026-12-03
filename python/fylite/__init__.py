"""fylite — lightweight Python 3.14 SDK over the native Rust `fy` CLI and `fy host`."""
from __future__ import annotations

import os
from typing import Any

from .client import FyClient, resolve_fy_binary
from .result import FyError, FyResult

__all__ = [
    "FyClient",
    "FyError",
    "FyResult",
    "assimilate",
    "design_0d",
    "doctor",
    "evolve_15d",
    "list_devices",
    "list_scenarios",
    "reconstruct",
    "resolve_fy_binary",
    "run_config",
    "uq",
    "validate",
]


def _default_client() -> FyClient:
    return FyClient()


def doctor() -> dict[str, Any]:
    """Run `fy doctor --json` via default `FyClient`."""
    return _default_client().doctor()


def validate(
    *,
    device: str | None = None,
    plan: str | os.PathLike[str] | None = None,
    observations: str | os.PathLike[str] | None = None,
    require_circuit: bool = False,
    require_magnetics: bool = False,
) -> dict[str, Any]:
    """Run `fy validate --json` via default `FyClient`."""
    return _default_client().validate(
        device=device,
        plan=plan,
        observations=observations,
        require_circuit=require_circuit,
        require_magnetics=require_magnetics,
    )


def list_devices() -> list[dict[str, Any]]:
    """List discoverable devices via default `FyClient`."""
    return _default_client().list_devices()


def list_scenarios() -> list[dict[str, Any]]:
    """List scenario templates via default `FyClient`."""
    return _default_client().list_scenarios()


def design_0d(
    device: str = "generic-d",
    *,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    snapshot_every: float | None = None,
    resume: str | os.PathLike[str] | None = None,
    **overrides: Any,
) -> FyResult:
    """Run 0D operating-point pulse design (`code/universal_pulse`, tier=`fast`)."""
    return _default_client().design_0d(
        device,
        record_dir=record_dir,
        dry_run=dry_run,
        snapshot_every=snapshot_every,
        resume=resume,
        **overrides,
    )


def evolve_15d(
    device: str = "generic-d",
    *,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    snapshot_every: float | None = None,
    resume: str | os.PathLike[str] | None = None,
    **overrides: Any,
) -> FyResult:
    """Run 1.5D transport evolution (`code/universal_pulse`, tier=`normal`)."""
    return _default_client().evolve_15d(
        device,
        record_dir=record_dir,
        dry_run=dry_run,
        snapshot_every=snapshot_every,
        resume=resume,
        **overrides,
    )


def reconstruct(
    device: str = "generic-d",
    *,
    observations: str | os.PathLike[str] | None = None,
    shot: int | None = None,
    time: float | str | None = None,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    **overrides: Any,
) -> FyResult:
    """Run equilibrium reconstruction (`code/reconstruction`)."""
    return _default_client().reconstruct(
        device,
        observations=observations,
        shot=shot,
        time=time,
        record_dir=record_dir,
        dry_run=dry_run,
        **overrides,
    )


def run_config(
    config_path: str | os.PathLike[str],
    *,
    device: str | None = None,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    snapshot_every: float | None = None,
    resume: str | os.PathLike[str] | None = None,
    **overrides: Any,
) -> FyResult:
    """Execute an L1 `.toml`/`.yaml` config or L2 `.jsonld` plan."""
    return _default_client().run_config(
        config_path,
        device=device,
        record_dir=record_dir,
        dry_run=dry_run,
        snapshot_every=snapshot_every,
        resume=resume,
        **overrides,
    )


def assimilate(
    request_or_path: dict[str, Any] | str | os.PathLike[str],
    *,
    record_dir: str | os.PathLike[str] | None = None,
    subcommand: str = "assimilate",
) -> FyResult | dict[str, Any]:
    """Run `fy diag assimilate` (or another `fy diag` assimilation subcommand)."""
    return _default_client().assimilate(
        request_or_path, record_dir=record_dir, subcommand=subcommand
    )


def uq(
    request_or_path: dict[str, Any] | str | os.PathLike[str],
    *,
    record_dir: str | os.PathLike[str] | None = None,
    subcommand: str = "uq",
) -> FyResult | dict[str, Any]:
    """Run `fy diag uq` uncertainty quantification."""
    return _default_client().uq(
        request_or_path, record_dir=record_dir, subcommand=subcommand
    )
