# Split 42 component placement and Case presentation

A real Layout drag changed the Split 42 MCU from (−34.5, 11) to (−33.0, 11) mm and saved document revision 1. On the AMD Radeon 780M, returning to Case still spent 416 ms rebuilding the accepted PCB with the previous Case bodies, then 531 ms rebuilding the same PCB as the current Case bodies arrived. The zero-model run presented the current assembly at 1,785 ms. A guarded scratch substitution of the final body patch saved 272 ms to matched presentation in a separate paired run and produced byte-identical final viewport captures.

## Ranked findings

1. **The final scene repeats PCB work.** Both costly zero-model submissions included the same ordered PCB contours, 258 drill rings, 1,058 surface descriptors and 130 model descriptors at the current accepted placement. The last submission changed 15 bodies. Thirteen were mechanical and two were the mirrored procedural MCU housings. A separate 1 ms CPU profile sampled about 254 and 249 ms of self time in the renderer's triangle containment function on the second and third submissions. The packed function index was matched to the named renderer build by signature, instructions and its two call sites in surface clipping. The trace attached these samples to the corresponding `setScene` intervals. The final Radeon swap took about 2.4 ms. [Surface clipping](../../../renderer/src/geometry.rs#L130) · [Triangle containment](../../../renderer/src/geometry.rs#L275)
2. **Loaded assets turn the same return into four submissions.** The first replacement removed the 130 previously accepted meshes and brought back 88 procedural housings. The second brought in the current PCB descriptors and holes with no mesh rows. The third accepted the 130 delivered meshes at the current descriptor poses and removed the now-redundant housings. On a single loaded run its renderer call took 9,288 ms, including 458 ms in measured WebGL `bufferData` calls totaling 710 MB. The last submission changed 13 mechanical bodies and left the PCB and model descriptors unchanged. It copied another 650 MB from page WASM into JS in 240 ms and took 3,564 ms inside the renderer, with 4.47 MB in WebGL buffer uploads. Model packet IDs, paths, sizes and sampled mesh data matched between the final two submissions. The small amount of final GPU buffer data also agrees with reuse inside the renderer. Source inspection shows that reuse follows deserialization, PCB tessellation, model transforms, bounds scans and object fingerprinting. Per-step timing inside that loaded rebuild remains unresolved. [Host packet assembly](../../../web/crates/host/src/renderer_host/web.rs#L1487) · [Renderer acceptance](../../../renderer/src/wasm/render.rs#L6) · [PCB model transforms](../../../renderer/src/wasm/scene.rs#L404)
3. **Case can keep displaying the old fallback pose on a blocked revision.** The opposite drag moved the MCU to approximately (−53.645, 11.368) mm, also at revision 1. Its second upload contained the accepted PCB and both moved U1 descriptors. The procedural left MCU mesh still started at x = −43.700, the same vertex as before the edit. The mirrored fallback was also unchanged. Generation stayed disabled with the gasket tab overlap error and the view remained stale throughout the 12 s observation. On the successful move, the same fallback updated only with the last upload, with the equivalent left vertex moving to x = −42.200. PCB descriptors update independently of the procedural bodies because the latter are projected from the displayed CAD snapshot. [Case preview ownership](../../../web/crates/runtime/src/runtime/scene_preview.rs#L29) · [Case projection sources](../../../web/crates/ui-shared/src/viewport_3d/host/scene.rs#L235) · [Blocker handling](../../../web/crates/case/src/cad_presentation.rs#L917)
4. **The first mount loses the warm canvas on this path.** The returns all opened a new renderer and canvas when the full warm scene key missed. The new canvas and renderer stayed together through the remaining submissions. Its first small upload combined retained Case geometry and procedural components with just the PCB outline. It dropped the prior PCB holes, surfaces and model descriptors. Loaded and selected stock runs preserved the PCB row selection but reset a deliberately orbited camera to the default angles. The pool looks for a matching render-content key and otherwise prefers an unkeyed slot or a fresh canvas while capacity remains. [Pool lookup](../../../web/crates/host/src/renderer_host/web.rs#L104) · [First mount and fit](../../../web/crates/host/src/renderer_host/web.rs#L342)

## Accepted submission stages

Every row below is one `setScene` call on the returning Case renderer in a fresh browser session. Host copy times are the measured runs of typed-array constructors of at least 1 KiB immediately before the renderer call. They cover the large allocations in packet preparation. Host projection, JS conversion of descriptors, application callbacks and worker handling also occupy the enclosing trace spans. WebGL columns are the renderer-side buffer transfers observed through `bufferData`. The duration column includes the entire renderer invocation.

| Split 42 stage | Mode at submit | Bodies / decoded models | Host float copy | Renderer call | WebGL buffer data |
|---|---|---:|---:|---:|---:|
| Light 1, retained bodies and outline | stale | 193 / 0 | 0.34 ms / 2.26 MB | 15 ms | 2.0 ms / 2.82 MB |
| Light 2, accepted PCB and retained bodies | stale | 193 / 0 | 0.29 ms / 2.26 MB | 416 ms | 7.0 ms / 16.62 MB |
| Light 3, accepted PCB and current bodies | fast-2.5d | 193 / 0 | 1.19 ms / 2.15 MB | 531 ms | 0.9 ms / 4.47 MB |
| Loaded 1, retained bodies and outline | stale | 191 / 0 | 3.96 ms / 8.69 MB | 31 ms | 5.0 ms / 9.23 MB |
| Loaded 2, accepted PCB and retained bodies | stale | 191 / 0 | 3.92 ms / 8.69 MB | 414 ms | 6.8 ms / 16.95 MB |
| Loaded 3, delivered models with accepted placement | stale | 103 / 130 | 251 ms / 650 MB | 9,288 ms | 458 ms / 710 MB |
| Loaded 4, accepted CAD bodies | fast-2.5d | 103 / 130 | 240 ms / 650 MB | 3,564 ms | 0.5 ms / 4.47 MB |

The intermediate zero-model packet updated the board outline, holes, copper, mask and silkscreen inputs while its procedural MCU geometry stayed old. Renderer sequence values in the tables and logs increment on each submission. The persisted project revision changed once. The assembled renderer packet uses the current selection from display state. The current Case bodies were completed worker output displayed in fast 2.5D. The light trial posted its three body-job messages around 1,042 ms and saw their replies at 1,055–1,067 ms. The last main-thread callback began at 1,067 ms, used 690 ms of thread CPU and included the 531 ms renderer call. The first click-following callback used 133 ms of thread CPU. These spans overlap.

| Radeon fixture | Input to first draw / presentation | Accepted PCB transition draw / presentation | Last draw / matched presentation |
|---|---:|---:|---:|
| Split 42, zero decoded meshes | 175 / 188 ms | 1,029 / 1,033 ms | 1,777 / 1,785 ms |
| Split 42, 130 meshes before the move | 300 / 312 ms | Coalesced with model arrival at 10,963 / 10,986 ms | 15,136 / 15,164 ms |
| Split 42, blocked move | 179 / 194 ms | 690 / 721 ms | 703 / 721 ms, stale |
| Macro 12, switch move | 82 / 92 ms | 126 / 133 ms | 189 / 196 ms |

Macro 12 saved revision 1 when its switch moved from x = −4.7625 to −4.0107 mm. Its three renderer calls took 3.2, 2.6 and 4.6 ms. The alternate shape reproduced the scene handoff sequence with a much smaller renderer cost. The blocked Split 42 returned with two submissions of 15 and 234 ms. Loaded Split 42 produced no separate presented frame for the second scene before model delivery superseded it. The last two draws in each successful run were folded into a single compositor frame while the backing buffer resized.

## Scratch patch and minimum handoff

For the matched light pair, both arms used the same package, Radeon backend and saved MCU move. Both restored the deliberately orbited seven-value camera through the existing renderer `view` pose command on remount, since the stock changed return re-fits the new canvas. The scratch branch intercepted only the final renderer invocation. Its guard checked the entire ordered PCB input other than the renderer sequence, plus theme, reference, assembled mode, matching body ID order, nonempty stack, and zero delivered meshes. It byte-compared the body buffers and issued one native `patchBodies` call with 15 upserts. By then the app had already serialized the full packet. Both arms accepted the final scene, matched packet descriptors, drew with the same 1127 × 445 backing size and kept the PCB row selected. Final clipped viewport PNGs were byte-identical.

| Matched light pair | Final renderer call | Guard | Last draw | Chrome presentation |
|---|---:|---:|---:|---:|
| Full upload with camera restoration | 354.3 ms | — | 1,511.3 ms | 1,519.6 ms |
| Body patch with camera restoration | 22.1 ms | 39.5 ms | 1,239.8 ms | 1,247.4 ms |

The existing host already picks `patchBodies` when its base key and the authored appearance match. The Case base key includes procedural source content alongside the accepted PCB and model information. On this edit it changes while the canonical PCB and delivered mesh inputs remain stable. To make the fast path correct for this transition, the equality test needs to cover the PCB frame, contours, drill rings, ordered surfaces, model asset and placement state independently from patchable Case and procedural body entries. The patch must also keep the fresh selection/visibility state and update bounds and stack roles. The scratch control proves this narrow case with the current body patch and one visual configuration. It leaves textured or exploded configurations, model-loaded parity and production host serialization savings unmeasured. [Base-key construction](../../../web/crates/ui-shared/src/viewport_3d/host/scene.rs#L302) · [Host patch admission](../../../web/crates/host/src/renderer_host/web.rs#L420) · [Existing body patch](../../../renderer/src/wasm/render.rs#L92)

- Reattach the same Case canvas by project session and physical scope when available, with its camera and last complete display. While a new accepted PCB is pending, the retained scene can remain explicitly stale. The stripped first upload delivers no current geometry in these fixtures.
- Apply the accepted PCB and component placement coherently. The moved MCU changed print/surface and drill inputs as well as transforms, so the board update must survive any coalescing. Missing decoded models should use procedural bodies from the current accepted placement. When previously verified meshes match the current accepted asset identity, the new descriptors can reuse their geometry with refreshed transforms. New or changed assets still require delivery or a current fallback.
- When generation succeeds, apply the current CAD delta once. If the canonical PCB and model base is already displayed, update just the affected bodies. If it has yet to be displayed and the accepted inputs are ready together, submit the combined scene once.
- When generation is blocked, preserve the blocker and keep historical Case bodies visibly stale while showing the current accepted PCB and MCU placement. Retain current-owner guards on handles, picking, collision and export. A blocked result cannot require later successful CAD to repair visible placement. The Macro 12 control exercised the same update sequence and offers a second shape for acceptance.

## Evidence and reproduction

The immutable site was the coordinator's verified `666089bdd` release, page WASM suffix `dxh687ee7f5c766824`, renderer WASM SHA-256 `8d9be9f42b4ac86e02e37e969d218abb236ce11bdf64cf1e60d0d4cedb545f02`. Chrome CDP `SystemInfo.getInfo` reported ANGLE on AMD Radeon 780M, Mesa radeonsi. The active Case context independently reported Radeon through `WEBGL_debug_renderer_info`. The browser viewport was 1513 × 843 at DPR 1. Zero-model Case started and settled at 1127 × 445. Loaded Case started and settled at 1127 × 492. Return canvas briefly expanded to 1127 × 711 before the status/chrome resized. This is a headless hardware trace. The sample profile, detailed packet probes and User Timing incur their own cost. The comparable patch pair used the same probes and retained the same packaged files. The single loaded run establishes the observed cost and sequence on this machine.

The evidence bundle at `/home/chris/.local/state/boardstudio-audits/component-placement-666089bdd/raw-evidence.tar.gz` contains the harness, raw packet logs, accepted documents, edit and return traces, CPU profile, symbol correspondence, summaries and screenshot parity. The component harness reused the coordinator's pointer gesture and IndexedDB checks and the existing presentation trace setup. The original SwiftShader timings remain in the coordinator's `gasket-component.log`. They used the same MCU move. The Radeon runs reproduce the expensive renderer path independently of SwiftShader's compositor delay.

From the research worktree, extract the raw bundle to a scratch directory and run with fresh prefixes.

```bash
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
audit_dir=/home/chris/.cache/tmp/boardstudio-component-audit.aRPXey
python3 "$audit_dir/component_audit.py" reproduce-light
python3 "$audit_dir/component_audit.py" reproduce-loaded --loaded --selection
python3 "$audit_dir/component_audit.py" reproduce-blocked --direction=-1 --pixels=55
python3 "$audit_dir/component_audit.py" reproduce-macro --demo 'Macro 12'
python3 "$audit_dir/component_audit.py" reproduce-baseline --selection --capture --restore-camera
python3 "$audit_dir/component_audit.py" reproduce-patch --selection --capture --restore-camera --patch-final
python3 "$audit_dir/summarize.py" "$audit_dir/reproduce-baseline.json" "$audit_dir/reproduce-patch.json"
```

The exact internal split between bulk deserialization, tessellation, model transforms, fingerprinting and driver work remains open for the loaded fixture. The scratch route leaves the app's host accounting in place and does not exercise a renderer lost-context replay. The worktree and immutable releases were read-only throughout.

## Integrated placement fixes

Commit `a4b919ae2` derives procedural component poses from the displayed PCB capture. Historical Case bodies can stay visible while generation is pending or blocked. In the blocked Split 42 trial, both mirrored MCU housings moved with the accepted PCB, all 16 historical gasket meshes stayed in place, and Settings and Build kept generation and mechanical exports disabled. The Macro 12 control also moved its fallback with the PCB.

Commit `b522bc756` checks the ordered PCB geometry and loaded meshes before the host copies arrays into a JavaScript scene packet. Matching inputs allow a body patch. A changed base requires a full submission. In the lane's WebGL context replacement test the new renderer received all 193 current bodies, including the latest patched geometry.

### Packaged release replay at `ca82b9156`

One matched Radeon 780M pair moved the MCU from −34.5 to −33.0 mm with 130 models loaded. Both arms used the same package, selected the PCB, and restored the captured orbit through the harness. The fresh 1127 × 492 RGBA framebuffers and clipped PNGs were byte-identical. Chrome's matched compositor presentation supplied the end time.

| Loaded Case return | Production patch | Forced full |
|---|---:|---:|
| Full submissions / patches | 3 / 1 | 4 / 0 |
| Final host bytes copied | 1,879,776 | 649,947,168 |
| Final renderer call | 25.05 ms | 3,427.00 ms |
| Case click to fresh presentation | 10,849.62 ms | 14,176.10 ms |

Before the final patch, the production arm still submitted two scenes without decoded models and then restored all 130 models. The restoration alone took 9,288.56 ms in the renderer and uploaded 709,660,128 bytes through WebGL. Retaining unchanged meshes across placement is the next measured opportunity. The preceding accepted PCB submission took 422.86 ms.

The integrated zero-model blocked control reproduced the opposite MCU move. The two fallback housings moved by −19.145 and +19.145 mm along X, the PCB stayed selected, and all 16 historical gasket meshes matched the retained geometry. The interface marked the Case stale and disabled geometry generation, STL, STEP and full package output.

Formatting, repo/tooling, the full check (2,207 native tests plus browser checks), and release packaging passed. The local run directory is recorded in `.evidence/component-integrated-directory.log`. The host and framebuffer checks are in `.evidence/component-integrated-verification.log`, and the compositor observations are in `.evidence/component-integrated-{patch,full}-trace.log`.

### Retaining the parked Case canvas and decoded models

Commit `0228afaf1` keeps the complete parked Case view while the accepted PCB is pending. At publication it applies the current board geometry and instance poses with decoded meshes matched by asset digest, decoder format and packaged STEP handling. A same-filename STL replacement with a different digest delivered new geometry for all 12 instances in the lane's browser control.

In one matched Radeon placement pair the accepted scene and final body patch replaced three full scenes and a patch. WebGL buffer uploads across the return fell from 740,321,340 to 24,066,084 bytes, and the fresh frame presented at 4.44 s versus 10.42 s. The baseline camera was matched to the warm arm for the pixel comparison. On the loaded blocked move the accepted MCU positions updated, all 16 historic gaskets remained visible, and mechanical package generation stayed disabled. The Macro 12 control used its procedural switch fallback.

The accepted PCB call still copied 650,066,112 host bytes. Of these, 641,352,528 bytes were model attributes for 130 instances across five asset paths. Three paths appeared 42 times each and two paths appeared twice each. One instance per path represented 16,068,744 bytes. This count establishes repetition in the captured packet. Production reuse requires matching verified geometry and accounting for each instance's current pose. Counts are in `.evidence/mesh-integrated-model-repetition.log`.

The coordinator repeated the loaded move on the packaged merge `f3a6b8209` and compared it to the retained 10.42 s baseline capture at the same camera pose. The parked renderer presented the historical view at 164 ms. The current frame presented at 4,276 ms, including 3,429 ms in the full accepted-PCB renderer call. That call was preceded by 202 ms of measured host float copies. The final body patch took 21 ms. The fresh RGBA bytes matched the baseline and the subsequent full replay after WebGL context replacement. A pointer click after replay selected the current bottom body. The replay probe observed a queued WebGL error 1282 before its fresh draw. The draw and readback completed without another error.

Formatting, repo/tooling, the full check with 2,208 native tests and the browser suites, and release packaging passed. The integrated parity assertions and timings are in `.evidence/mesh-integrated-parity.log`. The run directory in `.evidence/mesh-integrated-dir.log` contains the raw traces and framebuffer captures.

Independent Macro 12 recovery probes on the pre-retention and integrated packages both started with an empty WebGL error queue before forced context loss. On each package the first three errors during restoration came from `deleteBuffer` returning `INVALID_OPERATION`. Both restored the same pixels and camera as before loss. This establishes a pre-existing cleanup issue on the small control. The larger loaded trial observed the same error code without per-call tracing. See `.evidence/mesh-recovery-comparison.log`.

### Retaining unchanged placed models on the live renderer

Commit `f9c75bdf8` lets an accepted PCB submission reference an existing placed model. The host checks the current descriptor and source buffers. The renderer checks its accepted revision, row identity, baked transform bits, color, render ID and groups before reserving the object for its new draw slot. Moved placements use the complete mesh path. The saved host source can recreate the entire scene when the context changes.

In the lane's paired Radeon 780M release trial, 128 models were retained and both moved MCU instances were rebuilt. The accepted call copied 10,297,008 host bytes versus 650,066,112 on the warm baseline. Both uploaded 19,599,588 bytes to WebGL. Updated presentation fell from 4,287 to 1,075 ms. Fresh framebuffers, accepted descriptors, and poses matched. The blocked move, Macro 12, replacement of a same-named STL and context replay with a trusted pick were verified in separate controls.

An instrumented release isolated the CPU and heap effect. Assembly of placed models fell from 2,093 to 5 ms, and their fingerprinting fell from 823 to 2 ms. Peak live renderer heap during the accepted call fell from 1,434,387,351 to 682,337,021 bytes. Both arms settled at 654,454,296 bytes. These allocator figures exclude Chrome and GPU allocations. The comparison and reproduction assets are in the [retained-geometry evidence](/home/chris/.local/state/boardstudio-audits/retained-scene-geometry/RESULTS.md).

At the integrated merge `e0a54f847`, the coordinator ran both arms on one packaged release with model retention enabled or disabled. The fresh frame presented at 1,179 ms with retention and 4,257 ms with complete submissions. The accepted renderer calls took 457 ms and 3,386 ms, with identical WebGL upload bytes. The first historical frames presented at 174 and 133 ms, respectively. Exact poses, model descriptors, fresh pixels, full context replay and pointer picking passed. Replay still queued error 1282 before the fresh draw. The first setup attempt timed out opening the demo before an edit; both measured arms used the same trusted pointer click to open it. This is one instrumented pair on Radeon 780M. Formatting, repo/tooling, 2,209 native tests, the full browser and lint gates, and release packaging passed. See `.evidence/retained-integrated-parity.log`.
