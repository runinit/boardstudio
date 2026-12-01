# Accepted PCB conversion results

The accepted Split 42 PCB has 58,177 points across its contours, drills and surfaces, plus 130 ordered model descriptors. At the parent revision, the loaded Case return spent 34.3 ms of renderer-main thread CPU in projection and 51.3 ms in host packet assembly. The board alone produced 2.43 MB of JSON.

`board_packet` spent 8.4 ms building a Rust JSON tree. The outer `json!` then serialized that tree into a second one and freed the first. In the next 24 CPU profile samples, 12 were in the recursive copy, 10 in recursive drop and two in the timing markers. The host spent 45.7 ms recursively copying the base to JS, including per-property string decoding and object and array writes. Mesh copies were a separate part of the host span. [Control profile and function mapping](accepted-pcb-handoff-audit.md)

The accepted PCB now owns the typed preview and a lazily parsed JS base. The first submission that needs the base serializes borrowed fields into one temporary string and lets the browser parse it in one call. Later submissions reuse its arrays through the same PCB allocation, including when appearance or decoded model rows change. The saved renderer source keeps the board alive for full fallback and WebGL replay. Dropping the last owner releases the JS reference. Body patches compare the typed ordered board and the decoded meshes. A changed board checks model descriptors and source buffers before retaining placed meshes. [Accepted source](../../../web/crates/runtime/src/case_preview.rs#L358) · [Host materialization](../../../web/crates/host/src/renderer_host/web.rs#L1558)

## Packaged Case return

The clocks start at the Case click. Chrome 156 compositor events identify the earliest presentation with the current PCB and the final matched presentation on the Radeon 780M.

| Fixture | CPU to renderer entry | Time to current PCB | Time to final frame |
| --- | ---: | ---: | ---: |
| Split 42, 130 models | 374 → 317 ms | 976 → 891 ms | 1,101 → 1,013 ms |
| Split 42, zero models | 378 → 312 ms | 889 → 828 ms | 1,074 → 1,011 ms |
| Split 42, blocked | 235 → 176 ms | 666 → 583 ms | 666 → 583 ms |
| Macro 12 | 56 → 58 ms | 82 → 85 ms | 147 → 143 ms |

These are individual archived-control and optimized-release runs on the same hardware. The loaded release made one 2,434,194-character parse call for the newly accepted board. V8 spent 8.2 ms in the parse.

In the separately stage-tapped loaded comparison, Case projection fell from 34.3 to 2.9 ms of thread CPU and host packet assembly from 51.3 to 24.4 ms. The new packet spent 10.7 ms before the JS parse bridge, including streaming the typed fields and 0.07 ms converting dynamic scene values. The bridge used 8.7 ms. Merging, stamping and typed mesh packet assembly took the remaining 5.0 ms. The stage-tapped run matched the same ordered PCB, uploads and fresh pixels.

## Memory and bridge calls

The isolated WASM replay used the captured Split 42 board and instrumented allocation requests and generated WASM imports. Both arms started with 1.04 MB of typed board data. Figures for Rust allocations are incremental to that source.

| Split 42 conversion | Control | Typed stream |
| --- | ---: | ---: |
| Allocation and reallocation calls | 379,128 | 16 |
| Bytes requested across those calls | 52.21 MB | 8.39 MB |
| Peak additional live Rust bytes | 52.21 MB | 4.19 MB |
| Additional Rust bytes retained | 26.10 MB | 0 |
| WASM-to-JS import calls | 624,202 | 1 |
| Estimated JS heap per live graph in Node | 6.09 MB | 4.91 MB |

The JS heap estimate comes from separate Node processes with seven retained graphs per arm after forced GC. It includes the bridge and excludes browser, renderer and GPU memory. Macro 12 made 534 versus six allocation calls and 793 versus one bridge call. Its old Rust tree retained 24.5 KB, and the streamed string peaked at 4.1 KB before release.

The release comparison pinned the same renderer, worker and model assets in both arms. The page used the same scheduler. The trusted Layout drag saved one revision, including the Split 42 MCU move from −34.5 to −33 mm and its mirrored pose at +33 mm. The verifier compares complete parsed PCB data with array order, model identities, body buffer samples and fresh same-camera RGBA. The typed serializer changes JSON object member enumeration order. Array order and values compare exactly.

The model-loaded return retained 128 unchanged rows and rebuilt both moved rows. Its accepted PCB and body patch uploaded 19,599,588 and 4,466,496 bytes to WebGL in both arms. The zero-model control suppressed model resources locally and delivered identical board data to the loaded fixture. Macro 12 and both dense controls matched the control's accepted upload calls and bytes. The blocked fixture delivered the current PCB, kept 16 historical gaskets, showed the overlap finding and posted no CAD work.

The browser saw a new board object after placement. Forced rejection of Macro 12's body patch and Split 42's retained-model call both took the complete scene path with the already parsed board. The loaded retry sent all 130 model rows. Both retries matched fresh pixels and settled bodies. The save toast expired during the longer loaded retry. The WebGL restore created a new renderer on the same canvas, reused the already parsed board, stamped the current renderer revision and uploaded all 130 models. Fresh pixels and a trusted pick matched after replay. The restore had the previously observed queued WebGL error 1282 before the fresh draw. Focused native coverage passed 21 tests for projection, model reuse, body admission, publication and scope handling. [Prior context recovery](component-placement-presentation-audit.md#retaining-unchanged-placed-models-on-the-live-renderer)

Fresh control attempts timed out before placement when the empty library automatically opened its Demo tray during setup. The latency table uses the archived control, whose product source matches the parent. The successful correctness runs waited for the library to settle before activating a demo.

Raw traces, accepted boards, framebuffers, allocator counts and reproduction steps are in the local audit directory. [Reproduction](/home/chris/.local/state/boardstudio-audits/pcb-handoff-conversions/README.md)

## Integrated release comparison

The coordinator captured fresh Radeon 780M controls on the preserved closure-integrated release and on merge `38e10efe0`. One component placement per fixture and package went through Layout save and Case return. The loaded Split 42 presented its current PCB at 750.0 and 683.7 ms, and its final frame at 866.4 and 794.2 ms. Macro 12 presented its current PCB at 83.3 and 88.1 ms, and its final frame at 146.1 and 147.6 ms. Each pair matched the complete ordered PCB values, poses, model identities, upload calls and bytes, inspector state and final framebuffer bytes. These single pairs establish parity and observed presentation times. The small-board difference needs repeated measurements to determine direction.

On the integrated loaded return, the accepted renderer call started 346.2 ms after the click and took 234.6 ms. The final body patch took 21.6 ms. Attribute the remaining accepted submission across PCB tessellation, models that moved, fingerprinting and GPU upload before choosing the next change. Check whether unchanged PCB regions or layers can be reused using exact inputs, with fresh full-scene replay as the oracle.

The [renderer follow-up](accepted-pcb-renderer-audit.md) attributes that call and compares exact warmed and updated PCB geometry by layer.

Formatting, repo/tooling, the full check (2,212 native tests plus browser checks and lint), and release packaging passed. The paired traces are in the [local evidence directory](/home/chris/.local/state/boardstudio-audits/pcb-handoff-conversions). The integration verifier output is in `.evidence/pcb-conversion-browser-compare.log`.
