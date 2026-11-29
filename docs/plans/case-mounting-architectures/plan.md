# Comprehensive Case Mounting Architectures & Floating-PCB Gasket Implementation Plan

**Status:** Architectural Design & Multi-Wave Plan (Read-Only Research Synthesis — Repo Commit `fd8cc9a94`)  
**Scope:** BoardStudio Core Model, Footprints, Outline Kernel, Mechanical/Case Compilers, KiCad Export/Import, CAD Core, Renderer, and Case Workspace UI  
**Reference Inputs:**
- Report 1: MonsGeek Mounting Styles vs. BoardStudio Compilers ([sol-research-1-and-3.md](/home/chris/.t3/userdata/providers/antigravity/ac0a3dfd6dddb20962cecff6ee5fe65e19d3923be20e52c5ab52ff877f7e4c32/antigravity-acp/brain/be64f682-6305-4c86-961b-7783ac3b4212/scratch/sol-research-1-and-3.md#L1-L69))
- Report 2: Cherish-75 (`jaaronkot/cherish-75`) Floating-PCB Tab Gasket & Blossom (`doughnut923/Blossom`) Plate-Tab Gasket Reference Designs
- Report 3: BoardStudio Mechanical, Outline, Footprint & CAD Pipeline Audit ([sol-research-1-and-3.md](/home/chris/.t3/userdata/providers/antigravity/ac0a3dfd6dddb20962cecff6ee5fe65e19d3923be20e52c5ab52ff877f7e4c32/antigravity-acp/brain/be64f682-6305-4c86-961b-7783ac3b4212/scratch/sol-research-1-and-3.md#L72-L113))

---

## 1. Direct Answer: What Style Is Split 42 Right Now, and Why Does It Look Wrong?

### 1.1 Why Split 42 Looks Like "A Flat Plate Sitting on Top of a Box"

Right now, Split 42 defaults to a **low-profile / floating-key Tray Mount** (`MechanicalMount::Tray`, `architecture: None`, `bottom_style: Some(Shell)`, `integrated_plate_frame: false`) defined in [changes.rs:47-120](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/edit/changes.rs#L47-L120). It looks like a flat plate balanced on top of an open box because the current compiler builds literally that cross-section:

1. **The tray wall stops flush at the switch plate underside (`Z = +3.5 mm`).** With a 1.6 mm PCB (`-1.6..0.0`), 3.5 mm plate-to-PCB gap, and 1.5 mm MX switch plate (`+3.5..+5.0`), the tray perimeter wall terminates at `Z = +3.5 mm` ([compilers.rs:278](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers.rs#L278)). There is **no raised bezel or high-profile rim** framing the switches and keycap skirts.
2. **The plate and the case exterior share the exact same outer silhouette.** Both the outer tray shell and the switch plate are offset from the PCB contour by `wall_thickness (2.0) + clearance (0.4) = +2.4 mm` ([mechanical.rs:385](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical.rs#L385)). Because the tray cavity is inset by the 2.0 mm wall, the outer 2.0 mm perimeter of the switch plate sits directly on top of the tray wall as a flush lid continuing the exterior wall by 1.5 mm.
3. **Closure hardware drills straight through the switch plate into the bottom rim.** Generic closure joints route through the plate band into the tray wall ([compilers.rs:584](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers.rs#L584)), creating a rigid plate-on-rim lid path instead of a true recessed tray where the plate drops *inside* the cavity and only the PCB seats on floor standoffs.
4. **Per-half tray standoffs are conditional and unvalidated.** Auto mount placement caps at 4 total sites across all contours rather than guaranteeing 3–4 non-collinear standoffs independently for each Split 42 half, and never checks for top-entry screw heads, blind receiver roofs, or plate driver-access corridors ([mechanical.rs:1203](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical.rs#L1203), [demo_projects.rs:575](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/web/crates/workspaces/src/demo_projects.rs#L575)).

```text
CURRENT SPLIT 42 SECTION (Buggy "Lid-on-Box" Floating-Key Tray):

  [Keycap]     [Keycap]         <-- completely exposed; no bezel framing key skirts
   |Switch|     |Switch|
  ========================  +5.0  Switch plate extends to OUTER shell silhouette (+2.4 mm)
  +----------------------+  +3.5  Tray wall stops here; plate sits flush ON TOP of wall
  |   |   [====PCB====]  |   0.0  PCB top (standoffs optional/unverified per half)
  |   |   [===========]  |  -1.6  PCB bottom
  |   |   (cavity)       |  -4.6  Floor
  +----------------------+  -7.6  Bottom exterior
  <---- identical XY ---->
```

### 1.2 Concrete Geometric & Pipeline Bugs Across All Compilers

| Severity | Subsystem / Style | Concrete Defect in `fd8cc9a94` | Source |
|---|---|---|---|
| **Critical** | **Tray / Split 42** | Plate shares outer shell contour (`+2.4 mm`), sits on top of wall at `+3.5 mm`, has no raised rim option, and closure joints drill through the plate; raising walls would intersect the plate. Auto standoffs do not guarantee a stable 3–4 post pattern per split half or driver access. | [tray.rs:15](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/tray.rs#L15), [compilers.rs:278](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers.rs#L278), [mechanical.rs:1203](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical.rs#L1203) |
| **Critical** | **Sandwich UI Default & Solver** | Default preset (`2.0 mm` base + `4.0 mm` open mid + `1.5 mm` switch plate anchored at `+3.5`) places solid base at `-2.5..-0.5`, **colliding through the `-1.6..0.0` PCB by 1.1 mm** before sockets/pins! No upper clamping bezel, no occupied-Z validation, and blindly requests PCB drills for all bolts even when outboard of the PCB. | [architecture.rs:100](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/web/crates/case/src/mechanical_settings/architecture.rs#L100), [sandwich.rs:37](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/sandwich.rs#L37), [sandwich.rs:208](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/sandwich.rs#L208) |
| **High** | **Gasket Motion Check** | `GasketCompiler` creates a fresh staging assembly and transfers only bodies/stack/diagnostics, leaving staging `pcb_reference` empty. **`motion::validate` never checks the moving PCB body!** Also executes *before* auto-ports, attachments, and exterior sculpting. | [compilers/gasket.rs:26](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/gasket.rs#L26), [motion.rs:25](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket/internal/motion.rs#L25), [mechanical.rs:1313](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical.rs#L1313) |
| **High** | **USB-C / Port Clearance** | Port openings add nominal fit padding only — no gasket travel sweep, tolerance, or plug-insertion envelope. Early above-wall check compares against *plate height* rather than raised top-shell height, potentially discarding valid upper-shell ports. `corner_radius` is validated then silently dropped. | [ports.rs:97](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/ports.rs#L97), [ports.rs:308](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/ports.rs#L308) |
| **High** | **Plate CAD vs. FR4 Export Divergence & Z-Only Check** | Two-piece compilers clip the CAD plate body to the cavity/window, but FR4 export reads unclipped `assembly.plate_contours`. Component interference check against the plate is Z-only (no XY intersection), falsely warning on MCUs inside open cutouts or missing actual collisions. | [two_piece.rs:295](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/two_piece.rs#L295), [mechanical_plate.rs:15](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/artifact/src/artifact/mechanical_plate.rs#L15), [mechanical.rs:798](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical.rs#L798) |
| **High** | **Top / Bottom / Integrated Joint Bores** | Generic joint lowering emits full-depth through-clearance bores (`layered.rs:568`), breaking through visible top bezels or bottom floors. Top Mount can collapse to a **zero-depth receiver** when `bezel_top == plate_top` with a lower seam. Integrated Plate truncates clip web to `plate_top - seam` if seam enters plate band. | [joints.rs:217](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/joints.rs#L217), [mounts.rs:62](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/mounts.rs#L62), [two_piece.rs:575](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/two_piece.rs#L575), [layered.rs:568](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/cad/core/src/layered.rs#L568) |
| **Medium** | **Exact-Shell Lowering Drops Features** | `two_piece.rs` exact lowering only translates `RoundSeat`, silently dropping `SupportPrism` and `ConicalSeat` (whereas `sculpting.rs:206` handles all three). | [two_piece.rs:736](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/two_piece.rs#L736), [sculpting.rs:206](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/sculpting.rs#L206) |
| **Medium** | **Gasket Ignores `TwoPieceSpec` & Mis-models O-Ring / Leaf** | Gasket only reads `bezel_top_height` from `TwoPieceSpec` and ignores `parting_seam_z`, `bezel_margin`, `lip`, and `blocker`. O-ring is an offset annulus with no radial interference/compression; LeafSpring uses slotted plate tabs + foam rather than true leaves or PCB flex tabs. | [gasket/internal.rs:404](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket/internal.rs#L404), [gasket/internal.rs:1478](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket/internal.rs#L1478), [gasket/internal.rs:1895](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket/internal.rs#L1895) |
| **Medium** | **Exploded-View Ownership** | Renderer ranks by stack midpoint and assigns unknown IDs zero offset. Sandwich omits a `pcb` stack row; Gasket pads have body IDs without stack ownership so lower pads stay attached to the top shell when exploded. | [renderer/src/mechanical.rs:9](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/renderer/src/mechanical.rs#L9), [scene.rs:556](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/renderer/src/wasm/scene.rs#L556), [gasket.rs:324](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket.rs#L324) |

---

## 2. Visual Cross-Section Blueprints & Z-Datum Reference

### 2.1 Canonical Coordinate System & Shared MX Baseline Datums

All styles share a single canonical Z datum rooted at the PCB top surface (`pcb_top = 0.00 mm`), with separate XY contours derived independently rather than cloned from one silhouette:

| Contour / Datum | Canonical Role | MX Nominal Starting Value |
|---|---|---|
| **PCB Top** | Primary Z origin (`Z = 0.00`) | `0.00 mm` |
| **PCB Bottom** | Underside bearing datum (`-pcb_thickness`) | `-1.60 mm` |
| **Lowest Occupied Z** | Lowest hotswap socket / pin / diode / battery / bottom foam | Example: `-4.10 mm` (computed dynamically per half from real components) |
| **Cavity Floor (`floor_z`)** | Rigid: `lowest_occupied - 0.50`; Gasket: `lowest_occupied - downward_travel - 0.50` | Rigid: `-4.60 mm`; Gasket (±0.25 travel): `-4.85 mm` |
| **Exterior Bottom (`bottom_z`)** | `floor_z - bottom_thickness` (nominal `3.00 mm` floor stock) | Rigid: `-7.60 mm`; Gasket: `-7.85 mm` |
| **Switch Plate Bottom / Top** | Anchored to switch seating datum (`plate_to_pcb = 3.50`, `plate_thickness = 1.50`) | `+3.50 .. +5.00 mm` (Choc / low-profile resolves from `datums.rs`) |
| **High-Profile Bezel Top** | Frames switch housings and lower keycap skirt (`+3.0..+3.5 mm` above plate) | `+8.00 .. +8.50 mm` (tuned to clear depressed keycap skirt + travel) |
| **XY Contour Hierarchy** | 1. **Key Opening** (swept keycap + `0.50 mm`/side)<br>2. **Switch Plate** (drops inside cavity or carries explicit mount tabs)<br>3. **PCB Outline** (base board + optional PCB gasket tabs)<br>4. **Inner Cavity** (PCB/plate + `0.40 mm`/side rigid, or `+ travel + 0.50 mm` gasket)<br>5. **Outer Shell** (cavity + `2.5–3.0 mm` wall + outboard closure lands) | Distinct polygons — **never** alias plate outer contour to shell outer contour. |
| **Blind Hardware Rule (M2)** | Clearance `Ø2.20`, head pocket `Ø4.20`, heat-set insert `Ø3.2 × 3.0` → `3.50 mm` seat depth, `Ø6.2–6.4 mm` boss OD, **`>= 1.50 mm` solid blind roof** | Never emit a through-bore into a blind exterior surface. |
| **Alignment Lip (`StepRabbet`)** | `1.0 mm` wide × `0.8 mm` tall (`0.20 mm` radial, `0.15 mm` axial clearance), relieved at ports, tabs, and fasteners (or `3.0 mm` step for magnetic closure). | Enforces positive X/Y registration between upper & lower shells. |

---

### 2.2 Style 1 — Tray Mount (Recessed / High-Profile & Low-Profile / Floating-Key)

#### Recessed / High-Profile Tray (Recommended Tray Default)
```text
    +-----+                                       +-----+  +8.00  Raised bezel top (frames caps)
    |     |    [Keycap]    [Keycap]    [Keycap]   |     |  +6.50  Keycap skirt at rest
    |     |     |Sw.|       |Sw.|       |Sw.|     |     |
    |     |<-c->[========= Switch Plate =========]|<-c->|  +5.00  Plate top (drops INSIDE cavity)
    |     |     [================================]|     |  +3.50  Plate bottom (driver access holes)
    |     |        |      (v) Screw       |       |     |  +0.00  PCB top (head bears here)
    |     |  +-----[==========PCB==========]----+ |     |  -1.60  PCB bottom (seats on post top)
    |     |  |              |T|  <- blind insert| |     |         3-4 non-collinear posts per half
    |     |  |  (cavity)    |T|                 | |     |  -4.60  Cavity floor (0.5mm below lowest comp)
    +-----+--+--------------+-------------------+-------+  -7.60  Exterior bottom (>=1.5mm roof under insert)
```

#### Low-Profile / Floating-Key Tray (Explicit Optional Mode)
```text
               [Keycap]    [Keycap]    [Keycap]                   Switches exposed above rim
                |Sw.|       |Sw.|       |Sw.|
    +-----+<-c->[========= Switch Plate =========]<-c->+-----+  +5.00  Plate top (still INSIDE rim!)
    |     |     [================================]     |     |  +4.50  Rim top (+4.5..+5.0, NEVER under plate)
    |     |        |      (v) Screw       |            |     |  +3.50  Plate bottom
    |     |  +-----[==========PCB==========]----+      |     |   0.00  PCB top
    |     |  |              |T|                 |      |     |  -1.60  PCB bottom on floor post
    +-----+--+--------------+-------------------+------+-----+  -7.60  Exterior bottom
```

| Attribute | Specification |
|---|---|
| **Z Datums** | Floor `-4.60`, Post top `-1.60`, PCB `-1.60..0.00`, Plate `+3.50..+5.00`, Wall/Rim top `+7.50..+8.00` (Recessed) or `+4.50..+5.00` (Floating-Key). |
| **Bearing Surfaces** | PCB underside (`-1.60`) bears directly on 3–4 non-collinear floor posts per physical half. Switch plate sits *inside* the cavity with `0.40 mm` per-side clearance (retained by switches / optional plate-to-PCB spacers — never resting on the outer case rim). |
| **Fastener Direction & Access** | Top-entry M2 screws: heads bear on insulated PCB top pads (`0.00`), shanks pass through PCB clearance drills (`Ø2.20`), threads engage blind post receivers (`-1.60` down to `-5.10`, leaving `>= 1.50 mm` roof above `-7.60`). Plate includes coaxial driver-access holes (or explicit assembly sequence). |
| **Shell Closure** | Monolithic single-piece lower tray (no shell-to-shell closure needed). Any optional decorative magnetic/screw-on rim gets its own outboard shell fasteners. |
| **Bezel Height** | Recessed: `+7.50..+8.00 mm` (`2.5–3.0 mm` above plate, framing keycap skirts). Floating-Key: `+4.50..+5.00 mm` (flush/slightly below plate top, still radially outside plate). |
| **USB-C / Port Clearance** | Rigid PCB: fixed wall cutout centered on connector datum + `0.50 mm` radial fit + plug overmold recess if wall > 2.5 mm. Recessed rim extends seamlessly *above* the USB-C cutout. |

---

### 2.3 Style 2 — Top Mount

```text
    +--------+                                      +--------+  +10.00 Local blind-boss roof (if insert >3.5mm)
    |  Top   +---+                              +---+  Top   |  +8.00  Visible bezel top (frames caps)
    | Shell  | T |  [Keycap]          [Keycap]  | T | Shell  |         Blind upper receiver (^) screw from below
    |        +---+   |Sw.|              |Sw.|   +---+        |  +5.00  Upper-shell pad UNDERSIDE (plate bears here)
    |    +--[====+===+=== Switch Plate ===+===+====]--+      |  +3.50  Plate tab underside (screw head bears here)
    |==lip==|    (^)                        (^)       |==lip=|  +3.00  Outer shell parting seam (+3.0..+3.5)
    |  Bot  |      [=========== PCB ===========]      | Bot  |   0.00  PCB top (floats clear of lower shell)
    | Shell |      [===========================]      | Shell|  -1.60  PCB bottom
    |  |T|  |            (clear cavity)               |  |T| |  -4.60  Cavity floor
    +--+^---+-----------------------------------------+--^---+  -7.60  Outboard bottom-entry shell closure screws
```

| Attribute | Specification |
|---|---|
| **Z Datums** | Bottom `-7.60`, Floor `-4.60`, PCB `-1.60..0.00`, Seam `+3.00..+3.50`, Plate `+3.50..+5.00`, Upper bearing pad `+5.00`, Bezel top `+8.00` (with local blind-boss stock to `+10.0` if heat-set insert requires `3.5 + 1.5 = 5.0 mm` above `+5.00`, or shorter threaded/tapped blind boss). |
| **Bearing Surfaces** | Top face of discrete plate tabs (`+5.00`) clamps upward against upper-shell bearing pads. Lower shell is completely decoupled from the plate/PCB load path. |
| **Fastener Direction & Access** | **Suspension:** Upward-entry screws from below the plate (`head at +3.50`, shank upward through `Ø2.20` plate tab hole into blind upper-shell receiver), driven with lower shell removed. **Closure:** Separate outboard bottom-entry screws outside plate & PCB envelopes into blind upper-shell closure bosses. |
| **Shell Closure** | Two-piece shell with `StepRabbet` alignment lip along `+3.00..+3.50` seam + outboard bottom-entry screws (`>= 1.50 mm` blind roof below visible top bezel). |
| **Bezel Height** | `+8.00 mm` minimum (`+3.0 mm` above plate); upper shell encloses plate tabs and frames keycap skirts. |
| **USB-C / Port Clearance** | Rigid relative to upper shell: cutout straddles or sits cleanly in the lower shell wall below `+3.00` seam (or tongue-and-groove across seam with plug overmold pocket). |

---

### 2.4 Style 3 — Bottom Mount

```text
    +--------+                                      +--------+  +8.00  Bezel top (conceals tabs & screw heads)
    |  Top   |   [Keycap]              [Keycap]     |  Top   |         >=0.4mm head clearance pocket above +5.00
    | Shell  |    |Sw.|                  |Sw.|      | Shell  |
    |  (head |   +----------------------------+     | (head  |  +5.00  Plate top (screw head bears here, v)
    | pocket)|==[======== Switch Plate =========]== | pocket)|  +3.50  Plate tab UNDERSIDE sits on lower land
    |==lip==+---+                              +---+==lip====|  +3.50  Lower-shell perimeter shelf / land top
    |  Bot  | T |   [========= PCB =========]  | T |  Bot    |   0.00  PCB top (outboard lands avoid PCB holes!)
    | Shell | T |   [=======================]  | T |  Shell  |  -1.60  PCB bottom
    |  |T|  |   |          (cavity)            |   |   |T|   |  -4.60  Cavity floor
    +--+^---+---+------------------------------+---+---^-----+  -7.60  Outboard bottom-entry closure screws
```

| Attribute | Specification |
|---|---|
| **Z Datums** | Bottom `-7.60`, Floor `-4.60`, PCB `-1.60..0.00`, Lower shelf land top `+3.50`, Plate `+3.50..+5.00`, Seam `+3.50..+4.50`, Upper head pocket ceiling `>= +6.60`, Bezel top `+8.00`. |
| **Bearing Surfaces** | Underside of discrete plate tabs (`+3.50`) rests directly on wall-connected lower-shell perimeter lands (preferred outboard of PCB so no floor towers pierce the PCB). If an inboard tower must cross the PCB, emit a PCB relief `boss_OD + 2 × clearance` plus copper keepout. |
| **Fastener Direction & Access** | **Suspension:** Downward-entry screws from above the plate (`head at +5.00`, shank downward into blind lower-shell land receivers), driven from above with the upper shell removed. Upper shell reserves a `>= 0.40 mm` axial/radial pocket above every screw head. **Closure:** Separate outboard bottom-entry shell screws. |
| **Shell Closure** | Two-piece shell with alignment lip + outboard bottom-entry screws into blind upper-shell receivers. |
| **Bezel Height** | `+8.00 mm`, concealing both plate tabs and suspension screw heads. |
| **USB-C / Port Clearance** | Rigid relative to lower shell: clean single-body cutout in lower shell wall (no seam split required if seam `>= +3.50`). |

---

### 2.5 Style 4 — Integrated Plate

```text
    +--------+                                      +--------+  +8.00  Bezel top (continuous monolithic top shell)
    |  Top   |   [Keycap]              [Keycap]     |  Top   |
    | Shell  |    |Sw.|                  |Sw.|      | Shell  |
    |        +----+---+------------------+---+------+        |  +5.00  Integrated switch web top
    |        +----+---+--[1.50mm Web]----+---+------+        |  +3.50  Integrated switch web underside (local clip relief!)
    |==lip===|        |                  |          |==lip===|  +3.00  Seam MUST be <= +3.50 (never truncates web!)
    |  Bot   |      [========== PCB ==========]     |  Bot   |   0.00  PCB top (suspended by switches/solder/hotswap)
    | Shell  |      [=========================]     |  Shell |  -1.60  PCB bottom
    |  |T|   |             (cavity)                 |   |T|  |  -4.60  Cavity floor
    +--+^----+--------------------------------------+---^----+  -7.60  Outboard bottom-entry closure screws ONLY
```

| Attribute | Specification |
|---|---|
| **Z Datums** | Bottom `-7.60`, Floor `-4.60`, PCB `-1.60..0.00`, Seam `<= +3.50` (hard constraint so web is never thinned), Integrated switch web `+3.50..+5.00` (full `1.50 mm` thickness), Bezel top `+8.00`. |
| **Bearing Surfaces** | Switches snap directly into the monolithic upper-shell web (`+3.50..+5.00`), carrying key loads directly into the upper shell. Underside is locally pocketed around switch clips, stabilizers, and tall PCB components. |
| **Fastener Direction & Access** | Zero internal plate fasteners. Only outboard bottom-entry closure screws into blind upper-shell receivers (`>= 1.50 mm` roof below top surface). |
| **Shell Closure** | Two-piece shell (`StepRabbet` lip at seam `<= +3.50`) + outboard bottom-entry screws. |
| **Bezel Height** | `+8.00 mm`, seamlessly extruded upward from the switch web. |
| **USB-C / Port Clearance** | Rigid relative to upper shell/switches; cutout sits cleanly in the lower shell wall below the `+3.00..+3.50` seam. |

---

### 2.6 Style 5 — Sandwich Mount

```text
    +---------+                                    +---------+  +8.00  L4: Open Bezel (3.0mm) - clamps plate top
    |  (v)    |   [Keycap]              [Keycap]   |    (v)  |         Clamping land >= 2.0mm wide on plate face
    +----+----+----[========= Switch Plate ========+----+----+  +5.00  L3: Switch Plate (1.50mm) reaches exterior seam
    |    |         [==============================]|    |    |  +3.50  Clamping land >= 2.0mm wide on plate bottom
    |  L2:    |     [=========== PCB ===========]  |  L2:    |   0.00  PCB top (inside open mid-frame cavity)
    | Open    |     [===========================]  | Open    |  -1.60  PCB bottom
    | Frame   |           (8.10mm tall)            | Frame   |  -4.60  Cavity floor (solved from lowest occupied Z!)
    +----+----+------------------------------------+----+----+  -4.60  L1: Solid Base (3.0mm) - NEVER intersects PCB
    |   [N]   |        Solid Base Plate            |   [N]   |  -7.60  Terminal nut / threaded insert pocket
    +---------+------------------------------------+---------+
```

| Attribute | Specification |
|---|---|
| **Z Datums (Solved from Occupied Floor)** | L1 Solid Base `-7.60..-4.60` (`3.0 mm`); L2 Open Mid-Frame(s) `-4.60..+3.50` (`8.10 mm` total, auto-solved so L1 never clips PCB/components!); L3 Switch Plate `+3.50..+5.00` (`1.50 mm`); L4 Open Upper Bezel `+5.00..+8.00` (`3.0 mm`). |
| **Bearing Surfaces** | Switch plate reaches the exterior seam and is face-clamped between L2 (underside at `+3.50`) and L4 (top face at `+5.00`) across a `>= 2.0 mm` continuous land or perimeter tabs. |
| **Fastener Direction & Access** | Outboard through-bolts (top- or bottom-entry) passing through clearance holes in L4, L3, and L2 into a terminal captured nut / heat-set insert / threaded base layer in L1. **PCB drill rule:** Emit PCB clearance drills *only* if a bolt cylinder geometrically intersects a PCB region. |
| **Shell Closure** | The outboard through-bolt stack *is* both the plate clamping mechanism and the case closure. |
| **Bezel Height** | `+8.00 mm` via L4 Open Bezel (`+3.0 mm` above plate), eliminating the "exposed top plate" look. |
| **USB-C / Port Clearance** | Notch/slot cut directly through the L2 Open Mid-Frame layer(s) spanning the connector height + `0.50 mm` clearance. |

---

### 2.7 Style 6 — Plate-Tab Gasket Mount (Blossom-Style)

Derived from `doughnut923/Blossom`: untabbed 1.6 mm PCB; perimeter tabs extend continuously from the 1.5 mm switch plate and are sandwiched between opposed Poron/silicone strips (~1.8–2.0 mm free) in segmented upper/lower shell recesses, with outboard closure screws outside the floating envelope.

```text
    +----------+                                    +----------+  +8.50  Bezel top (clears depressed keycaps + travel)
    |   Top    +-----+                        +-----+   Top    |  +6.70  Upper gasket seat (pocket ceiling)
    |  Shell   |=====|  [Keycap]    [Keycap]  |=====|  Shell   |  +5.00..+6.70  Upper Poron pad (2.0mm free @ 15% = 1.70mm)
    |          |  +--+---[=== Switch Plate ===+--+  |          |  +3.50..+5.00  Switch Plate + 4-9 integral plate tabs
    |==lip+stop|  |==|===|                    |==|==|  stop+lip|  +1.80..+3.50  Lower Poron pad (1.70mm compressed)
    |   Bot    +-----+   [====== PCB ======]  +-----+   Bot    |  +1.80  Lower gasket seat (rigid stop fixes 4.90mm gap!)
    |  Shell   |  ^  |   [=================]  |  ^  |  Shell   |   0.00  PCB top (untabbed, hangs from switches)
    |   |T|    |XY cl|      (travel >=0.75)   |XY cl|   |T|    |  -1.60  PCB bottom (lowest comp -4.10)
    +---+^-----+-----+------------------------+-----+---^------+  -4.85  Floor (-4.10 - 0.25 travel - 0.50 margin)
    +----------------------------------------------------------+  -7.85  Exterior bottom (outboard M2/M2.5 closure)
```

| Attribute | Specification |
|---|---|
| **Z Datums (2.0 mm Poron @ 15% Preload = 1.70 mm)** | Bottom `-7.85`, Floor `-4.85` (`lowest_occupied - downward_travel - 0.50`), PCB `-1.60..0.00`, Lower seat `+1.80`, Lower pad `+1.80..+3.50`, Plate & plate tabs `+3.50..+5.00`, Upper pad `+5.00..+6.70`, Upper seat `+6.70`, Bezel top `+8.50`. Rigid shell seam stops lock the seat-to-seat gap at `4.90 mm` (`1.70 + 1.50 + 1.70`). |
| **Bearing Surfaces** | Integral switch-plate tabs bear *only* on compliant upper/lower Poron strips (`3.0 mm` nominal width) captured in opposed recessed pockets (wall lip retains lateral pad position). Rigid case walls stay clear by `>= 0.50 mm` XY lateral travel clearance around tabs, plate, and PCB. |
| **Fastener Direction & Access** | Zero screws touch the plate or PCB. Outboard bottom-entry M2/M2.5 closure screws pass through lower counterbores into blind upper-shell receivers completely outside the swept plate/PCB envelope. |
| **Shell Closure** | Compression-independent outboard screws (or magnets) with rigid shell-to-shell hard stops and `StepRabbet` alignment lip fixing exact gasket preload. |
| **Bezel Height** | `+8.50 mm` (`+3.50 mm` above nominal plate; validates depressed keycap skirt + upward/downward travel `±0.25 mm`). |
| **USB-C / Port Clearance** | **Option A (Blossom PCB-mounted USB-C):** Enlarged case port opening swept vertically by `±(travel + tolerance)` + `0.50 mm` fit + cable plug overmold clearance + real `corner_radius`. **Option B:** Stationary case-mounted daughterboard (Unified C3/S1/C5) decoupled via flexible cable. |

---

### 2.8 Style 7 — Floating-PCB Tab Gasket Mount (Cherish-75-Style, Plated & Plateless) ★ *Preferred Gasket Architecture*

Derived from `jaaronkot/cherish-75`: **the PCB itself is the gasket carrier**, via double-wing or rounded PCB ears routed continuously in `Edge.Cuts` (`BoardStudio:GasketTab`) plus optional internal flex slots. Upper and lower 2.0 mm Poron pads grip the **PCB tabs** directly; the switch plate (if plated) floats purely on the switches with generous perimeter clearance, never touching the case! Supports both **Plated** and **Plateless** (5-pin PCB-mount switches) builds identically, and pairs naturally with **Magnetic Closure** (Cherish-75 3 mm interlocking step + Ø3×2 mm magnet pockets) or **Outboard Screw Closure**.

```text
    +------------+                                        +------------+  +8.50  Bezel top (frames keycaps + travel)
    |    Top     |       [Keycap]          [Keycap]       |    Top     |
    |   Shell    |        |Sw.|              |Sw.|        |   Shell    |
    |            |  <-cl->[=== Floating Plate ===]<-cl->  |            |  +3.50..+5.00  OPTIONAL plate (floats on switches;
    |            +------+                          +------+            |                 NEVER touches case walls!)
    |   [Mag/T]  |======|    Upper Poron Pad       |======|  [Mag/T]   |  +1.70  Upper gasket seat (+0.00..+1.70 pad)
    |==3mm step==|  +---+======= PCB + Tabs =======+---+  |==3mm step==|  -1.60..0.00  PCB + Edge.Cuts Gasket Tabs
    |   [Mag/^]  |======|    Lower Poron Pad       |======|  [Mag/^]   |  -3.30  Lower gasket seat (-3.30..-1.60 pad)
    |    Bot     +------+   (Flex slots in PCB)    +------+    Bot     |         Rigid shell step locks 5.00mm gap!
    |   Shell    | ^XY^ |   (travel + hard stop)   | ^XY^ |   Shell    |  -4.85  Floor (-4.10 - 0.25 travel - 0.50)
    +------------+------+--------------------------+------+------------+  -7.85  Exterior bottom (outboard closure rail)
                         \__ 4-pin 0.5mm FFC --> [Stationary USB-C Daughterboard in lower shell]
```

| Attribute | Specification |
|---|---|
| **Z Datums (2.0 mm Poron @ 15% Preload = 1.70 mm)** | Bottom `-7.85`, Floor `-4.85` (or deeper for daughterboard/battery + downward travel + `0.50 mm` margin), **Lower gasket seat `-3.30`**, Lower Poron pad `-3.30..-1.60`, **PCB & PCB Gasket Tabs `-1.60..0.00`**, Upper Poron pad `0.00..+1.70`, **Upper gasket seat `+1.70`**, Optional floating switch plate `+3.50..+5.00` (omitted when `Plateless`), Bezel top `+8.50` (`+8.00` when plateless). Seat-to-seat gap is locked at `5.00 mm` (`1.70 + 1.60 + 1.70`) by rigid shell stops. |
| **Bearing Surfaces** | Upper and lower Poron pads bear directly on top (`0.00`) and bottom (`-1.60`) faces of the PCB's `Edge.Cuts` gasket tabs (`BoardStudio:GasketTab`). Switch plate (when present) has **zero** contact with the case (`>= 1.0 mm` radial clearance to upper shell). Rigid bottom-out hard stops below/beside non-critical PCB zones engage before components hit the floor or pads exceed 50% compression. |
| **Fastener Direction & Access** | Zero internal screws touch PCB or plate. **Closure Option A (Magnetic, Cherish-75):** Interlocking `3.0 mm` perimeter step lip + opposed `Ø3.0 × 2.0 mm` (or `Ø4.0 × 2.0 mm`) magnet pockets in outboard closure rails (`>= 10` magnets on full boards, `4–6` per Split 42 half). **Closure Option B (Screws):** Outboard bottom-entry M2/M2.5 screws in closure rails outside the swept PCB tab envelope. |
| **Shell Closure** | Two-piece shell with rigid Z hard-stop seam defining exact gasket preload, `StepRabbet` alignment step, and either magnetic or screw closure in dedicated outboard rails. |
| **Bezel Height** | `+8.50 mm` (plated) / `+8.00 mm` (plateless), verified against depressed keycap skirt across full upward & downward gasket travel (`±0.25..0.50 mm`). |
| **USB-C / Port Clearance** | **Preferred (Cherish-75):** Stationary USB-C daughterboard mounted to the lower shell, connected to the floating PCB via a 4-pin 0.5 mm FFC / JST-SH cable so typing flex never stresses the USB-C port. **Fallback (PCB-mounted USB-C):** Case port cutout enlarged vertically by `±(travel + tolerance)` + plug overmold recess + real `corner_radius`. |

---

### 2.9 Style 8 — O-Ring & Plateless Optional Presets

#### O-Ring Friction / Groove Mount (2.0 mm Cord, Per-Half Ring)
```text
    +--------+                                      +--------+  +8.00  Bezel top
    |  Top   |   [Keycap]              [Keycap]     |  Top   |
    | Shell  |    |Sw.|                  |Sw.|      | Shell  |
    |        |   (O)[======= Switch Plate ======](O)|        |  +3.50..+5.00  Plate sits above/captures O-ring
    |  Groove+--<(O)>--[======= PCB =======]--<(O)>-+Groove  |   0.00  PCB top; 2.0mm O-ring stretches around perimeter
    |        |   (O)   [===================]   (O)  |        |  -1.60  PCB bottom (radial interference retains stack)
    |  Bot   |           (clear cavity)             |  Bot   |  -4.85  Floor (below lowest comp + travel)
    +--------+--------------------------------------+--------+  -7.85  Exterior bottom (outboard screws or friction drop-in)
```

- **O-Ring Modeling Requirements:** Replace the current non-interfering extruded annulus ([gasket/internal.rs:1895](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket/internal.rs#L1895)) with a true round-cord cross-section (`Ø2.0 mm` starting nominal) parameterized by cord diameter, groove seat Z/depth, stretch %, and radial interference (`0.25–0.40 mm`/side compression). Split boards generate one continuous ring per physical half with explicit relief around ports and closure lands.
- **Plateless Mode (Orthogonal Modifier):** Not a single rigid style — `PlateMode::Plateless` omits the switch plate body, validates 5-pin PCB-mount switch + PCB-mount stabilizer retention, and composes cleanly with:
  - **Floating-PCB Tab Gasket (`GasketCarrier::Pcb` + `Plateless`)** — *most natural plateless feel*,
  - **Rigid Plateless Top-Mount** (MonsGeek plateless reference: PCB top bears on upper-shell lands at `Z = 0.00`, insulated screw heads at `-1.60` drive upward into blind upper receivers), or
  - **O-Ring Plateless** (O-ring seats directly in PCB perimeter notches/grooves).
- **Future Coil-Spring & Metal-Leaf Variants:** When upgraded beyond foam tabs, solve installed spring/leaf height from assembly mass, spring rate, and `0.2–0.5 mm` nominal travel, enforcing positive spring capture, lateral guidance, and a hard stop before coil bind / yield stress.

---

## 3. Floating-PCB Gasket Architecture & KiCad Footprint Design (`BoardStudio:GasketTab`)

### 3.1 Orthogonal Axis Decomposition (Core Design Rule)

Per Report 2, BoardStudio must stop conflating *what is suspended* with *how it is cushioned* and *how the case closes*. Replace coupled gasket flags with four clean, orthogonal axes:

```rust
// core/crates/model/src/model/enclosure.rs

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GasketCarrier {
    /// Blossom-style: switch plate carries integral perimeter tabs; PCB hangs from switches.
    #[default]
    Plate,
    /// Cherish-75-style: PCB carries Edge.Cuts gasket tabs (`BoardStudio:GasketTab`);
    /// switch plate (if present) floats freely on switches with zero case contact.
    Pcb,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlateMode {
    #[default]
    Plated,
    /// Omits switch plate; validates 5-pin PCB-mount switches & PCB-mount stabilizers.
    Plateless,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum CaseClosureSpec {
    /// Outboard bottom-entry screws into blind upper receivers outside floating envelope.
    Screws {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hardware_id: Option<String>,
    },
    /// Cherish-75-style magnetic closure rails + interlocking step lip.
    Magnets {
        diameter_mm: f64,         // default 3.0 (Cherish-75: Ø3×2 mm)
        depth_mm: f64,            // default 2.1 (2.0 mm magnet + 0.1 mm glue/fit)
        step_height_mm: f64,      // default 3.0 interlocking step
        radial_clearance_mm: f64, // default 0.15
        min_per_half: u32,        // default 4 (Split 42) / 10 (unibody 75%)
    },
    /// Integrated snap-fit clips along perimeter seam.
    Snap {
        clip_width_mm: f64,
        undercut_mm: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GasketCompressionSpec {
    pub free_thickness_mm: f64,      // e.g. 2.0 mm Poron
    pub preload_ratio: f64,          // e.g. 0.15 -> 1.70 mm assembled
    pub downward_travel_mm: f64,     // e.g. 0.25..0.50 mm typing flex
    pub upward_travel_mm: f64,       // e.g. 0.20 mm rebound
    pub tolerance_mm: f64,           // e.g. 0.05 mm pad + shell stack tolerance
    pub max_compression_ratio: f64,  // e.g. 0.50 (Poron bottom-out limit)
    pub lateral_clearance_mm: f64,   // e.g. 0.50 mm XY pocket & wall travel clearance
    pub hard_stop_clearance_mm: f64, // e.g. 0.40 mm residual clearance at hard stop
}
```

And extend `EnclosureArchitecture::Gasket` cleanly (backward-compatible via `#[serde(default)]`):

```rust
EnclosureArchitecture::Gasket {
    style: GasketStyle,
    #[serde(default)]
    carrier: GasketCarrier,
    #[serde(default)]
    plate_mode: PlateMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compression: Option<GasketCompressionSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    closure: Option<CaseClosureSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    two_piece: Option<TwoPieceSpec>,
}
```

Similarly, add a `TrayProfile` (`Recessed` default vs `LowProfile`) and optional `rim_height: Option<f64>` for `EnclosureArchitecture::Tray` while preserving backward-compatible deserialization of legacy unit `Tray`.

---

### 3.2 `GasketTabSpec` & Internal Flex Slots

To support both compact ergonomic split boards (like Split 42) and Cherish-75 leaf-style double-wing PCB ears, define parametric tab profiles and optional internal flex slots:

```rust
// core/crates/model/src/model/enclosure.rs (and mirrored in footprints)

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "profile", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum GasketTabProfile {
    /// Compact rounded rectangular tab (ideal for Split 42 / tight perimeters).
    SimpleRounded {
        width_mm: f64,        // e.g. 12.0..18.0 mm
        protrusion_mm: f64,   // e.g. 3.5..4.0 mm outward from board edge
        tip_radius_mm: f64,   // e.g. 1.0..1.5 mm
        root_fillet_mm: f64,  // e.g. 0.8..1.0 mm stress-relief fillet at board junction
    },
    /// Cherish-75 double-wing leaf ear: central neck with symmetrical left/right wings
    /// separated from the main PCB edge by an open root-relief slot with rounded ends.
    DoubleWing {
        total_width_mm: f64,      // Cherish-75: 57.0 mm (scalable e.g. 28..57 mm)
        neck_width_mm: f64,       // Cherish-75: 11.5 mm central bridge
        protrusion_mm: f64,       // Cherish-75: 4.0 mm total outward projection
        root_relief_mm: f64,      // Cherish-75: 1.0 mm open slot width (R0.5 ends)
        tip_radius_mm: f64,       // Cherish-75: 1.5 mm outer wing corners
        wing_pad_length_mm: f64,  // gasket contact zone on each wing tip
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TabKeepoutPolicy {
    /// Mechanical clearance only (allows routing traces/ground plane onto tab neck if desired).
    MechanicalOnly,
    /// Full electrical + mechanical keepout (emits KiCad rule area / keepout zone blocking
    /// copper, vias, and components across the pad contact & flex neck).
    #[default]
    ElectricalAndMechanical,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlexSlotSpec {
    pub id: String,
    pub start: Vec2,
    pub end: Vec2,
    pub width_mm: f64,      // Cherish-75: 0.762 mm (30 mil), min >= router bit or 0.8 mm JLC default
    pub end_radius_mm: f64, // width_mm / 2.0 semicircular ends
}
```

#### Cherish-75 Double-Wing Tab Geometry (Local Footprint Frame, `+Y` Outward)

```text
                       <---------- total_width (57.0 mm) ---------->
                      R1.5                                       R1.5
                      +---------------------------------------------+  y = +4.0 (protrusion)
                      |  [Poron Contact]           [Poron Contact]  |  wing bar = 3.0 mm
                      +---------------+             +---------------+  y = +1.0
                       <-- R0.5 slot  |    Neck     |  slot R0.5 -->   1.0 mm open root relief
    ==================+===============+  (11.5 mm)  +===============+================== y = 0.0 (PCB edge)
                      :     (root overlap -1.0 mm into main PCB)    :  y = -1.0 (union anchor)
```

---

### 3.3 `BoardStudio:GasketTab` as a First-Class KiCad Footprint & Single-Source Outline Seam

Following the exact `PortInterface` metadata precedent audited in Report 3 ([footprints/src/registry.rs:266](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/footprints/src/registry.rs#L266), [footprints/src/definition.rs:254](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/footprints/src/definition.rs#L254), [core/crates/kernel/src/generators.rs:52](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/kernel/src/generators.rs#L52)):

#### 1. Declarative `MountingTabInterface` Metadata Seam
Add a default-empty `mounting_tabs: Vec<MountingTabInterface>` alongside `port_interfaces` across `footprints` (`CatalogueEntry` + `registry::mounting_tab_interfaces`), `boardstudio_model` (`PartDefinition`), and `core/crates/kernel` (`generators.rs`).

Each `MountingTabInterface` carries:
- `local_id: String` (stable across rotations, mirrors, and edits — e.g. `"wing-left"`, `"wing-right"`, or `"pad-0"`).
- `outward_normal: Vec2` (unit vector in footprint-local coordinates, transformed by part pose & board side).
- `material_polygon: Vec<OutlineSegment>` (line + arc segments defining the tab solid with a `-1.0 mm` root overlap inward into the PCB body so boolean union is numerically watertight).
- `root_relief_cutouts: Vec<Vec<OutlineSegment>>` (for `DoubleWing` tabs: the two `1.0 mm` slots with `R0.5` rounded ends that carve out between the wing underside and the main PCB edge).
- `contact_pads: Vec<GasketContactZone>` (top & bottom Poron/sock contact rectangles in footprint-local XY, transformed cleanly into world coordinates for the Case compiler).
- `keepout_policy: TabKeepoutPolicy` (`MechanicalOnly` vs `ElectricalAndMechanical`).

#### 2. Footprint Generator: `boardstudio/gasket_tab` → KiCad `BoardStudio:GasketTab`
Register a first-class utility/mechanical footprint generator `boardstudio/gasket_tab` (exported as `BoardStudio:GasketTab`):
- **Zero duplicate `Edge.Cuts` invariant:** The footprint itself does **NOT** emit `fp_line`/`fp_arc` on `Edge.Cuts`. Instead:
  - `F.Fab` & `B.Fab`: Gasket pad contact guides (hatched/outlined contact zones + center crosshairs + pad dimensions text).
  - `F.CrtYd` & `B.CrtYd`: Mechanical exclusion zone around the tab + pocket clearance.
  - `zone` (KiCad keepout / rule area) on `F.Cu` & `B.Cu` when `keepout_policy == ElectricalAndMechanical`: `no tracks`, `no vias`, `no copper pour`, `no footprints` over the flex neck and gasket contact pads so solder mask/copper traces never crack under cyclic bending or get crushed by gasket preload.
  - `(attr board_only exclude_from_pos_files exclude_from_bom)` so it stays out of BOM/CPL fabrication outputs while remaining a first-class placeable/rotatable/mirrorable KiCad footprint.

#### 3. Single-Source Outline Composition & Stitched `Edge.Cuts` with Real Arcs
- **Generated / Linked Outlines (`core/crates/kernel/src/outline.rs` & `geometry.rs`):**
  1. Start from the base PCB envelope (`PartEnvelope` — note `boardstudio/gasket_tab` is marked as a tab-provider so it does *not* bloat the rectangular base envelope).
  2. Transform each placed `MountingTabInterface` by its evaluated part pose (position, rotation, mirror/side).
  3. **Union** `material_polygon` (including inward root overlap) into the PCB contour, then **subtract** `root_relief_cutouts` and any authored `FlexSlotSpec` internal slots.
  4. Snap vertices to `0.001 mm` and run topological validation: assert **one single closed outer perimeter per physical half** (e.g., 2 outer loops for Split 42), zero self-intersections, zero zero-length segments, and zero duplicate edges.
  5. **KiCad Export (`core/crates/artifact/src/artifact/kicad/output.rs`):** Emit the unified perimeter once as board-level `Edge.Cuts`. Upgrade `edge_forms` to support **true `gr_arc` primitives** for circular arcs (tab tip radii `R1.5`, root relief `R0.5`, flex slot ends, corner fillets) alongside `gr_line`, guaranteeing clean CNC routing in KiCad/Gerber without faceted chords.
- **Fixed / Imported KiCad Outlines (`core/crates/kicad-source/src/mechanical_extract/board_source.rs`):**
  - When a user imports an externally authored `.kicad_pcb` (e.g. Cherish-75 directly), detect `BoardStudio:GasketTab` footprints (or explicitly tagged tab zones) and **verify** that the accepted `Edge.Cuts` perimeter already encloses the tab contact pad and maintains a continuous connected root (`neck_width >= min_neck`), emitting an actionable diagnostic if a tab floats disconnected or lacks root overlap.
- **Strict PCB-vs-Plate Contour Isolation:**
  - Currently [mechanical.rs:941](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical.rs#L941) derives the switch plate directly from `pcb_contours`.
  - Introduce `base_pcb_contours` (pre-tab body contour, or switch-envelope-derived contour) alongside `pcb_contours` (post-tab, post-flex-slot contour).
  - Under `GasketCarrier::Pcb`, the switch plate derives **strictly from `base_pcb_contours` inset by plate clearance** (or switch envelope + margin) — **PCB gasket tabs NEVER leak onto the switch plate**.

---

### 3.4 How the Case Compiler Consumes Resolved PCB Tabs

When `EnclosureArchitecture::Gasket { carrier: GasketCarrier::Pcb, .. }` compiles:

1. **Resolved Tab Consumption (Zero Duplication):**
   - `CompileContext` receives `resolved_mounting_tabs: Vec<ResolvedMountingTab>` (already transformed to board coordinates, tagged with `region_id` for split halves, `tab_id`, `contact_pads`, `outward_normal`, and `tab_outline`).
   - If the user selects `GasketCarrier::Pcb` without manually placing `BoardStudio:GasketTab` parts, an **auto-propose mode** synthesizes canonical tab placements (e.g., 4 distributed tabs per Split 42 half on opposing long edges, avoiding switches/ports/MCUs) and surfaces them both to the outline composer and gasket compiler so the PCB and Case stay 100% synchronized.
2. **Opposed Recessed Pockets (`cad/core` Bounded-Z Cuts):**
   - Lower shell builds raised support pedestals up to `lower_seat_z = -pcb_thickness - assembled_pad_z` (e.g., `-3.30 mm`), with a `0.5–0.8 mm` retaining rim pocket around each `contact_pad` (`+0.25 mm` XY fit) so Poron strips sit positively registered and cannot creep laterally.
   - Upper shell builds matching downward pedestals terminating at `upper_seat_z = +assembled_pad_z` (e.g., `+1.70 mm`) with matching retaining pockets.
   - Rigid perimeter shell-to-shell hard stops lock the upper/lower parting seam so closure torque compresses the shell seam — **never** over-compressing the Poron pads beyond `preload_ratio`.
3. **Lateral XY Travel Clearance & Bottom-Out Hard Stops:**
   - Inner cavity around the PCB main body and PCB tabs is offset by `lateral_clearance_mm` (`>= 0.50 mm`) outside the full PCB + tab outline.
   - Optional floating switch plate is inset at least `1.00 mm` inside the upper bezel inner wall (`plate_to_bezel_clearance >= 1.00 mm`) so keystrokes and lateral flex can never scrape the bezel.
   - Floor hard-stop bosses (`z_top = -pcb_thickness - downward_travel_mm`) are placed beneath safe, component-free PCB zones (or under tab necks) so extreme impacts bottom out cleanly before hot-swap sockets (`-4.10 mm`) contact the floor (`-4.85 mm`) or Poron compresses past `50%`.
4. **Outboard Closure Rails (Magnets or Screws):**
   - Closure rails expand outward around the perimeter *outside* the swept PCB + tab + `lateral_clearance_mm` envelope (with local ears/lobes where needed so the overall bezel stays sleek).
   - **Magnetic closure (`CaseClosureSpec::Magnets`):** Emits opposing cylindrical blind pockets (`Ø3.1 × 2.1 mm` for Ø3×2 mm N52 magnets, `>= 1.0 mm` outer wall & blind roof) in upper and lower closure rails plus a `3.0 mm` interlocking `StepRabbet` alignment step relieved around tabs and ports.
   - **Screw closure (`CaseClosureSpec::Screws`):** Emits bottom-entry counterbores in the lower rail and blind threaded/heat-set receivers (`>= 1.5 mm` roof) in the upper rail.
5. **USB-C & Daughterboard Clearance:**
   - **Daughterboard present (`attachments.daughterboard`):** Case-fixed lower-shell daughterboard pocket + stationary USB-C cutout; internal routing channel (`>= 2.0 mm` Z clearance) for a 4-pin 0.5 mm FFC / JST-SH cable connecting to the floating PCB.
   - **Board-mounted USB-C (no daughterboard):** Port opening solver sweeps the connector envelope vertically by `[-downward_travel - tol, +upward_travel + tol]`, adds `0.50 mm` radial fit, adds plug overmold relief on the exterior wall face, preserves `corner_radius`, and checks against the *final* combined upper+lower shell Z span.

---

## 4. Phased, Multi-Wave Implementation Plan (Waves A–E)

Designed for BoardStudio's multi-wave worktree workflow: disjoint crate lanes per wave, zero overlapping file edits within a wave, structural anti-bloat gates, and mandatory read-only architectural review before each wave closeout.

### Wave Dependency Graph

```text
Wave A (Core Pipeline Bug Fixes & Single-Source Invariants)
   ├──> Wave B (Framed Tray / Top / Bottom / Integrated / Sandwich + Split 42 Default Upgrade)
   └──> Wave C (BoardStudio:GasketTab Footprint, Outline Composition & Arc Edge.Cuts Export)
            └──> Wave D (Floating-PCB Gasket Compiler, Magnetic Closure, Final Motion & Swept Ports)
                     └──> Wave E (Case Workspace UI, Presets, Section Diagnostics & Full Gate Closeout)
```

---

### Wave A — Foundation Pipeline Fixes & Shared Mechanical Invariants

**Goal:** Eliminate the 6 cross-cutting correctness bugs uncovered in Report 3 before adding new mounting geometry.

| Lane | Crate Ownership & Exact File Touchpoints | Concrete Changes |
|---|---|---|
| **A1: Shared Exact-Shell Lowering & Blind Joints** | `core/crates/mechanical`:<br>- [compilers/two_piece.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/two_piece.rs)<br>- [compilers/sculpting.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/sculpting.rs)<br>- [joints.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/joints.rs)<br>- [compilers/mounts.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/mounts.rs)<br>`cad/core`:<br>- [layered.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/cad/core/src/layered.rs) | - Extract single shared `lower_legacy_features_to_ops()` used by both `two_piece.rs` and `sculpting.rs` so `SupportPrism`, `RoundSeat`, and `ConicalSeat` are never silently dropped (report explicit error on unsupported features).<br>- Upgrade joint lowering to model bounded blind receivers (`entry_z`, `seat_depth`, `min_blind_roof >= 1.5 mm`), head bearing planes, clearance segments, and driver corridors instead of full-height through-bores.<br>- Reject zero-depth Top Mount receivers and Integrated Plate seams above `plate_bottom`. |
| **A2: Plate Export Parity & XY+Z Component Checks** | `core/crates/mechanical`:<br>- [mechanical.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical.rs)<br>- [datums.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/datums.rs)<br>`core/crates/artifact`:<br>- [mechanical_plate.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/artifact/src/artifact/mechanical_plate.rs) | - Store the final clipped/resolved switch-plate contours on `MechanicalAssembly` and make FR4 plate export consume those exact resolved contours (zero CAD vs. fab divergence).<br>- Replace Z-only component-vs-plate interference warning with true **2D XY polygon intersection + Z band overlap** against the resolved plate (accounting for switch/MCU cutouts). |
| **A3: Sandwich Solver & Exploded-View Ownership** | `core/crates/mechanical`:<br>- [compilers/sandwich.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/sandwich.rs)<br>- [gasket.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket.rs)<br>`contracts/rust`:<br>- [case.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/contracts/rust/src/case.rs)<br>`renderer`:<br>- [mechanical.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/renderer/src/mechanical.rs)<br>- [wasm/scene.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/renderer/src/wasm/scene.rs)<br>`web/crates/case`:<br>- [architecture.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/web/crates/case/src/mechanical_settings/architecture.rs) | - Fix Sandwich UI default preset (`3.0 mm` base, `8.1 mm` auto-solved open mid-frame, `1.5 mm` plate, `3.0 mm` open upper bezel).<br>- Validate Sandwich layer elevations against occupied PCB/component Z bands; request PCB drills *only* when a bolt cylinder intersects a PCB region; include `pcb` in stack rows.<br>- Add explicit `ExplosionGroup` (`TopShell`, `UpperGasket`, `Plate`, `Pcb`, `LowerGasket`, `BottomShell`) to `CaseBody` so gasket pads and Sandwich PCB separate cleanly in exploded view. |

**Wave A Acceptance Tests:**
- Unit tests proving blind Top Mount and Tray receivers preserve `>= 1.50 mm` solid roof above/below exterior walls.
- Sandwich default preset test asserting zero Z overlap between solid base and PCB/sockets, plus outboard bolt generating zero spurious PCB drill requests.
- FR4 plate export test asserting exported contour hash matches clipped CAD plate body in Two-Piece/Top/Bottom modes.
- Exploded-view test asserting lower gasket pads move with `LowerGasket`/bottom group and Sandwich PCB has deterministic rank.

---

### Wave B — Framed Mounting Compilers & Split 42 Default Upgrade

**Goal:** Give every classic mounting architecture (Tray, Top, Bottom, Integrated, Sandwich) physically accurate cross-sections with distinct XY contours and upgrade Split 42 off the buggy "plate-on-a-box" default.

| Lane | Crate Ownership & Exact File Touchpoints | Concrete Changes |
|---|---|---|
| **B1: Contour Hierarchy & Recessed Tray Compiler** | `core/crates/model`:<br>- [enclosure.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/model/src/model/enclosure.rs)<br>`core/crates/mechanical`:<br>- [mechanical.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical.rs)<br>- [compilers.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers.rs)<br>- [compilers/tray.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/tray.rs) | - Decouple 5 distinct XY contours: `key_opening`, `plate_contour`, `pcb_contour`, `cavity_contour`, `outer_shell_contour`.<br>- Add `TrayProfile::{Recessed, LowProfile}` (default `Recessed`, rim top `+8.0 mm`). In **both** profiles, plate drops *inside* the cavity with `0.40 mm` clearance and closure joints never drill through the plate.<br>- Partition auto-mount placement **independently per physical PCB region/half**, guaranteeing 3–4 non-collinear floor posts per Split 42 half with matching PCB drills and plate driver-access holes. |
| **B2: Top, Bottom & Integrated Precision Cross-Sections** | `core/crates/mechanical`:<br>- [compilers/two_piece.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/two_piece.rs)<br>- [compilers/mounts.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/mounts.rs) | - **Top Mount:** Discrete plate tabs clamping up against `+5.00` upper pads; auto-extend local blind boss or select valid hardware when `+8.00` bezel leaves `< 5.0 mm` stock; enforce outboard bottom-entry shell closures.<br>- **Bottom Mount:** Wall-connected outboard lower-shell lands at `+3.50`, upper-shell head clearance pockets (`>= 0.40 mm`), and PCB relief (`boss_OD + 2*cl`) only when an inboard boss is explicitly placed.<br>- **Integrated Plate:** Enforce `seam <= +3.50`, full `1.50 mm` switch web, local underside clip/stabilizer relief pockets. |
| **B3: Split 42 Default Upgrade & Assembled-Section Test Harness** | `core/crates/mechanical`:<br>- [edit/changes.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/edit/changes.rs)<br>`web/crates/workspaces`:<br>- [demo_projects.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/web/crates/workspaces/src/demo_projects.rs) | - Upgrade `default_configuration` and Split 42 demo default to the approved framed architecture (see Section 5 recommendation).<br>- Add an **Assembled Cross-Section Verifier** test utility that slices any compiled `CaseAssemblyIR` at key-field, suspension-fastener, shell-closure, and USB/reset planes and asserts bearing contact, blind roof thickness, keycap bezel framing (`bezel_top >= plate_top + 2.5`), per-half retention, and zero unintended body overlaps. |

**Wave B Acceptance Tests:**
- Split 42 regression verifies both left and right halves independently have valid retention, framed keycap bezel (`Z >= +7.5 mm`), plate seated strictly inside the cavity (no lid overhang), and clean USB/TRRS/reset port access.
- Assembled cross-section tests pass for all 5 rigid/clamped styles (Recessed Tray, Low-Profile Tray, Top Mount, Bottom Mount, Integrated Plate, Sandwich).

---

### Wave C — `BoardStudio:GasketTab` Footprint, Outline Composition & Arc `Edge.Cuts` Export

**Goal:** Make PCB gasket tabs a first-class declarative footprint and single-source outline feature that round-trips cleanly to KiCad with real arcs and zero duplicate edges.

| Lane | Crate Ownership & Exact File Touchpoints | Concrete Changes |
|---|---|---|
| **C1: Footprint Generator & `MountingTabInterface`** | `footprints`:<br>- `src/generators/boardstudio/gasket_tab.rs` *(new)*<br>- [src/registry.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/footprints/src/registry.rs)<br>- [src/definition.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/footprints/src/definition.rs)<br>`core/crates/model`:<br>- [enclosure.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/model/src/model/enclosure.rs)<br>- `src/model/parts.rs` | - Implement `boardstudio/gasket_tab` generator (`BoardStudio:GasketTab`) supporting `SimpleRounded` and `DoubleWing` (Cherish-75 defaults: `57 mm` width, `4.0 mm` protrusion, `1.0 mm` root relief with `R0.5`, `11.5 mm` neck, `R1.5` tips).<br>- Emit `F.Fab`/`B.Fab` Poron contact guides, `F.CrtYd`/`B.CrtYd`, and configurable KiCad `zone` keepout rule areas (`ElectricalAndMechanical` default vs `MechanicalOnly`), with **zero** `Edge.Cuts` inside the footprint.<br>- Wire `MountingTabInterface` through catalogue & `PartDefinition` identically to `PortInterface`. |
| **C2: Outline Union, Flex Slots & PCB/Plate Contour Separation** | `core/crates/kernel`:<br>- [src/generators.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/kernel/src/generators.rs)<br>- [src/outline.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/kernel/src/outline.rs)<br>- [src/geometry.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/kernel/src/geometry.rs)<br>- [src/outline_versions.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/kernel/src/outline_versions.rs) | - Exclude `BoardStudio:GasketTab` from inflating `PartEnvelope` base rectangle.<br>- Compose resolved tab `material_polygon` (union with inward root overlap) and `root_relief_cutouts` + authored `FlexSlotSpec` (subtraction) into the accepted PCB outline.<br>- Emit both `base_board_contours` (for switch plate derivation) and `board_contours` (with PCB tabs & flex slots), plus `resolved_mounting_tabs` preserving stable tab IDs across rotation/mirroring. |
| **C3: KiCad Arc `Edge.Cuts` Export & External Import Validation** | `core/crates/artifact`:<br>- [src/artifact/kicad/output.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/artifact/src/artifact/kicad/output.rs)<br>`core/crates/kicad-source`:<br>- [src/preview.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/kicad-source/src/preview.rs)<br>- [src/mechanical_extract/board_source.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/kicad-source/src/mechanical_extract/board_source.rs) | - Upgrade `edge_forms()` to emit real `gr_arc` + `gr_line` primitives on `Edge.Cuts` from stitched arc-preserving contours with `0.001 mm` endpoint continuity and zero duplicate edges.<br>- On external KiCad `.kicad_pcb` import, detect `BoardStudio:GasketTab` placements and validate tab containment & connected root inside accepted `Edge.Cuts`. |

**Wave C Acceptance Tests:**
- **Rotated/Mirrored Tab Round-Trip Fixture** (from Report 3): Place one rotated and one mirrored `BoardStudio:GasketTab` (`DoubleWing` and `SimpleRounded`), run outline composition → KiCad `.kicad_pcb` export → KiCad re-import. Assert: single closed perimeter per half, zero duplicate/overlapping `Edge.Cuts`, valid `gr_arc` endpoints matching within `0.001 mm`, `F.Fab`/`B.Fab` + keepout `zone` present, and `base_board_contours` unaffected by tabs.

---

### Wave D — Floating-PCB Gasket Compiler, Magnetic Closure, Final Motion Check & Swept Ports

**Goal:** Deliver production-grade Cherish-75 (`GasketCarrier::Pcb`) and Blossom (`GasketCarrier::Plate`) gasket mounts, plateless mode, magnetic/screw closure, and real post-finalization motion + USB-C clearance validation.

| Lane | Crate Ownership & Exact File Touchpoints | Concrete Changes |
|---|---|---|
| **D1: `GasketCarrier::{Plate, Pcb}`, `PlateMode`, & `CaseClosureSpec`** | `core/crates/mechanical`:<br>- [compilers/gasket.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/gasket.rs)<br>- [gasket/internal.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket/internal.rs)<br>- [gasket.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket.rs) | - Branch suspension datum & pad seats on `GasketCarrier`:<br>  - `Plate` (Blossom): seats at `+1.80` / `+6.70` around switch-plate tabs.<br>  - `Pcb` (Cherish-75): consumes `resolved_mounting_tabs` (or auto-proposes per half), builds opposed recessed pockets at `-3.30` / `+1.70`, keeps optional switch plate floating with `>= 1.0 mm` bezel clearance, adds floor hard-stop bosses.<br>- Honor full `TwoPieceSpec` (`bezel_top_height`, `bezel_margin`, `parting_seam_z` with preload constraint, `lip`, `blocker`).<br>- Implement `CaseClosureSpec::Magnets` (outboard rails with `Ø3.1 × 2.1 mm` blind magnet pockets + `3.0 mm` interlocking `StepRabbet`).<br>- Implement `PlateMode::Plateless` (omit plate body, validate PCB-mount switch/stabilizer retention).<br>- Upgrade `ORing` to round-cord cross-section with radial interference per half. |
| **D2: Real Post-Finalization Motion Validation** | `core/crates/mechanical`:<br>- [gasket/internal/motion.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/gasket/internal/motion.rs)<br>- [mechanical.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical.rs)<br>- [construction.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/construction.rs) | - Pass the **actual moving PCB body + component envelopes + tabs** (never an empty staging `pcb_reference`) into `motion::validate`.<br>- Move `motion::validate` to run **after** auto-ports, modular attachments, joint lowering, and exterior sculpting.<br>- Check both `+upward_travel` and `-downward_travel` extremes (+ tolerance) against all stationary upper/lower shell geometry, depressed keycaps vs. bezel, pad compression limits (`<= max_compression_ratio`), and floor hard-stop engagement. |
| **D3: Swept USB-C & Daughterboard Routing** | `core/crates/mechanical`:<br>- [ports.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/ports.rs)<br>- [compilers/attachments.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/core/crates/mechanical/src/mechanical/compilers/attachments.rs) | - Evaluate port openings against the **final combined upper+lower shell Z span** (not early plate height).<br>- Sweep board-mounted USB-C openings vertically by `±(travel + tolerance)` + plug overmold envelope, and preserve `corner_radius` in the generated CAD cut.<br>- Add FFC/cable routing clearance channel validation when `attachments.daughterboard` is configured on a floating-PCB gasket build. |

**Wave D Acceptance Tests:**
- **Cherish-75 Floating-PCB Fixture:** Double-wing PCB tabs + 5 internal `0.762 mm` flex slots + `2.0 mm` Poron pads (`15%` preload) + magnetic closure (`Ø3×2 mm` pockets + `3 mm` step) + daughterboard USB-C + both `Plated` and `Plateless` variants. Assert zero collisions across travel extremes, floating plate clearance `>= 1.0 mm`, and stationary USB-C datum.
- **Blossom Plate-Tab Fixture:** Untabbed PCB + 9 perimeter plate tabs + `1.83 mm` Poron strips + 8 outboard M2.5 screws + PCB-mounted swept USB-C opening. Assert swept USB-C clears plug at both motion extremes and PCB never contacts case walls.
- **Deliberate Collision Regression:** Inject an overly tall underside component or undersized USB-C opening on a floating-PCB gasket build and assert `motion::validate` catches and reports the exact PCB/component/port collision.

---

### Wave E — Case Workspace UI, Curated Presets & Final Verification

**Goal:** Expose clean, intuitive mounting architecture controls in the Case workspace using shared `ui-shared` primitives, add one-click reference presets, and pass full repository verification.

| Lane | Crate Ownership & Exact File Touchpoints | Concrete Changes |
|---|---|---|
| **E1: Case Inspector UI & Presets** | `web/crates/case`:<br>- [mechanical_settings/architecture.rs](/home/chris/.t3/worktrees/ts-boardstudio2/review-case-generation--2d9cdd0c3318552b/web/crates/case/src/mechanical_settings/architecture.rs)<br>- `mechanical_settings/gasket.rs`<br>- `mechanical_settings/tray.rs` | - Add Tray profile toggle (`Recessed / High-Profile` vs `Low-Profile / Floating-Key`).<br>- Under Gasket, expose orthogonal selectors: **Carrier** (`PCB Tabs (Floating-PCB)` vs `Plate Tabs`), **Style**, **Plate Mode** (`Plated` vs `Plateless`), **Closure** (`Outboard Screws` vs `Magnets`), and **Compression / Travel** numeric fields.<br>- Add curated quick-presets: *Recessed Tray*, *Top Mount*, *Floating-PCB Gasket (Cherish-style)*, *Plate-Tab Gasket (Blossom-style)*, *Sandwich (Framed)*. |
| **E2: Structural Gates & Full Verification** | Repo-wide verification (main branch merge) | - Run `python3 scripts/check.py` (Rust unit/nextest, clippy with `deny(unwrap_used, expect_used)`, CAD tests, WASM build/size check, theme contrast, browser/preview verification).<br>- Capture and visually inspect assembled cross-sections & exploded views of Split 42 across Tray, Top, Sandwich, Plate-Tab Gasket, and Floating-PCB Gasket in the live preview. |

---

## 5. Recommendation for Default Split 42 Case Style & Open Decisions

### 5.1 Recommended Default for Split 42

| Option | Pros | Trade-offs | Verdict |
|---|---|---|---|
| **Option 1: Recessed / High-Profile Tray (`Z = +8.0 mm` rim, 3–4 posts/half)** | Simplest 1-piece printable case per half; works immediately with zero extra PCB tabs or two-piece hardware; fixes the "plate on a box" look completely by framing the keycaps with a crisp 3 mm bezel and dropping the plate inside the cavity. | Rigid typing feel; requires PCB mounting holes & plate driver access holes. | **Recommended Default for `default_configuration` (general boards)** |
| **Option 2: Floating-PCB Tab Gasket (`GasketCarrier::Pcb`, `SimpleRounded` tabs, `Z = +8.5 mm`, Screws or Magnets)** | Showcases BoardStudio's signature PCB + Case co-design capability (Cherish-75 architecture); zero screws through PCB; soft isolated typing feel; crisp two-piece framed bezel; works plated or plateless. | Adds two-piece shell + Poron pads + PCB tabs (slightly wider perimeter footprint by ~4–6 mm around tab sites) + swept USB-C or daughterboard. | **Recommended Flagship Demo Preset for Split 42 (or Split 42 Default if showcasing flagship co-design)** |
| **Option 3: Top Mount (`Z = +8.0 mm`, Two-Piece)** | Classic custom-keyboard two-piece aesthetic with crisp keycap framing and untabbed PCB; easy to print/CNC without foam sourcing. | Requires plate tabs + 2 fastener sets (plate-to-top + outboard shell closure). | Strong secondary preset |

**Concrete Recommendation:**
- Set **Recessed / High-Profile Tray (`TrayProfile::Recessed`, `+8.0 mm` rim)** as the universal fallback `default_configuration` for arbitrary imported/new boards (guarantees a 1-piece printable, properly framed enclosure without forcing PCB outline modifications).
- Offer **Floating-PCB Tab Gasket** as a first-class one-click preset (and optionally set Split 42's demo project to either **Recessed Tray** for universal simplicity or **Floating-PCB Tab Gasket** to immediately showcase BoardStudio's integrated PCB-tab + two-piece gasket co-design).

### 5.2 Open Decisions for User Approval Before Coding

1. **Split 42 Demo Default:** Should the Split 42 demo open by default as a **Recessed High-Profile Tray** (clean 1-piece framed case, matching generic defaults) or as a **Floating-PCB Tab Gasket** (2-piece framed case with `BoardStudio:GasketTab` tabs pre-placed on each half)?
2. **Default Closure for Floating-PCB Gasket:** Should `GasketCarrier::Pcb` default to **Outboard M2 Screws** (universal, easy to source) or **Magnetic Closure** (Cherish-75 style: `Ø3×2 mm` magnets + `3.0 mm` interlocking step)?
3. **PCB Tab Auto-Placement Behavior:** When a user switches an existing untabbed board to `GasketCarrier::Pcb`, should BoardStudio **auto-place parametric `BoardStudio:GasketTab` instances** (editable/removable like auto-mounts) or require manual placement with a "Generate Recommended Tabs" button?
4. **KiCad `Edge.Cuts` Arc Export Scope:** Should Wave C emit native `gr_arc` primitives for *all* rounded board corners/tabs/flex slots in `.kicad_pcb` export (cleanest for CNC routing), or gate arc export behind tabs/slots first to keep existing KiCad snapshot tests untouched?
5. **Implementation Sequencing:** Confirm whether we should execute **Waves A → B → C → D → E** sequentially (stabilizing all classic styles + Split 42 first, then landing Floating-PCB Gasket), or fast-track **Wave A → C → D** directly to Floating-PCB Gasket before polishing Top/Bottom/Integrated/Sandwich.

---

## 6. Approved User Decisions (Locked In)

1. **Split 42 Demo Default:** **Floating-PCB Tab Gasket** (`GasketCarrier::Pcb`, 2-piece framed case with `BoardStudio:GasketTab` tabs pre-placed on each half). *(Universal fallback `default_configuration` for arbitrary untabbed boards remains Recessed High-Profile Tray `Z = +8.0 mm`.)*
2. **Default Closure for Floating-PCB Gasket:** **Outboard M2 Screws** (`CaseClosureSpec::Screws`), with Magnetic Closure (`CaseClosureSpec::Magnets`, Cherish-75 style) supported as a first-class option.
3. **PCB Tab Auto-Placement:** **Yes** — auto-place editable `BoardStudio:GasketTab` instances when switching a board to `GasketCarrier::Pcb`.
4. **KiCad `Edge.Cuts` Arc Export Scope:** **Yes** — emit native `gr_arc` primitives for all rounded board corners, gasket tabs, and flex slots in `.kicad_pcb` export.
5. **Wave Sequencing:** Execute **Waves A → B → C → D → E** in order.
