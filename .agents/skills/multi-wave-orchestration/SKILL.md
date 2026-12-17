---
name: multi-wave-orchestration
description: >-
  Plan and coordinate BoardStudio feature and reduction campaigns. Use when
  deciding which changes can run independently, briefing worktree delegates,
  integrating their changes and reviewing the combined result.
---

# BoardStudio multi-wave orchestration

## Decide what can run independently

Follow [scope and ownership](../../../AGENTS.md#scope-ownership-and-review) before
allocating work. For a reduction campaign, prove one bounded change in the active
checkout before expanding. Reassess proposed batches against these rules first.
Choose an outcome with a real caller and a check that could fail. Keep planning
and review requests read-only with respect to the product.

- Keep a single policy change and its consumers together. For example, preview,
  partner validation and Apply may all need the same draft comparison. Settle
  that comparison once before dividing independent follow-up work.
- Delegate only when each outcome can be verified independently and writes are
  disjoint. If multiple lanes would design a matcher, fixture or input builder,
  assign one owner first. If coordination would require placeholder modules or
  duplicate adapters, sequence the cutovers instead.
- Use the current coordinator unless the user requests a new thread. In T3 Code
  follow [model routing](../../../docs/agents/model-routing.md) and call
  `orchestrator_capabilities` before the first `delegate_task`. Use async worktree
  isolation for implementation and shared isolation for read-only reviews.
- Before each wave, read the [free model rotation](../../../docs/agents/model-routing.md#rotate-free-implementation-models)
  and carry forward launch counts, last use, outcomes and quota resets from the
  previous handoff. Assign the least-used suitable free models to independent
  implementation tasks. Keep explicit user selections and exclusions intact.

  If free capacity is unavailable, use the [approved implementation fallbacks](../../../docs/agents/model-routing.md#approved-implementation-fallbacks).

## Long-running assignments

- In the brief, request a short progress report about every 20 minutes at the
  next safe checkpoint, and immediate notice of blockers. Include the last
  verified milestone, current work or command, and any help needed.
- Track start and last progress times in the existing wave notes. About every
  20 minutes while active, the coordinator reviews delivered updates for all
  long-running assignments together. At the next wake, catch up on overdue
  checks. Distinguish build-lock waits and slow gates from failures. Silence
  alone does not justify replacing a writer.
- The coordinator may use one lightweight read-only helper to summarize
  available reports across lanes and flag missing updates, quota warnings
  and blockers. Prefer an idle free route. Give it no worktree, builds or
  authority to reassign work. End its assignment with the wave.
- Follow T3 completion notifications and the tool's next action. Neither the
  coordinator nor a helper may poll running delegates, run watcher loops or
  start recurring schedules. A blocked tool call can delay a check-in.

## Brief the owners

For [pre-release schema changes](../../../docs/adr/0046-pre-release-compatibility.md),
assign one owner for the complete cutover. Identify current writers and readers, including
generated and worker paths, bundled examples, fixtures and tests. Retire historical BoardStudio
adapters in the same change. Include proof of explicit version rejection, data integrity and
preserved current workflows and external interoperability in the brief.

Use the existing brief or campaign plan. Record the base **before** preparation,
and run `python3 scripts/check-adr-index.py --touched-by <base>` before planning
or review so crossed accepted ADRs ([check-adr-index.py](../../../scripts/check-adr-index.py))
are read and passed to delegates and reviewers.
For parallel waves, commit the shared plan and required contract changes before
branching so the worktrees inherit them. Keep optional features separate.

- Give exact paths for the caller, decision owner, existing helpers and checks.
  Specify allowed edits, search roots, excluded behavior, expected failure and
  completion evidence. Assign shared wiring and final deletion to the coordinator.
  Keep unrelated implementation out of that role.
- Distinguish **Layer/Dead-Code Deletion** from **Modularity Split**. Count moves
  as zero savings. Inventory callers across crates with `rg`. Migrate them
  together or list outstanding callers. When only setup repeats, share
  construction locally and keep expectations in each test. If the helper
  would decide the expected outcome or manage its own lifecycle, stop and
  reassess the design.
- Capture discovery before consolidating tests. For native Rust, use
  `cargo nextest list` under the build lock for each affected crate.
  Before retiring an old check, follow the [mutation and discovery rules](../../../AGENTS.md#editing--verification)
  on the replacement. Preserve independent oracles, history, transport and
  mounted interactions. Separate changes to accepted inputs from refactors.
- **Verify brief targets and self-check guards before dispatch:** Confirm exact
  Cargo target kinds before putting check commands in parallel briefs
  (`boardstudio-web` is bin-only — use `--bin boardstudio-web --tests`, never
  `--lib`; root core crate is `boardstudio_core` with an underscore; `worker-host`
  `cad_worker` requires `--target wasm32-unknown-unknown --features cad,mechanical,test-support`).
  Require delegates to verify `HEAD == <wave-base>` before branching, run
  [mutation-check.py](../../../scripts/mutation-check.py) with `--require-all-killed`
  (which persists `<evidence-dir>/spec.json` alongside `results.json`), verify `>= 3`
  callers with `rg` on every new `pub(super)`/`pub(crate)` helper (or justify a bug
  fix or algorithmic improvement), pair shape-only checks with at least one
  count-preserving coordinate or sign mutation against independently built expected
  values, and place cheap empty/validation checks before `.clone()`/`HashMap`/`Rc`
  allocations.
- State the exact functions in and out of scope for persisted math. Before
  extraction pin a non-axis angle (30° or 37°), non-zero origin and exact
  `assert_eq!` result per [coding standards](../../../CODING_STANDARDS.md).
  When transferring reflected-matrix or layout-projection tests, diff retired vs
  replacement assertions line-for-line so exact `assert_eq!` checks and nonzero
  cell rotations are never downgraded to tolerance bounds, and pair structural
  mutants with a precision or cell-turn mutant. Exercise mirrored/derived
  selections through the live `accepted.document` controller/resolver rather than
  passing pre-resolved snapshots directly to inner helpers, and pin
  `Local`/`Omitted` overrides across Unlink, Undo, and Redo.
  Copy only the plan's actual file caps. Avoid formatting tricks or weaker checks.

## Run independent lanes

- **Bound temporary geometry sweeps.** Iterate a finite range or cap attempts
  before any early exit from an iteration. Skip a blocked first candidate and
  verify the next candidate runs. Start the probe's timeout after acquiring the
  lock so queue time does not consume its budget. Exit the lock-owning
  process on timeout and verify a separate command can reacquire the lock.
- **Exercise the browser before extending mocks.** For a new interaction, have
  the coordinator run one live example on a populated fixture. Record the
  actual control, commit gesture and persisted change after reload. Use that
  evidence for the mock cases. Keep empty-state coverage separate.
  See the [validation scenarios](evals/validation/evals.json) for both checks.
- Keep shared definitions needed by sibling worktrees until integration.
  Each lane must compile with its own changes. Keep parent and child module
  edits under one owner when they must change together.
- **Preserve stable DOM IDs during UI restructures:** Keep existing focus,
  CSS-hook, and E2E IDs (`#m1-objects-panel`, `#m1-inspector-panel-content`,
  `#m1-workspace-panel`, `#m1-tab-Export`, `#m1-layout-*-trigger`) unless
  intentionally retiring their feature.
- Keep a clean committed worktree at handoff. For changes spanning more than two
  files, checkpoint each logical milestone. Report the tip, actual test commands,
  exits and counts, what was removed and any unverified behavior. Wait for
  completion notifications without polling.
- On quota failure, inspect `git -C <wt> status --short`, diff and log. Preserve
  partial work and follow [capacity and recovery](../../../docs/agents/model-routing.md#capacity-and-recovery).
  Record whether the limit affects one model or the provider before reassigning. Use the
  [cleanup checklist](../../../AGENTS.md#required-cleanup-after-every-task)
  for every worktree, including failed starts.
- Batch required changes to foundational crates such as `ui-primitives` and
  `mechanical-base` to avoid repeat builds. Delegates run targeted checks under
  `scripts/with-build-lock.sh`. Reserve repository gates for the coordinator.
  Record free space and eligible cache size before and after each wave. Follow
  the [local build budget](../../../README.md#local-build-storage) in each checkout.
  Use the locked preflight before standalone heavy builds. Reuse a running or
  completed gate for the same revision and scope. On low space, release idle
  integrated lanes and their disposable targets before retrying. Never clear
  shared targets wholesale.

## Integrate and measure

1. Verify each tip, owned diff and test evidence. Check pre-wave, merge-readiness,
   and cleanup worktree/disk state via `python3 scripts/worktree-status.py --base dev`
   (`--json` when scripting; see [worktree-status.py](../../../scripts/worktree-status.py))
   instead of hand-rolling separate `git status`/`worktree`/`merge-base`/`df` calls.
   Rerun missing checks before accepting a lane. Merge into the intended integration
   checkout. Confirm idle status with `t3_thread_read`, including
   `pendingBackgroundTasks`, and follow the cleanup checklist as soon as each tip is
   contained. Preserve other sessions' checkouts and uncommitted work.
2. Complete the shared wiring and deletions. Search the merged diff against
   the base **and against other lanes' additions** for duplicate decisions,
   repeated setup, leftover adapters and state with two owners. Separate live
   consumers from tests and generated callers. If a path may represent a lost
   feature, verify the workflow before removing it.
3. Inspect `git diff --stat <wave-base>..HEAD` every wave. Review growing or new
   production and fixture files over 500 lines, and check byte sizes for minified
   data. Inspect host and contract changes for unintended visibility or behavior
   changes. Apply the plan's symbol, file and pattern gates with anchored matches.
   Use `--check-formatted` with
   [check_reduction.py](../../../docs/plans/clean-slate-reduction/check_reduction.py). For mixed feature work
   with required deletions, use `--relocation-mode same-dir --advisory-test`
   and inspect moves outside the directory as well.
4. Before review run `cargo fmt --all --check`, `python3 scripts/check.py repo tooling`,
   `python3 scripts/check.py quick` and the wave's targeted checks under the
   build lock. Follow [provider preparation](../../../AGENTS.md#editing--verification)
   for new worktrees and CAD changes. Reserve the full run for closeout. Avoid
   duplicate Case and release builds. Use `build-web.py --bench` for benchmarks
   and the release profile for shipping and WASM size gates.
5. Compare discovery under the original filters and features. Explain changed
   IDs and review the assertion mapping and mutation evidence together.

## Independent review and closeout

1. Request an independent read-only review of the integrated diff per model
   routing. Supply the original base, outcome, boundaries, `DESIGN.md`,
   `CODING_STANDARDS.md`, and any ADRs flagged by
   `python3 scripts/check-adr-index.py --touched-by <base>`. For multi-track changes include a fresh architectural
   review across the seams after domain reviews. Check for an obsolete path
   protected only by tests, stale state, duplicated decisions and lost controls.
   Each finding should identify the triggering input, expected and observed
   behavior or a specific unverified risk. Look for a smaller fix in the current
   owner before adding a guard, test harness or abstraction.
2. Resolve confirmed Blocker, High and Medium findings in the coordinator thread.
   Extend a relevant scenario or table first. Run one closeout gate under the
   build lock.
   - **Browser / 3D / CAD waves & final campaign closeout:** `cargo fmt --all --check`
     and full `python3 scripts/check.py` (which auto-triggers `case-live` +
     `case-placement` when relevant crates/files change; pass `--with-case-live` when
     explicitly gating Case, without redundant fat-LTO release builds or duplicate
     standalone `case-live`).
   - **Intermediate non-browser/non-CAD waves:** `cargo fmt --all --check`,
     `python3 scripts/check.py repo tooling`, and `python3 scripts/check.py quick`
     (plus any wave-specific targeted checks).
3. Recheck the final diff including review fixes; after any non-trivial repair
   commit (`>50` prod LOC), run a diff self-audit for dead `pub` constants or
   helpers, uncached `resolved_document` calls in UI controllers, and stale
   `Scope` captures before closeout. Record verification, risks
   and net changes from the original base in the existing brief or plan.
   Use the [refactor gates](../../../AGENTS.md#editing--verification) even
   when tests are advisory. Report the refactor delta and full delivered total.
   Expand a reduction only after ownership or repeated setup is simpler,
   behavior is retained and total code is lower for the refactor.
