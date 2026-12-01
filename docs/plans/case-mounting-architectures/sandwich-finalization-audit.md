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
