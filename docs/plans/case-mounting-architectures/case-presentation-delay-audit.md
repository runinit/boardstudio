# Case presentation delay in the packaged app

## Result

A warm Split 42 return can reuse the entire Case scene and still spend several hundred milliseconds in both the main-thread workspace update and the headless compositor. With the integrated package and SwiftShader, the retained Case drew at 336 ms and Chrome presented that frame at 813 ms in the counter-settled trial. On the same package and scene, changing only the browser graphics backend to the AMD Radeon 780M reduced the matched swap span from 466–484 ms to 9 ms. The hardware trial still spent 288 ms in the initial application callback on its immediate warm return.

The loaded wall edit had two long spans before CAD began. Across the two packages, the first post-rAF timer's thread CPU fell from 436 to 260 ms while the overlapping stale-scene swap stayed near 580 ms. First CAD post stayed near 690 ms, and fresh draw near 765 ms in this harness. A later rAF callback waited while the stale-scene swap was pending and the main thread continued to service short timers. The renderer recorded the fresh draw at 768 ms on SwiftShader and 476 ms on Radeon, measured from input. The hardware trace linked the fresh draw to compositor presentation at 524 ms. The SwiftShader fresh draw reached compositor submission at 789 ms, and its swap remained open through the end of the 1.79 s trace.

## Retained baseline

The coordinator's `model-loaded-Split-42-carry.log` and `model-loaded-Split-42-integrated-offset.log` both recorded a 130-model Case before the edit. The warm return benchmark ended at 799 and 761 ms respectively, with zero scene submissions. The fresh `fast-2.5d` mode appeared at 946 and 1,012 ms after wall input. First CAD post to last reply took 27 and 28 ms, and `patchBodies` took 10.1 and 9.9 ms. These are separate clock intervals. The 12 s `doneMs` is the old harness timeout waiting for `exact`. Both steady pre-edit scenes were in `fast-2.5d` too. The retained rAF1/rAF2 pairs were 279/728 ms and 336/615 ms. The accepted [offset investigation](wave-n-latency-killers-handoff.md) supplies the independent geometry attribution.

## Method and identity checks

Pinned Chrome 156.0.8078.73 ran in isolated headless WebDriver sessions at a 1513 × 843 page viewport and DPR 1. Each trial used the immutable `carry` or `pre-erosion` packaged site through the repository's loopback server. The web WASM asset suffixes were `dxhf5ddeb1033a1384c` for carry and `dxhb0a2b4544e8d0` for integrated-offset, matching the retained logs. The adapted harness dispatched the same in-page synthetic click or wall edit and recorded an input mark in the page clock. It used DOM observers for lease counters and preview mode, the original benchmark's rAF readiness check, and markers around renderer calls and CAD message delivery. CDP tracing covered the renderer, compositor/Viz, GPU and V8 GC. `tdur` is the traced thread CPU time where Chrome supplies it. For presentation, the analysis followed the main-frame ID through compositor draw, surface aggregation and display swap, and checked the associated `AnimationFrame::Presentation`. These are Chrome headless presentation acknowledgements.

Case was prepared with the Cherry profile in the loaded Split 42 trials. Layout retained canvas/renderer 1/1 at 1127 × 783 and Case retained 2/2 at 1127 × 492. Case CSS bounds were 1127 × 491.8125. Case retained 130 distinct accepted model IDs across the return and edit, with 42 instances each of `a60c95294dc82f03`, `dd931656985824ce` and `1fd750d21afd8d90`, and two each of `e61e8858d35d5326` and `65351f527d090ca6`. The accepted packets held 80,169,066 position scalars across those instances. The renderer probe records the IDs, references, asset paths, geometry hashes where supplied and buffer lengths with sampled positions. Its descriptor fingerprint excludes revision and remains distinct from the app's internal scene key.

Across the matched graphics-backend trials, the integrated Case descriptor fingerprint was `d91a4ffa` before the edit and `2cf57f68` after the 2.00 → 2.50 mm wall edit. The model fingerprint stayed `1cc1c378`. Warm reacquisition reset the lease counters to zero and advanced the draw count to one with the original scene. The edit advanced the scene and body-patch counters to one and the draw counter from one to four, without a full `setScene` or renderer replacement. The Split 42 control with the keycap profile unassigned held 130 model descriptors, zero accepted model meshes and a 1127 × 445 Case backing buffer, with descriptor `e162b5d0` before editing and `9fefe5d2` after. The two Split 42 model loads therefore include a canvas-height difference. The Macro 12 shape control used zero loaded meshes with the same 2/2 Case lease identity and changed the fingerprint from `b5848891` to `dd8c11c6`. Its backing size changed from 1127 × 568 before the edit to 1127 × 492 afterwards. A separate Macro 12 Cherry-selection attempt remained at zero accepted models in Layout after 68 s and was excluded from the loaded comparisons.

## Warm return

All endpoints below are milliseconds from the same-origin click. The benchmark rAF is the extra callback after its readiness poll sees the advanced draw counter. “Counter-settled” waits for at least 500 ms of stable Layout counters before clicking Case. All returns in the table advanced the Case draw counter with zero scene or body-patch submissions.

| Fixture and trial | Draw counter | Benchmark rAF | Matched presentation | GPU-thread swap span, wall / CPU |
| --- | ---: | ---: | ---: | ---: |
| Carry Split 42, 130 models, SwiftShader immediate | 585 | 611 | 1,077 | 480 / 1.6 |
| Carry Split 42, 130 models, SwiftShader counter-settled | 338 | 818 | 818 | 467 / 1.4 |
| Integrated Split 42, 130 models, SwiftShader immediate | 585 | 1,083 | 1,082 | 484 / 1.4 |
| Integrated Split 42, 130 models, SwiftShader counter-settled | 336 | 813 | 813 | 466 / 1.4 |
| Integrated Split 42, zero models, SwiftShader immediate | 201 | 234 | 306 | 93 / 1.6 |
| Integrated Split 42, zero models, SwiftShader counter-settled | 210 | 333 | 333 | 112 / 1.1 |
| Integrated Split 42, 130 models, Radeon immediate | 326 | 359 | 349 | 9 / 1.2 |
| Integrated Macro 12, zero models, SwiftShader immediate | 112 | 136 | 222 | 100 / 1.1 |

In the integrated loaded SwiftShader returns, the captured click dispatch itself ended in under 1 ms. The application microtask that followed occupied 515 ms wall and 504 ms thread CPU immediately, and 301 ms wall and 298 ms thread CPU after the counter-settled wait. Canvas reacquisition's `resetTransientView` and `fit` together took under 1 ms. Over both traces, recorded layout was at most 8 ms, style-tree updates at most 6 ms, paint at most 3 ms, minor GC at most 3 ms, and the first Case `render` ran for about 6 ms. The immediate trial overlapped the preceding Layout swap, which ended at 577 ms after the Case click. Waiting for stable Layout counters reduced the observed time to draw. The ensuing Case swap remained 466 ms.

On the counter-settled SwiftShader return, the benchmark saw a draw at 376 ms and waited for its extra rAF until 813 ms. The matched frame's compositor submission was at 342 ms and its swap finished at 813 ms. The renderer main thread recorded no long task between the readiness poll and the swap acknowledgement. The 466 ms swap was visible as a wall-clock span with only 1.4 ms GPU-main-thread CPU measured inside it. Chrome recorded short sync-token events around command submission and did not expose a specific underlying fence or raster cost for the long span. The Radeon intervention retained the same canvas size, identities and fingerprints and shortened that span to 9 ms, with 349 ms click-to-presentation.

## Wall edit

The first rAF observed stale geometry in the loaded integrated SwiftShader trace. An app callback in that animation frame installed a zero-timeout timer. It began at 99 ms and ended at 364 ms, just before rAF2 at 365 ms. The callback's 260 ms of thread CPU identifies application execution even after the offset improvement. The trace does not resolve the exact WASM call responsible for the whole callback. The source has two paint yields on the Case edit path, in accepted mechanical settings resolution and native preview preparation. Each uses a rAF followed by a zero-delay timer. The trace also recorded the later app rAF request at 429 ms, callback at 687 ms, and the zero-delay timer that posted CAD at 692 ms. The main thread serviced the 40 ms probe timers while waiting. The stale-scene swap occupied 105–686 ms, crossing both CPU work and later idle time. The carry capture held the same Case fingerprint and backing dimensions. It spent 441 ms wall and 436 ms thread CPU in its first post-rAF timer, while the overlapping stale-scene swap took 576 ms. The shorter integrated timer moved rAF2 from 540 to 365 ms. Both CAD requests and fresh draws followed the end of their stale-scene swaps at similar times. The new harness reached this endpoint sooner than the retained run, with a different preload sequence and a measured input marker. [Accepted settings](../../../web/crates/case/src/mechanical_settings/state.rs#L370) · [Case preview preparation](../../../web/crates/runtime/src/runtime/scene_preview.rs#L369) · [Paint yield](../../../web/crates/runtime/src/platform/web.rs#L155)

| Package and fixture | Dispatch end | rAF1 / rAF2 | First CAD post / last reply | `patchBodies` wall | Fresh mode / draw | Matched fresh presentation |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Carry Split 42, 130 models, SwiftShader | 56 | 82 / 540 | 686 / 717 | 10 | 751 / 764 | Open swap at end of trace |
| Integrated Split 42, 130 models, SwiftShader | 56 | 84 / 365 | 692 / 723 | 10 | 755 / 768 | Open swap at end of trace |
| Integrated Split 42, zero models, SwiftShader | 78 | 106 / 381 | 450 / 492 | 14 | 531 / 545 | Open swap at end of trace |
| Integrated Split 42, 130 models, Radeon | 56 | 83 / 328 | 404 / 428 | 12 | 465 / 476 | 524 |
| Integrated Macro 12, zero models, SwiftShader | 13 | 31 / 55 | 215 / 222 | 2 | 233 / 238 | 466 |

With the Radeon backend, the rAF2-to-CAD-post interval was 76 ms and the fresh swap spanned 10 ms. A separate 49 ms synchronous command-buffer wait occurred in the stale resize/rAF task on Radeon before the 177 ms post-rAF timer. This identifies two kinds of waiting in the trace. The Radeon command-buffer wait blocked the renderer thread, while the long SwiftShader swap overlapped periods when that thread ran other tasks. The zero-model edit still spent 248 ms of thread CPU in its first post-rAF timer. This places a substantial application cost on both Split 42 inputs. The Macro 12 timer used 15 ms of thread CPU and its fresh frame still spent 206 ms in the matched swap. Its earlier first draw and later presentation demonstrate the endpoint difference on a second shape.

## Instrumentation control

The release package emitted thousands of Dioxus signal and memo User Timing entries on the warm switch. A scratch-only page override suppressed `performance.measure` for those two exact span names while preserving marks and application inputs. The control intercepted 17,654 measurements across the Layout transition and immediate Case return, and 1,340 during the edit. With the same scene fingerprints and counters, the pre-draw application callback was 352 ms compared with 515 ms in the original immediate trace. Draw still took 572 ms and matched presentation took 1,063 ms. The matched swap was 480 ms compared with 484 ms. Editing took 761 ms to fresh draw compared with 768 ms, and the long post-rAF timer still took 268 ms compared with 265 ms. The return's extra benchmark rAF happened at 598 ms with the override, well before the matching presentation. The one-pair result leaves the exact cost of the app's diagnostic calls open and reproduces both the swap delay and the long edit timer with those measures suppressed.

Separate SwiftShader sessions replayed the loaded integrated sequence with the lightweight page probe alone and with the same probe plus V8 CPU sampling every 1 ms. Fresh draw was 739 ms with the lightweight probe, 758 ms with sampling, and 768 ms under full tracing. The corresponding CAD posts were 673, 682 and 692 ms. The counter-settled warm draw was 209, 196 and 336 ms respectively, and its benchmark rAF was 234, 220 and 813 ms. The warm endpoint was sensitive to instrumentation and frame timing in these trials. Only the full traces identify the presented frame. The WebDriver edit command exceeded the in-page input-to-capture interval by 6–7 ms in these three runs, excluding the separate profiler and tracing commands. The CPU samples include the intentional one-second tail and cannot localize the idle gap by their total idle count.

## Reproduction and limits

The scratch harness and raw evidence are under `/home/chris/.cache/tmp/case-present.qbr3xq`. From the worktree root in a Bash session:

```bash
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
scratch=/home/chris/.cache/tmp/case-present.qbr3xq
python3 "$scratch/run.py" pre-erosion 'Split 42' loaded trace reproduce-swift
python3 "$scratch/frame.py" "$scratch"/reproduce-swift-*.trace.json
```

Each arm starts a fresh Chrome session and uses a per-session temporary directory. The graphics intervention used `--native --trials immediate edit`, changing SwiftShader to ANGLE OpenGL with `--enable-gpu`. CDP SystemInfo confirmed the AMD Radeon 780M with Mesa radeonsi. The archived outputs include Chrome GPU and compositor trace data, scene identities and LoAF observations. The original harness and coordinator logs were read from their existing paths. No app code or packaged assets were modified or rebuilt.

The traces are individual trials and define the observed spans without estimating a distribution or identifying a specific SwiftShader fence. Fresh Split 42 presentation on SwiftShader is unresolved in the captured windows. The hardware result is from the headless backend on this machine. Desktop display presentation and the exact attribution inside the main-thread application callbacks remain open.

## Hardware recheck after erosion and gasket outline reuse

Three fresh headless Chrome sessions replayed the immediate warm return and the 2.00 → 2.50 mm wall edit against the release package verified at `666089bdd` (page WASM filename suffix `dxh687ee7f5c766824`). CDP reported ANGLE OpenGL on the AMD Radeon 780M in all three. All Case views retained 130 accepted models with fingerprint `1cc1c378`. Every return submitted zero scenes and zero body patches. Each edit patched the scene once.

| Trial | Warm return callback CPU | Return draw / matched presentation | Wall-edit timer CPU | Fresh draw / matched presentation |
| --- | ---: | ---: | ---: | ---: |
| 1 | 293 ms | 332 / 354 ms | 154 ms | 435 / 470 ms |
| 2 | 301 ms | 335 / 374 ms | 158 ms | 381 / 416 ms |
| 3 | 295 ms | 327 / 367 ms | 156 ms | 422 / 457 ms |

The callback CPU columns use the largest main-thread FunctionCall on return and TimerFire on edit from input through the corresponding draw. Those spans are nested within the end-to-end intervals. The presentation column uses the acknowledgement matched to the frame containing the fresh draw. The consistent return callback on hardware is the next attribution target. The zero-submission return and the full-scene uploads on a component move are distinct paths. This recheck used one loaded scene on one GPU and does not establish a desktop-wide latency distribution.

Local evidence includes `.evidence/gasket-present-frames.log` and three `.evidence/gasket-present-radeon-*.log` files. The raw traces, exact packaged site, and harness are in the scratch directory recorded in `.evidence/gasket-present-directory.log`.

## Repeated Radeon returns and release tracing

The follow-up rebuilt the release page at `4d783d071` with the same audited providers in both packages. CDP confirmed ANGLE OpenGL on the AMD Radeon 780M. Each timed trial returned from Layout 3D after at least 500 ms of stable counters. Six stock loaded returns had a median callback CPU of 272 ms, draw of 318 ms and matched presentation of 352 ms. The stock package emitted about 9,180 signal creation and 990 memo recompute measures per loaded return.

The matched comparison used a single optimized page with named timing probes at the router, Layout providers, Case workspace, viewport and host caches. A scratch-only startup switch selected the stock or filtered Rust tracing subscriber. The renderer probe instrumented its generated module on the local server, with the same probe in both arms. The workspace, document and renderer inputs were identical. The release filter stopped creating spans for `dioxus_signals::signal` and `dioxus_signals::memo`. It retained Dioxus's INFO console and timing events and the other spans. Diagnostic builds continue to initialize Dioxus's default logger.

| Split 42 return | Trials | Callback CPU, median (range) | Click to draw, median (range) | Click to matched presentation, median (range) |
| --- | ---: | ---: | ---: | ---: |
| 130 models, stock logger | 5 | 283 (266–311) ms | 324 (313–365) ms | 354 (343–407) ms |
| 130 models, filtered logger | 5 | 100 (98–118) ms | 119 (115–142) ms | 159 (141–228) ms |
| Zero models, stock logger | 4 | 175 (136–189) ms | 209 (165–216) ms | 231 (177–238) ms |
| Zero models, filtered logger | 4 | 66 (47–67) ms | 80 (62–81) ms | 98 (72–99) ms |

The filtered traces recorded zero signal and memo measures. In both arms each loaded return ran the router and Layout providers once, the Case workspace three times and the 3D viewport once. It had eight Case input cache hits, one warm scene projection hit and zero measured mechanical resolutions or projection rebuilds. Case workspace rendering occupied 4.2–6.0 ms with the stock logger and 1.4–1.8 ms with the filter, inclusive of nested work. The loaded draw retained the 1127 × 492 canvas, renderer, 130 accepted models, scene fingerprint `d91a4ffa` and model fingerprint `1cc1c378`, with zero full scene submissions and body patches. The seven camera values and selected assembly row matched, and the first and last screenshot pairs were pixel-identical. The matched GPU swap spans were 8–15 ms and 7–14 ms respectively. The remaining 100 ms median application callback includes work outside the named probes.

The zero-model control used the same board without an assigned keycap profile. Its 1127 × 445 Case canvas kept descriptor `e162b5d0` and zero accepted meshes. The camera and canvas pixels matched in both captured pairs. The first filtered screenshot also caught a transient “Saved locally” toast outside the viewport. Both arms kept the PCB row selected on a separate return after selecting it through the Case parts panel.

Four more loaded returns per arm with CDP tracing off moved median click-to-draw from 189 ms (184–221 ms) to 121 ms (116–138 ms). Both arms completed the PCB selection drill and matched the warm camera and screenshots. These runs used the renderer and host probes with normal User Timing recording in the stock arm. The traced samples provide the callback CPU and presentation measurements.

WASM page checks passed under `wasm-check` and `release`. The resolved Cargo package feature sets matched before and after for the page, both workers and renderer. The production change uses the same tracing packages already selected by Dioxus. The startup switch and named host spans are confined to the scratch release.

The same scratch directory holds the stock and instrumented packages, browser logs, CDP traces, screenshots, summary JSON and verification results. `return-matched-summary.json`, `return-plain-summary.json` and `return-verify.log` summarize the controls. From the worktree, repeat the matched test under the shared build lock with fresh log prefixes.

```bash
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
scratch=/home/chris/.cache/tmp/case-present.qbr3xq
python3 "$scratch/return-run.py" "$scratch/current-instrumented" loaded trace reproduce-return-stock --native --repeat 5 --default-logger
python3 "$scratch/return-run.py" "$scratch/current-instrumented" loaded trace reproduce-return-filtered --native --repeat 5
python3 "$scratch/return-summary.py" "$scratch"/reproduce-return-{stock,filtered}.json
```

### Production package verification

The coordinator compared the preceding gasket-integrated release (page WASM suffix `dxh687ee7f5c766824`) with the normal release built at `62e93b6` (`dxh70c65afff0d14c3`). Each package ran in a fresh headless Chrome session on the Radeon 780M. Three counter-settled Layout 3D → Case returns retained 130 accepted models, identical model and scene fingerprints, and the original Case canvas with zero scene submissions and body patches. The launch order was stock then filtered. The packages contained no scratch timing switch. Browser probes and CDP tracing were active in both sessions.

| Endpoint from click | Stock median (range) | Filtered median (range) |
| --- | ---: | ---: |
| Main-thread application callback CPU | 277 ms (273–278) | 102 ms (100–108) |
| Case draw | 323 ms (309–332) | 122 ms (121–125) |
| Matched frame presentation | 348 ms (335–359) | 159 ms (147–193) |

The stock trace recorded 9,787–9,799 Dioxus signal and memo span starts from input through draw on each warm return. The filtered package recorded zero. Its median presented frame was 189 ms earlier, with 99 ms still to remove for the 60 ms target. A single wall edit per package reached fresh presentation at 471 and 391 ms respectively, each with one body patch. These edit observations do not establish a repeatable wall-edit saving. Formatting, repo tooling, the full workspace suite including 2,203 native tests and browser checks, and release packaging passed. See `.evidence/logger-production-summary.log` for per-trial values, `.evidence/logger-production-assets.log` for the packages, and `.evidence/logger-production-directory.log` for the raw trace directory.
