# Changelog

## [0.0.1-alpha.3] - 2026-12-08

- Added external physics validation cases via `--cases-dir` and external fyFACTS inputs via `--fyfacts-internal` and `FYFACTS_INTERNAL_ROOT`.
- Expanded workflow physics gates and refreshed benchmark fixtures and the kernel V&V receipt.
- Updated the locked dependencies to `fyKernel@13d1280d2` and `fyDIDA@21a3cf09`, retaining `spdata@21295d86`.

## [0.0.1-alpha.2] - 2026-12-08

- **Explicit 16-COCOS Transformation & Device/Diagnostic Scaffolding (P0.2)**: Added Sauter & Medvedev (2013) 16-COCOS coordinate convention transforms (`--from-cocos`, `--to-cocos`, `--cocos-q-abs`) in `spdata`/`fy data` and `code/spdata_convert`, plus `fy data facts init-device` (`fyo:DeviceDescription` extraction of `tf`/`wall` with explicit empty `pf_active`/`magnetics` placeholders) and `fy run diag init-request`.
- **Six-Verb CLI & Python 3.14 SDK Convergence**: Consolidated CLI top-level commands into six orthogonal verbs + `help` (`run`, `data`, `list`, `validate`, `doctor`, `serve`, `help`) and converged Python 3.14 SDK/reference docs/notebooks accordingly (`fylite.xarray_io`, `fylite.plot`, `python/notebooks/`).
- **Official External Physics Plugins & End-to-End V&V**: Added pure-stdlib `fylite.external.run_shm_worker`, official zero-kernel example plugins (`examples/plugins/solovev_shm/` and `examples/plugins/transport_jfnk_py/`), synchronized `fy/meta/benchmark/kernel-vv-receipt.json` (`f138931cf`), added 4 public `validation/cases/special/` E2E benchmarks, and aligned 4-repo pins (`spdata@21295d86`, `fyKernel@402d8818`, `fyDIDA@4e6993ec`).

## 2026-12-07 — `sp-doc` decoupling, `fyDIDA` diagnostic ownership & release readiness

- Sunk core document infrastructure (`tree`, `dispatch`, `door`, `checkpoint`, `coupling`), `sp_data::cli::App` command dispatch, and generic workflow execution into shared Apache-2.0 `spdata` (`sp-doc` / `sp-data`), turning `builtin-kernel` (`fy-kernel`) and `diag` (`fy-dida`) into optional Cargo features while keeping `--features cli_core` / `cli_static` at zero `fy-kernel` and zero `fy-dida` edges.
- Migrated experimental diagnostic doors and 2D equilibrium reconstruction (`code/dida_reconstruct`, `fy diag inspect` / `compare` with M/D/K gates) into `fyDIDA`, while keeping forward free-boundary equilibrium solvers in `fyKernel` (updated to interface revision `31` with `62` kernel codes and synced `python/fylite/_native.abi3.so`).
- Prepared public `fusion-yun` release hygiene: synchronized three-repo `rev` pins across `fyKernel` / `fyDIDA` / `fylite`, aligned Python packaging (`python/pyproject.toml` `Apache-2.0`), added root `VERSION` (`0.0.1-alpha.1`), updated `LICENSE-BINARY` and README feature matrices, fixed doc links & `check_three_repo_locks.mjs` coverage (`docs/reference/*.md`), removed internal `HANDOFF.md`, added portable CI / release GitHub Actions workflows (`.github/workflows/{ci,release}.yml`), and added a URL cutover helper (`tools/switch_fusion_yun_urls.sh`).

## 2026-12-02 — `libsp.so` cleanup, minimal `cli_static` build & default static HDF5/NetCDF linkage

- Removed obsolete `libsp.so` / `libsp_full.so` packaging, lockfile, and `ctypes` FFI verification requirements from `tools/eq_delivery.py`, `tools/check_three_repo_locks.py`, and `tests/test_eq_delivery.py` (`verify_install` now checks embedded `sp-data` identity via `bin/fy --version`).
- Removed retired `apps/`, `demo/` (including legacy `libsp.so` demos) and untracked `records/`, and added `records/` to `.gitignore`.
- Flattened `delivery/eq/` directly into `delivery/`, moved `ui/dida_workbench.html` into `delivery/dida_workbench.html`, and removed the retired top-level `ui/` directory.
- Archived stale/redundant `examples/`, `docs/cases/`, `docs/_build/`, and `docs/user/_build/` into `archive/2026-12-02-stale-docs-examples/` and added `archive/` and `docs/user/_build/` to `.gitignore` (untracking `archive/` from git index).
- Converged `docs/figures/` into `assets/` and archived `docs/architecture/` into `archive/2026-12-02-stale-docs-examples/docs/architecture/`.
- Converged `docs/user/ACKNOWLEDGEMENTS.md` into top-level `ACKNOWLEDGEMENTS.md` and updated `docs/user/myst.yml` and user doc links to reference the single top-level file.
- Archived `docs/user/benchmark/` and `docs/user/examples/` symlink into `archive/2026-12-02-stale-docs-examples/docs/user/` (preserving `kernel.json` / `revalidation.json` in `fy/meta/benchmark/`), and updated `docs/myst.yml` and doc links directly to `scenario/`.
- Flattened `docs/user/` directly into `docs/` (removing intermediate `user/` directory and duplicate `docs/user/figures/`) and updated `docs/myst.yml`, `python/pyproject.toml`, and lock/doc link checks.
- Removed `NOTICE` and `CONTRIBUTORS.md` (consolidated attributions/licenses into `LICENSE`, `LICENSE-BINARY`, and `ACKNOWLEDGEMENTS.md`) and updated doc/security links.
- Added the `cli_static` minimal-dependency `fy` build (`--no-default-features --features cli_static`, pure-Rust `sp-data` with no HDF5/NetCDF/Zarr/HTTP/`fy-dida` C/C++ dependencies) and enabled `static` alongside `cli` in `fy/Cargo.toml` defaults (`default = ["cli", "static"]`) so HDF5/NetCDF/zlib compile statically into `fy`.
- Updated `README.md`, `docs/user/guide/install.md`, `fy/build.rs`, `fy/src/cli/doctor.rs`, and `tools/ci.sh` to reflect embedded `sp-data`, offline unified portal entry points, and dual minimal/static build modes.
- Rewrote `docs/INDEX.md`, `docs/myst.yml`, all 13 `docs/guide/*.md` User Guide pages, and all 9 `docs/reference/*.md` Reference Manual pages to match the live `fy` CLI, Python 3.14 SDK (`python/fylite/`), L0/L1/L2 config contracts, 70-code kernel catalog, `fylite.trust-badge/1`, and `delivery/` offline workbench routes, while removing retired `docs/guide/browser-app.md` and `docs/guide/public.yml`.
- Cleaned remaining legacy/host residuals across `LICENSE-BINARY` (removed retired `.wasm` & `NOTICE` references), `SECURITY.md`, `.github/ISSUE_TEMPLATE/`, `delivery/portal/index.html` (removed `login117` / `rc3` / `fylite_dev` text), `tests/test_playwright_workbench.py`, `python/pyproject.toml` (`0.0.1a1`), and removed retired `delivery/docs/ISSUES-FOR-DEV.md`.

## 2026-12-01 — Phase 0 baseline, local CI & docs single source of truth

- Converged user documentation onto [`docs/`](docs/INDEX.md), removed duplicated flat `docs/*.md` copies and conflicting `docs/myst.yml`, and updated obsolete Python-wheel / `fy case` / `fy app` references.
- Unified `fylite` / `fylite_kernel` / `fyDIDA` dependency locking and added local three-repo CI gates (`tools/ci.sh`, `tools/ci-all.sh`, `tools/check_three_repo_locks.py`).
- Decoupled `tools/eq_delivery.py` and `delivery/eq/` from hardcoded `rc3` artifact names.

## 2026-11-29 — Three-repo convergence (`fylite_kernel` / `fyDIDA` / `fylite`)

- Integrated the `fy/` Rust CLI host (`fy_host` / `fy`), consolidating `fy diag` in-process calls to `fy_dida::cli` / `fy_dida::door`.
- Migrated user `scenario/`, `facts/`, `docs/user/`, and `build-host.sh` into `fylite` under the strict one-way three-repo dependency boundary.

## 2026-11-02 — Unify current project identity

- Use blue/orange/grey assets with separate banner, logo, square icon and 64px favicon.
- Put the README banner after the project heading and update active site references; keep source/rights records outside rendered brand chapters.

> Historical note: Prior to 2026-10-01, `fylite` operated as a release-only snapshot repository (including a `VERSION` file and Python package); those artifacts are preserved only for historical reference.
