# Official Example Plugin 2: `transport_jfnk_py` (PyO3 Zero-Copy `fylite.tight_coupling`)

A Python >= 3.14 1D core electron heat-transport + nonlinear gyro-Bohm diffusivity closure solver driving `sp_doc::coupling::Graph::solve_jfnk` over zero-copy `memoryview` buffers (`fylite.tight_coupling`) with zero `fy-kernel` dependency.

## Files

- `transport_jfnk_plugin.py`: Implements `solve_transport_jfnk(...)` using `PortSpec`, `CoupledNode`, `solve_coupled_jfnk`, and `check_reentrancy=True`, plus a `fylite.external.run_cli` wrapper and `--demo` entrypoint.
- `transport_jfnk.op.jsonld`: `spo:CapabilityDeclaration` exposing `ext/examples/transport_jfnk_py` on output port `core_profiles`.

## Quickstart Commands

1. **Ensure `fylite._native` is available** (works even under zero-kernel `--no-default-features`):
   ```bash
   cargo build --offline -p fy-py --no-default-features --release
   cp -f target/release/lib_native.so python/fylite/_native.abi3.so
   ```

2. **Run direct zero-copy in-process JFNK benchmark in Python 3.14**:
   ```bash
   PYTHONPATH=python python3.14 examples/plugins/transport_jfnk_py/transport_jfnk_plugin.py --demo
   ```

3. **Run through `fy run` (works under `cli_core` and full builds)**:
   ```bash
   fy run -c "operator: ext/examples/transport_jfnk_py" \
     --plugin examples/plugins/transport_jfnk_py \
     -o /tmp/transport_jfnk_run --json
   ```
