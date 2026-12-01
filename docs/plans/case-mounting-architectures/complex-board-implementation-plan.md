# Complex-board implementation and profiling

Base audit at `218f3a99e`. Split 42 supplied a measured pair of outlines. Board identity, key count and fixture names must never select production behavior. Keep the geometry grid, ordered results, miter construction and diagnostic contracts.

| Parallel Sol lane | Ownership | Deliverable |
|---|---|---|
| A. Frame-offset solver | Kernel case offset implementation and its tests, dependency wiring only if required | Expose the measured per-ring intersection strategy through a maintainable dependency path. Preserve the final union and the i64 fallback. Show ordered-coordinate parity against the current solver across fresh offsets, close and intersecting features, holes, mirrored and range-boundary inputs. Report dependency limitations explicitly. |
| B. Foam subtraction | Mechanical foam.rs and its inline tests | Make lookup and store share the same bounded cache. Hit before allocating polygon paths when possible. Verify the execution count on repeated, changed and evicted inputs, identical ordered contours, diagnostics and overlapping cuts. |
| C. Continued research | New mechanical follow-up audit document only | Measure duplicated CAD preparation and repeated plate subtraction on complex shapes. Count calls, inputs, intermediate sizes and elapsed time. Compare an alternative against complete ordered outputs. Capture counterexamples, workload and reproduction. |

Integrate verified slices independently. After merging, run formatting, repo/tooling and full checks, build release, then repeat wall, clearance and component edits on complex boards. Record whole-edit latency, resolver, preparation and renderer separately. Compare accepted assemblies, ordered diagnostics, generation eligibility, prepared bodies and manufacturing outputs with the original. Lane A's isolated 134 ms saving is a hypothesis for application testing.

Queue mirrored-commit invalidation after validating unchanged settled inputs from both halves. Queue gasket-outline reuse after establishing dependencies on anchors, matrices, constraints, physical scope and linked/fixed outlines. Use the research results to rank the next implementation. Worker scheduling is a separate workstream.

## Follow-up priorities from native profiling

The [motion and placement audit](motion-and-placement-performance-audit.md) found less than 1 ms median total resolver savings from an XY grid on the dense wired fixtures and a regression on sparse inputs. Defer grid integration until a packaged profile shows a material placement cost. Swept motion and obstructed battery placement remain candidates for targeted measurement. The battery measurements so far cover first-fit cases only.

Investigate fabrication validation next. The [mirrored commit audit](mirrored-commit-outline-audit.md) measured about 33 ms of native validation even after safe wall-edit outline reuse. Separate geometry-dependent work from revision- or scope-dependent findings and compare complete ordered outputs before enabling reuse.

## Integrated release measurements

At `ba9fdc9b1` the branch includes the corrected foam cache, guarded mirrored wall commits, carry of finalized CAD into an eligible first full preview, and the pinned per-ring offset solver. The baseline for the comparison below is `b4f0ef8fd`, which already includes the foam repair. Both are release builds. Each fresh Chrome session edited wall thickness to 2.50 and 3.00 mm, then Case clearance to 0.52 and 0.62 mm. The second round reversed the build order. All edited values and the resulting fast-preview mode matched across arms. The endpoint is the first animation frame observing the changed scene submission and an advanced draw counter.

| Board and edit | Baseline median | Integrated median | Median of four paired changes | Range of paired changes |
| --- | ---: | ---: | ---: | ---: |
| Split 42 wall | 551.3 ms | 414.4 ms | −133.4 ms | −160.1 to −86.0 ms |
| Split 42 clearance | 587.0 ms | 465.1 ms | −120.6 ms | −128.8 to −102.5 ms |
| Macro 12 wall | 192.0 ms | 187.2 ms | +0.7 ms | −22.9 to +11.5 ms |
| Macro 12 clearance | 221.6 ms | 226.0 ms | −9.3 ms | −119.7 to +119.2 ms |

The integrated Split 42 wall edit still took 51.5 ms in input dispatch and 74.4 ms to the first animation frame. That frame showed stale geometry. The longest frame took 217.6 ms. The interval from first CAD worker post to last reply was 28.5 ms, and renderer scene submissions took 10.2 ms. For clearance, the corresponding longest frame was 233.3 ms, worker interval 41.6 ms, and renderer submissions 25.5 ms. These spans overlap other work and cannot be added into a latency budget. The small-board control varied widely at final presentation. Its paired second-frame change was within 1 ms on both edit types. The release run and per-edit measurements are in `.evidence/integrated-edit-{run,summary}.log`.

The [solver verification record](../../../core/crates/kernel/patches/case-offset/README.md) isolates the offset change against the same baseline on three boards. The [fabrication audit](fabrication-validation-performance-audit.md) accounts for a separate cost during commit. Two minimum-width erosions took 30.6 ms of native CPU on the mirrored wall edit. The broader experimental cache also retained 34,248 transformed query vertices. Implement and measure erosion reuse on its own first. Keep the support-path clearance checks active. Omitting clearance dropped nine blocking findings and incorrectly enabled export in the audit.

Two additional release controls explain why the edit type and scene load matter.

- **Isolated mirrored guard and preparation carry.** Against the foam-integrated baseline, four paired wall edits reached a fresh frame 35.9 ms sooner at the median (18.3–54.1 ms sooner). The median paired clearance change was −2.9 ms with mixed signs. In inspector-only native measurements, the retained prepared artifact occupied 97,936 bytes for Split 42 and 7,768 bytes for Macro 12. Tests observed eviction on the fifth entry and release on clear. [Gasket outline and memory audit](gasket-outline-projection-audit.md)
- **Model-loaded wall and component edits.** With Cherry models loaded via the Keycaps and Layout 3D route, the long post-edit timer fell from 433 ms before the offset change to 264 ms after it. In these individual runs the observed return to fast preview took 946 and 1,012 ms, respectively. Both patches took about 10 ms. An independent component control moved the actual MCU from x = −34.5 to −33.0 mm, persisted revision 1, and returned to a fresh active Case preview. The first Layout frame after pointer release took 111 ms. On the subsequent Case visit, three whole-scene renderer calls took 25, 433 and 353 ms. The tab readiness check returned at 1,175 ms, before the final submission. The component check establishes a separate full-scene cost on this interaction. These are single traces. Raw records are in `.evidence/model-loaded-Split-42-{carry,integrated-offset}.log` and `.evidence/integrated-component-split42.log`.

## Minimum-width erosion reuse

Commit `cbe87ee21` carries the erosion output for up to four boards in an engine session. The input includes all ordered contours, holes, coordinate bits and the configured width. Boards exceeding the 128 KiB per-board payload budget run the original computation. Current pad and drill checks, ordered reporting and export readiness still run. With the shipped mirror guard enabled in both arms, 20 fresh native wall commits per arm took 35.616 ms median with forced-full erosion and 5.672 ms with reuse on Split 42. The retained payload was 50.2 KiB. The corresponding medians were 4.892 and 4.386 ms for Studio 60 with holes, and 0.626 and 0.533 ms for the rotated mirrored pair. A width change and a tab move missed as expected. The 5 mm edge-clearance control blocked export and Undo restored eligibility.

The release comparison against `ba9fdc9b1` used the same matched-edit protocol. On Split 42, wall dispatch fell from 59.1 to 16.1 ms median and the updated-frame median fell from 432.1 to 382.0 ms. The median paired frame saving was 42.3 ms across four edits (20.7–61.0 ms). For Case clearance, dispatch fell from 65.4 to 30.5 ms and the updated frame from 465.2 to 432.4 ms. Its paired saving was 34.2 ms (27.8–63.2 ms). Macro 12 had sub-millisecond paired changes in first and second frame timing for both edit types, with mixed signs at final presentation. The longest Split 42 wall frame still took 220.3 ms, and the median paired change in wall renderer submission time was 0.0 ms. Erosion reuse primarily shortened input handling. Full repo, tooling, lint, build, native and browser checks passed, including 2,200 native tests. Run details are in `.evidence/erosion-integrated-{full,release,summary}.log`.

On the repeated MCU control the same 1.5 mm move persisted with the same pose and revision. The first Layout frame after release took 80 ms. Case tab readiness took 1,169 ms, and the two costly full-scene calls took 442 and 354 ms. Capture the recipient canvas, scene identity and changed mesh bytes on this path to establish which uploads can be avoided. The detailed trace is in `.evidence/erosion-component-split42.log`.

In the separate model-loaded wall trace, dispatch took 34.7 ms and the first two animation frames still showed stale geometry at 294 and 571 ms. The observer saw the updated fast preview at 976 ms. The long mechanical timer callback occupied 260.45 ms, the first CAD worker post to last reply spanned 27.2 ms, and the body patch took 9.7 ms. A separate 317.5 ms long frame reported only 8.5 ms of timer script. The trace does not attribute the rest of that interval. The same session took 769 ms for unedited Layout 3D → Case with zero scene submissions and 220 ms for warm Keycaps → Case. These are individual observations with a different model load and observation method from the matched-edit series. See `.evidence/model-loaded-Split-42-erosion.log`.

## Accepted gasket outline in the packaged app

At `666089bdd`, the host borrows finished pre-tab contours and ordered tabs from the current accepted scene when the generated outline has matching ownership. The [native replay and fallback controls](gasket-outline-projection-audit.md) matched all 79 snapshots, including blocked generation and Undo/Redo. The additional retained heap was 25,784 bytes on Split 42 and 640 bytes on the Macro 12 flex-slot fixture, with zero additional serialized scene bytes in both cases.

The release comparison used the preceding erosion-integrated package, two alternating rounds, and four matched edits per board and setting. All eight Split 42 edits reached the changed frame sooner. The wall median was 397.4 ms before and 375.1 ms after (median paired saving 20.1 ms, range 4.2–47.6 ms). Clearance was 430.1 and 417.6 ms (median paired saving 12.4 ms, range 5.4–14.4 ms). The median body submission cost stayed at 10.2 ms for wall and 25.2 ms for clearance. The plain Macro 12 wall control took 8.1 ms longer in the first four pairs. Eight additional pairs gave a median 3.4 ms improvement with mixed signs. Its clearance changes were also mixed. The release runs do not establish a consistent small-board gain or regression.

In one model-loaded wall trace, the main mechanical timer callback took 231.7 ms, the renderer patch took 9.4 ms and the fast preview appeared at 951.7 ms. The first two animation frames still showed stale geometry at 282.1 and 530.5 ms. Warm Keycaps → Case took 224.4 ms and the unedited Layout 3D → Case return took 776.0 ms with zero scene submissions. In the separate 1.5 mm MCU move control the correct pose persisted, and two full-scene submissions on Case return still took 438.5 and 362.5 ms. The scope of the demonstrated benefit is one duplicate outline composition.

Formatting, repo tooling, the full suite (2,203 native tests plus browser checks), and release packaging passed. The logs are `.evidence/gasket-integrated-summary.log`, `.evidence/gasket-macro-summary.log`, `.evidence/model-loaded-Split-42-gasket.log`, and `.evidence/gasket-component.log`.

## Changed PCB surface clipping

The [containment replay](pcb-triangle-containment-audit.md) measured about 90 ms of recoverable WASM clipping time on a board with two complex outlines. The medium concave and Macro 12 fixtures got slower even with deferred indexing. The accepted-PCB submission took 423 ms in the integrated placement trace. The replay covers only clipping within that submission.

- **Renderer implementation.** Own the containment predicate in `renderer/src/geometry.rs` and its geometry submodule. Select the existing linear path or an exact edge index from geometry and workload. Compare complete ordered meshes against the baseline on all eight replay inputs, including the sparse regressions. Verify the accepted-PCB submission, fresh pixels and matched Chrome presentation using a release package.
- **Hole search deferred.** The [ordered hole-search audit](pcb-hole-search-audit.md) found a 3.3 ms paired median WASM saving on Split 42 after outline indexing, 0.55 ms on dense islands, and regressions on smaller workloads. All 11 fixtures matched the forced baseline. Revisit if a packaged edit profile shows hole lookup consuming a material share of frame time.
- **Decoded model retention.** Continue the existing runtime lane for the separate 9.29 s mesh restoration. Keep its timing distinct from the PCB clipping comparison.

## Geometry transfer on an accepted PCB change

After retaining decoded meshes and the Case canvas, one loaded placement replay still copied 650,066,112 bytes into the accepted PCB packet. The renderer spent 3.48 s accepting that packet with 130 models. Investigate and implement reuse across the host/renderer boundary for unchanged authored mesh geometry. Keep the current instance poses, PCB surfaces and holes, original draw and pick order, and a complete context-recovery source. Own the host scene packet and renderer scene assembly. The separate containment lane owns the PCB clipping predicate. Compare a release build against the integrated retained-canvas path on loaded, changed-asset, blocked and small-board controls. Record the host bytes, renderer CPU and matched fresh presentation.

## Remaining mechanical work on accepted edits

Re-profile the accepted wall and clearance edit on the integrated resolver. Attribute exclusive CPU and repeated geometry work across dense gasket and alternate mounting architectures, including a sparse control. Compare one candidate against forced exact recomputation on ordered geometry, findings and preview or export eligibility. Keep renderer presentation and resolver CPU measurements separate.

## Changed-placement handoff before PCB upload

With retained model rows, the loaded placement trace recorded an early stale render at 115 ms, the accepted PCB renderer call at 415 ms and the first CAD worker post at 947 ms. Recover the CPU and scheduling dependencies inside those intervals. Account for PCB capture, preview generation and delivery, host projection and mechanical readiness separately. Use zero-model and alternate-board controls. Test the highest-cost avoidable dependency against current poses, diagnostics, selection and blocked-generation behavior before recommending an implementation.

The [accepted-edit replay](remaining-mechanical-edit-audit.md) places fresh outward offsets at 79–88 ms of optimized WASM on the dense gasket fixture, followed by ordered motion cuts at 18–19 ms. Defer the envelope cache trial: its gains concentrate on wall edits and the complete resolver benefit varies. For Sandwich, pursue the two closure placement scans first. Measure rejection cost and retain the exact candidate order, tie breaks, cuts and published suggestions. Verify small and complex boards with both populated and empty patterns. The approximately 31 ms WASM finalization remainder still needs narrower attribution.

The [accepted PCB handoff audit](accepted-pcb-handoff-audit.md) measured 299 ms of main-thread CPU in the 301 ms before renderer entry. Deferring mechanical resolution advanced the current PCB but delayed the final Case frame in every completed pair. Keep the current scheduling order. Target the measured Case projection and host packet conversions (34 and 51 ms in the loaded control). Require byte-for-byte accepted board data including ordering, field presence and transforms, paired fresh pixels, and complete context replay.

## Dense gasket frame offset

The [accepted-edit replay](remaining-mechanical-edit-audit.md) measured 79–88 ms of fresh outward offsets per wall or clearance edit. Trace the provisional frame through the placement consumers and the final frame. Determine which exact contour outputs are required for each decision and whether any offset construction can be avoided without changing the final assembly or ordered findings. Keep the existing per-ring solver as the oracle. The separate closure search lane owns candidate scanning.

The [dense gasket frame offset audit](dense-gasket-frame-offset-audit.md) found that edge preparation saved under 0.1 ms per changed WASM edit and retained 76 KB on the initial dense board. Keep the shipped path. Skipping the provisional offset split a blocked lower shell into two islands. Composing offsets changed the ordered contour. The per-ring graph and contour extraction accounted for 73–86 ms on the stock dense fixture. Measure segment splitting, fill classification, graph construction and extraction separately before choosing another algorithm.

The [per-ring graph audit](per-ring-offset-graph-audit.md) traced 42.87 of 60.32 ms in the dense WASM isolate to scanning intersection candidates. A typical isolate issued 1.06 million candidate comparisons. Early rejection inside the crossing predicate saved 1.13 ms in isolation and 1.74 ms on accepted clearance edits, with variable wall results. Keep the shipped predicate. Investigate whether the fragment scan can enumerate fewer pairs while preserving the exact crossing, rounding and mark application on every precision pass. Compare candidate counts and accepted resolver time on dense, rotated, near-grid and sparse inputs.

## Closure search and remaining Sandwich finalization

Commit `7526f55d8` reuses the existing vertical ring bounds before each point-in-polygon query and computes PCB membership once per surviving candidate. In 12 paired Studio 60 Sandwich edits per setting, complete accepted resolution saved 17.57 ms for wall and 16.86 ms for clearance in optimized WASM. Native savings were 25.51 and 25.05 ms. Both runtimes matched 41 ordered snapshots and two stale-input controls. The standalone Chrome replay verified the accepted outputs. The measurement ends at CAD capture. [Replay report](/home/chris/.local/state/boardstudio-audits/closure-search.UDM8iG/report.md)

Investigate the remaining Sandwich finalization interval on this integrated search path. Separate exact ring-distance and process-check costs from the rest of finalization, including fixtures with touching edges or narrow webs and controls on other shapes. Require ordered findings and unchanged preview and export eligibility for any pruning trial.

Formatting, repo/tooling, the full integrated check and release packaging passed. In packaged Radeon Chrome, the same imported Sandwich project saved the 2.0 to 2.1 mm wall edit as revision 1 in both builds. The first animation-frame sample showing the new body submission and fast-preview state arrived at 200.3 ms on the baseline and 183.4 ms after the search change. This single pair verifies the UI path. The renderer counter had already advanced on a stale frame, so these samples do not establish when the compositor presented the new geometry. See `.evidence/closure-ui-{baseline,integrated}.log`.

The [finalization audit](sandwich-finalization-audit.md) measured 31.20 ms in the nominal plate intersection check on a dense WASM wall edit. A guarded arithmetic trial saved 23.09 ms through host publication. Of 508,176 possible edge pairs, 482,976 belonged to rings with separated bounding boxes. Implement and compare a ring-level bounds check at the caller that only needs a distance threshold. Preserve inclusive contact, ordered findings, blocked previews and export eligibility, with an exact fallback for uncertain bounds. Compare to stock and the guarded arithmetic trial on dense and sparse plates before choosing the production path.

## Clipping PCB print surfaces

The [accepted renderer audit](accepted-pcb-renderer-audit.md) found about 75 ms of clipping in the dense WASM replay. Four unchanged silkscreen descriptors changed their clipped meshes after component placement. Trial a whole-surface test for geometry safely inside the current board material and clear of holes. A successful test can emit the existing per-triangle output in its original order. Ambiguous surfaces retain exact clipping. Compare the cost of the test and the share of surfaces it admits across layers, complex outlines and sparse boards. Verify ordered vertices, normals and indices against forced clipping, including all four changed glyphs. Retain the current edge grouping after its isolated quantization trial.

## Repeated comparisons in dense offset graphs

The [candidate enumeration replay](per-ring-offset-candidate-audit.md) saved 19.1 ms on accepted wall resolution and 18.7 ms on clearance in optimized WASM by skipping comparisons between two previously unmarked segments whose endpoints survived the prior precision pass. All 144 profiled fragment rings made fewer crossing calls with identical passes and mark counts. The dense isolate used an extra 0.61 MB of peak heap. Integrate for the measured case-offset path, preserve the pinned vendor replay and verify that other overlay callers retain their behavior. Compare dense and sparse workloads, transient allocation and fresh released Case edits against the integrated baseline.

## Case wall edit before the settings resolver

Keep the existing 40 ms debounce after readiness. The [scheduling audit](sandwich-finalization-audit.md#overlapping-the-debounce-with-persistence-and-resolution) observed three superseded worker batches when the timer started earlier. The first post-input microtask used 16.2–16.6 ms of CPU and ResizeObserver delivery used 6.1–7.2 ms before the settings timer. Attribute subscribers, repeated projections and resize delivery in these intervals. Trial a reduction in actual UI work while preserving early feedback, eventual rendering, current scope and the existing quiet window.

## Selected PCB edges after a placement edit

The [accepted renderer profile](accepted-pcb-renderer-audit.md) attributed 64.18 ms of the accepted call to selected feature edges. The isolated grouping trial saved 1.19 ms in optimized WASM and leaves ribbon construction, temporary mesh conversion, and upload preparation unmeasured within that total. Attribute these stages on the exact changed substrate and compare one geometry-driven improvement to the full path. Validate ordered stroke geometry, section clipping, selection and fresh pixels on dense and sparse inputs.

The [selected-edge audit](selected-pcb-edge-preparation-audit.md) measured feature grouping at 43.65 ms and ribbon construction at 9.97 ms in the integrated Node WASM replay. Fixed-width hashing saved 4.61 ms across the full edge path with identical ordered uploads and pick results. Defer the change pending evidence of a worthwhile Case presentation gain.

## Ordered gasket motion cuts

With the dense offset strategy integrated, recheck the next measured gasket cost. The [mechanical edit audit](remaining-mechanical-edit-audit.md) counted 196 ordered polygon differences across eleven batches and about 18–19 ms of WASM on dense edits. Measure identical subject/cutter prefixes, irrelevant cutters and repeated material evaluations across adjacent height bands. Compare one exact improvement with full ordered differences, including disconnected islands, holes, clearance boundaries, collision findings and blocked output.

The [integrated motion cut audit](gasket-motion-cut-audit.md) removed 52 differences by reusing exact ordered prefixes across bottom-case height bands. The Split 42 optimized WASM accepted transactions improved by 6.49 ms on wall and 5.99 ms on clearance at the paired median. Integrated in `1a0d676a4`. Across four paired packaged edits per setting, Split 42 presented 12.8 ms earlier on wall and 26.3 ms earlier on clearance at the paired median. Studio 60 Floating-PCB Gasket had mixed presentation results. All 18 browser pairs matched saved edits and CAD output. [Packaged edits](gasket-motion-cut-audit.md#packaged-edits)

## Repeated class merging in shared controls

Defer the per-control class cache. On Studio 60 the integrated trial saved 3.64 ms of first-render CPU at the paired median. Each complex board presented the fresh wall edit earlier in only two of four pairs, and cold Case entry took longer in every Split 42 pair. Commit `7a4a95e25` restored the previous merger. [Production control cache evaluation](sandwich-finalization-audit.md#production-control-cache-evaluation)

## Complex boards beyond the demo set

Use two importable non-demo projects to check which costs dominate a changed mechanical edit as geometry grows. Include a dense contiguous board and an asymmetric board with real openings or multiple islands. Record the feature counts, accepted or blocked status, and actual mesh load. Compare wall edits and edits that change geometry through ordinary application entry points. Trace accepted resolution and the first fresh compositor frame separately. Select the next optimization from measured stages shared across boards, while retaining distinct bottlenecks when the architectures differ.

Ortho96 Sandwich and Bridge40 Tray both showed the previous geometry at the first two animation frames in all 16 edits. The first CAD request was posted 103–148 ms after input at the median. Ortho96's opening changed one layer, yet native accepted resolution took 28.57 ms and the packaged settings task took 40.7 ms of main-thread CPU. Bridge40 resolved the corresponding edit in 2.53 ms natively. The recordings used generated Cherry keycaps with zero separately delivered STEP meshes. [Non-demo presentation audit](non-demo-complex-board-presentation-audit.md)

Trace the Ortho96 opening edit through accepted mechanical resolution. Identify which geometry computations repeat for unchanged inputs, measure their exclusive cost on the current release and trial one exact way to avoid that work. Compare wall and opening edits on both architectures, including moved openings, blocked output and Undo. Keep the 40 ms debounce and current revision admission throughout the trial. The separate Bridge40 sheet batch returned 267,552 unchanged bytes on wall edits but finished at most 1.1 ms behind the bottom batch in the measured cases. Retain this as a bandwidth finding.

Advance exact closure-proposal reuse to production. On Ortho96 access-height edits, repeated closure searches accounted for 8.07 ms of a 9.83 ms native resolve. The bounded trial saved a paired median of 15.94 ms to fresh browser presentation across eight edits. Keep the ordered search result with an explicit owner and bounded lifetime. Retain full search on changed inputs, including keepouts crossing the occupied Z span. Compare repeated height edits, misses, blocked output, Undo and project switches against the full search, and measure peak storage and fresh presentation on the production implementation. [Closure search audit](access-opening-resolution-audit.md)

Integrated closure-proposal reuse at `35009dafe`. All eight Ortho96 access-height edits presented earlier in the packaged comparison, by a paired median of 29.83 ms. The wall and Bridge40 controls showed mixed presentation differences. Both early frames still showed stale geometry on all 32 edits. [Production results](access-opening-resolution-audit.md#packaged-production-results)

Keep the post-debounce paint yield. Collapsing its frame callback and zero-delay timer sent two obsolete CAD requests apiece when a competing edit, Undo or physical scope switch arrived during generation admission. This trial did not isolate either boundary individually. [Scheduling audit](post-debounce-cad-scheduling-audit.md)

Investigate the cost of a required closure search on stock-changing wall edits. In the Ortho96 study, opening-height edits could reuse the proposal, while wall edits changed the search inputs and visited over 17,000 grid positions. Attribute a fresh search on multiple active workloads, including how many keepouts reach the exact clearance test. Trial an exact workload-driven improvement if candidate elimination justifies its setup cost. Compare to the current cache-enabled path, retain candidate order and scoring, and include sparse and nonselective controls.
