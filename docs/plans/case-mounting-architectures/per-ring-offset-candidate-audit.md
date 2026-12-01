# Candidate enumeration across per-ring precision passes

At `1b06407`, the scratch trial removed 62.6% of Split 42 isolate crossing calls. It saved a paired median of 19.6 ms in the optimized WASM isolate and 18.7–19.1 ms in accepted wall and clearance resolution. The trial adds about 0.61 MB of extra transient WASM heap. Some controls slow slightly.

## Where visits repeat

The replay archives integrated `1b06407` and uses the earlier audit's accepted-edit fixtures and ring probes. The count-only scout records the fragment sweep's y window, inclusive fragment-box overlaps and unordered pairs. It maps current segments to the preceding pass by matching both exact integer endpoints. The x grid is chosen once per split. The table reports medians per call over 12 wall, 12 clearance and 24 fresh-radius isolate samples. Accepted wall and clearance rows count the fragment path within the resolver. [Prior per-ring graph audit](per-ring-offset-graph-audit.md)

| Split 42 workload | Pairs in y window | Crossing calls | Unique within pass | Extra column visits | Unique pairs also seen last pass | Calls with two previously unmarked segments |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Wall | 9,179,802 | 1,054,758 | 1,043,130 | 11,416 | 656,043 | 659,280 |
| Clearance | 9,025,434 | 1,054,555 | 1,042,035 | 10,326 | 653,718 | 655,992 |
| Isolate | 9,138,356 | 1,064,278 | 1,055,370 | 8,714 | 662,148 | 663,200 |

The isolate discards about 8.1 million pairs in the y window with disjoint fragment boxes. Extra column visits account for a median 0.8% of the predicate calls. Unique overlapping pairs frequently persist across passes. The first pass produces a median 62,609 marks in the isolate. The next pass reads about 49,000 segments. In passes three and four, 96.3% and 99.9% of predicate visits involve two previously unmarked segments. [Stock fragment scan](../../../core/vendor/i_overlay-9.0.0/src/split/solver_fragment.rs#L159) · [Per-pass census](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/scout-summary.log)

## Exact scratch trial

Before applying marks, save the sorted endpoints of segments that received no mark. After the split and merge, match those endpoints against the next sorted input. Within each column, a segment that survived without marks scans only later segments outside that set. Other segments scan the original suffix. Both scans follow the same minimum-y order and inclusive-box rule. This selects pairs from the result of the geometry pass and starts each split with the stock enumeration.

Matching both endpoints preserves each segment's column memberships and enclosures. A pair that produced no marks also could not set the rounded flag. The snap threshold only affects proper crossings, which always produce at least one mark. The trial therefore omits only zero-mark pairs. All other witness visits retain their order and raw multiplicity, including visits in multiple columns. The border scan and stock rounding, snapping, mark application and precision progression stay in the same path. [Scratch patch](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/untouched-frontier.patch) · [Crossing and mark generation](../../../core/vendor/i_overlay-9.0.0/src/split/solver.rs#L83)

## Measurements and ordered output

Both runtimes reduced median crossing calls from 1,136,701 to 476,421 for Split 42 wall, from 1,925,843 to 1,264,895 for clearance and from 1,064,279 to 397,839 for the isolate. The median paired reductions were 58.1%, 34.1% and 62.6%. In each runtime, all 144 profiled fragment rings made fewer calls. The other counters matched, including precision passes, raw and deduplicated marks, split output, graph links and extracted vertices. The native census predicted the exact reduction in every one of the 87 profiled calls with fragmentation. [Work counts](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/count-summary.log)

Four blocks alternate stock-first and trial-first in fresh processes. Each block pairs the same accepted edits and radii. Native measures thread CPU time. Node measures synchronous elapsed time in release WASM optimized with Binaryen `-O3`. All timing runs use logical CPU 4. The wall and clearance rows measure the first host resolution after the accepted edit.

| Runtime | Split 42 interval | Pairs | Stock median (ms) | Trial median (ms) | Paired median change [range] (ms) | Faster pairs |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Native | Wall resolution | 32 | 94.625 | 74.010 | −21.473 [−32.380, −18.419] | 32 |
| Native | Clearance resolution | 32 | 110.866 | 91.266 | −20.630 [−22.974, −17.037] | 32 |
| Native | Offset isolate | 64 | 54.644 | 33.798 | −20.803 [−43.376, −17.792] | 64 |
| WASM | Wall resolution | 32 | 163.471 | 138.921 | −19.147 [−107.187, +27.122] | 28 |
| WASM | Clearance resolution | 32 | 162.230 | 144.711 | −18.727 [−31.471, +24.098] | 31 |
| WASM | Offset isolate | 64 | 60.338 | 40.815 | −19.636 [−42.508, −18.127] | 64 |

Summing the accepted commit, resolution and prepared-CAD capture gives paired WASM savings of 18.648 ms for wall and 18.395 ms for clearance. The WASM wall result has more variability than the isolate. Studio 60 Sandwich paired medians move by +0.743 ms on wall and +0.422 ms on clearance with identical candidate counts. Macro 12 moves by +0.010 and +0.013 ms. [Timing and heap summary](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/summary.log) · [Accepted-path timing](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/transaction-summary.log)

The outward long, translated, rotated and multiple concave WASM controls add 0.015–0.225 ms at the paired median. The sparse and near-grid cases stay within 0.001 ms. At −1.391 mm, the long inward control saves a paired median of 1.200 ms in WASM. The rotated inward control slows in all eight pairs, with a paired median of 0.190 ms. At −3.2 mm, the two dense controls save 3.534 and 2.803 ms respectively. [Per-control timings](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/report-tables.log)

The separate heap replay measures Rust allocator requests and scoped peak above the starting live total. Split 42 wall, clearance and isolate calls add 58 allocation or reallocation requests each. Median requested bytes increase by about 2.67 MB in native and 2.41 MB in WASM. Native median peak rises by about 680,000 bytes across all three intervals. In WASM, the isolate rises from 5,352,957 to 5,967,359 bytes and clearance from 5,379,569 to 5,993,997 bytes. All 320 heap pairs in each runtime match in net live bytes. [Heap measurements](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/report-tables.log)

Each runtime matched 31 complete ordered snapshots, including 28 eligible previews, the 18 mm clearance block and both tight-slot blocks. The snapshots include the accepted document and scene, effective configuration, ordered assembly and findings, and prepared CAD data or block reason. The 16 inherited isolates, 62 inherited controls, 15 inward controls and all 165 profiled fresh-radius results matched byte for byte in each runtime. The inward controls cover rounding to zero versus one grid unit, rotated and sparse contours, and complete collapse. [Output verification](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/verify.log)

## Replay

All nine focused splitter tests passed with the pinned overlay dependencies, including collinear overlap starting in a later column, a rounded crossing outside its reporting column, and the vertical border cases. The replay bundle contains the scratch patch, source generator, build and replay commands, and raw measurements. [External replay bundle](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/per-ring-candidate-replay.tar.gz) · [Replay instructions](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/method.md) · [Focused tests](/home/chris/.local/state/boardstudio-audits/per-ring-candidate-1b06407/focused-check.log)

## Production integration

Commit `eb263150a` enables the new strategy on the existing dense i32 Case ring selection path. Serial fragmentation can reuse the prior pass's evidence that a pair of segments with identical endpoints received no marks. The border scan, precision progression and ordering of the remaining visits still follow the original splitter. The provenance record and replay patch cover the changed vendor source.

On the production replay, dense WASM wall and clearance resolutions saved 19.83 and 19.21 ms at the paired median across 32 pairs per setting. The edit measurements ran alongside a packaged build and had wide ranges. The 64 isolated offsets improved in every pair. Dense peak WASM allocation rose by approximately 0.83 MB, with matching net live allocation in all 320 heap pairs per runtime. The rotated inward fixture at −1.391 mm took 0.24 ms longer in WASM. Both runtimes reproduced the 31 ordered accepted snapshots, 18 successful KiCad plate exports and 13 matching rejection outcomes. The pinned CAD replay also matched three STEP assemblies, 14 verified STL bodies and 46 ordered preview meshes. [Production replay](/home/chris/.local/state/boardstudio-audits/integrated-pair-pruning.RR49MT/results.md)

The packaged comparison alternated the preceding clipping-integrated release and merge `cb37017ae` for four pairs per setting on Radeon 780M. Each run imported the same Split 42 archive, changed wall thickness from 2.0 to 2.1 mm or clearance from 0.4 to 0.5 mm, persisted revision 1 and traced the first compositor presentation associated with a draw after the accepted body patch.

| Edit and endpoint | Previous median (ms) | Integrated median (ms) | Paired saving, median [range] (ms) |
| --- | ---: | ---: | ---: |
| Wall, patch complete | 311.73 | 305.77 | 7.44 [2.92, 12.81] |
| Wall, fresh presentation | 337.81 | 339.28 | 1.64 [−1.85, 8.40] |
| Clearance, patch complete | 397.62 | 373.17 | 17.92 [−8.54, 30.72] |
| Clearance, fresh presentation | 423.60 | 402.89 | 15.00 [−13.32, 27.99] |

Only two wall pairs and three clearance pairs presented earlier. Wall presentation shows no consistent gain. The integrated run still reached its first worker request at median 257.90 ms for wall and 295.84 ms for clearance, with 208.33 and 255.40 ms of main-thread CPU respectively. This comparison measures a saved edit and matched presentation on one GPU. Geometry parity comes from the ordered native and WASM replay.

Formatting, repo/tooling, the full integrated check (2,215 native tests, lint and browser checks), and release packaging passed. See `.evidence/offset-pair-ui-summary.log` and the [paired traces and harness](/home/chris/.local/state/boardstudio-audits/integrated-offset.xjpXKT).
