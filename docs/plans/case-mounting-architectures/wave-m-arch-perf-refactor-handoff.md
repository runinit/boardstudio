# Wave M Handoff & Orchestration Runbook: Architectural Cleanup, Correctness & Performance (`feat/case-mounting-architectures`)

**Baseline commit:** `a30984ccc` on branch `feat/case-mounting-architectures` (194 commits / 399 files / `+94,661 −15,542` LOC vs `dev` `53314494d`).
**Worktree:** `/home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab`

---

## 1. Orchestration Model & Provider Topology

This initiative is handed off to a new parent orchestrator thread with strict provider roles:

| Role | Provider (`providerInstanceId`) | Model (`target.model`) | Options (`target.options`) | `isolation` | `mode` |
|---|---|---|---|---|---|
| **Parent Coordinator** | `pi` | `meta/muse-wonder-full-1.0-contributor` | `{"thinking": "high"}` | *(parent worktree)* | — |
| **Implementation Lanes (2–3 parallel)** | `pi` | `meta/muse-spark-1.3-contributor` | `{"thinking": "high"}` | `"worktree"` | `"async"` |
| **Read-Only Wave Validator** | `claudeAgent` | `claude-opus-5-5` | `{"effort": "high"}` | `"shared"` | `"async"` |

### Mandatory Orchestration Rules
1. **Call `orchestrator_capabilities` once** at the start of the new parent thread before the first `delegate_task`.
2. **Execute waves strictly sequentially (`M1 -> M2 -> M3 -> M4`), with parallel disjoint lanes inside each wave.** Never start Wave `N+1` until Wave `N` is merged, verified (`scripts/check.py`), reviewed by Claude Opus, and all Blocker/High/Medium findings are fixed and committed.
3. **Never poll running delegates** (`task_status`, `sleep`, timers). Launch all lanes of a wave in parallel, end the turn, and react to completion notifications.
4. **Build lock & temp isolation (ALL Cargo/browser commands in coordinator & delegates):**
   ```bash
   exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
   export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
   ```
   - Never use `flock -n` or `flock <file>` without FD 9.
   - Delegates run **only crate-scoped** `cargo test -p ...` / `cargo clippy -p ...` / `cargo check --target wasm32-unknown-unknown -p ...`. Reserve full `python3 scripts/check.py` for the coordinator Pass XD merge.
   - Format modified `cad/` files surgically with `rustfmt <files>` (not `cd cad && cargo fmt --all`).
5. **Worktree & disk hygiene:** Immediately `git worktree remove <path>` after merging each lane commit (check `df -h .` stays `> 50 GiB` free).
6. **Never overlap Cargo / `scripts/check.py` with `claudeAgent` (`isolation: "shared"`):** Wait for all Cargo commands to finish before launching Claude Opus review, and run `rm -rf core/crates/.claude` afterward if created.
7. **`scripts/check.py` overwrites `web/target/site` with a debug build:** Always re-run `python3 scripts/build-web.py` after `check.py` before running `bench-workspaces.py`, release browser profiling, or `serve-web.py web/target/site 4173`.
8. **If `cad/` changes:** `check.py quick` skips `build` and `test-cad-provider.py` will fail with `CAD WEB package is stale` — run `python3 scripts/check.py build browser` or full `python3 scripts/check.py`.
9. **Non-negotiable repo invariants (`AGENTS.md`, `CODING_STANDARDS.md`):**
   - `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*`, `cad/core`, `web/crates/runtime`.
   - Zero new `Closure::wrap`/`.forget()` UI listeners (use `ui_shared::DomEventListener`).
   - Zero `Callback::new` in render bodies; zero `keep_mounted: true` on collapsed sections without drafts; never read a `ReactiveSlot` in its owning component.
   - Never batch overlapping polygons into a single `FillRule::EvenOdd` `geometry::overlay` slice.
   - Preserve `["mechanical:frame-outline", "mechanical:dimensions"]` diagnostic order before `validate_base_inputs` when `gasket_board_outline` does not replace contours.
   - Never drop retained same-scope 3D/Case scenes on transient `!saved` (`Durability::Saving`), and never call uncached `resolved_mechanical_cached` (`mechanical_export_options`) in pre-paint UI hooks.
   - Do not delete invariant comments to pad LOC; prefer real simplification and deduplication over wrappers.

---

## 2. Wave Tracker

| Wave | Scope | Parallel Lanes | Status |
|---|---|---|---|
| **M1** | Correctness bugfixes, `cad/wasm` cache alloc/clone fix, warm-pool/eviction fixes, quick zero-risk wins | M1-A, M1-B, M1-C | Done (`d75ea60f`; full `check.py` + `build-web.py` green; Opus H1/H2/M1–M3 + L2 fixed, remainder Low) |
| **M2** | Core WASM32 `resolve_mechanical` speedup (~750 ms → <150 ms target) | M2-A, M2-B | Done (`cdde602b`; full `check.py` + `build-web.py` green; Opus H1/M1–M3 fixed. M4/M5 accepted as spec-mandated: `required_offset`/analytic expansions may shift results ≤0.001 mm (always feasible) and `profile_contains` now tests the full disc (stricter, more correct). Native A/B ~24% gasket resolve; browser bench in `.evidence/wave-m2-bench-workspaces.log`) |
| **M3** | Warm `same_location` tab switches, `Rc<[f32]>` sharing, 60 Hz Case drag, renderer & worker marshaling | M3-A, M3-B, M3-C | Done (`03dc7c7`; full `check.py` + `build-web.py` + case-live drag + bench green; Opus H1/M1–M5 fixed. Shared-`CaseActions` context reverted in Pass XD — stale snapshot broke consumer reactivity; bench in `.evidence/wave-m3-bench.log`) |
| **M4** | Exact B-rep `contours::Ring` acceleration, 2.5D IR unification, compiler dedup, dead-code removal & god-module splits | M4-A, M4-B, M4-C | Done (`d208367d`; full `check.py` + case-live + `build-web.py` + bench green — warm Keycaps→Case 236 ms vs 287.5 ms Wave L baseline. External audit + Opus H1/H2/M1 fixed. Recorded deviations: preview's own CSG kept (float-order), `[Option;2]` ring_points skipped (test disproves), several audit-listed "dead" items proven live and kept (`thread_diameter`, `EnclosureDatums`), `ArchitectureCompiler::name` test-gated, gasket staging is a move-only type boundary, Lid boss-Z/cavity-radius parity + bezel-probe `PartGeometry` reuse deferred as underspecified. Bench: `.evidence/wave-m4-bench.log`) |

---

## 3. Wave M1 — Bugfixes, Cache Hygiene & Zero-Risk Quick Wins

### Lane M1-A: Core Model & Mechanical Correctness
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `core/crates/model/src/model/enclosure.rs`
  - `core/crates/mechanical/src/mechanical/inputs.rs`
  - `core/crates/mechanical/src/mechanical/live_interference/geometry.rs`
  - `core/crates/mechanical/src/mechanical/datums.rs`
  - `core/crates/mechanical/src/mechanical/ports.rs`
  - `core/crates/mechanical/src/mechanical/compilers/attachments.rs`
  - `core/crates/mechanical/src/mechanical/compilers/two_piece.rs`
- **Required changes:**
  1. **`SharedEnclosureSpec` split-pair desync (`enclosure.rs:606-730`):** Add `tray_profile: Option<TrayProfile>` and `tray_rim_height: Option<f64>` (with `#[serde(default, skip_serializing_if = "Option::is_none")]`) to `SharedEnclosureSpec`, propagate in `from_configuration` and `apply_to_configuration`, and add a round-trip unit test verifying split-pair parity.
  2. **Expose contour-reusing `effective_document_with_contours` (`inputs.rs:734-760`):** Make `effective_document_with_contours(document, target, accepted_contours)` `pub` (keeping `effective_document` calling it with `&[]` so `host` continues compiling before Pass XD).
  3. **Gasket travel drift (`datums.rs`, `ports.rs:66-74`, `attachments.rs:691`):** Add a single `pub(super) fn effective_gasket_travel(config: &MechanicalConfiguration) -> (f64, f64, f64)` (`(down, up, tolerance)`) in `datums.rs` anchored to `INTERNAL_GASKET_TRAVEL = 0.20` and `config.internal_gasket.tolerance`, and replace the drifted `0.25` / hardcoded `0.05` defaults in `ports.rs` and `attachments.rs`.
  4. **Lid boss Z fix (`two_piece.rs:1232-1292`):** Fix `boss_base` at `L1235` to match `sculpting.rs:185` (`if is_lid { wall_z_max - height } else { base + body.thickness }`) and add a unit test covering a `CaseKind::Lid` lowered to ops.
  5. **Dead 32-gon allocation on every pointer move (`live_interference/geometry.rs:497`):** Inside `check_siblings`, stop calling `regular_polygon(mount.at, radius, radius, 32, true)` when `b_circle = Some((mount.at, radius))` is passed to `signed_gap` (which never reads `b_points`); pass `&[]`.
- **Lane verification:**
  - `cargo test -p boardstudio-model -p boardstudio-core-mechanical`
  - `cargo clippy -p boardstudio-model -p boardstudio-core-mechanical --all-targets -- -D warnings`
  - Commit cleanly on the worktree branch.

### Lane M1-B: CAD Preview Correctness & `cad/wasm` Cache Hygiene
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `cad/core/src/layered/preview.rs`
  - `cad/core/src/layered/tests.rs`
  - `cad/wasm/src/model/generated/cache.rs`
  - `cad/wasm/src/model/generated.rs`
  - `cad/wasm/src/model/generated/tests.rs`
- **Required changes:**
  1. **`surface_components` manifoldness (`preview.rs:942-979`):** Track both incident edge count AND directed edge winding balance (`+1` for `a < b`, `-1` for `a > b`). Require every edge to have `uses == 2 && balance == 0` (rejects open cracks and inverted adjacent triangles). When `components.count > 1`, verify no vertex key is shared across distinct components (matching `brep.rs:195-214`).
  2. **Defer `ClipPlane` on `SubtractCone` (`preview.rs:1404-1558`):** Track whether any active `SubtractCone` (`Operation::Taper`) band intersects a trailing `ClipPlane` (or bail `Ok(None)` when cones exist and a `ClipPlane` touches their Z/XY envelope), so preview matches exact `brep3d/clip.rs:395,474`.
  3. **Fix `StepRabbet` loop orientation (`preview.rs:828-831`) & cone bore radius check (`preview.rs:537`):** Respect `out.area() > 0.0` for inner hole loops returned by `parallel_offset_opt` (matching `contours.rs:1136-1142`); use exact radius comparison (`<= r_min`) instead of padded `fits(&small, hole)` for coaxial cone bores; pre-reserve `MeshBuffers` with `triangles.len() * 9` at `L1560`.
  4. **Zero-alloc, zero-clone `cad/wasm` cache (`cache.rs:23-32, 60-86, 133-159, 212`):**
     - Replace `format!("{geometry:?}").len()` (`L212`) with a zero-allocation `estimated_ir_bytes(&PreparedCaseIR) -> usize` summing heap capacities of rings/holes/features/openings/ops/strings. Keep `geometry_key_storage_counts_against_the_64_mib_retention_limit` green.
     - Add canonical `u64` `geometry_hash(&PreparedCaseIR)` (normalizing `-0.0` → `+0.0`, skipping `revision`/`id`/`name`/`board_id`/`material_id`) and zero-clone `same_geometry(&PreparedCaseIR, &PreparedCaseIR) -> bool`. Store `geometry_hash` on `CachedBody`; only call `geometry_key(ir)` (cloning `ir`) on cache **misses**, never on warm hits.
     - Maintain running `[usize; 3]` totals in `remember` instead of recomputing `total(&cache)` per `pop_front`.
     - Bypass `remember()` on cold `ExportStep` (`step_only_data` in `generated.rs`) mirroring `stl_model` (`cache.rs:110-124`) so cold STEP exports never evict warm previews.
  5. **Tests:** Add targeted tests in `cad/core/src/layered/tests.rs` (open-crack/inverted-winding/corner-touch multi-shell rejection, `SubtractCone` + `ClipPlane` fallback, `StepRabbet` inner hole loop) and `cad/wasm/src/model/generated/tests.rs` (zero-clone hit parity, cold STEP non-eviction).
- **Lane verification:**
  - `rustfmt` on modified `cad/` files
  - `cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad -p boardstudio-cad-wasm`
  - `cargo check --manifest-path cad/Cargo.toml --target wasm32-unknown-unknown -p boardstudio-cad-wasm`
  - `cargo clippy --manifest-path cad/Cargo.toml --all-targets -- -D warnings`

### Lane M1-C: Web Host, Runtime, UI-Shared & Workspaces Quick Fixes
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `web/crates/ui-shared/src/viewport_3d/host.rs`
  - `web/crates/host/src/renderer_host/web.rs`
  - `web/crates/host/src/captured_case.rs`
  - `web/crates/runtime/src/runtime/pcb_mount_sync.rs`
  - `web/crates/runtime/src/runtime/mechanical_export.rs`
  - `web/crates/runtime/src/runtime/state.rs`
  - `web/crates/runtime/src/runtime/scene_preview.rs`
  - `web/crates/runtime/src/case_generation_lifecycle.rs`
  - `web/crates/workspaces/src/export_workspace.rs`
  - `web/crates/workspaces/src/keymap_workspace.rs`
  - `web/crates/workspaces/src/keycaps_workspace.rs`
- **Required changes:**
  1. **`WARM_PROJECTION_CAPACITY = 3` (`viewport_3d/host.rs:209`):** Raise from `2` to `3` so it matches `WARM_POOL_CAPACITY = 3` (Layout 3D + Keycaps 3D + Case 3D all stay warm simultaneously).
  2. **`renderer_host/web.rs` eviction & cleanup (`L41, 44, 801, 827-833, 1074-1097`):**
     - In `park()`: if the parking canvas has `scene_key.is_none()` and the pool already holds `WARM_POOL_CAPACITY` keyed canvases, dispose the unkeyed canvas immediately instead of evicting a keyed one; otherwise prefer evicting an unkeyed slot before FIFO-evicting a keyed slot. Update stale `"single-slot pool"` doc comment at `L801`. Add unit test covering unkeyed Parts/draft park against 3 keyed canvases.
     - Remove duplicate `uploaded_bodies` field on `Canvas` and diff `patchBodies` directly against `saved_scene_source`.
     - Replace DOM `data-resize-count` attribute read/parse + unconditional `data-dpr` set in `resize()` with `Cell<u32>` / `Cell<f64>` so no-op `ResizeObserver` callbacks touch zero DOM attributes.
  3. **`captured_case.rs` `Arc<SceneDelta>` & project-close cleanup (`captured_case.rs:86-95, 559`):**
     - Store `(ProjectDoc, Arc<SceneDelta>)` in `CAPTURED_CASE_CACHE` (clone via `Arc::make_mut` only when `flipped` or replacing contours).
     - Add `pub fn clear_captured_case_caches()` clearing all 4 `thread_local!` caches (`CAPTURED_CASE_CACHE`, `EFFECTIVE_INPUTS_CACHE`, `RESOLVED_MECHANICAL_CACHE`, `LIVE_CLEARANCE_CACHE`).
     - Extend `LIVE_CLEARANCE_CACHE` to cache `Result<Rc<LiveClearanceSnapshot>, CadJobError>` (or `Option<Result<...>>`) so `runtime` needs no duplicate cache.
  4. **Evict project-scoped caches & delete duplicate `LiveClearanceCache` (`state.rs:320-344, 462-468`, `scene_preview.rs:25-58`, `case_generation_lifecycle.rs:33-36`):**
     - Delete `LiveClearanceCache` from `state.rs` and `scene_preview.rs`; route directly through `host::captured_case::live_clearance_cached`.
     - On `project_changed` (`state.rs:462-468`), clear `CollisionState.{generated_analysis_cache, generated_analysis_prepared}`, `PHYSICAL_FINGERPRINT_CACHE`, and call `clear_captured_case_caches()`.
  5. **Redundant Core calls (`pcb_mount_sync.rs:63-70, 134`, `mechanical_export.rs:229-235, 574, 609`):**
     - `pcb_mount_sync.rs`: bind `let (assembly, configuration) = self.resolve_accepted_mechanical_settings(...)?;` and use `configuration.closure_mounts.is_some()` instead of calling uncached `effective_inputs`; remove unused `_target` at `L134`.
     - `mechanical_export.rs`: pass `&request` at `L609`; filter `prepared_case_cached` at `L229-235` for `Jlc3dpStl`/`JlcCncStep`; skip duplicate `Some(&instance.id) == scope.instance_id.as_ref()` check in `reject_unsaved_pcb_holes` at `L574`.
  6. **Pre-paint Export stall & dead subscriptions (`export_workspace.rs:348`, `keymap_workspace.rs:92`, `keycaps_workspace.rs:124`):**
     - Switch `export_workspace.rs:348` to `mechanical_export_options_if_cached` + post-paint `use_effect` (`request_frame`) resolution trigger so switching to Export never blocks first paint.
     - Remove dead `let _ = store.panels.active.read();` in `keymap_workspace.rs:92` and `keycaps_workspace.rs:124`.
- **Lane verification:**
  - `cargo test -p boardstudio-web-host -p boardstudio-web-runtime -p boardstudio-web-ui-shared -p boardstudio-web-workspaces`
  - `cargo check --target wasm32-unknown-unknown -p boardstudio-web-host -p boardstudio-web-runtime -p boardstudio-web-ui-shared -p boardstudio-web-workspaces`
  - `cargo clippy -p boardstudio-web-host -p boardstudio-web-runtime -p boardstudio-web-ui-shared -p boardstudio-web-workspaces --lib --tests -- -D warnings`

### Wave M1 Coordinator Merge Pass (`Pass XD`) & Validation
1. Merge M1-A, M1-B, M1-C and immediately `git worktree remove` all three worktrees.
2. **Cross-lane wiring:** In `web/crates/host/src/captured_case.rs:556`, switch `inputs::effective_document(document, &target)` → `inputs::effective_document_with_contours(document, &target, &scene.board_contours)`.
3. Run under FD-9 build lock:
   - `cargo fmt --all --check`
   - `python3 scripts/check.py` (full gate — refreshes CAD web package too)
   - `python3 scripts/build-web.py`
4. Wait for Cargo to exit completely, then launch **Claude Opus 5.5** (`claudeAgent / claude-opus-5-5`, `effort: "high"`, `isolation: "shared"`, `mode: "async"`) for read-only review of `<base>..HEAD` against `CODING_STANDARDS.md` and Wave M1 guardrails. Remove `core/crates/.claude` if present.
5. Fix all Blocker/High/Medium findings directly in the coordinator, re-run `scripts/check.py`, update Wave Tracker to `Done`, commit.

---

## 4. Wave M2 — Core WASM32 Speedup (`resolve_mechanical` ~750 ms → <150 ms)

### Lane M2-A: `contracts` & `core/crates/kernel` Geometry Fast Paths
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `contracts/rust/src/support_owner.rs`
  - `contracts/rust/src/lib.rs`
  - `core/crates/kernel/src/case.rs`
  - `core/crates/kernel/src/geometry2d.rs`
- **Required changes:**
  1. **Unify `support_polygon_has_self_intersection` onto X-sweep + filtered `BigRational` (`support_owner.rs`, `contracts/rust/src/lib.rs:209-314`):**
     - In `support_owner.rs:73-83` (`orient_sign_fast`): add exact axis-aligned fast check (`if (ax == bx && bx == cx) || (ay == by && by == cy) { return Some(Ordering::Equal); }`) so orthogonal vertices never allocate `BigRational`.
     - In `support_owner.rs:299` (`validate_poly`): add an error-bounded `f64` `dot_sign_fast` filter before `BigRational` fallback.
     - Expose `pub(crate) fn ring_has_self_intersection(ring: &[[f64; 2]]) -> bool` reusing `validate_poly`'s X-sorted sweep-line + `OnceCell<Rat>` + `orient_sign_fast`, and delegate `contracts/rust/src/lib.rs:209` to it — deleting the `O(n²)` loop, unconditional 6× `BigRational` `orientation()`, and `.expect("finite support coordinate")`. Verify 100% parity with adversarial collinear, near-touch, and self-intersecting ring tests.
  2. **Direct kernel offset & contour-grouping helpers (`kernel/src/case.rs`, `kernel/src/geometry2d.rs`):**
     - Expose `pub fn offset_outer_contours(contours: &[Contour], amount: f64) -> Result<Vec<Contour>, String>` in `kernel/src/case.rs` (skipping dummy `CaseIR`/`CaseAssemblyIR`/`CaseBody` construction).
     - Expose `pub fn group_outer_and_holes(contours: &[Contour]) -> Vec<(Vec<Vec2>, Vec<Vec<Vec2>>)>` in `kernel/src/case.rs` for already-booleaned `i_overlay` output without redundant `BigRational` re-validation.
     - Add shared `pub fn offset_convex_rectangle(points: &[Vec2], amount: f64) -> Option<Vec<Vec2>>` and `pub fn bounds_min_distance(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> f64` in `kernel/src/geometry2d.rs` (and use `bounds_min_distance` inside `ring_distance` or expose an AABB-taking variant).
- **Lane verification:**
  - `cargo test -p boardstudio-contracts -p boardstudio-core-kernel`
  - `cargo clippy -p boardstudio-contracts -p boardstudio-core-kernel --all-targets -- -D warnings`

### Lane M2-B: `core/crates/mechanical` Algorithmic Speedups
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `core/crates/mechanical/src/mechanical.rs`
  - `core/crates/mechanical/src/mechanical/part_geometry.rs`
  - `core/crates/mechanical/src/mechanical/placement.rs`
  - `core/crates/mechanical/src/mechanical/dfm.rs`
  - `core/crates/mechanical/src/mechanical/gasket/internal/tabs.rs`
  - `core/crates/mechanical/src/mechanical/gasket/internal/planning.rs`
  - `core/crates/mechanical/src/mechanical/gasket/internal/envelope.rs`
  - `core/crates/mechanical/src/mechanical/gasket/internal/motion.rs`
  - `core/crates/mechanical/src/mechanical/compilers/two_piece.rs`
  - `core/crates/mechanical/src/mechanical/compilers/sandwich.rs`
- **Required changes:**
  1. **Deduplicate switch cutout validation (`part_geometry.rs:531-539`):** Cache `valid_opening_polygon` per `(definition_id, cutout_idx)` (or validate once per profile) instead of repeating 42× on identical switch footprints.
  2. **Stop calling `expanded_outline` on 4-vertex rectangles inside hot loops:**
     - `tabs.rs:59-97` (`keycap_envelopes`): expand local `centered_rect(size)` analytically (`size + 2 * clearance`) before `transform_part_points` — eliminates 42 `expanded_outline` calls & LRU thrashing.
     - `planning.rs:458-465` (`valid_support`): expand 4-vertex `pocket` analytically by `minimum_wall + tolerance`, and run cheap bounds/keepout rejection *before* `i_overlay` `contained(..., self.outer)`.
     - `tabs.rs:99-130` (`required_offset`): filter `envelopes` to only those with a vertex outside `rings`, compute a tight initial lower bound from max vertex-to-ring distance, and reuse an `OutlineClipper` instead of ~500 raw `i_overlay` `Difference` calls.
     - `envelope.rs:145-158`: use analytic rectangle expansion for 4-vertex component volumes.
  3. **Prune quadratic scans in `placement.rs`, `dfm.rs`, `two_piece.rs`, `sandwich.rs`, `mechanical.rs`:**
     - `placement.rs:232-317` (`MountSearch::search_mounts`): precompute `(aabb, &ring.points)` once; call `keepouts.clear_circle_in_z_range` **before** `edge_distance`; skip any ring whose AABB is farther than current `best_dist`.
     - `dfm.rs:193-242` (`check_geometry`): precompute `hole_bounds` once and skip `ring_distance(hole, other)` whenever `aabb_min_dist >= web`.
     - `two_piece.rs:96-105` (`profile_contains`): replace 16-gon `overlay_fixed_scale(..., Difference)` with `inside_outline(at, contours) && min_edge_distance >= radius`; batch `blocker_windows` (`L117-176`) with `FillRule::NonZero` / balanced reduction (remember: never batch overlapping polygons under `FillRule::EvenOdd`).
     - `sandwich.rs:199`: hoist `enclosure_openings(ctx, false)` out of the per-layer loop.
     - `mechanical.rs:1273-1295`: reuse `PartGeometry` + `modules` in the speculative bezel-expansion probe; key `EXPANDED_OUTLINE_CACHE` (`L1635`) with a fast `u64` hash before slice equality and bump capacity to 32.
  4. **Optimize `gasket/internal/motion.rs`:**
     - `L299-331`: relax `arc_subdivision_count(angle, radius, 0.001, 2)` → `0.02 mm` (with conservative `0.02 mm` outward pad if needed so clearance never becomes optimistic) and 32 segments for circles (`L189-191`).
     - `L639-642` (`validate_final`): extract PCB outer/holes directly without `case::prepare`.
     - `L433-454` (`section_material`): AABB-prune `Difference` sections disjoint from `profile` and reuse `OutlineClipper`.
     - `L832-857` (`check_case`): borrow `world_profile` instead of cloning per unbatched body.
- **Lane verification:**
  - `cargo test -p boardstudio-core-mechanical`
  - `cargo test --test mechanical_workflow`
  - `cargo clippy -p boardstudio-core-mechanical --all-targets -- -D warnings`

### Wave M2 Coordinator Merge Pass (`Pass XD`) & Validation
1. Merge M2-A, M2-B and immediately `git worktree remove` both worktrees.
2. **Cross-lane wiring:**
   - Wire `mechanical.rs::expanded_outline` to `kernel::case::offset_outer_contours`.
   - Wire `two_piece.rs:845` (`profile_extrusions`) and `sculpting.rs:253` (`stock_extrusions`) to `kernel::case::group_outer_and_holes`.
   - Deduplicate `motion.rs::offset_convex_rectangle` onto `kernel::geometry2d::offset_convex_rectangle` (and reuse in `envelope.rs`).
3. Run under FD-9 build lock:
   - `cargo fmt --all --check`
   - `python3 scripts/check.py`
   - `python3 scripts/build-web.py`
4. **Measure Split 42 release edit latency** (per `.agents/skills/chrome-wasm-profiling/SKILL.md`): record `raf1`, `raf2`, `doneMs` before vs after (`~1,000 ms` baseline → expect major drop in `raf1 -> raf2`).
5. Launch **Claude Opus 5.5** (`isolation: "shared"`) read-only review after Cargo finishes; clean `core/crates/.claude`; fix Blocker/High/Medium findings; re-verify & commit.

---

## 5. Wave M3 — Warm Tab Switches, 60 Hz Drag, Renderer & Worker Marshaling

### Lane M3-A: Warm `same_location` Reuse, `Rc<[f32]>` Sharing & Worker Protocol
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `web/crates/host/src/captured_case.rs`
  - `web/crates/runtime/src/runtime.rs`
  - `web/crates/runtime/src/runtime/state.rs`
  - `web/crates/runtime/src/model_delivery.rs`
  - `web/crates/runtime/src/case_generation_lifecycle.rs`
  - `web/crates/runtime/src/runtime/scene_preview.rs`
  - `web/crates/runtime/src/runtime/sources.rs`
  - `web/crates/runtime/src/runtime/exports.rs`
  - `web/crates/worker-host/src/cad_worker.rs`
  - `web/crates/worker-host/src/cad_worker/dispatch.rs`
  - `web/crates/worker-host/src/cad_worker/protocol.rs`
  - `web/crates/worker-host/src/cad_jobs.rs`
  - `cad/wasm/src/model.rs`
  - `cad/wasm/src/model/generated.rs`
- **Required changes:**
  1. **`Scope::same_location` across all intra-project warm slots:**
     - `runtime/state.rs:90-97, 120-133` + `model_delivery.rs:297-313`: keep `case_preview_pool`, `model_worker`, and `keycaps_preview_worker` warm across `scope_epoch` bumps (key on `(session_epoch, document_id)` or `same_location`, tearing down only on project change/close).
     - `case_generation_lifecycle.rs:69`, `scene_preview.rs:65`, `sources.rs:250`, `captured_case.rs:43`: match via `same_location` (updating `rebound.scope` when rebinding `CadScene`; intentionally update `captured_case.rs:924-929, 970-985` tests to assert `same_location` retention and `session_epoch` eviction).
  2. **O(1) `CadScene` rebind & `case_body_mesh_cache` hits:**
     - Store `positions: Rc<[f32]>`, `normals: Rc<[f32]>` on `CadBodyMesh` (or wrap `CachedCaseBodyMesh` in `Rc`) and `Rc<MechanicalAssembly>` / `Rc<PreparedCaseAssemblyIR>` / `Rc<[Contour]>` on `CadScene`.
     - Borrow `&captured.1.board_contours` and `&captured.0` in `runtime.rs:106` and `sources.rs:201` instead of cloning `SceneDelta`/`ProjectDoc`.
     - Deduplicate double `pcb_preview_fingerprint` call in `state.rs:427-439`.
  3. **Streamline worker & `cad/wasm` boundary:**
     - Unify `body_geometry_fingerprint` (`exports.rs:473` & `dispatch.rs:455`) into one shared helper returning `[u8; 32]` directly (stripping `revision`, `id`, `name`, `board_id`, `material_id` identically).
     - Add `*_json(input_json: &str, ...)` and `warm_exact_body_json` entrypoints in `cad/wasm/src/model.rs` & `generated.rs` using already-linked `serde_json` (skipping `JSON.parse` + `serde_wasm_bindgen::from_value` and skipping discarded `Float32Array` transfer in `dispatch.rs:280`). Use `Rc<MeshData>` in `BodyMeshData` and pre-size combined `mesh.positions`/`normals`.
     - Eliminate double `strict_metadata` (`JSON.stringify` → serde → serde → `JSON.parse` → `Reflect` walk) + double validation between worker (`dispatch.rs:160, 360`) and main thread (`cad_worker.rs:682`, `cad_jobs.rs:456, 568`), and replace `serde_json::to_vec` in `WorkerQueue::lookup` (`cad_worker.rs:1001`) with structural equality.
- **Lane verification:**
  - `rustfmt` on modified `cad/wasm/` files
  - `cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad-wasm`
  - `cargo test -p boardstudio-web-host -p boardstudio-web-runtime -p boardstudio-web-worker-host`
  - `cargo check --target wasm32-unknown-unknown -p boardstudio-web-host -p boardstudio-web-runtime -p boardstudio-web-worker-host`

### Lane M3-B: `renderer/` CPU/GPU Optimizations
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `renderer/src/geometry.rs`
  - `renderer/src/mechanical.rs`
  - `renderer/src/contact_shadow.rs`
  - `renderer/src/wasm.rs`
  - `renderer/src/wasm/scene.rs`
  - `renderer/src/wasm/render.rs`
  - `renderer/src/wasm/ground.rs`
- **Required changes:**
  1. **`SurfaceClipper` (`wasm/scene.rs:271`, `geometry.rs:79, 130-244`):** Construct lazily only when `board_style != "layout" && !hidden("PCB") && !board.surfaces.is_empty()`. Add surface-level AABB fast path (skip clipping when strictly inside one contour with zero overlapping holes). Replace per-triangle heap `Vec`s with stack arrays, reuse scratch buffers + one `FillTessellator`, and use squared distances instead of `.hypot()`.
  2. **Scene upload & `patchBodies` (`wasm/scene.rs`, `wasm/render.rs`, `mechanical.rs`):**
     - Precompute `stack_index` ranks once per `build_scene` / `accept_body_patch` instead of allocating+sorting a `Vec<f32>` per object.
     - Index `previous` / `self.objects` by `id` (`HashMap`) to eliminate `O(N²)` matching in `accept_scene` (`L15`) and `accept_body_patch` (`L76`).
     - Use `three_d::Indices::None` for non-indexed triangle soups (`scene.rs:787`); short-circuit `Mat4::identity()` and pure translations in `translate_mesh`/`transform_mesh` (`scene.rs:872-890`); derive scene bounds from uploaded `local_aabb`s; deduplicate the 3 dummy `BuiltScene` helpers.
     - Accept optional forwarded `geometryHash` on `MeshInput` so `accept_scene`/`accept_body_patch` skip re-hashing every float when provided.
  3. **Contact shadows (`contact_shadow.rs:8-87`, `ground.rs:68, 228-277`, `render.rs:429-469`):**
     - Upload single-channel `R8` shadow texture (shader already reads `.r`) and reuse `grid`/`scratch` buffers inside `GroundStage`.
     - Incremental edge stepping in `rasterize_contact_shadow` + skip triangles whose `min(a.z, b.z, c.z) > min_z + SHADOW_FALLOFF_CAP`.
     - Skip `update_shadows()` on selection/color-only `setState` and collect `casters` once into a scratch `Vec`.
  4. **Ray picking & handle pass (`wasm.rs:903-908, 1143-1210`):**
     - Fast-path `object.pose == Mat4::identity()` in `pick()`, hoist `inv_det = 1.0 / det`, keep `Option<&str>` instead of cloning `object.id` inside the triangle loop, and add a lazily-built chunked AABB / BVH for objects with `> 500` triangles.
     - Skip handle depth-clear/render when no handles are visible.
- **Lane verification:**
  - `cargo test -p boardstudio-renderer`
  - `cargo check --target wasm32-unknown-unknown -p boardstudio-renderer`
  - `cargo clippy -p boardstudio-renderer --all-targets -- -D warnings`

### Lane M3-C: 60 Hz Case Drag, Reactivity & Viewport Host Optimizations
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `web/crates/case/src/case_viewport.rs`
  - `web/crates/case/src/workspace.rs`
  - `web/crates/case/src/cad_presentation.rs`
  - `web/crates/case/src/mechanical_settings/state.rs`
  - `web/crates/host/src/renderer_host/web.rs`
  - `web/crates/ui-shared/src/viewport_3d/host/scene.rs`
  - `web/crates/ui-shared/src/viewport_3d/host/canvas.rs`
  - `web/crates/ui-shared/src/viewport_3d/live_preview.rs`
  - `web/crates/ui-shared/src/viewport_3d/geometry.rs`
  - `web/crates/workspaces/src/keycaps_workspace.rs`
  - `web/crates/workspaces/src/keycaps_scene.rs`
  - `web/crates/layout/src/part_placement.rs`
- **Required changes:**
  1. **Zero `CaseViewport` re-renders at 60 Hz (`case_viewport.rs:365-370, 518-578`, `renderer_host/web.rs:536-575, 1205-1209`, `host/canvas.rs:518-618`):**
     - Isolate `live_frame`, `handle_preview`, `gesture_field`, and `gesture_message` into leaf subscribers (or push via `Viewport3dControlBridge`) so 60 Hz Move frames do not re-run `CaseViewport`, `use_case_keycaps`, `runtime.model()`, or `project_handles()`.
     - In `renderer_host/web.rs`, track last uploaded proxy `Rc<[f32]>` pointers against `saved_live_proxies` (cleared on `setScene`/`patchBodies`/`set_live_preview(None)`) and omit `"proxies"` on Move frames when unchanged so GPU buffers are reused with zero TypedArray copies. Avoid `format!` allocations in `highlight_colors()` on every highlighted Move frame.
     - Split `live_preview` into its own `use_effect` in `host/canvas.rs` and diff `CaseDisplay`/`ViewportHandle` via Rust `PartialEq` instead of building/cloning `serde_json::Value` trees on every effect tick.
  2. **`CaseWorkspace` reactivity & `PtrRc` (`mechanical_settings/state.rs:71-83`, `workspace.rs:348`, `cad_presentation.rs:153-309`):**
     - Wrap `assembly` and `configuration` in `PtrRc` (or `Rc::ptr_eq` custom `PartialEq`) in `MechanicalSceneData`/`Source` so `use_reactive_slot_eq` is O(1).
     - Pass `generation_ready` directly into `CasePanel` (eliminating the extra `ReactiveSlot` tick before auto-generation starts) and share `CaseActions` rather than invoking `use_case_actions` 4× per tree.
  3. **Memoize `hash_procedural` & viewport micro-opts (`host/scene.rs:547-559`, `live_preview.rs:1100-1120`, `geometry.rs:356-358`, `renderer_host/web.rs:1356-1378`):**
     - Memoize `hash_procedural` by `(Arc::as_ptr(&document), Arc::as_ptr(&scene), board_id)` (or hash fields directly without `serde_json::to_vec`), and cache converted `base_scene` `JsValue` per `base_scene_key` in `renderer_host/web.rs`.
     - Pre-index matrices in `geometry.rs:356`; eliminate `Part::clone()` + `O(P²)` linear find in `is_pose_only_board_compatible`.
  4. **`KeycapsWorkspace` selection isolation & `DefinitionLoader` (`keycaps_workspace.rs`, `keycaps_scene.rs`, `part_placement.rs:391-398`):**
     - Mirror `KeymapStage2d` + memoized `KeycapsKeyTile` (`PartialEq`) in `keycaps_workspace.rs` / `keycaps_scene.rs` and wrap `keycaps_bounds` + `board_midplane_z` in `use_memo`.
     - Change `DefinitionLoader` in `part_placement.rs` to take `Arc<ProjectDoc>` instead of cloning `ProjectDoc`.
- **Lane verification:**
  - `cargo test -p boardstudio-web-case -p boardstudio-web-ui-shared -p boardstudio-web-workspaces -p boardstudio-web-layout -p boardstudio-web-host`
  - `cargo check --target wasm32-unknown-unknown -p boardstudio-web-case -p boardstudio-web-ui-shared -p boardstudio-web-workspaces -p boardstudio-web-layout -p boardstudio-web-host`
  - `cargo clippy -p boardstudio-web-case -p boardstudio-web-ui-shared -p boardstudio-web-workspaces -p boardstudio-web-layout --lib --tests -- -D warnings`

### Wave M3 Coordinator Merge Pass (`Pass XD`) & Validation
1. Merge M3-A, M3-B, M3-C and immediately `git worktree remove` all three worktrees.
2. **Cross-lane wiring:**
   - Ensure `Rc<[f32]>` from `CadBodyMesh` (M3-A) passes directly into `SceneMeshBuffers` in `host/scene.rs` (M3-C) with zero float copies so `renderer_host/web.rs:same_body` hits `Rc::ptr_eq` directly.
   - Forward `body_geometry_hash` from `host/scene.rs` → `renderer_host/web.rs` → `renderer` `MeshInput.geometryHash` (M3-B).
3. Run under FD-9 build lock:
   - `cargo fmt --all --check`
   - `python3 scripts/check.py`
   - `python3 scripts/run-drag-browser.py --suite case-live`
   - `python3 scripts/build-web.py`
   - `python3 scripts/bench-workspaces.py` (verify Keycaps↔Case & Case↔Layout 3D warm switch regression/improvement!)
4. Launch **Claude Opus 5.5** (`isolation: "shared"`) read-only review after Cargo finishes; clean `core/crates/.claude`; fix Blocker/High/Medium findings; re-verify & commit.

---

## 6. Wave M4 — Deep Structural Unification, Dead Code Deletion & God-Module Splits

### Lane M4-A: `cad/core` Exact B-rep Acceleration, 2.5D Unification & Split
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `cad/core/src/**`
- **Required changes:**
  1. **Upgrade `contours::Ring` (`contours.rs:17-20, 795-803, 919-942, 1048-1065, 1163-1192`):**
     - Wrap `Ring` in `Rc<RingInner>` holding `pline`, `sources` (`Rc<str>` IDs), cached `bounds: [f64; 4]`, and `OnceCell<StaticAABB2DIndex<f64>>` passed into `PlineBooleanOptions::pline1_aabb_index`.
     - Port direct `merge_regions` union (with lineage) to replace `complement`-based `union`/`union_profile` (eliminating synthetic `frame` rings and double `from_rings` passes).
     - Add AABB disjointness check + single-region difference in `subtract_profile` to eliminate O(H²) hole re-subtraction.
  2. **Eliminate double assembly & double band evaluation (`layered.rs:943-1043, 1410-1445`, `preview.rs:684-690`, `topology.rs`):**
     - Replace sacrificial pre-opening `topology::assemble(&before, ...)` (`layered.rs:1030`) with 2D band connectivity proof (preserving exact rejection for non-manifold/disconnected cases).
     - Merge identical consecutive Z-bands in exact builds (like `preview.rs:610-616`) to shrink topology cache units & wall patches.
     - Capture pre-opening bands in a single pass inside `preview_regions` (`preview.rs:684-690`).
     - In `topology.rs`: fast-path `merge()` when `patches.len() == 1`, use `[Option<...>; 2]` in `ring_points`, avoid cloning `rings()`/`partitions()` on non-cone bands and `caps()`.
  3. **Unify 2.5D CSG & band evaluation + micro-opts + module split:**
     - Share one 2D CSG + `evaluate_bands` IR across `build_regions`, `build_ops`, and `preview.rs` (deleting ~500–700 LOC of duplicated CSG + `BodyOp` lowering in `preview.rs`).
     - `brep3d/clip.rs`: skip second `ClipBuilder` re-compaction when `kept_shells.len() == 1`, cache `edge_sd_extrema` per edge, use `BTreeMap` in `chain_directed_loops`, analytic tangents instead of finite differences.
     - `brep3d/cross_bore.rs:468-503`: closed-form O(1) point-to-circle-arc distance for `EdgeCurve::Circle`.
     - `preview.rs:1341-1363`: 2D plane-frame `(u, v)` 9-cell spatial hash in `ClipBoundary::node`.
     - Deduplicate `canonical_f64` bit-key (6 copies), `wrap_angle` (3 copies), `ring_signed_area2_plane` (2 copies).
     - Split `clip.rs` → `clip/{mod,edge,periodic,face,cap}.rs`; extract `layered/validation.rs` + `layered/bands.rs`; extract `contours/parse.rs`.
- **Lane verification:**
  - `rustfmt` on modified `cad/` files
  - `cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad --tests` (including `layered_case` matrix, STEP round-trip & verified STL checks!)
  - `cargo clippy --manifest-path cad/Cargo.toml --all-targets -- -D warnings`

### Lane M4-B: `core/crates/{mechanical,kernel,model}` Compiler Deduplication, Dead Code & Split
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `core/crates/mechanical/src/**`
  - `core/crates/kernel/src/{geometry.rs, outline.rs, case.rs}` (plus newly extracted submodules)
  - `core/crates/model/src/model/mechanical.rs` (plus newly extracted `protocol.rs`, `export.rs` re-exported from `model/mod.rs` so external paths stay 100% compatible)
- **Required changes:**
  1. **Consolidate duplicated helpers (−800 to −1,200 prod LOC):**
     - One `push_prism_cut` helper (replacing 5 copies across `mechanical.rs`, `attachments.rs`, `ports.rs`, `top_windows.rs`).
     - One `datums::body_z_span` + `shell_stock_bands` (replacing 7 copies across `ports.rs`, `attachments.rs`, `construction.rs`, `joints.rs`, `sculpting.rs`, `top_windows.rs`, `motion.rs`).
     - Unify legacy→`BodyOp` lowering into one `compilers/exact_lowering.rs` shared by `two_piece.rs` and `sculpting.rs`.
     - Extract shared `emit_alignment_lip_ops` from `two_piece.rs:888-1022` and `compilers/gasket.rs:127-338`.
     - Unify `datums::enclosure_top_for_config` vs `ports::enclosure_wall_top`.
     - Deduplicate `resolve_magnet_region` / `resolve_region` in `gasket/internal/planning.rs:80-430` via a small `ClosureSitePolicy`.
     - Extract shared `kernel::geometry::tessellate_exact_ring(ring, chord_error_mm)` replacing 3 copies (`outline.rs`, `motion.rs`, `tabs.rs`).
  2. **Delete retired dead scaffolding:**
     - Remove `RigidCompiler::pending_architecture` (`compilers/rigid.rs:11`), staging `MechanicalAssembly` copy-in/copy-out wrapper in `compilers/gasket.rs:29-33, 95-111`, and dead `#[allow(dead_code)]` items in `joints.rs` (6 unused `JointKind` variants + `JointHardwareSpec`), `ports.rs:549` (`daughterboard_port_interface`), `placement.rs:216`, `keepouts.rs:105`, `compilers.rs:58`, and `datums.rs:7,66` (delete unused `EnclosureDatums` struct/impl while keeping active free functions `gasket_compressed_thickness`, `gasket_seam_z`, `plate_stock_range`, `gasket_floor_and_bottom`, `effective_gasket_travel`, `body_z_span`).
  3. **Decompose overgrown modules (preserve all `pub` re-exports):**
     - Split `core/crates/model/src/model/mechanical.rs` (1,600 prod LOC): move wire/RPC/export/PCB preview structs (`L1-855`) to `model/protocol.rs` & `model/export.rs`.
     - Split `core/crates/mechanical/src/mechanical.rs` (1,835 prod LOC): extract `profiles.rs` and `outline_prep.rs`, decompose 516-line `resolve()` into typed stage helpers.
     - Extract `gasket/internal/styles.rs` from `assembly.rs`, `part_stack.rs` from `clearance.rs`, `outline/pcb_features.rs` from `kernel/src/outline.rs`, `case/validate_ops.rs` from `kernel/src/case.rs`.
     - Move >500-LOC inline `#[cfg(test)]` modules into sibling `tests.rs` files (`gasket.rs`, `top_windows.rs`, `attachments.rs`, `ports.rs`, `two_piece.rs`, `case.rs`).
- **Lane verification:**
  - `cargo test -p boardstudio-model -p boardstudio-core-kernel -p boardstudio-core-mechanical`
  - `cargo test --test mechanical_workflow`
  - `cargo clippy -p boardstudio-model -p boardstudio-core-kernel -p boardstudio-core-mechanical --all-targets -- -D warnings`

### Lane M4-C: Web Preview State-Machine & Viewport Module Cleanup
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `web/crates/runtime/src/case_generation_lifecycle.rs`
  - `web/crates/case/src/cad_presentation.rs`
  - `web/crates/case/src/case_viewport.rs`
  - `web/crates/case/src/case_draft_preview.rs`
  - `web/crates/case/src/mechanical_settings/state.rs`
  - `web/crates/ui-shared/src/viewport_3d/live_preview.rs` (split out `draft_mesh.rs`)
  - `web/crates/ui-shared/src/viewport_3d/host.rs` (split out `bridge.rs`)
  - `web/crates/ui-shared/src/viewport_3d.rs`
  - `web/crates/workspaces/src/demo_projects.rs` (extract `demo_projects/tests.rs`)
- **Required changes:**
  1. **Explicit preview fidelity & clean state machine:**
     - Replace `CadScene.exact: bool` with `pub enum CaseSceneFidelity { Draft, FastPreview, Exact }` (keeping `data-cad-preview-mode` values `"draft" | "stale" | "fast-2.5d" | "exact"` unchanged).
     - Merge duplicate `CaseGenerationState.live_preview` into `AutomaticCaseGeneration`.
     - Rename `MechanicalSettingsState.pair_ready` → `resolution_settled`, and clarify `settings_ready` vs `can_start_generation`.
  2. **Decompose overgrown UI modules (preserve `pub` re-exports):**
     - Split `ui-shared/src/viewport_3d/live_preview.rs` (1,912 LOC) into `draft_mesh.rs` (triangulation/extrusion/proxy builders, `L97-822`) and `live_preview.rs` (rigid-pose drag deltas).
     - Split `Viewport3dControlBridge` + presets/commands (`L909-1277`) out of `ui-shared/src/viewport_3d/host.rs` (1,807 LOC) into `viewport_3d/bridge.rs`.
     - Extract 766-LOC inline test module from `workspaces/src/demo_projects.rs` to `demo_projects/tests.rs`.
- **Lane verification:**
  - `cargo test -p boardstudio-web-runtime -p boardstudio-web-case -p boardstudio-web-ui-shared -p boardstudio-web-workspaces`
  - `cargo check --target wasm32-unknown-unknown -p boardstudio-web-runtime -p boardstudio-web-case -p boardstudio-web-ui-shared -p boardstudio-web-workspaces`
  - `cargo clippy -p boardstudio-web-runtime -p boardstudio-web-case -p boardstudio-web-ui-shared -p boardstudio-web-workspaces --lib --tests -- -D warnings`

### Wave M4 Coordinator Merge Pass (`Pass XD`) & Final Closeout
1. Merge M4-A, M4-B, M4-C and immediately `git worktree remove` all three worktrees.
2. Run full verification under FD-9 build lock:
   - `cargo fmt --all --check`
   - `python3 scripts/check.py repo tooling`
   - `python3 scripts/check.py` (full suite including CAD web package rebuild + browser tests)
   - `python3 scripts/run-drag-browser.py --suite case-live`
   - `python3 scripts/build-web.py`
   - `python3 scripts/bench-workspaces.py` + Split 42 release Case-edit timing comparison against Wave L baseline (`raf1: 102–188 ms`, `doneMs: 996–1,383 ms`, `Keycaps→Case warm: 287.5 ms`, `Case→Layout 3D: 181.0 ms`).
3. Launch final **Claude Opus 5.5** (`claudeAgent / claude-opus-5-5`, `effort: "high"`, `isolation: "shared"`) fresh-context architectural review over the full Wave M diff; clean `core/crates/.claude`; fix any Blocker/High/Medium findings; re-run `scripts/check.py` + `scripts/build-web.py`; update Wave Tracker; commit.

---

## 7. Delegate Prompt Template (For Parent Coordinator)

Every `delegate_task` call for **implementation lanes** should use:
```json
{
  "isolation": "worktree",
  "mode": "async",
  "role": "implementation",
  "target": {
    "providerInstanceId": "pi",
    "model": "meta/muse-spark-1.3-contributor",
    "options": { "thinking": "high" }
  }
}
```
And include in `task`:
1. Exact lane ID & section from `docs/plans/case-mounting-architectures/wave-m-arch-perf-refactor-handoff.md`.
2. Strict file ownership list ("Modify ONLY these files; do not touch files owned by sibling lanes").
3. Blocking FD-9 build-lock snippet + exact crate-scoped verification commands + "Commit your changes cleanly on your worktree branch and report commit SHA + exact test counts."

Every `delegate_task` call for **mandatory wave validation** should use:
```json
{
  "isolation": "shared",
  "mode": "async",
  "role": "review",
  "target": {
    "providerInstanceId": "claudeAgent",
    "model": "claude-opus-5-5",
    "options": { "effort": "high" }
  }
}
```
And include in `task`:
1. "Read-only architectural & correctness review of Wave M<N> (`<pre-wave-sha>..HEAD`). Do NOT edit files or run cargo."
2. Check against `CODING_STANDARDS.md`, `AGENTS.md`, and Wave M<N>'s guardrails in `docs/plans/case-mounting-architectures/wave-m-arch-perf-refactor-handoff.md`.
3. Categorize findings by severity (`Blocker`, `High`, `Medium`, `Low`) with exact file paths and line numbers.
