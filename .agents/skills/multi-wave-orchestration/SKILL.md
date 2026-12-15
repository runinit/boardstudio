---
name: multi-wave-orchestration
description: >-
  Coordinate multi-wave, parallel worktree implementation plans across multiple
  providers in BoardStudio with zero merge conflicts, clean cross-lane deletions,
  and mandatory read-only architectural reviews before wave closeout. Use when
  breaking down or executing multi-lane feature or refactor waves.
---

# Multi-Wave Parallel Orchestration

Use this runbook when planning or coordinating a multi-wave change with 2–3
parallel `delegate_task` (`isolation: "worktree"`) lanes.

## 0. Campaign Hub → Per-Wave Coordinator Pattern (3+ Waves)
- For campaigns spanning 3+ sequential waves, keep the parent thread as a lightweight
  **Campaign Hub** and launch each wave in a fresh top-level coordinator thread via
  `t3_thread_launch` on **Gemini 4 Neon (Low)** (`provider: "antigravity"`,
  `model: "gemini-4-neon"`, `options: { thought_level: "low" }`,
  `workspaceStrategy: { type: "root" }`).
- Each wave coordinator runs its 2–3 parallel worktree lanes, merges onto `dev`, runs
  gates + mandatory read-only **Codex Sol** review, updates the plan's Wave Tracker,
  commits on `dev`, and reports back to the hub via `t3_thread_send`.
- The hub verifies clean `dev` state / worktree removal and launches the next wave.

## 1. Lock & Commit the Wave Plan Before Branching
1. Write or update a single tracked plan file (`docs/plans/<initiative>/plan.md`)
   listing each wave, exact file ownership per lane, non-negotiable guardrails,
   and done conditions.
2. Commit the plan and any spec updates (`DESIGN.md`, `PRODUCT.md`) on the
   feature branch **before** launching worktree delegates so every worktree
   inherits the same baseline.

## 2. Slice Lanes for Zero Merge Conflicts
- **Strictly disjoint file ownership:** No file may appear in more than one
  concurrent lane. Keep tightly coupled cutovers (e.g., retiring a topbar while
  moving its controls into a panel) in a **single lane**.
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
- **Defer cross-lane deletions & shared context wiring to the merge pass (`Pass XD`):**
  When multiple lanes remove callers of a shared symbol or module (e.g., `ui::command`,
  `DisclosureCard`) or consume a shared context/controller (e.g., cross-workspace
  handoff signals, single-owner draft controllers), each lane updates only its own
  owned files while keeping the shared definition intact so every worktree compiles
  independently; the coordinator deletes dead shared modules and wires shared contexts
  once all lanes merge.
- **Preserve stable DOM IDs during UI restructures:** Keep existing focus,
  CSS-hook, and E2E IDs (`#m1-objects-panel`, `#m1-inspector-panel-content`,
  `#m1-workspace-panel`, `#m1-tab-Export`, `#m1-layout-*-trigger`) unless
  intentionally retiring their feature.
- **Spread across providers (with quota fallback):** Cap at 2–3 concurrent worktrees
  following `docs/agents/model-routing.md` (`antigravity` / `gemini-4-hydrogen`,
  `claudeAgent` / `claude-opus-5-5`, `codex` / `gpt-6.2-sol`,
  `muse` / `muse-spark-1.3`, `muse` / `muse-wonder-1.0`). If a provider hits 429/quota
  (e.g., Muse), fall back cleanly to an unused pool (`claudeAgent` / `codex`) rather
  than blocking the wave.
- **Avoid unnecessary foundational-crate churn:** Do not edit foundational crates
  (`web/crates/ui-primitives`, `core/crates/mechanical-base`) across separate
  sub-waves unless required; when edits are necessary, batch them into a single
  merge so `lint` (`incremental = false`), `test`, and `wasm-check`
  (`incremental = false`) do not rebuild the full workspace graph repeatedly.
- **Keep delegate verification fast:** Inside worktrees, run only crate-scoped
  `cargo test -p ...` / `cargo clippy -p ...` or Python checks under blocking
  `flock 9` (`exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9`,
  `export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`). Reserve
  `scripts/check.py quick` / full `scripts/check.py` for the coordinator merge pass.

## 3. Coordinator Merge Pass (`Pass XD`)
1. Merge completed lane commits into the feature branch and **immediately**
   `git worktree remove` each merged worktree (and check `df -h .` > 50 GiB free).
2. Perform planned cross-lane wiring and delete deferred dead shared modules.
3. Run the pre-review merge gate under `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9` (`export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`):
   - **Pre-review merge gate (all waves):** Run `cargo fmt --all --check`,
     `python3 scripts/check.py repo tooling`, and `python3 scripts/check.py quick`
     (plus any wave-specific targeted gate such as `check.py case-live` or
     `wasm-pack test --headless --chrome renderer` when touched). Do **not** run full
     `python3 scripts/check.py` before the read-only review—save the single full run
     for post-review closeout in Section 4.
   - **No redundant release builds or duplicate `case-live`:** Do **not** run a
     fat-LTO release `python3 scripts/build-web.py` + a duplicate standalone
     `run-drag-browser.py --suite case-live` after `check.py` unless benchmarking
     or explicitly gating shipping WASM size/release (under `--fast`, the CAD
     worker already compiles with the release profile). When a release build is
     needed only for non-size-gate verification or local benchmarks, use
     `python3 scripts/build-web.py --bench` (or `python3 scripts/check.py bench-build`,
     thin LTO `[profile.wasm-bench]`), reserving fat-LTO `scripts/build-web.py` /
     `check.py release` strictly for shipping and WASM size gates.
   - Note: if `cad/` sources changed, `check.py quick` skips `build` and
     `test-cad-provider.py` will fail with `CAD WEB package is stale`—run
     `python3 scripts/build-web.py --providers-only` before `quick`, or
     `python3 scripts/check.py build browser`.
4. Before fast-forwarding `dev` (or any target branch), inspect
   `git worktree list` to verify whether `dev` is checked out in another
   worktree with uncommitted WIP. If so, move that worktree onto
   `wip/<branch>-<date>` (`git -C <path> switch -c ...`) and advance `dev`
   safely with `git update-ref refs/heads/dev <new-sha> <old-sha>`.

## 4. Mandatory Read-Only Review Before Marking a Wave Done
Passing `scripts/check.py` is necessary but **not sufficient**—waves routinely
harbor state-scoping, focus, gesture, or dead-code regressions outside automated
coverage.
1. Launch 1 read-only review delegate (`codex` / `gpt-6.2-sol`,
   `reasoningEffort: "high"`, `isolation: "shared"`) auditing the wave diff
   against `DESIGN.md`, `CODING_STANDARDS.md`, and the plan's guardrails.
   - For multi-track merges (e.g., UI + 3D + Core), follow domain reviews with
     a fresh-context architectural review on the merged branch to catch
     cross-track seams, hook/callback leaks, and dead state layers.
2. Fix all Blocker, High, and Medium findings directly in the coordinator thread
   (with targeted unit tests for behavioral regressions), then run **one** closeout
   gate:
   - **Browser / 3D / CAD waves & final campaign closeout:** `cargo fmt --all --check`
     and full `python3 scripts/check.py` (which auto-triggers `case-live` +
     `case-placement` when relevant crates/files change; pass `--with-case-live` when
     explicitly gating Case, without redundant fat-LTO release builds or duplicate
     standalone `case-live`).
   - **Intermediate non-browser/non-CAD waves:** `cargo fmt --all --check`,
     `python3 scripts/check.py repo tooling`, and `python3 scripts/check.py quick`
     (plus any wave-specific targeted checks).
3. Update the wave tracker in `docs/plans/<initiative>/plan.md`, commit, and
   hand off the next wave.
