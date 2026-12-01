# Changed Case edits on two non-demo projects

## Workloads

The preserved packaged release was built at `aa3e794d71902d783954e8ed032286d22472f518`, whose production tree matches `698502337`. Its page WASM SHA-256 is `5b9904d4d07f8cae8e27c02018240d4e53c4141cc8472655dc7bd655aed1fe2f`. This build includes the class cache that was subsequently reverted. The native replay used the pinned `aa3e794` Core, Session and host sources.

Both projects are synthesized format-9 archives. They use the public project schema, bundled MX switch and controller definitions, and layout geometry authored for this audit.

| Workload | PCB bounds | Parts and enclosure | Accepted PCB contour rings / vertices | Nominal plate rings / vertices |
| --- | --- | --- | --- | --- |
| Ortho96 | 324 × 132 mm | 96 MX switches in a 6 × 16 contiguous array, ten rounded mounting cutouts, one cable slot, four sandwich layers, two side access volumes | 12 / 200 | 108 / 616 |
| Bridge40 | 247 × 108 mm | 40 MX switches in three asymmetric clusters, two milled slots, nice!nano, side reset, eight NPTH mounting footprints, eight aligned tray bosses and two side access volumes | 3 / 52 | 48 / 532 |

Bridge40 has concave lobes joined by an 18 mm wide bridge. The 10 × 4 mm slot splits the bridge cross-section into two 7 mm webs. A disconnected generated outline can trigger an `outline:…:disconnected` finding, so this fixture exercises concavity and holes on one legal board. The first Ortho96 archive reached a preview while its eleven full-radius rectangles failed outline validation. The corrected archive gave each rectangle a small flat at its tangent. Moving the cutouts into the perimeter margins also cleared the PCB warnings. The first Bridge40 archive put each boss inside the corresponding contour hole. Core rejected that ownership, and the outermost controller pads crossed the perimeter. Using NPTH footprints for the matching drills and moving the controller 3 mm inboard resolved both errors. The rejected imports are excluded from timing. [Outline readiness controls](../../../core/tests/outline_clearance.rs#L130) · [CAD mount admission](../../../core/crates/kernel/src/case.rs#L139)

The final native opens reported outline, PCB, and Case ready and each prepared four bodies. Ortho96 retained a warning about absent suspension mounts. Bridge40 retained connector-fit, keycap-overhang and manufacturing warnings, including the tray support advisory about matching PCB holes. The boards model mechanical geometry before circuit routing and fabrication qualification.

## Accepted commit, resolution and capture

The native runner unpacks the archives through Core, opens a Session, and acknowledges persistence in memory. Each warm trial submits a typed wall-thickness or identified access-volume height change through `Session::commit_edit`, reads `resolved_mechanical_cached` on the accepted snapshot, then requests full Case preparation via `prepare_captured_case`. The same-identity repeat returned the same assembly allocation for all rows. Commit timing covers the Session command and Core publication. The packaged input dispatch additionally includes the field handler, adapter preflight, and runtime notifications.

Values are median elapsed milliseconds with eight changed observations per cell, four values per process in two runs on logical CPU 4. Warmups are excluded. The opening moved from 3.3 to 3.7 mm in 0.1 mm steps. Wall thickness moved from 2.4 to 2.8 mm. Native runs use a separate process per board and edit type. The final column calls the exact body-cache fingerprint after capture for every prepared body.

| Board | Edit | Commit | Resolve | Capture after resolve | Four body fingerprints |
| --- | --- | ---: | ---: | ---: | ---: |
| Ortho96 | wall | 3.14 | 22.20 | 0.032 | 0.123 |
| Ortho96 | opening height | 5.24 | 28.57 | 0.034 | 0.122 |
| Bridge40 | wall | 1.44 | 2.47 | 0.035 | 0.144 |
| Bridge40 | opening height | 2.18 | 2.53 | 0.036 | 0.148 |

All wall changes updated the four prepared body records on both boards. Each access height change modified only `layer:mid` on Ortho96 and only `bottom` on Bridge40. Native preparation stayed below 0.051 ms per edit after resolution. The 616-vertex sandwich plate and 532-vertex tray plate differ considerably in the resolution times above. Architecture and the distribution of holes matter alongside vertex count when comparing workloads. [Session commit](../../../application/src/session/mod.rs#L289) · [Accepted host resolution](../../../web/crates/host/src/captured_case.rs#L139) · [Preparation](../../../web/crates/host/src/captured_case.rs#L485) · [Body fingerprint](../../../web/crates/worker-host/src/cad_jobs.rs#L608)

## Packaged Chrome measurements

Chrome for Testing 156.0.8078.73 used ANGLE/Vulkan on a Radeon 780M in isolated headless sessions. The runner imported each archive through the library, visited Layout 3D, and opened Case. It waited for a current `fast-2.5d` or exact scene, no project errors and stable renderer submissions before editing. Timed input uses the visible numeric fields and their normal commit handlers. Each board has four wall and four access-height edits interleaved in one warm session. IndexedDB confirmed consecutive accepted revisions 1–8 with the specified values.

Renderer hooks record accepted scene epochs and correlate worker batches by revision and request ID. Chrome's main-thread `HandlePostMessage` start supplies the worker delivery timestamp. The probe's listener runs after the application and can see the same reply after the body patch has already returned. The first post through last delivery therefore measures the batch interval, and the delivery through `patchBodies` span measures the page-side work. These spans include queueing and overlap work on different pipelines. Fresh presentation requires drawing a patch for the changed accepted geometry, then matching the draw's main-frame ID and compositor begin-frame ID to `AnimationFrame::Presentation`. The earlier rAF and stale draw use the previous renderer epoch.

### Draw and presentation

Values are median elapsed milliseconds from edit dispatch. The brackets give the observed fresh-presentation range.

| Board and edit | Dispatch end | rAF1 / rAF2 | Stale draw / presentation | Fresh draw | Fresh presentation |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ortho96 wall | 6.1 | 23.6 / 92.8 | 36.1 / 60.5 | 177.8 | 206.3 [202.0–209.6] |
| Ortho96 opening height | 6.3 | 24.4 / 86.9 | 35.6 / 54.3 | 165.4 | 196.1 [183.9–207.8] |
| Bridge40 wall | 4.3 | 18.0 / 47.8 | 26.4 / 45.1 | 129.7 | 153.1 [142.2–160.5] |
| Bridge40 opening height | 4.5 | 18.3 / 48.1 | 26.7 / 44.9 | 122.1 | 142.4 [138.9–150.0] |

All 16 edits had stale geometry at both early animation-frame callbacks. The fresh draws reached matched presentation another 19–42 ms later on opening edits and 18–34 ms later on wall edits. The draw-to-feedback interval includes the compositor pipeline through Chrome’s presentation acknowledgement.

### Where the edit spends time

Values are medians in milliseconds. The settings timer is the zero-delay task scheduled from the first frame. Its CPU includes accepted resolution and downstream UI work. It is a wider span than the standalone native resolver. The debounce clock pairs the installation and fire of the production 40 ms timer.

| Board and edit | First microtask CPU | ResizeObserver CPU | Settings timer CPU | Debounce elapsed | Edit to CAD post | CAD batch interval | Last delivery through patch | Renderer patch |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Ortho96 wall | 16.0 | 6.7 | 38.6 | 40.1 | 148.0 | 4.4 | 17.4 | 9.7 |
| Ortho96 opening height | 16.4 | 5.7 | 40.7 | 40.1 | 144.5 | 3.0 | 10.7 | 2.2 |
| Bridge40 wall | 12.3 | 3.5 | 10.1 | 40.1 | 108.1 | 6.0 | 10.3 | 5.0 |
| Bridge40 opening height | 12.2 | 3.5 | 9.9 | 40.1 | 102.7 | 4.4 | 8.2 | 2.4 |

Ortho96's opening changes send one worker batch of 3.7–4.2 kB and patch 11,052–12,672 position scalars for the middle layer. Wall changes send three batches totaling 26.0–26.8 kB and patch 43,020–44,532 scalars across four bodies. Correlation checks match the reply bodies and buffer lengths to the accepted renderer packet. The opening jobs kept unchanged bodies in the mesh cache. [Preview batch partitioning](../../../web/crates/runtime/src/runtime/exports.rs#L290) · [Body patch admission](../../../web/crates/host/src/renderer_host/web.rs#L447)

Ortho96 held 192 board-model descriptors and 576 PCB surfaces. Its 96 generated Cherry shell meshes contributed 1,230,336 position scalars on top of the procedural component bodies. Bridge40 held 82 descriptors and 395 PCB surfaces, with 512,640 position scalars across 40 generated Cherry shells. Both warm scenes had zero separately delivered STEP mesh buffers, although model files were fetched during setup. The accepted edits retained the PCB and keycap meshes.

### Bridge40 reprocesses unchanged sheets on wall edits

All four tray wall changes dispatched the plate, plate foam and bottom foam together in a separate worker batch. Each batch sent 33,272 bytes of request JSON and returned 267,552 bytes of Float32 positions and normals. The renderer's full mesh comparison retained all three. Only the bottom body was patched, with 14,796–15,444 position scalars. The sheet batch took 4.41–6.33 ms from post to delivery and arrived last in three edits, approximately 0.1–1.1 ms after the bottom batch in those cases. The worker intervals overlap, so this timing describes an observed dependency and data volume rather than a projected end-to-end saving. Bridge40's opening edit sent only the bottom, in one 5,067-byte worker request.

The legacy compiler writes the current wall thickness onto every body in this stack. The main-thread and worker cache fingerprint includes that field. Renderer reuse happens later, after the changed prepared records have obtained their results. A follow-up could check the wall-thickness dependency at the body compiler and provider boundaries for flat sheets. The needed controls include integrated plates, trays with walls or cutouts, and matching fast and exact meshes. Ortho96's wall edit changes all four submitted mesh bodies, so its trace offers no evidence of this specific reuse opportunity. [Legacy body compilation](../../../core/crates/mechanical/src/mechanical/compilers.rs#L480) · [Cache key](../../../web/crates/worker-host/src/cad_jobs.rs#L608) · [Exact retained-mesh comparison](../../../web/crates/host/src/renderer_host/body_patch.rs#L108)

### What carried across workloads

- **Preparation carry and retained presentation.** Capturing after resolution stayed below 0.051 ms in native samples across both architectures. Chrome kept the old preview visible through the early frames and submitted only changed meshes. This extends the carry and stale-frame findings from the existing demo audits to two authored non-demo boards with different contour and body workloads. [Preparation audit](complex-board-preparation-and-plate-audit.md) · [Case presentation audit](case-presentation-delay-audit.md)
- **The pre-worker delay generalizes.** Edit to first post took 103–148 ms at the median across the four cases, with about 40 ms of debounce each time. The settings timer consumed about 39–41 ms of main-thread CPU on Sandwich and 10 ms on Tray. Ortho96 also repeated the roughly 16 ms post-input microtask and 6–7 ms ResizeObserver delivery seen in the dense Studio 60 traces. Bridge40 spent about 12 ms and 3–4 ms there. These traces still prioritize the work before the first worker. They also show page-side reply handling, renderer calls and compositor feedback as distinct costs. [Dense edit scheduling](sandwich-finalization-audit.md#accepted-wall-edit-before-worker-dispatch)
- **The bottleneck depends on the edit and architecture.** Ortho96 spent more time resolving the changed access height natively, while its smaller mesh delta reached fresh presentation sooner at the median. Bridge40's larger wall job mostly resubmitted identical sheet meshes. These fixtures use Sandwich and Tray, so the measured gains for Split 42's floating-gasket offsets and motion cuts remain specific to the earlier gasket evidence. PCB placement changes and loaded STEP models also have their own evidence. [Dense gasket offsets](dense-gasket-frame-offset-audit.md) · [Motion cuts](gasket-motion-cut-audit.md) · [Accepted PCB handoff](accepted-pcb-handoff-audit.md)

## Reproduction

The external evidence contains both archives, the generator and its bundled definition input, the browser and native runners, raw per-edit logs, CDP traces and analyses. Serve the preserved release directly. From an `aa3e794` source checkout, use the following commands. The browser and Cargo wrappers acquire the shared FD 9 lock and verify the package or source. [External evidence](/home/chris/.local/state/boardstudio-audits/complex-nondemo-aa3e794) · [Preserved release](/home/chris/.local/state/boardstudio-audits/non-demo-release-aa3e794.YFGqdV/site) · [Browser summary](/home/chris/.local/state/boardstudio-audits/complex-nondemo-aa3e794/browser-summary.log) · [Native summary](/home/chris/.local/state/boardstudio-audits/complex-nondemo-aa3e794/native-summary.log)

```bash
audit="$HOME/.local/state/boardstudio-audits/complex-nondemo-aa3e794"
python3 "$audit/generate.py"
"$audit/browser-run.sh" measure Ortho96 4
"$audit/browser-run.sh" measure Bridge40 4
python3 "$audit/analyze.py"
"$audit/native-build.sh" "$PWD" "$audit/native-target"
"$audit/native-run.sh"
```
