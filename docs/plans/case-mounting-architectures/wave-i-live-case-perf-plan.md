# Wave I: Live Case Feel & Parallel CAD Performance (Tiers 1–3)

**Status:** Execution-ready multi-lane implementation plan (no code changes in this document)  
**Builds on:** Performance Lanes P1–P3 (renderer AABBs, lazy edges, skipped preview STEP, cached `PreparedCaseAssemblyIR`, $O(N \log N)$ foam union, `CaseDisplayShelf` leaf, `physical_case_fingerprint` cache, `use_reactive_slot_eq`) and Wave H (live GPU drag proxies + real-time interference highlighting).  
**Deliverable:** Switching to Case paints immediately without a main-thread freeze, modifying Case settings updates the 3D view in **< 16 ms** via a lightweight draft mesh, rapid nudges coalesce to 1 cancelled-on-supersede build, and exact preview CAD finishes **3–5× faster** across a parallel worker pool + fast 2.5D flat-sheet preview path while leaving `ExportStep`, `ExportStl`, and qualified collision analysis 100% exact B-rep.

---

## 0. Goal, Latency Budgets & Permanent Invariants

| Interaction | Current bottleneck | Wave I target |
|---|---|---|
| Click Case tab (cold) | Sync `project_source` + `resolve_mechanical` + 4–5× uncached `effective_inputs` + $O(n^2)$ `BigRational` validation; CAD queues behind STEP decodes | **< 16 ms** first paint of Case shell/viewport; cold mechanical resolve yields 1 frame; STEP decodes run off the Case CAD pool |
| Modify setting (tilt, thickness, foam, preset) | Immediate unthrottled CAD dispatch per click/step; no visual feedback until full B-rep finishes | **< 16 ms** synchronous draft 3D preview (`exact: false`); rapid edits coalesce behind **175 ms** debounce + immediate cancel of stale job |
| Exact Case preview build (`CadOperation::Preview`) | Single serial CAD worker runs full Cavalier boolean + 3D B-rep stitching on every sheet (`plate`, foams, gaskets) + shells | **3–5× faster** wall time via 2–5 ms 2.5D flat-sheet preview tessellation + 2–3 worker role-affinity parallel pool |
| Manufacturing exports & collision checks | Exact B-rep (`ExportStep`, `ExportStl`, `AnalyzeGeneratedBody`, `CollisionQuery`) | **100% unchanged** exactness, qualification bindings, and STEP/STL output |

**Permanent invariants (all lanes must preserve):**
- `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*`, `cad/core`, and `web/crates/runtime`.
- Zero new UI `Closure::wrap`/`.forget()` leaks (use `ui_shared::DomEventListener`; worker globals and timers remain RAII-guarded).
- All 3D draft and preview meshes cross via typed `SceneMeshBuffers` (`Rc<[f32]>` → `Float32Array`) — never `serde_json::Value` number arrays.
- `web/crates/ui-shared/src/viewport_3d/` stays strictly downward-only (zero `-> case` dependencies; zero new Cargo crates or `.wasm`-bloating features).
- `scene.exact` remains the sole admission gate for handles (`case_handles::project_handles`), collision checks (`collision_check.rs`, `runtime/collision.rs`), keycap CAD attachment, and Undo rebind (`current_cad_scene`).
- Delete retired single-slot `cad_worker` paths on cutover — never keep dual worker pools or dual validators alive.

---

## 1. Evidence-Backed Bottleneck Audit

1. **STEP decodes starve Case CAD (`web/crates/runtime/src/runtime/state.rs`, `collision.rs`):** `CadWorkerPool` owns a single `cad_worker: RefCell<Option<(Scope, Rc<CadWorker>)>>`. `Runtime::model_worker` calls `self.workers.case_worker(scope, false)`, so `deliver_native_case_models` → `read_step_model` serializes on the same FIFO `WorkerQueue` as `generate_current` (`CadOperation::Preview`). *Crucial coupling:* `CadOperation::ReadStep` stages `OwnedAnalysis` into `WorkerQueue.evidence`, which `CadOperation::CollisionQuery` looks up on that same worker. Moving `ReadStep`, `AnalyzeGeneratedBody`, and `CollisionQuery` together onto a dedicated `model_worker` slot isolates Case preview generation while keeping qualified collision evidence warm and co-located.
2. **No debounce/coalescing on rapid edits (`web/crates/case/src/cad_presentation.rs`):** `Session::mutate_inner` (`application/src/session/mod.rs:623`) already cancels in-flight jobs on commit and resets `generation = GenerationStatus::Idle`, which causes `CasePanelBody`'s `use_effect` (`cad_presentation.rs:662`) to call `runtime.start_generation` immediately on every single slider/numeric commit.
3. **Exact validation $O(n^2)$ + eager `BigRational` (`contracts/rust/src/support_owner.rs`):** `validate_poly` eagerly allocates `BigRational` for every vertex and runs an $O(n^2)$ edge-pair loop; `normalize_case_profile_region` runs $O(|E_{\text{ext}}|\cdot|E_{\text{hole}}|)$ `rings_intersect` per hole (40–80+ switch/foam cutouts), re-scans exterior bounds in `locate` per hole, and loops $O(H^2)$ over previous holes.
4. **Redundant mechanical resolves & first-paint stall (`core/crates/mechanical/src/mechanical/inputs.rs`, `web/crates/host/src/captured_case.rs`, `web/crates/case/src/mechanical_settings.rs`):**
   - `resolved_pair_gasket_supports` calls `author_resolved_gasket_support` **inside the per-feature loop** (`inputs.rs:219-235`), cloning the document and running a full `mechanical::resolve` once *per linked gasket support* instead of once per distinct `feature.author`.
   - `effective_inputs` is uncached across `case_generation_admission::is_ready`, `resolved_mechanical_cached`, `live_clearance_snapshot_cached`, `physical_case_fingerprint`, and `mechanical_pair::{pair_projection, pair_link_options}` (4–5× repeated `preview_battery` + pair resolves per edit).
   - `use_mechanical_settings` keys both `source` and `resolution` on `SourceKey { ..., hole_loaded }` (re-resolving when the async mounting-hole definition arrives), runs cold `resolve_accepted_mechanical_settings` synchronously on first Case-tab render, and diffs a monolithic 500-line `MechanicalSettingsBody`.
5. **Full B-rep pipeline for pure flat sheets (`cad/core/src/layered.rs`, `cad/wasm/src/model/generated.rs`):** `preview_body` always builds a full `ExactModel` (`topology::assemble` + strip merging + manifold check) even for flat `CaseKind::Plate` sheets (`plate-foam`, `bottom-foam`, flat gasket pads, unmounted plates) when only `CadOperation::Preview` triangles are needed.
6. **Zero draft feedback during rebuild (`web/crates/case/src/case_viewport.rs`):** Right after a setting edit, `MechanicalAssembly` (`assembly.case.bodies`, `stack`, `part_descriptors`, `BodyOp::ClipPlane` for typing wedge) is already available synchronously, yet the viewport stays frozen on the old `CadScene` until worker CAD finishes.

---

## 2. Technical Design (Tiers 1, 2, and 3)

### Tier 1 — Unblocked Workers, Debounced Auto-Gen & Fast Exact Validation

#### 1A. Exact-preserving spatial pre-filter in `contracts/rust/src/support_owner.rs`
Finite `f64` endpoints are exact dyadic rationals; native `f64` ordering (`<`, `<=`, `min`, `max`) is mathematically identical to `BigRational` ordering.
- **Lazy `BigRational` (`Pt`):** Store `xy: Option<[f64; 2]>` + `rat: OnceCell<(Rat, Rat)>` (eagerly populated only for constructed intersection/midpoint vertices where `xy == None`). Helper `pt.rat()` initializes `(Rat::from_float(x), Rat::from_float(y))` on demand.
- **Error-bounded `orient_sign` & `area2_sign`:** For three original `f64` points, compute `det = (bx - ax)*(cy - ay) - (by - ay)*(cx - ax)` and `err = 4.0 * f64::EPSILON * ((bx - ax).abs() * (cy - ay).abs() + (by - ay).abs() * (cx - ax).abs())`. Require `det.is_finite() && err.is_finite() && det.abs() > err && det.abs() > f64::MIN_POSITIVE * 16.0` (avoiding subnormal underflow); if satisfied, return `det.signum()` directly with zero `BigInt` allocations, else fall back to exact `orient(a, b, c)`! Apply the same conservative bound `(2 * n * f64::EPSILON * sum_abs_cross)` to `area2` winding sign.
- **X-axis sweep-and-prune (`EdgeBox`):** Represent each edge `i` by `EdgeBox { idx, min_x, min_y, max_x, max_y }`, sorted by `min_x`:
  - `validate_poly`: Sweep `j > pos` while `edges[j].min_x <= edges[pos].max_x` (inclusive `<=` preserves vertex/edge touches!). Skip adjacent indices and Y-disjoint pairs; invoke exact `segment_hits` only on AABB-overlapping non-adjacent pairs ($O(n \log n + k)$).
  - `rings_intersect_indexed` / `add_breaks`: Accept pre-sorted `EdgeBox` slices and run a two-pointer X-sweep (or binary-search `partition_point` on the larger ring's sorted edges for `[hole.min_x, hole.max_x]`).
  - `normalize_case_profile_region`: Sort `exterior`'s `EdgeBox`es and compute `exterior_bounds` **once** before the hole loop. Pass `exterior_bounds` into `locate_with_bounds`. Validate each hole against `exterior` via the indexed sweep, then run a single X-sweep over all validated holes sorted by `hole_bounds.min_x` for hole-vs-hole intersection/nesting ($O(H \log H + K)$ instead of $O(H^2)$).

```rust
// contracts/rust/src/support_owner.rs
#[derive(Clone, Copy)]
struct EdgeBox { idx: usize, min_x: f64, min_y: f64, max_x: f64, max_y: f64 }

struct Pt {
    input_xy: Option<[f64; 2]>,
    rat: std::cell::OnceCell<(Rat, Rat)>,
}
// Exact-preserving sign filter: returns Some(-1 | 1) iff |det| > 4*eps*sum_abs
// and finite/normal; returns None on collinear/ambiguous -> exact BigRational orient().
fn orient_sign_fast(a: &Pt, b: &Pt, c: &Pt) -> Option<i8> { /* ... */ }
```

#### 1B. Deduplicated mechanical inputs & non-blocking Case first paint
- **Per-author memoization (`core/crates/mechanical/src/mechanical/inputs.rs`):** Inside `resolved_pair_gasket_supports`, collect unique `feature.author` IDs among linked `GasketSupport` features and resolve `author_resolved_gasket_assembly(document, board_contours, author_id)` **once per distinct author** into a local `BTreeMap<&str, Vec<MechanicalGasketSupport>>`, then look up each feature's `member_feature_id` from that map. Cuts 4–8× full `mechanical::resolve` calls on split gasket boards down to 1.
- **Host cache (`web/crates/host/src/captured_case.rs`):**
  - Add `pub fn effective_inputs_cached(snapshot: &AcceptedSnapshot, scope: &Scope) -> Result<Rc<MechanicalInputs>, CadJobError>` using the existing `CacheIdentity` (`Weak<ProjectDoc>`, `token`, `session_epoch`, `doc_revision`, `scene_revision`, `scope`; capacity 4). Reuse it inside `resolved_mechanical_cached` (replacing `target_case_inputs`), `live_clearance_snapshot_cached`, and `case_generation_admission::is_ready_for_snapshot`.
  - Add `pub fn try_resolved_mechanical_cached(snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<(Rc<MechanicalAssembly>, MechanicalConfiguration)>` (pure cache peek, zero compute).
- **Deferred cold first-paint & inspector decomposition (`web/crates/case/src/mechanical_settings.rs`, `mechanical_pair.rs`):**
  - Split `SourceKey` into `SnapshotKey { scope, token, revision }` (drives `resolution`, `admission_ready`, and `source` base fields) and `hole_loaded: bool` (only updates `pair_link_options` / `hole_loaded` flag; loading the mounting-hole definition never invalidates `resolution`!).
  - On `wasm32`, when `use_mechanical_settings` enters Case and `try_resolved_mechanical_cached` misses (cold entry), paint frame 0 immediately with `source` + cached/PCB viewport and kick off a single-frame `use_effect` (`platform::yield_for_paint().await` → `resolve_accepted_mechanical_settings`) to populate a `deferred_resolution` signal. When `try_resolved_mechanical_cached` hits (warm return or after settings edit once resolved), read synchronously with zero flicker. Keep native (`#[cfg(not(target_arch = "wasm32"))]`) synchronous so existing `VirtualDom` tests stay deterministic.
  - Extract `MechanicalSettingsBody` into narrow memoized child components (`DiagnosticsSection`, `ConstructionSection`, `DimensionsSection`, `OpeningsHardwareSection`) taking `Rc` / narrow slices so layer selection, feedback toasts, or single-field edits never re-diff unrelated DOM subtrees.

#### 1C. Dedicated STEP/model worker & debounced `AutomaticCaseGeneration`
- **Dedicated `model_worker` slot (`web/crates/runtime/src/runtime/state.rs`, `collision.rs`):** Separate `CadWorkerPool` into `case_preview_pool` (see Tier 2B) and `model_worker: RefCell<Option<(Scope, Rc<CadWorker>)>>`. `Runtime::model_worker(&self, scope)` acquires `self.workers.model_worker(scope)`, serving `ReadStep`, `AnalyzeGeneratedBody`, and `CollisionQuery` off a dedicated worker so `deliver_native_case_models` never delays `generate_current` and `WorkerQueue.evidence` remains warm on one worker for qualified collisions. `PreviewState::cancel_native_jobs` cancels on `model_worker`.
- **Debounced auto-generation (`web/crates/runtime/src/case_generation_lifecycle.rs`, `web/crates/case/src/cad_presentation.rs`):**
  - Define `pub const AUTO_GENERATION_DEBOUNCE_MS: u32 = 175;` and pure policy `AutomaticCaseGeneration::debounce_delay_ms(has_prior_scene_for_scope: bool) -> u32`: returns **`0`** on first entry / scope switch (no prior completed `CadScene` for this scope) and **`175`** on rapid same-scope setting edits.
  - In `CasePanelBody`, track a `debounce_seq: Cell<u64>` + `alive: Cell<bool>` (cleared on `use_drop`). When `owner` changes while `live_preview` is on:
    1. Bump `debounce_seq` (cancelling any pending timer from a prior edit).
    2. If `generation_busy` for an older job, call `runtime.cancel_generation()` immediately (Session already cancels on commit; this also handles manual/edge races).
    3. If `delay_ms == 0`, observe and call `runtime.start_generation` synchronously as today.
    4. If `delay_ms > 0`, `spawn` a task that awaits `platform::sleep_ms(delay_ms)`, checks `alive.get() && debounce_seq.get() == seq` and live snapshot/eligibility, then observes and calls `runtime.start_generation`.
  - Manual "Update preview" (`on_generate`) always dispatches immediately (`0 ms`) and bumps `debounce_seq` so no stale timer fires after it.

---

### Tier 2 — Fast 2.5D Flat-Sheet Preview & Parallel CAD Worker Pool

#### 2A. Fast 2.5D preview tessellation (`cad/core`, `cad/wasm`, `web/crates/worker-host`)
- **Strict eligibility predicate `is_pure_flat_sheet(input: &PreparedCaseIR) -> bool` (`cad/core/src/layered.rs`):**
  - Returns `true` ONLY when:
    - `input.body.pcb_source.is_none()` and `input.body.gasket.is_none()`
    - `input.body.kind == CaseKind::Plate`
    - `input.body.features`, `input.body.openings`, and `input.body.mounts` are all `None` or empty
    - Either:
      - `input.body.ops.is_empty()` and `!input.regions.is_empty()` and every region has `mounts.is_empty() && cavities.is_empty() && gaskets.is_empty()`, **OR**
      - `input.body.ops` is a single `BodyOp::Extrude { outer, holes, z_min, z_max, .. }` whose `outer` and all `holes` contain solely `RingSegment::Line` segments (covering lowered flat plates without arcs/booleans/clips).
  - Covers `plate-foam`, `bottom-foam`, all flat gasket element bodies (`gasket:*:lower|upper|sock*|tadpole*|o-ring`), spacers, and unmounted plates; excludes all trays, lids, tilted/chamfered shells (`ClipPlane`), blind seats, cross-bores, bosses, and mounted plates with boolean cutouts.
- **Shared 2D CDT triangulation (`cad/core/src/layered/tessellation.rs`):** Extract `pub(super) fn triangulate_planar_rings(ring_points_2d: Vec<Vec<Point2<f64>>>) -> std::result::Result<Vec<[usize; 3]>, CapError>` from `triangulate_2d` (reusing the exact `spade::ConstrainedDelaunayTriangulation` + exterior flood-fill parity walk). Both exact B-rep `triangulate_2d` and `preview_flat_sheet_mesh` call it — zero duplicated triangulation code.
- **Direct 2.5D extrusion (`cad/core/src/layered.rs` → `cad/core/src/lib.rs::preview_flat_sheet_mesh`):**
  - Run `check_coordinates(input)?`, validate `z_min < z_max` and `input.body.pose.validate()?`.
  - Normalize each region via `boardstudio_contracts::normalize_case_profile_region(&outer, &holes)?` (guaranteed CCW outer, CW holes, non-intersecting).
  - Triangulate the 2D rings once via `triangulate_planar_rings`. If it returns `Err(CapError::Constraint(_))`, return `Ok(None)` so the caller falls back seamlessly to exact `build_case` + `mesh_profile`.
  - Emit top cap (`z_max`, CCW), bottom cap (`z_min`, reversed winding), and vertical wall quads along outer (CCW → outward normal) and each hole (CW → inward-into-hole normal), transformed via `crate::mesh::place_triangle` + `push_generated_triangle`.
- **Cache & exactness isolation (`cad/wasm/src/model/generated.rs`, `cache.rs`, `dispatch.rs`):**
  - Change `CachedBody.model` from `Rc<ExactModel>` to `Option<Rc<ExactModel>>` (with `CachedBody::cost` charging `0` solids/topology when `model.is_none()`).
  - Update `preview_body(input, key, progress, allow_fast_sheet: Option<bool>)`:
    - When `allow_fast_sheet == Some(true)` (passed ONLY by `CadOperation::Preview` in `web/crates/worker-host/src/cad_worker/dispatch.rs`), call `cache::preview_mesh_only(ir, key, &mut progress)`: on cache miss, try `boardstudio_cad::preview_flat_sheet_mesh(ir)?`; if `Some(mesh)`, cache `CachedBody { model: None, mesh: Some(mesh), .. }` and return it (2–5 ms); if `None`, fall through to exact `cache::body`.
    - `CadOperation::Exact` passes `allow_fast_sheet = Some(false)`. `ExportStep`, `ExportStl`, and `AnalyzeGeneratedBody` call `cache::body` / `cache::analysis_body` which require `model.is_some()` and transparently upgrade any `model: None` entry by running `boardstudio_cad::build_case(ir)?`.

```rust
// cad/core/src/lib.rs & cad/core/src/layered.rs
pub fn preview_flat_sheet_mesh(
    input: &boardstudio_contracts::PreparedCaseIR,
) -> Result<Option<MeshBuffers>, String>;

// cad/core/src/layered/tessellation.rs (shared by exact caps & fast flat-sheet preview)
pub(super) fn triangulate_planar_rings(
    ring_points_2d: Vec<Vec<Point2<f64>>>,
) -> std::result::Result<Vec<[usize; 3]>, CapError>;

// cad/wasm/src/model/generated.rs
#[wasm_bindgen]
pub fn preview_body(
    input: JsValue,
    key: String,
    progress: js_sys::Function,
    allow_fast_sheet: Option<bool>,
) -> Result<JsValue, JsValue>;
```

#### 2B. Bounded Parallel CAD Worker Pool (`web/crates/runtime`)
- **Pool sizing (`web/crates/runtime/src/platform/{web,memory}.rs`):**
  - `pub fn cad_pool_size() -> usize`: on `wasm32`, reads `web_sys::window().map(|w| w.navigator().hardware_concurrency()).unwrap_or(2.0)` and computes `((cores as usize).saturating_sub(1)).clamp(1, 3)` (capped at 3 to bound WASM memory). On native (`memory.rs`), returns `1`.
  - `pub async fn sleep_ms(ms: u32)`: `gloo_timers::future::TimeoutFuture::new(ms).await` on `wasm32`; immediate no-op on native.
- **Pool lifecycle (`web/crates/runtime/src/runtime/state.rs`):**
  - Replace `cad_worker` with `case_preview_pool: RefCell<Option<(Scope, Vec<Rc<CadWorker>>)>>` and `model_worker: RefCell<Option<(Scope, Rc<CadWorker>)>>`.
  - `case_preview_workers(&self, scope: &Scope, desired: usize) -> Result<Vec<Rc<CadWorker>>, String>`: reuses live workers for `scope`, lazily spawns up to `desired.min(platform::cad_pool_size().max(existing_len))` workers, replaces closed workers in place, and closes departing workers on scope change.
  - `cancel_case_job(&self, job_id: &str)` broadcasts `worker.cancel(job_id)` to every live worker in `case_preview_pool`.
  - `close_all(&self)` and `PreviewState::on_session_refresh` (on `scope_changed`) close every worker in both `case_preview_pool` and `model_worker` — zero leaked workers.
  - Native test seams (`#[cfg(test)]`): `inject_case_worker`, `inject_case_pool`, and `inject_model_worker`.
- **Sticky body-role affinity & parallel dispatch (`web/crates/runtime/src/runtime/exports.rs`):**
  - Assign each `PreparedCaseIR` to a deterministic pool slot `slot = body_pool_slot(body, pool_len)`:
    - `BodyRole::BottomCase` → slot `0 % pool_len`
    - `BodyRole::TopCase | BodyRole::MidLayer` → slot `1 % pool_len`
    - `BodyRole::Plate | BodyRole::Foam | BodyRole::GasketElement | _` → slot `(2 + gasket_parity) % pool_len` (separating `bottom` and `top-case` onto distinct workers while keeping every body sticky to its worker's warm `cache::CACHE` across edits!).
  - Partition `prepared.bodies` into non-empty `(slot, Vec<(orig_idx, PreparedCaseIR)>)` batches.
  - Await `ready()` and dispatch one `CadOperation::Preview` `CadRequest` (`request_id = format!("{job}-Preview-w{slot}")`, shared `job_id = job`) per batch concurrently using `std::future::poll_fn` over `Vec<Pin<Box<dyn Future<...>>>>` (matching `model_delivery.rs`, zero new futures crate!).
  - Validate every reply via `validate_reply`; close only a worker that suffered a transport/malformed error (preserving healthy siblings' warm caches).
  - **Batched atomic arrival:** Reassemble `CadBodyMesh`es in original `prepared.bodies` index order and publish one `CadScene { exact: true, .. }` so `Viewport3D` performs **1 atomic `setScene`** with zero partial-scene flicker.

```rust
// web/crates/runtime/src/runtime/state.rs
pub(super) struct CadWorkerPool {
    pub(super) case_preview_pool: RefCell<Option<(Scope, Vec<Rc<CadWorker>>)>>,
    pub(super) model_worker: RefCell<Option<(Scope, Rc<CadWorker>)>>,
    pub(super) cad_jobs: RefCell<BTreeMap<JobId, Rc<Cell<bool>>>>,
    pub(super) keycaps_preview_generation: Cell<u64>,
    pub(super) keycaps_preview_worker: RefCell<Option<(u64, Rc<CadWorker>)>>,
    pub(super) export_workers: RefCell<BTreeMap<OperationId, Rc<CadWorker>>>,
    pub(super) latest_firmware_export: Cell<Option<OperationId>>,
    pub(super) exports: RefCell<BTreeMap<OperationId, ExportState>>,
}

// web/crates/runtime/src/case_generation_lifecycle.rs
pub const AUTO_GENERATION_DEBOUNCE_MS: u32 = 175;
impl AutomaticCaseGeneration {
    pub fn debounce_delay_ms(has_prior_scene_for_scope: bool) -> u32 {
        if has_prior_scene_for_scope { AUTO_GENERATION_DEBOUNCE_MS } else { 0 }
    }
}
```

---

### Tier 3 — Instant Live-Setting Draft 3D Preview (< 16 ms) → Seamless Exact Swap

```text
Setting commit (tilt / wall / bottom / foam / preset)
  -> Runtime::commit (sync) -> new AcceptedSnapshot (token N+1)
  -> resolved_mechanical_cached -> Rc<MechanicalAssembly> (already cached by inspector)
  -> CaseViewport detects exact_scene.token != accepted.token (or exact_scene is None)
  -> build_draft_case_scene(&accepted, &scope, &assembly)  [NEW, < 2 ms, exact: false]
  -> CaseViewerSource.scene = Some(draft_scene)            [Viewport3D keeps camera, Float32Array upload]
  -> CaseViewerSource.handle_source = exact_scene          [handles/collisions stay gated on exact: true]
  ... 175 ms debounce -> parallel CAD pool (Tier 2) builds exact bodies ...
  -> runtime.previews.cad_scene updated with CadScene { exact: true, token: N+1 }
  -> CaseViewport switches displayed_scene -> exact_scene  [1 atomic setScene, camera preserved]
```

- **Generic 2D-to-3D draft mesh primitives (`web/crates/ui-shared/src/viewport_3d/live_preview.rs`):**
  - Add pure, dependency-free `triangulate_simple_polygon(ring: &[Vec2]) -> Vec<[usize; 3]>` (ear-clipping over CCW-normalized simple polygons, ~70 LOC, bounding-box fallback for degenerate rings) and three mesh builders reusing existing `push_triangle`/`push_quad`:
    - `extruded_polygon_mesh(ring: &[Vec2], z_min: f64, z_max: f64, pose: Option<Pose3>) -> Option<(Vec<f32>, Vec<f32>)>`
    - `sloped_prism_mesh(ring: &[Vec2], z_top: f64, bottom_plane: (Vec3, Vec3), pose: Option<Pose3>) -> Option<(Vec<f32>, Vec<f32>)>` — evaluates exact bottom Z on the `ClipPlane` (`z(x, y) = origin.z - ((x - ox)*nx + (y - oy)*ny) / nz`), matching `sculpting.rs`'s `TypingWedge` plane verbatim!
    - `hollow_rim_mesh(outer: &[Vec2], inner: &[Vec2], z_min: f64, z_max: f64, pose: Option<Pose3>) -> Option<(Vec<f32>, Vec<f32>)>` — connects outer and cavity contours for `Tray`/`Lid` wall height & wall thickness visualization (falls back to outer prism if `inner` is absent).
  - Strictly downward in `ui-shared::viewport_3d`; zero `-> case` imports.
- **Draft `CadScene` builder (`web/crates/case/src/case_draft_preview.rs`, NEW):**
  - Pure function `build_draft_case_scene(snapshot: &AcceptedSnapshot, scope: &Scope, assembly: &MechanicalAssembly, contours: &[Contour]) -> Option<Rc<CadScene>>`.
  - Iterates `assembly.case.bodies`:
    - Extracts outer contour(s) from `case_ir.contours` (ignoring `!hole` fallback to `board_contours` if empty) and optional cavity contour from `case_ir.contours` holes / inward offset.
    - Reads `z = body.z.unwrap_or(0.0)`, `thickness = body.thickness`, `wall_height = body.wall_height.unwrap_or(0.0)`, `pose = body.pose`, and checks `body.ops` for `BodyOp::ClipPlane { origin, normal, semantic: Some(FeatureSemantic::TypingWedge), .. }`.
    - Produces `CadBodyMesh` per body (`Plate` slab; `Tray` floor + rim, sloped if wedge present; `Lid` roof + downward rim).
  - Returns `Rc<CadScene>` with **`exact: false`**, `physical_fingerprint: None`, `prepared: PreparedCaseAssemblyIR { revision, bodies: Vec::new() }`, `mechanical: Some(assembly.clone())`.
  - Never writes to `runtime.previews.cad_scene` (so exact Undo rebind in `current_cad_scene` is 100% preserved!).
- **Viewport wiring (`web/crates/case/src/case_viewport.rs`, `web/crates/ui-shared/src/viewport_3d/host/scene.rs`):**
  - In `host/scene.rs:61`, fall back to `scene.mechanical.as_ref().and_then(|a| a.case.bodies.iter().find(|b| b.body.id == body.id).and_then(|b| b.body.explosion_group))` when `scene.prepared.bodies` is empty so Exploded view works identically on draft scenes.
  - In `CaseViewport`, memoize `draft_scene` keyed on `(scope, accepted.token, accepted.document.revision, assembly_ptr, exact_is_current, live_preview)` (using `use_memo` so `Rc::as_ptr` stays stable across unrelated renders and `Viewport3D` never resubmits the same draft).
  - Compute `displayed_scene`:
    1. If `exact_scene` matches `accepted.token` → `exact_scene` (`exact: true`).
    2. Else if `live_preview` and `draft_scene` is `Some` → `draft_scene` (`exact: false`).
    3. Else → retained previous `scene` (or `None` → PCB preview).
  - Pass `displayed_scene` ONLY to `CaseViewerSource.scene`. Keep `CaseViewerSource.handle_source`, `handles`, `CaseCollisionChecks`, and `drag_key` bound strictly to `exact_scene`. Update `CaseViewport`'s `current` guard so draft scenes verify snapshot ownership via `ScopedOwner` + `runtime.cad_scene().is_none_or(|c| c.token != draft.token)`.

```rust
// web/crates/ui-shared/src/viewport_3d/live_preview.rs (downward-only, zero new crates)
pub fn triangulate_simple_polygon(ring: &[Vec2]) -> Vec<[usize; 3]>;
pub fn extruded_polygon_mesh(
    ring: &[Vec2], z_min: f64, z_max: f64, pose: Option<Pose3>,
) -> Option<(Vec<f32>, Vec<f32>)>;
pub fn sloped_prism_mesh(
    ring: &[Vec2], z_top: f64, bottom_plane: (Vec3, Vec3), pose: Option<Pose3>,
) -> Option<(Vec<f32>, Vec<f32>)>;
pub fn hollow_rim_mesh(
    outer: &[Vec2], inner: &[Vec2], z_min: f64, z_max: f64, pose: Option<Pose3>,
) -> Option<(Vec<f32>, Vec<f32>)>;

// web/crates/case/src/case_draft_preview.rs (NEW)
pub(crate) fn build_draft_case_scene(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    assembly: &MechanicalAssembly,
    contours: &[Contour],
) -> Option<Rc<CadScene>>;
```

---

## 3. Multi-Lane Parallel Execution Plan (Strictly Disjoint Ownership)

All four lanes have **zero overlapping files** and can execute in parallel in isolated git worktrees (or Lanes I1+I2+I3 in Wave I-a, followed by I4 or all 4 concurrently).

| Lane | Scope | Exclusive File Ownership | Provider / Effort |
|---|---|---|---|
| **I1** | Tier 1: Exact sweep-and-prune validation, per-author gasket dedup, host `effective_inputs_cached`, deferred cold first-paint & inspector section split | `contracts/rust/src/support_owner.rs`, `core/crates/mechanical/src/mechanical/inputs.rs`, `web/crates/host/src/captured_case.rs`, `web/crates/case/src/case_generation_admission.rs`, `web/crates/case/src/mechanical_settings.rs`, `web/crates/case/src/mechanical_pair.rs` | Primary / High |
| **I2** | Tier 2A: Fast 2.5D flat-sheet preview tessellation + `CachedBody.model: Option<Rc<ExactModel>>` upgrade isolation | `cad/core/src/lib.rs`, `cad/core/src/layered.rs`, `cad/core/src/layered/tessellation.rs`, `cad/wasm/src/model/generated.rs`, `cad/wasm/src/model/generated/cache.rs`, `web/crates/worker-host/src/cad_worker/dispatch.rs` | Parallel worktree |
| **I3** | Tier 1C & 2B: Dedicated `model_worker` slot, bounded parallel `case_preview_pool` with role-affinity routing, debounced `AutomaticCaseGeneration` | `web/crates/runtime/src/platform/web.rs`, `web/crates/runtime/src/platform/memory.rs`, `web/crates/runtime/src/runtime/state.rs`, `web/crates/runtime/src/runtime/collision.rs`, `web/crates/runtime/src/runtime/exports.rs`, `web/crates/runtime/src/case_generation_lifecycle.rs`, `web/crates/runtime/src/runtime/case_reliability_tests.rs`, `web/crates/case/src/cad_presentation.rs` | Parallel worktree |
| **I4** | Tier 3: Dependency-free polygon/wedge/rim mesh builders in `ui-shared` + synchronous `< 16 ms` draft `CadScene` in `case` + seamless exact swap | `web/crates/ui-shared/src/viewport_3d/live_preview.rs`, `web/crates/ui-shared/src/viewport_3d/host/scene.rs`, `web/crates/case/src/case_draft_preview.rs` *(new)*, `web/crates/case/src/case_viewport.rs`, `web/crates/case/src/lib.rs` | Parallel worktree |

### Cross-Lane API Contracts (Frozen Before Fan-Out)
- **I1 → I3 (post-merge 1-line hookup):** `web/crates/host/src/lib.rs` already re-exports `pub use crate::captured_case::*;` under `cad_jobs`, so I1's new `effective_inputs_cached(snapshot, scope)` and `try_resolved_mechanical_cached(snapshot, scope)` are visible to `runtime` and `case` with zero extra file edits. After merging I1 + I3, coordinator wires `physical_case_fingerprint` in `case_generation_lifecycle.rs` to call `effective_inputs_cached` (eliminating the last uncached `effective_inputs` call).
- **I2 internal contract:** `preview_body` keeps its existing 3-argument JS signature backwards-compatible by making the 4th parameter `allow_fast_sheet: Option<bool>` (defaulting to `false` when `undefined`/`None`), so any existing JS/WASM test calling `preview_body(ir, key, cb)` continues to compile and run exact B-rep without change.
- **I3 → I4 contract:** `CadScene` struct fields remain unchanged (`exact: bool`, `result: CadResult`, `mechanical: Option<MechanicalAssembly>`, `prepared: PreparedCaseAssemblyIR`), so I3 and I4 compile independently with zero stubs.

---

## 4. Per-Lane Acceptance Tests & Verification

Follow `CODING_STANDARDS.md`: native-first `#[test]`s, table-driven where ≥ 3 cases, no wall-clock timing assertions in unit tests, one owner per invariant.

### Lane I1 — Unit & Integration Tests (`cargo nextest run -p boardstudio-contracts -p boardstudio-core-mechanical -p boardstudio-web-host -p boardstudio-web-case`)
1. **Exactness equivalence oracle (`contracts/rust/src/support_owner.rs`):** Compare sweep-and-prune + `f64` error-bounded fast path against brute-force `BigRational` oracle across: 80-hole plate grid, touching AABBs, single-vertex touch, collinear backtracking, `1e200` extreme coordinates, `1e-8` slivers, and `regular_test_ring(1025)` — asserting identical `Ok`/`Err` and exact normalized vertices.
2. **Per-author gasket resolve count (`core/crates/mechanical/src/mechanical/inputs/tests.rs`):** Split board with 6 linked gasket supports from 1 author resolves the author assembly **once** (not 6×) and produces identical reflected placements & `fit_error`s.
3. **Host cache hit & invalidation (`web/crates/host/src/captured_case.rs`):** `effective_inputs_cached` hits on identical `(Weak<ProjectDoc>, token, scope)` and misses on revision/scope/doc change; `try_resolved_mechanical_cached` returns `None` cold and `Some` after warm resolve.
4. **Settings hook stability (`web/crates/case/src/mechanical_settings/tests.rs`):** Transitioning `hole_loaded: false -> true` does not re-trigger `resolve_accepted_mechanical_settings`.

### Lane I2 — CAD Core & WASM Tests (`cargo nextest run --manifest-path cad/Cargo.toml -p boardstudio-cad -p boardstudio-cad-wasm` + `cargo check -p boardstudio-web-worker-host --target wasm32-unknown-unknown`)
1. **Eligibility matrix (`cad/core/src/layered/tests.rs`):** Table-driven test asserting `is_pure_flat_sheet` returns `true` for `plate-foam`, `bottom-foam`, flat gasket pads, and simple unmounted `Plate`, and `false` for `Tray`, `Lid`, `ClipPlane`, `CrossBore`, blind seats, `mounts`, `openings`, `cavities`, `gaskets`, and `pcb_source`.
2. **Geometric equivalence vs exact B-rep (`cad/core/src/layered/tests.rs`):** For a multi-hole plate and non-identity `Pose3` gasket pad, `preview_flat_sheet_mesh` produces a closed, outward-oriented manifold mesh whose bounding box, signed volume, and cap Z elevations match `mesh_profile(&build_case(ir))` within `1e-4 mm`.
3. **Cache upgrade & export isolation (`cad/wasm/src/model/generated/tests.rs`):** Calling `preview_body_data_fast` populates `CachedBody` with `model: None` and returns valid mesh; a subsequent `export_cached_assembly` / `export_stl_body_data` / `analyze_generated_body` on the same key upgrades to exact `ExactModel` and emits valid STEP/STL/analysis identical to a cold build.

### Lane I3 — Runtime & Presentation Tests (`cargo nextest run -p boardstudio-web-runtime -p boardstudio-web-case`)
1. **Model-worker isolation (`web/crates/runtime/src/runtime/case_reliability_tests.rs`):** Inject distinct mock `model_worker` and `case_preview_pool`; verify `read_step_model` and `query_collision_subjects` dispatch ONLY to `model_worker` while `generate_current` dispatches ONLY to `case_preview_pool`, and `scope_changed` / `close_all` closes every worker in both slots.
2. **Parallel body batching & deterministic ordering (`web/crates/runtime/src/runtime/exports.rs`):** Inject a 3-worker mock pool; verify a multi-body assembly (`bottom`, `top-case`, `plate`, `plate-foam`, `bottom-foam`) dispatches `bottom` and `top-case` to distinct slots concurrently, preserves exact original body ordering in `CadScene.result.bodies`, and broadcasts `cancel` to all pool workers on `cancel_generation_job`.
3. **Single-worker fault isolation:** A transport error on one pool worker closes only that worker, fails the job cleanly, and leaves sibling workers usable.
4. **Debounce policy (`web/crates/runtime/src/case_generation_lifecycle.rs` + `web/crates/case/src/cad_presentation.rs`):** First-entry returns `0 ms`; same-scope subsequent edit returns `175 ms`; rapid edit superseding an active or pending job cancels the prior job and triggers only 1 final dispatch; manual "Update preview" ignores debounce.

### Lane I4 — Draft Preview & Viewport Tests (`cargo nextest run -p boardstudio-web-ui-shared -p boardstudio-web-case`)
1. **Triangulator & sloped-wedge math (`web/crates/ui-shared/src/viewport_3d/live_preview.rs`):** Table-driven tests covering convex, concave (L-shaped/split-thumb), CW-wound, and degenerate rings; verify outward normals, finite `f32` outputs, and exact `sloped_prism_mesh` Z coordinates matching `sculpting.rs`'s `ClipPlane` equation.
2. **Draft `CadScene` contract (`web/crates/case/src/case_draft_preview.rs`):** Generated draft scene for Tray, Gasket, and 7° tilted TwoPiece assemblies has `exact == false`, non-empty finite `CadBodyMesh`es for every configured body, preserves `explosion_group`, and reflects foam toggle off (omits foam body) and tilt change (bottom vertices slope).
3. **Exact isolation (`web/crates/case/src/case_viewport.rs`):** When displaying a draft scene (`exact: false`), `project_handles` yields empty handles, `CaseCollisionChecks` does not receive the draft scene, `runtime.cad_scene()` remains untouched (Undo rebind stays intact), and arrival of a current exact `CadScene` swaps `displayed_scene` immediately.

---

## 5. Merge Sequence & End-to-End Browser Verification

1. **Per-lane targeted checks** (in each delegate worktree): run only the lane's `cargo nextest` / `cargo check` commands above (never full `check.py` inside parallel worktrees to avoid starving `~/.cache/tmp/boardstudio-build.lock`). Format any modified `cad/` files surgically with `rustfmt <files>`.
2. **Coordinator merge & hygiene:** Merge I1 → I2 → I3 → I4, apply the 1-line `effective_inputs_cached` hookup in `case_generation_lifecycle.rs`, `git worktree remove` each merged worktree, and run `python3 scripts/check.py repo tooling` then `python3 scripts/check.py quick`.
3. **Packaged browser verification** (using `browser_tools.WebDriverSession` / `agent-browser` against the staged build under `flock ~/.cache/tmp/boardstudio-build.lock` + isolated `TMPDIR`):
   - **Cold Case tab switch (Split 42 wireless gasket board):** Measure click-to-first-paint (< 50 ms frame budget; no multi-second long task) and verify Case CAD completes in parallel with bundled STEP model decoding.
   - **Rapid settings edits:** Rapidly step `Typing angle` (`0° → 5° → 6° → 7°`), toggle `Plate foam` off/on, and nudge `Wall thickness` 5× within 400 ms:
     - Draft 3D preview reflects the sloped bottom / foam removal / thicker wall within 1 frame (< 16 ms) while camera orbit stays stationary.
     - Debounce coalesces the 5 nudges into **1** exact CAD worker build (`CadOperation::Preview` dispatched once after 175 ms quiet window).
     - Exact scene swaps in seamlessly with 1 final `dataset.sceneSubmissions` increment; handles reappear only after `scene.exact == true`.
   - **Wave H + collision + export non-regression:** Run `python3 scripts/run-drag-browser.py`, verify Case gasket/mount live drag still holds `dataset.sceneSubmissions` flat during drag, run an explicit "Check collisions" (verifying qualified `OwnedAnalysis` works on the dedicated `model_worker`), and trigger a JLC3DP STL + JLCCNC STEP export (verifying exact B-rep output is byte-valid and unaffected by the preview flat-sheet fast path).
4. **Final release & size gate:** Run `python3 scripts/check.py` (including `release` `.wasm` size check and `wasm32-unknown-unknown` `cargo tree` feature unification check).

---

## 6. Risks & Mitigations

| Risk | Likelihood | Mitigation |
|---|---|---|
| `f64` error bound in `support_owner.rs` mishandles subnormals or near-collinear coordinates (`1e-300`, `1e200`) | Low | Guard fast path with `det.is_finite() && err.is_finite() && det.abs() > err && det.abs() > f64::MIN_POSITIVE * 16.0`, falling back to exact `BigRational`; pin with randomized + extreme-value oracle tests. |
| Fast flat-sheet preview mesh leaks into `ExportStep`, `ExportStl`, or `AnalyzeGeneratedBody` | Medium if unguarded | Store `model: Option<Rc<ExactModel>>` in `CachedBody`; ONLY `CadOperation::Preview` passes `allow_fast_sheet = Some(true)`; every export/analysis path requires `model.is_some()` and upgrades via `build_case(ir)` on `None`. |
| Qualified collision loses vendor STEP evidence after moving `read_step_model` off `cad_worker` | High if split naively | Co-locate `ReadStep`, `AnalyzeGeneratedBody`, and `CollisionQuery` on the single `model_worker` slot so `WorkerQueue.evidence` stays intact and warm; keep `case_preview_pool` strictly for `CadOperation::Preview`. |
| Parallel CAD pool multiplies WASM memory or leaks workers on rapid project/board switches | Medium | Cap pool at `min(3, hardwareConcurrency - 1)` (lazy spawn up to `min(pool_cap, batches.len())`); terminate every worker in `case_preview_pool` and `model_worker` on `scope_changed` and `close_all`. |
| Draft `CadScene` (`exact: false`) accidentally enables handles, triggers collisions, or clobbers Undo exact rebind | Medium | Keep `draft_scene` local to `CaseViewport` (never write to `runtime.previews.cad_scene`); pass only `exact_scene` to `CaseViewerSource.handle_source` and `CaseCollisionChecks`; keep `exact: false` strictly enforced. |
| Deferred cold `resolve_accepted_mechanical_settings` breaks synchronous native Dioxus tests | Medium | Defer by 1 frame only under `#[cfg(target_arch = "wasm32")]` when `try_resolved_mechanical_cached` misses; keep native target synchronous. |
