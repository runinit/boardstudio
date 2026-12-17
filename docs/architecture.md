# Architecture

BoardStudio is an offline-capable keyboard design workbench with a Dioxus
frontend. Durable design semantics and session state live in Rust: a
synchronous in-process `CoreEngine` applies typed edits, while
`application::Session` owns that engine plus preview, gesture, save and export
bookkeeping on the main thread. Python scripts handle build, content
preparation and checks; the CAD provider is Rust/WASM behind a dedicated
worker. Core runs synchronously in-process with no queued edit tickets:
presentation calls typed methods and reads accepted state.

| Location | Responsibility |
| --- | --- |
| `core/` (`boardstudio_core`) | Facade for split core crates and shared integration fixtures |
| `core/crates/model/` | Canonical format-10 `ProjectDoc`, document-format admission, operations and wire types |
| `core/crates/kernel/` | Geometry, matrix and outline resolution |
| `core/crates/kicad-source/` | KiCad source handling |
| `core/crates/mechanical-base/` (`boardstudio-core-mechanical-base`) | Shared mechanical inputs, keepouts, placement, `EnclosureDatums`, unified `ShellBuilder`, joints, ports, DFM, and shared checks |
| `core/crates/mechanical-compilers/` (`boardstudio-core-mechanical-compilers`) | Architecture compilers (`compilers/`, `gasket/`), stage orchestration (`stages.rs`, `resolve.rs`, `construction.rs`), and parametric live preview (`preview.rs`, `MechanicalPreviewPatch`) |
| `core/crates/mechanical/` (`boardstudio-core-mechanical`) | Mechanical edits (`edit/`), live interference (`live_interference/`), and mechanical integration test suite |
| `core/crates/modules/` (`boardstudio-core-modules`) | Mounted module resolution, occupancy, case/board supports, circuits, and preview preparation |
| `core/crates/electronics/` (`boardstudio-core-electronics`) | Electrical net/pin discovery, allocation, peripheral resolution, and keymap compilation |
| `core/crates/body-preview/` (`boardstudio-body-preview`) | Tier 1 fast preview meshing from `BodyOp`s for live drag/slider updates in `mechanical-worker` |
| `core/crates/mirrored-half/` | Pure derived projector (`project_document`) plus `MirroredPair` mechanical validation and transitions |
| `core/crates/artifact/` | Artifact generation and export preparation |
| `core/crates/engine/` | In-process `CoreEngine` (`dispatch.rs`), typed edits, electrical handoff review and portable archives |
| `application/` | `Session`: owns the `CoreEngine`, executes synchronous typed commands returning `CommandOutcome<T>` + `DirtySlices`, and emits host-owned async `Effect`s |
| `web/src/` (`boardstudio-web` bin) | Dioxus page shell (`main.rs`, `shell.rs`, `shell/router.rs`) |
| `web/crates/runtime/` | `Runtime` drives a real `Session`, runs browser effects (`runtime.rs`, `runtime/effects.rs`), and handles model delivery and presentation-independent operations. Native builds use the `platform` ports with in-memory or unavailable backends. `runtime::test_support` holds the shared test fixtures |
| `web/crates/dom` (`boardstudio-web-dom`) | Leaf DOM facade for browser and inert native backends, including element types, RAII listeners, observers and storage helpers |
| `web/crates/host/` (`boardstudio-web-host`) | Browser storage, IndexedDB persistence, CAD worker clients and renderer host |
| `web/crates/ui-primitives/` (`boardstudio-web-ui-primitives`) | Shared Dioxus UI primitives and event adapters over the DOM facade |
| `web/crates/worker-host/` (`boardstudio-web-worker-host`) | Shared worker implementations and contracts for CAD jobs, accepted mechanical requests and offline manifest policy |
| `web/crates/cad-worker/` (`boardstudio-cad-worker`) | Packaged CAD worker WASM entry point; Tier 2 exact B-rep construction and STEP/STL export (`cad/core/` + `cad/wasm/`) |
| `web/crates/mechanical-worker/` (`boardstudio-mechanical-worker`) | Packaged accepted-mechanical worker WASM entry point; Tier 1 fast `boardstudio-body-preview` meshing via `LivePlacementContext` / `MechanicalPreviewPatch` for live drag/slider updates (Tier 1 in `mechanical-worker` vs Tier 2 exact B-rep in `cad-worker`) |
| `web/crates/offline-worker/` (`boardstudio-offline-worker`) | Packaged offline service worker WASM entry point |
| `web/crates/layout-core/` | Unified `CanvasInteraction` pointer/keyboard state machine and canvas projection |
| `web/crates/ui-model/` | UI vocabulary shared by presentation code: tree contexts, selection, workspace and view state |
| `web/crates/ui-shared/` | Shared UI below all workspaces: declarative `inspector_fields`, RAII `DomEventListener`, unified `<Viewport3D />` (`viewport_3d/`), panels, canvas layers, layout camera, footprint graphics, model import |
| `web/crates/catalogue/` | Bundled component catalogue loading, generator normalization and physical setup proposals |
| `web/crates/workspaces/`, `case/`, `parts/`, `pcb/`, `layout/` | Workspace features (no sideways `-> case` deps): Library, Keymap editor, and keycap fit/settings/3D `<Viewport3D />` assembly viewer; Case viewport overlays and mechanical settings; Parts browser and generators; PCB wiring and physical setup; Layout objects tree, outlines, placement, setup guide |
| `renderer/` | GPU scene rendering, picking and camera behavior |
| `cad/` | CAD provider bindings and the pure-Rust CAD WASM kernel |
| `contracts/rust/` | Shared boundary types (`Pose2`, `Vec2`, mechanical wire types) |
| `footprints/` | Built-in generators, parameters, render context, geometry and normalization |
| `ergogen/library/`, `kicad/` | Vendored model assets and attribution; PCB integration checks |
| `catalogue/` | Component definitions, source assets and bundled examples |

## Document core and session

`ProjectDoc` is the canonical format-10 document
(`core/crates/model/src/model/document.rs`). The storage and archive boundaries
require `format: "boardstudio/v2"` and `formatVersion: 10`.
[`document_format.rs`](../core/crates/model/src/document_format.rs) defines the
current version. `MirroredPair` records the mechanical
link between halves; `mirrored-half` validates every pair
(`validate_pairs`: distinct boards or same-board layouts, finite mapping,
independent ownership) and derives the editable geometry with the pure
`project_document` projector — sources stay canonical, mirrors are computed.
Transitions are typed too: `admit_edit` refuses linked-target edits with
`MirrorEditRefused::LinkedTarget`, and `create_pair`, `set_exception`,
`unlink_pair`, `create_half` move pairs between linked, local, omitted and
removed states.

`Session` (`application/src/session/mod.rs`) holds the `CoreEngine` by value
and exposes direct typed commands: synchronous mutations (`commit_edit`,
`undo`/`redo`, `review_electrical_remap`, `export_commit`, `preview_edit`,
`clear_preview`, `select_parts`, `select_matrix_cell`, `navigate`,
`set_camera`, gestures and `cancel_generation`) return `CommandOutcome<T>`
carrying the typed result, exact `DirtySlices` bitmask and any trailing
host-owned effects without allocating an `OperationId` or emitting
`Effect::Settled`. Genuinely asynchronous host-I/O lifecycles (`open_document`,
`retry_save_op`, `start_generation`, `start_export`, `close_session`, and
`complete`) return `SessionStep { dirty, effects }` (`Persist`, `RunGeneration`,
`RunExport`, `Settled`, …). Durability (`NoDocument`/`Saved`/`Saving`/`Failed`)
and lifecycle (`Empty`/`Ready`/`Closing`/`Closed`) live in the read model next
to the accepted snapshot, scope and selection.

## Runtime composition

Wave 8 puts the shared DOM facade in `boardstudio-web-dom`, a leaf crate with
no Dioxus dependency. `boardstudio-web-host` and
`boardstudio-web-ui-primitives` both depend on it. UI primitives owns the
Dioxus event adapters. Host, catalogue and runtime have no Dioxus dependency
in their production dependency trees.

Production builds of the page and runtime depend directly on split core
crates. The page uses `boardstudio-model`, and runtime uses
`boardstudio-core-artifact` and `boardstudio-core-engine` directly. The page
suite uses the `boardstudio_core` facade as a dev dependency. There is no
`wire-json` feature: edit operations are typed values exchanged in-process
(`CoreEngine` methods and `boardstudio_core_artifact::artifact::*`), never
serialized, and their tests construct them directly. The three-operation
`artifact_request` example remains the Python importer boundary
(import-footprint, extract-mechanical, import-module-board); it parses
requests as JSON values and replies with typed results, which is why
`ArtifactError` keeps unconditional serde derives. Portable `.bsproj`
archive packing/unpacking uses the typed
`boardstudio_core_engine::archive::{pack_project, pack_files, unpack_project}`.

`Runtime` (`web/crates/runtime/src/runtime.rs`) wraps a real `Session` with
direct typed entry points (`commit`, `undo`, `redo`,
`select_parts`, `navigate`, `set_camera`, `preview_edit`, `clear_preview`,
`open_project`, `scope`, `scope_epoch`, `model`) and calls stateless functions
from `boardstudio-core-artifact`. Effect execution lives in
`runtime/effects.rs`, skipping microtask spawning when a
synchronous command emits no effects. A single `subscribe(Rc<dyn Fn(DirtySlices)>)`
callback delivers exact dirty-slice bitmasks so the shell can update durability
badges on `DirtySlices::DURABILITY` without re-rendering the workbench.

`RuntimeReport` (`runtime_report.rs`) is the only notification vocabulary:
`status`/`alert` reports, `transient` one-shot delivery, `publish` into the
shell queue and `take_notifications` to drain it. The same real `Runtime`
compiles natively behind in-memory platform ports, so panel and projection
tests drive the real `Session` and Core with in-memory saves without a
browser.

## Canvas interaction

All pointer and keyboard editing flows through the unified `CanvasInteraction`
state machine (`web/crates/layout-core/src/interaction.rs`). One struct owns
the mode plus `space_down`/`control_down` modifiers and consumes `CanvasEvent`s
(`PointerDown`/`PointerMove`/`PointerUp`, `Begin`/`End`, `KeyDown`/`KeyUp`,
`Blur`, `ScopeChanged`, `WorkspaceChanged`). `CanvasMode` names every gesture
the canvas supports — panning, marquee, part and rail drags (`DraggingParts`,
`DraggingMatrixRail`, `DraggingPartRail`), splay and anchor picking,
part/matrix/mirrored-pair placement and outline-handle drags — so workspaces share hit-testing, snap and preview behavior instead of
reimplementing gestures.

## Offline policy

One service worker serves every route from a validated manifest
(`web/crates/offline-worker/src/service_worker.rs`, `OfflineManifest` in
`web/crates/worker-host/src/offline.rs`). Install caches the shell manifest
(`shell_assets`, always including `index.html`) with a single `addAll`; fetch
serves shell and cached assets first and only stores responses whose URL
matches `runtime_cache_prefixes`. That split keeps the app shell available
offline while heavy provider payloads stay on demand:
`scripts/build-web.py` stages `assets/ergogen-models/`, `assets/cad/`,
`assets/cad-worker/bundled-step/` and `assets/modules/` under those prefixes,
writes `modules-index.json` and `imported-parts.min.json` into the shell assets,
and ships per-module assets lazily instead of inside the shell bundle. Caches are version-scoped and the worker deletes
older same-scope caches on activation.

## Build and test topology

`python3 scripts/check.py` owns the gates. Native-first: `test` runs one
workspace `cargo test` (lib, bins and integration targets) plus the CAD and
KiCad provider suites, so pure controller, projection and layout tests run as
plain `#[test]`. `typecheck` pins the page binary for `wasm32`; `lint` runs
Clippy over the workspace and again for `wasm32` across the page, DOM, host,
worker, runtime, UI and workspace crates. `browser` stays narrow:
the drag smoke test, the CAD browser suite, provider checks and the
packaged-page suite (`scripts/run-wasm-tests.py --all --depth 1`), which owns
every `#[wasm_bindgen_test]` in `web/src/page_suite_tests/` (the host and
worker-host browser tests run there through the page binary's `test-support`
seams); everything else proves itself natively, with
`runtime::test_support` fixtures bridging the two worlds.

See [case generation pipeline](architecture-case-generation.md),
[development commands](../README.md), [product purpose](../PRODUCT.md),
[design system](../DESIGN.md), [domain terminology](../GLOSSARY.md) and
[coding standards](../CODING_STANDARDS.md). The [documentation
index](README.md) separates current references from design, research and
archived workflows.
