# Track 2: `EnclosureArchitecture`-Only Model & Edit Layer Cutover

| Field | Value |
| --- | --- |
| **Campaign** | Case Simplification (`docs/plans/case-simplification/`) — **Track 2 of 4** |
| **Status** | Ready for Handoff |
| **Branch** | `dev` |
| **Base Commit** | `c52789b3c` |
| **Format Version Cutover** | `formatVersion: 9` → `formatVersion: 10` (new **ADR-0043**, delete-on-cutover per ADR-0036 / ADR-0042) |
| **Prerequisites** | None hard; recommended to land **before Track 3** (`live_interference` / `placement_draft.rs` depend on `MechanicalConfiguration`) and **before Track 4** (shrinks `mechanical-base` before module extraction). Orthogonal to Track 1 (`contracts/rust` `BodyOp`-only IR). |
| **Cross-Track Seams** | **Track 1:** Track 2 does **not** edit `contracts/rust/src/case.rs` (`contracts::Mount` / `contracts::Gasket` stay untouched); Track 2 updates only `MechanicalConfiguration` reader sites in `core/crates/mechanical-compilers`. **Track 3:** Track 2 updates `ConstructionFingerprint` (`web/crates/case/src/case_viewport/placement_draft.rs`) and `core/crates/mechanical/src/mechanical/live_interference/snapshot.rs` to single-authority `EnclosureArchitecture`. **Track 4:** Track 2 edits `core/crates/mechanical-base/src/mechanical/**` and `modules/occupancy.rs` in place; Track 4 moves them afterwards. |

---

## 1. Executive Summary & Success Criteria

ADR-0042 introduced `EnclosureArchitecture`, `SharedEnclosureSpec`, and `formatVersion: 9`, but left the pre-v9 flat construction fields (`mount`, `bottom_style`, `middle_frame`, `integrated_plate_frame`, `tray_profile`, `tray_rim_height`, `gasket`, `gasket_travel`, `internal_gasket`, `battery_height`), pre-v9 pair ownership (`MechanicalConstructionOwnership::Legacy`, `HardwareConfiguration.shared_construction`, optional `construction_source`), string-prefix closure discrimination (`"magnet:"` / `"closure:"`), and the 82-variant flat `MechanicalChange` + 52-variant `MechanicalDimension` command layer alive alongside the new IR.

This track completes the cutover so **`EnclosureArchitecture` is the sole, non-optional authority** across model, persistence, mirror-pair ownership, edit dispatch, mechanical compilers, and Case UI.

### Bugs Fixed Structurally
1. **Dual-authority construction drift:** `SetBottomStyle`, `SetMiddleFrame`, and `SetIntegratedPlateFrame` (`changes/construction.rs:244-252`) mutated flat fields without updating `config.architecture`, while `SetArchitecture` (`construction.rs:265-331`) overwrote legacy fields in one direction only. Deleting the flat fields and flat setters eliminates drift by construction.
2. **Silent `battery_height` staleness:** `SetDimension(BatteryHeight)` (`edit/validation.rs:337-339`) updated `battery.size.z` without updating `config.battery_height`, while `AddSuggestedClosureMounts` (`changes/mounts.rs:420`) and `stack.rs:223` read `config.battery_height`. Deriving `config.battery_height()` directly from `config.battery` eliminates staleness permanently.
3. **Inconsistent gasket predicates:** Callers split across `is_gasket_architecture(cfg)` (`types.rs:309`), `cfg.mount == MechanicalMount::Gasket` (`closures.rs:107`, `ownership.rs:268,526`, `projection.rs:166`, `sections.rs:316`, `pcb_mount_sync.rs:171`), and `cfg.internal_gasket.is_some()` (`mounts.rs:370,407,465,491`, `sections.rs:359`). Making `architecture` non-optional collapses every check to `matches!(cfg.architecture, EnclosureArchitecture::Gasket { .. })`.
4. **Latent `ClosureHardwareSection` invisibility:** `sections.rs:359` gated `ClosureHardwareSection` on `config.internal_gasket.is_some()`, so projects created via `SetArchitecture(Gasket { .. })` (including Split 42) never showed screw hardware controls. Folding `InternalClosureHardware` into `CaseClosureSpec::Screws` makes screw hardware always live whenever a gasket uses screw closures.
5. **Silent `SharedEnclosureSpec::apply_to` clear drops:** 7 `if self.<field>.is_some()` guards (`enclosure.rs:1024-1050`) silently failed to propagate `None` clears across split pairs, requiring a bespoke `tray_shared: bool` migration hack (`enclosure.rs:941`). Unconditional field copy fixes split-pair parity for every shared field.
6. **Missing identity-floor merge on `remove_physical_instance`:** `ownership.rs:779-836` omitted `merge_identity_floor` when materializing the surviving half, unlike `materialize_survivor` and `dissolve_pair_ownership`. Unifying all 3 paths into one helper closes that gap.
7. **Full `ProjectDoc` clone on every PCB-gasket auto-placement check:** `hand_tab_regions` (`changes/construction.rs:686-690`) cloned the entire `ProjectDoc` just to filter out auto-placed tabs. Filtering in place removes the clone.

### Legacy Layers Deleted
- `MechanicalMount` enum and 10 legacy flat fields on `MechanicalConfiguration` (`mount`, `bottom_style`, `middle_frame`, `integrated_plate_frame`, `tray_profile`, `tray_rim_height`, `gasket`, `gasket_travel`, `internal_gasket`, `gasket_layout`, `battery_height`) — `gasket_supports: Vec<MechanicalGasketAnchor>` stays board-local; all shared gasket settings live inside `EnclosureArchitecture::Gasket`.
- `InternalGasketConfiguration`, `GasketConstructionVersion`, `unset_mechanical_dimension()` (`-1.0` sentinel on `MechanicalPartProcess.thickness`), and `SharedEnclosureSpec.tray_shared`.
- `MechanicalConstructionOwnership::Legacy`, `HardwareConfiguration.shared_construction`, `MirroredHalfPhysicalSetup.shared_construction`, implicit first-instance fallback (`shared_source`, `legacy_configuration`, `preserve_legacy_shared_source`), and `Option<String>` pre-format-5 `construction_source` fallback.
- `closure_mount_matches_architecture` string-prefix sniffing (`"magnet:"`, `"magnet-"`, `"closure:"`, `"auto-closure/closure:"`) and `closure_mount_region_id` ID-parsing.
- 6 legacy flat construction setters (`SetMount`, `SetBottomStyle`, `SetMiddleFrame`, `SetIntegratedPlateFrame`, `SetTrayProfile`, `SetTrayRimHeight`), 8 `SetClosure*` variants, 44 non-top-level `MechanicalDimension` variants, all 5 runtime `NeedsSelection` whitelists, and the dead `second_installs` loop (`ownership.rs:726-731`).

### QOL & Product Invariants Preserved
- Single-Undo atomicity for every mechanical edit, batch edit, mirror-pair operation, and gasket-tab auto-placement/removal (`ADR-0005`, `ADR-0041`).
- `ConstructionEditor` dependent side-effect preview callout (auto-placed/removed gasket tab counts & per-region breakdown, process normalization, architecture/rim-height changes).
- All 5 programmatic demo projects (`Split 42`, `Studio 60`, `Macro 12`, `Stress 200`, `Stress 625`) build cleanly, pass round-trip JSON parity, and preserve geometry/DFM parity.
- All 3 `internal-gasket-v1` fixtures and all 5 `adoption-reachability.json` cases produce **bit-identical** `PreparedCaseIR` geometry (`preparedBody` unchanged).

### Expected Structural & Advisory LOC Impact
- **Hard Structural Gates:** Zero forbidden symbols (`MechanicalMount`, `InternalGasketConfiguration`, `GasketConstructionVersion`, `tray_shared`, `shared_construction`, `closure_mount_matches_architecture`, `unset_mechanical_dimension`, `preserve_legacy_shared_source`, `legacy_configuration`), `changes/construction.rs` reduced below 450 non-comment code lines (from 1,647 total lines), `LAYER-DIRECTION` clean, net Prod Rust delta `<= 0` (anti-bloat floor).
- **Advisory/Observational LOC Estimate:** ~`-1,400` to `-2,200` net Prod Rust LOC across `core/` and `web/` (not a hard quota; never line-golf or delete invariant comments).

---

## 2. Verified Current-State Inventory (`c52789b3c`)

All paths, line numbers, definitions, and caller counts below are verified directly against commit `c52789b3c` on `dev`.

### 2.1 Core Model & Serialization (`core/crates/model`)

| File | Total LOC | Key Symbols / Verified Line Numbers | Issue |
| --- | ---: | --- | --- |
| `core/crates/model/src/document_format.rs` | 21 | `CURRENT_VERSION: u32 = 9` (L3), `require_current_version` (L5-11), `require_current_value` (L13-21) | Strict equality version check (`expected 9`); no migration shims per ADR-0036/0042. |
| `core/crates/model/src/model/enclosure.rs` | 1,976 | `CaseClosureSpec` (L123-163), `closure_mount_matches_architecture` (L272-288), `EnclosureArchitecture` (L396-434), `SharedEnclosureSpec` (L916-965), `from_configuration` (L971-1003), `apply_to` (L1012-1063), `PartFieldDescriptor` (L1069-1078), `DfmQuickFix` (L1102-1108) | `Tray` is unit variant (profile/rim live outside); `CaseClosureSpec::Screws` has unused `hardware_id` only; `SharedEnclosureSpec` has 24 fields including `tray_shared: bool` (L941) and 7 `if is_some()` guards (L1024-1050) that drop `None` clears; `closure_mount_matches_architecture` sniffs `"magnet:"` / `"magnet-"` prefixes. |
| `core/crates/model/src/model/mechanical.rs` | 1,056 | `unset_mechanical_dimension` (L14-16), `MechanicalMount` (L20-24), `MechanicalGasketLayout` (L53-71), `MechanicalConfiguration` (L194-277), `active_closure_mounts` / `effective_closure_mounts*` (L332-360), `MechanicalPartProcess` (L596-608), `GasketConstructionVersion` (L734-736), `InternalGasketConfiguration` (L740-751), `InternalClosureHardware` (L756-784) | `architecture: Option<EnclosureArchitecture>` (L262) coexists with 10 legacy flat fields (`internal_gasket`, `gasket_layout`, `bottom_style`, `middle_frame`, `tray_profile`, `tray_rim_height`, `gasket_travel`, `gasket`, `integrated_plate_frame`, `mount`, `battery_height`); `MechanicalPartProcess.thickness` uses `-1.0` sentinel (L602). |
| `core/crates/model/src/model/document.rs` | 1,211 | `HardwareConfiguration.shared_construction` (L189), `MechanicalConstructionOwnership` (L329-337: `Legacy` default / `Local` / `Pair`), `MechanicalMirrorPair.construction_source: Option<String>` (L354), `MirroredHalfPhysicalSetup.shared_construction` (L530), `MechanicalFeatureKind` (L589-595), `MechanicalFeatureValue` (L608-613) | Pre-v9 `Legacy` ownership default, duplicate `shared_construction` on `HardwareConfiguration` and `MirroredHalfPhysicalSetup`, pre-format-5 optional `construction_source`. |
| `core/crates/model/src/mechanical/change.rs` | 396 | `MechanicalDimension` (L18-71: **52 variants**), `MechanicalChange` (L111-367: **82 variants**), `MechanicalTarget` (L372-383), `MechanicalEdit` (L389-396) | 82 flat change variants (including 6 legacy flat construction setters & 8 `SetClosure*` setters) + 52 flat dimension variants requiring runtime `NeedsSelection` whitelisting in 5 handlers. |
| `core/crates/model/src/constraints/endpoints.rs` | 709 | `source_mapping` (L470-481) | Matches `pair.construction_source.as_deref()` for `Option<String>`. |

### 2.2 Edit Layer (`core/crates/mechanical/src/mechanical/edit*`)

| File | Total LOC | Verified Findings |
| --- | ---: | --- |
| `core/crates/mechanical/src/mechanical/edit.rs` | 876 | `MechanicalDependentChange` (L58-78) tracks legacy `MountChanged`, `TrayProfileReset`, `TrayRimHeightReset`, `IntegratedPlateFrameCleared`; `gasket_tab_delta` (L393-535, 143 LOC) duplicates board/mirror tab inspection. |
| `core/crates/mechanical/src/mechanical/edit/changes.rs` | 237 | 6-way `try_apply(...).is_some()` runtime dispatch chain (L40-57) with unreachable fallback error; 100-line `change_effects` table (L126-221) duplicates variant classification from `closures.rs`. |
| `core/crates/mechanical/src/mechanical/edit/changes/construction.rs` | 1,647 | Legacy flat setters (L244-264) drift from `architecture`; `SetArchitecture` bridge (L265-331) syncs legacy fields; `SetProcessThickness` hardcodes `"plate"`/`"plate-foam"`/`"bottom-foam"`/`"bottom"` (L502-508); **303-line gasket-tab document mutator** (`is_second_board_destination`, `hand_tab_regions` with full `document.clone()` at L687, `auto_place_gasket_tabs`, `remove_auto_placed_gasket_tabs`, L672-974) + 670 lines of inline gasket-tab tests (L976-1647). |
| `core/crates/mechanical/src/mechanical/edit/changes/mounts.rs` | 584 | `cleanup_gasket_state` (L16-34) sniffs 6 string prefixes (`"closure:"`, `"auto-closure/closure:"`, `"magnet:"`, `"magnet-"`, `"auto-closure/magnet:"`, `"auto-closure/magnet-"`); `SetMount` (L340-367) clears `architecture = None`; mixed `internal_gasket.is_some()` / `mount == Gasket` / `is_gasket_architecture` checks (L370, 407-412, 465-467, 491-496); reads stale `configuration.battery_height` (L420); runtime `MechanicalDimension` whitelists (L212-218, 313-318, 512-521). |
| `core/crates/mechanical/src/mechanical/edit/changes/gaskets.rs` | 118 | Runtime `MechanicalDimension` check (L46-51); reads `gasket_layout`. |
| `core/crates/mechanical/src/mechanical/edit/changes/openings.rs` | 143 | Runtime `(field, vertex_id)` check (L101-112). |
| `core/crates/mechanical/src/mechanical/edit/changes/magnetic_rails.rs` | 127 | Clean; checks `CaseClosureSpec::MagneticRails` on `Option<EnclosureArchitecture>`. |
| `core/crates/mechanical/src/mechanical/edit/changes/profiles.rs` | 237 | Clean; 6 profile variants. |
| `core/crates/mechanical/src/mechanical/edit/closures.rs` | 159 | `configure_battery` (L27-48), `auto_suspension_mounts` trigger (L53-72), `needs_initialization` (L99-107, checks `mount != Gasket`), double-persist `persist -> initialize_target_closures -> persist_edit` (L123-148). |
| `core/crates/mechanical/src/mechanical/edit/ownership.rs` | 1,103 | `persist_paired_feature_edit` (L65-167) retroactively diffs all 5 feature kinds and strips from `local`; `persist_edit` (L202-236) + `preserve_legacy_shared_source` (L453-481) maintain `Legacy` shim; double-persist in `enable` (L284-287) and `initialize_closures` (L546-554); **dead `second_installs` loop** (L726-731); **3 repeated pair-materialization paths**: `remove_physical_instance` (L794-820, missing `merge_identity_floor`), `materialize_survivor` (L972-1021), `dissolve_pair_ownership` (L1060-1103). |
| `core/crates/mechanical/src/mechanical/edit/feature_lifecycle.rs` | 590 | `materialize_feature_value` (L383-513, 130 LOC) runs full `crate::mechanical::resolve()` with 3 nested fallback branches to project a mirrored `MagneticRailAnchor`. |
| `core/crates/mechanical/src/mechanical/edit/processes.rs` | 215 | `normalize_processes` (L10-66) force-syncs `"plate"`, `"plate-foam"`, `"bottom-foam"`, `"bottom"` method/thickness/material on every non-skipped edit; `resize_closure_insert` (L181-215). |
| `core/crates/mechanical/src/mechanical/edit/projection.rs` | 386 | `link_pair_closure_proposals` (L148-251) uses pre-v5 `construction_source.unwrap_or_else(members[0])`, `mount == Gasket`, and `closure_mount_matches_architecture`; `unique_pair_closure_id` (L253-269) re-sniffs prefix invariants. |
| `core/crates/mechanical/src/mechanical/edit/validation.rs` | 596 | `closure_hardware_mut` reads `internal_gasket` (L6-14); `classify_dimension` (L280-359) has 5 `NeedsSelection` arms; `BatteryHeight` (L337-339) forgets `battery_height`; `validate_dimension` handles 52 mixed variants. |

### 2.3 Readers, Compilers, Mirrored-Half & Case UI

| Subsystem | Key Files | Verified Legacy / Dual-Authority Dependencies |
| --- | --- | --- |
| `core/crates/mechanical-base` | `inputs.rs` (1,111 LOC), `features.rs` (539), `features/validation.rs` (291), `types.rs` (408), `rules.rs` (291), `profiles.rs` (453), `stack.rs` (309), `datums.rs` (699), `clearance.rs` (978), `halves.rs` (270), `gasket.rs`, `gasket/internal.rs`, `gasket/shared.rs`, `gasket/internal/*.rs`, `dfm.rs`, `ports.rs`, `keepouts.rs`, `part_geometry.rs`, `resolver.rs`, `tilt.rs`, `mechanical_checks.rs`, `modules/occupancy.rs` | `inputs.rs:727-801` (`shared_source`, `legacy_configuration`), `features/validation.rs:201,215-221` (`Legacy`, `!tray_shared`), `stack.rs:138-173` (architecture→legacy mirror), `profiles.rs:242-282,410-452` (`-1.0` sentinel, 4-part process force-sync, `architecture: None` default), `datums.rs:62-74,280-313` (`gasket_travel`, `internal_gasket`, `mount`), `gasket/shared.rs:621,1063` (`placed_tab_regions`, `closure_mount_region_id`), `clearance.rs:445-451` (`Legacy`). |
| `core/crates/mechanical-compilers` | `compilers.rs`, `compilers/{shared,tray,rigid,gasket,two_piece,sandwich}.rs`, `resolve.rs`, `stages.rs`, `construction.rs` | `compilers.rs:65-114` (`None => match config.mount`), `tray.rs:19-22` & `gasket.rs:24-26` read flat `integrated_plate_frame` / `middle_frame`, `shared.rs:64-101` (`tray_profile`, `effective_rigid_flags`), `construction.rs:146-213` emits `PartFieldDescriptor` (6 `MechanicalDimension` variants). |
| `core/crates/mirrored-half` & `core/crates/engine` | `mirrored-half/src/{ops.rs,reflect.rs}`, `engine/src/{validate.rs,apply/layout.rs,dispatch.rs}` | `ops.rs:289` writes `hardware.shared_construction`; `validate.rs:562` validates `shared_construction`; `apply/layout.rs:149` checks `setup.shared_construction.board_id`. |
| `web/crates/case` | `mechanical_settings/{architecture.rs (1,565), sections.rs (666), controls.rs (241), tray.rs (79), gasket.rs (999), state/request.rs (252), state/source.rs (278)}`, `mechanical_fits.rs`, `mechanical_rules.rs`, `mechanical_projection.rs`, `mechanical_layers.rs`, `mechanical_pair.rs`, `case_handles.rs`, `case_viewport.rs`, `case_viewport/placement_draft.rs`, `workspace.rs`, `case_generation_admission.rs` | `architecture.rs:32-70,292-304,549-595` (`ArchitectureKind::Auto`, `effective_architecture`, 3-field `ConstructionDraft` emitting `Sequence([SetArchitecture, SetTrayProfile, SetTrayRimHeight])`), `tray.rs:54-75` (`SetTrayProfile`/`SetTrayRimHeight`), `sections.rs:316,359` (`config.mount != Gasket`, `config.internal_gasket`), `state/source.rs:96-102` (`Legacy` check), `placement_draft.rs:57-115` (23-field `ConstructionFingerprint`). |
| `web/crates/{catalogue,runtime,workspaces,ui-model}` | `catalogue/src/physical_setup.rs`, `runtime/src/runtime/pcb_mount_sync.rs`, `workspaces/src/demo_projects.rs`, `ui-model/src/instance_selection.rs` | `physical_setup.rs:104,133,352` populates `shared_construction`; `pcb_mount_sync.rs:171` checks `mount != Gasket`; `demo_projects.rs` builds all 5 demos programmatically via `CoreEngine` (zero committed JSON files in `tooling/demo-projects/`). |

### 2.4 Verified Caller Counts Across the Repository (`core/` + `web/` + `contracts/` + `cad/`)

| Symbol / Pattern | Files Matched | Total Occurrences (incl. tests) |
| --- | ---: | ---: |
| `MechanicalMount` | 53 | ~140 |
| `bottom_style` | 29 | ~80 |
| `middle_frame` | 30 | ~92 |
| `integrated_plate_frame` | 33 | ~82 |
| `tray_profile` / `tray_rim_height` / `tray_shared` | 19 | ~116 |
| `internal_gasket` / `InternalGasketConfiguration` / `GasketConstructionVersion` | 35 | ~146 |
| `gasket_travel` | 25 | ~43 |
| `MechanicalConfiguration.gasket` | 2 | 2 (1 in `SharedEnclosureSpec`, 1 test — **0 production readers**) |
| `battery_height` | 27 | ~68 |
| `MechanicalConstructionOwnership` / `shared_construction` / `construction_source` | 48 | ~261 |
| `closure_mount_matches_architecture` | 4 | 15 |
| `active_closure_mounts` / `effective_closure_mounts` | 29 | 45 |
| `MechanicalDimension` | 43 | ~236 |
| `MechanicalChange::` | 50+ | 718 (across 82 variants) |
| Legacy flat setters (`SetMount`, `SetBottomStyle`, `SetMiddleFrame`, `SetIntegratedPlateFrame`, `SetTrayProfile`, `SetTrayRimHeight`) | 12 | 46 |
| `MechanicalConfiguration {` / factory builders | 26 | ~38 constructors |
| `MechanicalMirrorPair {` | 16 | 19 |

### 2.5 Verified Serialized Fixture Audit

| Path | Current `formatVersion` | Contains `mechanical`? | Action Required |
| --- | ---: | --- | --- |
| `tooling/demo-projects/` | N/A | **No committed project files** (only `node_modules/`). All 5 demos are built programmatically in `web/crates/workspaces/src/demo_projects.rs`. | Update Rust demo code + tests only. |
| `core/tests/fixtures/internal-gasket-v1/{rectangle,rotated-concave,split}.json` | 9 | Yes (`mount: "gasket"`, `batteryHeight: 0`, `gasketTravel: 0.1`, `internalGasket`, `gasketLayout`, no `architecture`) | Convert to `formatVersion: 10` with `architecture: { kind: "gasket", ... }`. |
| `core/tests/fixtures/adoption-reachability.json` | 9 | Yes (5 embedded `ProjectDoc`s in `cases[*].request.document`, plus `closureMounts`) | Convert embedded `ProjectDoc`s to v10 + typed `ClosureMount`; verify `preparedBody` stays **bit-identical** (no geometry drift). |
| `core/tests/fixtures/synthetic-outline.json` | 9 | No | Bump `formatVersion` to `10`. |
| `core/tests/fixtures/boundary/transcript.json` | 9 | Yes (golden transcript with `mechanical-enable` / `closureMounts`) | Regenerate deterministically via `BOUNDARY_BLESS=1 cargo test --test boundary_parity`. |
| `cad/test/fixtures/internal-gasket-v1/*.json` | 8 | Provenance only (never parsed as `ProjectDoc`; `cad/core` consumes `PreparedCaseIR`) | **Untouched** (out of scope). |
| Hardcoded `format_version == 9` assertions in Rust tests | — | 3 exact sites: `core/crates/model/tests/mechanical_foundation.rs:26`, `core/tests/end_to_end_acceptance.rs:200`, `core/tests/gasket_features.rs:1521` | Update to `10` (or `CURRENT_VERSION`). |

---

## 3. Format Version & Persistence Decision (ADR-0043: Bump to v10)

### Recommendation: **Bump `document_format::CURRENT_VERSION` to `10` with ADR-0043 (zero v9 deserialization shims)**

| Criterion | Option A: Bump to v10 + ADR-0043 (**Recommended**) | Option B: Stay on v9 with serde shims |
| --- | --- | --- |
| **Policy Alignment** | Follows ADR-0036 & ADR-0042 delete-on-cutover policy verbatim (`Unsupported formatVersion: expected 10`). | Violates ADR-0036/0042; reintroduces hidden migration/alias code on every struct. |
| **Schema Cleanliness** | `architecture: EnclosureArchitecture`, `construction_source: String`, `MechanicalConstructionOwnership::Local` default, `ClosureMount`, `thickness: Option<f64>` are all clean, non-optional, standard derived `Serialize`/`Deserialize`. | Requires custom `Deserialize` on `MechanicalConfiguration`, `SharedEnclosureSpec`, `PhysicalBoardInstance`, `MechanicalMirrorPair`, `MechanicalPartProcess`, and `ClosureMount` — keeping legacy field names & `MechanicalMount` alive forever in serde. |
| **Fixture Churn** | Exactly **5 JSON files** updated + 1 auto-blessed transcript (`BOUNDARY_BLESS=1`) + **3 hardcoded test lines**. Zero external user projects to migrate (all 5 shipped demos are Rust-generated). | Still requires touching every Rust caller & test while leaving broken/ambiguous partial v9 docs admissible. |
| **Risk** | Zero silent misinterpretation: any stale v9 file fails loudly at `CoreEngine::open` and `archive::unpack_project`. | Risk of silent semantic change (e.g., omitted `constructionOwnership` shifting default from `Legacy` to `Local`, or omitted `architecture` silently defaulting to `Tray` on a gasket doc!). |

**Decision:** Add `docs/adr/0043-enclosure-architecture-only-and-format-v10.md` (and register it in `docs/adr/README.md` so `scripts/check-adr-index.py` passes), set `document_format::CURRENT_VERSION = 10`, and update `require_current_version` / `require_current_value` error messages to `"Unsupported formatVersion: expected 10"`.

---

## 4. Target Schema & Command Architecture

### 4.1 Single-Authority `EnclosureArchitecture` & Typed Closure Mounts (`core/crates/model/src/model/enclosure.rs`)

```rust
/// Typed discriminator for authored closure mounts — replaces `"magnet:"` / `"closure:"` ID sniffing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClosureMountKind {
    /// Standard enclosure closure screw (Tray, Rigid, TwoPiece, Sandwich).
    #[default]
    Screw,
    /// Internal-gasket perimeter screw closure (sits on eligible gasket closure track).
    GasketScrew,
    /// Internal-gasket discrete magnet pocket closure.
    Magnet,
}

/// One authored closure mount on `MechanicalConfiguration`.
/// Wraps `contracts::Mount` without modifying `contracts/rust` (preserves Track 1 seam).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosureMount {
    #[serde(default)]
    pub kind: ClosureMountKind,
    /// Case region associated with generated gasket closures; replaces `closure_mount_region_id(&id)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_id: Option<String>,
    #[serde(flatten)]
    pub mount: Mount,
}

/// Shared gasket structural layout parameters (formerly spread across `InternalGasketConfiguration`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GasketTuningSpec {
    #[serde(default = "default_gasket_minimum_wall")] // 2.0
    pub minimum_wall_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_clearance_mm: Option<f64>,
    #[serde(default = "default_gasket_support_count")] // 4
    pub support_count: usize,
    #[serde(default = "default_true")]
    pub auto_count: bool,
}

/// Shared gasket foam pad sizing & material (board-local anchors live on `MechanicalConfiguration::gasket_supports`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GasketPadSpec {
    #[serde(default = "default_true")]
    pub auto_size: bool,
    pub length_mm: f64,       // default 80.0
    pub width_mm: f64,        // default 3.0
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adhesive_thickness_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<GasketFoamPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum CaseClosureSpec {
    /// Outboard bottom-entry screws into blind upper receivers outside the floating envelope.
    Screws {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hardware_id: Option<String>,
        /// Complete screw/insert dimensions; boxed to keep `CaseClosureSpec` compact.
        #[serde(default = "default_screw_hardware")]
        hardware: Box<InternalClosureHardware>,
    },
    Magnets {
        diameter_mm: f64,
        depth_mm: f64,
        step_height_mm: f64,
        radial_clearance_mm: f64,
        min_per_half: u32,
    },
    MagneticRails { /* unchanged */ },
    Snap {
        clip_width_mm: f64,
        undercut_mm: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum EnclosureArchitecture {
    Tray {
        #[serde(default)]
        profile: TrayProfile,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rim_height_mm: Option<f64>,
    },
    Rigid {
        #[serde(default)]
        integrated_plate_frame: bool,
        #[serde(default)]
        bottom_style: MechanicalBottomStyle, // Default::default() => Shell
        #[serde(default)]
        middle_frame: bool,
    },
    TopMount { two_piece: TwoPieceSpec },
    BottomMount { two_piece: TwoPieceSpec },
    IntegratedPlate { two_piece: TwoPieceSpec },
    Sandwich { layers: Vec<StackLayerSpec> },
    Gasket {
        style: GasketStyle,
        #[serde(default)]
        carrier: GasketCarrier,
        #[serde(default)]
        plate_mode: PlateMode,
        #[serde(default = "GasketCompressionSpec::poron_default")]
        compression: GasketCompressionSpec,
        #[serde(default = "CaseClosureSpec::default_screws")]
        closure: CaseClosureSpec,
        #[serde(default, skip_serializing_if = "GasketTuningSpec::is_default")]
        tuning: GasketTuningSpec,
        #[serde(default, skip_serializing_if = "GasketPadSpec::is_default")]
        pad: GasketPadSpec,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        two_piece: Option<TwoPieceSpec>,
    },
    TwoPiece { spec: TwoPieceSpec },
}
```

**Typed `ClosureMount` architecture matching (replaces `closure_mount_matches_architecture`):**
```rust
impl EnclosureArchitecture {
    pub fn expected_closure_mount_kind(&self) -> Option<ClosureMountKind> {
        match self {
            Self::Gasket { closure: CaseClosureSpec::MagneticRails { .. }, .. } => None,
            Self::Gasket { closure: CaseClosureSpec::Magnets { .. }, .. } => {
                Some(ClosureMountKind::Magnet)
            }
            Self::Gasket { .. } => Some(ClosureMountKind::GasketScrew),
            _ => Some(ClosureMountKind::Screw),
        }
    }

    pub fn is_gasket(&self) -> bool {
        matches!(self, Self::Gasket { .. })
    }

    pub fn is_tray(&self) -> bool {
        matches!(self, Self::Tray { .. })
    }

    /// Validated finite positive rim height check inside `EnclosureArchitecture::validate()`.
    pub fn validate(&self) -> Result<(), String> { /* validates Tray::rim_height_mm, Gasket::compression, Gasket::closure (incl. InternalClosureHardware), Gasket::tuning, Gasket::pad, TwoPiece, Sandwich */ }
}
```
> **Note on `InternalClosureHardware` validation:** Move the geometry validation rules currently duplicated in `gasket/internal/validation.rs` (finite positive diameters/depths, `engagement > 0`, `seat_lead_depth < seat_depth`, non-empty `thread`, non-empty positive `screw_lengths`, `fixed_length` membership) into `InternalClosureHardware::validate(&self)` called from `CaseClosureSpec::validate()`. Add `InternalClosureHardware::with_insert_preset(&self, id: &str) -> Result<Self, String>` on the model so both UI (`ClosureHardwareSection`) and Core share one insert-preset resize routine.

### 4.2 Cleaned `MechanicalConfiguration`, `SharedEnclosureSpec`, & `MechanicalPartProcess`

```rust
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalConfiguration {
    pub board_id: String,
    // --- Shared enclosure construction (mirrored identically in SharedEnclosureSpec) ---
    pub method: PlateMethod,
    pub architecture: EnclosureArchitecture,
    #[serde(default, skip_serializing_if = "ModularAttachments::is_empty")]
    pub attachments: ModularAttachments,
    #[serde(default, skip_serializing_if = "ExteriorProfileSpec::is_default")]
    pub exterior_profile: ExteriorProfileSpec,
    pub plate_thickness: f64,
    pub plate_foam_thickness: f64,
    pub bottom_foam_thickness: f64,
    pub bottom_thickness: f64,
    pub plate_to_pcb: f64,
    pub wall_thickness: f64,
    pub clearance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_allowance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_processes: Option<Vec<MechanicalPartProcess>>,

    // --- Board-local fields ---
    pub pcb_thickness: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<MechanicalBattery>,
    #[serde(default)]
    pub mounts: Vec<Mount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure_mounts: Option<Vec<ClosureMount>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_closure_mount_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gasket_supports: Vec<MechanicalGasketAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magnetic_rails: Option<Vec<MagneticRailAnchor>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openings: Option<Vec<MechanicalOpening>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_auto_ports: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stabilizers: Option<Vec<MechanicalStabilizerOverride>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<Vec<MechanicalHardwareSpecification>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critical_fits: Option<Vec<MechanicalCriticalFit>>,
    pub profiles: Vec<MechanicalPartProfile>,
    // --- Monotonic identity reservations (unchanged) ---
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_opening_identity: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_critical_fit_identity: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_hardware_identity: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_mount_identity: u64,
}

impl MechanicalConfiguration {
    /// Derived battery height — replaces the drift-prone stored `battery_height` field.
    pub fn battery_height(&self) -> f64 {
        self.battery.as_ref().map_or(0.0, |b| b.size.z)
    }

    pub fn active_closure_mounts(&self) -> impl Iterator<Item = &ClosureMount> {
        let expected = self.architecture.expected_closure_mount_kind();
        self.closure_mounts
            .iter()
            .flatten()
            .filter(move |entry| expected == Some(entry.kind))
    }

    pub fn effective_closure_mounts_for(&self, architecture: &EnclosureArchitecture) -> Option<Vec<ClosureMount>> {
        let mounts = self.closure_mounts.as_ref()?;
        if mounts.is_empty() {
            return Some(Vec::new());
        }
        let expected = architecture.expected_closure_mount_kind()?;
        let active: Vec<ClosureMount> = mounts
            .iter()
            .filter(|entry| entry.kind == expected)
            .cloned()
            .collect();
        (!active.is_empty()).then_some(active)
    }

    pub fn effective_closure_mounts(&self) -> Option<Vec<ClosureMount>> {
        self.effective_closure_mounts_for(&self.architecture)
    }
}
```

**`SharedEnclosureSpec` (13 fields, down from 24 — unconditional `apply_to`, zero `tray_shared` hack):**
```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedEnclosureSpec {
    pub method: PlateMethod,
    pub architecture: EnclosureArchitecture,
    pub plate_thickness: f64,
    pub plate_foam_thickness: f64,
    pub bottom_foam_thickness: f64,
    pub bottom_thickness: f64,
    pub plate_to_pcb: f64,
    pub wall_thickness: f64,
    pub clearance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_allowance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_processes: Option<Vec<MechanicalPartProcess>>,
    #[serde(default, skip_serializing_if = "ModularAttachments::is_empty")]
    pub attachments: ModularAttachments,
    #[serde(default, skip_serializing_if = "ExteriorProfileSpec::is_default")]
    pub exterior_profile: ExteriorProfileSpec,
}

impl SharedEnclosureSpec {
    pub fn apply_to(&self, target: &mut MechanicalConfiguration) {
        target.method = self.method.clone();
        target.architecture = self.architecture.clone();
        target.plate_thickness = self.plate_thickness;
        target.plate_foam_thickness = self.plate_foam_thickness;
        target.bottom_foam_thickness = self.bottom_foam_thickness;
        target.bottom_thickness = self.bottom_thickness;
        target.plate_to_pcb = self.plate_to_pcb;
        target.wall_thickness = self.wall_thickness;
        target.clearance = self.clearance;
        target.opening_allowance = self.opening_allowance;
        target.part_processes = self.part_processes.clone();
        target.attachments = self.attachments.clone();
        target.exterior_profile = self.exterior_profile.clone();
    }
}
```

**`MechanicalPartProcess` (replaces `-1.0` sentinel):**
```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalPartProcess {
    pub part_id: String,
    #[serde(default)]
    pub method: PlateMethod,
    #[serde(default)]
    pub material: String,
    /// Explicit override thickness; `None` inherits from the stack scalar or resolved envelope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    #[serde(default)]
    pub constraints_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ManufacturingProcessProfile>,
}
```

### 4.3 Non-Legacy Ownership (`core/crates/model/src/model/document.rs`)

- `MechanicalConstructionOwnership`: delete `Legacy`; `#[default] Local` and `Pair`.
- `HardwareConfiguration`: delete `shared_construction: Option<MechanicalConfiguration>`.
- `MirroredHalfPhysicalSetup`: delete `shared_construction: MechanicalConfiguration` (`source_instance.mechanical` carries the source configuration directly; `sync_mirrored_mechanical_pair` derives `pair.construction = SharedEnclosureSpec::from_configuration(...)`).
- `MechanicalMirrorPair`: `pub construction_source: String` (non-optional!).
- `MechanicalFeatureValue`: separate `Mount { mount: Mount }` (suspension) from `ClosureMount { closure: ClosureMount }` (typed closure mount, carrying `kind` and `region_id`).

### 4.4 Domain-Scoped `MechanicalChange` (82 → 21) & `MechanicalDimension` (52 → 8)

```rust
/// Top-level scalar dimensions on `MechanicalConfiguration`.
/// Used by `SetDimension`, `PartFieldDescriptor`, and `DfmQuickFix` — zero `NeedsSelection` variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalDimension {
    PlateThickness,
    PlateFoamThickness,
    PcbThickness,
    BottomFoamThickness,
    BottomThickness,
    WallThickness,
    Clearance,
    OpeningAllowance,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalChange {
    // --- Lifecycle (4) ---
    Enable,
    Disable,
    ResetToDefaults,
    InitializeClosures,

    // --- Top-level construction & dimensions (6) ---
    SetMethod(PlateMethod),
    SetArchitecture(EnclosureArchitecture),
    SetAttachments(ModularAttachments),
    SetExteriorProfile(ExteriorProfileSpec),
    SetDimension { field: MechanicalDimension, value: f64 },
    SetStabilizerKind(MechanicalStabilizerOverride),

    // --- Domain-scoped sub-commands (11) ---
    Battery(BatteryChange),
    Mount(MountChange),
    Opening(OpeningChange),
    GasketSupport(GasketSupportChange),
    MagneticRail(MagneticRailChange),
    CriticalFit(CriticalFitChange),
    Hardware(HardwareChange),
    Process(ProcessChange),
    Profile(ProfileChange),
    PartMounting(PartMountingChange),
    Pair(PairChange),
}
```

**Domain sub-enums (all compile-time exhaustive — zero runtime field whitelists):**
- `BatteryChange`: `SetEnabled(bool)`, `SetPreset(Option<String>)`, `AutoPlace`, `SetRecessInWedge(bool)`, `SetFollowUnderside(bool)`, `SetSize(Vec3)`, `SetCableWidth(f64)`, `SetPosition(Vec2)`, `SetCableExit(Vec2)`, `SetAngle(f64)`, `SetPlacement { at: Vec2, cable_exit: Vec2, angle_deg: Option<f64> }`.
- `MountChange`: `Add { collection }`, `Remove { collection, mount_id }`, `SetPosition { collection, mount_id, at: Vec2 }`, `SetKind { collection, mount_id, kind: MountKind }`, `SetHoleDiameter { collection, mount_id, value: f64 }`, `SetBossDiameter { collection, mount_id, value: f64 }`, `SetBossHeight { collection, mount_id, value: f64 }`, `SetSuspensionMounts(Vec<Mount>)`, `SetClosureMounts(Vec<ClosureMount>)`, `AddSuggestedClosures(Vec<ClosureMount>)`, `AdoptClosurePositions(Vec<ClosureMount>)`, `SetClosurePins(Vec<String>)`.
- `OpeningChange`: `Add`, `Remove { opening_id }`, `AddVertex { opening_id }`, `RemoveVertex { opening_id, vertex_id }`, `SetBottomZ { opening_id, z: f64 }`, `SetHeight { opening_id, height: f64 }`, `SetVertexPosition { opening_id, vertex_id, at: Vec2 }`.
- `GasketSupportChange`: `SetLength { support_id, anchors, value: f64 }`, `SetWidth { support_id, anchors, value: f64 }`, `SetPlacement { support_id, anchors }`, `Unlink { support_id, pair_id: Option<String>, anchors }`, `Reset`.
- `MagneticRailChange`: `SetPlacement { rails: Vec<MagneticRailAnchor> }`, `Remove { rail_id }`, `Reset`.
- `CriticalFitChange`: `Add { part_id }`, `Remove { fit_id }`, `SetPart { fit_id, part_id }`, `SetLabel { fit_id, value }`, `SetTolerance { fit_id, value }`, `SetFrom { fit_id, at: Vec2 }`, `SetTo { fit_id, at: Vec2 }`.
- `HardwareChange`: `Add { part_id, feature_id }`, `Remove { hardware_id }`, `SetMount { hardware_id, part_id, feature_id }`, `SetText { hardware_id, field: MechanicalHardwareTextField, value }`, `SetLength { hardware_id, value: f64 }`, `SetQuantity { hardware_id, value: u32 }`.
- `ProcessChange`: `AddOverride { part_id }`, `RemoveOverride { part_id }`, `SetMethod { part_id, method }`, `SetMaterial { part_id, material }`, `SetPreset { part_id, profile }`, `SetThickness { part_id, thickness: f64 }`.
- `ProfileChange`: `AssignSwitch { definition_id, family }`, `AssignStabilizer { definition_id, source }`, `AssignImportedGeometry { definition_id }`, `Update(MechanicalPartProfile)`, `Remove { definition_id }`, `SetSwitchFamily { definition_id, family }`.
- `PartMountingChange`: `SetAutoPortEnabled { part_id, enabled }`, `SetSocket { part_id, socket: Option<SocketKind> }`, `SetStackedOn { part_id, stacked_on: Option<PartStackSpec> }`.
- `PairChange`: `Link { pair_id, members, mapping, construction_source, correspondences }`, `Unlink { instance_id }`, `RemovePhysicalInstance`, `MakeFeatureLocal { feature_id, instance_id }`, `OmitFeatureMember { feature_id, instance_id }`, `RejoinFeatureMember { feature_id, instance_id, source_instance_id }`.

**Unified Change Metadata Classifier (`edit/changes.rs`):**
Replaces `change_effects`, `closures.rs`'s `configure_battery`, `needs_initialization` exemptions, `part_mounting_changed`, and `auto_suspension_mounts` trigger with one exhaustive function:
```rust
pub(super) struct ChangeMetadata {
    pub normalizes_processes: bool,
    pub requires_projection: bool,
    pub affects_outline: bool,
    pub configures_battery: bool,
    pub initializes_closures: bool,
    pub materializes_auto_suspension: bool,
    pub touches_parts_only: bool,
    /// Narrow pair-sync scope so `persist_edit` never scans all 5 feature kinds for unrelated edits.
    pub pair_sync: PairSyncScope,
}

pub(super) enum PairSyncScope {
    None,
    SharedConstruction,
    Feature(MechanicalFeatureKind),
    Full, // ResetToDefaults / lifecycle
}
```

### 4.5 Process Override Decoupling (`edit/processes.rs` & `mechanical-base/src/mechanical/profiles.rs`)
- `MechanicalConfiguration.part_processes` stores **explicit overrides only** (`method`, `material`, `profile`, and optional `thickness: Option<f64>` for non-stack bodies).
- Stack layer thicknesses (`plate`, `plate-foam`, `bottom-foam`, `bottom`) have a single authority: `MechanicalConfiguration.{plate,plate_foam,bottom_foam,bottom}_thickness`. `ProcessChange::SetThickness` writes the stack scalar when `part_id` is a stack layer (via one helper `stack_thickness_slot_mut`), or `process.thickness = Some(thickness)` otherwise.
- `profiles::normalized_processes(config)` computes the read-time view by combining stack scalars with explicit overrides, never mutating or forcing 4 hardcoded records back into persisted `config.part_processes`.
- `edit/processes.rs::normalize_processes` shrinks to: (1) drop invalid targets, (2) fix invalid material/profile after method change, (3) reconcile `CaseClosureSpec::Screws { hardware }` `installation` (`HeatSet` vs `Tapped`) when `method` or `"plate"`/`"top-case"` process changes.

### 4.6 Gasket-Tab Coordinator Extraction (`edit/gasket_tabs.rs`)
- Move `is_second_board_destination`, `hand_tab_regions`, `auto_place_gasket_tabs`, `remove_auto_placed_gasket_tabs` (from `changes/construction.rs:672-974`), `is_preview_gasket_tab`, `gasket_tab_delta`, and `GasketTabRegionSummary` (from `edit.rs:46-53, 393-535`), plus the 670-line gasket-tab test module (`changes/construction.rs:976-1647`), into `core/crates/mechanical/src/mechanical/edit/gasket_tabs.rs`.
- Add `pub fn placed_tab_regions_filtered(document: &ProjectDoc, board_id: &str, rings: &[Contour], include: impl Fn(&Part) -> bool) -> BTreeSet<usize>` in `core/crates/mechanical-base/src/mechanical/gasket/shared.rs` (having `placed_tab_regions` delegate with `|_| true`). `hand_tab_regions` passes `|part| !is_auto_placed_gasket_tab(part)` — **zero `ProjectDoc` clone**.

---

## 5. Multi-Wave Execution Plan

Every shell command executing Cargo or browser tooling MUST hold the shared build lock:
```bash
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
```

### Wave Tracker

| Wave | Scope | Mode | Status |
| --- | --- | --- | --- |
| **2A** | Format v10 + ADR-0043 + single-authority `EnclosureArchitecture`, `SharedEnclosureSpec`, typed `ClosureMount`, non-legacy ownership, `Option<f64>` thickness | Prep + 3 parallel worktree lanes + Pass XD | Done (`07a55bd34`; review findings fixed, `MechanicalMountCollection` substring gate item deferred to Wave 2B command collapse) |
| **2B** | Collapse `MechanicalChange` (82→21) & `MechanicalDimension` (52→8) + unified `ChangeMetadata` + decouple `part_processes` | Prep + 3 parallel worktree lanes + Pass XD | Done (`fc7723268`; unified `ChangeMetadata`/`PairSyncScope` built in closeout, `SetMountCollection` formalize-or-remove decision carried to Wave 2C) |
| **2C** | Simplify `edit/ownership.rs` & `feature_lifecycle.rs` + extract `edit/gasket_tabs.rs` (zero-clone `hand_tab_regions`) | 2 parallel worktree lanes + Pass XD | Done (`9e4d6dad9`; `construction.rs` 450-line gate split carried explicitly to Wave 2D) |
| **2D** | Case UI simplification (`ConstructionDraft` single-patch, remove `ArchitectureKind::Auto`), `check_reduction.py` hard gates, full `check.py` closeout & final review | Coordinator pass + Codex Sol review | Done (`check_reduction.py` gate passed vs `a75b130b0`, prod net −516; final review M1/M2 fixed; `check.py --with-case-live` green. Note: gasket datums now read the typed compression travel (0.25 default) per ADR-0043, a 0.05 mm floor shift vs the old 0.2 fallback for `SetArchitecture`-created gasket projects) |

---

### Wave 2A: Format v10 & Single-Authority Model Cutover

**Why one batched wave:** `core/crates/model` and `core/crates/mechanical-base` sit at the root of the Rust workspace DAG. Batching every schema change into Wave 2A avoids paying repeated full-workspace cold rebuilds (`lint` and `wasm-check` run with `incremental = false`).

#### 2A-Prep (Coordinator on `track2/2a-foundation` branch off `dev`)
Owned files:
- `docs/adr/0043-enclosure-architecture-only-and-format-v10.md` (new), `docs/adr/README.md`
- `core/crates/model/src/{document_format.rs,model/enclosure.rs,model/mechanical.rs,model/document.rs,constraints/endpoints.rs}`
- `core/crates/model/src/mechanical/change.rs` *(delete only the 6 legacy flat setters `SetMount`/`SetBottomStyle`/`SetMiddleFrame`/`SetIntegratedPlateFrame`/`SetTrayProfile`/`SetTrayRimHeight` and make `SetArchitecture(EnclosureArchitecture)` non-optional; full command collapse waits for Wave 2B)*
- `core/crates/mechanical-base/src/**` (readers, `inputs.rs`, `features.rs`, `features/validation.rs`, `types.rs`, `rules.rs`, `profiles.rs`, `stack.rs`, `datums.rs`, `clearance.rs`, `halves.rs`, `gasket/**`, `ports.rs`, `keepouts.rs`, `part_geometry.rs`, `resolver.rs`, `tilt.rs`, `mechanical_checks.rs`, `modules/occupancy.rs`, `test_support.rs`)
- `core/crates/mirrored-half/src/{ops.rs,reflect.rs}`
- `core/crates/mechanical-compilers/src/**` (`compilers.rs`, `compilers/{shared,tray,rigid,gasket,two_piece,sandwich}.rs`, `resolve.rs`, `stages.rs`, `construction.rs`)

Prep verification (blocking `flock 9`):
```bash
cargo test -p boardstudio-model -p boardstudio-core-mirrored-half -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers
```
Commit `2a-foundation` before spawning worktrees so all 3 lanes inherit a compiling bottom half.

#### 2A Parallel Worktree Lanes (branching from `2a-foundation`, strictly file-disjoint)

| Lane | Provider / Model (per `docs/agents/model-routing.md`) | Strictly Owned Files | Lane Verification (`flock 9`) |
| --- | --- | --- | --- |
| **2A-1** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `core/crates/mechanical/src/**`, `core/crates/mechanical/tests/**`, `core/crates/engine/src/**`, `core/crates/engine/tests/**`, `core/crates/artifact/src/**` | `cargo test -p boardstudio-core-mechanical -p boardstudio-core-engine -p boardstudio-core-artifact` |
| **2A-2** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `core/crates/model/tests/**`, `core/tests/**` (excluding `core/tests/fixtures/boundary/transcript.json`, blessed in Pass XD), `core/tests/fixtures/internal-gasket-v1/*.json`, `core/tests/fixtures/adoption-reachability.json`, `core/tests/fixtures/synthetic-outline.json` | `cargo test --test gasket_features --test document_integrity --test mechanical_integration --test mechanical_settings_edits --test end_to_end_acceptance` *(run after checking `core/crates/model` tests; note `core/tests` depends on `engine`/`mechanical` so Lane 2A-2 verifies `core/crates/model` tests directly and syntax-checks its edits cleanly — OR run Lane 2A-2 right after 2A-1 merges if `core/tests` needs 2A-1's updated `edit.rs` signatures! See note below.)* |
| **2A-3** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `web/crates/case/src/**`, `web/crates/catalogue/src/**`, `web/crates/runtime/src/**`, `web/crates/workspaces/src/**`, `web/crates/layout/src/**`, `web/crates/ui-model/src/**`, `web/src/page_suite_tests/**` | `cargo check --target wasm32-unknown-unknown -p boardstudio-web-case -p boardstudio-web-catalogue -p boardstudio-web-runtime -p boardstudio-web-workspaces` *(Note: `web/crates/case` depends on `boardstudio-core-mechanical`; see lane sequencing note below.)* |

> **Critical Build-Graph Sequencing Note for Wave 2A:** Because `core/tests/*` and `web/crates/case` depend directly on `boardstudio-core-mechanical` (specifically `MechanicalDependentChange`, `edit::apply`, and `live_interference`), `2a-foundation` MUST include compiling `core/crates/mechanical/src/mechanical/edit.rs` & `core/crates/mechanical/src/mechanical/live_interference/snapshot.rs` (or run Lane 2A-1 first, merge it to `track2/2a-foundation`, and then run **2A-2** and **2A-3** in parallel!). Running **2A-1 first → merge → parallel 2A-2 + 2A-3** guarantees **every single worktree compiles and runs its own `cargo test` green independently** with zero guesswork!

#### 2A Coordinator Merge (`Pass XD`) & Mandatory Review
1. Merge lanes onto `track2/2a-foundation` (then fast-forward `dev`), immediately `git worktree remove` every lane worktree, check `df -h .` (>50 GiB free).
2. Run `BOUNDARY_BLESS=1 cargo test --test boundary_parity` to update `core/tests/fixtures/boundary/transcript.json` to v10, then inspect `git diff core/tests/fixtures/boundary/transcript.json` to confirm only `formatVersion: 10`, `architecture`, and `closureMounts` changed.
3. Verify `adoption-reachability.json` passes `cargo test --test gasket_features` **without** `BLESS_MECHANICAL_FIXTURES` (proving bit-identical `PreparedCaseIR` geometry!).
4. Run pre-review merge gate under `flock 9`:
   ```bash
   cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick
   ```
5. Dispatch read-only **Codex Sol** review (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`), fix any Blocker/High/Medium findings directly, re-run `check.py repo tooling` + `check.py quick`, and commit Wave 2A on `dev`.

---

### Wave 2B: Command Vocabulary Collapse & Process Override Decoupling

#### 2B-Prep (Coordinator on `track2/2b-foundation` off post-2A `dev`)
Owned files:
- `core/crates/model/src/mechanical/change.rs` (collapse 82 → 21 top-level `MechanicalChange` variants + domain sub-enums; shrink `MechanicalDimension` 52 → 8)
- `core/crates/model/src/model/mechanical.rs` (add `InternalClosureHardware::with_insert_preset`)
- `core/crates/mechanical/src/mechanical/edit/{changes.rs,closures.rs,processes.rs,validation.rs,projection.rs,ownership.rs,feature_lifecycle.rs,changes/*.rs}` (exhaustive `match change`, unified `ChangeMetadata`, decoupled `part_processes`, retire `SetClosure*` / `Closure*` dimensions)
- `core/crates/mechanical-base/src/mechanical/profiles.rs` (read-time `normalized_processes` over sparse overrides)
- `core/crates/engine/src/{dispatch.rs,apply/layout.rs}` (update `MechanicalChange` construction/matching)

Prep verification (`flock 9`):
```bash
cargo check -p boardstudio-model -p boardstudio-core-mechanical -p boardstudio-core-engine
```
Commit `2b-foundation` so all 3 parallel lanes compile independently!

#### 2B Parallel Worktree Lanes (branching from `2b-foundation`, strictly file-disjoint)

| Lane | Provider / Model | Strictly Owned Files | Lane Verification (`flock 9`) |
| --- | --- | --- | --- |
| **2B-1** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `core/crates/model/tests/**`, `core/crates/mechanical/src/mechanical/edit/*tests*.rs`, `core/crates/mechanical/src/mechanical/edit/tests/**`, `core/crates/mechanical/src/mechanical/live_interference/*tests*.rs`, `core/crates/engine/src/*tests*.rs`, `core/crates/engine/tests/**` | `cargo test -p boardstudio-model -p boardstudio-core-mechanical -p boardstudio-core-engine` |
| **2B-2** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `core/tests/**` (`mechanical_settings_edits/**`, `mechanical_integration/**`, `mechanical_identity_monotonic.rs`, `closure_generator_parameters.rs`, `gasket_features.rs`, `support/boundary/**`) | `cargo test --test mechanical_settings_edits --test mechanical_integration --test mechanical_identity_monotonic --test closure_generator_parameters --test gasket_features` |
| **2B-3** | `muse` / `muse-wonder-1.0` (`reasoningEffort: "high"`, fallback `codex` / `gpt-6.2-sol`) | `web/crates/case/src/**`, `web/crates/workspaces/src/demo_projects/**`, `web/crates/runtime/src/**`, `web/crates/catalogue/src/**` | `cargo test -p boardstudio-web-case -p boardstudio-web-workspaces -p boardstudio-web-runtime -p boardstudio-web-catalogue` |

#### 2B Coordinator Merge (`Pass XD`) & Mandatory Review
1. Merge 2B-1, 2B-2, 2B-3; remove worktrees immediately; check `df -h .`.
2. Re-run `BOUNDARY_BLESS=1 cargo test --test boundary_parity` if any `ApplyMechanicalEdit` JSON payload in `transcript.json` changed; inspect diff.
3. Run pre-review merge gate: `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick`.
4. Dispatch read-only **Codex Sol** review (`isolation: "shared"`), resolve findings, re-verify, and commit Wave 2B on `dev`.

---

### Wave 2C: Ownership Simplification & Gasket-Tab Coordinator Extraction

Zero `core/crates/model` changes; 2 strictly file-disjoint worktree lanes directly off post-2B `dev`.

| Lane | Provider / Model | Strictly Owned Files | Deliverables & Lane Verification (`flock 9`) |
| --- | --- | --- | --- |
| **2C-1** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `core/crates/mechanical/src/mechanical/edit/{ownership.rs,closures.rs,projection.rs,feature_lifecycle.rs,types.rs}` | Delete dead `second_installs` (`ownership.rs:726-731`); eliminate double-persist (`persist -> initialize_target_closures -> persist`) by passing `&MechanicalConfiguration` into `initialize_target_closures`; unify `remove_physical_instance` / `materialize_survivor` / `dissolve_pair_ownership` into one `materialize_pair_member` helper (including `merge_identity_floor`); replace 5-collection retroactive diff-and-strip in `persist_paired_feature_edit` with `PairSyncScope`-routed persistence; collapse `materialize_feature_value`'s 3 fallback paths into one clean track-projection path. Verify: `cargo test -p boardstudio-core-mechanical`. |
| **2C-2** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `core/crates/mechanical-base/src/mechanical/gasket/shared.rs`, `core/crates/mechanical/src/mechanical/edit.rs`, `core/crates/mechanical/src/mechanical/edit/changes/construction.rs`, NEW `core/crates/mechanical/src/mechanical/edit/gasket_tabs.rs` | Add `placed_tab_regions_filtered` in `gasket/shared.rs` (zero `ProjectDoc` clone in `hand_tab_regions`); extract `auto_place_gasket_tabs`, `remove_auto_placed_gasket_tabs`, `gasket_tab_delta`, `GasketTabRegionSummary`, and inline gasket-tab tests out of `changes/construction.rs` + `edit.rs` into `edit/gasket_tabs.rs`. Verify: `cargo test -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical`. |

#### 2C Coordinator Merge (`Pass XD`) & Mandatory Review
1. Merge 2C-1 and 2C-2 (zero file overlap!), remove worktrees immediately.
2. Run `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick`.
3. Dispatch read-only **Codex Sol** review (`isolation: "shared"`), resolve findings, commit Wave 2C on `dev`.

---

### Wave 2D: Case UI Final Simplification, Structural Hard Gates & Campaign Closeout

Direct coordinator pass on `dev` (small, tightly coupled polish in `web/crates/case/src/mechanical_settings/**` + full campaign verification):
1. Simplify `web/crates/case/src/mechanical_settings/architecture.rs` & `tray.rs`:
   - Delete `ArchitectureKind::Auto` and `effective_architecture` fallback.
   - Collapse `ConstructionDraft` to `{ base_revision: u64, architecture: EnclosureArchitecture }` so `draft_patches` emits at most **one** `SetArchitecture(draft.architecture)` patch (no 3-patch `Sequence` for tray profile/rim!).
   - Have `TraySection` commit `SetArchitecture(EnclosureArchitecture::Tray { profile, rim_height_mm })` directly (matching `GasketSection` and `TwoPiece`).
   - Verify `ClosureHardwareSection` renders for `CaseClosureSpec::Screws` under `EnclosureArchitecture::Gasket` and edits via `SetArchitecture` + `InternalClosureHardware::with_insert_preset`.
2. Run structural hard gates (`docs/plans/clean-slate-reduction/check_reduction.py` against `c52789b3c`, see Section 6).
3. Run **one** full read-only fresh-context **Codex Sol** architectural review over the combined Track 2 diff (`git diff c52789b3c..HEAD`).
4. Fix any Blocker/High/Medium findings, then run **one** final closeout gate under `flock 9`:
   ```bash
   cargo fmt --all --check && python3 scripts/check.py --with-case-live
   ```
   (Includes `repo`, `tooling`, native tests, clippy/lint, `wasm-check`, `build`, `browser`, `case-live`, `case-placement` — no redundant fat-LTO `build-web.py` or duplicate standalone `case-live`.)
5. Update Wave Tracker in this document to `Done` and commit.

---

## 6. Structural Hard Gates (`check_reduction.py`) & Test Matrix

### 6.1 Mechanical Reduction & Structural Hard Gate Invocation

Run against base commit `c52789b3c` at Track 2 closeout:

```bash
python3 docs/plans/clean-slate-reduction/check_reduction.py \
  --base c52789b3c \
  --head HEAD \
  --max-prod-delta 0 \
  --forbid-symbol MechanicalMount \
  --forbid-symbol InternalGasketConfiguration \
  --forbid-symbol GasketConstructionVersion \
  --forbid-symbol unset_mechanical_dimension \
  --forbid-symbol closure_mount_matches_architecture \
  --forbid-symbol closure_mount_region_id \
  --forbid-symbol preserve_legacy_shared_source \
  --forbid-symbol legacy_configuration \
  --forbid-symbol tray_shared \
  --forbid-symbol shared_construction \
  --forbid-symbol SetBottomStyle \
  --forbid-symbol SetMiddleFrame \
  --forbid-symbol SetIntegratedPlateFrame \
  --forbid-symbol SetTrayProfile \
  --forbid-symbol SetTrayRimHeight \
  --forbid-symbol SetClosureInsertPreset \
  --forbid-symbol SetClosureScrewLengths \
  --max-file-lines core/crates/mechanical/src/mechanical/edit/changes/construction.rs=450 \
  --max-file-lines core/crates/mechanical/src/mechanical/edit/ownership.rs=650 \
  --max-file-lines core/crates/mechanical/src/mechanical/edit/changes.rs=200 \
  --max-file-lines core/crates/model/src/mechanical/change.rs=360 \
  --max-pattern 'core/crates/mechanical/src/mechanical/edit:starts_with\("magnet[:\-]=0' \
  --max-pattern 'core/crates/mechanical/src/mechanical/edit:starts_with\("closure:"\)=0' \
  --max-pattern 'core/crates/mechanical/src/mechanical/edit:NeedsSelection=0' \
  --max-pattern 'core/crates/mechanical/src/mechanical/edit:second_installs=0' \
  --max-pattern 'core/crates/model/src:MechanicalConstructionOwnership::Legacy=0' \
  --max-pattern 'web/crates/case/src/mechanical_settings:ArchitectureKind::Auto=0'
```

*(Automatic `LAYER-DIRECTION` gate inside `check_reduction.py` also enforces zero sideways `-> case` deps and zero upward `-> workbench::editor_session` imports. Remember: never delete invariant comments to satisfy `--max-file-lines`; `check_reduction.py` counts non-comment code lines only.)*

### 6.2 Verification Test Matrix

| Layer / Gate | Exact Command (under blocking `flock 9`) | What It Proves |
| --- | --- | --- |
| **Format & Hygiene** | `cargo fmt --all --check` | Root `rustfmt.toml` compliance across all touched crates. |
| **Repo & Tooling** | `python3 scripts/check.py repo tooling` | ADR-0043 index (`check-adr-index.py`), doc links, theme contrast, script tests. |
| **Model & Format v10** | `cargo test -p boardstudio-model` | v10 admission (`expected 10`), `EnclosureArchitecture` validation, `SharedEnclosureSpec` unconditional `apply_to` (including `None` clears!), typed `ClosureMount`, `MechanicalChange` serde round-trip. |
| **Mechanical & Mirror Pairs** | `cargo test -p boardstudio-core-mirrored-half -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers -p boardstudio-core-mechanical` | Single-authority compilers, `battery_height()` derivation, `gasket_tabs.rs` auto-placement & removal, zero-clone `hand_tab_regions`, unified `materialize_pair_member`, `PairSyncScope` routing, identity-floor preservation. |
| **Engine & Integration** | `cargo test -p boardstudio-core-engine` + `cargo test --test gasket_features --test boundary_parity --test mechanical_integration --test mechanical_settings_edits --test mechanical_identity_monotonic --test closure_generator_parameters --test document_integrity --test end_to_end_acceptance` | Bit-identical `PreparedCaseIR` on `adoption-reachability.json` & `internal-gasket-v1/*.json`, golden `boundary/transcript.json` parity, single-Undo atomicity, monotonic identity preservation. |
| **Demo Projects & Web Native** | `cargo test -p boardstudio-web-case -p boardstudio-web-catalogue -p boardstudio-web-runtime -p boardstudio-web-workspaces` | All 5 demos build & round-trip at v10; `ConstructionEditor` dependent preview UX; `ClosureHardwareSection` renders on gasket screws; `ConstructionFingerprint` invalidation; `pcb_mount_sync` parity. |
| **Fast Iteration Gate** | `python3 scripts/check.py quick` | Workspace lint (`clippy --all-targets`, including `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`), native tests, `wasm-check`. |
| **Final Closeout Gate (Wave 2D)** | `python3 scripts/check.py --with-case-live` | Full workspace build, wasm tests, mounted browser suite, `case-live` and `case-placement` E2E suites. |

---

## 7. Non-Negotiable Invariants, Risks & Mitigations

| Invariant / ADR | Risk During Cutover | Concrete Mitigation |
| --- | --- | --- |
| **ADR-0005** (Queued edits resolve at execution; retired edits are silent) | Refactoring `addressed_entity_is_gone` (`edit.rs:539`) or `edit_precheck` when collapsing `MechanicalChange` could miss a removed opening/vertex variant and emit an error instead of `Retire`. | Match exhaustively on `MechanicalChange::Opening(OpeningChange::...)` in `addressed_entity_is_gone`; verify with `mechanical_identity_monotonic` and `mechanical_settings_edits`. |
| **ADR-0008 & ADR-0010** (Linked halves stay linked; explicit per-item exceptions; reflected geometry) | Simplifying `persist_paired_feature_edit` or deleting `Legacy` ownership could accidentally drop linked-feature reflection, overwrite `Local` exceptions, or break `CreateMirroredHalf` when `shared_construction` is removed. | Keep `CreateMirroredHalf` populating `source_instance.mechanical` before `sync_mirrored_mechanical_pair` builds `pair.construction = SharedEnclosureSpec::from_configuration(...)`; unit-test `MakeFeatureLocal`, `OmitFeatureMember`, `RejoinFeatureMember`, `UnlinkMirrorPair`, `RemovePhysicalInstance`, and `Disable` on paired halves. |
| **ADR-0041** (3-state Auto / Authored / Disabled Case ownership) | Deleting `Legacy` ownership in `inputs.rs` and `state/source.rs` must not break Auto synthesis on fresh boards or fresh split halves. | Verify `mechanical == None && !mechanical_disabled` still synthesizes `default_configuration` (with `EnclosureArchitecture::Tray { profile: Recessed, rim_height_mm: None }`) for both board and instance scopes. |
| **ADR-0042 + ADR-0043** (Typed IR, delete-on-cutover, zero migration shims) | Temptation to add `#[serde(alias = ...)]` or keep `MechanicalMount` for "just one fixture". | Strictly enforced by `check_reduction.py --forbid-symbol`; convert the 5 JSON fixtures cleanly to v10. |
| **Single-Undo Atomicity** | Switching `Tray -> Gasket (PCB)` auto-places gasket tabs and updates `architecture` in one commit; switching away removes auto-placed tabs (keeping hand-placed tabs) in one commit. | `gasket_tabs::auto_place_gasket_tabs` / `remove_auto_placed_gasket_tabs` run inside `apply_staged` on the cloned `next` document; verify with `gasket_tabs_through_engine.rs` and `edit::preview_tests`. |
| **`ConstructionEditor` Preview UX** | Removing `MountChanged`/`TrayProfileReset`/`TrayRimHeightReset`/`IntegratedPlateFrameCleared` from `MechanicalDependentChange` could drop useful preview warnings when users switch construction styles. | Replace them with architecture-derived `MechanicalDependentChange` variants (`ArchitectureChanged`, `TrayRimHeightReset` when leaving/changing `Tray { rim_height_mm: Some(_) }`, `AutoPlacedGasketTabs`, `RemovedAutoGasketTabs`, `ProcessNormalized`) and verify `architecture.rs` unit tests. |
| **Zero Geometry Drift on Gasket Fixtures** | Moving `gasket_travel` and `InternalGasketConfiguration` into `EnclosureArchitecture::Gasket` could subtly change default `downward_travel_mm` (`0.1` vs `0.25`) on existing fixtures! | Explicitly set `compression.downward_travel_mm: 0.1` in the v10 converted `internal-gasket-v1/*.json` and `adoption-reachability.json` fixtures (matching their v9 `gasketTravel: 0.1`), and assert `adoption-reachability.json` passes `cargo test --test gasket_features` **without** `BLESS_MECHANICAL_FIXTURES`. |
| **No `unwrap`/`expect` in Production Code** | New `EnclosureArchitecture` / `ClosureMount` / `gasket_tabs` helpers in `core/crates/*` or `web/crates/runtime` must never use `.unwrap()` / `.expect()`. | `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` enforced in `check.py quick`. |
| **CAD Provider & `boundary_parity` WASM Parity** | `web/src/page_suite_tests/boundary_parity_tests.rs` replays `core/tests/fixtures/boundary/transcript.json` on `wasm32`. | Always bless `transcript.json` in Pass XD whenever wire JSON changes, and verify in full `check.py` (Wave 2D). |

---

## 8. Handoff Checklist & Coordinator Kickoff Prompt

### Pre-Execution Checklist
- [ ] Confirm `git status` is clean on `dev` at or ahead of `c52789b3c`, and `df -h .` reports `> 50 GiB` free.
- [ ] Confirm this plan file (`docs/plans/case-simplification/02-enclosure-architecture-model-cutover.md`) is committed on `dev` before creating any worktrees.
- [ ] Confirm `orchestrator_capabilities` has been called once in the coordinator thread before launching `delegate_task` lanes.
- [ ] Verify Tracks 1, 3, and 4 are not concurrently editing `core/crates/model` or `core/crates/mechanical-base` on `dev`.

### Ready-to-Use Coordinator Kickoff Prompt

```text
You are the Wave Coordinator for **Track 2: `EnclosureArchitecture`-Only Model & Edit Layer Cutover** in BoardStudio (`/home/chris/01_Projects/ts-boardstudio2`, branch `dev`).

Read and execute the full plan in:
- `docs/plans/case-simplification/02-enclosure-architecture-model-cutover.md`

Also follow:
- `.agents/skills/multi-wave-orchestration/SKILL.md`
- `docs/agents/model-routing.md`
- `CODING_STANDARDS.md`

Operating Rules:
1. Search ONLY inside `/home/chris/01_Projects/ts-boardstudio2` using `rg` and `fd` (never `find` or `grep`).
2. Hold the shared build lock on every Cargo/browser command:
   `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"`
3. Execute waves strictly in order (**2A → 2B → 2C → 2D**):
   - For **Wave 2A**: complete 2A-Prep (ADR-0043, `formatVersion = 10`, `model`, `mechanical-base`, `mirrored-half`, `mechanical-compilers`) + Lane 2A-1 (`mechanical`, `engine`, `artifact`) first so downstream worktrees compile independently, then run **2A-2** (`core/tests` + JSON fixtures) and **2A-3** (`web/crates/**`) in parallel via `delegate_task` (`isolation: "worktree"`, `mode: "async"`), spread across providers.
   - For **Wave 2B**: complete 2B-Prep (`change.rs` + `edit/` + `engine/`), then run **2B-1**, **2B-2**, **2B-3** in parallel worktrees.
   - For **Wave 2C**: run **2C-1** (`ownership.rs`/`closures.rs`/`projection.rs`/`feature_lifecycle.rs`) and **2C-2** (`gasket_tabs.rs` + zero-clone `hand_tab_regions`) in parallel worktrees.
   - For **Wave 2D**: execute the Case UI final cleanup directly on `dev`, run the `check_reduction.py` structural hard gate from Section 6 against `c52789b3c`, run a fresh-context read-only Codex Sol review (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`), fix all Blocker/High/Medium findings, and close with `cargo fmt --all --check && python3 scripts/check.py --with-case-live`.
4. Immediately `git worktree remove` each merged lane worktree and check `df -h .` (>50 GiB free).
5. On intermediate waves (2A, 2B, 2C), run `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick` before the mandatory read-only Codex Sol review; reserve full `python3 scripts/check.py --with-case-live` for Wave 2D closeout.
6. Update the Wave Tracker table in `docs/plans/case-simplification/02-enclosure-architecture-model-cutover.md` after each completed wave.
```
