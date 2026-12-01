# Fabrication validation performance audit

Audited Core at `0cf1fce6146a297bed973703ab0df6a15d47329e` following the [mirrored outline audit](mirrored-commit-outline-audit.md) and [complex-board implementation plan](complex-board-implementation-plan.md). The experiment uses public native `CoreEngine::open` and `CoreEngine::commit_edit` with fresh commit commands. The mirrored outline projection stays on its original path in both variants.

## Where the work runs

1. **Geometry generation.** The native mirrored commit projects the settled draft and produces project contours and outline findings. Scene assembly independently builds active board contours, source contours, connection bridges and corner findings from the accepted resolved document. Fabrication runs after this board geometry is available. Both compositions remain in the probe. [Mirrored dispatch](../../../core/crates/engine/src/dispatch.rs#L461) · [Board-scene projection](../../../core/crates/engine/src/dispatch.rs#L960) · [Validation handoff](../../../core/crates/engine/src/scene_reuse.rs#L11)
2. **Fabrication checks.** `validate` resolves the active settings and expected region count per board. It checks malformed settings, protected gaps, disconnected regions, native support-source errors, support geometry, authored courtyard validity, body and keycap overhang, bridge width and physical necking. It builds native source and local pad/drill inputs once per definition per call, then evaluates poses and transforms paths per owned part. Generated closure clearance cutters follow their existing exemption. [Fabrication validator](../../../core/crates/engine/src/outline_validation.rs#L229) · [Transforms and support paths](../../../core/crates/engine/src/outline_validation.rs#L97)
3. **Findings, markers and readiness.** The validator reports in document order with PCB scope, severity, target IDs and marker contours. The scene adds document and geometry findings and recomputes mechanical pair fit separately. It merges markers, projects project and per-board readiness from active findings, calculates Case readiness and publishes the current revision, transaction and transforms. The selected-board PCB readiness is the export runtime's scene gate for both draft and manufacturing KiCad export. The final KiCad row also depends on wiring and mounting-hole state. [Scene assembly](../../../core/crates/engine/src/dispatch.rs#L976) · [Readiness](../../../core/crates/engine/src/dispatch.rs#L1217) · [Export entry point](../../../web/crates/runtime/src/runtime/exports.rs#L126) · [Export rows](../../../web/crates/workspaces/src/export_workspace.rs#L371)

### Predicates

- `missing` rejects degenerate, nonfinite and near-zero-area inputs, then builds the required path bounds and scans the board edge bounds for contact with the clearance-expanded box. If no edge qualifies, it tests the first path point against every material ring using even–odd ray parity. A boundary case uses an even–odd difference with the full material. For positive PCB edge clearance, the required path first undergoes a fixed-scale miter offset. The predicate sums absolute residual ring areas and compares the result to `0.000_001 mm²`. A failed positive offset yields a missing-support result. The marker uses the original transformed required path. [Support predicate](../../../core/crates/engine/src/outline_validation.rs#L171) · [Clipper and offset](../../../core/crates/kernel/src/geometry.rs#L220)
- An authored courtyard gets a simplicity check once per definition per validation before that part's separate body support test. Body and switch keycap tests use zero clearance. For positive configured minimum width, the validator checks each source bridge with a `0.001 mm` allowance. It also subtracts all holes from each outer ring and erodes the remainder by half the minimum width. If multiple substantial cores remain, it searches adjacent cores for closest vertices to place a connection marker. [Body and keycap](../../../core/crates/engine/src/outline_validation.rs#L425) · [Width checks](../../../core/crates/engine/src/outline_validation.rs#L490)

## Reuse trial

The probe retains a previous entry per resolved board ID within each trial series. The material guard compares the complete ordered ring sequence, hole flags and every coordinate via `f64::to_bits`. A change clears the board's predicate slots. Each encountered support, body or keycap query then compares the entire transformed path and its clearance bits to the previous slot at the same ordinal. Exact matches reuse the `missing` boolean. The ordinal is a lookup hint with a subsequent input comparison. Erosion slots use the outer ring ordinal within the exact same material and compare the minimum width bits. They reuse the ordered erosion output, including an absent output. The clipper derives the integer adapter from each call's complete inputs. Its carried buffers serve only to reuse allocations. [Clipper contract](../../../core/crates/kernel/src/geometry.rs#L173)

The probe rebuilds local inputs, transforms, board-level repair checks and the full reporting and readiness path on every commit. Retaining predicate outputs avoids binding the cache to reference labels, severity rules, affected targets, active-version presentation, mechanical pair findings, or revision. Half-frame evaluation, mirroring, anchor resolution, component side, generated pad/drill dimensions and authored courtyard changes enter through the actual world path at the call site. A material change invalidates a board even if its overall bounds stay the same. Positive PCB clearance participates in the key independently of mechanical Case clearance.

The forced-full engine uses its own independent open and always invokes the original predicates. After every command, the harness compares typed scene and canonical document and their ordered JSON bytes. This covers all findings and their order, scopes, severities, targets and messages, marker geometry and order, published scene geometry, transform data, revisions, transaction and readiness. It explicitly compares the scene-derived KiCad gate for each board. Snapshot, Undo and Redo compare full outputs outside the timed intervals. Actual package generation, renderer work, browser timing and WASM CPU are outside this audit.

## Measurement method

Native Linux x86-64 on an AMD Ryzen 9 8945HS, Rust 1.98.0, using the repository release profile (opt-level 2, fat LTO, one codegen unit). Each series alternates full and trial execution order, discards three initial commands, and measures 20 fresh commands per arm. Coarse and detailed runs reopen fresh engines. `CLOCK_THREAD_CPUTIME_ID` measures the synchronous stages. Detailed timers attribute CPU to individual predicate kinds and report per-command counts and time sums. Coarse timers reduce instrumentation in the inner loops. Child spans overlap their parents and detailed timing includes timer overhead. For 20 measured commands, the probe reports the upper middle value as the median and the 19th ordered value as p95.

## Results

Two minimum-width erosions account for the largest share of Split 42 wall validation. Together they use 30.571 ms median detailed CPU per commit. The combined reuse trial cuts coarse fabrication CPU from 33.480 to 0.168 ms and the public commit from 51.005 to 17.713 ms. The apertures in the Studio 60 control shift the cost to 39 required-region differences. The same reuse trial cuts its wall validation from 3.244 to 0.069 ms. The smaller rotated pair spends a much larger share of its commit in outline generation.

| Fixture | Initial resolved geometry and scope |
| --- | --- |
| Split 42 | Bundled non-reversible generator inputs, 52 canonical and 96 resolved parts, 42 switches in four resolved matrices, eight PCB tab parts. Native same-board mirror, two outer rings, zero holes, 1,347 material edges. |
| Studio 60 with holes | One populated 60-key matrix, authored circular pad and drill plus a rotated oval pad, one excluded free switch, twelve cutouts. One outer ring, twelve holes, 776 material edges. Generated repair disabled for the minimum-width control. |
| Rotated, flipped pair | Macro 12 plus one matrix-anchored and one free part, 14 canonical and 28 resolved parts. Second-board reflection translated by (160, 23) mm and rotated 31°. A flipped local source instance carries one authored closure mount. The two boards have 50 and 49 edges. |

### Commit and scene CPU

Coarse median / p95 in milliseconds. The two geometry columns and presentation report the full arm. Mirrored project outline measures the dispatch branch, and the Studio dash means that branch did not run. Board composition measures scene-local geometry. Presentation starts after validation and includes pair fit, marker assembly, transforms and readiness.

| Fixture and edit | Full commit | Trial commit | Mirrored project outline | Scene board composition | Full validation | Trial validation | Presentation |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Split 42 wall | 51.005 / 51.321 | 17.713 / 19.306 | 14.169 / 14.288 | 1.274 / 1.289 | 33.480 / 33.717 | 0.168 / 0.191 | 0.013 / 0.017 |
| Split 42 Case clearance | 50.986 / 52.279 | 17.768 / 18.158 | 14.189 / 14.888 | 1.273 / 1.289 | 33.386 / 34.737 | 0.170 / 0.201 | 0.013 / 0.020 |
| Split 42 tab move | 49.424 / 49.681 | 49.417 / 50.957 | 14.183 / 14.298 | 1.284 / 1.304 | 33.109 / 33.441 | 33.180 / 33.813 | 0.012 / 0.022 |
| Split 42 PCB edge clearance | 50.727 / 52.558 | 19.117 / 19.416 | 14.226 / 14.457 | 1.278 / 1.307 | 34.431 / 35.378 | 2.793 / 2.848 | 0.016 / 0.029 |
| Studio 60 invalid wall | 4.857 / 4.892 | 1.681 / 1.701 | — | 0.519 / 0.530 | 3.244 / 3.264 | 0.069 / 0.070 | 0.035 / 0.036 |
| Studio 60 excluded-part move | 6.695 / 6.771 | 3.696 / 3.733 | — | 0.516 / 0.518 | 3.318 / 3.357 | 0.336 / 0.352 | 0.036 / 0.036 |
| Studio 60 minimum width | 6.653 / 6.679 | 3.979 / 4.020 | — | 0.516 / 0.526 | 3.245 / 3.258 | 0.576 / 0.589 | 0.036 / 0.037 |
| Rotated pair source wall | 5.476 / 5.542 | 5.293 / 5.321 | 4.873 / 4.919 | 0.028 / 0.030 | 0.224 / 0.226 | 0.036 / 0.039 | 0.024 / 0.025 |
| Rotated pair source Case clearance | 15.469 / 15.688 | 15.330 / 16.375 | 4.880 / 4.945 | 0.028 / 0.030 | 0.234 / 0.244 | 0.045 / 0.057 | 0.024 / 0.025 |
| Rotated pair source anchor offset | 5.448 / 5.514 | 5.453 / 5.526 | 4.855 / 4.927 | 0.027 / 0.029 | 0.220 / 0.225 | 0.229 / 0.236 | 0.023 / 0.024 |

Pair fit took approximately 0.001 ms median in each series. On the Split 42 wall series, the full scene took 34.870 ms median and the trial took 1.555 ms. Loading and saving the trial's material record took 0.003 ms median. The combined validation time includes each transformed-path comparison.

### Predicate counts and costs

Counts are per command in the detailed run. Required-path categories are pad/drill, body and keycap in that order. The trial column counts reused support, body or keycap results and reused erosions. Its remaining queries and erosions use the full predicate.

| Fixture and edit | Material edges | Required paths | Point parity | Boundary differences | Positive offsets | Erosions | Trial path / erosion hits |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Split 42 wall or Case clearance | 1,347 | 692 / 88 / 42 | 816 | 6 | 0 | 2 | 822 / 2 |
| Split 42 tab move | 1,313–1,334 | 692 / 88 / 42 | 816 | 6 | 0 | 2 | 0 / 0 |
| Split 42 PCB edge clearance | 1,347 | 692 / 88 / 42 | 808 | 14 | 10 | 2 | 130 / 2 |
| Studio 60 invalid wall | 776 | 183 / 61 / 61 | 266 | 39 | 0 | 1 | 305 / 1 |
| Studio 60 excluded-part move | 776 | 183 / 61 / 61 | 265–266 | 39–40 | 0 | 1 | 300 / 1 |
| Studio 60 minimum width | 776 | 183 / 61 / 61 | 266 | 39 | 0 | 1 | 305 / 0 |
| Rotated pair wall | 99 | 0 / 28 / 28 | 28 | 28 | 0 | 2 | 56 / 2 |
| Rotated pair Case clearance | 99 | 2 / 29 / 28 | 31 | 28 | 0 | 2 | 59 / 2 |
| Rotated pair anchor offset | 91–99 | 0 / 28 / 28 | 28 | 28 | 0 | 2 | 0 / 0 |

Selected detailed costs use minimum / median / p95 CPU milliseconds for the sum of calls in one command. The raw log captures the same distribution for the other predicates and edits.

| Full-path operation | Split 42 wall | Split 42 PCB edge clearance | Studio 60 invalid wall | Rotated pair wall |
| --- | ---: | ---: | ---: | ---: |
| Finite/area screening | 0.506 / 0.507 / 0.510 | 0.507 / 0.508 / 0.510 | 0.187 / 0.187 / 0.189 | 0.032 / 0.032 / 0.032 |
| Box construction and edge scan | 1.073 / 1.075 / 1.078 | 1.072 / 1.076 / 1.080 | 0.301 / 0.302 / 0.304 | 0.034 / 0.035 / 0.035 |
| Point parity | 1.554 / 1.558 / 1.563 | 1.539 / 1.543 / 1.549 | 0.355 / 0.357 / 0.359 | 0.018 / 0.018 / 0.018 |
| Positive pad/drill clearance offset | — | 0.307 / 0.316 / 0.323 | — | — |
| Boundary differences | 0.407 / 0.414 / 0.419 | 1.041 / 1.050 / 1.070 | 2.331 / 2.350 / 2.371 | 0.108 / 0.108 / 0.112 |
| Hole subtraction before erosion | 0.116 / 0.118 / 0.121 | 0.118 / 0.120 / 0.128 | 0.068 / 0.069 / 0.071 | 0.012 / 0.012 / 0.013 |
| Minimum-width erosion | 30.463 / 30.571 / 31.051 | 30.839 / 31.010 / 31.864 | 0.436 / 0.443 / 0.457 | 0.085 / 0.086 / 0.089 |

Split 42 wall validation built local support paths in 0.049 ms median, transformed 692 required pad/drill paths in 0.421 ms and ran four authored courtyard checks in 0.004 ms. Its six boundary differences split evenly across pad/drill, body and keycap checks. The Studio wall control ran 13 differences in each category and published 39 findings and 39 markers, including 25 errors and 14 warnings. Emitting the findings and markers inside the validator's report closure took 0.033 ms median on that invalid fixture. All measured commands produced zero closest-vertex connection-marker calls.

### Invalidation controls

- **Clearance with fixed material.** Raising Split 42 PCB edge clearance to 5.0 mm after a wall commit kept the contours fixed. The changed document, contours and transforms were identical between the two comparison arms. The forced-full oracle reported nine targeted pad/drill errors and nine markers, and the selected board was ineligible for KiCad export. A deliberately faulty memo that ignored clearance returned 822 stale results, dropped all nine errors and markers, and marked the board eligible. The dependency-correct series swept 3.0 mm upward in 0.03 mm steps and recomputed all 692 pad/drill tests each time, while reusing 130 zero-clearance queries and both erosions.
- **Pose and width with fixed material.** Moving the Studio board's excluded switch retained its contours and recomputed only the moved switch's five path tests. Changing minimum width retained those contours and reused all 305 path results while recomputing the one erosion. All three Studio series retained the selected board's blocked export state.
- **Material and scope.** Moving one Split 42 tab changed the ring sequence and invalidated every material predicate on that board. Moving the source anchor changed both boards of the rotated pair and missed both material records. The rotated pair's physical-instance Case clearance added checked support queries compared with wall edits, and the settled material, clearance and path inputs repeated across its measured clearance commands. The findings and export gates matched the forced-full engine on both board IDs.

The four targeted tests passed. Ten edit series ran in both timing modes, with 400 measured and 60 warm-up command pairs. The cache matched the forced-full oracle for the complete published scenes in all differential series. The intentionally faulty clearance control detected the expected difference.

### Implementation implication

Start with the minimum-width erosion artifact for the dense mirrored wall path. A session-local, bounded entry keyed by exact ordered material and minimum width can reuse each outer ring's hole subtraction and erosion output while keeping the active board, source bridge checks, finding order and marker construction current. The trial measured combined erosion and path reuse. It stored 34,248 transformed query vertices on Split 42, so the narrower erosion artifact deserves its own cost and retained-size measurement before choosing a production cache shape. The Studio measurements give boundary predicates a separate case for investigation when hole interactions dominate. The changed-tab and changed-anchor series expose the full-path cost when material changes.

## Reproduction

The persistent evidence directory is `/home/chris/.local/state/boardstudio-fabrication-validation-0cf1fce61/`. The complete temporary probe and fixtures are in `reproduction.patch.log`. The `run.log` file records raw per-command tuples of call count and CPU nanoseconds, summary distributions, fixture sizes, ordered finding IDs, severities and targets, and the test verdict. `summary-tables.log` is derived from those summary lines using `summarize.py.log`. The host and compiler versions are in `environment.log`.

Apply the patch to a clean checkout of the audited revision and run the targeted probe.

```bash
set -euo pipefail
audit_dir=/home/chris/.local/state/boardstudio-fabrication-validation-0cf1fce61
git apply "$audit_dir/reproduction.patch.log"
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
cargo test --locked --offline --release -p boardstudio-core-engine \
  --test fabrication_validation_probe -- --nocapture --test-threads=1 \
  > "$audit_dir/replay.log" 2>&1
python3 "$audit_dir/summarize.py.log" "$audit_dir/replay.log"
```

## Settled scene reuse on `8d3ce0368`

The engine has two useful dependency boundaries. A material match can reuse minimum-width
erosion when the ordered rings, holes and width bits match. A whole fabrication result also needs
the active outline recipe and recovery state, bridge widths and points, board and part order,
evaluated part pose and side, and the definition and instance data used for native pad/drill,
courtyard and switch/keycap support. The part comparison must include generated closure holes
and their clearance-cutter exemption. Draft settlement can add those parts and definitions or
move a mirrored counterpart even when the edit is labelled as a Case dimension. Keep saved,
fixed, linked and protected outline cases on the full path unless the selected recovery result
is proven current. [Settled guard](../../../core/crates/engine/src/dispatch.rs#L1497) ·
[Fabrication inputs](../../../core/crates/engine/src/outline_validation.rs#L371)

The smallest reusable result at the scene boundary is already represented by
`ValidatedBoardScene`. Stagger previews own one within the current accepted document. General
mechanical reuse would need an accepted owner for that result as well. The published
`SceneDelta` interleaves its findings and markers with other diagnostics. Reconstructing the
validation result from it would have to recover those boundaries and their order. A cached
result would still need current mechanical pair findings, markers derived from the assembled
findings, readiness, scope, revision, transaction and transforms at publication. A differential
replay would also need to compare `BoardOutlineScene::case_outline` explicitly, since typed scene
equality and wire serialization both omit that in-process Case input. The canonical board
contours used to apply a mechanical edit are a separate input from the resolved contours
published by the mirrored scene. [Scene assembly](../../../core/crates/engine/src/dispatch.rs#L1018) ·
[Mechanical draft input](../../../core/crates/engine/src/dispatch.rs#L747) ·
[Case projection field](../../../core/crates/model/src/model/components.rs#L947)

Keep the existing wall guard and erosion cache. The 5 mm clearance control above is a
whole-validation miss and an erosion hit. The earlier Split 42 replay measured 30.839 ms of
median erosion CPU on that miss. Its changed-tab control missed both, as did the sparse rotated
pair's changed-anchor control. Replacing erosion with a single whole-result guard would give
up the clearance-path saving. Adding a second accepted result alongside erosion would add retained
state and invalidation rules, and still require an exact settled-input comparison. Typed equality
alone also collapses signed zero, which the mirrored pose control exercises. The existing
wall timing and changed-input controls quantify those distinct reuse opportunities. They do
not measure a new whole-validation candidate on this base.

A fresh native engine run on this base passed 71 tests (one ignored). It includes the
optimized-versus-forced-full mirrored wall, new closure, companion movement and protected/linked
recovery controls, plus the fabrication clearance, width, changed-hole and history control.
No new optimized-WASM timing was collected for this source-only decision.
