# BoardStudio Workbench v2 — Master Plan & Wave 1 Subagent Breakdown

Source of truth: [DESIGN.md](../../../DESIGN.md) and [PRODUCT.md](../../../PRODUCT.md).
Reference visual mockup: OpenDesign `boardstudio-workbench-v2` (HTML/CSS prototype only — all production code stays pure Rust/Dioxus + Tailwind v4 + `ui_shared::dom` + `ui_shared::viewport_3d`).

---

## Overall 4-Wave Roadmap

| Wave | Scope | Status |
| --- | --- | --- |
| **Wave 0** | Lock down direction, typography, shell v2, and stage 2D/3D spec in `PRODUCT.md` and `DESIGN.md`. | **Done** (`791f8d6f5`) |
| **Wave 1** | **Shell, Single Resizable Right Panel, Offline Fonts & Unified Bottom Canvas Dock** — vendor `Google Sans Flex` + `Cal Sans` (drop monospace), retire global topbar + Command Palette, collapse dual docks into one resizable right panel (desktop + `<980px` resizable bottom sheet with `>=600px` split), and build the unified bottom canvas dock (accordion Findings/Anchor + `2D\|3D` + Zoom/Fit). | **Done** (merged on `plan/toolbar-v2`, full `check.py` + Claude review green) |
| **Wave 2** | **Stationary 42px Stage Toolbar + Layout Second Shelf** — replace floating/wrapped workspace toolbars with the stationary 42px base row, single-open tool group, fixed right Undo/Redo, and Layout's CSS-Grid (`0fr -> 1fr`) horizontally scrollable second shelf. | **Next** |
| **Wave 3** | **Universal 2D/3D Switching & Case 3D-Only** — wire mutually-exclusive `#stage-2d` / `#stage-3d` switching across Layout, PCB, Keymap, Keycaps, and Parts via `ui_shared::viewport_3d`; make Case 3D-only (hide `2D\|3D` switch, keep assembly visibility in `Objects`). | Planned |
| **Wave 4** | **Layout 3D Editing Parity** — expose `project_points` through the existing `renderer` + `host::renderer_host` boundary and wire pure-Dioxus `#handleRail`, `#anchorPoints`, hover/preview, and 3D drag/transform parity in `web/crates/layout`. | Planned |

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
