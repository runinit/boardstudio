# Track 0: Non-Negotiable Agent Guardrails & Mechanical Reduction Gate

This document defines the **hard operating rules** for every orchestrator, implementer, and reviewer participating in the Clean-Slate Codebase Reduction Program. Any PR, branch, or subagent handoff that violates **any** rule below MUST be rejected immediately — even if all tests pass.

---

## The 10 Iron Laws

### Law 1 — Structural Hard Gates, Anti-Bloat Floor & Advisory LOC Only
Every track measures repository-wide deltas (`git diff <base> HEAD`) using [check_reduction.py](check_reduction.py), distinguishing **Structural Hard Gates** from **Advisory/Observational LOC**:
- **Hard Gate (pass/fail):**
  - All `--must-delete`, `--forbid-symbol`, `--max-file-lines`, `--max-pattern`, `--max-relocation-ratio`, and automatic `LAYER-DIRECTION` checks MUST pass with 0 violations.
  - **Refactoring waves:** simple anti-bloat floor (`<= 0` net Prod Rust, `<= 0` net Test Rust, `<= 0` net Scripts unless adding a new permanent gate script like `check-theme-contrast.py`, `<= +200` Other) — prevents wrapping/duplication without imposing hard negative LOC quotas.
  - **Correctness/safety waves:** gated on structural/safety deliverables and zero wrapper bloat rather than `Prod Rust <= 0` (never chase artificial "Prod offsets" or omit error handling to cancel out legitimate safety code).
- **A Fold Is Not a Simplification:** Deleting a controller/hook/adapter file and pasting its body into a sibling file (or renaming e.g. `owner.rs` -> `session.rs`, `adapter.rs` -> `edit.rs`) is a **hard rejection**, even if unrelated deletions make `--max-prod-delta 0` pass. Track lanes must enforce per-file line ceilings, zero obsolete pattern ceilings, and relocation ratio audits.
- **Never Strip Invariant Comments:** [check_reduction.py](check_reduction.py) counts non-comment, non-blank Rust code lines for both LOC deltas and `--max-file-lines`; never delete invariant, ordering, safety, or "why" comments to pad metrics.
- **Advisory / Observational LOC Only (No Hard Negative LOC Quotas):**
  - Per-track numeric targets (`--target-prod-delta`, `--target-test-delta`, `--advisory-loc`) are **observational benchmarks only** — **never hard exit-1 blockers to be chased by line-golfing, weakening error handling, or amputating features/domain test invariants**.
  - Tag slices **`[Layer/Dead-Code Deletion]`** vs **`[Modularity Split]`** (counting moved split lines as `0` net LOC in estimates) and require **`>= 3` callers, a real bug fix, or an algorithmic complexity fix** before extracting cross-module helper structs/functions.

**"Tests pass" does NOT override adding wrapper bloat or leaving deleted architecture behind; conversely, never sacrifice code clarity, safety, or user-facing capabilities to hit an arbitrary line-count threshold.**

### Law 2 — Delete First; Never Wrap, Layer, or Keep Dual Paths
When replacing a subsystem, widget, controller, or format:
- **Delete the superseded implementation in the SAME commit/track.**
- **Preserve User Features, Delete Obsolete Async-Worker Ceremony:** `Runtime::commit(...)` is synchronous and returns `Result<AcceptedSnapshot, String>` immediately. On synchronous edit paths, pre-Track-2 async ticket/settlement/staleness machinery (`PendingSettlement`, `OperationTicket`, `Settlement::*`, `waiting` polling `use_effect`s, `committing: Signal<bool>`, `editor_instance_id` / `captured_generation` / `scope_generation` / `request_id` / `open_id` sync-edit guards, `ProjectionIdentity` + `use_memo` mirrors of `Runtime::model()`, and multi-field `*Input` / `ActionState` / `*Owner` closure prop-bags) MUST be deleted cleanly rather than preserved. Reserve a minimal counter/token strictly for genuinely asynchronous I/O (`DefinitionLoader`, worker jobs, IndexedDB).
- **FORBIDDEN:** "temporary adapters", "legacy fallback paths", "format-7 compatibility layers", "staged conversion UI", "original-file recovery stores", "dual-mode feature flags", or "keeping old files until a later wave".
- BoardStudio is **pre-release (not live)**. There are **zero** production user files to migrate. Update in-repo example/fixture files in place and reject older schema versions with a 1-line error.

### Law 3 — Retire Coupled Legacy DOM/Narrative Harnesses; Preserve Domain Test Invariants
The `dev` codebase contains **248,907 LOC of Rust tests** (46% of all Rust code), including tens of thousands of lines of brittle mounted DOM tests and copy-pasted ticket/regression narratives tightly coupled to deleted internal controllers.
- **When you delete a legacy controller/mount/reconciler, delete its tightly coupled internal/DOM narrative tests in the same track.**
- **Preserve and maintain meaningful behavioral, pure-Rust unit, and property-based invariant tests** for every surviving capability (projection, validation, rules, link/pair transitions, interaction state machine, hit-testing, snap, undo/escape invariants).
- Do NOT delete valuable domain/rule test coverage merely to pad Test LOC reduction numbers. Keep new tests concise and free of mock/mount scaffolding.

### Law 4 — Feature Preservation Contract & Architecture Discipline
Agents must neither expand scope with historical quirks nor delete product functionality to game metrics:
- **Feature Preservation Contract (NON-NEGOTIABLE):** Never drop user-facing [PRODUCT.md](../../../PRODUCT.md) capabilities, specialist inspector sections, or saved-parameter controls to hit a LOC target. Instead, **rearchitect and refactor them cleanly** into the target architecture (e.g., declarative `ui-shared` sections backed by synchronous `Runtime::commit`). User-facing capabilities may be removed ONLY with explicit user approval.
- **No Unrequested Edge-Case Scaffolding (The 100-LOC Circuit Breaker):** If preserving an obscure legacy internal quirk or dead intermediate representation would require **>100 lines of glue** or keep a retired module from the Mandatory Deletion Manifest alive, **STOP immediately** and ask the user in ≤ 3 bullet points (what the quirk is, why it costs >100 LOC, recommendation to drop/simplify).

### Law 5 — Mandatory Deletion Manifests Are Pass/Fail
Every track plan contains a `## Mandatory Deletion Manifest` listing exact files/directories that MUST no longer exist in `git ls-files` at the end of the track, plus `## Forbidden Symbols` that MUST have **0 matches** in tracked `.rs` files.
- [check_reduction.py](check_reduction.py) verifies both mechanically.
- Renaming a file or moving its contents into another crate/module to bypass the manifest is a **critical violation** (and will be caught by the whole-repo LOC gate anyway).

### Law 6 — No Cross-Crate Code Shuffling Counted as Reduction
Moving 10,000 lines from `core/crates/mirrored-half` to `core/crates/engine` is **0 lines reduced**.
- Always report **whole-repository** `check_reduction.py` numbers (`Prod Rust`, `Test Rust`, `Scripts`, `Other`) relative to the wave's base commit (`dev` or prior merged wave).
- **FORBIDDEN:** Reporting net reductions relative to an intermediate WIP commit you created earlier in the same branch (e.g., building 3,000 lines of v7 migration code, deleting it, and reporting "−3,000 net lines").

### Law 7 — Zero Exploratory Scripts or Massive `.evidence/` Logs Committed
- Exploratory benchmarks, A/B trials, one-off measurement scripts, and temporary HTML/JS probes belong in `/tmp` and MUST be deleted before committing.
- **FORBIDDEN:** Committing new `scripts/run-*-trial.py`, `scripts/measure-*.py`, or `>100`-line `.evidence/**/*.md` inventory files.
- Keep `.evidence/` strictly for concise, ephemeral check logs as documented in [AGENTS.md](../../../AGENTS.md).

### Law 8 — No Unrequested Renderer or Architecture Detours
- **Keep SVG** for 2D Layout/PCB/Keymap/Keycaps canvases (already measured at 4.55 µs hit query and 16.67 ms frame pacing). **FORBIDDEN:** Canvas2D or WebGL2 2D rewrite trials.
- **Keep Rust + Dioxus + `rust-ui.com` primitives.** Do not introduce JS frameworks, new B-Rep kernels, or unapproved crate dependencies (check [deny.toml](../../../deny.toml) before adding any crate).

### Law 9 — Performance & Bundle Non-Regression Floor
Every completed wave MUST verify at **wave closeout** (not inside parallel lanes or intermediate sub-wave merges) that compared to the prior wave baseline (and original `dev` `5aae86ff4`):
- Release page WASM bytes do not regress past the current baseline (`18.38 MiB` / `19,276,206 B` post-P2, down from `27.05 MB` on `5aae86ff4`, with zero `core-worker.wasm`). Run fat-LTO `python3 scripts/build-web.py` / `check.py release` **only** when explicitly gating shipping WASM byte size or release packaging; for non-size-gate verification release builds or local benchmarks, use thin-LTO `python3 scripts/build-web.py --bench` (`python3 scripts/check.py bench-build`). Never run a redundant fat-LTO `build-web.py` + duplicate standalone `run-drag-browser.py --suite case-live` after `check.py` unless benchmarking or explicitly gating release packaging.
- Full `check.py` wall time stays `<= 60–75s` warm (post-Wave-6 baseline `42.7s`, excluding auto-triggered/explicit `case-live` + `case-placement` lanes).
- Cold startup and drag-to-save latency stay non-regressed (`<= 323 ms` cold startup, `<= 25 ms` drag-to-saved).

### Law 10 — Strict Orchestration & Worktree Hygiene
- **Parallel worktree cap & provider routing:** Follow [model routing](../../agents/model-routing.md) for the active parallel worktree limit (default 2–3 lanes so parallel Rust builds do not starve `~/.cache/tmp/boardstudio-build.lock`), provider selection, and review delegation; zero overlapping file ownership between active lanes.
- **Avoid unnecessary foundational-crate churn:** Avoid editing foundational crates (`web/crates/ui-primitives`, `core/crates/mechanical-base`) across separate sub-waves unless required; batch foundational edits into a single merge so `lint`, `test`, and `wasm-check` (`incremental = false`) do not trigger repeated full-workspace rebuilds.
- **Tiered verification (`quick` intermediate, full at closeout):** Inside parallel worktrees, run only fast targeted `cargo check` / `cargo test -p <crate>` via `scripts/with-build-lock.sh`. For intermediate sub-wave merges on the coordinator branch, run `python3 scripts/check.py repo tooling` + `python3 scripts/check.py quick`; reserve full `python3 scripts/check.py` for wave closeout (use `python3 scripts/check.py --with-case-live` as the single closeout invocation when explicitly gating Case so `case-live` + `case-placement` never run twice).
- **Unattended Soft-Delete Rule:** To avoid interactive shell safety prompts during unattended runs (especially in Codex), implementers MUST delete files by moving them out of the worktree (`mkdir -p /tmp/boardstudio-trash/<track> && mv <paths> /tmp/boardstudio-trash/<track>/`) and staging with `git add -u`, NEVER `rm`, `rm -rf`, or `git rm`.
- **Immediately `git worktree remove`** every merged or abandoned delegate worktree; never leave stale worktrees accumulating gigabytes of `target/` directories.
- **Review the actual `git diff --stat` and `check_reduction.py` output** before merging any subagent branch.
- **Wave-End Read-Only Audit Gate:** At the end of every wave (after merges, combined `check_reduction.py`, and full `scripts/check.py` pass), dispatch one read-only audit delegate using the closeout review route in [model routing](../../agents/model-routing.md) comparing what was built against the wave's plan and all 10 Iron Laws. If it returns `VERDICT: AUTO-APPROVE NEXT WAVE`, post the 5-line scoreboard and proceed immediately to the next wave unattended. If it returns `BLOCK`, fix any bounded gap (≤ 100 LOC) and re-audit once; if still blocked, stop and escalate to the user.

---

## Using the Mechanical Reduction Gate (`check_reduction.py`)

Every track plan provides an invocation of [check_reduction.py](check_reduction.py). Example:

```bash
python3 docs/plans/clean-slate-reduction/check_reduction.py \
  --base 5aae86ff4 \
  --head HEAD \
  --max-prod-delta -1 \
  --max-test-delta -1 \
  --target-prod-delta -15000 \
  --target-test-delta -25000 \
  --max-script-delta 0 \
  --max-other-delta 200 \
  --must-delete core/crates/mirrored-half/src/mirrored_half/reconcile \
  --must-delete core/crates/mirrored-half/src/mirrored_half/inverse \
  --forbid-symbol reconcile_pairs \
  --forbid-symbol canonical_request
```

*(Passing `--advisory-loc` with negative `--max-*` values converts those negative quotas into advisory targets while keeping hard anti-bloat enforcement at `<= 0`.)*

Exit codes:
- `0` — ALL hard anti-bloat floors (`<= 0` or `-1`), deletion manifests, and forbidden-symbol checks PASSED. Advisory LOC targets print `[TARGET MET]` or `[ADVISORY]` without failing the exit code.
- `1` — One or more hard guardrails FAILED (prints exact violations). **Do not merge or hand back until exit code is `0`.**

---

## Reviewer Rejection Checklist (Run Before Every Merge)

1. Did `check_reduction.py` exit `0` against the true wave base (`dev` or prior merged wave, NOT a mid-branch commit)?
2. Are ALL files in the track's Mandatory Deletion Manifest absent from `git ls-files`?
3. Are ALL Forbidden Symbols absent from `git grep` across `*.rs`?
4. **Feature Parity:** Are ALL user-facing [PRODUCT.md](../../../PRODUCT.md) controls, specialist sections, saved-parameter editors, and workflows preserved — rearchitected cleanly rather than dropped without explicit user approval?
5. **Domain Test Integrity:** Did any production file grow by wrapping an old file instead of replacing it, AND did meaningful pure-Rust domain/invariant tests survive (not deleted solely to pad Test LOC)?
6. Were zero one-off trial/benchmark scripts or giant `.evidence/` markdown files added?
7. Did `cargo fmt --all --check` and the required `scripts/check.py` gates pass?
8. **No Copy-Paste Folds:** Did `--max-file-lines`, `--max-relocation-ratio`, and `git diff --stat` confirm deleted files were genuinely simplified rather than pasted into neighboring files or renamed (`owner.rs` -> `session.rs`)?
9. **Zero Async Ceremony on Sync Edits:** Were `PendingSettlement`, polling `use_effect`s, `ProjectionIdentity` mirrors, and sync-edit generation/request-ID/prop-bag boilerplate deleted from `Runtime::commit` paths?
10. **Ceiling & Signal Discipline:** Do touched UI files stay within their target LOC ceilings without piling `>5` scattered `use_signal`s instead of one cohesive state struct/enum?
11. **Layer Direction:** Did workspaces (`layout_workspace`, `pcb_workspace`, etc.) avoid importing up into `workbench::editor_session` (shared canvas/adapter code lives downward under `presentation/editor/`) and avoid sideways `-> case` dependencies (shared 3D viewer lives in `ui-shared::viewport_3d`)?
12. **Invariant Comments Intact:** Did edits preserve all safety, ordering, sync-gate, ticket, and "why" comments instead of trimming comments to game LOC or file-size limits?
13. **Permanent Safety, Listener & Theme Gates:** Is `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` intact across `core/crates/*` + `web/crates/runtime`, are there zero new UI `Closure::wrap`/`.forget()` leaks (using `ui_shared::DomEventListener`), and does `scripts/check-theme-contrast.py` pass with `FIRST_PAINT_THEME_HEAD` aligned to `web/tailwind.css`?

---

## Wave-End Gate Audit Contract

At the end of **each wave**, the Orchestrator MUST dispatch one **read-only** audit delegate using the closeout review route in [model routing](../../agents/model-routing.md).

### What the Wave-End Auditor Compares Against the Plan
1. **Plan Adherence:** Does the actual merged git diff implement the architecture specified in the wave's plan (e.g., pure derived projector, no in-memory mirror bloat, no worker/wrapper leftovers, genuine simplification rather than copy-paste folds), rather than a workaround or partial wrap?
2. **Structural Gate & Anti-Bloat (`check_reduction.py`):** Did the combined wave commit exit `0` against the true wave base on all structural hard gates (`--must-delete`, `--forbid-symbol`, `--max-file-lines`, `--max-pattern`, `--max-relocation-ratio`, `LAYER-DIRECTION`) and the wave's anti-bloat floor (treating numeric LOC targets as advisory/observational only — never failing a clean diff for not hitting an arbitrary negative LOC quota)?
3. **Deleted Manifest & Forbidden Symbols:** Are 100% of `--must-delete` files gone from `git ls-files` and 0 `--forbid-symbol` hits present?
4. **No Regressions / Bloat:** No new `*_trial.py` / `measure-*.py` scripts, no >100-line `.evidence/` inventories, no raw HTML controls left behind, and no WASM/startup/build regressions.
5. **Test Suite Verification:** Did `cargo fmt --all --check` and full closeout `python3 scripts/check.py` (with `case-live` + `case-placement` auto-triggered or run via `check.py case-live` where applicable, without redundant fat-LTO release builds or duplicate standalone `case-live` runs) pass on the merged wave commit?
6. **Worktree Hygiene:** Were merged/abandoned delegate worktrees pruned cleanly?

### Mandatory Verdict Format
The Neon High auditor MUST end its report with **exactly one** of:
- `VERDICT: AUTO-APPROVE NEXT WAVE` — Orchestrator immediately posts the 5-line wave scoreboard and launches the next wave unattended.
- `VERDICT: BLOCK` — Followed by ≤ 3 concrete, bounded (<100 LOC) required fixes. Orchestrator applies/delegates those fixes, re-runs `check_reduction.py` + `scripts/check.py`, and runs one final Neon High re-audit; if still `BLOCK`, pause and escalate to the user.
