# Dioxus Primitives, Theme/Motion & Standardized Workspace Options Plan (Waves UI-1 to UI-5)

## Goal

Execute a Codex-Sol pre-reviewed, 6-wave UI architecture and workspace-options campaign on `dev` (starting from `a3a3d2553`, immediately after the Waves 8–13 Gortex refactoring campaign) across strictly disjoint parallel worktree lanes:

1. **Wave UI-1 (Phase A):** Add the **Aubergine** theme across all 4 theme boundaries (6 Theme × Appearance matrices), solid-selection & neutral-hover design tokens (`--choice-fill`, `--choice-ink`, `--selection-edge`, `--hover-surface`), **Spatial** as the single production motion mode, 6-matrix contrast gates, and strictly additive Dioxus primitives (`ChoiceStyle`, `OptionTogglePills`, selectable list/blocker markers, active-checkmark `ColorSwatchPicker`).
2. **Wave UI-2 (Phase B):** Eliminate duplicate Case presets by unifying Setup and Case onto one construction editor with revision-bound dependent-changes preview, standardize the Parts catalog onto checkbox-free `OptionTogglePills` + single Clearance home + verified generator-backed quick options + shared placement handoff, and migrate Case/Parts `DisclosureCard` sites.
3. **Wave UI-3 (Phase C):** Standardize Layout outline handoff & Parts→Layout source-matrix return, PCB proposed-mode pin-cost & outboard-closure-aware mounting-hole review, atomic Keymap layer replacement (`model`/`mechanical-base`/`layer_edit.rs`), Keycaps geometry-backed Fit matrix attribution, Export deliverable grouping + typed return-to-row navigation, and complete `DisclosureCard` retirement.
4. **Wave UI-4a (Phase D.1):** Fix the pre-existing `case-live` mount-edit baseline fixture, prove and ship renderer translucent two-half assembly / depth ordering / instancing / handle pick priority + real camera/visibility snapshot-restore, and add Core placement geometry / obstacle attribution / pinned-regeneration primitives.
5. **Wave UI-4b (Phase D.2):** Land the single-owner scoped placement draft (session-only pins, stale-draft detection, live 3D drag + 0.1 mm keyboard nudge + single-Undo Apply + Cancel/Escape camera & visibility restore), the right-dock Hardware Placement review panel, and the full `case-live` Chrome browser tour.
6. **Wave UI-5 (Phase E):** Complete cross-workspace keyboard/a11y/narrow-dock (328 px & 390 px dock widths independent of viewport) & 6-matrix visual parity hardening, capture before/after release latency (`raf1`/`raf2`/`maxLoafMs`/`settleMaxLoafMs`) and explicit WASM size budgets (`BOARDSTUDIO_MAX_PAGE_WASM_BYTES` + separate `renderer` `.wasm`), and pass final Codex Sol sign-off.

**Core Constraint:** Preserve the existing workbench shell, workspace tabs, stationary toolbar, and collapsible resizable right dock — refine tokens, primitives, options, and editing flows *inside* the established layout with zero `ProjectDoc` format-9 version bump.

## Non-Negotiable Guardrails (All Waves)

- **Code exploration (Gortex first):** Query Gortex MCP tools (`explore`/`search`/`read`/`relations`) before falling back to `rg`/`fd`/native reads. Every delegate brief must state this explicitly along with allowed search roots.
- **Provider routing (spread across independent pools, including Muse Spark & Wonder):**
  - **Lane 1:** `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`)
  - **Lane 2:** `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) or `muse` / `muse-wonder-1.0` (`reasoningEffort: "high"`) / `muse` / `muse-spark-1.3` (`reasoningEffort: "max"`/`"high"`)
  - **Lane 3:** `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) or `muse` / `muse-spark-1.3` / `muse-wonder-1.0`
  - **Read-only wave reviews:** `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`, `isolation: "shared"`)
- **UI, safety & architecture invariants:**
  - Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*` and `web/crates/runtime`.
  - Keep `web/crates/ui-primitives` at DAG depth 1 depending only on `boardstudio-web-dom` (no upward deps); use `ui_shared::DomEventListener` RAII (zero new UI `Closure::wrap`/`.forget()` leaks); never read a `ReactiveSlot` inside the component that provides it; never allocate `Callback::new` inside render bodies.
  - Keep `web/tailwind.css` in sync with `FIRST_PAINT_THEME_HEAD` in `scripts/build-web.py` and passing `scripts/check-theme-contrast.py` across all 6 Theme × Appearance matrices.
  - Retain intra-project warm 3D/CAD caches, workers, and `WARM_POOL` canvases across intra-project scope switches (`instance_id: None ↔ Some(...)`), and never drop retained same-scope 3D/Case scenes on transient `Durability::Saving`.
  - Ship **Spatial** as the single production motion mode (no 3-way motion switcher in production settings): immediate on keyboard & `@media (prefers-reduced-motion: reduce)`; pointer-only 150ms Spatial motion preserving synchronous focus, Escape, and ARIA on mounted `hidden + inert` tabs and shelves.
- **Strictly disjoint lane ownership:** No file may be modified by more than one concurrent lane within a wave. Cap at 3 concurrent worktrees total; execute waves sequentially on `dev`.
- **Build lock & worktree hygiene:** Run Cargo/browser commands under FD 9 (`exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`). Immediately `git worktree remove` merged worktrees and keep > 50 GiB free on `/home`.
- **Untouched unrelated working-tree files:** Never stage or modify unrelated local files (e.g., `.gitignore`, `AGENTS.md`, `GEMINI.md`, untracked local config files).
- **Mandatory closeout per wave:** Merge completed lanes onto `dev`, remove merged worktrees, run all wave verification gates (including `python3 scripts/check.py repo tooling` when scripts change), run a read-only **Codex Sol** (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) review, fix all Blocker/High/Medium (and straightforward Low) findings directly, re-verify green, update the Wave Tracker below, and commit on `dev`.

---

## Wave Tracker

| Wave | Phase | Status | Commit | Summary / Notes |
| --- | --- | --- | --- | --- |
| **UI-1** | Phase A — Theme System, Solid-Selection Tokens, Spatial Motion & Additive Primitives | Done | See `git log` | 6 matrices (incl. Aubergine) verified in Chrome, Spatial motion, additive `ui-primitives` & `ColorSwatchPicker`, Codex Sol review findings fixed |
| **UI-2** | Phase B — Unified Case/Setup Construction, Parts Catalog & `DisclosureCard` I | Done | See `git log` | Unified Case/Setup construction editor + atomic `ApplyMechanicalEdits` + staged-diff preview, Parts `OptionTogglePills` + shared handoffs + quick options, 10 `DisclosureCard` sites migrated, Codex Sol review findings fixed |
| **UI-3** | Phase C — Layout, PCB, Keymap, Keycaps & Export + `DisclosureCard` Retirement | Done | See `git log` | Unified Layout outline editor + Parts→Layout return continuity, PCB proposed-mode pin budget + outboard-closure classification + 2D mount-hole preview, atomic Keymap layer removal/rewrite, Keycaps Fit matrix attribution, Export deliverable grouping + `ExportReturnRow` bridge, `DisclosureCard` retired (0 callers), Codex Sol review fixes applied |
| **UI-4a** | Phase D.1 — `case-live` Baseline, Translucent Two-Half Renderer & Core Placement | Done | See `git log` | Validated `case-live` mount fixture + settled handle picking, explicit `RENDERER_WASM` & `case-live` lanes in `check.py`, translucent two-half renderer + transitive draw order + handle pick priority + camera/visibility snapshot-restore, Core placement geometry/obstacle/pin/mirror/atomic-commit APIs, Codex Sol review fixes applied |
| **UI-4b** | Phase D.2 — Single-Owner Scoped Placement Draft, Live 3D Drag/Nudge & Review Panel | Done | See `git log` | Single-owner `PlacementDraftController` + session-only pins + 0.1 mm nudge + stale-draft invalidation + camera/visibility restore, right-dock `HardwarePlacementPanel`, full `case-live` Chrome placement tour, Codex Sol review fixes applied |
| **UI-5** | Phase E — Cross-Workspace Hardening, Perf/WASM Budgets & Parity Sign-Off | Done | See `git log` | 6-matrix + System Chrome parity, 328/390px narrow-dock 0-overflow QA, `bench-workspaces.py --settle-ms 1000` (`settleMaxLoafMs=0.00ms`), `BOARDSTUDIO_MAX_PAGE_WASM_BYTES=18000000` enforced (`17576354` page / `1072818` renderer), full `check.py` + `case-live` 13/13 + `renderer` 36/36, Codex Sol review fixes applied |

---

## Detailed Wave Specifications

### Wave UI-1 (Phase A) — Theme System, Solid-Selection Tokens, Spatial Motion & Additive Primitives

#### Lane A1 — `antigravity` / `gemini-4-hydrogen` (`high`)
- **Owned files:**
  - `web/tailwind.css`
  - `web/assets/docks.css`, `web/assets/shell.css`, `web/assets/layout-toolbar.css`
  - `web/crates/ui-shared/src/panels.rs`
  - `web/crates/ui-shared/src/project_menu.rs`
  - `web/src/shell/runtime.rs`
  - `scripts/check-theme-contrast.py`, `scripts/build-web.py`, `scripts/test-build-web.py`, `scripts/test-check.py`
  - `DESIGN.md`
- **Deliverables:**
  - Add **Aubergine** theme across all 4 theme boundaries: theme reader (`panels.rs:476`), Theme picker with preview swatches (`project_menu.rs:23`), shell attribute application (`shell/runtime.rs:254`), and `FIRST_PAINT_THEME_HEAD` (`build-web.py:50`).
  - Place `[data-theme="aubergine"][data-appearance="dark"]` in exact cascade source order relative to `:root[data-appearance="dark"]` (equal specificity) and guarantee first-paint canvas parity + computed post-hydration palette parity.
  - Define `--choice-fill`, `--choice-ink`, `--selection-edge`, and `--hover-surface` across all **6** Theme × Appearance matrices (`Original`, `shadcn`, `Aubergine` × `light`/`dark`).
  - Extend `scripts/check-theme-contrast.py` to mirror the exact 6-matrix cascade and assert contrast on `--choice-ink` over `--choice-fill` and search placeholder contrast (`>= 4.5:1`).
  - Implement **Spatial** as the single production motion mode: immediate on keyboard navigation and `@media (prefers-reduced-motion: reduce)`; pointer-initiated 150ms indicator slide + 4px directional handoff on mounted `hidden + inert` dock tabs (`panels.rs:344`), 150ms `translateY(-4px)→0` shelf reveal (`docks.css:198`), and 100ms fine-pointer active press (`scale(0.98)`), preserving synchronous focus, Escape, and ARIA.

#### Lane A2 — `claudeAgent` / `claude-opus-5-5` (`medium`)
- **Owned files:**
  - `web/crates/ui-primitives/src/inspector_primitives.rs`
  - `web/crates/ui-primitives/src/stage_toolbar.rs`
  - `web/crates/ui-primitives/src/ui/toggle_group.rs`
- **Deliverables:**
  - Strictly additive API updates (no breaking caller rewrites; leave `button.rs:304` `ButtonType`, `table.rs:77` selector TODOs, and `layer_dock.rs` content ownership untouched).
  - Add `ChoiceStyle` (`Mode`: solid `--choice-fill`/`--choice-ink` fill; `Filter`: quiet `--selected` tint + 40%×2px bottom `--selection-edge` bar) to `ChoiceRow<T>` with a backward-compatible default while preserving independent visibility toggles.
  - Add `OptionTogglePills` (checkbox-free multi-select toggle buttons with `aria-pressed`, wrapping cleanly at 328 px dock width).
  - Align `ToggleItem` (`data-[state=on]`) with solid `--choice-fill`/`--choice-ink` and neutral `--hover-surface` hover.
  - Add selectable row/blocker marker support (`is-selected` / `aria-current` 3px×16px left `--selection-edge` bar) on `CompactListRow` / `FindingCard`, and wire pointer-vs-keyboard activation source for Spatial tab handoff.

#### Lane A3 — `codex` / `gpt-6.2-sol` (`high`)
- **Owned files:**
  - `web/crates/ui-shared/src/inspector_fields.rs`
  - `web/crates/ui-shared/src/canvas_status_footer.rs`
  - `web/crates/ui-shared/src/viewport_3d/host/controls.rs`
  - `web/crates/ui-shared/src/workspace_chrome.rs`
- **Deliverables:**
  - Upgrade `ColorSwatchPicker` with a high-contrast persistent active checkmark and keyboard focus preservation.
  - Align bottom-dock `2D | 3D` and 3D viewer controls with solid-selection tokens.
  - Coordinate shelf activation-source motion contract in `workspace_chrome.rs:334` (preserving `hidden + inert` and Escape).
  - Migrate `viewport_3d/host/controls.rs` `DisclosureCard` to `PanelAccordion` / `SubSection`.

#### Wave UI-1 Verification Gate
- `python3 scripts/check-theme-contrast.py`
- `python3 scripts/test-build-web.py`
- `python3 scripts/check.py repo tooling`
- `python3 scripts/check.py quick`
- Packaged browser verification of computed palette post-hydration + first-paint parity across all 6 Theme × Appearance matrices, `prefers-reduced-motion: reduce`, and keyboard immediacy.
- Capture baseline release `scripts/bench-workspaces.py` metrics (`raf1`, `raf2`, `maxLoafMs`, `settleMaxLoafMs`) and `page` / `renderer` `.wasm` sizes into `.evidence/ui-campaign-baseline.log`.
- Read-only Codex Sol review.

---

### Wave UI-2 (Phase B) — Unified Case/Setup Construction, Standardized Parts Catalog & `DisclosureCard` Consolidation I

#### Lane B1 — `antigravity` / `gemini-4-hydrogen` (`high`)
- **Owned files:**
  - `core/crates/mechanical/src/mechanical/edit.rs`
  - `web/crates/case/src/mechanical_settings.rs`
  - `web/crates/case/src/mechanical_settings/architecture.rs`, `sections.rs`, `state/*`, `tests.rs`
  - `web/crates/workspaces/src/setup/*`
  - `web/src/shell/router.rs`
  - `scripts/run-drag-browser.py` (construction selector update at line 828 only)
- **Deliverables:**
  - Add a small revision-bound diff helper over Core's existing staged `apply` (`edit.rs:48`) to compute dependent changes (tray field resets, auto-placed PCB gasket tabs, architecture changes) before Apply.
  - Remove duplicate `CasePreset` strip (`architecture.rs:257`) and strip-specific test (`tests.rs:1136`), retaining coverage of all 5 construction recipes (`demo_projects/tests.rs:652`).
  - Unify Setup (`router.rs:554` `MechanicalSettings { basics_only: true }`) and Case onto one construction editor separating **Case style**, **Mounting style**, and **Plate design** with dependent-changes preview before Apply, Setup→Case navigation with return path, and `--selection-edge` step markers in Setup.
  - Migrate Case diagnostics and manufacturing `DisclosureCard`s (`PanelAccordion(lazy: true)`, verifying local field drafts and finding focus).
  - Update `scripts/run-drag-browser.py:828` where the mount test previously clicked `Rigid`.

#### Lane B2 — `claudeAgent` / `claude-opus-5-5` (`medium`)
- **Owned files:**
  - `web/crates/ui-model/src/handoffs.rs`
  - `web/crates/parts/src/parts.rs`
  - `web/crates/parts/src/parts/library_panels*`, `preview*`, `component_model_editor.rs`, `assembly_editor*`, `mechanical_profile.rs`
- **Deliverables:**
  - Define the shared cross-workspace handoff contracts in `web/crates/ui-model/src/handoffs.rs`:
    1. **Parts placement handoff:** board/instance, source matrix, explicit destination override, and return-to-Layout target.
    2. **Typed Export return-row contract:** return target for Case/PCB blocker shortcuts so Wave UI-3 returns to the exact Export row after Apply.
  - Give production **Clearance** (`mechanical_profile.rs:458` clearance-envelope / socket standoff semantics) one editable home in Catalog with Customize linking straight to it.
  - Replace Parts option checkboxes with compact `OptionTogglePills` (no checkbox squares, fitting 328 px dock width cleanly).
  - Expose generator-backed part-specific quick options with verified catalogue availability and 2D preview-to-placed parity: switch hotswap/solder + north/south assembly orientation (using the existing full-assembly rotation recipe including diode in `assembly_editor/recipes.rs:298`), EC11 S1/S2 push-switch pads & plated mounting holes (`rotary_encoder_ec11_ec12.rs`), standalone plated mounting holes (`mounting_hole_plated.rs`), and nice!nano options (`mcu_nice_nano.rs`).
  - Preserve PCB half & source matrix destination across catalog browsing with explicit override and return-to-Layout action; migrate `assembly_editor/fields.rs:512` and `parts.rs` `DisclosureCard`s.

#### Lane B3 — `codex` / `gpt-6.2-sol` (`high`)
- **Owned files:**
  - `web/crates/case/src/cad_presentation.rs`, `case_collision.rs`, `case_viewport.rs`, `mechanical_fits.rs`
  - `web/crates/parts/src/parts/modules_catalogue.rs`
- **Deliverables:**
  - Migrate all `DisclosureCard` call sites in these non-overlapping files onto `PanelAccordion` / `SubSection` (verifying draft retention, finding focus, and cold mount cost).
  - Opt all mode/filter `ChoiceRow` instances in these files into `ChoiceStyle::Mode` vs `ChoiceStyle::Filter` and solid-selection markers.

#### Wave UI-2 Verification Gate
- `cargo test -p boardstudio-mechanical -p boardstudio-web-ui-model -p boardstudio-web-case -p boardstudio-web-parts -p boardstudio-web-workspaces`
- `python3 scripts/check.py quick`
- Mounted narrow dock (`328 px` and `390 px` dock widths measured independently of viewport width) and desktop browser checks covering Setup→Case construction preview, Parts quick options & destination preservation, and updated `run-drag-browser.py` construction selector.
- Read-only Codex Sol review.

---

### Wave UI-3 (Phase C) — Layout, PCB, Keymap, Keycaps & Export Standardization + `DisclosureCard` Retirement

#### Lane C1 — `antigravity` / `gemini-4-hydrogen` (`high`)
- **Owned files:**
  - `web/crates/layout/src/outline/*`
  - `web/crates/layout/src/board_inspector.rs`
  - `web/crates/layout/src/objects/*`
  - `web/crates/layout/src/workspace/*`
- **Deliverables:**
  - Unify the Board outline launch surface (`board_inspector.rs:410`) with the verified outline version editor (`outline/inspector.rs:21`) into one consistent editor flow.
  - Opt Layout `ChoiceRow` / `ToggleGroup` mode and scope selectors into solid-selection + compact scope markers.
  - Complete Parts → Layout return-to-selected-matrix continuity via `ui-model/src/handoffs.rs`.

#### Lane C2 — `claudeAgent` / `claude-opus-5-5` (`medium`)
- **Owned files:**
  - `core/crates/mechanical-base/src/mechanical/clearance.rs`
  - `web/crates/runtime/src/runtime/pcb_mount_sync.rs`
  - `web/crates/pcb/src/pcb_wiring*`, `pcb_scene*`, `pcb_module_inspector*`
- **Deliverables:**
  - Extend the existing pin budget (`pcb_wiring.rs:731`) with a **proposed-mode comparison** counting all required signals (including unallocated ones) and a protected-assignment review gate before `pcb_wiring.rs:379` mode commit.
  - Add a read-only **outboard-closure** classification in `clearance.rs` / `pcb_mount_sync.rs` that distinguishes Case-only outboard closures from transferable PCB mounts without changing existing transferable closure rules, feeding the same reviewed-scope Apply/Undo path.
  - Add 2D/3D Case mounting-hole preview in PCB with Apply/Undo and typed return to the exact Export row (`handoffs.rs`); migrate remaining PCB `DisclosureCard`s.

#### Lane C3 — `codex` / `gpt-6.2-sol` (`high`)
- **Owned files:**
  - `core/crates/model/src/keymap.rs`
  - `core/crates/mechanical-base/src/keymap.rs`
  - `web/crates/workspaces/src/layer_edit.rs`
  - `web/crates/workspaces/src/keymap/*`
  - `web/crates/workspaces/src/keycaps_settings/*`, `keycaps_fit.rs`, `keycaps_workspace*`
  - `web/crates/workspaces/src/export_workspace.rs`, `library*`
  - `web/crates/ui-primitives/src/inspector_primitives.rs` (delete `DisclosureCard` definition once 0 callers remain across the workspace)
- **Deliverables:**
  - **Keymap:** Reuse the exact reference traversal in `model/src/keymap.rs:223` (key bindings, both encoder directions, macro tap/press/release steps) to produce an affected-bindings review and an atomic single-revision layer removal + reference rewrite in `mechanical-base/src/keymap.rs` + `workspaces/src/layer_edit.rs:76` (Cancel preserves, Undo restores together); lead with physical key + active layer and behavior-relevant fields; migrate encoder/macro `DisclosureCard`s (`keymap/editors.rs:261`).
  - **Keycaps:** Add matrix attribution and board-location navigation to existing Fit findings (`keycaps_fit.rs:163`), adopt active-checkmark swatches, and tighten per-matrix vs apply-all vs restore-inherited affordances.
  - **Export:** Group by deliverable while preserving exact production payload labels (`export_workspace.rs:384`), and link unresolved Case/PCB blockers via the typed return-row contract (`handoffs.rs`) so Apply returns to the exact Export row.
  - **Disclosure retirement:** Remove the obsolete `DisclosureCard` definition once all 19 original call sites are migrated.

#### Wave UI-3 Verification Gate
- `cargo test -p boardstudio-model -p boardstudio-mechanical-base -p boardstudio-web-runtime -p boardstudio-web-layout -p boardstudio-web-pcb -p boardstudio-web-workspaces`
- Structural gate via `docs/plans/clean-slate-reduction/check_reduction.py` enforcing `--forbid-symbol DisclosureCard` and `--max-relocation-ratio` on the retirement (reporting feature/behavior LOC separately).
- `python3 scripts/check.py quick`
- `python3 scripts/run-wasm-tests.py --all --depth 1`
- Read-only Codex Sol review.

---

### Wave UI-4a (Phase D.1) — `case-live` Baseline Fixture, Translucent Two-Half Renderer & Core Placement Primitives

#### Lane D1a — `antigravity` / `gemini-4-hydrogen` (`high`)
- **Owned files:**
  - `renderer/src/wasm.rs`
  - `renderer/src/wasm/render/*`
  - `web/crates/host/src/renderer_host/*`
  - `web/crates/ui-shared/src/viewport_3d/*`
- **Deliverables:**
  - Build on existing premultiplied transparent materials (`materials.rs:430`), live albedo tint (`materials.rs:479`), non-pickable proxies, and edit-handle pick priority (`wasm.rs:1939,2168`).
  - Prove and ship:
    1. Two-half scene identity and transforms (extending board-scoped `viewport_3d/host/scene.rs:414` cleanly).
    2. Translucent assembly pass (translucent shell, PCB, plate, switches while keeping controller, connectors, and ports legible) with verified depth ordering under instancing and clean shadow/outline behavior.
    3. Guaranteed edit-handle pick priority over translucent and proxy geometry.
    4. Real camera-pose snapshot/restore via `renderer_host/web/scene.rs:354` and transient visibility snapshot/restore via `viewport_3d/host/controls.rs:59` without overwriting persisted view preferences.

#### Lane D2a — `claudeAgent` / `claude-opus-5-5` (`medium`)
- **Owned files:**
  - `core/crates/mechanical/src/mechanical/*`
  - (Read/verify `core/crates/kernel/src/case.rs` diagnostics for alignment)
- **Deliverables:**
  - Expose Core placement evaluation APIs returning full-size M2/M3 screw-bore and gasket-solid geometry descriptors, real-time collision evaluation with exact obstructing-part attribution (`USB-C opening`, `PCB`, `controller`, plate cutout, etc.), pinned-location preservation when regenerating unpinned suggestions, mirrored-partner preview coordinates, and atomic batch commit for single-Undo Apply.

#### Lane D3a — `codex` / `gpt-6.2-sol` (`high`)
- **Owned files:**
  - `scripts/run-drag-browser.py`
  - `scripts/check.py`
- **Deliverables:**
  - Fix the pre-existing `case-live` baseline mount fixture failure (`run-drag-browser.py:834` hardcoded `(9, 8.5)` rejected by `core/crates/kernel/src/case.rs:158` as lying inside a plate cutout) by validating the fixture coordinate against the resolved plate.
  - Ensure `case-live` and `renderer` WASM tests have explicit, reliable CLI invocations in `scripts/check.py` so they cannot be silently skipped by job-count expansion.

#### Wave UI-4a Verification Gate
- Explicit `wasm-pack test --headless --chrome renderer` (under FD 9).
- `cargo test -p boardstudio-mechanical -p boardstudio-kernel`
- `python3 scripts/build-web.py`
- Explicit `python3 scripts/run-drag-browser.py --suite case-live`
- `python3 scripts/check.py repo tooling` & `python3 scripts/check.py quick`
- Read-only Codex Sol review.

---

### Wave UI-4b (Phase D.2) — Single-Owner Scoped Placement Draft, Live 3D Drag/Nudge UX & Hardware Placement Panel

#### Lane D1b — `antigravity` / `gemini-4-hydrogen` (`high`)
- **Owned files:**
  - `web/crates/case/src/case_handles.rs`
  - `web/crates/case/src/case_live_preview.rs`
  - `web/crates/case/src/case_viewport.rs`
  - `web/crates/case/src/case_viewport/*` (including `gesture.rs:426`)
- **Deliverables:**
  - Replace immediate per-drag commit during placement mode with **one single-owner scoped placement draft**:
    - Session-only pins (no persisted `ProjectDoc` change).
    - Revision & construction-fingerprint invalidation (marks draft stale on external Undo/construction change, blocks silent Apply).
    - Drives live 3D drag, 0.1 mm keyboard nudging, pin/unpin, regenerate unpinned, mirrored-partner full-size 3D bore/gasket previews, per-obstruction highlight tints, single-commit / single-Undo Apply, and full camera + transient visibility restore on Apply/Cancel/Escape.

#### Lane D2b — `claudeAgent` / `claude-opus-5-5` (`medium`)
- **Owned files:**
  - `web/crates/case/src/mechanical_settings/hardware_placement*`
  - `web/crates/case/src/mechanical_settings/sections.rs`, `state/*`
- **Deliverables:**
  - Implement the right-dock Hardware Placement review panel consuming D1b's single-owner scoped draft:
    - Selectable blocker rows (`Left/Right half · location · obstacle`) that select the 3D hardware and focus numeric position or `Unpin`.
    - 0.1 mm keyboard nudge controls & hint.
    - Added / moved / kept diff summary before Apply.
    - Stale-draft recovery banner after construction Undo explaining what changed and returning focus to `Suggest locations`.

#### Lane D3b — `codex` / `gpt-6.2-sol` (`high`)
- **Owned files:**
  - `scripts/run-drag-browser.py` (`case-live` full placement tour)
  - `web/crates/case/src/mechanical_settings/tests.rs`
- **Deliverables:**
  - Unit & integration coverage for the single-owner scoped placement draft (pinning, regeneration, stale invalidation, single-Undo Apply).
  - Full Chrome `case-live` browser tour against the release build verifying: translucent both-halves view, full-size 3D bore/gasket drag, real 0.1 mm keyboard nudging, obstacle highlight + blocker selection, pinned regeneration, stale-draft recovery after construction Undo, single-Undo Apply, and camera/visibility restore on Cancel/Escape.

#### Wave UI-4b Verification Gate
- `python3 scripts/build-web.py`
- Explicit `wasm-pack test --headless --chrome renderer` (under FD 9)
- Explicit `python3 scripts/run-drag-browser.py --suite case-live`
- Full `python3 scripts/check.py` (native, CAD, WASM browser, drag/collision, offline, CAD browser)
- Read-only Codex Sol review.

---

### Wave UI-5 (Phase E) — Cross-Workspace Hardening, Budgets & Visual Parity Sign-Off

- **End-to-end keyboard & layout QA:** Verify `Projects → Setup → Parts → Layout → PCB → Keymap → Keycaps → Case → Export` at `1440 px` desktop plus **328 px and 390 px dock widths** independently of viewport width (`scrollWidth - clientWidth == 0`, `44 px` coarse-pointer targets, synchronous focus return, `hidden + inert` on closed shelves and inactive tabs).
- **6-Matrix visual parity:** Verify all 6 Theme × Appearance combinations (`Original`, `shadcn`, `Aubergine` × `light`/`dark`) + `System` appearance + `prefers-reduced-motion: reduce` in the packaged release preview (`python3 scripts/serve-web.py web/target/site 4173`).
- **OpenDesign acceptance tours:** Confirm both halves visible in Case placement, real 0.1 mm keyboard nudging, pinned regeneration, stale-draft recovery after construction Undo, Parts→Layout source-matrix return, and Export return-to-same-row after Apply.
- **Performance & WASM budgets:**
  - Compare `scripts/bench-workspaces.py` release `raf1`, `raf2`, `maxLoafMs`, and `settleMaxLoafMs` against the Wave UI-1 baseline (zero regression).
  - Enforce `BOARDSTUDIO_MAX_PAGE_WASM_BYTES` explicitly via `python3 scripts/check.py release` and record `renderer` `.wasm` size separately.
  - Run full `python3 scripts/check.py` + explicit `case-live` + explicit `renderer` WASM tests.
  - Final read-only Codex Sol campaign sign-off.

---

## Explicitly Deferred Scope

- **Continuous magnetic rails:** Individual magnet pockets/closures are covered in Phase D; continuous rail extrusion and editing require a separate Core/CAD geometry specification.
- **`button.rs:304` `ButtonType` enum & `table.rs:77` selector TODOs:** Deferred to a dedicated low-risk primitive cleanup so Wave UI-1 stays strictly additive.
- **Persisted `ProjectDoc` format version bump:** All waves remain compatible with canonical format-9 documents.
