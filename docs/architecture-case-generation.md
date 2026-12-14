# Case Generation Pipeline Architecture

This document traces the end-to-end mechanical case generation pipeline from a
saved `ProjectDoc` and board outline through vertical datum solving, battery
placement, keepout collection, validation, enclosure compilation, DFM screening,
and 3D viewport projection. Construction is `EnclosureArchitecture`-only with
format v10 ([ADR-0043](adr/0043-enclosure-architecture-only-and-format-v10.md))
and a single `BodyOp`-only Case IR ([ADR-0044](adr/0044-single-bodyop-case-ir.md)):
the unified `ShellBuilder` (`core/crates/mechanical-base/src/mechanical/shell_builder.rs`)
emits arc-preserving `BodyOp`s; `CaseBody` carries no redundant
`wall_height`/`wall_thickness` metadata (stock/wall spans derive directly from
`BodyOp::Extrude`); `PreparedCaseIR::regions` is populated only for authored
`pcb_source` bodies while all compiled shells pass geometry via `BodyOp`s and
read features via `BodyDetails::new`. Live interaction uses a 2-tier meshing
pipeline: `LivePlacementContext`
(`core/crates/model/src/model/mechanical.rs`), `MechanicalPreviewPatch`
(`core/crates/mechanical-compilers/src/preview.rs`), Tier 1 fast
`boardstudio-body-preview` (`mesh_body` in `core/crates/body-preview/`, invoked
by `preview_case_bodies_packet` in `web/crates/worker-host/src/accepted_mechanical.rs`)
in `mechanical-worker` for instant interactive slider/drag preview, and Tier 2
exact B-rep construction and STEP/STL export in `cad-worker` (`cad/core/` +
`cad/wasm/`).

## End-to-End Flowchart

```mermaid
flowchart TD
    subgraph S0["Stage 0 · Inputs, Profiles & Outlines"]
        DOC["ProjectDoc + Accepted BoardContours (mechanical-base inputs.rs: effective_document_with_contours)"]
        ARCH["EnclosureArchitecture-only construction authority; format v10 (ADR-0043)"]
        MIRROR{"Flipped physical half instance?"}
        MIR_APPLY["Mirror parts and contours; retain SameBoardLayout pairs on non-flipped docs"]
        FALLBACK["Fallback PartEnvelope contours when no authored outline exists (mechanical-base)"]
        PROFILES["select_effective_config: resolve switch families and part profiles (mechanical-compilers stages.rs)"]
        GBO["gasket_board_outline: separate tabbed PCB from base_board_contours (mechanical-base outline_prep.rs)"]
        FRAME["resolve_frame_contours: expand outline by wall thickness + clearance (mechanical-base)"]
        VALIDATE["validate_base_inputs: dimensions, polygons, mounts, foam, gasket travel, stabilizers (mechanical-base resolver.rs)"]

        DOC --> ARCH --> MIRROR
        MIRROR -- Yes --> MIR_APPLY --> FALLBACK
        MIRROR -- No --> FALLBACK
        FALLBACK --> PROFILES --> GBO --> FRAME --> VALIDATE
    end

    subgraph S1["Stage 1 · Keepouts, Battery, Datums & Mount Seeding"]
        KEEPOUTS["build_keepouts (mechanical-base outline_prep.rs): KeepoutMap (keepouts.rs) + collect_part_geometry (part_geometry.rs)"]
        PARTS["Per-part keepouts: SwitchCutout, SwitchHousing, HotswapSocket (-2.0 mm), SwitchPin (-2.5 mm), component volumes (mechanical-base clearance.rs), modules (core/crates/modules occupancy.rs) & auto ports"]
        BEZEL["run_bezel_probe (mechanical-compilers stages.rs): speculative bezel expansion for automatic closures"]
        AUTOBAT["apply_automatic_battery (mechanical-compilers stages.rs): wireless placement::battery (Pass 1 flush, Pass 2 below switches; candidate_battery_angles & compound tilt/sloped-bay scoring)"]
        BATVAL["resolve_battery_space (mechanical-base part_geometry.rs): size, yaw-rotated envelope/keepout containment, mount overlap, bottom-foam cutout; publish assembly.battery"]
        BATCEIL["KeepoutMap::battery_ceiling_z (mechanical-base keepouts.rs): pcb_bottom if clear of switches, else lowest overlapping socket/pin - clearance"]
        DATUMS["EnclosureDatums::solve (mechanical-base datums.rs) taking DatumSolveInput: pcb_top = 0.0, battery_z, wedge_gain_mm recess, battery_sloped, floor_z, bottom_z, seam & travel; refresh BatteryAndCable Z"]
        SEED["seed_closure_and_suspension_mounts (mechanical-compilers stages.rs): closures_with_cache, tray_suspension_mounts & unsaved_pcb_holes"]
        COMPCHK["check_component_clearances_and_pcb_with_gasket: component vs floor_z & gasket-aware battery Z band; suspension bosses & foam contours"]

        VALIDATE --> KEEPOUTS --> PARTS --> BEZEL --> AUTOBAT --> BATVAL --> BATCEIL --> DATUMS --> SEED --> COMPCHK
    end

    subgraph S2["Stage 2 · Architecture Compilation & Attachments"]
        CTX["CompileContext: datums, contours, keepouts, openings, prior_blocked (mechanical-compilers resolve.rs)"]
        SELECT{"select_compiler (mechanical-compilers compilers.rs)"}
        TRAY["TrayCompiler (mechanical-compilers compilers/tray.rs): monolithic tub or sheet + spacers"]
        RIGID["RigidCompiler (mechanical-compilers compilers/rigid.rs): integrated or rigid frame + bosses"]
        GASKET["GasketCompiler (mechanical-compilers compilers/gasket.rs + gasket/): envelope, screws, tabs/pockets, hard-stops, pads/O-ring, lip ops"]
        TWOPIECE["TwoPiece / TopMount / BottomMount / IntegratedPlate (mechanical-compilers two_piece.rs, mounts.rs)"]
        SANDWICH["SandwichCompiler (mechanical-compilers compilers/sandwich.rs): stacked layers + occupied-band check"]
        ATTACH["compile_attachments (mechanical-compilers compilers/attachments.rs): weights, badges, side panels, port inserts"]
        SHELL["Unified ShellBuilder (mechanical-base shell_builder.rs): arc-preserving BodyOp emission"]

        COMPCHK --> CTX --> SELECT
        SELECT --> TRAY --> SHELL --> ATTACH
        SELECT --> RIGID --> SHELL
        SELECT --> GASKET --> SHELL
        SELECT --> TWOPIECE --> SHELL
        SELECT --> SANDWICH --> SHELL
    end

    subgraph S3["Stage 3 · Joints, Ports, Modules & Sculpting"]
        JOINTS["compile_joints & apply_compiled_joints (mechanical-base joints.rs): bores, seats, bosses & PCB drills"]
        BLOCKED{"generation_blocked?"}
        PORTS["ports::fit_openings, apply_extra_ports (mechanical-base ports.rs) & top_windows::apply (mechanical-compilers)"]
        MODCASE["attach_case_supports (boardstudio-core-modules occupancy.rs): module supports & access cuts"]
        SCULPT["compile_sculpting (mechanical-compilers sculpting.rs): typing/tenting wedge, horizontal/flat-floor SubtractPrism or SubtractSlopedPocket BatteryPocket, battery_pose, chamfers, cross-bores"]

        ATTACH --> JOINTS --> BLOCKED
        BLOCKED -- No --> PORTS --> MODCASE
        BLOCKED -- Yes --> MODCASE
        MODCASE --> SCULPT
    end

    subgraph S45["Stage 4 & 5 · Preparation, DFM, Descriptors & 3D Projection"]
        PREP["case::prepare (mechanical-compilers construction.rs: finalize_assembly): BodyOp-only Case IR (ADR-0044); PreparedCaseIR regions only for pcb_source; CaseBody carries no wall_height/wall_thickness — stock/wall spans derive from BodyOp::Extrude"]
        PREVIEW["MechanicalPreviewPatch (mechanical-compilers preview.rs) + LivePlacementContext (model mechanical.rs)"]
        DFM["post_prepare_validate (compilers/gasket.rs) + dfm::check_with_fixes (mechanical-base dfm.rs) + modules::case_findings (boardstudio-core-modules) + mechanical_checks"]
        DESC["part_descriptors + reconcile_pcb_requirements + finalize_plate"]
        SCENE["project_case (ui-shared/viewport_3d/host/scene/case_projection.rs): bodies, mechanicalStack & battery (angleDeg, optional pose) + BodyPatch::plan"]
        TIER1["Tier 1 fast meshing (body-preview mesh_body) via worker-host preview_case_bodies_packet in mechanical-worker"]
        TIER2["Tier 2 exact B-rep in cad-worker (cad/core + cad/wasm): construction & STEP/STL export"]
        RENDER["WebGL Renderer (renderer/src/wasm/scene.rs): Case bodies + posed/yaw-rotated 4-part battery model (pouch, seal, cable, JST plug)"]

        SCULPT --> PREP --> PREVIEW --> DFM --> DESC --> SCENE --> TIER1 --> TIER2 --> RENDER
    end
```

## Stage Details & Key Invariants

### 1. Effective Inputs & Mirrored Halves (`mechanical-base inputs.rs`, `outline_prep.rs`)
- Every Case read and edit goes through `effective_inputs_inner` /
  `effective_document_with_contours` (`core/crates/mechanical-base/src/mechanical/inputs.rs`).
- Flipped physical split halves reflect part poses (`x = -x`, `rotation = -rotation`,
  side swap) and contours before resolution.
- Non-flipped documents preserve `SameBoardLayout` mirror pairs across both
  `effective_document_with_contours` and `placed_battery` so `gasket_board_outline`
  keeps the split axis and never bridges separate halves into a single contour.
- `mirrored-half` (`core/crates/mirrored-half/src/reflect.rs`) reflects `MechanicalBattery`
  coordinates (`at`, `cable_exit`) and yaw (`pair::forward_angle` followed by
  `normalize_battery_angle_deg`), carrying `recess_in_wedge` and `follow_underside`
  unchanged, while negating `ExteriorProfileSpec::tenting_angle_deg` (`+0.0` at zero).
- On tabbed PCBs (`BoardStudio:GasketTab` or flex slots), `gasket_board_outline`
  (`core/crates/mechanical-base/src/mechanical/outline_prep.rs`) returns both the full
  tabbed `board_contours` and the pre-tab `base_board_contours`.

### 2. Keepouts & Under-PCB Component Occupancy (`mechanical-base keepouts.rs`, `part_geometry.rs`, `clearance.rs` / `part_stack.rs`, `modules occupancy.rs` / `electronics`)
- `KeepoutMap` stores Z-ranged 2D polygons and circles in board space (`pcb_top = 0.0`):
  - `SwitchCutout` / `SwitchHousing` in the plate/PCB span.
  - `HotswapSocket` (`pcb_bottom - 2.0 .. pcb_bottom`) and `SwitchPin`
    (`pcb_bottom - 2.5 .. pcb_bottom`) for shallow underside switch protrusions.
  - `ComponentBody` / `ModuleVolume` for explicit or synthesized part volumes
    (`clearance.rs` / `part_stack.rs`, e.g., backside MCU at `4.8 mm`).
    Mounted modules use `boardstudio-core-modules`
    (`core/crates/modules/src/modules/occupancy.rs`, `placement.rs`, `preview.rs`,
    `host_connector.rs`), and electrical nets/pins/peripherals use
    `boardstudio-core-electronics` (`core/crates/electronics/`).
  - `Stabilizer`, `ExistingHardware` (mounts/bosses/supports), `PortAccessCorridor`,
    `KeycapEnvelope`, and `BatteryAndCable`.
  - **Typed obstacle purpose classification (`model/mechanical.rs`, `part_geometry.rs`, `keepouts.rs`, `battery_fit.rs`)**:
    Every `Keepout` and `LiveKeepout` carries `purpose: ObstaclePurpose`
    (`Stackable`, default `Protected`, or `Unknown(UnknownObstacleReason::{MissingGeometry, AmbiguousPurpose, UnverifiedAccess})`):
    - `HotswapSocket` and `SwitchPin` default to `Stackable`.
    - `ComponentBody` with missing 3D height (`courtyard_only`) maps to
      `Unknown(MissingGeometry)`; known envelopes classify via
      `classify_component_body_purpose`: `Connector`/`Encoder`/`Utility`,
      `input_profile`, and physical bottom-facing `TopInterface` entries
      (`(Front, TopInterfaceFace::Bottom) | (Back, TopInterfaceFace::Top)`,
      which also register protected `PortAccessCorridor` keepouts) stay
      `Protected`; explicit `MechanicalPartProfile::underside_purpose` overrides
      when not already protected; unported `Passive` parts without access interfaces
      map to `Stackable`; `Controller`/`Switch` default to `Protected`; unclassified
      `Custom` maps to `Unknown(AmbiguousPurpose)`. Unqualified `ModuleVolume`
      entries map to `Unknown(UnverifiedAccess)`.
    - Lowering a battery below `Stackable` undersides (`battery_ceiling_z` + recheck
      against `collision_z_band`) never bypasses a `Protected` underside obstacle or
      access corridor (`is_protected_underside_access`), excludes `Unknown` obstacles
      from placement/evaluation, and stays in parity across `solve_battery_fit`,
      `PlacementEvaluator`, and `mechanical-compilers/resolve.rs` (including
      gasket downward travel).

### 3. Battery Placement, Yaw Rotation & Compound Tilt / Sloped-Bay Accounting (`mechanical-base placement.rs`, `tilt.rs`, `datums.rs`, `mechanical-compilers sculpting/wedge.rs`)
- **Yaw, tenting & sloped-bay configuration (`model/enclosure.rs`, `model/mechanical.rs`, `part_geometry.rs`)**:
  - `ExteriorProfileSpec` adds `tenting_angle_deg` (valid range `[-20°, 20°]`, `0.0`
    omitted in v10 JSON) and optional `max_height_mm: Option<f64>` (finite positive
    millimetres, omitted when `None` under backward-compatible format v10 with no
    format bump): positive tenting values raise the right (`+X`) edge off the desk
    (underside drops toward `+X`); negative values raise the left (`-X`) edge
    (underside drops toward `-X`). `mirrored-half` negates `tenting_angle_deg` so
    mirrored split halves tent symmetrically inward, while `SharedEnclosureSpec`
    shares `exterior_profile` (including `max_height_mm`) across `Pair`-owned
    halves and scopes it per half under `Local` ownership.
  - `MechanicalBattery` stores optional `angle_deg` (`0.0` omitted in v10 JSON),
    `recess_in_wedge` (`true` omitted in v10 JSON), and `follow_underside` (`false`
    omitted in v10 JSON), with yaw normalized into `(-180°, 180°]` by
    `normalize_battery_angle_deg`. Non-finite yaws are rejected with
    `mechanical:battery-angle`. `MechanicalChange::SetBatteryFollowUnderside`
    toggles sloped pocket mode without altering the XY footprint.
  - `MechanicalAssembly` adds runtime-only `battery_pose: Option<Pose3>` (never
    persisted in `ProjectDoc`) when `follow_underside` tilts the battery cell
    parallel to the sloped underside.
  - `part_geometry.rs` owns `battery_local_frame`, `rotated_battery_exit`,
    `battery_edge_exits`, `battery_envelope`, `battery_access_envelope`,
    `battery_keepout`, and `resized_battery_exit` (keeping exact fast-paths at
    `angle_deg == 0.0`).
- **Two-tier & yaw/tilt-aware placement (`placement::battery_fit`)**:
  1. **Candidate yaws (`candidate_battery_angles`)**: Searches axis-aligned `0°`
     (or `preferred_angle_deg` first on preset refits), dominant non-axis-aligned
     outline edge angles (edges `>= 0.6 * min(size.x, size.y)`, folded modulo `90°`
     into `(-45°, 45°]`, binned by `2.5°` weighted by edge length), and `45°`
     when fewer than 4 outline angles exist (capped at 6 unique angles).
  2. **Pass 1 (Flush under PCB) & Pass 2 (Below switch underside)**: Pass 1
     searches clear bays at `pcb_bottom`; Pass 2 computes `KeepoutMap::battery_ceiling_z`
     (`lowest_overlapping_switch_underside_z - clearance`). On flat `0°` boards,
     Pass 1 returns immediately; when `SlopedUnderside::supports_wedge_recess` is
     true (`has_underside_tilt`: `typing_angle_deg > 0.0` or non-zero
     `tenting_angle_deg` on solid bottoms), candidates are scored by `(top - size.z)`
     plus `sloped_battery_wedge_gain` (when `follow_underside` is active) or
     `wedge_gain_for_polygon` so deep rear/inner-tented locations with greater height
     reclamation beat equal-height shallow spots.
  3. On tabbed PCBs (`base.is_some()`), placement reserves an extra
     `ROOT_OVERLAP` margin (`clearance + 0.65 mm`) inside `base_board_contours`
     so the battery keepout never collides with gasket tab pockets.
- **Compound tilt & sloped-bay datum solving (`mechanical-base tilt.rs`, `datums.rs`, `mechanical-compilers resolve.rs`, `mechanical-compilers gasket/internal/envelope.rs`)**:
  - `pcb_top = 0.0`, `pcb_bottom = -pcb_thickness`.
  - `SlopedUnderside` (`tilt.rs`) models any downward-facing plane `(origin, normal, tan, cos)`
    via `from_tilt_angles(typing, tenting, lo, hi, z_origin)` (delegating pure
    typing angles bit-identically to `from_typing_angle`), exposing `min_height_over_bounds`,
    `sloped_frame`, `battery_pose_on_floor`, `sloped_battery_top_offset`,
    `sloped_battery_wedge_gain`, and `max_origin_z_for_sloped_pocket`.
  - When `recess_in_wedge` is true and `SlopedUnderside::supports_wedge_recess`
    holds, `resolve_battery_and_datums` computes `wedge_gain_mm` (`sloped_battery_wedge_gain`
    when `follow_underside` is enabled, or horizontal `wedge_gain_for_polygon`) and
    calls `EnclosureDatums::solve` taking `DatumSolveInput`: `battery_z` drops
    below `pcb_bottom` (reserving `battery_gasket_clearance = travel + tolerance` once
    on gasket enclosures), `floor_z` drops only by the excess beyond `wedge_gain_mm`
    (`battery_recessed = true` when `battery_z < floor_z`), and `battery_sloped` records
    when a recessed bay tilts with the underside. Unsupported bottoms (`CutSheet`,
    `PcbFr4`, `Sandwich`) emit `mechanical:battery-wedge-recess-unsupported` (`Info`)
    when the battery deepens `floor_z`.
  - `gasket/internal/envelope.rs` excludes `"battery"` from `occupied_bottom` when
    recessed beneath `nominal_floor` or already carries `battery_has_gasket_clearance`
    so gasket travel is not subtracted twice.
  - Disabling the battery (`SetBatteryEnabled(false)`) clears both `battery` and
    `battery_height = 0.0`, restoring the shallower floor.
- **Opt-In Flat-Floor Battery Pocket (`MechanicalBattery::recess_in_floor`, `battery_fit.rs`, `sculpting/wedge.rs`)**:
  - When a flat configuration (no typing/tenting tilt) sets `recess_in_floor: true`
    (format-v10 default `false`, omitted in JSON when `false`), solid flat
    enclosures (`Tray`, solid `Rigid`, `TwoPiece`, `TopMount`, `BottomMount`,
    `IntegratedPlate`, `Gasket`) can carve a local interior `BodyOp::SubtractPrism`
    (`FeatureSemantic::BatteryPocket`) downward into spare bottom slab thickness
    down to the process's recommended pocket floor (`bottom_recommended_pocket_floor_mm`:
    `1.2` mm FDM, `1.5` mm CNC Plastic, `1.0` mm SLA / MJF / CNC Metal / fallback)
    while keeping the exterior bottom surface completely flat.
  - Unsupported flat sheet (`CutSheet`, `PcbFr4`) and `Sandwich` bottoms keep
    a full flat floor and emit `mechanical:battery-floor-pocket-unsupported` (`Info`).
  - `flat_floor_weight_conflicts` and `flat_floor_badge_conflicts` (shared across
    `solve_battery_fit` and `apply_flat_floor_battery_pocket`) block (`BatteryBlockReason::WeightOverlap` /
    `BadgeOverlap` -> `mechanical:battery-weight-overlap` / `mechanical:battery-badge-overlap`
    Error, skipping the pocket cut) whenever a flat-floor pocket overlaps an
    internal recessed weight, hits exposed-weight fastener bores (shared via
    `weight_fastener_centers`), or leaves less than `min_pocket_floor_mm` web above
    an exposed weight or bottom-side badge.
  - Strict CNC flat-floor and wedge pockets use shared `build_battery_pocket_geometry`
    for `cavity_corner_radius` / `cavity_clearance` arc fillets, validate the
    expanded CNC cutter polygon against mounts and outline boundaries via
    `check_recessed_pocket_access`, and `dfm.rs` measures flat `BatteryPocket` floor
    stock directly from `opening.z - base`.
- **Validation & Sculpting Horizontal or Sloped Battery Pocket (`mechanical-base part_geometry.rs`, `resolver.rs`, `mechanical-compilers sculpting/wedge.rs`, `cad/core/src/layered/brep3d/sloped_pocket.rs`)**:
  - `resolve_battery_space` checks positive finite dimensions, outline
    containment (`battery-containment`), cable exit (`battery-exit-containment`),
    convex cell+cable access envelope (`battery-cable-containment`), and mount
    overlaps (`battery-mount:*`), and excludes the access envelope from
    `bottom-foam`.
  - `check_component_clearances_and_pcb_with_gasket` checks explicit/synthesized
    `component_volumes` against `(volume.z - battery_gasket_clearance) < battery_top.min(pcb_bottom)`
    and `volume.z + volume.height > battery_z`, catching dynamic gasket-travel
    collisions (`component-battery:*`).
  - `apply_typing_wedge` (activated whenever `SlopedUnderside::has_underside_tilt`
    is true) supports both horizontal and sloped internal battery pockets:
    - **Horizontal pocket (`!follow_underside`)**: cuts a flat-bottomed
      `BodyOp::SubtractPrism` (`FeatureSemantic::BatteryPocket`) from `battery_z`
      to `floor_top` (expanded & arc-filleted via `cavity_corner_radius` /
      `cavity_clearance` / `fillet_profile_with_arcs` under strict CNC profiles)
      **strictly before** pushing `BodyOp::ClipPlane` (`FeatureSemantic::TypingWedge`),
      while leaving `assembly.battery_pose = None`.
    - **Sloped pocket (`follow_underside`)**: pushes `BodyOp::ClipPlane`
      (`FeatureSemantic::TypingWedge`) **first**, then pushes
      `BodyOp::SubtractSlopedPocket` (`FeatureSemantic::BatteryPocket`) from
      `z_max = floor_top` down to an interior floor plane parallel to `TypingWedge`
      offset inward by uniform perpendicular `floor_stock` (clamped against both
      the battery ceiling and `floor_top` entry). In `cad/core/src/layered/brep3d/sloped_pocket.rs`,
      `SubtractSlopedPocket` constructs exact vertical planar/cylindrical walls,
      line/circle top edges, and line or exact cylinder-plane `EdgeCurve::Ellipse`
      bottom edges validated by `Region::new` (preview defers to exact B-rep).
      `sculpting` publishes `MechanicalAssembly.battery_pose = Some(Pose3)` via
      `battery_pose_on_floor`, and strict CNC profiles emit `mechanical:battery-sloped-cnc`
      (`Warning`) advising 3D printing or 5-axis CNC.
    - Stock extension drops to `z_deepest - 1.0` (`min_height_over_bounds`), and
      exposed underside weights align via `sloped.sloped_frame()`. Tight
      `front_chin_height_mm` overrides clamp against `min_pocket_floor`
      (`mechanical:battery-tilt-clearance` Warning; unresolvable breaches emit
      `mechanical:battery-tilt-clearance` Error and skip the pocket). Overlapping
      recessed weights emit `mechanical:battery-weight-overlap` (`Warning`).

### 4. Enclosure Compilation, DFM Guard, Case UI & 3D Projection (`mechanical-compilers compilers/*`, `construction.rs`, `mechanical-base dfm.rs`, `case/*`, `scene.rs`)
- `select_compiler` dispatches to the active `ArchitectureCompiler`.
- `build_base_enclosure` suppresses raw `auto_openings` when `ctx.prior_blocked`
  is already true (since Stage 2 gasket shell expansion and Stage 3
  `ports::fit_openings` are skipped on blocked assemblies), preventing spurious
  cascade `dfm:web:bottom` errors on placeholder walls.
- Stage 4 (`mechanical-compilers construction::finalize_assembly`) runs `case::prepare`, which fills
  `PreparedCaseIR::regions` only for authored `pcb_source` bodies; every other body
  keeps `regions: Vec::new()` and its regions, cavities, openings and drills are
  read straight from `BodyOp`s (`BodyDetails::new`; including `BatteryPocket`
  openings for both `SubtractPrism` and `SubtractSlopedPocket`), gasket motion checks (`sculpted_profile`
  subtracts `SubtractSlopedPocket` in bands above `max_floor_z`), `dfm::check_with_fixes`
  (`requires_multi_setup` flags `SubtractSlopedPocket`, and `battery_pocket_floor`
  measures exact perpendicular floor thickness against `TypingWedge` for both
  horizontal and sloped-floor pockets), and builds `part_descriptors` and
  `pcb_mount_requirements`.
- `MechanicalAssembly.battery` and optional `battery_pose` carry the resolved
  battery and tilted 3D frame. `project_case_half`
  (`web/crates/ui-shared/src/viewport_3d/host/scene/case_projection.rs`)
  serializes `"battery"` (including `"angleDeg"` and optional `"pose"` omitted when
  `None`) and `"mechanicalStack"` into the renderer scene packet, marks `"battery"`
  as an available layer, and pins `scene.mechanical` in `WarmSceneKey`.
  `BodyPatch::plan` (`web/crates/host/src/renderer_host/body_patch.rs`)
  forces a full `setScene` whenever `"battery"` (including `angleDeg` or `pose`)
  or the `"battery"` stack layer's Z/thickness changes, and
  `renderer/src/wasm/scene.rs` renders the posed (3D rigid `Pose3` `Mat4` with
  world-Z exploded view offset) or yaw-rotated 4-part LiPo pouch, seal strip,
  cable lead, and JST connector.
  - **Canonical enclosure height & optional `max_height_mm` (`battery_fit.rs`, `resolve.rs`, `edit/height_limit.rs`)**:
    - `MechanicalAssembly.enclosure_height_mm` and `enclosure_z_span` record total
      assembled vertical extent `(top - bottom)` in board coordinates across
      compiled structural shells (`Plate`, `BottomCase`, `TopCase`, `MidLayer`),
      including sloped wedges while excluding keys, weights, exploded offsets,
      ghosts, and viewport transforms. `solve_battery_fit` computes the exact same
      metric during live drags (`solve_battery_free_height_mm` for the battery-free
      baseline). When resolved shell height diverges from the sum of positive
      stack rows (`> 0.05 mm`), the Case inspector labels `"Stack thickness"`
      separately from `"Case height"`.
    - When `ExteriorProfileSpec::max_height_mm` is set, edits exceeding `limit + 1e-6`
      on any affected half are rejected by `edit/height_limit.rs` (naming the minimum
      required height and limiting half on split pairs), `resolve.rs` emits
      `mechanical:enclosure-max-height` (`Error`, withholding `PreparedCaseAssemblyIR`),
      and live drags emit `BatteryBlockReason::ExceedsMaxHeight` blocking Apply.
    - **Partial-repair policy**: imported or loaded over-limit documents stay
      inspectable and repairable — unrelated non-worsening edits, strict height
      reductions, and raising/clearing `max_height_mm` are allowed even while still
      over limit, whereas worsening height or tightening an already-violated cap is
      rejected (live battery drags remain blocked until `<= limit + 1e-6`).
  - **Shared battery-fit contract (`mechanical-base battery_fit.rs`, `outline_prep.rs`)**:
    `BatteryFitContext`, `solve_battery_fit`, and `BatteryFitResult` provide one
    canonical contract for battery cavity floor, wedge recess/sloped pocket Z
    bands, winning closure-driven bezel expansion parity, enclosure height
    (`enclosure_height_mm`), and typed obstacle checks shared across
    `mechanical-compilers` and live `PlacementEvaluator`.
  - **Unified placement search & off-pointer height-map overlay (`mechanical-base battery_search.rs`, `battery_height_map.rs`, `web/crates/case/src/battery_height_map_overlay.rs`, `case_viewport/placement_draft.rs`)**:
    deterministic `battery_search.rs` ranking (feasible-first, lower
    `enclosure_height_mm`, greater clearance, smaller displacement, stable tie-break)
    backs explicit `Find thinner placement` / `Find a fit` preview proposals
    (never silent auto-move) and the opt-in cell-center `BatteryHeightMapOverlay`
    (keyed without `battery.at` so drags reuse the map, stepped in bounded
    off-pointer RAF chunks, paused during drags, and auto-degrading from `Standard`
    to `Degraded` on independent sync-frame and RAF-frame streaks without spurious
    signal invalidations).
  - **Collapsible vertical section preview (`mechanical live_interference/battery_section.rs`, `web/crates/case/src/mechanical_settings/battery_section.rs`)**:
    collapsible (`keep_mounted = false`) 2D SVG vertical cross-section with
    accessible text summary, 3D cut-plane guide proxy
    (`live-proxy:battery-section-cut`) independent of the `XY` placement slice
    and camera, global `deepest_bottom_z` non-schematic height bracket, and exact
    recessed/sloped pocket profiles.
  - **Engineering caveat**: geometric clearance calculations, height-map sampling,
    vertical section previews, and digital DFM checks validate modeled geometry
    only and do not establish physical battery retention or manufacturing approval.
- In `web/crates/case`, `ExteriorProfileSection` (`mechanical_settings/exterior_profile.rs`)
  exposes `"Tenting angle"` (`[-20°, 20°]`, presets `-10°`, `-5°`, `Flat 0°`, `+5°`,
  `+10°`) and `"Limit maximum height"` (`max_height_mm` + resolved total and
  near-boundary violation precision), and `BatteryBody` (`mechanical_settings/sections.rs`) exposes
  `MechanicalDimension::BatteryAngle` (`"°"`), the `"Recess into sloped underside"`
  toggle (`BatteryChange::SetRecessInWedge`) and conditional `"Follow underside slope"`
  toggle (`BatteryChange::SetFollowUnderside`) when typing or tenting tilt is active,
  and the opt-in `"Recess into flat bottom floor"` toggle (`BatteryChange::SetRecessInFloor`)
  with dynamic spare-stock hint on flat enclosures (`recess_in_floor`); `case_handles.rs` projects the yaw-aligned cell bar and
  `case-battery-rotate` handle; `case_gesture_math.rs` & `case_viewport/gesture.rs`
  validate moves/rotations via `geometry2d::{overlaps, polygon_within_contours}`
  with `1°` / `±1.5°` magnetic snapping and commit `SetBatteryPlacement { at, cable_exit, angle_deg }`.
