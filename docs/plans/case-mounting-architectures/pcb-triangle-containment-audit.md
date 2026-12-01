# PCB surface containment on the changed-board upload

The changed PCB arrives while Case can still display earlier bodies. Its new contours, drills, copper, mask and silkscreen all have to be processed. The [component-placement trace](component-placement-presentation-audit.md) attributed about 254 ms of sampled self time to `triangle_fully_inside` during that Radeon-backed light upload, inside a 416 ms `setScene` call. This audit isolates the board-local clipping work at that stage.

## Call path

1. [Scene construction](../../../renderer/src/wasm/scene.rs#L207) reads XY contours and drills into renderer-local `f32` coordinates. It appends the drill rings to the contour references for board body tessellation. For a visible PCB with print layers it constructs one [`SurfaceClipper`](../../../renderer/src/geometry.rs#L100). The constructor copies the solid outline rings and builds the ordered, deduplicated hole list.
2. In [surface descriptor order](../../../renderer/src/wasm/scene.rs#L284), the renderer generates a fill, stroke or glyph mesh at its front or back Z and normal. [Clipping](../../../renderer/src/geometry.rs#L130) iterates the resulting index triples in order. It rejects triangles with no overlapping outline AABB and probes the ordered hole AABBs. For a hole-free triangle strictly within an outline's AABB, it tries the first such outline. The general path asks whether any overlapping outline fully contains the triangle, then uses ordered outline intersection and hole difference as needed. Each resulting shape is tessellated with Lyon and appended in order. A triangle can reach the same containment predicate from both probes.
3. [`triangle_fully_inside`](../../../renderer/src/geometry.rs#L275) checks the three vertices with a half-open Y ray and a `0.00001` near-edge check. Once all vertices qualify, it checks every outline edge against up to three triangle sides for a proper crossing. The baseline costs up to three ray scans, three distance scans and three segment-pair tests per outline edge per call. Hole scans and any polygon boolean or tessellation costs follow their own paths. [Scene construction](../../../renderer/src/wasm/scene.rs#L352) transforms and colors the clipped objects after the geometry is built.

## Prototype

A [scratch implementation](pcb-containment-replay/index.rs) builds a flat median-split bounding-volume hierarchy on each outline with at least 16 edges, partitioning along the widest axis and storing up to eight edges per leaf. It lives for one clipper. The traversal only changes how the boolean containment predicate chooses which edges to evaluate. It preserves first-outline admission, hole order, the choice of original or reconstructed triangles, and the unchanged mesh append and tessellation paths.

- **Ray parity.** Prune a node when Y lies outside the half-open range of its endpoints. Each surviving edge still evaluates the same `f32` ray expression. The XOR of the crossings is independent of the index order.
- **Distance.** The bounding boxes contain the original endpoints and the rounded endpoint `a + (b - a)`. With the renderer's projection parameter clamped to `[0, 1]`, each computed coordinate lies within those extrema for any non-NaN projection. The squared distance to this box is a lower bound with the original `f32` subtraction, multiplication and addition. Each surviving edge keeps the original short-edge branch anchored at `a`.
- **Proper crossings.** Each triangle side carries a bit while traversing the hierarchy. For a node, bound the two products in the renderer's `cross(c,d,endpoint)` using the endpoints of the coordinate intervals and the original operation order. Clear the bit if both endpoints must have the same weak sign. Then their product cannot pass the original strict sign test. A bound that cannot establish the sign keeps the bit. Surviving pairs call the original `segments_cross`. This preserves its handling of endpoint touches, collinearity and products that underflow to zero. A nonfinite outline or rounded endpoint leaves that outline on the original scan. A nonfinite triangle coordinate or side delta also uses the original scan.

Reusing the board's pre-tessellated triangles as the surface clipper would change the decisions made here. The baseline can emit the original print triangle verbatim, including its winding and exact coordinate bits. Clipping against substrate triangles would also introduce substrate diagonals and could subdivide the same print silhouette differently. The implemented probe keeps the original boundary rules and clip path.

### Counterexamples covered

- In a U-shaped ring, all three triangle vertices can pass the ray test while two sides cross the notch. The full predicate rejects it.
- The upper-right vertex of the notch fixture fails the half-open ray test and passes the distance test. A triangle collapsed to that vertex still passes containment. Collinear triangles, duplicate and closing vertices, signed zero and front/back winding are checked in the mesh replay.
- A `0.0002` mm segment takes the `length_squared <= f32::EPSILON` branch. Its far endpoint is outside the distance tolerance measured from the start. A mathematically proper crossing at `2e-12` mm can also be rejected when the product of the two orientations rounds to zero.
- For an edge from `[1, 0]` to `[-1e-7, 0]`, a point at `[-1.011e-5, 0]` is outside tolerance of the geometric endpoint and inside tolerance of the rounded projection endpoint. A broad phase built from only the original endpoints would lose this hit.
- The predicate differential drives ray, distance and crossing queries separately across randomized finite `f32` scales, duplicate vertices and nearby representable values. It also exercises fallback for nonfinite coordinates and overflowing side deltas. Separate mesh fixtures include overlapping and duplicate holes, a concave outline, disconnected solids, nearly empty workloads and an exterior-only workload.

## Replay method

The [runner](pcb-containment-replay/run.py) extracts the original geometry and glyph source from `093ff9fec` and builds both variants in a scratch crate. The fixtures replay all ordered visible PCB fill, stroke and glyph descriptors. Before timing, the harness compares every clipped surface against the baseline, including the complete position and normal bits, optional colors and ordered indices. It also compares the unchanged board body tessellation. The scene transform and material assignments consume identical board-local geometry and stay outside the isolated replay.

### Timing and storage

Each timing is the median of 15 alternating pairs after parity checking and one further warm-up in each arm. Every sample measures a fresh clipper construction and all clip calls. Source tessellation and the copies of the prepared input meshes occur outside that region. The build and clip phases are recorded separately in [the results log](pcb-containment-replay/results.log). Counts and heap probes run in a separate build. The WASM replay uses the renderer's Rust release codegen settings in Node 26.13.1 on a Ryzen 9 8945HS. The stand-alone module was built by rustc with size optimization and fat LTO. The packaged Chrome trace supplies the original hotspot attribution.

The eager policy builds for every outline with at least 16 edges. A [deferred trial](pcb-containment-replay/deferred.rs) used a 128-edge cutoff and ran the first 32 containment calls per eligible outline linearly. It built the same index on the 33rd call and kept it for the rest of that clipper's lifetime. The cutoffs are experimental choices informed by the sparse controls.

| Fixture | WASM wall, eager pair (ms) | WASM wall, deferred pair (ms) | Native thread CPU, deferred pair (ms) |
|---|---:|---:|---:|
| Split 42 accepted PCB | 169.591 → 79.711 | 169.111 → 79.407 | 205.834 → 59.032 |
| Macro 12 accepted PCB | 0.403 → 1.320 | 0.401 → 0.604 | 0.424 → 0.702 |
| Dense disconnected islands and 100 hole rings | 416.427 → 345.820 | 409.388 → 339.710 | 381.908 → 280.139 |
| Medium concave outline with holes | 5.190 → 5.603 | 5.109 → 5.778 | 5.066 → 5.980 |
| Notch, boundary, overlapping holes and degenerate controls | 0.391 → 0.393 | 0.374 → 0.384 | 0.264 → 0.282 |
| 2,048-edge outline, all surfaces outside | 0.074 → 0.630 | 0.075 → 0.074 | 0.042 → 0.042 |
| 2,048-edge outline, one in-board triangle | 0.028 → 0.559 | 0.028 → 0.041 | 0.029 → 0.046 |
| Four-edge outline, two triangles | 0.007 → 0.007 | 0.007 → 0.007 | 0.004 → 0.004 |

On Split 42, eager clipper construction in WASM rose from 0.324 to 0.612 ms. Deferred construction took 0.320 ms including the original clipper, with index construction accounted for in the 79.089 ms median clip time. Deferred WASM thread CPU fell from 168.7 to 79.8 ms. The host's Node thread CPU clock has roughly 1 ms granularity, so wall time is the WASM measure for sub-millisecond comparisons.

Split 42 made 27,234 containment calls, 81,702 ray queries and 27,234 crossing queries, with zero distance queries. The eager index reduced ray candidates from 47,427,939 to 1,414,289 and segment pairs from 47,427,939 to 1,218,660. Deferred indexing evaluated 1,522,865 ray candidates and 1,327,524 segment pairs, including its 64 linear warm-up calls. There were still 7,352,830 hole AABB tests and 1,874 hole differences. The dense disconnected fixture also ran 3,179 outline intersections and 3,110 hole differences, which helps explain the smaller end-to-end clipping gain there.

The Split 42 deferred index added 52,536 bytes of retained and peak heap payload within one WASM clipper, including the per-ring field and spare vector capacity. The complete clipping stage's measured peak above its prepared input rose from 3,164,680 to 3,217,216 bytes. The deferred constructor itself peaked at 304,576 bytes above input versus 303,472 for the baseline. The one-triangle and exterior-only controls retained 44 index-state bytes each and never built a tree. These are requested allocator payload bytes. The index partitions in place and its traversals use a logarithmic call stack. The reported peaks cover heap payload only.

Both policies matched all eight fixtures bit-for-bit in each runtime. Split 42 matched 96,141 ordered surface vertices, 39,303 surface triangles and 73,792 board body triangles. The separate predicate differential covered 766 indexed rings and 18,384 triangles, plus the deterministic counterexamples. The independent zero/one-query controls expose a large eager setup penalty. Deferral removes the tree build there and retains the Split 42 gain. Macro 12 and the medium concave control still regress through the modified linear path, even when no tree is built. This points to keeping the original clipper path available for small workloads if the optimization is pursued. The measured gain applies to the isolated geometry replay. End-to-end presentation timing would require a packaged build with the prototype integrated.

## Reproduction

The signed-zero-preserving [capture wrapper](pcb-containment-replay/capture.py) attaches agent-browser to the retained harness's isolated Chrome session. It takes the first accepted stale Case submission with full surfaces. The preserved evidence verifies the original component poses, page and renderer asset names, and the ordered contours, drills and surfaces against the earlier packet fingerprints. The retained page is the same `666089bdd` release, with renderer WASM SHA-256 `8d9be9f42b4ac86e02e37e969d218abb236ce11bdf64cf1e60d0d4cedb545f02`.

Use the retained board inputs in `/home/chris/.local/state/boardstudio-audits/pcb-containment-093ff9fec/board-inputs.tar.gz` and the pinned renderer source. The zero-model Split 42 capture moved U1 from `(-34.5, 11)` to `(-33, 11)`. Its archive matches the original ordered packet fingerprints `ff549e7f` (contours), `31320ee6` (drills), and `dd851c7d` (surfaces). Macro 12 matches `5e99516b`, `741638a5`, and `dbe8a164`. The [results log](pcb-containment-replay/results.log) includes the fixture digests. Raw samples and capture logs are in `/home/chris/.local/state/boardstudio-audits/pcb-containment-093ff9fec/replay-logs.tar.gz`.

```bash
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
audit=docs/plans/case-mounting-architectures/pcb-containment-replay
capture=/home/chris/.local/state/boardstudio-audits/pcb-containment-093ff9fec
scratch=$(mktemp -d "$TMPDIR/boardstudio-pcb-containment.XXXXXX")
tar -xf "$capture/board-inputs.tar.gz" -C "$scratch"
python3 "$audit/run.py" "$scratch" "$scratch/split-pcb.json" "$scratch/macro-pcb.json" >"$scratch/timing.log" 2>&1
python3 "$audit/run.py" "$scratch" "$scratch/split-pcb.json" "$scratch/macro-pcb.json" --counts >"$scratch/counters.log" 2>&1
python3 "$audit/summarize.py" "$scratch/timing.log" "$scratch/counters.log"
python3 "$audit/run.py" "$scratch" "$scratch/split-pcb.json" "$scratch/macro-pcb.json" --deferred >"$scratch/timing-deferred.log" 2>&1
python3 "$audit/run.py" "$scratch" "$scratch/split-pcb.json" "$scratch/macro-pcb.json" --deferred --counts >"$scratch/counters-deferred.log" 2>&1
python3 "$audit/summarize.py" "$scratch/timing-deferred.log" "$scratch/counters-deferred.log"
```

To recapture, use the same lock, extract the prior audit harness and both reference logs, and run the capture wrapper. This follows the physical Layout move and starts a fresh browser for each board. The wrapper uses the immutable site and browser isolation from [the prior audit](component-placement-presentation-audit.md#evidence-and-reproduction).

```bash
prior=/home/chris/.local/state/boardstudio-audits/component-placement-666089bdd
tar -xf "$prior/raw-evidence.tar.gz" -C "$scratch" ./component_audit.py ./split-native-a.json ./macro-native.json
python3 "$audit/capture.py" "$scratch/component_audit.py" "$scratch/split-pcb.json" --reference "$scratch/split-native-a.json"
python3 "$audit/capture.py" "$scratch/component_audit.py" "$scratch/macro-pcb.json" --reference "$scratch/macro-native.json" --demo 'Macro 12'
```
