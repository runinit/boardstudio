# Performance, Large-Board Scaling & Texture Keycap Legends Plan

**Baseline:** `b443c1ecf` (post Wave 1–2 architecture consolidation)  
**Research:** CodeGraph analysis + read-only performance research by Claude Opus 5.5 High.

## Locked Product Decisions
1. **Keycap STL export:** Blank caps (shell + stem only, no 3D booleaned legend relief), **deduplicated to one STL file per unique keycap geometry** with quantity and key-ID mapping in `keycaps.json`.
2. **3D keycap legends:** Single bundled-font `OffscreenCanvas` 2D texture atlas + one merged roof-decal draw call across Layout, Keycaps, and Case (primary legend only; replaces both 5×7 bitmap strips and `lyon`-tessellated `keycap-legend:` CAD bodies). Printable legend sheet export (SVG/PNG) is deferred.
3. **Stress-test boards:** `Stress 200` (`10×20`, enforced budgets) and `Stress 625` (`25×25`, observational + must-not-crash/OOM) available in native benchmarks and hidden in the browser behind `?fixtures=stress` + `scripts/bench-workspaces.py --stress`.

## Non-Negotiable Guardrails
- Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*`, `web/crates/runtime`, and `web/crates/worker-host`.
- Never coarsen canonical `core/` geometry or silently drop rendered UI features for shader/frame gains.
- Measure every browser gain against a fresh `python3 scripts/build-web.py` release build (`raf1`/`raf2`, `maxLoafMs`, `settleMaxLoafMs`, adjacent-tab `ms`, 3-run medians).
- Base all production optimizations on geometry and scene inputs, verified across Split 42, Studio 60, Stress 200, and Stress 625.

---

## Wave 0 — Measurement, Stress Fixtures & WASM Attribution

### Lane 0A: Native Stress Fixtures & Interactive Edit Benchmarks (Codex / GPT-6.2 Sol)
**Owned files:**
- `core/crates/engine/tests/workspace_perf_bench.rs`
- `core/crates/mechanical/tests/finalize_stage_bench.rs`
- `cad/core/examples/case_export_bench.rs`
- `cad/wasm/src/model/keycaps/print_bench_tests.rs`

**Deliverables:**
1. Add `grid_200()` (`10×20` = 200 keys) and `grid_625()` (`25×25` = 625 keys) synthetic boards using existing helpers (with realistic outlines, switch definitions, keycaps, and gasket/closure configurations).
2. Add native benchmark rows for:
   - `resolve_mechanical`, `preview_pcb`, `resolve_keycaps`, `resolve_electrical`, `build_live_snapshot` at 42 / 200 / 625 keys.
   - Gasket edit & closure edit finalize timings at 42 / 200 / 625 keys.
   - 625-cap mixed-legend print row in `print_bench_tests.rs`.
   - Optional stress IR generation path into `BOARDSTUDIO_CASE_BENCH_DIR` (never committed) for `case_export_bench.rs`.

### Lane 0B: Browser Stress Opt-In, Cold-Boot Timing & Gasket Drag First-Move (Antigravity / Gemini 4 Hydrogen)
**Owned files:**
- `web/crates/workspaces/src/demo_projects.rs` (+ tests)
- `web/crates/workspaces/src/library.rs` (only the `?fixtures=stress` opt-in card toggle)
- `web/src/main.rs` (`bs:boot_*` marks)
- `scripts/bench-workspaces.py` (+ `scripts/test-bench-workspaces.py`)

**Deliverables:**
1. Add `Stress 200` (`10×20`) and `Stress 625` (`25×25`) demo builders hidden behind URL query opt-in `?fixtures=stress` (never shown in the default 3-demo tray).
2. Add lightweight `bs:boot_*` performance marks in `web/src/main.rs` and `--scenario boot` + `--stress` flags in `scripts/bench-workspaces.py` (recording `_bg.wasm` `PerformanceResourceTiming`, boot-to-Library-ready, and Case gasket drag first-Move latency).

### Coordinator 0C: Baselines & Release WASM `twiggy` Attribution
- Merge 0A + 0B, run `python3 scripts/build-web.py`, capture `twiggy top --retained` / `dominators` on a release build with name section, and record Wave 0 baselines across Split 42, Studio 60, Stress 200, and Stress 625 into `.evidence/`.

---

## Wave 1 — Highest-ROI Performance Wins (4 Disjoint Parallel Lanes)

- **Lane 1A (Scratch-canvas adoption + remove redundant `fit()`):**
  - Files: `web/crates/host/src/renderer_host/web.rs`, `web/src/shell/router.rs`, `renderer/src/wasm.rs` (`fit`)
  - Add `SCRATCH_WARMING` adoptable slot so Case claims an in-flight prewarm canvas instead of spawning a second unwarmed WebGL context; skip `fit()` / `apply_state` when initial submit already fitted or `focused_ids` is empty.
  - Expected: Split 42 `settle=0` `first_draw` 84 → ~14 ms, no duplicate `renderer_new`/`warm_programs`, `maxLoafMs` 178 → ~70–90 ms.
- **Lane 1B (Blank-cap deduplicated STL export):**
  - Files: `cad/wasm/src/model/keycaps/{printing,adapter}.rs` (+ tests/bench), `web/crates/runtime/src/runtime/export_bytes.rs`, `web/crates/runtime/src/keycap_package.rs`
  - Drop 0.03 mm booleaned legend relief from printable STLs (`printing::mesh_for_spec` returns cached shell+stem only, keyed by geometry key), deduplicate specs by unique geometry key before CAD dispatch, and emit **one STL per unique keycap geometry** with count + key-ID list in `keycaps.json`.
  - Expected: cold mixed-legend print **2.01 s → tens of ms**; 625-key board exports ~5 unique STLs instead of 625.
- **Lane 1C (Keepout spatial index + probe dedupe):**
  - Files: `core/crates/mechanical/src/mechanical/{keepouts,placement,stages}.rs`
  - Add a spatial grid/AABB index to `KeepoutMap` (replacing linear `entries.iter().all(...)` inside 161×161 grid sampling) and deduplicate the uncached `placement::closures` calls inside `run_bezel_probe` vs `seed_closure_and_suspension_mounts` (bit-identical suggested mounts).
- **Lane 1D (O(N) part-pose & `motion.rs::keycaps()` index + `motion.rs` test split):**
  - Files: `core/crates/kernel/src/matrix/layout/adoption.rs`, `core/crates/kernel/src/matrix/part_anchors.rs`, `core/crates/mechanical/src/mechanical/gasket/internal/motion.rs` (+ new `motion/tests.rs`)
  - Replace O(N²) per-part `part_half_offset` / `is_member_or_companion` matrix scans and `board.part_ids.contains` / `definitions.find` with O(1) indexed lookups; split inline `#[cfg(test)]` out of `motion.rs`.

---

## Wave 2 — Texture Keycap Legends & Remaining LoAFs (3 Disjoint Parallel Lanes)

- **Lane 2A (Single `OffscreenCanvas` 2D legend atlas + merged roof-decal shader):**
  - Move `dish_sag`/`surface_z` into `boardstudio-contracts`, rasterize one bundled-font legend atlas per scene on the host page, render all legends as one merged decal draw call (`renderer/src/wasm/legend.rs`) with alpha-test + section clip, and delete the 5×7 bitmap glyph mesh generator.
- **Lane 2B (Drop `keycap-legend:` CAD bodies):**
  - Remove `keycap-legend:<id>` body generation & `lyon`/TTF from `cad/wasm/src/model/keycaps/{mesh_template,adapter,lettering}.rs` and worker/UI consumers; key CAD keycap template cache by geometry only.
- **Lane 2C (Exact-first CAD draw + keyed Layout-3D idle prefetch):**
  - Skip `sleep(120)` in `case/src/cad_presentation.rs` when no canvas has mounted yet so exact CAD draws first when ready, and idle-prefetch a keyed Layout-3D canvas (`Layout 3D → Case` post-LoAF 55–68 → ~30 ms; `Layout 2D → 3D` LoAF 51–62 → <30 ms).

---

## Wave 3 — Large-Board Case Generation & 3D Scale (3 Disjoint Parallel Lanes)

Locked from native `case_export_bench` + Radeon 780M `Stress 200`/`Stress 625` traces (baseline `7ddf6adb3`):
- Native `cad/core` is already fast (`Stress 625`: preview `13.6 ms`, build `27.2 ms`, STEP `24.7 ms`, STL `54.3 ms`).
- Browser `Stress 625` cold `Keycaps → Case` (`575.9 ms` `contentMs`, `727.1 ms` `stableMs`, `388 ms` `maxLoafMs`) is dominated by cold `w1`/`w2` CAD worker over-spawning (`428.8 ms` each for `14.1 ms` total work), `1,250+` individual keycap/switch WebGL2 draw calls (`canvas_init 255 ms` + `first_draw 122 ms`), `4×` redundant `apply_state_shadows`/`apply_state_edges` (`73.7 ms`), and `preview_pcb_decode` (`59.9 ms`) + `stage_compile` (`83.3 ms` WASM).

### Lane 3A-1: CAD Worker Planner + Mechanical Worker `preview_pcb` / `stage_compile` (Codex / `gpt-6.2-sol`)
- **Owned files (strictly disjoint):**
  - `web/crates/runtime/src/runtime/exports.rs`
  - `web/crates/runtime/src/runtime/sources/accepted_mechanical.rs`
  - `web/crates/worker-host/src/mechanical_worker.rs` (+ submodules)
  - `web/crates/mechanical-worker/src/`
  - `core/crates/mechanical/src/mechanical/compilers/` and `core/crates/mechanical/src/mechanical/resolve.rs`
- **Deliverables:**
  1. Recalibrate `estimate_body_cost_ms` & cold-worker startup threshold in `plan_preview_batches` so fast-preview workloads (`Stress 200`/`Stress 625` ~32 ms total) stay on warm `w0` instead of cold-spawning `w1`/`w2` (~428 ms boot stall each).
  2. Cut `bs:preview_pcb_decode` (`59.9 ms` on `Stress 625`) on the `PreviewPcbWithBoard` / `PreviewWithoutSurfaces` wire path without adding new external crates, and optimize `stage_compile` / `finalize` (`83.3 ms` + `53.7 ms` WASM on `Stress 625`) while keeping all 6 closure digests bit-identical.

### Lane 3A-2: Renderer Shadow/Edge Coalescing + Batched 3D Keycap & Switch Meshes (Antigravity / `gemini-4-hydrogen`)
- **Owned files (strictly disjoint):**
  - `renderer/src/wasm.rs`, `renderer/src/wasm/render.rs`, `renderer/src/wasm/scene.rs`, `renderer/src/wasm/gpu_mesh.rs`, `renderer/src/wasm/edges.rs`, `renderer/src/wasm/live_preview_tests.rs`, `renderer/src/contact_shadow.rs`
  - `web/crates/host/src/renderer_host/web/packets.rs`, `web/crates/host/src/renderer_host/body_patch.rs`, `web/crates/host/src/renderer_host/mod.rs`
- **Deliverables:**
  1. Coalesce redundant `apply_state_shadows` / `apply_state_edges` passes during cold mount (`4×` → `1×` before first draw while preserving all synchronous test invariants).
  2. Batch repeated static same-material keycap bodies and switch models at the renderer boundary into merged/instanced GPU meshes with exact per-object `pick(x, y)`, live-preview drag masking, visibility/selection/highlight/focus, explode, section clip, feature edges, and `LegendBatch::sync` parity.

### Lane 3A-3: Native/WASM Exact STEP & STL Export Optimization (Muse / `muse-spark-1.3` max)
- **Owned files (strictly disjoint):**
  - `cad/core/src/layered/{tessellation,build,brep,bands}.rs`
  - `cad/core/src/export/{step,stl,writer,generated}.rs`
- **Deliverables:**
  1. Speed up `Stress 200` and `Stress 625` exact build (`WallPatches`/`Merge`/`Partitions`), `StepWriter` (`24.7 ms`), and STL `CapTriangulation`/validation/serialization (`54.3 ms`) while keeping every exported STL watertight/closed/manifold and every STEP valid ISO-10303-21 (single-body STEP fixtures byte-stable).

---

## Wave 4 — Template-Aware Batching, Scheduling, Worker Board Packet & Open Path (3 Disjoint Parallel Lanes)

Locked from Claude Opus 5.5 High read-only research on post-Wave 3 Radeon 780M traces (`c92a24f6e`):
- Cold-Case LoAF is one synchronous `canvas_init` task (`252 ms` on Stress 625, `110 ms` on Stress 200), ~75–80% of which repeats per-instance copies, hashing, edge extraction, and contact-shadow rasterization across ~1,250 identical switch/keycap meshes.
- `router.rs` chains shader warm-up behind the `370–800 ms` worker join (and misses the no-shadow directional light variant used by live gasket preview/section/wireframe), causing `71–111 ms` `warm_programs` or `79–85 ms` `first_draw` stalls and `~60 ms` gasket-drag first-Move.
- `preview_pcb_worker_rtt` cold-boots an unprewarmed preview worker lane and repeats footprint rendering + pad tessellation across 625 identical switches; `Session::open` runs `prepare_open` twice (`131 ms` `open_document` on Stress 625); Split 42 runs 21 CAD bodies serially on `w0`.

### Lane 4A: Renderer Template-Aware Batches, Exact Shadow Cuts & No-Shadow Warm-Up (Antigravity / `gemini-4-hydrogen` High)
- **Owned files (strictly disjoint):**
  - `renderer/src/wasm.rs`, `renderer/src/wasm/{render,scene,ground,edges,gpu_mesh,live_preview_tests}.rs`, `renderer/src/contact_shadow.rs`
  - `web/crates/host/src/renderer_host/web/{packets,scene}.rs`, `web/crates/host/src/renderer_host/body_patch.rs`
- **Deliverables:**
  1. Add renderer sub-spans (`bs:shadow_raster`, `bs:shadow_expand`, `bs:batch_edges`, `bs:body_edges`, `bs:mesh_fingerprint`).
  2. Template-aware batching + template-once wire transport (`packets.rs` -> `wasm.rs`): forward model `geometry_hash`, compute `edge_segments_from_triangles` once per unique template + transform per member, fingerprint by `(template_hash, transform)`, and drop redundant `all_triangles.clone()`.
  3. Exact contact-shadow cuts (`ground.rs`, `contact_shadow.rs`): run coverage check before lazy `shadow_triangles()` expansion and prefilter vertical walls / above-z-cap triangles once per template/batch while keeping the contact-shadow grid bit-identical.
  4. Warm the no-shadow directional-light material variant in `warm_programs_step` (or keep a cleared shadow texture bound during live preview) and accelerate first-pick lazy chunk construction so gasket-drag first-Move drops substantially with zero visual diff.

### Lane 4B: Scheduling, Shader Warm-Up Decoupling & Multi-Lane Worker Prewarm (Codex / `gpt-6.2-sol` High)
- **Owned files (strictly disjoint):**
  - `web/src/shell/router.rs`
  - `web/crates/host/src/renderer_host/web.rs`, `web/crates/host/src/renderer_host/web/canvas.rs`
  - `web/crates/case/src/cad_presentation.rs`
  - `web/crates/runtime/src/runtime/{state,exports,projects}.rs`, `web/crates/runtime/src/runtime/sources/accepted_mechanical.rs`
- **Deliverables:**
  1. Decouple scratch-canvas shader warm-up from `join(prefetch_pcb_preview, prefetch_accepted_mechanical_settings)` in `router.rs` so warm-up runs concurrently and survives intra-project non-3D tab switches (while cancelling cleanly on project close / `session_epoch` change / `use_drop`), and eliminate unnecessary 25 ms mount sleep in `canvas.rs` when a warmed/warming canvas is ready.
  2. Prewarm **both** mechanical and preview-PCB worker lanes early at project open so the preview lane never cold-boots a 5.7 MB WASM module inside `preview_pcb_worker_rtt`.
  3. Idle-prewarm CAD worker `w1` (after `w0` is warm, never cold-spawning on the critical path) so Split 42's 21 CAD bodies parallelize across 2 warm workers.

### Lane 4C: Worker `board_packet` / `preview_pcb` & Single-Pass `prepare_open` (Muse / `muse-spark-1.3` Max)
- **Owned files (strictly disjoint):**
  - `renderer/board-mesh/`
  - `web/crates/worker-host/src/accepted_mechanical.rs`, `web/crates/worker-host/src/accepted_mechanical/{board_packet,preview_metadata}.rs`
  - `core/crates/artifact/src/artifact/kicad/`
  - `core/crates/engine/tests/workspace_perf_bench.rs`
  - `application/src/session/persistence.rs`, `core/crates/engine/src/{dispatch,lib}.rs`
- **Deliverables:**
  1. Eliminate duplicate `prepare_open` in `Session::open` (`persistence.rs`, `dispatch.rs`) and redundant double `refresh_resolved` in `recompute` (`dispatch.rs`, `lib.rs`) with identical error messages and session semantics.
  2. Add native `board_packet` benchmark rows (`Split 42`, `Stress 200`, `Stress 625`) in `workspace_perf_bench.rs`, optimize `preview_pcb` footprint caching / avoid redundant `.kicad_pcb` text round-trip on preview (keeping KiCad export byte-identical), and deduplicate repeated pad-shape tessellation in `renderer/board-mesh/` with visual & geometric parity.

---

## Wave 5 — Zero-Alloc Board-Cap Contact Shadows, Split GPU Edge Buffers & Off-Thread/Analytic Body Edges (2 Disjoint Parallel Lanes)

Locked from Radeon 780M Chrome traces on post-Wave 4v2 (`1e77b877a`):
- `bs:shadow_expand` (`32.6–40.3 ms` on Stress 625) + subsequent `bs:shadow_raster` (`11.6 ms`) walked all `869,136` PCB triangles (`428,276` zero-XY-area vertical drill walls) and allocated a `15.8 MiB` `Vec<[Vec3; 3]>` for all `440,860` cap triangles just to populate a `64 KiB` `ShadowFootprint`.
- `bs:body_edges` (`30.8 ms x27` Stress 625, `17.1 ms x27` Stress 200, `17.4–18.0 ms x43` Split 42) split into:
  1. `pcb` `EdgeInstances::new` (`19.3 ms` Stress 625) de-interleaving `428,276` precomputed segments into two `5.14 MiB` `Vec<Vec3>` buffers and running an `856K`-point AABB loop,
  2. Exact CAD bodies (`13.4 ms` Stress 625, `12.1 ms` Split 42) running `edge_segments_from_triangles` synchronously on the main thread inside `patch_bodies`, and
  3. Draft Case bodies (`6.9 ms` Split 42, `2.6 ms` Stress 625) running `edge_segments_from_triangles` inside `canvas_init` / `set_scene`.

### Lane 5A: Zero-Alloc Board-Cap Shadow Streaming & Zero-Copy Split `EdgeInstances` (Antigravity / `gemini-4-hydrogen` High)
- **Owned files (strictly disjoint):** `renderer/**` (`renderer/board-mesh/src/{geometry,board,wire,lib}.rs`, `renderer/src/contact_shadow.rs`, `renderer/src/wasm.rs`, `renderer/src/wasm/{edges,ground,render,scene,live_preview_tests}.rs`)
- **Deliverables:**
  1. Record `cap_index_count` on `BoardBodyGeometry` / `BoardMeshHeader`, validate cap+wall layout sequentially without random vertex lookups, stream `PickOnly` board caps directly in single-pass monomorphized `ShadowRaster::accumulate_board_caps` (bit-identical `shadow_grid` & `finish_shadow` across positive/zero/negative thickness, partial/full `z_cap`, 1-ULP diagonal ties, and non-finite offsets), move `x0 > x1 || y0 > y1` pre-cull before `area`/`coverage()`, and delete `ShadowTriangleCache` / `shadow_triangles_for_raster`.
  2. Switch `EdgeInstances` to `InstanceBuffer<[f32; 3]>` with `EdgeInstances::from_split` + reused `local_aabb`, store split `feature_edge_starts`/`feature_edge_ends` in `BoardLocalGeometry`/`wire.rs`/`BoardEdges`, override integer methods on `FxHasher`, and accept optional paired `BodyInput.edgeStarts`/`edgeEnds` with full reuse-path reconciliation and endpoint AABB tracking.

### Lane 5B: Off-Thread CAD Feature Edges & Analytic Draft Body Edges (Muse / `muse-spark-1.3` Max)
- **Owned files (strictly disjoint):** `cad/wasm/**`, `web/**`
- **Deliverables:**
  1. Extract renderer-identical split `(edgeStarts, edgeEnds)` inside `cad/wasm/src/model/feature_edges.rs` on parallel `w0`/`w1` workers (cached in `CachedBody` and charged in `cost()`, zero-copy transferred in `transfers.rs`, validated with detached-buffer checks in `protocol.rs`).
  2. Derive analytic feature edges in `web/crates/case/src/draft_mesh.rs` (`prism_mesh` + `merge_draft_meshes`) matching triangle extraction (including sub-threshold wall slivers, sloped wedges, hollow rims, and single-prism fast path) and forward through `SceneMeshEntry`, `body_patch::same_mesh`, and `packets.rs`.

---

## Wave 6 — Layout/Keycaps 3D Housing Batching, Zero-Copy Board Upload, Packed Instance Wire & Case Mount Churn (3 Disjoint Parallel Lanes)

Locked from Wave 5v2 Radeon 780M benchmarks (`1093a74a5`):
- **Layout 3D & Keycaps 3D skip `MeshBatch` for procedural switch housings:** `is_component_body` (`renderer/src/wasm/scene.rs`) requires `!stack.is_empty()`, so all 625 procedural switch housings in Layout 3D / Keycaps 3D emit unbatched (`Stress 625` `Layout 2D → 3D`: `233.5 ms` `contentMs`, `202.0 ms` `maxLoafMs`, `draw_pass 59.6 ms x2`, `bs:body_edges x627`; `Layout 3D → Keycaps 3D`: `maxLoafMs 78.0 ms`; `Stress 200` `Layout 2D → 3D`: `maxLoafMs 73.0 ms`).
- **Remaining cold-Case `canvas_init` (`183.7 ms` Stress 625, `100.5 ms` Stress 200, `56.9 ms` Split 42):** `bs:accept_upload` (`49.6 ms`), `bs:build_scene` (`38.9 ms`), `bs:scene_packet` (`26.6 ms`), `bs:set_scene_deserialize` (`23.1 ms`), and `bs:shadow_raster` (`19.5 ms x2`).
  - `decode_prebuilt_board` + `cpu_mesh_from_parts` + `GpuMesh::new` copy board `positions`/`normals`/`colors` multiple times (`[f32; 3] → Vec3`, `[u8; 4] → Srgba → [u8; 4]`), transmit full normal buffers for flat print layers, and re-scan ~1M PCB vertices for `AxisAlignedBoundingBox` and `flat_normal()`.
  - `packets.rs` JSON-serializes 625 `PcbModel` objects (`CaseSceneBase::object`) and builds 1,250 JS template-instance objects (`Reflect::set`), which `renderer/src/wasm.rs` walks property-by-property via `serde_wasm_bindgen`.
- **Cold Case mount signal churn:** `bs:case_panel_build` (`7.8 ms x5`) and `bs:case_scene_build` (`7.6 ms x5`) fire 5 times during cold Case mount on Split 42.

### Locked Additive Wire Contract (Lane 6A ↔ Lane 6B)
All existing `board.models`, `bodies`, and `models` fields stay 100% supported (zero breaking change):
1. **Optional `board.packedModels`** on `BoardInput`:
   - `count: u32`, `ids: String` (`\0`-separated), `references: String` (`\0`-separated), `pathTable: Vec<String>`, `pathIndices: Uint32Array` (`count`), `sides: Uint8Array` (`count`, `0 = front`, `1 = back`), `transforms: Float32Array` (`12 * count`: `pose.at.x, pose.at.y, pose.rotation, offset.x, offset.y, offset.z, rotation.x, rotation.y, rotation.z, scale.x, scale.y, scale.z`).
   - Host falls back to standard `board.models` if `count == 0` or any `id`/`reference` contains `\0`.
2. **Optional `packedTemplateBodies` & `packedTemplateModels`** on `SceneInput`:
   - Packs pure template instances (no `retain`, no per-instance `lines`, no `edgeStarts`/`edgeEnds`, no `\0` in strings):
   - `count: u32`, `slots: Uint32Array` (strictly increasing indices into the combined sequence so exact `scene_order` interleaves with sparse `bodies`/`models`), `templateIds: Uint32Array` (`count`), `ids: String` (`\0`-separated), `names: String` (`\0`-separated, `""` = `None`), `colorTable: Vec<String>`, `colorIndices: Uint32Array` (`count`, `0xFFFF_FFFF` = `None`), `explosionGroupTable: Vec<String>`, `explosionGroupIndices: Uint32Array` (`count`, `0xFFFF_FFFF` = `None`).
   - Renderer validates lengths, indices, strictly increasing `slots`, and detached `ArrayBuffer`s on every typed array.

### Lane 6A: Renderer Layout/Keycaps 3D Housing Batching, Zero-Copy Board Upload & Packed Instance Decode (Antigravity / `gemini-4-hydrogen` High)
- **Owned files (strictly disjoint):** `renderer/**` (`renderer/board-mesh/src/{board,wire,lib}.rs`, `renderer/src/contact_shadow.rs`, `renderer/src/wasm.rs`, `renderer/src/wasm/{gpu_mesh,scene,render,ground,live_preview_tests}.rs`)
- **Deliverables:**
  1. Batch static procedural component/switch housings in `batch_key` (`render.rs`) even when `mechanical_stack` is empty (without mutating `"Models"` visibility group semantics, preserving exact `pick()`, selection tint, visibility, live-preview drag masking, and `accept_body_patch`).
  2. Add optional backwards-compatible `aabb: Option<[[f32; 3]; 2]>` and `flat_normal: Option<[f32; 3]>` to `BoardMeshHeader` / `BoardLocalGeometry` (`wire.rs`, `board.rs`), omit per-vertex normal buffers for flat print layers, eliminate double `positions`/`normals`/`colors` copies in `decode_prebuilt_board` -> `SceneObject` -> `GpuMesh` (upload `[f32; 3]` / `[u8; 4]` directly and reuse precomputed `aabb` + `flat_normal` without re-scanning ~1M vertices).
  3. Avoid redundant main-thread board-cap contact-shadow work where `grid` already covers a triangle's pixel range (bit-identical `shadow_grid` & `finish_shadow` invariant; never cache a partial `ShadowFootprint`).
  4. Implement additive `board.packedModels`, `packedTemplateBodies`, and `packedTemplateModels` deserialization + validation + `scene_order` reconstruction in `wasm.rs` / `scene.rs` with WebGL2 test coverage.

### Lane 6B: Host Packed Instance Packets & 3D Viewport Geometry Efficiency (Muse / `muse-spark-1.3` Max)
- **Owned files (strictly disjoint):** `web/crates/host/src/renderer_host/web/{packets,scene}.rs`, `web/crates/ui-shared/src/viewport_3d/{geometry,host/scene}.rs`
- **Deliverables:**
  1. Emit `board.packedModels` in `CaseSceneBase::object()` (replacing `serde_json` + `JSON.parse` of 625 `PcbModel` objects) and emit `packedTemplateBodies` / `packedTemplateModels` in `attach_mesh_buffers` per the locked wire contract (keeping sparse fallback for unique/retained/edge-carrying/NUL-containing entries). Never emit `edge_starts`/`edge_ends` on procedural Layout/Keycaps prisms so `MeshBatch` batches them cleanly.
  2. Trim per-frame allocation churn in `procedural_layout_geometry` (`ui-shared/src/viewport_3d/geometry.rs`) and `scene_packet` (`packets.rs`) while keeping all `boardstudio-web-host` and `boardstudio-web-ui-shared` tests green.

### Lane 6C: Eliminate Case Cold-Mount Signal Churn (Codex / `gpt-6.2-sol` High)
- **Owned files (strictly disjoint):** `web/crates/case/src/{workspace,cad_presentation,case_viewport}.rs`, `web/crates/case/src/mechanical_settings/state.rs`
- **Deliverables:**
  1. Diagnose and eliminate redundant cold-Case mount renders (`bs:case_panel_build x5`, `bs:case_scene_build x5`, `bs:case_workspace_render x4+`, duplicate `bs:viewport_project_scene` where inputs didn't change) via narrower signal reads / `PartialEq` memos.
  2. Strictly preserve every reactive invariant: never read a `ReactiveSlot` in the component that provides it, preserve `use_drop` / workspace-change task cancellation, preserve retained same-scope Case scenes across `!saved` and instance switches, and keep all `boardstudio-web-case` tests green (plus add regression tests asserting bounded cold-mount render counts).

---

## Wave Status Tracker
- [x] **Wave 0** — Lanes 0A (`705edb42c`), 0B (`21f4c8d78`) + GPU boot (`452 ms`), Stress 200 (`170 ms` open / `334 ms` cold Case), Stress 625 (`402 ms` open / `627 ms` cold Case) & native stress baselines
- [x] **Wave 1** — Lanes 1A (`79fcda336`, `546c6371e`), 1B (`7c09424f6` — Stress 625 print `31,469 → 90.6 ms` / 347×), 1C+1D (`086b5b2d4` — Stress 625 rigid closure `78.5/77.3 → 21.5/4.7 ms` / 16.6× warm, bit-identical digests) + Split 42 `settle=1000` `Layout 2D→3D` & `Layout 3D→Case` LoAFs eliminated (`0.0 ms`) + Sonnet 5.5 High review & Medium fixes
- [x] **Wave 2** — Lanes 2B (`10f4db8bc`, `9669e582d` — dropped `keycap-legend:` CAD bodies, `DejaVuSans.ttf`, `lyon`/`ttf-parser`; `boardstudio_cad_wasm_bg.wasm` now `7,942 KiB` raw / `2,795 KiB` gz), 2A (`c2171f521` — shared `keycap_roof` + `OffscreenCanvas` 2D legend atlas + single-draw-call WebGL2 decal shader, deleted 5×7 `glyph.rs`), Pass XD (`53af03f`), 2C (`98217b089` — exact-first Case CAD + preserved partial `SCRATCH_WARMING` + single-sequence `gasket-drag`) + Opus 5.5 High review fixes (`2e3be6a4` — Blocker B1 V-flip with WebGL2 pixel test, M1/M2/M3/L1/L2/L3/L6/L7) + `{ willReadFrequently: true }` (`bs:scene_packet` `22.1 → 8.6 ms`) & `gasket-drag` pointer-capture fix (`66.8 ms` median). GPU verified: Split 42 `settle=1000` 0.00 ms `postMaxLoafMs`/`settleMaxLoafMs` across all rows; Stress 200 cold Case `333.9 → 263.1 ms` (-21%), `Layout 3D → Keycaps 3D` `45.5 ms` (`0.0 ms` LoAF); Stress 625 cold Case `626.6 → 575.9 ms`, `Layout 3D → Keycaps 3D` `62.4 ms`, zero crash/OOM.
- [x] **Wave 3** — Lanes 3A-1 (`7f44a8baf` — calibrated `plan_preview_batches` to eliminate 428 ms cold `w1`/`w2` over-spill, zero-dep binary `f64` PCB drill-pair codec cutting isolated WASM decode `11.11 → 0.48 ms` on Stress 200 / `50.36 → 2.41 ms` on Stress 625, and `core/crates/mechanical` compile `13.46 → 4.15 ms` / mechanical checks `3.23 → 0.59 ms` with bit-identical closure digests), 3A-2 (`3131ba84f` — merged GPU `MeshBatch` draws for repeated keycaps/switches/components, cold-mount `set_state`/`apply_state_inner`/`accept_body_patch` coalescing, O(1) `board_finalize`, O(N) `board.models` lookup, shared `Float32Array` dedupe in `packets.rs`), 3A-3 (`a131c41e0` — `FxHasher` BRep/tessellation/STL manifold validation, zero-clone topology partitions, memoized STEP `Real` formatting & axis-aligned fast path; interleaved 3×9 native `case_export_bench` -28% across all assemblies: Stress 625 export `134.5 → 96.8 ms`, STEP `26.3 → 16.3 ms` -38%, STL `72.6 → 53.3 ms` -27%, all 59 body digests bit-identical) + two Codex Sol (`gpt-6.2-sol` High) read-only reviews with all 17 findings fixed (`6062f1e`, `4b33438b`, 20/20 Chrome WebGL2 renderer tests, 425/425 `cad-test`, full `scripts/check.py` exit 0) + release Radeon 780M GPU verified (3-run medians): Stress 625 cold `w1`/`w2` boot `428.8/427.9 → 0.0/0.0 ms`, `first_draw` `122.0 → 28.2 ms` (`6.9 ms` warmed), `shadow_pass` `22.2 → 0.4 ms` (55×), `build_scene` `61.2 → 28.5 ms`, `board_finalize` `33.9 → 0.0 ms`, cold Case `stableMs` `727.1 → 649.7 ms` (5-step cold tour `1782.5 → 1610.9 ms`, -172 ms), warm Case `65.4 → 31.9 ms` (`0.0 ms` LoAF), `Layout 2D → 3D` `stableMs` `610.7 → 409.6 ms` (-201 ms), `Layout 3D → Case` `106.5 → 72.3 ms`; Stress 200 5-step cold tour `1111.7 → 987.7 ms` (-124 ms), `Layout 3D → Case` `107.8 → 82.5 ms` (`stableMs` `168.9 → 121.6 ms`), pan `31.1 → 23.6 ms`; Split 42 `settle=1000` cold Case `stableMs` `270.0 → 235.2 ms`, `first_draw` `11.7 → 2.5 ms` (4.7×), warm Case `contentMs` `38.9 → 29.3 ms` (`0.0 ms` LoAF), `gasket-drag` `59.94 ms`.
- [x] **Wave 4** — Lanes 4A (`bcbc2ce1c` — template-once `meshTemplates` wire transport + direct bake into `MeshBatch::upload`, O(1) template+transform fingerprinting, per-template local edge extraction cutting `batch_edges` to `3.1 ms` on Stress 625, O(1) `Rc`-shared `RenderTriangles::Ready`, coverage-first exact contact shadows, no-shadow directional-light warm steps, front-to-back AABB-sorted `pick()`, renderer sub-spans), 4B (`137c46bc0` — decoupled project-scoped shader warm-up surviving intra-project tab switches, early mechanical + preview-PCB dual-lane worker prewarm at project entry, opportunistic idle CAD `w1` prewarm for multi-body parallelism), 4C (`28ac036d3` — single-pass `CoreEngine::prepare_open` -> `open_prepared` + single `refresh_resolved`, `preview_pcb` trusted finish / arc-scan / per-definition generator sharing cutting native `preview_pcb` -15%, `board-mesh` identical-ring tessellation+clip cache & shared lyon scratch buffer) + Codex Sol (`gpt-6.2-sol` High) read-only review fixes (`9bc1382` — side-keyed `RingCacheKey` for opposite front/back pad winding, `item.has_vertex_colors()` in `solid_material`, quoted KiCad arc head scan, `Rc` shadow cache, `GroundStage::clear_scene()` in `reset_warm_scene()`) + GPU-trace polish (`fdf0140` — zero-copy `Ready` shadow triangle borrowing, replacement scratch canvas warming after Case, skip single-use model hash). Full `scripts/check.py` exit 0 (2,383 native tests, 51/51 page-suite, 26/26 Chrome WebGL2 renderer tests) + release Radeon 780M GPU verified (3-run medians vs Wave 3): **Split 42 `gasket-drag` first-Move `59.94 → 16.67 ms` (3.6×, `TBT 45.98 → 0.00 ms`)**; **Stress 625** cold Case `contentMs` **`576.8 → 398.4 ms` (-178 ms)**, `stableMs` **`649.7 → 442.2 ms` (-208 ms)**, `maxLoafMs` **`320.2 → 241.0 ms`**, `first_draw` **`28.2 → 3.0 ms`**, `Library → Stress 625` **`405.3 → 352.7 ms` (-53 ms)** (`maxLoaf 206.4 → 150.2 ms`), `Layout 2D → 3D` `stableMs` `409.6 → 378.5 ms`; **Stress 200** cold Case `contentMs` **`399.2 → 239.1 ms` (-160 ms)**, `stableMs` **`443.7 → 276.9 ms` (-167 ms)**, `maxLoafMs` **`207.0 → 125.8 ms`**, `first_draw` **`79.0 → 1.8 ms` (44×)**, `Library → Stress 200` `maxLoaf 56.6 → 0.0 ms`, `Layout 2D → 3D` `stableMs` `201.4 → 167.6 ms`; **Split 42 `s0`** cold Case `contentMs` **`219.1 → 193.2 ms`**, `stableMs` **`259.1 → 226.8 ms`**, `Layout 2D → 3D` `maxLoaf 59.4 → 0.0 ms`; **Split 42 `s1000`** `0.0 ms` LoAF across all warm & 3D rows, `Layout 2D → 3D` `stableMs` `124.9 → 108.9 ms`.
- [x] **Wave 5** — Lanes 5A (`305f661a2` — zero-alloc single-pass `accumulate_board_caps` streaming with bit-identical contact-shadow parity, `x0 > x1 || y0 > y1` pre-cull, split `InstanceBuffer<[f32; 3]>` `EdgeInstances::from_split` with `local_aabb` reuse, integer `FxHasher` overrides, `BodyInput.edgeStarts`/`edgeEnds`), 5B (`16204d3f9` — off-thread CAD worker feature-edge extraction in `cad/wasm` with zero-copy transfer & cache accounting, analytic draft Case body edges in `draft_mesh.rs`/`case_draft_preview.rs`, host packet transport) + Codex Sol (`gpt-6.2-sol` High) read-only review fixes (`3179c98` — full reuse-path GPU edge reconciliation, board cap layout validation, explicit endpoint bounds for `BodyInput` edges, sub-threshold wall-sliver parity, non-finite offset fallback, detached `ArrayBuffer` rejection) + GPU-trace polish (`1093a74` — sequential zero-random-access cap-layout proof, monomorphized `run_board_caps`, pre-quantized/shared flat-bottom draft cap keys & single-prism merge fast path). Full `scripts/check.py` exit 0 (2,394 native tests, 51/51 page-suite, 28/28 Chrome WebGL2 renderer tests) + release Radeon 780M GPU verified (3-run medians vs Wave 4v2, `.evidence/wave5v2-*.json`): **`bs:shadow_expand` eliminated across all boards (`32.6 / 9.5 / 2.7 → 0.0 ms`)**; **Stress 625** cold Case `contentMs` **`398.4 → 355.8 ms` (-42.6 ms)**, `stableMs` **`442.2 → 393.3 ms` (-48.8 ms)**, `maxLoafMs` **`241.0 → 204.2 ms` (-36.7 ms)**, `canvas_init` **`219.7 → 183.7 ms` (-36.0 ms)**, `accept_scene` **`132.9 → 85.9 ms` (-47.0 ms)**, `shadow_raster` **`50.0 → 19.5 ms`**, `body_edges` **`30.8 → 4.3 ms` (7.2×)**, `patch_bodies` **`20.8 → 8.6 ms` (2.4×)**; **Stress 200** cold Case `contentMs` **`239.1 → 222.9 ms` (-16.2 ms)**, `stableMs` **`276.9 → 261.6 ms` (-15.3 ms)**, `maxLoafMs` **`125.8 → 114.4 ms` (-11.4 ms)**, `body_edges` **`17.1 → 2.6 ms` (6.6×)**, `patch_bodies` **`12.4 → 5.5 ms` (2.3×)**, `Layout 3D → Case` `contentMs` **`90.0 → 70.6 ms`** (`maxLoaf 81.0 → 0.0 ms`); **Split 42 `s1000`** cold Case `contentMs` **`202.7 → 191.0 ms` (-11.7 ms)**, `stableMs` **`251.2 → 233.0 ms` (-18.2 ms)**, `maxLoafMs` **`80.9 → 71.9 ms` (-9.0 ms)**, `canvas_init` **`65.3 → 56.9 ms`**, `body_edges` **`18.0 → 1.4 ms` (12.9×)**, `patch_bodies` **`16.9 → 7.4 ms` (2.3×)**, `Layout 3D → Case` `stableMs` **`248.0 → 198.8 ms` (-49.2 ms, `0.0 ms` LoAF)**; **Split 42 `gasket-drag`** first-Move **`16.67 → 16.53 ms` (`TBT 0.00 ms`)**.
- [x] **Wave 6** — Lanes 6A (`ca5a34871` — Layout/Keycaps 3D procedural housing batching in `batch_key` with `has_models_group`, zero-copy `BoardLocalGeometry` -> `RawBoardMesh` -> `GpuMesh` with precomputed `aabb` & flat print-layer normal omission, additive packed wire decode + validation), 6B (`509f282c7` — `board.packedModels` + `packedTemplateBodies`/`packedTemplateModels` wire emission with pre-interned JS keys & slot interleaving, `procedural_layout_geometry` HashMap/allocation trim & `layout_models_value`), 6C (`e8bec0bf4` — narrow reactive Case mount filtering cutting `bs:case_workspace_render x7 → x5` and `bs:case_scene_build x5 → x3`) + page-suite update (`f3bf9524b`) + Codex Sol (`gpt-6.2-sol` High) read-only review fixes (`1565b94a1` — `Mesh::decode` position containment check for `aabb`, raw-aware `batch_surfaces` merge with pick test, fallible intrinsic `Uint8Array` zero-length detachment check, eager packed `templateId` validation, `raw_mesh` cache-reuse assertion) + GPU-trace polish (`45579e121` — removed uncached shadow-mask detour so prebuilt boards always cache `ShadowFootprint` via `accumulate_board_caps_raw`, recovering `bs:patch_bodies` and deleting 204 lines). Full `scripts/check.py` exit 0 (2,400 native tests, 51/51 page-suite, 32/32 Chrome WebGL2 renderer tests) + release Radeon 780M GPU verified (3-run medians vs Wave 5v2, `.evidence/wave6v2-*.json`): **Stress 625** `Layout 2D → 3D` `contentMs` **`233.5 → 196.5 ms` (-36.9 ms)**, `stableMs` **`399.2 → 244.4 ms` (-154.8 ms)**, `bs:render` **`20.9 → 0.5 ms` (42×)**, `bs:shadow_pass` **`8.2 → 0.2 ms` (41×)**, `bs:body_edges` **`4.6 ms (x627) → 0.0 ms (x1)`**; `Layout 3D → Case`, `Case → Layout 3D`, and `Layout 3D → Keycaps 3D` **`maxLoafMs` eliminated (`57.1 / 50.8 / 78.0 → 0.0 ms`)** (`Layout 3D → Keycaps 3D` `stableMs` **`204.6 → 120.8 ms`**, `bs:render` **`20.8 → 0.3 ms` / 69×**); cold `Keycaps → Case` `contentMs` **`355.8 → 327.0 ms` (-28.8 ms)**, `stableMs` **`393.3 → 375.0 ms` (-18.3 ms)**, `maxLoafMs` **`204.2 → 174.5 ms` (-29.8 ms)**, `canvas_init` **`183.7 → 153.9 ms` (-29.8 ms)**, `accept_upload` **`49.6 → 33.2 ms` (-16.5 ms)**, `scene_packet` **`26.6 → 20.4 ms` (-6.2 ms)**, `set_scene_deserialize` **`23.1 → 19.0 ms` (-4.1 ms)**, `shadow_raster` **`19.5 → 17.1 ms`**; **Stress 200** `Layout 2D → 3D` `contentMs` **`93.7 → 76.5 ms` (-17.2 ms)**, `stableMs` **`167.9 → 126.8 ms` (-41.2 ms)**, `maxLoafMs` **`73.0 → 59.9 ms`**, `bs:first_draw` **`12.5 → 0.4 ms` (31×)**, `bs:render` **`8.6 → 0.5 ms` (17×)**, `Layout 3D → Case` `contentMs` **`70.6 → 59.9 ms`** (`stableMs` `136.5 → 111.5 ms`), cold `Keycaps → Case` `contentMs` **`222.9 → 218.1 ms`**, `maxLoafMs` **`114.4 → 107.7 ms`**, `accept_upload` **`21.1 → 12.2 ms` (-8.9 ms)**; **Split 42** `Layout 2D → 3D` (`s0`) `contentMs` **`60.6 → 44.5 ms` (-16.1 ms)**, `stableMs` **`131.1 → 95.4 ms` (-35.6 ms)**, `s1000` `bs:first_draw` **`5.5 → 0.3 ms` (18×)**, `bs:draw_pass` **`8.7 → 0.5 ms` (17×)**, `Layout 3D → Keycaps 3D` `bs:render` **`4.1 → 0.3 ms` (14×)**, cold Case `accept_upload` **`8.5 → 6.3 ms`**, `case_scene_build` **`x5 → x3`**, `gasket-drag` first-Move **`16.59 ms` (`TBT 0.00 ms`)**.
