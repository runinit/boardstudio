# Access opening resolution on complex boards

Ortho96 spends most of its accepted access-height resolve proposing closure screws. A bounded exact-input memo for that search is a material native win. Bridge40's monolithic tray already bypasses the search. The trial leaves the accepted snapshot, CAD admission, and 40 ms automatic generation debounce on their existing paths.

## Attribution

The implementation-plan base is `a08fac8c5`. Production source is `1a0d676a4`. The native replay unpacks the real archives, opens through the application session, commits each typed edit and settles the save, then runs the host's accepted resolver and CAD capture. Stage timers bracket successive resolver operations on logical CPU 4. They measure native elapsed time with optimized code. The packaged trace separately measures browser main-thread CPU and presentation. The earlier `aa3e794` browser observations included the reverted control cache and are historical context.

| Native stage, median ms | Ortho96 height | Ortho96 wall | Bridge40 height | Bridge40 wall |
| --- | ---: | ---: | ---: | ---: |
| Effective config | 0.021 | 0.021 | 0.009 | 0.009 |
| Outline and base validation | 0.009 | 0.033 | 0.005 | 0.027 |
| Part placement and keepout collection | 0.508 | 0.502 | 0.131 | 0.135 |
| Closure and suspension seeding | **8.069** | **8.211** | <0.001 | <0.001 |
| Datums and clearances, excluding seeding and foam | 0.019 | 0.020 | 0.053 | 0.054 |
| Foam contours | 0.006 | 0.164 | 0.003 | 0.003 |
| Architecture compilation | 0.120 | 0.172 | 0.037 | 0.039 |
| Joints, ports and surface features | 0.020 | 0.021 | 0.013 | 0.013 |
| CAD preparation | 0.185 | 0.193 | 0.164 | 0.166 |
| DFM, gasket motion and module checks | 0.324 | 0.334 | 0.128 | 0.129 |
| Plate process and contact checks | 0.354 | 0.357 | 0.119 | 0.120 |
| Descriptors, specifications and PCB requirements | 0.001 | 0.002 | 0.034 | 0.035 |
| Final plate contours and interference | 0.005 | 0.005 | 0.050 | 0.051 |
| Host work and unmarked remainder | 0.189 | 0.201 | 0.157 | 0.162 |
| **Accepted host resolve** | **9.829** | **10.233** | **0.912** | **0.952** |

Ortho96 has 12 PCB rings and 108 nominal plate rings. Bridge40 has 3 and 48. The generic plate check visits 5,778 and 1,128 ring pairs respectively before geometric rejection. Both prepare four case bodies. Ortho96's height edit changes only the middle layer and Bridge40's changes only the bottom. The closure seeder still proposes eight positions on Ortho96 even though the fixture explicitly supplies an empty installed bolt pattern. In one pass it visits 17,066 grid points, of which 9,555 are inside the plate material, 2,104 survive the keepout scan and 688 survive the edge and PCB checks. It checks clearance against up to 386 keepouts per point. Wall edits change the stock and visit 17,066–17,227 positions. Bridge40 makes zero closure proposal passes. [Seeding](../../../core/crates/mechanical/src/mechanical/stages.rs#L151) · [Search and scoring](../../../core/crates/mechanical/src/mechanical/placement.rs#L259)

## Exact reuse trial

The scratch trial retains the last ordered proposal for the `closures` call. It keys on bitwise ordered PCB and material contours, the derived clearance and process inputs, and the proposal height. It includes the bounds and exact circle or polygon geometry of keepouts that intersect the search's occupied Z span. The full-height search uses each entry's Z interval only for that inclusion predicate, with the existing tolerance. A height edit that preserves membership leaves the XY scan and ranking inputs identical. A moved vertex, stock outline change, or change to participating keepout geometry misses. The key retains no document or prepared geometry. Assembly compilation, validation, diagnostics and prepared-output materialization still run on each accepted revision. [Keepout predicate](../../../core/crates/mechanical/src/mechanical/keepouts.rs#L360) · [Closure entry point](../../../core/crates/mechanical/src/mechanical/placement.rs#L488)

| Native accepted resolve | Full median ms | Trial median ms | Paired saving ms [range] |
| --- | ---: | ---: | ---: |
| Ortho96 height | 9.829 | 1.762 | **8.056** [7.951, 9.635] |
| Ortho96 wall | 10.233 | 10.239 | −0.003 [−1.570, 4.785] |
| Bridge40 height | 0.912 | 0.906 | 0.000 [−0.442, 0.196] |
| Bridge40 wall | 0.952 | 0.946 | 0.000 [−1.808, 0.216] |

Each cell pairs 48 changed revisions by value and process pair, with six fresh-process pairs in alternating arm order and initial open excluded. A positive paired saving favors the trial. Every Ortho96 height edit hit and every wall edit missed. Ortho96's median seeding cost fell to 0.026 ms on hits, and grew from 8.211 to 8.243 ms on wall misses. The separate host CAD capture, which materializes the prepared output after resolve, took 0.012–0.014 ms across the four controls. Native height commit medians were 1.43 ms on Ortho96 and 0.57 ms on Bridge40 in both arms. [Native timings and stage counts](/home/chris/.local/state/boardstudio-audits/access-opening-a08fac8/paired-native-summary.log)

Six further paired sequences per board produced 72 byte-identical serialized snapshots across arms. The sequences include open, height, wall, moving the first opening vertex by 0.5 mm, an accepted edit that blocks CAD, and Undo. The comparison covers the accepted document, ordered scene and mechanical findings, complete assembly and ordered prepared output or host blocked message. Ortho96's shorter middle layer blocked on PCB occupancy while the closure key still hit. Bridge40's increased clearance blocked on foam and mount overlap. Undo restored the moved state on both boards, with the revision advanced. The Ortho96 moved footprint missed with a paired saving of 0.061 ms [−0.224, 0.254].

The observed Ortho96 key was 58,264 bytes for 7,283 words, plus eight ordered mount records and IDs, for roughly 57.7 KiB of retained native payload. Constructing a second key adds another 56.9 KiB transiently. The scratch cap is 128 KiB for one key, and Bridge40 never allocates one. Median process peak RSS varied from −58 KiB on the Ortho96 opening comparison to +266 KiB on wall. These process measurements include allocator behavior and other retained state. The prototype retains one pure result per thread, including across projects. A production port would need to settle its ownership and eviction policy.

## Packaged presentation

The full arm used the preserved `1a0d676a4` release. The trial was separately release-packaged from the same pin with the memo enabled. The CAD, worker and renderer provider trees and Tailwind output matched byte-for-byte. The trial page WASM was 2,263 bytes larger. The browser imported both archives and alternated ordinary inspector wall and height edits with the active `fast-2.5d` CAD preview. Two new browser runs per arm and board produced eight paired edits per setting, with arm order reversed for the second run.

| Browser workload | Settings task CPU saving, ms | CAD post saving, ms | First fresh presentation saving, ms [range] | Earlier presentations |
| --- | ---: | ---: | ---: | ---: |
| Ortho96 height | **20.09** | **15.55** | **15.94** [−16.59, 31.71] | 6 of 8 |
| Ortho96 wall | −0.21 | 1.30 | 0.64 [−7.19, 15.73] | 4 of 8 |
| Bridge40 height | 0.13 | 0.23 | 0.08 [−15.43, 8.41] | 4 of 8 |
| Bridge40 wall | 0.00 | 2.16 | −0.83 [−4.89, 26.50] | 4 of 8 |

Savings are medians of paired differences. The settings timer CPU is the CDP thread duration of the zero-delay settings task around resolution. For presentation, the runner matches each accepted revision to the CAD reply and renderer patch, then correlates the resulting draw with Chrome's compositor feedback. All 32 pairs matched saved documents, worker batch sizes, mesh body IDs and buffer lengths. The observed CAD debounce medians were 40.11–40.14 ms. Ortho96's settings task was faster in all eight height pairs. Presentation varied with the browser pipeline, and wall and Bridge40 provided no consistent presentation gain. The memo pays on Ortho96 when closure search inputs repeat. This run covers two boards and reports browser mesh metadata alongside native exact geometry parity. [Browser timings](/home/chris/.local/state/boardstudio-audits/access-opening-a08fac8/paired-browser-summary.log) · [Package comparison](/home/chris/.local/state/boardstudio-audits/access-opening-a08fac8/package-parity.log)

Only this report is committed. The trial source, fixtures, replays, package output and raw traces are in the external audit directory. [Audit files](/home/chris/.local/state/boardstudio-audits/access-opening-a08fac8)
