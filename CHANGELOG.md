# Changelog

## v0.0.1-alpha.1 (2026-12-02)

Initial sanitized public alpha release of FyLite (`fusion-yun/fylite`):

- **Single static `fy` Linux x86_64 binary** (GitHub Release): includes statically linked `fylite_kernel` (`ABI 163`, 70 kernel codes), `sp-data 0.4.1` with built-in IMAS DD `4.1.1` (82 IDS), static HDF5 / NetCDF / zlib / Zarr / HTTP / read-only `mdsip`, and built-in `fy diag` assimilation & UQ pipeline — requiring only core Linux runtime libraries with zero external `.so` dependencies.
- **Built-in synthetic tokamak devices**: `generic-d`, `generic-st`, and `generic-iter` compiled into `fy`, plus public literature geometry fixtures (`iter-15ma`, `jt60sa-5p5ma`, `mast-u-st`, `sparc-12t`).
- **Four-tier validated inputs**: L0 quick modes (`0d-design`, `1.5d-evolve`, `reconstruct`), strongly validated SI-unit L1 TOML/YAML plans, L2 `spo:ComputationPlan` JSON-LD documents, and 2D `--grid` scans with `fylite.trust-badge/1` provenance.
- **Lightweight Python >= 3.14 SDK (`python/`)**: stdlib-only [`fylite`](python/pyproject.toml) package with optional NumPy / xarray export and persistent `fy host` JSON-lines sessions.
- **Offline unified workbench (`delivery/`)**: local loopback HTTP portal (`/fylite/`, `/fylite/pulse/`, `/fylite/eq/`, `/fylite/dida/`) served via [`tools/eq_delivery.py`](tools/eq_delivery.py) with locally vendored Plotly assets.
- **Rewritten User Guide & Reference Manual (`docs/`)**: synchronized MyST documentation tree ([`docs/INDEX.md`](docs/INDEX.md)).
