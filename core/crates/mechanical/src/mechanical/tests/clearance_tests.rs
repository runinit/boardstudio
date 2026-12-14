use crate::mechanical::clearance::*;
use crate::mechanical::resolve;
use crate::model::*;
use crate::model::{
    HardwareConfiguration, Layout, MechanicalConfiguration, MechanicalConstructionOwnership, Mount,
    PhysicalBoardInstance,
};
use crate::test_support::*;
use serde_json::Value;

fn catalogue_part(source: &str) -> PartDefinition {
    crate::generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|definition| definition.id.strip_prefix("generator:") == Some(source))
        .unwrap()
}

#[test]
fn mirrored_nice_view_stacks_on_the_mill_max_nice_nano_on_its_half() {
    use super::super::{MechanicalResolver, empty_assembly, keepouts::KeepoutKind};

    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    let view = catalogue_part("ceoloide/display_nice_view");
    let original = part_at("mcu", &nano.id, 20.0, 30.0);
    let mut mirrored = part_at("5/right/part/mcu", &nano.id, 50.0, 30.0);
    mirrored.set_socket_kind(Some(SocketKind::MillMaxLow));
    let mut display = part_at("5/right/part/display", &view.id, 50.0, 30.0);
    display.set_stacked_on(Some(PartStackSpec {
        parent_part_id: original.id.clone(),
        clearance_z_mm: 0.5,
    }));
    let document = switch_document(vec![original, mirrored, display], vec![nano, view]);
    let mut config = rigid_configuration("board");
    config.disabled_auto_ports = vec!["mcu".into(), "5/right/part/mcu".into()];
    let contours = [rectangle(0.0, 0.0, 100.0, 70.0)];
    let mut resolver = MechanicalResolver {
        document: &document,
        config: &config,
        result: empty_assembly(document.revision, &contours),
    };
    let placement = resolver.prepare_placement(&document.boards[0], &contours, &contours);
    let display_id = &document.parts[2].id;
    let (_, volume) = placement
        .part_geometry
        .component_volumes
        .iter()
        .find(|(id, _)| id == display_id)
        .unwrap();
    assert_eq!((volume.z, volume.height), (2.5 + 4.8 + 0.5, 3.2));
    let ranges: Vec<_> = placement
        .keepouts
        .entries()
        .iter()
        .filter(|entry| entry.owner == *display_id && entry.kind == KeepoutKind::ComponentBody)
        .map(|entry| entry.z_range)
        .collect();
    assert_eq!(ranges, [(2.5 + 4.8 + 0.5, 2.5 + 4.8 + 0.5 + 3.2)]);
}

#[test]
fn invalid_part_stacks_emit_targeted_findings() {
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    let mut first = part_at("first", &nano.id, 30.0, 30.0);
    let mut second = part_at("second", &nano.id, 60.0, 30.0);
    second.set_stacked_on(Some(PartStackSpec {
        parent_part_id: first.id.clone(),
        clearance_z_mm: 0.0,
    }));
    let contours = [rectangle(0.0, 0.0, 100.0, 70.0)];
    for (parent, socket, fragments) in [
        (Some("missing"), None, ["missing", "board"]),
        (Some("second"), None, ["cycle", "first -> second -> first"]),
        (
            None,
            Some(SocketKind::Custom { height_mm: -0.5 }),
            ["socket", "height"],
        ),
    ] {
        first.set_stacked_on(parent.map(|parent| PartStackSpec {
            parent_part_id: parent.into(),
            clearance_z_mm: 0.0,
        }));
        first.set_socket_kind(socket);
        let mut document = switch_document(vec![first.clone(), second.clone()], vec![nano.clone()]);
        document.mechanical = Some(rigid_configuration("board"));
        let assembly = resolve(&document, &contours);
        assert!(
            assembly.diagnostics.iter().any(|finding| {
                finding.id == "mechanical:part-stack:first"
                    && finding.severity == Severity::Error
                    && finding.target_ids == ["first"]
                    && fragments.iter().all(|text| finding.message.contains(text))
            }),
            "{:?}",
            assembly.diagnostics
        );
    }
}

fn case_floor(assembly: &MechanicalAssembly) -> f64 {
    let bottom = assembly
        .case
        .bodies
        .iter()
        .find(|body| body.body.id == "bottom")
        .unwrap();
    bottom.body.z.unwrap() + bottom.body.thickness
}

#[test]
fn backside_direct_mcu_lowers_the_floor_and_detects_an_overlapping_battery() {
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    let mut mcu = part_at("mcu", &nano.id, 50.0, 35.0);
    mcu.set_socket_kind(Some(SocketKind::Direct));
    let mut document = switch_document(vec![mcu], vec![nano]);
    let mut config = crate::test_support::configuration("board");
    config.architecture = EnclosureArchitecture::default();
    config.disabled_auto_ports = vec!["mcu".into()];
    document.mechanical = Some(config);
    let contours = [rectangle(0.0, 0.0, 100.0, 70.0)];
    let front = resolve(&document, &contours);
    document.parts[0].side = Side::Back;
    let back = resolve(&document, &contours);
    assert!(!back.generation_blocked, "{:?}", back.diagnostics);
    assert_close(case_floor(&back), -1.6 - 4.8);
    assert!(case_floor(&back) < case_floor(&front));

    let at = document.parts[0].pose.at;
    document.mechanical.as_mut().unwrap().battery = Some(MechanicalBattery {
        at,
        cable_exit: Vec2 {
            x: at.x + 8.0,
            y: at.y,
        },
        size: Vec3 {
            x: 12.0,
            y: 12.0,
            z: 3.0,
        },
        cable_width: None,
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    let blocked = resolve(&document, &contours);
    assert!(
        blocked.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:component-battery:mcu"
                && finding.target_ids == ["mcu", "battery"]
        }),
        "{:?}",
        blocked.diagnostics
    );
}

#[test]
fn floating_pcb_gasket_floor_clears_backside_mcu_during_travel() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
    ))
    .unwrap();
    let mut document: ProjectDoc = serde_json::from_value(fixture["document"].clone()).unwrap();
    let contours: Vec<Contour> = serde_json::from_value(fixture["contours"].clone()).unwrap();
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    let mut mcu = part_at("mcu", &nano.id, 50.0, 35.0);
    mcu.side = Side::Back;
    document.boards[0].part_ids.push(mcu.id.clone());
    document.parts.push(mcu);
    document.definitions.push(nano);
    let config = document.mechanical.as_mut().unwrap();
    config.disabled_auto_ports = vec!["mcu".into()];
    let compression = config.architecture.gasket_compression().unwrap();
    let expected_floor = -document.boards[0].thickness
        - 4.8
        - compression.downward_travel_mm
        - compression.tolerance_mm;
    let assembly = resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert_close(case_floor(&assembly), expected_floor);
}

fn configuration(board_id: &str, mounts: Vec<Mount>, clearance: f64) -> MechanicalConfiguration {
    let mut configuration = rigid_configuration(board_id);
    configuration.bottom_foam_thickness = 0.5;
    configuration.bottom_thickness = 2.0;
    configuration.plate_to_pcb = 3.0;
    configuration.clearance = clearance;
    configuration.closure_mounts = Some(
        mounts
            .into_iter()
            .map(|mount| ClosureMount::new(ClosureMountKind::Screw, mount))
            .collect(),
    );
    configuration
}

fn mount(at: Vec2, kind: MountKind, hole: f64, boss: Option<f64>) -> Mount {
    Mount {
        id: "mount".into(),
        at,
        kind,
        hole_diameter: hole,
        boss_diameter: boss,
        height: None,
    }
}

fn flipped_instance(mechanical: Option<MechanicalConfiguration>) -> PhysicalBoardInstance {
    PhysicalBoardInstance {
        mechanical_disabled: false,
        mechanical_identity_reservation: None,
        id: "right".into(),
        name: "Right".into(),
        board_id: "board".into(),
        half: "right".into(),
        role: "peripheral".into(),
        flipped: true,
        controller_part_id: None,
        construction_ownership: MechanicalConstructionOwnership::Local,
        mechanical,
    }
}

#[test]
fn key_rounding_matches_javascript_fixed_decimal_behavior() {
    assert_eq!(js_to_fixed_5(-0.0), "0.00000");
    assert_eq!(js_to_fixed_5(-0.0000001), "-0.00000");
    assert_eq!(js_to_fixed_5(0.015625), "0.01563");
    assert_eq!(js_to_fixed_5(-0.015625), "-0.01563");
    assert_eq!(js_to_fixed_5(1e21), "1e+21");
    assert_eq!(js_to_fixed_5(-1e21), "-1e+21");
}

fn rotated_battery(angle_deg: f64) -> MechanicalBattery {
    MechanicalBattery {
        at: Vec2 { x: 0.0, y: 0.0 },
        cable_exit: Vec2 { x: 9.0, y: 0.0 },
        size: Vec3 {
            x: 20.0,
            y: 10.0,
            z: 3.0,
        },
        cable_width: Some(2.0),
        angle_deg,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    }
}

#[test]
fn rotating_the_cell_reaches_a_component_the_axis_aligned_keepout_misses() {
    use crate::geometry2d::overlaps;
    use crate::mechanical::battery_keepout;

    let component = rectangle(5.5, 5.5, 6.5, 6.5);
    let straight = rotated_battery(0.0);
    assert!(
        !overlaps(&component.points, &battery_keepout(&straight, 0.4)),
        "the axis-aligned cell must miss the off-axis component"
    );
    let turned = rotated_battery(45.0);
    assert!(
        overlaps(&component.points, &battery_keepout(&turned, 0.4)),
        "the rotated cell must flag the off-axis component"
    );
}

#[test]
fn battery_gasket_clearance_widens_the_component_vertical_overlap_window() {
    use super::super::{MechanicalResolver, empty_assembly};
    use crate::mechanical::part_geometry::battery_keepout;

    let mut config = crate::test_support::rigid_configuration("board");
    config.battery = Some(rotated_battery(0.0));
    let document = crate::test_support::switch_document(Vec::new(), Vec::new());
    let contours = [rectangle(-40.0, -40.0, 40.0, 40.0)];
    let volume = CaseOpening {
        points: rectangle(-1.0, -1.0, 1.0, 1.0).points,
        z: -2.0,
        height: 1.0,
    };
    // Battery top is -2.6 (below the PCB at -1.6); the component bottom at -2.0
    // only sweeps into the battery once the gasket drag reserve is applied.
    for (clearance, expected) in [(0.0, false), (1.05, true)] {
        let mut resolver = MechanicalResolver {
            document: &document,
            config: &config,
            result: empty_assembly(document.revision, &contours),
        };
        resolver.check_component_clearances_and_pcb_with_gasket(
            &[("mcu".into(), volume.clone())],
            Vec::new(),
            (-config.pcb_thickness, -8.6, 6.0, -12.0, clearance),
        );
        let flagged = resolver
            .result
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:component-battery:mcu");
        assert_eq!(flagged, expected, "gasket clearance {clearance}");
    }
    assert!(
        !battery_keepout(&rotated_battery(0.0), config.clearance).is_empty(),
        "the keepout drives the overlap window"
    );
}

#[test]
fn projects_canonical_and_flipped_instance_union_and_preserves_other_parts() {
    let mut document = ProjectDoc::empty("doc", "Doc");
    document.boards.push(board(
        "board",
        vec!["authored".into(), "case-closure/stale".into()],
        1.6,
    ));
    document
        .boards
        .push(board("other-board", vec!["other-authored".into()], 1.6));
    document.definitions.push(mounting_hole_template());
    document
        .parameters
        .insert("unrelated".into(), serde_json::json!({"preserve": true}));
    document.parts.push(part_full(
        "authored",
        "authored-def",
        "MH4294967295",
        4.0,
        5.0,
        0.0,
        Side::Front,
    ));
    document.layouts.push(Layout {
        id: "layout".into(),
        name: "Layout".into(),
        board_id: "board".into(),
        matrix_ids: vec!["matrix".into()],
        part_ids: vec!["authored".into(), "case-closure/stale".into()],
        mirror_link: None,
    });
    document.parts.push(part_full(
        "case-closure/stale",
        "stale",
        "MH88",
        0.0,
        0.0,
        0.0,
        Side::Front,
    ));
    document.mechanical = Some(configuration(
        "board",
        vec![mount(
            Vec2 { x: 10.0, y: 20.0 },
            MountKind::Boss,
            2.2,
            Some(5.0),
        )],
        0.3,
    ));
    document.hardware = Some(HardwareConfiguration {
        instances: vec![flipped_instance(Some(configuration(
            "board",
            vec![mount(
                Vec2 {
                    x: -10.000001,
                    y: 20.000001,
                },
                MountKind::Boss,
                2.2,
                Some(7.0),
            )],
            0.3,
        )))],
        ..HardwareConfiguration::default()
    });

    let template = mounting_hole_template();
    let projected = project_closure_clearance(&document, &template).unwrap();
    let generated = projected
        .parts
        .iter()
        .find(|part| part.id.starts_with(PART_PREFIX))
        .unwrap();
    assert_eq!(
        generated.pose.at,
        Vec2 {
            x: 10.000001,
            y: 20.000001
        }
    );
    assert_eq!(generated.reference, "MH4294967296");
    let definition = projected
        .definitions
        .iter()
        .find(|definition| definition.id == generated.definition_id)
        .unwrap();
    let expected_definition = serde_json::from_value::<PartDefinition>(serde_json::json!({
        "id": generated.definition_id.clone(),
        "name": "mounting hole npth",
        "kind": "custom",
        "pads": [{"id":"pad-0", "number":"", "at":{"x":0,"y":0},
            "size":{"x":7.6,"y":7.6}, "shape":"circle", "drill":7.6,
            "plated":false, "rotation":0}],
        "courtyard": definition.courtyard,
        "envelopeSource":{"courtyard":"generated"},
        "generator":{"source":"ceoloide/mounting_hole_npth", "version":"bundled-1",
            "parameters":{"hole_drill":7.6, "hole_size":7.6}}
    }))
    .unwrap();
    assert_eq!(definition, &expected_definition);
    assert!(definition.courtyard.len() > 4);
    assert!(
        definition
            .courtyard
            .iter()
            .all(|point| { (4.05..4.061).contains(&point.x.hypot(point.y)) })
    );
    assert!(projected.definitions.contains(&template));
    assert_eq!(projected.boards[0].part_ids.len(), 2);
    assert_eq!(projected.boards[0].part_ids[0], "authored");
    assert_eq!(projected.boards[0].part_ids[1], generated.id);
    assert_eq!(projected.boards[1].part_ids.len(), 1);
    assert_eq!(projected.boards[1].part_ids[0], "other-authored");
    assert_eq!(projected.layouts[0].part_ids.len(), 1);
    assert_eq!(projected.layouts[0].part_ids[0], "authored");
    assert_eq!(projected.parameters, document.parameters);
    assert!(
        document
            .parts
            .iter()
            .any(|part| part.id == "case-closure/stale")
    );
    assert_eq!(
        projected
            .parts
            .iter()
            .filter(|part| part.id.starts_with(PART_PREFIX))
            .count(),
        1
    );
}

#[test]
fn screw_clearance_uses_hole_diameter_and_empty_mounts_remove_owned_projection() {
    let mut document = ProjectDoc::empty("doc", "Doc");
    document.boards.push(board("board", vec![], 1.6));
    document.mechanical = Some(configuration(
        "board",
        vec![mount(
            Vec2 { x: 1.0, y: 2.0 },
            MountKind::Hole,
            2.7,
            Some(9.0),
        )],
        4.0,
    ));
    let first = project_closure_clearance(&document, &mounting_hole_template()).unwrap();
    let part = first
        .parts
        .iter()
        .find(|part| part.id.starts_with(PART_PREFIX))
        .unwrap();
    assert_eq!(
        first
            .definitions
            .iter()
            .find(|definition| definition.id == part.definition_id)
            .unwrap()
            .pads[0]
            .drill,
        Some(2.7)
    );
    let mut explicit_empty = first.clone();
    explicit_empty.mechanical.as_mut().unwrap().closure_mounts = Some(vec![]);
    let empty = project_closure_clearance(&explicit_empty, &mounting_hole_template()).unwrap();
    assert!(
        empty
            .parts
            .iter()
            .all(|part| !part.id.starts_with(PART_PREFIX))
    );
    assert!(
        empty
            .definitions
            .iter()
            .all(|definition| !definition.id.starts_with(DEFINITION_PREFIX))
    );
    assert!(empty.boards[0].part_ids.is_empty());
}

#[test]
fn an_unresolvable_instance_does_not_abort_other_boards_clearance_projection() {
    use crate::model::HardwareTransport;

    let mut document = ProjectDoc::empty("doc", "Fixture");
    let healthy = [("left", "board-left", 3.0), ("right", "board-right", 7.0)];
    document.boards = healthy
        .iter()
        .map(|(_, board_id, _)| board(board_id, vec![], 1.6))
        .collect();
    let mut instances = healthy
        .map(|(id, board_id, x)| {
            instance(
                id,
                board_id,
                MechanicalConstructionOwnership::Local,
                Some(configuration(
                    board_id,
                    vec![mount(Vec2 { x, y: 2.0 }, MountKind::Hole, 2.2, None)],
                    0.0,
                )),
            )
        })
        .to_vec();
    // This member's saved settings name a board the document lacks, so it
    // reaches input resolution and fails there.
    instances.insert(
        1,
        instance(
            "broken",
            "missing-board",
            MechanicalConstructionOwnership::Local,
            Some(configuration("missing-board", vec![], 0.0)),
        ),
    );
    document.hardware = Some(hardware(instances, HardwareTransport::None));

    let projected = project_closure_clearance(&document, &mounting_hole_template()).unwrap();
    assert_eq!(projected.parts.len(), 2);
    for (board, x) in projected.boards.iter().zip([3.0, 7.0]) {
        let [part_id] = board.part_ids.as_slice() else {
            panic!("expected one clearance part for {}", board.id);
        };
        assert!(part_id.starts_with(&format!("{PART_PREFIX}{}/", board.id)));
        let part = projected
            .parts
            .iter()
            .find(|part| part.id == *part_id)
            .unwrap();
        assert_eq!(part.pose.at, Vec2 { x, y: 2.0 });
    }
}

#[test]
fn positive_and_negative_zero_deduplicate_to_one_js_compatible_key() {
    let mut document = ProjectDoc::empty("doc", "Doc");
    document.boards.push(board("board", vec![], 1.6));
    document.mechanical = Some(configuration(
        "board",
        vec![mount(Vec2 { x: -0.0, y: 0.0 }, MountKind::Hole, 2.2, None)],
        0.0,
    ));
    document.hardware = Some(HardwareConfiguration {
        instances: vec![flipped_instance(Some(configuration(
            "board",
            vec![mount(Vec2 { x: 0.0, y: 0.0 }, MountKind::Hole, 2.2, None)],
            0.0,
        )))],
        ..HardwareConfiguration::default()
    });

    let projected = project_closure_clearance(&document, &mounting_hole_template()).unwrap();
    let generated = projected
        .parts
        .iter()
        .filter(|part| part.id.starts_with(PART_PREFIX))
        .collect::<Vec<_>>();
    assert_eq!(generated.len(), 1);
    assert_eq!(generated[0].id, "case-closure/board/0.00000/0.00000");
}

#[test]
fn suspension_hole_mounts_project_pcb_holes_for_tray_and_rigid() {
    let mut document = ProjectDoc::empty("doc", "Doc");
    document.outline.push(OutlineFeature::Rect {
        anchor_part_id: None,
        id: "outline".into(),
        center: Vec2 { x: 10.0, y: 10.0 },
        size: Vec2 { x: 20.0, y: 20.0 },
        radius: 0.0,
        rotation: None,
        operation: Operation::Add,
    });
    document.boards.push(board("board", vec![], 1.6));
    document.boards[0].outline_ids = vec!["outline".into()];
    let mut tray = configuration("board", vec![], 0.2);
    tray.architecture = EnclosureArchitecture::default();
    tray.closure_mounts = Some(vec![]);
    tray.mounts = vec![mount(
        Vec2 { x: 2.0, y: 3.0 },
        MountKind::Hole,
        2.2,
        Some(4.8),
    )];
    document.mechanical = Some(tray);
    let contours = [Contour {
        hole: false,
        points: vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 20.0, y: 0.0 },
            Vec2 { x: 20.0, y: 20.0 },
            Vec2 { x: 0.0, y: 20.0 },
        ],
    }];
    assert!(
        unsaved_pcb_holes(&document, document.mechanical.as_ref().unwrap(), &contours).is_some()
    );
    let projected_tray = project_closure_clearance(&document, &mounting_hole_template()).unwrap();
    let tray_part = projected_tray
        .parts
        .iter()
        .find(|part| part.id.starts_with(PART_PREFIX))
        .unwrap();
    assert_eq!(
        projected_tray
            .definitions
            .iter()
            .find(|def| def.id == tray_part.definition_id)
            .unwrap()
            .pads[0]
            .drill,
        Some(2.2)
    );
    assert!(
        unsaved_pcb_holes(
            &projected_tray,
            projected_tray.mechanical.as_ref().unwrap(),
            &contours
        )
        .is_none()
    );

    let mut rigid = configuration("board", vec![], 0.2);
    rigid.closure_mounts = Some(vec![]);
    rigid.mounts = vec![mount(
        Vec2 { x: 4.0, y: 5.0 },
        MountKind::Hole,
        2.2,
        Some(4.8),
    )];
    document.mechanical = Some(rigid);
    let projected_rigid = project_closure_clearance(&document, &mounting_hole_template()).unwrap();
    let rigid_part = projected_rigid
        .parts
        .iter()
        .find(|part| part.id.starts_with(PART_PREFIX))
        .unwrap();
    assert_eq!(
        projected_rigid
            .definitions
            .iter()
            .find(|def| def.id == rigid_part.definition_id)
            .unwrap()
            .pads[0]
            .drill,
        Some(5.2)
    );
}
