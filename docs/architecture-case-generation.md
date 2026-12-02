# Case Generation Pipeline Architecture

This document traces the end-to-end mechanical case generation pipeline from a
saved `ProjectDoc` and board outline through vertical datum solving, battery
placement, keepout collection, validation, enclosure compilation, DFM screening,
and 3D viewport projection.

## End-to-End Flowchart

```mermaid
flowchart TD
    subgraph S0["Stage 0 · Inputs, Profiles & Outlines"]
        DOC["ProjectDoc + Accepted BoardContours (inputs.rs: effective_document_with_contours)"]
        MIRROR{"Flipped physical half instance?"}
        MIR_APPLY["Mirror parts and contours; retain SameBoardLayout pairs on non-flipped docs"]
        FALLBACK["Fallback PartEnvelope contours when no authored outline exists (mechanical.rs)"]
        PROFILES["select_effective_config: resolve switch families and part profiles (stages.rs)"]
        GBO["gasket_board_outline: separate tabbed PCB from base_board_contours (outline_prep.rs)"]
        FRAME["resolve_frame_contours: expand outline by wall_thickness + clearance"]
        VALIDATE["validate_base_inputs: dimensions, polygons, mounts, foam, gasket travel, stabilizers"]

        DOC --> MIRROR
        MIRROR -- Yes --> MIR_APPLY --> FALLBACK
        MIRROR -- No --> FALLBACK
        FALLBACK --> PROFILES --> GBO --> FRAME --> VALIDATE
    end

    subgraph S1["Stage 1 · Keepouts, Battery, Datums & Mount Seeding"]
        KEEPOUTS["build_keepouts (keepouts.rs): KeepoutMap + collect_part_geometry (part_geometry.rs)"]
        PARTS["Per-part keepouts: SwitchCutout, SwitchHousing, HotswapSocket (-2.0 mm), SwitchPin (-2.5 mm), component volumes (clearance.rs), modules & auto ports"]
        BEZEL["run_bezel_probe (stages.rs): speculative bezel expansion for automatic closures"]
        AUTOBAT["apply_automatic_battery (stages.rs): wireless placement::battery (Pass 1 flush, Pass 2 below switches)"]
        BATVAL["resolve_battery_space (part_geometry.rs): size, outline & cable containment, mount overlap, bottom-foam cutout; publish assembly.battery"]
        BATCEIL["KeepoutMap::battery_ceiling_z (keepouts.rs): pcb_bottom if clear of switches, else lowest overlapping socket/pin - clearance"]
        DATUMS["EnclosureDatums::solve_with_occupied_and_battery_top (datums.rs): pcb_top = 0.0, battery_z, floor_z, bottom_z, seam & travel; refresh BatteryAndCable Z"]
        SEED["seed_closure_and_suspension_mounts (stages.rs): closures_with_cache, tray_suspension_mounts & unsaved_pcb_holes"]
        COMPCHK["check_component_clearances_and_pcb: component vs floor_z & battery Z band; suspension bosses & foam contours"]

        VALIDATE --> KEEPOUTS --> PARTS --> BEZEL --> AUTOBAT --> BATVAL --> BATCEIL --> DATUMS --> SEED --> COMPCHK
    end

    subgraph S2["Stage 2 · Architecture Compilation & Attachments"]
        CTX["CompileContext: datums, contours, keepouts, openings, prior_blocked"]
        SELECT{"select_compiler (compilers.rs)"}
        TRAY["TrayCompiler (compilers/tray.rs): monolithic tub or sheet + spacers"]
        RIGID["RigidCompiler (compilers/rigid.rs): integrated or rigid frame + bosses"]
        GASKET["GasketCompiler (compilers/gasket.rs): envelope, screws, tabs/pockets, hard-stops, pads/O-ring, lip ops"]
        TWOPIECE["TwoPiece / TopMount / BottomMount / IntegratedPlate (two_piece.rs, mounts.rs)"]
        SANDWICH["SandwichCompiler (compilers/sandwich.rs): stacked layers + occupied-band check"]
        ATTACH["compile_attachments (compilers/attachments.rs): weights, badges, side panels, port inserts"]

        COMPCHK --> CTX --> SELECT
        SELECT --> TRAY --> ATTACH
        SELECT --> RIGID --> ATTACH
        SELECT --> GASKET --> ATTACH
        SELECT --> TWOPIECE --> ATTACH
        SELECT --> SANDWICH --> ATTACH
    end

    subgraph S3["Stage 3 · Joints, Ports, Modules, Lowering & Sculpting"]
        JOINTS["compile_joints & apply_compiled_joints (joints.rs): bores, seats, bosses & PCB drills"]
        BLOCKED{"generation_blocked?"}
        PORTS["ports::fit_openings, apply_extra_ports (ports.rs) & top_windows::apply"]
        MODCASE["attach_module_case_geometry: module supports & access cuts"]
        LOWER["lower_pending_exact_shells (two_piece.rs): exact BodyOp lowering"]
        SCULPT["compile_sculpting (compilers/sculpting.rs): typing wedge, chamfers, cross-bores"]

        ATTACH --> JOINTS --> BLOCKED
        BLOCKED -- No --> PORTS --> MODCASE
        BLOCKED -- Yes --> MODCASE
        MODCASE --> LOWER --> SCULPT
    end

    subgraph S45["Stage 4 & 5 · Preparation, DFM, Descriptors & 3D Projection"]
        PREP["case::prepare (construction.rs: finalize_assembly): PreparedCaseAssemblyIR regions & cavities"]
        DFM["validate_gasket_motion + dfm::check_with_fixes (dfm.rs) + modules::case_findings + mechanical_checks"]
        DESC["part_descriptors + reconcile_pcb_requirements + finalize_plate"]
        SCENE["project_case (ui-shared/viewport_3d/host/scene.rs): bodies, mechanicalStack & battery + BodyPatch::plan"]
        RENDER["WebGL Renderer (renderer/src/wasm/scene.rs): Case bodies + 4-part battery model (pouch, seal, cable, JST plug)"]

        SCULPT --> PREP --> DFM --> DESC --> SCENE --> RENDER
    end
```

## Stage Details & Key Invariants

### 1. Effective Inputs & Mirrored Halves (`inputs.rs`, `outline_prep.rs`)
- Every Case read and edit goes through `effective_inputs_inner` /
  `effective_document_with_contours` (`core/crates/mechanical/src/mechanical/inputs.rs`).
- Flipped physical split halves reflect part poses (`x = -x`, `rotation = -rotation`,
  side swap) and contours before resolution.
- Non-flipped documents preserve `SameBoardLayout` mirror pairs across both
  `effective_document_with_contours` and `placed_battery` so `gasket_board_outline`
  keeps the split axis and never bridges separate halves into a single contour.
- On tabbed PCBs (`BoardStudio:GasketTab` or flex slots), `gasket_board_outline`
  (`core/crates/mechanical/src/mechanical/outline_prep.rs`) returns both the full
  tabbed `board_contours` and the pre-tab `base_board_contours`.

### 2. Keepouts & Under-PCB Component Occupancy (`keepouts.rs`, `part_geometry.rs`, `clearance.rs`)
- `KeepoutMap` stores Z-ranged 2D polygons and circles in board space (`pcb_top = 0.0`):
  - `SwitchCutout` / `SwitchHousing` in the plate/PCB span.
  - `HotswapSocket` (`pcb_bottom - 2.0 .. pcb_bottom`) and `SwitchPin`
    (`pcb_bottom - 2.5 .. pcb_bottom`) for shallow underside switch protrusions.
  - `ComponentBody` / `ModuleVolume` for explicit or synthesized part volumes
    (`clearance.rs` / `part_stack.rs`, e.g., backside MCU at `4.8 mm`).
  - `Stabilizer`, `ExistingHardware` (mounts/bosses/supports), `PortAccessCorridor`,
    `KeycapEnvelope`, and `BatteryAndCable`.

### 3. Battery Placement & Automatic Case Height Adjustment (`placement.rs`, `datums.rs`, `edit/changes/construction.rs`)
- **Two-tier placement (`placement::battery_fit`)**:
  1. **Pass 1 (Flush under PCB)**: Searches outward from `near` (or outline center)
     in both 0° and 90° orientations with `z ∈ [pcb_bottom - height, pcb_bottom]`,
     avoiding every underside keepout including switch sockets and pins. Thin
     cells that fit in clear bays (such as under a controller) keep the case as
     shallow as possible.
  2. **Pass 2 (Below switch underside)**: If no flush pocket fits (common for
     wider cells such as `363035`, `503040`, or `303450`–`603450` on populated
     hotswap or soldered matrices), the search computes each candidate's ceiling
     via `KeepoutMap::battery_ceiling_z` (`lowest_overlapping_switch_underside_z - clearance`)
     and places the cell in `[top - height, top]`. Mounts, stabilizers, ports,
     modules, and taller backside components are still strictly avoided.
  3. On tabbed PCBs (`base.is_some()`), placement reserves an extra
     `ROOT_OVERLAP` margin (`clearance + 0.65 mm`) inside `base_board_contours`
     so the battery keepout never collides with gasket tab pockets.
- **Datum solving (`datums.rs`)**:
  - `pcb_top = 0.0`, `pcb_bottom = -pcb_thickness`.
  - When a battery is configured, `battery_z = battery_top_z.min(pcb_bottom) - battery_height`.
  - `nominal_floor` and `occupied_bottom` take the minimum of component floors,
    `bottom_foam_z`, and `battery_z`, automatically dropping `floor_z` and
    `bottom_z` across Tray, Rigid, Gasket (including downward travel + tolerance
    and closure screw selection), and Two-Piece architectures.
  - Disabling the battery (`SetBatteryEnabled(false)`) clears both `battery` and
    `battery_height = 0.0`, restoring the shallower floor.
- **Validation (`part_geometry.rs`, `mechanical.rs`)**:
  - `resolve_battery_space` checks positive finite dimensions, outline
    containment (`battery-containment`), cable exit (`battery-exit-containment`),
    convex cell+cable access envelope (`battery-cable-containment`), and mount
    overlaps (`battery-mount:*`), and excludes the access envelope from
    `bottom-foam`.
  - `check_component_clearances_and_pcb` checks explicit/synthesized
    `component_volumes` against the battery's actual Z band
    `[battery_z, battery_z + battery_height]`, catching collisions with backside
    components such as a backside MCU (`component-battery:*`).

### 4. Enclosure Compilation, DFM Guard & 3D Viewport Projection (`compilers/*`, `construction.rs`, `dfm.rs`, `scene.rs`)
- `select_compiler` dispatches to the active `ArchitectureCompiler`.
- `build_base_enclosure` suppresses raw `auto_openings` when `ctx.prior_blocked`
  is already true (since Stage 2 gasket shell expansion and Stage 3
  `ports::fit_openings` are skipped on blocked assemblies), preventing spurious
  cascade `dfm:web:bottom` errors on placeholder walls.
- Stage 4 (`construction::finalize_assembly`) runs `case::prepare`, gasket
  motion checks, `dfm::check_with_fixes` (wall, floor, remaining web, pocket
  floor, tool radius, hardware rules), and builds `part_descriptors` and
  `pcb_mount_requirements`.
- `MechanicalAssembly.battery` carries the resolved battery in the assembly's
  coordinate frame. `project_case` (`web/crates/ui-shared/src/viewport_3d/host/scene.rs`)
  serializes `"battery"` and `"mechanicalStack"` into the renderer scene packet,
  marks `"battery"` as an available layer, and pins `scene.mechanical` in
  `WarmSceneKey`. `BodyPatch::plan` (`web/crates/host/src/renderer_host/body_patch.rs`)
  forces a full `setScene` whenever `"battery"` or the `"battery"` stack layer's
  Z/thickness changes, and `renderer/src/wasm/scene.rs` renders the 4-part LiPo
  pouch, seal strip, cable lead, and JST connector at the resolved stack Z.
