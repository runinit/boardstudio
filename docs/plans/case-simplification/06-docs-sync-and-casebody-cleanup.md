# Post-Campaign Polish Slice 2: Architecture Docs Sync, `CaseBody::wall_*` Removal & Minor Cleanups

| Field | Value |
| --- | --- |
| **Slice** | Polish Slice 2 — Architecture Docs Sync + `CaseBody::{wall_height, wall_thickness}` Removal + Track 1 Minor Lows |
| **Base Commit** | `7cc370d7f` (`dev`) |
| **Branch (Worktree)** | `chore/docs-sync-and-casebody-cleanup` |
| **Status** | Ready for Handoff |
| **Coordinator Target** | `antigravity` / `gemini-pro-orchestrator-neon` (`thought_level: "low"`) |

---

## 1. Scope & Verified Findings

Three clean, low-risk post-campaign follow-ups verified at `7cc370d7f`:

1. **Remove redundant `CaseBody::{wall_height, wall_thickness}` metadata fields (`contracts/rust/src/case.rs:1002-1004`):**
   - `CaseBody::wall_thickness` has **zero** production geometry readers left (only `cad/core/src/layered/{validation.rs,pcb.rs}` defensive checks and `cad/wasm/src/model/generated/cache.rs` hashing).
   - `CaseBody::wall_height` is only read in two places:
     - `contracts/rust/src/case.rs:1033` (`CaseBody::plate_has_walls()`), which **already** has an exact `BodyOp` fallback (`cavity:*` or `BodyOp::Extrude` with `z_max - z_min > thickness + 1e-6`).
     - `core/crates/modules/src/modules/occupancy.rs:329,364`, where for a lid shell (`lid_shell` in `compilers/shared.rs:636-662`), `BodyOp::Extrude` spans `[z, z + wall_height + thickness]`, so `roof_underside_z = stock_top - thickness = z + wall_height` — directly derivable from `BodyOp::Extrude` with zero redundant metadata on `CaseBody`.
   - Deleting both fields removes redundant metadata from `contracts/rust`, `cad/wasm/src/model/generated/cache.rs`, `ShellBuilder::multi_band_shell`, and ~18 struct literals/tests across `core/` and `cad/`.
2. **Fix two non-blocking Track 1 reviewer lows:**
   - `core/crates/modules/src/modules/preview.rs:150`: replace manual single-outer `push_preview_extrude` by delegating to `crate::case::grouped_extrude_ops(&body_ir.contours, &body_ir.body.id, "preview-extrude", z, z + body_ir.body.thickness)`.
   - `core/crates/mechanical-base/src/mechanical/shell_builder.rs:371`: in `ShellBuilder::rewrite_extrude_holes`, match existing `BodyOp::Extrude` ops by outer contour geometry/ring rather than fragile positional index so reordered extrude ops cannot assign holes to the wrong shell.
3. **Sync architecture docs with the completed 4-track campaign:**
   - `docs/architecture.md`: add `core/crates/body-preview/`, `core/crates/modules/`, and `core/crates/electronics/` to the crate map and update `mechanical-base` / `mechanical-compilers` / `mechanical-worker` descriptions.
   - `docs/architecture-case-generation.md`: update outdated pre-Track-1/4 references (`EnclosureDatums::solve_with_occupied_and_battery_mode` → `DatumSolveInput`, old stage file paths, `gasket/**` moved to `mechanical-compilers`, `boardstudio-core-{modules,electronics}`, `ShellBuilder`, `BodyOp`-only IR / ADR-0044, `EnclosureArchitecture` / v10 / ADR-0043, `LivePlacementContext`, `MechanicalPreviewPatch`, and 2-tier meshing: Tier 1 `boardstudio-body-preview` in `mechanical-worker` + Tier 2 Exact B-rep in `cad-worker`).

---

## 2. File-Disjoint Parallel Lane Split

This slice splits cleanly into **2 strictly file-disjoint lanes** (run via `delegate_task` with `isolation: "worktree"`, `mode: "async"`, or sequentially if preferred):

### Lane A — Code Cleanup (`CaseBody::wall_*` Removal + Track 1 Lows)
- **Suggested model:** `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) or `muse` / `muse-spark-1.3` (`reasoningEffort: "high"`).
- **Exact changes:**
  1. `contracts/rust/src/case.rs`:
     - Remove `wall_height: Option<f64>` and `wall_thickness: Option<f64>` from `CaseBody` and `CaseBody::default()`.
     - Simplify `CaseBody::plate_has_walls(&self)` to check `self.ops` only (`BodyOp::SubtractPrism { id: "cavity:*" }` or `BodyOp::Extrude` height `> self.thickness + 1e-6`). Update the `plate_has_walls` unit test at lines 1185–1245 accordingly.
     - Add a concise helper `pub fn extrude_z_span(&self) -> Option<(f64, f64)>` (or `pub fn lid_roof_underside_z(&self) -> Option<f64>`) on `CaseBody` if helpful for `occupancy.rs`.
  2. `core/crates/modules/src/modules/occupancy.rs`:
     - Derive lid `boss_z` (`stock_top - thickness - support.height` when `is_lid_shell()`, falling back to `base - support.height` if no `Extrude` ops) and `stock` range purely from `BodyOp::Extrude` + `base`/`thickness`.
     - Verify every `occupancy.rs` test passes (if any test fixture constructs a lid without `Extrude` ops, add the matching `Extrude` op representing the actual shell stock).
  3. `core/crates/modules/src/modules/preview.rs`:
     - Replace `push_preview_extrude` body with `crate::case::grouped_extrude_ops` (handling the `Result` cleanly without `unwrap`/`expect`).
  4. `core/crates/mechanical-base/src/mechanical/shell_builder.rs`:
     - Drop unused `wall_height`/`wall_thickness` parameters from `ShellBuilder::multi_band_shell` (keep `walled_tub`'s geometric `wall_thickness` parameter since it computes the cavity inset).
     - Update `ShellBuilder::rewrite_extrude_holes` to match `BodyOp::Extrude` ops by outer contour polygon/key rather than positional index, and add a unit test with two outer shells in reversed order.
  5. Update all remaining `CaseBody` struct literals & checks (discover exhaustively by removing the two fields and running `cargo check --workspace --all-targets` + `cd cad && cargo check --workspace --all-targets`):
     - `cad/core/src/layered/{validation.rs,pcb.rs,tests.rs,pcb_tests.rs}`, `cad/core/src/test_support.rs`, `cad/core/tests/layered_case.rs`
     - `cad/wasm/src/model/generated/cache.rs`
     - `core/crates/mechanical-compilers/src/compilers/{shared.rs,two_piece/shells.rs,sandwich.rs,top_windows/tests.rs,attachments/tests.rs,sculpting/{tests.rs,cross_bores.rs}}`
     - `core/crates/kernel/src/case.rs`, `core/crates/kernel/src/case/tests.rs`
     - `core/crates/engine/src/keycaps.rs`, `core/crates/mechanical/src/mechanical/tests/dfm_tests.rs`, `core/tests/{case.rs,module_import/imported_geometry.rs}`
     - `core/crates/body-preview/src/bands.rs` *(ONLY the 2 field removals around line 717 — do NOT touch chamfer/sweep logic to avoid conflicts with Slice 1)*
     - `web/crates/runtime/src/runtime/exports_tests.rs`
  6. Format modified `cad/` files surgically with `rustfmt <files>` (never `cd cad && cargo fmt --all`).

### Lane B — Architecture Docs Sync
- **Suggested model:** `acpRegistry_cmd` / `meta/muse-ember` or `antigravity` / `gemini-4-hydrogen` (`thought_level: "medium"`).
- **Owned files (disjoint from Lane A):**
  - `docs/architecture.md`
  - `docs/architecture-case-generation.md`
- **Requirements:**
  - Every file path, crate name, and symbol cited in both docs must be verified to exist on disk (`rg` / `fd`).
  - Keep Mermaid diagrams valid per repo rules (quoted labels when containing parentheses/brackets, no HTML tags).
  - Run `python3 scripts/check-doc-links.py` and `python3 scripts/check-adr-index.py`.

---

## 3. Cross-Slice Seam with Slice 1 (`05-sloped-chamfer-live-preview.md`)

- Both slices touch `core/crates/body-preview/src/bands.rs` in disjoint regions (Slice 1 touches `miter_inset` / `lower` near lines 240–257; Slice 2 only removes `wall_height: None` / `wall_thickness: None` at lines 717–718). Keep edits strictly scoped to those lines so merging both worktrees onto `dev` is conflict-free.

---

## 4. Verification Gates & Closeout

After merging Lane A + Lane B on branch `chore/docs-sync-and-casebody-cleanup`, run:

1. **Mandatory Read-Only Review (`isolation: "shared"`):** 1 review via `acpRegistry_cmd/stealth/crux-alpha:free` verifying zero behavioral regressions in `occupancy.rs`, `plate_has_walls()`, `rewrite_extrude_holes`, `cache.rs`, and doc accuracy.
2. **Refresh `cad/wasm/pkg` & Run Full Gates (always bind FD 9 lock):**
   ```bash
   exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
   export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
   cargo fmt --all --check
   python3 scripts/check-doc-links.py
   python3 scripts/check-adr-index.py
   python3 scripts/build-web.py --providers-only
   cargo nextest run -p boardstudio-contracts -p boardstudio-core-kernel -p boardstudio-core-modules -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers -p boardstudio-body-preview -p boardstudio-runtime
   (cd cad && cargo nextest run --workspace)
   cargo check -p boardstudio-worker-host --target wasm32-unknown-unknown --features cad
   python3 scripts/check.py quick
   python3 cad/scripts/test-cad-browser.py
   ```
3. **Done Condition:**
   - Zero occurrences of `CaseBody::wall_height` or `CaseBody::wall_thickness` remain in `contracts/`, `core/`, `cad/`, or `web/`.
   - `cad/wasm/pkg` is refreshed and `test-cad-browser.py` + `check.py quick` + `check-doc-links.py` + `check-adr-index.py` all pass.
   - Clean commits on branch `chore/docs-sync-and-casebody-cleanup` (with all merged delegate worktrees removed via `git worktree remove`).
