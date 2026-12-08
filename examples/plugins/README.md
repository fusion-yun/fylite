# Official FyLite External Physics Plugins (`examples/plugins/`)

Two self-contained **Python >= 3.14** reference plugins demonstrating how third-party equilibrium and transport codes integrate with `fy workflow` and `fylite.tight_coupling` **without linking `fy-kernel`** (works on both zero-kernel `--features cli_core` and full default builds):

| Plugin | Transport / Coupling | Physics Domain | Entrypoint |
| :--- | :--- | :--- | :--- |
| [`solovev_shm`](solovev_shm/README.md) | Resident `shm-worker` (`memfd_create`/`mmap` + UDS `SCM_RIGHTS` via `fylite.external.run_shm_worker`) | Analytic fixed-boundary Solov'ev Grad-Shafranov equilibrium (`ext/examples/solovev_shm`) | `solovev_shm/workflow.jsonld` / `--plugin examples/plugins/solovev_shm` |
| [`transport_jfnk_py`](transport_jfnk_py/README.md) | In-process PyO3 zero-copy `fylite.tight_coupling` (`solve_coupled_jfnk`, `memoryview`) + `cli` operator manifest | 1D radial heat transport + nonlinear gyro-Bohm diffusivity closure (`ext/examples/transport_jfnk_py`) | `transport_jfnk_py/transport_jfnk_plugin.py --demo` / `--plugin examples/plugins/transport_jfnk_py` |

## Verify Both Plugins End-to-End

```bash
# Discover both official plugins under zero-kernel `cli_core` or full builds
fy list ops --plugin examples/plugins/solovev_shm --plugin examples/plugins/transport_jfnk_py --domain external --json

# Run resident shm-worker Solov'ev workflow
fy run examples/plugins/solovev_shm/workflow.jsonld --plugin examples/plugins/solovev_shm -o /tmp/solovev_shm_run --json

# Run in-process PyO3 zero-copy JFNK transport demo (requires compiled python/fylite/_native.abi3.so)
PYTHONPATH=python python3.14 examples/plugins/transport_jfnk_py/transport_jfnk_plugin.py --demo
```
