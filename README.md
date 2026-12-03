# FyLite — Scientific Workflows & Applications

**English** | [简体中文](README.zh-CN.md)

![FyLite](docs/assets/brand/banner.svg)

FyLite is a lightweight tokamak physics toolkit for discharge design, 1.5D transport evolution, 2D equilibrium reconstruction, and Bayesian diagnostic assimilation (UQ). It delivers a **single static `fy` CLI binary with embedded physics kernel**, a **pure-stdlib Python >= 3.14 SDK**, and an **offline unified browser workbench**. This release is an **Alpha pre-release (`v0.0.1-alpha.1`)**; built-in synthetic devices and demonstration cases target software integration and exploratory modeling and do not establish experimental machine qualification.

## Quick Install (Recommended: Static Release Bundle)

FyLite's core solver (`fylite_kernel`) is distributed in noncommercial binary form under [LICENSE-BINARY](LICENSE-BINARY) via GitHub Releases, while the Python SDK, offline workbench, and documentation are open source under Apache-2.0 ([LICENSE](LICENSE)):

1. Download `fylite-v0.0.1-alpha.1-linux-x86_64.tar.gz` and `SHA256SUMS` from the **Releases** page.
2. Verify checksums, unpack, and run:

```bash
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf fylite-v0.0.1-alpha.1-linux-x86_64.tar.gz
cd fylite-v0.0.1-alpha.1-linux-x86_64

./bin/fy --version
./bin/fy --nobanner doctor --json
./bin/fy --nobanner run 0d-design --device generic-d --ip_a 600000 --t_end_s 0.2 -o /tmp/fy-0d
```

- **Self-contained binary, zero extra `.so` dependencies**: `bin/fy` statically links `fylite_kernel` (ABI 163, all 70 code entries), `sp-data` (IMAS DD 4.1.1), HDF5 / NetCDF / zlib, and `fy diag` (`ldd` on x86_64 Linux depends only on core system libraries).
- **External device corpora**: Ships with built-in synthetic reference devices `generic-d`, `generic-st`, and `generic-iter`; published literature device facts are indexed in [`facts/`](facts/README.md), and external device corpora can be mounted via `--facts <dir>` or `$FY_FACTS_PATH`.

## Core Entry Points

- **Native `fy` CLI**: Single binary integrating physics simulation, format conversion (JSON / JSON-LD / YAML / EQDSK / HDF5 / NetCDF / IMAS-HDF5 / Zarr / HTTPS / read-only `mdsip`), pre-flight checks (COCOS 17, units, probe angles), and `fy diag` assimilation & UQ (see [CLI Guide](docs/guide/cli.md)).
- **Lightweight Python >= 3.14 SDK ([`python/`](python/pyproject.toml))**: Pure standard-library client supporting `design_0d`, `evolve_15d`, `reconstruct`, `run_config`, `assimilate`, `uq`, and persistent `FyClient` sessions, with optional NumPy / xarray export (see [Python Guide](docs/guide/python.md)).
- **Offline Unified Workbench ([`delivery/`](delivery/portal/index.html))**: Launched locally via pure-stdlib [`tools/eq_delivery.py`](tools/eq_delivery.py) serving `/fylite/` on loopback HTTP (covering the **0D/1.5D Pulse Workbench** `/fylite/pulse/`, **Equilibrium Workbench** `/fylite/eq/`, and **DIDA UQ Viewer** `/fylite/dida/`) with locally vendored plotting assets (see [Offline Unified Workbench](docs/guide/browser.md)).

## Documentation

- [Docs Overview](docs/INDEX.md) · [Installation & Running](docs/guide/install.md) · [Quickstart](docs/guide/quickstart.md) · [Scenario Corpus](scenario/README.md)
- [CLI Reference](docs/reference/cli.md) · [Python SDK Reference](docs/reference/api.md) · [Data Layer Reference](docs/reference/data-layer.md) · [Kernel Directory](docs/reference/kernels.md)

## Repository Layout

| Path | Responsibility |
| :--- | :--- |
| `docs/` | User manual, reference manuals, and brand graphics |
| `python/` | Pure-stdlib Python >= 3.14 SDK (`fylite` package) |
| `delivery/` | Offline portal, workbench UIs, `EQ-B0-SOLOVEV` case, and vendored assets |
| `scenario/`, `facts/` | Built-in synthetic & literature device facts and generic scenario templates |
| `tools/` | Offline workbench HTTP server (`eq_delivery.py`) and calibration validator (`validate_calibration_cert.py`) |

## Licensing & Security

Open-source components are licensed under [LICENSE](LICENSE) (Apache-2.0); the precompiled embedded kernel is governed by [LICENSE-BINARY](LICENSE-BINARY) (PolyForm Noncommercial 1.0.0); third-party notices live in [ACKNOWLEDGEMENTS.md](ACKNOWLEDGEMENTS.md).  
For vulnerability or bug reports, follow [SECURITY.md](SECURITY.md) privately and attach `fy --version`, `fy doctor --json`, and `sha256sum` outputs without including restricted experimental data.
