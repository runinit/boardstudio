# Cold Case on real GPU — Phase H: worker lanes, worker-built board meshes, render-boundary slimming

## Context

Phases A–F (`plan.md` §4) plus `965eef4` (board hash, lazy edges, PickOnly upload, PCB preview join, scratch-warm mount) leave cold `Keycaps → Case` on the Radeon 780M (`.evidence/phaseG-gpu-settle{0,1000}.json`) at:

| Demo / settle | content | stable | maxLoaf |
|---|---|---|---|
| Split 42 `settle=1000` | 267.2 | 317.4 | 169.5 |
| Split 42 `settle=0` | 443.4 | 493.5 | 178.3 |
| Studio 60 `settle=1000` | 131.9 | — | 0.0 |
| Studio 60 `settle=0` | 142.0 | 191.5 | 0.0 |

This plan covers the remaining Split 42 premium and the cleanup around it. It is design only. Every saving below is an estimate from Phase G spans; each wave is data-gated.

## 1. Diagnosis

**Split 42 `settle=1000` timeline (ms from click):** shell paint `raf1` 31 → Case mount / projection 31–92 (`draft_case_scene` ×2, `viewport_project_scene` ×2, one `yield_for_paint`) → **one `canvas_init` task 92–242 (149 ms, the 169 ms LoAF)** → `first_draw` 242–261 → panel re-renders → content 269.

`canvas_init` 149 ms = `scene_packet` 9.1 + `set_scene_deserialize` 9.2 + `build_board_meshes` 57.4 (`board_body_mesh` 19.5, `board_surfaces` 10.9, `board_clip` 5.8, `board_text` 1.7, ~20 unattributed) + `accept_upload` 25.0 + `apply_state_edges` 25.9 + `apply_state_shadows` 8.8 + pool/display ~8.

**The Split 42 premium is board geometry, not framework overhead.** Studio 60 → Split 42: build 5.4 → 57.4, upload 3.7 → 25.0, edges 2.7 → 25.9, shadows 3.4 → 8.8, packet + deserialize 6.2 → 18.4. Those deltas (~118 ms) are the whole `canvas_init` gap (30.6 → 149.3). Studio 60 has no print layers (`board_surfaces = 0`) and ~6 drills; Split 42 has dense copper/silk and ~129 drill rings (fixture `renderer/src/geometry.rs:2113`).

**Split 42 `settle=0` (run 3):** mech job (in flight ~217 ms before click) finishes ~42, `mech_decode` → 57 → `preview_pcb_encode` at 83 (queued behind mechanical: `mechanical_worker.rs:136-160`) → `preview_pcb_worker_rtt` 114 → `preview_pcb_decode` 13 (210) → Case mount → `canvas_init` 260–421 (162) → `first_draw` 437 → content 445. `warm_programs` (79–86 ms, one main-thread task) overlaps the worker RTT. The extra ~175 ms vs `settle=1000` is **worker-lane serialization**.

**Studio 60 is near the practical floor:** shell paint ~28, Case mount ~40, one yield, ~31 ms GPU init, ~10 ms first draw.

## 2. Architecture decisions

### Merge the page and renderer WASM modules — not now
The page ↔ renderer boundary costs 18.4 ms once per cold Split 42 scene, and ~3 ms after Wave 2. Merging would put `three-d` in the 16.6 MB page module (every tab compiles it) and lose lazy loading of the 818 KB renderer. Revisit only when one of these holds:
1. Per-frame chatter dominates: `setLivePreview` / pick packet build + deserialize > ~2 ms/frame p95 on Split 42.
2. The renderer is needed at startup on most launches (3D becomes a landing/default view).
3. `twiggy` shows > ~300 KB of code compiled into both modules (`i_overlay`, serde today; lyon in worker + renderer after Wave 2).
4. WASM threads / `SharedArrayBuffer` adoption (COOP/COEP), where one shared-memory module is simpler than copying.

### OffscreenCanvas worker rendering — only after Waves 1–3, only on a trigger
It moves the LoAF off the main thread but does not reduce content latency. Every host call becomes async (`setScene` acceptance, `pick`, `camera_command`, screenshot/export capture, context-loss replay) across ~3.5k lines in `web/crates/host/src/renderer_host/` and `web/crates/ui-shared/src/viewport_3d/host/canvas.rs`, under the single armed `Pending*` guard invariant. Each `WARM_POOL` canvas needs its own transferred canvas; Safari needs 17+. Revisit only when:
1. After Waves 1–3, 3D tabs still show `maxLoafMs` > 50 on GPU (or > 100 on SwiftShader) and input responsiveness is a product requirement (e.g. typing in the Case inspector while 3D loads).
2. Main-thread UI work measurably drops 3D frames during orbit, explode tweens or live drag (> 2 dropped frames per gesture).
3. Several simultaneously live canvases contend with UI work for uploads/draws.

If a trigger fires, run a branch spike first (one Case canvas, measure `maxLoafMs` and frame-time jank). No feature flag.

## 3. Phased plan

Waves run **sequentially**: they share the build graph and move each other's baselines.

### Wave 0 — Quick wins and attribution (~0.5 day)

1. **Theme-free board cache key for `board_style = "pcb"`.** Case uses `"pcb"` (`ui-shared/src/viewport_3d/host.rs:336-341`), whose body colours ignore theme (`renderer/src/wasm/scene.rs:359-368`). Today `board_local_fingerprint` hashes theme (`scene.rs:23`), so a light/dark toggle in Case rebuilds 57 ms for nothing.
   - Hash `theme` only when `board_style == "layout"`.
   - Apply `board_selection_color(theme)` to cached `selection_strokes` in `build_scene` (around `scene.rs:448`) instead of baking it into the cache.
   - Test: a Case theme toggle hits `BOARD_MESH_CACHE` with zero `bs:build_board_meshes`.
2. **Attribute the ~20 ms gap in `build_board_meshes`.** Add `bs:board_edges` (`board_mesh_feature_edges`), `bs:board_selection`, `bs:board_finalize` (`omit_sequential_indices` + `mesh_fingerprint`) and `bs:board_append` (`append_print_mesh` Vec3 conversions). The split decides what moves to the worker in Wave 2 and what is fixed in place.
3. **Benchmark scenarios.** Add "edit in Layout → open Case" (the realistic path where the preview queues behind a mechanical job) and a real-dwell run (e.g. `settle=300`).

### Wave 1 — Split the worker lane (Split 42 `settle=0` content −110 to −190 ms)

Goal: the PCB preview never waits behind a mechanical job. Lands before Wave 2, which lengthens worker jobs by ~50 ms.

1. **Two `WorkerLane`s: mechanical and preview.** `WorkerLane<W>` is already generic over `MechanicalWorkerPort` (`web/crates/runtime/src/mechanical_worker.rs:192-218`). Split `PendingJobs` so each lane owns one job kind; `PendingJobs::next` (`:136-160`) stops ordering mechanical before preview. Both lanes spawn `assets/mechanical-worker/entry.js`; confirm the browser reuses the compiled module (no second compile).
2. **Remove cross-lane bails.** `prefetch_pcb_preview` (`runtime/scene_preview.rs:671`) and `runtime/sources/accepted_mechanical.rs:157` check `mechanical_worker.has_foreground()`; make them check the preview lane only. Keep Phase F `armed_at` so the idle prefetch also issues the preview.
3. **Keep per-lane semantics:** `acquire_worker` / `finish_worker`, session-epoch abort, `in_flight_preview_pcb` join, 30 s timeout.
4. **Tests** (`FakeWorker` lane tests): a foreground mechanical job does not block a preview; an epoch change aborts both lanes; the join still issues exactly one preview request.
5. **Gates:**
   - Split 42 `settle=0` content ≤ ~300 ms.
   - No non-Case tab `maxLoafMs` increase (two prefetch decodes of 12–15 ms each now exist).
   - SwiftShader content regresses ≤ 5% (extra worker CPU contention).
   - Record the extra worker heap.

### Wave 2 — Worker-built board meshes (#5) (Split 42 `settle=1000` content −70 to −90 ms, maxLoaf −75 to −95)

1. **Crate extraction, no behaviour change.** New `renderer/board-mesh` (`boardstudio-board-mesh`), free of `three-d`.
   - Move `renderer/src/geometry.rs`, `geometry/containment` and `wasm/text.rs`. Replace the one `three_d` use (`geometry.rs:1361`, a cross product) with array math.
   - Add pure `build_board_local_geometry(&BoardGeometryInput, style) -> BoardLocalGeometry`: body (positions/normals/colours), print layers `{kind, layer, color, positions, normals, indices}`, selection strokes, analytic feature-edge segments, the prebuilt edge ribbon (8 vertices / 12 indices per segment, as `edge_cpu_mesh_from_segments` at `renderer/src/wasm.rs:1879`) and holes.
   - Renderer `build_board_local_meshes` (`scene.rs:82`) becomes a thin adapter; the renderer keeps the crate for `set_transient_board` (`render.rs:350`).
   - Gates: renderer native tests unchanged (including `board_mesh_feature_edges_match_triangle_extraction`). AGENTS wasm32 size spike on the mechanical worker (expect +150–250 KB on 4,889,542 B). `deny.toml` needs no change: `renderer` is already a root workspace member, so lyon/euclid/`float_next_after` already pass. `i_overlay =9.0.0` already reaches the worker via `boardstudio-core-kernel`.
2. **Worker frame.** `MechanicalWorkerFrame::PreviewPcbWithBoard { style }` in `web/crates/worker-host/src/accepted_mechanical.rs`. **Two-message reply:**
   - (a) `PcbPreview` JSON without `surfaces`, so the page decodes and starts the Case mount.
   - (b) one binary `ArrayBuffer` `[u32 header_len][JSON header: key, section table][pad to 4][f32/u32 sections]`, transferred.
   - Update the `entry.js` template (`scripts/build-web.py:243`) for the two-message protocol; error replies stay strings.
   - The board key derives from `PreviewPcbJob.cache_key`.
3. **Page.**
   - `CaseSceneBase` (`web/crates/host/src/renderer_host/mod.rs:140`) gains `board_meshes: Option<{ key, buffer: js_sys::ArrayBuffer }>`. Never copy it into page memory and never transfer it, so `ContextRestored` replay (`renderer_host/web/canvas.rs:227`) keeps working.
   - `CaseSceneBase::object()` (`renderer_host/web/packets.rs:314`) emits `board.prebuilt = { key, buffer }` and drops the `surfaces`/`holes` loops. `same_board` compares the key instead of `surfaces ==`.
   - Canvas init awaits message (b) only when Case requested prebuilt meshes. On worker failure, fall back to today's surfaces path.
4. **Renderer.** `BoardInput.prebuilt` resolves in `cached_board_meshes` (`scene.rs:55`).
   - Key hit: zero copy. `BOARD_MESH_CACHE` is a module `thread_local`, so it survives new `Renderer` instances after context loss.
   - Miss: `copy_to` from typed-array views into `Vec<Vec3>` / `Vec<u32>` (~1–3 ms), wrap into `SceneObject`s, set a precomputed edge ribbon so `ensure_edges` (`render.rs:852`) only uploads. `BoardBaseContext.holes` comes from the holes section.
   - `transient_board` (live outline drag) is unchanged: body-only from contours + retained `base.holes`, and print layers are hidden while it is active. `layout` style keeps the main-thread path (no surfaces).
5. **Memory:** page buffer plus renderer CPU meshes roughly double board memory; keep one or two boards on the page side.
6. **Tests:**
   - Native: worker buffers round-trip to meshes identical to the main-thread build on Split 42 and Studio 60 fixtures.
   - wasm-bindgen-test: `setScene` with `prebuilt` yields the same object set and fingerprints; context restore replays from the saved base.
   - Runtime: a stale key falls back to surfaces.
7. **Gates:**
   - Split 42 `settle=1000` content ≤ ~195 ms, maxLoaf ≤ ~100.
   - `settle=0` no worse than post-Wave 1.
   - Screenshot parity on both demos × light/dark × hybrid/wireframe.

### Wave 3 — Render-boundary slimming (−20 to −35 ms; `settle=0` maxLoaf toward 50–60 ms)

1. **`warm_programs` without one long task.** At 79–86 ms (`renderer/src/wasm.rs:1176`) it becomes the `settle=0` LoAF ceiling after Wave 2. Split into one- or two-program tasks. Spike separately: pre-link the same sources through raw GL with `KHR_parallel_shader_compile` so Chrome's program cache absorbs `three-d`'s blocking link check (`three-d/src/core/program.rs:66`); keep only if `first_draw` stays ~10 ms.
2. **Instanced board edges**, if the Wave 2 prebuilt ribbon still costs > ~8 ms to upload: one instance per segment (6 floats), quad expanded in a custom `three-d` material. ~10× fewer bytes, no CPU build.
3. **Slimmer vertex formats:** uniform normals for flat print layers; cap/wall colour uniforms for the body instead of per-vertex colours; u16 indices below 65k vertices. Target `accept_upload` 25 → ~12–15 ms.
4. **`apply_state_shadows`** (8.8 ms Split 42 vs 3.4 Studio 60): check whether caster selection or contact-shadow rasterization still walks print-layer or board triangles.
5. **Two-task `canvas_init`** (packet + build, then upload + edges + first draw), only if JSON `maxLoafMs`, `settleMaxLoafMs` and next-tab `ms` all hold (AGENTS; Phase E's revert is the precedent).

**Landed (unmeasured, pending the Radeon 780M run):**
- `warm_programs` is now `warmProgramsStep(0..8)` (setup, shadow depth, ground, two solid programs, edges, lines, blit/reset); `prewarm_scratch_canvas` yields between steps. `warmPrograms()` stays as the one-call form.
- Edges are instanced (`renderer/src/wasm/edges.rs`): 24 B per segment, no CPU ribbon. The worker packet drops the ribbon sections (`encode`/`decode_board_local_geometry` lose the ribbon).
- Scene meshes use `GpuMesh` (`renderer/src/wasm/gpu_mesh.rs`): u16 indices below 65,535 vertices, no normal buffer for flat meshes (print layers), u8 vertex colours linearized in the shader.
- Contact shadows skip extruded wall triangles of lazily expanded dense bodies (zero projected area, same footprint).
- Not done: pre-linking programs through raw GL with `KHR_parallel_shader_compile`, and the two-task `canvas_init` split.

### Wave 4 — Case mount churn (−15 to −25 ms on both demos)

1. Remove duplicate passes: `draft_case_scene` ×2 and `viewport_project_scene` ×2 before `canvas_init`; `case_scene_build`, `case_panel_build`, `case_workspace_render` ×6 each in the content window. Find the signals that re-trigger them and memoize; no new caching layers.
2. Shrink the 12–15 ms main-thread JSON decodes (`mech_decode`, `preview_pcb_decode`). Wave 2 already drops surfaces from the preview; a binary format needs a dependency licence + size check first.
3. Leave alone: the ~31 ms paint-first shell (`raf1`) and the single `yield_for_paint`.

## 4. Verification protocol (every wave)

- `python3 scripts/build-web.py` release build, then `python3 scripts/serve-web.py web/target/site 4173` (`check.py` overwrites `web/target/site` with debug assets).
- 3-run medians, `settle=0` and `settle=1000`, Split 42 and Studio 60, Radeon 780M; plus a SwiftShader sanity pass (Phase 6 regressed 350 ms there).
- Guards: next tab's `ms` / `adjMs`, `settleMaxLoafMs`, no non-Case tab regressions.
- Evidence as `.evidence/phaseH-<wave>-gpu-settle{0,1000}.json`.
- Parallel worktree lanes run targeted crate checks only; full `check.py` on the main branch after each merge.

## 5. Expected outcome (estimates)

| Demo / scenario | Now: content / maxLoaf | After Waves 0–4: content / maxLoaf |
|---|---|---|
| Split 42 `settle=1000` | 267 / 169 | ~150–170 / ~50–60 |
| Split 42 `settle=0` | 443 / 178 | ~180–220 / ~55–65 |
| Studio 60 `settle=1000` | 132 / 0 | ~110–120 / 0 |
| Studio 60 `settle=0` | 142 / 0 | ~115–125 / 0 |

At that point both demos sit near the floor for a main-thread WebGL app. Re-check the §2 triggers before any further architectural change.

## Critical files

`renderer/src/wasm/scene.rs` (`board_local_fingerprint`, `cached_board_meshes`, `build_board_local_meshes`, `build_scene`), `renderer/src/wasm/render.rs` (`accept_scene`, `upload`, `ensure_edges`, `set_transient_board`), `renderer/src/wasm.rs` (`submit_scene`, `warm_programs`, `edge_cpu_mesh_from_segments`, `BoardInput`), `renderer/src/geometry.rs`, `renderer/Cargo.toml`, `web/crates/worker-host/src/accepted_mechanical.rs`, `web/crates/runtime/src/mechanical_worker.rs`, `web/crates/runtime/src/runtime/sources/accepted_mechanical.rs`, `web/crates/runtime/src/runtime/scene_preview.rs`, `web/crates/host/src/renderer_host/mod.rs` (`CaseSceneBase`), `web/crates/host/src/renderer_host/web/packets.rs` (`scene_packet`, `CaseSceneBase::object`), `web/crates/host/src/renderer_host/web/canvas.rs` (`replay`), `web/crates/ui-shared/src/viewport_3d/host/canvas.rs` (`canvas_init`), `scripts/build-web.py` (`entry.js` template).
