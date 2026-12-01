# Ordered gasket motion cuts on accepted Case edits

The replay pins BoardStudio at `ffd5d8b5045dfbdf461dfa0d14fe66825cc58645`, with production offset pair pruning enabled in both arms. The Split 42 motion checker submits the same ordered subject and cutter operands across several adjacent bottom-case height bands. A scratch trial reuses the exact results of a verified cutter prefix within one body check. [Sequential cut fold](../../../core/crates/mechanical/src/mechanical/gasket/internal/motion.rs#L785) · [Case motion check](../../../core/crates/mechanical/src/mechanical/gasket/internal/motion.rs#L1193)

The trial removed 52 of 196 differences and cut 29% of submitted vertices on Split 42. It saved 6.49 ms on wall and 5.99 ms on clearance at the paired median of the optimized WASM accepted transaction. The ordered geometry and capture controls passed. Advance the body-local prefix approach to production review and packaged validation.

## Geometry submitted to the clipper

The retained offset replay supplied the accepted-edit driver, allocation meter, export checks, and fixtures. The earlier mechanical replay supplied resolver and motion attribution. On the integrated source, the counts below are medians across four changed values for each edit. The vertex counts include both operands at each difference, including intermediate profiles resubmitted at the next step. The attribution pass uses an ordered digest of ring lengths and coordinate bits to identify repeated operands. The trial compares the actual coordinate bits.

| Split 42 edit | Cut batches | Stock differences | Repeated operand pairs | Adjacent shared-prefix differences | Strictly disjoint cutters | Trial differences | Stock / trial submitted vertices |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Wall | 11 | 196 | 67 | 53 | 4 | 144 | 131,157 / 93,099 |
| Clearance | 11 | 196 | 67 | 53 | 4 | 144 | 128,388 / 91,370 |

The first wall edit shows where the reuse occurs. The two evaluations at −3.30 to −1.85 mm use the ordinary material and then a different subject with permitted hard stops removed for the PCB-reference check. The latter matches the starting subject of the next three bands. In the last band, an additional pair of port cuts enters after the first 12 cutters. The numbers below follow evaluation order. [Hard-stop filter](../../../core/crates/mechanical/src/mechanical/gasket/internal/motion.rs#L1322)

| Body and Z band, mm | Subject rings / vertices before cuts | Stock differences | Prefix shared with prior batch | Strictly disjoint cutters |
| --- | ---: | ---: | ---: | ---: |
| Bottom −4.30 to −3.30 | 19 / 698 | 12 | 0 | 0 |
| Bottom −3.30 to −1.85 | 12 / 666 | 20 | 0 | 0 |
| Bottom −3.30 to −1.85, filtered | 4 / 474 | 20 | 0 | 0 |
| Bottom −1.85 to 0.50 | 4 / 474 | 20 | 20 | 0 |
| Bottom 0.50 to 0.70 | 4 / 474 | 32 | 20 | 0 |
| Bottom 0.70 to 1.70 | 4 / 474 | 34 | 12 | 0 |
| Top 0.90 to 1.15 | 12 / 48 | 26 | 0 | 2 |
| Top 1.15 to 1.70 | 12 / 48 | 14 | 1 | 2 |
| Top 1.70 to 4.40 | 4 / 460 | 14 | 0 | 0 |
| Top 4.40 to 5.10 | 4 / 460 | 2 | 0 | 0 |
| Top 5.10 to 6.75 | 4 / 460 | 2 | 0 | 0 |

All four strictly disjoint submissions were in the top case. The test required the cutter AABB to be strictly disjoint from every current subject ring AABB. Several top-case operands recur after divergent cutter sequences, including 14 in the second band and one in the final cut band. The previous-batch prefix accounts for the 52 bottom-case differences the trial removes. It leaves the small-subject top-case prefix and the rejoined sequences in the sequential fold.

## Scratch trial

The previous eligible cut batch keeps its ordered initial paths and cutters, plus checkpoints after every fourth difference and at the end, up to eight checkpoints. The trial admits batches with at least four cutters, 256–2,048 subject points including ring allowances, and at most 2,048 cutter points including ring allowances. It resumes the deepest checkpoint within the exactly matched prefix. The rest of the cutters execute through the same `OutlineClipper` in the original order. The geometry comparison includes ring count, ring boundaries, vertex order, and every `f64` bit. The memo lives on the stack of one stationary body check and is dropped before checking the next body. The ordinary and permitted-stop calls can share a checkpoint only when their actual geometry agrees. Z filtering, collision candidate order, sculpting, and the exact footprint recheck still run at their original call sites. [Per-operation float adapter](../../../core/crates/kernel/src/geometry.rs#L173)

The focused negative controls use a toothed concave stock shape, a disconnected island, and a protected hole. Subtracting a known disjoint cutter changes the emitted order while preserving the same ring cycles up to rotation and reversal. Two stacked overlapping cutters in a single even-odd difference restore the overlap in the stock. The sequential result clears it. The positive control changes an overlapping cutter after a shared prefix, checks exact result bits against the sequential fold, and probes both the protected hole and the separate island.

## Paired accepted edits

Each runtime uses one release binary for both arms. Four blocks alternate arm order and start a fresh process for each arm. Each block uses two series of four wall and four clearance values after opening the fixture. Native measures per-thread CPU and WASM measures synchronous elapsed time in Node 26.13.1 after wasm-bindgen 0.2.129 and Binaryen 117 `-O3`. Both run on logical CPU 4. The cuts interval includes checkpoint lookup, copying and the remaining differences. The first host resolve measures the accepted snapshot. The transaction sums preflight and commit, first resolve, and first CAD capture. UI scheduling, worker dispatch, and edit-to-paint are outside these intervals.

| Runtime and Split 42 edit | Stock / trial cuts median, ms | Paired cuts change, ms | Paired resolve change, ms | Paired transaction change, ms | Faster transactions |
| --- | ---: | ---: | ---: | ---: | ---: |
| Native wall | 13.784 / 9.878 | −3.911 | −4.387 | −4.390 | 32 / 32 |
| Native clearance | 13.431 / 9.658 | −3.791 | −4.007 | −4.075 | 32 / 32 |
| Optimized WASM wall | 22.387 / 15.888 | −6.378 | −6.566 | −6.485 | 26 / 32 |
| Optimized WASM clearance | 18.538 / 13.363 | −5.297 | −5.346 | −5.989 | 32 / 32 |

All 32 cuts pairs improved in each row. Optimized WASM wall transaction pairs ranged from −134.353 to +24.214 ms, and clearance from −73.396 to −0.888 ms. Other local compilation was active during the run. The warm wall resolver stock and trial medians were 159.497 and 159.976 ms. The same-value paired median was −6.566 ms. Keep the full spread when interpreting the user-visible gain.

Macro 12 and Studio 60 Sandwich made zero motion cut batches. The paired resolver changes on Macro 12 stayed within ±0.002 ms natively and ±0.006 ms in WASM. On Studio 60 Sandwich the native medians changed by −0.051 ms on wall and −0.042 ms on clearance, compared with +0.037 ms and +0.076 ms in WASM. Split 42 supplies the dense gasket timing evidence.

### Allocations

The separate allocator pass recorded eight pairs per changed edit type. The trial reduced median Split 42 wall requests by 2,082 and clearance requests by 2,077 in each runtime. Requested bytes fell by 3.20 MB on wall and 3.14 MB on clearance in native, and by 2.83 MB and 2.77 MB in WASM. Whole-resolver transient peak bytes matched in every dense edit pair. Net live bytes matched in all 320 measured intervals per runtime. Peak is allocated heap during the resolver interval. The meter does not isolate the checkpoints' local high-water mark or track process RSS or WASM linear-memory pages.

## Accepted snapshots and fabrication

Each runtime matched all 31 ordered accepted documents and scenes, mechanical assemblies and findings, configurations, and prepared CAD results. The checks include the accepted Split 42 tab move, the blocked 18 mm clearance edit, the blocked tight-slot variant, the Studio 60 Sandwich stack, and Macro 12. The arms produced 28 eligible captures and the same three blocked results. Each changed command advanced the accepted revision and each dimension edit returned the submitted dimension bits. The repeat read returned the same assembly instance. The replay compares the prepared snapshot identity and full CAD request bytes. Stock also matches the retained production-offset arm across the same snapshots and plate exports. [Host resolution](../../../web/crates/host/src/captured_case.rs#L139) · [Capture readiness](../../../web/crates/host/src/captured_case.rs#L485)

Each runtime matched 216 band profiles as arrays of exact coordinate bits, including the permitted-stop recalculation. The focused motion controls exercise the reported collision and 0.100 mm downward-travel deficit on a finalized daughterboard boss, the allowed and blocked travel around a fixed floor, and the permitted PCB hard stop at its nominal height and 0.01 mm too high. The KiCad plate export matched on 18 successful exports and 13 Split 42 multi-perimeter rejections per runtime.

The pinned CAD provider independently consumed stock and trial requests. For each runtime it matched 46 ordered preview meshes, three STEP assemblies, and 14 verified STL body exports, including the verification reports. The prototype and instrumentation live outside the checkout. The coordinator owns full gates and packaged edits.

## Reproduction

The [replay archive](/home/chris/.local/state/boardstudio-audits/integrated-motion.43a2BI/integrated-motion-replay.tar.gz) contains the prototype, source reconstruction scripts, raw samples, and parity, timing, allocation, and provider summaries. Extract it outside the repository. `prepare.sh` recreates the pinned source and reapplies the scratch code. `build.sh` uses blocking FD 9, the shallow temp root, and the locked offline dependency graph. The `stock` label selects the output directory for the single binary containing both arms. Set `AUDIT_CPU` if logical CPU 4 is unavailable. The provider path is the release `boardstudio_cad_wasm.js` with its WASM alongside.

```bash
./prepare.sh /absolute/path/to/BoardStudio
./build.sh stock
./measure.sh
python3 verify-retained.py /absolute/path/to/integrated-pair-pruning.RR49MT
./verify-provider.sh /absolute/path/to/boardstudio_cad_wasm.js
```

## Production verification

The integrated change at `1a0d676a4` keeps checkpoints inside a single stationary body. A hit requires identical coordinate bits in the starting profile and in each cutter through the saved checkpoint, including ring and vertex order. After the first mismatch the clipper applies the remaining cuts in order. The no-cut controls allocated zero checkpoints. The largest observed checkpoint payload was 95.4 KiB in WASM, and the cache was released when traversal left the body.

| Gasket workload | Polygon differences skipped | Accepted wall edit, WASM paired median saving | Accepted clearance edit, WASM paired median saving |
| --- | ---: | ---: | ---: |
| Split 42 | 52 of 196 | 7.18 ms | 6.24 ms |
| Split 42 with deeper stack and moved stops | 52 of 184 | 8.39 ms | 6.46 ms |
| Studio 60 Floating-PCB Gasket | 20 of 70 | 4.71 ms | 2.37 ms |

Each timing cell used 32 pairs. Native and optimized WASM each matched 486 ordered band profiles and 49 accepted snapshots. Per runtime, the CAD provider matched 114 ordered previews, seven STEP assemblies and 34 verified STL exports. Local compilation overlapped the native timing samples. The integrated repository check passed, including 2,216 native tests and the browser suite. [Replay and controls](/home/chris/.local/state/boardstudio-audits/production-motion.I5mBxB/README.md)

### Packaged edits

Chrome on the Radeon 780M applied a 0.10 mm edit through the Case inspector in a fresh browser per run. Stock was the rebuilt release at `b371dd0eb` and the candidate was `1a0d676a4`. Each pair used the same fixture, starting value and edit. Run order alternated between pairs. Studio 60 used the revision-zero Floating-PCB Gasket document from the native replay, imported through the library. The endpoint was the compositor presentation after the accepted mesh patch. Savings are medians of within-pair differences.

| Board and edit | Pairs | Median stock → candidate presentation | Paired saving [range], ms | Candidate earlier |
| --- | ---: | ---: | ---: | ---: |
| Split 42 wall | 4 | 340.7 → 330.5 ms | 12.8 [4.6, 29.4] | 4/4 |
| Split 42 clearance | 4 | 428.4 → 413.0 ms | 26.3 [1.1, 33.0] | 4/4 |
| Studio 60 gasket wall | 4 | 215.0 → 215.1 ms | −0.1 [−3.8, 7.8] | 2/4 |
| Studio 60 gasket clearance | 4 | 229.0 → 234.0 ms | −3.9 [−5.7, 5.3] | 1/4 |
| Macro 12 wall, no eligible cuts | 2 | 129.8 → 123.8 ms | 6.0 [5.6, 6.4] | 2/2 |

The Split 42 main thread also spent less CPU through the first CAD request in every pair, with median savings of 13.6 ms for wall and 15.1 ms for clearance. The smaller Studio 60 reduction in clipping work did not consistently advance presentation. The two Macro 12 runs illustrate timing variation where the checkpoint path does no work.

All 18 pairs matched the saved edit, ordered CAD requests, reply metadata and returned mesh buffer digests. Each run posted one CAD job for the accepted revision. The evidence includes both packages, the Studio 60 import, the harness and the raw browser traces. [Packaged replay](/home/chris/.local/state/boardstudio-audits/motion-packaged.kLZskT/run-pairs.sh) · [Paired measurements](/home/chris/.t3/worktrees/ts-boardstudio2/feat-case-mounting-arch-9f77cbc6f0fdc1ab/.evidence/motion-integrated-summary.log)
