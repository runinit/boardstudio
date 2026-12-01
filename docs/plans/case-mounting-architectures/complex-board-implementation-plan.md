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
