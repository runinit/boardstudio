# Stage C Plan — Cold Tab-Switch & 3D Viewport Latency (Updated with Stage C0.5 Data)

> **Branch:** `perf/tab-switch-latency-sub-50ms`  
> **Baseline commit:** `66eb0284a` (Stage C0 + C0.5 instrumentation & profiling merged)  
> **Evidence:** `.evidence/c05-bench-cpu2d-settled.log`, `.evidence/c05-bench-swiftshader-settled.log`, `.evidence/c05-trace-*.json`

---

## 1. Stage C0.5 Data Summary & Plan Revisions

Stage C0.5 closed the instrumentation blind spots (post-paint `(endTime, stableAt]` LoAF/phase windows, `stableSceneSubmissions`, worker & renderer sub-spans, V8 CPU profiling, and native `--release` Split 42 profiles) and materially revised three assumptions from the earlier Stage C0 review:

1. **Split 42's `592.65 ms` `bs:mech_rtt` is ~`388 ms` main-thread starvation + `~213 ms` worker compute — NOT a `450 ms` `ClosureProposal` search.**
   - Native `--release` Split 42: `resolve_accepted` cold = `46.60 ms`, warm = `46.35 ms` (`ClosureProposal` search = **`0.247 ms`**).
   - Browser WASM Split 42: worker finishes in `~212.9 ms` (`bs:worker_resolve_accepted = 188.00 ms`, `counterpart_inputs = 0.00 ms`), posting its reply at `+268.8 ms`. `Worker.onmessage` then waited `~388 ms` (until `+656.67 ms`) while `CrRendererMain` blocked inside `bs:canvas_init` (`254.49 ms`) and `bs:first_draw` (`92.49 ms`).
   - **Plan update:** Drop `ClosureProposalCache` / `closures_with_cache` algorithmic work in `core/crates/mechanical`. Keep **idle mechanical prefetch** (for the resolved Case scope via `instance_selection::resolve`, e.g. `instance_id: Some("left")` on Split 42) and **move `preview_pcb` (`18.88 ms` native / `~90 ms` WASM) off the page thread into the warm mechanical worker** (both for idle prefetch and on-demand async `execute_and_settle_preview`) so it causes **0 ms** `settleMaxLoafMs` and eliminates the `90 ms` cold Case main-thread block.

2. **`bs:set_scene` (`246.00 ms` across 2 calls on Split 42) and `bs:first_draw` (`92–257 ms`) exact attribution:**
   - `bs:build_board_meshes` = **`98.73 ms` median** (`107.31 ms` in trace; `26.47 ms` native, of which **`20.043 ms` (76%)** is `SurfaceClipper::clip_with_tessellator`).
   - `bs:accept_scene` = **`82.19 ms` median** (`53.93 + 28.23 ms`); `bs:set_scene_deserialize` = **`46.67 ms` median** (`28.35 + 23.62 ms`).
   - Studio 60's `193.92 ms` `bs:first_draw` is dominated by `GetProgramiv` shader link stalls (`170.58 ms`).
   - `Renderer::patch_bodies` drove `subs = 0 → 2` on `Layout 3D → Case` without a `PerfSpan` — add `bs:patch_bodies`.
   - **Plan update:** Fix `SurfaceClipper::clip_with_tessellator` algorithmically in `renderer/src/geometry.rs` (native `20 ms → < 4 ms`, WASM `99 ms → < 20 ms`, zero geometry coarsening), add canvas-free `BOARD_MESH_CACHE` prewarm and `Renderer::prewarm_shaders()` (preferring `KHR_parallel_shader_compile` where available so idle prewarm avoids main-thread LoAF spikes).

3. **Warm 3D reattach (`123–137 ms` `Case → Layout 3D` / `Layout 3D → Keycaps 3D`; `88–164 ms` warm `Keycaps → Case`) & Case resize churn:**
   - `canvas.rs:518-536` runs `yield_for_paint()` + `sleep(25)` unconditionally even when `cached_renderer_module()` is loaded and `WARM_POOL` already holds the exact `warm_scene_key` or ready same-scope Case scene (`< 2 ms` reattach).
   - Confirmed Opus High's resize hypothesis in code: `CasePanelBody` (`web/crates/case/src/cad_presentation.rs:889-904`) mounts/unmounts `order-[9] flex-none` status/error `<p>` nodes (`"Preparing the accepted PCB preview…"` etc.) as flex siblings of `{viewport}`, resizing the viewport container height → `ResizeObserver` → `Renderer::resize` → `SupersamplePass::new` reallocation + synchronous GL stall + double 3D draw.
   - **Plan update:** Skip `yield_for_paint() + sleep(25)` on warm-pool hits; overlay transient Case status/alert banners inside the relative stage container so viewport flex height never changes; make `SupersamplePass` grow-only with sub-viewport rendering on shrink + cached `max_texture_size`.

4. **Remaining 2D / Open page-thread targets (Wave 2 — C5):**
   - Split 42 cold `Case → Parts`: `84.40 ms` CPU 2D / `71.64 ms` SS (`~7.7 ms` in Parts spans, `~34 ms` Dioxus VirtualDom mount/unmount & DOM/SVG creation inside the `41.59 ms` click handler) — the only 2D tab still > 50 ms.
   - `Library → Split 42`: `190.99 ms` CPU 2D / `179.41 ms` SS (`42 ms` `bs:open_document` + `~70 ms` Dioxus Layout first mount).

---

## 2. Stage C0.5 Baseline Metrics (`66eb0284a`, 3-Repeat Medians, `--settle-ms 500`)

| Flow | Split 42 CPU-2D (`ms` / `contentMs` / `stableMs`) | Split 42 SwiftShader (`ms` / `contentMs` / `stableMs`) | Studio 60 SS (`ms` / `contentMs` / `stableMs`) | Macro 12 SS (`ms` / `contentMs` / `stableMs`) |
| --- | ---: | ---: | ---: | ---: |
| `Library → Demo` | 190.99 / 190.99 / 238.19 | 179.41 / 179.41 / 638.27 | 134.96 / 134.96 / 171.35 | 111.71 / 111.71 / 535.32 |
| Cold `Keycaps → Case` | 38.38 / **922.50** / 1103.04 | 41.20 / **915.33** / 1102.79 | 35.50 / **521.47** / 586.75 | 40.38 / **532.32** / 581.36 |
| Cold `Case → Parts` | **84.40** / 84.42 / 132.79 | **71.64** / 71.64 / 468.59 | 36.86 / 36.87 / 84.09 | 32.03 / 32.03 / 369.42 |
| Warm `Keycaps → Case` | 31.82 / **155.89** / 222.06 | 31.82 / **155.89** / 222.06 | 31.62 / **164.24** / 202.94 | 22.94 / **88.08** / 204.62 |
| `Layout 3D → Case` | 87.82 / 87.82 / **571.21** | 106.23 / 106.23 / **621.00** | 99.73 / 99.73 / 216.20 | 86.91 / 86.91 / 201.35 |
| `Case → Layout 3D` | **123.29** / 123.29 / 170.50 | **123.29** / 123.29 / 170.50 | **136.57** / 136.57 / 185.48 | **129.56** / 129.56 / 167.03 |
| `Layout 3D → Keycaps 3D` | **129.09** / 129.09 / 173.65 | **129.09** / 129.09 / 173.65 | **135.74** / 135.74 / 172.38 | **123.81** / 123.81 / 170.84 |

---

## 3. Wave Breakdown & Strictly Disjoint File Ownership

### Wave 1 — High-ROI Critical-Path Wins (Stages C1 + C2 + C3, 3 Parallel Lanes)

#### Lane W1-A — Stage C1: Off-Thread Mechanical & PCB Preview Prefetch
- **Provider route:** Antigravity Hydrogen (`antigravity` / `gemini-4-hydrogen`, `thought_level: "high"`)
- **Owned files (disjoint):**
  - `web/crates/worker-host/Cargo.toml`
  - `web/crates/worker-host/src/accepted_mechanical.rs`
  - `web/crates/runtime/src/runtime/sources/accepted_mechanical.rs`
  - `web/crates/runtime/src/runtime/sources.rs`
  - `web/crates/runtime/src/runtime/scene_preview.rs`
  - `web/src/shell/router.rs`
- **Scope:**
  1. Extend `worker-host` (`mechanical` feature) to add `boardstudio-core-artifact` and accept a backward-compatible tagged/untagged request frame over the existing `resolve_accepted_mechanical_frame(frame: &[u8])` export supporting both `Mechanical(MechanicalRequest)` and `PreviewPcb(PrepareExportRequest)` (with `PerfSpan` timing for `bs:worker_preview_pcb`).
  2. Add `Runtime::prefetch_accepted_mechanical_settings(&Rc<Self>, accepted, case_scope)` (checks project/document liveness without requiring `runtime.scope() == case_scope`, skips if already cached or if a foreground request is pending, never alerts user on background failure) and `Runtime::resolve_pcb_preview_in_worker` / `Runtime::prefetch_pcb_preview(&Rc<Self>, accepted, case_scope)` sharing the same warm `WorkerLane` and populating `self.previews.last_pcb_preview`.
  3. On `wasm32`, update `Runtime::execute_and_settle_preview` (`scene_preview.rs`) so authored board previews check `last_pcb_preview` first and on cache miss dispatch `PreviewPcb` to the warm worker asynchronously instead of blocking the page thread for ~90 ms (native tests keep calling `boardstudio_core::artifact::preview_pcb` directly). Preserve all staleness/generation/scope/epoch guards.
  4. In `web/src/shell/router.rs`, upgrade the idle prewarm hook (with strict cancellation on workspace change, snapshot change, and `use_drop`; skipped while `model.gesture.is_some()` or `model.display_preview.is_some()`): after paint + idle settle, prewarm the worker, resolve the Case target scope via `instance_selection::resolve` (so Split 42 prefetches `Some("left")`, Studio 60/Macro 12 prefetch `None`), prefetch mechanical settings, then prefetch `PcbPreview` into `last_pcb_preview`.
- **Done condition:** Targeted `cargo test -p boardstudio-web-worker-host --features mechanical`, `cargo test -p boardstudio-web-runtime`, `cargo check --target wasm32-unknown-unknown -p boardstudio-web-worker-host --features cad` and `--features mechanical`, `cargo check --target wasm32-unknown-unknown -p boardstudio-web`, plus new unit tests covering cross-scope intra-project prefetch, foreground preemption priority, project-close cancellation, and `PreviewPcb` worker round-trip.

#### Lane W1-B — Stage C2 + C3 (Renderer): Fast `SurfaceClipper`, Grow-Only `SupersamplePass`, Shader Prewarm & `patch_bodies` Span
- **Provider route:** Codex Sol (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`)
- **Owned files (disjoint):**
  - `renderer/src/geometry.rs`
  - `renderer/src/wasm/aa.rs`
  - `renderer/src/wasm/scene.rs`
  - `renderer/src/wasm.rs`
- **Scope:**
  1. **Algorithmic speedup of `SurfaceClipper::clip_with_tessellator` (`renderer/src/geometry.rs`):** Profile Split 42 `PcbPreview` natively (`cargo nextest` / `--release`) and cut `clip_with_tessellator` from `20.0 ms` native to `< 4 ms` native without coarsening geometry or violating sequential `FillRule::EvenOdd` hole subtraction:
     - Avoid per-triangle `i_overlay` when a triangle's AABB overlaps a hole's AABB but the triangle is strictly outside the hole polygon (fast polygon disjointness check before `i_overlay`), and avoid cloning `ring(r).points` per triangle.
     - Optimize `EdgeIndex` promotion / surface-level fast path (`try_expand_surface` + triangle containment) so large/small surfaces inside outlines with non-intersecting holes don't pay redundant O(E) scans or `i_overlay` sweeps.
     - Preserve exact output equivalence against existing `SurfaceClipper` unit tests and add Split-like multi-hole/multi-surface geometry regression tests.
  2. **Grow-only `SupersamplePass` (`renderer/src/wasm/aa.rs`, `renderer/src/wasm.rs`):**
     - Cache `max_texture_size` once on `Renderer` instead of querying `gl.get_parameter(MAX_TEXTURE_SIZE)` on every resize.
     - Keep `SupersamplePass` allocated at `(alloc_width, alloc_height)` (capped at `MAX_SSAA_WIDTH × MAX_SSAA_HEIGHT`), updating logical `(width, height)` in-place when `width <= alloc_width && height <= alloc_height` with zero texture/FBO reallocation and zero `drain_gl_errors` sync stalls. Render into `Viewport::new_at_origo(width * 2, height * 2)` and pass `(uv_scale_x, uv_scale_y)` to `DownsampleMaterial` so the fullscreen blit samples `[0, width/alloc_width] × [0, height/alloc_height]`. Only reallocate when growing past allocated bounds.
  3. **Renderer prewarm & spans (`renderer/src/wasm.rs`, `renderer/src/wasm/scene.rs`):**
     - Add `PerfSpan::new("bs:patch_bodies")` to `Renderer::patch_bodies`.
     - Add canvas-free `#[wasm_bindgen(js_name = prewarmBoardMeshes)]` export in `renderer/src/wasm.rs` / `scene.rs` that fills `BOARD_MESH_CACHE` from a `BoardInput` + `board_style` + `theme` without a WebGL context.
     - Add `#[wasm_bindgen(js_name = prewarmShaders)]` on `Renderer` that touches the standard opaque/transparent physical, ground, line, and downsample programs (querying `KHR_parallel_shader_compile` when available) so first draw avoids `GetProgramiv` link stalls.
- **Done condition:** `cargo test -p boardstudio-renderer`, `cargo check --target wasm32-unknown-unknown -p boardstudio-renderer`, native `--release` Split 42 `clip_with_tessellator` verified `< 4 ms`, unit tests for grow-only viewport/UV scaling and `SurfaceClipper` exactness.

#### Lane W1-C — Stage C3 (Web): Instant Warm 3D Reattach & Zero-Resize Case Layout
- **Provider route:** Muse Spark 1.3 (`muse` / `muse-spark-1.3`, `reasoningEffort: "max"`)
- **Owned files (disjoint):**
  - `web/crates/host/src/renderer_host/mod.rs`
  - `web/crates/host/src/renderer_host/web.rs`
  - `web/crates/ui-shared/src/viewport_3d/host/canvas.rs`
  - `web/crates/case/src/cad_presentation.rs`
- **Scope:**
  1. **Instant warm 3D reattach (`renderer_host/web.rs`, `canvas.rs`):**
     - Expose `has_parked_case_scene(case_scene: CaseCanvasScene<'_>) -> bool` alongside `has_parked_scene(key: &str) -> bool` (and no-op stubs on non-wasm32 if needed).
     - In `canvas.rs:518-536`, when `cached_renderer_module().is_some()` AND (`has_morph` OR `warm_scene_key` hits `has_parked_scene` OR `case_scene` hits `has_parked_case_scene`), attach immediately without `yield_for_paint()` + `sleep(25)` (`< 2 ms` reattach). Keep `yield_for_paint()` + `sleep(25)` strictly for cold mounts so rapid tab-skipping and first-paint `raf1` stay protected.
  2. **Eliminate Case viewport resize churn (`web/crates/case/src/cad_presentation.rs`):**
     - In `CasePanelBody` (`lines 888-925`), stop inserting/removing transient `order-[9] flex-none` status/blocker/retry banners (`preview.pending`, `preview.error`, `generation_failed`, `blockers`) as flex-column siblings that shrink/expand `{viewport}`'s height and trigger `ResizeObserver` → `Renderer::resize` → double draw!
     - Keep the persistent single-line `[data-cad-preview-mode]` status bar (`role="status"`) at a fixed single-line height (`h-7` / `min-h-7` or `truncate`) and place transient banners (`"Preparing the accepted PCB preview…"`, retry buttons, error alerts) inside an absolutely positioned overlay bar anchored over the bottom/top of the `relative` stage container (with `pointer-events-none` wrapper and `pointer-events-auto` on buttons) so `{viewport}`'s dimensions NEVER change during preview preparation or state transitions!
     - Preserve `[data-cad-preview-mode]`, `role="status"`, `role="alert"`, `"Preparing the accepted PCB preview…"`, `"Retry generation"`, `"Retry PCB preview"`, and all existing `cad_presentation` unit tests.
- **Done condition:** `cargo test -p boardstudio-web-host`, `cargo test -p boardstudio-web-ui-shared`, `cargo test -p boardstudio-web-case`, `cargo check --target wasm32-unknown-unknown -p boardstudio-web-case -p boardstudio-web-ui-shared`, plus unit tests verifying warm-hit detection and non-resizing overlay structure in `CasePanelBody`.

#### Wave 1 Pass XD (Coordinator Merge, Wiring, Review & Benchmarks)
1. Merge W1-A, W1-B, W1-C; immediately `git worktree remove` each lane worktree; check `df -h .` > 50 GiB free.
2. Wire any cross-lane idle shader/board-mesh prewarm seam (only if measured `settleMaxLoafMs` stays clean — verify!).
3. Run `cargo fmt --all --check`, `python3 scripts/check.py repo tooling`, and full `python3 scripts/check.py`.
4. Launch read-only Claude review (`claudeAgent` / `claude-sonnet-5-5`, `effort: "medium"`, `isolation: "shared"`) auditing Wave 1 against `AGENTS.md`, `CODING_STANDARDS.md`, and warm-pool/durability/geometry invariants. Fix any Blocker/High/Medium findings.
5. Rebuild full release bundle (`python3 scripts/build-web.py`) and run `bench-workspaces.py --all-demos --include-open --repeats 3` across CPU-2D settled, SwiftShader unsettled, and SwiftShader settled (`500 ms`), plus traces of changed flows.

---

### Wave 2 — Renderer Cost, Prefetch Polish & Open/Layout CPU-2D Budget (3 Parallel Lanes)

Grounded in Wave 1 release benchmark medians (`350989c`):
- **Wave 1 achieved:** Cold `Keycaps → Case` `contentMs` Split 42 `922.5 → 550.1 ms` (`-372.4 ms`, TBT `60.6 → 10.2 ms`), Studio 60 `521.5 → 300.2 ms` (`-221.3 ms`), Macro 12 `532.3 → 284.5 ms` (`-247.9 ms`); warm `Keycaps → Case` `contentMs` `155.9 → 51.1 ms` / `164.2 → 56.8 ms` / `88.1 → 38.3 ms`; `Case → Layout 3D` and `Layout 3D → Keycaps 3D` `123–137 → 20.6–39.0 ms`; Split 42 cold `Case → Parts` `84.4 → 42.0 ms` CPU-2D (`37.0 ms` SS, now sub-50 ms on all 3 boards); `settleMaxLoafMs = 0.00 ms` everywhere; `mechanical-worker` `.wasm` `4.1 → 4.7 MB` (`+0.6 MB`).
- **Remaining Wave 2 targets:**
  - **Lane W2-A — Stage C4 + C2 Finish (`renderer/src/*` — Codex Sol High):**
    - Profile & optimize `bs:accept_scene` (`51.4 ms` Split 42) and `bs:set_scene_deserialize` (`25.6 ms` Split 42) in `renderer/src/wasm.rs` / `scene.rs`.
    - Resolve M4 (`prewarmShaders` / `prewarmBoardMeshes` dead exports) and `aa.rs`/`ground.rs` review cleanups: remove unused exports that cannot run without blocking or convert `prewarmShaders` only if step-chunked and wired in Pass XD; prepare clean `antialias` toggle seam for coordinator's gated C4 A/B + screenshot-parity benchmark (`antialias: true + SSAA` vs `antialias: false + SSAA` vs `antialias: true` MSAA-only).
  - **Lane W2-B — Stage C1 Polish & M3 Prefetch Hygiene (`runtime`, `router`, `host` — Antigravity Hydrogen High):**
    - Persist background `PreviewPcb` into `self.previews.last_pcb_preview` directly inside `run_pcb_preview_in_worker` (fixing Split 42's `62.8 ms` CPU-2D `Layout → PCB` collision and eliminating the redundant second `preview_pcb` when switching tabs mid-prefetch).
    - Deduplicate idle prefetch per `(session_epoch, revision, case_scope)` so workspace switches on an unchanged snapshot never re-trigger prefetch (`M3`).
    - Asynchronously pre-load the renderer JS/WASM module at idle (`renderer_module()`) with zero main-thread LoAF after `prefetch_pcb_preview` settles.
  - **Lane W2-C — Stage C5 Open & Layout First Mount (`core/crates/engine/*`, `web/crates/layout/src/*` — Muse Spark 1.3 Max):**
    - Natively profile `CoreEngine::validate_open` + `CoreEngine::open` on Split 42 (`41 ms` WASM `bs:open_document`) and optimize algorithmic hotspots without coarsening canonical geometry.
    - Eliminate the redundant `3×` `bs:layout_mount` / `2×` `bs:workspace_switch` re-renders observed on `Library → Split 42` (`182.8 ms` CPU-2D → target `< 120 ms`).
- **Wave 2 Pass XD & Closeout:** Merge W2-A, W2-B, W2-C; run the gated Stage C4 AA A/B benchmark + screenshot parity check on release builds and lock in the winning AA mode; run full `python3 scripts/check.py`; run mandatory read-only Claude review; rebuild final release bundle and report full before/after 3-repeat medians across Split 42, Studio 60, and Macro 12.

---

### Stage D — Deferred
`OffscreenCanvas` worker renderer remains deferred unless Wave 1 + Wave 2 measurements show page-thread renderer time still dominates.

---

## 4. Non-Negotiable Guardrails (`AGENTS.md`)
- Bind `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"` for all Cargo/browser runs.
- Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*` and `web/crates/runtime`.
- Never coarsen canonical `core/` geometry or silently drop rendered UI features (`Shape::Text`, keepout cues, loading states).
- Never batch overlapping shapes into a single `FillRule::EvenOdd` `geometry::overlay` slice.
- Never drop retained same-scope 3D/Case scenes on transient `!saved` (`Durability::Saving`), never call uncached `resolved_mechanical_cached` in pre-paint UI hooks, and retain intra-project `WARM_POOL` canvases across `instance_id: None ↔ Some(...)`.
- Cancel every delayed shell/router task on workspace change and in `use_drop`; keep at most one armed `Pending*` guard across await points.
- Never add `sleep`/`setTimeout`/`yield` delays that shift work past `raf2` or into the settle window unless JSON `maxLoafMs`, `settleMaxLoafMs`, `postPaintMaxLoafMs`, and adjacent-tab `ms` do not worsen.

---

## 5. Progress Tracker
- [x] Stage C0 (`4d6f04719`) & Stage C0.5 (`66eb0284a`) — Instrumentation, native profiles, and V8 CPU traces
- [x] Wave 1 — Lane W1-A (`ab4d16e8b`: C1 off-thread mechanical & `preview_pcb` prefetch)
- [x] Wave 1 — Lane W1-B (`0384f8ff6`: C2 + C3 renderer fast `SurfaceClipper`, grow-only `SupersamplePass`, `bs:patch_bodies`)
- [x] Wave 1 — Lane W1-C (`d23da3447`: C3 web instant warm 3D reattach & zero-resize Case layout)
- [x] Wave 1 — Pass XD merge (`bb86c079e`), full `check.py`, Claude review fixes (`350989c`), & release benchmarks
- [x] Wave 2 — Lanes W2-A (`baa94f7ce`: renderer mesh reuse, bulk `{x,y}` deserialize, M4 cleanup, AA seam), W2-B (`a56eb44ee`: worker-loop `last_pcb_preview`, M3 dedupe, async renderer preload), W2-C (`5bff9ce28`: `open_document` normalize cache, `use_reactive_slot_eq` Layout bundle)
- [x] Wave 2 Pass XD — Merge (`8b46da9fa`), full `check.py` (green), Claude read-only review (0 Blocker/High/Medium + L3 fix `099fbac`), gated C4 AA A/B + pixel parity (`ssaa_no_msaa` verified `mean_abs=0.0000`, `0.000%` px > 2), & final release benchmarks
