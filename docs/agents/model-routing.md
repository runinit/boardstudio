# Model routing

The user's direct requests take precedence over these defaults. Select from the available catalog via `orchestrator_capabilities`; do not switch providers without the user requesting it. If a requested selection is unavailable, report that rather than silently substituting another provider.

- **Default service tier only:** Never pass `serviceTier: "priority"` or `fastMode: true` unless explicitly requested by the user.
- **T3 Code delegation.** Use the current thread to coordinate. For named models and separate checkouts, call `orchestrator_capabilities` before the first `delegate_task`. Choose isolation by task, regardless of model. Use `shared` for read-only reviews and `worktree` for independent implementation.
- **Apply [scope and ownership](../../AGENTS.md#scope-ownership-and-review) before selecting a model.**
  - Handle small tasks, a coupled cutover and small review fixes directly, even across many files. If two tracks could invent the same policy, input builder or fixture, give the shared work one owner and settle it before splitting consumers.
  - Use `delegate_task` (`isolation: "worktree"`, `mode: "async"`) for independent changes with disjoint writes and separately verifiable outcomes. Cap concurrency at three worktrees to protect the shared build lock and disk. File count alone never requires parallel work.
  - Run an independent read-only `delegate_task` (`isolation: "shared"`) after major waves. Review the integrated behavior, including duplication introduced across lanes and any old path that survived the cutover.
- **Batch merges and verification.** Follow the [integration and closeout gates](../../.agents/skills/multi-wave-orchestration/SKILL.md#integrate-and-measure). Keep delegate checks targeted and run shared checks after integration even when Git reports no conflicts.

## Rotate free implementation models

For unpinned implementation work, use as many suitable free models as the independent tasks allow. Keep the requested coordinator. Explicit model, provider, effort, exclusion and spending instructions always win. A pinned assignment that cannot run must be reported to the user.

The 2026-12-17 catalog advertised these five free routes through `acpRegistry_cmd`. These are starting assignments, not capability benchmarks. Use the live [catalog lookup](model-lookup.md) to verify the exact pair, child-task support and options. Include newly advertised free routes within the user's provider choices on a bounded first task. Exclude disabled routes and models without an explicit free designation unless the user confirms free access.

| Model | Exact model ID on `acpRegistry_cmd` | Initial implementation scope |
| --- | --- | --- |
| Beam 1.0 Contributor | `reflection/beam-contributor:free` | Structured Core edits with a focused regression check |
| Glyph Cluster | `stealth/glyph-cluster:free` | Bounded adapter or dead-code removal with a caller inventory |
| Tinsel Alpha | `stealth/tinsel-alpha:free` | Test fixtures, tooling or isolated UI changes |
| Crux Alpha | `stealth/crux-alpha:free` | Localized fixes or independent intermediate review of another model's work |
| Flint 1.1 | `recursive/flint-v1.1:free` | Single-file fixes, documentation or isolated tests only. Exclude multi-file Rust refactors after two incomplete attempts. |

1. Carry forward assignment counts, last use, outcomes and cooldowns in the existing campaign brief or thread across waves. Count launches including failed starts. Pick the least-used eligible model, breaking ties by longest idle time and then table order. Prefer different eligible models for concurrent work. Keep one active assignment per model and the three-worktree ceiling. Never split coupled work to fill slots.
2. Verify the first change from each unfamiliar route before increasing scope. Check its diff, actual test execution and retained behavior. Narrow scope after incomplete attempts. Keep independent review separate from authorship and reserve enough capacity for integration and final review.
3. Recheck eligibility after a catalog or launch error. Report models used, exclusions, capacity failures and known reset times in the wave handoff. A catalog entry establishes availability for selection only. Never infer remaining quota from it.

## Approved implementation fallbacks

When no suitable free model is available, rotate among these user-approved routes for unpinned work. Use the same least-used rule and break ties in the order below. Return to free routes for new assignments as capacity recovers. Record the reason for fallback and the actual route. These routes may consume usage.

| Model | Provider | Model ID | Option |
| --- | --- | --- | --- |
| Spark High | `muse` | `muse-spark-1.3` | `reasoningEffort: "high"` |
| Ember Max | `muse` | `muse-ember-1.1` | `reasoningEffort: "max"` |
| Terra | `acpRegistry_cmd` | `gpt-6.1-terra` | Provider default, omit effort |
| Astra Low | `codex` | `gpt-6.3-astra` | `reasoningEffort: "low"` |
| Sonnet Medium | `claudeAgent` | `claude-sonnet-5-5` | `effort: "medium"` |

Apply provider cooldowns across both pools. A shared `acpRegistry_cmd` limit also rules out Terra. A Muse account limit rules out both Spark and Ember. Skip and report unavailable combinations. Never change the effort or use an unapproved route to bypass a limit.

## Capacity and recovery

- Respect reported low-balance warnings, reset times and Retry-After. On a model-specific limit, skip that model until reset and rotate to the next eligible free model. Without a reset time, park it for the wave and reassess on the next real assignment.
- All five free routes share a provider and may share limits. On a provider/account limit, pause the whole affected pool until reset or confirmed recovery. Treat ambiguous 429s as shared pressure until clarified. Avoid retry bursts, repeated probes, and switching accounts to bypass a limit.
- Before reassignment, ensure the original writer has stopped. Inspect worktree status including untracked files, diff and commits against the wave base. Preserve partial work, hand off only the remaining scope and follow the [cleanup checklist](../../AGENTS.md#required-cleanup-after-every-task). Never duplicate an active lane.
- When both pools are exhausted, continue independent work within the coordinator's existing remit. Report blocked assignments and the earliest known reset. Other routes require separate authorization.

## Other authorized routes

Use these only within user-approved provider and cost constraints. Check advertised options before selection.

- **Coordination** — Antigravity Orchestrator (Neon) (`gemini-pro-orchestrator-neon`), Neon (`gemini-4-neon`) or Muse Wonder (`muse-wonder-1.0`). Conserve Claude quota for difficult decisions and final review.
- **Complex cutovers** — Antigravity Hydrogen (`gemini-4-hydrogen`), Muse Spark (`muse-spark-1.3`), Codex Astra (`gpt-6.3-astra`) or Sol (`gpt-6.2-sol`) when permitted. Reserve Claude Opus 5.5 for the hardest architecture work and Sonnet 5.5 for complex web or worker changes.
- **Independent final review** — Claude Opus 5.5, Codex Sol or Antigravity Neon within the remaining authorized capacity.

Collect research at low effort, then route synthesis according to its complexity. A long command alone does not justify an expensive model; route diagnosis by the complexity of the problem.

In the brief, identify the live caller, decision owner, files the delegate can edit, existing implementation and test to reuse, expected behavior, retirement work and stopping condition. A handoff needs a verified change and checks, a reproducible failure with a different next experiment, or the exact blocker. After two inconclusive attempts, restate the user goal and blocker, then escalate the evidence and a materially different experiment. Respect the user's provider choices.
