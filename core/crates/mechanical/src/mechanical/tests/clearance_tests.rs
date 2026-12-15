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

// --- Wave 1A: universal MCU mounts, separate occupancy, under-MCU corridor ---

use boardstudio_core_mechanical_base::mechanical::part_mount;
use std::collections::HashMap;

fn vgroup(id: &str, x: f64, y0: f64, count: u32) -> SocketContactGroup {
    SocketContactGroup {
        id: id.into(),
        pad_ids: Vec::new(),
        positions: (0..count)
            .map(|i| Vec2 {
                x,
                y: y0 + f64::from(i) * 2.54,
            })
            .collect(),
        pitch_mm: 2.54,
        orientation_deg: 90.0,
        spacing_mm: None,
        populated_count: count,
        construction: SocketConstruction::Strip,
        requirement: SocketRequirement::Required,
    }
}

fn mount_for(
    document: &ProjectDoc,
    part: &Part,
    definition: &PartDefinition,
) -> Result<part_mount::ResolvedPartMount, String> {
    let definitions: HashMap<_, _> = document
        .definitions
        .iter()
        .map(|def| (def.id.as_str(), def))
        .collect();
    // Test docs have no half-frames, so the stored pose is already evaluated.
    part_mount::resolve_part_mount(
        document,
        "board",
        part,
        definition,
        &definitions,
        document.boards[0].thickness,
    )
}

fn controller_with_layout(id: &str, layout: SocketLayout) -> PartDefinition {
    let mut definition = definition(id, "controller", None);
    let mut profile = profile(id);
    profile.socket_layout = Some(layout);
    definition.mechanical_profile = Some(profile);
    definition
}

#[test]
fn wave1a_unified_mount_resolves_arbitrary_contact_groups() {
    let extra = SocketContactGroup {
        id: "extra".into(),
        pad_ids: Vec::new(),
        positions: [(0.0, 10.16), (2.54, 10.16), (5.08, 10.16)]
            .map(|(x, y)| Vec2 { x, y })
            .to_vec(),
        pitch_mm: 2.54,
        orientation_deg: 0.0,
        spacing_mm: None,
        populated_count: 3,
        construction: SocketConstruction::Strip,
        requirement: SocketRequirement::Optional,
    };
    for (label, groups, expected) in [
        (
            "2x12",
            vec![
                vgroup("left", -7.62, -12.7, 12),
                vgroup("right", 7.62, -12.7, 12),
            ],
            vec![12, 12],
        ),
        (
            "2x14",
            vec![
                vgroup("left", -7.62, -12.7, 14),
                vgroup("right", 7.62, -12.7, 14),
            ],
            vec![14, 14],
        ),
        (
            "2x20",
            vec![
                vgroup("left", -7.62, -12.7, 20),
                vgroup("right", 7.62, -12.7, 20),
            ],
            vec![20, 20],
        ),
        (
            "1x10+1x12",
            vec![
                vgroup("left", -7.62, -12.7, 10),
                vgroup("right", 7.62, -12.7, 12),
            ],
            vec![10, 12],
        ),
        (
            "2x12+optional3",
            vec![
                vgroup("left", -7.62, -12.7, 12),
                vgroup("right", 7.62, -12.7, 12),
                extra,
            ],
            vec![12, 12, 3],
        ),
    ] {
        let layout = SocketLayout { groups };
        layout.validate().unwrap();
        let definition = controller_with_layout("mcu", layout);
        let mut part = part_at("mcu", "mcu", 20.0, 30.0);
        part.set_socket_kind(Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::MillMax315,
            mcu_pin: McuPinPreset::MachinedRoundPin,
        }));
        let document = switch_document(vec![part.clone()], vec![definition.clone()]);
        let mount = mount_for(&document, &document.parts[0], &definition).unwrap();
        assert_close(mount.standoff_mm(), 2.41);
        assert_close(mount.seating_plane_z(), 2.41);
        assert_eq!(mount.groups().len(), expected.len(), "{label}");
        for (group, count) in mount.groups().iter().zip(expected.iter()) {
            assert_eq!(
                group.positions_footprint.len(),
                *count as usize,
                "{label} {}",
                group.id
            );
            assert_eq!(group.positions_board.len(), *count as usize, "{label}");
        }
        // Separate occupancy per group: one housing strip plus discrete
        // pins + tails per populated contact, no carrier for machined
        // pins, no solid block under the MCU.
        let occupancy = part_mount::occupancy_volumes(&mount);
        let expected_volumes: usize = expected.iter().map(|count| 1 + 2 * (*count as usize)).sum();
        assert_eq!(occupancy.len(), expected_volumes, "{label} occupancy");
        // Pins stay discrete 1.0 mm squares, one per populated contact.
        let pins: Vec<_> = occupancy
            .iter()
            .filter(|volume| volume.id.contains(":pins:"))
            .collect();
        let expected_pins: usize = expected.iter().map(|count| *count as usize).sum();
        assert_eq!(pins.len(), expected_pins, "{label} pins");
        for pin in pins {
            let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
            let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for at in &pin.opening.points {
                min_x = min_x.min(at.x);
                max_x = max_x.max(at.x);
                min_y = min_y.min(at.y);
                max_y = max_y.max(at.y);
            }
            assert_close(max_x - min_x, part_mount::PIN_BODY_MM);
            assert_close(max_y - min_y, part_mount::PIN_BODY_MM);
        }
        assert!(
            occupancy
                .iter()
                .all(|volume| volume.purpose == ObstaclePurpose::Protected),
            "{label} purposes"
        );
    }
}

#[test]
fn wave1a_mount_faces_cover_back_reverse_mirror_and_stack() {
    use super::super::{MechanicalResolver, empty_assembly};
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    for (side, reverse, top, seating) in [
        (Side::Front, false, true, 5.0),
        (Side::Back, false, false, -6.6),
        (Side::Front, true, false, -6.6),
        (Side::Back, true, true, 5.0),
    ] {
        let mut part = part_at("mcu", &nano.id, 20.0, 30.0);
        part.side = side.clone();
        part.set_socket_kind(Some(SocketKind::PinHeader));
        part.generator_parameters = Some(
            [("reverse_mount".into(), Value::Bool(reverse))]
                .into_iter()
                .collect(),
        );
        let document = switch_document(vec![part], vec![nano.clone()]);
        let mount = mount_for(&document, &document.parts[0], &nano).unwrap();
        assert_eq!(
            mount.mounting_face() == crate::mechanical::keepouts::Band::PcbTop,
            top
        );
        assert_close(mount.seating_plane_z(), seating);
        assert_close(mount.board_offset_mm(), 5.0);
        // Unified USB datum: 3.75 mm above/below the seating plane.
        let expected_usb = if top { seating + 3.75 } else { seating - 3.75 };
        assert_close(mount.usb_center_z().unwrap(), expected_usb);
        assert_eq!(mount.usb_interface_id(), Some("usb-c"));
        // Back sides mirror X: the footprint-left row lands on +X in board frame.
        let left = mount
            .groups()
            .iter()
            .find(|group| group.id == "left")
            .unwrap();
        let expected_x = if matches!(side, Side::Back) {
            20.0 + 7.62
        } else {
            20.0 - 7.62
        };
        assert_close(left.positions_board[0].x, expected_x);
        assert_eq!(left.pad_ids.len(), left.positions_board.len());
        assert_eq!(left.pad_ids[0], "pad-0");
    }

    // Mirrored split halves resolve the parent in the child's namespace.
    let view = catalogue_part("ceoloide/display_nice_view");
    let original = part_at("mcu", &nano.id, 20.0, 30.0);
    let mut mirrored = part_at("5/right/part/mcu", &nano.id, 50.0, 30.0);
    mirrored.set_socket_kind(Some(SocketKind::MillMaxLow));
    let mut display = part_at("5/right/part/display", &view.id, 50.0, 30.0);
    display.set_stacked_on(Some(PartStackSpec {
        parent_part_id: original.id.clone(),
        clearance_z_mm: 0.5,
    }));
    let document = switch_document(
        vec![original, mirrored, display],
        vec![nano.clone(), view.clone()],
    );
    let mount = mount_for(&document, &document.parts[1], &nano).unwrap();
    assert_close(mount.board_offset_mm(), 2.5);
    let stacked = mount_for(&document, &document.parts[2], &view).unwrap();
    assert_close(stacked.board_offset_mm(), 2.5 + 4.8 + 0.5);
    // The resolver geometry agrees with the pure mount.
    let config = rigid_configuration("board");
    let contours = [rectangle(0.0, 0.0, 100.0, 70.0)];
    let mut resolver = MechanicalResolver {
        document: &document,
        config: &config,
        result: empty_assembly(document.revision, &contours),
    };
    let placement = resolver.prepare_placement(&document.boards[0], &contours, &contours);
    let (_, volume) = placement
        .part_geometry
        .component_volumes
        .iter()
        .find(|(id, _)| id == "5/right/part/display")
        .unwrap();
    assert_close(volume.z, 2.5 + 4.8 + 0.5);
}

#[test]
fn wave1a_legacy_sockets_keep_exact_datums_without_new_hardware() {
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    for (socket, standoff, housing, carrier, pins) in [
        (SocketKind::Direct, 0.0, 0.0, false, false),
        (SocketKind::MillMaxLow, 2.5, 0.0, false, false),
        (SocketKind::PinHeader, 5.0, 0.0, false, false),
        (
            SocketKind::Custom { height_mm: 3.5 },
            3.5,
            0.0,
            false,
            false,
        ),
        (
            SocketKind::Assembly {
                pcb: PcbSocketPreset::MillMax315,
                mcu_pin: McuPinPreset::MachinedRoundPin,
            },
            2.41,
            1.80,
            false,
            true,
        ),
        (
            SocketKind::Assembly {
                pcb: PcbSocketPreset::FemaleHeader254,
                mcu_pin: McuPinPreset::SquareHeaderPin,
            },
            5.0,
            5.0,
            true,
            true,
        ),
    ] {
        socket.validate().unwrap();
        assert_close(socket.standoff_height_mm(), standoff);
        assert_close(part_mount::housing_height_mm(socket), housing);
        assert_eq!(part_mount::has_carrier(socket), carrier);
        assert_eq!(part_mount::has_pins(socket), pins);
        let mut part = part_at("mcu", &nano.id, 20.0, 30.0);
        part.set_socket_kind(Some(socket));
        let document = switch_document(vec![part], vec![nano.clone()]);
        let mount = mount_for(&document, &document.parts[0], &nano).unwrap();
        assert_close(mount.standoff_mm(), standoff);
        assert_eq!(
            mount.has_hardware(),
            matches!(socket, SocketKind::Assembly { .. })
        );
        assert_eq!(
            part_mount::occupancy_volumes(&mount).is_empty(),
            !matches!(socket, SocketKind::Assembly { .. })
        );
    }
    // Explicit Direct overrides a socketed definition to zero without hardware;
    // an unset instance inherits the definition default.
    let mut socketed = nano.clone();
    socketed.id = "socketed".into();
    let mut profile = profile("socketed");
    profile.socket = Some(SocketKind::PinHeader);
    socketed.mechanical_profile = Some(profile);
    let mut direct = part_at("direct", "socketed", 20.0, 30.0);
    direct.set_socket_kind(Some(SocketKind::Direct));
    let doc = switch_document(vec![direct], vec![socketed.clone()]);
    let mount = mount_for(&doc, &doc.parts[0], &socketed).unwrap();
    assert_close(mount.standoff_mm(), 0.0);
    assert!(part_mount::occupancy_volumes(&mount).is_empty());
    let inherited = part_at("inherited", "socketed", 20.0, 30.0);
    let doc = switch_document(vec![inherited], vec![socketed]);
    let mount = mount_for(&doc, &doc.parts[0], &doc.definitions[0]).unwrap();
    assert_close(mount.standoff_mm(), 5.0);
    assert!(part_mount::occupancy_volumes(&mount).is_empty());
    // Oversize custom housings clamp to the seating plane for occupancy.
    let custom = SocketKind::Assembly {
        pcb: PcbSocketPreset::Custom {
            housing_height_mm: 4.0,
            seating_datum_mm: 3.2,
        },
        mcu_pin: McuPinPreset::MachinedRoundPin,
    };
    assert_close(part_mount::housing_height_mm(custom), 4.0);
    let mut part = part_at("mcu", &nano.id, 20.0, 30.0);
    part.set_socket_kind(Some(custom));
    let document = switch_document(vec![part], vec![nano]);
    let mount = mount_for(&document, &document.parts[0], &document.definitions[0]).unwrap();
    let housing = part_mount::occupancy_volumes(&mount)
        .into_iter()
        .find(|volume| volume.id.contains(":housing:"))
        .unwrap();
    assert_close(housing.opening.height, 3.2);
}

#[test]
fn wave1a_invalid_mounts_fail_before_geometry() {
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    // Invalid socket values and unparsable specs.
    let mut bad_height = part_at("mcu", &nano.id, 20.0, 30.0);
    bad_height.set_socket_kind(Some(SocketKind::Custom { height_mm: -0.5 }));
    let doc = switch_document(vec![bad_height], vec![nano.clone()]);
    assert!(mount_for(&doc, &doc.parts[0], &nano).is_err());
    let mut bogus = part_at("mcu", &nano.id, 20.0, 30.0);
    bogus.properties = Some(
        [("socket".into(), serde_json::json!({"kind": "bogus"}))]
            .into_iter()
            .collect(),
    );
    let doc = switch_document(vec![bogus], vec![nano.clone()]);
    assert!(
        mount_for(&doc, &doc.parts[0], &nano)
            .unwrap_err()
            .contains("invalid socket")
    );
    // Invalid authored layouts fail with the part blamed.
    for (label, groups) in [
        ("empty", vec![]),
        (
            "duplicate",
            vec![
                vgroup("row", -7.62, -12.7, 2),
                vgroup("row", 7.62, -12.7, 2),
            ],
        ),
        (
            "overpopulated",
            vec![SocketContactGroup {
                populated_count: 3,
                ..vgroup("row", -7.62, -12.7, 2)
            }],
        ),
        (
            "required-empty",
            vec![SocketContactGroup {
                populated_count: 0,
                ..vgroup("row", -7.62, -12.7, 2)
            }],
        ),
    ] {
        let definition = controller_with_layout("mcu", SocketLayout { groups });
        let part = part_at("mcu", "mcu", 20.0, 30.0);
        let document = switch_document(vec![part], vec![definition.clone()]);
        assert!(
            mount_for(&document, &document.parts[0], &definition).is_err(),
            "{label}"
        );
    }
    // Invalid stacks (cycle, missing parent, opposite faces) fail.
    let mut first = part_at("first", &nano.id, 30.0, 30.0);
    let mut second = part_at("second", &nano.id, 60.0, 30.0);
    second.set_stacked_on(Some(PartStackSpec {
        parent_part_id: "first".into(),
        clearance_z_mm: 0.0,
    }));
    first.set_stacked_on(Some(PartStackSpec {
        parent_part_id: "second".into(),
        clearance_z_mm: 0.0,
    }));
    let doc = switch_document(vec![first, second], vec![nano.clone()]);
    assert!(
        mount_for(&doc, &doc.parts[0], &nano)
            .unwrap_err()
            .contains("cycle")
    );
    let mut orphan = part_at("orphan", &nano.id, 30.0, 30.0);
    orphan.set_stacked_on(Some(PartStackSpec {
        parent_part_id: "missing".into(),
        clearance_z_mm: 0.0,
    }));
    let doc = switch_document(vec![orphan], vec![nano.clone()]);
    assert!(
        mount_for(&doc, &doc.parts[0], &nano)
            .unwrap_err()
            .contains("missing")
    );
    let mut top = part_at("top", &nano.id, 30.0, 30.0);
    let mut bottom = part_at("bottom", &nano.id, 30.0, 30.0);
    bottom.side = Side::Back;
    top.set_stacked_on(Some(PartStackSpec {
        parent_part_id: "bottom".into(),
        clearance_z_mm: 0.0,
    }));
    let doc = switch_document(vec![top, bottom], vec![nano]);
    assert!(
        mount_for(&doc, &doc.parts[0], &doc.definitions[0])
            .unwrap_err()
            .contains("opposite")
    );
}

const PAIRED_HEADER: SocketKind = SocketKind::Assembly {
    pcb: PcbSocketPreset::FemaleHeader254,
    mcu_pin: McuPinPreset::SquareHeaderPin,
};

#[test]
fn wave1a_separate_occupancy_keeps_the_under_mcu_corridor_free() {
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    let mut part = part_at("mcu", &nano.id, 20.0, 30.0);
    part.set_socket_kind(Some(PAIRED_HEADER));
    let document = switch_document(vec![part], vec![nano]);
    let mount = mount_for(&document, &document.parts[0], &document.definitions[0]).unwrap();
    // Two strips × (housing + carrier) plus discrete pins + tails per
    // populated contact; no solid under-MCU block.
    let occupancy = part_mount::occupancy_volumes(&mount);
    assert_eq!(occupancy.len(), 2 + 2 + 24 + 24);
    // The retained carrier tiles the seating side of the standoff without
    // overlapping the support-side housing.
    let housings: Vec<_> = occupancy
        .iter()
        .filter(|volume| volume.id.contains(":housing:"))
        .collect();
    let carriers: Vec<_> = occupancy
        .iter()
        .filter(|volume| volume.id.contains(":carrier:"))
        .collect();
    assert_eq!(housings.len(), 2);
    assert_eq!(carriers.len(), 2);
    for (housing, carrier) in housings.iter().zip(carriers.iter()) {
        assert_close(housing.opening.z, 0.0);
        assert_close(housing.opening.height, 5.0 - part_mount::CARRIER_HEIGHT_MM);
        assert_close(carrier.opening.z, 5.0 - part_mount::CARRIER_HEIGHT_MM);
        assert_close(carrier.opening.height, part_mount::CARRIER_HEIGHT_MM);
        assert_close(
            housing.opening.z + housing.opening.height,
            carrier.opening.z,
        );
    }
    let corridor = part_mount::under_mcu_corridor(&mount, &document.parts[0]).unwrap();
    assert_close(corridor.height_mm, 5.0);
    assert_eq!(corridor.z_range, (0.0, 5.0));
    for (actual, expected) in corridor.polygon_footprint.iter().zip([
        Vec2 {
            x: -6.35,
            y: -15.24,
        },
        Vec2 { x: 6.35, y: -15.24 },
        Vec2 { x: 6.35, y: 12.7 },
        Vec2 { x: -6.35, y: 12.7 },
    ]) {
        assert_close(actual.x, expected.x);
        assert_close(actual.y, expected.y);
    }
    // The corridor center clears every per-group strip.
    let center = Vec2 { x: 20.0, y: 28.73 };
    assert!(polygon_contains(&corridor.polygon_board, center));
    assert!(
        occupancy
            .iter()
            .all(|volume| !polygon_contains(&volume.opening.points, center)),
        "corridor center must clear all strips"
    );
    // A thin-cell footprint in the corridor overlaps no housing.
    let cell = rectangle(15.0, 26.0, 25.0, 36.0);
    assert!(
        occupancy
            .iter()
            .filter(|volume| volume.id.contains(":housing:"))
            .all(|volume| !crate::geometry2d::overlaps(&cell.points, &volume.opening.points))
    );
}

#[test]
fn wave1a_authored_clearances_ride_the_socket_stack() {
    use super::super::{MechanicalResolver, empty_assembly};
    let mut definition = definition("tall", "custom", None);
    definition.courtyard = rectangle(-1.0, -1.0, 1.0, 1.0).points;
    for (socket, side, expected_z) in [
        (SocketKind::Direct, Side::Front, 0.0),
        (SocketKind::PinHeader, Side::Front, 5.0),
        (SocketKind::PinHeader, Side::Back, -5.0),
    ] {
        let mut part = part_at("tall-part", "tall", 20.0, 20.0);
        part.side = side.clone();
        part.set_socket_kind(Some(socket));
        let document = switch_document(vec![part], vec![definition.clone()]);
        let mut config = rigid_configuration("board");
        let mut profile = profile("tall");
        profile.clearance_volumes = Some(vec![CaseOpening {
            points: rectangle(-0.5, -0.5, 0.5, 0.5).points,
            z: 0.0,
            height: 2.0,
        }]);
        config.profiles = vec![profile];
        let contours = [rectangle(0.0, 0.0, 40.0, 40.0)];
        let mut resolver = MechanicalResolver {
            document: &document,
            config: &config,
            result: empty_assembly(document.revision, &contours),
        };
        let placement = resolver.prepare_placement(&document.boards[0], &contours, &contours);
        let (_, volume) = placement
            .part_geometry
            .component_volumes
            .iter()
            .find(|(id, _)| id == "tall-part")
            .unwrap();
        assert_close(volume.z, expected_z);
        assert_close(volume.height, 2.0);
    }
}

#[test]
fn socket_layout_merges_placement_overrides_without_changing_library_contacts() {
    let mut nano = catalogue_part("ceoloide/mcu_nice_nano");
    nano.generator.as_mut().unwrap().parameters = [
        ("reversible".into(), Value::Bool(true)),
        ("only_required_jumpers".into(), Value::Bool(true)),
        ("include_extra_pins".into(), Value::Bool(false)),
    ]
    .into();
    let mut part = part_at("mcu", &nano.id, 20.0, 30.0);
    part.generator_parameters = Some([("include_extra_pins".into(), Value::Bool(true))].into());
    let placed = part_mount::resolve_socket_layout(&part, &nano)
        .unwrap()
        .unwrap();
    // Five extras require both the instance opt-in and the two library flags.
    let extra = placed.groups.iter().find(|g| g.id == "extra").unwrap();
    assert_eq!(extra.positions.len(), 5);
    assert_eq!(extra.requirement, SocketRequirement::Optional);
    let (library, source) = part_mount::select_socket_layout(&nano, None);
    assert_eq!(source, part_mount::LayoutSource::Generator);
    assert!(library.unwrap().groups.iter().all(|g| g.id != "extra"));
}

#[test]
fn wave1a_custom_imports_auto_group_through_holes() {
    fn tht(id: &str, x: f64, y: f64, drill: f64, size: f64, plated: Option<bool>) -> Pad {
        Pad {
            id: id.into(),
            number: id.into(),
            at: Vec2 { x, y },
            size: Vec2 { x: size, y: size },
            shape: PadShape::Circle,
            drill: Some(drill),
            plated,
            side: None,
            rotation: None,
            net_id: None,
        }
    }
    let mut pads = Vec::new();
    for row in 0..12 {
        #[allow(clippy::cast_precision_loss)]
        let y = -12.7 + (row as f64) * 2.54;
        pads.push(tht(&format!("l{row}"), -7.62, y, 1.0, 1.7, None));
        pads.push(tht(&format!("r{row}"), 7.62, y, 1.0, 1.7, None));
    }
    // Jumper-scale vias, an NPTH hole, and an SMD pad never qualify.
    pads.push(tht("via-l", -3.4, 0.0, 0.4, 0.8, None));
    pads.push(tht("via-r", 3.4, 0.0, 0.4, 0.8, None));
    pads.push(tht("hole", 0.0, -20.0, 3.0, 4.0, Some(false)));
    pads.push(Pad {
        id: "smd".into(),
        number: "smd".into(),
        at: Vec2 { x: 0.0, y: 20.0 },
        size: Vec2 { x: 2.0, y: 2.0 },
        shape: PadShape::Rect,
        drill: None,
        plated: None,
        side: None,
        rotation: None,
        net_id: None,
    });
    let mut definition = definition("imported", "controller", None);
    definition.pads = pads;
    let layout = definition.auto_socket_layout().unwrap();
    layout.validate().unwrap();
    assert_eq!(layout.groups.len(), 2);
    assert!(
        layout
            .groups
            .iter()
            .all(|group| group.populated_count == 12)
    );
    assert!(
        layout
            .groups
            .iter()
            .flat_map(|group| group.pad_ids.iter())
            .all(|id| !["via-l", "via-r", "hole", "smd"].contains(&id.as_str()))
    );
    let mut part = part_at("mcu", "imported", 20.0, 30.0);
    part.set_socket_kind(Some(SocketKind::Assembly {
        pcb: PcbSocketPreset::MillMax315,
        mcu_pin: McuPinPreset::MachinedRoundPin,
    }));
    let document = switch_document(vec![part], vec![definition.clone()]);
    let mount = mount_for(&document, &document.parts[0], &definition).unwrap();
    assert_eq!(mount.groups().len(), 2);
    assert_eq!(
        part_mount::occupancy_volumes(&mount).len(),
        2 * (1 + 12 + 12)
    );
}

#[test]
fn wave1a_gaps_optionals_and_individual_builds_split_correctly() {
    // A central gap splits one strip into two housings.
    let gapped = SocketContactGroup {
        id: "row".into(),
        pad_ids: Vec::new(),
        positions: [-12.7, -10.16, -7.62, 7.62, 10.16, 12.7]
            .map(|y| Vec2 { x: -7.62, y })
            .to_vec(),
        pitch_mm: 2.54,
        orientation_deg: 90.0,
        spacing_mm: None,
        populated_count: 6,
        construction: SocketConstruction::Strip,
        requirement: SocketRequirement::Required,
    };
    // A disabled optional group contributes no geometry.
    let disabled = SocketContactGroup {
        id: "extra".into(),
        pad_ids: Vec::new(),
        positions: [(0.0, 10.16), (2.54, 10.16), (5.08, 10.16)]
            .map(|(x, y)| Vec2 { x, y })
            .to_vec(),
        pitch_mm: 2.54,
        orientation_deg: 0.0,
        spacing_mm: None,
        populated_count: 0,
        construction: SocketConstruction::Strip,
        requirement: SocketRequirement::Optional,
    };
    // Individual builds emit one receptacle per position.
    let individual = SocketContactGroup {
        id: "single".into(),
        pad_ids: Vec::new(),
        positions: [(0.0, 0.0), (2.54, 0.0), (5.08, 0.0)]
            .map(|(x, y)| Vec2 { x, y })
            .to_vec(),
        pitch_mm: 2.54,
        orientation_deg: 0.0,
        spacing_mm: None,
        populated_count: 3,
        construction: SocketConstruction::Individual,
        requirement: SocketRequirement::Required,
    };
    let layout = SocketLayout {
        groups: vec![gapped, disabled, individual],
    };
    layout.validate().unwrap();
    let definition = controller_with_layout("mcu", layout);
    let mut part = part_at("mcu", "mcu", 0.0, 0.0);
    part.set_socket_kind(Some(PAIRED_HEADER));
    let document = switch_document(vec![part], vec![definition.clone()]);
    let mount = mount_for(&document, &document.parts[0], &definition).unwrap();
    assert_eq!(
        mount.groups().len(),
        2,
        "disabled optional contributes nothing"
    );
    let row = mount
        .groups()
        .iter()
        .find(|group| group.id == "row")
        .unwrap();
    assert_eq!(row.housing_board.len(), 2, "central gap splits the strip");
    let single = mount
        .groups()
        .iter()
        .find(|group| group.id == "single")
        .unwrap();
    assert_eq!(
        single.housing_board.len(),
        3,
        "individual emits per-position"
    );
    // Housing occupancy follows the split: 2 + 3 strips.
    let housing = part_mount::occupancy_volumes(&mount)
        .into_iter()
        .filter(|volume| volume.id.contains(":housing:"))
        .count();
    assert_eq!(housing, 5);
}

#[test]
fn wave1a_stacked_child_occupancy_anchors_to_the_elevated_support_face() {
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    // Parent: MillMaxLow socket (2.5) + 4.8 controller + 0.5 gap = 7.8.
    // Child: paired header socket (5.0) with two 2-contact groups.
    let layout = SocketLayout {
        groups: vec![
            vgroup("left", -7.62, -12.7, 2),
            vgroup("right", 7.62, -12.7, 2),
        ],
    };
    layout.validate().unwrap();
    let child_def = controller_with_layout("child-mcu", layout);
    for (side, top) in [(Side::Front, true), (Side::Back, false)] {
        let mut parent = part_at("parent", &nano.id, 20.0, 30.0);
        parent.side = side.clone();
        parent.set_socket_kind(Some(SocketKind::MillMaxLow));
        let mut child = part_at("child", "child-mcu", 20.0, 30.0);
        child.side = side;
        child.set_socket_kind(Some(PAIRED_HEADER));
        child.set_stacked_on(Some(PartStackSpec {
            parent_part_id: "parent".into(),
            clearance_z_mm: 0.5,
        }));
        let document = switch_document(vec![parent, child], vec![nano.clone(), child_def.clone()]);
        let pcb = document.boards[0].thickness;
        let mount = mount_for(&document, &document.parts[1], &child_def).unwrap();
        assert_close(mount.board_offset_mm(), 2.5 + 4.8 + 0.5 + 5.0);
        let (support, seating) = if top {
            (7.8, 12.8)
        } else {
            (-pcb - 7.8, -pcb - 12.8)
        };
        assert_close(mount.support_face_z(), support);
        assert_close(mount.seating_plane_z(), seating);
        let occupancy = part_mount::occupancy_volumes(&mount);
        // Two groups × (housing + carrier + 2 pins + 2 tails).
        assert_eq!(occupancy.len(), 2 * (1 + 1 + 2 + 2));
        let housing_h = 5.0 - part_mount::CARRIER_HEIGHT_MM;
        for volume in occupancy.iter().filter(|v| v.id.contains(":housing:")) {
            assert_close(
                volume.opening.z,
                if top { support } else { support - housing_h },
            );
            assert_close(volume.opening.height, housing_h);
        }
        for volume in occupancy.iter().filter(|v| v.id.contains(":carrier:")) {
            assert_close(
                volume.opening.z,
                if top {
                    seating - part_mount::CARRIER_HEIGHT_MM
                } else {
                    seating
                },
            );
            assert_close(volume.opening.height, part_mount::CARRIER_HEIGHT_MM);
        }
        let protrusion = part_mount::pin_protrusion_mm(PAIRED_HEADER);
        let pin_top = seating + part_mount::MCU_BOARD_THICKNESS_MM + protrusion;
        let pin_bottom = seating - part_mount::MCU_BOARD_THICKNESS_MM - protrusion;
        for volume in occupancy.iter().filter(|v| v.id.contains(":pins:")) {
            assert_close(volume.opening.z, if top { support } else { pin_bottom });
            assert_close(
                volume.opening.z + volume.opening.height,
                if top { pin_top } else { support },
            );
        }
        for volume in occupancy.iter().filter(|v| v.id.contains(":tails:")) {
            assert_close(
                volume.opening.z,
                if top {
                    support - pcb - part_mount::TAIL_PROTRUSION_MM
                } else {
                    support + pcb
                },
            );
            assert_close(volume.opening.height, part_mount::TAIL_PROTRUSION_MM);
        }
        // Housing and carrier tile the standoff with no overlap.
        let housing = occupancy
            .iter()
            .find(|v| v.id.contains(":housing:"))
            .unwrap();
        let carrier = occupancy
            .iter()
            .find(|v| v.id.contains(":carrier:"))
            .unwrap();
        if top {
            assert_close(
                housing.opening.z + housing.opening.height,
                carrier.opening.z,
            );
        } else {
            assert_close(
                carrier.opening.z + carrier.opening.height,
                housing.opening.z,
            );
        }
        let corridor = part_mount::under_mcu_corridor(&mount, &document.parts[1]).unwrap();
        assert_close(corridor.height_mm, 5.0);
        let (lo, hi) = corridor.z_range;
        if top {
            assert_close(lo, support);
            assert_close(hi, seating);
        } else {
            assert_close(lo, seating);
            assert_close(hi, support);
        }
    }
}
