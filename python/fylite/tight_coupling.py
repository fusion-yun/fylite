"""Zero-copy in-process tight coupling and Flat Tree Buffer Protocol bindings."""

from __future__ import annotations

import array
import json
from dataclasses import dataclass
from typing import Any, Callable, Mapping, Sequence

from ._native import (
    BranchChangedError,
    DomainError,
    FlatSegmentView,
    FlatTreeView,
    ReadOnlyF64View,
    WritableF64View,
    encode_flat_tree as _native_encode_flat_tree,
    solve_coupled_jfnk as _native_solve_coupled_jfnk,
)

__all__ = [
    "BranchChangedError",
    "CoupledNode",
    "DomainError",
    "FlatSegmentView",
    "FlatTreeView",
    "JfnkOptions",
    "PortSpec",
    "ReadOnlyF64View",
    "WritableF64View",
    "encode_flat_tree",
    "solve_coupled_jfnk",
]


@dataclass(frozen=True)
class PortSpec:
    """Port contract matching `fy_kernel::coupling::Port`."""

    name: str
    width: int
    units: str = "1"
    domain: str = "core_1d:rho_tor_norm:cocos17"
    location: str = "cell"
    scale: float = 1.0


@dataclass
class CoupledNode:
    """Python host node attached to `fy_kernel::coupling::Graph::solve_jfnk`."""

    name: str
    inputs: Sequence[PortSpec]
    outputs: Sequence[PortSpec]
    solve: Callable[[Mapping[str, ReadOnlyF64View], Mapping[str, WritableF64View], float, float], Any]
    equations: Callable[[Mapping[str, ReadOnlyF64View], float, float], Any] | None = None
    stage: str = "constitutive"
    eliminate: bool = False
    branch: Callable[[], int] | None = None


@dataclass
class JfnkOptions:
    """Matrix-free Newton-Krylov solver parameters matching `fy_kernel::coupling::JfnkOptions`."""

    max_iterations: int = 24
    max_evaluations: int = 2048
    krylov_restart: int = 20
    max_gmres_restarts: int = 4
    forcing_eta: float = 1e-2
    difference_step: float = 1e-7
    max_backtracks: int = 16
    tolerance: float = 1e-10

    def to_json(self) -> str:
        return json.dumps(
            {
                "max_iterations": self.max_iterations,
                "max_evaluations": self.max_evaluations,
                "krylov_restart": self.krylov_restart,
                "max_gmres_restarts": self.max_gmres_restarts,
                "forcing_eta": self.forcing_eta,
                "difference_step": self.difference_step,
                "max_backtracks": self.max_backtracks,
                "tolerance": self.tolerance,
            }
        )


def _default_residual_closure(node: CoupledNode) -> CoupledNode:
    if node.equations is not None:
        return node

    def _eq(cand: Mapping[str, ReadOnlyF64View], start: float, dt: float) -> dict[str, Any]:
        in_map = {p.name: cand[p.name] for p in node.inputs}
        scratch = {p.name: array.array("d", [0.0]) * p.width for p in node.outputs}
        ret = node.solve(in_map, scratch, start, dt)
        if isinstance(ret, Mapping):
            for p in node.outputs:
                if p.name in ret:
                    scratch[p.name] = ret[p.name]
        values: list[float] = []
        scales: list[float] = []
        budgets: list[float] = []
        for p in node.outputs:
            mv_cand = memoryview(cand[p.name])
            solved_vals = scratch[p.name]
            for i in range(p.width):
                values.append(float(mv_cand[i]) - float(solved_vals[i]))
                scales.append(float(p.scale))
                budgets.append(1e-10)
        return {"values": values, "scales": scales, "budgets": budgets}

    return CoupledNode(
        name=node.name,
        inputs=node.inputs,
        outputs=node.outputs,
        solve=node.solve,
        equations=_eq,
        stage=node.stage,
        eliminate=node.eliminate,
        branch=node.branch,
    )


def encode_flat_tree(payload: Mapping[str, Any] | str) -> FlatTreeView:
    """Encode an `sp_doc::Node` mapping or JSON string into a zero-copy `FlatTreeView`."""
    raw = payload if isinstance(payload, str) else json.dumps(payload)
    return _native_encode_flat_tree(raw)


def solve_coupled_jfnk(
    nodes: Sequence[CoupledNode],
    prescribed: Sequence[PortSpec],
    initial: Mapping[str, Sequence[float] | memoryview | array.array[float]],
    *,
    start: float = 0.0,
    dt: float = 1.0,
    options: JfnkOptions | Mapping[str, Any] | None = None,
    check_reentrancy: bool = False,
    reentrancy_eps: float = 1e-7,
) -> dict[str, Any]:
    """Solve coupled nodes with `fy_kernel::coupling::Graph::solve_jfnk` over zero-copy views."""
    normalized = [_default_residual_closure(n) for n in nodes]
    if options is None:
        options_json = None
    elif isinstance(options, JfnkOptions):
        options_json = options.to_json()
    else:
        options_json = json.dumps(dict(options))

    return _native_solve_coupled_jfnk(
        normalized,
        list(prescribed),
        dict(initial),
        float(start),
        float(dt),
        options_json,
        bool(check_reentrancy),
        float(reentrancy_eps),
    )
