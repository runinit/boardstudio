# 09 — Battery placement and enclosure height

**Status** — Planned on 2026-12-13 against local `dev` at `9cd666591`. No implementation or validation claimed. This is a standalone handoff for a new thread. Recheck the starting revision and [repository instructions](../../../AGENTS.md) before coding. The execution tool, provider and work allocation are left to the next coordinator.

**Outcome** — Dragging a battery under SW9 should work when the enclosure can accommodate it. Show the resulting height before Apply. Explain what prevents a fit and how to fix it when the enclosure cannot accommodate it. Preserve the user's chosen XY position, angle, cable exit and construction settings.

**Delivery order** — Ship phases 1 and 2 as the first product milestone, with separate reviewable checkpoints. Follow with phases 3 and 4. Phase 5 covers new manufacturing geometry and requires a design decision before enabling it. All phases below are planned work. Proposed defaults are identified where product choices remain open.

## 1. Starting evidence and boundaries

These are source observations at the planning revision. Reproduce the reported SW9 case on an available board or construct a deterministic equivalent. The original screenshot and project are not fixtures. Record the board, switch type, dimensions, scope and pose used. A displayed overlap deficit is not a measurement of required vertical growth.

| Area | Current behaviour and handoff |
| --- | --- |
| [Battery geometry](../../../core/crates/mechanical-base/src/mechanical/battery.rs), [keepouts](../../../core/crates/mechanical-base/src/mechanical/keepouts.rs) | Reuse the rotated cell and cable envelope, underside projection, indexed switch ceiling query and existing overlap tolerances. The ceiling currently considers switch pins and hotswap sockets. |
| [Compiler resolution](../../../core/crates/mechanical-compilers/src/resolve.rs), [datums](../../../core/crates/mechanical-base/src/mechanical/datums.rs) | `resolve_battery_and_datums` combines occupied depth, effective battery height, wedge gain and ceiling. `EnclosureDatums::solve` accounts for foam, bottom thickness and gasket travel. Resolution refreshes the battery's final Z range. Preserve the order and existing diagnostics. |
| [Live lowering](../../../core/crates/mechanical/src/mechanical/live_interference/lowering.rs), [draft evaluation](../../../core/crates/mechanical/src/mechanical/live_interference/placement_draft.rs) | Lowering assumes a flush cell. The flat proxy does too. The sloped proxy uses a plane. `swap_battery` changes XY while retaining saved Z. This can make the dragged cell, other draft items and final build disagree. |
| [Model and live context](../../../core/crates/model/src/model/mechanical.rs), [live snapshot](../../../core/crates/mechanical/src/mechanical/live_interference/types.rs) | Extend the existing compiler-to-live projection with the minimum candidate-independent inputs required to repeat the solve. Audit missing data before changing wire types. |
| [Inspector and dock](../../../web/crates/case/src/mechanical_settings.rs), [Apply policy](../../../web/crates/case/src/mechanical_settings/hardware_placement.rs), [toolbar](../../../web/crates/case/src/cad_presentation/toolbar.rs) | `case_height` spans current positive-thickness layer rows. Verify its meaning against real enclosure bounds. Apply currently gates changed items and stale drafts. `dock_suggest` regenerates unpinned items. The battery is always pinned. |
| [Search](../../../core/crates/mechanical-base/src/mechanical/placement.rs), [Sandwich](../../../core/crates/mechanical-compilers/src/compilers/sandwich.rs) | Existing `BatteryFit` is a search input. Reuse the sampling and refinement code. Sandwich uses authored thicknesses, anchors at the switch plate when present and starts at the solved bottom otherwise. Solid layers have occupied-band checks. |

Read [plan 08](08-placement-slice-dim-and-toolbar.md), [architecture](../../architecture-case-generation.md), [ADR 0043](../../adr/0043-enclosure-architecture-only-and-format-v10.md) and [standards](../../../CODING_STANDARDS.md). Keep the current architecture as construction authority. Avoid a general constraint engine, arbitrary component-height thresholds, user-authored battery Z, per-board exceptions and a second preview geometry implementation.

## 2. Shared design contract

### Inputs, solution and ownership

1. In `mechanical-base`, extract the existing pure calculations used by the compiler. Prepare stable inputs once per assembly and half. Include PCB and nominal floor datums, occupied volumes excluding the old cell, foam, clearances, architecture and travel, frame tilt bounds, bottom thickness, relevant layer constraints and typed obstacles. Retain source IDs. Reuse borrowed data and spatial queries. Avoid copying the project or rebuilding the index per pointer event.
2. Evaluate a candidate from its complete pose, dimensions, rotated exit, cable width, wedge flags and the current draft peers. Exclude its old keepout. Resolve the effective envelope, limiting underside obstacles, ceiling, effective cell height, usable wedge gain, datums and final pose. Check residual intersections, access, containment and architecture constraints at that pose. Recompute any floor-dependent peer spans affected by growth. Keep existing geometry and diagnostic ownership in core.
3. Return one ephemeral result, provisionally `BatteryFitResult`, distinct from the existing search input. Include the physical pose, collision envelope and Z band, solved floor and bottom, enclosure height or explicit unavailable reason, limiting IDs and typed findings. Preserve differences between physical mesh and clearance envelope. A limiting switch can explain a fit without being a blocker. Resolve ties deterministically.
4. The compiler consumes that result and still performs full construction and DFM validation. The live snapshot uses the same calculation and advances the proxy, peer keepout, slice, findings, height and Apply state together. Pass only necessary data across worker boundaries. No CAD, document commits, uncached full resolution or per-frame project serialization in the drag loop.
5. Persist authored inputs only. New persisted inputs are the optional limit in phase 2 and explicitly selected manufacturing options in phase 5. Derive pose Z, growth, obstacle attribution, overlays and suggestions. Existing edits, save, reload and Undo must reproduce the solution.

### What height means

- Use one core definition for the inspector, toolbar, constraint, search and section. Proposed metric is the vertical extent of the assembled enclosure in board coordinates, including the deepest wedge or local pocket exterior and the highest enclosure surface. Exclude keys, exploded offsets, ghosts and viewport transforms. Check the current layer summary against compiled extents on flat, tilted, recessed and fixed stacks. If they differ, label stack thickness separately and document the enclosure metric before enabling the limit.
- Compare the current draft with the accepted assembly at placement entry for the same scope. Positive delta means taller, negative means thinner. Never accumulate per-move differences. A separate battery contribution, if displayed, requires a solve of the same design without the cell. Omit it if that comparison is unavailable.
- Use full precision and existing mechanical tolerances to decide fit. Round only display text and show additional precision when rounding hides a violation. A 2.5 mm ceiling drop may consume 2.5 mm of spare space, 1 mm of spare space, or none, yielding 0, 1.5 or 2.5 mm growth when other surfaces stay fixed.
- Verify candidate height against final assembly bounds including architecture-specific extensions. When a fast path lacks sufficient inputs, show “Checking fit” and validate the latest draft via the existing mechanical worker before accepting it. Never report a guessed height as verified. Invalidate async results on revision, scope, half, candidate or session changes.

## 3. Phase 1 — Fix live placement and explain height

**1A · Capture the failure.** Add a failing shared fixture with a flush position and an under-switch position. Compare live lowering, flat and sloped proxies, peer evaluation and compiler output. Capture an independent expected Z interval and exterior height from known dimensions. Include a real obstruction beside the switch to catch blanket suppression of red findings. Pin the existing compiler outputs before extraction.

**1B · Share the solve.** Implement section 2 under the current switch-only policy. Keep compiler output stable for valid existing designs. Project the needed inputs through `LivePlacementContext` and the snapshot. Replace flush assumptions and update and restore the entire temporary keepout, including Z, on every exit. Check moves in both directions, direct drag, draft drag, rotation and cable-only overlap. The sloped pose must agree with the eventual pocket floor and mesh corners.

**1C · Make the preview coherent.** Drive the active layer slice and handles from the solved pose. Keep the battery visible and pickable when moving below the old floor. Show the proposed floor in the existing preview path or a clearly identified transient floor guide until the shell refreshes. Preserve camera restoration, dimming, hidden handles outside edit mode, warm caches and independent split-half state. Reject late updates after cancel.

**1D · Use the shared placement view.** Keep Apply and Cancel in the floating toolbar. Use the same state for inspector, callout and toolbar. Put actual obstruction first, then the most relevant height explanation. Provide text and icon cues, keyboard access and details for multiple findings. Example values below are illustrative.

| State | Example feedback | Action |
| --- | --- | --- |
| Fits without growth | Fits · 18.4 mm case | Allow Apply |
| Fits using recess | Below SW9 · fits in wedge · 18.4 mm | Allow Apply |
| Taller or thinner | Below SW9 · +2.5 mm · 20.9 mm case | Allow Apply unless limited |
| Structural conflict | Mount M3 blocks cell · move battery | Block affected edit |
| Fixed stack conflict | Bottom plate intersects cell · review spacer | Block affected edit |
| Incomplete or stale result | Checking fit / reopen placement | Withhold affected Apply until resolved |

For Sandwich, test actual occupied bands and containment within the intended cavity, including a cell entirely below the stack. Check both anchor variants. If a spacer change could restore fit, offer a calculated adjustment only after checking the revised stack. Preserve authored layers until explicitly edited. For other architectures revalidate closure reach, inserts, mounts, ports and gasket travel after growth. Never mask an independent compiler error.

**Exit** — The SW9 equivalent can be applied when the solved geometry fits. Moving back recovers the previous height. A mount or cable conflict still blocks. Preview and accepted assembly agree within the existing geometry tolerance. Cancel changes nothing and Apply creates one Undo step. Existing unrelated blocked rows retain their current behaviour.

## 4. Phase 2 — Component semantics and maximum height

**2A · Classify at the source.** Inventory every keepout producer, component volume and access envelope, including what survives projection to live evaluation. Map typed purposes once in core. Reuse existing kinds where sufficient. Add metadata only where a distinction would otherwise be lost. Keep identity, geometry, uncertainty and access requirements separate.

| Purpose | Eligibility | Required behaviour |
| --- | --- | --- |
| Stackable | Switch undersides and explicitly characterized passive or other underside solids with known envelopes and permitted access | Use the lowest relevant underside plus clearance. Recheck the final band against all solids. |
| Protected | Posts, fasteners, ribs, stabilizer motion, connector mating paths, button access, cable routing corridors, walls and holes | Enforce actual reserved geometry and through-stack access. Lowering must never bypass a protected path. |
| Unknown | Missing geometry, ambiguous purpose or unverified access | Identify the item and missing data. Exclude affected candidates from automatic approval and suggestions. Keep unaffected placements usable. |

A part may have a stackable body and a protected access region. Use the union of applicable constraints. Do not infer eligibility from a reference prefix, component height alone or the absence of an access record. Audit the [component collision check](../../../core/crates/mechanical-base/src/mechanical/resolver.rs) so resolution and placement agree after gasket motion. Keep the existing cell-and-cable envelope until separate routing geometry is justified.

**2B · Add an optional maximum.** Default to Automatic with no cap. Expose “Limit maximum height” plus a finite positive millimetre input in the Case inspector, with resolved total alongside. Use the existing [typed edit path](../../../core/crates/model/src/mechanical/change.rs), scope and split ownership rules. Decide shared versus per-half ownership from existing construction semantics before schema changes. Test asymmetric cells on shared construction and show which half limits the result.

- Audit serialization, validation, format policy, generated bindings, cache keys, fixtures and old-document reads. Absent limit preserves current behaviour. Document any required ADR or version decision before changing the format.
- Enforce the cap in core for battery and other height-changing edits, initial placement, Suggest and final validation. Reject an impossible new limit with the minimum required height. Keep imported over-limit designs inspectable and repairable. Preserve unrelated edit behaviour. Permit repairs that clear the violation and document the policy for partial repairs before shipping.
- Show “Exceeds limit by 0.9 mm · needs 20.9 mm” and offer repositioning or an explicit limit edit. Never silently alter angle, thickness, hardware, the cap or a sibling half. A fixed stack can still fail with no limit set.

**Exit** — Cover disabled, exact boundary, either side of tolerance, non-finite input, save/reopen, Undo/Redo, architecture switch, split scopes and an over-limit non-battery edit. Demonstrate a tall eligible solid and a shallow protected control. The solver, UI and compiler must agree on each disposition.

## 5. Phase 3 — Find thinner placements and visualize the search

**3A · Candidate ranking.** Reuse `battery_fit`, candidate angles, edge exits, sampling and local refinement. Keep cheap rejection for definitely impossible candidates. Remove early returns that discard potentially thinner solutions, including a recessed position below switches that beats a flush one. Run the shared solve on finalists. Benchmark candidate counts and runtime before widening the search. Describe the result as the best evaluated placement.

Rank feasible candidates lexicographically by lowest resulting case height, shortest known cable route, greatest minimum clearance, then least displacement from the user's pose. Use a stable final ordering over angle, XY and exit. Skip route ranking when the endpoint or path is unknown. Do not present a straight-line estimate as a routed cable. Respect locked dimensions, allowed rotation and exit choices. Validate the winner against the full assembly before promoting it.

**3B · Explicit action.** Add “Find thinner placement” in battery mode. Preserve existing Suggest for unpinned hardware. Show the candidate, height saving, angle and exit changes before accepting it into the draft. Apply remains the only document commit. Preserve other pending edits and the previous draft on dismissal. For a blocked start, prioritize a feasible alternative and label it “Find a fit”. Explain no improvement versus no feasible candidate. Never move a pinned battery during unrelated regeneration.

**3C · Optional height map.** Sample possible battery centres at the selected angle and cable exit against the current half and other draft items. Each sample uses the full footprint. Display unchanged or thinner, increasing growth, over-limit, blocked and unknown regions with a labelled scale, patterns and readable values. Derive growth bands from displayed millimetres. Avoid interpolation across walls, holes and unknown cells. Provide the same exact feedback without the overlay.

Compute bounded batches off the pointer path, refine near transitions and discard stale work. Key reuse by all fit inputs including scope, revision, peer changes, tilt, cap, rotation and exit. Moving the candidate centre alone should not invalidate an otherwise identical map. Keep the exact pointer solve authoritative at every zoom. Disable or degrade map resolution if measured drag responsiveness regresses.

**Exit** — Include a wedge winner, deterministic ties, impossible board, missing cable endpoint and a rotated cable near a cutout. Compare sampled centres to exact solves. Check cancellation during rotation, scope switch, Undo and project close. Confirm the map never authorizes Apply and turning it off restores the normal viewport.

## 6. Phase 4 — Contextual section

Add a collapsible, lightweight section beside the active battery controls. Draw from the solved geometry and existing UI primitives. Keep the main XY slice and camera independent. Choose a vertical cut through the cell and limiting obstacle where possible. Mark the cut on the plan view. If the obstacle lies outside the cut, identify it separately. Label a schematic as such when exact cross sections are unavailable.

Show PCB underside, relevant obstacle, clearance, battery and cable where intersected, inner floor, outer bottom, wedge, accepted floor reference and proposed height. Include an accessible textual equivalent. Preserve scale, signed changes and units. Hide unavailable dimensions. Keep controls usable in narrow docks, both themes and keyboard-only operation. No second CAD viewport or separate geometry solve.

**Exit** — Compare displayed dimensions with the phase 1 fixtures, including a non-axis rotation, inclined cell, partial recess, blocked stack and unchanged height. Confirm no stale diagram after cancellation. This phase can proceed after phase 2 independently of phase 3 once toolbar ownership is coordinated.

## 7. Phase 5 — Local floor options and manufacturing tradeoffs

**5A · Feasibility first.** Inventory existing [wedge pocket generation](../../../core/crates/mechanical-compilers/src/compilers/sculpting/wedge.rs), supported fabrication processes, body operations, DFM rules and exact export coverage. Compare the current uniform floor drop, existing wedge recess, a local interior pocket in available material and an exterior dropped battery well. Use the same cell and pose. Report overall height, local thickness, affected footprint, support/contact plane, closure changes, cost of preview and process eligibility.

An exterior well may preserve the surrounding profile while increasing maximum height or causing rocking. Measure its deepest point against the cap. A local interior pocket needs sufficient residual material. Neither option may trade away minimum floor thickness or clearance. Keep uniform automatic sizing and the existing wedge preference as defaults.

**5B · Decision checkpoint.** Record which processes and architectures can support each option, how feet and desk clearance are evaluated, and whether the user wants reduced overall height or a slimmer surrounding profile. Require an explicit choice before adding new persisted geometry. If none qualify, record the failing constraints and finish with the existing solutions. Do not add speculative modes to the model.

**5C · Implement approved options.** Start with one supported construction and process. Use existing typed `BodyOp` operations where possible. Derive pocket boundaries from the clearance envelope, check transitions, remaining material, ports, mounts, screw reach, access, tool radius, support and stability. Validate preview, exact solids, DFM and exports together. Reject unsupported combinations with an actionable reason. Offer alternatives as explicit previews with tradeoffs. Never allow an optimizer to change fabrication process, hardware, orientation or authored layers without consent.

**Exit** — Compare flat and sloped baselines, edge and hole proximity, minimum-thickness boundaries, interference and unsupported processes. Verify no self-intersection, valid solids, matching preview and export dimensions and unchanged default geometry. Track physical fit and vendor acceptance separately from digital checks.

## 8. Verification and next-thread handoff

### Regression matrix

| Control | Evidence to retain |
| --- | --- |
| Flush → SW9 → flush, pins and sockets, two different underside depths | Limiting IDs, expected ceiling, actual cell Z, net height, enabled Apply, exact restoration |
| Foam or existing depth, partial and full wedge, typing plus tenting, gasket travel | Independent expected dimensions, including growth smaller than cell drop and a tilted pose at 37° with non-zero origin |
| Cable-only collision, wall hole, mount and moving draft peer | Physical and clearance bounds, symmetric peer evaluation, saved keepout restored on errors and cancellation |
| Tray, two-piece, gasket, rigid and both Sandwich anchor cases | Actual assembly bounds, closure and layer diagnostics, no silent layer edits |
| Split board, rapid rotation, mode switch, stale worker reply | Correct half, no cross-scope state, camera and slice restoration, stable handles and warm caches |
| Existing design, changed cap, reload and history | Saved authored values only, one Undo per Apply, no history on drag or Escape, accepted scene matches preview |
| Search, overlay and section | Same exact fit at selected point, no stale results, deterministic winner, no forced battery regeneration |

### Evidence by checkpoint

1. Capture the failing regression before changing production code. Use focused Rust tests through `scripts/with-build-lock.sh cargo nextest run -p <affected-package> ...` with package names verified in the checkout. Record selected test names and nonzero counts. Include native and worker serialization round trips where applicable.
2. Add mounted checks to the existing `case-live` and `case-placement` suites. Exercise drag, rotate, apply, cancel, undo, redo, real blockers and stale responses. Compare live values to accepted assembly data and independently known fixture dimensions. Include one real project and a split board. Distinguish synthetic fixtures from user-board reproduction.
3. After integrating each milestone, follow current repo preflight and run the appropriate checks from the integration checkout. Refresh providers before quick or browser checks, using full providers after CAD changes. Run the full gate at integrated closeout. Use the shared lock for each invocation.

   ```sh
   scripts/with-build-lock.sh python3 scripts/build-web.py --providers-only
   scripts/with-build-lock.sh python3 scripts/check.py repo tooling
   scripts/with-build-lock.sh python3 scripts/check.py quick
   scripts/with-build-lock.sh python3 scripts/check.py --with-case-live
   scripts/with-build-lock.sh python3 scripts/build-web.py
   ```

4. Measure repeated release runs after the final release build. Compare drag with overlays off and on across small, large and split boards. Retain the existing under-10-ms battery BodyPatch target, frame timing, long frames, settle time and candidate-search cost. Report baselines, medians and outliers separately. Confirm no per-pointer CAD generation or document writes. Use the repository browser isolation helpers and keep logs in `.evidence/`.
5. Update architecture and product documentation with the implemented policy. Record reviewed commits, exact checks, failures, remaining decisions and whether live hardware fit was evaluated. Do not infer physical battery retention or manufacturing approval from geometric clearance.

### Execution boundaries

| Checkpoint | Depends on | Shared files and coordination |
| --- | --- | --- |
| 1A → 1B | Current baseline | Establish fixtures and freeze the result contract before consumers change. One owner for base geometry, compiler resolution and live context shape. |
| 1C + 1D | 1B | Coordinate live evaluation and UI using one placement projection. Review shared viewport behaviour against plan 08. |
| 2A + 2B | Phase 1 parity | Agree on typed policy, height metric and scope first. Serialize overlapping model, resolver and edit changes. Review both together before milestone acceptance. |
| 3A → 3B + 3C | Phase 2 policy | Share one search and sample evaluator. Coordinate toolbar edits with phase 4. |
| 4 | Phase 2 result | Reuse solved dimensions and active placement lifecycle. |
| 5A → decision → 5C | Measured phase 1–4 behaviour | Recheck CAD and process contracts before widening scope. |

**Kickoff for the next thread** — Read this plan and the current checkout instructions. Start with 1A and record the actual baseline, then implement the milestones in dependency order. Keep existing placement UX and diagnostic behaviour outside the specified changes. Resolve the metric and scope questions with source and fixtures before introducing persisted fields. Carry each checkpoint's evidence forward. Stop at the phase 5 design decision if an explicit manufacturing choice is still outstanding.
