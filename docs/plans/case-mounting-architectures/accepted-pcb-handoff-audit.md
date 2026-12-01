# Accepted PCB handoff after placement

The starting point was the retained-geometry release at `f9c75bdf8`, inherited by merge `e0a54f847`. The control moves a real component in Layout 2D, waits for accepted revision 1 to persist, then returns to a warm Case canvas. Timings below start at the Case click. The earlier pointer release and Layout commit have their own trace. The loaded Split 42 fixture moved the MCU from −34.5 to −33 mm and checked the corresponding mirrored placement at +33 mm. The blocked fixture moved it to about ±53.645 mm. Macro 12 moved one key part.

## Retained release trace

| Archived return | Delivered models | Stale renderer draw starts | Accepted PCB renderer entry | Thread CPU through entry | First CAD post | Final matched presentation |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Split 42 | 130 | 74.9, 114.7 ms | 415.4 ms | 386.0 ms | 947.3 ms | 1,075.3 ms |
| Split 42, blocked | 130 | 67.5, 110.0 ms | 260.4 ms | 222.9 ms | — | 627.0 ms |
| Macro 12 | 0 | 25.5, 33.0 ms | 57.2 ms | 52.4 ms | 101.3 ms | 128.8 ms |

The 115 ms mark is the second stale draw start. From that mark to PCB renderer entry, 298.7 of 300.8 ms elapsed on the renderer main thread. Before the second draw, the first resize-observer update included a 24.3 ms synchronous GPU command-buffer wait with 0.2 ms of thread CPU. The archived main-thread track shows a 10.8 ms CPU timer at 128 ms, a 132.3 ms CPU timer at 139 ms, then 49.2 ms CPU in the first microtask of a different timer at 273 ms. The next microtask includes projection, packet materialization, and the accepted renderer call at 415 ms. Cross-referencing release WASM functions with distinctive source strings and call sites puts 118 of 127 samples from the 139 ms timer inside accepted mechanical resolution. The next timer's first microtask had 45 of 48 samples in the PCB pipeline. Between 322 and 415 ms, the deepest identified stages account for 24 samples in the Case projection, eight in board-value creation, 42 in JSON-to-JS conversion and five elsewhere in the host packet builder. These sample counts identify where the CPU ran. They are distinct from the enclosing elapsed and thread CPU clocks.

The 415–947 ms interval includes the 439.0 ms retained renderer call (437.0 ms thread CPU). From renderer return to CAD post, 91.5 of 92.9 ms elapsed on the same thread. The archived profile samples after the call include the harness's own deep packet hashing and description in addition to host and rendering work. The generation debounce was armed at 271 ms and its callback ran at 936 ms, after the submission and a current-PCB draw. It requested a paint frame at 942 ms, received it at 943 ms, and posted CAD from the subsequent zero-delay timer. There was no CAD worker dependency before PCB renderer entry. Macro 12 had 18.5 ms thread CPU in 40.1 ms from PCB call return to CAD post, consistent with the debounce having time to wait on the smaller board. The blocked run accepted new PCB geometry while keeping the earlier Case bodies and sent zero CAD jobs.

## Source path

- **Capture and commits.** The drag goes through synchronous Runtime/Core commit and asynchronous persistence. Return uses the accepted document and `SceneDelta`. The Case key reads physical document/scene projection via the snapshot- and scope-checked cache, then fingerprints contours, evaluated poses, definitions, nets, models, and module inputs. The authored request captures from that projection, with a separate request fingerprint for the shared PCB-preview cache. Layout 2D in this gesture does not start a canonical Layout 3D board producer. That producer would use the same pipeline with its own projection and lease. [Core commit](../../../core/crates/engine/src/dispatch.rs#L355) · [Physical projection cache](../../../web/crates/host/src/captured_case.rs#L276) · [Case fingerprint](../../../web/crates/runtime/src/case_preview.rs#L37) · [Layout producer](../../../web/crates/runtime/src/runtime/layout_preview.rs#L152)
- **PCB regeneration and delivery.** The authored route synchronously prepares the plan, renders footprint jobs, validates and assembles KiCad content, then parses it into ordered contours, surfaces, drills and posed model descriptors. It reads the current evaluated part frames when assembling the board. This does separate work from the earlier Layout scene commit. The producer checks the owner and lease, rebinds already decoded board models, then notifies the preview slice. The mounted delivery effect resolves any remaining model loads. [Runtime pipeline](../../../web/crates/runtime/src/runtime/scene_preview.rs#L566) · [Job generation](../../../core/crates/artifact/src/artifact/kicad/generation.rs#L63) · [Board assembly](../../../core/crates/artifact/src/artifact/kicad/output.rs#L547) · [Surface extraction](../../../core/crates/kicad-source/src/preview.rs#L551)
- **Host projection.** An accepted board change can miss the warm base even when the renderer and model buffers are retained. The Case projector identifies delivered models by current transforms, builds procedural Layout bodies and labels, and constructs the board `serde_json::Value` with current surfaces, holes and models. The host separately converts it via `serde_wasm_bindgen` to JS, merges the immutable base with scene state, and adds typed mesh arrays and retained markers. Float32Array copy time in the archived loaded run was 3.84 ms for 10,297,008 bytes. This covers mesh arrays rather than the board-value construction or recursive JS conversion. [Case projection](../../../web/crates/ui-shared/src/viewport_3d/host/scene.rs#L223) · [Board value](../../../web/crates/ui-shared/src/viewport_3d/geometry.rs#L22) · [Host packet](../../../web/crates/host/src/renderer_host/web.rs#L1503)
- **Mechanical readiness.** The inspector's accepted resolver and PCB preparation both yield through a paint callback and a zero-delay timer. Their execution order is main-thread scheduling. The Case generation admission path waits for current accepted mechanical settings, saved ownership and eligibility. The prior same-scope scene supplies its bodies during the wait. An eligible retained return gets a 40 ms debounce, then another paint yield before CAD preparation and worker post. [Mechanical effect](../../../web/crates/case/src/mechanical_settings/state.rs#L369) · [PCB effect](../../../web/crates/runtime/src/runtime/scene_preview.rs#L390) · [Paint yield](../../../web/crates/runtime/src/platform/web.rs#L155) · [Generation debounce](../../../web/crates/case/src/cad_presentation.rs#L771) · [CAD prep](../../../web/crates/runtime/src/runtime/exports.rs#L255)

## Packaged stage clocks

The scratch package taps function entry and return in the archived release page WASM. It uses the same renderer, workers, model bundle and Chrome 156.0.8078.73 on Radeon 780M as the retained comparison. The unmodified scheduler control reproduced the archived loaded board JSON and fresh RGBA byte for byte. The stage times below are renderer-main thread CPU in that control. Child rows are included in their parents.

| Loaded Split 42 stage | Thread CPU |
| --- | ---: |
| Accepted mechanical resolution, separate timer | 125.0 ms |
| Authored PCB preview pipeline | 48.3 ms |
| ↳ Plan preparation / footprint jobs / validate and assemble KiCad content | 4.2 / 13.5 / 12.4 ms |
| ↳ Parse and extract the PCB preview | 16.9 ms |
| ↳↳ KiCad parse / parsed tree to board surfaces, drills, models and diagnostics | 1.9 / 13.4 ms |
| Case host projection after preview delivery | 34.3 ms |
| ↳ Construct Rust board JSON value | 8.4 ms |
| Host scene packet | 51.3 ms |
| ↳ Convert base JSON value recursively to JS | 45.7 ms |

The first physical capture cache read on Case return took about 0.02 ms CPU. The resumed native preview poll took 49.3 ms CPU including the 48.3 ms pipeline, request capture, publication and cached model binding. All 130 decoded rows were available on the first accepted submission. The control's 417 ms renderer entry closely reproduced the archived 415 ms. The early warm projection at 8 ms and later accepted projection at 327 ms had different inputs. The earlier one took 3.2 ms CPU.

## PCB-first scheduling trial

The scratch harness identified the actual mechanical continuation by its WASM stack and the resolver stage inside its timer task. The trial changed that timer from zero to 17 ms once after the Case click. Chrome still owned the timer handle and cancellation, and the application kept its post-yield owner, scope and generation checks. The change let native PCB preparation and renderer admission run first. This compares scheduler order without changing the edit, artifacts, renderer, worker or resolver algorithms.

| Case return | Accepted PCB entry, control → trial | First current-PCB presentation | First CAD post | Final presentation |
| --- | ---: | ---: | ---: | ---: |
| Split 42, 130 models | 417 → 312 ms | 976 → 859 ms | 968 → 1,014 ms | 1,101 → 1,136 ms |
| Split 42, zero models | 389 → 239 ms | 889 → 756 ms | 934 → 943 ms | 1,074 → 1,096 ms |
| Macro 12, zero models | 61 → 54 ms | 82 → 66 ms | 118 → 124 ms | 147 → 153 ms |

The zero-model Split 42 control used the same Cherry settings and placement with local model-resource failures to suppress decoded rows. It produced byte-identical board JSON to the loaded pair. Its control still used 124.9 ms of CPU for mechanical resolution, 48.3 ms for the PCB pipeline, 31.3 ms for Case projection and 57.5 ms for the host packet. Macro 12 used 3.7, 1.4, 0.4 and 0.7 ms respectively.

In each completed pair, moving mechanical work later advanced the first presentation with the accepted PCB and deferred the final Case presentation. In the loaded control the 40 ms generation debounce was already armed at 272 ms and expired during PCB work. In the trial it armed at 963 ms after the accepted PCB draw. The mechanical resolution took 125 ms CPU in both arms. The stage and presentation clocks support keeping the existing order for final Case readiness. The costly board-value and JS conversions remain separate opportunities on the PCB path.

The blocked control spent 1.0 ms CPU on mechanical resolution and 30.1 ms on its PCB preview pipeline. It accepted both current MCU poses, retained all 16 historical gaskets, showed the overlap error in the inspector and on the canvas, disabled generation and exports, and posted no CAD work. Its complete board JSON and fresh RGBA matched the archived blocked run. The blocked priority session timed out opening the demo tray before an edit, so the ordering intervention has three completed pairs and an independent blocked control.

## Oracle and reproduction

The browser checked the durable revision and component pose, the complete renderer board JSON with ordered contours, surfaces, drills and model poses, ordered model rows and sampled body buffer descriptors, current PCB selection on Split 42, build-readiness labels and controls, and same-camera fresh RGBA. The blocked control checked the visible overlap finding. Macro 12 also matched the visible ordered diagnostic panel, including its 15 warnings. For the loaded and zero-model Split 42 pairs, the diagnostic oracle covered visible alerts and build readiness with the PCB selected. The renderer packet carries geometry and model descriptors. Internal PCB diagnostics, complete Rust findings, and simulated superseding revisions were outside that oracle.

The measurements are single pairs from the same Chrome/GPU configuration. The committed deliverable is this audit. The scratch package builder, scheduling probe, verified scripts, hashes, traces and RGBA are under `~/.local/state/boardstudio-audits/accepted-pcb-handoff/`. See `README.md` for reproduction, `stage-parity.log` for the three successful pairs, `blocked-control-verification.log` for the blocked archive comparison and `browser.log` for the complete batch.
