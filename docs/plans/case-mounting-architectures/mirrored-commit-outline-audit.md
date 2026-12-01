# Mirrored commit outline audit

Audited BoardStudio at `21e8b0d7f`. This follows the [mechanical performance audit](complex-board-mechanical-audit.md) and the [implementation plan](complex-board-implementation-plan.md). It covers the synchronous Core commit that publishes the accepted scene before the consumer requests Case assembly.

## Work on the commit path

The application session forwards the typed edit to Core, where commit validates the base revision, stages changes and projects the settled draft. The native mirror branch precedes `affects_outline` and calls `outlines(resolved.geometry(), None, &[])` on each changed mirrored commit. The wall dimension usually leaves closure projection disabled, but this branch still rebuilds the project outline. A true no-op takes the earlier return and still constructs a scene. [Session commit](../../../application/src/session/mod.rs#L289) · [Core edit](../../../core/crates/engine/src/dispatch.rs#L327) · [Mechanical classification](../../../core/crates/mechanical/src/mechanical/edit/changes.rs#L229)

There are three composition sites on a typical mechanical commit with PCB tabs or an active saved outline.

1. Settlement runs `board_contours` against the **canonical** accepted document and the accepted outline cache. Mechanical effective inputs may additionally recompose when that input lacks a non-hole contour. The mechanical edit can project closure holes and update parts, definitions and memberships. [Settlement](../../../core/crates/engine/src/dispatch.rs#L679) · [Mechanical contour fallback](../../../core/crates/mechanical/src/mechanical/inputs/synthesis.rs#L5) · [Closure projection](../../../core/crates/mechanical/src/mechanical/edit/closures.rs#L105)
2. After layout and constraints settle, the engine adapts spacing and projects both halves. `outlines` builds feature paths and project contours. With PCB features or an active snapshot, this already includes one board composition per board. Without either, it composes the project feature list in one pass. [Draft projection](../../../core/crates/engine/src/dispatch.rs#L423) · [Project outline](../../../core/crates/kernel/src/geometry.rs#L871)
3. Publication bumps revision, refreshes recovery, records history, refreshes the resolved document and captures identity reservations. Scene projection runs document diagnostics, independently composes the board scenes, checks fabrication and current mechanical pair fit, and computes readiness and markers. This uses **resolved** board ownership after publication. [Publication](../../../core/crates/engine/src/dispatch.rs#L588) · [Scene projection](../../../core/crates/engine/src/dispatch.rs#L921)

## Reuse trial

The experiment skips only the mirrored project's outline projection on a changed wall commit. It uses the accepted outline cache, project contours and outline findings in the same normal publication path. It excludes protected gaps and saved board outline state. It compares the existing and newly settled resolved documents after removing top-level and instance mechanical configurations and legacy shared construction. Typed equality and ordered JSON byte equality guard the comparison. The byte comparison also distinguishes signed zero where it occurs in the wire representation. The trial rebuilds board geometry, validation, findings and the full scene, and keeps the same eligibility to retain the newly published scene.

The forced-full control keeps the original mirrored dispatch, including normal settlement and publication. Both variants start from separate opens of the same document. Each timed series uses three warm-up commands and 15 fresh measured commands per variant, with alternating execution order. The repeated-wall control submits the accepted value every time. Each command compares the complete typed scene and canonical document and their serialized bytes. This includes ordered project and board contours, source contours, bridges, gaps, transforms, findings, markers, readiness, transaction metadata and revision. Snapshot, exhaustive Undo and Redo and empty-history checks run outside the timed region.

## Evidence

Native Linux x86-64, AMD Ryzen 9 8945HS, Rust `1.98.0` and the repository `release` profile with optimization level 2, fat LTO and one codegen unit. Timings come from `CLOCK_THREAD_CPUTIME_ID` around synchronous Core stages. Nested timings overlap and should not be added. Fixture construction, serialization comparisons and history replay are outside the measured spans. Native CPU on these inputs provides a cost ranking for Core. Browser scheduling, WASM CPU, rendering and downstream assembly remain separate measurements.

### Fixtures

| Fixture | Initial logical geometry |
| --- | --- |
| Split 42 | Headless demo builder with the bundled generators and non-reversible defaults. One native same-board mirror pair, four resolved matrices, 42 keys, 52 canonical and 96 resolved parts, one envelope feature and eight gasket tabs. One board with two outer rings, 1,347 total vertices and zero holes. |
| Rotated two-board pair | Macro 12 source with one anchored and one free outline-contributing part. Native second-board reflection translated by (160, 23) mm and rotated 31°. Two physical instances, with the edited source instance flipped. Two resolved matrices, 14 canonical and 28 resolved parts, two resolved envelope features, and no tabs. The two boards start with 50 and 49 outer vertices and zero holes. Closure configuration starts with one authored hole, which the clearance sequence materializes as a generated part. |
| Protected and active linked | Two square-courtyard source parts 24 mm apart from the existing synthetic fixture, mirrored to a second board with a 19° mapping. Two parts become four, with two resolved envelope features and no matrices or tabs. Initial boards have 56 and 95 outer vertices and zero holes. A captured bridge-pocket control is attached to one source part. |
| Studio 60 | Unmirrored demo control with one matrix, 60 parts, one envelope feature, zero tabs and one 28-vertex outer ring. |

### Native stage measurements

Medians in milliseconds. Counts are per full-path command. `outlines` includes nested fallback calls inside settlement. The `board_composition` count includes mechanical input, project and scene callers. A dash means the stage did not run. Across 12 series, each variant ran 180 measured commits and 36 warm-ups. The targeted integration binary passed all four tests, including the additional single-command controls below.

| Edit | Full commit | Settle | `board_contours` calls / CPU | `outlines` calls / CPU | Scene | Fabrication checks | Board compositions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Split 42 wall | 51.194 | 1.697 | 1 / 1.302 | 1 / 14.254 | 34.802 | 33.402 | 3 |
| Split 42 same wall | 36.579 | 1.735 | 1 / 1.316 | — | 34.781 | 33.373 | 2 |
| Split 42 clearance | 51.285 | 1.792 | 1 / 1.331 | 1 / 14.252 | 34.731 | 33.307 | 3 |
| Split 42 column spread | 13.931 | 0.393 | — | 1 / 12.186 | 1.024 | 0.779 | 2 |
| Split 42 tab move | 49.471 | 0.352 | — | 1 / 14.193 | 34.618 | 33.213 | 2 |
| Rotated pair source instance wall | 5.561 | 0.220 | 1 / 0.016 | 1 / 4.943 | 0.301 | 0.223 | 4 |
| Rotated pair source instance clearance | 15.543 | 10.236 | 3 / 0.072 | 3 / 14.657 | 0.312 | 0.231 | 8 |
| Rotated pair source anchor offset | 5.546 | 0.196 | — | 1 / 4.936 | 0.296 | 0.221 | 2 |
| Rotated pair destination companion pose | 5.199 | 0.176 | — | 1 / 4.588 | 0.322 | 0.243 | 2 |
| Protected wall | 3.223 | 0.041 | 1 / 0.023 | 1 / 2.854 | 0.269 | 0.205 | 4 |
| Active linked wall | 4.477 | 0.041 | 1 / 0.021 | 1 / 4.109 | 0.264 | 0.202 | 6 |
| Studio 60 wall | 0.582 | 0.408 | 1 / 0.011 | — | 0.104 | 0.051 | 2 |

| Confirmed reuse | Full median / p95 | Trial median / p95 | Guard median | `outlines` calls | Board compositions |
| --- | ---: | ---: | ---: | ---: | ---: |
| Split 42 wall | 51.194 / 53.445 | 36.969 / 38.589 | 0.194 | 1 → 0 | 3 → 2 |
| Rotated pair source instance wall | 5.561 / 5.615 | 0.664 / 0.690 | 0.055 | 1 → 0 | 4 → 4 |

Both wall series reused geometry on all 18 fresh commands, including warm-ups. Their scene and document comparisons matched at every revision. The other series stayed on their original paths. Split 42's same-value control had zero outline projections, no revision advance and empty history. For fresh Split 42 walls, draft mirror and accepted mirror projection medians were 0.092 and 0.123 ms. Recovery took 0.003 ms. The scene's own board composition took 1.278 ms, while fabrication validation took 33.402 ms. After reuse, fabrication validation still took 33.324 ms. The validation stage constructs local pad, drill and courtyard inputs, transforms them by placement, and checks active-board material and clearances. Its substeps were inspected in source. The probe times the stage as a whole. [Fabrication validation](../../../core/crates/engine/src/outline_validation.rs#L229)

Split 42's clearance series retained its 1,347-vertex outline. The rotated pair's clearance generated one closure part and definition while the accepted board contours stayed at 50 and 49 vertices. Its two additional outline projections and two additional `board_contours` calls show up within mechanical settlement. Closure collection reads physical configurations and can request contours for an empty canonical destination, invoking the mechanical contour fallback. The two CPU spans overlap. [Closure collection](../../../core/crates/mechanical/src/mechanical/clearance.rs#L276) · [Contour fallback](../../../core/crates/mechanical/src/mechanical/inputs/synthesis.rs#L5)

The column spread series moved the source matrix and its derived partner. Its final board contour had 222 vertices and reported invalid PCB tab fit and diode support findings. This accounts for a different validation workload from the tab-move series, which ended with 1,317 vertices and no findings. A single architecture-change control created eight editable tabs and changed the output from 251 to 1,347 vertices. Both variants performed all three board compositions and matched through Undo and Redo.

The rotated pair's source anchor series changed both per-board outlines. The supported companion edit changed the destination outline. A direct destination part move and destination mechanical edit were refused before settlement, while legacy `SetSplitGap` was refused during settlement. All three preserved the accepted revision and empty history. The spacing measurement uses native source column spread.

## Invalidation boundaries

- Keep the native mirror branch ahead of the general classifier. `SetCompanionPlacement` writes the derived partner pose through `MirrorOverride::CompanionPose`, while the existing classifier omits that operation. `SetHalfException` and `UnlinkHalves` also fall outside the match and merit explicit checks if the scope ever grows. [Classifier](../../../core/crates/engine/src/apply/mod.rs#L22) · [Companion edit](../../../core/crates/engine/src/apply/layout.rs#L329) · [Materialized pose](../../../core/crates/mirrored-half/src/project.rs#L343)
- Check settled inputs instead of inferring reuse from one dimension or from the change receipt. For example, a supplied mounting-hole template and an absent closure list can initialize and project closures during a wall edit. Component placement and attachment controls read evaluated poses, including anchor matrices, membership and side. Same-board mirrors partition automatic envelopes by their native mapping, with authored bridges able to remove a partition. PCB tabs read generator parameters and board membership and apply flex slots after the base outline. [Mechanical settlement](../../../core/crates/mechanical/src/mechanical/edit/closures.rs#L93) · [Attachment controls](../../../core/crates/kernel/src/outline_controls.rs#L24) · [Envelope projection](../../../core/crates/kernel/src/geometry.rs#L330) · [PCB features](../../../core/crates/kernel/src/outline/pcb_features.rs#L248)
- Keep protected gaps and saved outline owners on a full path until the cached artifact records exactly which recipe and recovery snapshot it used. Open and history build the outline cache, refresh recovery, then refresh the resolved document again. An active linked version may compose its fallback recipe when the live features fail. The scene adds the resulting finding and independently computes current readiness. [Open and history recompute](../../../core/crates/engine/src/dispatch.rs#L912) · [Recovery refresh](../../../core/crates/kernel/src/outline_versions.rs#L561) · [Linked fallback](../../../core/crates/kernel/src/geometry.rs#L597)
- Measure reuse at the artifact's consumer. The current mechanical preflight combines canonical ownership with a cache built from resolved ownership. The board scene is built against resolved ownership. The two inputs matched on Split 42. In the rotated pair, the canonical destination had zero contours and its accepted board scene had one. A preflight optimization needs a separate comparison of what the mechanical edit consumes. [Mechanical settlement](../../../core/crates/engine/src/dispatch.rs#L679) · [Board geometry](../../../core/crates/kernel/src/geometry.rs#L1284)

## Differential controls and implementation implication

A single intentionally broad trial used `!affects_outline` to reuse accepted project outlines. For the destination companion edit, both commands published the same canonical document and transforms. Skipping the outline call changed project contours, board contours and findings compared with full recomposition. Comparing only poses or the edit receipt would have missed that stale output.

The single wall edit with a mounting-hole template and an absent closure list initialized four mounts and added four generated parts and definitions. The settled equality guard refused reuse and the two paths each ran three outline calls. With no template, the separate flipped-source wall series retained its outline artifact. This distinction follows the actual settled inputs.

The protected-gap control moved an attached component until two control points coincided. The source preserved the 56-vertex last valid generated shape and reported a located Keep gap error. For the active linked control, the fixture seeded a saved recipe without the invalid live gap to exercise the linked fallback. The source emitted its linked error and retained a 68-vertex fallback contour. The rotated destination reported an empty outline in both broken cases. On each broken state a subsequent wall commit kept the fallback contours, ordered findings and saved generated snapshot. Both variants recomposed and matched through Undo and Redo of the move and wall edit.

For the first implementation, use a commit-only wall guard keyed to exact settled outline inputs and accepted cache provenance. Keep the general mirror branch for every other edit and refresh the resolved document and scene at publication. This trial's broad document comparison establishes the result on the sampled paths. A production implementation should establish its dependency boundary explicitly before narrowing the comparison. The largest remaining native Split 42 cost is fabrication validation. Any later sharing of that result needs its own inputs and differential checks for the ordered findings, support geometry and markers.

## Reproduction

The local `.evidence/mirrored-commit-outline-reproduction.log` contains the complete temporary patch, fixtures and test source. Apply the captured patch to a clean checkout of `21e8b0d7f`. The build and run use only the engine integration test. Each summary token is `minimum-to-maximum call count / median CPU ms / maximum CPU ms`. Raw tuples are call count and CPU nanoseconds. The maximum is also the nearest-rank p95 at 15 samples.

```bash
set -euo pipefail
awk '/^END REPRODUCTION PATCH$/{capture=0} capture {print} /^BEGIN REPRODUCTION PATCH$/{capture=1}' \
  .evidence/mirrored-commit-outline-reproduction.log | git apply
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
MIRROR_AUDIT_RAW=1 cargo test --locked --offline --release \
  -p boardstudio-core-engine --test mirrored_commit_outline_probe \
  -- --nocapture --test-threads=1 > .evidence/mirrored-commit-outline-run.log 2>&1
```
