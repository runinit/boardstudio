# Wave J: Cross-Page UX Speed, Deduplication, Universal 3D Pan & `Top Mount` Shell Fix

**Status:** Execution-ready 3-lane implementation plan (audit baseline: commit `2fce190b6`; no code changes in this document)  
**Builds on:** Wave H (live GPU drag proxies + real-time interference highlighting) and Wave I (parallel CAD worker pool, fast 2.5D flat-sheet preview, `< 16 ms` synchronous draft Case preview, debounced auto-gen, cached `effective_inputs`).  
**Deliverable:** Near-instant tab switches and interactions across all 6 workspaces (**Layout**, **PCB**, **Keymap**, **Keycaps**, **Case**, **Parts**) via high-ROI deduplication (zero over-engineered caching layers), universal 3D Pan across every 3D viewport, exploded-view Z offsets for Wave H live proxies (`M6`), a root-cause fix for the `Top Mount` Choc open-shell CAD bug, and a repeatable Split 42 native + browser benchmark recipe.

---

## 0. Scope, Latency Targets & Permanent Invariants

| Area | Current bottleneck / bug (`2fce190b6`) | Wave J target |
|---|---|---|
| Cross-page 3D & keycap tab switches | Switching to Case/Parts evicts `layout_preview` + destroys parked WebGL2 pool (`ui-shared/src/viewport_3d/sources.rs:150`); `request_keycaps_cad_preview` cold-boots & kills a fresh CAD worker on every call (`runtime/src/runtime/sources.rs:192,218,238`); `preview_pcb` runs twice for the same unflipped board across Layout 3D & Case | Warm WebGL2 pool + 1-slot `layout_preview`, `last_pcb_preview`, and `keycaps_cad_preview` survive intra-project tab switches; warm `keycaps_preview_worker` reused (0 ms warm switches) |
| Workspace clicks & edits (all 6 tabs) | `WorkspaceRouter` re-renders on `durability`/gesture ticks & calls `dom::client_rect()` reflow on every Layout render; `PcbScene` rebuilds `<defs>` footprints on every part/net click; `Keymap ↔ Keycaps` re-runs `resolve_keycaps_preview` + $O(N^2)$ projection + re-projects whole board on every key click; `Parts` re-runs catalog bbox math & double `serde_json::to_string` per render | Zero forced DOM reflows during render, memoized static SVG/catalog layers, $O(N)$ projections, instant `Keymap ↔ Keycaps` switches, zero per-render JSON serialization in Parts |
| Universal 3D Pan | Orbit & Zoom only; no pan in `Renderer`, `RendererPageHost`, or `Viewport3D` | `Renderer::pan(dx, dy)` + `PointerGesture::Pan` (Right-drag w/ `contextmenu` suppression, Middle-drag, `Shift+Left`, `Space+Left`) + compact Orbit/Pan toggle across all 3D viewports |
| `Top Mount` 2×2 Choc open-shell CAD bug | Multi-pass `i_overlay::SingleFloatOverlay` drifts cavity/window wall coordinates by `~7.2e-9 mm` across `ledge_z = 3.5 mm`; `topology::partitions` (`1e-9` vs `1e-10` + exact-bit dedup) splits wall/cap edges asymmetrically | Fixed-grid `two_piece.rs` boolean eliminates coordinate drift + `topology::partitions` hardened for consistent wall/cap splitting; 2×2 Choc `Top Mount` builds a closed oriented shell |
| Case polish (`M6`) & Benchmarking | Wave H live drag proxies stay at `z_explode = 0` in Exploded view; no repeatable cross-workspace timing script | Live proxies carry `explosion_group` and track `exploded_view_offset`; repeatable Split 42 native + browser benchmark recipe |

**Permanent invariants (all lanes must preserve):**
- `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*`, `cad/core`, and `web/crates/runtime`.
- Zero new UI `Closure::wrap`/`.forget()` leaks (use `ui_shared::DomEventListener` for `Space` key/blur tracking).
- `web/crates/ui-shared/src/viewport_3d/` stays strictly downward-only (zero `-> case` deps; zero new Cargo crates or `.wasm`-bloating features).
- `use_warm_3d_scope_lifetime` at `Editor` root remains the sole lifecycle gate releasing warm WebGL2 + projection/preview caches on board/project switch or close.
- No dual caches or over-engineered LRU frameworks — stick to 1-slot identity-checked reuse and narrow Dioxus `use_memo`/child splits.

---

## 1. Evidence-Backed Audit

### 1.1 Cross-Page Speed & Duplicated Work (All 6 Workspaces + Shared Shell)
1. **Warm 3D pool & `layout_preview` evicted on Case/Parts switches (`web/crates/ui-shared/src/viewport_3d/sources.rs:145-156`):** `use_layout_preview_retention`'s `use_drop` schedules a `request_frame` check whenever `LAYOUT_PREVIEW_RETAINERS == 0` (leaving Layout/PCB/Keymap/Keycaps for Case or Parts) and calls `runtime.reconcile_layout_source_request(None)` + `release_warm_3d()`. Because `use_warm_3d_scope_lifetime` (`sources.rs:106-124`) already flushes everything on scope/project change or close, intra-project eviction only causes avoidable `preview_pcb` recomputes and WebGL2 context/shader cold starts on `Layout/Keycaps 3D ↔ Case/Parts`.
2. **Duplicate `preview_pcb` across Layout 3D & Case (`web/crates/runtime/src/runtime/scene_preview.rs:533-562`):** `prepare_layout_preview` and `prepare_native_case_preview` both run synchronous `boardstudio_core::artifact::preview_pcb(request)` even when the accepted board document, contours, target, and model paths are identical (every non-flipped board).
3. **Cold Keycaps CAD worker respawn & zero cross-tab cache (`web/crates/runtime/src/runtime/sources.rs:181-240`, `web/crates/ui-shared/src/viewport_3d/sources.rs:22-82`):** `request_keycaps_cad_preview` closes any existing worker, spawns a fresh `new_cad_worker()` (cold WASM instantiation), builds all keycaps, then immediately calls `worker.close()`. Meanwhile `use_keycaps_cad_preview` keeps `preview` in component-local state and cancels on unmount — so every switch among Layout 3D / PCB 3D / Keymap 3D / Keycaps 3D / Case destroys and regenerates all 42 keycap meshes.
4. **Shell router churn & Layout forced DOM reflow (`web/src/shell/router.rs:102-149`, `web/crates/layout/src/workspace/runtime_providers.rs:250-295`):**
   - `WorkspaceRouter` reads `(physical_setup.projection)()` (`router.rs:123`) solely for `hardware_split` and `hardware_wired` (`router.rs:147-148`), subscribing the entire router root to `durability` (`Saving → Saved` autosave ticks), `has_gesture`, and `is_previewing` (`pcb_physical_setup.rs:146-149`).
   - `use_layout_runtime_providers` calls `dom::client_rect()` (`runtime_providers.rs:279`) — a synchronous browser layout reflow — plus `board_visible_parts` and `layout_canvas_bounds` on **every Layout render** to compute `canvas_center`, which is only ever read at one site (`part_placement.rs:1057`) when part placement begins.
5. **PCB `<defs>` rebuilt on every click (`web/crates/pcb/src/pcb_scene.rs:121-225`):** `PcbScene` regenerates all SVG footprint templates (`serde_json::to_string(params)` + `render_footprint_graphics`) and contour `polygon_points` whenever `selected_ids` or `selected_net` changes.
6. **Keymap & Keycaps redundant fit solve, $O(N^2)$ projection & click re-projection (`web/crates/workspaces/src/keycaps_fit.rs:63-73`, `keycaps_scene.rs:66-120`, `keymap/view.rs:75-107`, `keycaps_workspace.rs:193-199`, `keymap_workspace.rs:176-182`):**
   - `use_keycaps_fit_with_state` unconditionally runs synchronous `runtime.resolve_keycaps_preview` on mount even when shared `FindingNavigator.fit` is already current for the exact `KeycapsFitSource` (`Keymap ↔ Keycaps` switch).
   - Both `keycaps_scene::project` and `keymap::project` do linear `.contains()` on `board.part_ids` and linear `.find()` on `doc.definitions` & `snapshot.scene.transforms` inside the per-part loop; both `on_select_key` handlers re-run full `project(...)` on every click just to check key membership; both canvases recompute contour `polygon_points` on every selection change.
7. **Parts per-render JSON serialization & catalog bbox recompute (`web/crates/parts/src/parts/preview.rs:74-88`, `library_panels.rs:120-166`):** `PartsPreviewPanel` calls `serde_json::to_string(&recipe)` and `serde_json::to_string(definition)` on every render (including 2D/3D or layer toggles); `PartsLibraryPanel` recomputes `catalogue_choices`, filtering, and `entry_spec_meta` (envelope bounding-box math per entry) on every selection/placement render.

### 1.2 Root Cause of `Top Mount` Open-Shell CAD Bug on Small 2×2 Choc Boards
Error observed on a 2×2 Choc board (`plate_top = 3.5 mm`, `Top Mount` preset `seam = 3.0 mm`, `bezel_top_height = 8.0 mm`):
```text
Case body 'top-case': layered exact solid is not a closed oriented shell at edge
  [Point3 [-22.200000007205837, 35.9095745217667, 3.5],
   Point3 [-22.200000007205837, 31.30957449792484, 3.5]]
```
**Two interlocking causes:**
1. **Upstream `i_overlay` float quantization drift (`core/crates/mechanical/src/mechanical/compilers/two_piece.rs:446,542,933-946`):**
   - `z = 3.5` is Choc v1's `d.plate_top = switch_mounting_datum(ChocV1)` (`ledge_z` where `lower-skirt` `[3.0..3.5]` meets `top-bezel` `[3.5..8.0]`), `35.90957452 - 31.30957450 = 4.60000002 mm` is the exact `boss_diameter` (`M2_CLEARANCE 2.2 + 2 * 1.2 = 4.6 mm`) of a `plate_mount`'s `connected_pad`, and `-22.200000007205837` is `7.2e-9 mm` off the exact `1000/mm`-grid left cavity wall `-22.2`.
   - `cavity` starts on the exact `1000/mm` grid (`inset_windows` → `case::offset_polygon`), then passes through `reserve_fastener_material(&mut cavity, closure)` (`two_piece.rs:446`) → `geometry::overlay` (`i_overlay::SingleFloatOverlay`). `window` clones `cavity` and runs `reserve_fastener_material(&mut window, &plate_mount)` (`two_piece.rs:542`) → `SingleFloatOverlay` **again** with a larger union bounding box (because `connected_pad` places a `radius = 2.3 mm` 16-gon centered on the cavity wall, extending `2.3 mm` outside `cavity`). Each `SingleFloatOverlay` call picks a fresh dynamic `FloatPointAdapter` origin/scale, shifting untouched cavity walls by `~1e-9..1e-8 mm` between `lower-skirt` (`cavity`) and `top-bezel` (`window`) — and `clean_unoffset_contours` (`case.rs:258`) preserves those raw drifted floats verbatim.
2. **Downstream asymmetric edge partitioning (`cad/core/src/layered/topology.rs:221-287`):**
   - `contours::POSITION_EPS` is `1e-10`, whereas `topology::partitions()` line 251 splits line segments at any `PartitionPoint` within **`1e-9 * length.sqrt()`** (`10× POSITION_EPS`), skips near-endpoint points (`<= POSITION_EPS`) only against segment endpoints `a`/`b`, and deduplicates `values` by **exact bit equality** (`a.1 == b.1`, line 285).
   - When a drifted vertex from `window` sits near `cavity`'s wall at `z = 3.5`, a long `lower-skirt` wall edge (`A → B`) and the shorter `lower cap` edge (`P1 → P2`, where `P1`/`P2` sit on `A → B`) partition asymmetrically (a near-endpoint point skipped on `P1 → P2` splits `A → B`, or a `<= 1e-9` off-line point kinks one edge). `Cache::edge` hashes exact `f64::to_bits()`, assigning distinct edge indices to the wall and cap so `brep::Region::new` (`brep.rs:170`) fails closed with `"layered exact solid is not a closed oriented shell"`.

---

## 2. Technical Design

### 2.1 Universal 3D Viewport Pan & Exploded Live Proxies (`M6`)
- **Pure pan math (`renderer/src/math.rs`):** Compute `up = camera_up_for_angles(yaw, pitch)` and `right = (-direction) × up = [-yaw.sin(), yaw.cos(), 0.0]` (matching 2D SVG `+X` right / `+Y` up in top-down view `yaw = -π/2, pitch ≈ π/2`). Scale by `units_per_px = 2.0 * distance.max(0.1) * (fov_y_degrees.clamp(1.0, 120.0) * 0.5).to_radians().tan() / viewport_height.max(1.0)` and return `(-delta_x * units_per_px) * right + (delta_y * units_per_px) * up` (grab-drag sign convention).
- **Renderer API (`renderer/src/wasm.rs`):** Add `#[wasm_bindgen(js_name = pan)] pub fn pan(&mut self, delta_x: f32, delta_y: f32)`: ignore non-finite deltas, add `camera_pan_delta(..., self.height as f32, delta_x, delta_y)` to `self.target`, clamp `(self.target - self.bounds_center)` magnitude to `self.bounds_radius.max(1.0) * 50.0`, set `self.camera_placed = true`, and call `self.update_camera()` (moves both eye and target and expands `near`/`far` automatically; `fit()` and `view("top"|"bottom"|"isometric")` already reset `self.target = self.bounds_center`).
- **Host bridge (`web/crates/host/src/renderer_host/{web,inert}.rs`):** Add `pub fn pan(&self, dx_css: f64, dy_css: f64) -> Result<(), String>`. On web, scale `(dx_css, dy_css)` by `canvas.height() as f64 / css_height.max(1.0)` so cursor-to-world tracking is exact 1:1 across 1×/1.5×/2× DPR, then call `self.update("pan", &[dx_dev.into(), dy_dev.into()])`.
- **Interaction & Controls (`web/crates/ui-shared/src/viewport_3d/{camera.rs, host/{interaction,canvas,controls}.rs}`):**
  - Track `space_held: Rc<Cell<bool>>` via RAII `ui_shared::DomEventListener` on `window` (`keydown`, `keyup`, `blur`), ignoring `Space` when focus is inside `INPUT`/`TEXTAREA`/`SELECT`/`[contenteditable]`.
  - Gesture routing in `ViewportInteraction::down`:
    1. `MouseButton::Auxiliary` (Middle) or `MouseButton::Secondary` (Right) → `PointerGesture::Pan` (never picks/drags handles; right-drag sets a `suppress_context_menu` flag once `crossed_drag_threshold` is met, and `oncontextmenu` suppresses the native menu when right-drag is active or just moved).
    2. `MouseButton::Primary` + (`event.modifiers().shift()` || `space_held.get()` || `drag_tool == CameraDragTool::Pan`) → `PointerGesture::Pan` (unmoved Primary click in `Pan` tool mode still emits pick/empty click like `Orbit`; dragging calls `host.pan(dx, dy)` and bumps `morph_token` + `camera_revision`).
    3. Otherwise existing handle pick → `PointerGesture::Handle` or `PointerGesture::Orbit`.
  - **Universal Orbit/Pan toggle (`controls.rs`):** Because Case (`case_viewport.rs:557`), Layout/PCB/Keymap/Keycaps 3D (`assembly_viewer.rs:776`), and Parts stage (`parts/preview.rs:499`) all pass `hide_inline_toolbar: true`, mount a compact floating 2-button `ToggleGroup` (`Orbit` / `Pan`, using `ui_shared::ui::toggle_group::{ToggleGroup, ToggleItem}` + `Tooltip` + `viewer_control_icon`) inside `.viewport-3d-canvas-wrap` (`absolute bottom-3 right-3 z-[3]`) so it is visible in **all 6 workspaces** without cluttering any stage toolbar.
- **Exploded-view live proxies (`M6`):**
  - Tag `mesh.explosion_group` in `web/crates/case/src/case_live_preview.rs`: `"lower-gasket"` for `gasket_proxy_id`, `"upper-gasket"` for `gasket_upper_proxy_id`, and the proxied body's `explosion_group` (`"bottom-shell"` / `"top-shell"`) for `mount_proxy_id`. `host/renderer_host/web.rs:444` already serializes `explosionGroup` via `mesh_entry_to_js`.
  - Deserialize `explosion_group: Option<String>` on `LiveProxyInput` (`renderer/src/wasm.rs:190`), retain `mechanical_stack: Vec<StackLayerInput>` on `BuiltScene`/`Renderer`, compute `object.explode = body_explode_offset(&self.mechanical_stack, &id, explosion_group.as_deref())` in `build_live_proxies`, and refresh `old.explode = object.explode` on cache hit in `replace_proxies`. `sync_transform` (`render.rs:642`) then lifts proxies automatically in Exploded view.

```rust
// renderer/src/math.rs & renderer/src/wasm.rs
pub(crate) fn camera_pan_delta(
    yaw: f32, pitch: f32, distance: f32, fov_y_degrees: f32,
    viewport_height: f32, delta_x: f32, delta_y: f32,
) -> [f32; 3];

#[wasm_bindgen(js_name = pan)]
pub fn pan(&mut self, delta_x: f32, delta_y: f32);

// web/crates/ui-shared/src/viewport_3d/camera.rs
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraDragTool { #[default] Orbit, Pan }
```

### 2.2 Cross-Page Runtime Preview Deduplication & `Top Mount` Fix
- **Warm 3D + 1-slot preview reuse (`web/crates/runtime/src/runtime/{state,sources,scene_preview,layout_preview}.rs`, `web/crates/ui-shared/src/viewport_3d/sources.rs`):**
  - **Keycaps worker & 1-slot cache:** Replace ephemeral `keycaps_preview_worker` close-after-every-call with a scope-keyed warm worker slot (`RefCell<Option<(Scope, Rc<CadWorker>)>>`, closed only on scope change, transport error, or `close_all`, matching `model_worker`), plus a 1-slot `keycaps_cad_preview: RefCell<Option<(KeycapsPreviewInput, Rc<KeycapsCadPreview>)>>` in `PreviewState` (cleared on scope change/close). `Runtime::cached_keycaps_cad_preview(&self, input: &KeycapsPreviewInput) -> Option<Rc<KeycapsCadPreview>>` returns instant hits; `use_keycaps_cad_preview` initializes from cache synchronously and only cancels an in-flight job on unmount (never closing the warm worker or dropping a completed cache entry).
  - **Keep `layout_preview` & warm 3D pool across intra-project tab switches:** Remove `reconcile_layout_source_request(None)` and `release_warm_3d()` from `use_layout_preview_retention`'s `use_drop` (`ui-shared/src/viewport_3d/sources.rs:150-155`) — `use_warm_3d_scope_lifetime` at `Editor` root remains the sole owner of board/project switch & close eviction.
  - **1-slot `preview_pcb` dedup:** Cache the single latest `(PrepareExportRequest, PcbPreview)` (comparing `(expected_revision, target, document, contours, model_paths)` — `PrepareExportRequest` already derives `PartialEq` at `mechanical.rs:486`, ignoring only `snapshot_token` so Layout & Case tokens hit!) inside `PreviewState::last_pcb_preview` (cleared on scope change/close). Both `prepare_layout_preview` and `prepare_native_case_preview` hit it transparently inside `run_preview_pipeline`, cutting duplicate `preview_pcb` runs to 1 per board revision.
- **`Top Mount` open-shell CAD fix (`core/crates/kernel/src/geometry.rs`, `core/crates/mechanical/src/mechanical/compilers/two_piece.rs`, `cad/core/src/layered/topology.rs`):**
  - Expose `pub fn overlay_fixed_scale(subject: &impl ShapeResource<[f64; 2]>, clip: &impl ShapeResource<[f64; 2]>, rule: BooleanOverlayRule) -> Vec<Vec<Vec<[f64; 2]>>>` in `core/crates/kernel/src/geometry.rs` running `i_overlay`'s fixed-scale integer overlay at `SCALE = 1_000.0` (matching `case.rs` and `miter_offset_path`, while leaving existing `overlay()` untouched so pinned outline/clearance hashes remain byte-identical).
  - In `two_piece.rs`: route `difference`, `reserve_fastener_material`, and `blocker_windows` through `overlay_fixed_scale` so `cavity` (`lower-skirt`) and `window` (`top-bezel`) remain locked to the exact `1000/mm` grid with **zero** float drift across `ledge_z`.
  - In `cad/core/src/layered/topology.rs`: harden `partitions()` by (1) preferring `same_source` points and tightening non-`same_source` collinearity from `1e-9` to `contours::POSITION_EPS` (`1e-10`), and (2) deduplicating sorted interior partition points within `contours::POSITION_EPS` (preferring exact endpoints `t == 0 || t == 1` and `same_source` junctions) so long wall edges and shorter cap sub-edges always produce identical split vertices.

```rust
// core/crates/kernel/src/geometry.rs
pub fn overlay_fixed_scale(
    subject: &impl ShapeResource<[f64; 2]>,
    clip: &impl ShapeResource<[f64; 2]>,
    rule: BooleanOverlayRule,
) -> Vec<Vec<Vec<[f64; 2]>>>;

// web/crates/runtime/src/runtime/sources.rs
impl Runtime {
    pub fn cached_keycaps_cad_preview(
        &self,
        input: &KeycapsPreviewInput,
    ) -> Option<Rc<KeycapsCadPreview>>;
}
```

### 2.3 Cross-Page UI Speed & Deduplication (Layout, PCB, Keymap, Keycaps, Parts)
- **Shared shell & Layout (`web/src/shell/router.rs`, `web/crates/layout/src/workspace/runtime_providers.rs`, `web/crates/layout/src/part_placement.rs`):**
  - Derive `(hardware_split, hardware_wired)` in `WorkspaceRouter` via a narrow `use_memo` reading only `store.document` instead of `(physical_setup.projection)()`, eliminating router re-renders on autosave `durability` ticks and drag gesture start/end.
  - Change `PartPlacementHost.canvas_center` from eager `Vec2` to lazy `Rc<dyn Fn() -> Vec2>` invoked only at `part_placement.rs:1057`, removing synchronous `dom::client_rect()` reflow + `board_visible_parts` / `layout_canvas_bounds` scans from every Layout render.
- **PCB (`web/crates/pcb/src/pcb_scene.rs`):** Extract memoized `PcbFootprintDefsAndOutline` keyed on `(snapshot.token, revision, document, scope, hidden_layers)` so part clicks and net highlights skip `<defs>` footprint SVG generation and contour `polygon_points`.
- **Keymap & Keycaps (`web/crates/workspaces/src/{keycaps_fit,keycaps_scene,keycaps_workspace,keymap_workspace}.rs`, `keymap/{view,canvas}.rs`):**
  - Short-circuit `use_keycaps_fit_with_state` when `retry_gen == 0` and `state.peek()` already holds a current `accepted` result for the identical `KeycapsFitSource` (matching `SharedPcbWiring`'s `already_current` guard).
  - Pre-index `board.part_ids` (`HashSet`), `doc.definitions` (`HashMap`), and `snapshot.scene.transforms` (`HashMap`) in `keycaps_scene::project` and `keymap::project` ($O(N)$ instead of $O(N^2)$).
  - Replace full-board `project(...)` calls inside `on_select_key` (`keycaps_workspace.rs:193-199`, `keymap_workspace.rs:176-182`) with direct $O(1)$ board-part + `is_supported_key` checks.
  - Split static board outline polygons into memoized child components in `KeycapsCanvas` and `KeymapCanvas`.
- **Parts (`web/crates/parts/src/parts/{library_panels,preview}.rs`):**
  - Memoize filtered/grouped catalog entries + precomputed `entry_spec_meta` in `PartsLibraryPanel` via `use_memo` keyed on `(entries_ptr, active_category, search)`.
  - Memoize `PreviewInput` in `PartsPreviewPanel` via `use_memo` keyed on `(scope, snapshot_token, definition_ptr, recipe_identity, recipe, selection_generation)` so 2D/3D or layer toggles never re-run `serde_json::to_string`.

### 2.4 Repeatable Split 42 Benchmark Recipe
- **Native benchmark (`core/crates/engine/tests/workspace_perf_bench.rs`, `#[ignore]`):** Opens a Split 42 fixture (`42` switches, dual halves, MCU, OLED, battery), warms once, then prints median/p95 ms over `N=10` iterations for: `preview_pcb`, `resolve_mechanical`, `resolve_keycaps`, `resolve_electrical`, and `Top Mount` 2×2 Choc `resolve + case::prepare`. Run via:
  `cargo test --release -p boardstudio-core-engine --test workspace_perf_bench -- --ignored --nocapture`
- **Browser timing script (`scripts/bench-workspaces.py`):** Reuses `browser_tools.WebDriverSession` + `serve-web` handler (mirroring `scripts/run-drag-browser.py`, under `flock ~/.cache/tmp/boardstudio-build.lock` + isolated `TemporaryDirectory` `TMPDIR`). Opens **Split 42**, measures `performance.now()` + `requestAnimationFrame` paint latency across:
  1. Full 6-tab cold + warm cycle: `Layout → PCB → Keymap → Keycaps → Case → Parts → Layout`.
  2. 3D toggle + tab roundtrip: `Layout 3D → Case → Layout 3D → Keycaps 3D` (verifying warm cache/worker reuse).
  3. Intra-workspace interaction latency: PCB net click, Keymap/Keycaps key click, Layout 3D Right-drag Pan (`dataset.sceneSubmissions` stays flat while camera target shifts).
  Prints a compact JSON + Markdown table for before/after comparison.

---

## 3. Multi-Lane Parallel Execution Plan (3 Strictly Disjoint Lanes — GPT-6.2 Sol `high`)

All three lanes have **zero overlapping files** and **zero post-merge glue**, so all three execute concurrently in isolated git worktrees and merge in any order.

| Lane | Scope | Exclusive File Ownership | Model / Effort |
|---|---|---|---|
| **J1** | Universal 3D Pan (`renderer` + `host` + `ui-shared::viewport_3d`) + Exploded-view Z offset for Wave H live proxies (`M6`) | `renderer/src/math.rs`, `renderer/src/wasm.rs`, `renderer/src/wasm/scene.rs`, `renderer/src/wasm/render.rs`, `renderer/src/wasm/live_preview_tests.rs`, `web/crates/host/src/renderer_host/web.rs`, `web/crates/host/src/renderer_host/inert.rs`, `web/crates/ui-shared/src/viewport_3d/camera.rs`, `web/crates/ui-shared/src/viewport_3d/host/interaction.rs`, `web/crates/ui-shared/src/viewport_3d/host/canvas.rs`, `web/crates/ui-shared/src/viewport_3d/host/controls.rs`, `web/crates/case/src/case_live_preview.rs` | GPT-6.2 Sol (`high`) |
| **J2** | Cross-page runtime preview/worker dedup (`keycaps_preview_worker`, `layout_preview` retention, `last_pcb_preview`), `Top Mount` 2×2 Choc open-shell CAD fix, Split 42 native + browser benchmark recipe | `web/crates/runtime/src/runtime/state.rs`, `web/crates/runtime/src/runtime/sources.rs`, `web/crates/runtime/src/runtime/scene_preview.rs`, `web/crates/runtime/src/runtime/layout_preview.rs`, `web/crates/ui-shared/src/viewport_3d/sources.rs`, `core/crates/kernel/src/geometry.rs`, `core/crates/mechanical/src/mechanical/compilers/two_piece.rs`, `cad/core/src/layered/topology.rs`, `cad/core/src/layered/tests.rs`, `core/crates/engine/tests/workspace_perf_bench.rs` *(new)*, `scripts/bench-workspaces.py` *(new)* | GPT-6.2 Sol (`high`) |
| **J3** | Cross-page UI speed & dedup across Layout, PCB, Keymap, Keycaps, Parts, and `WorkspaceRouter` | `web/src/shell/router.rs`, `web/crates/layout/src/workspace/runtime_providers.rs`, `web/crates/layout/src/part_placement.rs`, `web/crates/pcb/src/pcb_scene.rs`, `web/crates/workspaces/src/keycaps_fit.rs`, `web/crates/workspaces/src/keycaps_scene.rs`, `web/crates/workspaces/src/keycaps_workspace.rs`, `web/crates/workspaces/src/keymap/view.rs`, `web/crates/workspaces/src/keymap/canvas.rs`, `web/crates/workspaces/src/keymap_workspace.rs`, `web/crates/parts/src/parts/library_panels.rs`, `web/crates/parts/src/parts/preview.rs` | GPT-6.2 Sol (`high`) |

---

## 4. Per-Lane Acceptance Tests & Verification

Follow `CODING_STANDARDS.md`: native-first `#[test]`s, table-driven where ≥ 3 cases, no wall-clock timing assertions in unit tests, surgical `rustfmt <files>` on modified `cad/` files.

### Lane J1 — 3D Pan & Exploded Proxies (`cargo nextest run -p boardstudio-renderer -p boardstudio-web-host -p boardstudio-web-ui-shared -p boardstudio-web-case` + `cargo check -p boardstudio-renderer --target wasm32-unknown-unknown`)
1. **Pan math oracle (`renderer/src/math.rs`):** Table-driven tests across Top (`yaw=-π/2, pitch=1.56`), Bottom, Isometric, and rotated yaw angles verifying right/up orthogonality to view ray, exact sign convention (`+dx` → `-right`, `+dy` → `+up`), exact linear scaling with `distance`, `tan(fov/2)`, and `1/viewport_height`, and non-finite input rejection.
2. **Exploded live proxies (`renderer/src/wasm/live_preview_tests.rs`, `web/crates/case/src/case_live_preview.rs`):**
   - `case_live_preview`: assert lower gasket proxy carries `Some("lower-gasket")`, upper gasket proxy carries `Some("upper-gasket")`, and bottom/top mount proxies carry their proxied body's `explosion_group`.
   - `renderer`: assert proxies with `explosionGroup` receive matching `exploded_view_offset` Z lift in `"exploded"` view (`0.0` in `"assembled"`), updating live with `explodeAmount`.
3. **Pan gesture routing & `contextmenu` suppression (`web/crates/ui-shared/src/viewport_3d/host/interaction.rs`):** Table-driven tests covering Middle-drag, Right-drag (moved suppresses `contextmenu`; unmoved leaves default menu), `Shift+Left-drag`, `Space+Left-drag`, `CameraDragTool::Pan` (drag pans, unmoved Primary click picks), and `Orbit` tool preservation (handles still win on unmodified Primary).

### Lane J2 — Runtime Dedup, `Top Mount` Fix & Benchmarks (`cargo nextest run -p boardstudio-core-kernel -p boardstudio-core-mechanical -p boardstudio-web-runtime -p boardstudio-web-ui-shared` + `cargo nextest run --manifest-path cad/Cargo.toml -p boardstudio-cad`)
1. **Keycaps warm worker & cache reuse (`web/crates/runtime/src/runtime/sources.rs`):** Verify two identical `request_keycaps_cad_preview` calls for the same snapshot execute only 1 worker job (2nd hits cache immediately), a second differing input reuses the same warm worker instance instead of spawning a new one, and scope change/close terminates the worker and evicts the cache.
2. **Cross-workspace `preview_pcb` dedup (`web/crates/runtime/src/runtime/scene_preview.rs`):** Verify `prepare_layout_preview` followed by `prepare_native_case_preview` on the same unflipped board reuses the cached `PcbPreview` and invalidates cleanly on document revision change or flipped instance.
3. **2×2 Choc `Top Mount` regression (`core/crates/mechanical/src/mechanical/compilers/two_piece.rs` + `cad/core/src/layered/topology.rs` & `tests.rs`):**
   - Mechanical test: build a 2×2 Choc v1 board (`plate_top = 3.5 mm`) with `Top Mount` preset (`seam = 3.0, bezel_top_height = 8.0`), assert `lower-skirt` and `top-bezel` untouched cavity wall coordinates are bit-identical (`0.0` drift) and `case::prepare` succeeds.
   - CAD core tests: (a) `PreparedCaseIR` replicating the 2×2 Choc `Top Mount` `top-case` (`lower-skirt` `3.0..3.5`, `top-bezel` `3.5..8.0` with `4.6 mm` bearing pad ledge, `blind-boss`, and `seat` cylinders) builds a closed oriented shell via `build_case`; (b) `topology::partitions` consistency test verifying a long edge `A→B` and sub-edge `P1→P2` produce identical split edges even with a near-`POSITION_EPS` duplicate point in `PartitionIndex`.
4. **Benchmark smoke check:** Run `cargo test --release -p boardstudio-core-engine --test workspace_perf_bench -- --ignored --nocapture` and `python3 -m py_compile scripts/bench-workspaces.py`.

### Lane J3 — Cross-Page UI Speed (`cargo nextest run -p boardstudio-web-layout -p boardstudio-web-pcb -p boardstudio-web-workspaces -p boardstudio-web-parts -p boardstudio-web`)
1. **Keycaps fit skip-when-current (`web/crates/workspaces/src/keycaps_fit.rs`):** Counting `KeycapsPreviewResolver` fake verifies remounting `use_keycaps_fit_with_state` with an already-current shared `Signal<Option<KeycapsFitState>>` invokes `resolve_keycaps_preview` **0** extra times, while Retry or snapshot token advance re-resolves once.
2. **Projection parity & $O(N)$ indexing (`keycaps_scene.rs`, `keymap/view.rs`):** Verify projected keys, poses, legends, colors, and click selection behave identically on multi-matrix/split boards.
3. **Lazy `canvas_center` (`web/crates/layout/src/part_placement.rs`):** Verify `canvas_center` closure is not invoked during idle Layout renders and returns exact world center when part placement starts.
4. **Parts & PCB memoization (`pcb_scene.rs`, `library_panels.rs`, `preview.rs`):** Existing `PcbScene` selection/net-highlight tests, `PartsLibraryPanel` search/category/selection tests, and `PartsPreviewPanel` 2D/3D toggle tests remain 100% green.

---

## 5. Merge Sequence & End-to-End Verification

1. **Per-lane checks (in isolated worktrees):** Each lane runs ONLY its targeted `cargo nextest` / `cargo check` commands above (no full `check.py` inside parallel worktrees to avoid starving `~/.cache/tmp/boardstudio-build.lock`). Lane J2 formats modified `cad/` files surgically with `rustfmt <files>`.
2. **Coordinator merge & hygiene:** Merge J1 → J2 → J3, `git worktree remove` each merged worktree, then run `python3 scripts/check.py repo tooling` and `python3 scripts/check.py quick`.
3. **Packaged browser verification** (under `flock ~/.cache/tmp/boardstudio-build.lock` + isolated `TMPDIR`):
   - **Benchmark run:** Execute `python3 scripts/bench-workspaces.py` on Split 42 and record before/after cold + warm tab-switch and interaction numbers.
   - **Universal 3D Pan check:** On Case, Layout 3D, PCB 3D, Keycaps 3D, and Parts 3D: verify Right-drag (no context menu), Middle-drag, `Shift+Left-drag`, `Space+Left-drag`, and the floating Orbit/Pan toggle all pan smoothly, `Fit` re-centers, and `dataset.sceneSubmissions` stays flat during pan.
   - **`Top Mount` 2×2 Choc check:** Open/create a 2×2 Choc board, apply the `Top Mount` preset, and verify exact Case CAD builds with zero `is not a closed oriented shell` error.
   - **Exploded live proxies (`M6`):** Switch Case to Exploded view, drag a gasket support & mount handle, and verify live proxies track the exploded Z layer while `dataset.sceneSubmissions` stays flat.
4. **Final release & size gate:** Run `python3 scripts/check.py` (verifying `release` `.wasm` size budget and `wasm32-unknown-unknown` feature unification).

---

## 6. Risks & Mitigations

| Risk | Likelihood | Mitigation |
|---|---|---|
| `Space` pan listener in 3D conflicts with text inputs or leaks closures on unmount | Medium | Use RAII `ui_shared::DomEventListener` (dropped automatically on unmount); ignore `Space` when focus is in `INPUT`/`TEXTAREA`/`SELECT`/`[contenteditable]`; clear `space_held` on `window` `blur`. |
| Right-click `contextmenu` suppression blocks accessibility or sticks across clicks | Low | Suppress `contextmenu` only while a right-button `PointerGesture::Pan` is active or crossed drag threshold on the immediately preceding pointerup, clearing the one-shot flag inside `context_menu` and on next `pointerdown`. |
| Changing `geometry::overlay` breaks pinned outline/clearance float hashes | High if modified directly | Leave `geometry::overlay` untouched; add a dedicated `geometry::overlay_fixed_scale` (`SCALE = 1_000.0`) used only by `two_piece.rs` enclosure booleans. |
| Retaining `layout_preview` / `keycaps_cad_preview` across tab switches leaks memory across projects | Low | Keep strictly 1-slot caches cleared unconditionally by `PreviewState::on_session_refresh` and `use_warm_3d_scope_lifetime` on board/project switch or close. |
| `last_pcb_preview` serves canonical PCB preview for a flipped split Case half | Medium if under-keyed | Key `last_pcb_preview` on `(expected_revision, target, document, contours, model_paths)` — flipped instances carry reflected `document` + `contours`, guaranteeing automatic cache miss. |
| Tightening `topology::partitions` collinearity breaks near-collinear angled T-junctions | Low | Run full `cad/core` suite including `angled_wall_partitions_accept_a_near_collinear_t_junction_only_within_budget` (`4.4e-16` ULP jitter passes well inside `POSITION_EPS = 1e-10`). |
