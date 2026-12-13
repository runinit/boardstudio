# Case Placement UX Polish: Layer Slice, Active-Part Highlight, Non-Selected Dimming & Contextual Stage Toolbar

| Field | Value |
| --- | --- |
| **Feature** | Battery / Gasket / Mount / Rail Placement UX — Active Highlight, Layer Auto-Slice, Non-Selected Dimming & Contextual `ToolDock` Controls |
| **Branch (Worktree)** | `feat/placement-slice-dim-toolbar` |
| **Base** | Local `dev` (includes Step 1 + Step 2 `renderer` & `ui-shared` foundation commit) |
| **Target Model** | `codex` / `gpt-6.3-astra` (`reasoningEffort: "high"`) |

---

## 1. User Goals (From Live QA)

1. **Make it immediately obvious what you are moving and where it fits in its layer:**
   - **Active part changes color:** The selected / actively dragged part (battery, gasket tab, closure mount, or magnetic rail) renders in a distinct vivid active color (automatically overridden by Amber/Red on near-miss or collision).
   - **Horizontal Z-layer auto-slice:** Entering Edit battery / Edit gaskets / Edit mounts (or starting a direct battery drag) automatically slices the 3D scene horizontally (`"XY"` section at exact `sectionZMm`) right above that item's Z-layer (e.g. battery bay ceiling so keycaps, switches, top case, plate, and PCB slice cleanly away!), with a toolbar toggle to switch between layer-sliced and translucent full view, and clean restore of the user's pre-entry `TransientViewSnapshot` + camera pose on Apply/Cancel/Escape.
   - **Dim non-selected parts:** Non-selected case shells, hardware, and non-selected placement proxies dim/desaturate softly so the active moving part and its cavity clearance walls stand out clearly.
   - **Wire `Edit battery` (`group == 2`) as a first-class placement mode:** Previously `case_viewport.rs` and `placement_draft.rs` matched `Some(0 | 1)` only, leaving `Edit battery` (`group == 2` in `toolbar.rs:165`) completely unwired from placement mode!
2. **Move `Apply` / `Cancel` & contextual controls into the floating Case `ToolDock` toolbar:**
   - Once an edit mode (`Edit gaskets` / `Edit mounts` / `Edit battery`) is selected, surface contextual controls right in the Case `ToolDock` ([toolbar.rs](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/cad_presentation/toolbar.rs)):
     - **Layer slice toggle** (`Slice layer`, pressed when XY layer slice is active)
     - **Item-specific quick controls:**
       - *Battery selected:* `−15°` / `+15°` quick rotate buttons + `Pin`/`Unpin`
       - *Gasket selected:* `Pin`/`Unpin` + `Unlink` (when linked) + `Suggest` (`data-testid="placement-suggest-locations"`)
       - *Mount selected:* `Pin`/`Unpin` + `Suggest` (`data-testid="placement-suggest-locations"`)
       - *Magnetic rail selected:* `Pin`/`Unpin` + `Fill run` + `Remove` + `Suggest`
     - **Live diff / blocker status badge** (e.g., `"2 changes"` / `"Blocked"` / `"No changes"`)
     - **`Apply`** (`data-testid="placement-apply"`, primary accent button, disabled when `!can_apply`) and **`Cancel`** (`data-testid="placement-cancel"`, ghost button)
   - Remove the redundant `Apply` / `Cancel` / `Suggest locations` button row from the bottom of `HardwarePlacementPanel` in the right inspector dock so there are no duplicate `data-testid`s in the DOM and the right dock stays focused on the item list, numeric fields, nudge pad, and detailed interference rows.

---

## 2. Foundation Already Committed on Base `dev` (Steps 1 & 2)

Verify these are present in the base commit before starting Steps 3–5:
- **`renderer/src/wasm/objects.rs`:** Added `section_z_mm: Option<f32>` (`"sectionZMm"`) and `dim_non_selected: bool` (`"dimNonSelected"`) to `DisplayState` (`section_z_mm` included in `shadow_set_unchanged`; `dim_non_selected` omitted so dimming keeps shadow caches warm).
- **`renderer/src/wasm/render/scene_sync.rs`:** When `section_plane == "XY"` and `section_z_mm` is `Some(z)` (finite), uses `[0., 0., 1., z]` directly as the horizontal clip plane without scene-bounds percentage drift.
- **`renderer/src/wasm/render/materials.rs`:** Added `dim_non_selected_albedo` (desaturates/softens non-selected scene objects except `LiveProxy`, `viewer_selected`, and active `highlight`s) and softer `edge_alpha` (`155`) for dimmed non-selected objects.
- **`web/crates/ui-shared/src/viewport_3d/host/controls.rs` & `host.rs`:** Added `section_z_mm: Option<f32>` and `dim_non_selected: bool` to `TransientView`, added `TransientView::with_layer_slice_placement(slice_z_mm, show_both_halves)`, updated `with_translucent_placement` to set `dim_non_selected = true`, hid the manual Section plane/position strip in `assembly_adjustments` when `section_z_mm.is_some()`, cleared `section_z_mm` on manual section/assembly edits, and serialized `"sectionZMm"` + `"dimNonSelected"` in `display_state`.

*(Add unit tests for `section_z_mm` exact Z clip and `dim_non_selected` in `renderer` and `ui-shared` as part of Step 5!)*

---

## 3. Remaining Implementation Steps (Steps 3, 4 & 5)

### Step 3 — Active-Part Highlight, Layer Auto-Slice & First-Class `Edit battery` (`group == 2`)
1. **`web/crates/host/src/renderer_host/mod.rs` & `web/crates/host/src/renderer_host/web/scene.rs`:**
   - Add `HighlightSeverity::Active` and `HighlightSeverity::Dim` to `HighlightSeverity`.
   - Map them in `web/crates/host/src/renderer_host/web/scene.rs:256-259`:
     - `HighlightSeverity::Active` → vivid high-contrast cyan-blue (e.g. `[0.14, 0.68, 0.96, 1.0]`, legible on both light & dark themes and distinct from Amber/Red interference and copper battery).
     - `HighlightSeverity::Dim` → muted neutral (e.g. `[0.55, 0.59, 0.65, 0.58]`).
2. **`web/crates/case/src/case_live_preview.rs`:**
   - In `build_placement_live_frame`:
     - Keep `Red` / `Amber` obstacle highlights as highest priority.
     - When `focus_item_id` is `Some(focus_id)`: apply `HighlightSeverity::Active` to every proxy of `focus_id` not already highlighted `Red`/`Amber`, and apply `HighlightSeverity::Dim` to every other placement proxy not highlighted `Red`/`Amber`. (Zero proxy mesh rebuilds — tint-only!)
   - Add `pub(crate) fn geometry_slice_z_mm(geometry: &PlacementGeometry) -> Option<f32>` and `pub(crate) fn session_layer_slice_z_mm(session: &PlacementDraftSession, focus_item_id: Option<&str>) -> Option<f32>`:
     - `Battery(cell)` → `cell.z_band.1 + 0.6`
     - `GasketSolid(solid)` → `solid.upper_z_band.map_or(solid.z_band.1, |b| b.1) + 0.6`
     - `ScrewBore(bore)` → `bore.z_band.1 + 0.6`
     - `MagnetPocket(pocket)` → `pocket.lower_z_band.1 + 0.6`
     - `MagneticRail(rail)` → `rail.lower_z_band.1.max(rail.land_z_band.1) + 0.6`
     - Fallback when `focus_item_id` is `None`: pick the first evaluation matching `session.entry_edit_group` (`2` → Battery, `0` → Gasket, `1` → Mount/Rail).
3. **`web/crates/case/src/case_viewport/placement_session.rs` & `placement_draft.rs`:**
   - Add `pub layer_slice_enabled: bool` (default `true`) on `PlacementDraftSession`.
   - Add `default_item_id_for_group(&self, edit_group: usize) -> Option<String>` and auto-select it in `PlacementDraftSession::build` for `DraftCommitMode::SessionDeferred` (`2` → Battery, `0` → first GasketSupport, `1` → first Mount/MagneticRail).
   - Add `PlacementDraftSession::rotate_battery_by(&mut self, delta_deg: f64) -> Result<(), String>` and controller wrapper `PlacementDraftController::rotate_battery_by`.
   - Add `PlacementDraftController::toggle_layer_slice(self, transient: Option<Signal<TransientView>>)` and `PlacementDraftController::sync_placement_view(&self, transient: Option<Signal<TransientView>>)` (sets `with_layer_slice_placement(slice_z, show_both_halves)` when `layer_slice_enabled` else `with_translucent_placement(show_both_halves)`).
   - Add `PlacementDraftController::switch_edit_group(self, edit_group: usize, transient: Option<Signal<TransientView>>)` so clicking `Edit battery` while in `Edit gaskets` smoothly switches `entry_edit_group`, selects the default item for the new group, and updates the layer slice Z without discarding uncommitted edits!
   - Wire `edit_group == 2` everywhere `0 | 1` was matched (`matches!(*edit_sig.read(), Some(0 | 1 | 2))` in `restore_view_and_mode`, plus `next.section_z_mm = None; next.dim_non_selected = false;` in the fallback branch).
   - Call `sync_placement_view` in `enter(...)` and whenever `select_item(...)` changes.
   - **Direct instant drags (`begin_instant` / `commit_instant` / `discard_instant`):** capture `TransientViewSnapshot` when `transient` is provided, apply `with_layer_slice_placement(slice_z, false)` during the drag, and restore the snapshot on `commit_instant` / `discard_instant`.
4. **`web/crates/case/src/case_viewport.rs` & `web/crates/case/src/case_viewport/gesture.rs`:**
   - Update `use_placement_mode_sync` from `Some(0 | 1)` to `Some(0 | 1 | 2)`, handle direct switching between `0`, `1`, and `2` while `placement_active` via `switch_edit_group`, and sync `section_z_mm` when `selected_id` changes!
   - In `use_placement_live_overlay` (`case_viewport.rs:666`), pass `session.focus_ids.first().map(String::as_str)` instead of `None` to `live_frame_for_session` so instant drags also highlight the dragged part and dim other proxies!
   - Pass `transient_signal` + `bridge` to `begin_instant` / `commit_instant` / `discard_instant` in `gesture.rs` so grabbing the battery directly slices to the battery bay during the drag and restores on release!

### Step 4 — Move `Apply` / `Cancel` & Contextual Controls to Case `ToolDock`
1. **`web/crates/case/src/cad_presentation/toolbar.rs`:**
   - In `CaseDisplayMenu::on_assembly`, clear `s.section_z_mm = None` when manually switching assembly views.
   - Add a dedicated leaf component `CasePlacementToolbarControls` rendered in `ToolDock` (after a `DockDivider`) whenever `placement.is_active()` is true (keeping `PlacementDraftController` subscription isolated from `CaseWorkspace`!):
     - `Slice layer` toggle (`DockButton`, `pressed: Some(slice_enabled)`, toggles `placement.toggle_layer_slice(transient)`).
     - Contextual item controls:
       - Battery selected: `−15°`, `+15°` (calls `placement.rotate_battery_by(±15.0)`), `Pin`/`Unpin`
       - Gasket selected: `Pin`/`Unpin`, `Unlink` (when linked), `Suggest` (`data-testid="placement-suggest-locations"`)
       - Mount selected: `Pin`/`Unpin`, `Suggest` (`data-testid="placement-suggest-locations"`)
       - Magnetic rail selected: `Pin`/`Unpin`, `Fill run`, `Remove`, `Suggest` (`data-testid="placement-suggest-locations"`)
       - No item selected: `Suggest` (`data-testid="placement-suggest-locations"`)
     - Compact status pill (`"{n} change(s)"`, `"Blocked"`, or `"No changes"`).
     - `Apply` (`ButtonVariant::Default`, `disabled: !can_apply`, `data-testid="placement-apply"`) and `Cancel` (`ButtonVariant::Ghost`, `data-testid="placement-cancel"`).
   - Keep `CaseEditButtons` `aria-label` (`"Edit gaskets"`, `"Edit mounts"`, `"Edit battery"`) and `aria-pressed` untouched (`scripts/run-drag-browser.py` and `scripts/bench-workspaces.py` query them!).
2. **`web/crates/case/src/mechanical_settings/hardware_placement.rs` & `web/crates/case/src/mechanical_settings.rs`:**
   - Remove the duplicate bottom `Suggest locations` / `Apply` / `Cancel` button bar from `HardwarePlacementPanel` (keep the item list, numeric fields, nudge pad, interference rows, and `data-testid="placement-diff-summary"`).
   - Update `hardware_placement.rs` unit tests accordingly and add native tests for `CasePlacementToolbarControls` (asserting `placement-apply`, `placement-cancel`, `placement-suggest-locations`, `Slice layer` toggle, and battery `−15°`/`+15°` buttons).

### Step 5 — Mandatory Invariants, Verification & Release Preview Check
- **Preserve all Case UI invariants (`AGENTS.md`):**
  - 60 Hz signal isolation (`STAGE_BUILDS` inside `CaseViewportStage`, never `CaseViewport`); `CasePlacementToolbarControls` as a dedicated leaf inside `ToolDock` (never subscribing `CaseWorkspace` to `placement` or `transient`).
  - Camera-revision isolation (`camera_revision_does_not_rebuild_the_case_viewport_stage`).
  - Zero `ReactiveSlot` reads in provider; `WARM_POOL` retention; `DomEventListener` only (zero `Closure::wrap`/`.forget()`); zero `unwrap`/`expect` in prod code.
  - Keep `web/tailwind.css` passing `scripts/check-theme-contrast.py` if any styling is touched.
- **Verification commands (always bind FD 9 build lock):**
  ```bash
  exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
  export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
  cargo fmt --all --check
  cargo nextest run -p boardstudio-renderer -p boardstudio-web-host -p boardstudio-web-ui-shared -p boardstudio-web-case
  cargo clippy --workspace --all-targets -- -D warnings
  python3 scripts/build-web.py --fast --providers-only
  python3 scripts/check.py quick
  python3 scripts/check.py --with-case-live
  ```
- **Done Condition:** All tests (including `run-drag-browser.py` / `--with-case-live` placement apply/cancel flows, `wasm-pack test --headless --chrome renderer`, and new unit tests for `section_z_mm`, `dim_non_selected`, `HighlightSeverity::{Active,Dim}`, `Edit battery` mode, and `CasePlacementToolbarControls`) pass with 0 warnings and clean DCO-signed commit(s) on `feat/placement-slice-dim-toolbar`.
