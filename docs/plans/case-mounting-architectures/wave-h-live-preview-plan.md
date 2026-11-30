# Wave H: Live Interactive Case Preview & Real-Time Interference Highlighting

**Status:** Execution-ready design plan (no code in this wave definition)
**Depends on:** Waves A–E in [plan.md](plan.md) landed (framed compilers, `BoardStudio:GasketTab`, floating-PCB gasket, Case presets). Wave H changes only *interaction feedback*; it must not change any compiled geometry, Z datum, or `Finding` semantics from Waves A–D.
**Deliverable:** Dragging a case-coupled item feels instant in 3D and shows interference *while dragging*, then settles to the existing exact CAD on release.

## 0. Goal and non-goals

When the user drags **gasket supports/tabs, closure mounts, tray standoffs (suspension mounts), ports, batteries, or components**, BoardStudio shows:

1. **60 fps live preview** — the dragged item (plus its mirrored pair and lightweight proxy geometry) follows the pointer via GPU transform overrides, with no WASM CSG re-mesh per pointer move. On pointer release the existing exact CAD path settles automatically.
2. **Real-time interference highlighting** — red (collision) / amber (clearance shortfall) highlight in the viewport plus a concise deficit callout (e.g. `-0.8 mm vs SW12 socket`) whenever the dragged item hits switches, hotswap sockets, MCU/displays, battery, case walls/corners, or sibling mounts/tabs.

**Non-goals for Wave H:** real-time full-CSG boolean re-meshing during drag; a second renderer; a new Case 2D stage (Case is 3D-only today — see §4.3); new mounting geometry; changing what commits or what blocks generation. The post-commit compiler (`CoreEngine::resolve_mechanical` + `motion::validate_final` + `Finding` diagnostics) stays the single source of truth.

**Success criteria (all must hold):**

- Per-move work stays under **8 ms** on the reference board (Split 42, ~42 switches/half) excluding GPU rasterisation; no `resolve_mechanical`, `prepare_case`, or CAD-worker call on the Move path.
- `dataset.sceneSubmissions` (renderer `setScene` count) does **not** increase during a drag; exactly one canonical `setScene` hands off after commit (the invariant `run-drag-browser.py::drag_canonical_3d` already proves for Layout).
- A gasket dragged onto a hotswap socket and a mount dragged into a wall/MCU both show red + named blocker + deficit *before* pointer-up, and clear when dragged away.
- Cancel (Esc / pointer-cancel / context loss) restores the accepted scene with no revision, no CAD job, and no leaked highlight.
- Existing gates stay green: `deny(clippy::unwrap_used, clippy::expect_used)` in `core/crates/*` + `web/crates/runtime`, zero new `Closure::wrap`/`.forget()` in UI, `ui-shared::viewport_3d` remains downward-only.

## 1. Current state (evidence)

### 1.1 Layout already solved this — reuse it, do not fork it

| Mechanism | Where | Contract Wave H reuses |
|---|---|---|
| `EditPhase::{Preview, Commit}` on `EditCommand` | `core/crates/model/src/model/document.rs` | Preview never revises the accepted document; one Commit per gesture (see outline drag in `web/crates/layout/src/outline/overlays.rs`). |
| `build_live_preview_buffers` + `rigid_2d_delta_matrix` + `is_pose_only_board_compatible` | `web/crates/ui-shared/src/viewport_3d/live_preview.rs` | Pose the *retained canonical* scene with per-object rigid overrides iff the target differs only by poses; else fall back. `LIVE_POSE_EPSILON` culls no-ops. |
| `LivePreviewBuffers { ids, matrices, board_outline }` → `Renderer::setLivePreview` | `web/crates/host/src/renderer_host/{mod,web,inert}.rs`, `renderer/src/wasm.rs` (`set_live_preview`) | One frame = id list + 16 column-major `f32` per id (+ optional `TransientBoardOutline`). No mesh rebuild, deliberately skips `apply_state`/section scan, hides shadows during the gesture, `null`/`setScene`/`resetView` clears. Picks follow the live pose (`renderer/src/wasm/live_preview_tests.rs`). |
| Retained canonical scene + cache | `web/crates/ui-shared/src/viewport_3d/assembly_viewer.rs` (`RetainedCanonicalScene`, `LivePreviewCache`) | Keep the uploaded scene for the whole gesture (even if a prepare finishes mid-drag); swap once on handoff. Picks during retention resolve via the retained baseline. |
| Typed mesh transport | `SceneMeshBuffers` (`Rc<[f32]>` → `Float32Array`) | Never `serde_json::Value` number arrays for geometry (CODING_STANDARDS). |

### 1.2 Case today: handle moves, bodies wait for CAD, fit is post-hoc

- Handles: `case_handles::project_handles` emits gasket handles (edit group 0, "Edit gaskets") and suspension/closure mount handles (group 1, "Edit mounts") only for an exact, revision-current `CadScene`. Pointer flow is shared: `ViewportInteraction` picks a handle (`pick_at_client`), unprojects moves onto its Z plane (`point_on_plane_at_client`), and emits `HandleGesturePhase::{Start, Move, End, Cancel}`.
- Draft math is already synchronous and cheap: `case_gesture_math::move_gasket_support` (project onto `MechanicalGasketTrack`, mirror the linked pair) and `move_case_mount` (inside `outer`, clear of `holes`/openings, clear of peer mounts by `radius + 0.5`). On Move, `case_viewport/gesture.rs` only repositions the *handle overlay* and sets guidance text — gaskets literally say *"Release to place; fit is checked after placement."*
- Body feedback is a **full CAD round-trip per (debounced) move**: `case_gesture_preview_document` clones the document, `Runtime::update_case_gesture_preview` sleeps 45 ms to coalesce, then `prepare_captured_case` (full `resolve_mechanical_cached` + `CoreEngine::prepare_case`) plus a CAD-worker `Preview` job, published through the generation-guarded `CaseGesturePreviewState` and swapped in as `displayed_scene`. Correct, but it cannot run at pointer rate and is gated by the "Live preview" toggle.
- Interference today is either post-commit (`MechanicalGasketSupport.fit_error` → `Finding` + `generation_blocked`, component/floor/battery/plate checks in `mechanical.rs`) or a manual, async mesh-pair button (`case_collision.rs` → `Runtime::check_collisions`). Nothing evaluates switches/sockets/MCU/battery/walls *during* a Case drag. `move_case_mount` knows only outer/holes/peers; gasket projection knows only its track.

### 1.3 The fast check already exists — it is just locked inside the compiler

- `core/crates/mechanical/src/mechanical/keepouts.rs`: `KeepoutMap::from_configuration` + `add_part` build board-space occupancy once per resolve — `KeepoutKind::{SwitchCutout, SwitchHousing, HotswapSocket, KeycapEnvelope, Stabilizer, ComponentBody, ModuleVolume, BatteryAndCable, PortAccessCorridor, ExistingHardware}`, each with an XY polygon (or circle fast path), cached bounds, and a Z range. Queries `clear_circle_in_z_range`, `clear_polygon_in_z_range`, `overlaps_in_z_range`, and `edge_distance` are bounds-rejected 2D+Z tests — exactly the per-frame primitive Wave H needs. Today `KeepoutMap`/`Keepout` are `pub(super)` and built only inside `MechanicalResolver::prepare_placement`.
- `placement.rs::MountSearch` shows the intended query shape (material contours + `KeepoutMap` + clearance + Z span, with the tray-standoff two-radius split at `pcb_bottom`). `gasket/internal.rs` adds `remaining_wall(pocket, outer)`, `candidates`/`edge_candidate` on `base_rings`, and containment against `outer`.
- `gasket/internal/motion.rs::validate_final` is the *exact* check (boolean-overlay bands over finalized `BodyOp` sections, travel-swept moving bodies). It is far too heavy per frame and stays commit-only; Wave H's evaluator is its cheap, advisory 2D+Z projection (§3.5 parity rule).

## 2. Architecture & latency budget (< 8 ms/frame)

### 2.1 Principle: one renderer, one live channel, Case supplies data

Wave H extends the existing `viewport_3d` live channel; it does not add a Case renderer, a second canvas, or a parallel scene graph.

```text
pointermove (ViewportInteraction, existing)
  -> HandleGesturePhase::Move { point on handle Z plane }
  -> CaseGestureDraft::move_to          (existing pure math, unchanged)
  -> evaluate_drag(snapshot, target)     (NEW, core, sync, §3)  -> Vec<LiveInterference>
  -> build_case_live_frame(draft, hits)  (NEW, case crate)      -> LivePreviewBuffers + highlights + proxies
  -> host.set_live_preview(frame)        (existing transport)   -> Renderer::setLivePreview (GPU poses only)
  -> guidance text + projected callout   (worst hit only, §4)
pointerup
  -> retire draft, clear live preview (null), submit ONE patch  (existing End path)
  -> Runtime::commit (sync) -> new AcceptedSnapshot
  -> exact CAD (existing AutomaticCaseGeneration / prepare_captured_case + worker)
  -> single canonical setScene handoff; retained exact scene held until first new frame
```

Dependency direction is preserved: generic transport (buffers, highlight DTO, proxy tessellation helpers) lives in `host::renderer_host` / `ui-shared::viewport_3d`; `web/crates/case` maps drafts + `LiveInterference` into that transport through the existing `Viewport3D` props. `ui-shared` never imports `case` types (handles already cross as geometry-only `ViewportHandle`; live data crosses the same way).

### 2.2 Per-frame budget

| Stage | Budget | Why it fits |
|---|---|---|
| Unproject + draft `move_to` | < 0.2 ms | Existing plane unproject; track projection / mount constraint over ≤ 64 supports/mounts. |
| Interference evaluation | < 2 ms | Linear scan of cached keepouts (hundreds) with bounds reject + circle fast path; wall distance over `outer`/`base_rings`; siblings ≤ 64. No boolean overlay, no allocation beyond the capped result vec (§3.4). |
| Frame build (matrices, proxy pose, highlights) | < 0.5 ms | ≤ ~6 posed ids (dragged + pair + proxies); reuse `rigid_2d_delta_matrix`; proxy meshes tessellated once at Start. |
| `setLivePreview` upload | < 1 ms | Ids + `f32` matrices + highlight ids only; no mesh bytes after Start. |
| Dioxus work | ~0 | Move path writes only the canvas-scoped live signal + guidance string; no inspector/dock re-render, no `store.camera` read at workspace root (CODING_STANDARDS camera-isolation rule). |
| **Total (excl. GPU raster)** | **< 4 ms typical, < 8 ms worst** | Leaves > 8 ms of the 16.7 ms frame for render/compositing. |

Rules that protect the budget:

- **Coalesce to animation frame.** Keep only the latest Move sample; if a frame is already queued, overwrite its point (the gesture-preview owner pattern, minus the 45 ms sleep — that sleep exists to throttle CAD and must not throttle GPU poses).
- **Cull no-ops.** Skip `set_live_preview` when the dragged pose moved ≤ `1e-6` (mirror `LIVE_POSE_EPSILON`) and the hit set is unchanged.
- **Cache at Start, never rebuild on Move.** The clearance snapshot (§3.2), proxy meshes, handle Z, and sibling lists are captured once in `start_drag`; Move allocates no contours and clones no document. In particular, `case_gesture_preview_document` (full document clone) leaves the Move path entirely.
- **Measure, don't assert.** Lane H3 adds a dev-only frame counter (Move → `setLivePreview` duration, p95) surfaced to the browser test (§5.4); the 8 ms gate is checked there, not by wall-clock unit tests (forbidden by test standards).

### 2.3 Preview vs Commit contract

- **Preview (Start/Move):** accepted snapshot untouched. State lives in `CaseDrag { draft, preview }` (`Drag<CaseGestureDraft, _>`) plus the new live-frame signal. This matches Layout's `display_preview` discipline and the `EditPhase::Preview` meaning: renderable, discardable, revision-free. Do **not** emit an `EditCommand` per move for Case — Case edits already commit as `MechanicalSettingsPatch` on End; Preview here is presentation-only.
- **Commit (End):** unchanged — `retire_drag`, clear handle preview, submit exactly one `SetGasketSupportPlacement` / `SetMountPosition` patch via `MechanicalSettingsState::submit_patch` (synchronous `Runtime::commit`; no `PendingSettlement`/generation ceremony per CODING_STANDARDS). Equality checks (`supports_equal_positions`, mount epsilon) still turn a no-move release into a no-op.
- **Cancel (Esc, pointer-cancel, lost capture, WebGL context loss, scope/token/revision change):** `retire_drag` + `setLivePreview(null)` + drop proxies/highlights. The existing identity guards (`scene.exact`, scope/token/revision equality in `handle_case_gesture`; `cancel_superseded_pointer` in `viewport_3d`) remain the admission check — a stale frame must be impossible, not merely unlikely.

### 2.4 CAD handoff, cancellation, and the fate of provisional CAD

- **During drag:** the fast path never starts a CAD job. The existing provisional path (`update_case_gesture_preview`, 45 ms coalesce + worker `Preview`) is **demoted to fallback only**: it runs solely when the pose-only gate (§2.5) fails or the retained exact scene is unavailable, and its result may replace proxies only between gestures, never mid-frame. Once browser verification (§5.4) passes on the fast path, delete the per-move provisional dispatch from `gesture.rs` in the same wave (cutover rule: no dual paths). Keep `CaseGesturePreviewState` itself only if the fallback still needs its owner guard; otherwise delete it with its tests.
- **On End:** cancel any in-flight gesture-preview job (`workers.cancel_case_job`, owner-checked `take_if` as today), clear the live frame, then let the normal exact pipeline run: `AutomaticCaseGeneration::observe` (once per owner) → `prepare_captured_case` → CAD worker. The retained exact `CadScene` + last live pose stay on screen until the new exact scene's first frame is submitted, then swap with one `setScene` — the Layout "hold then handoff" behaviour the drag probe already asserts. Never blank to the pre-drag pose between release and exact-ready: if exact generation blocks/fails, keep showing the last exact scene and surface the existing generation status/`Finding` text; the committed pose is still saved.
- **Rebind shortcut preserved:** if Undo/redo returns to identical physical inputs, `physical_case_fingerprint` rebind (`current_cad_scene`) still avoids regeneration; live frames key off `(scope, token, revision)` so a rebound scene needs no special case.
- **Rapid re-drag:** a new Start while exact CAD from the previous commit is still running captures its snapshot from the *accepted* (already-committed) document/assembly, not the pending meshes; proxies pose over the retained scene until handoff, exactly like Layout's retained canonical scene surviving a mid-drag prepare.

### 2.5 Pose-only gate (when the fast path is legal)

Add `is_case_pose_only_compatible` beside the Case gesture code, mirroring `is_pose_only_board_compatible`: same scope/token/revision, same `MechanicalAssembly` (supports, tracks, mounts, stack, part descriptors), same contours, and the draft differs from accepted only in the dragged target's anchor/position (plus its linked mirror pair). If false (e.g. settings changed mid-gesture, scene superseded, support added/removed), fall back to today's behaviour — handle overlay + debounced provisional CAD — and set guidance to say live fit is unavailable. The fallback must be *visible* in status text; silently showing stale bodies as if live is a defect (§6).

## 3. Fast synchronous interference evaluator (`core/crates/mechanical`)

### 3.1 Placement and shape

New public module `core/crates/mechanical/src/mechanical/live_interference.rs`, re-exported from `mechanical.rs` alongside `MechanicalInputs`/`effective_inputs`. Pure, synchronous, no I/O, no WASM types; must compile under `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`. It reuses — never reimplements — the keepout construction in `keepouts.rs`, the wall/containment helpers in `gasket/internal.rs`, and the mount-radius/Z rules in `placement.rs`.

The evaluator covers all six dragged kinds from day one, even though Case handles exist only for gaskets/mounts today (§4.4): Layout-originated component/port/battery moves feed the same API, so no second evaluator is ever needed.

### 3.2 Snapshot built once per accepted revision

```rust
// mechanical/live_interference.rs

/// Cached, immutable clearance context for one accepted (scope, revision).
/// Built once at gesture Start (or first hover) and reused for every frame.
pub struct LiveClearanceSnapshot { /* opaque: keepouts + rings + siblings + datums */ }

/// Build from the same effective inputs the compiler resolves.
/// Internally: KeepoutMap::from_configuration + add_part per board part
/// + component/module volumes + battery + openings — the exact sequence in
/// MechanicalResolver::prepare_placement, factored into a shared helper so
/// compiler and evaluator can never drift (CODING_STANDARDS: reuse the helper).
pub fn build_live_snapshot(
    document: &ProjectDoc,
    inputs: &MechanicalInputs,   // from effective_inputs(..)
    assembly: &MechanicalAssembly,
) -> LiveClearanceSnapshot;
```

Snapshot contents (all already computed by a resolve; the snapshot only *retains* them):

- `keepouts`: every `Keepout { owner, kind, points, z_range, bounds, circle }` — switches (`SwitchHousing`), sockets (`HotswapSocket`), MCU/displays/components (`ComponentBody`, `ModuleVolume`), stabilizers, battery (`BatteryAndCable`), port corridors (`PortAccessCorridor`), existing hardware. Requires widening `Keepout`/`KeepoutMap` from `pub(super)` to `pub(crate)` (or a `pub` read-only view) — visibility change only, no logic copy.
- `base_rings`: accepted PCB contours (`inputs.board_contours`); `outer`: expanded outer shell contours (the `expanded_outline(base, clearance + wall)` ring the gasket compiler already derives; for non-gasket styles, the prepared bottom/top body `outer` rings from `CadScene.prepared`). Plus interior `holes`/openings already used by `MountMoveConstraints`.
- Siblings: all `MechanicalGasketSupport`s (with tracks), suspension + closure `Mount`s, battery placement, and per-target self-ids to ignore (dragged item + its mirror pair + its own keepout entries, e.g. a dragged component must not collide with itself).
- Datums: `EnclosureDatums` (pcb/plate ranges), `config.clearance`, gasket travel/tolerance (for the swept-Z widening in §3.4), and the warn threshold (default: required clearance, i.e. amber when gap < required but > 0).

Host caching: `web/crates/host` caches the snapshot exactly like `resolved_mechanical_cached` — keyed by (`Weak<ProjectDoc>` identity, token, session epoch, doc/scene revision, scope), bounded (4 entries), so repeated gestures on one revision are free and a stale snapshot is structurally impossible. The Case crate never calls `effective_inputs`/`resolve_mechanical` on Move; it receives an `Rc<LiveClearanceSnapshot>` captured at Start.

### 3.3 Per-frame API

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveBlockerKind {
    Switch,          // SwitchHousing / SwitchCutout
    HotswapSocket,
    Component,       // MCU, display, any ComponentBody / ModuleVolume
    Stabilizer,
    Battery,
    Port,            // PortAccessCorridor / opening
    CaseWall,        // outer wall, corner radius zone, cavity wall
    SiblingMount,    // suspension / closure / tray standoff
    SiblingGasket,   // gasket support or PCB/plate tab
    KeycapEnvelope,  // only for targets reaching the plate-top band
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkerPose {
    pub at: Vec2,
    pub z: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LiveInterference {
    pub target_id: String,   // dragged support/mount/part id
    pub blocker_id: String,  // keepout owner / sibling id / "case-wall" / body id
    pub kind: LiveBlockerKind,
    /// > 0: overlap / shortfall depth in mm (red). <= 0 with `near == true`:
    /// inside required clearance but not yet touching (amber); magnitude is
    /// the remaining gap. Callers display `-{deficit:.1} mm` for red hits.
    pub deficit_mm: f64,
    pub near: bool,
    /// World XY of the closest-approach midpoint + mid-Z of the overlapping
    /// band — where the viewport draws the marker/callout anchor.
    pub marker_pose: MarkerPose, // { at: Vec2, z: f64 }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DragTarget {
    GasketSupport { support: MechanicalGasketSupport },        // pending (draft) pose
    GasketTab { tab_id: String, outline: Vec<Vec2>, z: (f64, f64) }, // PCB or plate tab solid
    Mount { mount: Mount, collection: MechanicalMountCollection },   // closure + tray standoff
    Port { opening_id: String, points: Vec<Vec2>, z: (f64, f64) },
    Battery { battery: MechanicalBattery },
    Component { part_id: String, footprint: Vec<Vec2>, z: (f64, f64) },
}

/// Evaluate one dragged target against the snapshot. Sorted worst-first,
/// capped at `MAX_LIVE_HITS` (8). Empty vec == clear (green/no highlight).
pub fn evaluate_drag(
    snapshot: &LiveClearanceSnapshot,
    target: &DragTarget,
) -> Vec<LiveInterference>;
```

Each `DragTarget` variant first lowers to a common `(footprint: &[Vec2], circle: Option<(Vec2, f64)>, z_band, required_clearance, ignore: &[String])`:

- **GasketSupport:** oriented rect from `at ± tangent*length/2 + normal*[pad_inner, pad_inner + width]` — the compiled pad spans `[pad_inner, pad_inner + width]` outward along `normal` from the board-edge anchor `at` (`gasket_pad_footprint`, shared with the gasket compiler), never centred on `at`. Z bands: the lower pad `z .. z+thickness` already on the support plus the upper pad band when the style seats one (`LiveClearanceSnapshot::gasket_pad_upper_z`), both widened by travel in §3.4. Ignores itself + linked pair.
- **Mount / tray standoff:** circle at `mount.at` with `placement`-consistent radius (`boss_diameter` else `hole_diameter`, `/2`); Z band = boss span below its suspension top (reuse `KeepoutMap::add_mount_below` logic via a shared `mount_z_band` helper). Tray standoffs additionally test the smaller driver-access radius above `pcb_bottom` (the `MountSearch::upper_clearance` split) and report head/driver hits as `Component`/`Switch` with the same deficit math.
- **GasketTab / Port / Component:** caller-supplied polygon + explicit Z band (component band from `keepouts::component_band` + profile volumes; port band swept by gasket travel when on a floating carrier, mirroring `ports.rs`).
- **Battery:** `part_geometry::battery_keepout(battery, clearance)` rect + under-PCB Z band, as in `placement::battery`.

### 3.4 Checks, deficit math, and cost

For the lowered footprint, run four check groups; every group first requires Z-band overlap (`Keepout::intersects_z_range` semantics, `1e-6` epsilon) so e.g. a plate-band tab never flags an under-PCB socket it passes *above*:

1. **Keepouts** (`snapshot.keepouts`, skipping `ignore` owners): bounds reject → circle fast path (`distance >= r1 + r2 + clearance` clears) → polygon `overlaps` / containment. Deficit: circle-vs-circle `(r1 + r2 + clearance) - distance`; polygon case `clearance - signed_gap` where `signed_gap` is `edge_distance` when disjoint and `-min_edge_distance_to_boundary` when overlapping (documented approximation — exact penetration depth needs boolean overlay and is deferred, §6). `marker_pose.at` = midpoint of the closest point pair (centroid clamp fallback); `z` = mid of the Z overlap.
2. **Walls & corners** (`outer` + `base_rings` + holes): footprint must stay inside `outer` with `edge_distance >= required_wall` (mount: boss radius + radial wall via `placement::radial_wall`; gasket/tab: `remaining_wall`-equivalent against `outer`); holes/openings use the inverse test from `move_case_mount`. Corner hits fall out naturally — `edge_distance` to the tessellated corner arc is the deficit — no special corner code.
3. **Siblings:** mounts vs mounts (circle spacing `r1 + r2 + 0.5`, matching `move_case_mount`), supports vs supports (along-track anchor spacing: rects on shared/nearby tracks must keep `TAB_MARGIN`-equivalent end gaps; cross-track falls back to rect overlap), tabs vs mounts/supports (polygon-vs-circle/rect). The dragged item's mirror pair is evaluated as a second target in the same call frame and its hits are returned with the pair's `target_id` so both halves highlight.
4. **Gasket travel widening (gasket targets only):** expand the target Z band by `[-downward_travel - tolerance, +upward_travel + tolerance]` (from `GasketCompressionSpec` when present, else `gasket_travel` + settings tolerance — the same values `motion.rs::Travel::sweep` uses) *without* sweeping XY. This catches "fits at rest, hits at full flex" live, at zero extra geometry cost.

Cost is `O(keepouts + wall_vertices + siblings)` with early bounds/Z rejection; no `overlay`, no outline offsetting, no hashing per frame. Results are sorted by `deficit_mm` descending and truncated to 8 — the UI only ever renders the worst hit's callout plus tints (§4), so more precision is wasted work.

### 3.5 Parity rule (live is advisory, commit is truth)

- The evaluator may **warn** (amber) more eagerly than the compiler, but a **red** hit must correspond to a condition the full compiler would also flag (`Finding`, `fit_error`, or `generation_blocked`) for the same pose — enforced by a cross-check test (§5.1) that runs both paths over a pose sweep and asserts no red-without-finding (amber-without-finding is allowed and expected).
- Hard motion limits stay where they are: track projection (gaskets cannot leave their track) and mount outer/hole/peer rejection in `move_case_mount` still clamp the draft. Everything the *evaluator* finds is highlight-only: the item follows the pointer into a red pose, releasing there still commits the pose and the compiler emits its normal `Finding` (identical to today's `fit_error` flow). Blocking release on an approximate check would strand users on false positives; the plan explicitly rejects that.
- Non-finite or degenerate inputs (NaN point, zero-length track, empty footprint) return no hits and no motion — matching `move_case_mount`'s existing finite guards. Never panic across the WASM boundary.

## 4. Viewport: GPU proxies, highlights, and callouts

### 4.1 Transport extension (generic, downward)

Extend the existing live packet minimally — same `setLivePreview` entry point, same clear semantics:

```rust
// web/crates/host/src/renderer_host/mod.rs
pub struct LivePreviewBuffers {
    pub ids: Vec<String>,        // existing: rigid-pose overrides
    pub matrices: Vec<f32>,      // existing: 16 per id
    pub board_outline: Option<TransientBoardOutline>, // existing (Layout)
    pub highlights: Vec<LiveHighlight>,               // NEW
    pub proxies: Vec<LiveProxy>,                      // NEW (Start-frame only; see below)
}
pub struct LiveHighlight { pub id: String, pub severity: HighlightSeverity } // Red | Amber
pub struct LiveProxy { pub id: String, pub mesh: SceneMeshEntry } // posed thereafter via ids/matrices
```

- **Highlights** tint retained render objects by id (dragged proxy + each blocker body/part) without touching meshes: renderer stores a per-object tint override applied at draw time, cleared by `null`/`setScene`/`resetView` exactly like poses. Tint uses theme tokens (`--destructive` red, `--warning` amber) resolved host-side to RGBA so `scripts/check-theme-contrast.py` stays authoritative; never hard-code hex in Rust.
- **Proxies** are transient render objects uploaded once (first frame of a gesture, via the same `SceneMeshBuffers`/`Float32Array` fast path as scene meshes) and posed every later frame through `ids`/`matrices` — identical lifecycle to `transient_board`. Renderer must reject non-finite proxy vertices/matrices atomically (keep last good frame), mirroring the existing outline validation in `set_live_preview`.
- The inert (non-web) host stubs both fields as no-ops/errors consistently with today's `set_live_preview` stub, so native tests and headless builds keep compiling.
- No new DOM listeners: pointer handling stays in `ViewportInteraction` (Dioxus handlers); any window-level pointerup/Escape safety net, if needed, goes through `ui_shared::DomEventListener` RAII. Zero `Closure::wrap`/`.forget()` additions — this is a hard review gate.

### 4.2 What moves: rigid override vs proxy

| Dragged kind | Live representation | Why |
|---|---|---|
| Component with delivered STEP/model (Layout drag) | Rigid override of retained objects (existing Layout path) | Mesh already exists 1:1; Wave H only adds highlights. |
| Gasket support | **Proxy pair**: oriented boxes (`length × width × thickness`) at upper/lower pad seats, posed from draft `at/tangent/normal` | Pads are fused into shell CSG (`SupportPrism`/foam bodies); there is no per-support mesh to pose. The stale exact pads stay visible but dimmed via highlight-neutral state; proxies carry the colour. |
| PCB/plate gasket tab | **Proxy**: tab polygon extruded over its Z band (+ pad rects) | Tab is part of PCB/plate contour, not a separate body. |
| Closure / suspension mount, tray standoff | **Proxy**: boss cylinder (32-gon, matching `regular_polygon(.., 32)`) + hole ring line loop at mount Z | Bosses are CSG features of bottom/plate bodies. |
| Port opening | **Proxy**: opening polygon extruded through wall band (+ plug corridor wire box when in snapshot) | Openings are cuts, not bodies. |
| Battery | Rigid override if a battery proxy body exists in scene, else box + cable-strip proxy | Depends on style; both paths pose identically. |

Proxy tessellation lives in `ui-shared::viewport_3d` geometry helpers (box/cylinder/extrude from `&[Vec2]` + Z band), *not* in the Case crate, so Layout/Parts can reuse it later without a sideways dependency. Case supplies only footprints, Z bands, ids (`live-proxy:gasket:<id>`, `live-proxy:mount:<collection>/<id>`, …), and per-frame matrices built with `rigid_2d_delta_matrix` (board-reference conjugation handled there, as for Layout parts). Mirrored gasket pairs pose both proxies from the single draft — the pair math already lives in `move_gasket_support`.

Picks during drag: handles remain the pick targets (renderer already prioritises handle objects and draws them depth-cleared on top); proxies are pick-transparent (excluded from `pick`) so they can never steal the gesture or change selection mid-drag. After commit, picks resolve against the new exact scene as today.

### 4.3 Highlight and callout presentation

- **3D (Case, primary):** dragged proxy + worst blocker(s) tinted red (`deficit_mm > 0`) or amber (`near`); clear = proxy in normal material with the existing handle accent. Reuse `ViewerHandle.invalid` for the handle glyph itself (already rendered) — set it from `!hits.is_empty()` instead of only from `move_to` validity, so handle, proxy, and text can never disagree.
- **Callout:** one HTML overlay anchored by projecting `marker_pose` through `Viewport3dControlBridge::project_points` (existing bridge queries; main-stage viewports only — embedded previews must not register, per bridge opt-in rule). Text is deliberately terse: `⚠ -0.8 mm · SW12 socket` (red) / `0.2 mm clear · case wall` (amber), derived from the worst hit's `kind` + humanised `blocker_id`. Update text at most once per rendered frame and hide when the anchor projects off-screen/behind camera (`visible == false`). The full hit list is *not* rendered during drag; on release, the inspector's existing `Finding` cards carry the detail.
- **Guidance line:** replace the two hard-coded strings in `gesture.rs` (`"fit is checked after placement"`, `"Placement blocked by…"`) with evaluator-driven text: clear → `"Release to place."`; amber → `"Tight: 0.2 mm to case wall — release to place."`; red → `"Overlaps SW12 socket by 0.8 mm — release to place anyway, or keep dragging."` Keep `aria-live` off during Move (screen-reader spam) and announce once on End/Cancel via the existing status region.
- **2D:** Case has no 2D stage (3D-only by design, `workspace.rs`), so Wave H builds none. The "2D" surface is Layout's `ReactiveSvgViewport`: when a component/port/battery drag originates in Layout, the same `Vec<LiveInterference>` drives a red footprint outline + deficit label in SVG (inline primitives, `<defs>`/`<use>` instancing rules apply) while the Case 3D view — if mounted — shows the §4.3 tint from the identical data. One evaluator, two projections; no duplicated clearance logic in SVG code.
- **Section/exploded views:** live poses compose *under* the existing display state (exploded offset, section plane) exactly as Layout overrides do today; the known renderer caveat (section plane re-anchors on next `setState`/`setScene`, shadows hidden mid-gesture) is accepted and documented in guidance-free silence — do not re-anchor per frame (that scan is what `setLivePreview` deliberately skips).

### 4.4 Drag origins in scope

| Origin | Wave H behaviour |
|---|---|
| Case "Edit gaskets" / "Edit mounts" handles (exists) | Full fast path: proxy + evaluator + callout. Primary deliverable. |
| Layout 2D/3D part drag (exists, `display_preview`) | Evaluator runs against the cached Case snapshot for the active board (if a mechanical configuration exists); hits render as Layout SVG/3D highlights. No Case document is cloned; if no snapshot is cached yet, build it once off the Move path (at drag Start) or skip highlighting for that gesture — never block the drag. |
| Inspector numeric fields (mount/support position typed) | No live path; commit + full compiler as today. Optionally, field blur may run one `evaluate_drag` for inline text — explicitly out of scope unless H3 finishes early. |
| Direct Case dragging of battery/port/component bodies (no handles today) | **Not** new handles in Wave H. The evaluator + proxy kinds exist so a follow-up wave can add handles without core changes (§6). Claiming these as Case-draggable in H would be run-ahead. |

## 5. Lane breakdown (disjoint ownership)

Three lanes. **H1 and H2 run in parallel** against the frozen signatures in §3.3/§4.1; **H3 integrates** and must not start until both APIs compile (stub-first commits in H1/H2 unblock H3 scaffolding, but H3 acceptance requires real implementations). No file appears in two lanes. Parallel delegates run only targeted crate checks; full `check.py` + browser gates run once on the merged result (AGENTS.md build-lock discipline: blocking `flock` on `~/.cache/tmp/boardstudio-build.lock`, shallow `TMPDIR`, one build per target).

**API freeze (before any lane writes logic):** `LiveInterference`/`DragTarget`/`evaluate_drag`/`build_live_snapshot` (§3) and `LivePreviewBuffers { highlights, proxies }` (§4.1) land as compiling stubs in H1/H2 respectively. Any signature change after freeze requires re-notifying all lanes — treat drift here as a wave-blocking defect.

### 5.1 Lane H1 — Core evaluator (`core/crates/mechanical` only)

**Owns:**
- `core/crates/mechanical/src/mechanical/live_interference.rs` *(new)* — snapshot type, `DragTarget` lowering, `evaluate_drag`, deficit/marker math.
- `core/crates/mechanical/src/mechanical/keepouts.rs` — widen `Keepout`/`KeepoutMap` visibility; extract the shared keepout-build helper from `prepare_placement` (compiler calls the helper too; zero behaviour change, pinned by existing compiler tests).
- `core/crates/mechanical/src/mechanical/placement.rs` — extract shared `mount_z_band` / radius helpers if needed (no search-behaviour change).
- `core/crates/mechanical/src/mechanical.rs` — `pub use` re-exports only.
- Tests inside the above files (table-driven, `core/tests/support` builders where applicable).

**Must not touch:** any `web/`, `renderer/`, `cad/` file; `gasket/internal/motion.rs` (read-only reference for travel values).

**Acceptance:**
- Table-driven unit tests (one `#[test]` per contract, collapsed cases): clear pose → empty; switch/socket/component/battery/port/wall/corner/sibling each produce the right `kind`, `blocker_id`, and deficit sign/magnitude (circle cases exact; polygon cases within stated tolerance); Z-disjoint blocker → no hit; self/pair ignore → no hit; travel-widened band flags a rest-clear/flex-hit pose; non-finite input → empty, no panic.
- **Parity cross-check test:** sweep a gasket support and a mount across a fixture board in 1 mm steps; for every pose, `evaluate_drag` red ⇒ full `resolve_mechanical` emits a Case `Finding`/`fit_error`/`generation_blocked` for that pose (amber exempt). This test is the §3.5 contract made executable — it must fail if the evaluator invents geometry.
- `cargo test -p boardstudio-core-mechanical` (or `cargo nextest run -p …`) green; `cargo check` shows zero new warnings; no `unwrap`/`expect` outside tests.

### 5.2 Lane H2 — Renderer + host + shared viewport transport

**Owns:**
- `renderer/src/wasm.rs` + `renderer/src/wasm/live_preview_tests.rs` — highlight tint store, transient proxy objects (upload/pose/clear/pick-exclusion), atomic rejection of non-finite frames.
- `web/crates/host/src/renderer_host/{mod.rs, web.rs, inert.rs}` — `LiveHighlight`/`LiveProxy` DTOs, `set_live_preview` forwarding (typed buffers only), snapshot cache entry point for `LiveClearanceSnapshot` beside `resolved_mechanical_cached` in `web/crates/host/src/captured_case.rs` (cache plumbing only; snapshot *construction* calls H1's `build_live_snapshot`).
- `web/crates/ui-shared/src/viewport_3d/live_preview.rs` — proxy tessellation helpers (box/cylinder/polygon-extrude) + frame-build helpers reusable by any workspace.
- `web/crates/ui-shared/src/viewport_3d/host/canvas.rs` + `host.rs` — thread `highlights`/`proxies` through `ViewportCanvas` props and the applied-preview memo (same `Rc` identity culling as today); callout anchor stays a Case concern (H3) using the existing bridge.

**Must not touch:** `web/crates/case/*`, `core/*` (consume H1 types through existing model/host seams only), Layout drag logic in `assembly_viewer.rs` beyond compiling against the extended buffers (Layout frames simply send empty highlights/proxies — byte-compatible behaviour).

**Acceptance:**
- Renderer tests extend `live_preview_tests.rs`: proxy uploads once and poses per frame; highlight tints set/clear on `null`, `setScene`, and `resetView`; proxies never returned by `pick`; invalid (non-finite / mismatched-length) frame rejected with last good pose retained; Layout's existing pose/pick/handoff tests untouched and green.
- Host/native tests: snapshot cache hits on identical (doc identity, token, revision, scope) and misses on any change; inert host compiles and errors consistently.
- Targeted checks green: renderer native tests + `cargo check --target wasm32-unknown-unknown` for `page`/renderer graph (feature-unification rule: no new `web-sys` feature list, no new crate without licence + WASM-size spike — none are expected).

### 5.3 Lane H3 — Case integration + Layout bridge + browser verification

**Owns:**
- `web/crates/case/src/case_live_preview.rs` *(new)* — Start-time capture (snapshot `Rc`, proxy specs, sibling map), `build_case_live_frame`, `is_case_pose_only_compatible`, callout/guidance formatting (pure helpers, natively testable).
- `web/crates/case/src/case_viewport/gesture.rs` — Move path rewired to evaluator + live frame; End/Cancel clear semantics; provisional-CAD demotion + deletion per §2.4.
- `web/crates/case/src/case_viewport.rs` — live-frame signal scoped to the canvas subtree, callout overlay element, `handle_preview` invalid flag from hits.
- `web/crates/case/src/case_handles.rs` — only if handle projection needs proxy-id mapping (keep geometry math in `case_gesture_math.rs` untouched unless a test proves a gap).
- `web/crates/runtime/src/runtime/scene_preview.rs` + `case_gesture_preview.rs` — fallback-only gating / deletion per §2.4; snapshot accessor for Layout-originated evaluation (read-only).
- `web/crates/layout/src/workspace/scene.rs` (bridge point only) — feed `display_preview` part poses into `evaluate_drag` as `Component` targets and render SVG hit outlines; no Layout drag-math changes.
- `scripts/run-drag-browser.py` + `scripts/test-run-drag-browser.py` — §5.4 scenarios (registered/orchestrated per existing script-test rules; Python stays thin stdlib orchestration, assertions about DOM/protocol only).

**Must not touch:** `core/crates/mechanical/*` logic, `renderer/*`, `ui-shared` internals (props only). If H3 finds an H1/H2 API gap, it files it back to that lane — no local workaround copies.

**Acceptance:**
- Native `#[test]`s: frame builder poses dragged + pair and no one else; hit → highlight/guidance mapping (clear/amber/red strings from worst hit); pose-only gate truth table (revision change, support add/remove, pair move); cancel clears frame + owner (extend `case_gesture_preview` owner tests if that state survives).
- `VirtualDom`/native gesture tests where sibling patterns exist; no new `#[wasm_bindgen_test]` except for genuine DOM/pointer boundaries already covered by the browser script.
- Full-gate + browser verification (§5.4) green on the merged tree.

### 5.4 Verification plan (merged tree)

1. **Fast iteration:** `python3 scripts/check.py quick` during lanes; targeted `cargo test -p <crate>` per lane above.
2. **Full gate:** `python3 scripts/check.py` (build/lint/test/browser/release as configured) under the shared build lock; then `python3 scripts/check.py repo tooling` after merging lanes (cross-script tests). Theme contrast must pass if any token usage changed. Format only touched `cad/` files surgically if any (none expected).
3. **`run-drag-browser.py` extension** — add a `case_live_drag` scenario reusing the existing probe style (`observe_3d_drag` wraps `Renderer.prototype.setLivePreview`/`setScene`; WebDriver pointer actions via `browser_tools` temp isolation):
   - Open Split 42 (or the wave's floating-PCB fixture), Case workspace → "Edit gaskets". Drag a support along its track **over a hotswap socket**: assert ≥ 2 `setLivePreview` frames with unchanged `sceneSubmissions`, proxy id present, highlight severity red, and guidance/callout text naming the blocker with a `-X.X mm` deficit — all *before* pointer-up. Drag clear: highlight empties. Release: exactly one new `setScene` (canonical handoff), "Exact case geometry ready.", persisted revision advanced, saved support anchor matches drop point; Undo restores prior content.
   - "Edit mounts": drag a closure mount toward the case wall/corner and toward the MCU: amber then red transitions observed in order; release in red still saves and surfaces the compiler `Finding` (proves §3.5 highlight-only rule end-to-end).
   - Cancel path: Esc mid-drag → no revision, no `setScene`, highlights cleared, scene identical to pre-drag.
   - Frame budget: probe records Move→`setLivePreview` durations; assert p95 < 8 ms and ≥ 50 live frames/s equivalent (frame count over a fixed-duration multi-step drag) on the CI browser. Treat a budget miss as a failing check, not a warning.
   - Keep the existing Layout canonical-drag and Case collision-button smokes running unchanged in the same script (regression net for H2's transport extension).
4. **Manual visual pass (packaged preview):** orbit during drag (camera must not fight the handle), section + exploded views mid-drag, mirrored-pair support (both proxies move), dark/light themes (red/amber legibility), coarse-pointer (touch) handle sizes unchanged. Record results in `.evidence/` logs only.

## 6. Risks, scope trade-offs, and deferred work

### 6.1 In Wave H (fast proxy + 2D+Z interference) vs deferred

| Concern | Wave H (this plan) | Deferred (future wave) |
|---|---|---|
| Dragged-item rendering | GPU-posed proxies / rigid overrides over retained exact scene | Real-time full-CSG boolean re-meshing (shell pockets, bores, fillets following the drag) — orders of magnitude over budget in WASM; revisit only with incremental/local CSG research. |
| Interference test | 2D polygon/circle + Z-band against cached keepouts, walls, siblings; travel-widened Z for gaskets | Exact swept-volume boolean (`motion.rs` bands) per frame; true 3D penetration depth/direction; sloped/sculpted wall (`ClipPlane`/`CrossBore`) sections live. Commit already covers all of these. |
| Deficit number | Closest-approach gap (exact for circles, edge-distance approximation for polygons), 0.1 mm display precision | Exact minimum-translation-vector penetration depth. UI copy must not over-claim: show one decimal, never label it "exact clearance". |
| Affected neighbours | Dragged item + mirror pair highlight; blockers tint in place | Live re-layout of neighbours (e.g. auto-nudging siblings, cable re-routing, foam re-clearing `clear_foam`) — commit-time only. |
| Draggable set in Case | Gaskets + mounts/standoffs (existing handles); components/ports/battery evaluated when dragged from Layout | New Case handles for battery/port/component direct manipulation (evaluator-ready via `DragTarget`). |
| Multi-select / group drag | Single target (+ linked pair) | Group drag of supports/mounts; evaluator already generalises (evaluate each, merge hits) but handle UX does not exist. |

### 6.2 Risks and mitigations

- **Proxy/exact mismatch erodes trust** (proxy box vs real pocketed pad). *Mitigation:* proxies are visually distinct (flat tint, no fake fillets/bores), guidance never calls the drag state "exact", and handoff replaces proxies in the same frame the exact scene lands. The parity test (§5.1) bounds geometric disagreement for red hits.
- **False reds** from conservative keepouts (courtyard-only components reserve full cavity bands in `add_part`). *Mitigation:* amber band absorbs conservatism; red requires footprint overlap, not just clearance shortfall, for courtyard-only `ComponentBody` entries — H1 must encode this distinction explicitly and cover it in tests. Release is never blocked (§3.5).
- **False greens** (live-clear but commit-blocked) from sculpted geometry, exact `BodyOp` sections, or profile volumes missing from the snapshot. *Mitigation:* snapshot reuses `prepare_placement`'s exact keepout sequence; remaining gap is disclosed — post-commit `Finding`s still appear and the manual collision check is unchanged. Track any false-green found in verification as an H1 bug against snapshot completeness, not as "expected approximation", unless it is provably in the deferred column above.
- **Stale snapshot / ABA revisions.** *Mitigation:* host cache keyed on `Weak<ProjectDoc>` identity + token/revision/scope (proven pattern in `captured_case.rs`); gesture identity guards already reject superseded scenes; live frames carry the same `(scope, token, revision)` and are dropped — highlighted state included — on any mismatch.
- **Renderer state leaks** (tint/proxy surviving unmount, context loss, or workspace switch). *Mitigation:* single clear contract (`null`/`setScene`/`resetView`/park all clear poses + tints + proxies together — extend the existing `clear_live_preview`, do not add a second clear path); `use_drop` in `CaseViewport` already retires the drag; renderer tests cover each clear trigger.
- **Performance cliffs** on large boards (75%+, hundreds of keepouts, dense wall tessellation). *Mitigation:* bounds+Z early-outs keep the hot loop tiny; if profiling shows wall `edge_distance` dominating, precompute per-ring segment bounds in the snapshot (still Start-time work) before considering any spatial index — do not add a grid/BVH speculatively.
- **Imported/flipped halves.** Mirrored instances share references and reflect X (`effective_inputs`, `captured_case` flipping). The snapshot must be built from the *effective* (already-mirrored) inputs for the active scope, and `blocker_id` humanisation must not assume unique part references across halves. H1 tests include a flipped-half fixture; H3 browser scenario runs on Split 42, which exercises pairing.
- **WASM size / build graph.** No new crates expected; proxy tessellation is ~100 lines of existing-geometry reuse. Any surprise dependency requires the licence allowlist + `wasm32` size spike per AGENTS.md before adoption — default answer is no.

### 6.3 Decisions locked by this plan (defaults, overridable at review)

1. **Release in red commits the pose** (highlight-only evaluator; compiler `Finding` follows). Alternative — blocking release — rejected in §3.5.
2. **Provisional per-move CAD is deleted**, not kept as a toggle, once the fast path passes §5.4 (fallback retained only for pose-gate failure during the wave). The "Live preview" toggle then governs proxies+highlights vs handle-only dragging, not CAD frequency — rename its help text in H3 if the copy implies CAD.
3. **One callout, worst hit only.** Full hit lists live in post-commit Findings; mid-drag list UI is deferred clutter.
4. **Amber threshold = required clearance** from the same constants the compiler uses (`config.clearance`, radial wall, `0.5` peer gap). No separate tunable in Wave H; add one only with a demonstrated need.

## 7. Execution order

```text
API freeze stubs (H1 types + H2 buffers compile)
  ├── H1: evaluator + parity tests          ──┐
  └── H2: renderer/host/ui-shared transport ──┤
                                               └─> H3: Case integration + Layout bridge
                                                     -> run-drag-browser.py case_live_drag
                                                     -> check.py full gate + visual pass
                                                     -> delete provisional per-move CAD (cutover)
```

Merge H1 and H2 in either order (disjoint files); merge H3 last. After each merge to the integration branch, run that lane's targeted checks; run `check.py repo tooling` after the script changes land. Read-only architectural review before wave closeout, per multi-wave convention: verify (a) no file owned by two lanes changed twice, (b) `ui-shared` gained no `case` dependency, (c) zero new listener leaks / `serde_json` geometry / `unwrap` in production paths, (d) the deleted provisional path left no dead owner/state types behind.





