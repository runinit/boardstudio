# PCB hole search after containment indexing

The AABB tree saved **3.3 ms of paired median WASM time and 7.4 ms of native CPU time** on the retained Split 42 packet, after applying deferred outline containment. The eager tree and the one-pass scan both regressed smaller WASM workloads. Keep this work out of the containment change. The tree merits another look if packaged measurements show that a few milliseconds on high-query boards justify a separate path.

## Replay

The comparison starts with the 128-edge, 32-probe deferred outline index from the [containment audit](pcb-triangle-containment-audit.md). In the [original clipper](../../../renderer/src/geometry.rs#L143), an early-exit AABB probe checks for any hole hit. A hit triggers a full scan and copies the matching hole rings into the difference operand.

- **Ordered** scans once and reuses the ordered list of matching ordinals.
- **Tree** builds a median-split AABB hierarchy at 32 or more holes. It splits on the widest axis of the union bounds, tests the original bounds at leaves of up to eight holes, and sorts hits by their original ordinal. Nonfinite or inverted bounds use the linear scan.
- **Borrowed** adds borrowed ring slices to the tree path using the vendor's existing shape resource. It eliminates per-difference copies of hole vertices.

Timings include one clipper construction and every clip call over the prepared surface meshes. Native uses thread CPU time. WASM uses Node 26.13.1 wall time and the renderer's size-optimized Rust release settings with fat LTO. Each arm ran in 16 rotated, alternating rounds after parity checking and warm-up. Source surface tessellation and board-body tessellation are outside the timed stage. Each cell lists Deferred / Ordered / Tree / Borrowed.

| Fixture | WASM stage median, ms | Native stage median, ms |
|---|---:|---:|
| Split 42, 258 holes | 81.95 / 81.66 / 77.79 / 77.51 | 62.89 / 62.45 / 55.44 / 55.22 |
| Dense islands, 100 holes | 356.56 / 357.01 / 353.77 / 353.24 | 280.97 / 280.25 / 279.81 / 279.28 |
| Medium concave, two holes | 5.96 / 6.59 / 6.58 / 6.46 | 6.01 / 6.01 / 6.02 / 6.01 |
| Crowded overlaps, 64 holes | 19.36 / 19.31 / 19.32 / 19.34 | 15.95 / 15.82 / 15.71 / 15.68 |
| Ordered overlaps, duplicates and boundary contacts | 0.073 / 0.074 / 0.081 / 0.080 | 0.045 / 0.045 / 0.048 / 0.048 |
| Notch and degenerate triangles | 0.389 / 0.396 / 0.392 / 0.395 | 0.285 / 0.283 / 0.284 / 0.283 |
| Macro 12, zero holes | 0.614 / 0.789 / 0.789 / 0.773 | 0.709 / 0.704 / 0.712 / 0.711 |
| One triangle, 50 holes | 0.0154 / 0.0157 / 0.0214 / 0.0217 | 0.0089 / 0.0089 / 0.0110 / 0.0111 |
| One triangle, 2,048-edge outline | 0.041 / 0.052 / 0.051 / 0.050 | 0.047 / 0.046 / 0.046 / 0.046 |
| Exterior-only, 2,048-edge outline | 0.073 / 0.073 / 0.075 / 0.074 | 0.043 / 0.042 / 0.042 / 0.042 |
| Square, two triangles | 0.007 / 0.007 / 0.007 / 0.007 | 0.004 / 0.004 / 0.004 / 0.004 |

The Split 42 tree won 15 of 16 WASM pairs and all 16 native pairs. Borrowed won all 16 in both runtimes, with a 4.4 ms WASM paired median saving. Dense islands saved 0.55 ms paired on WASM with the tree, with nine wins in 16 pairs. It still ran 3,179 outline intersections. The medium concave and Macro 12 WASM regressions occurred without a tree build, so the hole-count cutoff alone fails to preserve the fast path.

## Where the time went

| Fixture | Hole AABB tests, Deferred / Ordered / Tree | Tree node tests / sorts | Differences / input rings / input points |
|---|---:|---:|---:|
| Split 42 | 7,352,830 / 7,026,372 / 176,555 | 288,568 / 0 | 1,874 / 1,874 / 127,432 |
| Dense islands | 1,380,146 / 1,228,800 / 28,834 | 48,974 / 301 | 3,110 / 3,419 / 44,326 |
| Crowded overlaps | 322 / 320 / 128 | 33 / 2 | 2 / 128 / 1,152 |
| Ordered overlaps | 501 / 440 / 105 | 84 / 6 | 7 / 27 / 108 |
| Medium concave | 2,976 / 2,976 / 2,976 | 0 / 0 | 0 / 0 / 0 |
| One triangle, 50 holes | 50 / 50 / 0 | 1 / 0 | 0 / 0 / 0 |

A separate seven-round clock build measured exclusive wall times. Lookup includes collecting and ordering candidates. Operand preparation includes making and clearing the hole-ring vector. The difference is split into the overlay engine's input setup and solve, including output conversion. For attribution, the deferred arm materializes the second scan's hits before copying their rings. The figures subtract an empty timing bracket per call, so short phases are approximate. Raw brackets and native phase data are in the evidence bundle.

| WASM fixture and arm | Lookup, ms | Operand prep, ms | Difference setup, ms | Difference solve, ms |
|---|---:|---:|---:|---:|
| Split 42 Deferred | 4.40 | 0.22 | 4.35 | 15.93 |
| Split 42 Ordered | 4.89 | 0.25 | 4.29 | 15.96 |
| Split 42 Tree | 1.74 | 0.23 | 4.45 | 15.88 |
| Split 42 Borrowed | 1.78 | 0.04 | 4.56 | 15.90 |
| Dense islands Deferred | 1.18 | 0.20 | 2.86 | 13.27 |
| Dense islands Tree | 0.62 | 0.32 | 2.87 | 13.45 |
| Crowded overlaps Deferred | 0.002 | 0.008 | 0.066 | 15.95 |
| Crowded overlaps Tree | 0.005 | 0.008 | 0.066 | 16.02 |

On Split 42, the tree added 0.063 ms of WASM construction and 4,616 bytes of retained and peak heap payload. Native added 0.023 ms and 7,184 bytes. The WASM peak for the full clipping stage rose from 3,217,216 to 3,221,832 bytes above prepared inputs. The 50-hole, one-triangle control spent an extra 0.006 ms and 648 bytes in WASM construction despite skipping all leaf tests. Borrowing reduced Split 42 operand preparation by about 0.19 ms. Its difference count and stage heap peak matched Tree. The crowded-overlap peak fell by 4,864 bytes relative to Tree. In the crowded control, both difference calls still received all 64 rings and solve dominated the stage.

## Exactness and scope

All 11 fixtures matched the forced linear renderer from `093ff9fec` in native and optimized WASM. Comparisons covered surface order, position and normal bits, optional colors, and ordered indices. The retained Split 42 comparison covered 1,058 surfaces, 96,141 output vertices and 39,303 output triangles. Each tree arm also matched 22,320 ordered candidate queries per runtime, including signed zero, exact and one-ULP-separated bounds, finite extremes, NaN, infinity and inverted boxes. A raw-traversal control detected reordered hits. Full mesh controls covered malformed noncandidate holes, interleaved overlapping and duplicate rings, and exact bounds contact. Removing a duplicate or omitting a touching cutter changed the baseline mesh in the corresponding negative control. All arms kept the same ordered `EvenOdd` operand and difference calls.

The repeatable Split 42 gain applies to board-local clipping on this host. The dense-island saving varies across pairs, and the overlap controls are synthetic. Packaged Chrome timing and presentation latency remain unmeasured for these variants.

The external [reproduction bundle](/home/chris/.local/state/boardstudio-audits/pcb-hole-search-dc0029289/hole-search-replay.tar.gz) contains capture inputs, source generators, raw samples, counters, allocator measurements and checksums. Extract it outside the checkout and run `bash reproduce.sh /path/to/BoardStudio`. It uses the [existing containment replay](pcb-containment-replay/run.py), the pinned renderer and the blocking FD 9 lock for offline builds. The [summary log](/home/chris/.local/state/boardstudio-audits/pcb-hole-search-dc0029289/summary.log) has paired ranges and measurements for every control.
