---
status: accepted
touches:
  - core/crates/model/src/mirrored_half.rs
  - core/crates/mirrored-half/
  - core/crates/engine/src/dispatch.rs
  - web/crates/layout-core/src/mirror_existing_half.rs
---

# Canonical `MirroredPair` ownership and part-level exceptions

## Context

Same-board mirroring originally used per-layout `LayoutMirrorLink` records ([ADR-0037](0037-split-half-frame-and-stored-gap.md), [ADR-0038](0038-adaptive-split-spacing-on-commit.md)) and an interim amendment mentioning matrix-level `Omitted` exceptions in [ADR-0010](0010-mirrored-half-is-a-core-maintained-reflection.md#amendment-layout-parity-anchors-and-matrix-exceptions-2026-10-23). After derived bilateral symmetry moved onto canonical `MirroredPair` (`document.mirrored_pairs`), `dispatch.rs::reject_layout_mirror_links` rejected persisted `layout.mirror_link`, leaving Layout mirror UI callers (`existing_half`, `matrix_transform`, `inspector_panel`, `keycap_resize`, `layout_align`) broken when reading the retired field and leaving dead omitted-matrix code behind in kernel layout projection.

## Decision

1. **`MirroredPair` is the single canonical pair store.** All live Core and web Layout callers read `document.mirrored_pairs` (`same_board_layout_pair`, `matrix_in_same_board_pair`, `derived_matrix`, `derived_part`). Persisted `layout.mirror_link` stays rejected on document open and edit via `dispatch.rs::reject_layout_mirror_links`. Transient creation payloads (`EditOperation::CreateMirroredPair`) remain explicit command inputs until migrated.
2. **Exceptions stay part-level; omitted-matrix state is retired.** Derived exceptions operate on `MirroredItemKind::Part` (`Local`, `Omitted`, `CompanionPose`) plus optional per-pair correspondence metadata; matrix-level `Omitted` handling is removed.
3. **Unlink preserves materialized `Local` matrix poses.** When `unlink_pair` materializes `MirrorOverride::Local` and `CompanionPose` matrix parts onto the unlinked half before removing the `MirroredPair`, those parts carry `LAYOUT_OVERRIDE` (`"layoutOverride"`) so subsequent matrix layout settlement preserves visible geometry across Unlink, Undo, and Redo.

## Consequences

- **Superseded records:** Supersedes [ADR-0037](0037-split-half-frame-and-stored-gap.md) and [ADR-0038](0038-adaptive-split-spacing-on-commit.md) (`LayoutMirrorLink` persisted pair storage and spacing fields).
- **Amended record:** Amends [ADR-0010](0010-mirrored-half-is-a-core-maintained-reflection.md) by replacing matrix-level `Omitted` semantics with part-level `Local`/`Omitted` overrides over canonical `MirroredPair`.
- **Single-source inspection & resizing:** Inspector sections, `MatrixTransformController`, Unlink actions, and `keycap_resize` resolve derived matrix/key selections from resolved pair links back to the authored source (or read-only derived projection) without mutating accepted IDs across halves.
