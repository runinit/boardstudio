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
  gates + mandatory read-only review per `docs/agents/model-routing.md`, updates the plan's Wave Tracker,
  commits on `dev`, and reports back to the hub via `t3_thread_send`.
- The hub verifies clean `dev` state / worktree removal and launches the next wave.

## 1. Lock & Commit the Wave Plan Before Branching
1. Write or update a single tracked plan file (`docs/plans/<initiative>/plan.md`)
   listing each wave, exact file ownership per lane, non-negotiable guardrails,
   and done conditions.
2. Commit the plan and any spec updates (`DESIGN.md`, `PRODUCT.md`) on the
   feature branch **before** launching worktree delegates so every worktree
   inherits the same baseline.
3. Separate **`[Layer/Dead-Code Deletion]`** slices from **`[Modularity Split]`** slices and size expectations accurately:
   - Count moved file-split lines as `0` net LOC in plan estimates rather than projecting deletion-sized savings from reorganizations.
   - Require `>= 3` callers, a real bug fix, or an algorithmic complexity fix before extracting cross-module helper structs/functions (avoid 2-caller parameter-bag helpers).
   - Run a crate-wide `rg` caller inventory for every new canonical helper during planning so all callers migrate together, or explicitly record deferred callers for follow-up.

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
- **Pre-declare new submodule stubs in a prep commit:** When Lane A extracts a
  new submodule of a parent file owned by Lane B (e.g., `placement_session.rs`
  out of `case_viewport.rs`), declare `mod <submodule>;` + a 1-line placeholder in
  the prior wave or prep commit before launching Wave N so both lanes stay
  100% file-disjoint and merge cleanly.
- **Preserve stable DOM IDs during UI restructures:** Keep existing focus,
  CSS-hook, and E2E IDs (`#m1-objects-panel`, `#m1-inspector-panel-content`,
  `#m1-workspace-panel`, `#m1-tab-Export`, `#m1-layout-*-trigger`) unless
  intentionally retiring their feature.
- **Spread across providers (with quota fallback & failed-429 cleanup):** Call `orchestrator_capabilities` first (and re-call it after any server restart notice before passing model `options`, since supported options can change across restarts) and cap at 2–3 concurrent worktrees following `docs/agents/model-routing.md` (primary non-Claude pool: `codex` / `gpt-6.3-astra`, `antigravity` / `gemini-4-hydrogen`, `muse` / `muse-spark-1.3`, `acpRegistry_cmd` free models `meta/muse-ember` & `reflection/beam-contributor:free`, `deepseek/deepseek-v4.1-flash` fallback; reserve `claudeAgent` / `claude-opus-5-5` for hardest lanes & final reviews, and skip `Flint 1.1` on multi-file Rust refactors). If a provider hits 429/quota, fall back cleanly to an unused pool rather than blocking the wave, and only prune the failed-429 orphaned `t3-*` worktree/branch **after** verifying `git -C <wt> status --short` is empty and HEAD matches the wave base (never touch dirty active sibling worktrees).
- **Follow the plan's `--max-file-lines` caps without inventing tighter ones:** Copy the wave plan's exact caps into lane briefs rather than inventing tighter per-file splits, so delegates do not introduce glob imports (`::*`), `#[allow(unused_imports)]`, or line-golf compression just to satisfy an unspec'd line ceiling.
- **Make delegate briefs self-contained & pin persisted math first:** Include exact file paths for referenced cross-module/cross-crate helpers (not only owned files) and link `CODING_STANDARDS.md`. When consolidating persisted geometry, pose, or transform helpers, enumerate exact functions in and out of scope (never `"etc."`) and add a non-axis (`30°`/`37°`), non-zero-origin `assert_eq!` pin *before* extracting helpers.
- **Incremental WIP commits & mid-run 429 salvage:** Instruct multi-file delegates (`>2` files) to make clean incremental WIP commits after each logical milestone so quota exhaustion does not lose completed work. When a mid-run 429 occurs, check `git -C <wt> status --short` and `git -C <wt> diff`/`log` to salvage valid edits before pruning the worktree.
- **Verifiable lane receipts & anti-polling:** Every worktree delegate MUST leave a clean committed worktree (`git status --short` empty) and return exact test command + exit code + passed test counts (never prose-only summaries). Coordinators MUST NOT wake on repeated empty polling turns — wait for completion notifications, and only inspect once via `t3_thread_read` if a lane exceeds ~30 min with no commit.
- **Avoid unnecessary foundational-crate churn:** Do not edit foundational crates
  (`web/crates/ui-primitives`, `core/crates/mechanical-base`) across separate
  sub-waves unless required; when edits are necessary, batch them into a single
  merge so `lint` (`incremental = false`), `test`, and `wasm-check`
  (`incremental = false`) do not rebuild the full workspace graph repeatedly.
- **Keep delegate verification fast:** Inside worktrees, run only crate-scoped
  `cargo test -p ...` / `cargo clippy -p ...` or Python checks under
  `scripts/with-build-lock.sh <cmd>`. Reserve `scripts/check.py quick` / full
  `scripts/check.py` for the coordinator merge pass.

## 3. Coordinator Merge Pass (`Pass XD`)
1. Verify each completed lane left a clean committed branch with real command output (if a lane returned only a prose summary or uncommitted edits, re-run its checks before merging). Merge completed lane commits into the feature branch, and **before** running `git worktree remove` on a launched thread's worktree, check `t3_thread_read` to confirm neither the thread nor any `pendingBackgroundTasks` is still running; once idle and merged, remove the worktree immediately (and check `df -h .` > 50 GiB free). Run `/retro` once from the Campaign Hub after reconciling parallel tracks rather than concurrently across sibling worktrees.
2. Perform planned cross-lane wiring and delete deferred dead shared modules.
3. **Per-wave structural health check (30 s, every wave — do NOT defer to track closeout):**
   - Run `git diff --stat <wave-base>..HEAD` and inspect any new or growing prod file `> 500` LOC or any fixture file `> 500` lines (check `ls -lh` byte sizes alongside `wc -l` so single-line minified JSON files are never misread as empty).
   - Inspect diff hunks touching shared host/contract boundaries (`web/crates/ui-shared/src/viewport_3d/host/`, `contracts/rust/`) for unrequested behavior widening (e.g. loosening visibility filters outside edit modes) or cross-slice struct-literal mismatches before marking a merge done.
   - Run wave-applicable `--forbid-symbol` / `--max-file-lines` / word-boundary-anchored `--max-pattern` checks (e.g., `\bops\.is_empty\(\)`, never unanchored `ops\.is_empty\(\)`).
   - When invoking `docs/plans/clean-slate-reduction/check_reduction.py`, always pass `--check-formatted` (never measure unformatted single-line LOC); on hybrid feature+refactor tracks that add new crates/features alongside `--must-delete` files, pass `--relocation-mode same-dir --advisory-test` so structural gates catch sibling copy-paste without incentivizing line-golfing or test merging.
4. Run the pre-review merge gate via `scripts/with-build-lock.sh`:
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
   - Note: fresh git worktrees lack gitignored WASM providers (`cad/wasm/pkg` and
     `web/assets/renderer/`), and if `cad/` sources changed, `check.py quick` skips
     `build` and `test-cad-provider.py` will fail with `CAD WEB package is stale`—run
     `python3 scripts/build-web.py --providers-only --fast` once in a new worktree (or
     `--providers-only` after `cad/` changes) before `browser` / `quick`, or run
     `python3 scripts/check.py build browser`.
5. Before fast-forwarding `dev` (or any target branch), inspect
   `git worktree list` to verify whether `dev` is checked out in another
   worktree with uncommitted WIP. If so, move that worktree onto
   `wip/<branch>-<date>` (`git -C <path> switch -c ...`) and advance `dev`
   safely with `git update-ref refs/heads/dev <new-sha> <old-sha>`.

## 4. Mandatory Read-Only Review Before Marking a Wave Done
Passing `scripts/check.py` is necessary but **not sufficient**—waves routinely
harbor state-scoping, focus, gesture, or dead-code regressions outside automated
coverage.
1. Launch 1 read-only review delegate (`isolation: "shared"`, zero overlapping Cargo jobs) auditing the wave diff against `DESIGN.md`, `CODING_STANDARDS.md`, and the plan's guardrails:
   - **Intermediate waves:** **Crux Alpha** (`acpRegistry_cmd` / `stealth/crux-alpha:free`) or **Codex Sol** (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, when enabled in `orchestrator_capabilities`).
   - **Final track closeout:** **Claude Opus 5.5** (`claudeAgent` / `claude-opus-5-5`, `effort: "high"`), **Codex Sol** (`high`, when enabled), or **Gemini 4 Neon High** (`antigravity` / `gemini-4-neon`, `thought_level: "high"` when Claude is rate-limited).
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
