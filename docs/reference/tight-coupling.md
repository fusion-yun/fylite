---
title: 零拷贝紧耦合与共享内存交换 (Zero-Copy Tight Coupling)
---

# Zero-Copy Tight Coupling & Shared-Memory Data Exchange

`fylite` provides a zero-serialization, IEEE-754 bit-exact data exchange architecture connecting external physics modules (Rust, Python/NumPy/PyTorch/Cython, or isolated C99/Fortran/C++/Julia worker processes) directly to **`sp_doc::coupling`** (`Graph::solve` / `Graph::solve_jfnk`, re-exported as `fy_kernel::coupling` when `builtin-kernel` is enabled) and `spo:Workflow` DAG steps. Because the coupling solver, Flat Tree codec (`sp_doc::tree`), and buffer bridge all live downstream of `sp-doc`, `fy_host::tight_coupling` and pure `fy-py --no-default-features` execute with **zero `fyKernel` dependency**.

Two transport tiers share a single binary data model built around `sp_doc::tree` (4-segment Flat Tree) and contiguous typed `f64` coupling ports:

| Tier | Mechanism | Typical Latency | Use Case |
| --- | --- | --- | --- |
| **1. In-process (Rust / Python)** | `HostClosureNode`, `HostCallableExecutor`, PyO3 CPython Buffer Protocol (`__getbuffer__`) | sub-microsecond to microseconds | Inner JFNK / Picard residual & JVP loops |
| **2. Cross-process resident worker** | Anonymous POSIX shared memory (`memfd_create` / `shm_open` + `mmap`) + UDS `SCM_RIGHTS` + 32-byte `FyControlFrame` | ~10 microseconds / RPC (no respawn) | Address-space isolated solvers (Fortran, C++, Python) & `spo:Workflow` sweeps |
| **3. Loose-coupled CLI** | `execution.transport = "cli"` JSON-LD / file bindings | milliseconds+ per step | Coarse outer `spo:Workflow` steps & offline batch codes |

---

## 1. Three Numerical Contracts Required Inside JFNK / Picard Loops

Zero-copy transport alone is not sufficient for `Graph::solve_jfnk`; every coupled node MUST satisfy three hard contracts from `sp_doc::coupling`:

1. **Fixed-Old-State & Reentrancy**: JFNK matrix-free finite differences (`difference_step = 1e-7`), Anderson acceleration, and backtracking line search repeatedly probe the same time interval `[t_start, t_start + dt]` from the same committed state. Any node must behave as a pure mapping `F(state_old, x_trial) -> y_out` over a trial (or support explicit `commit` / `rollback`).
   - Verified pre-solve by `fy_host::tight_coupling::verify_fixed_old_state_contract` (`check_reentrancy=True` in Python), which checks bit-exact (`f64::to_bits`) repeatability before and after a trial perturbation and verifies topological `branch()` invariance.
2. **Strict `Port` Contract (Zero Implicit Conversion)**: Port `units`, coordinate `domain` (e.g., `"core_1d:rho_tor_norm:cocos17"`), `width`, staggered `Location` (`Scalar` / `Cell` / `Face`), and reference `scale` are validated during `Graph::new(...)` with zero unit or mesh conversion inside iterations.
3. **Latency Matched to Evaluation Count**: A single JFNK step routinely invokes dozens to hundreds of node residual/JVP evaluations; only in-process callbacks or resident shared-memory workers avoid spawn/filesystem overhead.

---

## 2. In-Process Zero-Copy Bindings (`fylite.tight_coupling`)

Implemented in `fy/src/tight_coupling/mod.rs` and `fy-py/src/buffer_bridge.rs` (Python façade `python/fylite/tight_coupling.py`):

### Typed Port Buffer Views (`abi3-py312` Buffer Protocol)

- **`ReadOnlyF64View`**: Exposes immutable `&[f64]` from `sp_doc::coupling::View` via `__getbuffer__` (`format="d"`, 1D contiguous stride `8`, `readonly=1`).
- **`WritableF64View`**: Exposes pre-allocated `Vec<f64>` output storage via writable `__getbuffer__` (`readonly=0`), allowing NumPy (`np.asarray(out)`), `memoryview`, or C extensions to write directly into Rust memory without intermediate Python lists.
- **Scoped RAII Safety (`ScopedViewGuard`)**: Immediately upon callback return, `valid` flips `false` so subsequent `.ptr_addr` or `memoryview(...)` raises `BufferError`. Any callback returning with active buffer exports (`active_exports > 0`, e.g., leaked `memoryview` handles) fails closed with `BufferError` / `Error::Contract`.
- **Exceptions**: Raising `fylite.tight_coupling.DomainError` maps cleanly to `Error::Domain` (enabling JFNK backtracking rather than aborting); raising `BranchChangedError` maps to `Error::BranchChanged` (triggering immediate graph refusal).

### Zero-Copy 4-Segment Flat Tree (`FlatTreeView`)

`encode_flat_tree(payload)` encodes `sp_doc::Node` into `sp_doc::tree::Buffers` (`Arc<Buffers>`) and exposes four zero-copy segment views over Python Buffer Protocol:
- `nodes()` (`uint32`, format `"I"`, `NODE_WORDS = 8` words/node)
- `names()` (`uint8`, format `"B"`)
- `f64s()` (`float64`, format `"d"`, 8-byte aligned)
- `ints()` (`int64`, format `"q"`, 8-byte aligned)

All four pointers are validated O(n) via `tree::Doc::new`.

---

## 3. Cross-Process Shared-Memory ABI (`include/fy_tight_abi.h`)

When a solver requires address-space isolation (Fortran/C++/C/Python child process), `fy_host::tight_coupling::shm_worker` negotiates a single resident worker once per operator:

1. **Setup**: Rust allocates anonymous shared memory (`memfd_create` with `MFD_CLOEXEC`, falling back to `shm_open` + immediate `shm_unlink`) + `ftruncate` + `mmap(MAP_SHARED)` containing a 128-byte `FyShmHeader` and `num_slots` (default 2) ping-pong slots.
2. **Socket & FD Transfer**: Rust spawns the worker with `FY_TIGHT_SOCK_FD` inherited from a `AF_UNIX` `socketpair`, sends the 32-byte `FY_OP_INIT` `FyControlFrame` together with the shared-memory FD over `SCM_RIGHTS`, and waits for the worker's `FY_OP_INIT` reply.
3. **Steady-State Loop (Zero Files, Zero Allocation)**:
   - **`FY_OP_EVAL_F64` / `FY_OP_EQUATIONS_F64`**: Alternating ping-pong slots `(eval_id % num_slots)` carry contiguous `f64` input, output, and residual (`values + scales + budgets`) slices at 8-byte aligned offsets `in_offset`, `out_offset`, and `eq_offset`. Synchronization uses 32-byte `FyControlFrame` messages on the UDS stream.
   - **`FY_OP_EVAL_FLAT_TREE`**: Variable-topology documents place a 64-byte `FyFlatTreeSegs` descriptor at `slot_base` followed by 8-byte aligned `nodes`, `names`, `f64s`, and `ints` segments; the worker writes reply segments at `reply_offset`, and Rust validates alignment, slot bounds, and `tree::Doc::new(...)` zero-copy directly on mapped memory.
   - **`FY_OP_COMMIT` / `FY_OP_ROLLBACK` / `FY_OP_BRANCH` / `FY_OP_SHUTDOWN`**: Step checkpoint lifecycle and status codes (`FY_STATUS_DOMAIN_ERROR`, `FY_STATUS_BRANCH_CHANGED`, `FY_STATUS_NON_FINITE`, `FY_STATUS_CONTRACT_ERROR`).

---

## 4. Integration with `spo:Workflow` (`execution.transport = "shm-worker"`)

External capability manifests (`ext/*.op.jsonld`) support:
- `"execution": { "transport": "cli", ... }`: Standard per-step subprocess + `plan.jsonld`/`record.jsonld` I/O.
- `"execution": { "transport": "shm-worker", "command": [...] }`: `ExternalProcessExecutor` pools one resident `ShmWorkerClient` per `capability_id` across `--param` sweeps, transmitting step metadata, parameters, and hydrated `fyo` inputs as a single `tree::Buffers` Flat Tree over `memfd`/`mmap` and decoding `outputs`, `record`, and `refused` with identical `expects_kind` contract enforcement.

`fy serve` remains **fail-closed** and rejects external (`ext/*`) operators regardless of transport.

For runnable Python >= 3.14 reference implementations of both resident `shm-worker` and in-process zero-copy `fylite.tight_coupling` JFNK solvers, see [Official Example Plugins](../../examples/plugins/README.md).
