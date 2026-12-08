# FyLite — Scientific Workflows & Applications

**English** | [简体中文](README.zh-CN.md)

![FyLite](docs/assets/brand/banner.svg)

FyLite is a lightweight tokamak physics toolkit for discharge design, 1.5D transport evolution, 2D equilibrium reconstruction, and Bayesian diagnostic assimilation (UQ). It provides the native **`fy` CLI**, a **pure-stdlib Python SDK**, and an optional headless **`fy serve` loopback API** for external `SpWorkbench` node-library integration; executed example runs do not imply comprehensive experimental physics qualification.

## Core Entry Points & Quick Start

- **Native `fy` CLI**: A single executable integrating physics modeling, data conversion (JSON / JSON-LD / EQDSK / HDF5 / NetCDF / Zarr / read-only MDSplus `mdsip`), diagnostic assimilation, and self-checks under six core verbs + `help` (`run`, `data`, `list`, `validate`, `doctor`, `serve`, `help`), with zero-dependency built-in synthetic devices (`generic-d`, `generic-st`, `generic-iter`) working out of the box.
- **Lightweight Python SDK**: Pure Python >= 3.14 standard-library wrapper ([`python/`](python/pyproject.toml)) supporting 0D/1.5D modeling, parameter scans, and optional NumPy / xarray export without compiling C-extension wheels; see [Python Guide](docs/guide/python.md).
- **CLI and native dynamic library** ship as separate artifacts. Release lock manifests under [`releases/`](releases/) record published executable and native library fingerprints.
- **SpWorkbench node library** uses the [`fy serve` loopback API](fy/src/serve/) for operator discovery, native runs and artifacts, and serves built-in `spo:View` presets (`BUILTIN_VIEWS` in [workflow/mod.rs](fy/src/cli/workflow/mod.rs)) over `GET /fylite/workbench/plugins/scientific-views.json` for SpWorkbench.

Documentation: [Installation & Running](docs/guide/install.md) · [Quickstart](docs/guide/quickstart.md) · [User & Reference Docs](docs/INDEX.md) · [SpWorkbench Integration](docs/guide/browser.md)

## Building `fy` CLI

> **Prebuilt binaries (recommended)**: Static `fy` release binaries are published under [GitHub Releases](https://github.com/fusion-yun/fylite/releases) and run out of the box with `facts/builtin/`, the `scenario/` regression suite (`tools/verify_scenarios.py`), and the pure-stdlib Python SDK. Building from source currently requires upstream crates (`spdata`, `fyKernel`, `fyDIDA`) that are being prepared for public release.

Requires Rust `1.98.1` or newer; the default static full build requires `cmake` and C/C++ compilers. Underlying document/workflow infrastructure is cleanly decoupled from optional built-in physics (`builtin-kernel`) and diagnostic assimilation (`diag`):

```bash
# 1. Default full static build (features = cli, static):
#    Includes cli_core + builtin-kernel + diag, and statically embeds HDF5 / NetCDF / zlib
cargo build --release -p fy --bin fy

# 2. Pure sp-data generic workflow engine with zero fy-kernel / fy-dida dependencies:
#    2a) Full IO (HDF5 / NetCDF / Zarr / HTTP / mdsip) + generic workflow & external plugins
cargo build --release -p fy --no-default-features --features cli_core,static --bin fy
#    2b) Minimal pure-Rust mdsip / JSON / EQDSK + generic workflow (no CMake or C/C++ IO libs)
cargo build --release -p fy --no-default-features --features cli_static --bin fy

# 3. Optional domain selection or system-dynamic IO linkage:
cargo build --release -p fy --no-default-features --features cli_core,builtin-kernel,static --bin fy
cargo build --release -p fy --no-default-features --features cli --bin fy
```

- **Pure `cli_core` engine**: Run `fy list ops` to verify only generic data operators and `--plugin` external operators are registered with zero `fy-kernel` / `fy-dida` linkage.
```bash
cargo tree -p fy --no-default-features --features cli_core | grep -E 'fy-kernel|fy-dida' # empty output
```

Verify the binary with `./target/release/fy --version` and `./target/release/fy doctor`. External device or shot corpora are mounted explicitly via `FYLITE_EQ_DATA`, `$SP_FACTS_PATH`, or `--facts` rather than implicitly substituted from source directories.

## Current Capabilities & Verification Boundaries

| Capability | Current Status |
| :--- | :--- |
| 0D discharge design, 1.5D transport evolution & synthetic built-ins | Supported (`0d-design` / `1.5d-evolve` on `generic-d` / `generic-st` / `generic-iter`); surrogate cross-device extrapolation is gated by validity-domain contracts |
| Solov’ev synthetic benchmark & EAST 94048 fixed-boundary equilibrium route | Native execution and interface regression passed; 94048 retains historical 5.760 s magnetic + 6.510 s pressure recipe and does not constitute same-time experimental qualification |
| Reconstruction & Uncertainty Quantification (UQ) node API | Exposes run bundles with 2D equilibrium contours, 1D posterior uncertainty bands, and Trust Badge summaries to CLI/Python/external `SpWorkbench` consumers |
| Personal revisions, frozen workflows, DAG execution & run monitoring | Available via optional headless loopback API (`--features serve`) and local queue; compute execution is restricted to adapted and verified templates |
| Online shot data fetch | Read-only `mdsip` client (current presets cover legacy EAST channel mappings); failures never silently fall back to stale cache |
| Multi-user auth, full Slurm qualification, general M/D/K experimental cert | Not promised for current single-user deployment; Slurm and multi-user isolation require separate qualification |

Release verification strictly distinguishes `PASS / FAIL / SKIP / NOT_RUN`: missing required data or artifacts block release approval rather than counting skips as passes.

## Directory Layout

| Path | Responsibility |
| :--- | :--- |
| `fy/` | Native `fy` CLI host source and tests (`Cargo.toml` / `cli.json`) |
| `python/` | Lightweight pure-stdlib Python SDK (`fylite` package) |
| `scenario/`, `facts/` | Built-in device cards and standard scenario templates |
| `docs/` | User manual, reference manuals, and brand graphics |
| `tools/`, `releases/`, `tests/` | Artifact importers, identity lock validation ([`releases/`](releases/)), packaging, and automated tests |

## Licensing & Reporting Issues

See [LICENSE](LICENSE), [LICENSE-BINARY](LICENSE-BINARY), and [ACKNOWLEDGEMENTS.md](ACKNOWLEDGEMENTS.md) for license terms and third-party attributions.

When reporting issues, include `fy --version`, kernel SHA & ABI, workflow/input identifiers, and full error logs without credentials or restricted experimental data. See [SECURITY.md](SECURITY.md) for vulnerability reporting.
