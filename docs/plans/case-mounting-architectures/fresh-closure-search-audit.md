# Fresh closure search audit

Base `ac2a7f087`. Ortho96 wall edits replace the exact closure proposal even when its key fits inside 128 KiB. The cache still serves opening-height edits that preserve the participating keepout sequence. The earlier eager two-dimensional grid saved less than 1 ms of native resolver time on its dense fixtures and regressed sparse controls. This trial targets the ordered clearance loop in a fresh closure proposal. [Access opening audit](access-opening-resolution-audit.md) · [Motion and placement audit](motion-and-placement-performance-audit.md)

## Where the fresh search spends time

The dedicated native probe measures elapsed time in material membership, keepout clearance, material edge distance, PCB edge and membership, and selection. Per-position clocks and predicate counters add overhead, especially to the large stock scan. Read these as stage attribution. Use the separate untraced accepted-resolver timings for the size of the change.

| Fresh search | Positions → inside → clear keepouts → final candidates | Active keepouts | Entry visits, stock → row | Exact checks in both | Stock clearance scan, ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ortho96 wall | 17,227 → 9,858 → 2,275 → 419 | 386 | 2,212,150 → 240,312 | 7,842 | 6.15 |
| Ortho96 dense-opening height | 17,066 → 9,555 → 2,113 → 692 | 386 | 2,131,729 → 225,842 | 7,669 | 7.30 |
| U1-Access wall | 2,112 → 1,583 → 811 → 193 | 21 | 22,651 → 5,305 | 786 | 0.15 |
| Nonselective search | 5,929 → 5,929 → 5,265 → 5,265 | 26 | 141,202 → 130,114 | 129,344 | 5.58 |

Counts are medians per changed edit, rounded where needed. Ortho96 searched 108 material rings and 12 PCB rings. It ran one tier per edit and visited 17,066–17,227 positions. The stock wall probe spent 3.00 ms in material membership, 1.44 ms in material edge distance, 0.61 ms in PCB geometry and 0.31 ms scoring. Keepout clearance was the largest stage. The row trial brought that stage to 0.93 ms with the same exact checks and added about 41,300 setup entry visits over 107 rows. A row held up to 112 of 386 entries. The dense-opening control sent 235,348 keepout polygon vertices into those same 7,669 exact checks. U1-Access spent more time in edge distance than clearance. The synthetic control puts 24 thin diagonal polygons over nearly every row, so exact geometry dominates despite row reuse. [Stage traces](/home/chris/.local/state/boardstudio-audits/fresh-closure.RBzpQc/stage-summary.log)

The trial rebuilds one ordered vector at the first inside candidate of each Y row. It uses the existing tolerant occupied-Z test and strict expanded Y bounds, then caches expanded X limits. Every entry that survives the X test goes through the original exact predicate. Equality at the expanded bounds still reaches exact geometry. The vector preserves insertion order and first blocker. A different Y bit pattern, including one from an interstice seed, rebuilds it. Candidate generation, edge distances, numerical scoring, retries and tie breaks use the original sequence. The vector belongs to one search.

## Accepted edits and controls

Each row pairs 28 warm observations by group and revision, reversing arm order and excluding the open and first changed observation. Native launched each arm in a fresh process. Each of four Node processes compiled the Binaryen `-O3` release module to the optimizing tier before timing, then opened a fresh application session for each arm. Both runtimes ran on logical CPU 4. Accepted-resolver times exclude edit dispatch and CAD meshing. The synthetic nonselective row measures the search directly.

| Workload | Native full / stock / row, ms | Native paired saving vs stock, ms | WASM full / stock / row, ms | WASM paired saving vs stock, ms |
| --- | ---: | ---: | ---: | ---: |
| Ortho96 wall | 12.146 / 12.147 / 7.702 | **4.427** | 28.644 / 28.922 / 22.013 | **6.837** |
| Ortho96 opening height, hit | 11.697 / 1.681 / 1.684 | −0.008 | 28.366 / 6.954 / 6.808 | 0.041 |
| Ortho96 dense-opening height, oversize | 15.955 / 15.969 / 11.692 | **4.276** | 52.831 / 52.640 / 46.080 | **6.340** |
| U1-Access wall, sparse | 1.124 / 1.127 / 1.095 | 0.033 | 3.972 / 3.965 / 3.902 | 0.061 |
| U1-Access opening height, hit | 0.958 / 0.210 / 0.213 | −0.005 | 3.285 / 0.430 / 0.428 | 0.001 |
| Nonselective search | 9.268 / 9.292 / 9.275 | −0.007 | 48.571 / 47.291 / 47.341 | −0.013 |
| Bridge40 wall, no search | 0.815 / 0.815 / 0.814 | 0.005 | 2.075 / 2.044 / 2.072 | −0.021 |

Positive paired savings favor row reuse. Every Ortho96 wall pair was faster in both runtimes. Native savings ranged from 3.084 to 4.994 ms and WASM savings from 4.937 to 8.183 ms. The observed native row-vector capacity was 3,072 bytes for Ortho96, 384 for U1-Access and 768 for the nonselective control, before allocator overhead. The vector dies with the search. The same 59,104-byte native Ortho96 proposal payload remained in both cache-enabled arms. Native median paired peak-RSS changes ranged from −66 to +66 KiB across workloads. Separate-process WASM memory checks ended at the same linear capacity in both cache-enabled arms for every workload. Ortho96 wall ended at 57 pages in both and 56 with the cache bypassed. The dense-opening variant ended at 167 pages in all three arms. [Native timing and RSS](/home/chris/.local/state/boardstudio-audits/fresh-closure.RBzpQc/native-summary.log) · [WASM timing and memory](/home/chris/.local/state/boardstudio-audits/fresh-closure.RBzpQc/wasm-summary.log)

Each runtime compared 76 serialized records byte for byte against both cache-enabled stock and forced full search. The native and WASM records also matched each other. Accepted records include the document, ordered scene and mechanical diagnostics, readiness, full assembly with ordered suggestions, and prepared CAD or the blocked result. Ortho96 kept eight suggestions and U1-Access kept four with explicitly empty installed closure lists. The typed replay covers stock-changing walls, opening height, a moved opening vertex, a blocked middle-layer edit and Undo. The isolated near-Z-boundary control moved one opening out of the occupied span and back in. Participating keepouts dropped from 386 to 385 and recovered. Key length followed, dropping from 7,284 to 7,270 words. Both cache-enabled arms missed on the membership change. Ordinary Ortho96 and U1-Access height edits hit after open. The 6,400-vertex dense opening exceeded the key budget and searched on every edit. Bridge40 performed no proposal search.

## Packaged wall edits

Four fresh Radeon 780M Chrome session pairs alternated arm order and ran four Ortho96 wall edits interleaved with four unchanged-input opening-height edits. The preserved stock release and scratch trial shared 220 byte-identical packaged files, including the CAD, worker, renderer and CSS assets. The release page WASM grew by 622 bytes. The trace matched each accepted revision to its CAD reply, renderer body patch, draw and Chrome compositor presentation. All 32 pairs matched saved documents, worker batches and byte counts, mesh IDs and buffer lengths, and accepted body patches. Both early animation frames still showed stale geometry in every trial edit. Browser parity covers mesh metadata. The isolated replay compares exact ordered geometry. [Package parity](/home/chris/.local/state/boardstudio-audits/fresh-closure.RBzpQc/package-parity.log)

| Edit | Settings task CPU paired saving, ms | CAD post paired saving, ms | Fresh presentation paired saving [range], ms | Earlier presentations |
| --- | ---: | ---: | ---: | ---: |
| Wall | 2.58 | −0.34 | −1.04 [−73.68, 19.98] | 8/16 |
| Opening-height hit | −0.46 | −9.70 | −10.39 [−70.95, 11.95] | 6/16 |

The roughly 40.08 ms debounce persisted in both packages. The packaged trial reduced median wall-settings CPU. Fresh presentation remained variable, with eight wall pairs earlier and eight later. Keep the row filter as a research candidate pending stronger packaged evidence. [Compositor results](/home/chris/.local/state/boardstudio-audits/fresh-closure.RBzpQc/browser-summary.log) · [Browser parity](/home/chris/.local/state/boardstudio-audits/fresh-closure.RBzpQc/browser-parity.log)

[Reproduction and retained evidence](/home/chris/.local/state/boardstudio-audits/fresh-closure.RBzpQc/README.md) · [Candidate patch](/home/chris/.local/state/boardstudio-audits/fresh-closure.RBzpQc/candidate.patch) · [Probe patch](/home/chris/.local/state/boardstudio-audits/fresh-closure.RBzpQc/probe.patch)
