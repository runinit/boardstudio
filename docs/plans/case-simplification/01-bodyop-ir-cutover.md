# Track 1: `BodyOp`-Only IR Cutover & Unified Parametric `ShellBuilder`

| Field | Value |
| --- | --- |
| **Campaign** | Case Simplification Campaign (4 Interlocking Tracks) |
| **Track** | Track 1 of 4 (`docs/plans/case-simplification/01-bodyop-ir-cutover.md`) |
| **Base Commit** | `c52789b3c` |
| **Branch** | `dev` |
| **Status** | Ready for Handoff |
| **Prerequisites** | None — Track 1 is self-contained on `dev` (`c52789b3c`) and can start immediately. |
| **Downstream & Parallel Seams** | **Track 2** (`02-enclosure-architecture-model-cutover.md`): `Gasket`, `Mount`, `MountKind`, and `CaseOpening` stay exported from `contracts/rust` for `MechanicalConfiguration` / `SharedEnclosureSpec` / `ModuleVolume` / `MechanicalPartProfile` (Track 1 removes `CaseBody::{gasket, mounts, openings}` only).<br>**Track 3** (`03-unified-live-preview.md`): `CaseBody::{z, thickness, wall_height, wall_thickness}` and `CaseIR::contours` stay populated as lightweight metadata until Track 3 replaces `web/crates/case/src/case_draft_preview.rs` and `core/crates/mechanical/src/mechanical/live_interference/snapshot.rs` with compiler-emitted `LivePlacementContext` + parametric `BodyOp` preview.<br>**Track 4** (`04-mechanical-base-and-cad-core-debloat.md`): Track 1 leaves `gasket/**` and `modules/**` in `mechanical-base` and keeps `validate_blind_ops_stock` in `cad/core` so Track 4 can relocate them cleanly with zero overlap. |

---

## 1. Executive Summary & Success Criteria

### What Gets Simplified

BoardStudio's case pipeline currently straddles two incompatible intermediate representations: a legacy contour + `CaseKind` + `CaseFeature` + `CaseOpening` + `Mount` + `Gasket` + `feature_semantics` + `cavity_corner_radius` schema, and the newer ADR-0042 `BodyOp` + `ExactRing` + `BodyRole` + `FeatureSemantic` IR. That half-migrated state forces:

- **Five telescoping datum solvers** (`EnclosureDatums::solve_*`) and redundant `SlopedUnderside` reconstructions across Stage 1 (`resolve.rs`), `part_geometry.rs`, and Stage 3 (`sculpting/wedge.rs`), plus retroactive `BodyOp` deletion (`WeightPocket`) and `z_min` mutation in `wedge.rs`.
- **Three duplicated `BodyOp` shell/cavity/lip/fillet lowering engines** (`exact_lowering::stock_extrusions`, `two_piece::shell_ops`, `gasket::exact_shell_ops_for_lip_step`) alongside legacy builders (`build_base_enclosure`, `raise_tray_rim`, `build_middle_frame`, `gasket/internal/assembly.rs`), deferred staging (`pending_exact_shells`, `lower_pending_exact_shells`, `ensure_ops_shell`), and a post-DFM `FilletOps` arc hot-swap on both `case.bodies` and `prepared.bodies`.
- **Four runtime dual-mode dispatchers** (`if !body.ops.is_empty()` in `types::push_prism_cut`, `joints::apply_compiled_joints`, `ports::snap_single_body_ports`, `gasket/internal/motion/validation.rs::sections`), plus dual paths in `kernel/src/case.rs`, `kernel/src/case/readers.rs`, and `cad/core/src/layered/{build,preview,validation}.rs`.
- **A 1,160-line `BigRational` boolean difference-area engine** (`contracts/rust/src/support_owner.rs`) kept alive only for legacy `CaseFeature::SupportPrism` owner matching and legacy `CaseBody::gasket` exterior filleting.
- **Residual hardcoded `body.id` string branches** across compilers, DFM, motion validation, and construction.

Track 1 completes the `BodyOp`-only IR cutover end-to-end across `contracts/rust`, `core/crates/{kernel,kicad-source,artifact,mechanical-base,mechanical-compilers,mechanical}`, `cad/{core,wasm}`, and `web/crates/{runtime,case,workspaces,worker-host}`:

1. **Every non-`pcb_source` body** (housings, bezels, middle frames, switch plates, foams, spacers, gasket elements, weights, badges, side panels, port inserts, module preview volumes, and unpopulated `pcb-reference`) emits `BodyOp`s directly via one unified **`ShellBuilder`** with analytic arc-preserving `ExactRing`s and inline `FeatureSemantic` tags.
2. **Authored PCB export (`pcb_source`) is preserved cleanly** by moving PCB round drills into `CasePcbSource::drills: Vec<CasePcbDrill>`, decoupling `cad/core/src/layered/pcb.rs` from `CaseBody::mounts` and `CaseKind`.
3. **Every downstream engine** (`case::prepare`, `BodyDetails`, `dfm.rs`, `gasket::motion`, `modules::occupancy`, `cad/core`, `mechanical_package.rs`, `mechanical_export.rs`, `case_handles.rs`) becomes a native `BodyOp` consumer.

### Success Criteria

- [ ] **Zero non-`pcb_source` bodies with empty `ops`** across every architecture, style, attachment, and sculpting scenario in `body_ir_inventory`.
- [ ] **Single datum entry point**: `EnclosureDatums::solve(DatumSolveInput)` replaces all 5 telescoping overloads; `ResolvedUnderside` is computed once so `weights.rs` never emits-then-deletes exposed `WeightPocket`s and `BottomCase` extrudes directly to `z_deepest - 1.0`.
- [ ] **Single shell builder**: `ShellBuilder` in `core/crates/mechanical-base/src/mechanical/shell_builder.rs` replaces `exact_lowering.rs`, `two_piece::shell_ops`, `gasket::exact_shell_ops_for_lip_step`, `build_base_enclosure`, and `raise_tray_rim`.
- [ ] **Zero dual-mode dispatch or deferred lowering**: `exact_lowering.rs`, `FilletOps`, `pending_exact_shells`, `lower_pending_exact_shells`, `ensure_ops_shell`, `lower_legacy_features_to_ops`, `MountShellSpan`, `LegacyCutDedup`, `legacy_sections`, `build_regions`, `preview_regions`, `cavity_polygon`, and `support_owner.rs`'s boolean-area engine are completely deleted.
- [ ] **Slimmed wire IR**: `CaseBody` has non-optional `role: BodyRole` and drops `kind`, `features`, `openings`, `mounts`, `gasket`, `feature_semantics`, `cavity_corner_radius`, and `clearance`; `CaseKind`, `CaseFeature`, `PreparedGasketRegion`, and `PreparedCaseRegion::{cavities, gaskets, mounts}` are deleted.
- [ ] **Exact STEP/STL golden parity preserved**: Wave 1B proves volume/area/bounds parity against `mechanical-matrix.legacy-housings.json` *before* Wave 1D retires `build_regions` and that legacy fixture; CNC cylindrical fillet walls, manifold STL verification, and authored PCB STEP/STL accuracy remain 100% green.
- [ ] **Advisory LOC & Structural Impact**: Expected net reduction of **−2,400 to −3,400 Prod Rust LOC** and **−1,200 to −2,000 Test Rust LOC** across the 22,435-line audited footprint, passing `check_reduction.py` with `<= 0` anti-bloat floor and 0 structural/forbidden-symbol/layer-direction violations.

---

## 2. Verified Current-State Inventory (Commit `c52789b3c`)

Every file, line range, symbol, and call-site count below was audited directly against `c52789b3c`.

### 2.1 Datum Overloads & Tilt Redundancy

| File | Lines | Symbol(s) | Current Role & Verified Call-Site Count | Track 1 Action |
| --- | --- | --- | --- | --- |
| `core/crates/mechanical-base/src/mechanical/datums.rs` | L189–428 | `EnclosureDatums::{solve, solve_with_occupied, solve_with_occupied_and_battery_top, solve_with_occupied_and_battery, solve_with_occupied_and_battery_mode}` | 5 telescoping overloads (`#[allow(clippy::too_many_arguments)]` at L262). **19 total call sites**: 4 prod (`resolve.rs:298,314`, `part_geometry.rs:90`, `keepouts.rs:523`) + 15 tests (`datums.rs` [9], `datums_tests.rs` [4], `two_piece/tests.rs:94`, `attachments/tests.rs:19`). | Collapse to `DatumSolveInput<'a>` + single `EnclosureDatums::solve(input)`. |
| `core/crates/mechanical-base/src/mechanical/datums.rs` | L47–55, L79–118 | `plate_stock_range`, `body_z_span`, `shell_stock_bands` | Branch on `CaseKind::{Plate, Tray, Lid}` + `body.{z, thickness, wall_height}`. | Derive Z spans from `body.ops` (`body_ops_z_span`) with `pcb_source` fallback; delete `shell_stock_bands`. |
| `core/crates/mechanical-compilers/src/resolve.rs` | L261–297 | Stage-1 `SlopedUnderside::from_tilt_angles` | Computes `wedge_gain_mm` with `z_origin = 0.0`, then discards `SlopedUnderside` instead of carrying tilt context onto `CompileContext`. | Populate `CompileContext::underside_tilt` via shared `ResolvedUnderside`. |
| `core/crates/mechanical-compilers/src/compilers/attachments/weights.rs` | L52–110 | `compile_weights` | Emits horizontal `WeightPocket` even when `spec.exposed` + typing/tenting wedge active. | Skip horizontal `WeightPocket` when `spec.exposed && ctx.has_underside_tilt()`; emit warning once cleanly. |
| `core/crates/mechanical-compilers/src/compilers/sculpting/wedge.rs` | L83–568 | `apply_typing_wedge` | Calls `ensure_ops_shell` (L113), deletes exposed `WeightPocket` via `ops.retain` (L356–369), retroactively mutates `z_min` on `Extrude`/`Union*`/`Subtract*` ops to `z_deepest - 1.0` (L370–413), adds `:wedge-ext` cone extensions (L392–434). | Shrink to emitting `TypingWedge` `ClipPlane` + optional `BatteryPocket` (`SubtractPrism` / `SubtractSlopedPocket`) + sandwich warning + exposed-weight pose. |

### 2.2 Duplicated Shell Builders, Deferred Lowering & Dual-Mode Dispatchers

| File | Lines | Symbol(s) | Current Role & Verified Call Sites | Track 1 Action |
| --- | --- | --- | --- | --- |
| `core/crates/mechanical-base/src/mechanical/exact_lowering.rs` | L1–588 (all) | `FilletOps` (L10), `MountShellSpan` (L141), `lower_mounts_to_ops` (L186), `lower_legacy_features_to_ops` (L241), `ensure_ops_shell` (L379), `stock_extrusions` (L437), `lower_gasket_grooves` (L505) | Legacy-to-`BodyOp` deferred lowering + `FilletOps` shadow replacement map. Called from `resolve.rs:520,572`, `two_piece.rs:3,27,796,1155`, `sculpting/{wedge,chamfers,cross_bores}.rs`, `joints.rs:559`. | **DELETE entire file** (`--must-delete`), replaced by `shell_builder.rs` (~280 LOC). |
| `core/crates/mechanical-compilers/src/compilers/shared.rs` | L51–52, L302–549, L708–843 | `CompiledEnclosure::{pending_exact_shells, fillet_ops}`, `build_base_enclosure`, `build_middle_frame`, `push_spacer_bodies`, `raise_tray_rim`, `add_tray_plate_driver_holes` | Builds legacy contour-only bodies (`CaseKind::Tray/Lid/Plate`) and mutates `wall_height` / `cavity_corner_radius` in `raise_tray_rim`. | Replace with direct `ShellBuilder` emission; delete `pending_exact_shells` & `fillet_ops`; emit analytic `SubtractCylinder` for tray driver holes. |
| `core/crates/mechanical-compilers/src/compilers/two_piece.rs` | L1147–1460 | `shell_ops` (L1147), `lower_pending_exact_shells` (L1374) | Second duplicated stock/cavity/fillet/lip builder + deferred Stage-3 lowering loop (called at `resolve.rs:504`, `two_piece/tests.rs` [3], `dfm_tests.rs:117`). | Replace `shell_ops` with `ShellBuilder`; delete `lower_pending_exact_shells`; keep tiny 20-line `relieve_alignment_lips(bodies)` on `BodyOp`s. |
| `core/crates/mechanical-compilers/src/compilers/gasket.rs` | L161–388 | `exact_shell_ops_for_lip_step` | Third duplicated stock/cavity/lip builder staging into `pending_exact_shells` (L385–386). | **DELETE**; `InternalGasket::assemble_case_shells` builds both shells directly via `ShellBuilder` (with optional lip/step). |
| `core/crates/mechanical-base/src/mechanical/gasket/internal/{assembly,styles,magnetic_rails}.rs` | `assembly.rs:152–609`, `styles.rs:10–219`, `magnetic_rails.rs:916–1078` | `ShellAssemblyState`, `build_hard_stops`, `build_o_ring_pockets`, `build_pad_pockets`, `build_closure_features`, `build_magnet_features`, `build_magnetic_rail_features`, `assemble_case_shells` | Accumulate legacy `CaseFeature`/`CaseOpening`/`feature_semantics` on `bottom` and `top-case`; `push_gasket_element_body` emits empty-`ops` flat pads. | Accumulate `Vec<BodyOp>` directly via `ShellBuilder`; emit `BodyOp::Extrude` on gasket elements. |
| `core/crates/mechanical-compilers/src/resolve.rs` | L394–396, L409–414, L504–537, L571–586 | `CompiledPhase::{pending_exact_shells, exact_shell_ids, fillet_ops}`, `lower_pending_exact_shells`, `ensure_ops_shell` loop, post-DFM `publish_ops` hot-swap | 4-stage deferral/hot-swap ceremony between Stage 2, Stage 3, and Stage 4/5. | **DELETE** all 4 blocks; Stage 2 emits final arc-preserving `BodyOp`s directly. |
| `core/crates/mechanical-base/src/mechanical/types.rs` | L335–408 | `LegacyCutDedup`, `push_prism_cut` (`if !body.ops.is_empty()` at L366) | **11 call sites** across `ports.rs` [2], `top_windows.rs` [5], `weights.rs` [1], `badges.rs` [1], `resolver.rs` [2]. | Delete `LegacyCutDedup`; replace with 10-line `push_subtract_prism` pushing `BodyOp::SubtractPrism` directly. |
| `core/crates/mechanical-base/src/mechanical/joints.rs` | L179–188, L547–604 | `CompiledJoints::{mounts_by_body, features_by_body, semantics_by_body}`, `apply_compiled_joints` (`if !body.body.ops.is_empty()` at L550) | Dual-mode joint application (appends ops vs legacy `mounts`/`features`/`feature_semantics`). | Emit `ops_by_body: BTreeMap<String, Vec<BodyOp>>` directly from `compile_joints`; delete legacy branch. |
| `core/crates/mechanical-base/src/mechanical/ports.rs` | L919–1047 | `snap_single_body_ports` (dual `body.openings` L955 + `body.ops` L972), `fit_openings` (mutates `body.openings` L1009) | Mutates legacy `body.openings` then re-runs on `body.ops`. | Unify into `apply_ports` fitting, snapping, and splitting ports directly into `BodyOp::SubtractPrism` ops (zero pre-populated unfitted openings). |
| `core/crates/mechanical-base/src/mechanical/gasket/internal/motion/validation.rs` | L96–292, L377–383 | `LegacyBounds`, `append_legacy_region_sections`, `collect_legacy_mount_sections`, `append_legacy_feature_sections`, `legacy_sections()`, `if body.body.ops.is_empty()` (L378) | 197 lines of legacy section reconstruction. | **DELETE**; `sections()` evaluates `body.body.ops.iter().filter_map(exact_section)` only. |

### 2.3 Wire Contracts, Kernel Preparation, DFM, CAD Core & Web Consumers

| File | Lines | Symbol(s) | Current Role & Verified Call Sites | Track 1 Action |
| --- | --- | --- | --- | --- |
| `contracts/rust/src/case.rs` | L930–1186 | `CaseBody` (8 legacy fields), `CaseKind`, `CaseFeature`, `PreparedCaseRegion.{cavities,gaskets,mounts}`, `PreparedGasketRegion`, `CasePcbSource` | Carries 8 legacy fields + `Option<BodyRole>` fallback to `CaseKind`. | Make `role: BodyRole` non-optional; delete 8 legacy fields + 3 legacy types; add `CasePcbSource::drills: Vec<CasePcbDrill>`. |
| `contracts/rust/src/support_owner.rs` | L1–1160 (690 prod + 470 test) | `outside_area_below_owner_cutoff` (L611), `difference_area` (L575), `add_breaks`/`integrate`/`segment_hits` (L235–609), `ring_has_self_intersection` (L393), `normalize_case_profile_region` (L636) | `outside_area_below_owner_cutoff` has only 3 callers (`kernel/case.rs:107,360`, `cad/core/build.rs:423`), all dying with `SupportPrism` + `CaseBody::gasket`. | **DELETE `support_owner.rs`** (`--must-delete`); move deduplicated `ring_has_self_intersection` + `normalize_case_profile_region` into ~230-line `contracts/rust/src/ring_topology.rs` (0 boolean-area code). |
| `core/crates/kernel/src/case.rs` | L61–200, L278–617 | `prepare_body`, `gasket_profiles`, `validate_gasket`, `fillet_profile_impl` (`round_exterior`/`owner`), `validate_body`, `validate_features_and_openings` | Dual legacy/ops preparation; dummy `body.clearance` offset path (only prod caller: `modules/occupancy.rs:619`); `SupportPrism` `BigRational` owner loop. | Require `!body.ops.is_empty()` for non-`pcb_source`; delete legacy cavity/gasket/mount/feature/clearance paths; add direct `offset_contours` for `occupancy.rs`. |
| `core/crates/kernel/src/case/readers.rs` | L1–684 | `BodyDetails`, `BodyFrame`, `from_source_regions` (L234), `read_features` (L104), `body_work` (L624) | Dual `if body.ops.is_empty()` (L200, L632) + returns `Cow<CaseFeature>` + reads `body.{kind, gasket, cavity_corner_radius, openings, mounts, features, feature_semantics}`. | Pure `BodyOp` reader: infer regions from primary `Extrude` ops, recover cavity `corner_radius` from `RingSegment::Arc`, replace `CaseFeature` with internal `OpFeatureDetail`. |
| `core/crates/mechanical-base/src/mechanical/dfm.rs` & `dfm/rules.rs` | `dfm.rs:390–882`, `rules.rs:114–121` | `BodyCheck::{seats, openings}`, `check_with_fixes`, `requires_multi_setup` | Reads `CaseFeature`, `body.kind`, `body.cavity_corner_radius`, `body.feature_semantics`, hardcoded `body.id == "bottom"` / `part_id` strings. | Consume `OpFeatureDetail` + `BodyDetails` cavities + `BodyRole`; delete `feature_semantics` scan in `rules.rs:114`. |
| `core/crates/mechanical-base/src/modules/{occupancy,preview}.rs` | `occupancy.rs:238,325,358,619`, `preview.rs:82,135` | `attach_case_supports`, `occupied`, `prepare_preview` | Pushes `body.mounts`, uses dummy `envelope.body.clearance`, populates `body.mounts` for PCB drills. | Emit `BodyOp`s in `attach_case_supports` & `prepare_preview`; call `crate::case::offset_contours` in `occupied`; put PCB drills in `pcb_source.drills`. |
| `cad/core/src/layered/{build,preview,preview/ops,pcb,validation,contours/parse}.rs` | `build.rs:182–647,826–875`, `preview.rs:85–86`, `preview/ops.rs:277–356,614–646`, `pcb.rs:37–52,127–148`, `validation.rs:120–226`, `parse.rs:210–304` | `build_regions`, `region_inputs`, `region_features`, `preview_regions`, `connected`, `has_legacy_features`, `cavity_polygon`, `fillet_at` | ~750 prod LOC of legacy region-builder + arc reverse-engineering + `body.mounts` PCB drill reading. | **DELETE** `build_regions`, `region_inputs`, `region_features`, `preview_regions`, `connected`, `cavity_polygon`, `fillet_at`; read `source.drills` in `pcb.rs`; route `build_layered_case` purely to `pcb::build` or `build_ops`. |
| `cad/wasm/src/model/generated/cache.rs` | L80–151 | `same_body`, `estimated_ir_bytes` | Exhaustive destructuring of `CaseBody` legacy fields. | Update destructuring & byte estimate to slimmed `CaseBody`. |
| `web/crates/runtime/src/{physical_pcb,captured_case/prepare,mechanical_package,runtime/mechanical_export}.rs` | `physical_pcb.rs:53–93`, `prepare.rs:308–331`, `mechanical_package.rs:264,598,652`, `mechanical_export.rs:394` | `install_source_pcb`, unpopulated `pcb-reference`, plate mount notes/SVG/callouts, DXF/SVG mount drills | Read `body.mounts` on plates/PCBs; construct legacy `CaseKind::Plate` fallback `pcb-reference`. | Migrate `pcb-reference` to `BodyOp::Extrude` + `CasePcbSource::drills`; read mount drills from `BodyOp::SubtractCylinder` via shared helper `body_mount_drills`. |
| `web/crates/case/src/{case_draft_preview,case_handles,workspace,mechanical_settings}.rs` | `case_draft_preview.rs:60–121`, `case_handles.rs:523–550`, `workspace.rs:610`, `mechanical_settings.rs:126` | `draft_body`, `mount_constraints`, finding target lookup, `unsaved_pcb_holes` | Read `body.kind`, `body.openings`, `body.mounts`, `body.regions`. | **Track 3 seam**: `case_draft_preview.rs` switches from `CaseKind` to `BodyRole` + `wall_height`; `case_handles.rs` reads `BodyDetails::new(body)`; `workspace.rs` & `mechanical_settings.rs` read `body_mount_drills` / `assembly.pcb_mount_requirements`. |

### 2.4 Remaining Hardcoded `body.id` String Branches Audited in Core

| File | Line(s) | Current Pattern | Replacement |
| --- | --- | --- | --- |
| `core/crates/mechanical-compilers/src/construction.rs` | L111, L156 | `match body.id.as_str() { "plate-foam" \| "bottom-foam" => ... }` | Keep foam subtype distinction via `body.explosion_group` (`ExplosionGroup::Plate` vs `BottomShell`) or typed `BodyRole` + `body.name` (default label from `BodyRole::default_label()`). |
| `core/crates/mechanical-base/src/mechanical/dfm.rs` | L28, L879, L916 | `part_id.ends_with("foam") \|\| part_id.starts_with("gasket:")`, `body.id == "bottom"`, `match part_id { "plate" \| "bottom" \| ... }` | Check `body.role.is_soft_element()` instead of string prefix/suffix in `check_with_fixes`; check `body.role == BodyRole::BottomCase` at L879; switch `floor_dimension_for_part` on `(body.role, body.explosion_group)`! (Keep `body_process_record(config, &body.id)` string-keyed since `PartProcess.part_id` is user-serialized.) |
| `core/crates/mechanical-base/src/mechanical/ports.rs` | L1007 | `gasket && matches!(body.body.id.as_str(), "bottom" \| "top-case")` | `gasket && matches!(body.body.role, BodyRole::BottomCase \| BodyRole::TopCase)` |
| `core/crates/mechanical-base/src/mechanical/resolver.rs` | L414, L489, L541 | `entry.body.id == "plate" \|\| ...`, `entry.body.id == "top-case"` | `entry.body.role == BodyRole::Plate`, `entry.body.role == BodyRole::TopCase` |
| `core/crates/mechanical-base/src/mechanical_checks.rs` | L58 | `.find(\|entry\| entry.body.id == "plate")` | `.find(\|entry\| entry.body.role == BodyRole::Plate)` |
| `core/crates/mechanical-compilers/src/compilers/shared.rs` | L734, L791, L829 | `entry.body.id == "bottom"`, `entry.body.id == "plate" && kind == Plate` | `entry.body.role == BodyRole::BottomCase`, `entry.body.role == BodyRole::Plate && entry.body.wall_height.unwrap_or(0.0) <= 0.0` |
| `core/crates/mechanical-compilers/src/compilers/top_windows.rs` | L178, L325, L501 | `body_ir.body.id == "plate" \|\| role == Plate`, `body.id == "bottom" && role == BottomCase` | Pure `role == BodyRole::Plate` / `role == BodyRole::BottomCase` |
| `core/crates/mechanical-base/src/mechanical/gasket/internal/motion/{validation,foam_clearance}.rs` | `validation.rs:646`, `foam_clearance.rs:58,129` | `matches!(body.id.as_str(), "plate" \| "plate-foam" \| "bottom-foam")`, `matches!(id, "bottom" \| "top-case")` | `matches!(body.role, BodyRole::Plate \| BodyRole::Foam)`, `matches!(body.role, BodyRole::BottomCase \| BodyRole::TopCase)`, `body.role == BodyRole::Foam` |
| `core/crates/mechanical-base/src/mechanical/gasket/{shared,internal,internal/assembly,internal/envelope}.rs` | `assembly.rs:156,183,280,547,571,945`, `shared.rs:827,880`, `internal.rs:178`, `envelope.rs:378` | `.find(\|b\| b.body.id == "bottom" / "plate" / "middle-frame")` | Match on `BodyRole::{BottomCase, TopCase, Plate, MidLayer}` (and for plateless retain: `!(entry.body.role == BodyRole::Plate || (entry.body.role == BodyRole::Foam && entry.body.explosion_group == Some(ExplosionGroup::Plate)))`). |

---

## 3. Target Architecture & API Design

### 3.1 Before vs After Pipeline Flow

```mermaid
flowchart TD
    subgraph Before["Before (c52789b3c: Dual IR + Deferred Lowering + Hot-Swap)"]
        B1["Stage 1: 5x EnclosureDatums::solve_* + SlopedUnderside(0)"]
        B2["Stage 2: Compilers emit legacy CaseKind/CaseFeature/CaseOpening/Mount\n+ TwoPiece/Gasket stage pending_exact_shells + FilletOps\n+ weights.rs emits horizontal WeightPocket"]
        B3["Stage 3: Dual-mode joints/ports/top_windows (if !ops.is_empty)\n-> lower_pending_exact_shells -> ensure_ops_shell\n-> wedge.rs deletes WeightPocket & mutates op z_mins"]
        B4["Stage 4: case::prepare (dual regions + BigRational SupportPrism)\n-> gasket motion (legacy_sections + exact_section)\n-> DFM (reads sampled chords + cavity_corner_radius)"]
        B5["Stage 5: Post-DFM FilletOps hot-swap on case.bodies & prepared.bodies"]
        B6["cad/core: build_ops OR build_regions (cavity_polygon) OR pcb::build\npreview: preview_ops OR preview_regions"]
        B1 --> B2 --> B3 --> B4 --> B5 --> B6
    end

    subgraph After["After Track 1 (Single BodyOp IR + Unified ShellBuilder)"]
        A1["Stage 1: EnclosureDatums::solve(DatumSolveInput)\n+ ResolvedUnderside on CompileContext"]
        A2["Stage 2: All 5 Compilers + Gasket + Attachments\nbuild every body via ShellBuilder -> arc-preserving Vec<BodyOp>\n(BottomCase extrudes directly to z_deepest - 1.0;\nweights.rs skips horizontal pocket when tilted)"]
        A3["Stage 3: Pure BodyOp passes\njoints::compile_joints -> Vec<BodyOp>\nports::apply_ports + top_windows + modules -> BodyOp::SubtractPrism\nrelieve_alignment_lips -> sculpting (ClipPlane / Chamfer / CrossBore / SlopedPocket)"]
        A4["Stage 4: O(|ops|) case::prepare (validate_body_ops / pcb_source)\n-> BodyDetails (lazy arc tessellation + arc corner_radius)\n-> DFM + gasket motion (BodyOp-only) + PartDescriptors"]
        A5["cad/core: pcb::build (source.drills) OR build_ops\npreview: preview_ops (zero legacy region path)"]
        A1 --> A2 --> A3 --> A4 --> A5
    end
```

### 3.2 Stage-1 `DatumSolveInput` & `ResolvedUnderside`

Located in `core/crates/mechanical-base/src/mechanical/datums.rs` and `core/crates/mechanical-base/src/mechanical/tilt.rs`:

```rust
/// Single structured input replacing the 5 telescoping `EnclosureDatums::solve_*` overloads.
#[derive(Clone, Copy, Debug)]
pub struct DatumSolveInput<'a> {
    pub config: &'a MechanicalConfiguration,
    /// Lowest nominal floor (may include fixed case-mounted module supports).
    pub nominal_floor_z: f64,
    /// Moving PCB/component underside floor requiring gasket travel clearance.
    pub occupied_floor_z: f64,
    /// Top Z ceiling available for the battery cell (`-pcb_thickness` by default).
    pub battery_top_z: f64,
    pub battery_height: f64,
    /// Extra vertical depth absorbed by the sloped underside while keeping `bottom_thickness`.
    pub wedge_gain_mm: f64,
    /// Whether the recessed cell follows the sloped underside plane.
    pub battery_sloped: bool,
}

impl<'a> DatumSolveInput<'a> {
    pub fn new(config: &'a MechanicalConfiguration, floor_z: f64) -> Self {
        Self {
            config,
            nominal_floor_z: floor_z,
            occupied_floor_z: floor_z,
            battery_top_z: -config.pcb_thickness,
            battery_height: 0.0,
            wedge_gain_mm: 0.0,
            battery_sloped: false,
        }
    }
}

impl EnclosureDatums {
    pub fn solve(input: DatumSolveInput<'_>) -> Self { /* single canonical implementation */ }
}
```

Shared underside resolution in `core/crates/mechanical-base/src/mechanical/tilt.rs`:

```rust
/// Finalized underside tilt plane and stock extension computed from a shell's actual outer bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedUnderside {
    pub plane: SlopedUnderside,
    pub lo: Vec2,
    pub hi: Vec2,
    pub z_front: f64,
    pub z_deepest: f64,
    /// Bottom Z from which the base stock & bottom-entry through-holes extrude (`z_deepest - 1.0`).
    pub stock_z_min: f64,
}

impl ResolvedUnderside {
    /// Resolve the clamped underside plane for `outer_contours` and nominal `[old_base, floor_top]`.
    /// Emits chin-clamp / battery-tilt warnings into `diagnostics` once, without mutating any ops.
    pub fn resolve(
        config: &MechanicalConfiguration,
        datums: &EnclosureDatums,
        outer_contours: &[Contour],
        old_base: f64,
        floor_top: f64,
        max_front_for_battery: Option<f64>,
        body_id: &str,
        diagnostics: &mut Vec<Finding>,
    ) -> Option<Self>;
}
```

And on `CompileContext<'a>` (`core/crates/mechanical-compilers/src/compilers/shared.rs`):

```rust
pub struct CompileContext<'a> {
    // ... existing fields ...
    /// Non-`None` when `config.exterior_profile` has a positive typing angle or non-zero tenting
    /// angle, anchored at `z_origin = 0.0` over the Stage-1 frame bounds.
    pub underside_tilt: Option<SlopedUnderside>,
}

impl CompileContext<'_> {
    pub fn has_underside_tilt(&self) -> bool {
        self.underside_tilt.is_some()
    }
}
```

**How `weights.rs`, `ShellBuilder`, and `wedge.rs` coordinate cleanly:**
1. Stage 1 computes `underside_tilt` once for `wedge_gain_mm` and passes it on `CompileContext`.
2. When building `BottomCase`, `ShellBuilder::with_underside(resolved_underside)` extrudes the bottom stock directly over `[resolved.stock_z_min, z_top]` (`z_deepest - 1.0 .. z_top`) and sets `body.z = Some(resolved.z_deepest)` and `body.thickness = floor_top - resolved.z_deepest`. Bottom-entry through-holes and counterbores in Stage 3 naturally span down to `stock_z_min`, and countersink cones (`SubtractCone`) emit their downward clearance cylinder to `stock_z_min` at creation time.
3. `attachments/weights.rs` checks `if spec.exposed && ctx.has_underside_tilt()`: it skips cutting a horizontal `WeightPocket` completely, emits the `typing-wedge-exposed-weight` notice once, and leaves the weight body for `wedge.rs` to pose flush onto `resolved.plane`.
4. `sculpting/wedge.rs` no longer calls `ensure_ops_shell`, no longer calls `ops.retain(...)` to delete `WeightPocket`s, and no longer rewrites `z_min` across existing ops! It only cuts the optional `BatteryPocket` (`SubtractPrism` before `ClipPlane`, or `SubtractSlopedPocket` after `ClipPlane`), pushes the `TypingWedge` `ClipPlane`, poses exposed weights, and emits the sandwich wedge warning.

### 3.3 Unified Parametric `ShellBuilder` DSL

Located in `core/crates/mechanical-base/src/mechanical/shell_builder.rs` (replacing `exact_lowering.rs`):

```rust
/// Alignment tongue-and-groove parameters shared by TwoPiece and Gasket shells.
#[derive(Clone, Copy, Debug)]
pub struct LipStepSpec {
    pub seam_z: f64,
    pub height: f64,
    pub width: f64,
    pub radial_clearance: f64,
    pub vertical_clearance: f64,
}

/// Composable parametric builder emitting arc-preserving `Vec<BodyOp>` directly.
pub struct ShellBuilder {
    revision: u64,
    body: CaseBody,
    contours: Vec<Contour>,
    ops: Vec<BodyOp>,
}

impl ShellBuilder {
    /// Flat sheet body (`Plate`, `Foam`, `Spacer`, `GasketElement`, `Weight`, `Badge`,
    /// `SidePanel`, `PortInsert`, Sandwich layer, unpopulated `pcb-reference`).
    pub fn flat_plate(
        revision: u64,
        id: impl Into<String>,
        name: impl Into<String>,
        board_id: impl Into<String>,
        role: BodyRole,
        z: f64,
        thickness: f64,
        contours: Vec<Contour>,
    ) -> Result<Self, String>;

    /// Walled bottom housing (Tray tub, Rigid bottom, TwoPiece bottom, Gasket bottom):
    /// extrudes full stock `[stock_z_min, wall_top]` and cuts arc-filleted interior cavities
    /// over `[floor_z, wall_top]` in one pass (zero `FilletOps` hot-swap).
    pub fn walled_tub(
        revision: u64,
        id: impl Into<String>,
        name: impl Into<String>,
        board_id: impl Into<String>,
        z_bottom: f64,
        floor_z: f64,
        wall_top: f64,
        wall_thickness: f64,
        cavity_corner_radius: Option<f64>,
        underside: Option<ResolvedUnderside>,
        outer_contours: Vec<Contour>,
    ) -> Result<Self, String>;

    /// Open-frame top bezel or multi-band upper shell (TwoPiece top-case, Gasket top-case,
    /// IntegratedPlate lid/top-case): extrudes one or more Z bands with optional arc-filleted
    /// skirt/bezel openings.
    pub fn multi_band_shell(
        revision: u64,
        id: impl Into<String>,
        name: impl Into<String>,
        board_id: impl Into<String>,
        role: BodyRole,
        z_base: f64,
        thickness: f64,
        wall_height: Option<f64>,
        wall_thickness: Option<f64>,
        contours: Vec<Contour>,
    ) -> Self;

    /// Append one extruded profile band `[z_min, z_max]` with optional arc-filleted inner holes.
    pub fn extrude_band(
        &mut self,
        id_prefix: &str,
        contours: &[Contour],
        z_min: f64,
        z_max: f64,
        hole_fillet_radius: Option<f64>,
    ) -> Result<&mut Self, String>;

    /// Cut explicit cavity windows over `[z_min, z_max]` with analytic arc fillets.
    pub fn subtract_filleted_cavities(
        &mut self,
        id_prefix: &str,
        outer: &[Contour],
        cavities: &[Contour],
        z_min: f64,
        z_max: f64,
        corner_radius: Option<f64>,
    ) -> &mut Self;

    /// Emit upward alignment tongue (`StepRabbet { inset: +width }`) on a bottom shell.
    pub fn add_alignment_tongue(&mut self, outer: &[Contour], lip: LipStepSpec) -> &mut Self;

    /// Emit downward alignment rabbet (`StepRabbet { inset: -(width + radial_clearance) }`)
    /// with optional interior stock restoration (`restore_inner_offset`, used by Gasket shells).
    pub fn add_alignment_rabbet(
        &mut self,
        outer: &[Contour],
        top_holes: &[ExactRing],
        lip: LipStepSpec,
        restore_inner_offset: Option<f64>,
    ) -> Result<&mut Self, String>;

    /// Direct typed feature/cut helpers with automatic unique ID generation.
    pub fn union_prism(&mut self, id_hint: &str, ring: ExactRing, z_min: f64, z_max: f64, allow_exterior: bool, semantic: Option<FeatureSemantic>) -> &mut Self;
    pub fn subtract_prism(&mut self, id_hint: &str, ring: ExactRing, z_min: f64, z_max: f64, semantic: Option<FeatureSemantic>) -> &mut Self;
    pub fn union_cylinder(&mut self, id_hint: &str, at: Vec2, radius: f64, z_min: f64, z_max: f64, semantic: Option<FeatureSemantic>) -> &mut Self;
    pub fn subtract_cylinder(&mut self, id_hint: &str, at: Vec2, radius: f64, z_min: f64, z_max: f64, semantic: Option<FeatureSemantic>) -> &mut Self;
    pub fn subtract_cone(&mut self, id_hint: &str, at: Vec2, r_bottom: f64, r_top: f64, z_min: f64, z_max: f64, semantic: Option<FeatureSemantic>) -> &mut Self;

    pub fn with_pose(mut self, pose: Pose3) -> Self;
    pub fn with_explosion_group(mut self, group: Option<ExplosionGroup>) -> Self;
    pub fn build(self) -> CaseIR;

    /// Rebuild a flat body's `Extrude` ops in place after contour adjustments (`apply_allowance`,
    /// `clear_foam`) while preserving any non-`Extrude` feature ops (e.g., driver holes).
    pub fn rebuild_flat_extrudes(body: &mut CaseIR, new_contours: Vec<Contour>) -> Result<(), String>;
}
```

**Why `FilletOps` disappears completely:**
- `ShellBuilder` runs `crate::case::fillet_profile_with_arcs(outer, cavities, radius)` (dropping the unused `owner` / `round_exterior` params) and immediately stores the exact arc-preserving `ExactRing` inside `BodyOp::SubtractPrism` / `BodyOp::Extrude.holes`.
- `BodyDetails::add_cavity` (`core/crates/kernel/src/case/readers.rs:500-510`) already extracts `corner_radius` directly from `RingSegment::Arc` and lazily tessellates `ExactRing` at `0.005 mm` chord deviation when `dfm.rs` runs geometric web/distance checks.
- `gasket/internal/motion/validation.rs::exact_section` already tessellates `ExactRing` via `ring_path(ring)` at `ARC_CHORD_ERROR`.
- Result: zero sampled-vs-exact divergence, zero `FilletOps` map, zero post-DFM `publish_ops` hot-swap on `case.bodies` and `prepared.bodies`.

### 3.4 Cleaned `CaseBody`, `CasePcbSource` & `PreparedCaseIR` (`contracts/rust/src/case.rs`)

```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CasePcbDrill {
    pub id: String,
    pub at: Vec2,
    pub diameter: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CasePcbSource {
    pub contours: Vec<CasePcbSourceContour>,
    pub slots: Vec<CasePcbSlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drills: Vec<CasePcbDrill>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaseBody {
    pub id: String,
    pub name: String,
    #[serde(rename = "boardId")]
    pub board_id: String,
    #[serde(default)]
    pub role: BodyRole,
    #[serde(rename = "explosionGroup", default, skip_serializing_if = "Option::is_none")]
    pub explosion_group: Option<ExplosionGroup>,
    #[serde(default, skip_serializing_if = "Pose3::is_identity")]
    pub pose: Pose3,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ops: Vec<BodyOp>,
    #[serde(rename = "allowMultiShell", default, skip_serializing_if = "is_false")]
    pub allow_multi_shell: bool,
    #[serde(rename = "materialId", default, skip_serializing_if = "Option::is_none")]
    pub material_id: Option<String>,
    /// Nominal base elevation (required for `pcb_source`; DFM / descriptor / Track 3 seam metadata).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<f64>,
    /// Nominal slab/floor thickness (required for `pcb_source`, DFM `min_floor`, `PartDescriptor`).
    pub thickness: f64,
    /// Optional nominal wall height (DFM `min_wall`, chamfer clamp, Track 3 `case_draft_preview` seam).
    #[serde(rename = "wallHeight", default, skip_serializing_if = "Option::is_none")]
    pub wall_height: Option<f64>,
    /// Optional nominal wall thickness (DFM `min_wall`, cross-bore/chamfer clamp, Track 3 seam).
    #[serde(rename = "wallThickness", default, skip_serializing_if = "Option::is_none")]
    pub wall_thickness: Option<f64>,
    /// Preserved exact authored PCB plate geometry (`ops` must be empty when `Some`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcb_source: Option<CasePcbSource>,
}

/// Compatibility footprint projection populated ONLY for `pcb_source` bodies (empty on `BodyOp` bodies).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreparedCaseRegion {
    pub outer: Vec<Vec2>,
    pub holes: Vec<Vec<Vec2>>,
}
```

**Deleted from `contracts/rust` in Track 1:**
- `CaseBody` fields removed (8): `kind`, `features`, `openings`, `mounts`, `gasket`, `feature_semantics`, `cavity_corner_radius`, `clearance`.
- Types deleted (3): `CaseKind`, `CaseFeature`, `PreparedGasketRegion`.
- Fields removed from `PreparedCaseRegion` (3): `cavities`, `gaskets`, `mounts`.
- Module deleted (1): `contracts/rust/src/support_owner.rs` (including `support_polygon_outside_area_below_owner_cutoff`, `difference_area`, `add_breaks`, `integrate`, `segment_hits`) — replaced by deduplicated `contracts/rust/src/ring_topology.rs` (~230 prod LOC) exporting only `ring_has_self_intersection` and `normalize_case_profile_region`.
- Preserved for Track 2 / model crates: `CaseOpening`, `Mount`, `MountKind`, `Gasket`.

### 3.5 Native `BodyOp` Consumers (`case::prepare`, `BodyDetails`, `dfm.rs`, `cad/core`)

- **`core/crates/kernel/src/case.rs::prepare_body`**:
  1. `validate_ops::validate_pose(&body.pose, id)?`
  2. If `body.pcb_source.is_some()`: require `body.ops.is_empty()`, validate `thickness > 0`, finite `z`, validate `pcb_source.drills`, and normalize `ir.contours` into `PreparedCaseRegion { outer, holes }`.
  3. Else: require `!body.ops.is_empty()`, run `validate_ops::validate_body_ops(body)?`, and return `PreparedCaseIR { revision, body, regions: Vec::new() }`. Zero redundant `clean_unoffset_contours` / `group_contours` / `BigRational` work on every `BodyOp` body!
- **`core/crates/kernel/src/case/readers.rs::BodyDetails`**:
  - Replaces `FeatureDetail { feature: Cow<CaseFeature>, .. }` with `OpFeatureDetail { id: &'a str, kind: OpFeatureKind, semantic: Option<FeatureSemantic> }` where `OpFeatureKind` is `RoundSeat { at, z, height, diameter } | ConicalSeat { at, z, height, diameter, end_diameter } | SupportPrism { points: Vec<Vec2>, z, height } | PrismPocket { ring: &'a ExactRing, z, height }`.
  - Derives `stock: ZSpan` directly from the bounding `[min z_min, max z_max]` of `BodyOp::Extrude` ops (clamped by `body.z` / `TypingWedge` where present, or `z..z+thickness` for `pcb_source`).
  - Lazily populates `regions` from primary `BodyOp::Extrude` ops (tessellating `ExactRing` at `0.005 mm` chord deviation) — works identically whether `part.regions` is empty (`BodyOp` bodies) or populated (`pcb_source`).
  - Exports a tiny `pub fn body_mount_drills(body: &CaseBody) -> Vec<MountDrill>` helper (returning `{ id, at, diameter }` from `BodyOp::SubtractCylinder` with `id.starts_with("hole:")`) shared by `web/crates/runtime/src/{mechanical_package,runtime/mechanical_export}.rs` and `web/crates/case/src/{workspace,mechanical_settings}.rs`.
- **`cad/core/src/layered/build.rs`**:
  - `build_layered_case` dispatches strictly between `if input.body.pcb_source.is_some() { pcb::build(input)? } else { build_ops(input)? }`.
  - `is_pure_flat_sheet` checks `input.body.pcb_source.is_none()` and `input.body.ops` consists solely of 1+ `BodyOp::Extrude` ops whose `outer`/`holes` contain only `RingSegment::Line` segments (preserving the zero-CSG fast triangulation path for flat plates, foams, spacers, weights, badges, side panels, and sandwich layers!).
  - `preview::build` routes directly to `preview_ops` (zero `preview_regions` branch).

---

## 4. Multi-Wave Execution Plan

Track 1 executes across **4 sequential sub-waves (`1A` → `1B` → `1C` → `1D`)**. Every sub-wave merges to a green, compiling `dev` branch, caps concurrency at **2–3 file-disjoint worktree lanes**, spreads lanes across providers per `docs/agents/model-routing.md`, and gates foundational-crate churn.

> **Shared Build Lock Convention (mandatory for every Cargo / browser command in all lanes & coordinator passes):**
> ```bash
> exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
> export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
> export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
> ```

---

### Wave 1A — Foundation: `DatumSolveInput`, `ResolvedUnderside`, `ShellBuilder` & Arc-Native `BodyDetails`

**Goal:** Land all additive Track 1 primitives cleanly without breaking any existing compiler or wire contract.

| Lane | Provider / Model (`delegate_task`, `isolation: "worktree"`) | Strictly Owned Files | Deliverables |
| --- | --- | --- | --- |
| **1A-1** | Antigravity Hydrogen (`gemini-4-hydrogen`, `thought_level: "high"`) | `core/crates/mechanical-base/src/mechanical/datums.rs`, `core/crates/mechanical-base/src/mechanical/tilt.rs`, `core/crates/mechanical-base/src/mechanical/shell_builder.rs` *(NEW)*, `core/crates/mechanical-base/src/mechanical.rs`, `core/crates/mechanical-base/src/mechanical/part_geometry.rs`, `core/crates/mechanical-base/src/mechanical/keepouts.rs`, `core/crates/mechanical/src/mechanical/tests/datums_tests.rs` | 1. Replace 5 `EnclosureDatums::solve_*` overloads with `DatumSolveInput<'a>` + `EnclosureDatums::solve`.<br>2. Add `body_ops_z_span(&[BodyOp])`.<br>3. Add `ResolvedUnderside::resolve` to `tilt.rs`.<br>4. Implement `ShellBuilder` + unit tests in `shell_builder.rs` (including flat plate, walled tub, multi-band shell, filleted cavities, alignment tongue/rabbet, underside tilt, `rebuild_flat_extrudes`). |
| **1A-2** | Claude Opus 5.5 (`claude-opus-5-5`, `effort: "medium"`) | `core/crates/kernel/src/case.rs`, `core/crates/kernel/src/case/readers.rs`, `core/crates/kernel/src/case/validate_ops.rs`, `core/crates/kernel/src/case/tests.rs` | 1. Add `crate::case::offset_contours` (replacing dummy `body.clearance` in Wave 1B).<br>2. Upgrade `BodyDetails::new` so it infers regions, cavities + `RingSegment::Arc` corner radii, openings, mounts, and features purely from `BodyOp`s even when `PreparedCaseIR::regions` is empty and `body.cavity_corner_radius` is `None`.<br>3. Add `body_mount_drills(&CaseBody)` helper + unit tests covering arc-fillet radius recovery and empty-`regions` `BodyOp` bodies. |

**Lane-Scoped Verification:**
- Lane 1A-1: `cargo test -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical -- datums shell_builder tilt`
- Lane 1A-2: `cargo test -p boardstudio-core-kernel -- case`

**Coordinator Merge Pass (`1A-XD`):**
1. Merge 1A-1 + 1A-2, immediately `git worktree remove` both worktrees.
2. Update `resolve.rs:298,314` (`DatumSolveInput` + populate `CompileContext::underside_tilt` on `compilers/shared.rs`), `two_piece/tests.rs:94`, and `attachments/tests.rs:19`.
3. Run `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick`.

---

### Wave 1B — Full `BodyOp` Direct Emission & Deletion of `exact_lowering.rs` / `FilletOps` / Dual-Mode Dispatch

**Goal:** Migrate every body producer and Stage-3 consumer to emit/consume `BodyOp`s directly, achieving **100% `BodyOp` coverage** for all non-`pcb_source` bodies and deleting all deferred-lowering machinery while `matrix_housings_preserve_legacy_geometry` verifies exact STEP/STL golden parity against legacy baselines.

| Lane | Provider / Model (`delegate_task`, `isolation: "worktree"`) | Strictly Owned Files | Deliverables |
| --- | --- | --- | --- |
| **1B-1** | Antigravity Hydrogen (`gemini-4-hydrogen`, `thought_level: "high"`) | `core/crates/mechanical-compilers/src/compilers/shared.rs`, `tray.rs`, `rigid.rs`, `two_piece.rs`, `two_piece/tests.rs`, `sandwich.rs`, `mounts.rs`, `top_windows.rs`, `top_windows/tests.rs` | 1. Replace `build_base_enclosure`, `build_middle_frame`, `push_spacer_bodies`, `raise_tray_rim`, and `two_piece::shell_ops` with direct `ShellBuilder` calls emitting arc-preserving `BodyOp`s for **all** bodies (`bottom`, `top-case`, `plate`, `middle-frame`, `plate-foam`, `bottom-foam`, `spacer:*`, `layer:*`).<br>2. Replace `two_piece::add_blind_closure_seats` & `add_openings` + `sandwich::clip_auto_ports` with direct `BodyOp` emission; stop pre-populating raw auto-ports onto bodies (Stage 3 `ports::apply_ports` owns them).<br>3. Replace `lower_pending_exact_shells` with `relieve_alignment_lips(bodies: &mut [CaseIR])` on `BodyOp`s.<br>4. Convert `add_tray_plate_driver_holes` to analytic `BodyOp::SubtractCylinder` and `top_windows::bridge_frame_holes` to roof-band `BodyOp::UnionPrism` + aperture/recess `SubtractPrism`.<br>5. *(Pass XD prep)* Leave `CompiledEnclosure::{pending_exact_shells, fillet_ops}` empty so sibling lanes compile independently. |
| **1B-2** | Claude Opus 5.5 (`claude-opus-5-5`, `effort: "medium"`) | `core/crates/mechanical-base/src/mechanical/gasket/internal.rs`, `gasket/internal/assembly.rs`, `gasket/internal/styles.rs`, `gasket/internal/magnetic_rails.rs`, `gasket/internal/envelope.rs`, `gasket/internal/motion/validation.rs`, `gasket/internal/motion/foam_clearance.rs`, `gasket/shared.rs`, `core/crates/mechanical-compilers/src/compilers/gasket.rs` | 1. Pass `shell_openings: &[CaseOpening]` into `GasketInputs` (stop reading `bottom.body.openings`).<br>2. Rewrite `InternalGasket::{build_case, build_hard_stops, build_o_ring_pockets, build_pad_pockets, build_closure_features, build_magnet_features, build_magnetic_rail_features, assemble_case_shells}` to emit `Vec<BodyOp>` directly via `ShellBuilder`, folding alignment lip/step emission in and **deleting `gasket.rs::exact_shell_ops_for_lip_step`**.<br>3. Emit `BodyOp::Extrude` on all gasket elements (`push_gasket_element_body`); call `ShellBuilder::rebuild_flat_extrudes` in `clear_foam`.<br>4. **Delete** `legacy_sections`, `LegacyBounds`, `append_legacy_region_sections`, `collect_legacy_mount_sections`, `append_legacy_feature_sections` in `motion/validation.rs`. |
| **1B-3** | Codex Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`) or Muse Wonder (`muse-wonder-1.0`, `reasoningEffort: "high"`) | `core/crates/mechanical-base/src/mechanical/joints.rs`, `ports.rs`, `ports/tests.rs`, `types.rs`, `resolver.rs`, `profiles.rs`, `core/crates/mechanical-base/src/mechanical_checks.rs`, `core/crates/mechanical-base/src/modules/occupancy.rs`, `core/crates/mechanical-base/src/modules/preview.rs`, `core/crates/mechanical-compilers/src/compilers/attachments/*`, `core/crates/mechanical-compilers/src/compilers/sculpting/*` | 1. `joints.rs`: `CompiledJoints` emits `ops_by_body: BTreeMap<String, Vec<BodyOp>>`; delete dual-mode branch in `apply_compiled_joints`; emit downward clearance cylinder to `stock_z_min` for tilted bottom countersinks.<br>2. `ports.rs` & `types.rs`: delete `LegacyCutDedup` & dual `push_prism_cut` (replace with `push_subtract_prism`); unify `fit_openings` + `apply_extra_ports` + `snap_single_body_ports` into `BodyOp`-only `apply_ports` (fitting, snapping, and splitting directly into `BodyOp::SubtractPrism` ops + settling `PortInsert` as `BodyOp::Extrude`).<br>3. `resolver.rs` & `mechanical_checks.rs`: `sync_plate_contours_from_openings` reads `BodyOp::SubtractPrism`; `apply_allowance` calls `ShellBuilder::rebuild_flat_extrudes`.<br>4. `modules/{occupancy,preview}.rs`: `attach_case_supports` emits `BodyOp`s; `occupied` calls `crate::case::offset_contours` (retiring last prod `body.clearance` use); `prepare_preview` emits `BodyOp::Extrude` for non-PCB bodies.<br>5. `attachments/*`: emit `BodyOp::Extrude` for weights/badges/side-panels; `weights.rs` skips horizontal `WeightPocket` when `spec.exposed && ctx.has_underside_tilt()`.<br>6. `sculpting/*`: delete `ensure_ops_shell` calls, `FilletOps` args, `WeightPocket` deletion loop, and `z_min` mutation loop in `wedge.rs`. |

**Lane-Scoped Verification:**
- Lane 1B-1: `cargo test -p boardstudio-core-mechanical-compilers -- two_piece sandwich top_windows`
- Lane 1B-2: `cargo test -p boardstudio-core-mechanical-base -- gasket`
- Lane 1B-3: `cargo test -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers -- joints ports attachments sculpting occupancy`

**Coordinator Merge Pass (`1B-XD`):**
1. Merge 1B-1, 1B-2, 1B-3 and immediately `git worktree remove` all 3 worktrees.
2. Update `resolve.rs` & `compilers/shared.rs`: delete `pending_exact_shells`, `exact_shell_ids`, `fillet_ops`, `lower_pending_exact_shells`, `ensure_ops_shell` loop, and post-DFM `FilletOps` hot-swap; wire `ports::apply_ports` + `two_piece::relieve_alignment_lips`.
3. Soft-delete `core/crates/mechanical-base/src/mechanical/exact_lowering.rs` (`mkdir -p /tmp/boardstudio-trash/track1 && mv ... && git add -u`).
4. Update `core/crates/mechanical/src/mechanical/tests/{body_ir_inventory.rs,dfm_tests.rs,gasket_motion_tests.rs}` — pin `assert!(empty_ops.is_empty())` in `body_ir_inventory`!
5. Run **Golden Parity Check** (`cargo test -p boardstudio-cad --test layered_case -- matrix_housings_preserve_legacy_geometry core_cnc_shell_fillet_ops`) + `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick`.
6. Launch **Mandatory Read-Only Review #1** (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) auditing Waves 1A+1B for geometric/STEP parity, `frame-outline` ordering, and `deny(unwrap_used)` compliance before starting the wire cutover.

---

### Wave 1C — Additive `CasePcbSource::drills`, Web Reader Migrations & `BodyRole` Cleanup

**Goal:** Eliminate every remaining consumer of `CaseBody::{mounts, openings, kind, feature_semantics}` and every remaining hardcoded `body.id` branch *before* the atomic contract deletion in Wave 1D.

**Coordinator Prep (5-line additive commit on `dev` before branching 1C lanes):**
- Add `CasePcbDrill { id, at, diameter }` and `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub drills: Vec<CasePcbDrill>` to `CasePcbSource` in `contracts/rust/src/case.rs` and re-export from `contracts/rust/src/lib.rs`.

| Lane | Provider / Model (`delegate_task`, `isolation: "worktree"`) | Strictly Owned Files | Deliverables |
| --- | --- | --- | --- |
| **1C-1** | Antigravity Hydrogen (`gemini-4-hydrogen`, `thought_level: "high"`) | `core/crates/kicad-source/src/mechanical_extract/board_source.rs`, `core/crates/artifact/src/artifact/mod.rs`, `core/crates/artifact/src/artifact/mechanical_plate.rs`, `core/crates/model/src/modules.rs`, `core/crates/mechanical-base/src/modules/placement.rs`, `core/crates/mechanical-base/src/modules/preview.rs`, `core/crates/mechanical-base/src/mechanical/dfm.rs`, `core/crates/mechanical-base/src/mechanical/dfm/rules.rs`, `core/crates/mechanical-compilers/src/construction.rs`, `core/crates/mechanical-compilers/src/compilers/top_windows.rs`, `core/crates/mechanical-base/src/mechanical/ports.rs`, `core/crates/mechanical-base/src/mechanical/resolver.rs`, `core/crates/mechanical-base/src/mechanical/gasket/internal/assembly.rs`, `core/crates/mechanical-base/src/mechanical/gasket/internal/motion/{validation,foam_clearance}.rs` | 1. Populate `CasePcbSource::drills` directly in `extract_board_source` and transform them in `modules/placement.rs::source_profile`.<br>2. Migrate `dfm.rs` + `dfm/rules.rs` off `body.feature_semantics`, `body.cavity_corner_radius`, and `CaseKind`.<br>3. Replace all remaining hardcoded `body.id` branches listed in Section 2.4 with `BodyRole` + `ExplosionGroup`. |
| **1C-2** | Claude Opus 5.5 (`claude-opus-5-5`, `effort: "medium"`) | `cad/core/src/layered/pcb.rs`, `cad/core/src/layered/pcb_tests.rs`, `cad/core/src/layered/validation.rs` | 1. Update `pcb::build` to read drills from `source.drills` (falling back to `body.mounts` only until Wave 1D deletes `body.mounts`).<br>2. Validate `source.drills` coordinates/diameters in `validation.rs`.<br>3. Update `pcb_tests.rs` to exercise `source.drills`. |
| **1C-3** | Codex Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`) or Muse Spark (`muse-spark-1.3`, `reasoningEffort: "high"`) | `web/crates/runtime/src/physical_pcb.rs`, `web/crates/runtime/src/captured_case/prepare.rs`, `web/crates/runtime/src/mechanical_package.rs`, `web/crates/runtime/src/runtime/mechanical_export.rs`, `web/crates/case/src/case_draft_preview.rs`, `web/crates/case/src/case_handles.rs`, `web/crates/case/src/workspace.rs`, `web/crates/case/src/mechanical_settings.rs` | 1. `physical_pcb.rs`: install `board.pcb_source` (carrying `drills` directly) without writing `body.mounts`.<br>2. `captured_case/prepare.rs`: build unpopulated `pcb-reference` via `BodyOp::Extrude`.<br>3. `mechanical_package.rs`, `mechanical_export.rs`, `workspace.rs`, `mechanical_settings.rs`: read plate/body drills via `body_mount_drills(&body)` / `assembly.pcb_mount_requirements` instead of `body.mounts`.<br>4. `case_draft_preview.rs`: switch from `CaseKind` to `BodyRole` + `wall_height` (preserving exact Track 3 seam behavior).<br>5. `case_handles.rs`: switch `mount_constraints` to `BodyDetails::new(body)` (zero `body.regions`/`body.openings`/`body.kind` reads). |

**Lane-Scoped Verification:**
- Lane 1C-1: `cargo test -p boardstudio-core-kicad-source -p boardstudio-core-artifact -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers`
- Lane 1C-2: `cargo test -p boardstudio-cad -- pcb`
- Lane 1C-3: `cargo test -p boardstudio-web-runtime -p boardstudio-web-case`

**Coordinator Merge Pass (`1C-XD`):**
1. Merge 1C-1, 1C-2, 1C-3 and immediately `git worktree remove` all 3 worktrees.
2. Refresh `cad/wasm/pkg` (`python3 scripts/build-web.py --providers-only`) because `cad/core/src/layered/pcb.rs` changed.
3. Run `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick`.

---

### Wave 1D — Atomic Wire-IR Cutover, `support_owner.rs` Eviction & `cad/core` Legacy Deletion

**Goal:** Delete all legacy wire types/fields, evict `support_owner.rs`'s `BigRational` boolean-area engine, strip legacy paths from `kernel/src/case*` and `cad/core`, regenerate/convert fixtures, and close out Track 1 with full gates.

**Coordinator Atomic Prep Commit (on `track1/wave-1d` branch before fanning out 3 parallel crate fixup lanes):**
1. `contracts/rust/src/case.rs`: Make `CaseBody::role: BodyRole` non-optional; delete `effective_role()`, `CaseBody::{kind, features, openings, mounts, gasket, feature_semantics, cavity_corner_radius, clearance}`, `CaseKind`, `CaseFeature`, `PreparedGasketRegion`, and `PreparedCaseRegion::{cavities, gaskets, mounts}`.
2. Soft-delete `contracts/rust/src/support_owner.rs` → replace with deduplicated `contracts/rust/src/ring_topology.rs` (~230 prod LOC) exporting only `ring_has_self_intersection` and `normalize_case_profile_region`; delete `support_polygon_outside_area_below_owner_cutoff`, `difference_area`, `add_breaks`, `integrate`, `segment_hits`.
3. Update `contracts/rust/src/lib.rs` exports & unit tests. Verify `cargo test -p boardstudio-contracts`.

| Lane | Provider / Model (`delegate_task`, `isolation: "worktree"`) | Strictly Owned Files | Deliverables |
| --- | --- | --- | --- |
| **1D-1** | Antigravity Hydrogen (`gemini-4-hydrogen`, `thought_level: "high"`) | `core/crates/kernel/src/case.rs`, `core/crates/kernel/src/case/readers.rs`, `core/crates/kernel/src/case/validate_ops.rs`, `core/crates/kernel/src/case/tests.rs`, `core/crates/model/src/model.rs`, `core/crates/mechanical-base/src/**`, `core/crates/mechanical-compilers/src/**`, `core/crates/mechanical/src/**`, `core/crates/engine/src/keycaps.rs`, `core/tests/**` | 1. Strip all legacy paths from `kernel/src/case.rs` (`gasket_profiles`, `validate_gasket`, `round_exterior`/`owner`, `body.clearance`, `SupportPrism` owner loop, non-`pcb_source` region building). Require `!body.ops.is_empty()` for non-`pcb_source`.<br>2. Strip `from_source_regions`, `CaseFeature`, `BodyFrame` `CaseKind`, and legacy `body_work` branch from `case/readers.rs` (introducing clean `OpFeatureDetail`).<br>3. Remove `Some(...)` wrappers on `body.role` and deleted field initializers across `core/`; update `core/tests/{case,gasket_features,mounted_modules,keycaps,module_import/*}` and `core/tests/fixtures/prepared-case-absolute-slot.json`. |
| **1D-2** | Claude Opus 5.5 (`claude-opus-5-5`, `effort: "medium"`) | `cad/core/src/**`, `cad/core/tests/**`, `cad/core/examples/case_export_bench.rs`, `cad/wasm/src/**`, `cad/wasm/tests/fixtures/**`, `cad/test/fixtures/**` | 1. **Delete** `build_regions`, `region_inputs`, `region_features`, `RegionInputs`, `SupportOwner`, `BlindSeat`, `has_legacy_features`, `body_dimensions`, `validate_blind_pocket_containment` in `cad/core/src/layered/build.rs`; extend `is_pure_flat_sheet` / `preview_flat_sheet_mesh` to 1+ linear `BodyOp::Extrude` ops.<br>2. **Delete** `preview_regions`, `region_from_feature`, `connected` in `cad/core/src/layered/preview.rs` & `preview/ops.rs`.<br>3. **Delete** `cavity_polygon` & `fillet_at` in `cad/core/src/layered/contours/{mod,parse}.rs`.<br>4. Strip legacy branches in `cad/core/src/layered/{pcb,validation}.rs` and `cad/wasm/src/model/generated/cache.rs`.<br>5. Soft-delete `cad/core/tests/fixtures/layered/mechanical-matrix.legacy-housings.json` and remove `matrix_housings_preserve_legacy_geometry`; convert remaining `cad/` tests & JSON fixtures to `BodyOp` / `CasePcbSource::drills`. |
| **1D-3** | Codex Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`) or Muse Wonder (`muse-wonder-1.0`, `reasoningEffort: "high"`) | `web/crates/**`, `web/src/**` | Update all remaining `web/` test fixtures and `CaseBody`/`PreparedCaseIR` struct literals (`exports_tests.rs`, `case_draft_preview.rs` tests, `case_live_preview.rs` tests, `demo_projects/tests.rs`, `cad_jobs.rs`, `cad_worker_generated_analysis_tests.rs`) for non-optional `body.role` and removed legacy fields. |

**Lane-Scoped Verification:**
- Lane 1D-1: `cargo test -p boardstudio-core-kernel -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers -p boardstudio-core-mechanical -p boardstudio-core-engine`
- Lane 1D-2: `cargo test -p boardstudio-cad -p boardstudio-cad-wasm`
- Lane 1D-3: `cargo check --workspace --exclude boardstudio-cad --exclude boardstudio-cad-wasm` (or `cargo test -p boardstudio-web-runtime -p boardstudio-web-case -p boardstudio-web-workspaces`)

**Coordinator Merge & Closeout Pass (`1D-XD`):**
1. Merge 1D-1, 1D-2, 1D-3 onto `track1/wave-1d`, fast-forward `dev` (checking `git worktree list` first), and **immediately `git worktree remove`** all 3 worktrees + confirm `df -h .` > 50 GiB free.
2. Refresh `cad/wasm/pkg` via `python3 scripts/build-web.py --providers-only`.
3. Run pre-review gate: `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick` + `python3 cad/scripts/test-cad-browser.py` + `check_reduction.py` (Section 5).
4. Launch **Mandatory Read-Only Review #2** (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) auditing the full Track 1 diff against `CODING_STANDARDS.md`, ADR-0015/0041/0042, and all 10 Iron Laws.
5. Fix all Blocker/High/Medium findings directly, then run **one** final closeout gate: `cargo fmt --all --check && python3 scripts/check.py --with-case-live` + `check_reduction.py` (exit 0).

---

## 5. Structural Hard Gates (`check_reduction.py`) & Test Matrix

### 5.1 Mechanical Reduction Gate Command

Run against base commit `c52789b3c` at Track 1 closeout:

```bash
python3 docs/plans/clean-slate-reduction/check_reduction.py \
  --base c52789b3c \
  --head HEAD \
  --advisory-loc \
  --max-prod-delta 0 \
  --max-test-delta 0 \
  --target-prod-delta -2500 \
  --target-test-delta -1200 \
  --max-script-delta 0 \
  --max-other-delta 200 \
  --max-relocation-ratio 0.35 \
  --must-delete core/crates/mechanical-base/src/mechanical/exact_lowering.rs \
  --must-delete contracts/rust/src/support_owner.rs \
  --must-delete cad/core/tests/fixtures/layered/mechanical-matrix.legacy-housings.json \
  --forbid-symbol CaseKind \
  --forbid-symbol CaseFeature \
  --forbid-symbol PreparedGasketRegion \
  --forbid-symbol FilletOps \
  --forbid-symbol pending_exact_shells \
  --forbid-symbol lower_pending_exact_shells \
  --forbid-symbol ensure_ops_shell \
  --forbid-symbol lower_legacy_features_to_ops \
  --forbid-symbol MountShellSpan \
  --forbid-symbol LegacyCutDedup \
  --forbid-symbol legacy_sections \
  --forbid-symbol build_regions \
  --forbid-symbol preview_regions \
  --forbid-symbol cavity_polygon \
  --forbid-symbol support_polygon_outside_area_below_owner_cutoff \
  --forbid-symbol solve_with_occupied_and_battery_mode \
  --forbid-symbol solve_with_occupied_and_battery \
  --forbid-symbol solve_with_occupied_and_battery_top \
  --forbid-symbol solve_with_occupied \
  --forbid-symbol exact_shell_ops_for_lip_step \
  --max-pattern 'core/crates:ops\.is_empty\(\)=2' \
  --max-pattern 'cad/core/src/layered:ops\.is_empty\(\)=1' \
  --max-pattern 'core/crates/mechanical-compilers/src:body\.id\s*==\s*"(bottom|top-case|plate|middle-frame)"=0' \
  --max-pattern 'core/crates/mechanical-base/src/mechanical/gasket:body\.id\s*==\s*"(bottom|top-case|plate|middle-frame)"=0' \
  --max-file-lines core/crates/mechanical-compilers/src/compilers/two_piece.rs=900 \
  --max-file-lines core/crates/mechanical-compilers/src/compilers/sculpting/wedge.rs=360 \
  --max-file-lines core/crates/kernel/src/case.rs=650 \
  --max-file-lines core/crates/kernel/src/case/readers.rs=450 \
  --max-file-lines cad/core/src/layered/build.rs=700 \
  --max-file-lines cad/core/src/layered/preview/ops.rs=480
```

*(Note on `--max-pattern`: the allowed `ops.is_empty()` matches in `core/crates` (`<= 2`) and `cad/core/src/layered` (`<= 1`) cover strictly the `pcb_source` exclusivity invariant in `validate_ops.rs` / `case.rs` and `layered_and_3d_ops`.)*

### 5.2 Verification & Test Matrix

| Layer | Gate Command (under `flock 9` + `BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`) | When Run | What It Pins |
| --- | --- | --- | --- |
| **Contracts** | `cargo test -p boardstudio-contracts` | 1D prep & closeout | `ExactRing`/`BodyOp` validation, `CasePcbSource::drills` serde round-trip, `ring_topology` exact orientation & self-intersection tests. |
| **Core Mechanical & Kernel** | `cargo test -p boardstudio-core-kernel -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers -p boardstudio-core-mechanical` | Every lane & merge | `body_ir_inventory` (0 empty-`ops` non-PCB bodies), `datums_tests`, `dfm_tests`, `gasket_tests`, `gasket_motion_tests`, `two_piece::tests`, `mounts::tests`, `sandwich::tests`, `attachments::tests`, `sculpting::tests`, `top_windows::tests`, `ports::tests`, `joints::tests`. |
| **Core Integration** | `cargo test -p boardstudio-core --test case --test gasket_features --test mounted_modules --test keycaps` | 1B, 1C, 1D merges | Full end-to-end preparation, PCB source drills, module occupancy, gasket motion. |
| **CAD Core (Native)** | `cargo test -p boardstudio-cad --test layered_case --test step_import` & `cargo test -p boardstudio-cad` | 1B (golden parity!), 1C, 1D | Volume/area/bounds parity (1B), CNC cylindrical fillet STEP walls + manifold STL verification, authored PCB STEP accuracy (`pcb_tests`), `flat_sheet` fast path, `layered_preview` parity. |
| **CAD WASM & Worker** | `python3 scripts/build-web.py --providers-only && cargo check -p boardstudio-web-worker-host --target wasm32-unknown-unknown --features cad` | 1C, 1D merges | Refreshes `cad/wasm/pkg`; verifies `cad_worker` compiles cleanly on `wasm32-unknown-unknown --features cad` (never covered by native `cargo test`). |
| **CAD Browser Suite** | `python3 cad/scripts/test-cad-browser.py` | 1D pre-review | Exercises real browser CAD worker against `cad/wasm/tests/fixtures/generated-analysis-contract.json` & `cad/test/fixtures/`. |
| **Intermediate Repo Gate** | `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick` | Every merge pass (`1A-XD`, `1B-XD`, `1C-XD`, `1D-XD`) | Formatting (root `rustfmt.toml`, `edition = "2024"`), clippy (`deny(unwrap_used, expect_used)`), cross-script checks, fast native + web suite. |
| **Final Closeout Gate** | `cargo fmt --all --check && python3 scripts/check.py --with-case-live` | Wave 1D closeout (once, post-review) | Full workspace test, lint, wasm-check, browser suite, `case-live` + `case-placement` drag verification. |

---

## 6. Non-Negotiable Invariants, Risks & Mitigations

| Invariant / Risk | Concrete Guardrail & Mitigation |
| --- | --- |
| **Exact STEP/STL Golden Parity (ADR-0015, ADR-0041)** | Run `matrix_housings_preserve_legacy_geometry` and `core_cnc_shell_fillet_ops_export_cylindrical_walls_and_manifold_stl` at Wave `1B-XD` *while `build_regions` still exists* to prove `<= 1e-7` bounds and `<= 1e-3` volume/area parity before deleting `build_regions` in Wave 1D. |
| **Authored PCB Source Export (`pcb_source`)** | `pcb_source` NEVER lowers to `BodyOp`s (exact KiCad `Edge.Cuts` curves + slots + `CasePcbSource::drills` preserve zero-deviation STEP accuracy). Keep `body.ops.is_empty()` enforced when `body.pcb_source.is_some()` in `validate_ops.rs` and `cad/core/src/layered/pcb.rs`. |
| **`frame-outline` Diagnostic Ordering** | Do NOT reorder `resolve_outline`'s `early_gbo` / `resolve_frame_contours` / `validate_base_inputs` sequence (`resolve.rs:164-205`): `frame-outline` must always fire before `validate_base_inputs` when `gasket_board_outline` does not supply replacement contours. |
| **`FillRule::EvenOdd` vs `NonZero`** | Never batch overlapping shapes (e.g., multiple openings/tabs/cutouts) into a single `FillRule::EvenOdd` `geometry::overlay` call; keep `overlay_non_zero` in `sync_plate_contours_from_openings` and `motion/validation.rs`. |
| **Panic Safety (`deny(clippy::unwrap_used, clippy::expect_used)`)** | Enforced across `contracts/rust`, `core/crates/*`, and `web/crates/runtime`. Every `ShellBuilder`, `DatumSolveInput`, `ResolvedUnderside`, and `ring_topology` production path must return `Result`/`Option` without `.unwrap()` or `.expect()`. |
| **Stale `cad/wasm/pkg` After `cad/` Edits** | Always run `python3 scripts/build-web.py --providers-only` after any `cad/` change (Wave `1C-XD` and `1D-XD`) before running `scripts/check.py quick` or `cad/scripts/test-cad-browser.py`. |
| **Format `cad/` Surgically** | Use `rustfmt <modified-cad-files>` (respecting root `rustfmt.toml`, `edition = "2024"`) rather than `cd cad && cargo fmt --all`. |
| **Wedge Tilt vs Expanded Outer Bounds** | Risk: Gasket/TwoPiece/CNC-relief expands `BottomCase` outer contours wider than Stage-1 `frame_contours`, so `z_deepest` computed from Stage-1 bounds would be too shallow. Mitigation: Stage 1 computes `underside_tilt` (for `wedge_gain_mm` & `weights.rs` gating), while `ShellBuilder::walled_tub` calls `ResolvedUnderside::resolve` on the shell's *final* `outer_contours` so `z_deepest - 1.0` always covers the widest bottom corner. |
| **DFM Cavity Radius Recovery Without `FilletOps`** | Risk: If `fillet_profile_with_arcs` falls back to sharp corners on a tiny neck, `RingSegment::Arc` is absent and `BodyDetails::add_cavity` returns `corner_radius: None` — triggering `cavity-radius` error on strict CNC. Mitigation: That matches true machined geometry (a sharp internal pocket *cannot* be CNC milled), and `fillet_profile_with_arcs` retries 8 halving attempts (`0.5^0 .. 0.5^7`) before giving up, identical to prior behavior. Verify all `dfm_tests` and `cnc-fillet-shells.prepared.json` pass in Wave 1B! |
| **Flat-Sheet Preview Performance** | Risk: Routing flat plates/foams/spacers through `build_ops` instead of `is_pure_flat_sheet` could regress preview latency on 100+ switch-cutout plates. Mitigation: Extend `is_pure_flat_sheet` and `preview_flat_sheet_mesh` in `cad/core/src/layered/build.rs` to accept 1+ linear-segment `BodyOp::Extrude` ops (matching all flat plates/foams/spacers/layers) so zero-CSG direct triangulation stays intact. |
| **Track 2 & Track 3 Seam Stability** | Do NOT delete `CaseOpening`, `Mount`, `MountKind`, `Gasket` from `contracts/rust` (Track 2 owns retiring `MechanicalConfiguration::gasket`), and do NOT delete `CaseBody::{z, thickness, wall_height, wall_thickness}` or `CaseIR::contours` (Track 3 owns replacing `case_draft_preview.rs` and `live_interference/snapshot.rs`). |
| **Unattended Soft-Delete & Worktree Hygiene** | Delete files strictly via `mkdir -p /tmp/boardstudio-trash/track1 && mv <paths> /tmp/boardstudio-trash/track1/ && git add -u` (never `rm`/`rm -rf`/`git rm`). Immediately `git worktree remove` merged lanes and keep `df -h .` > 50 GiB free. |

---

## 7. Handoff Checklist & Ready-to-Use Coordinator Kickoff Prompt

### Pre-Execution Handoff Checklist

- [ ] `dev` is at `c52789b3c` (or cleanly fast-forwarded with `docs/plans/case-simplification/01-bodyop-ir-cutover.md` committed) and `git status` is clean.
- [ ] `git worktree list` shows no stale delegate worktrees and `df -h .` reports `> 50 GiB` free.
- [ ] `orchestrator_capabilities` has been called once in the coordinator thread before launching the first `delegate_task`.
- [ ] Wave tracker below is updated and committed after each wave closeout (`1A` → `1B` → `1C` → `1D`).

### Wave Tracker

| Wave | Scope | Status | Merged Commit | Codex Sol Review | Gate Result |
| --- | --- | --- | --- | --- | --- |
| **1A** | `DatumSolveInput`, `ResolvedUnderside`, `ShellBuilder`, arc-native `BodyDetails` | Done | `335d12a9d` | *(bundled w/ 1B)* | `check.py quick` green (2920 native tests) |
| **1B** | Direct `BodyOp` emission across all compilers/gasket/joints/ports/attachments/sculpting + delete `exact_lowering.rs` / `FilletOps` + golden parity | Done | `122b72981` | Crux Alpha: pass, 0 Blocker/High, M1 fixed in 7eb95bdc2 | `check.py quick` green (2923 tests); golden parity `matrix_housings_preserve_legacy_geometry` + `core_cnc_shell_fillet_ops` pass; `body_ir_inventory` 0 empty-ops bodies |
| **1C** | `CasePcbSource::drills` migration + `web/` reader migrations + `BodyRole` cleanup | Done | `789678f86` | *(bundled w/ 1D)* | `check.py quick` green (2925 tests); providers refreshed, wasm cad check pass |
| **1D** | Atomic `contracts/rust` cutover + `support_owner.rs` eviction + `cad/core` `build_regions`/`preview_regions` deletion + `check_reduction.py` + closeout | Done | `d58941071` | Claude Opus 5.5 (focused re-review 3): **Yes**, 0 Blocker/High/Medium | `cargo fmt --all --check` + clippy `-D warnings` green; crate/integration/CAD suites green; providers + wasm `cad` check + CAD browser green; `check_reduction.py --base 3c0a0eb29` PASSED (prod net −987, relocation 0.14) |

### Ready-to-Use Coordinator Kickoff Prompt

Copy and paste the prompt below into a fresh coordinator thread rooted at `/home/chris/01_Projects/ts-boardstudio2`:

```text
You are the Wave Coordinator for Track 1 of the BoardStudio Case Simplification Campaign in `/home/chris/01_Projects/ts-boardstudio2` (branch `dev`).

Read these references first (do not skip):
1. `docs/plans/case-simplification/01-bodyop-ir-cutover.md` (your complete Track 1 execution plan)
2. `AGENTS.md` and `docs/agents/model-routing.md`
3. `.agents/skills/multi-wave-orchestration/SKILL.md`

Execution Rules:
- Call `orchestrator_capabilities` once before your first `delegate_task`.
- Execute Waves 1A -> 1B -> 1C -> 1D sequentially. Within each wave, launch the specified file-disjoint parallel worktree lanes via `delegate_task` (`isolation: "worktree"`, `mode: "async"`) spread across providers (`antigravity` / `gemini-4-hydrogen`, `claudeAgent` / `claude-opus-5-5`, `codex` / `gpt-6.2-sol`, `muse` / `muse-wonder-1.0` or `muse-spark-1.3`), capped at 2-3 concurrent worktrees.
- Every Cargo or browser command (in lanes and coordinator passes) MUST bind FD 9:
  `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"`
- Inside delegate worktrees, run ONLY the fast crate-scoped tests listed for that lane; never run full `scripts/check.py` inside a worktree.
- Delete files ONLY via soft-delete (`mkdir -p /tmp/boardstudio-trash/track1 && mv <paths> /tmp/boardstudio-trash/track1/ && git add -u`).
- After each wave's merge pass (`Pass XD`), immediately `git worktree remove` all merged worktrees, verify `df -h .` > 50 GiB free, and run `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick` (running `python3 scripts/build-web.py --providers-only` first whenever `cad/` files changed).
- At Wave 1B closeout, explicitly verify golden parity (`cargo test -p boardstudio-cad --test layered_case -- matrix_housings_preserve_legacy_geometry core_cnc_shell_fillet_ops`) AND `body_ir_inventory` (zero empty-`ops` non-`pcb_source` bodies) BEFORE deleting `build_regions` in Wave 1D.
- Run mandatory read-only Codex Sol (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) reviews after Wave 1B and Wave 1D, fixing all Blocker/High/Medium findings directly.
- At Wave 1D closeout, pass the exact `check_reduction.py` command in Section 5.1 (exit 0), `python3 cad/scripts/test-cad-browser.py`, and full `python3 scripts/check.py --with-case-live`, then update the Wave Tracker in `docs/plans/case-simplification/01-bodyop-ir-cutover.md` and commit.

Begin by checking `git status`, `git worktree list`, and `df -h .`, then start Wave 1A.
```

**Track 3 residual ticket (accepted at Track 1 closeout, review M-2):** pin a per-body exact-shell parity digest (each body's op kinds, IDs, Z spans and ring hashes) for the demo-board × architecture matrix, so changes to `ShellBuilder` or the allowance lowering can't move geometry without a fixture diff.
