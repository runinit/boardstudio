# Complex-board CAD preparation and plate opening audit

Lane C used base `21e8b0d7fffe` and the locked `i_overlay` 9.0.0. Carrying preparation into the first host preview removes a full kernel call. On Split 42 the handoff saved 5.27 ms of median native CPU in the first preview after the accepted assembly already existed. Plate difference consumes a larger share of CPU on a purpose-built cut-heavy Sandwich, but the exact alternatives still execute every overlay. A two-overlay cutter union fails the ordered geometry contract.

## Complete CAD preparation

`finalize_assembly` calls kernel `case::prepare` before gasket motion, DFM and module checks. Its result is dropped. The host retains the resolved assembly with an empty prepared slot. First preview checks revision, ordered error messages and generation eligibility, then prepares the complete case again. Later previews hit the host slot. The post-preparation resolver steps publish diagnostics, descriptors, PCB requirements and plate contours without writing `assembly.case`. [Mechanical finalization](../../../core/crates/mechanical/src/mechanical/construction.rs) · [Accepted host cache](../../../web/crates/host/src/captured_case.rs)

The probe carried the successful preparation beside the assembly through the same mirrored-document engine path. It retained the value only for generation-eligible assemblies. The first full request claimed it using the existing accepted identity and the exact cached assembly pointer, then populated the existing prepared slot. The subset accessor kept its cold-miss behavior before that request. It reused the filtered full preparation afterward and matched independent subset preparation byte for byte. The reference-enabled capture prepared one PCB body separately and preserved the entire prepared case prefix. An identity control verified that a foreign assembly with the same revision bypassed both host slots. A changed accepted token resolved independently and a stale scene revision returned the same stale error through the host gate.

| Workload | Full calls through first preview, reference → carry | Resolve CPU, reference → carry | First preview CPU, reference → carry | Resolve + first preview CPU, reference → carry |
|---|---:|---:|---:|---:|
| Macro 12 | 2 → 1 | 0.98 → 0.98 | 0.106 → 0.030 | 1.09 → 1.01 |
| Split 42 | 2 → 1 | 93.92 → 93.83 | 5.405 → 0.135 | 99.32 → 93.95 |
| Sandwich, 24 cuts | 2 → 1 | 112.11 → 111.86 | 1.435 → 0.114 | 113.55 → 111.97 |
| Sandwich, 96 cuts | 2 → 1 | 171.65 → 171.95 | 1.611 → 0.220 | 173.24 → 172.18 |
| Sandwich, 96 intersecting cuts | 1 → 1 (blocked) | 176.04 → 175.89 | 0.114 → 0.114 | 176.15 → 176.00 |
| Sandwich, invalid cut | 1 → 1 (blocked) | 101.52 → 101.56 | 0.042 → 0.044 | 101.56 → 101.60 |

All times are in ms. The resolve column includes host projection, compilation, preparation, diagnostics and plate finalization. First preview includes host gates and the clones returned to its caller. These totals are medians of each measured interval. Split 42 first-preview CPU ranged from 5.35 to 5.48 ms in the reference and 0.13 to 0.19 ms with carry. A warm preview added zero kernel calls in both variants. A capture including the PCB reference added one separate preparation. Both blocked controls reached kernel preparation once and the host gate prevented a second call.

| Workload | Bodies / input contour rings / contour vertices | Authored and lowered openings / vertices | Prepared regions / profile vertices | Case IR / prepared IR, JSON KiB |
|---|---:|---:|---:|---:|
| Macro 12 | 4 / 30 / 334 | 0 / 0 | 4 / 392 | 15.9 / 17.5 |
| Split 42 | 21 / 114 / 3,476 | 24 / 96 | 26 / 3,717 | 172.8 / 177.5 |
| Sandwich, 24 cuts | 5 / 58 / 5,292 | 74 / 888 | 10 / 5,292 | 178.8 / 178.0 |
| Sandwich, 96 cuts | 5 / 58 / 5,292 | 290 / 3,480 | 10 / 5,292 | 287.0 / 286.2 |
| Sandwich, 96 intersecting cuts | 5 / 58 / 5,292 | 289 / 3,468 | 10 / 5,292 | 288.6 / 287.9 |

Profile vertices include exterior, hole, cavity and gasket polygons. Opening vertices remain separate in the cloned body payload. Split 42's 21 bodies include 16 gasket pieces. Its bottom accounted for 3.77 ms of 5.53 ms in the first traced preparation, followed by its top at 0.87 ms. The bottom had 190 contour vertices, 22 openings, 52 features and two derived cavity rings totaling 241 vertices. The upper and lower gasket pieces were individually under 0.01 ms in that trace. Split 42's PCB outline had 676 and 671 vertices before compilation. Its plate had no through-openings in `CaseBody.openings` even though its stock already held 42 switch apertures. That distinction matters when selecting plate workloads.

Carry saved one validation and materialization of every body in the successful cases. It also lengthened the lifetime of the prepared artifact from resolver return to first full capture. Serialized sizes show payload scale. A release measurement should cover live heap, spare capacity, hit rate and inspector-only residency. Preserve bounded accepted-entry lifetime and count entries retained without a full request before promoting the carry. Add the artifact only to the host-bound resolution path so other resolver callers can release it after checks.

## Plate opening differences

`finalize_plate` subtracts openings from the compiled plate in authoring/compiler order when they span its stock Z range within `1e-6` mm. The base path converts every accumulated contour into a float path, runs an EvenOdd difference using one cutter, and reconstructs contours with their hole flags. The next pass walks those contours again. Plate interference checks consume the finished contours, and FR4 export writes their directed Edge.Cuts segments in order. [Plate finalization](../../../core/crates/mechanical/src/mechanical.rs) · [Contour conversion](../../../core/crates/kernel/src/geometry2d.rs) · [FR4 export](../../../core/crates/artifact/src/artifact/mechanical_plate.rs)

The flat variants moved each intermediate ring's float path buffer into the next subject in the same path order. They rebuilt `Contour` values only for the final overlay, preserving final shape nesting for hole flags. One used an ordinary fresh overlay and the other reused the existing `OutlineClipper`. The pinned fresh and reused paths both derive the float adapter from the ordered subject and single cutter for each pass. The reused clipper starts with default options and a zero output-area threshold. The nested control passed the complete intermediate shape collection to the reused clipper. The batch control used a NonZero union of the oriented cutter rings, followed by one EvenOdd difference from stock. This gives overlapping cutters union semantics. [Overlay and reusable clipper](../../../core/crates/kernel/src/geometry.rs)

| Workload | Cuts / cutter vertices | Stock → final rings / vertices | Peak subject vertices | Cumulative subject vertices | Avoided intermediate coordinate copies |
|---|---:|---:|---:|---:|---:|
| Sandwich, 24 cuts | 24 / 288 | 44 / 812 → 68 / 1,100 | 1,088 | 22,800 | 43,976 |
| Sandwich, 96 cuts | 96 / 1,152 | 44 / 812 → 140 / 1,964 | 1,952 | 132,672 | 263,720 |
| Sandwich, 96 intersecting cuts | 96 / 1,152 | 44 / 812 → 52 / 1,612 | 1,604 | 116,128 | 230,632 |
| Sandwich, invalid cut | 24 / 278 | 44 / 812 → 67 / 1,088 | 1,076 | 22,536 | 43,448 |
| 192-cut stress | 192 / 3,072 | 3 / 1,044 → 194 / 4,112 | 4,096 | 493,276 | 984,464 |

Each exact candidate still sent the full subject to every overlay. The copy count is twice the sum of subject vertices after the first call, accounting for the two removed conversions per intermediate point. It excludes library input scanning, segment processing, output graph construction, and the common final conversion. The stress control's two starting exteriors each had 520 vertices, and it used 192 sixteen-point cuts with offsets around the 0.001 mm grid. The two Sandwich successes used separate islands, 42 switch cutouts, 24 or 96 authored through-openings, and one blind opening omitted from the plate differences.

| Workload | Reference CPU / wall | Flat paths CPU / wall | Flat paths + reused clipper CPU / wall | Nested + reused clipper CPU / wall | Cutter union CPU / wall |
|---|---:|---:|---:|---:|---:|
| Sandwich, 24 cuts | 6.38 / 6.40 | 6.26 / 6.27 | 6.23 / 6.25 | — | — |
| Sandwich, 96 cuts | 39.23 / 39.36 | 38.46 / 38.59 | 38.23 / 38.34 | — | — |
| Sandwich, 96 intersecting cuts | 36.76 / 36.93 | 36.20 / 36.31 | 36.15 / 36.28 | — | — |
| Sandwich, invalid cut | 6.32 / 6.35 | 6.21 / 6.23 | 6.16 / 6.17 | — | — |
| 192-cut stress | 147.09 / 147.46 | 145.20 / 145.51 | 145.03 / 145.36 | 144.47 / 144.76 | 3.09 / 3.10 |

All times are in ms. The 96-cut difference used about 23% of the reference Sandwich resolver CPU. The exact flat variant with a reused clipper saved about 1.00 ms of that stage, with reference samples at 39.16–40.68 ms and candidate samples at 38.13–38.52 ms. The stress plate avoided 984,464 coordinate-pair copies, about 15 MiB of writes, yet the best exact candidate saved only 2.62 ms. Most stage time remained in the repeated clipping work. The two-call union scanned 3,072 cutter vertices and then clipped 1,044 stock vertices against the 3,072-point union. Its speed shows the potential of removing differences, while the ordered-output failures rule out that replacement.

## Ordered parity and counterexamples

- The three host alternatives were compared independently against the same reference across the six fixtures. Complete serialized assemblies matched, including ordered coordinates, hole flags, body IDs, findings, markers, descriptors, quick fixes, PCB requirements and generation eligibility. Successful captures also matched complete serialized prepared case IR. The positive FR4 controls compared every returned file and ordered warning. The 24- and 96-opening files contained 1,100 and 1,964 directed Edge.Cuts segments.
- The intersecting 96-cut control completed kernel preparation and then blocked at the DFM pocket-floor finding for opening 96. The malformed-cut control put a two-point opening into an otherwise valid accepted-scene fixture to reach kernel validation. It failed at opening 1 on `layer:spacer` and emitted `mechanical:case-preparation`. Both controls preserved the complete finding order, host error and first FR4 error. The reachability of the malformed state through ordinary editing was outside this probe.
- Both flat variants matched the reference's complete serialized contours on 11 directed controls and 192 seeded combinations. The directed controls included zero and one cut, overlap, shared edges, nesting, a cut meeting an existing hole, stock boundary crossings, degenerate input and an empty final subject. The seeded combinations varied ring winding, location, concavity and intersections. Both flat variants and the nested control also matched the 192-cut stress output.
- The union matched 10 of 192 seeded combinations. On the stress plate it kept both outer rings and all 192 holes, but the ordered coordinates differed and the area was 29,887.1290045 mm² versus 29,887.1289984 mm². A disjoint cutter far from the stock shifted the per-pass adapter. Paired with a 0.0000012 mm-wide interior sliver, the sequential path returned two holes and the union returned one. Even the outside stock vertices changed. The two cutters were rectangles at `(-777777.333333, -20)` and `(1.0024998, 2.0005002)`, with sizes 3 × 3 and 0.0000012 × 3 mm. Disjointness alone cannot establish exact parity because each pass can choose a different float adapter and quantize the accumulated subject.

## Priority and reproduction

1. Implement the preparation handoff as a host-bound result of finalization that stays tied to the accepted case IR. Keep the host's error and readiness gates in front of full capture. Verify physical-scope changes and eviction, then profile a packaged release on fresh Split 42 wall, clearance and component edits. Measure resolver, first preparation request and renderer separately. The earlier release trace gives the frame offset higher priority for whole-edit latency. [Original mechanical audit](complex-board-mechanical-audit.md)
2. Defer the representation and clipper changes until a packaged profile shows material plate-stage cost for a representative board. If that happens, test the sequential flat-path variant first. It has the smaller change and accounts for most of the measured saving. Compare against the existing clipper using the same optimized call boundary.
3. Keep the sequential plate difference as the oracle for any future candidate. A batch would need to prove identical per-pass quantization, ring order and topology or introduce an explicitly approved change in the geometry contract. Recheck generated CAD and manufacturing artifacts for any such change.

The targeted native probe ran on Linux x86_64, Ryzen 9 8945HS, Rust 1.98.0 with the workspace dev profile. Kernel, mechanical and overlay use opt-level 2. Host test code uses dev defaults. Each timing series had nine rotating samples per variant on logical CPU 4 after one traced warm-up per variant. CPU comes from `CLOCK_THREAD_CPUTIME_ID` and wall time from `Instant`. Equality checks, fixture construction, serialization and trace printing are outside the reported timed samples. Each host sample clears the accepted caches while kernel and resolver caches warm normally. The plate timing entry is monomorphic and compiled in the mechanical crate, so the isolated and caller-integrated variants use the same optimized implementation. The reference and alternatives share the same cutter-indexing overhead in the probes. The trace supplies stage and per-body sizes and CPU separately. An earlier generic test helper instantiated the candidate overlay in the unoptimized host test crate, producing an apparent slowdown that vanished when the call boundary was matched. This measures pure native Core and host work through first preview preparation. Packaged WASM, the CAD worker, meshing, STEP bytes, rendering and edit-to-paint remain outside the measurements.

The coordinator’s logs are preserved in the main checkout under `.evidence/complex-board-lane-c-21e8b0d7/`. The measured run is `complex-lane-c-controlled.log`. The input patch is `complex-lane-c-reproduction.log`. It contains the complete temporary changes, including the demo recipe imports, fixture construction, Linux clocks, trace points and locked dependency change. Apply it to a disposable checkout of the measured base and run the same selected tests.

```bash
git apply /absolute/path/to/complex-lane-c-reproduction.log
mkdir -p .evidence
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 || exit
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
cargo test --locked --offline -p boardstudio-web-host --features page --lib \
  lane_c_ --no-run --message-format=json-render-diagnostics \
  > .evidence/complex-lane-c-build-messages.log
test_binary=$(jq -r 'select(.reason=="compiler-artifact" and .profile.test and
  .target.name=="boardstudio_web_host") | .executable' .evidence/complex-lane-c-build-messages.log)
taskset -c 4 "$test_binary" lane_c_ --nocapture --test-threads=1 \
  > .evidence/complex-lane-c-controlled.log 2>&1
```

Use an available logical CPU when reproducing on a different machine. `HOST-SAMPLE` contains the resolver, cold preview, warm preview, PCB-reference capture and resolver-plus-cold-preview intervals, first in thread CPU nanoseconds and then in wall nanoseconds. `SANDWICH-PLATE-SAMPLE` and `PLATE-SAMPLE` contain CPU and wall nanoseconds for the isolated plate stage. Traced lines record per-body CPU and input sizes, the sequence of preparation calls, and first, last, peak and cumulative overlay sizes.
