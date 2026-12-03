# CodeGraph Hygiene, Panic Safety, and Structural Decomposition Plan

## Goal

Build on commit `179c20fc9` (which consolidated duplicate helpers and cut `codegraph cycles` from 25 groups / 160 files to 7 groups / 35 files) to:
1. Drive `codegraph cycles` to **0 groups / 0 files** (eliminating all 8 remaining real intra-crate cycles plus the `contracts/rust` bare `pub use` resolver ambiguity).
2. Expand `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` across all remaining workspace crates and clean up `#[allow(dead_code)]`, `#[allow(unused_imports)]`, and `.forget()` pockets.
3. Decompose the largest production files (>1,000 non-test LOC), god functions (>500 lines), and `#[allow(clippy::too_many_arguments)]` hotspots into clean, acyclic modules.

## Non-Negotiable Guardrails

- **Zero behavioral regressions & zero public API breaks:** Preserve all public exports via `pub use` re-exports and preserve all stable DOM IDs, CSS hooks, E2E selectors, and `ui-shared` layering invariants.
- **Strictly disjoint lane ownership:** No file may be modified by more than one concurrent lane within a wave.
- **No `unwrap`/`expect` regressions:** Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green on every covered crate.
- **Build lock discipline:** Inside worktrees, run only fast crate-scoped checks (`cargo test -p ...`, `cargo clippy -p ...`) under FD 9 `flock "$HOME/.cache/tmp/boardstudio-build.lock"` (`BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`). Reserve `scripts/check.py` for coordinator merges.
- **Formatting:** Format modified Rust files surgically with `rustfmt --edition 2024 <files>`. Never run `cd cad && cargo fmt --all`.
- **Untouched local files:** Never modify `AGENTS.md`, `GEMINI.md`, or `opencode.jsonc`.
- **Mandatory review & cleanup:** After merging each wave, remove merged worktrees immediately, run `codegraph index && codegraph cycles`, run a read-only architectural review before closing the wave, and run full `python3 scripts/check.py` before final closeout.

---

## Wave 1 — Eliminate All Remaining Circular Module Imports (`codegraph cycles` -> 0)

Status: **Done** (`22f7af2eb`, `8c596ee85`, `b56a4ff6b` — `codegraph cycles` reports 0 groups / 0 files; `check.py repo tooling lint typecheck` passed)

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Done Conditions |
| --- | --- | --- | --- |
| **1A** | `antigravity` / `gemini-4-hydrogen` (`medium`) | `contracts/rust/src/*`, `footprints/src/*`, `cad/wasm/src/model*` | 1. Extract `Vec2`/`Vec3`/`MAX_COORDINATE_MM` into a leaf module in `contracts/rust/src/` so `case.rs` and `polygon.rs` do not import `crate::lib`; qualify `pub use self::export::{...}` and `pub use self::polygon::{...}` in `contracts/rust/src/lib.rs` to eliminate the CodeGraph cross-crate name collision.<br>2. Move `is_js_space` out of `footprints/src/lib.rs` into `footprints/src/number.rs` (or a leaf module) so `number.rs` no longer imports `crate::lib`; clean up `#[allow(unused_imports)]` in `footprints/src/params.rs` if obsolete.<br>3. Extract shared JS/mesh bridge types & helpers from `cad/wasm/src/model.rs` into a leaf submodule so `model.rs` and `model/qualified.rs` are acyclic. |
| **1B** | `antigravity` / `gemini-4-hydrogen` (`medium`) | `core/crates/kernel/src/{geometry.rs,geometry2d.rs,outline.rs,geometry/*}`, `core/crates/artifact/src/*`, `core/crates/kicad-source/src/*` | 1. Break the 3-file cycle among `kernel/src/{geometry.rs, geometry2d.rs, outline.rs}` into a strict DAG.<br>2. Break the 2-file cycle between `artifact/src/artifact/mod.rs` and `artifact/src/artifact/outline.rs`; remove obsolete `#[allow(unused_imports)]` in `artifact/src/lib.rs` if clean.<br>3. Break the 2-file cycle between `kicad-source/src/mechanical_extract/board_source.rs` and `kicad-source/src/preview.rs` (including test-only imports); check `#[allow(unused_imports)]` in `kicad-source/src/lib.rs`. |
| **1C** | `antigravity` / `gemini-4-hydrogen` (`medium`) | `web/crates/case/src/case_viewport*`, `web/crates/case/src/mechanical_pair.rs`, `web/crates/layout/src/workspace/{runtime_providers.rs,scene/inputs.rs,test_support.rs,types.rs,*}` | 1. Break `case_viewport.rs` <-> `case_viewport/gesture.rs` by moving shared selection/state types into a leaf module; clean up `#[allow(unused_imports)]` in `mechanical_pair.rs` if unused.<br>2. Break the 4-file cycle among `layout/src/workspace/{runtime_providers.rs, scene/inputs.rs, test_support.rs, types.rs}` into a strict DAG while preserving all public/crate APIs and DOM IDs. |

**Wave 1 Exit Gate:** `codegraph index && codegraph cycles` reports **0 groups / 0 files**; `python3 scripts/check.py repo tooling lint typecheck` + touched crate tests pass; read-only review clean.

---

## Wave 2 — Panic Safety (`unwrap_used`/`expect_used` Deny Expansion) & Lint/Dead-Code Hygiene

Status: **Done** (`2d38d5b4c`, `ad9e21759`, `4ee07b0b8` — all first-party workspace crates deny `unwrap_used`/`expect_used`; `codegraph cycles` 0; `check.py repo tooling lint typecheck` passed)

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Done Conditions |
| --- | --- | --- | --- |
| **2A** | `antigravity` / `gemini-4-hydrogen` (`medium`) | `contracts/rust/src/*`, `footprints/src/*`, `renderer/src/*`, `application/src/*` | Add `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` to all four crates; replace any production `.unwrap()`/`.expect()` calls cleanly; remove `#[allow(clippy::too_many_arguments)]` in `footprints` and `renderer` where clean. |
| **2B** | `antigravity` / `gemini-4-hydrogen` (`medium`) | `web/crates/{host,worker-host,catalogue,ui-model,ui-shared}/src/*` | Add `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` to all five crates; replace any real production `.unwrap()`/`.expect()` calls; audit and remove/narrow `#[allow(dead_code)]` in `ui-shared/src/ui/{alert,button,input,separator}.rs` and `host/src/project_listing.rs`; audit `.forget()` in `worker-host/src/cad_worker.rs`. |
| **2C** | `antigravity` / `gemini-4-hydrogen` (`medium`) | `web/crates/{layout-core,layout,case,parts,pcb,workspaces}/src/*`, `web/src/*` | Add `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` to all seven crates; replace any real production `.unwrap()`/`.expect()` calls; audit `.forget()` in `web/src/service_worker.rs` (migrate to `DomEventListener` or document process-lifetime invariant). |

**Wave 2 Exit Gate:** Every first-party workspace crate enforces `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`; `codegraph cycles` stays at 0; `python3 scripts/check.py repo tooling lint typecheck` + native/wasm clippy pass; read-only review clean.

---

## Wave 3 — Decompose Oversized Modules, God Functions & `too_many_arguments` Hotspots

Status: **Done** (`8ae83d44e`, `588ac05be`, `38c7fc3a0`, review fixes `09df59e` — `codegraph cycles` 0; `repo`, `tooling`, `build`, `lint`, `test`, `run-wasm-tests` 50/50, `drag`, `ergogen-parity`, `model-lookup-pilot`, and `test-cad-provider.py` passed; `run-drag-browser.py --suite collision` and `--suite case-live` timed out and need follow-up)

| Lane | Provider / Model | Owned Paths (Disjoint) | Scope & Done Conditions |
| --- | --- | --- | --- |
| **3A** | `antigravity` / `gemini-4-hydrogen` (`high`) | `cad/core/src/*`, `core/crates/mechanical/src/*` | 1. Split `cad/core/src/layered/preview.rs` (1,462 prod LOC) into focused submodules; audit `#[allow(dead_code)]` in `brep3d/geom.rs`; remove `#[allow(clippy::too_many_arguments)]` in `cad/core` via cohesive structs.<br>2. Decompose `build_case` (694 lines) in `mechanical/gasket/internal/assembly.rs`, `collect_part_geometry` (558 lines) in `mechanical/part_geometry.rs`, and split `mechanical/src/electrical.rs` (1,340 prod LOC); clean up `#[allow(unused_imports)]` in `mechanical/src/lib.rs` and `too_many_arguments` in `mechanical`. |
| **3B** | `antigravity` / `gemini-4-hydrogen` (`high`) | `core/crates/kernel/src/*`, `core/crates/model/src/*`, `web/crates/layout-core/src/*` | 1. Split `core/crates/kernel/src/geometry.rs` (1,385 prod LOC) and `core/crates/model/src/model/components.rs` (1,271 prod LOC) into focused acyclic submodules.<br>2. Decompose `build_operation` (562 lines) in `web/crates/layout-core/src/matrix_transform_operation/build.rs` into clear stages. |
| **3C** | `antigravity` / `gemini-4-hydrogen` (`high`) | `web/crates/worker-host/src/*`, `web/crates/layout/src/objects/*`, `web/crates/pcb/src/*`, `web/crates/ui-shared/src/viewport_3d/*`, `web/crates/case/src/*`, `web/crates/parts/src/*` | 1. Split `worker-host/src/cad_worker.rs` (1,343 prod LOC) and `layout/src/objects/layout_rail.rs` (1,299 prod LOC) into focused submodules.<br>2. Decompose `PcbMountedModuleInspector` (610 lines) in `pcb/src/pcb_module_inspector.rs` and `AssemblyViewer3d` (530 lines) in `ui-shared/src/viewport_3d/assembly_viewer.rs`.<br>3. Replace remaining `#[allow(clippy::too_many_arguments)]` in `ui-shared`, `layout`, `case`, `parts`, and `pcb` with cohesive structs. |

**Wave 3 & Final Exit Gate:** `codegraph cycles` stays at 0; zero new `unwrap`/`expect` or `Closure::wrap`/`.forget()` leaks; read-only architectural review clean; full `python3 scripts/check.py` (including CAD web build & browser tests) passes.
