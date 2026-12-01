# Complex-board implementation and profiling

Base audit at `218f3a99e`. Split 42 supplied a measured pair of outlines. Board identity, key count and fixture names must never select production behavior. Keep the geometry grid, ordered results, miter construction and diagnostic contracts.

| Parallel Sol lane | Ownership | Deliverable |
|---|---|---|
| A. Frame-offset solver | Kernel case offset implementation and its tests, dependency wiring only if required | Expose the measured per-ring intersection strategy through a maintainable dependency path. Preserve the final union and the i64 fallback. Show ordered-coordinate parity against the current solver across fresh offsets, close and intersecting features, holes, mirrored and range-boundary inputs. Report dependency limitations explicitly. |
| B. Foam subtraction | Mechanical foam.rs and its inline tests | Make lookup and store share the same bounded cache. Hit before allocating polygon paths when possible. Verify the execution count on repeated, changed and evicted inputs, identical ordered contours, diagnostics and overlapping cuts. |
| C. Continued research | New mechanical follow-up audit document only | Measure duplicated CAD preparation and repeated plate subtraction on complex shapes. Count calls, inputs, intermediate sizes and elapsed time. Compare an alternative against complete ordered outputs. Capture counterexamples, workload and reproduction. |

Integrate verified slices independently. After merging, run formatting, repo/tooling and full checks, build release, then repeat wall, clearance and component edits on complex boards. Record whole-edit latency, resolver, preparation and renderer separately. Compare accepted assemblies, ordered diagnostics, generation eligibility, prepared bodies and manufacturing outputs with the original. Lane A's isolated 134 ms saving is a hypothesis for application testing.

Queue mirrored-commit invalidation after validating unchanged settled inputs from both halves. Queue gasket-outline reuse after establishing dependencies on anchors, matrices, constraints, physical scope and linked/fixed outlines. Use the research results to rank the next implementation. Worker scheduling is a separate workstream.

## Follow-up priorities from native profiling

The [motion and placement audit](motion-and-placement-performance-audit.md) found less than 1 ms median total resolver savings from an XY grid on the dense wired fixtures and a regression on sparse inputs. Defer grid integration until a packaged profile shows a material placement cost. Swept motion and obstructed battery placement remain candidates for targeted measurement. The battery measurements so far cover first-fit cases only.

Investigate fabrication validation next. The [mirrored commit audit](mirrored-commit-outline-audit.md) measured about 33 ms of native validation even after safe wall-edit outline reuse. Separate geometry-dependent work from revision- or scope-dependent findings and compare complete ordered outputs before enabling reuse.

## Integrated release measurements

At `ba9fdc9b1` the branch includes the corrected foam cache, guarded mirrored wall commits, carry of finalized CAD into an eligible first full preview, and the pinned per-ring offset solver. The baseline for the comparison below is `b4f0ef8fd`, which already includes the foam repair. Both are release builds. Each fresh Chrome session edited wall thickness to 2.50 and 3.00 mm, then Case clearance to 0.52 and 0.62 mm. The second round reversed the build order. All edited values and the resulting fast-preview mode matched across arms. The endpoint is the first animation frame observing the changed scene submission and an advanced draw counter.

| Board and edit | Baseline median | Integrated median | Median of four paired changes | Range of paired changes |
| --- | ---: | ---: | ---: | ---: |
| Split 42 wall | 551.3 ms | 414.4 ms | −133.4 ms | −160.1 to −86.0 ms |
| Split 42 clearance | 587.0 ms | 465.1 ms | −120.6 ms | −128.8 to −102.5 ms |
| Macro 12 wall | 192.0 ms | 187.2 ms | +0.7 ms | −22.9 to +11.5 ms |
| Macro 12 clearance | 221.6 ms | 226.0 ms | −9.3 ms | −119.7 to +119.2 ms |

The integrated Split 42 wall edit still took 51.5 ms in input dispatch and 74.4 ms to the first animation frame. That frame showed stale geometry. The longest frame took 217.6 ms. The interval from first CAD worker post to last reply was 28.5 ms, and renderer scene submissions took 10.2 ms. For clearance, the corresponding longest frame was 233.3 ms, worker interval 41.6 ms, and renderer submissions 25.5 ms. These spans overlap other work and cannot be added into a latency budget. The small-board control varied widely at final presentation. Its paired second-frame change was within 1 ms on both edit types. The release run and per-edit measurements are in `.evidence/integrated-edit-{run,summary}.log`.

The [solver verification record](../../../core/crates/kernel/patches/case-offset/README.md) isolates the offset change against the same baseline on three boards. The [fabrication audit](fabrication-validation-performance-audit.md) accounts for a separate cost during commit. Two minimum-width erosions took 30.6 ms of native CPU on the mirrored wall edit. The broader experimental cache also retained 34,248 transformed query vertices. Implement and measure erosion reuse on its own first. Keep the support-path clearance checks active. Omitting clearance dropped nine blocking findings and incorrectly enabled export in the audit.
