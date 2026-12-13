---
status: accepted
touches:
  - contracts/rust/src/case.rs
  - core/crates/kernel/src/case/readers.rs
  - core/crates/model/src/model.rs
  - cad/core/src/layered/build.rs
  - cad/core/src/layered/preview/ops.rs
---

# Single `BodyOp` case IR

## Context

The Case pipeline still carried a legacy contour + `CaseKind` + `CaseFeature` +
`CaseOpening` + `Mount` + `Gasket` wire schema next to the typed `BodyOp` +
`ExactRing` + `BodyRole` IR ([ADR-0042](../0042-extensible-enclosure-ir-and-format-v9.md)).
Every non-`pcb_source` body therefore had to be lowered by region writers
(`build_regions`, `preview_regions`, `cavity_polygon`) and legacy writers
(`legacy_sections`, `exact_lowering`, `build_base_enclosure`, `raise_tray_rim`,
`build_middle_frame`) before geometry could be consumed, and authored PCB data
(`pcb_source`) had to stay outside the `BodyOp` path so KiCad `Edge.Cuts`
and slots keep zero-deviation STEP accuracy.

## Decision

1. **One IR shape.** `CaseBody` is `BodyOp`-only: every non-`pcb_source` body
   carries one or more `BodyOp`s (typically a single `BodyOp::Extrude` for
   flat sheets, or ordered extrude/subtract/clip ops for walled shells) and
   no legacy `kind`, `features`, `openings`, `mounts`, `gasket`,
   `feature_semantics`, `cavity_corner_radius`, or `clearance` fields.
2. **Single-Extrude ops sources move into `cad/core`.** Flat bodies
   (plates, foams, spacers, weights, badges, side panels, gasket elements,
   and unpopulated `pcb-reference`) are single-`Extrude` ops, so
   `cad/core`'s pure flat-sheet path accepts bodies whose ops are only
   linear-segment `Extrude`s and needs no region reconstruction.
3. **Authored PCB stays exact.** `pcb_source` bodies keep authored
   `CasePcbSource` geometry (contours, slots, and `drills`) and never
   lower to `BodyOp`s; `cad/core` routes a `pcb_source` input to the PCB
   build path only.
4. **Legacy writers move to `BodyOp`.** The region builders
   (`build_regions`, `preview_regions`, `cavity_polygon`) and the legacy
   feature/opening/mount writers are deleted; their geometry is emitted
   directly as `BodyOp`s by the compiler/`ShellBuilder` pipeline, and
   consumers read regions from the ops (`BodyDetails`, `body_mount_drills`).

## Consequences

- **One source of truth for cuts.** Cavities, gasket grooves, openings, and
  mounts are read from `BodyOp`s, so `PreparedCaseRegion` shrinks to
  `{ outer, holes }`. The previously always-empty `cavities` field (and the
  earlier `gaskets`/`mounts` projections) are removed; `BodyDetails` still
  exposes `cavities`/`mounts`, but derives them from ops rather than from the
  prepared region.
- **`CaseBody::role` is authoritative.** The `effective_role()` alias is gone;
  callers read the typed `role` field directly, so there is no compatibility
  mapping from a legacy `kind`.
- **Authored geometry types live in the model crate.** `Mount`, `MountKind`,
  `Gasket`, and `CaseOpening` moved to `core/crates/model` (re-exported through
  `model::*`). `contracts/rust` keeps only the shared `BodyOp`/`CaseBody` IR and
  no longer carries a parallel authored-geometry schema.
- **Old JSON still loads deterministically.** Documents written before the
  cutover (no `role`, legacy `kind`) deserialize with `role` defaulting to
  `BodyRole::Plate`; `kind` is treated as an unknown field and is intentionally
  not reinterpreted as a role. A contracts test pins that behavior.
