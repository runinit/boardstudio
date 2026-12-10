---
name: boardstudio-ui-parity
description: >-
  Align BoardStudio workspaces (Layout, PCB, Keymap, Keycaps, Case, Parts) with
  design specs using shared ui-shared primitives and verify in the packaged live
  preview. Use when polishing workspace UI, CSS, toolbars, or inspector panels.
---

# BoardStudio UI Parity Workflow

## 1. Extract or Reuse Before Editing Workspaces
- Check `web/crates/ui-shared/src/stage_toolbar.rs`, `inspector_primitives.rs`,
  `inspector_fields.rs`, `panels.rs`, and `canvas_surface.rs` before writing
  workspace markup.
- Prefer `PanelAccordion` over legacy `DisclosureCard` for collapsible inspector
  sections; avoid duplicate outer/inner headings and raw `<fieldset>` default
  borders/padding inside forms (use `div[role="group"]` with `min-w-0`).
- Use `ButtonVariant::Ghost` or `ButtonVariant::Outline` for secondary/clear/remove
  actions—reserve `ButtonVariant::Default` for primary CTAs.
- Reuse `ColorSwatchPicker` (`inspector_fields.rs`) for palette + custom `+` color
  selection, and unify Parts stage chrome on `stage_toolbar` (`View` shelf) +
  `CanvasBottomDock` rather than bespoke floating pills.
- Keep the collapsible `#handleRailShelf` / `.rail-stack` accordion on `#handleRail`
  and expose all applicable transform tools for the active selection (e.g., all 5
  column tools: `Stagger`, `Offset`, `Spread`, `Splay`, `Origin`).
- Send complex visual redesigns (iconography replacements, major section relocations,
  stage header reworks) to OpenDesign (`boardstudio-workbench-v2`) in parallel with
  implementation waves.
- If a pattern appears in 2+ workspaces (toolbar shelf, choice row, KV summary,
  badge, finding card, drafting grid), add or extend the typed primitive in
  `ui-shared` and its styling in `web/assets/docks.css` first.
- Use the single `CompactPanelState` (`Signal<Option<PanelSide>>`) and
  `WorkspacePanelTabs::for_workspace`—never add parallel open/pin booleans or
  per-workspace tab defaults. Target `.dock-pane` (not `.dock-inspector` only)
  in `web/assets/docks.css` so both semantic tabs share identical density.
- Reuse canonical Core/model formatters and shared derivations (e.g.,
  `core::model::keymap` for ZMK preview, `store.resolved_document_or`) instead
  of re-implementing them in UI panels. When moving controls into slots, verify
  every selection arm (single, group/row/column, matrix, marquee) still renders
  them.
- Verify every new/edited CSS file in `web/assets/` is imported by
  `web/tailwind.css` so `scripts/build-web.py` bundles it.

## 2. Dioxus Reactivity & Accessibility Checks
- Use `store.workspace_frame(&snapshot, Workspace::...)` in workspace bodies and
  avoid redundant root `store.{panels.active,workspace,snapshot_meta,document,scene}.read()`
  subscriptions; keep `AcceptedSnapshot::eq` pointer-short-circuited via `Arc::ptr_eq`.
- Never run hooks conditionally after early `Option` returns—split guard and
  body into an outer wrapper + inner `*Body` component. Never read a
  `ReactiveSlot::current()` inside the component that owns `use_reactive_slot`.
- Use `use_callback` instead of per-render `EventHandler::new` in mounted
  components and 60fps canvas/drag hot paths.
- Keep render bodies pure: move scope/selection `Signal` resets into
  `use_effect(use_reactive(...))` rather than mutating signals during render.
- Preserve `44px` (`var(--control-touch)`) `@media (pointer: coarse)` targets,
  `focus-visible` outlines, and `prefers-reduced-motion` guards.
- Any palette or token change in `web/tailwind.css` must pass
  `python3 scripts/check-theme-contrast.py` and keep `FIRST_PAINT_THEME_HEAD` in
  `scripts/build-web.py` in sync.
- Layout SVG canvases render inside a Y-up `<g transform="scale(1,-1)">` root;
  every child `<text>` must counter-flip upright via
  `crate::workspace::upright_svg_text_transform(x, y)` (or `scale(-1,-1)` when
  horizontally mirrored).

## 3. Packaged Live Preview Refresh & DOM Verification
When inspecting a rebuilt packaged site (`python3 scripts/serve-web.py web/target/site 4173`):
1. If the user reported a problem in an already-open tab, inspect that tab
   first — its loaded app, workers, and saved project are the evidence.
   Clearing caches or unregistering Service Workers first can erase the
   failure (for example an updated app running an older mechanical worker).
   Only unregister active Service Workers and clear `caches` in a fresh or
   disposable tab before navigating/reloading so stale precached WASM/CSS
   bundles are never served.
   For a visual change, check the affected workspace at the pane width the
   user reported and exercise the changed control (open its menu or popover,
   select an item, dismiss it) instead of only confirming the page loads.
2. Verify both visual layout and DOM geometry (`scrollWidth - clientWidth == 0`
   on inspector panels, trigger/shelf heights, active `aria-expanded` /
   `aria-pressed` states, upright SVG label orientation, and presence of
   drafting grid `<pattern>`).
3. With `agent-browser`, always run `snapshot -i` after opening menus or switching
   panels/modes instead of reusing stale `@ref`s or clicking text selectors before
   render settles; for canvas/SVG vertex drags, read `get box @ref` and drive
   `mouse move -> mouse down -> mouse move -> mouse up`, then inspect screenshots.
4. Run `python3 scripts/check.py` under the blocking fd-9 build lock before
   committing.
