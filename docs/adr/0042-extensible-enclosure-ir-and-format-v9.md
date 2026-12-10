---
status: accepted
touches:
  - core/crates/model/src/document_format.rs
  - core/crates/model/src/model/enclosure.rs
  - core/crates/model/src/model/mechanical.rs
---

# Extensible enclosure IR, typed body roles, and document format v9

## Context

BoardStudio's format-8 mechanical configuration evolved around three tightly coupled presets
(`Tray`, `Rigid` with boolean flags, and two mutually inconsistent `Gasket` paths: legacy
`OuterGasket` plus `InternalV1`), alongside a parallel legacy manual `case_bodies` model.
Downstream layers (DFM, Runtime packaging, Case UI, 3D handles) branched directly on hardcoded
body-ID string literals (`"plate"`, `"bottom"`, `"retainer"`, `"middle-frame"`, `"plate-foam"`,
`"bottom-foam"`), split-pair construction sharing copied 20 JSON keys via `SHARED_OVERLAY_FIELDS`
(creating schema drift against `MechanicalConstruction`), and Case mount edits mutated electrical
PCB parts directly by threading `ceoloide/mounting_hole_npth` into `MechanicalEdit`.

## Decision

1. **Bump `document_format::CURRENT_VERSION` to `9` (`formatVersion: 9`) with no v8 migration
   machinery**, following [ADR-0036](0036-matrices-follow-ergogen-point-layout.md) and
   delete-on-cutover policy.
2. **Retire legacy `OuterGasket` and legacy manual `ProjectDoc::case_bodies`:**
   - Case ownership collapses from the 4-state machine (`Auto | Authored | LegacyCase | Disabled`)
     to the 3-state model (`Auto | Authored | Disabled`) governed by
     [ADR-0041](0041-auto-buildable-case-and-process-dfm.md).
   - Gasket generation uses one unified internal-gasket architecture emitting the top enclosure
     with `BodyRole::TopCase` (`id: "top-case"`) rather than aliasing `"retainer"`.
3. **Adopt typed body, feature, and assembly IR across `contracts/rust` and `core/crates/model`:**
   - Every generated body carries a typed `BodyRole`, local-frame `Pose3`, ordered 2.5D+/3D
     `Vec<BodyOp>` over arc-preserving `ExactRing` contours, and typed `FeatureSemantic` tags.
   - Core emits `PartDescriptor`, `DfmQuickFix`, and `PcbMountRequirement` on `MechanicalAssembly`.
     Wave 1 establishes the schema, Core metadata emission, role-based Runtime packaging, and
     `Runtime::sync_pcb_mount_requirements`; Wave 3 migrates the Case UI & 3D handles off
     string-ID branches onto `PartDescriptor` and `DfmQuickFix`; Waves 4–5 retire remaining Core
     string-ID branches inside the pure `ArchitectureCompiler` pipeline.
4. **Structural split-pair ownership, IR authority, and scoped mechanical commands:**
   - Replace `MechanicalConstruction` + `SHARED_OVERLAY_FIELDS` JSON patching with a single
     typed `SharedEnclosureSpec` carrying `EnclosureArchitecture`, `ModularAttachments`, and
     `ExteriorProfileSpec` (keeping board-local mounts, openings, battery, profiles, stabilizers,
     and gasket support anchors on each instance's `MechanicalConfiguration`).
   - **Authority & mirrored-pair semantics:** `architecture` (when `Some`) is authoritative once
     Wave 4's `ArchitectureCompiler` lands (synchronizing legacy `mount`/`bottom_style`/
     `middle_frame`/`integrated_plate_frame` on `SetArchitecture` for `Tray`/`Rigid`/`Gasket` in
     the interim). `attachments` and `TwoPieceSpec::blocker.blocked_regions` live in
     `SharedEnclosureSpec` and are reflected across X (with `AttachmentSide::Left` <-> `Right`
     swapped) on mirrored halves during compilation.
   - Add domain-scoped commands (`SetArchitecture`, `SetAttachments`, `SetExteriorProfile`) with
     shared model validation enforced both on edit and on document load/replace so new enclosure
     architectures do not expand the legacy flat dimension/change enums.

## Consequences

- Format-8 documents are refused cleanly at storage and archive boundaries with a clear version
  diagnostic (`Unsupported formatVersion: expected 9`).
- Downstream waves can upgrade `cad/core` (Tier A ordered 2.5D+ CSG + `Pose3` + STEP AP214
  assemblies, Tier B `ClipPlane` + `CrossBore` + `Ellipse`), 3D interval keepouts, `JointSpec`
  compilers, and all custom keyboard case styles without introducing string-ID branching or dual
  legacy paths.
