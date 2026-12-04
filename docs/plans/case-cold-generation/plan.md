# Case Cold-Generation Performance Plan

Baseline: `dev` @ `ef76f32b8` or the current local `dev` HEAD at execution time (local `dev` is 750 ahead of `origin/dev`; branch from local HEAD, never from origin).
Audit: cold-generation investigation, this session (`scripts/bench-workspaces.py`, packaged SwiftShader build + native release probe, probe since removed).
Reviewed by Claude Opus 5.5 (High), read-only — verdict on v1: do not approve (3 Blockers, 5 High). This revision addresses every Blocker/High/Medium finding; reviewer claims were spot-verified against the code before incorporation.

## Goal

Cut cold 3D case generation latency — first Case visit (to exact scene) and first STEP/STL export in a fresh session — without changing generated geometry beyond explicitly budgeted items (Phase 7), weakening exact-STEP correctness ([ADR-0015](../adr/0015-exact-generated-cad-and-mesh-preview-scope.md)), or coupling export validity to preview currency ([ADR-0016](../adr/0016-export-ownership-is-separate-from-preview-currency.md)).

Measured Phase 0 baseline (SwiftShader, release `build-web.py` build, medians of `--repeats 3`; note Phase 0 `--gpu` had fallen back to SwiftShader before `scripts/bench-workspaces.py` added `--ignore-gpu-blocklist --enable-gpu` — real AMD Radeon 780M GPU measurements added in [Validation Plan](#validation-plan); `contentMs` = Case canvas selector ready, `stableMs` = scene settled):

| Demo | Settle | Cold content | Cold stable | Stable subs | Warm content | Warm stable | 3D Case mech RTT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Split 42 | 0 ms | 516.1 ms | 1078.5 ms | 2 | 90.5 ms | 228.3 ms | 149.2 ms |
| Split 42 | 1000 ms | 540.9 ms | 1068.5 ms | 2 | 43.0 ms | 203.8 ms | 0.0 ms |
| Studio 60 | 0 ms | 519.6 ms | 559.8 ms | 1 | 200.6 ms | 244.5 ms | 21.3 ms |
| Studio 60 | 1000 ms | 301.1 ms | 753.5 ms | 2 | 44.4 ms | 201.5 ms | 0.0 ms |

*(Note: on Studio 60 at `--settle-ms 0`, `stableMs` = 559.8 ms settled on `stableSceneSubmissions = 1` draft before exact upload, and exact `patch_bodies` landed later; `--settle-ms 1000` shows the full exact-uploaded `stableSceneSubmissions = 2` settle at 753.5 ms. Pre-plan audit baseline was Split 42 964/1512 ms, Studio 60 766/1094 ms.)*

Cold Split 42 trace attribution (`.evidence/phase0-trace-split42-cold-case.json`):
- `0–101 ms`: `bs:workspace_switch`, `bs:case_workspace_render`, `bs:draft_case_scene` (4–6 ms), `bs:viewport_project_scene`.
- `151–340 ms`: `bs:canvas_init` (`renderer_new` 13 ms, `set_scene` 143 ms incl. `build_board_meshes` 82 ms and `accept_scene` 39 ms, `supersample_new` 1 ms).
- `433–527 ms`: `bs:first_draw` (`shadow_pass` 10 ms + `draw_pass` 84 ms).
- **Settled:** `contentMs` fires right after `bs:first_draw` on the **draft** scene (`sceneSubmissions = 1`), *before* `bs:case_auto_gen` starts at `535 ms`. Exact `bs:patch_bodies` lands at `765–804 ms` (`~39 ms`) and exact `bs:render` at `897–909 ms` (`stableSceneSubmissions = 2`), before `stableMs` (~1078 ms). In `cold tabs:Keycaps → Case`, mechanical inputs are already cached (`mech_rtt = 0 ms`); `mech_rtt` (`149.2 ms` Split 42 / `21.3 ms` Studio 60) only appears on `3D:Layout 3D → Case` after the keycap edit when `--settle-ms 0`.

Evidence files (gitignored under `.evidence/`): `phase0-bench-settle0.{json,txt}`, `phase0-bench-settle1000.{json,txt}`, `phase0-bench-gpu-settle0.{json,txt}`, `phase0-trace-split42-cold-case.json`. Original checkout dirty-file count (read-only): `54`.

## Success Criteria

> **Mid-phase pivot outcome (Phases 1–5 + cleanup + Phase 6 observability):** Phase 1 telemetry proved CAD generation is already off the critical path in headless SwiftShader (`bs:cad_body_total:w0` finishes in `61.5 ms` at `+66.7 ms` post-paint on Split 42 and `16.7 ms` at `+19.8 ms` on Studio 60; `bs:cad_pre` is `3.1–4.8 ms`; `bs:cad_tessellate` is `0.00 ms` with `0` retries). Consequently, original Phase 6 was **cut** by its `<10%` data gate, Phase 7 was **deferred** for cold Case, and Criterion 1's `≥40%` SwiftShader `stableMs` reduction cannot be reached via CAD-side optimization while SwiftShader GPU passes (`~365 ms` swap/draw × 2), `bs:canvas_init` (`181 ms`), and `bs:renderer_display` (`66–74 ms`) dominate wall time. Wait-free CAD metrics and measured branch outcomes are recorded in [Validation Plan](#validation-plan) below.

1. [ ] Cold `stableMs` (time-to-exact, `stableSceneSubmissions = 2`) drops ≥40% for both demos vs the Phase 0 baseline table above (`≤ 647 ms` Split 42 `--settle-ms 0`, `≤ 641 ms` Split 42 `--settle-ms 1000`, `≤ 452 ms` Studio 60 `--settle-ms 1000`; median of `--repeats 3`, release `build-web.py` build, same machine, both `--settle-ms 0` and `--settle-ms 1000` reported; note Studio 60 `--settle-ms 0` rises from `stableSub = 1` draft-only once exact lands before settle). **Not met on SwiftShader** (achieved `1027.7 ms` / `1019.1 ms` Split 42, `760.0 ms` / `739.1 ms` Studio 60 `stableSub = 2`; `-4.7%` / `-4.6%` Split 42, `-1.9%` Studio 60 `s=1000`) because SwiftShader rendering/init gates frame settle even with `20–67 ms` CAD completion. Cold `contentMs` target (`±5%`): Split 42 met (`514.1 ms` / `530.5 ms`), Studio 60 `--settle-ms 0` improved `-42%` (`519.6 → 301.3 ms`), while Studio 60 `--settle-ms 1000` (`318.7 ms` vs `≤ 316 ms` target, `+5.8%` / `+17.6 ms` across 3-run variance) narrowly missed the strict `5%` threshold. `3D:Layout 3D → Case` `mech_rtt` remained within run variance at `--settle-ms 0` (`149.2 → 152.3 ms` Split 42, `21.3 → 17.7 ms` Studio 60; `0.0 ms` when settled at `--settle-ms 1000`). Warm Case improved or held (`+5.8%` / `+8.1%` within the `±10%` noise bar).
2. [x] Exports build each body at most once per export-worker lifetime *within `EXPORT_CACHE` capacity/topology bounds* (`CACHE_ENTRIES`, memory/solid budgets, `CACHE_ENTRY_TOPOLOGY`), including within a single package export (via `EXPORT_CACHE` in `cad/wasm/src/model/generated/cache.rs` + retained/serialized `ExportWorkerSlot`), and a repeat export of an unchanged cacheable capture performs zero exact rebuilds — proven by Phase 2 unit/CAD test `repeat_manufacturing_exports_hit_export_cache_without_rebuilding` (`build_ms = 0.0`, identical STEP/STL bytes). Rebuilding exact models once inside the isolated export worker, even after a warm preview, is accepted under ADR-0016. Larger captures exceeding cache bounds continue to evict/rebuild rather than unboundedly grow WASM heap.
3. [x] No unintended geometry change: all existing CAD/mechanical/runtime suites pass; golden STEP/STL fixtures are unchanged (Phase 7 deferred).
4. [x] Every cold phase is attributable in bench output per worker slot and post-`canvas_init` mount (`bs:cad_pre:w*`, `bs:cad_fast:w*`, `bs:cad_build:w*`, `bs:cad_tessellate:w*`, `bs:mech_worker_stage_*`, `bs:canvas_post_init`, `bs:renderer_updates`, `bs:renderer_display`, `bs:renderer_handles`).
5. [x] `AGENTS.md` invariants hold: no canonical `core/` geometry changes, no new non-test `unwrap/expect`, no preview mesh ever becomes export output, export capture/revision validation preserved.

## Approach

Fix in dependency order: measure first, then remove startup serialization, then remove duplicated work, then reduce input density. The CAD kernel is fast at normal densities (native probe: ~0.1–3 ms build+mesh per body; only a synthetic 4,000-point outline reached 73 ms mesh), so kernel surgery is last and gated on measurements.

### Key decisions

- **Branch in a clean worktree from local HEAD.** The current checkout has dozens of uncommitted files (unrelated in-progress work, incl. `web/crates/case/src/mechanical_settings*` — expect later merge friction). Create `perf/case-cold-generation` in a separate worktree; leave the dirty tree untouched (repo rule: never `git stash`). This plan file is currently untracked — copy it into the worktree as part of the Phase 0 commit. One commit per phase, in phase order.
- **Prewarm one CAD worker via the existing idle-prefetch task.** The only `prewarm_mechanical_worker` call site is `web/src/shell/router.rs:260` (cancelled on workspace change, skipped for the Case workspace itself and when `has_cached_case_prefetch` holds). Extend that task; rejected: prewarming all ≤3 pool workers (CPU/memory on low-end devices) and distributing a precompiled `WebAssembly.Module` (larger change; revisit only if Phase 2 numbers disappoint).
- **Retained export worker + export-local manufacturing cache.** A warm worker alone fixes nothing for exports: `cache::manufacturing_model` (`cad/wasm/src/model/generated/cache.rs:239-254`) never stores on a miss, so every `ExportStep`/`ExportStl` rebuilds. Phase 2 therefore adds a small manufacturing cache that lives only inside the retained export worker (keyed by structural geometry equality, cleared when the worker closes, never visible to preview-scoped lookups, exports still never displace preview entries). Cancellation policy (explicit): exports serialize on the retained worker; cancelling one closes the worker and fails any other in-flight export with a retryable error. Rejected: exports on a preview-pool worker (ADR-0016).
- **Digest pass-through only.** Scoped lookups already prefilter by scope string, which already embeds the digest (`m1/…/{digest}`); the prior consolidation deliberately deleted the 626-LOC `GeometryHasher` ([case-perf-consolidation](case-perf-consolidation/plan.md) Wave 1-B). Phase 4 only stops recomputing the fingerprint in the worker. Structural equality stays authoritative; a wrong digest can only cause a miss.
- **No validation-skip fast path as originally designed.** Review proved `normalize_case_profile_region` output (deduped, outer CCW, holes reversed) is load-bearing input to the CAD builder, while the kernel emits un-normalised rings (`fillet_profile`/`group_contours` discard the normalized result). Skipping it would change geometry. Phase 6 is therefore conditional and redesigned (kernel emits normalised rings first) with a data gate.
- **Density fix with an explicit error budget.** The only authorised constant, `CASE_CHORD_ERROR_MM = 0.005` in `fillet_case_ring`, is already fully spent by arc sampling. Phase 7 must split the budget (sample finer, simplify within the remainder, deviation measured against the true arc) rather than spend it twice. True arcs through the legacy regions path stay deferred behind the Phase 8 gate, aligned with the deferred `BodyOp` cutover.

### Non-goals

No B-rep/Boolean engine change, no full `BodyOp` cutover, no renderer changes, no new dependencies (any crate change still needs the `deny.toml` license + WASM-size spike per `AGENTS.md`). Known pre-existing issue, not fixed here: the preview pool closes on `instance_id` change (`same_location` includes it), which appears to conflict with the keep-warm-across-instance-switches invariant — Phase 2 must not build on or worsen it; file separately if confirmed.

## Steps

### [x] Phase 0 — Branch and reproducible baseline (`5c8939fa3`)

- Create worktree + branch `perf/case-cold-generation` at current local `dev` HEAD; copy this plan in. Verify `git status` clean in the worktree; re-count the original checkout's dirty files and record them (do not touch them).
- Rebuild release site (`python3 scripts/build-web.py`, build lock bound: `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9`, `BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`); record baselines into `.evidence/` (gitignored — evidence pointers only in the commit): `bench-workspaces.py --demo "Split 42" --demo "Studio 60" --repeats 3` at `--settle-ms 0` and `--settle-ms 1000`, plus `--gpu` if available. Capture one trace (`--trace`) of cold Case to settle whether `contentMs` fires on draft or exact.
- Set the numeric `contentMs` target from this fresh breakdown and amend Success Criterion 1 in the same Phase 0 commit (plan + baseline table).

### [x] Phase 1 — CAD timing instrumentation (no behavior change) (`3c31ecbd6`)

- Files: `web/crates/worker-host/src/cad_worker/{dispatch.rs,types.rs,protocol.rs,client.rs}`, `web/crates/worker-host/src/cad_jobs.rs`, `cad/wasm/src/model/generated.rs` + `generated/cache.rs` (progress phases live in `cache.rs`: `building`/`tessellating`).
- Cover every entrypoint, not just preview: add progress/timing to `warm_exact_body_json`, `export_cached_assembly_json`, `export_stl_body`, and the `manufacturing_model` path (today only `preview_body_json` takes a callback and dispatch passes a no-op). Emit distinct segments — pre/fast-attempt/build/tessellate — because the fast path currently emits only `tessellating` after computing, which would mislabel time. Forward per-body durations in `CadReply` with a worker-slot suffix on span names (`bs:cad_build:w0`…) so parallel workers don't double-count against the critical path; also record tessellation retry counts (needed by Phase 7) and `model_worker` (collision/component STEP) cold time.
- Worker startup timing page-side only: time `new_cad_worker()` → `ready()` in `client.rs`; no ready-handshake wire change.
- Gate: `cargo nextest run -p boardstudio-web-worker-host`, `python3 cad/scripts/test-cad.py` (canonical `--profile cad-test --locked` run — do not use bare `cargo test --manifest-path cad/Cargo.toml`, which builds a second dev-profile tree); bench cold Case row shows the new per-slot spans. Highest-leverage validation in the plan: every later phase is judged by these numbers.

### [x] Phase 2 — Worker lifecycle: prewarm, retained export worker, export-local cache (`113129073` + cleanup `ad51eb2b4`)

- Prewarm (site: `web/src/shell/router.rs` idle-prefetch task): after `prewarm_mechanical_worker()`, also create CAD preview slot 0 for the exact `case_scope` returned by `resolve_idle_prefetch_target` (a scope mismatch closes the pool — `same_location` includes `instance_id`). Extend `has_cached_case_prefetch` so a dead/closed CAD slot 0 defeats the skip. Other slots stay lazy; renderer stays lazy.
- Export worker: replace per-operation create+close in `with_export_worker` (`web/crates/runtime/src/runtime/export_bytes.rs`) with one retained slot: closed on project close / `session_epoch` change (not every scope change), on fatal trap, and after an idle/visibility-hidden timeout (retained WASM memory never shrinks). Serializes overlapping exports (keycap STL + package export today use separate workers via `export_workers: BTreeMap<OperationId, _>`); `cancel_export` closing the shared worker fails other in-flight exports retryably — pin with a test, and update `test.export_worker` hook semantics (`case_reliability_tests` injects a fresh mock per iteration today).
- Export-local cache: in `cad/wasm` `cache.rs`, add a small thread-local manufacturing LRU used only by `manufacturing_model`, keyed/validated by structural geometry equality (reuse `matches_candidate`/`same_geometry`), bounded like the preview cache, invisible to `body`/`preview_mesh_only`/`analysis_body` lookups, cleared with the worker. This requires changing `ExportStep` dispatch (drop the dummy `"m1-independent-step-cache-miss"` behaviour for the export worker's own cache; previews remain undisplaced because the caches are disjoint and per-worker).
- Gate: `cargo nextest run -p boardstudio-web-runtime` (incl. `case_reliability_tests`, export-lease tests); `python3 cad/scripts/test-cad.py`; bench at both settle values: cold `stableMs` improves, and Phase 1 timings prove Criterion 2 (≤1 build/body across a package export; 0 on repeat).

### [x] Phase 3 — Dispatch efficiency: readiness-aware balancing, cheaper yields (`8ab01a798` + spill threshold `ad51eb2b4`)

- Files: `web/crates/runtime/src/runtime/exports.rs` (`generate_preview_batches`, `body_pool_slot`), `web/crates/worker-host/src/cad_worker/dispatch.rs` (`yield_to_worker` and its other callers).
- Replace role-modulo slotting with readiness-aware greedy balancing: cost per body = region points + holes + features + ops ring segments (ops bodies have near-zero region points — count segments, or use Phase 1 measured per-body costs once available); assign to ready workers first, spin cold slots in the background, and only place work on a cold slot when its measured startup cost is below the queued work it would take (Phase 2's prewarmed slot 0 must not be bypassed by balancing onto cold slots 1–2). Keep role affinity as tiebreak for warm-cache hits across edits.
- Yields: time-box the per-body yield (yield only if ≥8 ms since last yield, via `MessageChannel`), but keep the unconditional post-kernel yield + cancel check in `run_request` and the keycap-batch yields intact — they are separate call sites of the same helper. State honestly in code/tests: cancel latency bound is 8 ms + one synchronous body, because cancel messages only land at yields.
- Gate: exports tests updated only where slotting expectations change; add a unit test pinning balanced assignment (11-body gasket assembly) and cold-slot avoidance. Bench: cold `stableMs` improves on multi-body demos at both settle values.

### [x] Phase 4 — Single fingerprint computation (`17c5c4f32`)

- Files: `web/crates/worker-host/src/cad_jobs.rs` (`CadRequest`, `body_geometry_fingerprint`), `cad_worker/{types.rs,dispatch.rs,client.rs}` (`WireRequest` is `deny_unknown_fields`).
- Add a length-checked `body_digests` field to `CadRequest`/`WireRequest` (update every struct literal and test mock), pass the host-computed digest through, use it in `prepared_body_cache_key`, and delete the worker-side clone+JSON+SHA-256 recomputation (`dispatch.rs` `prepared_body_cache_key`). No `CachedBody` digest field and no CAD-cache lookup change: scoped lookup already prefilters by the digest-bearing scope string, and structural equality (`matches_candidate`, `remember`) remains the only authority, so a wrong digest can only miss.
- Gate: `cargo nextest run -p boardstudio-web-worker-host -p boardstudio-web-runtime`; `python3 cad/scripts/test-cad.py` cache tests pass unchanged.

### [x] Phase 5 — Mechanical chain: join in-flight work, then span-driven fixes (`40b30023a` + cleanup `ad51eb2b4`)

- Already done upstream (do not re-implement): `PendingJobs::pop_next` is foreground-first and foreground enqueue drops queued background mechanical work (`web/crates/runtime/src/mechanical_worker.rs`). Phase 5 first verifies the one remaining suspected gap — a foreground request arriving while a background resolve for the same (accepted, scope) is in flight may duplicate the resolve — with a failing test; only if confirmed, make foreground join the in-flight job's reply instead of enqueuing a second resolve.
- Then, only if Phase 1 + `bs:mech_worker_*` data keep the Split 42 resolve (122 ms) in the cold top-3, add mechanical stage spans and deduplicate proven hot repeats (candidates: `expanded_outline` sites in `gasket/internal.rs:182/189/195/217`, `resolve_frame_contours` at `resolve.rs:654/681`, bezel-probe re-placement), each behind existing hash caches.
- Gate: `cargo nextest run -p boardstudio-core-mechanical -p boardstudio-web-runtime`; diagnostic-order tests unchanged (preserve `frame-outline` before `validate_base_inputs`).

### [x] Phase 6 — Cut (data gate) & Post-`canvas_init` Telemetry (`2947ac1` + cleanup)

- **Original normalized-IR optimization — CUT:** Phase 1 measured `bs:cad_pre` at `4.78 ms` (Split 42, 21 bodies) and `3.07 ms` (Studio 60, 4 bodies), with `bs:cad_build = 0.00 ms` (`bs:cad_fast:w0 = 56.69 ms` / `13.60 ms`) — below the `≥10%` cold-time gate and immaterial against SwiftShader frame times, so the risky kernel IR normalization bypass was cut cleanly.
- **Amended Phase 6 host-ordering experiment — REVERTED:** Skipping the `sleep(120)` debounce in `web/crates/case/src/cad_presentation.rs` when prewarmed slot 0 is ready caused exact CAD delivery + `patch_bodies` to collide with initial paint at `--settle-ms 0`, regressing `contentMs` (`514.1 → 866.9 ms` Split 42, `301.3 → 656.7 ms` Studio 60) and `maxLoafMs` (`62.4 → 271.3 ms` Split 42, `51.8 → 310.7 ms` Studio 60) with zero `stableMs` gain (`1027.7 → 1061.5 ms`; recorded in `.evidence/phase6-bench-settle0.json`). Reverted cleanly.
- **Landed telemetry (`canvas.rs`):** Small `PerfSpan` scopes (`performance.now()` / `performance.measure()`) on mount and non-drag renderer updates (`bs:canvas_post_init`, `bs:renderer_updates`, `bs:renderer_display` — exposing `66.4–74.4 ms` synchronous `setState` on Split 42 — and `bs:renderer_handles`). (`data-case-fidelity` was dropped after review confirmed `data-cad-preview-mode` already reports Case fidelity accurately.)

### [x] Phase 7 — Deferred for cold Case (data gate)

- Phase 1–6b telemetry recorded `tessellate_retries = 0` and `bs:cad_tessellate = 0.00 ms` across both demos, with all worker-side CAD work (`bs:cad_body_total:w0 = 61.5 ms` Split 42 / `16.7 ms` Studio 60) already completing cleanly under GPU compositing without affecting cold `stableMs`. Original density/tessellation geometry changes are deferred unless dense-outline (>4,000-pt) paths are prioritized at Phase 8.

### [ ] Phase 8 — Decision gate (awaiting user decision — no code unless approved)

- Real-GPU measurements (`AMD Radeon 780M Graphics (radeonsi phoenix ACO), OpenGL ES 3.2`) confirm CAD is no longer the bottleneck: on Split 42 at `--settle-ms 0`, `bs:cad_body_total:w0` finishes in `59.3 ms` at `291.4 ms` (`~142 ms` *before* `bs:canvas_init` finishes at `433.2 ms`), while main-thread/renderer mount work drives `contentMs` (`632.0 ms`) / `stableMs` (`677.7 ms`):
  1. **Draw exact first when CAD is already done** (skip draft upload + `patch_bodies` + 2nd draw when `w0` finishes before canvas init; est. ~100–150 ms).
  2. **Cut or overlap canvas mount setup** (`bs:canvas_init` `184.1 ms`, incl. `bs:build_board_meshes` `70.7 ms` / `bs:set_scene` `130.0 ms`).
  3. **Trim synchronous display update** (`bs:renderer_display` `69.3 ms`).
  - Dense-outline CAD work remains deferred behind option `(b)` (`BodyOp` cutover). Do not start either without explicit approval.

## Validation Plan

- [x] Per phase (worktree, build lock bound): crate-scoped `cargo nextest` + `python3 cad/scripts/test-cad.py` + `scripts/check.py quick` gates executed per commit; mid-phase Opus cleanup fixes applied (`ad51eb2b4`).
- [x] Release build (`build-web.py`) + `bench-workspaces.py` (`--repeats 3`, `--settle-ms 0` and `1000`) comparison vs Phase 0:

| Demo | Settle | Phase 0 content / stable (`sub`) | Branch tip content / stable (`sub`) | Cold `maxLoaf` P0 → Tip | Warm Case P0 → Tip | 3D Case `bs:mech_rtt` P0 → Tip |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Split 42 | 0 ms | 516.1 / 1078.5 ms (`2`) | 514.1 / 1027.7 ms (`2`) | 67.3 → 62.4 ms | 90.5/228.3 → 70.7/211.9 ms | 149.2 → 152.3 ms |
| Split 42 | 1000 ms | 540.9 / 1068.5 ms (`2`) | 530.5 / 1019.1 ms (`2`) | 66.5 → 59.9 ms | 43.0/203.8 → 44.8/220.3 ms | 0.0 → 0.0 ms |
| Studio 60 | 0 ms | 519.6 / 559.8 ms (`1`) | 301.3 / 760.0 ms (`2`) | 212.7 → 51.8 ms | 200.6/244.5 → 159.5/194.7 ms | 21.3 → 17.7 ms |
| Studio 60 | 1000 ms | 301.1 / 753.5 ms (`2`) | 318.7 / 739.1 ms (`2`) | 54.6 → 51.1 ms | 44.4/201.5 → 46.9/187.0 ms | 0.0 → 0.0 ms |

*(Post-paint CAD worker totals at `settle = 1000 ms` on SwiftShader: Split 42 `bs:cad_body_total:w0 = 61.5 ms` [`cad_pre = 4.8 ms`, `cad_fast = 56.7 ms`, `cad_build = 0.0 ms`, `cad_tessellate = 0.0 ms`], finishing `+66.7 ms` post-paint; Studio 60 `bs:cad_body_total:w0 = 16.7 ms` [`cad_pre = 3.1 ms`, `cad_fast = 13.6 ms`], finishing `+19.8 ms` post-paint. Evidence: `.evidence/phase6b-bench-settle{0,1000}.json`.)*

- [x] Real-GPU (`AMD Radeon 780M Graphics`, `--gpu` with `--ignore-gpu-blocklist --enable-gpu` in `scripts/bench-workspaces.py`, `--repeats 3`, base `ef76f32b8` vs tip `.evidence/gpu-{base,tip}-settle{0,1000}.json`):

| Demo | Settle | Base `ef76f32b8` content / stable | Tip `content` / `stable` (`stable` Δ) | Cold `maxLoaf` Base → Tip |
| --- | ---: | ---: | ---: | ---: |
| Split 42 | 0 ms | 627.8 / 743.9 ms | 632.0 / 677.7 ms (`-8.9%`) | 337.4 → 333.8 ms |
| Split 42 | 1000 ms | 467.9 / 531.3 ms | 464.2 / 514.1 ms (`-3.2%`) | 334.3 → 341.1 ms |
| Studio 60 | 0 ms | 279.6 / 327.8 ms | 358.0 / 406.1 ms *(+1/3 vs +2/3 ~90 ms mech RTT runs)* | 0.0 → 125.4 ms |
| Studio 60 | 1000 ms | 254.4 / 301.0 ms | 247.2 / 288.3 ms (`-4.2%`) | 138.8 → 0.0 ms |

- [x] Behavior proof beyond perf: `cad/wasm` `repeat_manufacturing_exports_hit_export_cache_without_rebuilding`, `case_reliability_tests` (incl. `cancel_waiting_export_leaves_active_export_and_worker_alive`, `prewarm_case_preview_worker_does_not_evict_mismatched_scope_pool`), `exports.rs` LPT/cold-slot tests, `mechanical_worker` `foreground_request_joins_matching_in_flight_background_mechanical_job`.
- [x] Final branch validation (`8145bc1ae`): read-only Opus 5.5 (High) sign-off (`"all resolved, ready for the Phase 8 decision"`), `scripts/check.py lint` (`test-css` + native & `wasm32` `--all-targets -D warnings`), `cargo nextest run -p boardstudio-web-runtime` (`116/116`), `boardstudio-cad-wasm` wasm clippy, `cad/scripts/test-cad.py` (`114/114` CAD), `test-cad-provider.py`, and `test-cad-browser.py` (`8a1983a14`). Earlier full `check.py --keep-going` on `109bd6c8b` (`.evidence/final-check2.log`) also passed `repo`, `tooling`, and all `2,318` workspace native tests; `browser` failed on pre-existing `renderer_host_tests.rs:307` (`49/50` pass) and an unexplained `run-drag-browser.py` `Live preview checkbox` timeout after `collision` (open question; detached base probe was cancelled before finishing).

## Risks / Open Questions

- Prewarm may simply never fire in real fast tab-switching (idle task cancelled per switch) — Phase 0/2 benches at `--settle-ms 0` are the honest test; if prewarm only helps at 1000 ms settle, say so and rely on Phases 3–5 for the zero-settle path.
- Retained export worker: trapped-module handling (`queue.fatal` → close, verified), serialization of previously parallel exports (accepted, pinned by test), and permanent WASM memory residency (mitigated by idle/visibility close). `model_worker` remains a separate lazy cold instance competing for cores on cold Case visits — attributed in Phase 1, lifecycle changes for it are out of scope unless data says otherwise.
- Phase 6 remains the highest-correctness-risk item and is cut by default unless its data gate passes and the normalised-IR redesign is reviewed.
- Unverified by the reviewer (settle in Phase 0/1, don't assume): whether `contentMs` fires on draft vs exact (trace), `MessageChannel` vs `setTimeout` ordering against page→worker cancels in Chrome, the Phase 5 duplicate-resolve gap, per-worker memory, worker `setTimeout` clamping.
- Open questions: None blocking. Assumed defaults (change on request): branch name `perf/case-cold-generation`; SwiftShader primary with `--gpu` secondary; Phase 8 defaults to option (b) if reached.
