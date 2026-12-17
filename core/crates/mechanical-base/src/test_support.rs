//! Shared unit-test fixtures for mechanical resolution tests.
//!
//! Every builder here replaces two or more previously duplicated copies.
//! Builders whose key configuration values differ across suites keep distinct
//! names (for example [`configuration`] versus [`rigid_configuration`]);
//! callers override individual fields when a test depends on specific metadata
//! or aliasing.

pub use crate::case::readers::BodyDetails;
use crate::mechanical::MechanicalTarget;
use crate::model::*;
use serde_json::json;

pub fn board(id: &str, part_ids: Vec<String>, thickness: f64) -> Board {
    Board {
        id: id.into(),
        name: id.into(),
        outline_ids: vec![],
        part_ids,
        net_ids: vec![],
        thickness,
        traces: vec![],
        vias: vec![],
    }
}

pub fn document_with(board: Board, hardware: HardwareConfiguration) -> ProjectDoc {
    let mut document = ProjectDoc::empty("doc", "Fixture");
    document.boards.push(board);
    document.hardware = Some(hardware);
    document
}

/// Tray configuration used by the inputs and features suites.
pub fn configuration(board_id: &str) -> MechanicalConfiguration {
    serde_json::from_value(json!({
        "boardId": board_id,
        "method": "printed",
        "architecture": { "kind": "tray", "profile": "recessed" },
        "plateThickness": 1.5,
        "plateFoamThickness": 1.0,
        "pcbThickness": 1.6,
        "bottomFoamThickness": 0.5,
        "bottomThickness": 2.0,
        "plateToPcb": 3.5,
        "wallThickness": 2.0,
        "clearance": 0.2,
        "mounts": [],
        "profiles": []
    }))
    .unwrap()
}

/// Resolution-suite configuration: the tray configuration.
pub fn config() -> MechanicalConfiguration {
    configuration("board")
}

/// Rigid configuration shared by the replacement and identity suites.
pub fn rigid_configuration(board_id: &str) -> MechanicalConfiguration {
    serde_json::from_value(json!({
        "boardId": board_id,
        "method": "printed",
        "architecture": {
            "kind": "rigid",
            "integratedPlateFrame": false,
            "bottomStyle": "shell",
            "middleFrame": false
        },
        "plateThickness": 1.5,
        "plateFoamThickness": 0.5,
        "pcbThickness": 1.6,
        "bottomFoamThickness": 0.4,
        "bottomThickness": 3.0,
        "plateToPcb": 3.5,
        "wallThickness": 2.0,
        "clearance": 0.3,
        "mounts": [],
        "closureMounts": [],
        "profiles": []
    }))
    .expect("valid mechanical fixture")
}

/// Plain rigid architecture: shell bottom, no integrated plate frame or middle frame.
pub fn rigid_architecture() -> EnclosureArchitecture {
    EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Shell,
        middle_frame: false,
    }
}

/// Plate-tab Poron gasket with 0.2 mm symmetric travel and no lateral
/// clearance: the compression a gasket mount implied before ADR-0043.
pub fn snug_plate_tab_gasket() -> EnclosureArchitecture {
    let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
    if let EnclosureArchitecture::Gasket { compression, .. } = &mut architecture {
        compression.downward_travel_mm = 0.2;
        compression.upward_travel_mm = 0.2;
        compression.lateral_clearance_mm = 0.0;
    }
    architecture
}

/// Edit-suite configuration: the rigid configuration with shell styling.
pub fn edit_configuration() -> MechanicalConfiguration {
    let mut configuration = rigid_configuration("board");
    configuration.opening_allowance = Some(0.25);
    configuration
}

pub fn rect_points(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Vec2> {
    vec![
        Vec2 { x: x0, y: y0 },
        Vec2 { x: x1, y: y0 },
        Vec2 { x: x1, y: y1 },
        Vec2 { x: x0, y: y1 },
    ]
}

pub fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Contour {
    Contour {
        hole: false,
        points: rect_points(x0, y0, x1, y1),
    }
}

pub fn part_at(id: &str, definition_id: &str, x: f64, y: f64) -> Part {
    part_full(id, definition_id, id, x, y, 0.0, Side::Front)
}

pub fn part_full(
    id: &str,
    definition_id: &str,
    reference: &str,
    x: f64,
    y: f64,
    rotation: f64,
    side: Side,
) -> Part {
    Part {
        anchor: None,
        id: id.into(),
        definition_id: definition_id.into(),
        reference: reference.into(),
        pose: Pose2 {
            at: Vec2 { x, y },
            rotation,
        },
        side,
        locked: None,
        keycap: None,
        outline: None,
        properties: None,
        generator_parameters: None,
    }
}

pub fn catalogue_definition(source: &str) -> PartDefinition {
    crate::generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|entry| {
            entry
                .generator
                .as_ref()
                .is_some_and(|generator| generator.source == source)
        })
        .unwrap_or_else(|| panic!("catalogue is missing generator {source}"))
}

/// The normalized bundled mounting-hole catalogue entry tests project.
pub fn mounting_hole_template() -> PartDefinition {
    catalogue_definition("ceoloide/mounting_hole_npth")
}

/// The bundled catalogue entry whose id is `generator:{source}`.
pub fn catalogue_part(source: &str) -> PartDefinition {
    crate::generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|definition| definition.id.strip_prefix("generator:") == Some(source))
        .unwrap()
}

/// A part definition; `generator` is an optional `(source, parameters)` pair.
pub fn definition(
    id: &str,
    kind: &str,
    generator: Option<(&str, serde_json::Value)>,
) -> PartDefinition {
    let mut definition = json!({
        "id": id, "name": id, "kind": kind, "courtyard": [], "pads": []
    });
    if let Some((source, parameters)) = generator {
        definition["generator"] =
            json!({ "source": source, "version": "1", "parameters": parameters });
    }
    serde_json::from_value(definition).unwrap()
}

pub fn generator_definition(
    id: &str,
    source: &str,
    parameters: serde_json::Value,
) -> PartDefinition {
    definition(id, "switch", Some((source, parameters)))
}

/// A front switch part at (20, 20), optionally overriding generator parameters.
pub fn switch_part(id: &str, definition_id: &str, parameters: Option<serde_json::Value>) -> Part {
    let mut part = serde_json::to_value(part_at(id, definition_id, 20.0, 20.0)).unwrap();
    if let Some(parameters) = parameters {
        part["generatorParameters"] = parameters;
    }
    serde_json::from_value(part).unwrap()
}

/// A one-board document holding exactly `parts` and `definitions`.
pub fn switch_document(parts: Vec<Part>, definitions: Vec<PartDefinition>) -> ProjectDoc {
    let mut doc = ProjectDoc::empty("family", "family");
    doc.boards.push(board(
        "board",
        parts.iter().map(|part| part.id.clone()).collect(),
        1.6,
    ));
    doc.parts = parts;
    doc.definitions = definitions;
    doc
}

/// A 2x12 dual-row controller definition plus its back-side part at `(at_x, at_y)`.
pub fn two_row_controller(
    at_x: f64,
    at_y: f64,
    pcb: PcbSocketPreset,
    mcu_pin: McuPinPreset,
) -> (PartDefinition, Part) {
    let groups = ["left", "right"]
        .iter()
        .map(|id| SocketContactGroup {
            id: (*id).into(),
            pad_ids: Vec::new(),
            positions: (0..12)
                .map(|row| Vec2 {
                    x: if *id == "left" { -7.62 } else { 7.62 },
                    y: -12.7 + f64::from(row) * 2.54,
                })
                .collect(),
            pitch_mm: 2.54,
            orientation_deg: 90.0,
            spacing_mm: None,
            populated_count: 12,
            construction: SocketConstruction::Strip,
            requirement: SocketRequirement::Required,
        })
        .collect();
    let mut def = definition("mcu", "controller", None);
    let mut layout_profile = profile("mcu");
    layout_profile.socket_layout = Some(SocketLayout { groups });
    def.mechanical_profile = Some(layout_profile);
    let mut part = part_at("mcu", "mcu", at_x, at_y);
    part.side = Side::Back;
    part.set_socket_kind(Some(SocketKind::Assembly { pcb, mcu_pin }));
    (def, part)
}

pub fn instance(
    id: &str,
    board_id: &str,
    ownership: MechanicalConstructionOwnership,
    mechanical: Option<MechanicalConfiguration>,
) -> PhysicalBoardInstance {
    PhysicalBoardInstance {
        id: id.into(),
        name: id.into(),
        board_id: board_id.into(),
        half: "left".into(),
        role: "controller".into(),
        flipped: false,
        controller_part_id: None,
        mechanical,
        construction_ownership: ownership,
        mechanical_disabled: false,
        mechanical_identity_reservation: None,
    }
}

pub fn hardware(
    instances: Vec<PhysicalBoardInstance>,
    transport: HardwareTransport,
) -> HardwareConfiguration {
    HardwareConfiguration {
        topology: HardwareTopology::Unibody,
        transport,
        instances,
        boards: vec![],
        pairs: vec![],
    }
}

/// The `board` [`MechanicalTarget`] every edit-suite test addresses.
pub fn board_target() -> MechanicalTarget {
    MechanicalTarget::Board {
        board_id: "board".into(),
    }
}

pub fn part_process(id: &str) -> MechanicalPartProcess {
    serde_json::from_value(json!({
        "partId": id, "method": "cnc", "material": "Aluminium", "thickness": 1.5,
        "constraintsVersion": "2026-11-jlc-v1"
    }))
    .unwrap()
}

pub fn mount(id: &str, x: f64, y: f64) -> Mount {
    Mount {
        id: id.into(),
        at: Vec2 { x, y },
        kind: MountKind::Hole,
        hole_diameter: 2.2,
        boss_diameter: None,
        height: None,
    }
}

pub fn opening(id: &str) -> MechanicalOpening {
    MechanicalOpening {
        id: id.into(),
        vertices: vec![
            MechanicalOpeningVertex {
                id: "v0".into(),
                point: Vec2 { x: 0.0, y: 0.0 },
            },
            MechanicalOpeningVertex {
                id: "v1".into(),
                point: Vec2 { x: 3.0, y: 0.0 },
            },
            MechanicalOpeningVertex {
                id: "v2".into(),
                point: Vec2 { x: 3.0, y: 1.0 },
            },
            MechanicalOpeningVertex {
                id: "v3".into(),
                point: Vec2 { x: 1.0, y: 2.5 },
            },
        ],
        z: 1.25,
        height: 3.5,
        next_vertex_identity: 0,
    }
}

pub fn anchor(id: &str) -> MechanicalGasketAnchor {
    anchor_at(id, 0.25)
}

pub fn anchor_at(id: &str, anchor: f64) -> MechanicalGasketAnchor {
    MechanicalGasketAnchor {
        length: Some(12.0),
        width: Some(3.0),
        placement: Some(GasketPlacement::User),
        id: id.into(),
        region_id: "region".into(),
        outline_key: "outline".into(),
        anchor,
        unlinked: false,
    }
}

pub fn battery() -> MechanicalBattery {
    serde_json::from_value(json!({
        "size": { "x": 30.0, "y": 20.0, "z": 6.0 },
        "at": { "x": 1.0, "y": 2.0 },
        "cableExit": { "x": 3.0, "y": 2.0 }
    }))
    .unwrap()
}

/// Solver-suite [`BatteryFitContext`][crate::mechanical::battery_fit::BatteryFitContext]:
/// -2.0/-1.6 mm floors over `board` with no mounts or occupied bands.
/// Callers override individual fields with struct-update syntax when a test
/// needs gasket mode, mounts, or occupied bands.
pub fn battery_fit_context<'a>(
    config: &'a MechanicalConfiguration,
    board: &'a [Contour],
) -> crate::mechanical::battery_fit::BatteryFitContext<'a> {
    crate::mechanical::battery_fit::BatteryFitContext {
        config,
        nominal_floor_z: -2.0,
        occupied_floor_z: -1.6,
        min_pocket_floor_mm: 1.0,
        board_contours: board,
        base_board_contours: None,
        outer_contours: board,
        frame_bounds: None,
        mounts: &[],
        closure_mounts: &[],
        gasket_mode: false,
        occupied_bands: &[],
    }
}

/// Centered weight bay; callers override size or offset with struct-update
/// syntax when a test needs non-default dimensions.
pub fn weight_bay(
    id: &str,
    name: &str,
    exposed: bool,
    width: f64,
    depth: f64,
    thickness: f64,
) -> WeightBaySpec {
    WeightBaySpec {
        id: id.into(),
        name: name.into(),
        exposed,
        width,
        depth,
        thickness,
        offset: Vec2 { x: 0.0, y: 0.0 },
    }
}

/// Centered badge plate; callers override size, side, or offset with
/// struct-update syntax when a test needs non-default dimensions.
pub fn badge(
    id: &str,
    name: &str,
    side: AttachmentSide,
    width: f64,
    height: f64,
    thickness: f64,
) -> BadgeSpec {
    BadgeSpec {
        id: id.into(),
        name: name.into(),
        side,
        width,
        height,
        thickness,
        offset: Vec2 { x: 0.0, y: 0.0 },
    }
}

/// 6x6 mm bottom badge whose lower-left corner sits at `corner`, returning
/// the plan-view rect and the spec offset from frame `center`.
pub fn corner_badge(id: &str, corner: Vec2, center: Vec2) -> (Vec<Vec2>, BadgeSpec) {
    let rect = rect_points(corner.x, corner.y, corner.x + 6.0, corner.y + 6.0);
    let spec = BadgeSpec {
        id: id.into(),
        name: id.into(),
        side: AttachmentSide::Bottom,
        width: 6.0,
        height: 6.0,
        thickness: 1.5, // deeper than 1.0 mm floor stock -> breakthrough if overlapped
        offset: Vec2 {
            x: corner.x + 3.0 - center.x,
            y: corner.y + 3.0 - center.y,
        },
    };
    (rect, spec)
}

pub fn profile(id: &str) -> MechanicalPartProfile {
    serde_json::from_value(json!({
        "definitionId": id, "source": "test", "cutouts": [], "plateToPcb": 3.5
    }))
    .unwrap()
}

pub fn stabilizer() -> MechanicalStabilizerOverride {
    serde_json::from_value(json!({
        "partId": "part", "kind": "pcb-mount", "units": 2.0
    }))
    .unwrap()
}

pub fn hardware_specification(id: &str) -> MechanicalHardwareSpecification {
    serde_json::from_value(json!({
        "id": id, "partId": "part", "featureId": "feature", "designation": "M2",
        "thread": "M2", "length": 8.0, "quantity": 1
    }))
    .unwrap()
}

pub fn critical_fit(id: &str) -> MechanicalCriticalFit {
    serde_json::from_value(json!({
        "id": id, "partId": "part", "label": "fit",
        "from": { "x": 0.0, "y": 0.0 }, "to": { "x": 1.0, "y": 1.0 },
        "tolerance": "0.1"
    }))
    .unwrap()
}

pub fn pose(at_x: f64, at_y: f64, rotation: f64) -> Pose2 {
    Pose2 {
        at: Vec2 { x: at_x, y: at_y },
        rotation,
    }
}

pub fn mirror_pair(
    id: &str,
    members: [&str; 2],
    mapping: Pose2,
    construction: SharedEnclosureSpec,
    features: Vec<MechanicalFeature>,
) -> MechanicalMirrorPair {
    MechanicalMirrorPair {
        id: id.into(),
        members: [members[0].into(), members[1].into()],
        mapping,
        construction,
        construction_source: members[0].into(),
        halves: None,
        features,
    }
}

/// Pair construction used by the inputs-suite overlay tests.
pub fn pair_construction_fixture() -> SharedEnclosureSpec {
    serde_json::from_value(json!({
        "method": "cnc",
        "architecture": {
            "kind": "rigid",
            "integratedPlateFrame": true,
            "bottomStyle": "shell",
            "middleFrame": false
        },
        "plateThickness": 7.0, "plateFoamThickness": 0.5,
        "bottomFoamThickness": 0.25, "bottomThickness": 3.0,
        "plateToPcb": 4.0, "wallThickness": 2.5, "clearance": 0.3
    }))
    .unwrap()
}

#[track_caller]
pub fn body_in<'a>(bodies: &'a [CaseIR], id: &str) -> &'a CaseIR {
    bodies
        .iter()
        .find(|entry| entry.body.id == id)
        .unwrap_or_else(|| panic!("expected body '{id}'"))
}

#[track_caller]
pub fn body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
    body_in(&assembly.case.bodies, id)
}

#[track_caller]
pub fn body_by_role(assembly: &MechanicalAssembly, role: BodyRole) -> &CaseIR {
    assembly
        .case
        .bodies
        .iter()
        .find(|entry| entry.body.role == role)
        .unwrap_or_else(|| panic!("expected body with role {role:?}"))
}

#[track_caller]
pub fn prepare_body(body: &CaseIR) -> PreparedCaseIR {
    let mut assembly = crate::case::prepare(&CaseAssemblyIR {
        revision: body.revision,
        bodies: vec![body.clone()],
    })
    .unwrap_or_else(|error| panic!("{}: {error}", body.body.id));
    assembly.bodies.remove(0)
}

#[track_caller]
pub fn body_openings(body: &CaseIR) -> Vec<CaseOpening> {
    BodyDetails::new(&prepare_body(body))
        .openings
        .into_iter()
        .map(|detail| detail.opening.into_owned())
        .collect()
}

/// Read back the bottom `typing-wedge` plane and top `overlap-skirt-clip` plane
/// from a tilted overlap assembly.
#[track_caller]
pub fn wedge_and_trim(
    assembly: &MechanicalAssembly,
) -> (crate::mechanical::tilt::SlopedUnderside, Vec3, Vec3) {
    let clip = |id: &str, body_id: &str| {
        body(assembly, body_id)
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::ClipPlane {
                    id: op_id,
                    origin,
                    normal,
                    ..
                } if op_id == id => Some((*origin, *normal)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{body_id} must carry {id}"))
    };
    let (wedge_origin, wedge_normal) = clip("typing-wedge", "bottom");
    let wedge = crate::mechanical::tilt::SlopedUnderside::from_plane(wedge_origin, wedge_normal)
        .expect("wedge plane");
    let (trim_origin, trim_normal) = clip("overlap-skirt-clip", "top-case");
    (wedge, trim_origin, trim_normal)
}

/// Shell overlap with the shared 2.0 mm skirt and 0.5 mm edge seat.
/// Suites pin the drop, the radial clearance, and the optional seam seal.
pub fn shell_overlap(
    drop_mm: f64,
    radial_clearance_mm: f64,
    seam_gasket: Option<SeamGasketSpec>,
) -> ShellOverlapSpec {
    ShellOverlapSpec {
        drop_mm,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm,
        edge_clearance_mm: 0.5,
        seam_gasket,
    }
}

pub fn two_piece_spec(
    bezel_margin: f64,
    lip: Option<AlignmentLipSpec>,
    blocker: Option<BlockerSpec>,
) -> TwoPieceSpec {
    TwoPieceSpec {
        bezel_top_height: 8.0,
        bezel_margin,
        bezel_overhang: 0.0,
        parting_seam_z: None,
        lip,
        blocker,
        overlap: None,
    }
}

pub fn framed_sandwich_layers() -> Vec<StackLayerSpec> {
    [
        ("base", "Base", StackLayerKind::ClosedPlate, 3.0),
        ("mid", "Mid frame", StackLayerKind::OpenMidFrame, 8.1),
        ("plate", "Switch plate", StackLayerKind::SwitchPlate, 1.5),
        ("bezel", "Top bezel", StackLayerKind::OpenMidFrame, 3.0),
    ]
    .map(|(id, name, kind, thickness)| StackLayerSpec {
        id: id.into(),
        name: name.into(),
        kind,
        thickness,
        inset: None,
    })
    .to_vec()
}

pub fn rectangle_gasket_fixture() -> (ProjectDoc, Vec<Contour>) {
    let input: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/internal-gasket-v1/rectangle.json"
    ))
    .unwrap();
    let document: ProjectDoc = serde_json::from_value(input["document"].clone()).unwrap();
    let contours: Vec<Contour> = serde_json::from_value(input["contours"].clone()).unwrap();
    (document, contours)
}

#[track_caller]
pub fn assert_prepares(assembly: &MechanicalAssembly) {
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    crate::case::prepare(&assembly.case)
        .unwrap_or_else(|error| panic!("case::prepare failed: {error}"));
}

#[track_caller]
pub fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

#[track_caller]
pub fn assert_point(actual: Vec2, expected: Vec2) {
    assert_close(actual.x, expected.x);
    assert_close(actual.y, expected.y);
}

/// Start and all segment endpoints, including the closing vertex.
pub fn ring_points(ring: &ExactRing) -> Vec<Vec2> {
    let mut points = vec![ring.start];
    for segment in &ring.segments {
        points.push(match *segment {
            RingSegment::Line { end } | RingSegment::Arc { end, .. } => end,
        });
    }
    points
}

/// Every [`BodyOp::SubtractPrism`] on a body as `(ring, z_min, z_max, semantic)`
/// in op order. Callers filter by tag: port suites keep
/// [`FeatureSemantic::PortCutout`], display suites any tagged cut.
pub fn prism_cuts(body: &CaseIR) -> Vec<(&ExactRing, f64, f64, Option<FeatureSemantic>)> {
    body.body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic,
                ..
            } => Some((ring, *z_min, *z_max, *semantic)),
            _ => None,
        })
        .collect()
}

/// Two-region split switch document (`left`/`right`) with 60x`height` contours
/// spaced at x=[0..60] and x=[90..150].
pub fn split_switch_document(
    left_id: &str,
    right_id: &str,
    height: f64,
) -> (ProjectDoc, Vec<Contour>) {
    let mut switch = definition("switch", "switch", None);
    switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    let mut doc = switch_document(
        vec![
            part_at(left_id, "switch", 30.0, height / 2.0),
            part_at(right_id, "switch", 120.0, height / 2.0),
        ],
        vec![switch],
    );
    doc.layouts = [("left", left_id), ("right", right_id)]
        .map(|(region, part_id)| Layout {
            id: region.into(),
            name: region.into(),
            board_id: "board".into(),
            matrix_ids: Vec::new(),
            part_ids: vec![part_id.into()],
        })
        .into();
    doc.mechanical = Some(configuration("board"));
    (
        doc,
        vec![
            rectangle(0.0, 0.0, 60.0, height),
            rectangle(90.0, 0.0, 150.0, height),
        ],
    )
}

pub fn clear_seam_gasket(doc: &mut ProjectDoc) {
    let spec = match &mut doc.mechanical.as_mut().unwrap().architecture {
        EnclosureArchitecture::TwoPiece { spec }
        | EnclosureArchitecture::Gasket {
            two_piece: Some(spec),
            ..
        } => spec,
        other => panic!("expected two-piece overlap architecture, got {other:?}"),
    };
    spec.overlap.as_mut().unwrap().seam_gasket = None;
}

#[track_caller]
pub fn assert_split_seam_seal(assembly: &MechanicalAssembly, z: f64, width: f64, thickness: f64) {
    assert_prepares(assembly);
    let (bodies, materials) = (&assembly.case.bodies, &assembly.generated_materials);
    assert!(
        !bodies.iter().any(|e| e.body.id == "gasket:seam"),
        "split build must qualify seam seal bodies per region"
    );
    assert!(
        !materials.iter().any(|e| e.id == "seam-gasket:perimeter"),
        "split build must qualify seam gasket BOM entries per region"
    );
    for region in ["left", "right"] {
        let body_id = format!("gasket:seam:{region}");
        let seal = body(assembly, &body_id);
        assert_eq!(seal.body.role, BodyRole::GasketElement);
        assert_eq!(seal.body.explosion_group, None);
        assert_close(seal.body.z.unwrap(), z);
        assert_close(seal.body.thickness, thickness);
        let material = materials
            .iter()
            .find(|e| e.id == format!("seam-gasket:{region}"))
            .unwrap_or_else(|| panic!("missing BOM entry for {region}"));
        assert_eq!(material.feature_id, body_id);
        assert_eq!(material.quantity, 1);
        assert_eq!(material.material.as_deref(), Some("Silicone seam gasket"));
        assert_close(material.size.y, width);
        assert_close(material.size.z, thickness);
        assert!(material.size.x > 0.0);
    }
    let ops = &body(assembly, "bottom").body.ops;
    for idx in 0..2 {
        let prefix = format!("seam-gasket-seat:{idx}:");
        assert!(
            ops.iter().any(|op| op.id().starts_with(&prefix)),
            "missing split seat cuts for region {idx}"
        );
    }
}

#[track_caller]
pub fn assert_no_seam_gasket(assembly: &MechanicalAssembly) {
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        !assembly
            .case
            .bodies
            .iter()
            .any(|e| e.body.id.starts_with("gasket:seam"))
    );
    assert!(
        !assembly
            .generated_materials
            .iter()
            .any(|e| e.id.starts_with("seam-gasket:"))
    );
    let ops = &body(assembly, "bottom").body.ops;
    assert!(
        !ops.iter()
            .any(|op| op.id().starts_with("seam-gasket-seat:"))
    );
}
