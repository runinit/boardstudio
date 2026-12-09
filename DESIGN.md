---
name: BoardStudio
description: A calm, approachable keyboard design studio with semantic Theme roles and distinct geometry colors.
colors:
  original-light-background: '#E9EEF2'
  original-light-card: '#FFFFFF'
  original-light-primary: '#3858D6'
  original-light-primary-foreground: '#FFFFFF'
  original-dark-background: '#181B21'
  original-dark-card: '#242831'
  original-dark-primary: '#9AADFF'
  original-dark-primary-foreground: '#101725'
  shadcn-light-background: 'oklch(0.965 0 0)'
  shadcn-light-card: 'oklch(1 0 0)'
  shadcn-light-primary: 'oklch(0.205 0 0)'
  shadcn-light-primary-foreground: 'oklch(0.985 0 0)'
  shadcn-dark-background: 'oklch(0.18 0 0)'
  shadcn-dark-card: 'oklch(0.205 0 0)'
  shadcn-dark-primary: 'oklch(0.922 0 0)'
  shadcn-dark-primary-foreground: 'oklch(0.205 0 0)'
  aubergine-light-background: '#eeeae8'
  aubergine-light-card: '#fffcfa'
  aubergine-light-primary: '#704a70'
  aubergine-light-primary-foreground: '#ffffff'
  aubergine-dark-background: '#201b21'
  aubergine-dark-card: '#2c252c'
  aubergine-dark-primary: '#d6b5d3'
  aubergine-dark-primary-foreground: '#261c26'
typography:
  original-sans: "'Google Sans Flex', system-ui, sans-serif"
  original-display: "'Cal Sans', 'Google Sans Flex', sans-serif"
  shadcn-sans: "'Google Sans Flex', 'Inter Variable', system-ui, sans-serif"
  shadcn-display: "'Cal Sans', 'Google Sans Flex', sans-serif"
---

# Design System: BoardStudio

## Overview

**Creative North Star: Calm, Approachable Keyboard Studio**

BoardStudio is a calm, compact, tactile studio for exploring and refining custom
keyboard designs — the opposite of an intimidating, industrial-grade desktop CAD
application. A quiet stage puts the keyboard front and center with a single
collapsible right panel and a lightweight stationary top accordion toolbar.
Color distinguishes actions, geometry, and state; precision is always available
when needed without overwhelming the workspace.

Both 2D and 3D views are first-class editing surfaces: every editor workspace
except Case (which is always a centered 3D assembly preview) switches seamlessly
between 2D and 3D, with 3D visually aligned to 2D and supporting direct layout
editing with full tool parity.

Original, shadcn, and Aubergine are three Themes, each with light and dark Appearances.
All three use the same shell and control metrics. The shipped Rust/Dioxus components
and [Tailwind source](web/tailwind.css) are the implementation reference;
the [theme contract](docs/plans/rust-ui-migration/theme-contract.md) explains
the design choices. Document defaults and shared finding outlines live in
[the base stylesheet](web/assets/workbench-base.css). Older Graphite
explorations are archived in [the reference packet](docs/design/graphite/approved-suite/).

The same dock vocabulary now covers PCB Placement/Wiring, Case assembly and
construction disclosures, Keymap layer and key editing, Keycaps board appearance and
selected-key overrides, and the Parts catalogue. Contextual shortcuts reveal and
focus existing Inspector editors; they do not own document edits. Hidden PCB
panes and collapsed disclosures retain their mounted draft owners.

The project browser temporarily hides the mounted editor while selecting a saved
keyboard and its real geometry preview. Setup uses a dedicated process surface
beside the actual viewer; pre-layout hardware silhouettes are explicitly
schematic. Export shows the accepted project revision and local-save state
separately from portable downloads and fabrication readiness.

## Colors

The frontmatter gives a small set of actual CSS role values for both Themes
and Appearances, not an exhaustive palette. The authoritative values are in
[Tailwind source](web/tailwind.css); the
[theme contract](docs/plans/rust-ui-migration/theme-contract.md) records their
meaning and rationale. A Theme changes colors, fonts, radius, shadows and icon
stroke, not the shared shell metrics.

| Theme | Character | UI / Display fonts | Radius / icon stroke |
| --- | --- | --- | --- |
| Original (default) | Slate desk, white or charcoal card, blue primary | Google Sans Flex / Cal Sans | 10px / 1.5 |
| shadcn | Neutral oklch desk and cards, neutral primary | Google Sans Flex / Cal Sans | 0.625rem / 2 |
| Aubergine | Warm stone desk, cream or plum-charcoal card, plum primary | Google Sans Flex / Cal Sans | 10px / 1.5 |

Appearance is light, dark or system; system follows the browser's color-scheme
preference. The Settings/Theme menu offers separate Appearance and Theme
choices. The resolved Appearance and chosen Theme are applied to `<html>` as
`data-appearance` and `data-theme`. Browser preferences use
`boardstudio:v2:appearance` and `boardstudio:v2:workbench-theme`;
the former falls back to the legacy `boardstudio:v2:theme` until saved.
The 3D renderer receives Appearance, not Theme, so its default palettes are
shared between Themes. First paint is resolved synchronously: the packaged
`<head>` carries an inline script (before any stylesheet) that reads
`boardstudio:v2:appearance` (falling back to the legacy `boardstudio:v2:theme`,
then to `matchMedia('(prefers-color-scheme: dark)')`) and
`boardstudio:v2:workbench-theme` (defaulting to `original`), applies the
matching `data-appearance`/`data-theme` attributes, `colorScheme`, and desk
background on `<html>`, and degrades to the Original light desk when storage
is unavailable. The dev server serves dx-generated HTML without this
bootstrap, so only packaged builds guarantee a flash-free first paint.

### Primary

- **Primary action:** `primary` marks primary actions, paired with
  `primary-foreground`; hover treatments retain that pairing.
- **Selection surface:** `selected` and `selected-foreground` mark selected
  workspaces, catalog and tree rows, and objects; shadcn aliases them to its quiet `accent`.
  `selection-edge` adds the compact 2px bottom filter/tab bar or 3px left tree/blocker
  marker (`--selection-edge`).
- **Solid-selection mode controls & neutral hover:** `choice-fill` and `choice-ink`
  give active mode choices, segmented view switches, toolbar tools, and option toggle
  pills a firm solid fill (`--choice-fill` / `--choice-ink`), distinct from quiet filter
  and navigation selections (`--selected` + `--selection-edge`). Inactive controls use
  neutral `--hover-surface` on hover rather than pre-tinting with selection blue/plum.
  Focus keeps a Theme-colored ring. The separate `selection` and
  `selection-foreground` roles style text highlights (orange in shadcn). Input
  and Combobox text highlights use `primary` instead.

### Secondary

- **Secondary emphasis:** use semantic secondary or geometry roles rather than
  deriving an action color from a canvas color.

### Tertiary

- **Board teal:** `geometry-board` outlines the board, `geometry-fill` fills it,
  and `geometry-graphic` draws footprint graphics.
- **Key blue:** `geometry-key` marks key boundaries and handles.
- **Pad violet:** `geometry-part` fills pads and draws copper traces and vias.
- **Geometry support:** `geometry-outline`, `geometry-body`, `geometry-label`,
  `geometry-text`, and `geometry-zone` keep boundaries, bodies, labels, and zones
  distinct. `geometry-fill-muted` supports inactive matrix cells.
- **Keymap keys:** `keycap-face`, `keycap-ink`, and `keycap-rule` keep
  binding labels legible across Themes.
- **Status colors:** `success`, `warning`, and `destructive` have
  paired foreground and light/dark roles. Geometry keepouts and cutouts
  currently reuse the error color and retain dashed boundaries.

### Neutral

- **Neutral canvas:** `canvas` is the drawing, footprint, and 3D preview field.
  `grid-small` and `grid-large` form its quiet measurement grid.
- **Shell surfaces:** `background`, `card`, `muted`, and `accent`
  distinguish the desk, panels, quieter surfaces, and hovered areas.
- **Field and toolbar surfaces:** `field` distinguishes editable controls; `toolbar` and `toolbar-border` back contextual actions.
- **Content and rules:** `foreground` and `muted-foreground` form the text
  hierarchy; `border` and `border-strong` provide rules where needed, while
  `ring` marks focus. The main cards do not rely on outlines.

**The Shared Token Rule.** Tailwind utilities and BoardStudio controls consume the same semantic Theme roles. Keep workspace state and document edits out of visual primitives.

**The Paired Foreground Rule.** Use each filled action with its designated foreground; ordinary content colors are not interchangeable with on-accent colors.

**The Geometry Role Rule.** Keep canvas, board, key, pad, and selection roles separate from shell surfaces and status roles.

2D geometry and grid roles are Theme tokens. The 3D renderer's materials and
lighting are separate from those CSS values.

### Known implementation limitations

Token names alone do not guarantee contrast across composited states, geometry
or 3D materials. Every Theme x Appearance matrix (Original/shadcn/Aubergine x
light/dark — 6 matrices total) is verified by the hermetic `scripts/check-theme-contrast.py` gate
(stdlib only; wired into `check.py repo`): body, `--choice-ink`/`--choice-fill`,
search placeholder (`--muted-foreground` on `--field`), and status text pairs must
reach WCAG AA 4.5:1 and interactive focus rings, strong rules, and control
edges (`--ring`, `--border-strong`, `--input`, `--selection-edge`, `--keycap-rule` against
adjacent surfaces) must reach 3.0:1. Strong/control edges were darkened and a
few shadcn fills now pair with dark text (following the existing shadcn-dark
pattern) to meet those floors while keeping each Theme's hues, radii, and token
names. Quiet structural hairlines (`--border` and `--toolbar-border`), the
measurement grid, scrollbars, and slider tracks stay decorative outside the
gate per WCAG 1.4.11; do not treat this document as evidence of accessibility
compliance beyond the gated pairs.

## Typography

BoardStudio uses **Google Sans Flex** (SIL OFL-1.1) for UI text, controls,
measurements, keycode labels, ZMK snippets, and 3D key legends — no monospace
font stack anywhere. Numeric values, coordinates, dimensions, and revision
numbers use `font-variant-numeric: tabular-nums` so numbers align cleanly
without shifting into an industrial monospace aesthetic.

**Cal Sans** (SIL OFL-1.1, regular weight `400` with `font-synthesis-weight: none`)
provides expressive, calm geometric contrast for display titles:
- Active project selector (`16px`)
- Project Library heading (`28px`, `23px` on narrowest screens) and card titles (`15px`)
- Export heading (`30px`, `23px` on narrowest screens)
- Setup Guide title (`14px`) and Parts identity card (`17px`)

Font files are bundled locally for offline-first builds with `font-display: swap`;
provenance and licenses are tracked in [the font record](web/assets/fonts/README.md).
UI sizes use rem units at a 110% root font size. With a 16px browser default,
body text measures 15.4px at a 1.5 line height. Controls and labels typically
measure 12.1–13.2px, and supporting metadata can use 11px. Keep values attached
to their units and allow labels to reflow under text enlargement.

**The Measurement Rule.** Keep values and units together with `tabular-nums`,
align measurements where practical, and keep precise values available alongside
direct manipulation.

## Layout

The viewport is a full-bleed studio (`8px` outer inset and gap, `14px` stage
and panel corners) with **no global topbar**:
- **Canvas stage (left, dominant):** Full-height drawing and 3D preview area
  with a **stationary 42px base toolbar** at top and a **single unified bottom
  canvas dock** at bottom.
  - **Stage toolbar:** One open tool group at a time, with **Undo and Redo fixed
    at the right** outside the scrolling group. In **Layout**, opening a tool
    group (`Add`, `Select`, `Align`, `Transform`, `Snap`, `View`) reveals its
    options in a **second, horizontally scrollable shelf** below the 42px base
    row; non-Layout workspaces use inline horizontal lanes in the 42px row.
  - **Canvas dock:** One coordinated bottom dock — accordion **Findings** and
    (in Layout) **Anchor** readout on the left; **`2D | 3D` view mode** (hidden
    on Case), **Zoom**, and **Fit** controls on the right. Status and viewport
    controls never sit as independent, competing overlays.
- **Single collapsible, resizable right panel (`360px` default, full height):**
  - **Divider:** Supports both pointer drag and keyboard resizing (`Arrow` keys,
    `Shift+Arrow`, `Home`, `End`); width persists in browser storage.
  - **Panel Header (4 controls only):** `←` Project Library button, active
    project selector (Cal Sans `16px`), Settings/Theme popover, and panel
    collapse control. **No global Search, Command Palette, or `Cmd/Ctrl+K`
    shortcut** (project search belongs in the Library).
  - **Workspace Tabs:** `Layout | PCB | Keymap | Keycaps | Case | Parts` with
    `aria-current="page"`.
  - **Panel Body (per-workspace semantic 2-tab segmented switcher):** Independently
    scrolling primary and secondary tabs tailored to each workspace's workflow,
    keeping inactive tab draft owners mounted via `hidden` + `inert` and
    remembering per-workspace tab choice within the session:
    - **Layout:** `Inspect` (default) | `Board`
    - **PCB:** `Wiring` (default) | `Nets`
    - **Keymap:** `Bindings` (default) | `Layers`
    - **Keycaps:** `Style` (default) | `Fit`
    - **Case:** `Settings` (default) | `Case parts`
    - **Parts:** `Catalog` (default) | `Customize`
  - **Sticky Panel Footer:** Local Save status (`Saved` / `Saving…` / `Save failed`)
    beside the primary `Export` action.

### Stage 2D / 3D and shared state

- Use one relative stage viewport with **mutually exclusive, full-bleed 2D and
  3D layers** — never rendering 2D and 3D simultaneously. Resize the 3D WebGL
  canvas and update its camera aspect on reveal and viewport resize, including
  panel resizing and collapse.
- **Layout, PCB, Keymap, Keycaps, and Parts** switch seamlessly between 2D and
  3D. **Case is 3D-only**: hide the `2D | 3D` switch and keep the 3D assembly
  front and center (no separate 2D stack diagram).
- In **Layout**, 2D and 3D share one source of truth for geometry, selection,
  tool state, and anchors. Hover, selection, preview, and apply remain distinct
  states in both modes; switching modes never drops committed edits; Undo/Redo
  restores the same geometry and Inspector values in either mode. The selection
  handle rail stays attached to the visible selection in stage coordinates and
  opens toward available room rather than covering the dock.

### Narrow screens (`<= 980px`)

Below `980px` the right panel becomes a **resizable, non-modal bottom sheet**
(`min(45dvh, 400px)` default height, with a horizontal pointer- and
keyboard-operable resize divider and no backdrop, scroll lock, or focus trap so
the visible stage remains interactive and reserves space above the sheet):
- At **`>= 660px` panel width**, the workspace's primary and secondary panes
  sit **side by side** in the sheet.
- At **`< 660px` panel width**, use the workspace's segmented tabs from the
  six-workspace list above.
- Inactive tab contents stay mounted (`hidden` + `inert`), preserving active
  draft owners. The Project Library and Export task screens do not display the
  workbench panel.

Project → Setup guide opens the guide inside the panel, whose Project, Layout,
Wiring and Case sections remain freely navigable. Hide guide returns to the
normal workspace panel. Guide state is a project-scoped browser preference,
while completion derives from the document.

Each workspace's tabs group its editors, contextual lists, and view controls.
In Layout, `Inspect` presents edits for the selection and `Board` contains the
board tree and Canvas visibility. Open placement tools from the stage toolbar's
`Add` group and set snapping in `Snap`. In Keymap, `Layers` holds the layer list
and `Bindings` holds the key and encoder editors. PCB, Case, and Parts have
their own view-only layer or assembly visibility controls.

**The Stationary Controls Rule:** scope, tool, and snap controls stay anchored
in the stage toolbar while world geometry pans and zooms.

The Case action bar presents geometry readiness and its next action: configure,
generate, wait/cancel, retry, review errors, or export. `Settings > Build readiness`
and `Case parts > Build output` reflect the same geometry state. A `Current`
badge describes the geometry. Manufacturing readiness and export remain separate
under ADR-0016. Export requires valid captured
accepted inputs and matching prepared manufacturing geometry for the configured
board and revision. Applicable mechanical errors block the outputs they affect;
warnings remain reviewable without blocking. Disposable display-preview currency
does not grant or revoke export ownership
([ADR-0016](docs/adr/0016-export-ownership-is-separate-from-preview-currency.md));
changing the accepted source still invalidates stale output. The canvas labels only
the geometry currently displayed. Configuration metadata or a visible preview alone
does not imply generated-solid or manufacturing readiness.

Layout findings and Mechanical findings have separate, explicitly scoped footer
controls. Counts match the grouped lists they open. Mechanical review opens and
focuses diagnostics, including from a closed compact inspector. Model notices
remain separate from mechanical findings.

Mechanical settings start with `Mechanical diagnostics`. Active findings are visible
immediately, and the empty state is a collapsed disclosure. `Construction` includes
the inherited switch fit profiles. It is followed by `Dimensions & clearances`,
`Resolved stack height`, `Openings & hardware` (including battery and mounting),
and `Manufacturing overrides`. Disable and unlink actions belong in
`Configuration management` at the end.
Part fit comes from the key assembly or definition selected in Parts. The inherited
summary links to that definition's fit editor, where standard switch profiles,
custom cutouts and clearances, and imported KiCad geometry can be reviewed before
saving. Opening or cancelling the editor does not change the document. Existing
Case-specific profile overrides remain under Advanced source geometry.

PCB, Case, and Parts keep their workspace-specific layer controls.
Expanding a bounded visibility list never changes drawing dimensions or camera.
Availability is separate from visibility preference: generated solids show
Not generated, while unavailable component assets show Missing model. Preferences
remain view-only, survive generation, and assembly preferences are scoped to the
project and board. Long labels wrap; lists scroll inside.

Assembly display and assembled/exploded/section controls occupy a wrapping rail
above the drawing. Camera controls remain with the viewport; assembly visibility
stays in `Case parts`.
Compact Case settings has a visible label, and compact generation, layer, and
settings controls use 44px touch targets. Passive canvas hints do not intercept
geometry selection or gasket dragging.

## Elevation & Depth

The header, dock Sidenavs and workspace center are rounded, borderless cards on
the `background` desk, using `card`/`sidenav` fills and soft Theme shadows.
The drawing surface is inset inside the workspace card. Dark Appearance relies
on the lighter card fill as well as shadow. Menus, popovers and the non-modal
Sheet sit above the workspace; specific workspace surfaces can still use rules.

## Shapes

Card corners use `rounded-xl` (`--radius + 4px`); common copied controls use
`rounded-md` (`--radius - 2px`). Secondary buttons and toggle groups use
filled surfaces, while ghost buttons are quiet until hover. Card, Input,
Input Group, Select trigger and Toggle Group copies remove their built-in
borders for the cards style, but retain focus rings.
The Theme supplies the radius and icon stroke; geometry preserves its own shapes.

## Components

### Actions

The copied `Button` offers primary, secondary, ghost and other variants. The
default primary uses `primary` and `primary-foreground`; secondary is filled,
ghost is transparent until hover. Shared sizes are 40px default, 36px compact
and 44px large/touch; coarse-pointer rules increase targets where applied.
Keyboard focus retains a Theme-colored ring and disabled shared buttons dim.

### Fields

Input, Input Group and Select triggers use `field`, Theme-derived corners and
focus rings instead of a built-in outline. A numeric field composes a label,
input, unit and error text; callers own parsing and commit behavior. Field errors
remain adjacent to the field. shadcn's light `field` is transparent and its dark
field is a subtle translucent fill, rather than Original's solid fill.

Short fixed lists use Select and searchable lists use Combobox; Toggle Group,
Toolbar, Dropdown Menu, Slider and Collapsible supply the corresponding shared
interaction patterns. The shell uses Toasts for transient action results;
persistent problems, readiness blockers and field errors remain inline.

### Workspace navigation and preview switching

Workspace navigation belongs to the right panel's workspace tabs. The panel body
shows the current workspace's semantic tabs. Export is separate in the sticky
panel footer. Parts preview and camera controls switch views without
taking ownership of document edits. Layout's view controls and bottom-dock
zoom/fit remain anchored to the workspace rather than to drawing geometry.

Add groups Layouts, contextual matrix actions, Parts, and Board geometry into
named sections. Components prioritizes power/reset hardware; Controllers, Displays,
and Encoders have separate disclosures. Search includes keyboard switches and
sockets, while Browse all parts opens the library. Mirror existing half links
one or all unpaired matrices without moving the original keys; independent
hardware stays local. Y-mirrored frames and constrained keys must be resolved
before linking. Mirrored pair opens a focused setup over the canvas,
then previews both halves and a centre axis before a single placement action.
The halves become named layouts beneath the board. Their key geometry is linked
in both editing directions; switch choices and components remain local. The
inspector names the partner and offers Unlink halves. Add provides a layout
destination for extra components, which can also be reassigned in the inspector.
Left half and Right half group their layouts beneath the board. Automatic
perimeters are built separately across linked split axes, including for exports;
PCB and case settings remain shared at board level.

### Catalog rows and metadata tags

Catalog and tree rows use compact, selectable surfaces with names and
supporting detail. Selected objects use `selected` and `selected-foreground`;
`selection` and `selection-foreground` are reserved for text highlights.
Focus remains independently visible.

### Inspector disclosures

Keys, rows, and columns expose width and height sliders in quarter-unit steps
from 1u to 7u. Wide/Tall swaps the dimensions; a row or column applies the change
to all selected keys in one edit. Units use matrix pitch minus the configured
edge gap. Explicit cap dimensions stay linked across paired halves. Key Assembly
names the key definition selector; diode composition belongs to the assembly,
not a separate key checkbox.

The inspector begins with the selected object and its common edits. Optional
groups use shared Collapsible or Accordion controls as appropriate, revealing
settings in place. Draft-owning contents stay mounted when closed.

**The Disclosure Rule.** Separate inspector sections with quiet rules and reveal optional settings in place, preserving the selected object as the editing context.

### Workspace grouping and layer names

The header owns project actions, and workspace navigation sits below it. Object
trees sit in the workspace tab that owns them, contextual tools sit beside the
canvas, and selection editors begin with common edits. Group specialist controls
by task and use clearly named, single-level disclosures for optional settings.

Use distinct names for distinct meanings: Canvas visibility, PCB layers,
Keymap layers, Case assembly visibility, and Parts preview layers. Keep
visibility controls view-only, and preserve each workspace's existing state
owner and edit path.

### Parts catalog

New placements use one preferred entry per supported key part: Ceoloide MX,
Choc V1/V2, Gateron KS27/KS33, matrix diode, and SK6812 MINI-E. Solder and
hotswap are settings within a switch entry. The eight assembly presets remain;
Choc presets explicitly identify V1 compatibility. Parts, Add component, and
assembly selectors share these choices and searchable labels.

Retired built-in key parts and the duplicate Infused Kim Choc and diode remain
resolvable in saved projects. Existing assignments retain their current selector
option; opening a project never replaces them. User-created and imported parts
remain available, including similarly named parts. Internal placement snapshots
are not separate catalog products. **Update assembly preset** is an explicit,
undoable matrix action that refreshes its recipe and definition snapshots. Added
rows and columns inherit that recipe; linked halves retain their own companion
parts and existing key edits.

### Drawing and footprint workspace

Board outlines and component boundaries remain separate from the slate field.
Pads are filled violet; drill holes expose the canvas. Keycap and courtyard
guides in the Parts preview remain dashed. The Layout canvas offers a separate
keycap overlay with a rounded outer envelope and inset top face, using the
resolved key dimensions and existing geometry/selection tokens. Matrix membership
identifies keys even when their definition is a socket; pitch minus edge gap
supplies missing key dimensions. A Relations reference hover or focus marks its parts with a dashed violet outline, never the selection surface or accent stroke, and clears on leave, blur, selection change or removal. The Layout canvas-visibility control has independent Keys, Components, Keycaps, Footprints,
and Board switches; all start visible except Footprints. The toolbar Footprints
switch shares that view-only state. Visibility survives workspace changes without
creating document revisions or history entries. The accordion does not change
canvas bounds or camera and retains keyboard focus behavior.
Layer swatches distinguish
Action blue keys, amber components, neutral keycaps, violet footprints, and
teal boards using the existing theme tokens.
Selection types have direct icon shortcuts. Stagger, Offset, Shift, Bend, Splay, and
Origin activate explicit canvas tools; Ctrl held at pointer-down turns a Stagger drag
into a quick Offset of its column; handles remain hidden outside those tools. Column,
Row, Key and Matrix tools draw as 18 px tokens in one 22 px rail 10 px above the
selection, with a row offering Offset next to Shift and Bend and a key offering Shift
and Bend. A selected independent part draws its own rail centred on it in part
order — Move, Rotate, Spread, Stagger, Anchor — where Move and Rotate edit the local
Offset and Rotation and Spread and Stagger edit the values carried from the
anchor key; a detached part offers Move, Rotate and Anchor, and a member or
companion keeps its matrix's tools. Anchor arms canvas pick mode and never
starts a drag. The selected part's outline turns accent
while unselected part outlines stay violet.
centred on it at screen size in every zoom; Origin stays a 6 px ringed point on
the canvas. A token rests muted, previews its movers in amber on hover with a
selection-surface fill, and turns accent while it drags as its peers dim to 35%.
The rail of an anchored matrix ends in an Anchor token, as does the rail of an
independent part after its drag tools; pressing it arms canvas Anchor pick mode
instead of a drag. Every committable key draws a violet 4.5 px ring (6 px on
hover, 24 px hit area) with its label, the current anchor fills a white dot,
and loop-forming targets draw no ring; prototype major targets (parts, the half
origin) render dimmed and never commit, because Core anchors name keys only.
Hovering a ring previews the Core-evaluated post-commit pose in amber, and the
anchor popup pins to the canvas's top-right corner. Clicking commits one
SetMatrixAnchor or SetPartAnchor Undo entry — the new anchor moves the item
with its current values, like the Inspector retarget — with a toast naming the
item and both anchors; Escape or a second token press leaves with no revision.
Origin snapping
uses component origins, corners, midpoints, and physical edges before the grid. PCB draws pad
shapes and drills at their authored positions and rotations, plus supported
bundled footprint graphics. Its collapsible Layers list groups the available
copper and technical layers separately from object visibility. View toggles do
not modify the document or exports. Command details expand inside the floating
pill’s shared surface; at narrow widths the toolbar docks and the layer list
starts collapsed. Footprint labels and the dimension footer identify
what is shown. The 2D preview has a compact, collapsible Layers legend with
visibility controls for named footprint graphics layers, copper, guides, drill
marks, pad numbers, and each previewed part. These controls affect only the
preview; they do not edit the component or export. Missing or failed model
previews use explicit text and a retry or import action instead of a perpetual
loading state.

Layout canvas chrome keeps fixed screen sizes at every zoom: technical labels
(dimmed-half, spacing note, part names) draw at 11 px Google Sans Flex with
`tabular-nums`, and the anchor ring draws at 7 px violet, each mapped from
screen pixels to canvas units for the current view. The badge label lives
outside the canvas in a "Placed from" readout at the canvas's bottom left, in
11 px violet (`tabular-nums`). Violet is only for anchoring — the ring, the tie,
the readout and part outlines, with a selected part turning accent. Amber is
only for keys that move — the field and drag previews — and the spacing note.
Key hover is a 1.5 px accent stroke over a 60% selection fill, and solid muted
on the dimmed half.

### Motion and browser surfaces

BoardStudio uses **Spatial** as its single production motion mode (no user-facing
motion switcher in Settings). State changes via keyboard navigation or
`@media (prefers-reduced-motion: reduce)` are immediate, while pointer-initiated
interactions use crisp spatial cues (`150ms cubic-bezier(.22,1,.36,1)` indicator
slide and 4px directional content handoff on mounted `hidden` + `inert` dock tabs,
`150ms` `translateY(-4px)→0` toolbar shelf reveal, and `100ms` fine-pointer active
press `scale(0.98)`). Reserve longer movement (`220ms cubic-bezier(.22,1,.36,1)`)
for panel track docking or spatial context such as camera fits, and keep direct
canvas manipulation immediate.

Apply `prefers-reduced-motion` across both CSS and 3D (suppressing nonessential
slides, pulses, and camera tweening). Closed shelves, inactive tabs, and
collapsed panels must remain out of the keyboard path (`hidden` + `inert`), and
coarse-pointer interactions enlarge touch targets (including `44px` targets on
the selection handle rail).

## Do's and Don'ts

### Do

- Do pair light or dark role tokens consistently within a surface.
- Do retain distinct board, key, pad, and selection treatments.
- Do keep measurement units adjacent to editable values.
- Do give each panel its own bounded scrolling region.
- Do preserve disclosure behavior and keyboard focus, and add reduced-motion handling to any new movement.

### Don't

- Don't treat the original (v1) app's design document as BoardStudio's palette.
- Don't substitute shade or hue names for a control's actual role.
- Don't spread geometry colors across unrelated panel backgrounds.
- Don't assume semantic tokens alone guarantee contrast in every state.
- Don't present a saved screenshot or this document as proof of current accessibility compliance.

### Workbench typography and motion

Use Google Sans Flex (`tabular-nums` for numeric values) for UI text and
measurements, and Cal Sans for expressive display headings — no monospace stack.
Keep values legible, preserve browser zoom, and avoid making canvas interaction
depend on animation.

### Workbench controls and review

Layout's scope and contextual action controls use Toolbar and Toggle Group
patterns inside the stationary 42px stage toolbar and its horizontally
scrollable second shelf. Scope selection, Align, Transform, Snap, and View stay
with the canvas; workspace switching lives in the right panel's workspace tabs.
Coarse-pointer rules enlarge touch targets across the toolbar and selection
handle rail. Domain-specific trees and visibility owners stay with each
workspace.

Shared controls live in `web/crates/ui-shared/src/ui/`, with token-based
styles in `web/tailwind.css`. Use `Button` variants for form and task actions;
pass the submit type explicitly for submission. Keep bespoke canvas, tree and
navigation affordances in their owning workspace.

Copied controls use Dioxus primitives for interactive behavior, with their
keyboard and ARIA requirements recorded in the
[accessibility floor](docs/plans/rust-ui-migration/accessibility-floor.md).
Collapsible sections that own drafts must keep those children mounted while
closed. Pending actions control whether a confirmation can be dismissed.
Browser file pickers remain native.

The panel header retains the project selector and Library/Settings/Collapse
controls, and the sticky panel footer keeps the focusable local-save status
beside Export. The status follows actual storage writes; a failed write must
not show as saved. Undo and Redo remain fixed at the right end of the 42px
stage toolbar.

Findings name their severity and affected target, consolidate matching board and
outline reports, and offer navigation when the target still exists. Corner-fit
warnings describe the resulting smaller corners without making fabrication
claims. Unresolved targets retain the diagnostic without a dead action.

Fit board and Fit selection remain in the footer beside zoom. Fitting includes
transformed part and keycap bounds, reserves room for canvas controls, and uses
empty default bounds only when no geometry exists. Selecting a half in the tree selects its
matrices and components for inspection with Fit selection.


### Wiring and physical assemblies

The PCB inspector identifies the selected part and its named terminal assignments.
The controller chooser uses a horizontal carousel of source-backed, trimmed 2D
MCU footprints to compare package outlines and pads. Search smoothly centers a
matching controller and narrows the carousel; arrow buttons and native scrolling
remain available. Browsing changes preview state only; Place controller retains
the existing placement action. Key switches inherit wiring from the board plan; the Wiring section owns
controller selection, explicit matrix/direct mode, automatic resolution, pin locks and manual
assignments. Mechanical holes never appear as electrical terminals. Peripheral pins
are allocated before scan pins. Missing profiles, diode polarity, capacity conflicts,
and manual-net conflicts remain explicit findings rather than guessed connections.
When existing connections conflict with the automatic plan, Wiring names the
affected nets and requires an explicit replacement action. That action releases
only the conflicting terminals, preserves other manual connections, and supports
Undo.

The firmware keymap starts with unassigned keys and offers an editable binding for
each current key and encoder push button. Layout edits define a new hardware/keymap
revision; deleted-key tombstones and automatic keymap migration are not promised.
PCB downloads include a wiring report and per-part jumper instructions for each
physical population sharing the board. Draft
handoffs retain unresolved findings. Successful PCB handoffs protect valid signal
assignments, including drafts; protection survives Undo. Starting a new PCB revision
requires the explicit remap review in Wiring. Failed exports record no handoff.

Reversible recipes preserve fabricated local nets across open solder gaps and use
part IDs rather than editable references for their names. Instructions identify the
face and bridge state; optional omitted footprint traces are routing obligations.
Firmware resolves the module GPIO behind each selected population, including the
reduced MCU jumper variant. Wired halves use local power, crossed TX/RX through a
straight TRRS cable, sleeve ground, and an unused ring 1.

Physical assembly selection is separate from the PCB design. A split may share one
reversible PCB or use two boards. Turning a half over changes its face and reflects
its physical X/Z placement. Mechanical features stay local to each half by
default. An explicit mechanical
mirror pair links mounts, closure mounts, authored Case openings and gasket
support anchors across both halves by default, shares construction dimensions,
materials and processes within the pair, and settles linked edits from either
half in one Undo step. Per-feature exceptions are explicit: Make local, remove
on one half, or rejoin with a chosen source. Battery space remains local. PCB
thickness remains authoritative. Case geometry
is retained across electrical-only edits only when its exact physical dependency
signature and project/instance identity still match.
The Case preview uses that instance's reflected parts and outline together. Layout
2D and 3D continue to show the canonical PCB design.

ZMK handoffs target v0.3.0 and contain editable source, pin assignments, and build
configuration. Source generation and device-tree syntax checks do not substitute
for a complete target firmware build or hardware verification.
