# First-loaded STEP feature edges in Case

The trial preserves ordered feature edges and ribbon meshes bit for bit across 741 loaded placements in six diagnostic scenes. Reusing three quantized corners per triangle reduced sampled quantization on both boards. The combined corner and hash trial reached loaded compositor feedback sooner in two of four pairs and later in two. It leaves the seconds-long edge branch and the case for reusable exact source preparation open.

## Release and method

Source review is pinned at `d08f92c79`. The stock deployment is the integrated coverage package. Its renderer SHA-256 is `d3acf40db6530d132e02da0f60834b2c78370c15192a1faa8f163604ff4cc425`. The external trial package replaces just renderer Wasm. It uses the same packaged page, service worker, CAD providers and models. The loaded cases import the Bridge40 and Ortho96 project archives and wait for all 82 and 192 decoded rows, respectively. Each timing arm starts a fresh browser profile. The order reverses in the second pair per board. The trace ties the fully loaded `setScene` draw epoch to the matching Chrome main frame, draw pipeline and presentation feedback. Captures end before the explicit framebuffer reads, style controls or context recovery. [Stock package](/home/chris/.local/state/boardstudio-audits/coverage-integrated.e5f7ks/site/) · [Fixture lineage](/home/chris/.local/state/boardstudio-audits/complex-loaded-edit.9m6OMt/README.md) · [Replay instructions](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/README.md)

## Stock work and trial

The Case renderer bakes each STEP row into world-space positions and inverse-transpose normals, then gathers the placed triangles for picking, contact coverage and feature edges. On first acceptance, visible rows that display edges run the same extraction independently. The integrated stock renderer's Wasm function 211 contains the edge-pending and visibility guards, the 36-byte world triangle walk and the crease comparison to 0.866. Its endpoint helper 1471 calls scalar quantizer 1496 three times per endpoint. The edge hash goes through calls that write each three-coordinate array's 4-byte length prefix and 12-byte data. Function 716 constructs the words one byte at a time. [Model placement](../../../renderer/src/wasm/scene.rs#L402) · [Triangle retention and edge upload](../../../renderer/src/wasm/render.rs#L629) · [Stock Wasm disassembly](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/stock.wat)

Stock tests the transformed triangle's squared cross magnitude against `1e-12`, then normalizes the cross for the representative face normal. It rounds each world coordinate using the existing `f64` multiply by 10,000 and clamps to `i32`. It sorts each edge's endpoints by world key and retains the first unrounded endpoints and the first face normal associated with that key. An edge survives if it has one incident face or a later normal has dot product below 0.866 against that first normal. It emits surviving entries in hash-table traversal order, which feeds the order of ribbon vertices, normals, indices and drawing. [Edge geometry](../../../renderer/src/geometry.rs#L782) · [Ribbon construction](../../../renderer/src/wasm.rs#L1549)

The trial computes the three world keys once for each surviving triangle, down from six endpoint conversions. The fixed-size hasher writes process four bytes as one little-endian word and twelve bytes as an eight-byte word followed by a zero-extended four-byte word. The rotation, XOR, multiplication and length mixing are the same as the byte loop. Each edge retains the same hash, equality check and insertion sequence in a table of the same capacity. The same triangle crosses, thresholds, representative normals and ribbon arithmetic still run on the baked placement. There is no new heap allocation or retained cache. The emitted Wasm edge function reserves a 976-byte stack frame, up from 944 bytes. The renderer Wasm grows from 796,453 to 796,806 bytes and the renderer JavaScript glue is byte-identical. [Scratch diff](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/trial.diff) · [Artifact hashes](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/package.log)

## First loaded presentation

All times are seconds in stock → trial order.

| Board and pair | First arm | Renderer call | Enclosing task CPU | Renderer entry to presentation | Case request to presentation | Import to presentation |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Ortho96 1 | Stock | 6.370 → 5.883 | 6.336 → 5.637 | 6.578 → 6.047 | 13.672 → 12.788 | 14.334 → 13.348 |
| Ortho96 2 | Trial | 5.515 → 5.668 | 5.563 → 5.514 | 5.655 → 5.830 | 12.128 → 12.477 | 12.752 → 13.072 |
| Bridge40 1 | Trial | 9.390 → 9.829 | 9.021 → 8.930 | 9.551 → 9.912 | 25.731 → 26.296 | 26.375 → 26.933 |
| Bridge40 2 | Stock | 8.429 → 8.071 | 8.435 → 7.971 | 8.506 → 8.185 | 23.833 → 23.708 | 24.389 → 24.252 |

The trial reached the loaded compositor endpoint earlier in one pair on each board and later in the other. The renderer-entry differences ranged from 532 ms earlier to 361 ms later. The enclosing task used 49–700 ms less CPU in all four pairs, while wall time varied. Two pairs per board and startup activity around these sessions limit any latency conclusion. Two interrupted captures omitted loaded rows after the launcher was edited while waiting for the shared lock. They are retained separately and the reruns waited for the full model counts. [Endpoint traces and summaries](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/primary-endpoints.log)

| Sampled CPU in loaded `setScene`, ms | Ortho96 stock → trial | Bridge40 stock → trial |
| --- | ---: | ---: |
| Edge branch inclusive, pair 1 | 3,460 → 2,760 | 4,517 → 4,668 |
| Edge branch inclusive, pair 2 | 2,777 → 2,660 | 4,185 → 3,994 |
| Edge function self, pair 1 | 1,954 → 1,943 | 2,389 → 2,720 |
| Edge function self, pair 2 | 1,470 → 1,855 | 2,132 → 2,283 |
| Scalar quantization, range | 387–488 → 150 | 553–588 → 201–206 |
| Hasher byte-write function, range | 381–399 → 188–190 | 523–534 → 666–751 |

The V8 samples confirm seconds in the integrated stock branch, including the ribbon construction and uploads below it. The quantizer consistently sampled lower. In Bridge40, the new byte-write function sampled higher and so did the edge function itself. These are sampled weights from the packaged binaries, with nested time in the inclusive rows. The compiler may put work in different frames and the two trial edits were applied together. This leaves the isolated cost of the hash change and the source of the timing reversals unresolved. [Profile attribution](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/primary-cpu.log)

## Storage and bytes

The trial retains the same 196,860,672 bytes on Ortho96 and 304,159,824 bytes on Bridge40 for placed CPU triangles at 36 bytes each. Those figures exclude chunk bounds, allocator overhead and other renderer records. The edge map has the same entry size, starting capacity, growth sequence and lifetime. The same ordered endpoints reserve the same transient ribbon position, normal and index vectors and build the same GPU edge buffers. The five GL uploads per loaded row total 519,372,144 bytes on Ortho96 and 671,459,328 on Bridge40 for both arms. Subtracting the model positions and normals yields 125,650,800 and 63,139,680 bytes, consistent with the three ribbon uploads at 240 bytes per accepted edge. Buffer traffic measures submitted bytes. Device-local residency and allocator high-water marks are outside these measurements. The sampled process PSS includes other application memory and committed Wasm pages. [Scene storage](../../../renderer/src/wasm.rs#L485) · [GL preparation](../../../renderer/src/wasm/render.rs#L629) · [Edge buffers](../../../renderer/src/wasm/render.rs#L814)

Sampled peak main-renderer PSS was 1,414–1,432 MiB stock and 1,430–1,432 MiB trial on Ortho96. Bridge40 sampled 1,927–1,935 MiB stock and 1,926–1,937 MiB trial. The final startup sample tracked the peak at the precision shown. GPU-process PSS was 106–120 MiB across the runs. The samples show no repeatable physical-memory shift. [Process samples and endpoints](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/primary-endpoints.log)

## Exact output, pose and recovery controls

The diagnostic Wasm runs the stock and trial extractor on the same placed triangle slice. It compares endpoint words in order, then builds both ribbon meshes and compares position and normal words and the full ordered index buffers. The timed package contains only the trial extractor. The separate stock/trial browser controls compare accepted packets, upload counts and bytes, pick samples, camera, contact texture bytes and fresh framebuffer readbacks. Styled controls orbit the camera and apply a selection and tint. The loaded controls also hide the enclosure and keycaps for the model pick grid and styled frame. WebGL context loss is induced after the styled snapshot. The harness waits for a new renderer and checks that the host replays a full loaded scene. Direct style calls exercise the renderer API. Recovery exercises the host's canonical display state and saved camera. [Diagnostic comparator](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/verify-build.py) · [Browser verification](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/verify.py)

The sparse Bridge40 control blocks packaged model resources and retains the one valid archived MCU mesh. In each loaded pose control, the first three matching board rows get separate changes at the renderer boundary. One has model rotation X = 19° and Z = 37°, another has offset (1.37505, −0.81245, 0.237) mm, and the third has scale X = −1. The alternate Ortho96 archive replaces the switch source bytes and verified digest while keeping the same asset ID and filename. The controls cover alternate bytes in a new session and transforms handed to the renderer. In-place asset replacement in a warm decode cache, editable-pose persistence and broad transform or driver coverage remain outside the trial. [Archive change](/home/chris/.local/state/boardstudio-audits/first-model-delivery.l3L2gB/controls.py) · [Browser runner](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/runner-base.py)

| Diagnostic scene | Loaded rows checked | Ordered edge pairs matched |
| --- | ---: | ---: |
| Ortho96 default | 192 | 523,545 |
| Ortho96 pose changes | 192 | 523,549 |
| Bridge40 default | 82 | 263,082 |
| Bridge40 pose changes | 82 | 263,089 |
| Bridge40 sparse | 1 | 3,262 |
| Ortho96 replacement source | 192 | 528,172 |

All rows in the table passed the endpoint and ribbon comparisons. The pose changes produced four additional ordered edge pairs on Ortho96 and seven on Bridge40. The default RGBA was unchanged by the pose controls. The additional styled frame orbited the camera, hid keycaps and enclosure and selected and tinted SW1. The replacement asset changed the first Ortho96 RGBA relative to the original archive. [Ordered geometry and source groups](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/diagnostic-parity.log)

The four primary pairs matched first RGBA, accepted packet metadata and loaded upload totals. The second Bridge40 timing pair had one earlier difference in the contact texture upload sequence. The trial's second texture repeated its first, while stock's second differed from its first. The sequence length and final two texture uploads matched, as did the first loaded RGBA. The scene transition associated with the earlier difference remains unidentified. [Strict texture comparison](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/strict-texture-parity.log)

For the sparse, replacement-source and two pose pairs, stock and trial matched pick grids and byte-identical first, styled and recovered RGBA. The exposed model grid on the pose fixtures hit seven distinct switch IDs on Ortho96 and eight on Bridge40, as well as PCB. Each replacement renderer accepted the complete loaded rows and restored the camera. Both arms in all four controls had a pending GL error 1282 before recovery readback. The explicit draw and read commands added no GL errors. The recovered pose-control frames matched across arms and reflected replayed host display state, which differed from the direct renderer-only styling. [Per-control parity and replay checks](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/parity.log)

## Source reuse boundary

The input probe compared every incoming position and normal word within each source group. Ortho96 delivered 192 model rows with 5,468,352 placed triangles. Its two groups contain 45,826 and 11,136 source triangles, each repeated 96 times. Bridge40 delivered 82 rows with 8,448,884 placed triangles. Its 45,826- and 165,105-triangle groups repeat 40 times each, with two singleton meshes of 10,996 and 648 triangles. Relative to one copy of each exact source, 5,411,390 Ortho96 triangles and 8,226,309 Bridge40 triangles are additional placements. The stock captures show two and four completed STEP reads, respectively. The duplicated triangle walk occurs in the renderer after source delivery. [Wordwise source groups](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/diagnostic-parity.log) · [Stock captures](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/)

Every placement needs its own world grouping and threshold decisions. Exact source vertex IDs could reduce repeated transforms and coordinate quantization within each placement. Build IDs from the bit patterns of the source position triplets and keep the triangle stream in original order. An index stream of three `u32` IDs per source triangle would cost 12 bytes per triangle, before an ID-to-corner table and any temporary source indexing map. Use first-occurrence source indices to avoid a second position payload. A scratch world table would still need the exact baked positions and snapped world keys for the current placement. Recompute world crosses and process the original incident face order. Distinct source vertices can snap together in one placement and separate in another, and which triangles survive the world threshold can change. A preclassified source-space boundary or crease list loses those cases. The exact source weld rate, placement scratch footprint and cache lifecycle cost remain unmeasured.

An isolated quantization-only comparison would separate the measured reduction in scalar work from the mixed hash and first-presentation results. Exact source vertex preparation would need its own benchmark with a measured reuse rate and cache footprint before it could support a production change.

## Evidence

The [earlier delivery audit](first-loaded-model-delivery-audit.md) identifies the original edge hotspot. The [external evidence directory](/home/chris/.local/state/boardstudio-audits/first-loaded-edges.lOZ96B/) retains artifact hashes, fixture inputs, source diffs, per-arm runners, raw traces, RGBA and process samples. Both scratch release builds and browser sessions used the explicit blocking FD 9 lock, the shallow temporary root and per-session Chrome temp directories. Verification was limited to the scratch renderer builds, replay controls and documentation.
