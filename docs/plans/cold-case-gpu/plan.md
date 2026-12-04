# Cold Case on real GPU — follow-up design (post Phase 8 gate)

## Context

Branch `perf/case-cold-generation` closed Phases 0–7. On the real GPU (Radeon 780M, `.evidence/gpu-tip-settle{0,1000}.json`), cold `Keycaps → Case` is still **Split 42 632 / 678 ms** (content / stable, settle 0), **464 / 514 ms** (settle 1000), **maxLoaf 324–359 ms**. CAD is off the critical path (`w0` done at 291 ms). The time goes to main-thread renderer mount work, plus a settle-0-only prefetch race. This plan breaks each remaining block down to code and orders the fixes by leverage. It is design only: no source edits until approved (plan.md Phase 8 is still gated).

## 1. Root-cause diagnosis (from code + evidence)

**Critical path, Split 42, settle 0 (run 1):** switch → `use_native_case_preview` after `yield_for_paint` → PCB preview encode ends 68 → worker RTT 93 → decode 12 (173) → draft scene (202) → `CaseViewport` mounts → `yield_for_paint` + `sleep(25)` (`host/canvas.rs:544-546`) → **one macrotask 249→503 ms** (`canvas_init` 184 + `renderer_display` 69 = the 334 ms LoAF) → rAF `first_draw` 72 (576) → exact patch task (608) → rAF `render` 9 (626) → content 628.

| Block | Root cause |
|---|---|
| `bs:renderer_display` 69 ms (Studio 60: 3.7) | `RendererPageHost::start` (`web/crates/host/src/renderer_host/web.rs:360`) **drops `initial_display_state`** (`_`). `accept_scene` → `apply_state` therefore runs with renderer `DisplayState::default()` (`mode: ""`, `view: ""`; `renderer/src/wasm.rs:1623`), so `shows_all_edges` is false and no edges are extracted. Then `use_renderer_updates` sends the real state (`TransientView::default` = `RenderMode::Hybrid`). `set_state` sees `shadow_set_unchanged == false` (mode/view changed), so a full second `apply_state_inner` runs: `ensure_edges` → `edge_mesh_from_triangles` → `feature_edges_from_triangles` (FxHash, `geometry.rs:1165`) over **every triangle of every non-print, non-keycap object**, plus a second `update_shadows` pass. The **board body** dominates: `board_mesh` (`geometry.rs:916`) emits capped caps plus one wall quad per contour segment for the outline **and every drill hole**. Split 42 has hundreds of THT holes (Studio 60's board is near-trivial: `build_board_meshes` 4.6 ms, preview decode 0.4 ms), so its board body is tens of thousands of triangles. That is the 17× gap: geometry-proportional hybrid-edge extraction, done in the second pass only because the first pass had the wrong state. |
| `bs:build_board_meshes` 71 ms (Studio 60: 4.6) | `build_board_local_meshes` (`renderer/src/wasm/scene.rs:82`) tessellates each PCB surface (copper / mask / silk, `text_mesh` for silk text) with lyon and clips it with `SurfaceClipper::clip_with_tessellator` (`geometry.rs:363`). The bbox-inside fast path is **disabled whenever the bbox overlaps a hole** (`possible_holes`), and every THT pad overlaps its own drill, so each pad takes the full boolean clip. Cached in `BOARD_MESH_CACHE` (thread-local in the renderer module), but cold on the first visit. The same surface volume also explains the uninstrumented ~33 ms in `canvas_init` (184 − 130 − 19.5 − 1): host `scene_packet`/`json_to_js` of the large board JSON, plus `bs:set_scene_deserialize` 10–12 ms (`serde_wasm_bindgen`). |
| `bs:accept_scene` 38 ms (Studio 60: 8–10) | `upload()` per object (`render.rs:644`): GPU `Mesh::new`, `mesh_triangles` CPU copy and an AABB walk for the dense board body, then `apply_state` (default state) → `update_shadows` → `ground.update` contact-shadow raster over dense casters (board body), then `fit_camera`. Scales with the same board triangle count. |
| `bs:first_draw` 72 ms (both demos, `draw_pass` 55–66; warm draw 6–9) | Geometry-independent and equal on both demos, so it is one-time **GL program compile/link** on a fresh context. three-d caches programs per `Context` keyed by shader source (`three-d/src/core/context.rs:19`), and the directional-shadow depth program adds to `shadow_pass` 10–16 ms. `renderer_new` adds 12–19 ms. Nothing prewarms a context: `prewarm_renderer_module` only loads JS/WASM. |
| Draft → exact double draw although `w0` ends at 291 < 433 | The canvas mount snapshots the **draft** projection at ~249 ms (draft ready at 202; exact not yet produced). The CAD reply posted at 291 cannot be handled until the 249→503 macrotask ends, and the first-draw rAF runs before the Dioxus exact projection task. So exact = `viewport_project_scene` 8 + `patch_bodies` 21 + a second draw 9 + one extra task hop. `contentMs` is observed in the frame after `first_draw`, which already includes the patch task, so the draft frame buys nothing on settle 0. Exact itself starts late because auto-gen waits `yield_for_paint` + `sleep(120)` (`cad_presentation.rs:899-901`), although CAD needs only the mechanical settings, not the PCB preview. |
| Studio 60 paid ~90 ms mech RTT (2 of 3 runs, settle 0) | The `WorkspaceRouter` effect (`web/src/shell/router.rs:188-286`) reads `workspace()`, so **every tab switch cancels the prefetch task and restarts** `yield_for_paint` + `INITIAL_IDLE_PREFETCH_DELAY_MS = 80`. Settle-0 dwell is 48–65 ms (`adjMs`), so the timer never fires. Run 3 won the race (mech RTT landed in `PCB → Keymap`) and paid nothing. On Case, the PCB preview then queues behind the mech resolve on the shared mechanical worker (`preview_pcb_encode` at 136 right after `mech_decode` at 135; `prefetch_pcb_preview` also bails on `has_foreground`). Split 42 had its mech cached from the Keycaps tab (post-paint `bs:mech_decode`) but paid the 93 ms PCB-preview RTT for the same reason. Settle 1000 lets the prefetch finish: Split 42 464 vs 632. |

## 2. Phased plan

Each phase is one commit, in order. Gate every phase with the **bench protocol** (§3); stop or revert when a phase's guard fails. Do not overlap builds; use the shared build lock.

### Phase A — Attribution spans (no behavior change), ~0 ms
- `renderer/src/wasm/scene.rs` `build_board_local_meshes`: sub-spans `bs:board_body_mesh`, `bs:board_surfaces` (tessellate), `bs:board_clip`, `bs:board_text`.
- `renderer/src/wasm/render.rs`: `bs:accept_upload`, `bs:apply_state_edges` (around the `ensure_edges` loop), `bs:apply_state_shadows` (`update_shadows`).
- `web/crates/host/src/renderer_host/web/scene.rs` `submit_scene_with_meshes_keyed`: `bs:scene_packet` around `scene_packet(...)`.
- Native fixture: capture the Split 42 + Studio 60 renderer `board` input JSON once (web-host native projection tests already build Case projections; `host/scene.rs` tests). Commit it as a small test fixture, and add a native `#[test] #[ignore]` timing harness in `boardstudio-renderer` for `board_mesh`, surface tessellate+clip, and `feature_edges_from_triangles` (all native in `renderer/src/geometry.rs`). This follows AGENTS: isolate natively first.
- **Data gate:** confirm `apply_state_edges` ≥ 70% of `renderer_display` and pick Phase C targets from the `board_*` split.

### Phase B — Honor `initial_display_state` on cold start (quick win), est. −5 to −15 ms, LoAF −5 to −15
- `web.rs` `start()`: when `!(reuse_scene || retain_case)` and `initial_display_state` is `Some`, call the existing `set_display_state(state)` **before** `submit_scene_with_meshes_keyed`. On an empty renderer `apply_state` is trivial. It records `last_display_state` and packet slot 1, so `use_renderer_updates`' existing `host.display_matches(&state)` branch (`host/canvas.rs:682`) seeds the tracking with no second `setState`. `accept_scene`'s single `apply_state` then runs in hybrid mode.
- This removes one whole `apply_state_inner` + `update_shadows` pass and gives the correct first frame. Edge extraction cost moves into `accept_scene` and is cut in Phase C.
- Guard: the `ContextRestored` replay still replays slot 1; the warm `keep_state` path is unchanged.
- Tests: `web/src/page_suite_tests/renderer_host_tests.rs`: a cold acquire with a display state issues exactly one `setState`, before `setScene`; a warm reuse issues zero. The existing `resetView` / `keep_state` tests stay green.

### Phase C — Cut geometry-proportional renderer CPU at the mesh boundary (largest Split 42 win), est. −80 to −130 ms
1. **Analytic board-body feature edges** (est. `renderer_display` 69 → ≤10 ms after B). For an extruded `board_mesh` the `feature_edges_from_triangles` set is exactly: every contour and hole segment at z=0 and z=thickness (90° cap/wall), plus vertical seams where the polyline turn exceeds acos(0.866). Coplanar cap internals are never creases or boundaries. Emit them in `build_board_local_meshes` and keep them in `CachedBoardMeshes` (cached across canvases and visits). Carry them on `SceneObject` (e.g. `edges: Option<Rc<MeshData>>`) so `ensure_edges` (`render.rs:836`) builds the ribbon from that data instead of extracting. Keep `edges_pending` semantics, so edges are still built only when hybrid/wireframe/selected.
   - Equivalence test (native): for fixtures (Split 42, Studio 60, rounded outline, slots, coincident holes), the analytic segments equal the `feature_edges_from_triangles(board_mesh)` set under `quantize_coord`. No visual change.
2. **Board print-layer build** (est. −30 to −50 of 71 ms; target picked by the Phase A split). Lead candidate: a pad-with-drill fast path. When a surface overlaps holes but all of them lie inside it, tessellate surface + holes as one EvenOdd lyon fill instead of the boolean clip. Secondary: a glyph-mesh cache in `text_mesh`. Never change tolerances or coarsen output; the native test asserts identical covered area and triangle-set equivalence against the current clip on fixtures. (AGENTS: never batch overlapping shapes into one EvenOdd slice. This applies only to one surface plus its own contained holes, never across surfaces.)
3. **Packet cost** (est. −15 to −25 ms): if Phase A shows `bs:scene_packet` + `set_scene_deserialize` ≥ 25 ms, ship `board.surfaces` points as packed `Float32Array`s the way meshes already travel (`packets.rs` `attach_mesh_buffers`) instead of `serde_json` → JS objects → `serde_wasm_bindgen`.
- Invariants: no `core/` geometry change, no dropped features (silk text, keepout cues), zero new `unwrap`/`expect` (renderer is outside the deny list, but keep it clean).

### Phase D — Prewarmed scratch canvas (shader/program + context warm), est. −70 to −90 ms on both demos
- New `renderer_host::prewarm_scratch_canvas(module)` in `web.rs` builds a `Renderer` on a detached canvas. A new renderer export `warmPrograms()` draws one tiny synthetic scene at 8×8 in `hybrid` + `assembled`: a vertex-coloured board slab, opaque and transparent bodies, an edge ribbon, `WorldLines`, the ground with contact shadow, the directional shadow map, and the supersample blit. It then parks the canvas **unkeyed** in `WARM_POOL`. `take_warm` path 3 already hands unkeyed canvases to the next mount, and keyed canvases are never evicted by unkeyed scratch: skip the prewarm if the pool is full of keyed canvases or any unkeyed canvas is already parked.
- Triggers:
  - (a) router idle prefetch after `prewarm_renderer_module()` (`router.rs:274`): the real-dwell / settle-1000 path.
  - (b) Case mount while the PCB preview is pending and no warm canvas exists: a component-scoped `spawn` after `yield_for_paint`, cancelled in `use_drop`. On settle 0 it fills the idle 68–173 ms worker-RTT gap.
  - Split the work into two tasks (construct, then yield, then warm draw), each well under the current 334 ms LoAF.
- Proof test (wasm-bindgen-test, `renderer/src/wasm/live_preview_tests.rs`): after `warmPrograms()`, the first real hybrid scene render adds **zero** entries to `context.programs`. This proves the shader sources match (shadow-on directional light, vertex-colour attr, section material).
- Then let a prewarmed scratch canvas count as warm for the `sleep(25)` debounce skip (`canvas.rs:537`), est. −25 to −36 ms more, only if the next-tab `ms` guard holds.

### Phase E — Exact-first ordering, est. −30 to −45 ms on settle 0, removes the second draw
- `cad_presentation.rs:897-904`: keep `yield_for_paint` but drop `sleep(120)` **only while the Case viewport has not yet mounted a canvas**, i.e. no `has_prior_scene` and no published draft submission. CAD needs no PCB preview, so `w0` finishes about 110–150 ms, before the draft (~200 ms), and the first mount uploads exact directly: no draft, no `patch_bodies`, no second draw. Once a canvas holds a draft, keep the existing post-paint `sleep(120)`. That case is the Phase 6 regression mechanism (exact patch colliding with first paint), so it stays excluded.
- Hard abort: revert if settle-0 `contentMs` or `maxLoafMs` worsens on either demo, on GPU **or** SwiftShader (Phase 6 regressed by 350 ms on SwiftShader through CPU contention). Respect ADR-0016: generation timing never touches export capture or revision.

### Phase F — Settle-0 prefetch starvation (bench honesty; real users dwell > 80 ms), est. Studio 60 −90 ms, Split 42 −100 to −170 ms at settle 0 only
- AGENTS requires router delayed tasks to cancel on workspace change, so keep the cancellation but stop resetting the clock. Store `armed_at` per `IdlePrefetchKey` in a `use_hook` cell. On re-spawn, sleep `max(0, 80 − elapsed)` after `yield_for_paint`, and reset only when the key changes. Worker jobs already issued survive cancellation (as in Studio 60 run 3), and Case joins the mech job through the Phase 5 join.
- Add a PCB-preview join: when Case's `prepare_native_case_preview_for_key` finds an in-flight prefetch for the same fingerprint, await it instead of issuing a second request.
- Guards: next tab's `ms` and `adjMs` must not worsen; prefetch decode tasks (≤ 12 ms) must not raise any non-Case tab's `maxLoafMs`. Tests: extend `router.rs` `idle_prefetch_*` tests with a remaining-delay case, plus a runtime test that the PCB-preview join issues one worker request.

## Expected outcome (estimates; each phase is data-gated)

| Demo (GPU) | Now content / maxLoaf | After B–E | After F (settle 0) |
|---|---|---|---|
| Split 42 settle 0 | 632 / 334 | ~380–430 / ~120–160 | ~260–330 |
| Split 42 settle 1000 | 464 / 341 | ~250–300 / ~110–150 | n/a |
| Studio 60 settle 0 | 279–358 / 125 | ~200–270 / ≤80 | ~180–200 |

**Quick wins (small, local, low risk):** B (one host call reorder), the C1 analytic board edges (the 17× `renderer_display` gap), and the A spans.

**Deeper work:** D (new renderer export plus pool lifecycle), C2/C3 (tessellation and packet format), and E/F (scheduling, which is where Phase 6 regressed). If A shows `build_board_meshes` cannot drop below ~40 ms on the main thread, the architectural follow-up is to build board-local meshes in a worker next to the PCB preview and transfer packed buffers. That needs a renderer-geometry dependency in a worker, so it needs the `deny.toml` + wasm32 size spike, and is a separate decision.

## 3. Verification protocol (every phase)

- Build: `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9`, `BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`, then `python3 scripts/build-web.py` (re-run after any `check.py`).
- Bench: `python3 scripts/bench-workspaces.py --gpu --demo "Split 42" --demo "Studio 60" --repeats 3 --settle-ms 0`, the same with `--settle-ms 1000`, and a SwiftShader run (no `--gpu`) as the non-regression guard. Save output to `.evidence/phaseX-gpu-settle{0,1000}.json`.
- Compare medians: `contentMs`, `stableMs`, `raf1Ms`, `maxLoafMs`, `postPaintMaxLoafMs`, the `Case → Parts` next-tab `ms` / `adjMs`, warm Case rows (±10%), and `stableSceneSubmissions`.
- Tests:
  - `cargo nextest run -p boardstudio-renderer` (native geometry equivalence and timing harness)
  - renderer wasm-bindgen tests (`live_preview_tests.rs`, incl. `shadow_rebuilds` / `edges_pending` assertions)
  - `python3 scripts/check.py quick`
  - page-suite `renderer_host_tests.rs` (browser batch)
  - `cargo nextest run -p boardstudio-web-runtime`
  - `cad_presentation` and `router` unit tests
- Invariants to re-check per phase: WARM_POOL (unkeyed never evicts keyed; same-scope Case scenes retained across `!saved` and instance switches; eviction only on project close / `session_epoch`); one armed `Pending*` owner; delayed tasks cancel on workspace change and `use_drop`; `deny(unwrap_used, expect_used)` green in `core/crates/*` and `web/crates/runtime`; ADR-0015 (no preview mesh becomes export output) and ADR-0016 (unchanged).

## Critical files
`renderer/src/wasm.rs` (`set_state`, `render`, `DisplayState`), `renderer/src/wasm/render.rs` (`accept_scene`, `apply_state_inner`, `ensure_edges`, `upload`), `renderer/src/wasm/scene.rs` (`build_board_local_meshes`, `BOARD_MESH_CACHE`), `renderer/src/geometry.rs` (`board_mesh`, `feature_edges_from_triangles`, `SurfaceClipper`), `web/crates/host/src/renderer_host/web.rs` (`start`, `take_warm`, `acquire_pooled_with_meshes`) and `web/scene.rs`, `web/crates/ui-shared/src/viewport_3d/host/canvas.rs` (`use_renderer_mount`, `use_renderer_updates`), `web/crates/case/src/cad_presentation.rs` (`CasePanelBody` auto-gen effect), `web/src/shell/router.rs` (idle prefetch), `web/crates/runtime/src/runtime/scene_preview.rs` (`prefetch_pcb_preview`, `prepare_native_case_preview_for_key`).

## 4. Achieved results (AMD Radeon 780M, 3-run medians)

| Demo / Scenario | Baseline (Phase A) content / stable / maxLoaf | Final (Phase F) content / stable / maxLoaf | Delta (content / maxLoaf) |
|---|---|---|---|
| **Split 42 `settle=0`** | 628.0 / 689.2 / 333.3 ms | **493.1 / 561.3 / 201.8 ms** | **−134.9 ms (−21.5%) / −131.5 ms (−39.5%)** |
| **Split 42 `settle=1000`** | 465.6 / 532.1 / 338.3 ms | **301.8 / 354.3 / 187.8 ms** | **−163.8 ms (−35.2%) / −150.5 ms (−44.5%)** |
| **Studio 60 `settle=0`** | 362.9 / 409.5 / 126.8 ms | **175.6 / 276.3 / 0.0 ms** | **−187.3 ms (−51.6%) / −126.8 ms (−100%)** |
| **Studio 60 `settle=1000`** | 247.5 / 289.6 / 133.6 ms | **161.4 / 204.4 / 0.0 ms** | **−86.1 ms (−34.8%) / −133.6 ms (−100%)** |

### Phase-by-phase outcomes
- **Phase A (`09a27b7`)**: Attribution spans confirmed `bs:apply_state_edges` = 99.6% of `bs:renderer_display` (68.2 / 68.4 ms), `bs:board_clip` = 32.9–35.8 ms, and `bs:scene_packet + bs:set_scene_deserialize` = 37.5 ms (≥ 25 ms C3 gate).
- **Phase B (`860ba3d`)**: Honoring `initial_display_state` before `setScene` on cold start eliminated the second `apply_state` pass (`bs:renderer_display` 68.7 → 0.02 ms).
- **Phase C (`423c349`)**: Analytic `board_mesh_feature_edges` (`bs:apply_state_edges` 69.9 → 21.9 ms), pad-with-drill `try_tessellate_filled_with_holes` (`bs:board_clip` 36.9 → 6.0 ms), and packed `Float32Array` board rings (`bs:scene_packet` 25.8 → 7.2 ms) cut Split 42 `settle=1000` by −81.5 ms (`contentMs`) and −76.5 ms (`maxLoafMs`).
- **Phase D (`95e6a05`)**: `warmPrograms()` + unkeyed scratch canvas prewarm in `WARM_POOL` cut `bs:first_draw` from 70–76 ms to 9–10 ms on both demos (−84 to −90 ms `contentMs`, −46 to −80 ms `maxLoafMs`).
- **Phase E (reverted per hard-abort gate)**: Skipping `sleep(120)` while no canvas had mounted regressed `settle=1000` on both demos (Split 42 302.1 → 348.4 ms, Studio 60 155.7 → 175.3 ms) and nudged Split 42 `settle=0` (489.3 → 492.6 ms); reverted cleanly.
- **Phase F (`88727aa`)**: Preserving elapsed `armed_at` per `IdlePrefetchKey` across tab switches (while keeping workspace-change task cancellation) cut Studio 60 `settle=0` from 310.0 → 175.6 ms with 0.0 ms `maxLoafMs` and zero non-Case regressions.
