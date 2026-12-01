# Remaining mechanical work on accepted Case edits

Defer the envelope-cache change as an edit performance improvement. It eliminates two redundant searches on each changed Split 42 wall edit, but those searches account for a small share of resolution. Fresh frame offsets and the ordered motion cuts dominate Split 42. On Studio 60, closure candidate scanning dominates native CPU and finalization takes a comparable share of optimized WASM time.

## Workload and timing

The replay pins integrated source at `a6945a226a6eb299cb59435c85a511ce5c675c76`. That revision includes the dense-ring offset solver, the foam cache repair, mirrored outline reuse, fabrication erosion reuse, prepared CAD carry, and accepted gasket outline projection. It follows the settings preflight through `evaluate_edit`, passes the same board-targeted `ApplyMechanicalEdit` command and projection template to `CoreEngine::commit_edit`, then resolves the returned accepted document and scene through `resolved_mechanical_cached` and `prepare_captured_case`. It checks that each command advanced the revision and that the effective dimension has the submitted float bits. The repeat read requires pointer identity with the first read. [Case command](../../../web/crates/case/src/mechanical_settings/state.rs#L866) · [Host resolution and capture](../../../web/crates/host/src/captured_case.rs#L139)

Each fixture opens an independent engine before each series. A series makes four changed wall edits and then four changed Case-clearance edits, with distinct values across the three series. Macro 12 and the wired, two-island floating-PCB-gasket Split 42 use the retained demo recipes. The Studio 60 variant adds twelve circular cutouts with 64 points each to the 60-switch board and uses the four-layer framed Sandwich preset with an explicitly empty saved closure pattern. The alternate fixture and the small control use the same accepted-edit and CAD-capture entry points as Split 42.

Both modes use identical instrumentation. Stock executes the released cache key and geometry paths. Both runtimes use the locked dependency graph and repository release profile. Linux x86-64 measures per-thread CPU with `CLOCK_THREAD_CPUTIME_ID` on logical CPU 4 of a Ryzen 9 8945HS. Node executes optimized WASM on the same CPU affinity and measures synchronous elapsed time with `performance.now()`. The nested spans attribute exclusive time by subtracting timed children. They include probe overhead and any uninstrumented callees. Opens are reported separately from changed snapshots, and ready-state measurements keep the shipped caches live. The demo setup itself may warm geometry caches before open. A same-identity host read and capture of carried CAD are verified independently of lower-level operand hits. Geometry processing, engine validation and host preparation are in scope. UI dispatch, timer scheduling, CAD worker meshing, renderer transfer, and edit-to-paint are outside these intervals.

## Measured costs

The table shows medians in milliseconds for 12 changed edits of each type, three runs of four values. Commit includes edit preflight. Resolve measures the first accepted host read and capture measures its first full prepared CAD request.

| Board | Edit | Native commit | Native resolve | Native capture | WASM commit | WASM resolve | WASM capture |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Split 42 | wall | 5.800 | 92.751 | 0.054 | 12.704 | 153.679 | 0.064 |
| Split 42 | clearance | 19.733 | 110.941 | 0.059 | 28.325 | 161.124 | 0.070 |
| Studio 60 Sandwich | wall | 3.245 | 37.686 | 0.020 | 5.222 | 68.765 | 0.025 |
| Studio 60 Sandwich | clearance | 5.701 | 37.088 | 0.021 | 8.761 | 68.390 | 0.030 |
| Macro 12 | wall | 0.124 | 0.269 | 0.009 | 0.186 | 0.563 | 0.009 |
| Macro 12 | clearance | 1.701 | 0.332 | 0.010 | 2.204 | 0.591 | 0.009 |

Changed edits create new host identities and each runs the resolver once. First capture after resolution reused the carried preparation, with zero additional kernel preparations on the eligible rows. The same-snapshot repeat returned the already resolved assembly without invoking the resolver. Split 42 accepted contour composition added no direct outline call in the resolver. Its fresh open ran one fabrication erosion computation across two outer rings, with 30.2 ms native inclusive time. Each changed wall and clearance commit hit that engine record, leaving 2.2 ms of fabrication work. The larger clearance commit retained 17.4 ms exclusive to the engine commit span versus 3.5 ms for wall. That span includes uninstrumented document projection and outline work. The clearance change is classified for closure-hole projection and runs past the wall-only mirror guard. [Edit classification](../../../core/crates/mechanical/src/mechanical/edit/changes.rs#L229) · [Commit path](../../../core/crates/engine/src/dispatch.rs#L477)

### Resolver attribution

Exclusive median milliseconds in the stock resolver. Each row excludes its separately timed children. The count column gives the number of calls per edit.

| Operation | Calls wall / clearance | Native wall | Native clearance | WASM wall | WASM clearance |
| --- | --- | --- | --- | --- | --- |
| Split 42 outward integer offsets | 2 / 9 | 57.313 | 74.908 | 79.189 | 87.516 |
| Split 42 sequential motion cut batches | 11 / 11 | 13.135 | 12.818 | 19.225 | 18.233 |
| Split 42 batched motion intersections | 10 / 10 | 4.026 | 3.546 | 4.666 | 4.149 |
| Split 42 gasket closure planning | 1 / 1 | 1.793 | 1.671 | 7.141 | 6.584 |
| Split 42 support-owner tests | 80 / 80 | 2.405 | 2.442 | 4.721 | 3.891 |
| Split 42 DFM | 1 / 1 | 0.831 | 0.823 | 6.077 | 6.008 |
| Split 42 float offsets | 4 / 4 | 2.290 | 2.265 | 3.041 | 2.794 |
| Studio 60 closure candidate scan | 2 / 2 | 32.564 | 31.820 | 29.222 | 28.006 |
| Studio 60 finalization remainder | 1 / 1 | 3.437 | 3.431 | 31.052 | 31.038 |
| Studio 60 DFM | 1 / 1 | 0.691 | 0.692 | 6.047 | 6.042 |

- **Split 42 frame and gasket offsets.** The frame contributes 53.2 ms native on wall and 52.9 ms on clearance, inclusive of its offset. In optimized WASM it contributes 75.7 ms on wall and 60.4 ms on clearance. It consumes the two accepted exterior rings with 1,347 total vertices and changes radius with each edit. The clearance edits trigger seven more outward calls than the wall edits and only eight of 17 expanded-outline calls hit, versus 15 of 17 for wall. Fresh open made 9–17 outward calls across the three sessions while the lower-level thread-local caches were growing. The pinned solver constructs segments before choosing a strategy for the per-ring intersection graph, then unions the resulting shapes. A new radius can change the number and overlap of constructed segments, so calls on 1,347 points and calls on a small port profile carry quite different costs. [Frame path](../../../core/crates/mechanical/src/mechanical.rs#L91) · [Pinned solver](../../../core/crates/kernel/src/case.rs#L598)
- **Split 42 motion.** Eighteen material evaluations include 11 cut batches. They run 196 ordered differences across roughly 126,000–133,000 submitted subject and cutter vertices per edit. The cost grows with the number of active Z bands and the sum of the intermediate polygon sizes they submit. The ten broad-phase batches process 165 candidate footprints and three ordered rechecks follow. The existing sequential fold preserves its float adapter and grazing-clearance behavior. [Motion cuts](../../../core/crates/mechanical/src/mechanical/gasket/internal/motion.rs#L785) · [Motion check](../../../core/crates/mechanical/src/mechanical/gasket/internal/motion.rs#L1193)
- **Studio 60 closure suggestions.** Two search passes tested 26,726–27,209 positions on wall and 26,887–27,209 on clearance. Only 2–5 and 1–2 candidates, respectively, got through the scan. Scoring took approximately 0.004 ms native. The search enumerates the material bounds on an approximately 1.25 mm grid, capped at 160 intervals per axis, and adds interstice seeds. For each candidate it checks point membership, then keepouts, edge distances and PCB web. Bounds cover one wide exterior and 12 holes. Candidate rejection consumes nearly the full search time. The explicit empty bolt pattern keeps the compiled layers free of automatic bolt holes. The published suggested mounts are part of the ordered assembly. [Closure seeding](../../../core/crates/mechanical/src/mechanical/stages.rs#L151) · [Candidate scan](../../../core/crates/mechanical/src/mechanical/placement.rs#L231)
- **Studio 60 finalization.** The 31.0 ms WASM remainder excludes the separately timed preparation, DFM and PCB requirement stages. It includes the generic mechanical process and contour checks. The nominal plate has 73 rings, including 12 sampled PCB cutouts and 60 switch apertures. The source compares each pair containing a hole. That is 2,628 ring pairs and up to 508,176 edge-pair visits on this captured plate, even though most pairs are disjoint. These are bounds derived from the ordered output and source loops. The timing span covers finalization as a whole after subtracting its timed children. [Process checks](../../../core/crates/mechanical/src/mechanical_checks.rs#L213) · [Ring distance](../../../core/crates/kernel/src/geometry2d.rs#L645)
- **Other work.** Split 42 kernel preparation visits 21 bodies and runs 80 support-to-exterior owner tests. Final plate work took about 0.14 ms native with zero sequential through-cuts. The Studio 60 plate carries 1,033 vertices but runs zero through-cuts in finalization, so this case provides no evidence of cut-heavy plate scaling. Macro 12 resolves in under 0.4 ms native on both edits. [Preparation](../../../core/crates/kernel/src/case.rs#L40) · [Plate finalization](../../../core/crates/mechanical/src/mechanical.rs#L469)

The next Split 42 experiment should isolate the provisional frame offset and its placement consumers. On Sandwich, isolate the closure rejection predicates and the nominal plate process checks. Preserve the finished frame, diagnostic order and ordered mount suggestions when comparing alternatives. Both bottlenecks persist on changed accepted snapshots after valid cache hits elsewhere.

## Envelope search trial

Reuse the existing gasket envelope result when its complete geometry key matches across accepted revisions. The stored result is a scalar offset or a search error. The fingerprint covers ordered rings, hole flags, lengths and float bits, followed by the ordered envelopes with their full coordinates. The only change in the trial is omitting document revision from that key. The search uses the revision solely to call `expanded_outline`, whose calculation and cache ignore it. The current eight-entry LRU and full-key equality protect the same geometry inputs, and assembly, finding and prepared snapshot revisions still come from the current accepted edit. [Required offset](../../../core/crates/mechanical/src/mechanical/gasket/internal/tabs.rs#L114) · [Expanded outline](../../../core/crates/mechanical/src/mechanical.rs#L1037)

The search first screens every component or keycap envelope against the planning rings. Each containment check visits the contour bounds and may scan edges or hit the float-overlay fallback. Outside envelopes add distance bounds and trial expansions until the bracket narrows to 0.001 mm. A shipped `expanded_outline` hit can skip a trial's offset computation while the enclosing envelope search still walks its candidate polygons. The key serialization remains linear in the input coordinate count in both arms. Wall thickness leaves the search operands alone on the test board. Case clearance influences the expanded component envelopes and keycap bounds, so new clearance values can require fresh searches. [Envelope construction](../../../core/crates/mechanical/src/mechanical/gasket/internal/envelope.rs#L142) · [Containment](../../../core/crates/kernel/src/geometry2d.rs#L225)

The paired median saving inside the envelope search was 0.513 ms native and 2.844 ms in WASM on wall. Both exact searches hit on all 12 trial wall edits and both still ran on all changed clearance edits. The number of integer offsets stayed the same. Whole-resolution differences were small relative to the work above and varied across pairs. The table retains the slow WASM wall outlier, which was concentrated in finalization outside the candidate. Stock and trial used separate processes with fixed fixture order, stock first.

| Runtime | Board | Edit | Stock | Trial | Paired median change | Paired range |
| --- | --- | --- | --- | --- | --- | --- |
| Native | Split 42 | wall | 92.751 | 91.381 | -0.467 | -2.414 to +0.840 |
| Native | Split 42 | clearance | 110.941 | 110.513 | -0.029 | -1.523 to +2.181 |
| Native | Studio 60 Sandwich | wall | 37.686 | 37.776 | -0.096 | -1.607 to +0.395 |
| Native | Studio 60 Sandwich | clearance | 37.088 | 36.947 | +0.058 | -1.402 to +1.699 |
| Native | Macro 12 | wall | 0.269 | 0.268 | -0.002 | -0.017 to +0.008 |
| Native | Macro 12 | clearance | 0.332 | 0.336 | -0.001 | -0.007 to +0.012 |
| WASM | Split 42 | wall | 153.679 | 149.181 | -3.463 | -16.885 to +105.213 |
| WASM | Split 42 | clearance | 161.124 | 161.328 | +0.030 | -1.855 to +2.226 |
| WASM | Studio 60 Sandwich | wall | 68.765 | 68.955 | +0.023 | -1.532 to +1.689 |
| WASM | Studio 60 Sandwich | clearance | 68.390 | 69.232 | +0.026 | -3.651 to +1.839 |
| WASM | Macro 12 | wall | 0.563 | 0.551 | -0.002 | -1.014 to +1.009 |
| WASM | Macro 12 | clearance | 0.591 | 0.599 | +0.000 | -0.087 to +0.728 |

The parity replay compared 29 snapshots per runtime, totaling 16,454,290 serialized bytes per arm. It matched complete ordered assemblies, accepted scenes and documents, configurations and findings, full ordered prepared CAD and snapshot identity for successful captures, and the exact blocked result. The three regular fixture series retained preview eligibility and the same preparation call count in both arms.

- A 0.101 mm move of a real Split 42 PCB gasket tab changed the accepted outline from 1,347 to 1,327 vertices. Both searches missed and recomputed. The first open also computed both searches.
- An accepted 18 mm Case-clearance edit on Split 42 reported `mechanical:plate-foam-clearance` in both arms and blocked CAD capture. It exited before the envelope search. Each regular changed clearance value had two search misses even with the same accepted board perimeter. Macro 12 and Studio 60 made zero gasket envelope calls.
- The existing cache has eight entries in both arms. At the end of the first four changed wall edits, stock retained 131,520 bytes native and 131,392 bytes in WASM, including deque storage, reserved key vectors and error payload capacity. The trial still held the two initial keys, at 32,992 and 32,928 bytes respectively. Later distinct clearance values filled both caches to the same measured peak. Every lookup still builds a temporary exact key. Its two hit keys total 19,476 logical bytes on this fixture. These measurements describe cache payload and vector storage without allocator overhead or process RSS.

## Reproduction

The [reproduction archive](/home/chris/.local/state/boardstudio-audits/remaining-mechanical-a6945a226/remaining-mechanical-replay.tar.gz) and [timing summary](/home/chris/.local/state/boardstudio-audits/remaining-mechanical-a6945a226/summary.log) are external to the checkout.

Extract the external reproduction archive outside the checkout and pass an absolute path to the BoardStudio repository. The archive contains the fixture patch, source-only probe, script that generates the scratch modifications, exact serialized outputs, raw samples and summary. The setup script archives the pinned source. The runner acquires a single blocking FD 9 for the release builds and runs the WASM replay under Node after optimization with Binaryen `-O3`. `AUDIT_CPU`, `AUDIT_BINDGEN` and `AUDIT_WASM_OPT` override the local tool and CPU paths. `run.sh` also accepts `native` or `wasm` as its second argument.

```bash
./prepare.sh /absolute/path/to/BoardStudio
./run.sh replay
python3 summarize.py replay
python3 controls.py replay
```
