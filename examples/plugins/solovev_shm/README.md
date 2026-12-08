# Official Example Plugin 1: `solovev_shm` (`execution.transport = "shm-worker"`)

A resident Python >= 3.14 fixed-boundary Solov'ev Grad-Shafranov equilibrium solver using zero-serialization Flat Tree shared memory (`memfd_create`/`mmap` + UDS `SCM_RIGHTS` via `fylite.external.run_shm_worker`). Works identically with both the zero-kernel workflow engine (`cli_core`) and full-featured builds.

## Files

- `solovev_shm.op.jsonld`: `spo:CapabilityDeclaration` declaring `ext/examples/solovev_shm` with `execution.transport = "shm-worker"`.
- `solovev_shm_worker.py`: Resident worker computing analytic COCOS-17 Solov'ev equilibrium fields normalized to requested `(r0, a, kappa, b0, ip_a)`.
- `workflow.jsonld`: Standalone 2-step DAG (`ext/examples/solovev_shm` -> `code/spdata_convert`) runnable under `--features cli_core` with zero `fy-kernel` dependency.

## Quickstart Commands

1. **Discover the plugin**:
   ```bash
   fy list ops --plugin examples/plugins/solovev_shm --json
   ```

2. **Run standalone workflow (works on `cli_core` and full builds)**:
   ```bash
   fy run examples/plugins/solovev_shm/workflow.jsonld \
     --plugin examples/plugins/solovev_shm \
     -o /tmp/solovev_shm_run --json
   ```

3. **Run parameter sweep reusing a single resident worker PID**:
   ```bash
   fy run -c "operator: ext/examples/solovev_shm" \
     --plugin examples/plugins/solovev_shm \
     --param ip_a=800000,1000000,1200000 \
     -o /tmp/solovev_shm_sweep --json
   ```

4. **Replace a built-in step inside `builtin:eq/solve-and-analyze` (with `builtin-kernel` enabled)**:
   ```bash
   fy run builtin:eq/solve-and-analyze \
     --plugin examples/plugins/solovev_shm \
     --replace-op step_1=ext/examples/solovev_shm \
     -o /tmp/solovev_shm_replaced --json
   ```
