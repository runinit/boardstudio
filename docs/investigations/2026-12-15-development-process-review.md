# Why BoardStudio grew and how to avoid repeating it

**Process review · 15 December 2026 · Local dev, `a16729a2d..f65748757`**

**Pause the proposed reduction batches.** The main risk is assigning people to improve files before deciding which behavior, implementation and independent checks should survive. That can produce three well-tested refactors that preserve all three versions of the same decision. Make the first experiment small enough that we can tell whether the approach works.

The [architecture audit](2026-12-15-architectural-reduction.md) measured +244,390 net Rust code lines in three weeks. This review asks how work was commissioned, implemented, reviewed and retired. Some of that increase represents substantial new product scope. Git can demonstrate repeated work and its timing. It cannot give a reliable percentage attributable to agents, establish who wrote each line, or tell us what a team using another process would have shipped.

## Verdict on the six hypotheses

| Hypothesis | Finding | Most useful change |
|---|---|---|
| Each feature gets new infrastructure | **Concentrated in large changes.** 20 of 85 single-parent `feat` changes added a Rust path, a type name and a test name together. Those 20 contributed 55% of that group’s net growth. | Review the cost of introducing a new shared data shape and how many callers must reconstruct it. |
| Existing tests seldom get extended | **The frequency claim is wrong.** 475 changes edited existing test bodies and 479 introduced test names. New tests were longer, and most of the surviving increase came from them. | Decide the assertion and its owner before choosing a new test, fixture or harness. |
| Parallel work generates duplication | **A real failure mode, weak evidence as the main cause.** Two branches independently wrote a body ID matcher. Equally clear duplication happened on a single line of history. | Define shared operations before concurrent edits. Check for surviving copies after integration. |
| Reviews mostly add code | **Yes in absolute terms.** 54 of 63 explicitly review-related fixes grew. Other fixes also usually grew, and review changes covered more files. | Require a reproducible counterexample and check whether an existing test can catch it. Keep independent review. |
| Extraction gets counted as reduction | **Confirmed measurement risk.** The completed Waves 8–13 improved hotspot metrics while adding 2,462 Rust lines. | Report decomposition and deletion separately. Measure the whole feature through final cleanup. |
| Superseded implementations survive | **Confirmed.** One old resolver acquired three test calls after losing its UI caller. Two other obsolete APIs survived their last visible users. | Verify who calls each old entry point in production and who exercises its replacement. |

## 1. Feature scope and the cost of changing a model

Of 85 single-parent Rust changes beginning with `feat`, 48 introduced a struct or enum name, 30 introduced a Rust path, and 57 introduced a test name. Thirty-one introduced neither a type name nor a file. The 20 that did all three added **27,441 of 49,520** net lines. These are indicators of scope. A data type can express necessary design intent. A new file can simply be a move. This category excludes feature work with other subject formats and feature merges.

**A concrete example is battery placement.** The [original outcome](../plans/case-simplification/09-battery-fit-and-enclosure-height.md#L5) was to make a battery fit under a switch when possible, show the resulting height and explain failures. The same plan also scoped a height limit, search, an optional map, a section view and a manufacturing option. Those have real costs and distinct acceptance criteria. Treat each as a product decision when estimating the fix.

| Consecutive changes from `c5f8056cc^1` through `ecdec76b6` | Other Rust | Test and support | Total |
|---|---:|---:|---:|
| Search, height map and section implementation in Core and Case | +4,523 | +2,103 | +6,626 |
| Browser coverage commit and first two review fixes | +547 | +995 | +1,542 |
| Four further corrections including browser checks | +47 | +287 | +334 |
| **Nine commits** | **+5,117** | **+3,385** | **+8,502** |

Outside Rust, the browser driver and its Python tests each grew by 219 physical lines in that interval. The [plan already specifies a shared solve](../plans/case-simplification/09-battery-fit-and-enclosure-height.md#L26). There is a [shared solver](../../core/crates/mechanical-base/src/mechanical/battery_fit.rs#L1201), yet [drag](../../core/crates/mechanical/src/mechanical/live_interference/types.rs#L238), [search](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L2455) and [map sampling](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs#L2589) assemble its inputs separately. Review where inputs are constructed, who excludes retired hardware, and who restores temporary geometry. Checking that all callers invoke the same solver would miss this.

Then the flat floor pocket commit `0502e5c81` touched **52 Rust paths**. Twenty-two changed by three physical lines or fewer. It added **83 occurrences of `recess_in_floor: false,` across 28 files**. A single new option forced widespread edits even where the new behavior was irrelevant. See the [live fixture examples](../../core/crates/mechanical/src/mechanical/live_interference/tests.rs#L449). This is a concrete cost of repeated construction. Use existing fixture defaults for unrelated inputs and keep explicit values for eligibility, serialization, geometry and backwards compatibility.

## 2. The test suite grows through the size of new scenarios

Across 890 first-parent changes touching Rust, **283 both introduced and edited tests**, 196 only introduced them and 192 only edited existing ones. The other 219 did neither by this screen, including deletion-only work. Editing includes mechanical field updates. A change to an existing test does not prove a new assertion.

| Source scan | Baseline | Tip |
|---|---:|---:|
| Annotated functions identified | 2,096 | 3,765 |
| Code lines including test annotation | 69,149 | 174,137 |
| Median lines per function | 25 | 34 |

By name, 2,165 functions at the tip were absent at the start. They account for **117,650 lines**, with a median of 40. The 494 functions under names absent at the end had 12,545 lines, with a median of 20. For names seen at both endpoints, all bodies together changed by about **−117 lines**. Renaming and splitting shift functions between groups. These estimates exclude most helper code and differ from the architecture audit's broader test-path classification. They establish where to look, without implying redundant coverage.

The [stock and clearance solver test](../../core/crates/mechanical-base/src/mechanical/battery_fit.rs#L2168) and [pocket compiler test](../../core/crates/mechanical-compilers/src/compilers/sculpting/tests.rs#L2168) each run a large scenario matrix. Keep exact expected gains and refusal decisions at the solver. Keep emitted cuts, independent geometry, DFM and the absence of a cut when refused at the compiler. Reuse the inputs where practical, never the function computing the expected answer. Distinct seams can warrant a thin end-to-end example.

**A local precedent worth repeating.** The five consecutive test consolidation merges `053b013f6..33faff7b7` removed **1,771 net Rust lines** (−1,788 test/support, +17 other). The scan found 192 edits to existing bodies with no detected test name additions or losses. They introduced [Case support](../../web/crates/case/src/test_support.rs#L124) and [live interference support](../../core/crates/mechanical/src/mechanical/live_interference/test_support.rs#L370). The Case merge alone added a 620-physical-line support file and reduced Rust code by 785 lines overall. The five merges also added 104 net physical lines across Python scripts. A new helper can pay for itself. Test-name stability cannot prove assertion strength.

## 3. Distinguish parallel duplication from repeated work on one branch

I replayed the Rust history one integration at a time. At the tip, **4,636 distinct eight-line patterns** occurred more than once. Of those, 835 remained duplicated throughout. For the other 3,801, the most recent change that brought the pattern from fewer than two copies to at least two broke down as follows.

| Copies just before duplication | Single-parent change | Merge | Total |
|---|---:|---:|---:|
| One already present | 1,030 | 834 | 1,864 |
| None present | 1,080 | 857 | 1,937 |
| **Total** | **2,110** | **1,691** | **3,801** |

These are overlapping text patterns. They are neither independent incidents nor the number of lines one can delete. A merge hides intermediate edits and a single-parent change can include squashed parallel work. Existing copies could be found by searching the base. Simultaneous introductions also require comparing the integrated diff against itself.

**Independent branch check.** I found 165 two-parent integrations with divergent histories, changes to Rust on both sides since their merge base and a resulting Rust change against the first parent. Of those, 149 touched disjoint Rust paths. Only four of the 149 introduced an identical eight-line window on both sides that was absent from the common base.

* `c993a2a3b` is a clear example. Mechanical sculpting and CAD layered geometry independently added an `op_id` match over the same `BodyOp` variants. Later work removed the local functions and consolidated [identity on the type](../../contracts/rust/src/case.rs#L412). Owning identity in the contract would have prevented the two matchers.
* `737314b53` shared a closure-edit assertion shape, `8738f8b27` a port cutout predicate and `f5f2d633f` coordinate literals. These alone do not establish redundant behavior. Different layers can legitimately check the same observable output.
* The other 16 had overlapping paths. Five showed a common new window, including a large reconciliation with upstream (`053b013f6`). Shared edits to the same files can describe the same change arriving by two routes. Counting them as independent inventions would distort the result.

**Sequential counterexample.** `3bdec3a2a` is an ancestor of `ecfc64741`. The latter repeated an 82-line setup beginning around [1977](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L1977) and [2266](../../web/crates/case/src/case_viewport/placement_draft_tests.rs#L2266) in the same file. The earlier setup was available. One test checks a real partner collision and the other missing clearance. Share construction, keep both outcomes. Limiting concurrent agents would not by itself address this case.

The answer is to parallelize independent decisions. Keep work on a shared operation together until its inputs and responsibility are settled. The [routing guide](../agents/model-routing.md#L7) already separates tightly coupled work. File disjointness is insufficient when two files encode the same policy.

## 4. Review fixes are additive, and the comparison group matters

The prior 101-subject screen included branch labels such as `review/case-generation-reliability` and product features involving “findings”. For a closer comparison I restricted this analysis to single-parent Rust changes beginning with `fix`, then separated subjects containing the whole word “review” or “re-check”.

| Measure | Review mentioned | Other fixes |
|---|---:|---:|
| Changes | 63 | 132 |
| Grew in total Rust | 54 (86%) | 108 (82%) |
| Median Rust paths touched | 9 | 3 |
| Median net lines | +153 | +42 |
| Median net lines when touching 3–5 paths | +70.5 (12 changes) | +67 (26) |
| Median net lines when touching 6–12 paths | +153 (29 changes) | +209 (35) |
| Introduced at least one test name | 47 | 57 |
| Edited at least one existing test | 45 | 81 |
| Net tests and support | +11,398 | +15,904 |
| Net total | +17,861 | +22,977 |

The apparent size difference shrinks or reverses in those two bands. The samples differ in underlying complexity and the number of issues bundled together. Some other fixes will also follow reviews. **This is weak evidence for cutting reviews and strong reason to separate the behavior being corrected from the support code it attracts.**

In the battery example, `876d899cb` and `7a7de3390` jointly added 1,542 lines, 995 in tests/support. They address real failure modes including [HashSet order affecting placement](../../core/crates/mechanical-base/src/mechanical/battery_search.rs#L1659), [search fallback past blocked finalists](../../core/crates/mechanical/src/mechanical/live_interference/placement_draft_tests.rs#L6149) and [an off-cut corner determining global depth](../../core/crates/mechanical/src/mechanical/live_interference/battery_section.rs#L1473). The [UI dimension bracket](../../web/crates/case/src/mechanical_settings/battery_section.rs#L849) has a separate display obligation. Have reviewers state what observable result is wrong and which existing scenario could expose it. Let the implementer choose the smallest effective test. Ask for a new harness only where the existing one cannot reach the failure.

## 5. A decomposition can succeed while total maintenance grows

Of 128 Rust-touching `refactor` subjects, 77 grew and 48 shrank. Together they removed 9,701 net lines, comprising −11,638 other Rust and +1,937 tests/support. The 49 subjects also mentioning decomposition, splitting, extraction or modularization added **5,698** lines, including 424 in tests. Forty grew and eight shrank. The remaining 79 removed 15,399 in aggregate. The groups are descriptive and can include portions of the same migration.

There is a better bounded example than subject matching. The [Waves 8–13 closeout](../plans/gortex-refactor-waves-8-13/plan.md#L142) records three files above 1,500 production physical lines becoming zero, and 45 top-level renderer fields becoming five groups. Across its exact range `b83f3cbe4..6c625b172`, 41 commits added **62 Rust files and 2,462 code lines**, including 180 test/support lines. Those structural goals were achieved. They did not establish a reduction in the amount of code.

By contrast the [Case simplification plan](../plans/case-simplification/07-track-5-ui-and-mechanical-simplification.md#L8) estimated 1,550–1,920 fewer production lines. Its two immediate integration commits `aa58a9fe6` and `e0c8d5717` removed 856 other Rust lines and added 192 test/support lines, a net reduction of 664. This comparison covers the two merges only and uses an approximate classifier. It shows why estimated gross savings, production deltas and total delivered size should be reported separately.

The [existing reduction script](../plans/clean-slate-reduction/check_reduction.py#L471) can make tests advisory. That is useful for new correctness coverage, but a production-only result cannot certify the net size of a reduction. Report the combined number alongside the split. Never charge a necessary bug fix to a refactoring quota.

## 6. How obsolete code gets protected by new tests

1. On Nov 25, `fda14866f` replaced Layout’s old inspector with a re-export of the shared inspector. The [old resolver](../../web/crates/layout-core/src/component_inspector/layout_component_edits.rs#L718) remained.
2. On Nov 26, `83da61d4e`, a test reset, added calls at [874](../../web/crates/layout-core/src/component_inspector/layout_component_edits.rs#L874), [905](../../web/crates/layout-core/src/component_inspector/layout_component_edits.rs#L905) and [928](../../web/crates/layout-core/src/component_inspector/layout_component_edits.rs#L928). Those are its only observed callers at the tip. This could make a subsequent dead-code review appear riskier than it is.
3. The [live resolver](../../web/crates/ui-shared/src/position_inspector.rs#L61) takes both coordinates. Its [existing tests](../../web/crates/ui-shared/src/position_inspector/behavior_tests.rs#L57) cover displacement, unchanged motion and foreign membership. Preserve transaction identity on this path, keep the separate nudge and typed-axis assertions and check matrix membership. Avoid recreating an obsolete optional-axis API to preserve a test.

Two other cuts left the [proposal resolver](../../web/crates/runtime/src/runtime/sources.rs#L56) and [synchronous export wrapper](../../web/crates/ui-model/src/mechanical_export.rs#L76) behind after call removals in `8b3982fd5` and `f7a7779bc`. Check external entry points before deletion. For contrast, `f9b960ca8` and `fdaa48568` retired old preview paths in consecutive changes, removing 5,182 Rust lines combined. The [delete-on-cutover rule](../../CODING_STANDARDS.md#L25) already exists. The missing step in the inspector case was checking the production caller when accepting new tests.


## What should change before implementation

**I would replace the sequencing in the [proposed campaign](../plans/architectural-reduction/plan.md#L5).** I grouped draft classification, live battery inputs and two layers of tests into one assignment. Another bundled closure validation, compiler recovery and unrelated ports fixtures. The coordinator would have edited Layout, browser tools, snapping and KiCad while integrating those changes. The second batch groups unrelated cache and asynchronous lifecycle changes. This would make a regression difficult to attribute and encourage each owner to finish a local checklist.

The [standards](../../CODING_STANDARDS.md#L169) already require one owner per invariant. The [orchestration guidance](../../.agents/skills/multi-wave-orchestration/SKILL.md#L52) already assigns cross-cutting cleanup at integration. Use the existing brief and review to make those rules observable. I would introduce no new framework, CI gate, permanent report generator or recurring paperwork for this experiment.

### Proposed experiment

1. **One replacement.** Trace the Layout inspector from the visible action to the commit. List the live call and which old assertions still matter. Exercise the existing shared resolver test with a wrong transaction ID as a deliberate mutation. Confirm the failure comes from that assertion and restore the code. Only then remove the obsolete resolver and obsolete portions of the mixed tests. Leave the Layout rail and other uncertain features alone. Stop if any real caller requires the old semantics.
2. **One repeated fixture.** Use the 82-line Case example. Keep the two test names, geometry, real peer battery collision, missing clearance, distinct mounted state, Apply behavior and Undo. Share construction within the file first. A third consumer or a separate defect can justify a wider abstraction. Stop if the helper must encode the expected behavior or creates its own lifecycle.
3. **One behavior with two writers.** Characterize closure adoption and replacement separately, including wrong-kind input, explicit empty lists and missing values. Decide the intended acceptance behavior before sharing a writer. Count this as a correctness change if it alters acceptance. Resolve the different saved-position and live magnet policies separately.
4. **Only then expand.** Give the Core draft comparison one owner and verify all four consumers before taking on battery inputs. Pair the person changing a shared contract with the person consuming it. Parallelize only work whose decisions are independent. Hold cache consolidation until eviction behavior can be reproduced. Treat polling removal and renderer/CAD changes as separate changes with their own performance and lifecycle evidence.

### What a brief and review should answer

| Point in the work | Question | Evidence in the existing change description |
|---|---|---|
| Before starting | What user outcome or redundant decision are we changing? | One real caller, today’s owner, the surviving implementation and the smallest failing example. Separate new options and follow-on features. |
| Before splitting work | Can two owners independently invent the same input, matcher or fixture? | Name the shared operation and owner. Resolve overlap before assigning files. |
| During review | What regression would escape the current checks? | Show the failure. Prefer an existing scenario or table row where the boundary and expectations match. Preserve distinct test layers for history, transport, geometry and actual browser behavior. |
| At integration | What is gone, and can the replacement still fail correctly? | Compare production callers before and after, test discovery and changed assertions. Record real mutation results when transferring controls. Check the combined diff for new copies and leftover adapters. |
| When declaring success | Did we reduce maintenance, reorganize, fix behavior or add scope? | State the result by category. Count the full delta from before the first commit through integration, including helpers and scripts. Name any new ownership or persistence obligation and the reason it is worth keeping. |

For the first two experiments, success means fewer independent implementations or setup copies, lower total code after helpers, retained behavior and no unexplained discovery loss. No test quota. Keep geometry, browser, release and cleanup checks at the existing gates. If either experiment requires a broad new abstraction, stop and revisit the design before widening the campaign.

## Evidence and limits

* Used local Git with the same paths and comment counter as the [source inventory](2026-12-15-architectural-reduction.md#L195). No current online branch, work logs, author identity or model attribution was inferred. All comparisons use the first parent, with the branch analysis above as a separate diagnostic. Commit labels overlap other groupings. Do not sum different analyses.
* For each changed set of Rust paths, compared function names and whitespace-normalized bodies before and after. Counted literal `#[test]` and `#[wasm_bindgen_test]` with optional intervening single-line attributes, through a closing brace of matching indentation. Compared names across all changed paths to reduce move noise. Counted changed names once per change. At endpoints, counted individual functions. This heuristic can miss generated cases, unusual formatting and feature gates, and can conflate names in different modules. A sensitivity check without intervening attributes still found 472 introducing versus 469 editing changes. These are source estimates. Compiled discovery is a separate check.
* A new type means a struct or enum name absent from the old side of the changed paths, including test types. A new file means an added Rust path with rename tracking off. Groups use case-insensitive whole-word subject prefixes. The extraction subset also matches words starting with `decompos`, `split`, `extract` or `modulariz`. Review comparisons use a whole-word review match or the hyphenated re-check marker. The samples are observational, with no random assignment or matched product scope.
* Repetition tracking strips comments, trims each nonempty line and counts exact runs of eight lines, including overlaps. Track multiplicity over 1,142 changes and classify each repeated pattern at the tip by the last crossing from below two to at least two. The separate branch check subtracts windows already present anywhere at the merge base and intersects each side’s newly present windows. It excludes fast-forwards, multi-parent merges beyond two parents and integrations without Rust changes against parent one. It misses equivalent logic expressed differently and cannot see coordination in a squashed change.
* This is a review. The campaign was paused before implementation changes. Native discovery was collected for the root workspace and CAD WASM package. No application tests, mutations or benchmarks were run for this review.
