# Track 3: Unified Live Preview & Continuous Parametric Case Editing

| Field | Value |
|---|---|
| **Campaign** | Case Simplification Campaign (Track 3 of 4) |
| **Base Commit** | `c52789b3c` |
| **Branch** | `dev` |
| **Status** | Done — Waves 3A–3E complete and verified on `dev` (see Wave Tracker) |
| **Primary Outcome** | Single `PlacementDraft` hardware-drag pipeline + first-class live battery preview & incremental `BodyPatch` + compiler-emitted `LivePlacementContext` + 4→2 Case mesher consolidation unlocking smooth continuous parametric slider live preview |
| **Execution Structure** | 5 sequential waves (`3A` → `3B` → `3C` → `3D` → `3E`), 2 strictly file-disjoint worktree lanes per wave, Codex Sol read-only validation after each wave |

### Wave Tracker

Execution base `a2ed567b3` (after Tracks 2 and 1).

| Wave | Status | Commits on `dev` | Review | Deferred / seams |
|---|---|---|---|---|
| 3A | Done | `df4e57bda` prep, `6d6948397` 3A-1, `c90d07d93` 3A-2 merge, `26e18d68b`, `f65065f1e` review fixes | H1/M1 fixed | — |
| 3B | Done | `ed27b6490` prep, `81964a903` 3B-1, `7636f916c` 3B-2 merge, `600a2bdcc` review fixes | M1/M2/L2 fixed | L1: gasket-pad / mount drag proxies use proxy ids, not compiled layer ids, so exploded rank falls back to the group rank (identical in the canonical 6-layer stack). L3: battery is one vertex-coloured body (single material). |
| 3C | Done | `83fcf7a5d` prep, `a9bc22866` 3C-1, `f5f2d633f` 3C-2 merge, `d6e8733ef`, `c0bdf1bd8` review fixes | H1/M1/M2 fixed | Design: `ClipPlane`/`CrossBore` are mesh-level cuts after the band sweep; `PerimeterChamfer`/`SubtractSlopedPocket` are band-level. `mesh_body` returns `Err` (caller must fall back to the exact Tier 2 mesh, never a coarser geometry) for an additive op or a `PerimeterChamfer` after a cut, i.e. typing wedge + bottom chamfer; an ordered mesh-level chamfer is the follow-up. L1 shared vec/weld helpers and L2 compact digest fixture are open (advisory). |
| 3D | Done | `aa47318d0` prep, `f9b960ca8` 3D-1, `fdaa48568` 3D-2 merge, `8a2239ea3`, review fixes | M1 resolved as a seam record; L3 fixed | Any `mesh_body` `Err` withholds the whole FastPreview (retained exact scene / loading state stays). **Track 1 seam:** `CaseBody::{wall_height, wall_thickness}` have no production readers left and can go; `CaseBody::{z, thickness}` must stay because `cad/core/src/layered/pcb.rs` (exact) reads them for `pcb_source` bodies; `CaseIR::contours` keeps one reader, the `pcb_source` slab in `worker-host/src/accepted_mechanical.rs::mesh_case_body` (switch it to `CasePcbSource` contours before deleting). Open Lows: L1 no `board_contours` fallback for a `pcb_source` body without an outer contour; L2 `BodyTiming::{fast_ms, fast_preview}` are always 0/false (kept for wire skew). |
| 3E | Done | `d7197a49d` prep, `c5e3fe9d8` 3E-1, `d84255417` 3E-2 merge, `a6f4ac7a8` Lane A (warm-scrub fix + web gates), `887a44f4a` Lane B (`body-preview` & `preview.rs` simplification + compact digest), `d120b720b`, `8e39e9550` gasket live-output unification, `064675052`, final closeout review fixes | Crux Alpha read-only closeout review: 0 Blocker/High; M1 (`ScrubSession` armed release/Escape after drag-back-to-baseline) & L1 (`lib.rs` `unreachable!` → `Err`) fixed | Release `cad-wasm` `8.24 MB` (`7.9 MiB`); native release medians `macro-12` `0.379 ms`, `studio-60` `1.114 ms`, `split-42` `8.925 ms`; `check_reduction.py --relocation-mode same-dir --advisory-test --check-formatted` PASS (`Production Rust -613`, same-dir relocation `15% <= 55%`). **Track 4 seam:** `gasket/**` (including new `shared.rs` exporting `build_live_gasket_outputs`), `modules/**`, and `cad/core::layered::build::validate_blind_ops_stock` remain intact for Track 4. |

### Prerequisites & Cross-Track Seams

| Interlocking Track | Shared Seam | Ordering / Integration Rule |
|---|---|---|
| **Track 1 (`01-bodyop-ir-cutover.md`)** | Legacy `CaseBody` shadow fields (`z`, `wall_height`, `wall_thickness`, `kind`, `CaseIR.contours`) read by `web/crates/case/src/case_draft_preview.rs:53-121` | **Wave 3D unblocks Track 1's final deletion** of legacy `CaseBody` shadow fields by replacing `case_draft_preview.rs` with the `BodyOp`-only Tier 1 mesher (`boardstudio-body-preview`). Track 1 and Track 3A–3C can proceed independently; Wave 3D must land before Track 1 deletes `CaseBody::{wall_height, wall_thickness}` or `CaseIR::contours`. |
| **Track 2 (`02-enclosure-architecture-model-cutover.md`)** | `EnclosureArchitecture` vs legacy `MechanicalMount` fallbacks in `live_interference/snapshot.rs:118-123, 182-185` and `mechanical_settings/sections.rs` | Wave 3A eliminates `snapshot.rs`'s `config.mount` / `config.architecture` branching by reading compiler-emitted `LivePlacementContext`. Wave 3E wires `ParametricSliderField` against typed `MechanicalPreviewPatch` (using `EnclosureArchitecture` / `ExteriorProfileSpec` / `MechanicalDimension` cleanly so Track 2's legacy-mount removal never breaks sliders). |
| **Track 4 (`04-mechanical-base-and-cad-core-debloat.md`)** | 1) Moving `gasket/**` out of `core/crates/mechanical-base` into `core/crates/mechanical-compilers`; 2) Slimming `cad/core` (`brep3d` dedup + moving domain checks out of `cad/core`) | 1) **Wave 3A seam:** If Track 3A runs before Track 4, Wave 3A emits `LiveGasketContext` / `LiveMagneticShell` from `core/crates/mechanical-base/src/mechanical/gasket/internal/{assembly.rs,styles.rs}` into `CompiledEnclosure` (`mechanical-compilers`); Track 4 then moves those files verbatim. If Track 4 lands first, Wave 3A targets their new path inside `core/crates/mechanical-compilers`.<br>2) **Wave 3D synergy:** Wave 3D deletes `cad/core/src/layered/preview.rs` + `preview/*` (`2,209` LOC) + `preview_flat_sheet_mesh` (`~100` LOC) + `1,160` LOC of preview tests, immediately removing ~3,470 LOC from `cad/core` ahead of or alongside Track 4! |

---

## 1. Executive Summary & Live-Preview UX Goals

BoardStudio's Case workspace currently carries **four separate case meshers**, **two parallel hardware-drag live-preview pipelines**, a **747-line `BodyOp` reverse-engineering scraper** for clearance snapshots, **no live 3D proxy or incremental GPU patch for battery edits**, and **no continuous live preview while dragging parametric case dimensions** (every dimension edit is enter/blur-only and waits for a full accepted mechanical solve + CAD worker round-trip).

Track 3 resolves all five structural debts in one coherent architecture while preserving every existing QOL feature:

1. **Zero `BodyOp` Reverse-Engineering (`LivePlacementContext`):** The mechanical compiler emits a compact, runtime-only `LivePlacementContext` directly on `MechanicalAssembly`. `live_interference/snapshot.rs` drops from **747 LOC → ~130 LOC**, stops re-running `gasket_board_outline` / `resolve_frame_contours` / `build_keepouts`, and stops scraping `"bottom"`/`"top-case"` `BodyOp`s (`StepRabbet`, `alignment-interior:`, `tower:`, `gasket:{id}:*`).
2. **One Hardware-Drag Pipeline & One Proxy Builder (`PlacementDraft` + `HardwareProxySpec`):** Retires Wave H direct drag (`case_live_preview.rs:49-682` + `gesture.rs:411-639`) and unifies ALL hardware dragging (suspension mounts, closure screws, magnet pockets, magnetic rails, gasket supports including tadpole/sock, **and batteries**) onto `PlacementDraft` supporting both `DraftCommitMode::SessionDeferred` (multi-item Apply/Cancel) and `DraftCommitMode::InstantOnRelease` (single drag → single atomic Undo commit). Replaces the 570+ mirrored lines of `proxy_descriptors` / `describe_geometry` / `build_*_meshes` with a single `HardwareProxySpec` pipeline and deduplicates `PlacementDiffSummary`, `PlacementBlockerRow`, and `PlacementStaleReason`.
3. **First-Class Live Battery Preview & `< 10 ms` Incremental `BodyPatch`:** Adds `PlacementItem::Battery` + `PlacementGeometry::Battery` with full live clearance checking (including yaw rotation and exact sloped-underside `Pose3` from the compiler's `SlopedUnderside` plane). Moves battery mesh assembly out of `renderer/src/wasm/scene.rs` into a shared `ui-shared::viewport_3d::battery_mesh` body builder (`id = "battery"`) so battery drags, rotations, preset resizes, and wedge-recess tilts patch incrementally via `BodyPatch::plan` (`< 10 ms`) instead of forcing a full `setScene` rebuild.
4. **4 Case Meshers → 2 Clean Tiers:**
   - **Tier 1 — Unified Fast `BodyOp` Preview (`boardstudio-body-preview`, running in `mechanical-worker`):** Pure-Rust `BodyOp`-only tessellator built strictly on dependencies already linked into `mechanical-worker` (`boardstudio-contracts`, `i_overlay`, `lyon_tessellation` — zero new crates, zero `cavalier_contours`). Handles **all 11 `BodyOp` variants** including `SubtractSlopedPocket` and `CrossBore` (which `cad/core::layered::preview` currently bails out on!), emits analytic crease edges, transfers raw `Float32Array` buffers with zero JSON overhead, and replaces **both** `web/crates/case/src/case_draft_preview.rs` (`+ draft_mesh/{prism,triangulate,edges}.rs`) **and** `cad/core/src/layered/preview*` (`+ preview_flat_sheet_mesh`).
   - **Tier 2 — Exact `BodyOp` B-Rep Authority (`cad/core` in `cad-worker`):** Runs on settled commits for exact analytic B-rep edges, collision qualification, STEP AP214 export, and verified STL export.
5. **True Live Parametric Case Editing:** Introduces `ParametricSliderField` (composing `ui_primitives::ui::slider::Slider` + `NumericField`) wired to an ephemeral single-hop worker preview (`MechanicalWorkerFrame::PreviewParametric` over the worker's cached `ProjectDoc`) that patches the live 3D canvas via `BodyPatch::plan` (`patchBodies`, `< 10 ms`) in **Assembled, Exploded, and Section views** with **0 Undo entries during drag** and **1 atomic Undo commit on release** (or 0-revision Escape revert).

### QOL Features Explicitly Preserved
- Instant direct-drag of any handle on the 3D canvas (without opening the Hardware Placement panel) still commits on release in 1 Undo step — now upgraded with tadpole, magnet pocket, magnetic rail, battery, and companion-half mirror previews.
- Explicit Hardware Placement mode still supports multi-item staging, pinning, Suggest Locations, keyboard nudges (`0.1 mm` / `Shift+1.0 mm`), red/amber blocker attribution, mirror partner evaluation, and atomic Apply/Cancel.
- Live interference tints (red overlap / amber clearance shortfall), worst-hit viewport callout (`[data-case-live-callout]`), and `Live preview` automatic-generation toggle remain 100% functional.
- Warm `WARM_POOL` / `WARM_BASE_SCENE` retention across intra-project workspace and split-half switches (`instance_id: None <-> Some(...)`), zero downgrade flash during `Durability::Saving`, and exact STEP/STL/collision authority (ADR-0014, ADR-0015, ADR-0016).

---

## 2. Verified Current-State Inventory (`c52789b3c`)

### 2.1 Source Files, Line Counts & Structural Debt

| Subsystem | Repo Path | Total LOC (Prod / Test) | Verified Debt / Exact Locations |
|---|---|---:|---|
| **Clearance Snapshot Scraper** | `core/crates/mechanical/src/mechanical/live_interference/snapshot.rs` | 747 (747 / 0) | `L24-73` re-runs `resolve_profiles`, `gasket_board_outline`, `resolve_frame_contours`, `build_keepouts`; `L245-255` builds dummy-bounds `battery_sloped_plane`; `L268-406` duplicates `gasket_envelope_dims` & `fallback_outer_offset`; `L408-648` scrapes `"bottom"`/`"top-case"` `BodyOp`s (`StepRabbet`, `alignment-interior:`, `MagnetPocket`, `GasketSeat`, `tower:`); `L677-747` scrapes `gasket:{id}:{lower,sock,upper,tadpole,tadpole-stem}`. |
| **Clearance Types & Lowering** | `core/crates/mechanical/src/mechanical/live_interference/{types.rs,lowering.rs,geometry.rs}` | 1,814 (1,814 / 0) | `DragTarget::Battery` already exists (`types.rs:211-213`, `lowering.rs:493-523`, `geometry.rs:414, 948-975`), but `PlacementItem` omits `Battery`. |
| **Core Placement Draft** | `core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs` | 1,900 (1,900 / 0) | `PlacementItem` (`L87-98`) & `PlacementGeometry` (`L220-225`) cover `Mount`, `GasketSupport`, `MagneticRail` only — no `Battery`. (`placement_draft_tests.rs`: 2,772 LOC). |
| **Dual Live-Drag & Mirrored Proxies** | `web/crates/case/src/case_live_preview.rs` | 2,964 (1,861 / 1,103) | **Wave H legacy direct drag (`L49-682`, 634 LOC):** `LiveDragKind`, `LivePending`, `ProxyBaseline`, `ProxySpec`, `CaseLiveCapture`, `capture_live`, `is_case_pose_only_compatible`, `evaluate_live`, `build_case_live_frame`, `worst_callout`. **Mirrored proxy builders (`L807-1576`, 770 LOC):** `proxy_descriptors` (`L1265-1486`, 222 LOC) duplicates `describe_geometry` (`L1488-1558`) + `build_*_meshes` (`L826-1202`) + string shape keys. |
| **Case Gesture Router** | `web/crates/case/src/case_viewport/gesture.rs` | 1,146 (977 / 169) | Dual paths: `Placement` branch (`L331-410, 481-513, 650-748`) vs Wave H `Gasket`/`Mount` branch (`L59-73, 153-226, 411-639, 749-880`). `L429-444` explicitly excludes battery (`if ctx.live_preview && !battery`). |
| **Duplicate Placement UI Types** | `web/crates/case/src/case_viewport/placement_draft.rs`<br>`web/crates/case/src/mechanical_settings/hardware_placement.rs`<br>`web/crates/case/src/mechanical_settings.rs` | 2,988 (1,685 / 1,303)<br>1,322 (780 / 542)<br>648 (648 / 0) | `PlacementStaleReason`, `PlacementDiffSummary`, `PlacementBlockerRow` defined **twice** (`placement_draft.rs:119-154` vs `hardware_placement.rs:61-244`) with conversion glue in `mechanical_settings.rs:496-506`. |
| **Battery Renderer Special Case & `BodyPatch` Block** | `renderer/src/wasm/scene.rs`<br>`web/crates/host/src/renderer_host/body_patch.rs`<br>`web/crates/host/src/renderer_host/web/packets.rs`<br>`web/crates/ui-shared/src/viewport_3d/host/scene/case_projection.rs` | 2,336 (1,331 / 1,005)<br>488 (175 / 313)<br>~740<br>567 (567 / 0) | `case_projection.rs:265-278` emits `header["battery"]`; `renderer/src/wasm/scene.rs:832-835, 1014-1260` builds battery meshes inside `setScene` (only caller in the repo!). `body_patch.rs:115, 122-138` disqualifies `patchBodies` on any battery move/yaw/pose/Z change, non-`"assembled"` view, or non-empty `hidden`. `packets.rs:722-726` omits `hidden` from `body_patch_packet`. |
| **Mesher 1: Main-Thread Legacy Draft** | `web/crates/case/src/case_draft_preview.rs`<br>`web/crates/case/src/draft_mesh/{prism.rs,triangulate.rs,edges.rs}`<br>`web/crates/case/src/case_viewport.rs` | 700 (187 / 513)<br>1,163<br>2,711 | Reads legacy shadow fields (`body.z`, `body.wall_height`, `body.wall_thickness`, `body.kind`, `ir.contours`). Called on main thread at `case_viewport.rs:290` (cold start) and `case_viewport.rs:1011` (companion half — which also calls uncached `resolved_mechanical_cached` synchronously at `L1003`!). (`draft_mesh/proxy.rs` 171 LOC is drag-proxy geometry only). |
| **Mesher 2: `cad/core` Layered Preview (`fast-2.5d`)** | `cad/core/src/layered/preview.rs`<br>`cad/core/src/layered/preview/{chamfer,mesh,ops,ring,surface}.rs`<br>`cad/core/src/layered/tests/layered_preview.rs` | 147<br>2,062<br>931 | `2,209` prod LOC (`cavalier_contours`) in `cad-worker`. Bails out (`Ok(None)`) at `preview.rs:72-81, 95-97` on `BodyOp::CrossBore`, `BodyOp::SubtractSlopedPocket`, `pcb_source`, and cone-straddling `ClipPlane`. |
| **Mesher 3: `cad/core` Flat-Sheet Shortcut** | `cad/core/src/layered/build.rs:213-315`<br>`cad/core/src/layered/tests/flat_sheet.rs` | ~103<br>229 | Special-case linear-only `CaseKind::Plate` shortcut invoked only from `preview.rs:82-84`. |
| **Mesher 4: Exact `BodyOp` B-Rep Kernel** | `cad/core/src/layered/{build.rs,topology.rs,brep.rs,brep3d/*,tessellation.rs}` | ~7,100 | Authoritative Tier 2 exact B-rep kernel (analytic faces/edges, STEP AP214, verified STL, collision qualification). Retained as Tier 2. |
| **Worker Plumbing** | `web/crates/worker-host/src/{accepted_mechanical.rs,cad_worker/dispatch.rs}`<br>`web/crates/runtime/src/{mechanical_worker.rs,runtime/sources/accepted_mechanical.rs}` | 578 / 754<br>552 / 1,368 | `mechanical-worker` already links `boardstudio-core-mechanical-compilers`, `boardstudio-core-kernel` (`i_overlay`), and `boardstudio-board-mesh` (`lyon_tessellation`) and transfers binary mesh packets via `ArrayBuffer`. `Runtime` already has two independent lanes (`worker_lanes.mechanical` and `worker_lanes.preview`). |
| **Inspector Controls** | `web/crates/ui-shared/src/inspector_fields.rs`<br>`web/crates/ui-primitives/src/ui/slider.rs`<br>`web/crates/case/src/mechanical_settings/{controls.rs,sections.rs,exterior_profile.rs,architecture.rs,tray.rs}` | 1,746<br>94<br>~1,400 | `ui_primitives::ui::slider::Slider` already exists (cross-target, Home/End/PageUp/PageDown accessible). Case dimensions only use `NumericField` (enter/blur commit only, no `on_preview` scrub). |

### 2.2 Verified Call-Site Inventory for Symbols Being Unified or Retired

| Symbol / Entrypoint | Verified Call Sites (`c52789b3c`) |
|---|---|
| `build_live_snapshot` | 4 production call sites (`captured_case.rs:65`, `live_interference/placement_draft.rs:1113`, `live_interference.rs:70`, `runtime/scene_preview.rs:27` via `live_clearance_snapshot_cached`) + `layout/src/workspace/scene/live_hits.rs:369` (via `runtime.live_clearance_snapshot`) + 2 benches (`finalize_stage_bench.rs:227`, `workspace_perf_bench.rs:401`) + tests. |
| Wave H `CaseLiveCapture` / `LiveDragKind` / `LivePending` / `build_case_live_frame` | Strictly confined to `web/crates/case/src/case_live_preview.rs` and `web/crates/case/src/case_viewport/gesture.rs` (zero external consumers!). |
| `header["battery"]` / `BatteryInput` | Only `web/crates/ui-shared/src/viewport_3d/host/scene/case_projection.rs:327, 355` emits it; only `renderer/src/wasm/{scene.rs,input.rs}` and `body_patch.rs` consume it. |
| `build_draft_case_scene` | Only `web/crates/case/src/case_viewport.rs:290, 1011` (+ unit tests in `case_draft_preview.rs`). |
| `preview_layered_mesh` / `preview_mesh_only_timed` | Only `cad/wasm/src/model/generated/{cache.rs:429, generated.rs:145}` (+ `cad/core/examples/case_export_bench.rs:253` and `cad/core` unit tests). |

### 2.3 Real Measured WASM Latency Constraints (Release Chrome CDP)

From `docs/plans/case-mounting-architectures/wave-n-latency-killers-handoff.md` (release `web/target/site` Chrome CDP profiling):

| Workload / Stage | Macro 12 (0 models) | Studio 60 (0 models) | Split 42 (130 models) | Implication for Track 3 |
|---|---:|---:|---:|---|
| Full `resolve_accepted` (post-Wave N1) | **3 ms** | **9 ms** | **331–437 ms** (`212 ms` in `resolve_frame_contours_with_offset` on dense ~1,400-vert tab contour + `finalize_assembly`) | **Full `resolve_accepted` cannot run at 30–60 Hz on Split 42!** Continuous slider previews MUST skip finalize/DFM/motion/inputs (`resolve_preview_bodies`) AND bound preview-only XY outline simplification (`ε = 0.05 mm`) for wall/clearance sliders. |
| `cad-worker` `fast-2.5d` (`layered::preview`) | `< 5 ms` | `< 8 ms` | **27 ms** (plus JSON IPC round-trip) | Moving Tier 1 `BodyOp` tessellation onto `i_overlay` (`i32` fast path) + `lyon_tessellation` inside `mechanical-worker` removes the 2nd worker hop and JSON round-trip (~10–15 ms saved) while covering `SubtractSlopedPocket` & `CrossBore`. |
| `Renderer.patchBodies` (post-Wave N2 lazy shadows) | **2.3 ms** | **2.7 ms** | **9.6–9.9 ms** | Incremental GPU upload fits cleanly inside a 16.6 ms frame budget on ALL 3 boards — provided `BodyPatch::plan` is not disqualified by `battery`, `view`, or `hidden`! |
| Full `setScene` (fallback when `BodyPatch` rejected) | ~40 ms | ~80 ms | **415–487 ms** | Must NEVER fire during battery commits, slider ticks, or Tier 1 → Tier 2 exact upgrades. |

---

## 3. Target Architecture & Interactive Frame Budget

### 3.1 Compiler-Emitted `LivePlacementContext` (Pillar 1)

Add a runtime-only, serializable `LivePlacementContext` struct in `core/crates/model/src/model/mechanical.rs`, attached to `MechanicalAssembly` as `#[serde(default, skip_serializing_if = "Option::is_none")] pub live_placement: Option<LivePlacementContext>` (never stored in `ProjectDoc`, automatically transported inside `MechanicalResolution` from `mechanical-worker`):

```rust
// core/crates/model/src/model/mechanical.rs

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveKeepoutKind {
    SwitchHousing,
    HotswapSocket,
    Stabilizer,
    Component,
    Module,
    BatteryAndCable,
    PortCorridor,
    CaseOpening,
    KeycapEnvelope,
    Mount,
    GasketSupport,
    MagneticRail,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveKeepout {
    pub owner: String,
    pub kind: LiveKeepoutKind,
    pub points: Vec<Vec2>,
    pub bounds: (Vec2, Vec2),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle: Option<(Vec2, f64)>,
    pub z_range: (f64, f64),
    #[serde(default)]
    pub courtyard_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlopedPlaneSpec {
    pub origin: Vec3,
    pub normal: Vec3,
    pub floor_offset_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStackDatums {
    pub pcb_bottom: f64,
    pub plate_bottom: f64,
    pub suspension_top: f64,
    pub stack_range: (f64, f64),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_z_band: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_driver_radius: Option<f64>,
    pub clearance: f64,
    pub minimum_wall: f64,
    pub settings_tolerance: f64,
    pub travel_down: f64,
    pub travel_up: f64,
    pub travel_tolerance: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveGasketTower {
    pub inner: f64,
    pub width: f64,
    pub extra_length: f64,
    pub z_band: (f64, f64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveGasketContext {
    pub style: GasketStyle,
    pub pad_inner: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_z_band: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tadpole_stem: Option<((f64, f64), ExplosionGroup)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tower: Option<LiveGasketTower>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveMagneticShell {
    pub floor: f64,
    pub seam: f64,
    pub roof: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_interior: Vec<Contour>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_cutouts: Vec<Vec<Vec2>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gasket_grooves: Vec<CaseOpening>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magnet_pocket_radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower_pocket: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_pocket: Option<(f64, f64)>,
    pub lower_bar_rounded: bool,
    pub upper_bar_rounded: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePlacementContext {
    pub effective_board_contours: Vec<Contour>,
    pub outer_shell_contours: Vec<Contour>,
    pub keepouts: Vec<LiveKeepout>,
    pub datums: LiveStackDatums,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure_spec: Option<CaseClosureSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gasket: Option<LiveGasketContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magnetic_shell: Option<LiveMagneticShell>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_underside_plane: Option<SlopedPlaneSpec>,
}
```

**Compiler Emission Contract:**
- `resolve.rs` populates `effective_board_contours`, `keepouts` (straight from `KeepoutMap::entries()`), `datums`, and `battery_underside_plane` (exact `SlopedUnderside` plane from `sculpting/wedge.rs:234-288`, eliminating the dummy `0..1` plane bug in `snapshot.rs:245-255`).
- `gasket/internal/{assembly.rs,styles.rs}` and `compilers/gasket.rs` populate `LiveGasketContext`, `LiveMagneticShell`, and `outer_shell_contours` directly from their envelope/tower/step-rabbet/pocket variables — **even when compilation blocks early** so blocked builds never lose drag validation.
- `live_interference/snapshot.rs` reduces to a thin ~130-LOC adapter that reads `assembly.live_placement` directly (with a minimal empty-assembly guard for synthetic unit tests that construct bare `MechanicalAssembly` fixtures without calling `resolve`).

---

### 3.2 Unified `PlacementDraft`, `HardwareProxySpec` & First-Class Battery Live Preview (Pillars 2 & 3)

#### A. Single Hardware Drag Pipeline (`DraftCommitMode`)
Retire Wave H direct drag completely. Every 3D handle drag (gasket support, suspension mount, closure screw, magnet pocket, magnetic rail, **battery translate, battery yaw rotate**) flows through `PlacementDraftController`:

```rust
// web/crates/case/src/case_viewport/placement_draft.rs

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DraftCommitMode {
    /// Explicit Hardware Placement editing panel: multiple items staged, committed on Apply.
    SessionDeferred,
    /// Direct 3D handle drag outside the placement panel: opens a single-item ephemeral
    /// draft on Start, evaluates & renders live proxies on Move, commits 1 atomic
    /// `ApplyMechanicalEdits` on End, or discards with 0 revision on Cancel/Escape.
    InstantOnRelease,
}
```

#### B. First-Class `PlacementItem::Battery` & `BatteryProxyGeometry`
Extend `core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs`:

```rust
pub enum PlacementItem {
    Mount { mount: Mount, collection: MechanicalMountCollection },
    GasketSupport { support: MechanicalGasketSupport },
    MagneticRail { rail: ResolvedMagneticRail },
    Battery { battery: MechanicalBattery }, // NEW
}

#[derive(Clone, Debug, PartialEq)]
pub struct BatteryProxyGeometry {
    pub board_id: String,
    pub battery: MechanicalBattery,
    pub z_band: (f64, f64),
    /// Exact sloped pose from `LivePlacementContext::battery_underside_plane` when
    /// `battery.recess_in_wedge && battery.follow_underside`; `None` for flat cells.
    pub pose: Option<Pose3>,
}

pub enum PlacementGeometry {
    ScrewBore(ScrewBoreGeometry),
    GasketSolid(GasketSolidGeometry),
    MagnetPocket(MagnetPocketGeometry),
    MagneticRail(MagneticRailGeometry),
    Battery(BatteryProxyGeometry), // NEW
}
```

- **Live Battery Evaluation:** `PlacementEvaluator` lowers `PlacementItem::Battery` via existing `DragTarget::Battery` (`lowering.rs:493-523`), testing PCB components, hotswap sockets, mounts, openings, case walls, and wedge recess clearances synchronously on every Move and Rotate tick (`< 0.2 ms`), emitting standard red/amber `PlacementObstacle`s and viewport callouts (`[data-case-live-callout]`).
- **Incremental `BodyPatch` for Battery:**
  - Shared pure builder `web/crates/ui-shared/src/viewport_3d/battery_mesh.rs::build_battery_mesh(battery: &MechanicalBattery, z_center: f32, pose: Option<Pose3>, pouch_color: [f32; 4]) -> Option<SceneMeshEntry>` builds the 4-part vertex-colored battery (`pouch`, `seal`, `cable`, `plug`, `id = "battery"`, `explosion_group = Some("battery")`).
  - `case_projection.rs` appends `"battery"` as a regular `SceneMeshEntry` in `bodies` (with `body_geometry_hash`), omitting `header["battery"]`.
  - `renderer/src/wasm/scene.rs` removes `append_battery` / `append_battery_posed` / `BatteryInput` (~245 prod LOC + ~330 test LOC migrated to `battery_mesh.rs`).
  - `body_patch.rs` removes `"battery"` and `battery_elevation_matches` AND relaxes `authored_scene_matches` so unchanged `view` (`"assembled" | "exploded" | "section"`) and unchanged `hidden` (forwarded in `body_patch_packet`) admit `patchBodies`. Every battery move, yaw rotate, preset resize, elevation shift, and sloped `Pose3` change patches in **`< 10 ms`**.

#### C. Single `HardwareProxySpec` Descriptor-to-Mesh Pipeline
Replaces `proxy_descriptors` + `describe_geometry` + `build_*_meshes` + `*_shape_key` in `web/crates/case/src/case_live_preview.rs`:

```rust
// web/crates/case/src/case_live_preview.rs

#[derive(Clone, Copy, Debug, PartialEq)]
enum CachedProxyPose {
    Translation(Vec2),
    Rigid2d(Pose2),
    /// Exact 3D rigid frame for sloped underside batteries.
    Rigid3d(Pose3),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ProxyShapeKey {
    ScrewBore { radius_bits: u64, hole_bits: u64, z0_bits: u64, z1_bits: u64 },
    GasketBox { len_bits: u64, wid_bits: u64, z0_bits: u64, z1_bits: u64, upper: bool },
    TadpolePart { part: u8, radius_bits: u64, z0_bits: u64, z1_bits: u64 },
    MagnetPocket { side: u8, radius_bits: u64, z0_bits: u64, z1_bits: u64 },
    MagneticRailBar { side: u8, handed: i8, pts: usize, len_bits: u64, wid_bits: u64, z0_bits: u64, z1_bits: u64 },
    MagneticRailDiscs { side: u8, handed: i8, count: usize, spacing_bits: u64, radius_bits: u64, z0_bits: u64, z1_bits: u64 },
    MagneticRailLand { handed: i8, offset_bits: u64, len_bits: u64, wid_bits: u64, z0_bits: u64, z1_bits: u64 },
    Battery { sx_bits: u64, sy_bits: u64, sz_bits: u64, exit_local_x_bits: u64, exit_local_y_bits: u64 },
}

enum ProxyPrimitive<'a> {
    Cylinder { center: Vec2, radius: f64, hole_radius: Option<f64>, z_band: (f64, f64) },
    OrientedBox { center: Vec2, tangent: Vec2, length: f64, width: f64, z_band: (f64, f64) },
    ExtrudedRing { ring: &'a [Vec2], z_band: (f64, f64) },
    DiscArray { centers: &'a [Vec2], radius: f64, z_band: (f64, f64) },
    BatteryAssembly { battery: &'a MechanicalBattery, z_center: f32, pose: Option<Pose3> },
}

struct HardwareProxySpec<'a> {
    proxy_id: String,
    shape_key: ProxyShapeKey,
    pose: CachedProxyPose,
    explosion_group: Option<ExplosionGroup>,
    primitive: ProxyPrimitive<'a>,
}

/// Single source of truth: cache lookup checks `(spec.proxy_id, spec.shape_key)` first
/// and only calls `spec.build_mesh()` on cache miss. Keys and meshes cannot drift.
fn lower_hardware_proxies<'a>(
    item_id: &str,
    geometry: &'a PlacementGeometry,
    mirrored: bool,
) -> Vec<HardwareProxySpec<'a>>;
```

#### D. Canonical Placement UI Summary Types
Consolidate `PlacementDiffSummary`, `PlacementBlockerRow`, `PlacementStaleReason`, and `PlacementHalf` into one canonical module `web/crates/case/src/placement_types.rs` imported by both `case_viewport/placement_draft.rs` and `mechanical_settings/hardware_placement.rs`, deleting the duplicate definitions and the conversion glue in `mechanical_settings.rs:496-506`.

---

### 3.3 Two-Tier `BodyOp` Meshing Architecture & Live Parametric Sliders (Pillar 4)

#### Why Tier 1 Lives in `boardstudio-body-preview` Inside `mechanical-worker` (Decision Record)

| Criterion | Option A: Keep Tier 1 in `cad-worker` (`cad/core::layered::preview`) | **Option B (CHOSEN): `boardstudio-body-preview` in `mechanical-worker`** |
|---|---|---|
| Worker hops per slider tick | **2 hops** (`Main → MechWorker → Main → CadWorker → Main`), 2× `PreparedCaseAssemblyIR` JSON encode/decode (~10–15 ms wasted + LoAF risk) | **1 hop** (`Main → MechWorker → Main`), tiny `< 200 B` patch in, transferable binary `Float32Array` out (**0 JSON mesh copy**) |
| Replaces `case_draft_preview.rs`? | **No** (still needs cold-start fallback before `cad-worker` boots → remains 3 meshers) | **Yes** (`MechanicalWorker` emits Tier 1 `BodyOp` meshes with `MechanicalResolution` + companion half → collapses **4 → 2 meshers**) |
| Handles `SubtractSlopedPocket` & `CrossBore`? | **No** (bails out at `preview.rs:73-79`) | **Yes** (all 11 `BodyOp` variants handled cleanly in ~950 LOC) |
| External dependencies / WASM size | Keeps `cavalier_contours` + `2,209` LOC duplicate boolean stack in `cad-wasm` | **0 new crates** (`boardstudio-contracts`, `i_overlay`, `lyon_tessellation` are **already linked** into `mechanical-worker`); **shrinks `cad-wasm`** by deleting `2,209` LOC! |

#### Tier 1 (`boardstudio-body-preview`) Scope & Algorithm
New workspace crate `core/crates/body-preview`:
- **Dependencies:** `boardstudio-contracts`, `i_overlay = "=9.0.0"`, `lyon_tessellation = "=1.0.22"` (zero `cavalier_contours`, zero `cad/core` dep, `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`).
- **Input:** `&CaseBody` (`ops: &[BodyOp]`, `pose: Pose3`, `id`, `name`, `allow_multi_shell`) — 100% `BodyOp`-only IR.
- **Pipeline:**
  1. **Flat-sheet single-band short-circuit:** When `ops` is `[BodyOp::Extrude { outer, holes, z_min, z_max, .. }]`, tessellate arcs to chord tolerance `0.02 mm`, triangulate caps directly via `lyon_tessellation`, emit vertical walls + analytic outline crease edges (`< 0.5 ms` — retires `preview_flat_sheet_mesh`).
  2. **2.5D Z-Band Sweep (`Extrude`, `UnionPrism`, `SubtractPrism`, `UnionCylinder`, `SubtractCylinder`, `SubtractCone`, `StepRabbet`):**
     - Partition sorted Z breakpoints; batch consecutive same-polarity ops per Z-band via `i_overlay` `FillRule::NonZero` (`IntPoint<i32>` fast path — already proven 5–10× faster than `cavalier_contours` in WASM32).
     - Cache band prefix profiles across identical op masks; emit planar caps (`lyon_tessellation`), vertical/frustum wall quads, and analytic crease edges (angle threshold matching exact B-rep edges).
  3. **3D Sculpting Ops (all supported, zero bailouts):**
     - **`ClipPlane`:** Half-space triangle clip + ear/Delaunay (`lyon_tessellation`) planar cap over the intersection loop in the plane's orthonormal frame.
     - **`PerimeterChamfer`:** 45° outer-boundary bevel strip on the top/bottom band perimeter.
     - **`SubtractSlopedPocket`:** Partition bands across `[min_floor_z, z_max]`, subtract `ring` above `max_floor_z`, clip vertical pocket wall quads against `dot(p - floor_origin, floor_normal) == 0`, and triangulate the projected sloped floor cap.
     - **`CrossBore`:** Intersect finite 24-gon cylindrical cutter `(origin, axis, radius, depth)` with exterior/cavity wall faces via planar entry/exit loop cutout + internal bore tube quads (falling back to solid-with-bore-ring edge cues only if an oblique bore grazes a curved fillet — never failing preview).
  4. Apply `Pose3` once at vertex emission; pack into `PreviewBodiesPacket` binary transferable (`positions`, `normals`, `edge_starts`, `edge_ends` `Float32Array`s).

#### Tier 2 (`cad/core` Exact B-Rep Authority)
- Runs in `cad-worker` on settled accepted revisions (`CadOperation::Exact`, `ExportStep`, `ExportStl`, `AnalyzeGeneratedBody`).
- Remains the sole source of exact B-rep `ExactModel`, STEP AP214, verified STL, and collision qualification (ADR-0015, ADR-0016).
- Deletes `cad/core/src/layered/preview.rs`, `preview/*`, `preview_flat_sheet_mesh`, and `cad/wasm::preview_mesh_only_timed`.

#### Continuous Parametric Slider Lifecycle (`preview_edit` → Single Commit)

```rust
// core/crates/mechanical-compilers/src/preview.rs

/// Typed ephemeral preview override for continuous parametric sliders.
/// Evaluated purely in `mechanical-worker` without mutating `Session::accepted` or Undo history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MechanicalPreviewPatch {
    WallThickness(f64),
    BottomThickness(f64),
    Clearance(f64),
    PlateThickness(f64),
    TypingAngleDeg(f64),
    TentingAngleDeg(f64),
    FrontChinHeightMm(Option<f64>),
    TopChamferMm(f64),
    BottomChamferMm(f64),
    BezelTopHeightMm(f64),
    TrayRimHeightMm(Option<f64>),
    BatteryAngleDeg(f64),
}

pub struct PreviewCompileOptions {
    /// Preview-only contour chord simplification tolerance (`0.05 mm` for XY offset
    /// sliders on dense >256-vert contours; `0.0` for sculpting/Z-only sliders and
    /// all accepted commits). Strictly ephemeral — never enters accepted `ProjectDoc`,
    /// `MechanicalAssembly`, STEP, STL, or qualification.
    pub xy_outline_simplify_mm: f64,
}
```

#### End-to-End Sequence Diagram (Live Parametric Slider → Exact Settle)

```mermaid
sequenceDiagram
    participant UI as ParametricSliderField (Case UI)
    participant Ctrl as CaseParametricPreviewController
    participant MechW as MechanicalWorker (Cached Doc + Tier 1)
    participant GPU as Renderer (WebGL2 patchBodies)
    participant Session as Runtime / Session (Core Authority)
    participant CadW as CadWorker (Tier 2 Exact B-Rep)

    Note over UI,GPU: Continuous Slider Drag (0 Undo entries, 0 IDB writes, 0 WARM_POOL pollution)
    UI->>Ctrl: on_preview(value) [pointermove / arrow key]
    Ctrl->>GPU: set_interactive(true) [disable 2x2 SSAA during scrub]
    Ctrl->>MechW: PreviewParametric { epoch, base_rev, target, patch } (< 200 B, supersedes queued)
    MechW->>MechW: Clone cached Doc + apply patch
    MechW->>MechW: resolve_preview_bodies (skip DFM/motion/inputs; reuse outline_prep)
    MechW->>MechW: boardstudio-body-preview::mesh_body (all 11 BodyOp variants)
    MechW-->>Ctrl: Transferable ArrayBuffer PreviewBodiesPacket (bodies + battery + stack)
    Ctrl->>GPU: BodyPatch::plan -> patchBodies (2-10 ms, warm_scene_key = None)

    Note over UI,CadW: Pointer Release (1 atomic Undo commit, seamless exact upgrade)
    UI->>Ctrl: on_commit(final_value)
    Ctrl->>GPU: set_interactive(false) [keep last preview mesh visible — 0 snap-back]
    Ctrl->>Session: Runtime::commit(ApplyMechanicalEdit) [< 0.2 ms, 1 revision, 1 Undo]
    Session->>MechW: MechanicalRequest (full resolve_accepted + Tier 1 meshes)
    MechW-->>Session: MechanicalResolution + Tier 1 FastPreview meshes
    Session->>GPU: BodyPatch::plan -> patchBodies (settled FastPreview, data-case-fidelity="fast-2.5d")
    Session->>CadW: CadOperation::Exact (per-body LRU cache + Tier 2 B-Rep)
    CadW-->>Session: Exact bodies + analytic edges (warm ExactModel for STEP/STL/collision)
    Session->>GPU: BodyPatch::plan -> patchBodies (Exact, data-case-fidelity="exact", 0 flash)
```

### 3.4 Explicit Interactive Frame & LoAF Budgets (Release WASM in Chrome)

| Interaction / Metric | Macro 12 | Studio 60 | Split 42 (130 models) |
|---|---:|---:|---:|
| **Sculpting / Z slider frame** (`typing_angle`, `tenting_angle`, `front_chin`, `bottom_thickness`, `bezel_top`, `rim_height`, `chamfers`) — worker + `patchBodies` | **< 12 ms** (60 FPS) | **< 16 ms** (60 FPS) | **< 24 ms** (40–60 FPS) |
| **XY offset slider frame** (`wall_thickness`, `clearance`, preview `ε = 0.05 mm`) — worker + `patchBodies` | **< 14 ms** (60 FPS) | **< 18 ms** (55+ FPS) | **< 35 ms** (30–45 FPS) |
| **Main-thread cost per slider tick** (message decode + `BodyPatch::plan` + `patchBodies`) | **< 3.5 ms** | **< 4.5 ms** | **< 12 ms** |
| **Main-thread `maxLoafMs` during continuous 20-step slider scrub** | **< 50 ms** | **< 50 ms** | **< 65 ms** (zero regressions vs baseline) |
| **Battery drag/rotate live frame** (`PlacementEvaluator` + `HardwareProxySpec` + `set_live_preview`) | **< 2 ms** | **< 3 ms** | **< 4 ms** |
| **Battery commit GPU update** (`BodyPatch::plan` → `patchBodies`, `sceneSubmissions` delta = 1 patch, 0 `setScene`) | **< 4 ms** | **< 5 ms** | **< 12 ms** |
| **`build_live_snapshot` on drag start** (reading compiler `LivePlacementContext`) | **< 0.1 ms** | **< 0.1 ms** | **< 0.5 ms** |
| **Cold Case entry to Tier 1 `FastPreview`** (single `MechanicalWorker` hop, 0 main-thread draft meshing) | **< 80 ms** | **< 120 ms** | **< 380 ms** (`raf1`/`raf2` non-blocking; `settleMaxLoafMs` non-regressing) |

---

## 4. Multi-Wave Execution Plan

### Mandatory Build Lock & Orchestration Rules (All Waves)
1. **Shared build lock & shallow `TMPDIR`** for every Cargo / Python / Chrome command:
   ```bash
   exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
   export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
   ```
2. **Wave sequencing:** Execute strictly sequentially (`3A` → `3B` → `3C` → `3D` → `3E`). Within each wave, launch the 2 strictly file-disjoint worktree lanes in parallel (`delegate_task`, `isolation: "worktree"`, `mode: "async"`, spread across providers per `docs/agents/model-routing.md`: e.g. Lane 1 Antigravity Hydrogen `high`, Lane 2 Claude Opus 5.5 `medium` or Muse Wonder `high`).
3. **Delegate gate discipline:** Parallel worktree lanes run ONLY fast crate-scoped checks (`cargo test -p ...`, `cargo clippy -p ...`, `cargo check --target wasm32-unknown-unknown -p ...`) so parallel lanes never starve `boardstudio-build.lock`.
4. **Immediate worktree hygiene:** Immediately `git worktree remove <path>` after merging each lane commit; verify `df -h .` keeps `> 50 GiB` free.
5. **Mandatory read-only wave review:** After merging each wave and passing the intermediate gate, wait for all Cargo/browser processes to exit, then launch **Codex Sol** (`codex / gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`, `mode: "async"`) for a read-only diff & invariant review. Fix all Blocker/High/Medium findings before advancing to the next wave.

---

### Wave 3A: Compiler-Emitted `LivePlacementContext` (Eliminate `BodyOp` Scraping)

**Goal:** Emit `LivePlacementContext` directly from the mechanical compiler on `MechanicalAssembly` and collapse `live_interference/snapshot.rs` from 747 LOC → ~130 LOC with zero `BodyOp`/ID scraping and exact `battery_underside_plane`.

#### Coordinator Prep Commit (`3A-Prep`)
- **Owned files:**
  - `core/crates/model/src/model/mechanical.rs`
  - `core/crates/mechanical-base/src/mechanical/profiles.rs` (`empty_assembly` sets `live_placement: None`)
- **Changes:** Add `LivePlacementContext`, `LiveKeepout`, `LiveKeepoutKind`, `LiveStackDatums`, `LiveGasketContext`, `LiveGasketTower`, `LiveMagneticShell`, `SlopedPlaneSpec` and `pub live_placement: Option<LivePlacementContext>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`) on `MechanicalAssembly`.
- **Verify & Commit:** `cargo test -p boardstudio-model -p boardstudio-core-mechanical-base` → commit `feat(model): add runtime LivePlacementContext schema on MechanicalAssembly`.

#### Parallel Lanes (Strictly File-Disjoint)

| Lane | Strictly Owned Files | Concrete Deliverables | Lane Verification |
|---|---|---|---|
| **3A-1: Compiler Emission** | `core/crates/mechanical-base/src/mechanical/keepouts.rs`<br>`core/crates/mechanical-base/src/mechanical/gasket/internal/{assembly.rs,styles.rs,state.rs}`<br>`core/crates/mechanical-compilers/src/{compilers.rs,compilers/gasket.rs,compilers/sculpting.rs,compilers/sculpting/wedge.rs,resolve.rs}` | 1. Add `KeepoutMap::to_live_keepouts(&self) -> Vec<LiveKeepout>` in `keepouts.rs`.<br>2. Thread `live_gasket: Option<LiveGasketContext>`, `live_magnetic_shell: Option<LiveMagneticShell>`, and `outer_shell_contours: Vec<Contour>` out of `gasket/internal/{assembly.rs,styles.rs}` and `compilers/gasket.rs` onto `CompiledEnclosure` (even when compilation blocks early — using the compiler's real envelope, tower, alignment-interior, magnet-pocket, and gasket-seat data directly!).<br>3. Return `(Option<Pose3>, Option<SlopedPlaneSpec>)` from `sculpting/wedge.rs::apply_typing_wedge` so `resolve.rs` publishes the exact board-bounded `SlopedPlaneSpec` on `live_placement.battery_underside_plane`.<br>4. Populate `resolver.result.live_placement = Some(...)` in `resolve.rs` (before early-return blocked exits as well as normal completion). | `cargo test -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers`<br>`cargo clippy -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers --all-targets -- -D warnings` |
| **3A-2: `live_interference` Cutover** | `core/crates/mechanical/src/mechanical/live_interference/{snapshot.rs,types.rs,lowering.rs,geometry.rs,tests.rs}`<br>`core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs` | 1. Rewrite `snapshot.rs::build_live_snapshot_impl` to read `assembly.live_placement` directly (mapping `LiveKeepout`, `LiveStackDatums`, `LiveGasketContext`, `LiveMagneticShell`, `SlopedPlaneSpec` into `LiveClearanceSnapshot`, merging authored/suggested mounts & supports).<br>2. Delete `derive_magnetic_shell`, `derive_gasket_tower`, `derive_gasket_pads`, `gasket_envelope_dims`, `fallback_outer_offset`, `assembly_outer_rings`, and all calls to `gasket_board_outline`, `resolve_frame_contours`, `build_keepouts`, and `tessellate_exact_ring` in `snapshot.rs`.<br>3. Use `SlopedUnderside::from_plane(spec.origin, spec.normal)` + `floor_offset_mm` for `battery_sloped_plane`.<br>4. Verify all existing `live_interference/tests.rs` and `placement_draft_tests.rs` (including blocked-assembly tests at `L1714-1723`) pass with 100% parity; add regression tests pinning exact `SlopedPlaneSpec` Z-offset and zero-recompute snapshot speed. | `cargo test -p boardstudio-core-mechanical`<br>`cargo clippy -p boardstudio-core-mechanical --all-targets -- -D warnings` |

#### Wave 3A Coordinator Merge & Gate
1. Merge `3A-1` and `3A-2`, immediately `git worktree remove` both worktrees.
2. Run under FD-9 lock:
   ```bash
   cargo fmt --all --check
   python3 scripts/check.py repo tooling
   python3 scripts/check.py quick
   cargo test -p boardstudio-core-mechanical -p boardstudio-core-mechanical-compilers -p boardstudio-web-layout
   ```
3. Verify `snapshot.rs` is `<= 160` code lines and contains zero occurrences of `"alignment-interior:"`, `"tower:"`, `"tadpole-stem"`, `BodyOp::`, or `gasket_board_outline`.
4. Run read-only **Codex Sol** review (`isolation: "shared"`), resolve findings, commit.

---

### Wave 3B: Single `PlacementDraft` Drag Pipeline, `HardwareProxySpec` & Live Battery + Incremental `BodyPatch`

**Goal:** Retire Wave H direct drag (`case_live_preview.rs:49-682`), unify hardware proxies onto `HardwareProxySpec`, deduplicate placement UI types, add first-class live battery drag/rotate preview, and make battery edits patch incrementally via `BodyPatch::plan` (`< 10 ms`) across Assembled, Exploded, and Section views.

#### Coordinator Prep Commit (`3B-Prep`)
- **Owned files:**
  - `core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs`
  - `core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs`
  - `web/crates/ui-shared/src/viewport_3d/battery_mesh.rs` (NEW, ~190 LOC)
  - `web/crates/ui-shared/src/viewport_3d.rs` (export `pub mod battery_mesh;`)
  - `web/crates/case/src/placement_types.rs` (NEW, ~150 LOC — canonical `PlacementDiffSummary`, `PlacementBlockerRow`, `PlacementStaleReason`, `PlacementHalf`)
  - `web/crates/case/src/lib.rs` (add `mod placement_types;`)
- **Changes:**
  1. Add `PlacementItem::Battery { battery: MechanicalBattery }`, `BatteryProxyGeometry`, `PlacementGeometry::Battery(BatteryProxyGeometry)`, `PlacementDraft::set_battery_pose`, `PlacementEvaluator` battery evaluation (using `LivePlacementContext::battery_underside_plane` to compute exact sloped `Pose3`), and `commit_edits()` lowering to `MechanicalChange::SetBattery`.
  2. Port `renderer/src/wasm/scene.rs:1014-1260`'s battery layout & 4-part vertex-colored box builder (`pouch`, `seal`, `cable`, `plug`, `id = "battery"`, `explosion_group = Some("battery")`) + its `battery_rotation_tests` cleanly into `web/crates/ui-shared/src/viewport_3d/battery_mesh.rs`.
  3. Define single canonical `PlacementDiffSummary`, `PlacementBlockerRow`, `PlacementStaleReason`, `PlacementHalf` in `web/crates/case/src/placement_types.rs`.
- **Verify & Commit:** `cargo test -p boardstudio-core-mechanical -p boardstudio-web-ui-shared` → commit `feat(case): add PlacementItem::Battery, shared battery_mesh builder, and canonical placement_types`.

#### Parallel Lanes (Strictly File-Disjoint)

| Lane | Strictly Owned Files | Concrete Deliverables | Lane Verification |
|---|---|---|---|
| **3B-1: Battery Body Projection & Incremental `BodyPatch`** | `web/crates/ui-shared/src/viewport_3d/host/scene/case_projection.rs`<br>`web/crates/ui-shared/src/viewport_3d/host/scene/tests.rs`<br>`web/crates/host/src/renderer_host/body_patch.rs`<br>`web/crates/host/src/renderer_host/web/packets.rs`<br>`renderer/src/wasm/{scene.rs,input.rs}` | 1. In `case_projection.rs`, build `"battery"` via `battery_mesh::build_battery_mesh` and append it to `bodies` + `body_hashes` (`explosion_group = Some("battery")`); stop inserting `header["battery"]`. Update `host/scene/tests.rs`.<br>2. In `body_patch.rs`, delete `"battery"` from `FIELDS` and delete `battery_elevation_matches`; allow unchanged `view` in `["assembled", "exploded", "section"]` and unchanged `hidden` arrays in `authored_scene_matches`. Update `body_patch.rs` tests to assert battery move/yaw/pose/elevation/add/remove ALL produce `Some(BodyPatch)`!<br>3. In `packets.rs:body_patch_packet`, forward `"hidden"` when present.<br>4. In `renderer/src/wasm/{scene.rs,input.rs}`, remove `append_battery`, `append_battery_posed`, `battery_layout`, `BatteryInput`, and migrated `battery_rotation_tests` (~575 LOC removed from `renderer`). | `cargo test -p boardstudio-renderer -p boardstudio-web-host -p boardstudio-web-ui-shared`<br>`cargo check --target wasm32-unknown-unknown -p boardstudio-renderer -p boardstudio-web-host -p boardstudio-web-ui-shared`<br>`cargo clippy -p boardstudio-renderer -p boardstudio-web-host -p boardstudio-web-ui-shared --all-targets -- -D warnings` |
| **3B-2: Collapse Wave H Drag + `HardwareProxySpec` + Live Battery Drag + Dedup UI** | `web/crates/case/src/case_live_preview.rs`<br>`web/crates/case/src/case_viewport.rs`<br>`web/crates/case/src/case_viewport/gesture.rs`<br>`web/crates/case/src/case_viewport/placement_draft.rs`<br>`web/crates/case/src/mechanical_settings.rs`<br>`web/crates/case/src/mechanical_settings/hardware_placement.rs`<br>`web/crates/case/src/mechanical_settings/tests.rs` | 1. Delete ALL Wave H direct-drag code in `case_live_preview.rs:49-682` (`LiveDragKind`, `LivePending`, `ProxyBaseline`, `ProxySpec`, `CaseLiveCapture`, `capture_live`, `is_case_pose_only_compatible`, `evaluate_live`, `build_case_live_frame`, `worst_callout`) and `gesture.rs:59-73, 153-226, 411-639`.<br>2. Replace `proxy_descriptors`, `describe_geometry`, `build_*_meshes`, and string shape keys in `case_live_preview.rs` with single `HardwareProxySpec` + `ProxyShapeKey` + `ProxyPrimitive` (including `BatteryAssembly` via `battery_mesh::build_battery_mesh` and `CachedProxyPose::Rigid3d(Pose3)`).<br>3. Add `DraftCommitMode::{SessionDeferred, InstantOnRelease}` to `PlacementDraftController` so dragging ANY handle (gasket, mount, magnet pocket, magnetic rail, **battery move/rotate**) outside explicit placement mode opens an ephemeral single-item draft, drives live proxies + red/amber interference tints + callout on Move, and commits atomically on End (or discards on Cancel/Escape).<br>4. Delete duplicate `PlacementDiffSummary`, `PlacementBlockerRow`, `PlacementStaleReason` in `placement_draft.rs` & `hardware_placement.rs`; import canonical types from `crate::placement_types` and remove conversion glue in `mechanical_settings.rs:496-506`. | `cargo test -p boardstudio-web-case`<br>`cargo check --target wasm32-unknown-unknown -p boardstudio-web-case`<br>`cargo clippy -p boardstudio-web-case --lib --tests -- -D warnings` |

#### Wave 3B Coordinator Merge & Gate
1. Merge `3B-1` and `3B-2`, immediately `git worktree remove` both worktrees.
2. Run under FD-9 lock:
   ```bash
   cargo fmt --all --check
   python3 scripts/check.py repo tooling
   python3 scripts/check.py quick
   python3 scripts/run-drag-browser.py --suite case-live
   python3 scripts/run-drag-browser.py --suite case-placement
   ```
3. Run read-only **Codex Sol** review (`isolation: "shared"`), resolve findings, commit.

---

### Wave 3C: Unified Tier 1 Fast `BodyOp` Preview Mesher (`boardstudio-body-preview`)

**Goal:** Build the single pure-Rust Tier 1 `BodyOp` preview mesher handling all 11 `BodyOp` variants (`Extrude`, `UnionPrism`, `SubtractPrism`, `UnionCylinder`, `SubtractCylinder`, `SubtractCone`, `StepRabbet`, `ClipPlane`, `PerimeterChamfer`, `SubtractSlopedPocket`, `CrossBore`) + `Pose3` + analytic crease edges, verified against exact B-rep parity fixtures and native speed targets.

#### Coordinator Prep Commit (`3C-Prep`)
- **Owned files:**
  - `Cargo.toml` (add `"core/crates/body-preview"` to workspace `members` — automatically covered by `core/crates/*` glob! Verify `cargo metadata` picks it up without manifest warnings.)
  - `core/crates/body-preview/Cargo.toml` (NEW — deps: `boardstudio-contracts`, `i_overlay = "=9.0.0"`, `lyon_tessellation = "=1.0.22"`, dev-dep: `boardstudio-core-mechanical-compilers` / fixtures)
  - `core/crates/body-preview/src/lib.rs` (NEW — public API: `PreviewMesh`, `PreviewOptions`, `mesh_body(&CaseBody, PreviewOptions) -> Result<PreviewMesh, String>`, module declarations, `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`)
- **Verify & Commit:** `cargo check -p boardstudio-body-preview` → commit `feat(body-preview): scaffold boardstudio-body-preview Tier 1 BodyOp mesher crate`.

#### Parallel Lanes (Strictly File-Disjoint)

| Lane | Strictly Owned Files | Concrete Deliverables | Lane Verification |
|---|---|---|---|
| **3C-1: 2.5D Band Engine, Triangulation & Analytic Edges** | `core/crates/body-preview/src/{rings.rs,bands.rs,triangulate.rs,edges.rs}` | 1. `rings.rs`: Arc-aware `ExactRing` tessellation (`0.02 mm` chord error, 32-gon cylinders/cones), CCW outer / CW hole normalization, `IntPoint<i32>` fast-path `i_overlay` `FillRule::NonZero` union/difference/offset (`StepRabbet`).<br>2. `bands.rs`: Single-band flat-sheet fast path (`[BodyOp::Extrude { .. }]` → `< 0.5 ms`); sorted Z-breakpoint band sweep with prefix-profile caching across identical active-op masks; cone frustum interpolation across band endpoints.<br>3. `triangulate.rs`: `lyon_tessellation` planar cap triangulation (outer + holes) + outward-wound vertical/frustum wall quads + `Pose3` vertex/normal transform.<br>4. `edges.rs`: Analytic feature/crease edge emission (`edge_starts`, `edge_ends`) directly from ring boundaries & sharp dihedral seams (skipping renderer CPU edge-extraction completely!). | `cargo test -p boardstudio-body-preview`<br>`cargo clippy -p boardstudio-body-preview --all-targets -- -D warnings` |
| **3C-2: 3D Sculpting Ops (`ClipPlane`, `PerimeterChamfer`, `SubtractSlopedPocket`, `CrossBore`) & Parity Suite** | `core/crates/body-preview/src/{clip.rs,chamfer.rs,sloped_pocket.rs,cross_bore.rs}`<br>`core/crates/body-preview/tests/parity_and_perf.rs` | 1. `clip.rs`: Exact half-space triangle clipping + planar intersection-loop cap triangulation (`lyon_tessellation` in plane basis).<br>2. `chamfer.rs`: 45° outer-perimeter bevel generation on top/bottom bands.<br>3. `sloped_pocket.rs`: Full `BodyOp::SubtractSlopedPocket` support (band subtraction above floor max-Z, floor-plane wall quad clipping, projected sloped floor cap).<br>4. `cross_bore.rs`: Full `BodyOp::CrossBore` support (24-gon cylindrical bore cutter along `(origin, axis, depth)`, wall entry/exit loop cutout + internal cylinder tube quads, conservative fallback only on curved-fillet grazes).<br>5. `parity_and_perf.rs`: Validates watertight bounding-box / volume / feature parity across Macro 12, Studio 60, Split 42, wedged battery (`SubtractSlopedPocket`), cross-bored (`CrossBore`), gasket + magnetic rails, and measures release native latency (`< 5 ms` Macro 12/Studio 60, `< 15 ms` Split 42). | `cargo test --release -p boardstudio-body-preview`<br>`cargo check --target wasm32-unknown-unknown -p boardstudio-body-preview`<br>`cargo clippy -p boardstudio-body-preview --all-targets -- -D warnings` |

#### Wave 3C Coordinator Merge & Gate
1. Merge `3C-1` and `3C-2`, wire `clip` / `chamfer` / `sloped_pocket` / `cross_bore` into `lib.rs::mesh_body` if needed, `git worktree remove` both worktrees.
2. Run under FD-9 lock:
   ```bash
   cargo fmt --all --check
   cargo test --release -p boardstudio-body-preview
   cargo clippy -p boardstudio-body-preview --all-targets -- -D warnings
   cargo check --target wasm32-unknown-unknown -p boardstudio-body-preview
   ```
3. Run read-only **Codex Sol** review (`isolation: "shared"`), resolve findings, commit.

---

### Wave 3D: Wire Tier 1 Into `MechanicalWorker` & Retire Legacy Meshers (4 → 2)

**Goal:** Deliver Tier 1 `BodyOp` preview meshes straight from `mechanical-worker` (for cold start, accepted commits, and split companion halves) via binary transferable `ArrayBuffer` packets, and **delete** both `web/crates/case/src/case_draft_preview.rs` (+ `draft_mesh/{prism,triangulate,edges}.rs`) and `cad/core/src/layered/preview*` (+ `preview_flat_sheet_mesh`).

#### Coordinator Prep Commit (`3D-Prep`)
- **Owned files:**
  - `web/crates/worker-host/Cargo.toml` (add `boardstudio-body-preview` to `mechanical` feature)
  - `web/crates/worker-host/src/accepted_mechanical/preview_packet.rs` (NEW — compact binary encoder/decoder for `Vec<CadBodyMesh>` transferable buffers, matching `board_packet.rs` framing)
  - `web/crates/runtime/src/case_generation_lifecycle.rs` (replace `CaseSceneFidelity::Draft` with `CaseSceneFidelity::FastPreview` alongside `CaseSceneFidelity::Exact`; keep `is_exact()` strict for export/collision/handles gating, while `FastPreview` is warm-cacheable and `BodyPatch`-able!)
  - `web/crates/ui-shared/src/viewport_3d/host/scene.rs` & `warm_key.rs` (update `CaseSceneFidelity` enum variants)
- **Verify & Commit:** `cargo check -p boardstudio-web-worker-host --features mechanical -p boardstudio-web-runtime -p boardstudio-web-ui-shared` → commit `feat(worker-host,runtime): add binary Tier 1 preview packet and FastPreview fidelity tier`.

#### Parallel Lanes (Strictly File-Disjoint)

| Lane | Strictly Owned Files | Concrete Deliverables | Lane Verification |
|---|---|---|---|
| **3D-1: `MechanicalWorker` Tier 1 Delivery & Delete `case_draft_preview.rs`** | `web/crates/worker-host/src/accepted_mechanical.rs`<br>`web/crates/runtime/src/{mechanical_worker.rs,runtime/sources/accepted_mechanical.rs,runtime/exports.rs,runtime/exports_tests.rs,runtime/case_reliability_tests.rs}`<br>`web/crates/case/src/case_draft_preview.rs` **(DELETE)**<br>`web/crates/case/src/draft_mesh/{mod.rs,prism.rs,triangulate.rs,edges.rs}` **(DELETE `prism.rs`, `triangulate.rs`, `edges.rs`; keep/inline `proxy.rs`)**<br>`web/crates/case/src/{lib.rs,case_viewport.rs,cad_presentation/panel.rs,cad_presentation/auto_generation.rs}` | 1. In `accepted_mechanical.rs`, after `resolve_accepted_timed` produces `assembly`, mesh `assembly.case.bodies` via `boardstudio_body_preview::mesh_body` and stream the binary `PreviewBodiesPacket` alongside `MechanicalResolution` (plus support a `CompanionPreview` request for split companion halves — **eliminating** the synchronous main-thread `resolved_mechanical_cached` call at `case_viewport.rs:1003`!).<br>2. Publish `MechanicalWorker`'s Tier 1 `FastPreview` `CadScene` in `Runtime` immediately on arrival (`data-case-fidelity="fast-2.5d"`), then upgrade to `cad-worker` Tier 2 `Exact` (`data-case-fidelity="exact"`) via `BodyPatch::plan` (`patchBodies`, `< 10 ms`) without flashing or dropping retained scenes on `Durability::Saving`.<br>3. **Delete** `case_draft_preview.rs` and `draft_mesh/{prism,triangulate,edges}.rs` completely (preserving `proxy.rs` for `HardwareProxySpec`).<br>4. Update `panel.rs:289-299` to report `"fast-2.5d"` for `CaseSceneFidelity::FastPreview` and `"exact"` for `CaseSceneFidelity::Exact` (preserving `scripts/run-drag-browser.py:949`!). | `cargo test -p boardstudio-web-worker-host --features mechanical`<br>`cargo test -p boardstudio-web-runtime -p boardstudio-web-case`<br>`cargo check --target wasm32-unknown-unknown -p boardstudio-web-worker-host --features mechanical -p boardstudio-web-runtime -p boardstudio-web-case`<br>`cargo clippy -p boardstudio-web-runtime -p boardstudio-web-case --lib --tests -- -D warnings` |
| **3D-2: Retire `cad/core::layered::preview*` & `preview_flat_sheet_mesh`** | `cad/core/src/lib.rs`<br>`cad/core/src/layered.rs`<br>`cad/core/src/layered/build.rs`<br>`cad/core/src/layered/preview.rs` **(DELETE)**<br>`cad/core/src/layered/preview/` **(DELETE ENTIRE DIR)**<br>`cad/core/src/layered/tests/layered_preview.rs` **(DELETE)**<br>`cad/core/src/layered/tests/flat_sheet.rs` **(DELETE)**<br>`cad/core/src/{export_tests.rs,layered/tests.rs}`<br>`cad/core/examples/case_export_bench.rs`<br>`cad/wasm/src/model/{generated.rs,generated/cache.rs,generated/tests.rs}`<br>`web/crates/worker-host/src/{cad_jobs.rs,cad_jobs/validation.rs,cad_worker/dispatch.rs,cad_worker/protocol.rs}` | 1. **Delete** `cad/core/src/layered/preview.rs`, `cad/core/src/layered/preview/*` (`2,209` prod LOC), `tests/layered_preview.rs` (`931` LOC), and `tests/flat_sheet.rs` (`229` LOC).<br>2. Remove `preview_layered_mesh` from `cad/core/src/lib.rs`, and remove `is_pure_flat_sheet` / `preview_flat_sheet_mesh` from `cad/core/src/layered/build.rs`.<br>3. Remove `preview_mesh_only_timed` and `allow_fast_preview` from `cad/wasm/src/model/{generated.rs,generated/cache.rs}` (`preview_body_json` always returns exact B-rep; `cad-worker` stays 100% Tier 2 Exact!).<br>4. Clean up `preview_body_ids` / `allow_fast_preview` case-preview branches in `worker-host/src/cad_worker/dispatch.rs` (preserving `CadOperation::Preview` for keycap batches!).<br>5. Format modified `cad/` files surgically with `rustfmt <files>`. | `cd cad && cargo test --profile cad-test --workspace`<br>`cd cad && cargo clippy --workspace --all-targets -- -D warnings`<br>`cargo check --target wasm32-unknown-unknown -p boardstudio-web-worker-host --features cad` |

#### Wave 3D Coordinator Merge & Gate
1. Merge `3D-1` and `3D-2`, immediately `git worktree remove` both worktrees.
2. **Mandatory CAD provider rebuild** before `quick` / browser tests (per `AGENTS.md`):
   ```bash
   exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
   export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
   python3 scripts/build-web.py --providers-only
   cargo fmt --all --check
   python3 scripts/check.py repo tooling
   python3 scripts/check.py quick
   python3 cad/scripts/test-cad-browser.py
   ```
3. Run read-only **Codex Sol** review (`isolation: "shared"`), resolve findings, commit.

---

### Wave 3E: Continuous Live Parametric Case Editing (`ParametricSliderField` + Ephemeral Worker Preview)

**Goal:** Unlock smooth, continuous live 3D preview while dragging parametric case dimensions (`Wall thickness`, `Bottom thickness`, `Clearance`, `Plate thickness`, `Typing angle`, `Tenting angle`, `Front chin height`, `Top chamfer`, `Bottom chamfer`, `Bezel top height`, `Tray rim height`, `Battery angle`) with **0 Undo churn**, **0 `WARM_POOL` pollution**, **`maxLoafMs < 65 ms`**, and **1 atomic Undo commit on release**.

#### Coordinator Prep Commit (`3E-Prep`)
- **Owned files:**
  - `core/crates/mechanical-compilers/src/preview.rs` (NEW, ~240 LOC)
  - `core/crates/mechanical-compilers/src/lib.rs` (export `pub mod preview;`)
- **Changes:**
  1. Define `MechanicalPreviewPatch`, `PreviewCompileOptions`, and `resolve_preview_bodies(document, contours, patch, options) -> PreviewCompileOutput { bodies, battery, battery_pose, stack, blocked, summary_diagnostic }`.
  2. Lightweight fast path:
     - Applies `patch` to a cloned `MechanicalConfiguration` (validating bounds via `ExteriorProfileSpec::validate` / `dimension_range`).
     - Reuses cached `outline_prep` (0 `i_overlay` work for sculpting/Z-only patches!).
     - For XY offset patches (`WallThickness`, `Clearance`) on dense contours (`> 256` vertices), applies bounded `ε = 0.05 mm` Douglas-Peucker simplification ONLY inside `resolve_preview_bodies` before `resolve_frame_contours` (`212 ms → < 6 ms` on Split 42 — never touching accepted `ProjectDoc` or canonical `core/` geometry!).
     - Compiles architecture + joints + ports + sculpting `BodyOp`s and **skips** `finalize_case_preparation`, `finalize_gasket_motion`, `finalize_manufacturing_checks`, `finalize_module_findings`, `finalize_mechanical_checks`, `finalize_descriptors_and_requirements`, `effective_inputs`, and `counterpart_inputs`.
- **Verify & Commit:** `cargo test --release -p boardstudio-core-mechanical-compilers preview` → commit `feat(mechanical-compilers): add lightweight resolve_preview_bodies for live parametric sliders`.

#### Parallel Lanes (Strictly File-Disjoint)

| Lane | Strictly Owned Files | Concrete Deliverables | Lane Verification |
|---|---|---|---|
| **3E-1: `MechanicalWorker` Cached-Doc Fast Preview & `Runtime` API** | `web/crates/worker-host/src/accepted_mechanical.rs`<br>`web/crates/runtime/src/mechanical_worker.rs`<br>`web/crates/runtime/src/runtime/sources/accepted_mechanical.rs`<br>`web/crates/runtime/src/runtime/state.rs` | 1. Cache the latest `(session_epoch, document.id, revision, ProjectDoc, Vec<BoardContours>, Option<CaseOutlineProjection>)` in `mechanical-worker` whenever `MechanicalWorkerFrame::Mechanical` runs.<br>2. Add `MechanicalWorkerFrame::PreviewParametric { session_epoch, base_revision, target, patch }`: looks up cached doc (falling back cleanly if cold), runs `resolve_preview_bodies` + `boardstudio_body_preview::mesh_body` + binary `PreviewBodiesPacket` transferable reply.<br>3. Expose `Runtime::request_parametric_preview(accepted, scope, patch) -> Result<ParametricPreviewFrame, String>` on `worker_lanes.mechanical` with `supersedes = true` (latest-wins coalescing — never queues a backlog!), epoch/revision guard, and **zero** mutation of `Session::accepted` or Undo history. | `cargo test -p boardstudio-web-worker-host --features mechanical -p boardstudio-web-runtime`<br>`cargo check --target wasm32-unknown-unknown -p boardstudio-web-worker-host --features mechanical -p boardstudio-web-runtime`<br>`cargo clippy -p boardstudio-web-runtime --lib --tests -- -D warnings` |
| **3E-2: `ParametricSliderField`, `CaseParametricPreviewController` & Inspector Wiring** | `web/crates/ui-shared/src/inspector_fields.rs`<br>`web/crates/case/src/parametric_preview.rs` (NEW, `<= 220` LOC)<br>`web/crates/case/src/{lib.rs,workspace.rs,case_viewport.rs}`<br>`web/crates/case/src/mechanical_settings/{controls.rs,sections.rs,exterior_profile.rs,architecture.rs,tray.rs}` | 1. Add `ParametricSliderField` in `ui-shared/src/inspector_fields.rs` composing `ui_primitives::ui::slider::Slider` + `NumericField` with `on_preview: EventHandler<f64>`, `on_commit: EventHandler<f64>`, `on_cancel: EventHandler<()>` (pointer drag, keyboard arrows/Home/End/PageUp/PageDown, Escape cancel, direct numeric input; zero `Closure::wrap`/`.forget()`!).<br>2. Build `CaseParametricPreviewController` in `case/src/parametric_preview.rs` with single-in-flight latest-wins loop (`in_flight` + `queued_patch` + monotonic `seq`, armed guard disarmed cleanly across awaits, cancelled on scope/revision change AND `use_drop`), toggling `RendererPageHost::set_interactive(true/false)` during active scrub.<br>3. Feed active `ParametricPreviewFrame` into `CaseViewportStage` projection with **`warm_scene_key: None`** (so `BodyPatch::plan` patches in `2–10 ms` without polluting `WARM_PROJECTION_CACHE` / `WARM_POOL`); retain last preview frame across pointer-up until the single `commit_edit`'s settled `FastPreview` lands (zero snap-back flash!); revert immediately on Escape or commit error.<br>4. Wire `ParametricSliderField` onto: `Wall thickness`, `Bottom thickness`, `Clearance`, `Plate thickness`, `Typing angle`, `Tenting angle`, `Front chin height`, `Top chamfer`, `Bottom chamfer`, `Bezel top height`, `Tray rim height`, and `Battery angle`. | `cargo test -p boardstudio-web-ui-shared -p boardstudio-web-case`<br>`cargo check --target wasm32-unknown-unknown -p boardstudio-web-ui-shared -p boardstudio-web-case`<br>`cargo clippy -p boardstudio-web-ui-shared -p boardstudio-web-case --lib --tests -- -D warnings` |

#### Wave 3E Coordinator Merge & Track 3 Final Closeout Gate
1. Merge `3E-1` and `3E-2`, immediately `git worktree remove` both worktrees.
2. Run the full verification & performance closeout suite under FD-9 build lock (see Section 5 below).
3. Wait for all Cargo/browser processes to exit, then run independent **Codex Sol** (`codex / gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) closeout review covering `c52789b3c..HEAD`. Fix all Blocker/High/Medium findings, re-verify, and commit.

---

## 5. Structural Hard Gates (`check_reduction.py`) & Performance Verification Matrix

### 5.1 Structural Hard Gate Command (Track 3 Closeout)

Run against Track 3's base commit (`c52789b3c`) after Wave 3E merges:

```bash
python3 docs/plans/clean-slate-reduction/check_reduction.py \
  --base c52789b3c --head HEAD \
  --advisory-loc --max-prod-delta 0 --target-prod-delta -2500 \
  --max-test-delta 0 --target-test-delta -1500 \
  --must-delete web/crates/case/src/case_draft_preview.rs \
  --must-delete web/crates/case/src/draft_mesh/prism.rs \
  --must-delete web/crates/case/src/draft_mesh/triangulate.rs \
  --must-delete web/crates/case/src/draft_mesh/edges.rs \
  --must-delete cad/core/src/layered/preview.rs \
  --must-delete cad/core/src/layered/preview \
  --must-delete cad/core/src/layered/tests/layered_preview.rs \
  --must-delete cad/core/src/layered/tests/flat_sheet.rs \
  --forbid-symbol CaseLiveCapture \
  --forbid-symbol LiveDragKind \
  --forbid-symbol LivePending \
  --forbid-symbol build_case_live_frame \
  --forbid-symbol build_draft_case_scene \
  --forbid-symbol preview_layered_mesh \
  --forbid-symbol preview_flat_sheet_mesh \
  --forbid-symbol preview_mesh_only_timed \
  --forbid-symbol derive_magnetic_shell \
  --forbid-symbol derive_gasket_tower \
  --forbid-symbol derive_gasket_pads \
  --forbid-symbol append_battery_posed \
  --max-file-lines core/crates/mechanical/src/mechanical/live_interference/snapshot.rs=180 \
  --max-file-lines web/crates/case/src/case_live_preview.rs=1400 \
  --max-file-lines web/crates/case/src/parametric_preview.rs=240 \
  --max-pattern 'core/crates/mechanical/src/mechanical/live_interference:BodyOp::=0' \
  --max-pattern 'web/crates/case/src/case_viewport.rs:resolved_mechanical_cached=0' \
  --max-pattern 'web/crates/case/src:Closure::wrap=0' \
  --max-relocation-ratio 0.55
```

*(Note: `--advisory-loc` enforces the `<= 0` anti-bloat floor on Prod/Test Rust LOC while keeping `-2,500` / `-1,500` as advisory observability targets. `LAYER-DIRECTION` is enforced automatically by `check_reduction.py` — ensuring zero upward `editor_session::` imports and zero lower-crate → `boardstudio-web-case` edges.)*

### 5.2 Expected Net Structural Simplification (Advisory Estimate)

| Area | Removed (Prod + Test) | Added (Prod + Test) | Net Delta |
|---|---:|---:|---:|
| `live_interference/snapshot.rs` scraper vs `LivePlacementContext` | `-620` | `+320` | `-300` |
| Wave H direct drag + mirrored proxy builders + duplicate placement UI types | `-1,350` | `+420` | `-930` |
| `renderer/src/wasm/scene.rs` battery special case → `ui-shared/battery_mesh.rs` | `-575` | `+290` | `-285` |
| `case_draft_preview.rs` + `draft_mesh/{prism,triangulate,edges}.rs` | `-1,863` | `0` | `-1,863` |
| `cad/core/src/layered/preview*` + `flat_sheet` + `cad/wasm` fast-preview plumbing | `-3,650` | `0` | `-3,650` |
| `boardstudio-body-preview` (unified Tier 1 mesher + parity suite) | `0` | `+1,450` | `+1,450` |
| Live parametric slider preview (`preview.rs` + worker lane + `ParametricSliderField` + controller) | `0` | `+850` | `+850` |
| **Campaign Track 3 Total** | **~`-8,058`** | **~`+3,330`** | **~`-4,728` LOC** |

### 5.3 Full Correctness & Performance Verification Matrix

All commands run under the FD-9 build lock (`exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`). Logs redirect to `.evidence/track3-<wave>-<check>.log`.

| Gate | Command | Pass Criteria |
|---|---|---|
| **Formatting & Repo Tooling** | `cargo fmt --all --check && python3 scripts/check.py repo tooling` | 0 warnings, 0 diffs, theme contrast & doc links pass |
| **Full Suite** | `python3 scripts/check.py` | All native tests, clippy (`deny(unwrap_used, expect_used)`), WASM tests, CAD browser, drag smoke, offline browser green |
| **Case Live & Placement Drag E2E** | `python3 scripts/run-drag-browser.py --suite case-live`<br>`python3 scripts/run-drag-browser.py --suite case-placement` | All gasket, mount, magnet pocket, magnetic rail, **and new battery move/rotate** live proxy + callout + undo assertions green (`data-case-fidelity` in `['fast-2.5d', 'exact']`) |
| **Release Build** | `python3 scripts/build-web.py` | Clean release `web/target/site` build; `cad-wasm` `.wasm` size **strictly smaller** than `c52789b3c` baseline (verified via `ls -lh` / `twiggy`) |
| **Workspace Multi-Run Medians (Chrome Release)** | `python3 scripts/bench-workspaces.py --scenario all --runs 3` | Across **Macro 12**, **Studio 60**, and **Split 42**: `raf1`, `raf2`, `maxLoafMs`, `settleMaxLoafMs`, and adjacent-tab sums (`Keycaps → Case`, `Layout 3D → Case`) **do not regress** vs `c52789b3c`; `sceneSubmissions: 0` on unedited Case return |
| **Parametric Slider & Battery Patch CDP Verification** | Run Chrome release CDP probe across **Macro 12**, **Studio 60**, **Split 42** (scrubbing `Typing angle` `0° → 7°` 15 ticks + `Wall thickness` `2.0 → 3.5 mm` 15 ticks + battery drag/rotate commit + Escape cancel) | 1. 0 Undo entries during scrub; exactly 1 Undo entry on release; 0 revisions on Escape.<br>2. Every slider tick and battery commit increments `data-body-patches` (`patchBodies < 12 ms`, 0 full `setScene`).<br>3. Sculpting/Z frame `< 24 ms`, XY frame `< 35 ms`, `maxLoafMs < 65 ms` on Split 42.<br>4. Tier 1 → Tier 2 Exact settle swaps via `patchBodies` with zero visual flash and zero `WARM_POOL` eviction. |

---

## 6. Non-Negotiable Invariants, Risks & Mitigations

| Invariant / ADR | Risk During Track 3 | Concrete Mitigation / Enforcement |
|---|---|---|
| **ADR-0014 (Single Writable Document Authority)** | Continuous slider editing could tempt storing a second writable `ProjectDoc` in UI/Runtime or mutating `Session::accepted` per tick. | `Session` / `Core` remains the ONLY writable authority. `MechanicalWorkerFrame::PreviewParametric` is a pure read-only evaluation over the worker's cached snapshot; `Session::accepted` mutates ONLY on the single release `commit_edit`. Any external `accepted.token` / `revision` / `scope` change immediately invalidates and discards active slider preview state. |
| **ADR-0015 & ADR-0016 (Exact CAD & Export Ownership Separate from Preview)** | Tier 1 `boardstudio-body-preview` meshes or ephemeral slider previews could accidentally leak into STEP/STL exports or collision checks. | STEP (`CadOperation::ExportStep`), STL (`CadOperation::ExportStl`), and collision (`AnalyzeGeneratedBody`) strictly capture `AcceptedSnapshot` and run Tier 2 `cad/core::build_layered_case` in `cad-worker`. `boardstudio-body-preview` has zero export methods and never populates `ExactModel`. |
| **Never Coarsen Canonical `core/` Geometry** | Preview-only `ε = 0.05 mm` contour simplification for XY wall/clearance sliders on Split 42 could leak into accepted compilation. | `PreviewCompileOptions::xy_outline_simplify_mm` is strictly confined to `resolve_preview_bodies` (never accepted `resolve_accepted` or `ProjectDoc`), and defaults to `0.0` for sculpting/Z-only sliders and all commits. |
| **Warm `WARM_POOL` / `WARM_BASE_SCENE` Retention (`instance_id: None <-> Some(...)`)** | Ephemeral slider frames or companion-half previews could pollute or evict keyed Case/Layout 3D canvases. | Ephemeral slider projections MUST pass `warm_scene_key: None` (never writing into `WARM_PROJECTION_CACHE` or evicting keyed `WARM_POOL` entries). Accepted `CaseSceneFidelity::FastPreview` and `Exact` stay keyed and retained across intra-project scope switches, evicting ONLY on project close / `session_epoch` change. |
| **Never Drop Retained Scenes on `Durability::Saving`** | Releasing a slider triggers `Runtime::commit` → transient `!saved` (`Durability::Saving`) window; dropping the scene would cause a white/empty flash. | Keep `blocked_settings_owner` (`auto_generation.rs:107-115`) gating unchanged and hold the last slider preview frame across pointer-up until the settled `FastPreview` replaces it via `patchBodies`. |
| **Never Call Uncached `resolved_mechanical_cached` Pre-Paint** | `case_viewport.rs:1003` (`build_cached_companion_scene`) currently violates this on split boards. | Wave 3D replaces `build_cached_companion_scene`'s synchronous `resolved_mechanical_cached` call with an async `MechanicalWorker` companion preview request; enforced by `--max-pattern 'web/crates/case/src/case_viewport.rs:resolved_mechanical_cached=0'`. |
| **No `ReactiveSlot` Self-Reads & Zero `Closure::wrap`/`.forget()` Leaks** | New `ParametricSliderField` or `CaseParametricPreviewController` could accidentally read a slot in its owning component or attach raw DOM listeners. | Compose `ui_primitives::ui::slider::Slider` + `NumericField` declaratively; use `ui_shared::DomEventListener` if any DOM listener is ever needed; enforced by `--max-pattern 'web/crates/case/src:Closure::wrap=0'`. |
| **Single-Armed `Pending*` Guard + `use_drop` Cancellation** | Slider async preview loop or companion-half fetch could race across awaits or leak after unmount/workspace switch. | `CaseParametricPreviewController` holds a single monotonic `seq: Cell<u64>` + `in_flight: Cell<bool>` guard with zero awaits between disarm and next dispatch, cancelling immediately on scope/revision change and in `use_drop`. |
| **Zero `sleep`/`setTimeout` Hacks Shifting Work Past `raf2`** | Debouncing slider frames with fixed timers could worsen `settleMaxLoafMs` or next-tab latency. | Use **zero** fixed debounce timers: latest-wins single-in-flight backpressure naturally paces slider frames to the worker's actual completion rate (`10–35 ms`), and all deferred follow-up work awaits real async completion. |
| **`#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`** | New `boardstudio-body-preview` crate or `mechanical-compilers/src/preview.rs` could introduce panicking unwraps. | Enable `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` in `core/crates/body-preview/src/lib.rs` and verify with `clippy --all-targets -- -D warnings`. |
| **Cross-Bore / Sloped-Pocket Preview Accuracy** | Faceted `CrossBore` on a curved corner fillet could produce a non-manifold edge in preview. | `cross_bore.rs` cleanly cuts planar side walls and falls back to solid-with-bore-ring edge cues only on curved-fillet grazes; Tier 2 Exact B-rep supplies exact curved trim on settle (never blocking or failing a preview frame). |

---

## 7. Handoff Checklist & Ready-to-Use Coordinator Kickoff Prompt

### Pre-Flight Handoff Checklist
- [ ] Verify clean `dev` base (`git status` clean, `git rev-parse --short HEAD` matches `c52789b3c` or includes landed Track 1/2/4 commits with seams reconciled per top table).
- [ ] Verify disk headroom: `df -h .` shows `> 50 GiB` free before creating parallel worktrees.
- [ ] Call `orchestrator_capabilities` once at coordinator thread start before launching Wave 3A lanes.
- [ ] Confirm `docs/plans/case-simplification/03-unified-live-preview.md` is tracked and unchanged during implementation waves unless updating wave status notes.
- [ ] Keep all long verification logs in `.evidence/track3-*.log` (never create target copies or `before/`/`after/` trees inside `.evidence/`).

### Ready-to-Use Coordinator Kickoff Prompt

> Copy and send the prompt below to start the Track 3 coordinator thread in T3 Code:

```text
You are the Wave Coordinator executing **Track 3: Unified Live Preview & Continuous Parametric Case Editing** in BoardStudio (`/home/chris/01_Projects/ts-boardstudio2`, branch `dev`).

Read and follow the complete verified implementation plan at:
`docs/plans/case-simplification/03-unified-live-preview.md`
along with `AGENTS.md`, `CODING_STANDARDS.md`, and `docs/agents/model-routing.md`.

Operating Rules:
1. Call `orchestrator_capabilities` once first. Spread concurrent implementation lanes across providers via `delegate_task` (`isolation: "worktree"`, `mode: "async"`), capped at 2 parallel worktree lanes per wave.
2. Execute strictly sequentially: Wave 3A -> Wave 3B -> Wave 3C -> Wave 3D -> Wave 3E. Never start Wave N+1 until Wave N is merged, worktrees are removed (`git worktree remove`), intermediate gates pass, and an independent read-only Codex Sol review (`codex / gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) has completed with all Blocker/High/Medium findings fixed and committed.
3. For every Cargo, Python, or browser command (coordinator and delegates), bind FD 9 explicitly:
   `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"`
   Parallel worktree delegates run ONLY crate-scoped `cargo test -p ...` / `cargo clippy -p ...` / `cargo check --target wasm32-unknown-unknown -p ...`. Never overlap Cargo/check.py with `isolation: "shared"` read-only reviews.
4. Search ONLY inside `/home/chris/01_Projects/ts-boardstudio2` using `rg` and `fd` (never `find` or `grep`, never search `/`).
5. Never poll running delegates (`task_status`, `sleep`, timers) — launch the wave's parallel lanes and end your turn to wait for completion notifications.
6. After Wave 3D merges, always run `python3 scripts/build-web.py --providers-only` before `scripts/check.py quick` and `cad/scripts/test-cad-browser.py`.
7. At Wave 3E closeout, run the full verification matrix in Section 5 of `03-unified-live-preview.md`: `check_reduction.py` structural hard gate, full `python3 scripts/check.py`, `run-drag-browser.py` (`case-live` + `case-placement`), release `build-web.py`, multi-run `bench-workspaces.py`, and Chrome CDP verification of live parametric slider frames & incremental battery `patchBodies` across Macro 12, Studio 60, and Split 42. Save logs to `.evidence/track3-*.log`.

Begin now by verifying git state and disk space (`df -h .`), calling `orchestrator_capabilities`, executing the `3A-Prep` commit directly on the active branch, and launching Wave 3A's two disjoint worktree lanes (`3A-1` and `3A-2`) in parallel.
```
