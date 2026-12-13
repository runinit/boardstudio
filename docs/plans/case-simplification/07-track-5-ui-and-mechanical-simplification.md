# Track 5: Mechanical Internals & Case UI Simplification

| Field | Value |
| --- | --- |
| **Track** | Track 5 — Post-Campaign Mechanical Internals & Case UI Simplification |
| **Base Commit** | `dev` post-Polish Slices 1 & 2 (`f090cb257` + merge fix) |
| **Status** | Ready for Handoff |
| **Estimated Net Reduction** | **~1,550–1,920 prod LOC** (pure deduplication, dead-code deletion, and clean domain boundaries — zero line-golfing) |
| **Sub-Tracks** | **5A** (`core/crates/mechanical-{base,compilers}`, ~−530 to −700 prod LOC) & **5B** (`web/crates/case`, ~−1,020 to −1,220 prod LOC) — **100% file-disjoint**, can run in parallel worktrees or sequentially |

---

## 1. Goals & Why Track 5 Before Live QA

After Tracks 1–4 and Polish Slices 1–2 (`mechanical-base` −42%, `cad/core` −5.2k LOC, `BodyOp`-only IR, single `EnclosureArchitecture` v10, Tier 1 `boardstudio-body-preview` with sloped chamfers, and zero `CaseBody::wall_*` shadow fields), the remaining complexity is concentrated in **7 large production files** across two disjoint domains. Direct code audits uncovered **~1,550–1,920 lines of genuine deduplication & dead code**, two subtle UI bugs, and two algorithmic inefficiencies:

- **Real bugs fixed along the way:**
  1. `web/crates/case/src/case_viewport/placement_draft.rs::regenerate_unpinned` forgets to refresh `session.half_label` and `session.part_references`, and `set_gasket_support_length` writes signals before dropping its mutable session guard.
  2. `web/crates/case/src/case_viewport.rs:363-381` runs a duplicate **uncanceled** async `load_mounting_hole_definition` `spawn` inside `CaseViewportStage` even though `MechanicalSettingsState.hole` already loads and caches it.
- **Real algorithmic fixes:**
  1. `gasket/shared.rs::region_id` rebuilds `EvaluatedPartIndex::build(document)` on every call (called 3× per ring in `resolve_closures_with_policy`).
  2. `part_geometry.rs::collect_pcb_holes` linearly scans `document.definitions` ($O(D)$ per hole) despite `PartGeometryAcc` already holding `definitions_by_id: HashMap<&str, &PartDefinition>`.
- **Real dead code deleted:**
  1. ~116 lines of unreachable legacy `case_edit_extra` UI in `case_viewport.rs:1264-1367`.
  2. ~60 lines of dead `UnionPrism`/`SubtractPrism` lowering + `(supports, seats)` partitioning in `joints.rs:980-988,1081-1132` (never staged by `compile_joints`).

---

## 2. Sub-Track 5A: Mechanical Internals (`core/crates/mechanical-{base,compilers}`)

**Estimated net prod LOC delta:** **−530 to −700 prod LOC** across 4 audited files (`5,570` prod lines today) + shared helpers in `types.rs`, `rules.rs`, `tilt.rs`, `gasket/shared.rs`, `gasket/internal/validation.rs`.

### Wave 5A-1 — `mechanical-base` Foundations & `joints.rs` (Single Lane or Coordinator Prep)
- **Owned files:**
  - `core/crates/mechanical-base/src/mechanical/types.rs`
  - `core/crates/mechanical-base/src/mechanical/rules.rs`
  - `core/crates/mechanical-base/src/mechanical/tilt.rs`
  - `core/crates/mechanical-base/src/mechanical/joints.rs`
  - `core/crates/mechanical-compilers/src/compilers/sculpting.rs` *(drop duplicate `push_finding`)*
- **Changes:**
  1. **Unified finding emission (`types.rs`):** Move `push_finding` into `mechanical::types` next to `case_finding`; route `MechanicalResolver::issue`, `expand_frame_contours`, `joints.rs` (`L692, L708, L991`), `tilt.rs` (`L399, L414`), and `sculpting.rs:L40` through `types::case_finding` / `types::push_finding`.
  2. **Shared rule & geometry helpers (`rules.rs`, `tilt.rs`):**
     - Add canonical heat-set vs. tapped receiver installation rule (`body_insert_installation(config, body_id)`) so `joints.rs` and `gasket/internal/validation.rs` share one source of truth.
     - Add `SlopedUnderside::perpendicular_distance_at(&self, p: Vec2, z: f64) -> f64` in `tilt.rs` (used by `perpendicular_thickness` and Wave 5A-2's `dfm.rs::battery_pocket_floor`).
     - Add `all_active_mounts(config)` helper chaining `mounts` and `active_closure_mounts()`.
  3. **Simplify `joints.rs` (`1,162` → ~`900–960` prod lines; cohesive single module, no file split needed):**
     - Delete dead `UnionPrism` / `SubtractPrism` match arms and `(supports, seats)` partition in `lower_features_to_ops` (`L980–988, L1081–1132`) and prune their dead legacy-only unit test assertions.
     - Unify 3-way duplicated M2/M2.5/M3 screw/head/heat-set/tap sizing across `JointHardwareSpec::default_for_hole`, `receiver_hardware`, `screw_thread_diameter`, and `seat_semantic_for_body` via one `closure_insert_preset_for_hole` helper (preserving exact `seat_depth >= 3.5` and `pilot_diameter` semantics).
     - Replace manual `Extrude` Z-span scan in `joint_stock_span` (`L844–858`) with `body.body.extrude_z_span()`.
     - Extract `emit_entry_head_seat` and `emit_joint_hardware_bom` from 246-line `compile_joints` loop and share `needs_stock_floor_extension`.

### Wave 5A-2 — Two File-Disjoint Parallel Worktree Lanes

#### Lane 5A-2a: `mechanical-base` Geometry & DFM (`part_geometry.rs` → `+ battery.rs`, `dfm.rs` → `+ dfm/blind_sweep.rs`)
- **Suggested model:** `antigravity/gemini-4-hydrogen` (`thought_level: "high"`)
- **Owned files:**
  - `core/crates/mechanical-base/src/mechanical.rs`
  - `core/crates/mechanical-base/src/mechanical/part_geometry.rs`
  - `core/crates/mechanical-base/src/mechanical/battery.rs` *(new domain module)*
  - `core/crates/mechanical-base/src/mechanical/dfm.rs`
  - `core/crates/mechanical-base/src/mechanical/dfm/blind_sweep.rs` *(new domain module)*
  - `core/crates/mechanical-base/src/mechanical/keepouts.rs` *(retire 1-line `edge_distance` wrapper if unused)*
- **Changes:**
  1. **Extract `battery.rs` from `part_geometry.rs` (`L871–1392` + battery tests `L1395–1643`, re-exporting all pub items from `part_geometry.rs` & `mechanical.rs`):**
     - Collapse identical `battery_envelope` and `push_cable_exit_box` into one `oriented_rect_corners(center, hx, hy, angle_deg) -> [Vec2; 4]`.
     - Add tiny `BatteryFrame { x_axis, y_axis }` (`to_world` / `to_local`) eliminating 6 projection copies.
     - Fold `battery_keepout` onto `effective_battery_keepout(battery, None, margin)` and `battery_access_envelope` onto `effective_battery_access_envelope`.
     - Replace `keepouts::edge_distance` with `geometry2d::point_ring_distance` directly and use `all_active_mounts`.
  2. **Simplify `part_geometry.rs` (`1,393` → ~`760` prod lines):**
     - Delete duplicate `push_finding` (use `types::push_finding`).
     - Extract `PartGeometryAcc::record_foam_clearance` (4 sites) and `transform_opening` (shared Back-side Z-flip + validity check).
     - Pass `definition: Option<&PartDefinition>` into `collect_pcb_holes` to eliminate the $O(D)$ linear scan over `document.definitions`.
  3. **Extract `dfm/blind_sweep.rs` from `dfm.rs` (`L955–1365`, self-contained 2.5D Z-band verifier) & simplify `dfm.rs` (`1,424` → ~`900` prod lines):**
     - Delete `emit_case_finding` (use `types::case_finding`), store `method: &'a PlateMethod` on `Process<'a>` (removing redundant `body_process_record` re-scan), delegate `bottom_process` to `body_process_record`.
     - Delete `bounds_can_narrow_web` (use `geometry2d::bounds_min_distance(a, b) < web`).
     - Deduplicate CNC depth-to-radius check (`check_depth_to_radius`), quick-fix recording (`minimum_with_fix`), double `remaining_stock` (`L574`/`L577`), double `ring_distance` (`L603`/`L611`), and repeated web-distance loops (`L246–296, L669–704`).
     - Use `SlopedUnderside::perpendicular_distance_at` in `battery_pocket_floor`.

#### Lane 5A-2b: `mechanical-compilers` Gasket Planning (`gasket/shared.rs`, `gasket/internal/{planning,closures,validation}.rs`)
- **Suggested model:** `muse/muse-spark-1.3` (`reasoningEffort: "high"`) or `acpRegistry_cmd/meta/muse-ember`
- **Owned files:**
  - `core/crates/mechanical-compilers/src/gasket/shared.rs`
  - `core/crates/mechanical-compilers/src/gasket/internal.rs`
  - `core/crates/mechanical-compilers/src/gasket/internal/planning.rs`
  - `core/crates/mechanical-compilers/src/gasket/internal/closures.rs` *(new domain module)*
  - `core/crates/mechanical-compilers/src/gasket/internal/validation.rs`
- **Changes:**
  1. Delete `gasket/shared.rs::part_method` (use `rules::body_process_method`) and `validation.rs::retainer_installation` (use canonical helper from Wave 5A-1).
  2. Add `has_opposing_normals` and `region_ids_for_rings(document, board_id, rings)` in `gasket/shared.rs` so `EvaluatedPartIndex::build(document)` runs **once** per pass instead of 3× per ring.
  3. In `planning.rs`:
     - Collapse the 5 single-file `pub(super)` free functions (`magnet_pocket_dims`, `magnet_land_half_mm`, `magnet_center_at`, `magnet_pocket_disc_at`, `valid_closure_candidates`) onto `InternalGasket` (keeping only `magnet_pocket` & `magnet_center` `pub(super)` for `styles.rs`).
     - Absorb the 7 remaining `self.is_magnets()` branches onto `ClosureSitePolicy` (`kind`, `clear_extra`, radial tolerance) and eliminate `#[allow(clippy::too_many_arguments)]`.
     - Replace inline 4-inequality AABB loops (`L83–107`, `L454–483`) with `geometry2d::aabbs_overlap` + shared `overlaps_any_bounded`.
     - Deduplicate `overlaps_placed_pocket`, `support_slot(id)` (6 inline parsers), `build_support(...)` (two 18-field `MechanicalGasketSupport` literals), and `pocket_with_extra`.
  4. Extract closure-site resolution (`L23–133`, `L183–782` + tests `L2007–2186`) into `gasket/internal/closures.rs`, leaving `planning.rs` (~`760` prod lines) focused on support fit + layout + mirror reconciliation.

---

## 3. Sub-Track 5B: Case UI & Viewport Simplification (`web/crates/case`)

**Estimated net prod LOC delta:** **−1,020 to −1,220 prod LOC** across `web/crates/case/src` (`placement_draft.rs`, `case_viewport.rs`, `mechanical_settings/{architecture,gasket,attachments,exterior_profile,tray,controls,visual_cards}.rs`).

### Wave 5B-1 — Shared Controls & `mechanical_settings` Deduplication (Single Lane or Prep)
- **Suggested model:** `antigravity/gemini-4-hydrogen` (`thought_level: "high"`) or `muse/muse-spark-1.3` (`reasoningEffort: "high"`)
- **Owned files:**
  - `web/crates/case/src/lib.rs` *(or `mechanical_settings/controls.rs` for `mechanical_target_for_scope`)*
  - `web/crates/case/src/case_generation_admission.rs` *(call shared `mechanical_target_for_scope`)*
  - `web/crates/case/src/mechanical_settings/{controls,visual_cards,architecture,gasket,attachments,exterior_profile,tray,sections,state/request,part_mounting}.rs`
  - `web/crates/case/src/mechanical_fits.rs`
  - `web/crates/case/src/case_viewport/gesture.rs` *(call shared `gasket_lower_layer`)*
  - `web/crates/case/src/mechanical_settings.rs` *(call shared `gasket_lower_layer`)*
- **Changes:**
  1. **Extract 4 shared helpers:**
     - `mechanical_target_for_scope(scope: &Scope) -> (MechanicalTarget, String)` (replaces 4 copies across `placement_draft.rs`, `architecture.rs`, `state/request.rs`, `case_generation_admission.rs`).
     - `Sender::commit_with` + `Sender::arch_commit` in `controls.rs` (replaces 7 per-file commit factories: `commit_two_piece`, `commit_layers`, `commit_rigid`, `commit_compression`, `commit_profile`, `commit_attachments`, `tray.rs` inline closures, `mechanical_fits.rs` `hardware_patch`).
     - `next_indexed_id` in `controls.rs` (replaces identical `next_layer_id` in `architecture.rs` and `next_id` in `attachments.rs`, dropping 4 `Vec<String>` allocations).
     - `gasket_lower_layer(id: &str) -> String` in `controls.rs` (replaces 4 `format!("gasket:{id}:lower")` sites).
     - `const fn VisualChoice::new` in `visual_cards.rs` so `CASE_STYLE_CARDS` / `PLATE_DESIGN_CARDS` are single-source-of-truth tables (deleting duplicate `case_style_label` / `plate_design_label` and 4 tuple-`.map(...)` loops).
  2. **Simplify `architecture.rs` (`1,417` → ~`1,140` prod lines) & `gasket.rs`:**
     - Collapse 8× manual 8-field `EnclosureArchitecture::Gasket { .. }` struct rebuilds into clone-and-mutate (`let mut next = arch.clone(); if let EnclosureArchitecture::Gasket { .. } = &mut next { ... } next`), reuse `default_gasket()`, and delete `gasket::default_compression`.
     - Match `&config.architecture` directly in `ConstructionEditor` — deletes `rigid_fields` and moves `ArchitectureKind` / `architecture_kind` / `default_architecture` / `switch_architecture_kind` cleanly under `#[cfg(test)]`.
     - Deduplicate `ConstructionEditor`'s 3× repeated Apply/Discard preview action bar (`L1292–1366`).
     - Use existing `controls::number(...)` across `TwoPieceSection` (`architecture.rs:943–1039`) and `MagnetClosureFields`/`MagneticRailFields` (`gasket.rs:679–894`); deduplicate `exterior_profile.rs:133–164` typing/tenting `ChoiceRow::<i32>` preset rows; gate test-only helpers in `part_mounting.rs:38–96` under `#[cfg(test)]`.

### Wave 5B-2 — Two File-Disjoint Parallel Worktree Lanes (`placement_draft.rs` & `case_viewport.rs`)

#### Lane 5B-2a: `case_viewport/placement_draft.rs` (Optional clean non-Dioxus split: `+ placement_session.rs`)
- **Suggested model:** `antigravity/gemini-4-hydrogen` (`thought_level: "high"`)
- **Owned files:**
  - `web/crates/case/src/case_viewport/placement_draft.rs`
  - `web/crates/case/src/case_viewport/placement_session.rs` *(optional pure Rust domain module, zero Dioxus imports)*
  - `web/crates/case/src/case_viewport/mod.rs` *(only if `placement_session` is added — coordinate with Lane 5B-2b via `case_viewport.rs` `mod` decl in prep if splitting)*
- **Changes:**
  1. Collapse 3 error signals (`last_error`, `length_error`, `rail_length_error`) into one `errors: Signal<PlacementErrors>` (`{ general: Option<String>, item: Option<(String, String)> }`); delete 16× copy-pasted clear blocks and `format_and_store_error`.
  2. Move pure draft mutations (`set_battery`, `set_gasket_support_length`, `unlink_gasket_support`, `set_rail_length`, `fill_rail_run`, `remove_rail`, `set_mount_position`, `set_item_position`, `nudge_selected`, `regenerate_unpinned`) onto `impl PlacementDraftSession` returning `Result<(), String>` behind two tiny `PlacementDraftController` adapters (`mutate_session`, `mutate_target`) — **automatically fixes `set_gasket_support_length` missing `drop(guard)` before signal writes**.
  3. Extract `ResolvedSessionInputs::load(accepted, scope)` + `PlacementDraftSession::refresh_from(...)` shared by `open_session` and `regenerate_unpinned` — **fixes the bug where `regenerate_unpinned` left `half_label` and `part_references` stale**.
  4. Deduplicate double `session.draft.candidates` scan in `set_mount_position` and gasket-support extract/diff loops (`L637–667` vs `L988–1032`); switch `target_for_scope` to shared `mechanical_target_for_scope`.

#### Lane 5B-2b: `case_viewport.rs`
- **Suggested model:** `muse/muse-spark-1.3` (`reasoningEffort: "high"`) or `acpRegistry_cmd/meta/muse-ember`
- **Owned files:**
  - `web/crates/case/src/case_viewport.rs`
  - `web/crates/case/src/case_viewport/gesture.rs` *(only if passing `settings.hole` to `commit_instant`)*
  - `web/crates/case/src/mechanical_settings.rs` *(only if syncing `placement.set_mounting_hole` from `use_mechanical_settings`)*
- **Changes:**
  1. **Delete dead `case_edit_extra` (`L1264–1367`, call site `L939–950`, ~116 prod LOC)** and unused `GasketSupportChange`/`PairChange`/`MechanicalSettingsPatchExt` imports.
  2. **Delete duplicate uncanceled mounting-hole loader (`L363–381`)** — source `hole` from `MechanicalSettingsState.hole` (already loaded in `mechanical_settings/state.rs:411–428`).
  3. Deduplicate `PlacementSyncState` escape-listener (`L532–540` vs `L575–584`) and scope-teardown (`L492–501` vs `L512–520`) paths, eliminate triple `runtime.with_model(|m| m.accepted.clone())` in `use_case_keycaps`, simplify `on_signal` gasket selection + `gesture_message` IIFE, and use shared `gasket_lower_layer`.
  4. **Decompose 728-line `CaseViewportStage` into 4 plain `use_*` custom hooks (NOT wrapper components)** so `CaseViewportStage` drops to ~`150` lines while preserving every Case UI invariant verbatim:
     - `use_parametric_overlay` (supersede check, sync effect, `bridge.set_interactive`, `use_drop`)
     - `use_placement_mode_sync` (`PlacementSyncState`, single `arm_escape`/`clear_and_unpress`, `use_drop`)
     - `use_placement_live_overlay` (`placement_session`, `handles`, `placement_live_cache`, `use_companion_scene`)
     - `use_stage_signal_callbacks` (promoted `SignalLive`, `gesture`/`handle_preview`/`gesture_message`, `drag_key` reset, `use_drop(retire_drag)`, `on_signal`, `on_display_change`)
- **Non-negotiable Case UI invariants (verified by existing native/browser tests):**
  - 60 Hz signal isolation (`STAGE_BUILDS` stays inside `CaseViewportStage`; `CaseViewport` never rebuilds on handle drag).
  - Camera-revision isolation (`camera_revision_does_not_rebuild_the_case_viewport_stage` stays green; only `CaseLiveCalloutOverlay` reads `bridge.camera_revision()`).
  - No `ReactiveSlot` read in its providing component; `WARM_POOL` / `WARM_BASE_SCENE` retention (`panel_updates_preview_delivery_and_scene_without_remounting_the_viewport`); single-armed `use_companion_scene` + `use_drop`; `DomEventListener` only (`on_escape_key`, zero `Closure::wrap`/`.forget()`).

---

## 4. Structural Hard Gates (`check_reduction.py`)

Run after each sub-track against its base commit with `--check-formatted --relocation-mode same-dir --advisory-test`:

### Sub-Track 5A Hard Gates
```bash
python3 docs/plans/clean-slate-reduction/check_reduction.py \
  --base <5A-base> --head HEAD \
  --check-formatted --relocation-mode same-dir --advisory-test \
  --forbid-symbol part_method \
  --forbid-symbol emit_case_finding \
  --forbid-symbol bounds_can_narrow_web \
  --forbid-symbol push_cable_exit_box \
  --forbid-symbol valid_closure_candidates \
  --forbid-symbol magnet_pocket_dims \
  --forbid-symbol magnet_land_half_mm \
  --forbid-symbol magnet_center_at \
  --forbid-symbol magnet_pocket_disc_at \
  --forbid-symbol retainer_installation \
  --max-pattern 'core/crates/mechanical-base/src/mechanical/dfm.rs:Finding \{=0' \
  --max-pattern 'core/crates/mechanical-base/src/mechanical/joints.rs:Finding \{=0' \
  --max-pattern 'core/crates/mechanical-base/src/mechanical/part_geometry.rs:Finding \{=0' \
  --max-pattern 'core/crates/mechanical-base/src/mechanical/battery.rs:Finding \{=0' \
  --max-pattern 'core/crates/mechanical-base/src/mechanical/tilt.rs:Finding \{=0' \
  --max-pattern 'core/crates/mechanical-base/src/mechanical/joints.rs:BodyOp::(UnionPrism|SubtractPrism)=0' \
  --max-pattern 'core/crates/mechanical-compilers/src/gasket/internal/planning.rs:clippy::too_many_arguments=0' \
  --max-pattern 'core/crates/mechanical-compilers/src/gasket/internal/closures.rs:clippy::too_many_arguments=0' \
  --max-file-lines core/crates/mechanical-compilers/src/gasket/internal/planning.rs=1000 \
  --max-file-lines core/crates/mechanical-compilers/src/gasket/internal/closures.rs=1000 \
  --max-file-lines core/crates/mechanical-base/src/mechanical/dfm.rs=1000 \
  --max-file-lines core/crates/mechanical-base/src/mechanical/dfm/blind_sweep.rs=500 \
  --max-file-lines core/crates/mechanical-base/src/mechanical/part_geometry.rs=900 \
  --max-file-lines core/crates/mechanical-base/src/mechanical/battery.rs=500 \
  --max-file-lines core/crates/mechanical-base/src/mechanical/joints.rs=1000
```

### Sub-Track 5B Hard Gates
```bash
python3 docs/plans/clean-slate-reduction/check_reduction.py \
  --base <5B-base> --head HEAD \
  --check-formatted --relocation-mode same-dir --advisory-test \
  --forbid-symbol case_edit_extra \
  --forbid-symbol format_and_store_error \
  --forbid-symbol commit_two_piece \
  --forbid-symbol commit_layers \
  --forbid-symbol commit_rigid \
  --forbid-symbol commit_compression \
  --forbid-symbol commit_profile \
  --forbid-symbol commit_attachments \
  --forbid-symbol rigid_fields \
  --forbid-symbol default_compression \
  --max-pattern 'web/crates/case/src:MechanicalTarget::(Board|Instance)=1' \
  --max-pattern 'web/crates/case/src/case_viewport/placement_draft.rs:rail_length_error\.set\(=0' \
  --max-pattern 'web/crates/case/src/case_viewport.rs:load_mounting_hole_definition=0' \
  --max-pattern 'web/crates/case/src/case_viewport.rs:on_escape_key\(=1' \
  --max-file-lines web/crates/case/src/case_viewport.rs=1150 \
  --max-file-lines web/crates/case/src/case_viewport/placement_draft.rs=1320 \
  --max-file-lines web/crates/case/src/mechanical_settings/architecture.rs=1180 \
  --max-file-lines web/crates/case/src/mechanical_settings/gasket.rs=760
```
*(If Lane 5B-2a splits pure `placement_session.rs`, tighten both `placement_session.rs` and `placement_draft.rs` caps to `<= 750` prod lines.)*

---

## 5. Verification & Review Protocol

1. **Per-wave `Pass XD` diff check:** After every wave merge, inspect `git diff --stat <wave-base>..HEAD` and verify zero accidental bloat or relocation before moving on.
2. **Mandatory Read-Only Reviews (`isolation: "shared"`):**
   - Intermediate waves: `acpRegistry_cmd/stealth/crux-alpha:free`.
   - Final closeout before merging Track 5 onto `dev`: `claudeAgent/claude-opus-5-5` (`effort: "high"`) or `antigravity/gemini-4-neon` (`thought_level: "high"`).
3. **Final Verification on `dev` (always bind FD 9 lock, zero stale worktrees):**
   ```bash
   exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
   export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
   cargo fmt --all --check
   python3 scripts/check.py repo tooling
   python3 scripts/check.py --with-case-live
   ```
4. **Handoff to Live QA:** Once Track 5 merges onto `dev`, run `python3 scripts/build-web.py` (release build, since `check.py` overwrites `web/target/site` with debug assets) and launch `python3 scripts/serve-web.py web/target/site 4173` for interactive browser QA.
