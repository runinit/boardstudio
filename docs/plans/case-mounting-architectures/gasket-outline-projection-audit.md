# Gasket outline projection audit

Audited `db767ec76`, following the [mechanical performance audit](complex-board-mechanical-audit.md) and the [first-preview preparation audit](complex-board-preparation-and-plate-audit.md). The Case resolver rebuilds geometry after the accepted scene has already composed the board. The candidate is the board composition's **finished pre-tab** contours, fabricated contours, mounting-tab result and failure reason. Reuse depends on the accepted geometry and the effective mechanical scope. The existing gasket memo has no reachable hits.

## What the memo keys and what the resolver reads

- `outline_cache_lookup` and `outline_cache_store` each declare a different function-local `thread_local!` static. Calls still format the key, hash it, compose the geometry and copy the result into a four-entry queue. Lookup reads a different, empty queue. The exact-key comment describes collision handling, which cannot compensate for an omitted dependency. The string includes the whole `hardware` record, so an instance-level wall or clearance edit can change the key through its embedded mechanical configuration. [Key, lookup and store](../../../core/crates/mechanical/src/mechanical/outline_prep.rs#L38)
- Board composition starts with the selected owner's feature recipe, finishing settings and region policy. An active linked version rebinds the recipe to current parts. On failure, the scene displays the linked fallback and emits a located problem, while the direct gasket resolver returns the original error. A protected generated outline can also be serving a last-valid recipe. Fixed owners use their stored perimeter, but the PCB feature step still resolves tab contacts against it and can cut flex slots. [Recipe and region selection](../../../core/crates/kernel/src/outline_versions.rs#L141) · [Linked recovery and PCB composition](../../../core/crates/kernel/src/geometry.rs#L597)
- Envelopes read the contributing parts and courtyards by ID, evaluate part poses and sides, and can split their inputs on a native same-board mirror axis. Authored bridge and gap controls, and anchored rectangles and polygons, resolve named parts in the document. Membership in the selected board is an insufficient bound for those lookups. An independent part can derive its pose from a matrix cell through `Part.anchor`; a matrix's evaluated frame can itself be anchored and inherit rotations or offsets. Core settles matrix and constraint dependents before publication. A constraint can move a driven part when the command names only its source. The solver writes the driven pose during acceptance. Anchor evaluation also consults constraint ownership, which takes precedence over the anchor, and reads the live matrix and Follow settings when the anchor owns placement. The memo includes layouts and some raw part fields, yet omits part anchors, matrices and constraints. [Feature placement](../../../core/crates/kernel/src/geometry.rs#L330) · [Control lookup](../../../core/crates/kernel/src/outline_controls.rs#L26) · [Evaluated poses](../../../core/crates/kernel/src/matrix/layout/adoption.rs#L318) · [Anchor ownership](../../../core/crates/kernel/src/matrix/part_anchors.rs#L112) · [Core settlement](../../../core/crates/engine/src/dispatch.rs#L1366)
- PCB tabs use board membership, resolved definition and generator parameters, visual-only status, evaluated pose and side. The composer assigns tabs to their base region in order, checks root relief, and cuts the selected board's flex slots after tab union. A fixed outline can already enclose contact pads. Mechanical still tests those pads against the pre-tab geometry and derives a separate part-envelope plate source when it detects authored tabs or identical fabricated and base rings with PCB features. Keep that decision and its error behavior at the consumer. [Tab and slot composition](../../../core/crates/kernel/src/outline/pcb_features.rs#L248) · [Gasket admission and fallback](../../../core/crates/mechanical/src/mechanical/outline_prep.rs#L199)
- Host passes the settled document and accepted contours through `effective_document_with_contours`. Non-flipped effective documents retain same-board pairs and drop second-board pair records after materialization. Flipped effective documents mirror evaluated target-board parts, strip their anchors, rewrite sides and clear mirror pairs. Gasket resolution then reflects those parts back for the canonical outline recipe, and reflects the resulting rings for Case. This round trip can change feature inputs even if the handed-off fabricated rings looked identical. In particular, the accepted composition can expect two regions because of a same-board pair that the flipped recomputation no longer sees. Flipped physical scope requires an equivalence check on the actual post-projection inputs or the direct fallback. [Effective document and reflection](../../../core/crates/mechanical/src/mechanical/inputs.rs#L436) · [Scope projection](../../../core/crates/mechanical/src/mechanical/inputs.rs#L741)

The public `BoardOutlineScene.source_contours` come from **before outline finishing**. The pre-tab base comes from the finished perimeter immediately before the PCB features replace it. The accepted scene currently exposes source and fabricated contours but discards the pre-tab base, the tab contacts and the direct-resolution status. Recover the exact artifact at composition, before its fields are moved into scene output. A scene's retained fallback or generic readiness flag cannot supply the ordered direct error. The direct resolver also assembles its feature lookup for the selected board, whereas project composition uses a project-wide lookup. A duplicate or colliding feature ID and a retained recovery recipe require provenance checks before sharing these projections. [Source versus finish](../../../core/crates/kernel/src/geometry.rs#L1084) · [Per-board direct projection](../../../core/crates/kernel/src/geometry.rs#L737) · [Scene projection](../../../core/crates/kernel/src/geometry.rs#L1233)

## Candidate and acceptance boundary

Pass the existing composition result forward within the same accepted snapshot. A narrow first slice is the non-flipped PCB-feature or PCB-carrier Case path where board selection and feature ownership are identical and project and direct feature lookup have established the same provenance. Keep the mechanical admission and finalization logic in place. Use the direct path when the artifact is missing or the effective document changes the relevant inputs. Check live clearance separately because it also invokes the gasket outline helper. Removing the dead memo avoids its key and retention costs on the direct path. Making its two queues share storage would need a new dependency proof and would cache a second copy of geometry the accepted projection already has. [Case diagnostic order](../../../core/crates/mechanical/src/mechanical.rs#L689) · [Live clearance consumer](../../../core/crates/mechanical/src/mechanical/live_interference/snapshot.rs#L28)

## First-preview CAD retention

Host finalization carries successful prepared CAD before a caller asks for a full preview. The same resolved assembly can satisfy an inspector read. Blocked generation drops the preparation. A full request promotes the carried artifact after validating identity, assembly and readiness, and subset export looks for the promoted state. The cache bounds entries at four, prunes entries with dead document identity on insertion, evicts FIFO, and clears on project change. A same-location workspace revisit can keep it warm. An ordinary token change misses the previous entry and can still leave it resident until insertion or clear. [Resolution and retention](../../../web/crates/host/src/captured_case.rs#L85) · [Promotion and export](../../../web/crates/host/src/captured_case.rs#L409) · [Runtime invalidation](../../../web/crates/runtime/src/runtime/state.rs#L491)

## Native differential

The probe captures the ordered composition result where the real Core board scene publishes it, then reads the same accepted snapshot through the host. The three arms use the existing cache path, force direct recomputation without the memo, or supply the captured artifact and keep the original mechanical checks. The first arm rotates by command. Each read clears the host's snapshot caches. Thread-local caches below the host can still warm within a command. The kernel probes time Linux thread CPU. The capture clone during publication and the test-side handoff are outside the reported resolver spans. Reading the artifact inside the consumer includes cloning its ordered data. No production cache or serialization interface was changed.

The 13 series cover 101 measured accepted edits and 26 warm-ups, each through three host arms. Each arm reads the same complete accepted scene and document. The probe compares the ordered serialization of the full `MechanicalAssembly`, effective configuration, and the full preview capture including identity, prepared bodies and returned assembly. When generation is blocked, it compares the returned error. The chosen candidate path deliberately falls back to direct recomputation in all flipped series. Full capture and wire comparisons are outside the timed host resolve. Commit time in the raw log includes capture instrumentation and is shared across arms.

The large fixture has 96 projected parts, eight tabs and two outer rings with 1,347 vertices before the edit series. The tab-move series ends with 1,326 vertices. Sparse controls include an unmirrored 12-part board with one 28-vertex perimeter, the same fixture with a flex slot, fixed and linked owners, and a second-board pair with 28 projected parts and 50 vertices on the tested flipped board at open. The constraint control adds two parts and drives one from the other. Some slot, tab-edit and flipped reads return blocked preview output, which the comparison retained.

| Accepted edit | n | Current / forced / carry host CPU (ms) | Current direct projection calls / CPU (ms) | Carry direct calls |
| --- | ---: | ---: | ---: | ---: |
| Split 42 wall | 9 | 49.218 / 48.397 / 34.761 | 1 / 13.806 | 0 |
| Split 42 clearance | 9 | 48.155 / 48.561 / 34.434 | 1 / 13.824 | 0 |
| Split 42 tab move | 9 | 40.563 / 40.452 / 26.618 | 1 / 13.816 | 0 |
| Macro 12 plain wall | 9 | 0.163 / 0.138 / 0.138 | 0 / — | 0 |
| Macro 12 slot wall | 9 | 1.871 / 1.852 / 0.227 | 1 / 1.592 | 0 |
| Macro 12 slot clearance | 9 | 1.918 / 1.910 / 0.236 | 1 / 1.627 | 0 |
| Macro 12 slot matrix move | 9 | 1.907 / 1.891 / 0.228 | 1 / 1.627 | 0 |
| Macro 12 slot constraint source move | 5 | 2.580 / 2.498 / 0.335 | 1 / 2.141 | 0 |
| Macro 12 linked slot wall | 3 | 1.891 / 1.894 / 0.226 | 1 / 1.603 | 0 |
| Macro 12 fixed slot wall | 3 | 0.333 / 0.299 / 0.215 | 1 / 0.077 | 0 |
| Rotated flipped instance wall | 9 | 3.218 / 3.155 / 3.142 | 1 / 2.313 | 1 |
| Rotated flipped instance clearance | 9 | 3.220 / 3.148 / 3.147 | 1 / 2.301 | 1 |
| Rotated flipped source anchor move | 9 | 3.780 / 3.703 / 3.673 | 1 / 2.707 | 1 |

All times are medians. The normal path builds, hashes, looks up and stores a key once per resolve, including plain Macro 12 where admission skips direct composition. Key plus hash cost about 0.174 ms on Split 42, 0.018–0.029 ms on Macro 12 and 0.049–0.068 ms on the rotated instance. Split 42 result store and cloning took 0.011–0.012 ms. Carry left one gasket helper call taking 0.009–0.010 ms on the dense series. The most reliable timing comparison is inside the helper. The host medians mix first and repeated arms and the nested spans overlap. For Split 42 wall, clearance and tab moves, the first arm at each revision took 188.87, 207.48 and 165.68 ms for the current path and 174.64, 193.92 and 151.74 ms for carry. There were only three first-arm samples per mode and edit. The experiment measures native thread CPU and includes instrumentation. Browser scheduling, WASM, scene rendering, the worker and end-to-end edit-to-paint are outside this evidence.

### Counterexamples

- Passing the previous accepted artifact changed the complete assembly after a tab move, a matrix move, a move of a constraint source, an anchor edit on the rotated pair and an accepted flex-slot shift. Stable wall and clearance edits retained geometry in the sampled series. The most recent accepted dense tab move in the probe kept the preview blocked, while the stale trial still changed the assembly. Compare assemblies even when the preview outcome is unchanged.
- A current, valid accepted artifact on the flipped same-board fixture changed both the public assembly and the preview outcome compared with direct recomputation. This isolates the physical projection boundary from cross-revision staleness.
- A deliberately filleted sparse board gave different source and finished pre-tab contours. Supplying source contours as the base changed the assembly. The standard sharp-corner demo produced equal contours at those two stages.
- A raw anchored-part change altered the direct gasket contours while keeping the existing full cache key byte-identical. The test changed the anchor offset and held the stored pose fixed. The normal accepted path settles poses first, so this test covers the helper's direct inputs as well as the reason to avoid reviving the old key.

### Inspector-only retained CAD

| Fixture | Prepared bodies | JSON bytes | Live allocated bytes |
| --- | ---: | ---: | ---: |
| Split 42 | 21 | 181,726 | 97,936 |
| Macro 12 | 4 | 9,637 | 7,768 |

Each fixture makes only the host inspector resolution read. The probe removes the unclaimed prepared value from the entry, verifies its final strong owner, and measures the change in live bytes requested from the Rust system allocator around dropping it. The measurement includes the `Rc` allocation and owned buffer capacity, including nested bodies and strings. It excludes allocation metadata, resident memory, the assembly, effective scope caches, thread-local storage and transient peak usage. These are one-artifact measurements for two fixtures. Five additional same-document token identities produced occupancy 1, 2, 3, 4, 4. Weak references confirmed FIFO eviction of the first carried value and removal of the newest on cache clear. No full preview was requested in this test.

## Next change and reproduction

The largest measured saving within this audit comes from moving the accepted board composition into Case on the non-flipped path. Start with generated outlines with proven feature lookup provenance, keep the direct path for flips and unavailable or ambiguous composition, and remove the two unused memo queues. The fixed and linked success controls support widening after validating authored-tab fallback and retained linked errors. The first-preview carry has a bounded, measurable memory cost. Keep its request admission and verify inspector-only residency in a browser workload before changing its retention policy.

The evidence directory is `/home/chris/.local/state/boardstudio-gasket-outline-db767ec76/`. It contains the complete temporary patch, compile and run logs, host/compiler metadata, raw call/time tuples, summary script and tables. The final native binary completed all nine tests. It was linked with the repository's release optimization and LTO settings against libraries built by the targeted Cargo command under the shared FD9 lock. The standalone link retried the probe after a test-only fixture import error in the initial Cargo build. A separate earlier run retained the sharp-corner source-control failure. The duplicate Cargo replay was queued on the shared lock and stopped after the standalone run passed.

Apply the patch in a clean checkout of `db767ec76` and execute the targeted replay.

```bash
set -euo pipefail
audit_dir=/home/chris/.local/state/boardstudio-gasket-outline-db767ec76
git apply "$audit_dir/reproduction.patch.log"
bash "$audit_dir/replay.sh.log"
python3 "$audit_dir/summarize.py.log" "$audit_dir/replay.log"
```

## Production implementation

`50ee584f9` moves the finished pre-tab rings and ordered tabs out of the board
composition and borrows the fabricated rings already present in the accepted
scene. The first composition error travels with the same projection. Case uses
its existing admission, outline fallback and diagnostic order. The projection
requires a generated owner, unambiguous feature lookup, and the original
accepted scene for the selected board. Flips, fixed and linked owners, recovery
snapshots, documents with second-board mirror pairs, and scene captures with
missing or replaced geometry use the direct resolver. Live clearance and the
public direct resolver entry points also use direct geometry.

The carried data is shared across native scene clones and omitted by Serde. The
fabricated perimeter stays in the existing scene field. The dead gasket memo,
including its key construction and retained queue, was removed.

### Native replay against forced direct resolution

The replay compared 79 snapshots from Split 42 and Macro 12 using both the
normal host path and the same document with a wire-round-tripped scene. It
compared the complete ordered assembly and effective configuration, plus the
preview identity, prepared bodies and returned assembly for 26 successful
previews and the exact errors for 53 blocked previews. It covered five opens,
46 accepted edits, 14 Undos and 14 Redos. Matrix, anchor, constraint-source,
tab and slot shifts and the corner fillet were checked to move the projected
geometry. The fillet also changed the finished pre-tab contour relative to its
source. Controls included a malformed slot, fixed and linked owners, a flipped
and upright instance on the same board, and a rotated flipped two-board pair.

Native samples use Linux thread CPU with the repository's test profile, whose
kernel and mechanical crates use `opt-level = 2`. The probe clears host
snapshot caches and alternates the first arm by revision. Geometry and preview
comparisons are outside the timing span. The gasket helper measures the direct
composition saving with less influence from cache warming elsewhere in the
host. The probe's counting allocator adds overhead to both arms.

| Fixture and edit | Snapshots | Host median, current / forced (ms) | Gasket helper median, current / forced (ms) | Direct calls, current / forced |
| --- | ---: | ---: | ---: | ---: |
| Split 42 wall | 9 | 86.489 / 106.480 | 0.0027 / 19.4454 | 0 / 1 |
| Split 42 clearance | 7 | 86.059 / 103.862 | 0.0026 / 19.4776 | 0 / 1 |
| Split 42 tab move | 7 | 84.474 / 106.627 | 0.0026 / 19.5066 | 0 / 1 |
| Macro 12 flex slot wall | 9 | 0.332 / 2.472 | 0.0011 / 2.1035 | 0 / 1 |
| Macro 12 matrix move | 7 | 0.350 / 2.442 | 0.0011 / 2.0975 | 0 / 1 |
| Macro 12 part anchor | 7 | 0.558 / 3.916 | 0.0011 / 3.1541 | 0 / 1 |
| Macro 12 constraint source | 7 | 0.472 / 3.152 | 0.0011 / 2.6548 | 0 / 1 |
| Macro 12 slot shift | 3 | 0.343 / 2.490 | 0.0011 / 2.1112 | 0 / 1 |
| Macro 12 finishing fillet | 3 | 0.645 / 2.779 | 0.0011 / 2.1595 | 0 / 1 |
| Macro 12 invalid slot | 3 | 0.058 / 2.333 | 0.0012 / 2.0918 | 0 / 1 |
| Macro 12 linked outline | 3 | 2.445 / 2.449 | 2.0983 / 2.1020 | 1 / 1 |
| Macro 12 fixed outline | 3 | 0.525 / 0.510 | 0.1793 / 0.1801 | 1 / 1 |
| Rotated flipped instance | 3 | 4.136 / 4.137 | 2.9142 / 2.9201 | 1 / 1 |
| Same-board flipped instance | 4 | 55.371 / 52.063 | 23.4297 / 23.4133 | 1 / 1 |

The two opening size measurements confirmed byte-identical scene JSON after
removing the carried data. The in-process field adds 24 inline bytes per board
outline on this target. The heap measurements count requested bytes freed by
dropping the last owner, including the Arc allocation and owned capacities.

| Fixture | Finished pre-tab vertices | Tabs | Retained heap bytes | Scene JSON bytes | Additional transported bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Split 42 | 251 | 8 | 25,784 | 122,610 | 0 |
| Macro 12 with a flex slot | 28 | 0 | 640 | 16,574 | 0 |

The replay sources, temporary instrumentation patch and raw logs are in
`/home/chris/.local/state/boardstudio-gasket-outline-db767ec76/production-50ee584f9/`.
The targeted checks there cover 14 host capture tests, 14 kernel geometry
tests, 17 engine scene reuse tests and five native boundary tests, including the
golden transport transcript.
From a checkout at `50ee584f9`, run the probe under the shared build lock.

```bash
evidence_dir=/home/chris/.local/state/boardstudio-gasket-outline-db767ec76/production-50ee584f9
bash "$evidence_dir/gasket-native-replay.sh.log" "$evidence_dir"
python3 "$evidence_dir/gasket-native-summary.py.log" "$evidence_dir/gasket-native-replay.log"
```
