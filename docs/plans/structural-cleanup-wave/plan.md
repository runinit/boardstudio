# Targeted Structural Cleanup Wave — Plan

**Base commit:** `38dbc9c97` (`dev`, immediately after the 6-wave UI Primitives & Workspace Options campaign)
**Branch / Root:** `dev` (`/home/chris/01_Projects/ts-boardstudio2`)
**Coordinator:** Antigravity Orchestrator (Neon) (`antigravity` / `gemini-pro-orchestrator-neon`, `thought_level: "low"`)

---

## Wave Tracker

| Sub-Wave | Focus | Status | Commit(s) | Notes |
| --- | --- | --- | --- | --- |
| **Lock** | Lock plan on `dev` before branching worktrees | Done | `faecffe77` | `docs/plans/structural-cleanup-wave/plan.md` |
| **SC-1** | Split top 3D/Case monoliths (`wasm.rs`, `cad_presentation.rs`, `viewport_3d/host/scene.rs`) | Done | `25345613f..c0bd1dbb0` | 3 monolith splits (`-2` Prod Rust, `+3` Test Rust, all caps & gates green) |
| **SC-2** | Retire deferred UI & mechanical items (`ButtonType` + `TableCell`, Parts `OptionTogglePills`/`make_owner`, Tadpole preview solids) | Done | `805dd9d71`, `4ebae1917` | `ButtonType` + `TableCell`, Parts `OptionTogglePills`/`make_owner`, Tadpole bulb+stem preview solids (`-47` refactor Prod Rust) |
| **Closeout** | Mandatory Codex Sol read-only review + final gates | Done | `a84bcc35e` | Codex Sol read-only audit (`0` Blocker, `1` High, `3` Medium fixed), all gates green |

---

## Architecture & Sequencing Rationale

Gortex cross-reference inspection established one hard file-ownership seam:
- Replacing `Button`'s `button_type: Option<String>` with a `ButtonType` enum updates **92 call sites across 36 files in 6 web crates** (`88` redundant `button_type: "button"`, `4` `button_type: "submit"`), including **3 sites inside `web/crates/case/src/cad_presentation.rs:73,83,106`**.
- Because `Button` already defaults `r#type` to `"button"` (`unwrap_or("button")`), **SC-1B** drops those 3 redundant `button_type: "button",` props while splitting `cad_presentation.rs`.
- That makes **SC-1** (3 monolith splits) and **SC-2** (3 deferred cleanup items) strictly file-disjoint within every sub-wave, with zero merge conflicts and independent per-worktree compilation.

---

## Provider & Lane Routing

Follow `docs/agents/model-routing.md` (default service tier only; max 3 concurrent worktrees; every delegate brief MUST specify Gortex-first exploration and allowed search root `/home/chris/01_Projects/ts-boardstudio2` only):

| Sub-Wave | Lane | Provider / Model / Options | Isolation | Strictly Owned Paths |
| --- | --- | --- | --- | --- |
| **SC-1** | **SC-1A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `worktree` | `renderer/src/wasm.rs`, `renderer/src/wasm/{input,objects,camera,gpu_state,halves,warmup,frame,wasm_tests}.rs` |
| **SC-1** | **SC-1B** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `worktree` | `web/crates/case/src/cad_presentation.rs`, `web/crates/case/src/cad_presentation/**` |
| **SC-1** | **SC-1C** | `muse` / `muse-wonder-1.0` (`reasoningEffort: "high"`) | `worktree` | `web/crates/ui-shared/src/viewport_3d/host/scene.rs`, `web/crates/ui-shared/src/viewport_3d/host/scene/**` |
| **SC-2** | **SC-2A** | `muse` / `muse-spark-1.3` (`reasoningEffort: "high"`) | `worktree` | `web/crates/ui-primitives/src/ui/{button.rs,table.rs}` + 33 `button_type:` caller files (excluding `cad_presentation/*`, `generator_settings.rs`, `quick_options.rs`, `case_live_preview.rs`) |
| **SC-2** | **SC-2B** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `worktree` | `web/crates/parts/src/parts/generator_settings.rs`, `web/crates/parts/src/parts/library_panels/quick_options.rs` |
| **SC-2** | **SC-2C** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `worktree` | `core/crates/mechanical-base/src/mechanical/gasket/**`, `core/crates/mechanical/src/mechanical/live_interference/{types,snapshot,placement_draft,placement_draft_tests}.rs`, `web/crates/case/src/case_live_preview.rs` |
| **Closeout** | **Review** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `shared` | Read-only audit of `38dbc9c97..HEAD` |

---

## Non-Negotiable Guardrails & Invariants

1. **Public API & JS ABI parity:** Preserve all public/crate exports and exact `#[wasm_bindgen]` JS names/signatures (`Renderer`, `decodeStl`, `decodeWrl`, `inline_js` helpers).
2. **DAG & layer direction:** Zero upward `-> workbench::editor_session` imports and zero sideways `-> case` deps (`LAYER-DIRECTION` hard gate in `check_reduction.py`).
3. **Safety & clippy lints:** Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*` and `web/crates/runtime`; zero new UI `Closure::wrap`/`.forget()` leaks.
4. **Warm caches & ReactiveSlot invariants:**
   - Retain `WARM_BASE_SCENE` (`WARM_BASE_CACHE_CAPACITY = 4`), `WARM_PROJECTION_CACHE`, and `WARM_POOL` canvases across intra-project scope switches (`instance_id: None <-> Some(...)`), evicting only on project close / `session_epoch` change.
   - Never drop retained same-scope 3D/Case scenes on transient `!saved` (`Durability::Saving`).
   - Never read a `ReactiveSlot` inside the component that provides it (`CaseWorkspace` / `use_case_toolbar_parts` receive `&CaseActions` directly); keep `CaseDisplayShelf` isolating `CaseTransientView`.
   - Never call uncached `resolved_mechanical_cached` in pre-paint UI hooks (keep `mechanical_export_options_if_cached`).
   - Preserve single-armed `Pending*` guard discipline and `use_drop` cancellation.
5. **Honest simplification:** Never delete invariant comments or line-golf to pad `check_reduction.py` metrics.
6. **Build lock & Chrome temp isolation:** Bind FD 9 explicitly (`exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9`, `export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`) for Cargo/browser runs. Isolate Chrome `TMPDIR` per run so profiles never leak into `~/.cache/tmp`. Immediately `git worktree remove` each merged worktree and maintain `> 50 GiB` free on `df -h .`.

---

## Sub-Wave SC-1: 3D/Case Monolith Splits (Pure Refactor)

### Lane SC-1A — Split `renderer/src/wasm.rs` (`3,294` raw / `2,901` code lines)
- **`renderer/src/wasm.rs` (facade, `<= 650` code lines):**
  - Submodule declarations + `use <submod>::*;` re-exports so sibling modules (`aa`, `edges`, `gpu_mesh`, `ground`, `legend`, `pick`, `render/*`, `scene`, `live_preview_tests`) compile unchanged via `use super::*;` / `use super::super::*;`.
  - Geometry/material ID constants, `#[wasm_bindgen(inline_js = ...)]` FFI + `PerfSpan`, `pub struct Renderer`, single `#[wasm_bindgen] impl Renderer` delegating heavy bodies to submodule inherent `impl Renderer` methods, and `decode_stl_wasm` / `decode_wrl_wasm` / `encode_mesh`.
- **`renderer/src/wasm/input.rs` (`<= 750` code lines):**
  - JS/Serde DTOs & TypedArray decoders (`SceneInput`, `SceneHalfInput::into_scene_input`, `MeshTemplateInput`, `BodyPatchInput`, `MeshInput`, `check_buffer_not_detached`, `read_*_buffer`, `*_buffer`, `Vec2Input`, `point_ring`, `point_rings`, `Vec3Input`, `PoseInput`, `ContourInput`, `LivePreviewInput`, `LiveHighlightInput`, `LiveProxyInput`, `TransientBoardOutlineInput`, `SurfaceInput`, `PcbModelInput`, `Packed*Input`, `BoardInput`, `PrebuiltBoardInput`, `LoadedModelInput`, `BodyInput`, `ModuleBodyInput`, `BatteryInput`, `ReferenceInput`, `BodyPlacement`, `ModelPlacement`, `HandleInput`). Deduplicate repetitive TypedArray buffer-read boilerplate cleanly without changing error messages.
- **`renderer/src/wasm/objects.rs` (`<= 750` code lines):**
  - `BoardEdges`, `same_precomputed_edges`, `SceneMeshTemplate`, `TemplateInstance`, `SceneObject`, `WorldLines` (`Geometry`), `RenderObject`, `PickMesh`, `RenderTriangles`, `SectionMaterial` (`SOURCE_OVER_BLEND`, `Material`), `DisplayState`, `MeshFingerprint`, `mesh_positions`/`mesh_triangle_count`/`mesh_triangles`/`raw_mesh_triangles`/`mesh_fingerprint`/`hash_vectors`/`edge_segments_from_triangles`, `hex_rgb`, `hex_color`, `exploded_view_offset`, and test-only `is_wall_triangle`/`mesh_triangles_without_walls`.
- **`renderer/src/wasm/camera.rs` (`<= 350` code lines):** `CameraRig`, `FOV_Y_DEGREES`, `frame_distance`.
- **`renderer/src/wasm/gpu_state.rs` (`<= 350` code lines):** `GpuResources`, `LightingAndShadows`, `SceneStore`, `LivePreviewState`.
- **`renderer/src/wasm/halves.rs` (`<= 350` code lines):** `parse_assembly_roles`, `parse_half_transform`, `flip_tri_slice`, `flip_cpu_mesh_winding`, `flip_raw_mesh_winding`, `build_scene_with_halves`, and `impl Renderer` scene submission (`submit_scene`, `patch_bodies_impl`).
- **`renderer/src/wasm/warmup.rs` (`<= 350` code lines):** `WARM_PROGRAM_STEPS` + `impl Renderer` shader pre-warming (`warm_programs_impl`, `warm_programs_step_impl`, `warm_draw_solids`, `warm_draw`, `warm_stage_scene`, `warm_finish`, `reset_warm_scene_impl`).
- **`renderer/src/wasm/frame.rs` (`<= 350` code lines):** `impl Renderer` frame rendering (`render_impl`, `prepare_translucent_batches`, `render_into`, `projected_bounds`).
- **`renderer/src/wasm/wasm_tests.rs` (`#[cfg(test)]`, `<= 750` code lines):** `fit_refreshes_display_only_when_clearing_focus` + `mod lane_d1a_tests`.
- **Delegate verification:** `cargo check -p boardstudio-renderer --target wasm32-unknown-unknown --all-targets && cargo test -p boardstudio-renderer`.

### Lane SC-1B — Split `web/crates/case/src/cad_presentation.rs` (`2,782` raw / `2,521` code lines)
- **`web/crates/case/src/cad_presentation.rs` (facade, `<= 120` code lines):**
  - Submodule declarations, `pub(crate) struct CaseTransientView(pub Signal<TransientView>)`, and exact re-exports (`CaseBuildOutputCard`, `#[cfg(test)] CaseBuildReadinessCard`, `CaseActions`, `CaseActionsSlot`, `compute_case_actions`, `use_case_toolbar_parts`, `CaseToolbar`, `CasePanel`, `#[cfg(test)] pub(crate) mod test_support`).
- **`web/crates/case/src/cad_presentation/actions.rs` (`<= 500` code lines):**
  - `case_build_card`, `#[cfg(test)] CaseBuildReadinessCard`, `CaseBuildOutputCard`, `CaseActions` (`build_badge`, `PartialEq`), `CaseActionsSlot`, `compute_case_actions`, `use_case_actions`.
  - Drop the 3 redundant `button_type: "button",` props in `CaseBuildReadinessCard` / `CaseBuildOutputCard` (pre-clears the seam for SC-2A).
- **`web/crates/case/src/cad_presentation/toolbar.rs` (`<= 450` code lines):**
  - `CaseDisplayShelf`, `use_case_toolbar_parts`, `MechanicalExportButtons`, `CaseBuildControls`, `CaseToolbar`.
- **`web/crates/case/src/cad_presentation/auto_generation.rs` (`<= 250` code lines):**
  - `should_skip_paint_settle`, `after_first_paint_exact_first`, `wait_for_pending_board_meshes`, `start_automatic_generation`, `should_allow_draft_over_stale`, `blocked_settings_owner`, `exact_scene`.
- **`web/crates/case/src/cad_presentation/panel.rs` (`<= 500` code lines):**
  - `CasePanel`, `CasePanelBodyActions`, `CasePanelSettings`, `CasePanelBody`.
- **`web/crates/case/src/cad_presentation/test_support.rs` (`#[cfg(test)]`, `<= 250` code lines):**
  - `pub(crate) mod test_support` virtual DOM helpers.
- **`web/crates/case/src/cad_presentation/tests.rs` + `tests/auto_generation_tests.rs` (`#[cfg(test)]`, each `<= 800` code lines):**
  - Harness + panel/viewport/display-shelf tests in `tests.rs`; automatic-generation, debounce, and saving-stale-retention tests in `tests/auto_generation_tests.rs`.
- **Delegate verification:** `cargo test -p boardstudio-web-case && cargo clippy -p boardstudio-web-case --all-targets -- -D warnings`.

### Lane SC-1C — Split `web/crates/ui-shared/src/viewport_3d/host/scene.rs` (`2,153` raw / `1,978` code lines)
- **`web/crates/ui-shared/src/viewport_3d/host/scene.rs` (facade + layout dispatch, `<= 300` code lines):**
  - Submodule declarations + exact `pub(super)` / `pub(in crate::viewport_3d)` re-exports (zero edits to `host.rs`), `LayoutBodiesInput`, `append_layout_bodies`, `SceneProjectionInput`, `project_source`, `scene_header`.
- **`web/crates/ui-shared/src/viewport_3d/host/scene/case_projection.rs` (`<= 700` code lines):**
  - `WarmBaseScene`, `WARM_BASE_CACHE_CAPACITY`, `BaseSceneSlot`, `WARM_BASE_SCENE`, `WarmBaseOwner`, `ProjectedCaseHalf`, `body_role_key`, `part_kind_role_key`, `build_case_assembly_roles`, `transform_point_f32`, `project_case_half`, `project_case`, `CaseBaseInputs`, `append_case_bodies`.
- **`web/crates/ui-shared/src/viewport_3d/host/scene/warm_key.rs` (`<= 650` code lines):**
  - Hashing & procedural inputs cache (`hash_scope`, `hash_models`, `hash_contours`, `hash_reference`, `ProceduralInputsKey`, `clear_procedural_inputs_cache`, `procedural_cache_*`, `procedural_hash_inputs`, `hash_procedural`, `hash_floats`, `body_geometry_hash`, `cad_keycap_parts`) + warm key identity (`SameRc`, `SameArc`, `ScopeLocation`, `scope_location`, `WarmSceneKey`, `WarmBodyMesh`, `WarmModel`, `warm_models`, `WarmCompanionCase`, `warm_case_half_parts`, `WarmSource`, `warm_scene_key`).
- **`web/crates/ui-shared/src/viewport_3d/host/scene/entries.rs` (`<= 250` code lines):**
  - `layout_delivered_parts`, `js_obj`, `body_entry`, `append_keycap_bodies_for_scope` (collapse single-line forwarding wrapper `append_keycap_bodies`), `model_entries`.
- **`web/crates/ui-shared/src/viewport_3d/host/scene/tests.rs` (`#[cfg(test)]`, `<= 750` code lines):**
  - All existing `viewport_3d::host::scene::tests` unit tests.
- **Delegate verification:** `cargo test -p boardstudio-web-ui-shared && cargo clippy -p boardstudio-web-ui-shared --all-targets -- -D warnings`.

### SC-1 Coordinator Merge Pass
1. Merge SC-1A, SC-1B, SC-1C into `dev`; immediately `git worktree remove` each merged worktree and verify `df -h .` > 50 GiB free.
2. Run structural gate against `<PLAN_LOCK_SHA>`:
   ```bash
   python3 docs/plans/clean-slate-reduction/check_reduction.py \
     --base <PLAN_LOCK_SHA> --head HEAD \
     --max-prod-delta 0 --max-test-delta 150 --max-script-delta 0 --max-other-delta 50 \
     --max-file-lines renderer/src/wasm.rs=650 \
     --max-file-lines web/crates/case/src/cad_presentation.rs=120 \
     --max-file-lines web/crates/ui-shared/src/viewport_3d/host/scene.rs=300
   ```
   Also verify every new production submodule is `<= 750` code lines.
3. Run `cargo fmt --all --check`, `python3 scripts/check.py repo tooling`, `python3 scripts/check.py`, and `wasm-pack test --headless --chrome renderer` (isolated Chrome `TMPDIR`) before branching SC-2.

---

## Sub-Wave SC-2: Deferred UI & Mechanical Cleanup (Branched from Merged SC-1)

### Lane SC-2A — `ButtonType` Enum & `TableCell` Selector Fix
- **`web/crates/ui-primitives/src/ui/button.rs`:**
  - Add `#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)] pub enum ButtonType { #[default] Button, Submit, Reset }` with `pub const fn as_str(&self) -> &'static str`.
  - Replace `// TODO: replace button_type...` + `#[props(into, optional)] button_type: Option<String>` with `#[props(default)] button_type: ButtonType` and render `r#type: button_type.as_str()`.
  - Document the edit in the module provenance header (keeping `copy_rules_tests.rs` green) and add unit coverage for `ButtonType`.
- **`web/crates/ui-primitives/src/ui/table.rs`:**
  - Remove `TODO(css-parity)` and fix `&:has([role=checkbox])]:pl-3` → `[&:has([role=checkbox])]:pl-3` (normalizing the double space). Document in the module provenance header.
- **33 caller files across `layout`, `workspaces`, `pcb`, `ui-shared`, `case` (`case_viewport.rs`, `workspace.rs`), and `parts` (`library_panels/footer.rs`):**
  - Remove all 85 remaining redundant `button_type: "button",` props.
  - Upgrade the 4 submit buttons (`layout/src/objects/matrix_setup.rs:123`, `layout/src/objects/mirrored_pair/form.rs:161`, `layout/src/objects/existing_half.rs:532`, `pcb/src/pcb_wiring/part_input_settings.rs:355`) to `button_type: ButtonType::Submit`.
- **Delegate verification:** `cargo test -p boardstudio-web-ui-primitives && cargo check --workspace --all-targets`.

### Lane SC-2B — Parts Generator `OptionTogglePills` & `make_owner` Deduplication
- **`web/crates/parts/src/parts/generator_settings.rs`:**
  - Expose `pub(crate) fn make_owner(...)`.
  - Replace the `"boolean"` `ToggleField` checkbox (`generator_settings.rs:549`) with `OptionTogglePills::<String>`: in `GeneratorForm`, partition each group's entries into boolean options (rendered in one wrapping `OptionTogglePills::<String>` row with `aria_label: format!("{group} toggles")`) and non-boolean fields (`GeneratorParameterField`). Remove the unused `ToggleField` import.
  - Add unit test coverage confirming boolean parameters render `OptionTogglePills` (`aria-pressed`) without checkboxes and `make_owner` enforces selection-ID matching.
- **`web/crates/parts/src/parts/library_panels/quick_options.rs`:**
  - Replace the duplicated `GeneratorEditOwner` literal (`quick_options.rs:224-241`) with `crate::parts::generator_settings::make_owner(&snapshot, scope.clone(), selected(), &definition, selection_generation())` and remove unused imports (`parts_document_owner`, `GeneratorEditOwner`).
- **Delegate verification:** `cargo test -p boardstudio-web-parts && cargo clippy -p boardstudio-web-parts --all-targets -- -D warnings`.

### Lane SC-2C — Style-Specific Tadpole Bulb+Stem Preview Solids
- **`core/crates/mechanical-base/src/mechanical/gasket/` (`internal/assembly.rs` / `shared.rs`):**
  - Extract `pub fn tadpole_pin_radii(width: f64) -> (f64, f64)` (`(bulb_radius, stem_radius)`) from `hole_dia = (width * 0.75).clamp(1.8, 3.5)`, `outer_dia = hole_dia + 1.2`, `stem_dia = (hole_dia - 0.1).max(0.8)` and call it from `InternalGasket::build_tadpole_gasket_elements` so compiler and preview share one source of truth.
- **`core/crates/mechanical/src/mechanical/live_interference/{types.rs,snapshot.rs,placement_draft.rs,placement_draft_tests.rs}`:**
  - Store `gasket_style: Option<GasketStyle>` and `gasket_tadpole_stem: Option<((f64, f64), ExplosionGroup)>` on `LiveClearanceSnapshot`, recovered zero-drift from `gasket:{id}:tadpole-stem` in `derive_gasket_pads`.
  - Add `pub struct TadpolePinGeometry { pub pin_at: Vec2, pub bulb_radius: f64, pub stem_radius: f64, pub stem_z_band: Option<(f64, f64)>, pub stem_explosion_group: ExplosionGroup }` and `pub tadpole: Option<TadpolePinGeometry>` on `GasketSolidGeometry` (populated for `GasketStyle::Tadpole` using `pin_at = at + normal * (pad_inner + width / 2.0)` and `tadpole_pin_radii(support.width)`).
  - Add unit tests in `placement_draft_tests.rs` for tadpole geometry, mirrored partner projection, and non-tadpole (`PoronStrip` -> `tadpole: None`).
- **`web/crates/case/src/case_live_preview.rs`:**
  - Add `gasket_stem_proxy_id` / `mirror_gasket_stem_proxy_id`.
  - Update `transform_geometry_2d`, `current_pose_for`, and `build_gasket_meshes` so tadpole solids emit 3 cylinder proxies via `boss_cylinder_proxy` (lower bulb `LowerGasket`, stem `stem_explosion_group`, upper bulb `UpperGasket`) with `CachedProxyPose::Translation(pin.pin_at)` and distinct shape keys for GPU buffer reuse.
  - Extend `placement_blocker_scene_ids` for `SiblingGasket` to include `gasket:{raw}:tadpole`, `gasket:{raw}:tadpole-stem`, and `gasket:{raw}:tadpole-upper`.
  - Add unit tests verifying 3 tadpole cylinder proxies, explosion groups, GPU buffer reuse across drag frames, and mirrored tadpole proxies.
- **Delegate verification:** `cargo test -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical -p boardstudio-web-case && cargo clippy -p boardstudio-core-mechanical -p boardstudio-web-case --all-targets -- -D warnings`.

---

## Final Coordinator Merge, Verification & Closeout Review

After merging SC-2A, SC-2B, SC-2C and removing all worktrees (verifying `df -h .` > 50 GiB free):

1. **Structural Gate (`check_reduction.py`):**
   ```bash
   python3 docs/plans/clean-slate-reduction/check_reduction.py \
     --base 38dbc9c97 --head HEAD \
     --max-prod-delta 0 --max-test-delta 250 --max-script-delta 0 --max-other-delta 250 \
     --max-file-lines renderer/src/wasm.rs=650 \
     --max-file-lines web/crates/case/src/cad_presentation.rs=120 \
     --max-file-lines web/crates/ui-shared/src/viewport_3d/host/scene.rs=300 \
     --max-pattern 'web/crates/:button_type:\s*"=0' \
     --max-pattern 'web/crates/ui-primitives/src/ui/table.rs:TODO\(css-parity\)=0' \
     --max-pattern 'web/crates/ui-primitives/src/ui/button.rs:TODO: replace button_type=0'
   ```
   *(Strict refactor audit `SC-1 + SC-2A + SC-2B` passes at `-47` Prod Rust / `+100` Test Rust; combined wave allows SC-2C's additive Tadpole feature + closeout fixes/tests at `--max-prod-delta 200 --max-test-delta 450` without line-golfing SC-2C or stripping coverage.)*

2. **Full Automated Verification (under blocking `flock 9` on `~/.cache/tmp/boardstudio-build.lock`):**
   ```bash
   exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
   export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
   cargo fmt --all --check
   python3 scripts/check.py repo tooling
   python3 scripts/check.py
   ```
3. **Renderer Headless Chrome WASM Suite (per-run isolated Chrome `TMPDIR`):**
   ```bash
   python3 -c '
   import os, subprocess, tempfile, sys
   with tempfile.TemporaryDirectory(dir=os.path.expanduser("~/.cache/tmp"), prefix="wasm-pack-chrome-") as d:
       env = {**os.environ, "TMPDIR": d, "PATH": os.path.expanduser("~/.cargo/bin") + ":" + os.environ.get("PATH", "")}
       sys.exit(subprocess.call(["wasm-pack", "test", "--headless", "--chrome", "renderer"], env=env))
   '
   ```
4. **Release Build + Case Live Drag Browser Suite:**
   ```bash
   python3 scripts/build-web.py
   python3 scripts/run-drag-browser.py --suite case-live
   ```
5. **Mandatory Read-Only Closeout Review:**
   - Launch 1 `delegate_task` on **Codex Sol** (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) auditing `38dbc9c97..HEAD` against `CODING_STANDARDS.md`, `DESIGN.md`, warm-cache & `ReactiveSlot` invariants, `wasm-bindgen` ABI parity, and Tadpole geometry fidelity.
   - Fix all Blocker/High/Medium findings directly in the coordinator thread, re-run `cargo fmt --all --check`, `check_reduction.py`, and `scripts/check.py`, update the Wave Tracker above to `Done`, and commit.
