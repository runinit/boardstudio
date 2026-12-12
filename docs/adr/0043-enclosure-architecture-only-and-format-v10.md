---
status: accepted
touches:
  - core/crates/model/src/document_format.rs
  - core/crates/model/src/model/enclosure.rs
  - core/crates/model/src/model/mechanical.rs
  - core/crates/model/src/model/document.rs
---

# `EnclosureArchitecture` is the only construction authority; document format v10

## Context

[ADR-0042](0042-extensible-enclosure-ir-and-format-v9.md) introduced `EnclosureArchitecture` and
`SharedEnclosureSpec` with format v9 but kept the format-8 flat construction fields alive beside
them: `mount`, `bottom_style`, `middle_frame`, `integrated_plate_frame`, `tray_profile`,
`tray_rim_height`, `gasket`, `gasket_travel`, `internal_gasket`, `gasket_layout`, and a stored
`battery_height`. `architecture` was optional, so readers branched on two authorities and edits
drifted between them (flat setters never updated `architecture`; `SetArchitecture` overwrote the
flat fields in one direction only). Split pairs carried a pre-v9 `Legacy` ownership mode, a
duplicate `shared_construction` overlay, an optional `construction_source`, and a `tray_shared`
migration flag that let `SharedEnclosureSpec::apply_to` silently drop `None` clears. Closure mounts
were told apart by sniffing id prefixes (`"magnet:"`, `"closure:"`).

## Decision

1. **Bump `document_format::CURRENT_VERSION` to `10` (`formatVersion: 10`) with no v9 migration
   machinery**, following [ADR-0036](0036-matrices-follow-ergogen-point-layout.md) and ADR-0042:
   delete on cutover, zero serde aliases or shims. A v9 document is refused at open and archive
   unpack with `Unsupported formatVersion: expected 10`.
2. **`MechanicalConfiguration.architecture: EnclosureArchitecture` is non-optional and the only
   construction authority.** The flat fields and `MechanicalMount` are deleted. Tray profile and rim
   height live in `Tray { profile, rim_height_mm }`; rigid flags in
   `Rigid { integrated_plate_frame, bottom_style, middle_frame }`; every shared gasket setting lives in
   `Gasket { compression, closure, tuning: GasketTuningSpec, pad: GasketPadSpec, .. }` with
   non-optional compression and closure. Screw closure hardware folds into
   `CaseClosureSpec::Screws { hardware }`. Board-local gasket anchors stay on
   `MechanicalConfiguration.gasket_supports`. Battery height is derived from `battery.size.z`.
   A part-process thickness override is `Option<f64>` (no `-1.0` sentinel).
3. **Closure mounts are typed.** `closure_mounts` holds `ClosureMount { kind: ClosureMountKind,
   region_id, mount }`; the architecture names the kind it consumes
   (`expected_closure_mount_kind`). Ids carry no meaning.
4. **Pair ownership has no legacy mode.** `MechanicalConstructionOwnership` is `Local` (default) or
   `Pair`; `HardwareConfiguration.shared_construction` and
   `MirroredHalfPhysicalSetup.shared_construction` are deleted; `MechanicalMirrorPair.construction_source`
   is required. `SharedEnclosureSpec` carries 13 fields and `apply_to` copies every one
   unconditionally, so a cleared value on one half clears it on the other.

## Consequences

- Readers, compilers, and edit handlers match on one enum; gasket checks reduce to
  `architecture.is_gasket()`.
- Gasket datums, port sweeps, and module occupancy read travel and tolerance from the gasket
  compression spec, the same values the gasket envelope already used.
- Fixtures that encoded v9 behavior must state it explicitly in v10 (for example
  `compression.downwardTravelMm` for the former `gasketTravel`).
