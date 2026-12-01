# Case Mounting Architectures — Performance & Architecture Audit Summary

Consolidated summary of the 31 performance, profiling, and architecture audits conducted on `feat/case-mounting-architectures` (covering Split 42, Studio 60, Macro 12, Ortho96, and Bridge40 across native, optimized WASM, and release Chromium/Radeon 780M + SwiftShader runs). Detailed wave runbooks remain in [plan.md](plan.md) and `wave-h`–`wave-n` in this directory; raw external replay archives live outside the repository under `~/.local/state/boardstudio-audits/` and `.evidence/`.

---

## 1. Key Verified Release Numbers & End-to-End Trajectory

### Split 42 (Floating-PCB Tab Gasket, 42 keys, 1,347-vert contour, 130 Cherry models)

| Stage / Milestone | Measurement | Key Figures |
|---|---|---|
| **Baseline -> Pin per-ring offset solver (`ba9fdc9b1`)** | Packaged wall / clearance edit to fresh `fast-2.5d` frame (4 paired edits vs `b4f0ef8fd`) | Wall `551.3 -> 414.4 ms` (median paired `-133.4 ms`); clearance `587.0 -> 465.1 ms` (`-120.6 ms`). Macro 12 stayed ~`187–226 ms` (`+0.7 / -9.3 ms`). |
| **Minimum-width erosion reuse (`cbe87ee21`)** | Native wall commit + packaged release edit (`ba9fdc9b1 -> cbe87ee21`) | Native erosion `35.616 -> 5.672 ms` (retaining `50.2 KiB`); packaged wall dispatch `59.1 -> 16.1 ms`, fresh frame `432.1 -> 382.0 ms` (`-42.3 ms` paired); clearance `465.2 -> 432.4 ms` (`-34.2 ms` paired). |
| **Accepted gasket outline projection (`666089bdd`)** | Host borrows pre-tab contours & ordered tabs (`+25.8 KiB` heap, `0` extra wire bytes) | Wall `397.4 -> 375.1 ms` (`-20.1 ms` paired, 8/8 faster); clearance `430.1 -> 417.6 ms` (`-12.4 ms` paired). |
| **Per-ring candidate pruning (`1b06407` / integrated)** | Skip two-unmarked-segment pairs across `i_overlay` passes (`-58.1%` wall / `-34.1%` clearance crossing calls) | Optimized WASM resolve `-19.83 ms` wall / `-19.21 ms` clearance (`+0.83 MB` peak); packaged wall patch-complete `-7.44 ms`, clearance `-17.92 ms`. |
| **Ordered gasket motion cuts (`1a0d676a4`, later trimmed)** | Bottom-case `CutPrefix` checkpoint reuse across bands | Saved `-6.49 / -5.99 ms` in isolated WASM (`-12.8 / -26.3 ms` packaged Split 42, mixed on Studio 60); subsequently trimmed as low ROI relative to worker offload. |
| **Accepted PCB typed-base & containment index (`2b568a074` / `38e10efe0`)** | Loaded Case return after Layout 2D component move (130 models, Radeon 780M) | Typed `CaseSceneBase` (`JSON::parse` once) cut host->WASM allocation calls `379,128 -> 16`, peak Rust bytes `52.21 -> 4.19 MB`, WASM->JS calls `624,202 -> 1`, and Case return `1,101 -> 1,013 ms`. Deferred 128-edge/32-probe BVH containment index cut `triangle_fully_inside` WASM clipping `211.6 -> 77.4 ms` (`-63.4%`) and loaded placement click-to-presentation `1,062.7 -> 835.6 ms` (`setScene` `434.7 -> 226.9 ms`). |
| **Contact-shadow coverage (`337c94f94`) & immutable model buffers (`84c7ad517`)** | Loaded Ortho96 / Bridge40 wall edits & first loaded model packet | Contact-shadow early coverage cut loaded fresh presentation `627 -> 290 ms` (Bridge40) and `528 -> 280 ms` (Ortho96), with renderer patch `< 6 ms`. Shared `Rc<[f32]>` model buffers avoided `390 MB` (Ortho96) and `592 MB` (Bridge40) of first-packet host copies. |
| **Release Dioxus signal span filtering (`e071ef04a`)** | Loaded Split 42 warm `Layout 3D -> Case` return (Radeon 780M) | Eliminated ~9,790 `performance.measure` spans per return; callback CPU `277 -> 102 ms`, Case draw `323 -> 122 ms`, matched presentation `348 -> 159 ms`. |
| **Accepted mechanical worker (`f7a7779bc`)** | Offloaded accepted Case/Export mechanical resolution to a Web Worker | Split 42 main-thread CPU to first CAD post fell `212 -> 94 ms` (wall) and `248 -> 118 ms` (clearance); Ortho96 longest main-thread pre-CAD task fell `40 -> 14 ms`; warm worker resolves `20.6 ms` (Ortho96) and `4.4 ms` (Bridge40). Exposed two packaging/lifecycle gaps: bundling into `m1_cad_worker_bg.wasm` grew it `788,364 -> 4,864,964 bytes` (`6.2x`), and unconditional `retire_other_project` termination caused `456–749 ms` cold starts on every project switch. |
| **Wave N1 + N2 (`3081a5a` / `82322d5` / `f5ea8ef`)** | Kernel `i32`/`NonZero`/Jordan fast paths + `O(E)` FxHash feature edges + cached shadow + warm `FastPreview` + 4-slot Keycaps LRU | Loaded Split 42 wall `patchBodies` fell `487.4 -> 9.6–9.9 ms` (`Macro 12` `2.3 ms`, `Studio 60` `2.7 ms`) and total preview `1,242 -> 971–1,009 ms`; unedited loaded Case return fell `12,456 -> 780 ms` with `0` scene uploads; warm `Keycaps -> Case` `236 -> 211–217 ms`. |

### Exact Case B-rep Baseline (`brep-speedup-investigation`, Split 42, 21 bodies)

- Cold WASM `preview_body` across 21 bodies: `bottom` `86.83 ms` (`77.31 ms` build, `10,504` tris), `top-case` `37.25 ms` (`32.32 ms` build), `bottom-foam` `13.84 ms`, `plate` `7.70 ms`, `plate-foam` `5.69 ms`, 16 gasket pads `0.07–0.09 ms` each; total `124.4 ms` build / `154.0 ms` preview buffers.
- `bottom`, `top-case`, and `bottom-foam` originally exceeded `CACHE_TOPOLOGY = 8192` and missed `10/10` same-key repeats (addressed in Wave L via topology admission/2.5D preview sharing).

---

## 2. Architectural Decisions

### Adopted & Retained in Production
1. **Decoupled tab/slot chord error + stock `i_overlay = "=9.0.0"` (`0.001 mm` grid, `IntPoint<i32>` fast path inside `±500 m` with `i64` fallback):** Gasket tabs use `0.005 mm` runtime chord error (`TAB_CHORD_ERROR_MM`, matching `CASE_CHORD_ERROR_MM`) while flex slots keep `0.00025 mm` (`SLOT_CHORD_ERROR_MM`) and KiCad `Edge.Cuts` export preserves exact `0.00025 mm` tab contours; retiring the 28k-LOC vendored `i_overlay-9.0.0` fork in favor of stock crates.io `i_overlay = "=9.0.0"` cuts Split 42 runtime perimeter density (`1,347 -> 537` verts) without solver patches.
2. **Scoped caches with strict owner/identity guards:**
   - Core/Engine: minimum-width erosion reuse (`128 KiB` payload cap, keyed on ordered contours + width) and single-entry `ClosureProposalCache` (`128 KiB` key cap, bounded to `(session_epoch, document.id)`).
   - Host/Runtime: `Weak<ProjectDoc>` + `Weak<SceneDelta>`-verified `captured_case` caches, `CaseSceneBase` lazy JS parse, `Rc<[f32]>` shared model buffers, `FastPreview` warm pool retention, 4-slot `KeycapsCadPreview` LRU, and `MechanicalAssembly` / `PreparedCaseAssemblyIR` carry across edits.
3. **`FillRule::NonZero` batching invariant:** Batch only validated, consistently oriented CCW-outer / CW-hole shape sets where winding is strictly `∈ {0, 1}`; never batch arbitrary overlapping polygons under `EvenOdd`, and keep sequential `flush_cut_batch` differences where re-quantization can flip grazing gasket clearances.
4. **Scheduling & debounce boundaries:** Retain the `40 ms` post-readiness CAD debounce and post-debounce paint yield (`requestAnimationFrame` + zero-delay timer); removing them dispatched superseded CAD batches when edits, Undo, or scope switches raced.
5. **Typed `Float32Array` & `JSON::parse` boundary:** Keep mesh/line geometry on `Float32Array` (`SceneMeshBuffers`) and immutable base board data on `CaseSceneBase` instead of recursive `serde_json::Value` tree walks.
6. **Hardware vs. SwiftShader separation:** Software SwiftShader added `466–484 ms` swap stalls vs `9 ms` on ANGLE/Radeon 780M; measure browser GPU/compositor presentation on hardware ANGLE while verifying functional parity in headless CI.

### Audited & Deferred / Rejected
1. **Per-control Tailwind class-merge cache:** Reverted (`7a4a95e25`). Saved `3.64 ms` first-render CPU on Studio 60, but did not improve complex-board presentation and slowed cold Case entry.
2. **PCB hole-search AABB tree (`pcb-hole-search-audit`):** Deferred. Saved `3.3 ms` WASM (`4.4 ms` borrowed) on Split 42 after containment indexing, but regressed smaller workloads (`Macro 12`, `medium concave`) due to cutoff overhead.
3. **Fresh closure-search row filter (`fresh-closure-search-audit`):** Deferred. Saved `6.84 ms` in isolated WASM on Ortho96 wall edits, but only `2.58 ms` settings CPU and `-1.04 ms` (slower) packaged median presentation.
4. **Early side-rejection in `i_overlay` crossing predicate (`per-ring-offset-graph-audit`):** Deferred. Saved `~1.13–1.74 ms` in isolation (`~1%` of clearance resolution) with wide wall variance.
5. **Fixed-width selected-edge hash (`selected-pcb-edge-preparation-audit`):** Deferred. Saved `4.61 ms` in isolated WASM replay with `~40 ms` grouping remaining and no demonstrated Case presentation win.
6. **Precomputing first-load feature edges per source model (`first-loaded-feature-edges-audit`):** Closed as research; changing placement transforms alters world-space quantization and edge counts across 741 placements.
7. **XY keepout grid (`motion-and-placement-performance-audit`):** Deferred; saved `< 1 ms` median on dense wired fixtures (`512` parts) and regressed sparse inputs.
8. **Ordered `CutPrefix` checkpoint cache in `motion.rs`:** Trimmed as low ROI (`~6 ms` narrow band-prefix hit) compared to offloading `resolve_accepted` off the main thread.
9. **Deferring mechanical resolution behind accepted PCB upload (`accepted-pcb-handoff-audit`):** Rejected; advanced initial PCB draw slightly but delayed final Case presentation in every completed pair.

---

## 3. Open Follow-Ups

1. **Worker packaging & warm lifecycle (tracked on `feat/case-mounting-architectures`):**
   - Drop `boardstudio-core-engine` (`artifact`, `zip`, etc.) from `boardstudio-web-worker-host` (`mechanical` feature) in favor of `boardstudio-core-mirrored-half::project_document` and `boardstudio_core_kernel::case::prepare`.
   - Split `mechanical-worker` into its own `wasm-pack` bundle and on-demand offline prefix so `m1_cad_worker_bg.wasm` returns to `~0.79 MB` release.
   - Keep an idle mechanical worker warm across project switches (only abort when a request is actively in flight for an old project epoch), avoiding the `456–749 ms` cold start while `PROPOSALS` resets on `(session_epoch, document.id)` change.
2. **Whole-edit & tab-switch Wave N acceptance:**
   - On loaded Split 42, `resolve_mechanical` still occupied `~331–436 ms` on the main thread when triggered outside the worker or on novel wall offsets (`212 ms` in `resolve_frame_contours_with_offset` -> `case::offset_shapes`), leaving total wall-edit preview at `971–1,009 ms` (target `< 350 ms`) and warm `Keycaps -> Case` at `211–217 ms` (target `< 80 ms`).
   - Bridge40 wall edits still send unchanged flat sheets (`plate`, `plate-foam`, `bottom-foam`: `267,552 bytes` of mesh data) because the legacy body compiler tags `wall_thickness` onto every body; decoupling sheet dependencies at the body-compiler/cache-key boundary can skip those batches.
3. **Exact Case B-rep cold build speedup (`brep-speedup-investigation` Ranks 2–6):**
   - Pre-opening profile/band sharing across `bottom` and `top-case` housings (`1.3–1.6x` cold housing target), partition/adjacency merge indexing (`1.2–1.5x` assembly), support-owner rejection pruning, local tessellation sharing, and sparse 3D `ClipPlane`/`CrossBore` pruning remain open if exact B-rep cold latency becomes dominant.
