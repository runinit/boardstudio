# Wave K: Case & Cross-Page Speed, Content-Fingerprint Caching, Review-Tail Cleanup & God-File Modularization

**Status:** Execution-ready 3-lane implementation plan (audit baseline: commit `64b914dfb`; no code changes in this document)  
**Builds on:** Wave H (live GPU drag proxies + real-time interference highlighting), Wave I (parallel CAD worker pool, fast 2.5D flat-sheet preview, `< 16 ms` synchronous draft Case preview, debounced auto-gen), and Wave J (warm 3D pool retention, 1-slot `preview_pcb` & `keycaps_cad_preview` reuse, universal 3D Pan, `Top Mount` fixed-scale overlay fix, repeatable Split 42 benchmark).  
**Deliverable:** Eliminate remaining Split 42 tab-switch & click latency bottlenecks (`Keycaps → Case`, `Layout 3D → Case`, `Keymap key click`, cold `Layout → PCB`, cold `Case → Parts`), stop Case-only mechanical edits from re-triggering PCB/keycap sub-scenes (`4 → ≤2` `setScene` calls after gasket drag release), close all CAD/Core/Runtime/Contracts review-tail correctness items, accelerate 3D live-preview triangulation + narrow-neck `inset_ring` rejection, and modularize the 5 largest remaining God-files (`13,083` LOC across Case, Layout, and Mechanical) with zero behavior change.

---

## 0. Scope, Latency Targets & Permanent Invariants

| Area | Audited baseline (`64b914dfb`, `.evidence/wave-j-browser-bench.log`) | Wave K target |
|---|---|---|
| `Keycaps → Case` (cold / warm) & `Layout 3D → Case` | `2,948.5 ms` cold / `956.5 ms` warm; `Layout 3D → Case` `2,329.7 ms` (`2` scene submissions). Eagerly mounts 13 collapsed `DisclosureCard`s, runs `pair_projection_cached`/`pair_link_options_cached` (`CoreEngine::open` + `commit_edit` on both halves) while `"Linked halves"` is collapsed, and skips `WARM_PROJECTION_CACHE` (`host/scene.rs:394`) | `< 450 ms` cold first paint / `< 200 ms` warm (`WARM_PROJECTION_CACHE` hit + lazy `DisclosureCard` + lazy pair review) |
| Case-only mechanical edit (gasket drag release) | `4` `setScene` calls: `on_session_refresh` (`state.rs:337-350`) evicts `native_case_preview`, `cached_keycaps_cad_preview`, and `last_pcb_preview` on every `document.revision` bump; `CaseKeycapsSource` & `native_case_preview_key` key on `(token, revision)` | `≤ 2` `setScene` calls (draft Case scene + exact `CadScene`); `0` redundant `preview_pcb`, `deliver_native_case_models`, or `keycaps_preview` worker runs |
| `Keymap key click` | `162.4 ms` vs `Keycaps key click` `26.6 ms`. Clicking a key re-renders all of `KeymapWorkspaceBody`, recomputes `zmk_board_layer_preview`, diffs all 42 `<g><rect><text>` SVG keys, and mounts a 115-option `Combobox` (`KEYCODE_CHOICES`) eagerly | `< 30 ms` (matching/beating Keycaps): memoized per-key tiles, memoized ZMK preview, selection-scoped leaves, and 1-option-when-closed `Combobox` |
| `WorkspaceRouter` autosave churn | Background `Saving → Saved` ticks dirty `store.durability`, which is still subscribed in `WorkspaceRouter` via `use_matrix_placement` (`matrix_setup.rs:225`), `use_creation_source` (`matrix_preparation.rs:91`), and `use_part_placement` (`part_placement.rs:591`) | `0` `WorkspaceRouter` re-renders on `Saving → Saved` transitions (pinned by native `VirtualDom` test) |
| Cold `Layout → PCB` & cold `Case → Parts` | Cold `Layout → PCB` `862.1 ms` (vs `107.8 ms` warm — synchronous `resolve_electrical_preview` blocks frame 1); cold `Case → Parts` `393.8 ms` (vs `161.3 ms` warm — full catalog row DOM mounted in one frame) | Cold `Layout → PCB` `< 250 ms` first paint (1-frame paint yield on cold electrical solve); cold `Case → Parts` `< 200 ms` first paint (progressive catalog row mount) |
| CAD / Core / Live Preview / Contracts review-tail | `cache::lookup(None)` ignores `model.is_some()`; `AnalyzeGeneratedBody` clones full N-body IR per body; `preview_flat_sheet_mesh` `Extrude` fails instead of falling back on profile error; $O(n^3)$ ear-clipper; `inset_ring` misses narrow-neck self-intersections; `two_piece.rs` still has raw `overlay()` calls & silent empty `Vec` on `overlay_fixed_scale` errors; `support_owner.rs` lacks `area2_sign`/subnormal tests | All 6 correctness/perf items closed with targeted unit/parity tests; 512-vertex concave outline ear-clip `< 16 ms` (`< 2 ms` typical) |
| God-file modularization (`13,083` LOC total) | `mechanical_settings.rs` (`1,944`), `layout/workspace/scene.rs` (`2,467`), `gasket/internal.rs` (`3,556`), `live_interference.rs` (`2,654`), `compilers/sculpting.rs` (`2,462`) | Split into cohesive submodules (`≤ ~700` prod LOC per file), zero behavior change, all public APIs, DOM IDs, and E2E selectors preserved |

**Permanent invariants (every lane must enforce):**
- `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` stays green across `core/crates/*` and `web/crates/runtime`.
- Zero new UI `Closure::wrap`/`.forget()` leaks (use `ui_shared::DomEventListener`).
- Never read a `ReactiveSlot` inside the component that provides it.
- `web/crates/ui-shared/src/viewport_3d/` stays strictly downward-only (zero `-> case` deps, zero upward `-> workbench` imports).
- Preserve every DOM ID, `aria-label`, `data-case-finding`, `data-case-viewer-canvas`, `data-scene-submissions`, and E2E/benchmark selector (including `[class~="[&>rect]:fill-selected"]` on Keymap keys).
- Format modified `cad/` files surgically with `rustfmt <files>` (never `cd cad && cargo fmt --all`).
- Zero new Cargo crates; zero wrapper layers or duplicate caches.

---

## 1. Evidence-Backed Audit (`64b914dfb`)

### 1.1 Case Tab Latency & 4-`setScene` Churn
1. **Why Case-only mechanical edits fire 4 `setScene` calls after gasket drag release:**
   - `PreviewState::on_session_refresh` (`web/crates/runtime/src/runtime/state.rs:337-361`) treats any `snapshot_changed` (`document.revision` / `SnapshotToken` advance) as total invalidation:
     - Lines `337-346`: `native_case_preview.is_stale(...)` calls `cancel_native_case_preview(workers)` whenever `owner.snapshot_token` changes, discarding the unchanged `PcbPreview` and `native_model_delivery` STEP/WRL meshes.
     - Lines `347-350`: unconditionally calls `workers.cancel_keycaps_preview()`, `cached_keycaps_cad_preview.borrow_mut().take()`, and `last_pcb_preview.borrow_mut().take()`.
   - `CasePanel` (`web/crates/case/src/cad_presentation.rs:591-594`) passes `runtime.native_case_preview_key()` (`scene_preview.rs:78-86`, returning `(scope, token, revision)`), so `use_native_case_preview` (`case_preview_lifecycle.rs:50-70`) cancels and re-runs `prepare_native_case_preview` + `deliver_native_case_models` on every mechanical edit.
   - `use_case_keycaps` (`web/crates/case/src/case_viewport.rs:94-180`) keys `CaseKeycapsSource` and `KeycapsPreviewInput` (`runtime/src/runtime.rs:112-117`) on `(token, revision)`. `use_keycaps_cad_preview` (`ui-shared/src/viewport_3d/sources.rs:30-52`) clears `preview.set(None)` and re-dispatches to the keycaps worker on every revision change, while `append_keycap_bodies` (`viewport_3d/host/scene.rs:468-473`) and `Viewport3D`'s `current_source` (`viewport_3d/host.rs:403-412`) reject any `KeycapsCadPreview` whose `(token, revision)` differs from the new snapshot.
   - Result on a single gasket drag release: **(1)** draft Case scene without PCB/keycaps → **(2)** `native_case_preview` PCB arrives → **(3)** `deliver_native_case_models` / `keycaps_preview` arrives → **(4)** exact `CadScene` arrives (`4` `setScene` uploads).
2. **Why Split 42 `Keycaps → Case` is `2,948 ms` cold / `956 ms` warm and `Layout 3D → Case` is `2,330 ms`:**
   - **Eager mount of 13 collapsed `DisclosureCard`s (`web/crates/ui-shared/src/inspector_primitives.rs:282-310`):** `DisclosureCard` always mounts `<div class="od-disc-body">{children}</div>` even when `default_open: false`. In `CaseWorkspace` (`workspace.rs:270`) and `MechanicalSettingsBody` (`mechanical_settings.rs:1450, 1476, 1599, 1614, 1664, 1741, 1765, 1827, 1846`, plus `attachments.rs:212`, `exterior_profile.rs:81`, `part_mounting.rs:118`), all 13 collapsed panels mount hundreds of `NumericField`/`SelectField`/`ToggleField`/SVG components, hooks, and DOM nodes synchronously on tab mount.
   - **Eager mirror-pair projection while `"Linked halves"` is collapsed (`web/crates/case/src/mechanical_settings.rs:574-622`):** On Split 42 (`scope.instance_id.is_some()`), once `resolution_settled` is true (immediately on warm mount!), `use_mechanical_settings` synchronously runs `pair_projection_cached` and `pair_link_options_cached` (`mechanical_pair.rs:207-419`), which runs `CoreEngine::open` + `CoreEngine::commit_edit` + `effective_inputs` on **both halves** + SHA-256 `reviewed_fingerprint` — even though `pair_features`/`pair_link_options` are only rendered inside the collapsed `"Linked halves"` `DisclosureCard` (only `pair_counterpart` is needed outside, which is an $O(1)$ slice scan over `hardware.pairs`).
   - **No warm 3D projection cache for Case (`web/crates/ui-shared/src/viewport_3d/host/scene.rs:394`):** `warm_scene_key` returns `None` for `ViewportSource::Case(_)`, so every warm return to Case (`Keycaps → Case` warm `956 ms`) re-runs `project_source` (JSON serialization + mesh cloning) and re-uploads the full scene via synchronous `setScene` on `onmounted`.
   - **Cold `Layout 3D → Case` (`2,330 ms`, `sceneSubmissions: 2`):** Cherry profile selection in `bench-workspaces.py:170-172` advances `revision`, so entering Case triggers cold `resolved_mechanical_cached` + `build_draft_case_scene` (which runs naive $O(n^3)$ `triangulate_simple_polygon` on Split 42's rounded gasket-tab contours) + cold `prepare_native_case_preview` + keycap worker rebuild (because Layout used canonical `instance_id: None` while Case uses `Some("left")`) → `2` `setScene` submissions.
3. **Dead `attempted_other_owner` cancel branch (`web/crates/case/src/cad_presentation.rs:754-760`):**
   - `Session` (`application/src/session/mod.rs:542, 624`, `persistence.rs:155`) synchronously cancels any active generation and resets `model.generation = GenerationStatus::Idle` on every commit, undo/redo, and navigation. Therefore, whenever `owner` changes (`state.attempted_other_owner(&owner)`), `generation_busy` is already `false`, making lines `754-760` and `AutomaticCaseGeneration::attempted_other_owner` (`case_generation_lifecycle.rs:371`) dead code.
4. **Keycap worker cancel-while-starting race (`web/crates/runtime/src/runtime/state.rs:202-208`, `sources.rs:202-218`, `worker-host/src/cad_worker.rs:321`):**
   - `request_keycaps_cad_preview` calls `begin_keycaps_preview()` (`active_keycaps_preview = Some(gen)`), creates/fetches `worker`, then calls `worker.request_keycaps_preview(...).await`, which first suspends on `self.ready().await?` (`cad_worker.rs:321`).
   - If `cancel_keycaps_preview()` runs while the worker is still starting (`!ready` or before `keycaps_preview_worker` is populated), it either posts `{kind: "cancel"}` prematurely before module init attaches `onmessage` or drops `active_keycaps_preview` without stopping the starting future from posting once `ready()` resolves. Additionally, `let _ = worker.cancel(...)` at `state.rs:206` ignores `Err` and fails to retire a closed worker from `self.keycaps_preview_worker`.

### 1.2 Cross-Page UI Speed & Router Churn
1. **`Keymap key click` (`162.4 ms` vs `Keycaps key click` `26.6 ms`):**
   - **115-option `Combobox` mounted eagerly on first key select (`web/crates/workspaces/src/keymap/editors.rs:18-23, 104-109`, `web/crates/ui-shared/src/inspector_fields.rs:420, 440-447`):** `KEYCODE_CHOICES` has 115 entries (`> 12`), so `SelectFieldView` renders `Combobox` and eagerly instantiates all 115 `ComboboxOption` components + hooks + DOM nodes when `BindingEditor` mounts on the first key click, even though the dropdown is closed. `KeymapNavigation` (`keymap/panel.rs:176-180`) also eagerly mounts a 43-option `Combobox` inside the collapsed `"Find a key"` `DisclosureCard`.
   - **Blanket `store.selection.read()` at `KeymapWorkspaceBody` root (`web/crates/workspaces/src/keymap_workspace.rs:87, 308-393`):** Clicking a key re-renders the entire workspace, including synchronous `zmk_board_layer_preview(&snapshot.document, &plan, layer_index)` (`keymap_workspace.rs:339-352`), `KeymapNavigation`, `MacroEditor`, `EncoderEditor`, `KeymapPanel`, toolbar, and `use_workspace_canvas`.
   - **Full-board SVG re-diff (`web/crates/workspaces/src/keymap/canvas.rs:9-89`):** `KeymapCanvas` rebuilds all 42 `<g><rect/><g><text/></g></g>` nodes in a single loop whenever `selected_ids` changes.
2. **Remaining `durability` subscriptions on `WorkspaceRouter`:**
   - `WorkspaceRouter` (`web/src/shell/router.rs:102`) calls `use_layout_runtime_providers()`, which invokes:
     - `use_matrix_placement` → `web/crates/layout/src/objects/matrix_setup.rs:225`: reads `(store.durability)()` unconditionally.
     - `use_matrix_setup` & `use_mirrored_pair` → `use_creation_source` (`web/crates/layout/src/objects/matrix_preparation.rs:91`): reads `store.durability.read()` unconditionally.
     - `use_part_placement` → `web/crates/layout/src/part_placement.rs:591`: reads `(store.durability)()` unconditionally.
   - Every background IndexedDB autosave (`Durability::Saving { rev } → Durability::Saved { rev }`) re-renders `WorkspaceRouter` and the entire active workspace.
3. **Cold `Layout → PCB` (`862.1 ms` vs `107.8 ms` warm):**
   - `WorkspaceRouter` flips `use_pcb_wiring_shared` (`web/src/shell/router.rs:92-99`, `web/crates/ui-shared/src/pcb_wiring.rs:42-91`) from `enabled = false` to `true`, triggering a synchronous `runtime.resolve_electrical_preview` inside `use_effect` before first paint settles. On warm switches, `resolution_signal` already caches `PcbWiringResolution::Current`, skipping the solve entirely.
4. **Cold `Case → Parts` (`393.8 ms` vs `161.3 ms` warm):**
   - `PartsLibraryPanel` (`web/crates/parts/src/parts/library_panels.rs:120-238`) mounts every catalog row + inline SVG glyph across all 3 categories (`Switches`, `Controllers`, `Hardware`) in a single frame on cold mount, alongside `PartsPreviewPanel` and `PartsInspectorPanel`.

### 1.3 CAD / Core / 3D Live Preview / Contracts Audit
1. **`cad/wasm/src/model/generated/cache.rs:132-142`:** `lookup(geometry, None)` (used by `analysis_body` & `stl_model`) uses `rposition` matching only geometry, so a newer fast-sheet entry (`model: None, mesh: Some(...)`) shadows an older exact entry (`model: Some(...)`), forcing a redundant `build_case`.
2. **Cold "Check collisions" (`web/crates/runtime/src/runtime/collision.rs:490-697`, `cad/wasm/src/model/generated.rs:367`):** `AnalyzeGeneratedBody` registers an `analysisHandle` inside `model_worker`'s thread-local `qualified` store, which `CollisionQuery` on `model_worker` subsequently consumes — so `AnalyzeGeneratedBody` **must remain on `model_worker`** to preserve worker isolation and handle locality. However, `collision.rs:643` needlessly clones and serializes the entire N-body `prepared` `PreparedCaseAssemblyIR` for every single body request (whereas `validate_generated_analysis_request` at `worker-host/src/cad_jobs.rs:577-592` and `store_analysis` at `state.rs:487-493` accept a 1-body `PreparedCaseAssemblyIR { revision, bodies: vec![body.clone()] }`), and `generated_collision_subjects` (`collision.rs:529-547`) runs `prepare_physical_step_assembly` unconditionally even when `pcb-reference` could reuse the cached assembly/analysis.
3. **`cad/core/src/layered.rs:479-566`:** In `preview_flat_sheet_mesh`, the `BodyOp::Extrude` branch (lines `517-547`) calls `append(...)` (lines `490-516`), which propagates `Err` from `normalize_case_profile_region` (`line 493`) and `contours::from_normalized_region` (`line 495`) instead of returning `Ok(None)` so `cache.rs:163` falls back to `load_exact` (`build_ops` at `layered.rs:1089-1123`) and lets the exact B-rep path decide.
4. **3D Live Preview ear-clipper & `inset_ring`:**
   - `triangulate_simple_polygon` (`web/crates/ui-shared/src/viewport_3d/live_preview.rs:164-222`) is naive $O(n^3)$ ear-clipping (restarts at index `0`, tests all $n$ vertices against every candidate ear with no reflex filter or AABB precheck, and uses `Vec::remove`). Dense rounded outlines (400–800 vertices on Split 42 with gasket tabs) can breach `16 ms`.
   - `inset_ring` actually lives in **`web/crates/case/src/case_draft_preview.rs:139-186`** (not `live_preview.rs`). Its collapse check validates signed area and per-edge dot product `> 0.0`, but does **not** detect non-adjacent edge crossings (narrow-neck figure-8/bow-tie self-intersections where `width * 2 > neck_width`).
5. **`core/crates/kernel/src/geometry.rs:60-89` & `core/crates/mechanical/src/mechanical/compilers/two_piece.rs:78-88, 255, 416`:**
   - `overlay_fixed_scale` (`geometry.rs:70-84`) silently returns `Vec::new()` on non-finite coordinates, invalid `FloatRect`, or `FloatPointAdapter` overflow instead of returning `Result`.
   - `two_piece.rs` still calls raw `overlay(...)` at line `255` (`tabbed_plate`) and line `416` (`protected` union in `build_shells`). Sibling callers of `two_piece::difference` (`compilers/mounts.rs:2`) and `two_piece::reserve_fastener_material` (`compilers/sandwich.rs:2, 167`) will update cleanly with `Result` propagation.
6. **`contracts/rust/src/support_owner.rs:73-123`:** `orient_sign_fast` and `area2_sign` guard underflow with `16.0 * f64::MIN_POSITIVE`, but lack unit tests asserting `area2_sign` vs exact `area2` parity and subnormal coordinate orientation fallback (`f64::MIN_POSITIVE / 2.0`, `f64::from_bits(1)`, mixed normal/subnormal where `f64` cross-products underflow to `0.0`).

---

## 2. Lane Partitioning & Strict File Ownership Matrix

Work splits into **3 strictly disjoint parallel lanes (`K1`, `K2`, `K3`)** with **ZERO overlapping files**, executable simultaneously in separate worktrees, followed by **Coordinator Merge Pass (`Pass XD`)**.

| Lane | Focus | Existing Owned Files | New Submodule Files |
|---|---|---|---|
| **K1** | Case tab speed, content-fingerprint caching (`native_case_preview` & `keycaps_preview`), warm Case projection cache, lazy `DisclosureCard`, dead-branch & worker-race fixes, `mechanical_settings.rs` split | `web/crates/runtime/src/runtime.rs`<br>`web/crates/runtime/src/runtime/state.rs`<br>`web/crates/runtime/src/runtime/sources.rs`<br>`web/crates/runtime/src/runtime/scene_preview.rs`<br>`web/crates/runtime/src/case_preview.rs`<br>`web/crates/runtime/src/case_generation_lifecycle.rs`<br>`web/crates/ui-model/src/store.rs`<br>`web/crates/ui-shared/src/inspector_primitives.rs`<br>`web/crates/ui-shared/src/viewport_3d/sources.rs`<br>`web/crates/ui-shared/src/viewport_3d/host.rs`<br>`web/crates/ui-shared/src/viewport_3d/host/scene.rs`<br>`web/crates/case/src/cad_presentation.rs`<br>`web/crates/case/src/case_preview_lifecycle.rs`<br>`web/crates/case/src/case_viewport.rs`<br>`web/crates/case/src/workspace.rs`<br>`web/crates/case/src/mechanical_settings.rs` | `web/crates/case/src/mechanical_settings/state.rs`<br>`web/crates/case/src/mechanical_settings/controls.rs`<br>`web/crates/case/src/mechanical_settings/sections.rs` |
| **K2** | Keymap `< 30 ms` click (lazy `Combobox`, per-key SVG tiles, memoized ZMK, selection leaves), `WorkspaceRouter` `durability` removal, cold `Layout → PCB` & `Case → Parts` speedups, `layout/workspace/scene.rs` split | `web/crates/ui-shared/src/inspector_fields.rs`<br>`web/crates/ui-shared/src/pcb_wiring.rs`<br>`web/crates/workspaces/src/keymap_workspace.rs`<br>`web/crates/workspaces/src/keymap/canvas.rs`<br>`web/crates/workspaces/src/keymap/panel.rs`<br>`web/crates/workspaces/src/keymap/editors.rs`<br>`web/crates/layout/src/objects/matrix_setup.rs`<br>`web/crates/layout/src/objects/matrix_preparation.rs`<br>`web/crates/layout/src/part_placement.rs`<br>`web/crates/layout/src/workspace/scene.rs`<br>`web/crates/pcb/src/pcb_wiring.rs`<br>`web/crates/parts/src/parts/library_panels.rs`<br>`web/crates/parts/src/workspace.rs` | `web/crates/layout/src/workspace/scene/stage_3d.rs`<br>`web/crates/layout/src/workspace/scene/live_hits.rs`<br>`web/crates/layout/src/workspace/scene/overlays.rs`<br>`web/crates/layout/src/workspace/scene/stage_tests.rs` |
| **K3** | `cache::lookup` exact preference, single-body `AnalyzeGeneratedBody`, `Extrude` fast-sheet fallback + parity test, fast ear-clipper & narrow-neck `inset_ring`, unified `overlay_fixed_scale` `Result` propagation, `support_owner` tests, 3 mechanical God-file splits | `cad/wasm/src/model/generated/cache.rs`<br>`cad/wasm/src/model/generated/tests.rs`<br>`cad/core/src/layered.rs`<br>`cad/core/src/layered/tests.rs`<br>`web/crates/runtime/src/runtime/collision.rs`<br>`web/crates/ui-shared/src/viewport_3d/live_preview.rs`<br>`web/crates/case/src/case_draft_preview.rs`<br>`core/crates/kernel/src/geometry.rs`<br>`core/crates/mechanical/src/mechanical/compilers/two_piece.rs`<br>`core/crates/mechanical/src/mechanical/compilers/mounts.rs`<br>`core/crates/mechanical/src/mechanical/compilers/sandwich.rs`<br>`contracts/rust/src/support_owner.rs`<br>`core/crates/mechanical/src/mechanical/gasket/internal.rs`<br>`core/crates/mechanical/src/mechanical/live_interference.rs`<br>`core/crates/mechanical/src/mechanical/compilers/sculpting.rs` | `core/crates/mechanical/src/mechanical/gasket/internal/{validation,tabs,envelope,planning,assembly}.rs`<br>`core/crates/mechanical/src/mechanical/live_interference/{snapshot,lowering,geometry,tests}.rs`<br>`core/crates/mechanical/src/mechanical/compilers/sculpting/{wedge,chamfers,cross_bores,tests}.rs` |

**Disjointness check:** `K1 ∩ K2 = ∅`, `K1 ∩ K3 = ∅`, `K2 ∩ K3 = ∅`.

---

## 3. Detailed Lane Specifications

### Lane K1 — Case Tab Speed, Content-Fingerprint Caching, Worker Guard & `MechanicalSettings` Modularization

#### K1.1 Content-Fingerprint Keying for Case PCB & Keycap Sub-Scenes (`4 → ≤2` `setScene` calls)
1. **PCB-preview content fingerprint (`web/crates/runtime/src/case_preview.rs`, `scene_preview.rs`, `state.rs`, `ui-model/src/store.rs`, `case/src/cad_presentation.rs`, `case_preview_lifecycle.rs`):**
   - Define `#[derive(Clone, Debug, PartialEq, Eq)] pub struct NativeCasePreviewKey { pub scope: Scope, pub content_fingerprint: [u8; 32] }` (in `case_preview.rs`, re-exported from `runtime`).
   - Compute `pcb_preview_fingerprint(snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<[u8; 32]>` using `captured_case_inputs_cached(snapshot, scope)` over the exact inputs `preview_pcb` + model delivery consume:
     - `(document.id, scope.board_id, scope.instance_id, flipped, board.thickness, board_contours, board parts' id/definition_id/reference/pose/side/generator_parameters, referenced definitions, board_references, model path_assets + asset sha256s, board transforms, modules, module_definitions)`.
     - **Explicitly exclude** `document.revision`, `document.keycaps`, `document.keymap`, and — whenever `document.modules.is_empty()` (matching the existing contract in `scene_preview.rs:571-580`) — `document.mechanical`, `document.mechanical_auto`, `document.mirrored_pairs`. When `!document.modules.is_empty()`, include `document.mechanical` so module support/placement changes invalidate cleanly.
   - Store `pub content_fingerprint: [u8; 32]` on `NativePreviewCapture` and `NativePreviewSnapshot` (`case_preview.rs:53-71`).
   - In `PreviewState::on_session_refresh` (`state.rs:327-368`):
     - On `snapshot_changed && !scope_changed`: compute `current_pcb_fp = pcb_preview_fingerprint(&accepted, &scope)`.
     - Keep `native_case_preview`, `native_model_delivery`, and `last_pcb_preview` alive whenever `native_case_preview` holds a snapshot (or in-flight job) with the **same `scope` and same `content_fingerprint`**. Only retire/cancel `native_case_preview` when `scope_changed`, `closed`, or `content_fingerprint` changed.
     - Keep `cached_keycaps_cad_preview` and the in-flight keycaps worker alive across `snapshot_changed && !scope_changed` (evict/close only on `scope_changed` or `closed`, or lazily when a new `KeycapsPreviewInput` arrives with different `(scope, specs)`).
   - Update `Runtime::native_case_preview()` (`scene_preview.rs:59-64`) to validate `preview.lease.matches(&preview.owner) && self.scope().as_ref() == Some(&preview.owner.scope) && current_pcb_fingerprint == Some(preview.content_fingerprint)` instead of requiring `owner.snapshot_token == current_token`.
   - Update `Runtime::native_case_preview_key()` (`scene_preview.rs:78-86`) and `NativeCasePreviewSlice.key` (`ui-model/src/store.rs:233`) to return `Option<NativeCasePreviewKey>` (and expose `Runtime::prepare_native_case_preview_for_key(key: NativeCasePreviewKey)` or resolve the live `(token, revision)` inside `prepare_native_case_preview` while checking `content_fingerprint == key.content_fingerprint`).
   - Update `use_native_case_preview` (`case_preview_lifecycle.rs:37-75`) and `CasePanel` (`cad_presentation.rs:591-594, 711-716`) to key on `Option<NativeCasePreviewKey>`: a Case-only mechanical edit produces the **same** `NativeCasePreviewKey`, so `use_native_case_preview` does not cancel/restart, `store.previews.native_case_preview` is not dirtied, `deliver_native_case_models` is not re-run, and `NativePreviewSnapshot`'s `Rc` pointer stays identical!
   - Update `native_preview_pick_part_id` (`case_preview.rs:177-200`) and `part_for_native_preview_reference` (`case_preview.rs:148-157`): allow picking against a fingerprint-rebound preview when `preview.lease.matches(owner) && owner.scope == *scope` (removing the `preview.revision != document.revision` rejection when the accepted PCB geometry/parts are unchanged).
2. **Content-keyed `KeycapsCadPreview` (`runtime/src/runtime.rs`, `sources.rs`, `ui-shared/src/viewport_3d/{sources,host,host/scene}.rs`, `case/src/case_viewport.rs`):**
   - Change `KeycapsCadPreview.bodies` (`runtime.rs:126`) to `Rc<[boardstudio_web_host::cad_jobs::CadBodyMesh]>` (or keep `Vec` inside `Rc<KeycapsCadPreview>` and share the `Rc` directly!).
   - In `Runtime::cached_keycaps_cad_preview` (`sources.rs:180-191`): match cached entry on `cached_input.scope == input.scope && cached_input.specs == input.specs` (while still checking `self.snapshot_current(input.token, &input.scope)`). On hit, return the **exact same `Rc<KeycapsCadPreview>`** (same `generation`, same meshes — zero worker call!).
   - In `use_keycaps_cad_preview` (`ui-shared/src/viewport_3d/sources.rs:22-65`):
     - Before cancelling or calling `preview.set(None)` in `use_effect`, check `runtime.cached_keycaps_cad_preview(&input)`. If it hits and matches the currently held `preview.peek()` generation (or returns a cached `Rc`), store/keep it immediately with **zero** `preview.set(None)` flicker and **zero** task spawn.
     - Match `preview()` against `input` by `(source.scope == input.scope && source.specs == input.specs)` rather than requiring identical `(token, revision)`.
   - In `Viewport3D` (`viewport_3d/host.rs:403-412, 746-748`) and `append_keycap_bodies` (`viewport_3d/host/scene.rs:461-482`):
     - Validate `keycaps.scope == identity.scope` (and for `ViewportSource::Case`, accept `preview` when `preview.owner.scope == *identity.0` because `Runtime::native_case_preview()` already enforces `content_fingerprint` currency; for keycaps, accept when `keycaps.scope == identity.scope` and `runtime.cached_keycaps_cad_preview` / `use_keycaps_cad_preview` guarantees `specs` match the current snapshot!).
   - In `use_case_keycaps` (`web/crates/case/src/case_viewport.rs:94-180`):
     - Replace `CaseKeycapsSource { scope, token, revision, prepared }` with a content-fingerprinted key covering `(scope, keycaps_input_fingerprint, exact_prepared_fingerprint)` (where `keycaps_input_fingerprint` hashes `document.keycaps`, board switch parts/poses/definitions, and `document.keymap` base layer — excluding `document.mechanical`!).
     - Only re-run `runtime.resolve_case_keycaps_preview` when `keycaps_input_fingerprint` or exact `prepared` changes — not on intermediate Case-only mechanical edits!
3. **Warm 3D projection cache for Case (`web/crates/ui-shared/src/viewport_3d/host/scene.rs:370-418`):**
   - Extend `WarmSource` with a `Case` variant keyed by `(cad_scene: Option<SameRc<CadScene>>, preview: Option<SameRc<NativePreviewSnapshot>>, models: Vec<...>)` (only when `cad_scene` is `None` or `cad_scene.exact`, never caching transient drafts). Warm returns to Case (`Keycaps → Case`) now hit `WARM_PROJECTION_CACHE` and skip `project_source` + `setScene` when the parked WebGL2 renderer already holds that key!

#### K1.2 Dead Branch Removal & Keycap Worker Cancel-While-Starting Guard
1. **Remove dead `attempted_other_owner` branch (`web/crates/case/src/cad_presentation.rs:754-760`, `web/crates/runtime/src/case_generation_lifecycle.rs:371-375`):**
   - In `CasePanelBody`'s `use_effect` (`cad_presentation.rs:750-768`), simplify lines `750-768` to return immediately when `!state.enabled() || !live || !accepted_is_current || generation_busy` and pass `generation_busy` directly to `should_observe`. Delete lines `754-760` (`if generation_busy { runtime.cancel_generation(); }`) and delete `AutomaticCaseGeneration::attempted_other_owner` from `case_generation_lifecycle.rs:371-375`.
2. **Guard keycap worker cancel-while-starting (`web/crates/runtime/src/runtime/state.rs:59-61, 187-274`, `sources.rs:202-236`):**
   - Add `dispatched_keycaps_preview: Cell<Option<u64>>` to `CadWorkerPool` (`state.rs:59-61`).
   - In `request_keycaps_cad_preview` (`sources.rs:202-221`):
     1. Check `if !job.is_current()` before obtaining `worker = self.workers.keycaps_preview_worker(&input.scope)?`.
     2. Call `worker.ready().await` before posting, then re-check `if !job.is_current() { return Err("Keycap CAD preview was cancelled or superseded.".into()); }` so a request cancelled while the worker is booting **never** posts its message to the worker.
     3. Mark `job.mark_dispatched()` immediately before `worker.request_keycaps_preview(...)`.
   - In `cancel_keycaps_preview(&self)` (`state.rs:202-208`):
     - Take `active_keycaps_preview` and check `dispatched_keycaps_preview.take() == Some(generation)`.
     - Only post `worker.cancel(&keycaps_job_id(generation))` if the job was actually dispatched and `!worker.is_closed()`. Clone the `Rc<CadWorker>` out of `self.keycaps_preview_worker.borrow()` before calling `cancel`, and if `cancel` returns `Err`, call `self.retire_failed_keycaps_worker(&worker)`.
   - Add a native unit test in `sources.rs` covering cancel-while-starting (pre-dispatch cancellation + error-retirement on `cancel`).

#### K1.3 Lazy-Mounting `DisclosureCard` & Splitting `mechanical_settings.rs` (`1,944` LOC)
1. **Lazy `DisclosureCard` (`web/crates/ui-shared/src/inspector_primitives.rs:280-310`):**
   - Preserve exact signature & styling (`class: "od-disclosure"`, `<summary>`, `.od-disc-body`), adding only optional `#[props(into, optional)] finding_key: Option<String>`.
   - Track `let mut is_open = use_signal(|| default_open);` and render:
     ```rust
     details {
         class: "od-disclosure",
         open: is_open(),
         ontoggle: move |_| { /* sync is_open from native details.open via toggle/summary click */ },
         summary {
             onclick: move |e| { e.prevent_default(); is_open.set(!is_open()); },
             ...
         }
         div {
             class: "od-disc-body",
             "data-case-finding": finding_key.clone(),
             tabindex: finding_key.as_ref().map(|_| "-1"),
             if is_open() { {children} }
         }
     }
     ```
   - **Critical `jump_to_inspector_selector` compatibility (`workbench_actions.rs:203-213`):** Because `<div class="od-disc-body" data-case-finding={finding_key} tabindex="-1">` is always mounted inside `<details>` (just 1 empty `<div>`, 0 child components/hooks when closed!), `dom::query_all("[data-case-finding='pair']")` always finds it, `parent_element` walks up to `<details>` and sets `open=""`, which fires HTML5 `<details>` `ontoggle` -> sets `is_open.set(true)` -> mounts `{children}` on the next microtask! Keep `summary` native toggle or `ontoggle` reading the element's `open` attribute (using `onmounted` ref or `ontoggle` event) so both user clicks AND programmatic `set_attribute("open", "")` stay 100% in sync without double-toggling!
2. **Split `web/crates/case/src/mechanical_settings.rs` (`1,944` LOC) into cohesive submodules (zero behavior change, all DOM IDs & `tests.rs` `use super::*` preserved):**
   - `web/crates/case/src/mechanical_settings.rs` (~250 LOC): module declarations (`mod architecture; mod attachments; mod controls; mod exterior_profile; mod gasket; mod part_mounting; mod sections; mod state; mod tray; #[cfg(test)] mod tests;`), `pub use` re-exports of all public & `pub(crate)` symbols, `MechanicalSettings`, `MechanicalSettingsBody`.
   - `web/crates/case/src/mechanical_settings/state.rs` (~580 LOC): `MechanicalSettingsRequest`, `MechanicalSettingsEdit`, `MechanicalSettingsFeedbackState`, `MechanicalSettingsFeedback`, `MechanicalGasketSupportRow`, `MechanicalEditStatus`, `MechanicalSceneData`, `MechanicalSettingsSlot`, `MechanicalSettingsState`, `SnapshotKey`, `MechanicalState`, `Source`, `project_source`, `use_accepted_resolution`, `use_mechanical_settings`, `extract_port`, `is_reviewed_link`, `plan_patch`.
     - **Lazy pair optimization:** Remove eager `pair_projection_cached` and `pair_link_options_cached` from `use_mechanical_settings` (`mechanical_settings.rs:574-622`). Compute lightweight `pair_counterpart: Option<String>` in $O(1)$ directly from `document.hardware.pairs` inside `project_source`, and move `pair_projection_cached` + `pair_link_options_cached` into `sections::LinkedHalvesBody` so they run **only when `"Linked halves"` is opened**!
   - `web/crates/case/src/mechanical_settings/controls.rs` (~280 LOC): `gasket_anchor`, `gasket_support_id`, `gasket_group`, `is_gasket_layer`, `Sender`, `submit_settings_request`, `dimension`, `plate_foam_toggle_patch`, `bottom_foam_toggle_patch`, `Fields`, `finding_list`, `METHODS`, `method_options`, `mount_label`, `mount_options`, `attachment_port_options`, `SettingsBanner`, `SavePcbMountingHoles`.
   - `web/crates/case/src/mechanical_settings/sections.rs` (~650 LOC): `DiagnosticsSection`, `ManufacturingFindings`, `ConstructionSection`, `LinkedHalvesBody`, `DimensionsSection`, `FoamAllowancesBody`, `OpeningsHardwareSection`, `BatteryBody`, `CaseOpeningsBody`, `SuggestedMountsBody`, `GasketSupportsBody`, `MountSection`.
   - Each collapsed `DisclosureCard` passes a single leaf component (`StackupPreview`, `ManufacturingSection`, `LinkedHalvesBody`, `ProfileSection`, `FoamAllowancesBody`, `BatteryBody`, `CaseOpeningsBody`, `SuggestedMountsBody`, `GasketSupportsBody`) so zero field loops or helper projections execute while collapsed.
   - Pass `finding_key: "pair" | "profile" | "battery" | "opening"` on those 4 `DisclosureCard`s (removing the duplicate inner `<div data-case-finding=...>` so the attribute lives on `.od-disc-body` and stays queryable while collapsed).

#### K1 Verification Commands (Crate-Scoped)
```bash
flock ~/.cache/tmp/boardstudio-build.lock bash -c '
  export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
  cargo test -p boardstudio-web-runtime -p boardstudio-web-ui-model -p boardstudio-web-ui-shared -p boardstudio-web-case
  cargo clippy -p boardstudio-web-runtime -p boardstudio-web-case --all-targets -- -D warnings
'
```

---

### Lane K2 — Cross-Page UI Speed (`Keymap`, `WorkspaceRouter`, Cold `PCB` & `Parts`) & `layout/workspace/scene.rs` Modularization

#### K2.1 `Keymap key click` `< 30 ms` (`keymap_workspace.rs`, `keymap/{canvas,panel,editors}.rs`, `ui-shared/inspector_fields.rs`)
1. **Lazy `ComboboxOption` list when closed (`web/crates/ui-shared/src/inspector_fields.rs:405-465`):**
   - In `SelectFieldView` when `long` (`labels.len() > 12`, e.g., 115 `KEYCODE_CHOICES` and 43 key-finder options):
     - Add `let mut combobox_open = use_signal(|| false);` and pass `on_open_change: move |open| combobox_open.set(open)` to `Combobox`.
     - When `combobox_open()` is `true`: render all `(index, label)` `ComboboxOption`s with `key: "{index}"`.
     - When `combobox_open()` is `false`: render **only** the single selected `ComboboxOption` (if `selected_index == Some(idx)`) so `ComboboxInput` displays the exact selected label while mounting **1** option component instead of **115**.
     - Add a native `VirtualDom` test in `inspector_fields.rs` verifying closed `Combobox` mounts ≤ 1 option and opening mounts all options + preserves selection commit.
2. **Per-key memoized SVG tiles (`web/crates/workspaces/src/keymap/canvas.rs:1-89`):**
   - Extract `#[component] fn KeymapKeyTile(key_item: KeymapKey, selected: bool, on_select_key: EventHandler<String>) -> Element` (`KeymapKey` already derives `Clone, PartialEq` and stores `Rc<str>` fields).
   - Keep the exact `<g role="button" tabindex="0" class="... [&>rect]:fill-selected ..." aria-label="...">` markup and attributes (preserving `scripts/bench-workspaces.py:190` selector `[class~="[&>rect]:fill-selected"]` and all accessibility attributes).
   - `KeymapCanvas` renders `DesignBoardOutline { contours }` + `for key in &view.keys { KeymapKeyTile { key: "{key.id}", key_item: key.clone(), selected: selected_ids.contains(key.id.as_ref()), on_select_key } }`. On any key click, Dioxus skips 40 of 42 tiles via `PartialEq` and updates only the 1–2 keys whose `selected` boolean flipped.
3. **Narrow selection subscriptions & memoize ZMK preview (`web/crates/workspaces/src/keymap_workspace.rs`, `keymap/panel.rs`, `keymap/editors.rs`):**
   - **Memoize `zmk_board_layer_preview` (`keymap_workspace.rs:339-352`):** Wrap in `use_memo` keyed on `(snapshot.token, render_scope.board_id, wiring_plan_ptr_or_state, layer_index)` so key selection clicks never re-generate the ZMK devicetree string.
   - **Isolate `store.selection` out of `KeymapWorkspaceBody` (`keymap_workspace.rs:87`):**
     - Remove `let _ = store.selection.read();` from `KeymapWorkspaceBody`.
     - Pass `selection_bounds` as a lazy/optional callback or compute only inside `KeymapStage2d` (check `use_workspace_canvas` — `selection_bounds` is only used by "Zoom to selection", which reads live selection when invoked!).
     - Move `store.selection.read()` into three tiny leaves:
       1. `KeymapStage2d` (reads `store.selection` and passes `selected_ids` to `KeymapCanvas`),
       2. `KeymapSelectedBindingSection` in `keymap/panel.rs` (reads `store.selection`, projects the single selected key binding, and renders `BindingEditor` — leaving `Encoder bindings`, `Live ZMK`, and `Export firmware` completely untouched on key click!),
       3. `KeymapKeyFinder` in `keymap/panel.rs` (reads `store.selection` inside the collapsed `"Find a key"` `DisclosureCard` — completely unmounted until opened once merged with K1!).
   - **Cache static option slices in `keymap/editors.rs:18-52`:** Cache `keycode_options()`, `behavior_opts`, and `mod_opts` via `use_hook` / `std::sync::OnceLock` or `Rc` instead of allocating 134 fresh `String` pairs per render.

#### K2.2 Remove Remaining `durability` Subscriptions on `WorkspaceRouter`
1. **`web/crates/layout/src/objects/matrix_setup.rs:220-243` (`use_matrix_placement`):**
   - Remove `(store.durability)()` from the `source` tuple read unconditionally in the render body.
   - Read `let placement_active = ui.read().preparing.is_some() || ui.read().placement.is_some();` and subscribe to a narrow `durability_failed = use_memo(move || matches!((store.durability)(), Durability::Failed { .. }))` (or only read `store.durability` when `placement_active` is true). `c.live(&o)` already checks `matches!(model.durability, Saved { revision } | Saving { revision })`, so `Saving → Saved` never invalidates a placement and produces **0** `WorkspaceRouter` renders.
2. **`web/crates/layout/src/objects/matrix_preparation.rs:85-95` (`use_creation_source`):**
   - Replace `let _ = store.durability.read();` at line `91` with a narrow memo:
     ```rust
     let durability_ready = use_memo(move || {
         let rev = store.snapshot_meta.read().map(|meta| meta.revision);
         matches!(
             (store.durability)(),
             Durability::Saved { revision } | Durability::Saving { revision }
                 if Some(revision) == rev
         )
     });
     let _ = durability_ready();
     ```
   - `Saving { rev } → Saved { rev }` keeps `durability_ready() == true` → **0** dirty notifications to `use_matrix_setup`, `use_mirrored_pair`, or `WorkspaceRouter`!
3. **`web/crates/layout/src/part_placement.rs:586-593` (`use_part_placement`):**
   - Replace `(store.durability)()` at line `591` with the same narrow `durability_ready` `use_memo` (only changing on `Failed` or revision mismatch, never on `Saving → Saved`).
4. **Regression test:** Add a native `VirtualDom` test in `web/crates/layout/src/objects/matrix_setup.rs` (or `part_placement.rs`) verifying that transitioning `store.durability` from `Saving { revision }` to `Saved { revision }` triggers **0** re-renders of the host calling `use_matrix_placement` / `use_matrix_setup` / `use_part_placement`.

#### K2.3 Cold `Layout → PCB` (`862 ms`) & Cold `Case → Parts` (`394 ms`) Speedups
1. **Cold `Layout → PCB` (`web/crates/ui-shared/src/pcb_wiring.rs:42-91`, `web/crates/pcb/src/pcb_wiring.rs`):**
   - In `use_pcb_wiring_shared` (`pcb_wiring.rs:62-73`): on `#[cfg(target_arch = "wasm32")]`, when `already_current` is `false` and `matches!(&*resolution.peek(), PcbWiringResolution::Idle)` (cold first entry to PCB/Keymap), spawn a cancellable `Task` (stored in `use_hook(|| Rc::new(Cell::new(None::<Task>)))`, cancelled on new identity or drop) that calls `boardstudio_web_runtime::platform::yield_for_paint().await`, verifies `current_input(&runtime)` still matches `target`, and then calls `resolve.call(())`.
   - On `#[cfg(not(target_arch = "wasm32"))]` (native tests) and on warm same-tab edits where a prior resolution already existed, keep synchronous resolution so tests and in-tab edits stay immediate and flicker-free.
   - In `web/crates/pcb/src/pcb_wiring.rs`: memoize `board_controller_choices`, `pin_rows`, and `assignment_groups` on `(document_ptr, plan_ptr)` inside `BoardWiring` so unrelated re-renders do zero re-grouping.
2. **Cold `Case → Parts` (`web/crates/parts/src/parts/library_panels.rs:120-245`, `web/crates/parts/src/workspace.rs`):**
   - In `PartsLibraryPanel`: when `active_category == CatalogCategory::All && search.is_empty()`, progressively mount catalog rows on `#[cfg(target_arch = "wasm32")]`: render the first `24` rows on Frame 1 (filling the visible sidebar viewport immediately) and flip `show_all_rows: Signal<bool>` to `true` after `boardstudio_web_runtime::platform::yield_for_paint().await` (cancelled on unmount). Keep full list synchronous on `#[cfg(not(target_arch = "wasm32"))]` and whenever the user searches or selects a specific category filter.
   - Memoize `PartsLibraryPanel`'s `entry_spec_meta` and avoid re-cloning `CatalogEntry` on selection-only clicks by passing `selected_id` into a lightweight `CatalogRowItem` leaf component (`PartialEq` on `(id, label, spec, selected)`), so selecting a part only diffs 2 rows instead of every row in the catalog!

#### K2.4 Split `web/crates/layout/src/workspace/scene.rs` (`2,467` LOC) into Cohesive Submodules
Zero behavior change; preserve every DOM ID, `data-*` attribute, SVG structure, and test:
- `web/crates/layout/src/workspace/scene.rs` (~520 LOC): module declarations & `pub(crate) use` re-exports, `polygon_points`, `scene_layers`, `LayoutCanvasInputs`, `render_layout_canvas`, `render_layout_svg`, `LayoutSvgHandlers`, `LayoutSvgViewport`, `render_scene_boards`.
- `web/crates/layout/src/workspace/scene/stage_3d.rs` (~620 LOC): `ProjectedStagePoint`, `Stage3dBridge`, `Layout3dViewerInput`, `BoardWorldTransform`, `layout_part_top_z`, `use_live_stage_3d_bridge`, `layout_part_for_pick`, `ProjectedRail`, `use_projected_rail`, `project_layout_parts`, `use_stage_dock_clearance`, `resolve_3d_part_selection_context`, `LayoutMorphProps`, `use_layout_assembly`.
- `web/crates/layout/src/workspace/scene/live_hits.rs` (~420 LOC): `LayoutLiveHit`, `mechanical_configuration`, `scope_is_flipped`, `part_profile`, `component_z_band`, `MovedPart`, `pose_changed`, `accepted_pose`, `moved_part_ids`, `mirrored_footprint`, `moved_parts`, `layout_live_hits`, `layout_live_hit_overlay`.
- `web/crates/layout/src/workspace/scene/overlays.rs` (~560 LOC): `preview_cell_rects`, `scene_placement_previews`, `use_layout_rails`, `placement_preview`, `finding_marker_draft`, `CanvasSelectionState`, `use_canvas_selection_state`, `OutlineOverlay`, `use_outline_overlay`.
- `web/crates/layout/src/workspace/scene/stage_tests.rs` (~320 LOC): existing `#[cfg(test)] mod stage_tests`.

#### K2 Verification Commands (Crate-Scoped)
```bash
flock ~/.cache/tmp/boardstudio-build.lock bash -c '
  export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
  cargo test -p boardstudio-web-ui-shared -p boardstudio-web-workspaces -p boardstudio-web-layout -p boardstudio-web-pcb -p boardstudio-web-parts
  cargo clippy -p boardstudio-web-ui-shared -p boardstudio-web-workspaces -p boardstudio-web-layout -p boardstudio-web-pcb -p boardstudio-web-parts --all-targets -- -D warnings
'
```

---

### Lane K3 — CAD / Core / 3D Live Preview Speed, Review-Tail Cleanup & Mechanical God-File Modularization

#### K3.1 CAD Cache, Collision Analysis & Flat-Sheet Extrude Parity
1. **Prefer `model.is_some()` on `scope = None` lookup (`cad/wasm/src/model/generated/cache.rs:132-142`, `tests.rs`):**
   - In `lookup(geometry: &PreparedCaseIR, scope: Option<&str>)`:
     ```rust
     let index = match scope {
         Some(scope) => cache
             .iter()
             .rposition(|entry| &entry.geometry == geometry && entry.scope == scope),
         None => cache
             .iter()
             .rposition(|entry| &entry.geometry == geometry && entry.model.is_some())
             .or_else(|| cache.iter().rposition(|entry| &entry.geometry == geometry)),
     }?;
     ```
   - Add a unit test in `cad/wasm/src/model/generated/tests.rs` warming an exact model under scope `"a"`, then storing a fast-sheet mesh-only entry (`model: None`) for the same geometry under scope `"b"`, and asserting `cache::analysis_body` and `cache::stl_model` reuse scope `"a"`'s exact `Rc<ExactModel>` (`Rc::ptr_eq`) instead of rebuilding.
2. **Cold "Check collisions" payload & reuse cleanup (`web/crates/runtime/src/runtime/collision.rs:490-697`):**
   - Preserve `model_worker` isolation (mandatory because `analyze_generated_body` registers `analysisHandle` inside `model_worker`'s `qualified` store for `CollisionQuery`).
   - In `analyze_prepared_generated_body` (`collision.rs:642-650`): construct a single-body `PreparedCaseAssemblyIR { revision, bodies: vec![body.clone()] }` for `request.prepared` instead of cloning/serializing the entire N-body `prepared` assembly N times (already accepted by `validate_generated_analysis_request` at `worker-host/src/cad_jobs.rs:577-592` and matching `store_analysis` at `state.rs:487-493`).
   - In `generated_collision_subjects` (`collision.rs:507-557`): check if `scene.prepared.bodies` already contains `"pcb-reference"` before invoking `prepare_physical_step_assembly`, avoiding redundant full-assembly physical preparation when not needed, and verify all existing `collision` tests pass.
3. **`Extrude` fast-sheet fallback + parity test (`cad/core/src/layered.rs:479-566`, `cad/core/src/layered/tests.rs`):**
   - In `preview_flat_sheet_mesh` (`layered.rs:517-547`): in the `BodyOp::Extrude` branch, keep `id.is_empty()`, `check_op_span`, and `exact_ring_to_ring` validation; if `append(outer, holes, *z_min, *z_max)` returns `Err(_)` (profile normalization / contour rejection from `normalize_case_profile_region` at line `493` or `contours::from_normalized_region` at line `495`), return `Ok(None)` so `cache.rs:163` falls back to `load_exact` (`build_ops` at `layered.rs:1089-1123`) and lets the exact B-rep path decide.
   - Add a compiled-fixture parity test in `cad/core/src/layered/tests.rs` testing:
     1. A compiled `Plate` `BodyOp::Extrude` fixture produces matching bounds/area/winding between `preview_flat_sheet_mesh` (`Ok(Some(mesh))`) and `build_case` + `mesh_profile`, and
     2. An `Extrude` with a normalization edge case (e.g., touching hole/outer or degenerate hole) returns `Ok(None)` from `preview_flat_sheet_mesh` so exact `build_case` owns the decision/error verbatim.

#### K3.2 3D Live Preview Fast Ear-Clipping & Narrow-Neck `inset_ring` Rejection
1. **Accelerate `triangulate_simple_polygon` (`web/crates/ui-shared/src/viewport_3d/live_preview.rs:139-222`):**
   - Add a lightweight collinear/tiny-segment cleanup pass (`remove_collinear_and_tiny`, e.g., dropping consecutive duplicate points and strictly collinear / `< 1e-6 mm` degenerate collinear vertices while preserving original indices and sharp corners) before triangulation.
   - Replace the $O(n^3)$ `Vec::remove` + full-scan ear loop with a circular doubly-linked-list (`prev: Vec<usize>`, `next: Vec<usize>`) **reflex-only ear-clipper**:
     - Track `is_reflex: Vec<bool>` (updated only for the 2 neighbors `prev[i]` and `next[i]` after clipping ear `i`) and maintain a compact list/scan of reflex vertices.
     - For each candidate convex ear `(a, b, c)`, compute its 2D AABB `[min_x, max_x, min_y, max_y]` and test ONLY active **reflex** vertices whose `(x, y)` lies inside the AABB before running the 3 `turn()` checks.
     - Advance the cursor to `next[i]` instead of restarting at index `0` on every ear; keep the exact bridge-duplicate exemption (`p != a && p != b && p != c`) so `hollow_rim_mesh` bridged holes remain 100% compatible.
   - Add unit tests in `live_preview.rs` covering: concave L/C/star polygons, bridged `hollow_rim_mesh`, and a dense 512-vertex concave rounded outline asserting valid non-empty triangulation, exact area preservation, and completion well under `16 ms`.
2. **Reject narrow-neck self-intersections in `inset_ring` (`web/crates/case/src/case_draft_preview.rs:139-186`):**
   - After computing `inset` and verifying winding + forward edge dot-products (`lines 174-185`), verify no two non-adjacent edges of `inset` intersect (using exact 2D segment-intersection with AABB precheck; skip adjacent pairs `(i, (i+1)%n)` and `(0, n-1)`).
   - Also check that no inset vertex crosses outside the original outer ring (`polygon_contains(ring, q)` or non-intersection between `inset` edges and `ring` edges — catching cases where a narrow neck flips completely outside!).
   - Add unit tests in `case_draft_preview.rs` verifying:
     1. A normal rounded/concave tray still produces `Some(inset)`,
     2. A narrow-neck / H-shape / bow-tie polygon where `2 * width > neck_width` returns `None` (so `draft_body` cleanly falls back to authored opening or solid stock instead of emitting self-intersecting walls).

#### K3.3 Unified `overlay_fixed_scale` `Result` Propagation & `support_owner.rs` Edge-Case Tests
1. **`overlay_fixed_scale` returns `Result` (`core/crates/kernel/src/geometry.rs:60-89`):**
   - Change signature to:
     ```rust
     pub fn overlay_fixed_scale(
         subject: &impl ShapeResource<[f64; 2]>,
         clip: &impl ShapeResource<[f64; 2]>,
         rule: BooleanOverlayRule,
     ) -> Result<Vec<Vec<Vec<[f64; 2]>>>, String>
     ```
   - Return descriptive `Err(...)` instead of `Vec::new()` on non-finite coordinates, invalid `FloatRect`, or `FloatPointAdapter::try_with_scale_conservative` failure.
   - Add unit tests in `core/crates/kernel/src/geometry.rs` covering non-finite (`NaN`/`Infinity`) and out-of-range (`1e20`) inputs returning `Err`.
2. **Unify `two_piece.rs` booleans & propagate `Result` (`core/crates/mechanical/src/mechanical/compilers/{two_piece,mounts,sandwich}.rs`):**
   - Remove raw `overlay` import from `two_piece.rs:7`.
   - Route **every** boolean in `two_piece.rs` — including `tabbed_plate` (`line 255`) and `protected` union (`line 416`) — through `profile_overlay` (`overlay_fixed_scale`).
   - Change `profile_overlay`, `difference`, `cut_window`, `blocker_windows`, `reserve_fastener_material`, and `tabbed_plate` to return `Result<..., String>` (propagated with `.map_err(geometry_error)?` in `build_shells`, and handled cleanly in sibling callers `compilers/mounts.rs` and `compilers/sandwich.rs` — returning explicit error diagnostics rather than silently dropping geometry).
3. **`contracts/rust/src/support_owner.rs` edge-case unit tests:**
   - Add unit tests in `contracts/rust/src/support_owner.rs` (`mod tests`, after line `929`):
     - `area2_sign_matches_exact_area2_across_normal_collinear_large_offset_and_zero_rings`: tests CW, CCW, degenerate collinear/zero-area, tiny sliver (`1e-12`), and huge-offset (`1e8 + 1e-7`) rings verifying `area2_sign(&pts) == area2(&pts).cmp(&Rat::zero())`.
     - `subnormal_orientation_and_area_fall_back_to_exact_rational`: tests subnormal coordinates (`f64::MIN_POSITIVE / 2.0`, `f64::from_bits(1)`, mixed subnormal + `1.0`) verifying `orient_sign_fast` returns `None` when float products underflow and `orient_sign` / `area2_sign` match exact `orient` / `area2` verbatim.

#### K3.4 Split the 3 Largest Mechanical God-Files (`8,672` LOC Combined)
Zero behavior change; preserve all public & `pub(in crate::mechanical)` APIs and `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`:
1. **`core/crates/mechanical/src/mechanical/gasket/internal.rs` (`3,556` LOC)** → split alongside existing `gasket/internal/{motion,placement}.rs`:
   - `gasket/internal.rs` (~320 LOC): constants, `InternalGasket` struct, `reconcile_installation`, `generate`, `mod` declarations (`mod assembly; mod envelope; mod motion; mod placement; mod planning; mod tabs; mod validation;`).
   - `gasket/internal/validation.rs` (~420 LOC): `remaining_wall`, `retainer_installation`, `effective_carrier`, `validate_gasket_spec`, `validate`, `emit_closure_warnings`, `emit_plateless_warnings`, `validate_layout`.
   - `gasket/internal/tabs.rs` (~450 LOC): `PcbTab`, `GASKET_TAB_SOURCE`, `tessellate_ring`, `edge_candidate`, `is_gasket_tab_definition`, `placed_pcb_tabs`, `synthesize_pcb_tabs`, `candidates`, `reflect`, `nearest`, `keycap_envelopes`, `required_offset`.
   - `gasket/internal/envelope.rs` (~360 LOC): `InternalEnvelope`, `closure_land`, `select_closure_screw`, `resolve_internal_envelope`, `magnet_land`, `inset_plate_contours`, `tag_last_gasket_body`.
   - `gasket/internal/planning.rs` (~950 LOC): `impl InternalGasket<'_>` planning methods (`clears_keepouts`, `pocket`, `is_magnets`, `magnet_pocket`, `magnet_land_half`, `magnet_center`, `closure_land_poly`, `resolve_magnet_region`, `resolve_magnet_closures`, `resolve_region`, `resolve_closures`, `valid_support`, `resolve_slot`, `plan_region`, `plan_pcb_tabs`, `plan_supports`, `reconcile_mirrors`).
   - `gasket/internal/assembly.rs` (~1,050 LOC): `impl InternalGasket<'_>` geometry emission (`build_closure_features`, `build_magnet_features`, `build_hard_stops`, `build_case`).
2. **`core/crates/mechanical/src/mechanical/live_interference.rs` (`2,654` LOC)** → split under `live_interference/`:
   - `live_interference.rs` (~180 LOC): `MAX_LIVE_HITS`, `LiveClearanceSnapshot`, `LiveBlockerKind`, `MarkerPose`, `LiveInterference`, `DragTarget`, `build_live_snapshot` / `evaluate_drag` entrypoints, `mod` declarations.
   - `live_interference/snapshot.rs` (~280 LOC): `SnapshotKeepout`, `sanitized`, snapshot construction (`build_live_snapshot_impl`), `assembly_outer_rings`, `derive_gasket_pads`.
   - `live_interference/lowering.rs` (~240 LOC): `LoweredShape`, `Lowered`, `valid_band`, `finite_point`, `shape`, `circle_shape`, `support_points`, `is_self_or_pair`, `widened`, `lower`.
   - `live_interference/geometry.rs` (~650 LOC): `z_overlaps`, `z_overlap_mid`, `centroid`, `closest_on_segment`, `closest_on_ring`, `signed_gap`, `classify`, `blocker_kind`, `check_keepouts`, `wall_crossing`, `wall_margin`, `check_walls`, `mount_top`, `track_end_gap`, `check_siblings`, `evaluate`.
   - `live_interference/tests.rs` (~1,316 LOC): existing `#[cfg(test)] mod tests` moved verbatim.
3. **`core/crates/mechanical/src/mechanical/compilers/sculpting.rs` (`2,462` LOC)** → split under `compilers/sculpting/`:
   - `compilers/sculpting.rs` (~320 LOC): `compile_sculpting`, `SlopedBottom`, shared helpers (`push_warning`, `push_lower_warning`, `shell_index`, `op_id`, `unique_op_id`, `shell_stock_bands`, `ensure_ops_shell`, `stock_extrusions`), `mod` declarations.
   - `compilers/sculpting/wedge.rs` (~280 LOC): `apply_typing_wedge`.
   - `compilers/sculpting/chamfers.rs` (~330 LOC): `apply_exterior_chamfers`, `clamp_chamfer`, `chamfer_shell_top`, `chamfer_shell_bottom`, `apply_cherry_lip`.
   - `compilers/sculpting/cross_bores.rs` (~420 LOC): `CROSS_BORE_RADIUS`, `orthogonal_side_segments`, `exact_ring_bounds`, `cross_bore_is_clear`, `apply_side_panel_cross_bores`.
   - `compilers/sculpting/tests.rs` (~1,126 LOC): existing `#[cfg(test)] mod tests` moved verbatim.

#### K3 Verification Commands (Crate-Scoped)
```bash
flock ~/.cache/tmp/boardstudio-build.lock bash -c '
  export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
  rustfmt cad/wasm/src/model/generated/cache.rs cad/wasm/src/model/generated/tests.rs cad/core/src/layered.rs cad/core/src/layered/tests.rs
  cargo test -p boardstudio-contracts -p boardstudio-core-kernel -p boardstudio-core-mechanical -p boardstudio-web-ui-shared -p boardstudio-web-case -p boardstudio-web-runtime
  cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad -p boardstudio-cad-wasm
  cargo clippy -p boardstudio-contracts -p boardstudio-core-kernel -p boardstudio-core-mechanical -p boardstudio-web-runtime --all-targets -- -D warnings
'
```

---

## 4. Coordinator Merge Pass (`Pass XD`) & Full Verification

After `K1`, `K2`, and `K3` complete their crate-scoped checks:

1. **Sequential merge into the integration branch** (`K3` → `K1` → `K2`; zero file conflicts expected) and immediately `git worktree remove` each merged worktree.
2. **Cross-lane integration sanity check:**
   - Verify `K1`'s lazy `DisclosureCard` integrates seamlessly with `K2`'s `KeymapNavigation` (`"Manage macros"`, `"Find a key"`) and `PcbWiringInspector` (zero broken selectors or double-toggling).
   - Verify `K1`'s `NativeCasePreviewKey` + `KeycapsCadPreview` content-fingerprint caching keeps `K3`'s `collision.rs` and `case_draft_preview.rs` passing cleanly.
   - Verify zero `unwrap()`/`expect()` violations, zero new `Closure::wrap`/`.forget()` in UI, and zero `ReactiveSlot` self-reads.
3. **Read-only architectural review** (separate review delegate over the combined diff) before final closeout.
4. **Full repo, browser, live-drag, release & benchmark gates** (under blocking `flock ~/.cache/tmp/boardstudio-build.lock`):
   ```bash
   flock ~/.cache/tmp/boardstudio-build.lock bash -c '
     export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
     python3 scripts/check.py repo tooling
     python3 scripts/check.py > .evidence/wave-k-check.log 2>&1
     python3 scripts/run-drag-browser.py --suite case-live > .evidence/wave-k-case-live.log 2>&1
     python3 scripts/bench-workspaces.py > .evidence/wave-k-browser-bench.log 2>&1
   '
   ```
5. **Closeout acceptance metrics (compare `.evidence/wave-k-browser-bench.log` vs `.evidence/wave-j-browser-bench.log`):**
   - `Keycaps → Case` cold & warm dramatically reduced (`2,948 ms → < 450 ms` cold; `956 ms → < 200 ms` warm).
   - `Layout 3D → Case` reduced (`2,330 ms → < 900 ms`).
   - Gasket drag release in `run-drag-browser.py --suite case-live` triggers `≤ 2` `setScene` calls (down from `4`) with zero redundant keycap/PCB preview runs.
   - `Keymap key click` `< 30 ms` (down from `162.4 ms`).
   - Cold `Layout → PCB` `< 250 ms` first paint (down from `862.1 ms`) and cold `Case → Parts` `< 200 ms` (down from `393.8 ms`).
   - `scripts/check.py` (including release build, wasm tests, contrast check, and browser suites) exits `0`.
