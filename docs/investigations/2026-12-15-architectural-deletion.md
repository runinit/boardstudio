# BoardStudio after the two reduction campaigns

15 December 2026 · Local dev at `9fdf33470`, before the review repairs · [Earlier inventory](2026-12-15-architectural-reduction.md)

**Keep the reductions. Stop the per-section queue.** Returning to the Dec 8 baseline of 447,614 Rust code lines would require removing **80,812** more. The largest concentration is mechanical and Case, responsible for 65% of that growth after accounting for a crate move. Test setup is a useful first experiment. A plan to remove 80–100k while preserving every capability still lacks evidence.

## What the campaigns bought

From `11eae8aed` to `9fdf33470`, the [repository counter](../plans/clean-slate-reduction/check_reduction.py#L333) reports −1,310 production Rust, −3,073 test/support Rust and −29 script lines. Including four new lines in the CAD smoke page gives **−4,408** across those categories. The campaigns removed 5.1% of the week's original 85,195 Rust increase. The first and last commits are 7h20 apart. At that observed pace, reversing the remaining increase takes about 135 hours. This is elapsed time, including verification and gaps, not a labor estimate.

Twenty times the Rust reduction is 87,660. Even removing **every** later eight-line repeat with constants ignored and **every** multiline test constructor in the scan would only touch 57,164 distinct lines. That leaves 23,648 to reach Dec 8 or 42,836 to remove 100k, before paying for any replacement. A requirement for 100k from tests alone would consume 45% of all test/support Rust. There is no evidence that much coverage is redundant.

## Where to look

Each path belongs to one row. Growth compares `742f9cd5d` to `9fdf33470`. The last column is the union of the two scans above. It measures code worth inspecting, including indispensable code. **No row is a deletion estimate.**

| Responsibility | Production | Tests/support | Growth | Test growth | Flagged |
|---|---:|---:|---:|---:|---:|
| Mechanical, mechanical-base, compilers and Case | 71,223 | 70,224 | +52,703 | +35,148 | 19,122 |
| Application, engine, runtime, host, workers and UI model | 45,650 | 26,765 | +6,148 | +3,135 | 7,307 |
| Model, contracts, artifact, mirror and KiCad source | 23,465 | 10,675 | +5,762 | +2,942 | 3,947 |
| CAD, renderer, body preview and shared 3D viewport | 51,241 | 33,093 | +5,531 | +3,258 | 6,214 |
| Kernel, modules and electronics | 23,779 | 7,941 | +5,447 | +2,476 | 2,786 |
| Layout, Layout Core, PCB, Parts, catalogue and workspaces | 65,929 | 24,698 | +2,149 | +2,201 | 8,530 |
| Other shell, shared UI, primitives, examples and facade | 16,083 | 7,665 | +1,308 | +218 | 1,771 |
| Core integration and support | 0 | 34,218 | +1,024 | +1,024 | 5,795 |
| Footprints | 10,312 | 5,465 | +740 | +505 | 1,692 |
| **Total** | **307,682** | **220,744** | **+80,812** | **+50,907** | **57,164** |

The mechanical directories grew 47,009 on disk. Fifteen files containing 5,694 lines of electrical, keymap and module code moved out of mechanical-base. Assign those old paths to their current owners and the growth becomes 52,703. Conversely, folding the two [new crate boundaries](../architecture.md#L21) back into Core would save almost none of their 6,068 lines. Other splits inside a row cancel in the totals.

## Decisions in order

**1. Pilot one placement workflow across test layers.** The [Core edit](../../core/crates/mechanical/src/mechanical/edit/tests.rs#L70), [draft](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L2822), [Case viewport](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L3970) and [settings](../../web/crates/case/src/mechanical_settings/tests.rs#L4106) suites contain 18,652 lines. Only 4,203 hit either scan. That makes 4,203 a useful challenge to a proposed 5k fixture cut in these four files. A larger cut needs to retire whole scenarios or replace other setup.

Start with the battery movement and fit cases in the two draft suites. The Core file calls `inputs_for_doc` 47 times. The viewport file contains 36 native runtime constructions, 37 calls to `open_project` and an existing `open_battery_project` helper. Group the repeated document, accepted scope and controller setup around the existing [Core battery fixture](../../core/crates/mechanical/src/mechanical/live_interference/test_support.rs#L183) and [mounted Case fixtures](../../web/crates/case/src/test_support.rs#L123). Keep dimensions, cable exit, identities and changed inputs visible. Avoid a new scenario language.

* Core owns the geometric permutations, exact values, 37° nonzero-origin parity, move-away-and-back and height-map comparison. A compiler result remains an independent expectation.
* Case owns blocked versus incomplete, stale scope, cancel, Apply, and panel and toolbar updates independently. A red obstacle can mask a broken fit check. A combined text search can miss a stale region.
* Keep [atomic Undo](../../core/crates/engine/tests/mechanical_through_engine.rs#L495), packet order and mounted browser behavior at their actual boundaries. Transfer an assertion only if breaking its cause fails at the surviving assertion.

**2. Make one draft comparison drive the remaining placement decisions.** [Case eligibility and commit](../../web/crates/case/src/case_viewport/placement_session.rs#L787) already share policy. Core already has [mount comparison](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L989). The remaining opportunity is to compute changed supports, rail pins/removals and newly materialized IDs once against the accepted draft. Consume that result in partner validation and [edit lowering](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L1285). Delete superseded traversals in the same diff. Keep floor-dependent heights in lowering and avoid allocating a complete edit batch on each pointer move.

The two owner files contain 4,352 lines, but most implement interaction and geometry. Require a before/after inventory of the traversals that disappear. Reject a new diff object that merely delegates to all the old paths. Preserve [removal only](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L2561), [pin without movement](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L3582), [reorder without materialization](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L4931), and battery plus suspension without authoring closures.

**3. Separate a potential behavior change from cleanup.** The [compiler](../../core/crates/mechanical-compilers/src/gasket/internal/closures.rs#L727) allows magnet offsets up to a geometry-dependent limit and checks the shifted land. The [live check](../../core/crates/mechanical/src/mechanical/live_interference/geometry.rs#L530) uses 0.01 mm for every closure. [Snap](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L1828) also estimates travel from neighbors. Trace one offset inside the magnet allowance but outside the screw allowance, then a neighboring region decoy. Establish whether the editor should deliberately be stricter. Only then share projection and eligibility. Preserve wall, land, keepout and diagnostics checks. No savings credited.

**4. Verify disconnected UI before retiring it.** The [old chooser and row](../../web/crates/parts/src/parts.rs#L145) plus [grouping and tests](../../web/crates/parts/src/parts/add_object_logic.rs) occupy 287 lines. The chooser has no Rust invocation in the scan. The [live library](../../web/crates/parts/src/parts/library_panels.rs#L56) dispatches [PartsInspector](../../web/crates/parts/src/parts/library_panels/footer.rs#L391). The [canvas center test](../../web/crates/layout/src/part_placement.rs#L1332) calls the old action directly. Verify search, placement destination, mirror-only placement and one live center read through the current UI. If any route is missing, treat it as a product gap. Otherwise transfer the center assertion and retire the chooser, private helpers, orphaned action arms and obsolete grouping tests. Keep PCB source placement and the shared layout selector.

**5. Batch small API retirements with their owners.** An identifier scan found 52 public functions with a single Rust occurrence totaling 724 lines, including the externally launched [offline worker](../../web/crates/offline-worker/src/service_worker.rs#L147). A narrower list has 212 lines in nine functions with no in-tree calls found.

* [InputGroupButton and InputGroupTextarea](../../web/crates/ui-primitives/src/ui/input_group.rs#L124), [FieldLegend and FieldSeparator](../../web/crates/ui-primitives/src/ui/field.rs#L84), [EmptyMedia](../../web/crates/ui-primitives/src/ui/empty.rs#L68) and [TabsContent](../../web/crates/ui-primitives/src/ui/tabs.rs#L74) account for 176. Check the supported component surface, feature builds and generated props before deletion.
* [Unresolved scene grouping](../../web/crates/pcb/src/pcb_layers.rs#L106), [snapshot peek](../../web/crates/ui-model/src/store.rs#L461) and [zero-gasket forwarding](../../core/crates/mechanical-base/src/mechanical/resolver.rs#L181) account for 36. Retain resolved scene grouping, subscribed reads and gasket-aware clearance checks. Verify downstream exports and update the resolver's doc link at cutover.

**6. Preserve independent boundaries.** The [live proxy](../../web/crates/case/src/case_live_preview.rs#L1), [worker body packet](../../web/crates/worker-host/src/accepted_mechanical.rs#L325) and exact manufacturing geometry serve different latency and accuracy requirements. Combining their directories does not retire work. Likewise, the 34,218 Core integration lines grew only 1,024. Preserve independent file format and external-client proofs.

## What a product cut would actually buy

For scale only, five files for search, height maps and battery sections contain 5,778 lines. The entire [body-preview crate](../../core/crates/body-preview/src/lib.rs) contains 4,700. [Sculpting](../../core/crates/mechanical-compilers/src/compilers/sculpting.rs) and its submodules contain 4,312. Together those locations contain **14,790** lines including tests. Removing all three would sacrifice interactive guidance, low-latency preview and enclosure geometry, leave callers and persisted documents to handle, and still fall well short. These figures overlap the table. No product cuts are proposed or authorized. A fixed 100k mandate needs an explicit list of workflows that may change and a migration budget against the [product commitments](../../PRODUCT.md#L35).

## A faster decision cycle

Use one owner, one before/after comparison and one integration gate. Capture discovery and a passing baseline for the two draft suites first. Sample the most repeated setup, keep the test IDs, and count all added helpers. For any transferred check, demonstrate failure under a focused mutation and a restored pass. Stop after the pilot if no setup path disappears, a unique check weakens, or measured savings per elapsed hour do not improve on the previous campaign. Do not extrapolate from the best fixture to unrelated modules.

For incoming features, compare the whole branch against its pre-feature base at review. Name the abstraction or test path superseded by each new owner. Reuse existing cases for further values. A new end-to-end scenario should identify the failure that lower layers cannot catch. Record net production, tests/support and scripts separately, including fixes in the total. Preventing another week of comparable growth matters more than making existing files smaller.

## Measurement and limits

Count tracked Rust paths outside docs, dot-prefixed roots and vendor directories using the repository comment stripper and test classifier. The full recount and diff agree on total Rust. One line differs in its category across the two methods. Test classification is approximate. Separately, Tokei counted 18,293 Python code lines in scripts and CAD scripts, excluded from the Rust comparison.

For the 1,361 Rust paths in sorted order, compare file-local windows of eight trimmed nonblank code lines against all earlier windows, counting each covered later line once. Exact matches cover 14,179 lines. Replacing same-line quoted strings and decimal literals with placeholders raises that to 28,102, including 19,791 test lines. AST-grep Rust `struct_expression` spans of at least three physical lines cover 36,597 test code lines after nested spans are merged. Their overlap with the second scan is 7,535. Macros, aliases, punctuation, semantically different expectations and choices of window size limit both scans. They cannot cap gains from a genuine redesign.
