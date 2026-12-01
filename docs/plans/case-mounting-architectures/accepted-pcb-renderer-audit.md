# Accepted PCB renderer work after containment indexing

The loaded Split 42 placement spent 234.56 ms in the accepted
`setSceneWithRetainedModels` call and presented the final Case frame 794.2 ms
after the click. Print clipping and selected-PCB feature edges dominate the
remaining renderer work. All 84 back-silkscreen surfaces produced identical
ordered geometry after the move, but the renderer still rebuilt them before it
reused their GPU batch. The endpoint-quantization trial saved about 1.2 ms of
paired median Node WASM time on the changed PCB. The small saving and
mixed-sign pairs give insufficient reason to change the renderer.

## Integrated Radeon trace

The renderer source and Cargo inputs are identical at `38e10efe0` and audit
base `b96cbbbd3`. The preserved Chromium 156 trace ran against the release page
and renderer on ANGLE and Radeon 780M. The accepted call began 346.2 ms after
the Case click. Its Chrome markers bracket 234.241 ms elapsed and 233.515 ms
of renderer-main thread CPU. The probe's wider JavaScript invoke-to-return
interval is 234.56 ms. The subsequent final body patch took 21.625 ms.
[Integrated handoff results](accepted-pcb-conversion-results.md#integrated-release-comparison)

| Work in the accepted call | Evidence |
| --- | --- |
| Packet decode and buffer reads | The profile spends its first roughly 21 ms in deserialization and input setup. Within the call, 210 typed-array copies read 10,297,008 bytes, with 0.875 ms summed in the copy wrappers. This excludes array/property traversal and Rust allocation. An earlier host-side copy of those buffers took 3.570 ms summed. |
| Substrate and print layers | The board-body construction branch has 8.60 ms of sampled time. In the later print loop, indexed and linear containment helpers account for 38.55 ms, the polygon overlay branch for 20.22 ms and Lyon work for additional samples. The exact per-layer replay below includes the surrounding loop work. |
| Placed models | 128 of 130 rows reserve their previous objects and keep their slots. The two U1 rows (`U1:36` and `U1:128`) supply 1,583,424 bytes of position and normal input in total. Their mesh build branch has 4.29 ms of samples. These rows bake the accepted transforms into positions and normals before upload. |
| Fingerprinting and upload preparation | `mesh_fingerprint` has 17.00 ms of samples. The upload branch has 18.03 ms, including pick triangles, bounds, mesh preparation and WebGL submission. Its color-conversion descendant accounts for 11.69 ms of samples. The retained rows bypass both branches. |
| Selected PCB edges | `apply_state` has 66.88 ms of samples, of which 64.18 ms are under `ensure_edges`, including edge grouping, ribbon construction and submission. The current PCB body changed and the selection requires its feature edges again. |
| WebGL calls | 44 `bufferData` calls submit 19,599,588 bytes, with 1.365 ms summed on the main thread. Those calls overlap the CPU categories above. GPU execution and presentation have their own clocks. The accepted renderer call ends before the subsequent draw. |

The profile associates 216 samples with this JavaScript renderer entry.
Summed sample intervals give 227.69 ms. The values in the table are sampled
branch estimates, with inlined code and unsampled intervals left in their
callers. Function attribution used the stripped release WebAssembly's call
sites and constants. It maps function 288 to fingerprinting, 217 to upload,
and 2036 → 210 → 211 to state application and feature edges. The ordered
retention and final placement are in the host and renderer acceptance code.
[Submit and fingerprint](../../../renderer/src/wasm.rs#L762) ·
[Model placement](../../../renderer/src/wasm/scene.rs#L390) ·
[Renderer acceptance](../../../renderer/src/wasm/render.rs#L6) ·
[Feature edges](../../../renderer/src/wasm/render.rs#L806)

## Before and after geometry

One trusted placement per fixture on the unchanged integrated release
captured the preceding full Case PCB and the moved PCB on the same renderer.
Split 42 moved U1 from x = −34.5 to −33 mm, with the mirrored placement
moving to +33 mm. The warmed and edited PCB each had 258 drill rings.
Exactly 210 rings matched in order. The two outline lengths changed from
676/671 to 582/579. The substrate mesh changed and the current body has
110,178 vertices and 73,792 triangles.

The table compares ordered renderer `f32` descriptors and exact mesh bytes
for positions, normals and indices, sampled before clipping and after the
world transform. The scoped replay preserves each PCB's complete surface
order and the containment index's normal promotion across surfaces.

| Split 42 layer | Descriptors | Same descriptor and source mesh | Also same clipped mesh | Source tessellation (ms) | All clipping (ms) | Clipping on matching input and output (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| B.SilkS | 84 | 84 | 84 | 0.73 | 17.98 | 17.98 |
| B.Cu | 132 | 84 | 84 | 1.08 | 11.45 | 0.86 |
| B.Mask | 132 | 84 | 84 | 1.05 | 10.82 | 0.59 |
| F.SilkS | 430 | 362 | 358 | 0.76 | 12.78 | 5.95 |
| F.Cu | 140 | 92 | 92 | 1.10 | 11.08 | 0.35 |
| F.Mask | 140 | 92 | 92 | 1.06 | 10.63 | 0.31 |

The moved board spent 8.55 ms on substrate construction, 5.80 ms on source
surface tessellation and 74.77 ms on clipping in this replay. The 794
matching surfaces account for about 26 ms of clipping, mostly on the back
silkscreen. On a warmed renderer the already matching back-silkscreen
batch skipped three buffer submissions totaling 502,824 bytes after CPU
geometry construction and fingerprinting. Four unchanged front-silkscreen
glyph descriptors (`GT3`, `GT4`, `GT7`, `GT8`) produced different clipped
geometry. Descriptor equality alone therefore permits stale geometry.
An exact reuse rule would have to account for the outline and ordered
drill dependencies as well as the surface and its board transform.
[Surface construction](../../../renderer/src/wasm/scene.rs#L207) ·
[Clipping dependencies](../../../renderer/src/geometry.rs#L206) ·
[Print batching](../../../renderer/src/wasm.rs#L1525)

The sparse Macro 12 move kept its 28-point outline, had zero drill rings,
and matched the substrate mesh. Eleven of its twelve front-silkscreen
descriptors matched both source and clipped geometry. The moved scene
spent 0.052 ms in source tessellation and 0.462 ms in clipping. The
existing fingerprint matching skipped the unchanged board upload in the
warmed replay.

The layer timings are Node WASM wall clocks from a copy of the integrated
renderer with timing taps. The small JavaScript WebGL adapter records
submissions, with component model meshes and Case bodies omitted. The
table uses medians from nine measured rounds after one initial round,
with before/after order alternating. A separate pass copied and compared
the mesh bytes. The Node stage clocks exclude real WebGL execution and
contain instrumentation and V8 scheduling overhead. The Radeon trace
contains the actual host, renderer and WebGL path.

The unchanged-package Radeon recaptures matched the original ordered
scene packets, saved poses, revision, camera, inspector state and all
2,217,936 Split 42 and 2,560,544 Macro 12 fresh RGBA bytes. The loaded
recapture again accepted the two moved rows and 128 retained rows. The
original rejected-retention, full-source recovery and replacement-model
checks are in the prior audits.
[Full-source recovery](accepted-pcb-conversion-results.md#memory-and-bridge-calls) ·
[Same-filename replacement](component-placement-presentation-audit.md#retaining-unchanged-placed-models-on-the-live-renderer)

## Exact feature-edge trial

The selected PCB rebuild runs triangle edge grouping on the changed
substrate. The production loop quantizes both endpoints of each of the
three edges, although each live triangle has only three vertices. The
scratch trial computed the three coordinate keys once, retained the
same degenerate-triangle admission, and consumed edges in the same
`0→1`, `1→2`, `2→0` order. Quantization arithmetic, first endpoints,
normal tests, hasher, insertion order and returned edge order were
identical. One triangle's coordinate quantization dropped from 18
calls to nine, with no retained data.
[Feature-edge grouping](../../../renderer/src/geometry.rs#L677)

The changed-placement input triangles came directly from the integrated
release's board-body function with the accepted board Z translation.
The isolated trial extracts both edge-loop versions and uses one common
vector math adapter. It measures edge grouping through ordered output
collection and allocation cleanup. Both arms matched every returned
endpoint bit and its position in the output. Split 42 matched 35,406
ordered edges. Macro 12 matched 64. Sparse coplanar, duplicated-face,
mixed crease and quantization, degenerate-only and empty fixtures also
matched in both runtimes.

| Fixture and clock | Baseline median | Trial median | Paired median change and range | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Split 42 native thread CPU | 9.484 ms | 9.016 ms | −0.484 ms (−3.093 to +2.305) | 14/21 |
| Split 42 Node WASM wall | 27.342 ms | 25.749 ms | −1.188 ms (−6.816 to +5.385) | 16/21 |
| Macro 12 native thread CPU | 9.14 µs | 8.37 µs | −0.78 µs (−0.81 to −0.74) | 21/21 |
| Macro 12 Node WASM wall | 26.90 µs | 24.71 µs | −2.19 µs (−3.56 to −2.12) | 21/21 |

There were 21 alternating pairs after warmup. Small inputs used batches
of 1,000 invocations. The largest paired median overhead on the negative
controls was 0.018 µs in Node on the degenerate-only input. Native uses
Linux thread CPU. Node uses `performance.now()` on size-optimized WASM.
The Radeon trace's 64.18 ms is profile time for the entire edge path,
including work outside the isolated edge map. A packaged trial and a
presentation delta remain unmeasured. Both Radeon recaptures used the
unchanged integrated renderer.

## Evidence

The [external replay directory](/home/chris/.local/state/boardstudio-audits/pcb-renderer-b96cbbb.B9puT2)
contains the capture wrapper, before/after packets, renderer WASM taps,
per-layer mesh byte comparisons, edge-loop diff, raw paired timings,
and the Radeon traces and framebuffers. The release renderer WASM SHA-256
is `c6c991a10d7d02f3daffe08bf7e908f7b22cf8c69ff1d4fdd2c04b7284c9bb86`.
The browser capture used the blocking FD 9 lock and a shallow per-session
browser directory. The CPU-only replays used the archived release binary
and a standalone rustc build.

## Integrated whole-surface clipping

Commit `ef0fe3aa2` uses the current board geometry to certify that an entire print surface satisfies the original triangle containment test. It rejects uncertain boundaries and overlapping hole bounds. A certified surface emits vertices and normals in the original triangle order and earns containment-index promotion credit. On the moved Split 42, it admitted 140 of 1,058 surfaces and 12,070 of 27,234 triangles. All four glyphs with changed clipping matched the original ordered mesh in both runtimes. The isolated WASM clip stage fell from 75.13 to 53.96 ms and used 0.51 MB less peak heap. The dense disconnected control admitted no surfaces and had mixed timings. [Isolated replay and controls](/home/chris/.local/state/boardstudio-audits/pcb-surface-2323ba9.3EZNRI/README.md)

Three paired Radeon 780M release runs at merge `d02d2187e` used the same page WASM and changed the renderer WASM. Each saved the mirrored component move, returned to Case with 130 models, and matched the preceding release's ordered PCB data, poses, inspector state, upload calls and bytes, and fresh framebuffer. The accepted call took 235.82 ms before and 210.40 ms after at the median. Paired savings ranged from 22.07 to 51.98 ms, with a median of 24.55 ms. Median click to current PCB presentation was 743.28 and 680.94 ms. Median click to final presentation was 860.27 and 791.76 ms, with paired savings of 16.38–96.83 ms. These presentation intervals include variable time outside the renderer call. The single Macro 12 pair matched fresh pixels and reduced the accepted call from 4.49 to 4.00 ms, while final presentation took 5.83 ms longer.

Formatting, repo/tooling, the full check (2,215 native tests, lint and browser checks), and release packaging passed. The comparison log is `.evidence/surface-ui-summary.log`. The [paired traces and framebuffers](/home/chris/.local/state/boardstudio-audits/pcb-handoff-conversions) use the prefixes `loaded-surface-` and `macro-surface-`.
