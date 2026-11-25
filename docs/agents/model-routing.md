# Model routing

The user's direct requests take precedence over these defaults. Select from the available catalog via `orchestrator_capabilities`; do not switch providers without the user requesting it. If a requested selection is unavailable, report that rather than silently substituting another provider.

- **Default service tier only:** Never pass `serviceTier: "priority"` or `fastMode: true` unless explicitly requested by the user.
- **T3 Code coordinator & `delegate_task` rule:** A top-level thread launched for a multi-track wave acts as a **coordinator**, not a leaf child. Whenever delegating to a specific model (`gemini-4-hydrogen`, Pi, Codex, Claude) or isolating edits in a separate worktree, use T3 **`delegate_task`** (`isolation: "worktree"`, `mode: "async"`) after calling `orchestrator_capabilities`—never Antigravity's native `invoke_subagent` (which only accepts `inherit`/`flash_lite`/`flash`/`pro` and cannot select specific models or T3-managed worktrees). Reserve native `research` / `invoke_subagent` for quick in-thread read-only lookups.
- **Selective delegation threshold (do not always delegate, and do not run multi-track waves solo):**
  - **Do directly in the active thread:** Small, tightly coupled, or single-crate tasks (< ~5 files) and small review fixes where worktree/cold-compile/merge overhead exceeds the task.
  - **Delegate via `delegate_task` (`isolation: "worktree"`, `mode: "async"`):** 2–3 file/crate-disjoint tracks in a wave, or high-volume mechanical sweeps (> ~10–15 files). Cap at **2–3 concurrent worktree lanes** so parallel Rust builds do not starve `~/.cache/tmp/boardstudio-build.lock` or disk space.
  - **Read-only reviews (`isolation: "shared"`):** Run 1 independent read-only `delegate_task` after major waves (zero worktree disk/compile cost).
- **Multi-provider load spreading:** Spread concurrent implementation lanes across providers instead of funneling every lane through a single pool:
  - **Lane 1:** **Antigravity** Hydrogen (`antigravity` / `gemini-4-hydrogen`, `thought_level`: `"low"` mechanical, `"medium"` standard multi-file refactors, `"high"` complex invariants).
  - **Lane 2:** **Pi** (`pi` / `meta/muse-spark-1.3-contributor`, `thinking: "xhigh"`) or **Codex** Sol (`codex` / `gpt-6.2-sol`, `reasoningEffort: "medium"`/`"high"`).
  - **Lane 3 (if a 3rd disjoint lane exists):** **Codex** Terra (`codex` / `gpt-6.1-terra`, `reasoningEffort: "low"`/`"medium"`), **Muse** (`muse` / `muse-spark-1.3`, `reasoningEffort: "high"`/`"xhigh"`), or a second **Antigravity** Hydrogen.
- **Batch merges & selective reviews:** Delegates run only fast, targeted crate checks (`cargo test -p ...`, `cargo clippy -p ...`). Merge completed worktrees in one coordinator pass (`cargo fmt --all --check && python3 scripts/check.py repo tooling`, then full `python3 scripts/check.py`), immediately `git worktree remove` merged worktrees, and reserve **Claude** (`claude-sonnet-5-5` / `claude-opus-5-5`, `isolation: "shared"`) strictly for read-only reviews.

| Work | Preferred route (spread across concurrent lanes) |
| --- | --- |
| Wave coordination, architecture slicing, merges & final gates | **Antigravity** Orchestrator (Neon) (`gemini-pro-orchestrator-neon`, `thought_level: "medium"`) or Neon (`gemini-4-neon`, `thought_level: "high"`). |
| Deep architectural cutovers & complex invariants | **Antigravity** Hydrogen (`gemini-4-hydrogen`, `thought_level: "high"`), **Pi** `meta/muse-spark-1.3-contributor` (`thinking: "xhigh"`), or **Codex** Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`); **Muse** Spark 1.3 (`muse-spark-1.3`, `reasoningEffort: "xhigh"`/`"max"`) as overflow. |
| Standard multi-file refactors & native test conversions | **Antigravity** Hydrogen (`gemini-4-hydrogen`, `thought_level: "medium"`), **Pi** `meta/muse-spark-1.3-contributor` (`thinking: "xhigh"`), or **Codex** Sol (`gpt-6.2-sol`, `reasoningEffort: "medium"`) / Terra (`gpt-6.1-terra`, `reasoningEffort: "medium"`). |
| Mechanical cleanups, >10-file sweeps & dead-code deletion | **Antigravity** Hydrogen (`gemini-4-hydrogen`, `thought_level: "low"`/`"medium"`), **Codex** Terra (`gpt-6.1-terra`, `reasoningEffort: "low"`), or **Pi** `meta/muse-spark-1.3-contributor` (`thinking: "xhigh"`). |
| Read-only architectural, diff, and invariant reviews *(reviews only — `isolation: "shared"`)* | **Claude** Sonnet 5.5 (`effort: "medium"`) or Opus 5.5 (`effort: "medium"`/`"high"`); optional **Antigravity** Neon (`high`) wave-end gate audits when explicitly requested. |

Collect research at low effort, then route synthesis according to its complexity. A long command alone does not justify an expensive model; route diagnosis by the complexity of the problem.

Coordinate delegated implementation with pointers. Specify the exact owned files, expected regression, passing behavior, and concrete done condition or blocker in the implementation handoff. A handoff is complete with a verified change and checks, a reproducible failure and a concrete materially different next experiment, or the exact blocker. After two inconclusive attempts, restate the user goal and blocker, then escalate the evidence and a materially different next experiment. Respect the user's provider choices when escalating.
