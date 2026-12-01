# Dense Sandwich finalization audit

The nominal switch plate intersection check accounts for the previously unattributed 31 ms. With closure pruning active, it took 31.20 ms per changed dense wall edit in optimized WASM. The guarded comparison reduced it to 8.21 ms and saved a paired median of 23.09 ms in accepted resolution through host publication. The process check asks whether the minimum edge distance is within `1e-7` mm. The shared distance loop computes a Euclidean lower bound for every visited edge pair. The dense Studio 60 plate has one exterior and 72 openings. Twelve openings have 64 points each. The post-pruning replay's plate contains 1,033 vertices. [Process check](../../../core/crates/mechanical/src/mechanical_checks.rs#L213) · [Distance loop](../../../core/crates/kernel/src/geometry2d.rs#L645)

The source is `438c36a23584317b0be9c66445f5970c6da21f13`, which contains closure pruning `7526f55d8` in both arms. The earlier accepted-edit audit reported a 31.052 ms WASM wall remainder and 31.038 ms clearance remainder. The closure replay's pruned arm reported 31.013 and 31.029 ms in the same span. That span excludes CAD preparation, DFM and PCB mount requirements. The new spans identify the generic intersection loop and record plate publication and accepted host cache insertion. [Accepted-edit audit](remaining-mechanical-edit-audit.md) · [Post-pruning replay](/home/chris/.local/state/boardstudio-audits/closure-search.UDM8iG/report.md)

## Workload and instrumentation

The replay uses the same board-targeted settings preflight, `ApplyMechanicalEdit` commit, accepted scene, first `resolved_mechanical_cached` read and carried CAD capture as the closure audit. It pins the full document and scene revision and the exact bits of the accepted setting. Fresh open, first resolution, first capture and same-identity reread have separate spans. The warmed measurements run changed settings on accepted snapshots and retain normal lower-level caches. Each recovery or setup action is recorded separately from the timing samples. [Accepted host path](../../../web/crates/host/src/captured_case.rs#L139) · [Finalization](../../../core/crates/mechanical/src/mechanical/construction.rs#L10)

The regular fixtures are the framed four-layer Studio 60 Sandwich with the explicit empty closure pattern, the same configuration with saved closure mounts, a sparse Macro 12 framed Sandwich with a separate empty island and hole, the Macro 12 default assembly, and the wired two-island floating PCB gasket Split 42. A dedicated boundary replay inserts literal plate contours just before finalization. CAD preparation, DFM, generic checks, late plate publication and accepted host publication all see the resulting assembly.

Each arm uses the same release executable or optimized WASM module. Native measures thread CPU time on x86-64 Linux. Node measures synchronous `performance.now()` elapsed time. Both are pinned to logical CPU 4 of a Ryzen 9 8945HS. Nested spans subtract child durations and include timing overhead. Geometry visit counters run in separate passes. The replay excludes UI dispatch, persistence scheduling, CAD worker meshing and rendering.

## Why trial the edge-bound comparison

The isolated stock Rust loop over the captured post-pruning plate reproduced about 33 ms per optimized WASM pass before selecting the trial. The isolated loop returns a digest over every ring distance. Three paired isolated runs of 100 passes per arm with the repository's release optimization level and Binaryen `-O3` had median stock and trial times of 43.13 and 12.47 ms in WASM and 5.37 and 4.12 ms native. The changing absolute isolated times indicate host-load or clock variation. Each runtime matched its own digest. This is a loop isolation workload and omits all accepted document and assembly work. [Raw isolated timings](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/isolated.log)

The trial replaces only the generic process distance loop's `hypot(dx, dy) >= gap` comparison when a guarded squared comparison is decisive. It takes the original axis differences and compares their squared sum with the squared running gap. The guard uses `16 × f64::EPSILON` relative to the squared threshold and admits a running gap between `1e-100` and `1e100`. When the comparison is near the threshold or the gap is outside that range, it uses the original `hypot`. A NaN squared sum also reaches the original expression. The wide margin covers rounding of the two products, their sum, the threshold arithmetic and the tested `hypot` implementations' rounding. Near the threshold the scale range keeps the squared gap normal and finite. Underflow of a tiny axis contributes less than the margin, and an overflowing squared norm is already well above the bounded threshold. The comparison retains the original inclusive boundary on fallback. [GNU libc implementation](https://codebrowser.dev/glibc/glibc/sysdeps/ieee754/dbl-64/e_hypot.c.html) · [Scratch predicate](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/predicate.rs)

The trial preserves ring order, every edge visit, the proper crossing test, both endpoint distances, the running minimum, and the final `<= 1e-7` decision. It adds no heap allocation or retained state and targets the nominal plate process check. DFM keeps its separate prepared-region web scan. CAD profile validation keeps its ordered diagnostics and exact sweep, including its handling of nested and touching rings. The test also compares the complete returned distance bits on each process call. [DFM geometry](../../../core/crates/mechanical/src/mechanical/dfm.rs#L193) · [Exact profile validation](../../../contracts/rust/src/support_owner.rs#L636)

## Integrated attribution

The table shows median milliseconds for 12 pairs per setting on the dense empty-pattern fixture. Resolver time begins at the first accepted host read and ends after cache insertion. Core resolver time excludes the host. The paired change is the median of trial minus stock within each accepted edit pair. [Full paired timing summary](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/summary.log)

| Runtime | Setting | Accepted resolver stock → trial | Core resolver stock → trial | Finalization stock → trial | Intersection stock → trial | Paired accepted change and range |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Native | Wall | 12.134 → 11.494 | 12.035 → 11.393 | 4.369 → 3.613 | 3.413 → 2.648 | −0.718 [−0.862, −0.220] |
| Native | Clearance | 11.999 → 11.353 | 11.878 → 11.174 | 4.360 → 3.626 | 3.404 → 2.653 | −0.656 [−0.751, −0.453] |
| WASM | Wall | 52.399 → 29.264 | 52.185 → 29.028 | 37.603 → 14.578 | 31.200 → 8.214 | −23.090 [−24.963, −22.720] |
| WASM | Clearance | 52.786 → 29.450 | 52.536 → 29.217 | 37.536 → 14.586 | 31.169 → 8.210 | −23.058 [−29.412, −16.391] |

The dense wall attribution below is exclusive in the stock arm. The exact profile validation span includes conversion of the grouped ring points and the validation call. DFM geometry includes the prepared-region web and hole checks. Host cache publication includes allocation of the accepted assembly and carried preparation handles, old entry retention and the configuration clone. Plate publication ran zero through-cuts on this fixture.

| Operation | Native wall (ms) | WASM wall (ms) |
| --- | ---: | ---: |
| Generic contour intersection | 3.413 | 31.200 |
| Generic hole-in-exterior containment | 0.027 | 0.023 |
| Generic process stock, mounts and check self time | 0.004 | 0.002 |
| DFM geometry | 0.692 | 6.114 |
| Exact profile validation and conversion | 0.109 | 0.168 |
| CAD grouping owner selection | 0.036 | 0.024 |
| CAD contour cleaning | 0.007 | 0.006 |
| CAD body and feature validation | 0.007 | 0.002 |
| Finalization self time after timed children | 0.006 | 0.004 |
| Descriptor creation and insertion | 0.007 | 0.004 |
| Final plate publication | 0.005 | 0.013 |
| Accepted host cache publication | 0.018 | 0.060 |

The two closure searches stayed at approximately 6.9 ms native and 12.1 ms WASM on dense wall. DFM stayed at approximately 0.70 and 6.12 ms. CAD preparation stayed at approximately 0.20 and 0.21 ms. Generic intersection accounts for essentially all of the historical remainder. After the trial, the intersection check still costs about 8.2 ms in WASM, alongside approximately 6.1 ms of DFM geometry. Those stages still execute the original endpoint and crossing tests.

The 73 nominal contours admitted 2,628 ring pairs and 508,176 possible edge pairs. Both runtimes visited all 508,176 edge pairs on every dense wall and clearance edit. The bound comparison passed 43,912–43,917 on native and 43,936–43,941 in WASM to the proper-crossing test. Every one also executed two endpoint distances. There were zero proper crossings and no early returns on these rows. The trial compared 491,520 bounds with squared arithmetic and the remaining 16,656 with `hypot`. A diagnostic count found that 2,556 ring pairs have bounding boxes separated by more than `1e-7` mm and represent 482,976 edge pairs. The trial retains their visits and keeps the existing per-edge decisions. [Visit summary](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/summary.log)

DFM screened 2,556 hole pairs and called the distance kernel 209 times, including hole-to-exterior comparisons. Its selected pairs visited 111,280–111,330 edge pairs on dense walls. The exact CAD profile validator made 74 cross-ring boundary checks across four bodies. Their Cartesian product allowed 28,000–28,050 edge pairs, and its sweep sent zero to the contact predicate. The hole-to-hole sweep visited 174 X-overlapping box pairs out of 2,556 possible and rejected them by Y. Self checks visited 2,590–2,594 X-overlapping edge pairs out of 28,832–28,944 possible, with zero nonadjacent contact tests. A separate earlier plate compilation check visited 25,200 edge pairs across 72 hole-to-exterior calls. Generic containment made 1,008 point-in-polygon calls against 25 outer edges each. [CAD validator](../../../contracts/rust/src/support_owner.rs#L636) · [Earlier plate check](../../../core/crates/mechanical/src/mechanical/stack.rs#L243) · [Native attribution pass](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/native-attribution-summary.log)

## Output parity and negative controls

Within each runtime, both arms produced byte-identical output for 51 complete ordered snapshots and two stale-input records, 27,641,822 bytes per arm. The payload includes accepted documents and scenes, configurations, ordered assemblies and findings, prepared preview CAD or its exact blocked reason, STEP capture with PCB reference or its blocked reason, and the real Full, Printed STL and CNC STEP package checks with warning status. The trial also compared the returned distance bits with stock for every nominal process ring call in the parity run. Both runtimes checked 198,302 scalar operand triples, including exact and adjacent floating-point thresholds, zeros, subnormals, extreme coordinates, infinities and NaNs. The guard made 32,502 decisions and requested the original expression for 165,800. [Package eligibility](../../../web/crates/runtime/src/mechanical_package.rs#L55) · [Parity digests and findings](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/summary.log)

- The legal disconnected fixture and regular dense fixtures keep preview eligibility. A moved switch on the populated Studio pattern blocks capture with the same findings. Both arms reject the stale command and mixed-revision capture records.
- Shared edges, a vertex touch on the detached island and a proper crossing produce ordered CAD preparation and generic intersection findings. The self-intersecting, nested and zero-area profiles fail preparation and block export.
- Gaps of 0.000000099 and 0.000000101 mm straddle the generic intersection tolerance. The smaller gap emits the intersection error. Both remain below the configured manufacturing web minimum.
- Gaps of 0.799999 and 0.800001 mm straddle the strict printed plate minimum. The lower gap yields a DFM error and blocks preview, STEP capture and the printed package. The upper gap yields a warning with preview, STEP capture and the Full and Printed STL packages eligible. Both report no CNC parts for the CNC package.

The negative timing controls also show the scale of variation outside the targeted loop. Negative values are paired savings in milliseconds.

| Board and setting | Pairs | Native accepted change | WASM accepted change | WASM intersection change |
| --- | ---: | ---: | ---: | ---: |
| Studio 60 populated wall | 3 | −0.717 | −23.771 | −22.907 |
| Studio 60 populated clearance | 3 | −0.753 | −22.299 | −22.584 |
| Sparse Macro 12 Sandwich wall | 12 | +0.008 | +0.115 | −0.087 |
| Sparse Macro 12 Sandwich clearance | 12 | +0.005 | +0.092 | −0.087 |
| Default Macro 12 wall | 12 | −0.002 | −0.048 | −0.068 |
| Default Macro 12 clearance | 12 | +0.001 | −0.055 | −0.068 |
| Split 42 gasket wall | 12 | +1.960 | −0.073 | −4.620 |
| Split 42 gasket clearance | 12 | −0.897 | −3.460 | −4.640 |

Split 42 has a measurable intersection saving and mixed whole-resolver results. Its WASM wall pairs range from −18.91 to +50.08 ms through host publication. The stage result supports a narrow production follow-up for the nominal process query. Whole-interaction acceptance needs a paired packaged trial.

## Setup and memory

Setup timings are separate from changed resolution. The table shows median milliseconds on the dense fixture. Fresh open has three samples per arm. Changed wall phases have twelve.

| Operation | Native stock → trial | WASM stock → trial |
| --- | ---: | ---: |
| Open accepted document | 5.690 → 5.665 | 8.781 → 9.206 |
| First accepted resolution after open | 11.358 → 10.684 | 50.765 → 27.030 |
| First CAD capture after open | 0.025 → 0.029 | 0.062 → 0.050 |
| Changed wall commit including preflight | 3.353 → 3.353 | 6.235 → 6.232 |
| First CAD capture after changed wall | 0.022 → 0.025 | 0.043 → 0.040 |
| Same-identity reread after changed wall | 0.003 → 0.003 | 0.0014 → 0.0014 |

The Node timing processes started at 21 WASM pages and ended at 174 pages in both arms, from 1.31 to 10.88 MiB of linear capacity. Peak whole-process RSS was 21,284 and 21,312 KiB native and 263,712 and 240,512 KiB under Node. Node RSS includes the host and JIT. The different process peaks do not quantify a geometry allocation saving. The isolated trial module was 101 bytes larger. The paired full module contains both modes and has the same code footprint across runs. [Build and runtime environment](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/environment.log)

## Packaged edit and reproduction

The public fixture archive derives from an accepted dense Studio 60 snapshot at 2.45 mm wall thickness. The snapshot uses the same 60-switch recipe, twelve circular subtractive features, framed Sandwich stack and explicit empty pattern as the replay. The public Core archive API packed the asset-free project and verified an exact unpacked JSON round trip. Use the Library's **Import project** control, choose the archive, open **Case**, then change **Wall thickness** under **Dimensions & clearances**. This route goes through archive verification and ordinary save, and can seed an integrated test without a browser storage fixture. [Project archive](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/Studio60-Sandwich.boardstudio) · [Public importer](../../../web/crates/runtime/src/runtime/projects.rs#L212) · [Case dimension](../../../web/crates/case/src/mechanical_settings/sections.rs#L247)

The packaged page is the production release at `438c36a23` with closure pruning active. The browser edit was deferred while other builds and browser runs occupied the shared lock. The package hash, verified fixture and public import steps are available for the integrated test. The times above describe the accepted resolver and its stages. [Package manifest and hashes](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/packaged.sha256) · [Core archive round trip](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/fixture-pack.log)

The paired runs used scratch release relinks against built dependencies from the locked native replay and the pinned packaged WASM profile. Both relinks used Rust 1.98.0, optimization level 2, fat LTO at final link and abort-on-panic. The WASM adapter used wasm-bindgen 0.2.129 and Binaryen 117 `-O3`. The Node runs used version 26.13.1. The archive contains the source preparation, relink recipes, build logs, raw timings, visit counts, resource samples and exact ordered parity payloads. It also provides a clean Cargo runner with one blocking FD 9 acquisition across the release builds and replay. [Reproduction archive](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/sandwich-finalization-replay.tar.gz) · [Reproduction guide](/home/chris/.local/state/boardstudio-audits/sandwich-finalization.S6K6Nx/README.md)

## Integration and packaged wall edit

The integrated change `adddf96ae` precomputes conservative bounds for each ring. It preserves the original contact check for ambiguous crossings and projection rounding. The guarded arithmetic trial remains a comparison arm. All three arms matched 61 complete snapshots and two stale records in each runtime. The 73-contour plate needed 2,920 bytes of transient bounds and avoided 482,976 of 508,176 visits to the original edge-distance loop. The native and optimized WASM comparisons include sparse, populated, blocked and boundary fixtures. [Raw resolver comparisons](/home/chris/.local/state/boardstudio-audits/plate-ring-bounds.3UExVe/summary.log)

Four fresh Radeon Chrome pairs compared the previous release with merge `787dc4d01` using alternating build order. Each imported the public Studio 60 Sandwich project, saved the 2.45 to 2.55 mm wall edit at revision 2, and delivered an accepted body patch. Trace matching associated the subsequent renderer draw with its compositor presentation via the main-frame pipeline identifier. The first fresh presentation improved in every pair. Baseline and integrated medians were 209.91 and 184.47 ms. Median paired savings were 25.67 ms (12.94–34.22 ms). The body patch completed at median 160.53 ms and the first fresh draw completed at 168.93 ms in the integrated package.

The integrated runs issued their first worker request at 141.4–145.3 ms elapsed, including 91.6–94.8 ms of main-thread CPU since edit dispatch. Attribute the work and scheduling before that request on the ordinary accepted-edit path, with a sparse and an alternate-architecture control. Any scheduling change needs current revision and cancellation checks during rapid edits, blocked previews, Undo and project or instance switches. The fresh frame measurement covers this imported dense fixture and GPU. [Chrome traces and harness](/home/chris/.local/state/boardstudio-audits/integrated-plate.pSjmii)

Formatting, repo/tooling, the full integrated check (2,214 native tests, lint and browser checks) and release packaging passed. The paired presentation results are in `.evidence/plate-ui-summary.log`.

## Accepted wall edit before worker dispatch

On `f3205f5c1`, the biggest explicit wait before the first CAD request was the 40 ms live-preview debounce, which started only after the current revision had resolved and saved. Counting its quiet period from the beginning of persistence advanced fresh compositor presentation by a paired median of 34.42 ms on the dense fixture. A second accepted setting edit within the original debounce window caused the trial to dispatch three batches that stock skipped. Keep the current debounce policy for automatic generation. [Trace attribution](/home/chris/.local/state/boardstudio-audits/case-wall-scheduling.nFeBjH/attribution.log) · [Output comparisons](/home/chris/.local/state/boardstudio-audits/case-wall-scheduling.nFeBjH/parity.log)

### Main-thread clocks

The intervals below partition edit dispatch through the first CAD worker post in the four retained integrated traces. Each row subtracts consecutive Chrome `ts` and renderer-main-thread `tts` readings. Rows exclude one another. Their ranges come from different runs. Parent timer, JS, and animation-frame events include nested work and must not be added to these totals.

| Interval | Elapsed, ms | Main-thread CPU, ms |
| --- | ---: | ---: |
| Dispatch through Enter return | 10.31–11.46 | 10.24–11.34 |
| Enter return through settings paint yield's zero timer installation | 18.42–18.86 | 18.30–18.74 |
| Settings zero timer queued through fire | 15.32–16.48 | 10.38–11.41 |
| Settings zero timer task | 34.93–36.48 | 34.82–36.82 |
| Settings task end through debounce installation | 4.02–4.09 | 3.79–3.88 |
| Debounce installation through fire | 40.09–41.11 | 5.25–6.79 |
| Debounce fire through generation paint yield's zero timer installation | 11.86–16.52 | 3.11–3.78 |
| Generation zero timer queued through fire | 2.88–3.06 | 2.75–2.94 |
| Generation zero timer fire through first worker post | 1.32–1.73 | 1.29–1.33 |
| Whole interval | 141.36–145.31 | 91.61–94.76 |

- Input updated the field draft and took about 0.33 ms. Enter took 8.79–9.55 ms of CPU, including validation, mechanical edit preflight, the synchronous Core commit, preview cache and store notifications, and field feedback. The field clears its dirty state on Enter, so the following blur does not submit a second edit. Preflight evaluates the typed change on a staged copy to distinguish a no-op, a retired target, and a change. Core applies the command and publishes the accepted document and scene. This repeated edit evaluation is a separate operation from resolving the accepted assembly. The enclosing keydown clock gives the sum, with no exclusive split between preflight and commit. [Field handler](../../../web/crates/ui-shared/src/inspector_fields.rs#L195) · [Preflight](../../../core/crates/mechanical/src/mechanical/edit.rs#L114) · [Commit](../../../application/src/session/mod.rs#L289) · [Runtime notifications](../../../web/crates/runtime/src/runtime/effects.rs#L225)
- The first post-input microtask took 16.2–16.6 ms CPU. It led into the first settings animation-frame callback, at around 29 ms elapsed. The following timer waited for that frame's work, including 6.1–7.2 ms CPU in ResizeObserver delivery. In the instrumented stock dense pairs the IndexedDB transaction started at roughly 27–29 ms and the document put occurred at 43–46 ms. The application processed save completion and armed the debounce around 83–88 ms. The probe's completion listener ran after the application's listener and recorded completion just after timer installation. Persistence and the settings paint yield overlap. The wall gap between IndexedDB marks includes time when the renderer was running other work. [Storage transaction](../../../web/crates/host/src/host/storage.rs#L486) · [Paint yield](../../../web/crates/runtime/src/platform/web.rs#L155)
- The settings timer resumed the deferred accepted resolver and ran its downstream UI updates. In a separate V8 sampling run the host resolver branch accounted for 155 of 232 samples in that timer, with 24.34 ms between its first and last samples. The full timer took 36.05 ms CPU. The branch was identified by the packaged Wasm call sequence from the deferred future through the host scope-check literal and into Core. Other samples cover the subsequent settings projection, Dioxus work, and browser calls. This is sampled attribution. It cannot supply exact exclusive timings for individual components. The standalone optimized-WASM resolver median of 21.93 ms measures a different process and workload boundary. [Settings effect and admission](../../../web/crates/case/src/mechanical_settings/state.rs#L369) · [Profile and stack correspondence](/home/chris/.local/state/boardstudio-audits/case-wall-scheduling.nFeBjH/profile.log) · [Standalone timing](/home/chris/.local/state/boardstudio-audits/plate-ring-bounds.3UExVe/summary.log)
- The new token and document make the previous accepted resolution ineligible. Case captures current scope and projects effective inputs, checks PCB content for retention, and computes the Case fingerprint to check whether the existing completed scene can be rebound. The wall edit changes Case geometry and keeps the previous same-scope scene during save. The settings result publishes an assembly and carried CAD preparation keyed to the new accepted identity. The worker path checks eligibility again and reads those cached values before fingerprinting bodies, taking warm mesh hits and serializing the remaining batches. The final 1.29–1.33 ms CPU before the first post excludes a second dense resolver-sized task. The traces show no worker request for PCB data on this edit. They do not time each projection or cache read individually. [Capture and carry](../../../web/crates/host/src/captured_case.rs#L139) · [Cache reuse and preparation](../../../web/crates/host/src/captured_case.rs#L428) · [Completed scene rebind](../../../web/crates/runtime/src/case_generation_lifecycle.rs#L100) · [CAD dispatch](../../../web/crates/runtime/src/runtime/exports.rs#L248)

### Overlapping the debounce with persistence and resolution

The existing debounce coalesces accepted edits when the same scope already has completed geometry. First generation without prior geometry starts with zero delay. The panel supersedes the pending sequence on a relevant change and rechecks the current scope, token, revision, saved state and job status when it fires. Generation checks the lease again after its own paint yield and after worker replies. Shortening the period after readiness can therefore increase the number of jobs even when all stale-result guards work. [Original coalescing requirement](wave-i-live-case-perf-plan.md#L79) · [Admission and timer](../../../web/crates/case/src/cad_presentation.rs#L674) · [Generation guards](../../../web/crates/runtime/src/runtime/exports.rs#L248)

The trial wrapped only the packaged Case debounce call, identified by its Wasm stack in the reused release package. For a tracked accepted revision in the same scope it scheduled `max(0, ceil(40 − elapsed_since_write_transaction_start))` ms. The application's debounce effect still required readiness and a saved current owner to arm. It kept the timer task boundary, sequence guard and later paint yield even at zero delay. Requests followed IndexedDB completion in all timed single edits. The package, worker code, edit, geometry, and all other timers were the same in both arms. The probe used browser transaction and scope markers as an external approximation for an accepted-owner deadline. [Probe](/home/chris/.local/state/boardstudio-audits/case-wall-scheduling.nFeBjH/probe.js) · [Replay](/home/chris/.local/state/boardstudio-audits/case-wall-scheduling.nFeBjH/replay.py)

| Fixture | Pairs | First worker post stock → trial, ms | Main-thread CPU to post, ms | Body patch stock → trial, ms | Fresh compositor presentation stock → trial, ms | Paired presentation saving, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Studio 60 framed Sandwich | 4 | 137.51 → 104.39 | 92.89 → 89.76 | 155.24 → 122.65 | 178.97 → 146.08 | 34.42 [27.59, 36.32] |
| Macro 12 default tray | 1 | 94.17 → 79.68 | 51.55 → 48.73 | 106.11 → 92.11 | 122.59 → 108.26 | 14.33 |
| Split 42 PCB gasket | 1 | 272.64 → 258.26 | 220.82 → 226.16 | 319.13 → 298.94 | 347.18 → 324.82 | 22.36 |

Fresh presentation follows the draw after the accepted patch, matched through the main-frame pipeline ID to the compositor presentation. Dense draw medians were 163.38 and 130.95 ms. Dense and Split 42 received a zero-delay timer and Macro 12 received 17 ms. Dense posted one generation job with three worker requests in both arms. Macro 12 and Split 42 posted one job with two requests. The saved documents, ordered prepared body payloads, correlated reply metadata, and SHA-256 digests of returned position and normal buffers matched within each pair after excluding generated document and job identifiers. The dense median paired first-post CPU reduction was 3.50 ms, with a range from a 0.34 ms increase to a 5.65 ms reduction. Most of the elapsed saving came from waiting less. The stock numbers in this table come from new interleaved runs on the same package. The earlier 184.47 ms median comes from the retained plate comparison.

### Scheduling controls

- A wall edit followed by a clearance edit during the first save, and a second pair with clearance queued immediately after the first debounce installation, both saved revision 3 and dispatched only its three batches. Undo during the first save restored the saved pre-edit content apart from the revision and reused exact geometry with zero worker jobs in both arms.
- In the strongest rapid-edit counterexample, clearance arrived 18.47 ms after stock armed its first debounce and 19.86 ms after the trial armed its first timer. Stock skipped revision 2 and dispatched the three revision 3 batches. The trial posted all three revision 2 requests 0.26–0.62 ms before clearance dispatch, sent three cancellation messages, and posted the three revision 3 requests. Revision 2 replies completed and no revision 2 patch landed. The revision 3 payloads and buffer digests matched stock. Two further delayed controls also posted both revisions in the trial, though the second edit was delivered more than 40 ms after trial timer installation, with revision 2 already patched. Those runs show scheduling variation and are weaker comparisons of the original quiet window.
- After changing the wall to 0.001 mm on Macro 12 and Split 42, both arms saved the edit, reported the bottom-wall error and emitted no CAD requests. Split 42 also reported the gasket pocket wall error. The resulting draft presentation was excluded from fresh accepted CAD timing. The same thin-wall attempt on the dense flat-layer Sandwich stayed eligible. A separate plate thickness attempt reused the exact dense scene and also failed to create a blocker.
- Switching to Layout during the save emitted no Case request until returning to Case. Both arms used 40 ms on return and produced the saved revision 2. With a two-instance archive, a wall edit to Left followed by a switch to flipped Right produced one revision 2 job for Right, then one for Left after returning. Each arm posted three batches per visited owner and matched the same scoped outputs. The trial did not shorten timers across a scope switch. These runs exercised scope ownership in the release path, with a physical instance switch before readiness rather than an in-flight instance cancellation.

The first probe required its own IndexedDB completion listener to have run before shortening a timer. The application's completion listener armed the debounce first, so that probe left all timers at 40 ms. Those rows and the separate sampling run are outside the paired timing table. The trial covers one native-GPU Linux Chrome setup, four dense pairs, and one single-edit pair per control board. It compares worker payloads and compositor ordering. Framebuffer byte parity, project replacement and a production implementation of a scoped deadline remain unverified. [Reproduction guide](/home/chris/.local/state/boardstudio-audits/case-wall-scheduling.nFeBjH/README.md) · [Raw traces](/home/chris/.local/state/boardstudio-audits/case-wall-scheduling.nFeBjH)
