# Fy host — DIDA/FYO gateway integration boundary

**Decision (2026-11-20): DIDA interacts with FYO only.** This directory is not a direct libsp adapter.

The host-side responsibility is to provide the approved FYO gateway to the DIDA kernel. The gateway owns semantic requests/responses and is the only external boundary visible to DIDA.

## FAIR-MAST

Required flow:

`DIDA -> FYO Dataset/Observation request -> FYO data adapter -> libsp -> FAIR-MAST Level-1 AYC`

The host may link libsp as the implementation behind FYO's data adapter, but DIDA-specific code under this directory MUST NOT call:

- `fy::data_ops::call`
- `fy::sp_ffi` / `sp_call`
- S3, HTTP, Zarr or MDSplus clients directly

The FYO response must preserve the exact source Dataset identity, ontology/schema revision, shot, source level, independent n_e/T_e time axes, static/dynamic/per-laser geometry, signal paths, units, validity masks, error/covariance semantics, calibration and provenance. The current FYO consumer pins DatasetFair identity/license/ontology and Thomson IDS provenance; source-level and time-varying uncertainty still need an upstream FYO CQ/schema gap audit. The kernel consumer in src/dida/ingest/fyo.rs accepts the standard fyo:thomson_scattering Dataset (FYO 0.9 / DD 4.1.1) and rejects private fylite:MeasurementSet vocabulary. DIDA must not infer sigma from AYC_POISSON_ERROR / AYC_PLASMALIGHT_ERROR or convert R to rho_N without a separately identified equilibrium geometry mapping.

## DINA

Required flow:

`DIDA -> FYO model/workflow request -> FYO DINA adapter -> DINA -> FYO ModelResult Dataset`

DIDA does not construct DINA decks, invoke its executable, parse DINA files or depend on DINA-specific names. The FYO model identity, input/output Dataset contracts, units, coordinates, validity domain, version and execution evidence must be defined upstream first.

## Current implementation status

This file records the architecture boundary only. A concrete FYO runtime gateway and DINA adapter are **not yet implemented**. The kernel's pure FYO document parser is not a storage adapter and does not imply FAIR-MAST has been imported. Do not expose the previous direct libsp loader as a DIDA API. Upstream design/handoff: [FYO-DIDA-INT-01](https://github.com/fusion-yun/fyo/blob/develop/docs/design/FYO-DIDA-INT-01.md). DINA implementation mapping: [DINA through FYO](../../docs/design/dina-fyo-interoperability.md).

## Host build baseline (2026-11-21)

The exact `dida@3443aa2d` checkout with current uncommitted DIDA changes needs
the kernel's `core` feature in `fy/Cargo.toml`: the selected document and
equilibrium modules import core physics modules. With that dependency corrected,
offline `cargo check -p fy --features cli` passes. A debug host binary linked
against the pinned `sp-v0.3.1+bf3f60c9` full static archive builds with
`SP_NO_DATA_LIBS=1 cargo build --locked --offline -p fy --features cli,static --bin fy`;
`fy --version` reports that SpData version and `fy data tables` reports DD 4.1.1.
This build has `kernel=external`, no DIDA command or FYO gateway; it is a host
compilation/link baseline, not FM-00 or a production interface gate.
