# Wave N Handoff & Orchestration Runbook: Real Interactive Latency Killers (`feat/case-mounting-architectures`)

**Baseline commit:** `881a8e1e4` (Wave M complete) on branch `feat/case-mounting-architectures`  
**Worktree:** `/home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab`

---

## 1. Measured Chrome CDP Baseline (`da0732e58` / `881a8e1e4` Release WASM)

Chrome CDP CPU + LoAF + Worker/Renderer profiling on Split 42 (`web/target/site` release build) established the exact bottlenecks that Wave M did not eliminate:

| Interaction / Metric | Baseline (`881a8e1e4`) | Dominant Root Cause (CDP-verified) | Wave N Target |
|---|---:|---|---:|
| **Split 42 `Wall thickness` edit (`2.0 → 2.5 mm`) — total to updated `fast-2.5d`** | **1,710 ms** | `resolve_mechanical` (`898 ms`) + `Renderer.patchBodies` (`549 ms`) (CAD worker fast-2.5D itself is only **27 ms**!) | **< 350 ms** |
| — `resolve_mechanical` (`TimerHandler:setTimeout`) | **898 ms** | **724 ms (81%)** inside `i_overlay` (~1,520–1,870 calls/edit, incl. emulated `i128` `__multi3` from `IntPoint<i64>` in `case.rs`, double `board_composition` in `outline_prep.rs`, ~600 `planning.rs` `FloatOverlay` calls, ~450–550 `motion.rs` sequential band folds + 1,347-vert `Travel::body` miter offsets, ~170 `foam`/`gasket` sequential `EvenOdd` calls) | **< 260 ms** (`i_overlay` < 95 ms) |
| — `Renderer.patchBodies` | **549 ms** | **537 ms** inside `Renderer::update_shadows()` (`clear_shadow_map` + synchronous `2048×2048` depth FBO render over all 200k+ tris + un-tightened contact-shadow CPU loop) | **< 20 ms** |
| **Unedited `Case → Layout 3D → Case` return (42 Cherry keycaps + STEP + Case)** | **12,456 ms** (`sceneSubmissions: 1`) | 1) `warm_scene_key` (`host/scene.rs:835`) rejects `!scene.is_exact()` + single-slot `cached_keycaps_cad_preview` (`state.rs:331`) thrashes on `Case ↔ Keycaps` → `WARM_POOL` miss + WebGL2 recreate (`518 ms`) + shader compile (`92 ms`); 2) `feature_edges_from_triangles` (`geometry.rs:551`) runs 88-byte `sort_unstable_by_key` across all 42 extruded `keycap-legend:*` + 42 Cherry `keycap:*` meshes (~200k half-edges) in **both** `setScene` (`5,495 ms`) and `setState` (`5,845 ms`) | **< 60 ms** (`sceneSubmissions: 0`) |
| **Cold Case + 42 Cherry keycaps `Hybrid` edge build** | **5,495–5,845 ms** | `feature_edges_from_triangles` sorting 88-byte `[i64; 6]` tuples + not skipping `is_keycap_legend_id` (`render.rs:592`) | **< 60 ms** |
| **`bench-workspaces.py` `3D: Layout 3D → Case`** | **2,097 ms** (`sceneSubmissions: 1`) | Cold WebGL2 context (`518 ms` + `92 ms`) + post-paint `resolve_mechanical` (`685 ms`) + `setScene` (`415 ms`) + `setState` (`96 ms`) | **< 500 ms** |
| **`bench-workspaces.py` `warm tabs: Keycaps → Case`** | **236 ms** | Forced sync layout reflow in `Canvas::resize()` (`web.rs:1109-1110`), uncached `keycaps_input_fingerprint` + `CoreEngine::resolve_keycaps`, 4× `use_case_actions` / 7× `runtime.model()`, `patchBodies` (`17 ms`) + `setState` (`23 ms`) from `resetView` state wipe | **< 80 ms** |

---

## 2. Orchestration Model & Mandatory Rules

| Role | Provider (`providerInstanceId`) | Model (`target.model`) | Options (`target.options`) | `isolation` | `mode` |
|---|---|---|---|---|---|
| **Parent Coordinator** | `pi` | `meta/muse-wonder-full-1.0-contributor` | `{"thinking": "high"}` | *(parent worktree)* | — |
| **Implementation Lanes (3 parallel)** | `pi` | `meta/muse-spark-1.3-contributor` | `{"thinking": "high"}` | `"worktree"` | `"async"` |
| **Read-Only Wave Validator** | `claudeAgent` | `claude-opus-5-5` | `{"effort": "high"}` | `"shared"` | `"async"` |

### Mandatory Orchestration & Safety Rules
1. **Call `orchestrator_capabilities` once** before the first `delegate_task`.
2. **Execute strictly sequentially (`N1 -> N2`), with parallel disjoint worktree lanes inside each wave.** Never start N2 until N1 is merged, verified (`scripts/check.py` + `scripts/build-web.py`), reviewed by Claude Opus, and all Blocker/High/Medium findings are fixed and committed.
3. **Never poll running delegates** (`task_status`, `sleep`, timers). Launch all lanes of a wave in parallel, end the turn, and react to completion notifications.
4. **Never run `find` or `grep` in shell commands (especially NEVER `find /`!)** — always use `rg` and `fd` per `AGENTS.md` (unbounded `find /` hangs indefinitely on FUSE mounts!).
5. **Build lock & temp isolation (ALL Cargo/browser commands in coordinator & delegates):**
   ```bash
   exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
   export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
   ```
   - Delegates run **only crate-scoped** `cargo test -p ...` / `cargo clippy -p ...` / `cargo check --target wasm32-unknown-unknown -p ...`. Reserve full `python3 scripts/check.py` and `python3 scripts/build-web.py` for the coordinator Pass XD merge.
6. **Worktree & disk hygiene:** Immediately `git worktree remove <path>` after merging each lane commit (keep `df -h .` `> 50 GiB` free).
7. **Never overlap Cargo / `scripts/check.py` with `claudeAgent` (`isolation: "shared"`):** Wait for all Cargo commands to finish before launching Claude Opus review, and `rm -rf core/crates/.claude` afterward if created.
8. **Non-negotiable repo invariants (`AGENTS.md`, `CODING_STANDARDS.md`):**
   - `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*`, `cad/core`, `web/crates/runtime`.
   - Zero new `Closure::wrap`/`.forget()` UI listeners (use `ui_shared::DomEventListener`).
   - Zero `Callback::new` in render bodies; never read a `ReactiveSlot` in its owning component.
   - **NEVER batch overlapping polygons under `FillRule::EvenOdd`.** `FillRule::NonZero` batching MUST ONLY be used on validated/oriented CCW-outer + CW-hole shape sets where each individual shape contributes winding `∈ {0, 1}`.
   - Preserve `["mechanical:frame-outline", "mechanical:dimensions"]` diagnostic order before `validate_base_inputs` when `gasket_board_outline` does not replace contours.
   - Retain intra-project warm 3D canvases across `instance_id: None ↔ Some(...)` switches; never let unkeyed Parts/draft views clobber keyed Case/Layout/Keycaps canvases; evict all project-scoped caches on `project_changed` / close.
   - Never adopt a new Cargo crate without `deny.toml` check (use inline FxHash/SplitMix64 in `renderer`, zero new crates).

---

## 3. Wave Tracker

| Wave | Scope | Parallel Lanes | Status |
|---|---|---|---|
| **N1** | Core `resolve_mechanical` `i_overlay` killer (~1,520–1,870 → ~25–45 calls; `IntPoint<i32>` fast path; Jordan-curve containment; motion/foam/gasket `NonZero` batching; single-pass cached `gasket_board_outline`) | Prep (`geometry.rs`) + N1-A, N1-B, N1-C | Done (`resolve_mechanical` 898→437 ms CDP TimerHandler pre-clipper-routing; full `check.py` + `build-web.py` green; Pass XD fixes `f4f6c889`/`dae8bdf6`; Opus review skipped by user direction 2026-12-01; final CDP at N2 closeout) |
| **N2** | Renderer (`feature_edges_from_triangles` O(E) FxHash + skip legends/keycap ribbons; `update_shadows` tightened contact bounds + `1024` lazy directional shadow) + Web warm `FastPreview` / 4-slot Keycaps LRU / zero-reflow warm mount / Case reactivity cleanup | N2-A, N2-B, N2-C | Integrated through `3081a5a`. Full gate, Case live-drag and release build passed. Performance acceptance open. Split 42 wall edit timer 436 ms, `patchBodies` 464.6 ms, unedited Case return 11,183.7 ms (one scene upload), warm Keycaps → Case 217.9 ms in bench / 223.1 ms in CDP. Review follow-up through `f5ea8ef`: full gate passed, plus targeted renderer WASM regression in Chrome. Unedited Case return reused its original renderer with zero scene uploads (1,241 ms, previous lease trace 10,857 ms). Wall edit timer 436 ms, assembled patch 463 ms, warm Keycaps → Case benchmark 227 ms. Section-view diagnostic patch 8.4 ms; this control changes visibility and shadow behavior and is excluded from acceptance. See `.evidence/wave-n2-review-profile.log`, `wave-n2-review-bench.log` and `wave-n2-section-control.log` in the same directory. |

### Wall edit on three board geometries

Release Chrome measurements after `82322d5`. Each run visited the same tabs, selected the first common keycap profile, returned to Case, and increased wall thickness from 2 to 2.5 mm. The preview column is the first observed transition from stale to the updated fast preview. Scene model counts refer to delivered models seen by the renderer during the roundtrip.

| Board | Scene models | Renderer patch | Updated preview |
|---|---:|---:|---:|
| Macro 12 | 0 | 2.3 ms | 229 ms |
| Studio 60 | 0 | 2.7 ms | 228 ms |
| Split 42 | 130 | 9.6 and 9.9 ms | 971 and 1,009 ms |

The matched pre-change Split 42 run took 487.4 ms to patch and 1,242 ms to reach the updated preview. Cached per-mesh shadow coverage meets the 20 ms renderer target in these samples. The post-paint mechanical callback still occupied 436–437 ms on the loaded split board. Its unedited Case return took 780 ms with zero full scene uploads, and warm Keycaps → Case took 211–217 ms. Whole-edit and tab-switch acceptance remain open. Raw traces are in `.evidence/edit-ground-before-preserved.log`, `.evidence/edit-ground-after.log`, and `.evidence/model-loaded-*-repeat.log`. The separate `.evidence/wall-{before,after}-*.log` runs entered Case directly and exercised a different workload.

In a separate direct-entry CDP capture, the accepted mechanical resolver accounted for 331 ms of sampled CPU on Split 42. The frame-contour offset accounted for 212 ms inside that call. The sampled stack ran from `resolve_frame_contours_with_offset` through `case::offset_shapes` into `i_overlay::SplitSolver<i32>::tree_split` and `cross`. The two leaf functions match the packaged WebAssembly bodies byte-for-byte. The same accepted resolver accounted for 3 ms on Macro 12 and 9 ms on Studio 60. For novel wall dimensions, the new offset is real work. Move the exact resolution off the UI thread and associate its result with the accepted revision and physical scope. Measure input-to-updated-frame separately from exact completion. On boards where the resolver is already fast, trace the gap between edit dispatch, model delivery, canvas resize, and the first updated frame. Caller stacks are in `.evidence/edit-polygon-caller-stacks.log`.

---

## 4. Wave N1 — Core `resolve_mechanical` `i_overlay` Elimination (`898 ms` → `< 260 ms` WASM32)

### Coordinator Prep Commit (5 min — Before Spawning N1-A/B/C so All 3 Run in Parallel)
In `core/crates/kernel/src/geometry.rs`, add and commit 3 small, well-tested helpers before launching N1-A/B/C (so no lane touches `geometry.rs`):
1. `pub fn overlay_non_zero(subject: &[FloatPath], clip: &[FloatPath], rule: BooleanOverlayRule) -> Shapes` and `OutlineClipper::overlay_non_zero(&mut self, subject: &[FloatPath], clip: &[FloatPath], rule: BooleanOverlayRule) -> Shapes` using `FillRule::NonZero` (documented with the exact invariant: callers MUST ensure every subject and clip shape has CCW outer / CW hole orientation so winding ∈ `{0, 1}`). Also expose `pub fn ensure_ccw(path: &[[f64; 2]]) -> Vec<[f64; 2]>` (reversing if signed area `< 0.0`).
2. `pub fn resolve_board_outline_direct(document: &ProjectDoc, board_id: &str) -> Result<ResolvedBoardOutline, String>` (or equivalent return matching `resolve_board_outline` in `geometry.rs`) that computes `board_composition` + `compose_pcb_features` **once** for `board_id` directly (without running `geometry::outlines(source, None, &[])` first and discarding the result).
3. Verify with `cargo test -p boardstudio-core-kernel` and commit cleanly (`feat(kernel): add NonZero overlay and direct board outline helpers for Wave N1`).

### Lane N1-A: Kernel `IntPoint<i32>` Fast Path & Jordan-Curve Containment/Overlap
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `core/crates/kernel/src/case.rs`
  - `core/crates/kernel/src/case/tests.rs`
  - `core/crates/kernel/src/geometry2d.rs`
- **Required changes:**
  1. **`IntPoint<i32>` fast path in `case.rs` (`L520-655`):**
     - `case::offset_shapes` (used by `offset_outer_contours`, `offset_polygon`, `prepare_body`) currently hardcodes `IntPoint<i64>` + `IntOutlineStyle<i64>`, forcing software 128-bit `__multi3`/`__divti3` on WASM32.
     - Compute `max_abs = max(|x|, |y|)` across input points; when `max_abs.is_finite() && (max_abs + distance.abs() * 4.0) * SCALE <= 2_000_000_000.0` (covers `±500 m` at `SCALE = 1000` with 4× miter headroom), run `IntOutlineOffset` on **`IntPoint<i32>` + `IntOutlineStyle<i32>`** (identical `SCALE`, `MathMode::Float`, `MITER_LIMIT`, `MITER_MIN_TURN` — uses native 64-bit WASM `i64` cross products!). Fall back to existing `IntPoint<i64>` above the `i32` bound.
     - Add parity tests in `case/tests.rs` verifying bit-identical output between `i32` fast path and `i64` path on concave rounded tabs, negative inward offsets, sharp miters, and large-coordinate fallback (`> 1_000_000 mm`).
  2. **Exact Jordan-Curve fast paths in `geometry2d.rs` (`L108-153`):**
     - `polygon_within_contours(points, contours)`:
       - Separate outer rings (`!hole`) and hole rings (`hole`).
       - Find an outer ring whose AABB encloses `points`'s AABB (`+ 1e-6`). If none → return `false` immediately (0 `i_overlay`).
       - If any vertex of `points` is strictly outside that outer (`!polygon_contains(outer, v) && point_ring_distance(v, outer) > 1e-6`) → return `false` (0 `i_overlay`).
       - If all vertices of `points` are strictly inside that outer (`> 1e-6` from edges) AND zero edges of `outer` whose AABB overlaps `points`'s AABB (`+ 1e-6`) intersect or come within `1e-6` of any edge of `points`:
         - If no hole's AABB overlaps `points`'s AABB (`+ 1e-6`) → return `true` by the Jordan Curve Theorem (**0 `i_overlay`**!).
         - If any hole overlaps in AABB, check the hole via fast `overlaps` / fallback.
       - Only boundary-touching / within-`1e-6` or multi-outer cases fall back to `i_overlay`, and when falling back against a single enclosing outer, pass only that outer (+ AABB-overlapping holes), not all halves.
     - `overlaps(a, b)`:
       - After AABB overlap check, when `min(a.len(), b.len()) <= 8` (every rect vs 700-vert ring check in `planning.rs`/`keepouts.rs`): filter the larger polygon's edges by the smaller polygon's AABB (`+ 1e-6`). Proper segment crossing → return `true`; if zero candidate edges are within `1e-6` of any edge of the smaller polygon → return `polygon_contains(large, small[0]) || polygon_contains(small, large[0])` (**0 `i_overlay`**); only within-`1e-6` boundary touch falls back to `i_overlay`.
     - Add adversarial parity tests comparing fast path vs `i_overlay` on concave U-shapes, grazing edges (`±1e-7`, `±1e-5`), vertex-on-edge touches, holes, and multi-half contours.
- **Lane verification:**
  - `cargo test -p boardstudio-core-kernel`
  - `cargo clippy -p boardstudio-core-kernel --all-targets -- -D warnings`

### Lane N1-B: Gasket Motion Validation Overhaul (`motion.rs`)
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `core/crates/mechanical/src/mechanical/gasket/internal/motion.rs`
- **Required changes:**
  1. **Lazy Z-bands in `check_case` (`motion.rs:851-870`):** Compute sorted Z-breakpoints first; skip `section_material` completely for any Z-band with zero Z-overlapping moving candidates (eliminates evaluating sub-floor `bottom` bands on 1,400-vert slabs).
  2. **Consecutive-run `FillRule::NonZero` batching in `section_material` (`motion.rs:490-529`) + zero-overlay `wall` (`motion.rs:275`):**
     - Ensure every simple solid/cut `Section` polygon is oriented CCW (`geometry::ensure_ccw`).
     - Group consecutive `Union` sections into **1 single `overlay_non_zero(..., Union)`** and consecutive AABB-overlapping `Difference` sections into **1 single `overlay_non_zero(..., Difference)`** (drops ~34 sequential calls/band to ≤ 2!).
     - In `legacy_sections` (`motion.rs:275`): when `region.holes.is_empty()` and cavities are non-empty, emit `[outer_ccw, cavity_cw...]` directly (0 `i_overlay` calls; `prepare` guarantees cavities are simple, disjoint, and inside `outer`).
  3. **Single-pass `FillRule::NonZero` batch collision test in `check_case` (`motion.rs:883-916`):**
     - Replace `disjoint_batch` (which collapses to size 1 whenever full-board `plate`/`pcb-reference` is present) with **1 single `overlay_non_zero(&world_profile, &all_candidate_footprints, Intersect)`** across all non-stop, un-sculpted candidates (each candidate `footprint` has CCW outers + CW holes → winding ∈ `{0, 1}`). On non-empty hit (collision path), fall back to the existing per-part loop so error IDs and Z-deficit reporting remain 100% identical.
  4. **Thread-local cache + conservative arc coarsening in `Travel::body` (`motion.rs:88-123`):**
     - Add a 16-entry thread-local FNV-1a cache keyed by `(hash, profile, pad_bits)` (exact pattern of `EXPANDED_OUTLINE_CACHE`) so invariant `plate`, `plate-foam`, and `pcb-reference` become `0 ms` hits on `wall_thickness` edits.
     - Drop the redundant `overlay(&profile, &[], Union)` at `L106` when `profile` is already clean (e.g. from `section_material` / `prepare`).
     - For dense profiles (`> 256` vertices, e.g. `bottom-foam` & cold `pcb-reference` with `0.00025 mm` tab arcs), simplify dense collinear/arc chains with bounded Hausdorff error `ε = 0.01 mm` and pad by `pad + ε` (provably conservative outward enclosure). Track `coarsened: bool`; if `check_case` ever detects a collision against a coarsened body, re-verify once with exact uncoarsened `Travel::body` so zero false positives can occur!
  5. **Analytic prism expansion + AABB pruning in `clear_foam` (`motion.rs:1018-1032`):**
     - Use `envelope::expand_rectangle(points, margin)` for 4-vert rectangular towers/lands and analytic radius+margin expansion for regular circular `hard-stop` discs (fallback to `expanded_outline` only for arbitrary polygons). Skip any support whose expanded AABB doesn't overlap `foam.contours` AABB.
- **Lane verification:**
  - `cargo test -p boardstudio-core-mechanical motion`
  - `cargo test -p boardstudio-core-mechanical`
  - `cargo clippy -p boardstudio-core-mechanical --all-targets -- -D warnings`

### Lane N1-C: Outline Prep, Foam, Gasket & Planning Batching/Caching
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `core/crates/mechanical/src/mechanical/outline_prep.rs`
  - `core/crates/mechanical/src/mechanical/foam.rs`
  - `core/crates/mechanical/src/mechanical/gasket.rs`
  - `core/crates/mechanical/src/mechanical/gasket/internal.rs`
  - `core/crates/mechanical/src/mechanical/gasket/internal/tabs.rs`
  - `core/crates/mechanical/src/mechanical/gasket/internal/planning.rs`
  - `core/crates/mechanical/src/mechanical/gasket/internal/envelope.rs`
- **Required changes:**
  1. **`outline_prep.rs` (`L38-130`) — eliminate double `board_composition` + cache across Case-only edits:**
     - Switch `L91-92` to `geometry::resolve_board_outline_direct(source, &board.id)` (eliminating the discarded `geometry::outlines(source, None, &[])` pass).
     - Add a 4-entry content-fingerprinted thread-local LRU cache keyed by `(fingerprint, exact_key)` over outline-relevant fields `(board_id, flipped, doc.outline, doc.board_outlines, board.outline_ids, board.part_ids, doc.layouts, doc.mirrored_pairs, doc.flex_slots[board_id], board parts' id/definition_id/pose/side/keycap/outline/generator_parameters, referenced definitions)` — explicitly **excluding** `doc.mechanical`, `doc.revision`, `doc.keycaps`, `doc.keymap`. Preserve `["mechanical:frame-outline", "mechanical:dimensions"]` diagnostic order 100%.
  2. **`foam.rs` (`L83-241`):**
     - Replace the ~95-call `EvenOdd` binary-reduction tree in `subtract_foam_exclusions` with **1 single `geometry::overlay_non_zero(&solid_polys, &cut_polys, Difference)`** after orienting all `solid_polys` and `cut_polys` CCW (keep existing `bridging_cut_merges_previously_disjoint_groups` & `mixed_disjoint_chained_and_duplicate_cuts_union_cleanly` tests green!).
     - Add an 8-entry thread-local FNV-1a cache keyed by `(hash, base, exclusions)` so `plate-foam` is `< 0.1 ms` on `wall_thickness` edits.
  3. **`gasket.rs` (`L53-70, 435-459`) & `gasket/internal.rs` (`L206, 238`):**
     - Before unioning `caps` onto `top_opening` (`internal.rs:238`), skip caps already strictly inside `expanded_outline(&rings, env.front)` via `geometry2d::polygon_within_contours` (~40 of 42 keycaps skipped).
     - In `gasket::union` (`gasket.rs:53-70`), orient `extras` CCW and union all remaining extras in **1 single `overlay_non_zero(..., Union)`** instead of a 44-call sequential fold.
     - In `subtract_plate_cuts` (`gasket.rs:435-459`), orient all cuts CCW and subtract in **1 single `overlay_non_zero(..., Difference)`**.
  4. **`envelope.rs` (`L317`), `tabs.rs` (`L101-195`), `planning.rs` (`L99-120`):**
     - Add a 16-entry thread-local cache for signed `case::offset_polygon` in `inset_plate_contours` (`envelope.rs:317`) and an 8-entry thread-local cache for `required_offset` (`tabs.rs:117-195`).
     - In `tabs::contained_reused` (`tabs.rs:101-115`), delegate to `geometry2d::polygon_within_contours` (which now has Lane N1-A's Jordan-Curve fast path).
     - In `planning.rs:99-120` (`resolve_closure_region`), test `contained(&land, std::slice::from_ref(&self.outer[index]))` (single half) and hoist `caps` AABBs once outside the ~300-candidate loop.
- **Lane verification:**
  - `cargo test -p boardstudio-core-mechanical`
  - `cargo test --test mechanical_workflow`
  - `cargo clippy -p boardstudio-core-mechanical --all-targets -- -D warnings`

### Wave N1 Coordinator Merge Pass (`Pass XD`) & Validation
1. Merge N1-A, N1-B, N1-C and immediately `git worktree remove` all three worktrees.
2. Run under FD-9 build lock:
   - `cargo fmt --all --check`
   - `python3 scripts/check.py` (full gate)
   - `python3 scripts/build-web.py`
3. **Measure Split 42 `Wall thickness` edit `resolve_mechanical` time in Chrome CDP** (confirm `TimerHandler:setTimeout` dropped from **`898 ms` → `< 260 ms`**!). Save log to `.evidence/wave-n1-profile.log`.
4. Wait for Cargo/browser to exit completely, then launch **Claude Opus 5.5** (`claudeAgent / claude-opus-5-5`, `effort: "high"`, `isolation: "shared"`, `mode: "async"`) for read-only review of `<base>..HEAD`; `rm -rf core/crates/.claude`; fix all Blocker/High/Medium findings; re-verify & commit; update Wave Tracker to `Done`.

---

## 5. Wave N2 — Renderer & Web Warm-Scene / Tab-Switch Latency Killers

### Lane N2-A: Renderer Feature-Edge & Shadow Latency Killers (`11.3 s → < 60 ms`, `patchBodies 549 ms → < 20 ms`)
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `renderer/src/geometry.rs`
  - `renderer/src/contact_shadow.rs`
  - `renderer/src/wasm.rs`
  - `renderer/src/wasm/render.rs`
  - `renderer/src/wasm/ground.rs`
  - `renderer/src/wasm/live_preview_tests.rs`
- **Required changes:**
  1. **100× faster `feature_edges_from_triangles` (`geometry.rs:551-596`):**
     - Replace the 88-byte `Vec` + `sort_unstable_by_key` with a single-pass `O(E)` `HashMap<([i32; 3], [i32; 3]), EdgeEntry, FxBuildHasher>` using an inline 64-bit Fx/SplitMix64 `BuildHasher` (zero new Cargo crates) and `[i32; 3]` quantization (`(v * 10000.0).round() as i32`, covering ±214 m at 0.1 µm; clamp/fallback cleanly if out of `i32` range). Pre-size `with_capacity(tri_count_hint * 3 / 2)`.
  2. **Fix legend/keycap edge blowup & reuse edges (`render.rs:31-45, 106-111, 590-593, 681-731`, `wasm.rs:1460-1487`):**
     - In `upload()` (`render.rs:592`): fix `is_procedural_legend_id(&item.id)` → `is_keycap_legend_id(&item.id)` so all 42 extruded CAD `keycap-legend:*` meshes never generate black crease ribbons.
     - Skip curved sculpted `keycap:*` bodies (`is_keycap_body_id`) in `needs_edges` when `state.mode == "hybrid"` (only extract keycap edges if `state.mode == "wireframe"` or explicitly selected).
     - Preserve `old.edges` and `old.edges_pending` in `accept_scene` (`L31-45`) and `accept_body_patch` (`L106-111`) whenever `old.fingerprint.geometry == fingerprint.geometry` (only appearance changed).
     - Build edge `CpuMesh` directly into pre-allocated `Vec<Vec3>` (or reuse `WorldLines` `gl.draw_arrays(LINES)` if visually consistent with existing renderer tests — verify `renderer` tests + drag/browser tests pass!).
  3. **Tighten `contact_shadow.rs` pixel-center bounds (`L79-82`):**
     - Replace `floor()`/`ceil()` with exact pixel-center bounds:
       ```rust
       let x0 = (tri_min_x - 0.5).ceil().max(0.0) as isize;
       let x1 = (tri_max_x - 0.5).floor().min((size - 1) as f32) as isize;
       let y0 = (tri_min_y - 0.5).ceil().max(0.0) as isize;
       let y1 = (tri_max_y - 0.5).floor().min((size - 1) as f32) as isize;
       if x0 > x1 || y0 > y1 { continue; }
       ```
       and skip `weight <= 0.0` before edge setup. (Bit-for-bit identical output; culls ~75–85% of sub-texel triangles!)
  4. **Eliminate `537 ms` synchronous GPU shadow rebuild on `patchBodies` & `resetView` (`render.rs:460-508`, `wasm.rs:847-855, 921`):**
     - Lower directional shadow map resolution `2048 → 1024` (`render.rs:505`) — 4× fewer depth pixels (`~0.25 mm/texel` on a 250 mm board).
     - Keep fast `< 2 ms` `ground.update(...)` synchronous inside `update_shadows()` (preserves `live_preview_tests.rs:539` `ground.shadow_rebuilds == 1` assertions), **but** defer `self.light.generate_shadow_map(1024, ...)` via a `directional_shadow_dirty: bool` / `desired_directional_shadow_key: Option<u64>` flushed lazily inside `Renderer::render()` (so `patchBodies` returns in `< 15 ms` and `resetView + setScene + fit + setState` coalesces to at most **one** `1024×1024` shadow pass right before the first visible frame).
     - Stop `resetView()` (`wasm.rs:847-855`) from invoking `apply_state()`/`update_shadows()` (just clear state/focus/handles/live_preview/camera_placed and mark shadows dirty).
- **Lane verification:**
  - `cargo test -p boardstudio-renderer`
  - `cargo check --target wasm32-unknown-unknown -p boardstudio-renderer`
  - `cargo clippy -p boardstudio-renderer --all-targets -- -D warnings`

### Lane N2-B: Warm `FastPreview`, 4-Slot Keycaps LRU & Zero-Reflow Warm Mount
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `web/crates/runtime/src/runtime/state.rs`
  - `web/crates/runtime/src/runtime/sources.rs`
  - `web/crates/host/src/renderer_host/web.rs`
  - `web/crates/ui-shared/src/viewport_3d/sources.rs`
  - `web/crates/ui-shared/src/viewport_3d/host/scene.rs`
  - `web/crates/ui-shared/src/viewport_3d/host/canvas.rs`
- **Required changes:**
  1. **Warm-cache `FastPreview` Case scenes (`host/scene.rs:426-427, 774, 834-837, 940`):**
     - Change `host/scene.rs:835`: `!scene.is_exact()` → `scene.is_draft()` and include `fidelity: Option<CaseSceneFidelity>` in `WarmSource::Case` (`L774`) so both `FastPreview` and `Exact` stay warm in `WARM_PROJECTION_CACHE` & `WARM_POOL` (while `Draft` stays unkeyed — keeping `host/scene.rs:1110` green).
     - Fix `append_keycap_bodies` (`L940`) from `keycaps.scope != identity.scope` to `!keycaps.scope.same_location(&identity.scope)`.
     - Forward cached `body_geometry_hash` for keycap bodies (`L426-427`) instead of padding `None`s.
  2. **4-slot `cached_keycaps_cad_preview` LRU + cached keycaps fingerprint & resolution (`runtime/src/runtime/{state.rs:331, 451-455, sources.rs:6-64, 182-216, 246-341}`, `ui-shared/src/viewport_3d/sources.rs:27-51`):**
     - Replace single-slot `Option<Rc<KeycapsCadPreview>>` with a bounded 4-slot LRU `Vec<Rc<KeycapsCadPreview>>` matched by `scope.same_location(&input.scope) && preview.specs == input.specs`, keeping `generation` stable across intra-project `Case ↔ Keycaps` switches (evicted on `project_changed`).
     - Cache `keycaps_input_fingerprint` (`Weak<ProjectDoc>` + `token` + `same_location` LRU) and `resolve_keycaps_preview_source` (keyed with `Weak<PreparedCaseAssemblyIR>` to prevent ABA), both cleared on `project_changed`.
     - In `ui-shared/src/viewport_3d/sources.rs:27`, seed the `preview` signal from `runtime.cached_keycaps_cad_preview(input)` on mount so warm hits skip the redundant `preview.set(Some(ready))` re-render inside `use_effect`.
  3. **Zero-reflow warm mount & skip redundant `resetView` + `setState` (`renderer_host/web.rs`, `host/canvas.rs`):**
     - In `Canvas::resize()` (`web.rs:1109-1110`): read dimensions once from `get_bounding_client_rect()` (drop duplicate `client_width`/`client_height` read).
     - When `reuse_scene == true` and parked canvas already has valid non-zero backing size (`width > 1 && height > 1`), defer `resize()` out of `start()` to the existing `ResizeObserver` / pre-`draw()` rAF callback (zero forced synchronous layout reflow during Dioxus mount!) and keep `last_css_size` intact in `reacquire` (`web.rs:285`) when unchanged.
     - Store `last_display_state: RefCell<Option<serde_json::Value>>` on `Canvas` (`web.rs:34`). Pass initial `display_state` into `acquire_pooled_with_meshes`: when `reuse_scene == true` and `last_display_state == initial_display_state`, skip both `resetView`'s state wipe and `setState` (`0 ms`), and seed `applied_display` / `applied_display_inputs` in `use_renderer_updates` (`canvas.rs:507-516`) so the first effect run is a no-op!
     - Coalesce redundant `bridge.bump_camera_revision()` calls during mount (`canvas.rs:427, 468, 617`).
- **Lane verification:**
  - `cargo test -p boardstudio-web-runtime -p boardstudio-web-host -p boardstudio-web-ui-shared`
  - `cargo check --target wasm32-unknown-unknown -p boardstudio-web-runtime -p boardstudio-web-host -p boardstudio-web-ui-shared`
  - `cargo clippy -p boardstudio-web-runtime -p boardstudio-web-host -p boardstudio-web-ui-shared --lib --tests -- -D warnings`

### Lane N2-C: Case Workspace Mount & Reactivity Cleanup
- **Delegate:** `pi / meta/muse-spark-1.3-contributor` (`thinking: "high"`, `isolation: "worktree"`)
- **Owned files (strictly disjoint):**
  - `web/crates/case/src/workspace.rs`
  - `web/crates/case/src/cad_presentation.rs`
  - `web/crates/case/src/case_viewport.rs`
  - `web/crates/case/src/case_collision.rs`
  - `web/crates/case/src/mechanical_settings/state.rs`
- **Required changes:**
  1. **Compute `CaseActions` once via `ReactiveSlot` (NOT static `use_context_provider`!):**
     - Compute `CaseActions` once in `CaseWorkspace`, pass `&CaseActions` directly to `use_case_toolbar_parts`, and provide `CaseActionsSlot(ReactiveSlot<Option<CaseActions>>)` updated via `use_reactive_slot_eq` (implement `PartialEq` on `CaseActions` using `Rc::ptr_eq` for `current_scene`).
     - Consume `CaseActionsSlot` **only** in child components (`CaseBuildReadinessCard`, `CaseBuildOutputCard`, `CasePanel`), **NEVER** reading the slot inside `CaseWorkspace`! Keep a fallback to `use_case_actions` when no provider exists in standalone tests.
     - *(Critical regression guardrail: Wave M3's `use_context_provider` broke Live Preview Switch reactivity because it froze a snapshot; `ReactiveSlot` updated by `use_reactive_slot_eq` MUST reactively update children whenever `live_preview` or `current_scene` toggles!)*
  2. **Trim mount/render churn:**
     - Replace subscription-only `.read().clone()` (`cad_presentation.rs:163-165, 592-594`, `mechanical_settings/state.rs:450-451, 463`) with `let _ = slice.read();`.
     - Replace read-only `runtime.model()` clones with `runtime.with_model(...)` where possible.
     - Memoize `presented_findings` (`workspace.rs:373-376`).
     - Guard `CaseCollisionChecks` mount `state.set(CheckState::default())` (`case_collision.rs:55-63`) so it does not trigger a spurious re-render when already default.
     - Stabilize `CaseViewportStage` `on_signal` / `on_display_change` (`case_viewport.rs:386-493`) with `use_callback` + `live` `RefCell` (zero `Callback::new` in render bodies).
- **Lane verification:**
  - `cargo test -p boardstudio-web-case`
  - `cargo check --target wasm32-unknown-unknown -p boardstudio-web-case`
  - `cargo clippy -p boardstudio-web-case --lib --tests -- -D warnings`

### Wave N2 Coordinator Merge Pass (`Pass XD`) & Final Closeout
1. Merge N2-A, N2-B, N2-C and immediately `git worktree remove` all three worktrees.
2. Run full verification under FD-9 build lock:
   - `cargo fmt --all --check`
   - `python3 scripts/check.py repo tooling`
   - `python3 scripts/check.py` (full suite including renderer + CAD web packages + all 48 WASM browser tests + drag + collision suites)
   - `python3 scripts/run-drag-browser.py --suite case-live`
   - `python3 scripts/build-web.py`
   - `python3 scripts/bench-workspaces.py` (log to `.evidence/wave-n2-bench.log`)
3. **Mandatory Chrome CDP before/after verification (Split 42 `Wall thickness` edit + unedited `Case → Layout 3D → Case` return + `warm Keycaps → Case`):**
   - Run the Chrome CDP profile script against the fresh release `web/target/site` (recording `raf1`, `raf2`, `resolve_mechanical`, `cad-worker`, `patchBodies`, `doneMs`, `3d_layout_to_case_unedited_return`, and `warm_keycaps_to_case`) and save summary to `.evidence/wave-n2-cdp-profile.log`.
   - Confirm:
     - Split 42 `Wall thickness` edit total `< 350 ms` (`resolve_mechanical < 260 ms`, `patchBodies < 20 ms`).
     - Unedited `Case → Layout 3D → Case` return `< 60 ms` with `sceneSubmissions: 0` (down from `12,456 ms`!).
     - `warm tabs: Keycaps → Case` `< 80 ms` (down from `236 ms`).
4. Wait for Cargo/browser to exit completely, then launch **Claude Opus 5.5** (`claudeAgent / claude-opus-5-5`, `effort: "high"`, `isolation: "shared"`, `mode: "async"`) for read-only Wave N2 validation review; `rm -rf core/crates/.claude`; fix all Blocker/High/Medium findings; re-verify `scripts/check.py` + `scripts/build-web.py` + benchmarks; update Wave Tracker to `Done` and commit.
