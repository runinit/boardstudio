# Case Cold-Generation Performance Plan

Baseline: `dev` @ `ef76f32b8` or the current local `dev` HEAD at execution time (local `dev` is 750 ahead of `origin/dev`; branch from local HEAD, never from origin).
Audit: cold-generation investigation, this session (`scripts/bench-workspaces.py`, packaged SwiftShader build + native release probe, probe since removed).
Reviewed by Claude Opus 5.5 (High), read-only — verdict on v1: do not approve (3 Blockers, 5 High). This revision addresses every Blocker/High/Medium finding; reviewer claims were spot-verified against the code before incorporation.

## Goal

Cut cold 3D case generation latency — first Case visit (to exact scene) and first STEP/STL export in a fresh session — without changing generated geometry beyond explicitly budgeted items (Phase 7), weakening exact-STEP correctness ([ADR-0015](../adr/0015-exact-generated-cad-and-mesh-preview-scope.md)), or coupling export validity to preview currency ([ADR-0016](../adr/0016-export-ownership-is-separate-from-preview-currency.md)).

Measured Phase 0 baseline (SwiftShader, release `build-web.py` build, medians of `--repeats 3`; `--gpu` also resolved to SwiftShader in this headless environment; `contentMs` = Case canvas selector ready, `stableMs` = scene settled):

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

1. Cold `stableMs` (time-to-exact, `stableSceneSubmissions = 2`) drops ≥40% for both demos vs the Phase 0 baseline table above (`≤ 647 ms` Split 42 `--settle-ms 0`, `≤ 641 ms` Split 42 `--settle-ms 1000`, `≤ 452 ms` Studio 60 `--settle-ms 1000`; median of `--repeats 3`, release `build-web.py` build, same machine, both `--settle-ms 0` and `--settle-ms 1000` reported; note Studio 60 `--settle-ms 0` will rise from `stableSub = 1` draft-only once exact lands before settle, or drop vs true exact completion). Cold `contentMs` numeric target: because trace attribution proves `contentMs` fires on draft `first_draw` (`0 ms` mech work on `cold tabs:Keycaps → Case`; renderer init out of scope), in-scope CAD-worker/prewarm phases remove `0 ms` from `cold tabs` `contentMs` — target is no regression beyond ±5% noise (`≤ 542 ms` Split 42 `--settle-ms 0` / `≤ 568 ms` `--settle-ms 1000`; `≤ 546 ms` / `≤ 316 ms` Studio 60), while Phase 5 tracks `3D:Layout 3D → Case` `mech_rtt` (`149.2 ms` Split 42) separately if triggered. Warm rows do not regress beyond noise (±10%).
2. Exports build each body at most once per export-worker lifetime, including within a single package export (today `assembly-step` + per-part STL/STEP each rebuild via the never-storing `manufacturing_model`), and a repeat export of an unchanged capture performs zero exact rebuilds — proven by Phase 1 per-body timings. STEP bytes stay identical to the pre-change build for the same captured inputs (except the documented Phase 7 fixture updates). Rebuilding exact models once inside the isolated export worker, even after a warm preview, is accepted — cross-worker exact-model sharing is rejected under ADR-0016.
3. No unintended geometry change: all existing CAD/mechanical/runtime suites pass (only tests pinning changed internals are updated); golden STEP/STL fixtures change only in the Phase 7 commit, each diff explained by the Phase 7 error budget.
4. Every cold phase is attributable in bench output per worker slot (no >100 ms unattributed gap on the cold Case row besides SwiftShader draw/upload).
5. `AGENTS.md` invariants hold: no canonical `core/` geometry coarsening beyond an explicitly budgeted sampling change, no new `unwrap/expect`, no preview mesh ever becomes export output, export capture/revision validation unchanged.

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

### Phase 0 — Branch and reproducible baseline

- Create worktree + branch `perf/case-cold-generation` at current local `dev` HEAD; copy this plan in. Verify `git status` clean in the worktree; re-count the original checkout's dirty files and record them (do not touch them).
- Rebuild release site (`python3 scripts/build-web.py`, build lock bound: `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9`, `BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`); record baselines into `.evidence/` (gitignored — evidence pointers only in the commit): `bench-workspaces.py --demo "Split 42" --demo "Studio 60" --repeats 3` at `--settle-ms 0` and `--settle-ms 1000`, plus `--gpu` if available. Capture one trace (`--trace`) of cold Case to settle whether `contentMs` fires on draft or exact.
- Set the numeric `contentMs` target from this fresh breakdown and amend Success Criterion 1 in the same Phase 0 commit (plan + baseline table).

### Phase 1 — CAD timing instrumentation (no behavior change)

- Files: `web/crates/worker-host/src/cad_worker/{dispatch.rs,types.rs,protocol.rs,client.rs}`, `web/crates/worker-host/src/cad_jobs.rs`, `cad/wasm/src/model/generated.rs` + `generated/cache.rs` (progress phases live in `cache.rs`: `building`/`tessellating`).
- Cover every entrypoint, not just preview: add progress/timing to `warm_exact_body_json`, `export_cached_assembly_json`, `export_stl_body`, and the `manufacturing_model` path (today only `preview_body_json` takes a callback and dispatch passes a no-op). Emit distinct segments — pre/fast-attempt/build/tessellate — because the fast path currently emits only `tessellating` after computing, which would mislabel time. Forward per-body durations in `CadReply` with a worker-slot suffix on span names (`bs:cad_build:w0`…) so parallel workers don't double-count against the critical path; also record tessellation retry counts (needed by Phase 7) and `model_worker` (collision/component STEP) cold time.
- Worker startup timing page-side only: time `new_cad_worker()` → `ready()` in `client.rs`; no ready-handshake wire change.
- Gate: `cargo nextest run -p boardstudio-web-worker-host`, `python3 cad/scripts/test-cad.py` (canonical `--profile cad-test --locked` run — do not use bare `cargo test --manifest-path cad/Cargo.toml`, which builds a second dev-profile tree); bench cold Case row shows the new per-slot spans. Highest-leverage validation in the plan: every later phase is judged by these numbers.

### Phase 2 — Worker lifecycle: prewarm, retained export worker, export-local cache

- Prewarm (site: `web/src/shell/router.rs` idle-prefetch task): after `prewarm_mechanical_worker()`, also create CAD preview slot 0 for the exact `case_scope` returned by `resolve_idle_prefetch_target` (a scope mismatch closes the pool — `same_location` includes `instance_id`). Extend `has_cached_case_prefetch` so a dead/closed CAD slot 0 defeats the skip. Other slots stay lazy; renderer stays lazy.
- Export worker: replace per-operation create+close in `with_export_worker` (`web/crates/runtime/src/runtime/export_bytes.rs`) with one retained slot: closed on project close / `session_epoch` change (not every scope change), on fatal trap, and after an idle/visibility-hidden timeout (retained WASM memory never shrinks). Serializes overlapping exports (keycap STL + package export today use separate workers via `export_workers: BTreeMap<OperationId, _>`); `cancel_export` closing the shared worker fails other in-flight exports retryably — pin with a test, and update `test.export_worker` hook semantics (`case_reliability_tests` injects a fresh mock per iteration today).
- Export-local cache: in `cad/wasm` `cache.rs`, add a small thread-local manufacturing LRU used only by `manufacturing_model`, keyed/validated by structural geometry equality (reuse `matches_candidate`/`same_geometry`), bounded like the preview cache, invisible to `body`/`preview_mesh_only`/`analysis_body` lookups, cleared with the worker. This requires changing `ExportStep` dispatch (drop the dummy `"m1-independent-step-cache-miss"` behaviour for the export worker's own cache; previews remain undisplaced because the caches are disjoint and per-worker).
- Gate: `cargo nextest run -p boardstudio-web-runtime` (incl. `case_reliability_tests`, export-lease tests); `python3 cad/scripts/test-cad.py`; bench at both settle values: cold `stableMs` improves, and Phase 1 timings prove Criterion 2 (≤1 build/body across a package export; 0 on repeat).

### Phase 3 — Dispatch efficiency: readiness-aware balancing, cheaper yields

- Files: `web/crates/runtime/src/runtime/exports.rs` (`generate_preview_batches`, `body_pool_slot`), `web/crates/worker-host/src/cad_worker/dispatch.rs` (`yield_to_worker` and its other callers).
- Replace role-modulo slotting with readiness-aware greedy balancing: cost per body = region points + holes + features + ops ring segments (ops bodies have near-zero region points — count segments, or use Phase 1 measured per-body costs once available); assign to ready workers first, spin cold slots in the background, and only place work on a cold slot when its measured startup cost is below the queued work it would take (Phase 2's prewarmed slot 0 must not be bypassed by balancing onto cold slots 1–2). Keep role affinity as tiebreak for warm-cache hits across edits.
- Yields: time-box the per-body yield (yield only if ≥8 ms since last yield, via `MessageChannel`), but keep the unconditional post-kernel yield + cancel check in `run_request` and the keycap-batch yields intact — they are separate call sites of the same helper. State honestly in code/tests: cancel latency bound is 8 ms + one synchronous body, because cancel messages only land at yields.
- Gate: exports tests updated only where slotting expectations change; add a unit test pinning balanced assignment (11-body gasket assembly) and cold-slot avoidance. Bench: cold `stableMs` improves on multi-body demos at both settle values.

### Phase 4 — Single fingerprint computation

- Files: `web/crates/worker-host/src/cad_jobs.rs` (`CadRequest`, `body_geometry_fingerprint`), `cad_worker/{types.rs,dispatch.rs,client.rs}` (`WireRequest` is `deny_unknown_fields`).
- Add a length-checked `body_digests` field to `CadRequest`/`WireRequest` (update every struct literal and test mock), pass the host-computed digest through, use it in `prepared_body_cache_key`, and delete the worker-side clone+JSON+SHA-256 recomputation (`dispatch.rs` `prepared_body_cache_key`). No `CachedBody` digest field and no CAD-cache lookup change: scoped lookup already prefilters by the digest-bearing scope string, and structural equality (`matches_candidate`, `remember`) remains the only authority, so a wrong digest can only miss.
- Gate: `cargo nextest run -p boardstudio-web-worker-host -p boardstudio-web-runtime`; `python3 cad/scripts/test-cad.py` cache tests pass unchanged.

### Phase 5 — Mechanical chain: join in-flight work, then span-driven fixes

- Already done upstream (do not re-implement): `PendingJobs::pop_next` is foreground-first and foreground enqueue drops queued background mechanical work (`web/crates/runtime/src/mechanical_worker.rs`). Phase 5 first verifies the one remaining suspected gap — a foreground request arriving while a background resolve for the same (accepted, scope) is in flight may duplicate the resolve — with a failing test; only if confirmed, make foreground join the in-flight job's reply instead of enqueuing a second resolve.
- Then, only if Phase 1 + `bs:mech_worker_*` data keep the Split 42 resolve (122 ms) in the cold top-3, add mechanical stage spans and deduplicate proven hot repeats (candidates: `expanded_outline` sites in `gasket/internal.rs:182/189/195/217`, `resolve_frame_contours` at `resolve.rs:654/681`, bezel-probe re-placement), each behind existing hash caches.
- Gate: `cargo nextest run -p boardstudio-core-mechanical -p boardstudio-web-runtime`; diagnostic-order tests unchanged (preserve `frame-outline` before `validate_base_inputs`).

### Phase 6 — Conditional: normalised prepared IR (data-gated, highest risk)

- Go/no-go first: proceed only if Phase 1 timings show CAD-side re-normalisation/proofs are a material share (≥10%) of cold build time on demo bodies. Otherwise cut this phase and record why.
- If proceeding, the safe design is the opposite direction from v1: (1) kernel `prepare` (`core/crates/kernel/src/case.rs`: `fillet_profile`, `group_contours`, region emission) emits the already-computed normalised rings instead of discarding them — a deliberate prepared-IR change with fixture updates in this commit; (2) CAD keeps a cheap normalisation (dedupe + orientation) that is provably a no-op on normalised input and skips only the exact area/pairwise proofs for host-flagged bodies (wire flag like `step_only`, never an IR/document field); (3) the flag is part of CAD cache identity, or flagged entries are never served to scope-less lookups (`analysis_body`, `manufacturing_model` use `lookup(ir, None)`).
- Gate: `python3 cad/scripts/test-cad.py` + `cargo nextest run -p boardstudio-core-kernel`; negative tests (flagged body with non-finite coordinate rejected; unflagged invalid IR rejected with today's messages; flagged-built model never served to an unflagged analysis lookup). If review finds any path where foreign bytes can acquire the flag, cut the phase.

### Phase 7 — Density and tessellation scope (budgeted geometry change)

- Chord budget split: in `core/crates/kernel/src/outline.rs::fillet_case_ring` (`CASE_CHORD_ERROR_MM = 0.005`, today fully spent), sample arcs finer (e.g. 0.0025 mm) and simplify inside the `fillet_profile` retry loop *before* its `.is_ok()` validation, with total deviation vs the true arc ≤0.005 mm proven by a unit test measuring against the arc, not the sampled polyline. Note prepared output also feeds DFM (`dfm::check_with_fixes`), module findings, and gasket motion validation — all are in this phase's blast radius. STEP/STL fixture changes are expected in this commit only, each tied to the budget (Criterion 3 amendment).
- Fast-vs-exact chooser: in the `cad/wasm` preview path, build exact directly when circular-feature count makes preview non-cheaper (threshold from Phase 1 data; flat-sheet fast path unchanged). Intended UX change, stated explicitly: ADR-0015-class exact refusals (cone/wall crossings etc.) will now surface at preview time instead of export time for those bodies.
- Tessellation retry: only if Phase 1 retry counts are non-trivial on real bodies. The whole-shell resample is a watertightness rule (caps must keep wall chords — `tessellation.rs`); any scoped retry must re-mesh every face touching a re-sampled edge and expect STL fixture diffs. If counts are ~0, drop this item.
- Gate: `python3 cad/scripts/test-cad.py` (full cad workspace incl. `layered_case`), `cargo nextest run -p boardstudio-core-kernel -p boardstudio-core-mechanical` (DFM + gasket tests), workspaces demo-project prepare tests; native probe (recreate temporarily, delete after) shows the 4,000-point case collapsing toward the 1,000-point cost.

### Phase 8 — Decision gate (no code unless approved)

- Compare results against Success Criteria. If dense-outline bodies still dominate, choose one: (a) carry true arcs through the regions path, or (b) fold density work into the deferred `BodyOp` cutover (migrate downstream readers in `core/crates/artifact`, `engine`, `web/crates/*`, fixtures). Record as an ADR amendment; do not start either inside this branch without explicit approval.

## Validation Plan

- Per phase (worktree, build lock bound): the crate-scoped gates listed per phase (cad gates always via `python3 cad/scripts/test-cad.py`), plus `python3 scripts/check.py quick` before each phase commit.
- Per phase boundary (Phases 2, 3, 7 and 6-if-taken): rebuild release site with `build-web.py` (required — `check.py` overwrites `web/target/site` with debug), then `bench-workspaces.py --demo "Split 42" --demo "Studio 60" --repeats 3` at `--settle-ms 0` and `--settle-ms 1000`; log medians to `.evidence/` and compare against the Phase 0 table. Watch `raf1/raf2`, `maxLoafMs`, `stableMs` — reject any change that only shifts work past `raf2`. Highest-risk validation step: the Phase 2 bench (prewarm is settle-dependent — a win visible only at `--settle-ms 1000` is not a cold-path win).
- Behavior proof beyond perf: first STEP export, repeat STEP export, package export (assembly + parts), STL export, concurrent keycap-STL + package export, export cancel with another export in flight, cancelled generation, scope switch mid-generation, project close/reopen (export-lease + reliability suites cover most; mounted browser case tests via the final full gate).
- Final: full `python3 scripts/check.py` on the branch, mandatory read-only review of the branch diff, then update this plan's checkboxes and baseline table with achieved numbers.

## Risks / Open Questions

- Prewarm may simply never fire in real fast tab-switching (idle task cancelled per switch) — Phase 0/2 benches at `--settle-ms 0` are the honest test; if prewarm only helps at 1000 ms settle, say so and rely on Phases 3–5 for the zero-settle path.
- Retained export worker: trapped-module handling (`queue.fatal` → close, verified), serialization of previously parallel exports (accepted, pinned by test), and permanent WASM memory residency (mitigated by idle/visibility close). `model_worker` remains a separate lazy cold instance competing for cores on cold Case visits — attributed in Phase 1, lifecycle changes for it are out of scope unless data says otherwise.
- Phase 6 remains the highest-correctness-risk item and is cut by default unless its data gate passes and the normalised-IR redesign is reviewed.
- Unverified by the reviewer (settle in Phase 0/1, don't assume): whether `contentMs` fires on draft vs exact (trace), `MessageChannel` vs `setTimeout` ordering against page→worker cancels in Chrome, the Phase 5 duplicate-resolve gap, per-worker memory, worker `setTimeout` clamping.
- Open questions: None blocking. Assumed defaults (change on request): branch name `perf/case-cold-generation`; SwiftShader primary with `--gpu` secondary; Phase 8 defaults to option (b) if reached.
