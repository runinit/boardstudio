# Gortex Refactoring Campaign — Waves 5–7 Plan

## Goal

Follow Waves 0–4 (`789cbbea8`, `scripts/check.py quick` green) by systematically decomposing the highest-signal remaining Gortex bottlenecks, extraction candidates, and fan-out hotspots across 3 sequential waves (3 strictly disjoint parallel worktree lanes per wave), while consolidating verified intra-crate exact clones and keeping every wave tight and behavior-preserving.

## Non-Negotiable Guardrails (All Waves)

- **Code exploration (Gortex first):** Query Gortex MCP tools (`explore`/`search`/`read`/`relations`) before falling back to `rg`/`fd`/native reads. Every delegate brief must state this explicitly.
- **Zero behavior change & zero public API breaks:** Preserve all public signatures/exports, floating-point math, diagnostic ordering, error variants/messages, WebGL/WASM lifecycle, DOM IDs, CSS hooks, `ui-shared` layering, `DomEventListener` invariants, `Pending*` guard invariants, and invariant comments verbatim.
- **Panic safety:** Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across all crates.
- **Anti-bloat discipline:** Decompose into genuinely cohesive phase/mode helpers with narrow signatures — no thin 3-line forwarding wrappers, no redundant parameter unpacking (reuse context structs), no unnecessary allocations/clones, and pair decomposition with real deduplication wherever clean.
- **Strictly disjoint lane ownership:** No file may be modified by more than one concurrent lane within a wave. Cap at 3 concurrent worktrees total (waves execute sequentially on `dev`: Wave 5 → Wave 6 → Wave 7).
- **Build lock & fast worktree verification:** Inside worktrees, run only crate-scoped checks under FD 9 (`exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`). Reserve `python3 scripts/check.py quick` for coordinator merge passes on `dev`.
- **Formatting:** Format root workspace Rust files with `cargo fmt --all --check`; format modified `cad/` files surgically with `rustfmt --edition 2024 <files>` (never `cd cad && cargo fmt --all`).
- **CAD refresh rule:** After any `cad/` change (Wave 7), run `python3 scripts/build-web.py --providers-only` before `python3 scripts/check.py quick` or `cad/scripts/test-cad-browser.py`.
- **Untouched unrelated working-tree files:** Never stage or modify unrelated local files (e.g., `.gitignore`, `AGENTS.md`, `GEMINI.md`, untracked files).
- **Mandatory closeout per wave:** Merge completed lanes onto `dev`, immediately `git worktree remove` merged worktrees (verify `df -h .` > 50 GiB free), run `cargo fmt --all --check && python3 scripts/check.py quick`, run a read-only **Codex Sol** (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) review, fix all Blocker/High/Medium (and straightforward Low) findings directly in the coordinator thread, re-verify green, update the Wave Tracker below, commit on `dev`, and trigger the next wave thread.

---

## Wave Tracker

| Wave | Scope | Status | Commits on `dev` |
| --- | --- | --- | --- |
| **Wave 5** | `layout-core`, `web/crates/case`, `core/crates/kernel` (+ `artifact` UUID dedup) | Done | `103693419`, `f4a4b2b7f`, `43bf54fcf`, `48b83438d`, `95b5e409f` |
| **Wave 6** | `web/crates/workspaces`, `web/crates/runtime`, `footprints` | Done | `dd1dce367`, `b4ab4d9d4`, `a2cf4fbb6`, `805cec080` |
| **Wave 7** | `cad/core`, `core/crates/mechanical`, `renderer` (+ CAD provider refresh) | Done | `f5cce11f5`, `cf94fb511`, `49a7040cc`, `7397a3081`, `39ac2a9f6` |

---

## Wave 5 — Web Interaction Monoliths & Core Kernel Matrix/Outline

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Verification |
| --- | --- | --- | --- |
| **5A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `web/crates/layout-core/src/matrix_relations/view_details.rs`, `web/crates/layout-core/src/interaction.rs` (+ optional private sibling submodule(s) under `web/crates/layout-core/src/`) | Decompose `View::key` (`view_details.rs:198`, 280 lines, #1 Gortex extraction candidate, 27 callers, `fan_out: 52`) and `CanvasInteraction::handle` (`interaction.rs:443`, 231 lines, `cyclomatic: 53`, `cognitive: 139`).<br>**Checks:** `cargo fmt --all --check`, `cargo clippy -p boardstudio-web-layout-core --all-targets -- -D warnings`, `cargo test -p boardstudio-web-layout-core`. |
| **5B** | `muse` / `muse-wonder-1.0` (`reasoningEffort: "high"`) | `web/crates/case/src/case_viewport/gesture.rs` (+ optional private sibling submodule(s) under `web/crates/case/src/case_viewport/`) | Decompose `handle_case_gesture` (`gesture.rs:194`, 294 lines, #1 Gortex bottleneck overall, `score: 274`, `cyclomatic: 49`, `cognitive: 135`) into cohesive gesture-phase handlers and tighten `CaseGestureContext` plumbing.<br>**Checks:** `cargo fmt --all --check`, `cargo clippy -p boardstudio-web-case --all-targets -- -D warnings`, `cargo test -p boardstudio-web-case`. |
| **5C** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `core/crates/kernel/src/matrix.rs`, `core/crates/kernel/src/matrix/layout/reflection.rs`, `core/crates/kernel/src/outline.rs`, `core/crates/kernel/src/outline_cleanup.rs` | Decompose `set_matrix` (`matrix.rs:620`, 264 lines, #4 Gortex bottleneck, `cyclomatic: 42`, `cognitive: 119`) and `reflection::sync` (`reflection.rs:225`, 240 lines, #5 Gortex extraction, `fan_out: 38`); deduplicate identical `path_bounds` across `outline.rs:76` and `outline_cleanup.rs:38`.<br>**Checks:** `cargo fmt --all --check`, `cargo clippy -p boardstudio-core-kernel --all-targets -- -D warnings`, `cargo test -p boardstudio-core-kernel`. |

**Wave 5 Coordinator Pass XD:** Deduplicate identical FNV UUID helper across `core/crates/artifact/src/artifact/kicad.rs:83` (`uuid`) and `core/crates/artifact/src/artifact/source.rs:889` (`deterministic_uuid`), run `cargo test -p boardstudio-core-artifact`, run `cargo fmt --all --check && python3 scripts/check.py quick`, run Codex Sol read-only review, resolve findings, update tracker, commit, and wake Wave 6.

---

## Wave 6 — UI Fan-Out Hotspot, Runtime Orchestration & Footprints

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Verification |
| --- | --- | --- | --- |
| **6A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `web/crates/workspaces/src/library.rs` (+ optional private submodule(s) under `web/crates/workspaces/src/library/`) | Decompose `Library` (`library.rs:423`, #1 production hotspot by community crossings: `fan_out: 271`, `community_crossings: 56`) into cohesive hooks/section components while preserving all DOM IDs, CSS hooks, `ui-shared` primitives, and `DomEventListener` invariants.<br>**Checks:** `cargo fmt --all --check`, `cargo clippy -p boardstudio-web-workspaces --all-targets -- -D warnings`, `cargo test -p boardstudio-web-workspaces`. |
| **6B** | `muse` / `muse-wonder-1.0` (`reasoningEffort: "high"`) | `web/crates/runtime/src/runtime/exports.rs`, `web/crates/runtime/src/runtime/effects.rs` (and `mechanical_export.rs` only if cleanly breaking the `effects ↔ mechanical_export` re-entrancy cycle with zero behavior change) | Decompose `Runtime::generate_preview_batches` (`exports.rs:331`, 242 lines, `fan_out: 65`) and `Runtime::run` (`effects.rs:297`, 199 lines, `score: 220`, `cognitive: 70`). Preserve exact `Pending*` guard ownership, effect ordering, and zero extra awaits.<br>**Checks:** `cargo fmt --all --check`, `cargo clippy -p boardstudio-web-runtime --all-targets -- -D warnings`, `cargo test -p boardstudio-web-runtime`. |
| **6C** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `footprints/src/geometry.rs`, `footprints/src/generators/ceoloide/switch_choc_v1_v2.rs` | Decompose `geometry::geometry` (`geometry.rs:72`, 218 lines, #2 Gortex bottleneck overall, `score: 256`, `cyclomatic: 48`, `cognitive: 156`, `fan_out: 57`) and `switch_choc_v1_v2::body` (`switch_choc_v1_v2.rs:59`, `cyclomatic: 60`, `cognitive: 137`).<br>**Checks:** `cargo fmt --all --check`, `cargo clippy -p boardstudio-footprints --all-targets -- -D warnings`, `cargo test -p boardstudio-footprints`. |

**Wave 6 Coordinator Pass XD:** Merge lanes, prune worktrees, run `cargo fmt --all --check && python3 scripts/check.py quick`, run Codex Sol read-only review, resolve findings, update tracker, commit, and wake Wave 7.

---

## Wave 7 — CAD Core, Mechanical Compilers & Renderer Scene

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Verification |
| --- | --- | --- | --- |
| **7A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `cad/core/src/collision_qualification/query.rs`, `cad/core/src/layered/preview/ops.rs`, `cad/core/src/step/cadmpeg.rs`, `cad/core/src/layered/build.rs` | Decompose `query::distance` (`query.rs:226`, #2 Gortex extraction, 55 callers), `preview/ops::apply` (`ops.rs:68`, #3 Gortex extraction, 39 callers), `step/cadmpeg::build` (`cadmpeg.rs:27`, #3 Gortex bottleneck, `score: 249`), and `layered/build::build_ops` (`build.rs:770`, `score: 219`). Format modified `cad/` files surgically with `rustfmt --edition 2024 <files>`.<br>**Checks:** `cargo clippy --manifest-path cad/Cargo.toml -p boardstudio-cad --all-targets -- -D warnings`, `cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad --profile cad-test`. |
| **7B** | `muse` / `muse-wonder-1.0` (`reasoningEffort: "high"`) | `core/crates/mechanical/src/mechanical/compilers/sandwich.rs`, `core/crates/mechanical/src/mechanical/compilers/two_piece.rs`, `core/crates/mechanical/src/mechanical/joints.rs` | Decompose `SandwichCompiler::compile` (`sandwich.rs:20`, 286 lines, `fan_out: 46`), `two_piece::build_shells` (`two_piece.rs:343`, `cyclomatic: 57`), and `compile_joints` (`joints.rs:308`, 222 lines, `cognitive: 94`, `fan_out: 38`). Preserve diagnostic ordering, `EvenOdd` overlay invariants, and all invariant comments.<br>**Checks:** `cargo fmt --all --check`, `cargo clippy -p boardstudio-core-mechanical --all-targets -- -D warnings`, `cargo test -p boardstudio-core-mechanical`. |
| **7C** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `renderer/src/wasm/scene.rs`, `renderer/board-mesh/src/board.rs` | Decompose `build_scene` (`scene.rs:724`, `score: 225`, `cyclomatic: 35`, `cognitive: 97`) and `build_board_local_geometry_with_hooks` (`board.rs:164`, `cognitive: 110`). Zero WebGL/WASM behavior change and zero added hot-path allocations.<br>**Checks:** `cargo fmt --all --check`, `cargo check -p boardstudio-renderer --target wasm32-unknown-unknown --all-targets`, `cargo clippy -p boardstudio-renderer --target wasm32-unknown-unknown --all-targets -- -D warnings`, `cargo test -p boardstudio-renderer -p boardstudio-board-mesh`. |

**Wave 7 Coordinator Pass XD & Campaign Closeout:** Merge lanes, prune worktrees, refresh CAD web package (`python3 scripts/build-web.py --providers-only`), run `cargo fmt --all --check && python3 scripts/check.py quick` and `python3 cad/scripts/test-cad-browser.py` (all under FD 9 build lock), run Codex Sol read-only review, resolve findings, re-verify green, update tracker to Done, commit on `dev`, and run a post-campaign Gortex health/bottleneck/extraction check to record the final delta.
