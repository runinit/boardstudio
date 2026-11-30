# Wave L: Instant Case Preview — Fast 2.5D Layered Mesh, Incremental Renderer Patching & `< 30 ms` Setting Edits

**Status:** Execution-ready 3-lane implementation plan (audit baseline: commit `725c5e20e`; no code changes in this document)  
**Builds on:** Wave H (live GPU drag proxies + real-time interference highlighting), Wave I (parallel CAD worker pool, fast 2.5D flat-sheet preview, synchronous draft Case preview, debounced auto-gen), Wave J (warm 3D pool retention, `preview_pcb` & `keycaps_cad_preview` reuse, universal 3D Pan), Wave K (content-fingerprint Case PCB/keycap caching, warm Case projection cache, lazy `DisclosureCard`, 3-slot warm WebGL2 pool, intra-project cache retention), and commit `725c5e20e` (`GasketCarrier::Pcb → Plate` saved `:gasket-tab/` support fix).  
**Deliverable:** Make numeric Case setting edits (e.g. Split 42 `Free thickness: 2 → 2.5`) feel instant end-to-end: **`< 30 ms`** main-thread UI feedback (`raf2`), **`< 80 ms`** combined WASM fast 2.5D preview for `case-bottom` + `case-top`, **`< 25 ms`** incremental WebGL2 body upload (`Renderer.patchBodies`), transparent exact B-rep upgrade on `ExportStep` / `ExportStl` / `AnalyzeGeneratedBody`, and a regression test locking the `725c5e20e` `GasketCarrier::Pcb → Plate → Pcb` fix.

---

## 0. Scope, Latency Targets & Permanent Invariants

| Area | Profiled baseline (`725c5e20e`, Split 42 release build) | Wave L target |
|---|---|---|
| Main-thread setting edit (`Free thickness: 2 → 2.5`, `raf2`) | **`284 ms`**: `commit_edit` + synchronous `CoreEngine::resolve_mechanical` (`state.rs:333`) + synchronous `build_draft_case_scene` (`case_viewport.rs:276`) + `use_case_keycaps` thrash (`Some → None → Some`) + full `project_source` (`board_packet` JSON) + full `Renderer.setScene` | **`< 30 ms`** to `raf2` paint: defer same-scope `resolve_mechanical` past frame 1, skip redundant synchronous `build_draft_case_scene` + `setScene` when a same-scope completed `CadScene` is already on screen, stabilize `use_case_keycaps` across edits, tighten `AUTO_GENERATION_DEBOUNCE_MS` (`175 → 40 ms`) |
| Worker Case geometry (`case-bottom` + `case-top` combined in WASM) | **`3,739 ms`** warm (`4,468 ms` cold): Wave I2 `preview_flat_sheet_mesh` only matches pure flat `CaseKind::Plate` sheets; `bottom` + `top-case` (both `build_regions` trays/lids and `build_ops` shells) run full exact 2D lineage booleans + double `topology::assemble` + `Region::new` + `brep3d` + exact edge-hash tessellation | **`< 80 ms`** combined for Split 42 `bottom` + `top-case` in WASM via general `preview_layered_mesh` covering all 2.5D `BodyOp`s + `ClipPlane` (wedges/chamfers) + `regions` trays/lids, with clean `Ok(None)` fallback to exact B-rep for `CrossBore` / `pcb_source` / ambiguous geometry |
| Scene upload (`Renderer.setScene`) & unchanged body transfer | **`~470 ms`**: every edit re-serializes `board_packet` (thousands of PCB copper/mask/silkscreen surfaces), re-runs `SurfaceClipper` `i_overlay` clipping, re-transfers unchanged `plate`/`foam`/42 STEP models/42 keycaps across JS/WASM, allocates redundant `MeshData`, and software-rasterizes ~150k triangles in `rasterize_contact_shadow` | **`< 25 ms`** incremental upload via per-body IR hashing/reuse in `Runtime`, 1-slot warm base-scene cache in `ui-shared`, host-side body diffing, and `Renderer.patchBodies` (uploading ONLY changed bodies; `0` PCB/SurfaceClipper/model/keycap rework) + identity-transform `push_mesh` & fast contact-shadow culling |
| Exact B-rep honesty & export upgrade | `preview_body` returns `{ positions, normals }` with no `exact` flag; only flat sheets ever cache `model: None` | `preview_body` returns `{ positions, normals, exact: bool }`; `CadResult.preview_body_ids` & `data-cad-preview-mode="fast-2.5d" \| "exact"` surface honest preview state without altering `"Exact case geometry ready."` E2E status text; `ExportStep`, `ExportStl`, `Exact`, and `AnalyzeGeneratedBody` transparently upgrade via `load_exact → build_case` |
| Gasket Carrier `Pcb → Plate` regression (`725c5e20e`) | Production fix landed in `gasket/internal/planning.rs:828,905`, no dedicated regression test | Dedicated unit test in `core/crates/mechanical/src/mechanical/gasket.rs` proving `Pcb → Plate` succeeds with saved `:gasket-tab/` supports and `Plate → Pcb` preserves & reapplies them |

**Permanent invariants (every lane must enforce):**
- `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` stays green across `core/crates/*`, `cad/core`, and `web/crates/runtime`.
- Zero new UI `Closure::wrap`/`.forget()` leaks (use `ui_shared::DomEventListener`).
- Never read a `ReactiveSlot` inside the component that provides it.
- `web/crates/ui-shared/src/viewport_3d/` stays strictly downward-only (zero `-> case` deps, zero upward `-> workbench` imports).
- Retain intra-project warm 3D/CAD caches, workers, and 3-slot `WARM_POOL` canvases across intra-project scope switches (`instance_id: None ↔ Some(...)`), evicting only on project close / `session_epoch` change; never let unkeyed `Parts`/draft views clobber keyed Case/Layout 3D canvases.
- Keep `"Exact case geometry ready."` status text and every DOM ID, `aria-label`, `data-case-viewer-canvas`, and `data-scene-submissions` contract intact (required by `scripts/run-drag-browser.py`, `scripts/qualification-page-fixture.cjs`, `cad/scripts/measure-cad-page.cjs`).
- Format modified `cad/` files surgically with `rustfmt <files>` (governed by root `rustfmt.toml`, `edition = "2024"` — never `cd cad && cargo fmt --all`).
- Bind build lock FD 9 explicitly (`exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`).
- Zero new Cargo crates; zero wrapper layers or duplicate caches.

---

## 1. Evidence-Backed Forensic Audit (`725c5e20e`)

### 1.1 Why `case-bottom` + `case-top` Take `~3,500 ms` in `cad/core` + `cad/wasm`
Audited across [layered.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/cad/core/src/layered.rs), [contours.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/cad/core/src/layered/contours.rs), [topology.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/cad/core/src/layered/topology.rs), [brep.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/cad/core/src/layered/brep.rs), [brep3d.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/cad/core/src/layered/brep3d.rs), [tessellation.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/cad/core/src/layered/tessellation.rs), and [cache.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/cad/wasm/src/model/generated/cache.rs):

1. **Both `build_regions` AND `build_ops` are hot paths on real keyboards:**
   - Split 42's flagship default (`EnclosureArchitecture::floating_pcb_gasket_default()` in `core/crates/model/src/model/enclosure.rs:467-476`: `PoronStrip`, `GasketCarrier::Pcb`, `Plated`, `Screws`, `two_piece: None`) leaves `body.ops` **empty** for `bottom` (`CaseKind::Tray`) and `top-case` (`CaseKind::Lid`), using `regions` (`outer`, `holes`, `cavities`, `mounts`, `gaskets`) + `body.features` (`SupportPrism`, `RoundSeat`, `ConicalSeat`) + `body.openings` → enters **`build_regions`** (`layered.rs:594-1008`).
   - `TwoPiece`, `Gasket` with alignment lip or magnetic closure (`compilers/gasket.rs:127-338`), `Sandwich`, and sculpted bodies (typing wedge, exterior chamfers, cross-bores) populate `body.ops` → enter **`build_ops`** (`layered.rs:1030-1436`).
   - Complete `BodyOp` inventory (`contracts/rust/src/case.rs:213-306`, 9 variants):
     - **7 2.5D layered ops:** `Extrude`, `UnionPrism`, `SubtractPrism`, `UnionCylinder`, `SubtractCylinder`, `SubtractCone`, `StepRabbet`.
     - **2 trailing 3D ops:** `ClipPlane` (used for **both** typing wedges in `sculpting/wedge.rs:192` **and** chamfers/lips in `sculpting/chamfers.rs:134,228,316`), `CrossBore` (`sculpting/cross_bores.rs:416`).
   - `preview_flat_sheet_mesh` (`layered.rs:465-567`) only matches `CaseKind::Plate && !has_legacy_features && (ops.is_empty() || single linear Extrude)`. Every other body returns `Ok(None)` at `cache.rs:169` and runs full exact `build_case` + `mesh_profile`.
2. **Exact cost centers driving the `~3,500 ms` WASM runtime:**
   - **Exact 2D lineage & self-intersection scans on every intermediate boolean (`contours.rs:776-824`):** Every `pair(a, b, op)` runs `retain_lineage` + `canonical_junctions` + `validate(ring)` (`scan_for_self_intersect_opt`). `contours::union` (`contours.rs:1048`) implements union via `complement(difference(complement(p, frame), add), frame)`, invoking `from_rings` 3× with $O(H^2)$ pairwise hole-disjointness booleans.
   - **Double `topology::assemble` in `build_regions` (`layered.rs:977-985`):** Whenever `body.openings` is non-empty (Split 42 has USB-C / switch / reset openings) and `!allow_multi_shell`, `build_regions` runs `topology::assemble(&before, ...)` purely to verify single-shell connectivity before openings, then runs `topology::assemble(&bands, ...)` a second time.
   - **Exact B-rep assembly (`topology.rs:680-710`, `brep.rs:128-216`):** `caps()` runs `subtract_profile` in both directions at every Z-transition; `partition_points`/`partitions` splits every segment at every T-junction across all Z levels; `wall_patches`/`merge` runs an $O(P^2)$ `patches.iter().position(...)` merge loop; `Region::new` verifies every edge use, vertex link cycle, and divergence-theorem `shell_signed_volume`.
   - **Sequential 3D B-rep `ClipPlane` re-compaction (`brep3d/clip.rs:146-234`):** Each chamfer/wedge `ClipPlane` clips and re-validates the full B-rep via `Region::new`.
   - **Exact tessellation edge-incidence proof (`tessellation.rs:189-194`):** `closed_oriented_shell_triangle_iter` hashes all `3 × T` f64 triangle edges in a `HashMap`.

### 1.2 Why `Renderer.setScene` Takes `~470 ms` on Case Scenes
Audited across [host/scene.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/web/crates/ui-shared/src/viewport_3d/host/scene.rs), [renderer_host/web.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/web/crates/host/src/renderer_host/web.rs), [renderer/src/wasm.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/renderer/src/wasm.rs), [renderer/src/wasm/scene.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/renderer/src/wasm/scene.rs), [renderer/src/wasm/render.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/renderer/src/wasm/render.rs), [renderer/src/geometry.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/renderer/src/geometry.rs), and [renderer/src/contact_shadow.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/renderer/src/contact_shadow.rs):

1. **Full `board_packet` serialization + `SurfaceClipper` re-execution on every edit (`host/scene.rs:251-274`, `renderer/src/wasm/scene.rs:194-381`, `geometry.rs:121-210`):**
   - Even when ONLY 2–4 Case bodies changed and the PCB, Copper, Mask, Silkscreen, 42 STEP models, and 42 Keycaps are 100% identical, `project_source` re-serializes the entire `board_packet` (thousands of `PcbPreview.surfaces`) through `serde_json::Value` → `serde_wasm_bindgen::Serializer::json_compatible()` → JS objects → `serde_wasm_bindgen::from_value` in renderer WASM.
   - `build_scene` then re-tessellates the PCB with Lyon and runs `SurfaceClipper::clip` (`i_overlay` triangle-by-triangle polygon clipping) on EVERY copper trace, pad, mask opening, and silkscreen stroke, then `batch_surfaces`, then `mesh_fingerprint` hashes every vertex only to discover the GPU upload was already identical!
2. **All unchanged bodies, 42 STEP models, and 42 keycaps cross JS/WASM and re-allocate on every `setScene` (`renderer_host/web.rs:1147-1200`, `renderer/src/wasm/scene.rs:650-767`):**
   - `attach_mesh_buffers` copies every `positions`/`normals` slice into fresh JS `Float32Array`s; `read_float_buffer` copies them into renderer `Vec<f32>`; `push_mesh` multiplies every vertex by `Mat4` (even when `transform == Mat4::identity()`), computes `transform.invert().transpose()`, allocates an intermediate `MeshData` (`Vec<[f32; 3]>`), and `push_data` copies it AGAIN into `Vec<Vec3>` before `mesh_fingerprint` hashes every float of ~100 unchanged objects.
3. **Unchanged Case bodies also round-trip through CAD worker IPC (`runtime/src/runtime/exports.rs:290-397`):**
   - `generate_preview_batches` serializes and posts EVERY `PreparedCaseIR` in the assembly to the worker pool on every edit and copies unchanged `plate`/`foam`/gasket `Float32Array`s back across `postMessage` into new `Vec<f32>`s.
4. **Software contact-shadow rasterization (`renderer/src/wasm/ground.rs:244-250`, `contact_shadow.rs:17-56`):**
   - Whenever any Case body changes, `rasterize_contact_shadow` iterates over every triangle of every visible object (including all 42 high-poly STEP models + 42 keycaps ≈ 150k+ triangles) even for vertical/sub-pixel triangles.

### 1.3 Why a Numeric Setting Edit Takes `284 ms` Before `raf2` Paints
Audited across [mechanical_settings/state.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/web/crates/case/src/mechanical_settings/state.rs), [case_viewport.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/web/crates/case/src/case_viewport.rs), [case_draft_preview.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/web/crates/case/src/case_draft_preview.rs), [cad_presentation.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/web/crates/case/src/cad_presentation.rs), and [case_generation_lifecycle.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/web/crates/runtime/src/case_generation_lifecycle.rs):

1. **Synchronous `CoreEngine::resolve_mechanical` on the input frame (`mechanical_settings/state.rs:330-338`):**
   - `use_accepted_resolution` explicitly bypasses its 1-frame `yield_for_paint()` deferral for same-scope edits (`if has_resolved_scope == Some(&key.scope)`), running `captured_case_inputs_cached` + full `CoreEngine::resolve_mechanical` synchronously before the browser can paint `"2.5"` in the input box.
2. **Synchronous `build_draft_case_scene` + `project_source` + `Renderer.setScene` on the input frame (`case_viewport.rs:255-287`, `host/canvas.rs:563-568`):**
   - Because the new snapshot has `exact == None`, `use_case_scenes` immediately constructs a new draft `CadScene` (`build_draft_case_scene`), swaps `displayed_scene` from the crisp prior `CadScene` to the crude draft box, runs `project_source` (full `board_packet` JSON + procedural housings), and runs synchronous `Renderer.setScene` — all inside the same Dioxus render/effect flush before `raf2`!
   - With Wave L's `< 80 ms` fast 2.5D worker preview + `< 25 ms` `Renderer.patchBodies`, replacing an already-displayed same-scope `CadScene` with a crude draft box burns `~200 ms` on the main thread AND visibly degrades the 3D view for ~100 ms for zero benefit. (`build_draft_case_scene` remains valuable ONLY on cold first entry when `retained` is `None`!)
3. **`use_case_keycaps` thrashes `Some(old) → None → Some(new)` on every Case edit (`case_viewport.rs:94-162`):**
   - `CaseKeycapsSource.exact` switches from `Some(old_scene)` to `None` immediately on commit, causing `resolved` memo (`line 147`) to synchronously re-run `runtime.resolve_case_keycaps_preview` on the edit frame and then a second time 80 ms later when the new `CadScene` arrives.
4. **Conservative `AUTO_GENERATION_DEBOUNCE_MS = 175` (`case_generation_lifecycle.rs:20`):**
   - Delays starting the `< 80 ms` fast 2.5D preview by `175 ms` after a committed discrete numeric edit. Lowering to `40 ms` preserves burst coalescing while cutting perceived edit-to-preview latency by `135 ms`.

### 1.4 Gasket Carrier `Pcb → Plate` Fix (`725c5e20e`)
Audited in [planning.rs](file:///home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/core/crates/mechanical/src/mechanical/gasket/internal/planning.rs#L822-L912):
- `plan_supports` skips projected `:gasket-tab/` supports (`line 828`) and excludes `:gasket-tab/` from the `"Saved support ... cannot be discarded"` error check (`line 905`) when `self.carrier == GasketCarrier::Plate`.
- `core/crates/mechanical/src/mechanical/gasket.rs` has tests for `GasketCarrier::Pcb` (`lines 1748-1895`) but lacks a regression test exercising saved `:gasket-tab/` supports across `GasketCarrier::Pcb → GasketCarrier::Plate → GasketCarrier::Pcb`.

---

## 2. Lane Partitioning & Strict File Ownership Matrix

Work splits into **3 strictly disjoint parallel lanes (`L1`, `L2`, `L3`)** with **ZERO overlapping files** (disjoint even at the crate level!), executable simultaneously in separate worktrees, followed by **Coordinator Merge Pass (`Pass XD`)**.

| Lane | Focus | Existing Owned Files | New Files |
|---|---|---|---|
| **L1** | Fast 2.5D layered preview mesh builder for all `BodyOp`s + `ClipPlane` + `regions` (`cad/core`), $O(P)$ `topology::merge()` speedup (`cad/core/src/layered/topology.rs`), cache admission budget & `exact: bool` honesty (`cad/wasm`), `GasketCarrier::Pcb → Plate` regression test (`core/crates/mechanical`) | `cad/core/src/lib.rs`<br>`cad/core/src/layered.rs`<br>`cad/core/src/layered/topology.rs`<br>`cad/core/src/layered/tessellation.rs`<br>`cad/core/src/layered/tests.rs`<br>`cad/core/src/layered/tests/flat_sheet.rs`<br>`cad/wasm/src/model/generated.rs`<br>`cad/wasm/src/model/generated/cache.rs`<br>`cad/wasm/src/model/generated/tests.rs`<br>`core/crates/mechanical/src/mechanical/gasket.rs` | `cad/core/src/layered/preview.rs`<br>`cad/core/src/layered/tests/layered_preview.rs` |
| **L2** | `Renderer.patchBodies` incremental upload, identity `push_mesh` fast-path & `contact_shadow` culling (`renderer`), host-side `base_scene_key` + body diffing (`web/crates/host`), 1-slot warm base-scene cache (`web/crates/ui-shared`) | `renderer/src/wasm.rs`<br>`renderer/src/wasm/scene.rs`<br>`renderer/src/wasm/render.rs`<br>`renderer/src/wasm/ground.rs`<br>`renderer/src/contact_shadow.rs`<br>`renderer/src/wasm/live_preview_tests.rs`<br>`web/crates/host/src/renderer_host/mod.rs`<br>`web/crates/host/src/renderer_host/web.rs`<br>`web/crates/host/src/renderer_host/inert.rs`<br>`web/crates/ui-shared/src/viewport_3d/host/scene.rs`<br>`web/crates/ui-shared/src/viewport_3d/host/canvas.rs` | *(none)* |
| **L3** | Per-body IR hashing & main-thread body mesh cache (`web/crates/runtime`), `CadResult.preview_body_ids` & `exact` flag plumbing (`web/crates/worker-host`), `< 30 ms` Case edit responsiveness: deferred same-scope `resolve_mechanical`, skip redundant draft `setScene` when prior scene exists, stabilize `use_case_keycaps`, `40 ms` debounce (`web/crates/case`, `web/crates/runtime`) | `web/crates/worker-host/src/cad_jobs.rs`<br>`web/crates/worker-host/src/cad_worker/dispatch.rs`<br>`web/crates/worker-host/src/cad_worker/protocol.rs`<br>`web/crates/runtime/src/case_generation_lifecycle.rs`<br>`web/crates/runtime/src/runtime/exports.rs`<br>`web/crates/runtime/src/runtime/state.rs`<br>`web/crates/case/src/case_viewport.rs`<br>`web/crates/case/src/mechanical_settings/state.rs`<br>`web/crates/case/src/cad_presentation.rs` | *(none)* |

**Disjointness check:** `L1 ∩ L2 = ∅`, `L1 ∩ L3 = ∅`, `L2 ∩ L3 = ∅`.  
**Cross-lane ABI compatibility (compiles cleanly before merge):**
- **L2** adds `pub base_scene_key: Option<u64>` and `pub body_hashes: Vec<Option<u64>>` ONLY to `SceneMeshBuffers` (single construction site in `web/crates/ui-shared/src/viewport_3d/host/scene.rs:278`, owned by L2); `SceneMeshEntry` is unchanged.
- **L3** adds `#[serde(default)] pub preview_body_ids: Vec<String>` ONLY to `CadResult` (which derives `Default`; all callers use `..CadResult::default()`); `CadBodyMesh` and `CadScene` struct fields stay 100% unchanged so L2's tests in `host/scene.rs` and all external test fixtures compile untouched!
- **L1** adds `exact: bool` to the JS object returned by `preview_body`; **L3**'s `dispatch.rs` reads it with `.unwrap_or(true)` so L3 compiles & passes tests before L1 merges.

---

## 3. Detailed Lane Specifications

### Lane L1 — Fast 2.5D Layered Preview (`cad/core`, `cad/wasm`) + Gasket Carrier Regression Test (`core/crates/mechanical`)

#### L1.1 General Fast 2.5D Layered Preview Builder (`cad/core/src/layered/preview.rs`, `layered.rs`, `tessellation.rs`, `lib.rs`)
Create `cad/core/src/layered/preview.rs` and export `pub fn preview_layered_mesh(input: &PreparedCaseIR) -> Result<Option<MeshBuffers>, String>` in `cad/core/src/lib.rs` (keeping `preview_flat_sheet_mesh` delegating cleanly to `layered::preview_flat_sheet_mesh` so existing unit tests stay green while `preview_layered_mesh` handles flat sheets AND all general 2.5D layered cases).

1. **Up-front validation & eligibility gate (`preview_layered_mesh`):**
   - Always call `check_coordinates(input)?` first so non-finite / out-of-range coordinates still return `Err(...)` identically to `build_case`.
   - Return `Ok(None)` immediately (clean fallback to exact `build_case`) when:
     - `input.body.pcb_source.is_some()` (imported KiCad PCB source body), OR
     - `input.body.ops` contains any `BodyOp::CrossBore` (arbitrary-axis 3D cylinder bore).
   - If `is_pure_flat_sheet(input)` is true, fast-path directly through `preview_flat_sheet_mesh(input)` (already 2–5 ms).
   - Otherwise dispatch to either:
     - `preview_ops(input)` when `!input.body.ops.is_empty()` (handles all 7 2.5D ops: `Extrude`, `UnionPrism`, `SubtractPrism`, `UnionCylinder`, `SubtractCylinder`, `SubtractCone`, `StepRabbet` + trailing `BodyOp::ClipPlane`s for typing wedges & chamfers), OR
     - `preview_regions(input)` when `input.body.ops.is_empty()` (handles Split 42's flagship `CaseKind::Tray` / `CaseKind::Lid` / `CaseKind::Plate` with `regions.outer`, `holes`, `cavities`, `gaskets`, `mounts` [Boss + Hole], `body.features` [`SupportPrism`, `RoundSeat`, `ConicalSeat`], `body.openings`, and blind-receiver roof checks!).

2. **Fast raw-`Polyline<f64>` 2D boolean engine (inside `preview.rs`, zero new crates):**
   - Work directly on lightweight `struct PreviewRegion { outer: Polyline<f64>, holes: Vec<Polyline<f64>>, bounds: [f64; 4] }` (using `cavalier_contours::polyline::*` already in `cad/core/Cargo.toml`) — **omitting** `contours::Source` lineage tracking, `retain_lineage`, `canonical_junctions`, and per-step `scan_for_self_intersect_opt`.
   - Use `PREVIEW_POS_EPS: f64 = 1e-6` and `PlineBooleanOptions { pos_equal_eps: PREVIEW_POS_EPS, collapsed_area_eps: Some(1e-8), ..Default::default() }`.
   - **Direct `union_preview` (NO `complement` / `frame` round-trip!):**
     - Union a positive `Polyline` (or `PreviewProfile`) directly against existing `PreviewRegion`s:
       - Regions whose AABB is disjoint from the added ring pass through untouched in $O(1)$.
       - Overlapping regions merge `outer` via `BooleanOp::Or` and subtract the added ring from any overlapping `holes` via `BooleanOp::Not` (splitting/re-homing holes only for touched regions).
       - Eliminates the exact path's 3× `from_rings` + $O(H^2)$ hole-check overhead!
   - **Direct `difference_preview`:**
     - Same AABB fast-path: disjoint regions and disjoint holes skip Cavalier completely.
     - Merge overlapping holes + cutter with `BooleanOp::Or`, then `BooleanOp::Not` against `outer`.
     - On `BooleanResultInfo::InvalidInput` or unexpected touching-void failure, return `Ok(None)` so exact `build_case` owns the error/geometry decision.
   - **Exact parity on Z-band construction:**
     - Reuse `snap_spans` / `snap_heights` (`layered.rs:1473-1523`) so Z-interval snapping matches exact `build_ops` / `build_regions` bit-for-bit.
     - Deduplicate band profiles by active-feature bitmask (`HashMap<Vec<bool>, PreviewProfile>`) and **merge consecutive identical-profile non-cone bands** before meshing so vertical walls have zero unnecessary Z-seams.
     - Support `StepRabbet` via `Polyline::parallel_offset_opt(-inset.abs(), ...)` (matching `contours::offset_ring`), `SubtractCone` / `ConicalSeat` via strictly-contained conical hole bands (`r(low) → r(high)`), and `regions.gaskets` via annular gasket cutter subtraction.
     - For `regions.cavities`: keep the prepared vertices directly as a linear `Polyline` (skipping `contours::cavity_polygon`'s tangent-fillet arc recovery — the prepared cavity vertices are already sampled along the fillet chords!).

3. **Direct exposed-cap + wall triangle emission (zero `topology::assemble`, zero `Region::new`, zero edge-hash proof):**
   - **Arc discretization (`sample_polyline`):** Convert each `Polyline<f64>` ring into `Vec<Point2<f64>>` once per unique ring using chord deflection `PREVIEW_DEFLECTION_MM = 0.15` and `PREVIEW_ANGULAR_RAD = 0.5` (minimum 12 segments for full circles, 2 for arcs > π/2), with consecutive duplicate-point collapse within `1e-6 mm`.
   - **Exposed horizontal caps at each Z-level `z_i`:**
     - If `below` is empty → `exposed_down = above` ($O(1)$, no boolean!).
     - If `above` is empty → `exposed_up = below` ($O(1)$, no boolean!).
     - If `below` and `above` share the same profile pointer/index → skip both caps ($O(1)$!).
     - Otherwise compute `exposed_up = subtract_preview(&below, &above)` (facing `+Z`) and `exposed_down = subtract_preview(&above, &below)` (facing `-Z`) using the fast raw-`Polyline` engine.
     - Triangulate each exposed cap region using the existing shared `tessellation::triangulate_planar_rings(rings)` (Spade CDT + exterior parity flood). If `triangulate_planar_rings` returns `Err(CapError::Constraint(_))`, return `Ok(None)` (clean fallback to exact B-rep).
     - Emit zero internal coplanar caps inside the solid (preserving clean `Section`, `Wireframe`, and `Hybrid` display!).
   - **Vertical & conical band walls:**
     - For each merged band `[low, high]`:
       - Non-cone rings: emit CCW outward quads `(a_low, b_low, b_high)` + `(a_low, b_high, a_high)` along outer rings and CW inward quads along hole rings.
       - Active cone hole rings (`SubtractCone` / `ConicalSeat`): verify the cone circle at `max(r_low, r_high)` is strictly inside the band's outer and disjoint from non-coaxial holes (else return `Ok(None)`), then emit a matched `N`-segment conical frustum quad strip between `r(low)` at `low` and `r(high)` at `high` (same `N` and start angle `0.0` as the cap holes!).
     - **Lightweight 1D T-junction insertion on horizontal cap/wall boundaries:** At each Z-level `z_i` where both a wall ring and an exposed cap ring meet, collect the X-sorted cap vertices at `z_i` and split any straight wall segment containing an interior cap vertex within `1e-5 mm` so wall and cap edges match without hairline cracks.

4. **Fast 3D `BodyOp::ClipPlane` triangle-soup clipping (`TypingWedge` & `Chamfer` support):**
   - Collect the 2.5D layered mesh triangles as `Vec<[Point3; 3]>` (in local body space, before applying `body.pose`).
   - For each trailing `BodyOp::ClipPlane { origin, normal, .. }`:
     - Validate finite non-zero `normal` (unitize `n_hat`; `sd(p) = (p - origin).dot(n_hat)`).
     - Early-out if `max_sd <= 1e-7` (plane doesn't touch solid); return `Err("ClipPlane removes entire solid")` if `min_sd >= -1e-7`.
     - Clip every triangle against `sd <= 0` via standard 3-case Sutherland-Hodgman (all inside → keep; 1 inside → 1 tri; 2 inside → 2 tris; record directed cut segment `[p_enter, p_exit]` on `sd == 0` with right-hand orientation around `n_hat`).
     - Stitch directed cut segments (matching endpoints within `1e-5 mm`) into closed planar loops on the clip plane; if any open/branching loop occurs, return `Ok(None)` (clean fallback to exact `brep3d::clip`).
     - Project stitched loops into the clip plane's orthonormal `(u_hat, v_hat)` basis, group outer vs hole loops by signed area/containment, triangulate with `tessellation::triangulate_planar_rings`, and append cap triangles oriented along `+n_hat`!
   - Finally, transform all triangles by `body.pose` (`crate::mesh::place_triangle`) and push into `MeshBuffers` via `crate::mesh::push_generated_triangle`.

5. **Unit & parity tests (`cad/core/src/layered/tests/layered_preview.rs`, `layered/tests.rs`, `layered/tests/flat_sheet.rs`):**
   - Verify `preview_layered_mesh` returns `Ok(Some(mesh))` and matches `mesh_profile(&build_case(ir))` on bounding box (`≤ 0.05 mm`) and signed volume (`≤ 0.5%`, accounting for preview chord discretization on circles) across:
     1. Legacy `CaseKind::Tray` with cavity, bosses, holes, `SupportPrism` lands, `RoundSeat`, `ConicalSeat`, and `openings` (matching Split 42 `bottom`),
     2. Legacy `CaseKind::Lid` with window hole, cavity, gasket seat, mounts, and openings (matching Split 42 `top-case`),
     3. `BodyOp` two-piece shell with `Extrude` + `SubtractPrism` + `StepRabbet` (`inset > 0` and `inset < 0`) + `UnionCylinder` + `SubtractCylinder` + `SubtractCone`,
     4. Sculpted `BodyOp` body with typing-wedge `ClipPlane` + multi-edge chamfer `ClipPlane`s,
     5. Non-identity `Pose3` transformation,
     6. Clean `Ok(None)` fallback on `BodyOp::CrossBore` and `body.pcb_source.is_some()`,
     7. Invalid coordinate error parity (`Err(...)`, not `Ok(None)`).

#### L1.2 Cache Admission Fix, Exact Upgrade & `exact: bool` Honesty (`cad/wasm/src/model/generated/{cache.rs,tests.rs}`, `generated.rs`)
1. **Fix large-body cache admission (`cad/wasm/src/model/generated/cache.rs:14-62` — B-rep Investigation Rank #1):**
   - Split42's `bottom`, `top-case`, and `bottom-foam` currently exceed `CACHE_TOPOLOGY = 8192` individually and miss **10/10** immediate same-key repeats (`brep-speedup-investigation.md`).
   - Raise `CACHE_TOPOLOGY` from `8192` to `65536` (with per-entry admission ceiling `<= 32768` topology units, total `CACHE_BYTES = 64 MiB`, `CACHE_ENTRIES = 64`, `CACHE_SOLIDS = 256`, and bounded LRU eviction) so Split 42's housings and foams remain warm across repeat `preview_body`, `analysis_body`, `export_stl`, and `export_step` calls.
   - Add a unit test in `cad/wasm/src/model/generated/tests.rs` verifying that an exact model with `> 8192` topology units is admitted into `CACHE` and hits `100%` on immediate repeat.
2. **Cache hookup (`cad/wasm/src/model/generated/cache.rs`):**
   - Rename `allow_fast_sheet` parameter in `load` (`line 154`) to `allow_fast_preview`.
   - At `line 169`: call `boardstudio_cad::preview_layered_mesh(ir)?` instead of `preview_flat_sheet_mesh(ir)?`.
   - Keep `CachedBody.model = None` for fast preview entries so `lookup(geometry, None)` (`lines 139-142`), `body(..., allow_fast_preview=false)`, `analysis_body`, `stl_model`, and `export_cached_assembly` ALL transparently upgrade to exact B-rep via `load_exact → build_case(ir)`!
3. **`cad/wasm/src/model/generated.rs`:**
   - Update `preview_body_data` to return `Result<(std::rc::Rc<MeshData>, bool), String>` where the `bool` is `entry.model.is_some()` (`exact`).
   - In `preview_body` (`lines 69-84`): build the JS return object via `mesh_to_js(&mesh)?` and set `"exact"` to `JsValue::from_bool(exact)` on that object (leaving `mesh_to_js` itself unchanged so `build_case` / `build_assembly` / `smoke.html` strict contracts remain untouched!).
   - Keep `cad/wasm/src/model/generated/tests.rs` passing and add `exact_consumers_upgrade_mesh_only_layered_case_entries`:
     - Verify `preview_body_data(&tray_with_features, scope, true, ...)` returns `(mesh, false)` (fast 2.5D preview, `model.is_none()`),
     - Verify `preview_body_data(&two_piece_with_rabbet_and_clip, scope, true, ...)` returns `(mesh, false)`,
     - Verify `ExportStep` (`step_only_data`), `ExportStl` (`export_stl_body_data`), `Exact` (`full_assembly_data`), and `AnalyzeGeneratedBody` (`generated_body_analysis_data`) all upgrade the entry to `model.is_some()` and match cold `build_case` output bit-for-bit, after which `preview_body_data(..., true, ...)` returns `(exact_mesh, true)`!

#### L1.2b Exact B-rep `topology::merge()` $O(P)$ Adjacency Index (`cad/core/src/layered/topology.rs:594-632`)
- Replace the `patches.iter().position(...)` + `patches.remove(index)` $O(P^2)$ loop in `topology::merge()` with an edge-to-patch adjacency map (`HashMap<usize, Vec<usize>>` + `Option<Patch>` vec preserving LIFO seed order & deterministic wire order), eliminating quadratic wall-patch merge work on Split 42's 52-feature housings while keeping exact B-rep topology identical!

#### L1.3 Regression Test for `GasketCarrier::Pcb → Plate` Fix (`core/crates/mechanical/src/mechanical/gasket.rs`)
Add test `switching_gasket_carrier_pcb_to_plate_and_back_preserves_saved_pcb_tab_supports` in `core/crates/mechanical/src/mechanical/gasket.rs` (`mod tests`, right after `split_floating_pcb_gasket_synthesizes_tabs_and_magnets_per_half`):
1. Build a switched board configured with `GasketCarrier::Pcb` (`PoronStrip`, `Plated`, `cherish_compression()`, `Screws`) and resolve via `crate::mechanical::resolve(&doc, &contours)`. Assert `!assembly.generation_blocked` and capture the resolved `:gasket-tab/` supports as saved `MechanicalGasketAnchor` entries (`placement: Some(GasketPlacement::User)`) in `doc.mechanical.internal_gasket.supports`.
2. Switch `carrier` on `EnclosureArchitecture::Gasket` from `GasketCarrier::Pcb` to `GasketCarrier::Plate` while keeping those saved `:gasket-tab/` entries in `internal_gasket.supports`. Resolve via `crate::mechanical::resolve(&doc, &contours)` and assert:
   - `!assembly.generation_blocked`,
   - zero `Severity::Error` diagnostics (specifically no `"Saved support ... cannot be discarded"` error),
   - resolved `assembly.gasket_supports` are Plate-edge supports (none containing `":gasket-tab/"`),
   - `crate::case::prepare(&assembly.case)` succeeds, and
   - the saved `:gasket-tab/` entries in `doc.mechanical.internal_gasket.supports` remain intact.
3. Switch `carrier` back from `GasketCarrier::Plate` to `GasketCarrier::Pcb`, resolve again, and assert `!assembly.generation_blocked`, the `:gasket-tab/` supports are active and match the saved user anchors/dimensions, and `crate::case::prepare(&assembly.case)` succeeds.

#### L1 Verification Commands (Crate-Scoped)
```bash
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
rustfmt cad/core/src/lib.rs cad/core/src/layered.rs cad/core/src/layered/topology.rs cad/core/src/layered/tessellation.rs cad/core/src/layered/preview.rs cad/core/src/layered/tests.rs cad/core/src/layered/tests/flat_sheet.rs cad/core/src/layered/tests/layered_preview.rs cad/wasm/src/model/generated.rs cad/wasm/src/model/generated/cache.rs cad/wasm/src/model/generated/tests.rs
cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad -p boardstudio-cad-wasm
cargo check --manifest-path cad/Cargo.toml --target wasm32-unknown-unknown -p boardstudio-cad -p boardstudio-cad-wasm
cargo clippy --manifest-path cad/Cargo.toml -p boardstudio-cad -p boardstudio-cad-wasm --all-targets -- -D warnings
cargo test -p boardstudio-core-mechanical switching_gasket_carrier_pcb_to_plate_and_back_preserves_saved_pcb_tab_supports
cargo clippy -p boardstudio-core-mechanical --all-targets -- -D warnings
```

---

### Lane L2 — Incremental Renderer Upload (`Renderer.patchBodies`), Upload/Shadow Fast-Paths & Host Diffing (`renderer`, `web/crates/host`, `web/crates/ui-shared`)

#### L2.1 `Renderer.patchBodies`, Identity `push_mesh` Fast-Path & Fast Contact Shadows (`renderer/src/`)
1. **Shared body-to-`SceneObject` builder & identity-transform `push_mesh` (`renderer/src/wasm/scene.rs`):**
   - Extract `pub(super) fn build_body_object(body: BodyInput, theme: &str, view: &str, selected_layer: &str, hidden: &[String], mechanical_stack: &[StackLayerInput]) -> Result<Option<SceneObject>, JsValue>` from `build_scene`'s `for body in input.bodies` loop (`lines 448-517`) so `build_scene` and `patch_bodies` share 100% identical color, roughness, metallic, `is_component`, `groups`, `explode`, and `lines` rules (zero duplication!).
   - Optimize `push_mesh` (`lines 650-718`): construct `SceneObject` directly from `MeshInput` (eliminating the intermediate `MeshData` `Vec<[f32; 3]>` allocation + second copy in `push_data`), and add an explicit `transform == Mat4::identity()` fast-path that converts `positions`/`normals` directly into `Vec<Vec3>` without `Mat4 * Vec4`, `transform.invert().transpose()`, or per-normal `normalize()`.
2. **Incremental `#[wasm_bindgen(js_name = patchBodies)]` (`renderer/src/wasm.rs`, `renderer/src/wasm/render.rs`):**
   - Define `BodyPatchInput`:
     ```rust
     #[derive(Default, Deserialize)]
     #[serde(rename_all = "camelCase", default)]
     struct BodyPatchInput {
         revision: u64,
         theme: String,
         view: String,
         selected_layer: String,
         hidden: Vec<String>,
         remove_ids: Vec<String>,
         upsert_bodies: Vec<BodyInput>,
         mechanical_stack: Vec<StackLayerInput>,
     }
     ```
   - Implement `Renderer::patch_bodies(&mut self, value: JsValue) -> Result<bool, JsValue>`:
     - Deserialize `BodyPatchInput`; if `is_stale_scene_revision(self.revision, input.revision)`, return `Ok(false)`.
     - Build all new `SceneObject`s from `input.upsert_bodies` **before** mutating `self.objects` (atomic validation: a bad packet leaves the accepted scene untouched!).
     - Drop any `self.objects` whose `id` is in `input.remove_ids`.
     - For each built `SceneObject`: compute `fingerprint = mesh_fingerprint(&item)`; if an existing `RenderObject` in `self.objects` has the same `id` (and not a PCB/model object):
       - If `old.groups == item.groups && old.fingerprint == fingerprint`, reuse its GPU buffers in place (updating `old.explode` and resetting `old.pose = Mat4::identity()`);
       - Otherwise replace it with `self.upload(item, fingerprint)`.
       - If no existing `RenderObject` matches `id`, push `self.upload(item, fingerprint)`.
     - Update `self.revision = input.revision`, `self.mechanical_stack = input.mechanical_stack`, clear `self.focused_ids`, `self.transient_board`, `self.proxies`, `self.live_highlights`, `self.live_preview_active = false`.
     - Recompute `object.explode` on every `RenderObject` from the updated `self.mechanical_stack` (preserving exploded-view offsets on unchanged PCB/models/keycaps when stack heights shift!).
     - Recompute `self.bounds_center` and `self.bounds_radius` from cached per-object **`local_aabb`** (`O(objects.len())`, zero vertex scan!).
     - Call `self.apply_state()` and `self.update_camera()` (always preserving camera pose!). Return `Ok(true)`.
3. **Contact-shadow & ground bounds fast-path (`renderer/src/contact_shadow.rs`, `renderer/src/wasm/ground.rs`):**
   - In `contact_shadow::rasterize_contact_shadow` (`contact_shadow.rs:17-56`): skip triangles whose projected 2D shadow-grid area `area.abs() < 0.25` (eliminates vertical walls and sub-texel micro-triangles from 42 STEP switch models, which contribute zero coverage to the 128×128 contact shadow!), and early-skip triangles whose projected AABB falls completely outside `[0, size)`.
   - In `ground.rs:244-250`: skip objects whose `local_aabb` is entirely above the shadow falloff cap or outside `shadow_rect`, and avoid redundant `Vec` allocations.
4. **Native renderer tests (`renderer/src/wasm/live_preview_tests.rs`):**
   - Add unit tests covering:
     - `build_body_object` identity-transform fast-path produces bit-identical `positions`/`normals` vs matrix path,
     - `BodyPatchInput` upsert/remove semantics, stale-revision rejection, unchanged PCB/model retention, and updated `mechanical_stack` explode offsets,
     - `rasterize_contact_shadow` skips vertical/zero-area triangles while preserving horizontal footprint coverage.

#### L2.2 Host-Side Base-Scene Tracking & Incremental Body Diffing (`web/crates/host/src/renderer_host/{mod,web,inert}.rs`)
1. **`web/crates/host/src/renderer_host/mod.rs`:**
   - Extend `SceneMeshBuffers`:
     ```rust
     #[derive(Clone, Default)]
     pub struct SceneMeshBuffers {
         pub bodies: Vec<SceneMeshEntry>,
         pub models: Vec<SceneMeshEntry>,
         /// Fingerprint of everything outside `bodies` and `mechanicalStack`
         /// (`board`, `models`, `moduleBodies`, `reference`, `theme`, `boardStyle`).
         /// When equal to the canvas's currently uploaded base key, the host uses
         /// `Renderer.patchBodies` instead of full `setScene`.
         pub base_scene_key: Option<u64>,
         /// Optional per-body content hashes parallel to `bodies` for O(1) diffing.
         pub body_hashes: Vec<Option<u64>>,
     }
     ```
2. **`web/crates/host/src/renderer_host/web.rs`:**
   - Track on `Canvas`:
     - `uploaded_base_key: RefCell<Option<u64>>`
     - `uploaded_bodies: RefCell<Vec<(SceneMeshEntry, Option<u64>)>>`
     - `saved_scene_source: RefCell<Option<(serde_json::Value, Option<SceneMeshBuffers>, u64)>>` (lightweight Rust-owned replay source for `webglcontextrestored` — avoids mutating or retaining stale JS `Float32Array` packets on every `patchBodies`!).
   - Clear `uploaded_base_key`, `uploaded_bodies`, and `saved_scene_source` on `dispose_canvas`.
   - In `submit_scene_with_meshes_keyed` (`lines 341-383`):
     - Check if incremental patching applies:
       - `let Some(meshes) = meshes` AND `let Some(base_key) = meshes.base_scene_key`
       - AND `*self.canvas.uploaded_base_key.borrow() == Some(base_key)`
       - AND `input.get("kind").and_then(Value::as_str) == Some("assembly")`
       - AND `self.canvas.has_method("patchBodies")` (graceful fallback to full `setScene` for test mock renderers that only implement `setScene`!).
     - When eligible:
       - Diff `uploaded_bodies` against `meshes.bodies` (paired with `meshes.body_hashes`):
         - A body entry is **unchanged** iff an entry with the same `id` existed in `uploaded_bodies` with identical `(name, color, explosion_group)` AND either:
           - `(old_hash.is_some() && old_hash == new_hash)`, OR
           - `(Rc::ptr_eq(&old.positions, &new.positions) && Rc::ptr_eq(&old.normals, &new.normals) && opt_rc_eq(&old.colors, &new.colors) && opt_rc_eq(&old.lines, &new.lines))`.
         - Collect `remove_ids` (IDs in `uploaded_bodies` absent from `meshes.bodies`) and `upsert_bodies` (only changed or newly added entries in `meshes.bodies`).
       - Build a minimal JS `BodyPatchInput` object: `revision`, `theme`, `view`, `selectedLayer`, `hidden`, `mechanicalStack` (only this tiny array passes through `json_to_js` — **ZERO `board_packet` conversion!**), `removeIds`, and `upsertBodies` (converting ONLY changed bodies with `mesh_entry_to_js`!).
       - Invoke `self.call("patchBodies", &[patch])`.
       - On `accepted == true`: update `uploaded_bodies`, `saved_scene_source`, `scene_key`, clear live preview slot, increment `data-scene-submissions` (and set `data-body-patches` counter for benchmark observability!), and schedule rAF!
     - On full `setScene` path: populate `uploaded_base_key`, `uploaded_bodies`, and `saved_scene_source` identically.
     - In `Canvas::replay` (`webglcontextrestored`, `lines 1028-1044`): materialize the full `setScene` packet on demand from `saved_scene_source` (falling back to `packets[0]` for `mount()` test seam).
   - Keep `web/crates/host/src/renderer_host/inert.rs` in sync (no signature changes needed).

#### L2.3 1-Slot Warm Base-Scene Cache & `base_scene_key` in `ui-shared` (`web/crates/ui-shared/src/viewport_3d/host/{scene,canvas}.rs`)
1. **`web/crates/ui-shared/src/viewport_3d/host/scene.rs`:**
   - Compute a deterministic `base_scene_key: Option<u64>` for `ViewportSource::Case` hashing:
     - `theme`, `board_style`,
     - `preview` identity (`SameRc` pointer / `content_fingerprint` + `board_reference` presence),
     - `model_rows` delivered models (`(id, Rc::as_ptr(&mesh), matrix)`),
     - `board.thickness` + `contours` pointer/hash (when `preview.is_none()`),
     - `keycaps_preview` identity (`(generation, scope)`),
     - `proc_top` + `document.id` + `board.id` + `delivered_parts` + `cad_keycap_parts` (when PCB/part geometry changes).
   - Add a 1-slot `thread_local! static WARM_BASE_SCENE: RefCell<Option<WarmBaseScene>>` storing `{ key: u64, board_json: Value, reference_json: Value, module_bodies_json: Value, procedural_bodies: Vec<SceneMeshEntry>, models: Vec<SceneMeshEntry>, base_layers: Vec<(String, String)> }` (cleared inside `clear_warm_projection_cache()`).
   - On a `WARM_BASE_SCENE` hit for `ViewportSource::Case`:
     - Skip `board_packet(...)` JSON serialization completely (clone the cached `Value` — or even better, store `Rc<Value>` / lightweight clone without walking thousands of `PcbSurface` structs!),
     - Skip `procedural_layout_bodies_filtered(...)` completely (reuse cached `Rc<[f32]>` `SceneMeshEntry`s — identical `Rc::ptr_eq`!),
     - Skip `model_entries(...)` completely (reuse cached `models`!),
     - Project ONLY `scene.result.bodies` + `append_keycap_bodies` (reusing cached keycap `SceneMeshEntry`s via `Rc` when `keycaps_preview` generation is unchanged!).
   - Compute fast `body_hashes: Vec<Option<u64>>` for Case `bodies` in `body_entry` (hashing `positions`/`normals` bytes with `DefaultHasher`, `< 0.1 ms` per body; and for procedural/keycap bodies reusing `Rc::ptr_eq` with `None` or cached hash).
   - Populate `SceneMeshBuffers { bodies, models, base_scene_key, body_hashes }`.
   - Add unit tests in `host/scene.rs` verifying:
     - Two `CadScene`s for the same PCB/models/keycaps with one modified Case body produce **identical `base_scene_key`** and matching `body_hashes` for unchanged bodies,
     - Changing `theme`, `preview`, or `model_rows` changes `base_scene_key` (forcing full `setScene`),
     - `clear_warm_projection_cache()` clears `WARM_BASE_SCENE`.
2. **`web/crates/ui-shared/src/viewport_3d/host/canvas.rs`:**
   - Ensure `use_renderer_updates` continues to call `host.submit_scene_with_meshes_keyed(...)` seamlessly (the host routes transparently to `patchBodies` vs `setScene`), and verify `applied_live_preview`/`applied_handles` reset rules remain intact.

#### L2 Verification Commands (Crate-Scoped)
```bash
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
cargo test --manifest-path renderer/Cargo.toml
cargo check --manifest-path renderer/Cargo.toml --target wasm32-unknown-unknown
cargo clippy --manifest-path renderer/Cargo.toml --all-targets -- -D warnings
cargo test -p boardstudio-web-host -p boardstudio-web-ui-shared
cargo check --target wasm32-unknown-unknown -p boardstudio-web-host -p boardstudio-web-ui-shared
cargo clippy -p boardstudio-web-host -p boardstudio-web-ui-shared --all-targets -- -D warnings
```

---

### Lane L3 — Per-Body Worker Reuse (`worker-host`, `runtime`) & `< 30 ms` Case Edit Responsiveness (`web/crates/case`, `web/crates/runtime`)

#### L3.1 Per-Body IR Hashing & Main-Thread Body Mesh Reuse + `preview_body_ids` Honesty (`web/crates/worker-host`, `web/crates/runtime`)
1. **`web/crates/worker-host/src/cad_jobs.rs`, `cad_worker/dispatch.rs`, `cad_worker/protocol.rs`:**
   - Add `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub preview_body_ids: Vec<String>` to `CadResult` (`cad_jobs.rs:193-210`).
   - In `cad_worker/dispatch.rs:209-237` (`CadOperation::Preview`):
     - After `invoke("preview_body", ...)`, read `let exact = get(&output, "exact").ok().and_then(|v| v.as_bool()).unwrap_or(true);`.
     - If `!exact`, push `JsValue::from_str(&body.body.id)` into a `preview_body_ids: Array` and set `"previewBodyIds"` on the reply `result` object when non-empty.
   - In `cad_worker/protocol.rs:75-123` (`decode_result`):
     - Decode optional `"previewBodyIds"` (`Vec<String>`, defaulting to `Vec::new()`) into `CadResult.preview_body_ids`.
2. **Per-body geometry fingerprint & bounded per-scope body mesh cache (`web/crates/runtime/src/runtime/state.rs`, `exports.rs`, `case_generation_lifecycle.rs`):**
   - In `PreviewState` (`runtime/src/runtime/state.rs:329-343`):
     - Add `pub(super) case_body_mesh_cache: RefCell<VecDeque<(Scope, [u8; 32], CadBodyMesh, bool /* fast_preview */)>>` (bounded to `64` entries across intra-project scopes; evicted ONLY on `project_changed` / `closed`, retaining warm body meshes across intra-project `instance_id` / workspace switches per `AGENTS.md`!).
   - In `runtime/src/runtime/exports.rs`:
     - Add `fn body_geometry_fingerprint(ir: &PreparedCaseIR) -> Option<[u8; 32]>`: clones/normalizes `revision = 0`, `body.id = ""`, `body.name = ""`, `body.board_id = ""`, `body.material_id = None` (exact structural match to `cad/wasm/src/model/generated/cache.rs::geometry_key`) and hashes via `content_fingerprint`.
     - In `generate_preview_batches` (`lines 290-397`):
       - Before building worker batches, look up each `(index, body)` in `self.previews.case_body_mesh_cache` by `(scope, body_geometry_fingerprint(body))`.
       - On hit: clone the cached `CadBodyMesh` (stamping current `body.body.id` and `body.body.name`) directly into `meshes` (and record `body.body.id` in `preview_body_ids` if `fast_preview == true`) — **skipping worker serialization and `postMessage` completely!**
       - Dispatch **only cache-missed bodies** to `case_preview_worker` slots! If all bodies hit (e.g., Undo or non-geometric edit), skip worker dispatch entirely and return immediately!
       - After worker replies land, insert every newly built `(scope, hash, mesh, is_fast_preview)` into `case_body_mesh_cache` (evicting oldest beyond 64 entries) and populate `CadResult.preview_body_ids`.
   - In `case_generation_lifecycle.rs`:
     - Add helper `pub fn is_fast_preview(&self) -> bool { !self.result.preview_body_ids.is_empty() }` on `CadScene`.
     - Reduce `AUTO_GENERATION_DEBOUNCE_MS` (`line 20`) from `175` to `40` ms (update test `only_edits_with_a_completed_scene_in_scope_wait_for_debounce` at `line 561-564`).
   - Add unit tests in `runtime/src/runtime/exports.rs`:
     - Unchanged bodies (`plate`, `plate-foam`) hit `case_body_mesh_cache` on a second `generate_preview_batches` call and are NOT sent to the mock `CadWorker`, while modified bodies (`bottom`, `top-case`) ARE dispatched and cached.
     - `project_changed` / `close()` clears `case_body_mesh_cache`, while intra-project scope switch retains it.
     - `preview_body_ids` propagates cleanly through `generate_preview_batches` onto `CadResult` and `CadScene::is_fast_preview()`.

#### L3.2 Sub-30ms Case Setting Edit Responsiveness (`web/crates/case/src/{case_viewport,mechanical_settings/state,cad_presentation}.rs`)
1. **Skip redundant synchronous `build_draft_case_scene` + `setScene` when a completed same-scope scene is already displayed (`web/crates/case/src/case_viewport.rs:230-289`):**
   - In `use_case_scenes`:
     - Identify `retained_same_scope = retained.as_ref().filter(|scene| scene.exact && scene.scope == *scope).cloned();`
     - Only trigger `draft_owner` when **`live_preview && exact.is_none() && retained_same_scope.is_none()`** (cold first entry before any worker Case scene exists for this scope!).
     - When `retained_same_scope.is_some()` and `exact.is_none()` (a same-scope Case setting edit just committed): `displayed` stays `retained_same_scope`! Zero synchronous `build_draft_case_scene`, zero `project_source`, zero `setScene` on the input frame, and zero crude-box flash!
     - `exact` remains `None` until the current snapshot's worker `CadScene` lands (preserving handle/collision/export staleness safety!).
   - **Eliminate `use_case_keycaps` thrash on same-scope edits (`case_viewport.rs:114-162, 312-315`):**
     - Pass `keycaps_scene = exact_scene.clone().or_else(|| retained_same_scope)` into `use_case_keycaps(...)` so `CaseKeycapsSource.exact` stays equal to the prior `Rc<CadScene>` during the ~80 ms worker preview turn instead of flipping `Some → None → Some` and running `resolve_case_keycaps_preview` twice per edit!
   - Update unit test `draft_is_display_only_and_current_exact_scene_replaces_it` (`case_viewport.rs:808-870`) to assert:
     - Cold (`retained = None`, `live_preview = true`): displays `draft` (`!draft.exact`), handles/collisions gated.
     - Warm same-scope edit (`retained = Some(previous)` with `previous.exact && previous.scope == scope`, stale token): displays `previous` (skips draft rebuild!) while `exact` stays `None`.
     - Current scene lands: displays `exact` and enables handles/collisions.
2. **Defer `CoreEngine::resolve_mechanical` past frame 1 on same-scope edits (`web/crates/case/src/mechanical_settings/state.rs:312-383`):**
   - On `wasm32`, remove the synchronous same-scope escape hatch at `lines 330-338` (`if has_resolved_scope.borrow().as_ref() == Some(&key.scope)`).
   - Always resolve cache misses (`try_resolved_mechanical_cached` == `None`) asynchronously after `boardstudio_web_runtime::platform::yield_for_paint().await`!
   - While that 1-frame deferred resolution is pending for the **same `scope`** (`deferred.as_ref().filter(|(resolved, _)| resolved.scope == key.scope)`), return `(false, previous_same_scope_assembly)` so:
     - `resolution_settled` is `false` (blocking premature `generation_ready` until the new snapshot's diagnostics finish resolving after frame 1 paint),
     - Inspector stack/gasket/mount rows retain the previous same-scope assembly for that single 16 ms frame (zero layout shift or empty-state flicker!),
     - And the click/Enter/Blur frame skips `CoreEngine::resolve_mechanical` (`~40–60 ms`) completely so `"2.5"` paints in `< 20–30 ms`!
3. **Expose honest preview mode attribute (`web/crates/case/src/cad_presentation.rs:799-801`):**
   - On the Case status `<p role="status">`, add:
     ```rust
     "data-cad-preview-mode": current_scene.as_ref().map_or("none", |scene| {
         if !scene.exact { "draft" }
         else if scene.is_fast_preview() { "fast-2.5d" }
         else { "exact" }
     }),
     ```
   - Keep `title` text (`"Exact case geometry ready."`) completely unchanged so all existing E2E / drag / qualification browser scripts remain 100% compatible.

#### L3 Verification Commands (Crate-Scoped)
```bash
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
cargo test -p boardstudio-web-worker-host -p boardstudio-web-runtime -p boardstudio-web-case
cargo check --target wasm32-unknown-unknown -p boardstudio-web-worker-host -p boardstudio-web-runtime -p boardstudio-web-case
cargo clippy -p boardstudio-web-worker-host -p boardstudio-web-runtime -p boardstudio-web-case --all-targets -- -D warnings
```

---

## 4. Coordinator Merge Pass (`Pass XD`) & Full Verification

After `L1`, `L2`, and `L3` complete their crate-scoped checks:

1. **Sequential merge into the integration branch** (`L1` → `L2` → `L3`; zero file conflicts guaranteed by crate-level disjointness) and immediately `git worktree remove` each merged worktree. Verify `df -h .` keeps `> 50 GiB` free.
2. **Cross-lane integration & hygiene pass:**
   - Confirm L1's `preview_body` `exact: bool` flows cleanly through L3's `dispatch.rs` → `protocol.rs` → `CadResult.preview_body_ids` → `data-cad-preview-mode="fast-2.5d"`.
   - Confirm L3's `case_body_mesh_cache` + L2's `WARM_BASE_SCENE` + `Renderer.patchBodies` compose cleanly so editing `Free thickness: 2 → 2.5` only dispatches changed bodies to workers and submits a single `Renderer.patchBodies` call (`data-body-patches` increments by 1, zero `SurfaceClipper` rework).
   - Verify `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`, zero new `Closure::wrap`/`.forget()` in UI, zero `ReactiveSlot` self-reads, downward-only `ui-shared::viewport_3d`, and surgical `rustfmt` on modified `cad/` files.
3. **Read-only architectural review** (separate Claude review delegate with `isolation: "shared"` over the combined Wave L diff) before final closeout.
4. **Full repo, tooling, browser, live-drag, release build & Split 42 Case edit benchmark gates** (under explicit FD 9 blocking lock):
   ```bash
   exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
   export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
   python3 scripts/check.py repo tooling
   python3 scripts/check.py > .evidence/wave-l-check.log 2>&1
   python3 scripts/run-drag-browser.py --suite case-live > .evidence/wave-l-case-live.log 2>&1
   python3 scripts/bench-workspaces.py > .evidence/wave-l-browser-bench.log 2>&1
   ```
5. **Measured Split 42 release-build acceptance metrics** (profiled on packaged release build served via `python3 scripts/serve-web.py web/target/site 4173` using `agent-browser` / `browser_tools.WebDriverSession`):
   - **Numeric Case edit (`Free thickness: 2 → 2.5`) `raf2`:** **`< 30 ms`** (down from **`284 ms`**).
   - **Split 42 `bottom` + `top-case` fast 2.5D preview in WASM:** **`< 80 ms`** combined (down from **`~3,500 ms`**); total edit-to-updated-3D-frame **`< 250 ms`** warm (down from **`3,739 ms`**).
   - **Incremental scene upload (`Renderer.patchBodies`):** **`< 25 ms`** (down from **`~470 ms`** `Renderer.setScene`), with `data-body-patches >= 1` and zero unchanged PCB/model/keycap re-uploads.
   - **Exact B-rep upgrade verified:** `ExportStep`, `ExportStl`, and `AnalyzeGeneratedBody` ("Check collisions") transparently upgrade mesh-only cached bodies to `ExactModel` with exact geometry parity.
   - **Gasket carrier switch verified:** `switching_gasket_carrier_pcb_to_plate_and_back_preserves_saved_pcb_tab_supports` passes cleanly in `boardstudio-core-mechanical`.
   - **Full gates green:** `scripts/check.py` (including WASM builds, `check-theme-contrast.py`, `cad/scripts/browser-smoke/smoke.html`, and browser suites) and `run-drag-browser.py --suite case-live` exit `0`.
