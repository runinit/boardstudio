# Gortex Refactoring Campaign — Waves 8–13 Plan

## Goal

Follow Waves 0–7 (`d403cf610`) and Build Performance Phases 1–3 (`b83f3cbe4`) with a Gortex-grounded, Codex Sol pre-reviewed 6-wave architecture and refactoring campaign across strictly disjoint parallel worktree lanes (3 lanes per wave, max 1 crate/subsystem per lane):

1. **Wave 8:** Sever `dioxus` / `ui-primitives` from `host`, `catalogue`, and `runtime` via a zero-Dioxus leaf crate `boardstudio-web-dom`, retire `boardstudio_core` from production `web` and `runtime`, delete dead `PanZoomSvg`, deduplicate `case` `reactive_eq`, and sync `docs/architecture.md`.
2. **Wave 9:** Split the 5.2k-line `renderer/src/wasm*` monolith and 45-field `Renderer` struct, decompose `ui-shared::viewport_3d` mount/update lifecycle, and split `worker-host/cad_jobs.rs` + `host/renderer_host/web/packets.rs`.
3. **Wave 10:** Decompose top core hotspots in `mechanical-base` (gasket motion & module placement), `kernel` (matrix placement/anchors & outline envelope), `engine` (firmware & zip archive inspection), and `mechanical-compilers` (attachments & cross-bores).
4. **Wave 11:** Decompose top `cad/core` bottlenecks (B-rep round-face clipping, topology wall patches, STEP collision-qualification reader & wireframe builder, STL export) and extract `runtime`'s `CadWorkerPool` + inline test suites (preserving exact `tests::` paths).
5. **Wave 12:** Decompose Workspace UI monoliths I (`web/crates/layout`, `web/crates/parts`, `web/crates/pcb`).
6. **Wave 13:** Decompose Workspace UI monoliths II (`web/crates/layout-core`, `web/crates/case`, `web/crates/workspaces`) and record the post-campaign Gortex delta.

## Non-Negotiable Guardrails (All Waves)

- **Code exploration (Gortex first):** Query Gortex MCP tools (`explore`/`search`/`read`/`relations`) before falling back to `rg`/`fd`/native reads. Every delegate brief must state this explicitly.
- **Provider routing (3 independent pools — Muse excluded):**
  - **Lane A:** `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`)
  - **Lane B:** `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`)
  - **Lane C:** `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`)
  - **Read-only wave reviews:** `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`, `isolation: "shared"`)
- **Zero behavior change & zero public API breaks:** Preserve format-9 JSON, floating-point evaluation order, `frame-outline` diagnostic ordering, sequential `EvenOdd` overlay cuts, WebGL/`#[wasm_bindgen]` ABI (`Renderer` name, constructor, `js_name`s, packet shapes), DOM contracts (`#stage-2d`, `#stage-3d`, `data-geometry`, `data-part-id`, SVG `<defs>`/`<use>` IDs), `DomEventListener` RAII, `Pending*` guard ownership, `WARM_POOL` intra-project retention & teardown, `LayoutSvgViewport`/`ReactiveSvgViewport` camera isolation, `ReactiveSlot` non-self-read, zero `Callback::new` in render bodies, and all invariant comments verbatim.
- **Panic safety:** Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across all crates.
- **Real simplification, zero wrapper bloat:** No thin forwarding wrappers or parameter-unpacking noise; reuse context structs; never merge helpers with different contracts (e.g., `LiveProxy::eq` `Rc` identity vs. `packets.rs` bit-identical float comparison); preserve exact native `tests::` module paths so `scripts/check_native_tests.py` stays green.
- **Strictly disjoint lane ownership:** No file may be modified by more than one concurrent lane within a wave. Cap at 3 concurrent worktrees total (waves execute sequentially on `dev`: Wave 8 → Wave 9 → Wave 10 → Wave 11 → Wave 12 → Wave 13).
- **Build lock, lockfile & worktree hygiene:** Inside worktrees, run crate-scoped checks under FD 9 (`exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`). When multiple lanes edit `Cargo.toml` (Wave 8), lanes validate locally without `--locked` and the coordinator owns the single regenerated root `Cargo.lock` on merge. Immediately `git worktree remove` merged worktrees and verify `df -h .` > 50 GiB free.
- **Formatting:** Format root workspace Rust files with `cargo fmt --all --check`; format modified `cad/` files surgically with `rustfmt --edition 2024 <files>` (never `cd cad && cargo fmt --all`).
- **CAD refresh rule:** After any `cad/` change (Wave 11), run `python3 scripts/build-web.py --providers-only` under FD 9 before `python3 scripts/check.py quick` and `python3 cad/scripts/test-cad-browser.py`.
- **Untouched unrelated working-tree files:** Never stage or modify unrelated local files (e.g., `.gitignore`, `AGENTS.md`, `GEMINI.md`, untracked local config files).
- **Mandatory closeout per wave:** Merge completed lanes onto `dev`, immediately `git worktree remove` merged worktrees, run wave-specific verification gates, run a read-only **Codex Sol** (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) review, fix all Blocker/High/Medium (and straightforward Low) findings directly in the coordinator thread, re-verify green, update the Wave Tracker below, and commit on `dev`.

---

## Wave Tracker

| Wave | Scope | Status | Commits on `dev` |
| --- | --- | --- | --- |
| **Wave 8** | `boardstudio-web-dom` extraction, `boardstudio_core` prod facade removal, dead `PanZoomSvg` cleanup & `docs/architecture.md` sync | Done | `a40fb0a13`, `8f1429c27`, `7bff8cb80`, `eaa0a5697`, `15f938e57` |
| **Wave 9** | `renderer` WASM split & `Renderer` state grouping, `ui-shared::viewport_3d` lifecycle, `worker-host/cad_jobs` & `host/packets` | Done | `ad3e26d91`, `a6a0e786d`, `34420860a`, `526e3f134`, `7644c6c28`, `5870bc469`, `dd2f4c429` |
| **Wave 10** | `core/crates/mechanical-base` gasket motion & module placement, `kernel` matrix/outline, `engine` firmware/archive & `mechanical-compilers` | Done | `1ba69222e`, `dbc138487`, `993f8673c`, `35dea1ecf`, `c369c1ec8`, `30fd35a73`, `eb7a64ce7` |
| **Wave 11** | `cad/core` B-rep clipping/topology & STEP qualification/export, `runtime` `CadWorkerPool` & name-preserving test extraction | Done | `21d9c35cc`, `c9a6d1499`, `666822a7a`, `2eb9ecce1`, `5ab1984b2` |
| **Wave 12** | Workspace UI monoliths I: `web/crates/layout`, `web/crates/parts`, `web/crates/pcb` | Done | `f052cd892`, `4224f69d3`, `7e0b8bd03`, `757f44f89`, `249f9502c`, `36b5f9ac7`, `5aed59c3f` |
| **Wave 13** | Workspace UI monoliths II: `web/crates/layout-core`, `web/crates/case`, `web/crates/workspaces` & campaign closeout | Done | `a357eea9b`, `d8cbdd193`, `76fa74fa9`, `6c625b172` |

---

## Wave 8 — Crate DAG Hygiene, Dead Component Removal & Architecture Doc Sync

*Clean dependency-first baseline (defers runtime worker-loop/cache and host packet rewrites to Waves 9C/11C so the DAG cutover is cleanly verifiable).*

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Verification |
| --- | --- | --- | --- |
| **8A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `Cargo.toml` (workspace members), `web/crates/dom/` (new), `web/crates/ui-primitives/{Cargo.toml,src/lib.rs,src/dom/*}`, `web/crates/host/{Cargo.toml,src/lib.rs}`, `scripts/check.py` (`WEB_WASM_LINT_PACKAGES`), `scripts/test-check.py` | Extract non-Dioxus DOM facade (`Element`, `SvgElement`, `StorageError`, storage state, `DomEventListener`, observers, `js_error`, `resource_url`, `listen_window`, `closest`) into leaf crate `boardstudio-web-dom` using `web-sys = { workspace = true }` (0 Dioxus, 0 workspace deps). Keep the 7 Dioxus event adapters (`mounted_element`, `mounted_svg_element`, `raw_stop_propagation_event`, `raw_prevent_default_event`, `event_target`, `focus_related_target`, `mouse_click_from_pointer`) in both `web` and `inert` modules of `ui-primitives::dom`, re-exporting `boardstudio_web_dom::*`. Remove `boardstudio-web-ui-primitives`, `dioxus`, and `dioxus-web` from `web/crates/host/Cargo.toml`. Register `boardstudio-web-dom` in `WEB_WASM_LINT_PACKAGES` and `scripts/test-check.py`.<br>**Checks:** `cargo clippy -p boardstudio-web-dom -p boardstudio-web-ui-primitives -p boardstudio-web-host --all-targets -- -D warnings`, `cargo check -p boardstudio-web-host --target wasm32-unknown-unknown --features page`, `python3 -m unittest scripts/test-check.py`. |
| **8B** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `web/Cargo.toml`, `web/src/{shell.rs,shell/actions.rs,shell/router.rs}`, `web/crates/runtime/Cargo.toml`, `web/crates/runtime/src/**` (facade import migration only, including `test_support/layout_fixtures.rs`) | Remove `boardstudio_core` from `web/Cargo.toml` (`page` feature — add optional `boardstudio-model` under `page`, keep `boardstudio_core` in `[dev-dependencies]` with `wire-json,test-support` for `page_suite_tests`) and from `web/crates/runtime/Cargo.toml` (depend directly on `boardstudio-core-artifact` and `boardstudio-core-engine` without enabling `wire-json`; migrate `test_support/layout_fixtures.rs` to `boardstudio-model`).<br>**Checks:** `cargo clippy -p boardstudio-web-runtime --all-targets -- -D warnings`, `cargo test -p boardstudio-web-runtime`, `cargo check -p boardstudio-web --target wasm32-unknown-unknown --features page`. |
| **8C** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `web/crates/ui-shared/src/local_pan_zoom.rs`, `web/crates/case/src/{cad_presentation.rs,case_viewport.rs}`, `docs/architecture.md` | Delete unused `PanZoomSvg` component (and any now-unused private helpers in `local_pan_zoom.rs`) while retaining the tested pure camera math (`LocalCamera`, `view_of`, `panned`, `zoomed_at`) and leaving Parts' stage-docked `PartsPanZoomSvg` untouched; deduplicate exact `case` `reactive_eq`/`eq` helper; update `docs/architecture.md` (`format-9`, `boardstudio-web-dom`, split worker & core crates).<br>**Checks:** `cargo clippy -p boardstudio-web-ui-shared -p boardstudio-web-case --all-targets -- -D warnings`, `cargo test -p boardstudio-web-ui-shared -p boardstudio-web-case`, `python3 scripts/check-doc-links.py`. |

**Wave 8 Coordinator Closeout Gate:**
1. Merge lanes onto `dev`, remove worktrees, regenerate root `Cargo.lock` once, and confirm zero Cargo manifest warnings.
2. Verify forward `--locked --offline --edges normal,build` trees on both native and `wasm32-unknown-unknown`:
   - `boardstudio-web-dom`, `boardstudio-web-host --features page`, `boardstudio-web-catalogue`, `boardstudio-web-runtime`: assert zero `dioxus` and zero `boardstudio-web-ui-primitives`.
   - `boardstudio-web-runtime` and `boardstudio-web --features page`: assert zero `boardstudio_core` and zero `wire-json`.
   - Confirm single unified versions of `web-sys`, `js-sys`, `wasm-bindgen`, and `wasm-bindgen-futures` on `wasm32-unknown-unknown`.
3. Run `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py` (full gate) under FD 9, run Codex Sol read-only review, resolve findings, update tracker, and commit on `dev`.

*Wave 8A Public-Surface Note:* Severing `dioxus` / `boardstudio-web-ui-primitives` from `boardstudio-web-host` intentionally removes the 7 Dioxus event/mount adapters (`mounted_element`, `mounted_svg_element`, `raw_stop_propagation_event`, `raw_prevent_default_event`, `event_target`, `focus_related_target`, `mouse_click_from_pointer`, zero in-repo callers through `host::dom`) from `boardstudio_web_host::dom`; their canonical replacement path is `boardstudio_web_ui_primitives::dom`.

---

## Wave 9 — Renderer WASM Split, 3D Viewport Host Lifecycle & Worker/Host Packets

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Verification |
| --- | --- | --- | --- |
| **9A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `renderer/src/wasm.rs`, `renderer/src/wasm/render.rs`, `renderer/src/wasm/render/` (new), `renderer/src/wasm/pick.rs`, `renderer/src/wasm/live_preview_tests.rs` | **Commit 1:** Split 3,088-line `render.rs` into private `render/` submodules (`batching.rs`, `scene_sync.rs`, `materials.rs`, `shadows.rs`, `live_preview.rs`), preserving `render::BatchMember`/`MeshBatch` re-exports and decomposing `accept_scene` (233L), `MeshBatch::upload` (150L), and `apply_state` (139L). **Commit 2:** Group `Renderer`'s 45 flat fields in `wasm.rs` into cohesive private sub-structs (`CameraRig`, `LightingAndShadows`, `SceneStore`, `LivePreviewState`, `GpuResources`), updating `pick.rs` and `live_preview_tests.rs` in lockstep. Preserve exact `#[wasm_bindgen]` ABI and zero added hot-path allocations.<br>**Checks:** `cargo clippy -p boardstudio-renderer --target wasm32-unknown-unknown --all-targets -- -D warnings`, `cargo test -p boardstudio-renderer`. |
| **9B** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `web/crates/ui-shared/src/viewport_3d/{host.rs,host/scene.rs,host/canvas.rs,geometry.rs}` (+ private sibling submodules under `viewport_3d/`) | Decompose `MountedCanvas` (257L), `use_renderer_mount` (249L), `use_renderer_updates` (263L), `Viewport3D` (268L), `project_case` (241L), and `procedural_layout_geometry` (249L). Preserve `Viewport3dControlBridge` registration tokens & LIFO teardown, `WARM_POOL` park/reattach & intra-project retention (evicting only on close/`session_epoch` change), unkeyed Parts isolation from keyed Case/Layout canvases, `DomEventListener`, and zero `Callback::new` in render bodies.<br>**Checks:** `cargo clippy -p boardstudio-web-ui-shared --all-targets -- -D warnings`, `cargo test -p boardstudio-web-ui-shared`. |
| **9C** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `web/crates/worker-host/src/cad_jobs.rs` (+ `cad_jobs/validation.rs`), `web/crates/host/src/renderer_host/web/packets.rs` | **Commit 1:** Split `cad_jobs.rs` (1,208 prod L) by extracting `validate_vendor_step` (214L), `validate_result_payload` (148L), and `validate_generated_analysis` (74L) into `cad_jobs/validation.rs`. **Commit 2:** Decompose `packets.rs` (1,101 prod L: `attach_mesh_buffers` 202L, `object` 122L); if consolidating `mesh_entry_to_js`/`template_instance_to_js`, preserve metadata differences and the pointer-keyed single-copy `Float32Array` path (do not touch `same_buffer`/`same_opt_f32_slice`).<br>**Checks:** `cargo test -p boardstudio-web-worker-host --features cad`, `cargo clippy -p boardstudio-web-worker-host --target wasm32-unknown-unknown --features cad --all-targets -- -D warnings`, `cargo clippy -p boardstudio-web-worker-host --target wasm32-unknown-unknown --features mechanical --all-targets -- -D warnings`, `cargo clippy -p boardstudio-web-host --target wasm32-unknown-unknown --features page --all-targets -- -D warnings`. |

**Wave 9 Coordinator Closeout Gate (Mandatory Packaged Browser Proof):**
1. Merge lanes, remove worktrees, rebuild web/renderer assets (`python3 scripts/build-web.py` under FD 9).
2. Run `cargo fmt --all --check && python3 scripts/check.py quick` PLUS packaged browser checks covering `renderer` WASM `live_preview_tests`, `host` packet/pool `renderer_host_tests` (`python3 scripts/run-wasm-tests.py --all --depth 1`), and `python3 scripts/check.py browser`.
3. Run Codex Sol read-only review, resolve findings, update tracker, and commit on `dev`.

---

## Wave 10 — Core Mechanical-Base, Kernel, Engine & Mechanical-Compilers Bottlenecks

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Verification |
| --- | --- | --- | --- |
| **10A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `core/crates/mechanical-base/src/mechanical/gasket/internal/motion.rs` (+ private submodules under `motion/`), `core/crates/mechanical-base/src/modules/placement.rs` | Split 1,716-line `motion.rs` into `travel_cache.rs`, `validation.rs`, `foam_clearance.rs`, and `motion.rs` (decomposing `check_case` 197L, `legacy_sections` 143L, `validate_final` 130L); decompose `modules/placement.rs::resolve_modules` (263L) & `finding_markers`. Preserve exact geometry, `TRAVEL_BODY_CACHE` FNV-1a semantics, sequential `EvenOdd` cuts, and `frame-outline` diagnostic ordering. *(Do not touch `inputs.rs`.)*<br>**Checks:** `cargo clippy -p boardstudio-core-mechanical-base --all-targets -- -D warnings`, `cargo test -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical`. |
| **10B** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `core/crates/kernel/src/matrix/{placement.rs,anchors.rs}`, `core/crates/kernel/src/outline.rs` | Decompose `matrix/placement.rs::update` (217L, `cyc=49`, `cog=105`, unifying repetitive column/row/key validation & mutation helpers and removing the double match on `KeyShift`/`KeyBend`), `matrix/anchors.rs::add` (235L), and `outline.rs::envelope` (337L, `cyc=40`, `cog=85`, `fan_out=204`). Preserve exact floating-point evaluation order and contour/bridge order.<br>**Checks:** `cargo clippy -p boardstudio-core-kernel --all-targets -- -D warnings`, `cargo test -p boardstudio-core-kernel`. |
| **10C** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `core/crates/engine/src/{firmware.rs,archive/zip_directory.rs}`, `core/crates/mechanical-compilers/src/compilers/{attachments.rs,sculpting/cross_bores.rs}` | **Commit 1 (Engine):** Decompose `firmware.rs::generate` (202L, #3 extraction) into normalization/validation, file emission, and warning assembly phases; decompose `archive/zip_directory.rs::inspect` (221L). **Commit 2 (Compilers):** Split `attachments.rs` (1,007 prod L) by attachment family and decompose `apply_side_panel_cross_bores` (score 236). Preserve `frame-outline` diagnostic ordering and `EvenOdd` cut invariants.<br>**Checks:** `cargo clippy -p boardstudio-core-engine -p boardstudio-core-mechanical-compilers --all-targets -- -D warnings`, `cargo test -p boardstudio-core-engine -p boardstudio-core-mechanical-compilers`. |

**Wave 10 Coordinator Closeout Gate:**
1. Merge lanes, remove worktrees, and run `cargo fmt --all --check && cargo test --locked -p boardstudio_core --test integration && python3 scripts/check.py quick` (coordinator owns `core/tests/integration.rs` if any new test files are added).
2. Run Codex Sol read-only review, resolve findings, update tracker, and commit on `dev`.

---

## Wave 11 — CAD Core Geometry/Qualification & Runtime Worker Pool / Test Hygiene

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Verification |
| --- | --- | --- | --- |
| **11A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `cad/core/src/layered/brep3d/clip/{face.rs,mod.rs}`, `cad/core/src/layered/topology.rs` | Decompose `clip_round_face` (#2 bottleneck, `cog=111`) into parallel-ruling, perpendicular-circle, and oblique-ellipse clippers + `clip_shell`/`clip_region`; decompose `topology.rs::wall_patches` (`loop_depth=5`, `cog=84`) & `merge` (132L). Format touched CAD files surgically with `rustfmt --edition 2024 <files>`.<br>**Checks:** `cargo clippy --manifest-path cad/Cargo.toml -p boardstudio-cad --all-targets -- -D warnings`, `cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad --profile cad-test`. |
| **11B** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `cad/core/src/collision_qualification/source.rs`, `cad/core/src/step/wireframe.rs`, `cad/core/src/export/stl.rs` | **Commit 1:** Decompose `collision_qualification/source.rs::read` (#2 extraction, 254L, `fan_out=190`) into occurrence-graph validation, shell/face census, and uncertainty/precision parsing, plus `face_bound` (`cyc=40`, `cog=85`). **Commit 2:** Decompose `step/wireframe.rs::Wireframe::build` (#1 extraction, 70 callers) and `export/stl.rs::export_stl_with_report` (100L). Format touched CAD files surgically with `rustfmt --edition 2024 <files>`.<br>**Checks:** `cargo clippy --manifest-path cad/Cargo.toml -p boardstudio-cad --all-targets -- -D warnings`, `cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad --profile cad-test`. |
| **11C** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `web/crates/runtime/src/runtime.rs`, `web/crates/runtime/src/runtime/{state.rs,worker_pool.rs,exports.rs,export_bytes.rs,scene_preview.rs,sources/accepted_mechanical.rs}` (+ sibling `*_tests.rs`), `web/crates/runtime/src/{collision_check.rs,firmware_request_adapter.rs}` | Extract `CadWorkerPool` + its slot guards out of 1,065-line `state.rs` into `worker_pool.rs` (updating `runtime.rs`'s pool-owning field cleanly); move the `2,107` inline test lines out of `export_bytes.rs`, `exports.rs`, and `scene_preview.rs` into sibling `*_tests.rs` files **preserving exact `tests::` module paths**; deduplicate `ensure_mechanical_worker_loop`/`ensure_pcb_preview_worker_loop` and `cache_worker_pcb_preview`/`cache_prebuilt_board`; decompose `firmware_request_adapter.rs::build_request` (`out=194`) and `collision_check.rs::run_checks`. Preserve single armed `Pending*` owner across awaits, synchronous disarm/handoff, intra-project cache retention, and teardown on project close/`session_epoch` change.<br>**Checks:** `cargo clippy -p boardstudio-web-runtime --all-targets -- -D warnings`, `cargo test -p boardstudio-web-runtime`. |

**Wave 11 Coordinator Closeout Gate:**
1. Merge lanes, remove worktrees, refresh packaged CAD providers under FD 9 (`python3 scripts/build-web.py --providers-only`), then run `cargo fmt --all --check && python3 scripts/check.py quick && python3 cad/scripts/test-cad-browser.py`.
2. Run Codex Sol read-only review, resolve findings, update tracker, and commit on `dev`.

---

## Wave 12 — Workspace UI Monoliths I (`Layout`, `Parts`, `PCB`)

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Verification |
| --- | --- | --- | --- |
| **12A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `web/crates/layout/src/workspace/{canvas.rs,runtime_providers.rs}`, `web/crates/layout/src/objects/matrix_transform.rs` (+ private sibling submodules) | Decompose `LayoutCanvasScene` (476L, `out=256`, `cc=70`) into cohesive layer sub-views, `use_layout_runtime_providers` (395L, `out=211`) into scoped sub-hooks, and split `matrix_transform.rs` (1,057L). Preserve `LayoutSvgViewport` leaf camera subscription, `ReactiveSlot` provider/consumer boundary, stable `use_callback` handlers, `#stage-2d`, `data-geometry`, `data-part-id`, and SVG `<defs>`/`<use>` IDs.<br>**Checks:** `cargo clippy -p boardstudio-web-layout --all-targets -- -D warnings`, `cargo test -p boardstudio-web-layout`. |
| **12B** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `web/crates/parts/src/parts/{library_panels.rs,module_profile_editor.rs,assembly_editor.rs,preview.rs}` (+ private sibling submodules) | Decompose `PartsLibraryPanel` (477L, `out=247`), `ModuleProfileEditor` (358L, `out=224`), `SavedAssembliesEditor` (392L, `out=215`), and `PartsPreviewPanel` (384L, `out=171`). Preserve embedded inline 3D preview isolation (no main-stage `Viewport3dControlBridge` registration) and `PartsPanZoomSvg` stage dock handoff.<br>**Checks:** `cargo clippy -p boardstudio-web-parts --all-targets -- -D warnings`, `cargo test -p boardstudio-web-parts`. |
| **12C** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `web/crates/pcb/src/{pcb_wiring.rs,pcb_scene.rs,pcb_module_inspector.rs}` (+ private sibling submodules) | Decompose `BoardWiring` (425L, `out=215`, 991 prod L), `PcbScene` (`out=165`), and `PcbMountedModuleInspector` (`out=154`) while preserving `ui-shared` inspector primitive composition, `<defs>`/`<use>` footprint instancing, and all inline `#[test]` module paths.<br>**Checks:** `cargo clippy -p boardstudio-web-pcb --all-targets -- -D warnings`, `cargo test -p boardstudio-web-pcb`. |

**Wave 12 Coordinator Closeout Gate:**
1. Merge lanes, remove worktrees, run `cargo fmt --all --check && python3 scripts/check.py quick`.
2. Explicitly run mounted browser checks (`python3 scripts/build-web.py`, `python3 scripts/run-drag-browser.py`, `python3 scripts/run-wasm-tests.py --all --depth 1`) under FD 9 to verify render-count, input, drag, and DOM contracts.
3. Run Codex Sol read-only review, resolve findings, update tracker, and commit on `dev`.

---

## Wave 13 — Workspace UI Monoliths II (`Layout-Core`, `Case`, `Workspaces`) & Campaign Closeout

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Verification |
| --- | --- | --- | --- |
| **13A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `web/crates/layout-core/src/{matrix_relations/view_structure.rs,companion_placement.rs,rail_gesture.rs}` | Decompose `View::matrix` (`cc=83`), `companion_placement_projection` (`cog=90`), and `RailGesture::sample` (score 237).<br>**Checks:** `cargo clippy -p boardstudio-web-layout-core --all-targets -- -D warnings`, `cargo test -p boardstudio-web-layout-core`. |
| **13B** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `web/crates/case/src/{mechanical_settings/state.rs,draft_mesh.rs}` (+ private sibling submodules) | Decompose `use_mechanical_settings` (376L, `out=222`) into source-projection, edit-status, and scene-data helpers (preserving `mechanical_export_options_if_cached` pre-paint invariant and `!saved` scene retention); split `draft_mesh.rs` (1,218 prod L: extract polygon triangulation + `prism_mesh` 224L, preserving deterministic edge output).<br>**Checks:** `cargo clippy -p boardstudio-web-case --all-targets -- -D warnings`, `cargo test -p boardstudio-web-case`. |
| **13C** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `web/crates/workspaces/src/{keycaps_settings.rs,setup/controller.rs,keycaps_workspace.rs}` (+ private sibling submodules) | Split `keycaps_settings.rs` (1,142 prod L: decompose `KeycapsBoardSettingsEditor` 287L) and decompose `use_setup_guide_chrome` (`out=192`) and `KeycapsWorkspaceBody` (`out=191`) while preserving `#stage-3d`, `ui-shared` chrome/inspector primitives, and `DomEventListener` invariants.<br>**Checks:** `cargo clippy -p boardstudio-web-workspaces --all-targets -- -D warnings`, `cargo test -p boardstudio-web-workspaces`. |

**Wave 13 Coordinator Closeout & Campaign Verification:**
1. Merge lanes, remove worktrees, and run full `python3 scripts/check.py` (native tests, workspace & wasm lint, release WASM size budget, drag smoke, CAD browser suite, packaged page suite) under FD 9.
2. Run final Codex Sol read-only review and resolve findings.
3. Re-run Gortex `health`, `bottlenecks`, `extraction`, and `cargo tree` checks, record the pre/post campaign delta here, mark Wave 13 Done, and commit on `dev`.

---

## Campaign Closeout — Pre/Post Waves 8–13 Delta (`b83f3cbe4` → `6c625b172`)

All six waves (Waves 8–13, 18 parallel worktree lanes across 3 independent provider pools, 6 mandatory read-only Codex Sol reviews, 36 commits across 157 files: `+25,673 / -22,443` lines) landed on `dev` with zero behavior regressions, zero public API breaks outside the documented Wave 8A `host::dom` cutover, and full native + WASM + browser + release gates green.

### Pre/Post Structural & Gortex Delta

| Metric | Pre-Campaign (`b83f3cbe4`) | Post-Campaign (`6c625b172`) | Delta / Verification |
| --- | --- | --- | --- |
| First-party non-test `.rs` files > 1,500 prod physical lines | **3** (`render.rs` 3,088L, `motion.rs` 1,716L, `export_bytes.rs` 1,712L) | **0** *(only vendored `cgmath-next` `matrix.rs` at 1,755L)* | **-3 (-100%)** |
| First-party non-test `.rs` files > 1,500 prod code lines | **2** (`render.rs` 2,898L, `export_bytes.rs` 1,585L) | **0** | **-2 (-100%)** |
| First-party non-test `.rs` files > 1,000 prod physical lines | **21** | **15** | **-6 (-28.6%)** *(top file 3,088L → 1,206L)* |
| `renderer/src/wasm.rs::Renderer` flat fields | **45** | **5** (`gpu`, `camera_rig`, `lighting`, `scene`, `live_preview`) | **-40 (-88.9%)** |
| Wave 10–13 target functions remaining in Gortex top-50 `bottlenecks` | 14 targeted hotspots (`View::matrix`, `companion_placement_projection`, `RailGesture::sample`, `use_mechanical_settings`, `prism_mesh`, `KeycapsBoardSettingsEditor`, `use_setup_guide_chrome`, `KeycapsWorkspaceBody`, `clip_round_face`, `wall_patches`, `apply_side_panel_cross_bores`, `LayoutCanvasScene`, `PartsLibraryPanel`, `BoardWiring`) | **0** in top-50 `bottlenecks` (`8,793` functions scored; top remaining production bottleneck is `artifact/mod.rs::handle` score 272) | **All 14 cleared from top-50** |
| Gortex `extraction` top candidates (post-campaign) | `#1 Wireframe::build` (70 callers), `#2 collision_qualification/source.rs::read` (254L), `#3 firmware.rs::generate` (202L) | `#1 kernel/src/case.rs::prepare_body` (140L, score 56.4), `#2 constraints.rs::resolve_prepared` (138L, score 54.3), `#3 footprints/src/definition.rs::Registry.normalize` (83L, score 50.7); `Wireframe::build` reduced to **39L** (#4, score 49.3); `source.rs::read` & `firmware.rs::generate` cleared from top-25 | **Top 3 pre-campaign targets decomposed/cleared** |
| Gortex `health` (post-campaign index `health_score: 100`, 16,625 indexed files, 0 failed) | — | `15,127` symbols, mean score `51.6` (grade `D`: A=1,094, B=2,084, C=3,466, D=3,751, F=4,732) | Baseline recorded for future waves |
| `dioxus` / `boardstudio-web-ui-primitives` in `dom`, `host --features page`, `catalogue`, `runtime` (`cargo tree --locked --offline --edges normal,build`, native & `wasm32`) | Present in `host`, `catalogue`, `runtime` | **0 occurrences** across all 4 crates on native & `wasm32-unknown-unknown` | **PASS** |
| `boardstudio_core` / `wire-json` in `runtime` and `web --features page` (`cargo tree --locked --offline --edges normal,build`, native & `wasm32`) | Present in `runtime` & `web --features page` | **0 occurrences** on native & `wasm32-unknown-unknown` | **PASS** |
| Unified `wasm32-unknown-unknown` crate versions across `web --features page`, `renderer`, `worker-host --features cad,mechanical` | Verified unified | Single versions: `web-sys v0.3.106`, `js-sys v0.3.106`, `wasm-bindgen v0.2.129`, `wasm-bindgen-futures v0.4.79` | **PASS (0 duplicates)** |

### Wave 13 Breakdown & Final Verification (`6c625b172`)

- **Lane 13A (`a357eea9b`, `web/crates/layout-core`):** `View::matrix` 290L → 14L orchestrator + 5 `View<'_>` helpers; `companion_placement_projection` 206L → 35L + typed helpers; `RailGesture::sample` 232L → per-variant helpers preserving exact floating-point evaluation order.
- **Lane 13B (`d8cbdd193`, `web/crates/case`):** `use_mechanical_settings` 376L → 152L + `state/{source,request,scene}.rs` (preserving cache-only `try_resolved_mechanical_cached` pre-paint reads and `!saved` scene retention); `draft_mesh.rs` 1,298 prod L → parent + `draft_mesh/{triangulate,edges,prism,proxy}.rs` (`prism_mesh` 224L → 50L via `CapOutline`, deterministic edge order & `draft_mesh::tests` paths preserved).
- **Lane 13C (`76fa74fa9`, `web/crates/workspaces`):** `keycaps_settings.rs` 1,188L → 128L + `{actions,board,editors,palette}.rs` (`KeycapsBoardSettingsEditor` 287L → 12L); `use_setup_guide_chrome` 395L → 114L + `wiring.rs`; `KeycapsWorkspaceBody` 345L → 114L + `{panels,toolbar}.rs`.
- **Codex Sol Review & Fixes (`6c625b172`):** 0 Blocker / 0 High / 0 Medium / 2 Low findings resolved (`view_structure.rs` `mirrored_pair_partner` continues scanning on missing layout; `edges.rs` precomputes `top_z_key` once in `CapOutline::new`).
- **Final Gates (all `exit_code: 0` on `6c625b172` under FD 9):**
  - `cargo fmt --all --check` — clean.
  - `python3 scripts/check.py` (full 6-step gate, 73.1s): `repo`, `tooling`, `build`, `lint` (workspace + 9 WASM crates), `test` (2,419 native tests across 35 binaries + 431 CAD tests), `browser` (CAD browser suite, offline browser, CAD provider, drag suite, collision suite, 51 packaged `wasm-bindgen` browser tests).
  - `python3 scripts/check.py release` (236.9s): optimized release `.wasm` artifacts verified (`boardstudio-web_bg.wasm` 17,156,148 B / 16.36 MiB; `boardstudio_mechanical_worker_bg.wasm` 3,988,246 B / 3.80 MiB; `boardstudio_renderer_wasm_bg.wasm` 1,043,973 B / 1,019.5 KiB; `m1_cad_worker_bg.wasm` 671,742 B / 656.0 KiB).
