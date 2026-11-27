# BoardStudio Workbench v2 — Master Plan & Wave 1 Subagent Breakdown

Source of truth: [DESIGN.md](../../../DESIGN.md) and [PRODUCT.md](../../../PRODUCT.md).
Reference visual mockup: OpenDesign `boardstudio-workbench-v2` (HTML/CSS prototype only — all production code stays pure Rust/Dioxus + Tailwind v4 + `ui_shared::dom` + `ui_shared::viewport_3d`).

---

## Overall 4-Wave Roadmap

| Wave | Scope | Status |
| --- | --- | --- |
| **Wave 0** | Lock down direction, typography, shell v2, and stage 2D/3D spec in `PRODUCT.md` and `DESIGN.md`. | **Done** (`791f8d6f5`) |
| **Wave 1** | **Shell, Single Resizable Right Panel, Offline Fonts & Unified Bottom Canvas Dock** — vendor `Google Sans Flex` + `Cal Sans` (drop monospace), retire global topbar + Command Palette, collapse dual docks into one resizable right panel (desktop + `<980px` resizable bottom sheet with `>=600px` split), and build the unified bottom canvas dock (accordion Findings/Anchor + `2D\|3D` + Zoom/Fit). | **Done** (`fdc79b7cc` on `plan/toolbar-v2`; full `check.py` + Claude review green) |
| **Wave 2** | **Stationary 42px Stage Toolbar + Layout Second Shelf** — replace floating/wrapped workspace toolbars with the stationary 42px base row, single-open tool group, fixed right Undo/Redo, Layout's CSS-Grid (`0fr -> 1fr`) horizontally scrollable second shelf, and cleanup of remaining dead `ui::command` registrations. *(Case 3D view/camera presets remain in `ui_shared::viewport_3d` for Wave 3's unified 2D/3D viewport work.)* | **Done** (`plan/toolbar-v2`; full `check.py` + Claude review green) |
| **Wave 3** | **Universal 2D/3D Switching & Case 3D-Only** — wire mutually-exclusive `#stage-2d` / `#stage-3d` switching across Layout, PCB, Keymap, Keycaps, and Parts via `ui_shared::viewport_3d`; make Case 3D-only (hide `2D\|3D` switch, keep assembly visibility in `Objects`). | **Done** (`1acc08454` on `plan/toolbar-v2`; full `check.py` + Claude review green) |
| **Wave 4** | **Layout 3D Editing Parity & Mockup-Parity Polish** — expose `project_points` through the existing `renderer` + `host::renderer_host` boundary, wire pure-Dioxus `#handleRail`, `#anchorPoints`, and 3D drag/selection parity in `web/crates/layout`, fix `serde_wasm_bindgen::Serializer::json_compatible()` 3D scene serialization, and close remaining Waves 1–3 mockup polish nits (Cal Sans display headings, Setup Guide findings review, sheet height persistence, shelf exit smoothness). | **Done** (`561db4b54` on `plan/toolbar-v2`; full `check.py` + Opus 5.5 High review green) |
| **Wave 5** | **Visual, Motion, Sizing & Narrow-UX Polish** — compact `52px`/`40px`/`40px` right-panel chrome with pure-CSS sliding `Objects \| Inspect` indicator, SVG icons for Library/Export/Undo/Redo, frosted bottom dock + recessed `.view-seg` `2D \| 3D` tray, `#handleRail` shadow/divider/glide + top-edge `.rail-value` flip, narrow expand-button/dropdown & coarse-pointer touch fixes. | **Done** (`plan/toolbar-v2`; full `check.py` + Claude review green) |

---

## Non-Negotiable Anti-Trap Guardrails (Every Lane)

1. **Zero `wasm-bindgen` / `web-sys` in UI crates.** `ui-shared`, `layout`, `pcb`, `case`, `parts`, `workspaces`, and `ui-model` never import `wasm_bindgen` or `web_sys`. Use pure Dioxus events/RSX and `ui_shared::dom` (`DomEventListener`, `observe_size`, `try_capture_pointer`, `focus`, `match_media`, `storage_*`). Never add raw `Closure::wrap` / `.forget()`.
2. **Zero JS layout hacks.** No DOM-cloning `fit_tool_row`, no `MutationObserver` measurement loops, no `:has()` unclipping hacks, and no inline `<script>` inside components. Use CSS Grid (`0fr -> 1fr`), CSS Container Queries (`@container`), and Dioxus signals.
3. **Preserve mounted draft owners (`hidden` + `inert`).** Switching `Objects | Inspect`, collapsing the panel, or toggling the narrow sheet must never unmount active inspector/object subtrees. Keep `hidden` + `inert` on inactive panels.
4. **Preserve stable DOM IDs & ARIA hooks.** Keep `#m1-objects-panel`, `#m1-objects-panel-content`, `#m1-inspector-panel`, `#m1-inspector-panel-content`, `#m1-workspace-panel`, `#m1-workspace-{name}`, and `#m1-tab-Export` intact so `workbench_actions.rs`, `guide_ui.rs`, `canvas_layers.rs`, `assembly_layers.rs`, and E2E tests do not suffer gratuitous churn.
5. **Offline-first & contrast compliance.** Never load remote CDN fonts or scripts. Bundle SIL OFL-1.1 `.woff2` files in `web/assets/fonts/`, keep `FIRST_PAINT_THEME_HEAD` in `scripts/build-web.py` in sync with `web/tailwind.css`, and keep `scripts/check-theme-contrast.py` green across all 4 Theme × Appearance matrices.
6. **Delete dead v1 chrome; don't wrap it.** Retire `command_palette.rs`, `command-palette.css`, `header.css`, and dual-dock collapse rails cleanly instead of hiding them behind flags or shims. Keep `ui/command.rs` only if another crate still uses it; otherwise delete it too.
7. **Fast targeted checks in worktrees.** Delegates run only crate-scoped checks (`cargo test -p ...`, `cargo check -p ...`, or python unit scripts) under the blocking `~/.cache/tmp/boardstudio-build.lock`. Full `python3 scripts/check.py` runs once in the coordinator thread after merging all Wave 1 lanes.

---

## Wave 1 Subagent Breakdown (3 Disjoint Parallel Lanes + Merge Pass)

All three implementation lanes have **strictly disjoint file ownership** so parallel worktrees merge with zero conflicts.

### Lane 1A — Offline Typography & Font Cutover
- **Suggested delegate:** `antigravity` / `gemini-4-hydrogen` (`thought_level: "medium"`, `isolation: "worktree"`)
- **Goal:** Replace `Source Sans 3` / `Source Code Pro` / `Inter Variable` monospace stack with locally bundled **Google Sans Flex** (UI + `tabular-nums`, zero monospace) and **Cal Sans** (regular `400`, `font-synthesis-weight: none` for display titles).
- **Exact owned files:**
  - `web/assets/fonts/*` (bundle `google-sans-flex.woff2` and `cal-sans-regular.woff2`, remove `source-code-pro-upright.woff2`, update `web/assets/fonts/README.md` with exact source URLs + SHA-256)
  - `web/assets/licenses/fonts/*` and `web/assets/licenses/README.txt` (add SIL OFL-1.1 license files for Google Sans Flex and Cal Sans)
  - `web/assets/workbench-base.css` (update `@font-face`, base `14px/1.5`, global `font-variant-numeric: tabular-nums`, `.display-font` utility with `font-weight: 400; font-synthesis-weight: none`)
  - `web/tailwind.css` (update `--theme-font-sans`, add `--theme-font-display`, map `--theme-font-mono` to `var(--theme-font-sans)` so zero legacy selectors fall back to monospace; keep palette tokens untouched per deferred decision)
  - `web/assets/firmware-keymap-panel.css` (remove monospace fallback, use `var(--theme-font-sans)` + `tabular-nums`)
  - `scripts/build-web.py` (verify font asset copy list & `FIRST_PAINT_THEME_HEAD` stay in sync)
- **Out of scope:** Do not touch any `.rs` files, `docks.css`, `shell.css`, `header.css`, or `command-palette.css`.
- **Done condition:**
  - Zero references to external font CDNs (`fonts.googleapis.com`, `fonts.gstatic.com`).
  - Zero `monospace` / `Source Code Pro` rendering in stylesheets.
  - `python3 scripts/check-theme-contrast.py` passes.
  - `python3 scripts/check.py repo tooling` passes (fast, no Cargo build needed).

---

### Lane 1B — Unified Bottom Canvas Dock (`CanvasBottomDock`)
- **Suggested delegate:** `muse` / `muse-spark-1.3` (`reasoningEffort: "max"`, `isolation: "worktree"`)
- **Goal:** Build the single unified bottom canvas dock that replaces competing bottom-bar overlays and footers, keeping backward-compatible entrypoints compiling until Pass 1D wires `WorkspaceChrome`.
- **Exact owned files:**
  - `web/crates/ui-shared/src/canvas_status_footer.rs`
  - `web/crates/ui-shared/src/design_view_toolbar.rs`
  - `web/assets/shell.css`
- **Design & implementation requirements:**
  - Add a clean `CanvasBottomDock` component in `canvas_status_footer.rs` (pure Dioxus RSX + Tailwind / `shell.css`, zero `wasm-bindgen`):
    - **Left group (`.status-accordion`):** Single `Signal<Option<StatusLane>>` (`Findings` | `Anchor`) driving pure CSS Grid `grid-template-columns: 0fr -> 1fr` (`220ms cubic-bezier(.22,1,.36,1)`, `prefers-reduced-motion` immediate).
      - `Findings` trigger: severity dot + summary count -> expands to detail text + `Review` button wired to `FindingNavigator`.
      - Optional `Anchor` trigger (Layout only): short anchor label -> expands to full `"Placed from ..."` readout in violet (`--geometry-part`) with `tabular-nums`.
    - **Right group (`.pill`):** Single pill combining:
      - Optional `2D | 3D` `ToggleGroup` (omitted on 3D-only Case)
      - Zoom `-`, `ZoomReadout` (reset button), `+`
      - `Fit` (board) and `Fit selection` buttons
    - **Non-collision guarantee:** Single flex row (`justify-content: space-between; pointer-events: none` wrapper with `pointer-events: auto` left/right groups) so status and viewport controls never overlap or fight each other; secondary `Fit` text hides cleanly on narrow widths while keeping icons/ARIA labels accessible.
  - Keep existing `StatusFooter`, `CanvasStatusFooter`, `FindingsButton`, `ZoomReadout`, and `DesignViewToolbar` compiling so other crates don't break prior to Pass 1D merge.
  - Remove `--theme-font-mono` from `.shell-coordinates b` in `web/assets/shell.css`.
  - Add pure Rust unit tests in `canvas_status_footer.rs` covering status accordion toggle state (mutually exclusive open lane, hiding anchor outside Layout, hiding `2D | 3D` on Case).
- **Out of scope:** Do not edit `lib.rs`, `workspace_chrome.rs`, `panels.rs`, `docks.css`, or `web/src/shell/*`.
- **Done condition:**
  - `cargo test -p boardstudio-web-ui-shared --lib canvas_status_footer` passes.
  - `cargo clippy -p boardstudio-web-ui-shared --lib` passes with zero warnings.

---

### Lane 1C — Single Resizable Right Panel, Narrow Sheet Split & Topbar/Palette Retirement
- **Suggested delegate:** `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`, `isolation: "worktree"`)
- **Goal:** Retire the 56px global topbar, `CommandPalette` (`⌘K`), and dual left/right docks; replace them with the single collapsible, pointer- and keyboard-resizable right panel (360px default) that turns into a resizable non-modal bottom sheet below 980px (with side-by-side `Objects | Inspect` when panel width `>= 600px`).
- **Exact owned files:**
  - **Delete:** `web/src/shell/command_palette.rs`, `web/assets/command-palette.css`, `web/assets/header.css` (and delete `web/crates/ui-shared/src/ui/command.rs` + its export in `ui/mod.rs` only if zero other files reference it)
  - **Edit in `ui-shared`:**
    - `web/crates/ui-shared/src/panels/policy.rs` (single right-panel width bounds `328..=640px`, default `360px`; bottom sheet height bounds `224..=max`, default `min(45dvh, 400px)`; preserve legacy storage decoding gracefully)
    - `web/crates/ui-shared/src/ui/sidenav.rs` (extend existing pointer-capture + keyboard `ResizeDrag` to support both vertical-divider width resize on desktop and horizontal-divider height resize on narrow bottom sheets — using Dioxus handlers + `ui_shared::dom::try_capture_pointer`, zero `wasm-bindgen`)
    - `web/crates/ui-shared/src/ui/sheet.rs` (ensure resizable height style hook works cleanly with `keep_mounted: true`)
    - `web/crates/ui-shared/src/panels.rs` (collapse dual left/right rails into one right panel with `Objects | Inspect` segmented switcher; at `< 980px` render as resizable non-modal bottom sheet; at `>= 600px` panel width in sheet mode show `Objects` and `Inspect` side-by-side via container width signal / CSS `@container (min-width: 600px)`; keep inactive pane mounted with `hidden` + `inert`; keep `#m1-objects-panel`, `#m1-objects-panel-content`, `#m1-inspector-panel`, `#m1-inspector-panel-content`)
    - `web/crates/ui-shared/src/workspace_chrome.rs` (accept shell-provided panel chrome slots — header, workspace tabs, sticky save/export footer — via context or props so the single right panel hosts them while the stage sits full-height on the left; keep `#m1-workspace-panel`; reserve stage space above the open narrow sheet)
    - `web/assets/docks.css` (desktop 8px desk gap, 14px card radius, panel collapse slide `220ms cubic-bezier(.22,1,.36,1)`, divider hit area + `4px×40px` pill thumb, narrow bottom sheet + `>=600px` 2-column split, `prefers-reduced-motion`)
  - **Edit in `web/src/shell/`:**
    - `web/src/shell.rs` (remove top `Header`, `CommandPalette`, and `header.css`/`command-palette.css` links; provide right-panel header/tabs/footer chrome context to `WorkspaceRouter`)
    - `web/src/shell/header.rs` (slim down to right-panel chrome components: 4-control `PanelHeader` [Library `←`, Cal Sans project selector, Settings/Theme popover, Collapse], `WorkspaceTabs` [`Layout|PCB|Keymap|Keycaps|Case|Parts`], and sticky `PanelFooter` [Local Save status + `Export` button with `#m1-tab-Export`])
    - `web/src/shell/runtime.rs` (drop `command_palette` / `use_command_registry` / `use_navigation_commands`; keep Undo/Redo, Export, Appearance/Theme, and panel state)
    - `web/src/shell/router.rs` (drop `use_shell_commands` / `command_palette::editor_commands`; keep Setup Guide and workspace routing intact)
    - `web/src/shell/shortcuts.rs` (delete `handle_palette_shortcut` / `is_palette_shortcut`, keep `handle_history_shortcut`)
- **Out of scope:** Do not edit `web/tailwind.css`, `workbench-base.css`, `canvas_status_footer.rs`, `design_view_toolbar.rs`, or `shell.css`.
- **Done condition:**
  - `cargo test -p boardstudio-web-ui-shared --lib panels` and `cargo test -p boardstudio-web-ui-shared --lib sidenav` pass.
  - `cargo check -p boardstudio-web --features page --target wasm32-unknown-unknown` (or native check if faster) compiles with zero warnings/errors.
  - Zero references to `CommandPalette`, `Cmd/Ctrl+K`, or `header-mobile-trigger` remain in `web/src/shell/`.

---

### Pass 1D — Coordinator Merge, Final Wiring, Gate & Read-Only Review
- **Owner:** Coordinator (this thread) + 1 read-only review delegate (`claudeAgent` / `claude-sonnet-5-5`, `effort: "medium"`, `isolation: "shared"`).
- **Steps:**
  1. Commit Wave 0 doc updates (`PRODUCT.md`, `DESIGN.md`, `docs/plans/workbench-v2/plan.md`) before branching delegate worktrees so every worktree inherits the synced spec.
  2. Merge Lanes `1A`, `1B`, and `1C` into `plan/toolbar-v2` and immediately `git worktree remove` each merged worktree.
  3. Wire `CanvasBottomDock` (from 1B) into `WorkspaceChrome` (from 1C) so the old `.shell-footer` bar is retired in favor of the unified bottom canvas dock.
  4. Update any browser/page tests that still assert the retired topbar or Command Palette (e.g. `header-mobile-trigger`, `Cmd+K` palette tests).
  5. Run full coordinator verification under `~/.cache/tmp/boardstudio-build.lock`:
     - `cargo fmt --all --check`
     - `python3 scripts/check.py repo tooling`
     - `python3 scripts/check.py quick` (then full `python3 scripts/check.py` once clean)
  6. Run 1 read-only Claude review (`isolation: "shared"`) checking invariants (no UI `wasm-bindgen`, no `Closure::wrap`/`.forget()`, `hidden` + `inert` draft preservation, offline safety, theme contrast, zero dead v1 chrome).

---

## Wave 2 Subagent Breakdown (3 Disjoint Parallel Lanes + Merge Pass)

All three Wave 2 lanes have **strictly disjoint file ownership** so parallel worktrees merge cleanly without stepping on each other. Every Anti-Trap Guardrail above still applies (zero UI `wasm-bindgen`, zero `MutationObserver` fitting loops, zero DOM-cloning `fit_tool_row`, zero `:has()` unclipping hacks, `hidden` + `inert` on closed shelves so keyboard focus never enters hidden controls).

### Lane 2A — Stationary 42px Stage Toolbar Frame & Shared Controls (`ui-shared` + `docks.css`)
- **Suggested delegate:** `antigravity` / `gemini-4-hydrogen` (`thought_level: "medium"`, `isolation: "worktree"`)
- **Goal:** Establish the stationary 42px stage toolbar bar inside `WorkspaceChrome` with fixed right `Undo` / `Redo`, optional `toolbar_shelf` row for Layout's second scrollable shelf, and in-flow `DesignViewToolbar`.
- **Exact owned files:**
  - `web/crates/ui-shared/src/workspace_chrome.rs`
    - Render a stationary 42px `.stage-toolbar` header at the top of `.workspace-stage` (hidden on `Export` and when `guide.active`) using a 2-column × 2-row CSS Grid (`grid-template-columns: minmax(0, 1fr) auto; grid-template-rows: 42px auto;`):
      - Row 1, Col 1 (`.toolbar-lanes`): horizontally scrollable `overflow-x: auto` slot hosting `{toolbar}`.
      - Row 1, Col 2 (`.toolbar-history`): fixed right `Undo` / `Redo` buttons (retiring Wave 1's temporary floating `.stage-history-toolbar`).
      - Row 2, Col 1–2 (`.toolbar-shelf`): optional `#[props(default)] toolbar_shelf: Option<Element>` (plus `#[props(default)] toolbar_shelf_open: bool`) rendered with pure CSS Grid `grid-template-rows: 0fr -> 1fr`, `hidden` + `inert` when closed (`220ms cubic-bezier(.22,1,.36,1)` open / `150ms` ease-in close, immediate under `prefers-reduced-motion`).
  - `web/crates/ui-shared/src/design_view_toolbar.rs`
    - Convert from floating `absolute top-4 left-1/2` pill to an in-flow compact horizontal lane row suited for the 42px `.stage-toolbar` while preserving `contextual_tools`, `Footprints` toggle, and ARIA labels.
  - `web/crates/ui-shared/src/ui/toolbar.rs`
    - Keep roving tabindex / Arrow / Home / End clean across inline lanes without adding DOM-cloning or layout `MutationObserver`s.
  - `web/assets/docks.css`
    - Style `.stage-toolbar`, `.toolbar-lanes`, `.toolbar-history`, `.lane-trigger`, `.lane` / `.lane.open` (`grid-template-columns: 0fr -> 1fr`), `.toolbar-shelf` / `.toolbar-shelf.is-open` (`grid-template-rows: 0fr -> 1fr`), `prefers-reduced-motion`, and coarse-pointer targets; delete the temporary `.stage-history-toolbar` floating rule.
- **Out of scope:** Do not touch `layout/*`, `pcb/*`, `case/*`, `parts/*`, `workspaces/*`, `layout-toolbar.css`, or `ui/command.rs`.
- **Done condition:**
  - `cargo test -p boardstudio-web-ui-shared --lib` passes.
  - `cargo clippy -p boardstudio-web-ui-shared --lib` passes with zero warnings.

---

### Lane 2B — Layout 42px Trigger Row + Scrollable Second Shelf & PCB Inline Toolbar (`layout` + `layout-toolbar.css`)
- **Suggested delegate:** `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`, `isolation: "worktree"`)
- **Goal:** Replace Layout's floating two-strip + `Popover` toolbar with the stationary 42px single-open trigger row (`Select`, `Align`, `Transform`, `Snap`, `View`) and horizontally scrollable second shelf, convert `PcbCommandToolbar` to an inline 42px lane row, and remove Layout's dead `use_commands` calls.
- **Exact owned files:**
  - `web/crates/layout/src/objects/layout_toolbar.rs`
  - `web/crates/layout/src/objects/layout_align.rs`
  - `web/crates/layout/src/objects/layout_rail_menu.rs`
  - `web/crates/layout/src/objects/workspace_state.rs`
  - `web/crates/layout/src/workspace/view.rs`
  - `web/crates/layout/src/workspace/cross_workspace.rs` (`PcbCommandToolbar`)
  - `web/assets/layout-toolbar.css`
- **Design & implementation requirements:**
  - Single open tool group at a time (`open_menu: Signal<Option<LayoutCommandMenu>>`, supporting `Select`, `Align`, `Transform`, `Snap`, `View`), with clear active-trigger styling (`aria-expanded`).
  - Split Layout's toolbar into clean composable parts:
    - Base 42px trigger row (`.layout-toolbar-triggers`)
    - Horizontally scrollable second shelf content (`.toolbar-shelf-scroll` / `.toolbar-shelf-items`) containing the active group's options (Select scope choices, Align actions, Transform actions, Snap presets + custom input + Geometry/Envelope toggles, View toggles including Footprints/Handles/Layers) — using pure CSS Grid `0fr -> 1fr` + `hidden` + `inert` when closed (zero `Popover` overlap over the canvas, zero DOM-cloning, zero `MutationObserver`).
    - Keep `view.rs` compiling against current `WorkspaceChrome` (Pass 2D will pass the shelf directly to `WorkspaceChrome`'s `toolbar_shelf` prop once merged with 2A).
  - Preserve all existing stable trigger IDs (`m1-layout-select-trigger`, `m1-layout-align-trigger`, `m1-layout-transform-trigger`, `m1-layout-snap-trigger`), snap validation, focus return on Escape/close, and keyboard shortcuts.
  - Adapt `PcbCommandToolbar` in `cross_workspace.rs` into a compact inline 42px lane bar instead of a floating pill.
  - Delete dead `use_commands` / `use_layout_palette_commands` calls in `layout_toolbar.rs` and `workspace/view.rs`.
  - Add pure Rust unit tests for single-open menu switching and shelf open/closed state.
- **Out of scope:** Do not touch `ui-shared/*`, `docks.css`, `case/*`, `parts/*`, or `workspaces/*`.
- **Done condition:**
  - `cargo test -p boardstudio-web-layout --lib` and `cargo test -p boardstudio-web-layout-core --lib` pass.
  - `cargo clippy -p boardstudio-web-layout --lib` passes with zero warnings.

---

### Lane 2C — Case, Parts, Keymap & Keycaps 42px Toolbars + Dead `use_commands` Cleanup
- **Suggested delegate:** `muse` / `muse-spark-1.3` (`reasoningEffort: "max"`, `isolation: "worktree"`)
- **Goal:** Bring Case, Parts, Keymap, and Keycaps into the stationary 42px toolbar row with compact inline lanes and remove dead `use_commands` registrations from `case`, `pcb`, and `workspaces`.
- **Exact owned files:**
  - `web/crates/case/src/workspace.rs`, `web/crates/case/src/cad_presentation.rs`
    - Surface Case's assembly display controls (`Assembled | Exploded | Section`), camera view presets, and generation/readiness action cleanly in the `WorkspaceChrome` `toolbar` slot as compact 42px inline controls (instead of a separate wrapping overlay inside the 3D canvas) while preserving Case's export-ownership and collision-control invariants.
    - Remove dead `use_commands` call in `cad_presentation.rs`.
  - `web/crates/parts/src/workspace.rs`
    - Populate the 42px `toolbar` slot cleanly with Parts preview controls (no floating chrome colliding with the 2D/3D part preview).
  - `web/crates/pcb/src/workspace.rs`
    - Remove dead `use_commands` call.
  - `web/crates/workspaces/src/design_toolbar.rs`, `keymap_workspace.rs`, `keycaps_workspace.rs`, `export_workspace.rs`, `zmk_firmware_export.rs`, `library/header_actions.rs`
    - Ensure Keymap and Keycaps contextual tools render cleanly inside the 42px bar (single-row, compact, no overlapping floating pill).
    - Remove all dead `use_commands` / `Command` registrations in these files.
- **Out of scope:** Do NOT delete `ui-shared/src/ui/command.rs` or edit `ui-shared/*`, `layout/*`, `docks.css`, or `layout-toolbar.css` (Pass 2D deletes `ui/command.rs` once 2B and 2C are merged).
- **Done condition:**
  - `cargo test -p boardstudio-web-case --lib`, `cargo test -p boardstudio-web-parts --lib`, `cargo test -p boardstudio-web-pcb --lib`, and `cargo test -p boardstudio-web-workspaces --lib` pass.
  - `cargo clippy -p boardstudio-web-case -p boardstudio-web-parts -p boardstudio-web-pcb -p boardstudio-web-workspaces --lib` passes with zero warnings.

---

### Pass 2D — Coordinator Merge, Shelf Wiring, Retire `ui::command`, Full Gate & Read-Only Review
- **Owner:** Coordinator (Wave 2 thread) + 1 read-only review delegate (`claudeAgent` / `claude-sonnet-5-5`, `effort: "medium"`, `isolation: "shared"`).
- **Steps:**
  1. Merge Lanes `2A`, `2B`, and `2C` into `plan/toolbar-v2` and immediately `git worktree remove` each merged worktree.
  2. Wire Layout's shelf from `2B` into `WorkspaceChrome`'s `toolbar_shelf` / `toolbar_shelf_open` props from `2A` so the 42px top row holds `[Layout triggers | Undo/Redo]` and row 2 holds `[full-width scrollable shelf]`.
  3. Delete dead `web/crates/ui-shared/src/ui/command.rs`, remove `pub mod command;` from `web/crates/ui-shared/src/ui/mod.rs`, and remove the dead `commands` field from `web/crates/ui-shared/src/canvas_surface.rs`.
  4. Update any browser/page tests referencing old floating toolbar strips or command-registry expectations.
  5. Run `cargo fmt --all --check`, `python3 scripts/check.py repo tooling`, and full `python3 scripts/check.py` under blocking `~/.cache/tmp/boardstudio-build.lock`.
  6. Run 1 read-only Claude review (`isolation: "shared"`) auditing invariants (no UI `wasm-bindgen`, no DOM-cloning/`MutationObserver` loops, `hidden` + `inert` closed shelves, keyboard nav & Escape focus restoration, theme contrast, zero dead v1 toolbar/command code), fix any findings, update `docs/plans/workbench-v2/plan.md` to mark Wave 2 Done, and commit.

---

## Wave 3 Subagent Breakdown (3 Disjoint Parallel Lanes + Merge Pass)

All three Wave 3 lanes have **strictly disjoint file ownership** so parallel worktrees merge cleanly. Every Anti-Trap Guardrail above remains non-negotiable (zero `wasm-bindgen`/`web-sys` in UI crates, zero `Closure::wrap`/`.forget()`, zero `MutationObserver` loops or `:has()` hacks, `hidden` + `inert` on inactive panels/shelves, downward `ui-shared::viewport_3d` dependency direction — no sideways `-> case` deps).

### Lane 3A — Shared 2D/3D Stage Contract & `viewport_3d` Resize/Camera Alignment (`ui-shared` + `docks.css`/`shell.css`)
- **Suggested delegate:** `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`, `isolation: "worktree"`)
- **Goal:** Establish a clean, shared mutually-exclusive `#stage-2d` / `#stage-3d` full-bleed stage presentation contract in `ui-shared`, guarantee the 3D WebGL canvas resizes and updates its camera aspect on reveal, viewport resize, and right-panel resize/collapse, and align 3D camera zoom/fit/preset controls cleanly with `CanvasBottomDock` and the 42px stage toolbar.
- **Exact owned files:**
  - `web/crates/ui-shared/src/viewport_3d/host.rs`
  - `web/crates/ui-shared/src/viewport_3d/host/canvas.rs`
  - `web/crates/ui-shared/src/viewport_3d/host/controls.rs`
  - `web/crates/ui-shared/src/viewport_3d/assembly_viewer.rs`
  - `web/crates/ui-shared/src/canvas_status_footer.rs`
  - `web/crates/ui-shared/src/canvas_surface.rs`
  - `web/assets/docks.css`, `web/assets/shell.css`
- **Design & implementation requirements:**
  - Provide a tiny shared stage-layer helper (or consistent wrapper attributes `#stage-2d` / `#stage-3d` + `data-stage-mode="2d"|"3d"`) so every 2D/3D workspace renders **mutually exclusive**, full-bleed 2D and 3D layers (never mounting both live simultaneously).
  - Verify `viewport_3d/host/canvas.rs` observes its stage container via `ui_shared::dom::observe_size` (`ResizeObserver`) and updates canvas pixel dimensions + renderer camera aspect immediately on reveal (`2D -> 3D`), window resize, desktop right-panel drag/collapse, and `<980px` bottom-sheet drag/collapse (respecting `prefers-reduced-motion` for camera tweens).
  - Expose clean optional 3D camera action hooks (zoom in/out/reset, fit board, camera view presets `Iso`/`Top`/`Front`/`Side` when needed by 3D workspaces) via `ui-shared::viewport_3d` so `CanvasBottomDock` and the 42px stage toolbar work seamlessly in 3D without floating overlays fighting the dock.
  - Keep `AssemblyViewer3d` and existing `WorkspaceCanvasOutput` / `CanvasBottomDock` APIs compiling for all workspace crates prior to Pass 3D merge.
  - Add pure Rust unit tests covering mutually-exclusive stage mode selection and 3D resize/aspect-ratio invariants.
- **Out of scope:** Do not touch `pcb/*`, `layout/*`, `workspaces/*`, `parts/*`, or `case/*`.
- **Done condition:**
  - `cargo test -p boardstudio-web-ui-shared --lib` passes.
  - `cargo clippy -p boardstudio-web-ui-shared --lib -- -D warnings` passes.

---

### Lane 3B — Universal 2D/3D Switching for PCB, Layout, Keymap & Keycaps
- **Suggested delegate:** `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`, `isolation: "worktree"`)
- **Goal:** Wire mutually-exclusive `#stage-2d` / `#stage-3d` switching across **PCB**, **Layout**, **Keymap**, and **Keycaps** via `ui_shared::viewport_3d::assembly_viewer::AssemblyViewer3d` and `CanvasBottomDock`, preserving committed edits, selection, and Undo/Redo parity across mode switches.
- **Exact owned files:**
  - `web/crates/pcb/src/workspace.rs`
  - `web/crates/layout/src/workspace/scene.rs`
  - `web/crates/layout/src/workspace/view.rs`
  - `web/crates/workspaces/src/keymap_workspace.rs`
  - `web/crates/workspaces/src/keycaps_workspace.rs`
- **Design & implementation requirements:**
  - **PCB:** Wire `on_view_mode` (guarded via `design_consumer_view_mode_handler` or workspace-scoped `Assembly3dMode` handler) into `canvas_out.dock_state.render(None, Some(assembly_3d()), Some(on_view_mode))`; render mutually-exclusive `#stage-2d` (`PcbScene`) vs `#stage-3d` (`AssemblyViewer3d` with `on_mounted_module_pick: Some(actions.select_module)`), keeping `PcbLayerControls` cleanly scoped to 2D while preserving `Objects`, `Inspector`, and `PcbCommandToolbar` state across switches.
  - **Layout, Keymap, Keycaps:** Wrap their mutually-exclusive 2D SVG and 3D `AssemblyViewer3d` branches with the consistent `#stage-2d` / `#stage-3d` full-bleed stage containers, ensure switching 2D <-> 3D never drops committed edits or clears valid selection, and verify Undo/Redo restores the same geometry & Inspector values in both modes.
  - Ensure Layout's `Anchor` dock lane and 2D-only overlays behave cleanly when switching `2D <-> 3D` (leaving 3D direct editing parity for Wave 4).
  - Add/update pure Rust unit tests in `pcb` / `layout` / `workspaces` covering 2D/3D mode transitions.
- **Out of scope:** Do not edit `ui-shared/*`, `parts/*`, `case/*`, or `web/assets/*.css`.
- **Done condition:**
  - `cargo test -p boardstudio-web-pcb --lib`, `cargo test -p boardstudio-web-layout --lib`, and `cargo test -p boardstudio-web-workspaces --lib` pass.
  - `cargo clippy -p boardstudio-web-pcb -p boardstudio-web-layout -p boardstudio-web-workspaces --lib -- -D warnings` passes.

---

### Lane 3C — Parts 2D/3D Dock Integration & Case 3D-Only Stage/Toolbar Completion
- **Suggested delegate:** `muse` / `muse-spark-1.3` (`reasoningEffort: "max"`, `isolation: "worktree"`)
- **Goal:** Unify **Parts** onto the same mutually-exclusive `#stage-2d` / `#stage-3d` + `CanvasBottomDock` `2D | 3D` contract (retiring its redundant internal 2D/3D toggle) and finalize **Case** as strictly **3D-only** (no `2D | 3D` switch anywhere, assembly visibility in `Objects`, display/camera controls cleanly integrated into the 42px stage toolbar without obstructing Case's collision check or action bar).
- **Exact owned files:**
  - `web/crates/parts/src/workspace.rs`
  - `web/crates/parts/src/parts/preview.rs`
  - `web/crates/parts/src/parts/preview_logic.rs`
  - `web/crates/case/src/workspace.rs`
  - `web/crates/case/src/cad_presentation.rs`
  - `web/crates/case/src/case_viewport.rs`
- **Design & implementation requirements:**
  - **Parts:** Lift Parts' 2D/3D preview mode state so `WorkspaceChrome { status: Some(CanvasBottomDock { view_mode, on_view_mode, ... }) }` drives mutually-exclusive `#stage-2d` (footprint SVG preview) and `#stage-3d` (`Viewport3D` part preview), remove any redundant internal 2D/3D toggle button, preserve Parts preview layer controls, and keep missing/failed model previews explicit with retry/import actions.
  - **Case (3D-only):** Ensure no `2D | 3D` switch ever renders in Case; keep the 3D assembly centered and full-bleed inside `#stage-3d`; complete the Wave 2 handoff by ensuring Case's assembly display (`Assembled | Exploded | Section`) and camera preset controls live cleanly in the stationary 42px stage toolbar rather than floating overlays over the 3D canvas; keep assembly visibility exclusively in `Objects`; preserve all export-ownership (`ADR-0016`) and collision-check invariants (`scripts/run-drag-browser.py --suite collision` must stay green).
  - Add pure Rust unit tests in `parts` / `case` covering Parts 2D/3D toggle logic and Case 3D-only / display mode state.
- **Out of scope:** Do not edit `ui-shared/*`, `pcb/*`, `layout/*`, `workspaces/*`, or `web/assets/*.css`.
- **Done condition:**
  - `cargo test -p boardstudio-web-parts --lib` and `cargo test -p boardstudio-web-case --lib` pass.
  - `cargo clippy -p boardstudio-web-parts -p boardstudio-web-case --lib -- -D warnings` passes.

---

### Pass 3D — Coordinator Merge, Final Wiring, Full Gate & Read-Only Review
- **Owner:** Coordinator (Wave 3 thread) + 1 read-only review delegate (`claudeAgent` / `claude-sonnet-5-5`, `effort: "medium"`, `isolation: "shared"`).
- **Steps:**
  1. Merge Lanes `3A`, `3B`, and `3C` into `plan/toolbar-v2` and immediately `git worktree remove` each merged worktree.
  2. Wire any cross-lane hooks between `3A`'s shared stage/3D camera helpers and `3B`/`3C`'s workspaces (e.g., 3D zoom/fit/reset buttons in `CanvasBottomDock` or Case camera presets in the 42px toolbar).
  3. Update any browser/WASM tests affected by Parts/PCB/Case 2D/3D chrome consolidation.
  4. Run `cargo fmt --all --check`, `python3 scripts/check.py repo tooling`, and full `python3 scripts/check.py` under blocking `~/.cache/tmp/boardstudio-build.lock`.
  5. Run 1 read-only Claude review (`isolation: "shared"`) auditing invariants (mutually-exclusive `#stage-2d` / `#stage-3d`, WebGL resize/aspect on panel resize & collapse, Case 3D-only + export ownership + collision layout, zero UI `wasm-bindgen`/`Closure::wrap`, `hidden` + `inert` draft preservation, zero dead v1 2D/3D toggles), fix any findings, update `docs/plans/workbench-v2/plan.md` to mark Wave 3 Done, and commit.

---

## Wave 4 Subagent Breakdown (3 Disjoint Parallel Lanes + Merge Pass)

All three Wave 4 lanes have **strictly disjoint file ownership** so parallel worktrees merge cleanly. Every Anti-Trap Guardrail above remains non-negotiable: **zero `wasm-bindgen` / `web-sys` / `Closure::wrap` in UI crates** (`project_points` lives strictly inside the existing `renderer/` + `web/crates/host/` boundary, exposing plain Rust `(x_css, y_css, visible)` values through `ui-shared::viewport_3d`), zero `MutationObserver` loops or `:has()` hacks, `hidden` + `inert` on inactive panels/shelves, downward `ui-shared::viewport_3d` dependency direction.

### Lane 4A — 3D World-to-Viewport Projection & Interactive Pick/Plane Hooks (`renderer` + `host` + `ui-shared::viewport_3d`)
- **Suggested delegate:** `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`, `isolation: "worktree"`)
- **Goal:** Expose world-mm-to-CSS-pixel projection (`project_points`) and camera-change / 3D pointer-pick & plane-drag hooks across the existing `renderer` -> `host::renderer_host` -> `ui-shared::viewport_3d` boundary so Layout 3D can position Dioxus overlays (`#handleRail`, `#anchorPoints`) and drive 3D editing with zero `wasm-bindgen` in UI crates.
- **Exact owned files:**
  - `renderer/src/math.rs`, `renderer/src/wasm.rs`
  - `web/crates/host/src/renderer_host/web.rs`, `web/crates/host/src/renderer_host/native.rs` (and `renderer_host.rs` if needed)
  - `web/crates/ui-shared/src/viewport_3d/host.rs`, `host/interaction.rs`, `host/controls.rs`, `assembly_viewer.rs`
- **Design & implementation requirements:**
  - Add pure-Rust, unit-tested world-to-viewport projection math in `renderer/src/math.rs` (using the exact `projection * view` matrix and viewport dimensions of `three_d::Camera`), and export `project_points(&self, coords: &[f32]) -> Float32Array` on `Renderer` in `renderer/src/wasm.rs` returning `[x_css, y_css, visible]` per `[x, y, z]` triplet (handling behind-camera / clipped points cleanly with `visible = 0.0`).
  - Wrap `project_points(&self, points: &[[f32; 3]]) -> Result<Vec<ProjectedPoint>, String>` on `RendererPageHost` (`host::renderer_host::web` and native stub returning empty/test values).
  - Surface a reactive camera-revision counter / projection helper and optional 3D pick + hover + Z-plane drag callbacks on `Viewport3D` / `AssemblyViewer3d` so workspace overlays re-project immediately on orbit, zoom, fit, preset change, scene load, and viewport resize (no polling loops, no `MutationObserver`, no `wasm-bindgen` exposed to callers).
  - Add unit tests in `renderer` and `ui-shared` covering projection math (in-front, behind-camera, offscreen clamping, DPR-to-CSS pixel conversion).
- **Out of scope:** Do not edit `layout/*`, `workspaces/*`, `parts/*`, `ui-shared/src/panels*`, `ui-shared/src/workspace_chrome.rs`, or `web/assets/*.css`.
- **Done condition:**
  - `cargo test -p boardstudio-renderer --lib`, `cargo test -p boardstudio-web-host --lib`, and `cargo test -p boardstudio-web-ui-shared --lib` pass.
  - `cargo clippy -p boardstudio-renderer -p boardstudio-web-host -p boardstudio-web-ui-shared --lib -- -D warnings` passes.

---

### Lane 4B — Layout 3D Selection, Projected Handle Rail, Anchor Picker & Shared Edit Path (`layout` + `layout-toolbar.css`)
- **Suggested delegate:** `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`, `isolation: "worktree"`)
- **Goal:** Bring full Layout editing parity to `#stage-3d` using the exact same single source of truth (`LayoutInteraction`, `MatrixTransformController`, `pick_resolver`, `Runtime` Undo/Redo, Inspector sync) as 2D, with pure-Dioxus stage-coordinate `#handleRail` and `#anchorPoints` overlays.
- **Exact owned files:**
  - `web/crates/layout/src/workspace/scene.rs`
  - `web/crates/layout/src/workspace/view.rs`
  - `web/crates/layout/src/objects/layout_rail.rs`
  - `web/crates/layout/src/objects/layout_rail_chrome.rs`
  - `web/crates/layout/src/objects/layout_anchor_pick.rs`
  - `web/crates/layout/src/objects/layout_toolbar.rs`
  - `web/assets/layout-toolbar.css`
- **Design & implementation requirements:**
  - Keep Layout's 42px toolbar triggers + scrollable second shelf (`Select`, `Align`, `Transform`, `Snap`, `View`), `Anchor` bottom-dock lane, and `Layers` active in **both 2D and 3D** (undoing Wave 3's temporary `if !assembly_3d` gating for Layout tools).
  - Implement stage-coordinate pure-Dioxus `#handleRail` and `#anchorPoints` overlays for Layout 3D:
    - Positioned from a clean pure-Rust `ProjectedStagePoint { x: f64, y: f64, visible: bool }` interface (Pass 4D wires Lane 4A's live `project_points` into this cleanly).
    - Compute available left/right stage room so `#handleRail` opens toward available space (`opens-left` when near right edge), hides offscreen points cleanly, never overlaps `.canvas-bottom-dock`, uses `44px` targets under `@media (pointer: coarse)`, and uses `220ms` open / `150ms` ease-in exit (`prefers-reduced-motion` immediate).
  - Route 3D click selection (honoring active `LayoutSelectionKind`: Matrix / Row / Column / Key / Part), hover preview, rail drag/nudge (on board Z-plane), and anchor pick commit/cancel (`Escape`) through the existing 2D edit resolvers and `Runtime` history so switching `2D <-> 3D` preserves every edit, selection, and Undo/Redo step without duplication.
  - Add pure Rust unit tests in `layout` covering 3D selection-kind resolution, handle-rail room/flip clamping, and anchor-pick cancellation.
- **Out of scope:** Do not edit `renderer/*`, `host/*`, `ui-shared/*`, `workspaces/*`, `parts/*`, or `docks.css`/`shell.css`.
- **Done condition:**
  - `cargo test -p boardstudio-web-layout --lib` and `cargo test -p boardstudio-web-layout-core --lib` pass.
  - `cargo clippy -p boardstudio-web-layout -p boardstudio-web-layout-core --lib -- -D warnings` passes.

---

### Lane 4C — Mockup-Parity Polish Nits from Waves 1–3 (`workspaces` + `parts` + `ui-shared` panel/chrome polish)
- **Suggested delegate:** `muse` / `muse-spark-1.3` (`reasoningEffort: "max"`, `isolation: "worktree"`)
- **Goal:** Close the remaining visual/UX nits noted across the Wave 1–3 Claude reviews so every screen matches the OpenDesign mockup and `DESIGN.md` end-to-end.
- **Exact owned files:**
  - `web/crates/workspaces/src/library/` (apply `.display-font` Cal Sans to Project Library heading `28px`/`23px` and project card titles `15px`)
  - `web/crates/workspaces/src/export_workspace.rs` (apply `.display-font` Cal Sans to Export heading `30px`/`23px`)
  - `web/crates/workspaces/src/setup/guide_ui.rs` (apply `.display-font` Cal Sans to Setup Guide title `14px`)
  - `web/crates/parts/src/workspace.rs`, `web/crates/parts/src/parts/preview.rs` (apply `.display-font` Cal Sans to Parts identity header/card `17px`)
  - `web/crates/ui-shared/src/workspace_chrome.rs` (ensure clicking `Review` in Findings while `guide.active` does not silently render into a hidden panel — hide/suppress `Review` or surface Findings cleanly; preserve closing shelf content during the 150ms exit while keeping `hidden`/`inert` out of the keyboard path)
  - `web/crates/ui-shared/src/panels.rs`, `web/crates/ui-shared/src/panels/policy.rs`, `web/crates/ui-shared/src/panels/policy/behavior_tests.rs` (persist narrow bottom-sheet height in browser storage alongside desktop panel width with clamping & unit tests)
- **Out of scope:** Do not edit `renderer/*`, `host/*`, `ui-shared/src/viewport_3d/*`, `layout/*`, or `web/assets/layout-toolbar.css`.
- **Done condition:**
  - `cargo test -p boardstudio-web-workspaces --lib`, `cargo test -p boardstudio-web-parts --lib`, and `cargo test -p boardstudio-web-ui-shared --lib panels` pass.
  - `cargo clippy -p boardstudio-web-workspaces -p boardstudio-web-parts -p boardstudio-web-ui-shared --lib -- -D warnings` passes.

---

### Pass 4D — Coordinator Merge, Live 3D Projection Wiring, Final Full Gate & Read-Only Review
- **Owner:** Coordinator (Wave 4 thread) + 1 read-only review delegate (`claudeAgent` / `claude-sonnet-5-5`, `effort: "medium"`, `isolation: "shared"`).
- **Steps:**
  1. Merge Lanes `4A`, `4B`, and `4C` cleanly into `plan/toolbar-v2` and immediately `git worktree remove` each merged worktree.
  2. Connect Lane 4A's live `project_points`, camera-revision tick, `pick_at_client`, and `point_on_plane_at_client` hooks on `AssemblyViewer3d` into Lane 4B's Layout 3D `#handleRail`, `#anchorPoints`, and 3D drag/selection handlers in `web/crates/layout/src/workspace/scene.rs`.
  3. Update/add browser tests verifying Layout 3D selection, handle rail projection, anchor pick, Undo/Redo parity across `2D <-> 3D`, and Cal Sans display headings.
  4. Run `cargo fmt --all --check`, `python3 scripts/check.py repo tooling`, and full `python3 scripts/check.py` under blocking `~/.cache/tmp/boardstudio-build.lock`.
  5. Run 1 read-only Claude review (`isolation: "shared"`) auditing all Workbench v2 invariants end-to-end (zero UI `wasm-bindgen`/`Closure::wrap`, single source of truth across Layout 2D/3D, no camera/projection drift, `hidden` + `inert` draft preservation, offline safety, 4× theme contrast, clean worktree/disk hygiene), resolve any findings, mark **Wave 4 Done** in `docs/plans/workbench-v2/plan.md`, and commit.
