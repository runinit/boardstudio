# BoardStudio architectural reduction audit

**15 December 2026 · Local dev at `f657487578ce0427e82bb507596b644c06f0e733` · Source and Git evidence**

**Start with the decisions shared by Case and Core.** One placement change is classified separately for preview, partner validation and persistence. Two commands replace the same closure collection with different validation. The compiler and live checker disagree on the tolerance for a magnet. Consolidating these decisions can reduce both code and the number of combinations that need testing. A blanket test purge would leave the underlying duplication intact.

The three mechanical crates and Case grew by **116,416** lines in three weeks, including approximately **67,521** in tests and support. That is **47.6% of all net Rust growth**. This is the best place to start. Core integration tests grew by just 737 lines. They are a poor first target for a broad rewrite.

**No defensible 100,000-line removal estimate emerged.** That would require eliminating 18.8% of the current Rust tree. The exact-repeat scan finds 15,987 later occurrences, including syntax, independently important controls and helper code. Even the unrealistic assumption that all could disappear for free leaves 84,013 lines to justify separately. Semantic overlap exists beyond that scan. Count savings only after a replacement has passed its controls.

## 1. What actually grew

| Seven days ending at 14:12:19 Toronto | Snapshot | Other Rust | Tests and support | Total | Net this week |
|---|---|---:|---:|---:|---:|
| Nov 24, baseline | `a16729a2d` | 189,713 | 98,706 | 288,419 | — |
| Dec 1 | `1583e24aa` | 238,848 | 137,394 | 376,242 | +87,823 |
| Dec 8 | `742f9cd5d` | 277,777 | 169,837 | 447,614 | +71,372 |
| Dec 15 | `f65748757` | 308,991 | 223,818 | 532,809 | +85,195 |
| **Change** | | **+119,278** | **+125,112** | **+244,390** | |

The Dec 8 cutoff resolves to Dec 7 at 22:39. No first-parent commits intervened. The latest week added **113,025 physical lines net** across all tracked files (180,022 insertions and 66,997 deletions). Rust accounted for 95,001 of those lines including blanks and comments. Of the 85,195 net Rust code lines, 53,981 were classified as tests or support (63.4%). Other Rust grew by 31,214. Across all tracked files Git reports +318,961 physical lines over three weeks, including +271,221 Rust, +25,102 JSON, +10,831 Markdown, +8,556 Python and +4,025 CSS before smaller gains and offsets. These physical counts include assets and formatting. They should not be added to the code totals.

### Where the lines live now

One row per group of paths. Adjacent crates are grouped to absorb renames, particularly Layout and its former objects crate. Changes across rows can still reflect moves. The last column measures repeated lines at the tip, not removable lines.

| Area | Current Rust | Current test | Δ other | Δ test | Δ total | Repeated |
|---|---:|---:|---:|---:|---:|---:|
| Mechanical (three crates) | 103,461 | 52,810 | 33,822 | 48,493 | 82,315 | 4,415 |
| Case | 41,701 | 20,544 | 15,073 | 19,028 | 34,101 | 1,944 |
| Runtime, host, workers | 43,085 | 14,700 | 10,844 | 9,906 | 20,750 | 1,168 |
| Renderer and board mesh | 22,856 | 8,121 | 11,207 | 7,417 | 18,624 | 668 |
| Parts, PCB, catalogue, workspaces | 42,155 | 9,895 | 10,009 | 4,967 | 14,976 | 1,211 |
| CAD | 43,541 | 18,336 | 8,256 | 5,687 | 13,943 | 385 |
| Layout incl. former objects | 48,677 | 14,777 | 7,862 | 4,659 | 12,521 | 1,262 |
| Kernel and mirroring | 28,113 | 8,257 | 6,160 | 4,646 | 10,806 | 775 |
| Modules, electronics, artifacts, KiCad | 19,193 | 4,887 | 6,885 | 3,049 | 9,934 | 360 |
| Model and contracts | 18,603 | 5,485 | 5,516 | 3,185 | 8,701 | 392 |
| Presentation and shell | 46,483 | 15,086 | 382 | 6,453 | 6,835 | 1,211 |
| Application and engine | 20,044 | 8,971 | 2,154 | 4,419 | 6,573 | 237 |
| Body preview | 4,700 | 2,273 | 2,427 | 2,273 | 4,700 | 175 |
| Core facade, examples, integration | 34,427 | 34,218 | 3 | 737 | 740 | 1,140 |
| Footprints | 15,770 | 5,458 | -1,322 | 193 | -1,129 | 644 |
| **All** | **532,809** | **223,818** | **119,278** | **125,112** | **244,390** | **15,987** |

### Which changes brought it in

The [change ledger](2026-12-15-architectural-reduction.csv) identifies all 215 first-parent changes with an absolute net change of at least 500 lines in **any** of total Rust, tests or other Rust. It includes reductions. A file move with no net change does not meet this size test. Each change has one primary topic. Multi-feature commits make these approximations. The area table above is the independent path-based accounting. Never sum the two views.

| Primary topic | Changes | Δ other | Δ tests | Δ total |
|---|---:|---:|---:|---:|
| Enclosure design and compilation | 33 | 13,793 | 14,408 | 28,201 |
| Battery fit, access and height limits | 22 | 11,601 | 15,187 | 26,788 |
| Gasket and closure systems | 18 | 11,389 | 12,836 | 24,225 |
| Rendering and viewport | 12 | 10,067 | 6,479 | 16,546 |
| Interactive hardware placement | 15 | 6,869 | 8,465 | 15,334 |
| Ports, sockets and electronic mounting | 11 | 7,151 | 6,095 | 13,246 |
| CAD geometry and manufacturing | 14 | 5,951 | 6,988 | 12,939 |
| Session, caching and export | 23 | 5,857 | 6,971 | 12,828 |
| Layout, PCB and outline editing | 12 | 5,673 | 5,627 | 11,300 |
| Live preview and worker transport | 20 | 6,831 | 4,385 | 11,216 |
| Mixed changes | 8 | 4,295 | 4,918 | 9,213 |
| Workspace and UI migration | 17 | 3,331 | 1,125 | 4,456 |
| Parts, keymap and keycaps | 4 | 2,330 | 1,147 | 3,477 |
| Test campaigns and Case simplification | 6 | -839 | -2,776 | -3,615 |
| Smaller changes, including 252 with no tracked Rust changes | 927 | 24,979 | 33,257 | 58,236 |
| **All** | **1,142** | **119,278** | **125,112** | **244,390** |

**What the history tells us**

- In the nine consecutive commits from `ca111ca63^1` through `fda14866f`, the workspace migration accumulated +15,746 and −15,605 across individual commit deltas. The final difference was **+141** including −350 other Rust and +491 test lines. The largest individual deletion, `ea3be4228` at −12,396, paid for much of the preceding migration. Credit the completed change as a unit.
- The live preview group shows the same effect. Its selected increases total 21,588 and decreases total 10,372. The layered preview retirement (`fdaa48568`) and body-preview simplification (`a651da8a7`) are already included. Do not budget those deletions twice.
- Dec 14 alone accounts for +47,394 across 99 first-parent changes. That day integrated battery search, height maps, section views, under-controller fit, port relief and socket hardware among other work. The 215 large changes explain 76.2% of the three-week net increase. The remaining +58,236 deserves attention during routine maintenance.
- Of 890 changes touching Rust, 222 were merges and accounted for +117,547. The other 668 accounted for +126,843. A merge can deliver many days of work at once. Git alone cannot establish effort, authoring speed or whether parallel agents caused duplication.
- The 101 Rust-touching subjects matching a whole word “review”, “re-check” or “findings” account for +23,202 including +14,593 test lines. This loose text filter includes integration work and omits reviews with different titles. It gives a place to inspect follow-ups. It cannot tell us whether those fixes were unnecessary.

## 2. Where the architecture can shrink

The durable document and typed edits belong to Core. Session owns acceptance, history coordination and durability. Runtime owns asynchronous delivery and cache lifetime. Presentation owns gestures and visible state. Fast geometry and exact fabrication have distinct guarantees. Use these [existing boundaries](../architecture.md) to decide which implementation survives. Preserve the [format-10 construction authority](../adr/0043-enclosure-architecture-only-and-format-v10.md) and [single BodyOp representation](../adr/0044-single-bodyop-case-ir.md).

### A. Two policy differences to settle before reducing tests

**A1 · Closure adoption bypasses a check at the writer.** [Adopt in settings](../../web/crates/case/src/mechanical_settings/sections.rs#L661) sends `AdoptClosurePositions`. [Replace and adopt](../../core/crates/mechanical/src/mechanical/edit/changes/mounts.rs#L409) both validate dimensions, write the collection and prune pins. Only replacement calls [the kind validator](../../core/crates/mechanical/src/mechanical/edit/changes/mounts.rs#L58). This is a source-level discrepancy. Normal UI suggestions may already be well typed.

Use one validated writer after adoption’s gasket-only guard. Keep append semantics separate. First exercise both commands with a wrong-kind closure, a nonempty discrete collection under magnetic rails, an empty list and an absent list. Check unchanged document, pins and revision on rejection. Keep [empty collection semantics](../../core/tests/mechanical_settings_edits/settings_mounts.rs#L4). Treat any acceptance change as a correctness fix in its own change.

**A2 · Live closure eligibility and compiler matching differ.** The [live check](../../core/crates/mechanical/src/mechanical/live_interference/geometry.rs#L511) applies 0.01 mm normal and 0.51 mm tangential tolerances. The [compiler](../../core/crates/mechanical-compilers/src/gasket/internal/closures.rs#L191) uses [a wider magnet-specific normal limit](../../core/crates/mechanical-compilers/src/gasket/internal/closures.rs#L727), outboard checks and re-centering. [Snapping](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L1839) also reconstructs motion from site samples.

Determine whether pointer admission should deliberately be stricter than saved-position recovery. Share projection, region matching and the site limits with explicit modes where the contracts differ. Keep wall, shifted-land and keepout checks in the compiler and retain recovery sites after failure. Test a magnet just beyond 0.01 mm yet inside the compiler limit, an off-track screw, a neighboring region and a valid snapped position. No mounted failure was reproduced.

### B. Collapse repeated decisions before extracting helpers

**B1 · Describe a draft change once.** [Case eligibility and Apply](../../web/crates/case/src/case_viewport/placement_session.rs#L787) depend on Core’s [materialized IDs](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L998), [partner effects](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L1041), [edit generation](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L1294) and [preview span choice](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L2289). Compute changed collections, IDs, removals and pin transitions once against the same accepted base. Consume that result at all four sites. Remove repeated comparisons. Avoid introducing a second mutable draft or retaining a stale computed result across regeneration.

Keep floor-dependent boss heights in edit generation and link persistence in Core. Require [combined edits](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L4287), [reordered automatic closures](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L5242), [pin-only changes](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L5457), removal of the last item, unavailable partner clearance, local exceptions and [atomic Undo](../../core/crates/engine/tests/mechanical_through_engine.rs#L495). A battery plus suspension edit must leave unrelated automatic closures unauthored.

**B2 · Assemble live battery inputs once.** The [compiler](../../core/crates/mechanical-compilers/src/resolve.rs#L923) publishes the inputs. [Drag](../../core/crates/mechanical/src/mechanical/live_interference/types.rs#L222), [search](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L2420) and [sampling](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L2552) rebuild related contexts. Reuse a borrowed context constructor with explicit mount and obstacle inputs. Share the [temporary floor, roof and tower update and restore](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L2187). Keep retired-hardware filtering, exact finalist validation, protected port corridors and the compiler’s final structural contours. Preserve [37° nonzero-origin parity](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L3226), [tower restoration](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L3747), [map parity](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L5962) and move-away-and-back identity. Reject extra per-sample cloning.

**B3 · Give each layer one job in the battery suite.** The [solver test](../../core/crates/mechanical-base/src/mechanical/battery_fit.rs#L2168) and [compiler test](../../core/crates/mechanical-compilers/src/compilers/sculpting/tests.rs#L2168) alone contain 470 and 559 code lines. Both sweep printed and CNC stock, no spare stock and deep gasket clearance. Keep exact expected stock, gain and refusal values at the solver. Keep assertions on the emitted pocket, analytic arcs, absence of cuts, structural geometry and DFM at the compiler. Reuse input construction and remove a repeated numeric check only where an equivalent independent check remains. [Edit tests](../../core/crates/mechanical/src/mechanical/edit/battery_tests.rs#L2082) own refit persistence and partial repair. [Case](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L4310) owns proposal acceptance, dismissal, stale state and cancel. A real cross-layer comparison is valuable where it can expose disagreement.

### C. Session, runtime and UI

| Decision | Reduction | Controls and reasons to stop |
|---|---|---|
| Project open completion | [Library New](../../web/crates/workspaces/src/library/header_actions.rs#L44) and [setup](../../web/crates/workspaces/src/setup/creation.rs#L19) observe a slot. [Delete and recovery](../../web/crates/runtime/src/runtime/projects.rs#L141) poll up to 1,200 times at 25 ms. Let one operation-scoped completion wake interested callers after [Session settlement](../../application/src/session/persistence.rs#L153). Remove polling and duplicated terminal-state interpretation. | Preserve timeout and disposal behavior, active-operation checks, stale replies and durable replacement **before** deletion. Prove supersession, save failure and cancellation with the [operation](../../web/crates/runtime/src/operation_outcomes.rs#L49) and [persistence](../../web/crates/runtime/src/runtime/persist_notification_tests.rs#L10) suites. Ordinary synchronous edits should stay synchronous. |
| Workspace renders | [Layout](../../web/crates/layout/src/workspace/view.rs#L94) subscribes to slices, [workspace_frame](../../web/crates/ui-model/src/store.rs#L491) takes a full model and [owner lookup](../../web/crates/ui-model/src/selection.rs#L476) reads it again. Derive owner and preview from the same captured frame. Remove the unused reveal argument at [set_workspace](../../web/crates/ui-model/src/store.rs#L519) and both false callers. | Keep event-time freshness reads, preview precedence, scope visits and camera isolation. Verify PCB, Keymap and Keycaps consumers, [slice delivery](../../web/crates/ui-model/src/store.rs#L854) and [drag ghosts](../../web/crates/layout/src/ported_suite/canvas_ghost_tests.rs#L185). No measured speedup claimed. |
| Case input cache | [Lookup](../../web/crates/runtime/src/captured_case/inputs.rs#L320) checks a dedicated cache then scans assemblies for the target or peer. [Worker publication](../../web/crates/runtime/src/captured_case/prepare.rs#L197) stores both on each assembly. Make effective inputs discoverable in one place and remove the fallback scan **only after** matching retention. | [Four input entries](../../web/crates/runtime/src/captured_case/cache.rs#L77) can retain fewer halves than four assembly entries with peers. Test fifth-entry eviction, alternate half revisits, same-revision document replacement, weak scene identity and close/reopen. Keep browser reads cache-only, native fallback and [peer checks without a visible mesh](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L1895). Abandon the merge if it adds misses or another invalidation protocol. |
| Layout preview delivery | [Runtime state](../../web/crates/runtime/src/runtime/state.rs#L125) tracks model rows and source separately. Nest delivery under its source lifetime to remove duplicate owner tags and paired clear paths in [retirement and delivery](../../web/crates/runtime/src/runtime/layout_preview.rs#L47). | Keep geometry-first delivery, module-only pending, terminal empty results, stale rejection, [retained viewer state](../../web/crates/ui-shared/src/viewport_3d/assembly_viewer/scene.rs#L216) and [handoff test](../../web/crates/runtime/src/runtime/layout_preview.rs#L302). |
| Snapping | [Single-shot](../../application/src/interactions.rs#L1376) and [drag](../../application/src/interactions.rs#L1740) repeat port priority, axis distance and gap detection. Give the existing snap plan one query for these facts. | Keep drag-only hysteresis, latch release, sliding and Alt bypass. Check rotated flush edges, equal-distance priorities and [axis release](../../application/src/interactions.rs#L2492). |
| Selection and navigation | Compare [Case selection](../../web/crates/case/src/case_viewport/selection.rs#L17) with [finding navigation](../../web/crates/ui-model/src/finding_navigation.rs#L199). Share only matching operations on selection signals below workspaces. | Keep domain-specific target resolution and sync direction. Drop this change if it needs another generic adapter or a sideways workspace dependency. |

### D. CAD, workers, renderer and export

1. **Make impossible CAD cache states unrepresentable.** [Both constructors](../../cad/wasm/src/model/generated/cache.rs#L423) pass an exact model. [Lookup and replacement](../../cad/wasm/src/model/generated/cache.rs#L196) still account for mesh-only entries. Require the model, retire those branches and retain the optional display mesh. A cold analysis entry may lack tessellation. Test cold analysis followed by preview, exact model reuse, [cold STEP bytes](../../cad/wasm/src/model/generated/tests.rs#L504), [export isolation](../../cad/wasm/src/model/generated/tests.rs#L982) and warm retention. Keep separate export ownership.
2. **Use one binary preview reader.** [Parametric tests](../../web/crates/worker-host/src/accepted_mechanical/parametric.rs#L253) implement a 53-line decoder. [Production decoding](../../web/crates/worker-host/src/accepted_mechanical/preview_packet.rs#L119) is CAD-feature gated. Reuse its byte reader without enabling CAD in mechanical-only builds. Keep an independent literal packet for UTF-8 padding, missing versus empty edges, malformed lengths and float buffer shape. Retain [ordered delivery](../../web/crates/worker-host/src/accepted_mechanical.rs#L630) and the distinct parametric no-send-on-error case.
3. **Share renderer decisions at the upload boundary.** [Whole scene](../../renderer/src/wasm/render/scene_sync.rs#L311) and [patch](../../renderer/src/wasm/render/scene_sync.rs#L503) paths decide whether uploads and feature edges can survive. Share that decision for unbatched uploads. Keep candidate consumption, batch promotion and slot order local. Verify material-only changes, equal positions with [different split edges](../../renderer/src/wasm/live_preview_tests.rs#L3066), and explicit lines added then cleared through both paths.
4. **Keep a single cap algorithm.** [Typed meshes](../../renderer/src/contact_shadow.rs#L373) and [raw buffers](../../renderer/src/contact_shadow.rs#L521) duplicate validation, ordering, weights and traversal setup. Keep typed index access and fallbacks. Require bit-identical grids for indexed, unindexed, invalid and sub-pixel cases. Check WASM size and the rendering hot path before accepting an abstraction.
5. **Remove a second KiCad lexer.** [Generator output](../../core/crates/artifact/src/artifact/kicad/generation.rs#L91) has structured expressions before [serialization](../../footprints/src/export.rs#L39). Carry arc presence per output form from the tree and retire [the string scanner](../../core/crates/artifact/src/artifact/kicad/generation.rs#L171) if the interface stays smaller. Preserve model-path rewrites, source-span upgrades and [final validation](../../core/crates/artifact/src/artifact/kicad/output.rs#L210). Test a label containing phantom arc text, quoted node head, modern mid-point arc, malformed legacy angle and [recorded export parity](../../core/crates/artifact/src/artifact/source.rs#L1216).

Keep authored PCB exact geometry, fast mesh preview, independent STEP measurement and worker-side validation distinct. Sharing data types across trust boundaries is useful. Having the generator compute its own expected result makes the test weaker. The old duplicated CAD qualification types already moved into [contracts](../../contracts/rust/src/qualification.rs) in `865736acb`. Retain [consumer validation](../../web/crates/worker-host/src/cad_qualification.rs#L432).

## 3. Deletion inventory and product decisions

These spans had no identified live repository consumer or only obsolete tests. Check exported APIs, feature gates and the compiler before removal. Measurements cover named spans, exclude some imports and plumbing, and precede replacement assertions.

| Candidate | Gross code lines | Retain or prove |
|---|---:|---|
| [Old inspector commit resolver](../../web/crates/layout-core/src/component_inspector/layout_component_edits.rs#L718) and obsolete portions of two mixed tests at 873–882 and 905–937 | 90 | Keep nudge and position paths. Carry transaction identity, foreign-board rejection and unchanged motion to [the live resolver](../../web/crates/ui-shared/src/position_inspector.rs#L61). Exercise actual matrix membership in [its tests](../../web/crates/ui-shared/src/position_inspector/behavior_tests.rs#L44). The old optional-axis contract differs. |
| [Case profile rows](../../web/crates/case/src/mechanical_projection.rs#L397), [callback state](../../web/crates/case/src/mechanical_settings/state.rs#L345) and [extraction port](../../web/crates/case/src/mechanical_profiles.rs#L22) | 143 | [Parts](../../web/crates/parts/src/parts/mechanical_profile.rs#L415) owns extraction. Keep [process and stabilizer rows](../../web/crates/case/src/mechanical_settings/sections.rs#L256). The [empty-board test](../../web/crates/case/src/mechanical_projection.rs#L932) exits before the intended filter. |
| [Proposal resolver](../../web/crates/runtime/src/runtime/sources.rs#L56) and [synchronous export wrapper](../../web/crates/ui-model/src/mechanical_export.rs#L76) | 65 | Preserve accepted-snapshot resolution, worker requests, cached-only UI paths and export readiness. |
| [Default mount-band wrapper](../../core/crates/mechanical-base/src/mechanical/keepouts.rs#L715) | 20 | Remove the unused false-default forwarder and update references in comments. Keep the [live mode-aware path](../../core/crates/mechanical/src/mechanical/live_interference/types.rs#L580). |
| **Named first pass** | **318** | Verify net change after compiling affected consumers. |

**Hold these for product verification.** Missing call sites can mean lost functionality. They are excluded above.

- **Layout rail.** [The sole overlay caller](../../web/crates/layout/src/workspace/scene/overlays.rs#L193) supplies no renderer, so [the picker](../../web/crates/layout/src/objects/layout_anchor_pick.rs#L221) exits before its button. [Projection and dock observation](../../web/crates/layout/src/workspace/scene/stage_3d.rs#L299) remain. `881286920` removed the interaction and view modules. The [design](../../DESIGN.md#L468) still specifies the rail. Check mounted matrix and independent-part selection in 2D and 3D, hover, drag, Anchor, Escape and one Undo. Decide whether to reconnect or retire the entire surface with its obsolete state. Keep inspector picking, nudge admission, grid step and any shared transforms. The [old helper](../../web/crates/layout-core/src/handle_rail.rs#L73) alone is 178 lines including registration and tests.
- **Parts and mirror exceptions.** The [chooser](../../web/crates/parts/src/parts.rs#L189) lost its visible mount. Its [Only this half action](../../web/crates/parts/src/parts.rs#L175) appears to be the sole UI producer. Exercise the current route through [placement](../../web/crates/layout/src/part_placement.rs#L818), persist the exception and reopen. Keep the shared layout selector.
- **Pair review.** [Projection and option builders](../../web/crates/case/src/mechanical_pair.rs#L67) and [reviewed changes](../../web/crates/case/src/mechanical_pair.rs#L504) appear test-only after `7edc374b0`. [Fingerprint validation](../../web/crates/case/src/mechanical_settings/state/request.rs#L187) still has a consumer. Verify Local, Omit, Rejoin, stale review, attribution and Undo before removing any path.
- **Firmware positions.** `91bdb02fe` removed an admission caller. [Projection and edit admission](../../web/crates/runtime/src/firmware_position_projection.rs#L27) span 174 lines plus 123 lines of dedicated fixture and projection testing. Keep [plan identity](../../web/crates/ui-model/src/wiring.rs#L5) and the board-versus-visit checks. Verify hardware position bindings, matrix order, stale identity, half switching and [firmware readiness](../../web/crates/workspaces/src/zmk_firmware_export.rs#L66) at the surviving UI. Layer binding editing alone does not establish parity.
- **False positive to keep.** The Rust-only inventory also flags [the exported offline entry point](../../web/crates/offline-worker/src/service_worker.rs#L147). [Generated JavaScript calls it](../../scripts/build-web.py#L367). A solitary Rust identifier is a lead, never sufficient proof of dead code.

## 4. Test reduction with stronger evidence

The exact-repeat count rose from **6,894 to 15,987** (2.39% to 3.00% of the tree). The portion classified as tests rose from 3,299 to 11,261, accounting for 7,962 of the 9,093 additional repeated lines. Across all Rust, 8,501 match an earlier block in the same file, 2,939 another file in the same path group and 4,547 another group. Start with local repetitions before introducing shared dependencies.

A separate syntax scan found **289** immediately test-annotated functions with at least 100 code lines among 3,731 candidates (44,788 lines in aggregate), including **46** of at least 200 lines. Mechanical and Case account for 121 of the 289 and 20,250 lines. Size is a way to select review candidates. A long trajectory through a real session can be stronger than many isolated examples.

| First files to revisit | Current code / repeated | Consolidation that preserves the contract |
|---|---:|---|
| [Case draft tests](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L1977) | 4,873 / 569 | Share the 82-line linked/local/omitted pair setup repeated at [2266](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L2266). Keep different poses, real peer collision versus missing clearance, and instant versus deferred outcomes. |
| [Core draft tests](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L4570) | 6,213 / 430 | Extend [split_pair_rigid_fixture](../../core/crates/mechanical/src/mechanical/live_interference/test_support.rs#L370) to set wall thickness before deriving shared construction. Keep asymmetric batteries, exact persisted boss spans, local IDs and opposite-half mapping. |
| [Settings tests](../../web/crates/case/src/mechanical_settings/tests.rs#L2355) | 5,082 / 345 | Remove the two weak checks below after transferring the cases. Reuse existing [Case test support](../../web/crates/case/src/test_support.rs) for controller and DOM setup. |
| [Gasket tests](../../core/crates/mechanical/src/mechanical/tests/gasket_tests.rs#L356) | 3,184 / 323 | Reuse gasket and contour input builders across variants. Keep plate versus PCB seating, seam, independent cuts and travel assertions separate. |
| [Case viewport](../../web/crates/case/src/case_viewport/tests.rs#L293) | 1,279 / 311 | Share scene identity and gesture setup across drag, cancellation, gasket selection and failure. Preserve signal lifetimes, per-test DOM disposal and distinct error attribution. |
| [Ports](../../core/crates/mechanical-base/src/mechanical/ports/tests.rs#L795) | 2,041 / 230 | Table-drive the three near-seam, near-roof and printable-floor inputs. Keep independent expected Z limits, untouched lower shell, empty findings and the separate multi-port case. |
| **Six files** | **22,672 / 2,208** | Repeats are a subset of the global scan. |

**Replace these tests or assertions first**

| Weak evidence | Replacement and failure it must catch |
|---|---|
| [Mount-style fingerprint](../../web/crates/case/src/mechanical_settings/tests.rs#L2470) checks a locally formatted debug string. | Move the mount-style change to [the real fingerprint control](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L790). Omit mount style in [production](../../web/crates/case/src/case_viewport/placement_session.rs#L74) as a mutation. Retain rejection of stale Apply after Undo. |
| [Disc pitch](../../web/crates/case/src/mechanical_settings/tests.rs#L2875) translates the centers in [a test helper](../../web/crates/case/src/mechanical_settings/tests.rs#L2661). One center also suffices for an empty adjacent-pair loop. | Run the 8 mm example through [actual movement](../../web/crates/case/src/case_gesture_math.rs#L874), require at least two centers, assert displaced center and exact expected spacing. Mutate pitch recomputation. |
| [Split 42 coverage](../../web/crates/workspaces/src/demo_projects/tests.rs#L1030) checks a mathematical partition independently of registered filters. | Make the real shards consume one partition description. A repeated second shard in place of the third must fail a multiplicity check. Preserve per-demo filtering and parallelism. |
| [Discarded fit](../../core/crates/mechanical-compilers/src/resolve.rs#L2291) and [second solve](../../core/crates/mechanical-compilers/src/resolve.rs#L2344) build the same context for different maps. | Drop the discarded solve or make the first map an explicit negative control. Keep the exact protected-corridor finding. A missing corridor must fail. |
| [Browser tour meta-tests](../../scripts/test-run-drag-browser.py#L452) and [source lookup](../../scripts/test-run-drag-browser.py#L647) search for a message and a call in Python source. | Verify that stationary camera data and leaked edit handles actually fail the tour. Preserve the real mounted camera displacement, Escape and hidden-handle controls. A comment containing the expected text should never make a test pass. |

Other opportunities include [active export cancellation](../../web/crates/runtime/src/runtime/case_reliability_tests.rs#L1015) and [waiting cancellation](../../web/crates/runtime/src/runtime/case_reliability_tests.rs#L1089). Share the worker and gate setup, retain opposite liveness results. Keep wire fixtures and real typed engine workflows at their respective boundaries. Avoid changing the independent [CAD geometry oracle](../../cad/core/src/layered/tests/oracle.rs), externally recorded outputs or per-part nominal dimensions just to lower counts.

## 5. Process and controls

The [minimalist test rules](../../CODING_STANDARDS.md#L169) landed on Nov 25. The [discovery, geometry and WASM checks](../../CODING_STANDARDS.md#L198) arrived on Dec 15. The growth predates the latter. Existing rules already call for deletion on cutover, one test owner per invariant and shared fixtures. The missing evidence is what was actually retired and whether a regression is still detectable. [Registration](../../scripts/check-core-tests.py#L32) and [execution guards](../../scripts/check_native_tests.py) answer different questions from redundancy or assertion strength.

**Changes to the workflow I recommend**

1. At feature start, identify the existing model, decision owner, editable state and one test that would fail. Assign one person or lane to the shared input shape before independent implementation begins. Add a new layer only for a distinct lifetime, authority or execution boundary.
2. At integration, compare against the base before the **whole** feature. Record net other Rust, test Rust and scripts, deleted symbols, remaining callers, and any behavior that has two owners. For a large change, name its central invariant and why each additional boundary test is necessary. The 500-line threshold here is an audit selection, not a proposed failing CI rule.
3. For a review finding, first make the narrowest existing control fail. Add another test only when the old one cannot represent the defect. Preserve exact operation order, identity, multiplicity, persistence and teardown. For a removed test, record the surviving assertion and a mutation or counterexample. Keep discovery lists even if a table legitimately replaces multiple test names.
4. Keep Python focused on browser and tooling failures. [Drag tours](../../scripts/run-drag-browser.py#L1430), their [unit harness](../../scripts/test-run-drag-browser.py#L466) and [workspace benchmark](../../scripts/bench-workspaces.py#L53) grew by a combined 5,252 physical lines. Consolidate the observer installer with [the boot version](../../scripts/bench-workspaces.py#L418), preserving buffered startup, warm clears and post-paint attribution. Preserve [all distinct browser lanes](../../scripts/check.py#L130), real worker/DOM/IndexedDB coverage and [native workflow ownership](../adr/0021-test-real-workflows-natively-and-browser-behavior-mounted.md). Mock call order alone cannot establish browser behavior.
5. Repair the counter before relying on per-category budgets. A [test-only parameter](../../core/crates/engine/src/dispatch.rs#L431) causes the subsequent production body through line 610 to be classified as test. Conversely [the test-only STEP module](../../cad/core/src/lib.rs#L42) has 2,859 lines classified as other Rust across its root and four descendants. Add controls for conditional parameters, out-of-line modules, nested paths, mixed test-support features and a pure file move. Recompute both endpoints with the same counter before comparing categories.

### Order of work and acceptance

| Order | Bounded change | Evidence before moving on |
|---|---|---|
| 1 | Verify the four deletion rows and transfer weak assertions. Start with profiles, old resolver and wrappers. | Repository callers and public surface checked, removed names absent, focused native and WASM checks, explicit test-ID mapping. Keep product holds separate. |
| 2 | Consolidate the six test files locally and replace source-text tests. | Discovery diff, named surviving controls, positive baseline and targeted mutation failures. Report net lines including new builders. |
| 3 | Resolve A1 and A2 independently, then B1, B2 and B3 in that order. | First characterize disagreement. Require no unrelated acceptance changes, parity through edits, exact output, asymmetric peers, history and reopen. Geometry review required. |
| 4 | Take one lifetime change at a time in C. Start with duplicate render reads. Leave cache unification until eviction tests exist. | Supersession, worker cancellation, warm retention, mounted navigation, real storage failures and release measurements on representative boards. |
| 5 | Take independent D changes. Start with CAD cache type and packet reader. | Exact STEP and mesh controls, feature-isolated builds, worker transfer, GPU output, WASM size and latency. No new cross-workspace dependency just to share code. |
| Parallel investigation | Reproduce the four product holds before deciding their fate. | Visible entry point, commit, cancel, Undo, save and reopen where applicable. Preserve the documented feature or record an explicit product retirement. |

For implementation, follow the [build lock and cleanup rules](../../AGENTS.md), list and run discovered tests for the affected packages, and use [mutation-check](../../scripts/mutation-check.py) with a passing baseline and verified restoration. Check modified worker code on its actual WASM feature combination. Run the repository’s selected gates and the full integration gate at the appropriate stage. Require a net reduction for a refactor including helpers, with separate reporting for correctness repairs. Stop if the replacement obscures a unique contract, duplicates lifetime management, or costs more than it removes. No blanket percentage target.

## Evidence and limitations

- Measured tracked `.rs` blobs at each snapshot, excluding paths under `docs/`, dot-prefixed roots and `/vendor/`. Applied [the same comment counter](../plans/clean-slate-reduction/check_reduction.py#L86) and [test-path and conditional rules](../plans/clean-slate-reduction/check_reduction.py#L197) to both sides. Other Rust includes examples. File counts went from 909 to 1,360. This is a source inventory, not a count of what a given binary compiles.
- Reproduction for the ledger starts with `git log --first-parent --diff-merges=first-parent --raw --no-renames --no-abbrev a16729a2d..f65748757`. For each changed Rust path count the old and new blobs with the same classifier, treating absence as zero. Sum signed differences by commit. Parent one owns the baseline, so a merged branch is not counted again. The leading area is the largest sum of absolute net file changes grouped by the first three path components under crates and first two elsewhere. Generic merge subjects use the second parent title as a clue, flagged in the CSV. Octopus merge titles and topic labels cannot apportion individual subfeatures. Tests and implementation can move between buckets without changing total size.
- For repeat counts, sort paths, strip comments, trim outer whitespace, skip blank lines and compare consecutive eight-line windows exactly. Check content on hash matches. Count each covered line of a later occurrence once, including same-file repeats. The attribution to one file depends on path order. This misses renamed or structurally equivalent logic. The public-function screen looked for a single occurrence of a name in comment-stripped Rust and a body of at least 20 lines. Treat that narrow check as a prompt to inspect consumers, including generated bindings. It cannot establish reachability or rule out other dead code. The syntax scan used `ast-grep` Rust function items immediately preceded by a literal test or wasm-bindgen test annotation. It can miss stacked attributes or macro-generated cases and includes conditional source. It is not test discovery.
- Reviewed architecture, ADRs, relevant commit history, selected callers and tests across all major paths. Inspection of individual functions was risk-based. No production edits, builds, test execution, mutation run, browser verification, benchmark or release-size measurement formed part of this audit. Candidate savings remain unverified.
