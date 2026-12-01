# Per-ring graph cost on dense case offsets

Candidate scanning dominates the pinned per-ring graph. In optimized WASM it takes 42.87 ms of the 60.32 ms Split 42 isolate, and 46–64 ms across the rings in accepted wall and clearance resolution. The exact early-rejection trial saves a paired median of 1.13 ms in the isolate and 1.74 ms in accepted clearance resolution, with byte-identical ordered outputs and allocator measurements. Keep the stock solver.

## Pinned path

The case kernel quantizes to a 0.001 mm grid and narrows to i32 within its range guard. It uses the pinned outline style and bounded miter joins. Each signed input ring produces offset segments, then receives its own strategy and fill direction. The initial sort and coincident-edge merge precede the split loop. The loop finds and applies marks and can repeat after rounded intersections. Fragmentation partitions candidate search into x columns. It compares full segments and deduplicates repeated marks before applying them. The existing short-edge heuristic requests fragmentation for the two dense Split 42 provisional rings. [Kernel dispatch and strategy](../../../core/crates/kernel/src/case.rs#L598) · [Ring construction](../../../core/vendor/i_overlay-9.0.0/src/mesh/int/outline/build.rs#L54) · [Splitter](../../../core/vendor/i_overlay-9.0.0/src/split/solver.rs#L40) · [Fragment scan](../../../core/vendor/i_overlay-9.0.0/src/split/solver_fragment.rs#L159)

The graph classifies both sides of each split segment with the prescribed winding rule, builds links for all split segments and connects their endpoint nodes. Subject extraction marks links outside its fill boundary as visited, walks the ordered flat contours, validates them and simplifies collinear vertices. The contours from all the rings then enter a separate positive-fill union. The ring timers end after submitting those contours. [Graph construction](../../../core/vendor/i_overlay-9.0.0/src/build/boolean.rs#L32) · [Fill sweep](../../../core/vendor/i_overlay-9.0.0/src/build/sweep.rs#L107) · [Ordered extraction](../../../core/vendor/i_overlay-9.0.0/src/core/extract.rs#L119)

## Workloads and method

The accepted replay uses the same board-targeted commit, first host read, same-identity read and prepared CAD capture as the [dense gasket frame audit](dense-gasket-frame-offset-audit.md). Reported resolver times cover the first host read after commit. Split 42 is the two-island floating-PCB gasket. Studio 60 Sandwich and Macro 12 run through the same entry points. The resolver measurements keep the shipped caches live. The isolate calls the same kernel directly on accepted contours from the regular series, outside mechanical resolution and the completed-outline cache. It covers 24 fresh Split 42 radii from 2.881 to 4.560 mm in the stage profile.

Synthetic isolates include a 1,163-vertex, 130 mm comb with acute concavities, a 943-vertex companion near it, translated and rotated copies of the first comb, an asymmetric self-crossing contour near the integer grid, and a five-vertex sparse concavity. Long controls include the list, tree and fragment split paths across the radius series. The self-crossing control straddles the half-grid rounding threshold at 0.00049 and 0.00051 mm and also exercises 0.00151 and 0.127 mm. Each runtime compares file-ordered outputs within that runtime.

Native release measures Linux thread CPU milliseconds. Node measures synchronous elapsed milliseconds in release WASM after Binaryen `-O3`. Both run on logical CPU 4 of a Ryzen 9 8945HS. The stage profile uses the clock around each stage and logs cardinalities per ring. The split interval includes scan, fragment population, border handling and mark application. Scan includes sorting fragments within bins and invoking the crossing predicate. Candidates count predicate invocations, including repeated pairs in overlapping columns or subsequent precision passes. Marks are counted before and after deduplication and summed over passes. Ring totals exclude the final union, source validation and grid conversion. Allocator and paired timing runs disable per-ring clocking and logging. The same local candidate counters are present in both binaries. The heap counters run in separate processes and track Rust allocation and reallocation requests, requested bytes, scoped high-water above the starting live total and net live bytes after the measured call. First resolution covers cold setup. JavaScript allocations, allocator overhead, WASM reservation, browser presentation and CAD worker meshing are outside these measurements.

## Stock stage costs

Each row reports per-workload medians in milliseconds. Split includes the initial sort and merge. Scan and mark application are children of split. The accepted rows sum all instrumented i32 rings in the first mechanical resolution, including the small inward calls. The isolate rows contain only the kernel offset.

| Runtime | Split 42 workload | Samples | Ring graph | Split | Candidate scan | Apply marks | Fill | Links | Nodes | Ordered extraction |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Native | Wall resolution | 12 | 58.16 | 50.12 | 40.41 | 8.18 | 5.38 | 0.31 | 2.11 | 0.11 |
| Native | Clearance resolution | 12 | 75.65 | 65.21 | 54.22 | 9.42 | 6.87 | 0.34 | 2.74 | 0.18 |
| Native | Offset isolate | 24 | 53.59 | 46.18 | 37.28 | 7.21 | 4.88 | 0.29 | 2.04 | 0.09 |
| WASM | Wall resolution | 12 | 69.66 | 58.85 | 46.34 | 9.70 | 6.88 | 0.15 | 2.50 | 0.16 |
| WASM | Clearance resolution | 12 | 87.48 | 75.04 | 63.66 | 9.82 | 8.74 | 0.21 | 3.22 | 0.23 |
| WASM | Offset isolate | 24 | 60.32 | 51.72 | 42.87 | 7.44 | 6.08 | 0.13 | 2.16 | 0.12 |

The provisional frame alone accounts for 65.45 ms of ring graph on WASM wall and 60.43 ms on clearance. Its two rings have 676 and 671 source vertices and 3,388 constructed segments in total. On the first clearance edit the named provisional radius is 3.125 mm. Each ring runs four fragment passes. Together they test 1,045,687 candidate pairs, generate 67,052 marks and apply 50,918 distinct marks summed across passes. The graph classifies 48,931 segments, builds as many links, and connects 26,151 nodes. Ordered extraction reduces that to two contours with 1,206 vertices before final union. This frame uses the tree fill sweep. At the first clearance edit the final outer and cavity use two smaller planning rings each. They start with list split and finish with tree split after the first application grows their segment counts. Near-grid and sparse controls execute list split and list fill.

The dense isolate uses a median 1.06 million candidate comparisons and 154,173 fragments produced across eight passes. Fragment population takes 1.18 ms and the border stage 0.001 ms in that WASM isolate. Candidate volume varies sharply among fixtures with similar source sizes. At 3.611 and 3.757 mm each Split 42 ring uses four fragment passes and the graph costs 60.2 and 59.6 ms. At 3.684 mm both rings use six passes and the graph costs 91.5 ms. That radius adds about 670,000 candidate calls while the three results each leave about 48,800 split segments.

| Workload | Source rings and vertices | Candidate calls | Fill entries and links | Nodes | Extracted contours and vertices | WASM scan ms |
| --- | --- | ---: | ---: | ---: | --- | ---: |
| Split 42 wall resolution | 6 / 2,031 | 1,136,700 | 57,006 | 31,154 | 6 / 1,748 | 46.34 |
| Split 42 clearance resolution | 17 / 3,069 | 1,925,840 | 77,187 | 42,737 | 17 / 2,732 | 63.66 |
| Split 42 isolate | 2 / 1,347 | 1,064,280 | 48,850 | 26,125 | 2 / 1,134 | 42.87 |
| Long concave | 1 / 1,163 | 60,103 | 12,809 | 8,126 | 1 / 402 | 2.66 |
| Multiple concave | 2 / 2,106 | 153,010 | 29,996 | 17,969 | 2 / 686 | 5.99 |
| Translated long concave | 1 / 1,163 | 60,103 | 12,809 | 8,126 | 1 / 402 | 2.66 |
| Rotated long concave | 1 / 1,163 | 96,390 | 12,811 | 8,110 | 1 / 408 | 2.70 |
| Near-grid crossing | 1 / 4 | 49 | 18 | 15 | 3 / 12 | 0.0010 |
| Sparse concave | 1 / 5 | 41 | 17 | 16 | 1 / 7 | 0.0009 |

The near-grid control produces six split segments at 0.00049 mm and 18 at 0.00051 mm. The submitted radius is positive in both cases. It quantizes to zero and one grid unit respectively and both cases run the outline graph. The stock profile sampled 12 calls for each synthetic fixture. The count medians above are rounded to whole entries.

## Exact scratch trial

The native scout identified candidate scanning as the largest timed stage. The trial adds one early return to the shared crossing predicate used by all three split strategies. When both endpoints of the other segment are strictly on the same side of the target supporting line, the first two orientation signs are equal and nonzero. In the pinned predicate the four-zero collinear case is then unreachable and the equal-sign check already rejects the pair. The trial returns the same result before computing the two reverse orientations. Endpoint contacts, collinear overlaps, proper intersection arithmetic, integer rounding, snapping and pass progression use the original code. The guard adds no setup or retained data, and leaves candidate order and mark generation for surviving pairs intact. [Pinned predicate](../../../core/vendor/i_overlay-9.0.0/src/split/cross_solver.rs#L75) · [Scratch patch](/home/chris/.local/state/boardstudio-audits/per-ring-offset-ce686c19/early-side-reject.patch)

## Paired timing

Timing mode disables the deeper ring probes. The two blocks run stock then trial, followed by trial then stock, in fresh processes. A pair uses the same block, fixture, series and radius or edit value. The four open pairs include the first and second opens in each block. Changed wall and clearance rows have eight distinct settings per block. The 32 isolate pairs use the same 16 distinct radii in each block. All values are milliseconds.

| Runtime | Split 42 interval | Pairs | Stock median | Trial median | Paired median change [range] |
| --- | --- | ---: | ---: | ---: | ---: |
| Native | Open resolution | 4 | 113.73 | 131.03 | −2.44 [−11.78, +45.85] |
| Native | Wall resolution | 16 | 99.88 | 95.00 | −0.57 [−38.92, +1.78] |
| Native | Clearance resolution | 16 | 112.12 | 109.71 | −3.28 [−52.11, +2.52] |
| Native | Kernel offset isolate | 32 | 55.37 | 54.42 | −1.13 [−19.88, +3.43] |
| WASM | Open resolution | 4 | 274.03 | 267.53 | −6.46 [−9.63, −1.37] |
| WASM | Wall resolution | 16 | 185.41 | 154.62 | −3.06 [−61.91, +50.18] |
| WASM | Clearance resolution | 16 | 162.03 | 160.22 | −1.74 [−25.76, +1.77] |
| WASM | Kernel offset isolate | 32 | 60.90 | 59.77 | −1.13 [−4.78, +0.96] |

The WASM isolate improved on 31 of 32 pairs. Its separately profiled scan medians were 42.87 ms stock and 42.00 ms trial with identical candidate and mark counts. On changed clearances, the combined outward offsets improved in all 16 WASM pairs, with a paired median of 1.66 ms and a range of 0.60–12.05 ms. The provisional frame contributed a paired median of 0.68 ms. The two WASM wall blocks had paired resolution medians of −0.45 and −20.77 ms. The wide wall spread limits the estimate at the accepted-edit boundary. Native measurement overlapped the release WASM compilation and retains its outliers.

The first Split 42 WASM host resolution in each process was 378.16 to 368.61 ms and 373.97 to 364.33 ms. Native first resolutions were 115.07 to 110.97 ms and 112.38 to 158.23 ms. These two pairs per runtime include the first-use setup for the resolver and its offsets.

The paired WASM median changes on the long, multiple, translated and rotated concave controls were +0.063, +0.023, −0.003 and −0.024 ms. The near-grid and sparse controls were within 0.001 ms at the median in both runtimes. Studio 60 Sandwich's accepted WASM wall and clearance medians changed by −0.122 and +0.172 ms. Macro 12 changed by +0.002 and +0.010 ms. The raw summary keeps paired ranges for each fixture and interval.

## Transient and retained heap

All 290 measured heap pairs in each runtime matched for allocation and reallocation requests, requested bytes, scoped peak, and net live bytes. This includes setup on the first resolution, the accepted edits and the fresh-radius controls. The trial adds no allocation path. The isolate's net live bytes include the returned contours. The resolver's net live bytes include the assembly and the effect of existing cache updates. Peak and live figures below are median bytes relative to the start of the scope and apply to both arms.

| Runtime | Split 42 interval | Pairs | Peak bytes | Net live bytes |
| --- | --- | ---: | ---: | ---: |
| Native | First open resolution | 2 | 6,719,376 | 686,665 |
| Native | Wall resolution | 8 | 6,595,519 | −30,814 |
| Native | Clearance resolution | 8 | 6,676,169 | −96,270 |
| Native | Kernel offset isolate | 16 | 6,623,931 | 20,152 |
| WASM | First open resolution | 2 | 5,419,384 | 621,093 |
| WASM | Wall resolution | 8 | 5,312,979 | −24,494 |
| WASM | Clearance resolution | 8 | 5,379,569 | −90,542 |
| WASM | Kernel offset isolate | 16 | 5,352,957 | 19,904 |

## Ordered output and eligibility

Both arms reproduced all 31 retained accepted snapshots byte-for-byte in each runtime, totaling 17,566,498 serialized bytes per arm and runtime. The comparison includes the accepted document and scene, effective configuration, ordered assembly and findings, and the complete prepared CAD result or block reason. The 28 eligible snapshots include the moved tab. The 18 mm clearance and the two tight-slot snapshots retain their block reasons. The 18 mm clearance retains a single 234-vertex exterior on the lower shell and the `mechanical:plate-foam-clearance` finding. The slot remains present in the accepted contour and produces the plate web finding. The submitted wall widths match the final lower-shell widths.

All 16 inherited isolated results and 38 inherited kernel controls also reproduce in each runtime. The 48 fresh-radius isolate outputs, 72 profiled synthetic control outputs and all ring cardinalities across 435 profiled spans match across arms in each runtime. The controls exercise positive radii rounded to zero, collinear and near-grid behavior, overlapping offset regions, alternate winding and rotated geometry, and the inherited i64 range and degenerate cases.

## Decision

Keep the pinned stock path. The early rejection has a small, repeatable effect on dense isolated offsets and shaves about 1% from the accepted WASM clearance resolution by paired median. The dominant segment scans, repeated precision passes and graph sizes remain. The broad wall range and unchanged heap provide little basis to adopt the shortcut for this latency target. The trial and measurements are retained for follow-up.

## Reproduction

The [external replay bundle](/home/chris/.local/state/boardstudio-audits/per-ring-offset-ce686c19/per-ring-offset-replay.tar.gz) contains the fixture patch, source instrumentation, exact trial patch, build and replay scripts, verification, and raw data. Use an empty directory outside the checkout. The runner archives `ce686c19773970f6d3d7c5b339e0d26194c6aaf2`, uses locked offline Cargo dependencies and acquires the shared build lock with FD 9 for each arm. It accepts `AUDIT_CPU`, `AUDIT_BINDGEN` and `AUDIT_WASM_OPT` overrides. Pass the directory containing the dense audit's baseline parity files to the verifier.

```bash
./prepare.sh /absolute/path/to/BoardStudio
./build.sh stock
./replay.sh profile both stock
git -C src apply ../early-side-reject.patch
./build.sh trial
./replay.sh profile both trial
./replay.sh timing
./replay.sh heap
./replay.sh parity
python3 verify.py /absolute/path/to/dense-gasket-frame-acb54597
python3 summarize.py
```

The [summary](/home/chris/.local/state/boardstudio-audits/per-ring-offset-ce686c19/summary.log), [verification log](/home/chris/.local/state/boardstudio-audits/per-ring-offset-ce686c19/verify.log) and [raw samples](/home/chris/.local/state/boardstudio-audits/per-ring-offset-ce686c19/raw) are available separately.
