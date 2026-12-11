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
        AUTOBAT["apply_automatic_battery (stages.rs): wireless placement::battery (Pass 1 flush, Pass 2 below switches; candidate_battery_angles & wedge scoring)"]
        BATVAL["resolve_battery_space (part_geometry.rs): size, yaw-rotated envelope/keepout containment, mount overlap, bottom-foam cutout; publish assembly.battery"]
        BATCEIL["KeepoutMap::battery_ceiling_z (keepouts.rs): pcb_bottom if clear of switches, else lowest overlapping socket/pin - clearance"]
        DATUMS["EnclosureDatums::solve_with_occupied_and_battery (datums.rs): pcb_top = 0.0, battery_z, wedge_gain_mm recess, floor_z, bottom_z, seam & travel; refresh BatteryAndCable Z"]
        SEED["seed_closure_and_suspension_mounts (stages.rs): closures_with_cache, tray_suspension_mounts & unsaved_pcb_holes"]
        COMPCHK["check_component_clearances_and_pcb_with_gasket: component vs floor_z & gasket-aware battery Z band; suspension bosses & foam contours"]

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
        SCULPT["compile_sculpting (compilers/sculpting.rs): typing wedge, recessed BatteryPocket, chamfers, cross-bores"]

        ATTACH --> JOINTS --> BLOCKED
        BLOCKED -- No --> PORTS --> MODCASE
        BLOCKED -- Yes --> MODCASE
        MODCASE --> LOWER --> SCULPT
    end

    subgraph S45["Stage 4 & 5 · Preparation, DFM, Descriptors & 3D Projection"]
        PREP["case::prepare (construction.rs: finalize_assembly): PreparedCaseAssemblyIR regions & cavities"]
        DFM["validate_gasket_motion + dfm::check_with_fixes (dfm.rs) + modules::case_findings + mechanical_checks"]
        DESC["part_descriptors + reconcile_pcb_requirements + finalize_plate"]
        SCENE["project_case (ui-shared/viewport_3d/host/scene/case_projection.rs): bodies, mechanicalStack & battery (angleDeg) + BodyPatch::plan"]
        RENDER["WebGL Renderer (renderer/src/wasm/scene.rs): Case bodies + yaw-rotated 4-part battery model (pouch, seal, cable, JST plug)"]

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
- `mirrored-half` (`core/crates/mirrored-half/src/reflect.rs`) reflects `MechanicalBattery`
  coordinates (`at`, `cable_exit`) and yaw (`pair::forward_angle` followed by
  `normalize_battery_angle_deg`), carrying `recess_in_wedge` unchanged.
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

### 3. Battery Placement, Yaw Rotation & Typing-Wedge Tilt Accounting (`placement.rs`, `tilt.rs`, `datums.rs`, `sculpting/wedge.rs`)
- **Yaw representation & single-home geometry (`model/mechanical.rs`, `part_geometry.rs`)**:
  - `MechanicalBattery` stores optional `angle_deg` (`0.0` omitted in v9 JSON) and
    `recess_in_wedge` (`true` omitted in v9 JSON), normalized into `(-180°, 180°]`
    by `normalize_battery_angle_deg`. Non-finite yaws are rejected with
    `mechanical:battery-angle`.
  - `part_geometry.rs` owns `battery_local_frame`, `rotated_battery_exit`,
    `battery_edge_exits`, `battery_envelope`, `battery_access_envelope`,
    `battery_keepout`, and `resized_battery_exit` (keeping exact fast-paths at
    `angle_deg == 0.0`).
- **Two-tier & yaw/wedge-aware placement (`placement::battery_fit`)**:
  1. **Candidate yaws (`candidate_battery_angles`)**: Searches axis-aligned `0°`
     (or `preferred_angle_deg` first on preset refits), dominant non-axis-aligned
     outline edge angles (edges `>= 0.6 * min(size.x, size.y)`, folded modulo `90°`
     into `(-45°, 45°]`, binned by `2.5°` weighted by edge length), and `45°`
     when fewer than 4 outline angles exist (capped at 6 unique angles).
  2. **Pass 1 (Flush under PCB) & Pass 2 (Below switch underside)**: Pass 1
     searches clear bays at `pcb_bottom`; Pass 2 computes `KeepoutMap::battery_ceiling_z`
     (`lowest_overlapping_switch_underside_z - clearance`). On flat `0°` boards,
     Pass 1 returns immediately; when `SlopedUnderside::supports_wedge_recess` is
     true, candidates are scored by `(top - size.z) + wedge_gain_for_polygon(...)`
     so rear wedge locations with greater height reclamation beat equal-height
     front spots.
  3. On tabbed PCBs (`base.is_some()`), placement reserves an extra
     `ROOT_OVERLAP` margin (`clearance + 0.65 mm`) inside `base_board_contours`
     so the battery keepout never collides with gasket tab pockets.
- **Wedge-aware datum solving (`tilt.rs`, `datums.rs`, `resolve.rs`, `gasket/internal/envelope.rs`)**:
  - `pcb_top = 0.0`, `pcb_bottom = -pcb_thickness`.
  - `SlopedUnderside` (`tilt.rs`) models the angled underside plane `(origin, normal, tan, cos)`
    for wedge gain estimation, front-chin clamping, and perpendicular floor checks.
  - When `recess_in_wedge` is true and `SlopedUnderside::supports_wedge_recess`
    holds (solid bottom architectures with `typing_angle_deg > 0`), `resolve_battery_and_datums`
    computes `wedge_gain_mm` and calls `EnclosureDatums::solve_with_occupied_and_battery`:
    `battery_z` drops below `pcb_bottom` (reserving `battery_gasket_clearance = travel + tolerance`
    once on gasket enclosures), while `floor_z` drops only by the excess beyond
    `wedge_gain_mm` (`battery_recessed = true` when `battery_z < floor_z`). Unsupported
    bottoms (`CutSheet`, `PcbFr4`, `Sandwich`) emit `mechanical:battery-wedge-recess-unsupported`
    (`Info`) when the battery deepens `floor_z`.
  - `gasket/internal/envelope.rs` excludes `"battery"` from `occupied_bottom` when
    recessed beneath `nominal_floor` so gasket travel is not subtracted twice.
  - Disabling the battery (`SetBatteryEnabled(false)`) clears both `battery` and
    `battery_height = 0.0`, restoring the shallower floor.
- **Validation & Sculpting Wedge Pocket (`part_geometry.rs`, `resolver.rs`, `sculpting/wedge.rs`)**:
  - `resolve_battery_space` checks positive finite dimensions, outline
    containment (`battery-containment`), cable exit (`battery-exit-containment`),
    convex cell+cable access envelope (`battery-cable-containment`), and mount
    overlaps (`battery-mount:*`), and excludes the access envelope from
    `bottom-foam`.
  - `check_component_clearances_and_pcb_with_gasket` checks explicit/synthesized
    `component_volumes` against `(volume.z - battery_gasket_clearance) < battery_top.min(pcb_bottom)`
    and `volume.z + volume.height > battery_z`, catching dynamic gasket-travel
    collisions (`component-battery:*`).
  - `apply_typing_wedge` cuts a flat-bottomed `BodyOp::SubtractPrism` (`FeatureSemantic::BatteryPocket`)
    from `battery_z` to `floor_top` (expanded & arc-filleted via `cavity_corner_radius` /
    `cavity_clearance` / `fillet_profile_with_arcs` under strict CNC profiles) **strictly
    before** pushing `BodyOp::ClipPlane` (`FeatureSemantic::TypingWedge`), while excluding
    `BatteryPocket` from the rear `stock_min` extension loop. Tight `front_chin_height_mm`
    overrides clamp against `min_pocket_floor` (`mechanical:battery-tilt-clearance` Warning;
    unresolvable breaches emit `mechanical:battery-tilt-clearance` Error and skip the pocket).
    Overlapping recessed weights emit `mechanical:battery-weight-overlap` (`Warning`).

### 4. Enclosure Compilation, DFM Guard, Case UI & 3D Projection (`compilers/*`, `construction.rs`, `dfm.rs`, `case/*`, `scene.rs`)
- `select_compiler` dispatches to the active `ArchitectureCompiler`.
- `build_base_enclosure` suppresses raw `auto_openings` when `ctx.prior_blocked`
  is already true (since Stage 2 gasket shell expansion and Stage 3
  `ports::fit_openings` are skipped on blocked assemblies), preventing spurious
  cascade `dfm:web:bottom` errors on placeholder walls.
- Stage 4 (`construction::finalize_assembly`) runs `case::prepare` (including
  `BatteryPocket` openings surfaced by `BodyDetails::read_lowered_ops`), gasket
  motion checks, `dfm::check_with_fixes` (evaluating `BatteryPocket` floor thickness
  perpendicular to any `TypingWedge` `ClipPlane` via `SlopedUnderside::perpendicular_thickness`),
  and builds `part_descriptors` and `pcb_mount_requirements`.
- `MechanicalAssembly.battery` carries the resolved battery in the assembly's
  coordinate frame. `project_case_half` (`web/crates/ui-shared/src/viewport_3d/host/scene/case_projection.rs`)
  serializes `"battery"` (including `"angleDeg"`) and `"mechanicalStack"` into the
  renderer scene packet, marks `"battery"` as an available layer, and pins
  `scene.mechanical` in `WarmSceneKey`. `BodyPatch::plan` (`web/crates/host/src/renderer_host/body_patch.rs`)
  forces a full `setScene` whenever `"battery"` (including `angleDeg`) or the
  `"battery"` stack layer's Z/thickness changes, and `renderer/src/wasm/scene.rs`
  renders the yaw-rotated 4-part LiPo pouch, seal strip, cable lead, and JST
  connector at the resolved stack Z.
- In `web/crates/case`, `BatteryBody` (`mechanical_settings/sections.rs`) exposes
  `MechanicalDimension::BatteryAngle` (`"°"`) and the conditional `"Recess into typing wedge"`
  toggle (`SetBatteryRecessInWedge`); `case_handles.rs` projects the yaw-aligned
  cell bar and `case-battery-rotate` handle; `case_gesture_math.rs` &
  `case_viewport/gesture.rs` validate moves/rotations via `geometry2d::{overlaps, polygon_within_contours}`
  with `1°` / `±1.5°` magnetic snapping and commit `SetBatteryPlacement { at, cable_exit, angle_deg }`.
