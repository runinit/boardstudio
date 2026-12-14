//! The manual battery toggle places a clear envelope and regenerates a deeper case.
use super::*;
use crate::geometry2d::polygon_within_contours;
use crate::mechanical::change::{BatteryChange, MechanicalChange};
use crate::mechanical::inputs::effective_document;
use crate::mechanical::part_geometry::battery_keepout;
use crate::mechanical::{effective_inputs, resolve};
use crate::model::{
    HardwareTransport, McuPinPreset, MechanicalConstructionOwnership, PcbSocketPreset, Severity,
    Side, SocketConstruction, SocketContactGroup, SocketKind, SocketLayout, SocketRequirement,
    Vec2,
};
use crate::test_support::*;
use serde_json::json;

fn rect(id: &str, x: f64, y: f64, width: f64, height: f64) -> OutlineFeature {
    OutlineFeature::Rect {
        anchor_part_id: None,
        id: id.into(),
        center: Vec2 { x, y },
        size: Vec2 {
            x: width,
            y: height,
        },
        radius: 0.0,
        rotation: None,
        operation: Operation::Add,
    }
}

fn mx() -> PartDefinition {
    let mut definition = generator_definition("mx", "ceoloide/switch_mx", json!({"hotswap": true}));
    definition.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    definition
}

/// A board whose outline islands never cover the origin, with one hotswap switch
/// at each island's center so the old origin-pinned envelope could fit nowhere.
fn outlined(islands: &[(f64, f64)], mechanical: Option<MechanicalConfiguration>) -> ProjectDoc {
    let mut document = ProjectDoc::empty("doc", "Fixture");
    let mut outline_ids = Vec::new();
    for (index, (x, y)) in islands.iter().enumerate() {
        let id = format!("outline-{index}");
        document.outline.push(rect(&id, *x, *y, 80.0, 60.0));
        outline_ids.push(id);
        document
            .parts
            .push(part_at(&format!("key-{index}"), "mx", *x, *y));
    }
    let part_ids = document.parts.iter().map(|part| part.id.clone()).collect();
    document.boards.push(board("board", part_ids, 1.6));
    document.boards[0].outline_ids = outline_ids;
    document.definitions.push(mx());
    document.mechanical = mechanical;
    document
}

fn enable_battery(document: &mut ProjectDoc, target: MechanicalTarget) -> MechanicalBattery {
    apply(
        document,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::Battery(BatteryChange::SetEnabled(true)),
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )
    .unwrap();
    effective_inputs(document, &[], &target)
        .unwrap()
        .configuration
        .battery
        .expect("the toggle adds a battery envelope")
}

fn resolved(
    document: &ProjectDoc,
    target: &MechanicalTarget,
) -> (MechanicalAssembly, Vec<Contour>) {
    let (effective, contours) = effective_document(document, target).unwrap();
    (resolve(&effective, &contours), contours)
}

fn floor(assembly: &MechanicalAssembly) -> f64 {
    assembly
        .stack
        .iter()
        .map(|layer| layer.z)
        .fold(f64::INFINITY, f64::min)
}

/// Adds a battery and checks the clean regenerated case is deeper than before.
fn assert_battery_regenerates_case(mut document: ProjectDoc, target: MechanicalTarget) {
    let (before, contours) = resolved(&document, &target);
    let battery = enable_battery(&mut document, target.clone());

    assert!(
        polygon_within_contours(&battery_keepout(&battery, 0.4), &contours),
        "the envelope {battery:?} must sit inside the board outline"
    );
    assert_eq!(battery.size.z, 6.0);
    let (after, _) = resolved(&document, &target);
    let errors = after
        .diagnostics
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect::<Vec<_>>();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert!(!after.generation_blocked);
    assert!(
        after.case.bodies.iter().any(|body| body.body.id != "pcb"),
        "the enclosure bodies regenerate"
    );
    let layer = after
        .stack
        .iter()
        .find(|layer| layer.id == "battery")
        .expect("a battery layer");
    assert_eq!(layer.thickness, 6.0);
    assert!(
        floor(&after) <= -1.6 - 6.0 + 1e-9 && floor(&after) < floor(&before),
        "the case floor drops below the battery: {} -> {}",
        floor(&before),
        floor(&after)
    );
}

fn board_target() -> MechanicalTarget {
    MechanicalTarget::Board {
        board_id: "board".into(),
    }
}

#[test]
fn a_battery_on_a_board_away_from_the_origin_lands_inside_its_outline() {
    let mut configuration = edit_configuration();
    configuration.closure_mounts = None;
    assert_battery_regenerates_case(
        outlined(&[(120.0, 90.0)], Some(configuration)),
        board_target(),
    );
}

#[test]
fn an_automatic_case_battery_lands_inside_one_split_half() {
    // Split 42 style: two islands with the origin in the gap between them.
    assert_battery_regenerates_case(outlined(&[(-60.0, 0.0), (60.0, 0.0)], None), board_target());
}

#[test]
fn a_flipped_half_places_its_battery_in_its_own_mirrored_outline() {
    let mut document = outlined(&[(80.0, 0.0)], None);
    let mut half = instance(
        "right",
        "board",
        MechanicalConstructionOwnership::Local,
        Some(edit_configuration()),
    );
    half.flipped = true;
    document.hardware = Some(hardware(vec![half], HardwareTransport::Wired));
    let target = MechanicalTarget::Instance {
        instance_id: "right".into(),
    };
    assert_battery_regenerates_case(document.clone(), target.clone());
    assert!(enable_battery(&mut document, target).at.x < 0.0);
}

#[test]
fn a_board_without_a_clear_underside_keeps_the_reference_envelope_at_its_center() {
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 24.0, 24.0)];
    let battery = enable_battery(&mut document, board_target());
    assert_eq!(battery.at, Vec2 { x: 120.0, y: 90.0 });
    assert_eq!(battery.size.x * battery.size.y, 600.0);
}

fn edit(
    document: &mut ProjectDoc,
    target: &MechanicalTarget,
    change: MechanicalChange,
) -> Result<MechanicalBattery, String> {
    apply(
        document,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change,
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )?;
    Ok(effective_inputs(document, &[], target)?
        .configuration
        .battery
        .expect("the battery envelope stays configured"))
}

fn battery_errors(document: &ProjectDoc, target: &MechanicalTarget) -> Vec<String> {
    resolved(document, target)
        .0
        .diagnostics
        .into_iter()
        .filter(|finding| finding.severity == Severity::Error && finding.id.contains("battery"))
        .map(|finding| finding.id)
        .collect()
}

fn move_battery(before: &MechanicalBattery, at: Vec2) -> MechanicalChange {
    let dx = at.x - before.at.x;
    let dy = at.y - before.at.y;
    MechanicalChange::Battery(BatteryChange::SetPlacement {
        at,
        cable_exit: Vec2 {
            x: before.cable_exit.x + dx,
            y: before.cable_exit.y + dy,
        },
        angle_deg: None,
    })
}

fn turn_battery(before: &MechanicalBattery, angle_deg: f64) -> MechanicalChange {
    let next = boardstudio_model::model::normalize_battery_angle_deg(angle_deg);
    MechanicalChange::Battery(BatteryChange::SetPlacement {
        at: before.at,
        cable_exit: crate::mechanical::part_geometry::rotated_battery_exit(before, next),
        angle_deg: Some(angle_deg),
    })
}

#[test]
fn moving_the_battery_carries_its_cable_exit_and_still_resolves() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let before = enable_battery(&mut document, target.clone());
    let offset = |b: &MechanicalBattery| (b.cable_exit.x - b.at.x, b.cable_exit.y - b.at.y);
    let step_x = edit(
        &mut document,
        &target,
        move_battery(
            &before,
            Vec2 {
                x: before.at.x + 3.0,
                y: before.at.y,
            },
        ),
    )
    .unwrap();
    let moved = edit(
        &mut document,
        &target,
        move_battery(
            &step_x,
            Vec2 {
                x: step_x.at.x,
                y: before.at.y - 2.0,
            },
        ),
    )
    .unwrap();
    assert_eq!(
        moved.at,
        Vec2 {
            x: before.at.x + 3.0,
            y: before.at.y - 2.0
        }
    );
    let (dx, dy) = offset(&before);
    let (mx, my) = offset(&moved);
    assert!((dx - mx).abs() < 1e-9 && (dy - my).abs() < 1e-9);
    assert!(battery_errors(&document, &target).is_empty());
}

#[test]
fn rotating_the_battery_swings_the_cable_exit_and_normalizes_the_yaw() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let before = enable_battery(&mut document, target.clone());
    let turned = edit(&mut document, &target, turn_battery(&before, 270.0)).unwrap();
    assert_eq!(turned.angle_deg, -90.0);
    // A quarter turn clockwise carries the exit a quarter turn around the cell origin.
    let (dx, dy) = (
        before.cable_exit.x - before.at.x,
        before.cable_exit.y - before.at.y,
    );
    let (tx, ty) = (
        turned.cable_exit.x - turned.at.x,
        turned.cable_exit.y - turned.at.y,
    );
    assert!(dx.abs() > 1e-6 || dy.abs() > 1e-6, "the exit starts offset");
    assert!(((tx - dy).abs() < 1e-9) && ((ty + dx).abs() < 1e-9));
    assert!(battery_errors(&document, &target).is_empty());
}

#[test]
fn placement_carries_an_optional_normalized_yaw_and_rejects_out_of_range_values() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    enable_battery(&mut document, target.clone());
    let at = Vec2 { x: 110.0, y: 85.0 };
    let cable_exit = Vec2 { x: 127.0, y: 85.0 };
    let placement = |angle_deg| {
        MechanicalChange::Battery(BatteryChange::SetPlacement {
            at,
            cable_exit,
            angle_deg,
        })
    };
    let placed = edit(&mut document, &target, placement(Some(-270.0))).unwrap();
    assert_eq!(placed.angle_deg, 90.0);
    assert!(edit(&mut document, &target, placement(Some(361.0))).is_err());
    let kept = edit(&mut document, &target, placement(None)).unwrap();
    assert_eq!(kept.angle_deg, 90.0);
}

#[test]
fn wedge_recess_toggle_requires_an_envelope_and_updates_the_cell() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let before = enable_battery(&mut document, target.clone());
    assert!(before.recess_in_wedge);
    let recessed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetRecessInWedge(false)),
    )
    .unwrap();
    assert!(!recessed.recess_in_wedge);
    apply(
        &mut document,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::Battery(BatteryChange::SetEnabled(false)),
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )
    .unwrap();
    // Disabling leaves no envelope, so the toggle reports the missing battery.
    assert!(
        edit(
            &mut document,
            &target,
            MechanicalChange::Battery(BatteryChange::SetRecessInWedge(true))
        )
        .is_err()
    );
}

/// A 2×12 Mill-Max 315 controller definition plus its back-side part at
/// `(at_x, at_y)`: the socket corridor every under-controller test seats in.
fn under_controller_fixture(at_x: f64, at_y: f64) -> (PartDefinition, Part) {
    let groups = ["left", "right"]
        .iter()
        .map(|id| SocketContactGroup {
            id: id.to_string(),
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
    let mut definition = definition("mcu", "controller", None);
    let mut layout_profile = profile("mcu");
    layout_profile.socket_layout = Some(SocketLayout { groups });
    definition.mechanical_profile = Some(layout_profile);
    let mut part = part_at("mcu", "mcu", at_x, at_y);
    part.side = Side::Back;
    part.set_socket_kind(Some(SocketKind::Assembly {
        pcb: PcbSocketPreset::MillMax315,
        mcu_pin: McuPinPreset::MachinedRoundPin,
    }));
    (definition, part)
}

fn with_controller(document: &mut ProjectDoc, at_x: f64, at_y: f64) {
    let (definition, part) = under_controller_fixture(at_x, at_y);
    document.definitions.push(definition);
    document.boards[0].part_ids.push(part.id.clone());
    document.parts.push(part);
}

#[test]
fn battery_refit_preserves_placement_and_rejects_missing_targets() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    with_controller(&mut document, 120.0, 90.0);
    enable_battery(&mut document, target.clone());
    let placement = crate::model::BatteryPlacement::UnderController {
        part_id: "mcu".into(),
    };
    document
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .placement = placement.clone();
    let sized = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPreset(Some("302025".into()))),
    )
    .unwrap();
    assert_eq!(sized.placement, placement);
    document
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .placement = crate::model::BatteryPlacement::UnderController {
        part_id: "missing".into(),
    };
    assert!(
        edit(
            &mut document,
            &target,
            MechanicalChange::Battery(BatteryChange::SetCableWidth(2.0))
        )
        .unwrap_err()
        .contains("missing")
    );
}

#[test]
fn under_controller_rejects_non_controller_and_other_board_targets() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    with_controller(&mut document, 120.0, 90.0);
    enable_battery(&mut document, target.clone());
    // A switch part is placed but offers no socket corridor.
    document
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .placement = crate::model::BatteryPlacement::UnderController {
        part_id: "key-0".into(),
    };
    assert!(
        edit(
            &mut document,
            &target,
            MechanicalChange::Battery(BatteryChange::SetCableWidth(2.0))
        )
        .unwrap_err()
        .contains("not a controller")
    );
    // A controller owned by another board fails same-board ownership.
    document
        .boards
        .push(board("other", vec!["mcu".into()], 1.6));
    document.boards[0].part_ids.retain(|id| id != "mcu");
    document
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .placement = crate::model::BatteryPlacement::UnderController {
        part_id: "mcu".into(),
    };
    assert!(
        edit(
            &mut document,
            &target,
            MechanicalChange::Battery(BatteryChange::SetCableWidth(2.0))
        )
        .unwrap_err()
        .contains("must share a board")
    );
}

#[test]
fn under_controller_auto_place_seats_at_the_socket_corridor() {
    use boardstudio_core_mechanical_base::mechanical::battery_under_controller as under;
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    with_controller(&mut document, 120.0, 90.0);
    enable_battery(&mut document, target.clone());
    edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetSize(crate::model::Vec3 {
            x: 10.0,
            y: 16.0,
            z: 1.0,
        })),
    )
    .unwrap();
    let set_mode = |mode| MechanicalChange::Battery(BatteryChange::SetPlacementMode(mode));
    let mode = crate::model::BatteryPlacement::UnderController {
        part_id: "mcu".into(),
    };
    let assigned = edit(&mut document, &target, set_mode(mode.clone())).unwrap();
    assert_eq!(assigned.placement, mode);
    let manual = edit(
        &mut document,
        &target,
        set_mode(crate::model::BatteryPlacement::Manual),
    )
    .unwrap();
    assert_eq!(manual.placement, crate::model::BatteryPlacement::Manual);
    assert_eq!(manual.at, assigned.at);
    assert_eq!(manual.cable_exit, assigned.cable_exit);
    edit(&mut document, &target, set_mode(mode)).unwrap();
    let seated = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::AutoPlace),
    )
    .unwrap();
    assert_eq!(
        seated.placement,
        crate::model::BatteryPlacement::UnderController {
            part_id: "mcu".into(),
        }
    );
    let resolved = under::resolve_under_controller_mount(
        &document,
        "board",
        document.parts.iter().find(|part| part.id == "mcu").unwrap(),
        document
            .definitions
            .iter()
            .find(|definition| definition.id == "mcu")
            .unwrap(),
        1.6,
    );
    assert!(resolved.is_ready());
    let (mount, corridor) = (
        resolved.mount.as_ref().unwrap(),
        resolved.corridor.as_ref().unwrap(),
    );
    assert_eq!(under::under_controller_drift_mm(&seated, corridor), 0.0);
    let config = effective_inputs(&document, &[], &target)
        .unwrap()
        .configuration;
    assert!(
        under::check_under_controller_fit(&seated, mount, corridor, &config).is_feasible(),
        "{seated:?}"
    );
}

#[test]
fn under_controller_auto_place_explains_unseatable_cells() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    with_controller(&mut document, 120.0, 90.0);
    // The default 6 mm cell cannot fit a 2.41 mm corridor: explain, don't move.
    enable_battery(&mut document, target.clone());
    document
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .placement = crate::model::BatteryPlacement::UnderController {
        part_id: "mcu".into(),
    };
    assert!(
        edit(
            &mut document,
            &target,
            MechanicalChange::Battery(BatteryChange::AutoPlace),
        )
        .unwrap_err()
        .contains("socket corridor")
    );
    // A legacy socket has no corridor at all.
    document
        .parts
        .iter_mut()
        .find(|part| part.id == "mcu")
        .unwrap()
        .set_socket_kind(Some(SocketKind::PinHeader));
    assert!(
        edit(
            &mut document,
            &target,
            MechanicalChange::Battery(BatteryChange::AutoPlace),
        )
        .unwrap_err()
        .contains("legacy")
    );
}

#[test]
fn under_controller_legacy_socket_reports_precise_resolve_diagnostic() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    with_controller(&mut document, 120.0, 90.0);
    document
        .parts
        .iter_mut()
        .find(|part| part.id == "mcu")
        .unwrap()
        .set_socket_kind(Some(SocketKind::PinHeader));
    enable_battery(&mut document, target.clone());
    document
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .placement = crate::model::BatteryPlacement::UnderController {
        part_id: "mcu".into(),
    };
    let (assembly, _) = resolved(&document, &target);
    assert!(
        assembly.diagnostics.iter().any(|finding| finding.id
            == "mechanical:battery-under-controller-legacy-socket"
            && finding.severity == Severity::Error),
        "{:?}",
        assembly.diagnostics
    );
    assert!(assembly.generation_blocked);
}

#[test]
fn under_controller_moves_stay_editable_while_resolution_reports_the_corridor() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    with_controller(&mut document, 120.0, 90.0);
    enable_battery(&mut document, target.clone());
    edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetSize(crate::model::Vec3 {
            x: 10.0,
            y: 16.0,
            z: 1.0,
        })),
    )
    .unwrap();
    document
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .placement = crate::model::BatteryPlacement::UnderController {
        part_id: "mcu".into(),
    };
    let seated = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::AutoPlace),
    )
    .unwrap();
    // Dragging the cell out of the corridor stays editable (resolution, not
    // the edit, reports the breach) and preserves the placement.
    let moved = edit(
        &mut document,
        &target,
        move_battery(&seated, Vec2 { x: 80.0, y: 70.0 }),
    )
    .unwrap();
    assert_eq!(moved.at, Vec2 { x: 80.0, y: 70.0 });
    assert_eq!(
        moved.placement,
        crate::model::BatteryPlacement::UnderController {
            part_id: "mcu".into(),
        }
    );
    assert!(
        battery_errors(&document, &target)
            .iter()
            .any(|id| id == "mechanical:battery-under-controller-corridor"),
        "resolution must report the corridor breach",
    );
    // Re-seating clears the corridor error again.
    edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::AutoPlace),
    )
    .unwrap();
    assert!(
        !battery_errors(&document, &target)
            .iter()
            .any(|id| id.contains("under-controller")),
        "re-seated cell resolves cleanly",
    );
}

#[test]
fn resizing_keeps_the_exit_on_the_same_edge_and_clears_the_preset() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    enable_battery(&mut document, target.clone());
    let sized = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPreset(Some("302025".into()))),
    )
    .unwrap();
    assert_eq!(sized.preset.as_deref(), Some("302025"));
    let edge = |b: &MechanicalBattery| {
        let (dx, dy) = (b.cable_exit.x - b.at.x, b.cable_exit.y - b.at.y);
        let beyond = (dx.abs() - b.size.x / 2.0).max(dy.abs() - b.size.y / 2.0);
        (
            (
                dx.abs() - b.size.x / 2.0 > dy.abs() - b.size.y / 2.0,
                dx.signum(),
                dy.signum(),
            ),
            beyond,
        )
    };
    let (side, stub) = edge(&sized);
    assert!(stub > 0.0, "the fitted exit sits past an edge");
    let wider = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetSize(crate::model::Vec3 {
            x: sized.size.x + 6.0,
            ..sized.size
        })),
    )
    .unwrap();
    let deeper = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetSize(crate::model::Vec3 {
            y: wider.size.y + 4.0,
            ..wider.size
        })),
    )
    .unwrap();
    for resized in [&wider, &deeper] {
        let (resized_side, resized_stub) = edge(resized);
        assert_eq!(resized_side.0, side.0, "{resized:?}");
        assert_eq!(
            if side.0 {
                resized_side.1
            } else {
                resized_side.2
            },
            if side.0 { side.1 } else { side.2 }
        );
        assert!((resized_stub - stub).abs() < 1e-9);
        assert_eq!(resized.preset, None);
    }
}

#[test]
fn a_preset_sets_size_and_depth_and_resolves_on_a_large_island() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    enable_battery(&mut document, target.clone());
    let battery = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPreset(Some("503450".into()))),
    )
    .unwrap();
    assert_eq!(battery.size.z, 5.0);
    assert_eq!(battery.size.x * battery.size.y, 50.0 * 34.0);
    let (after, contours) = resolved(&document, &target);
    assert!(polygon_within_contours(
        &battery_keepout(&battery, 0.4),
        &contours
    ));
    assert!(battery_errors(&document, &target).is_empty());
    let layer = after
        .stack
        .iter()
        .find(|layer| layer.id == "battery")
        .unwrap();
    assert_eq!(layer.thickness, 5.0);
    // Custom keeps the size and clears the preset.
    let custom = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPreset(None)),
    )
    .unwrap();
    assert_eq!((custom.size, custom.preset), (battery.size, None));
    assert!(
        edit(
            &mut document,
            &target,
            MechanicalChange::Battery(BatteryChange::SetPreset(Some("nope".into())))
        )
        .is_err()
    );
}

#[test]
fn auto_place_moves_a_saved_origin_battery_into_one_split_half() {
    let target = board_target();
    let mut configuration = edit_configuration();
    configuration.closure_mounts = None;
    configuration.battery = Some(MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        at: Vec2 { x: 0.0, y: 0.0 },
        cable_exit: Vec2 { x: 0.0, y: 0.0 },
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    let mut document = outlined(&[(-60.0, 0.0), (60.0, 0.0)], Some(configuration));
    assert!(
        battery_errors(&document, &target)
            .iter()
            .any(|id| id.ends_with("battery-containment"))
    );
    let placed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::AutoPlace),
    )
    .unwrap();
    assert!(placed.at.x.abs() > 20.0, "{placed:?} lands in a half");
    let (_, contours) = resolved(&document, &target);
    assert!(polygon_within_contours(
        &battery_keepout(&placed, 0.4),
        &contours
    ));
    assert!(battery_errors(&document, &target).is_empty());
}

#[test]
fn auto_place_reports_when_no_underside_fits() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    enable_battery(&mut document, target.clone());
    let error = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPreset(Some("YDL546280".into()))),
    )
    .and_then(|_| {
        edit(
            &mut document,
            &target,
            MechanicalChange::Battery(BatteryChange::AutoPlace),
        )
    })
    .unwrap_err();
    assert!(error.starts_with("No clear underside fits"), "{error}");
}

#[test]
fn the_search_never_overlaps_a_stored_closure_mount() {
    let target = board_target();
    let mut configuration = edit_configuration();
    configuration.closure_mounts = None;
    let mut document = outlined(&[(120.0, 90.0)], Some(configuration.clone()));
    let first = enable_battery(&mut document, target.clone());
    let mount = Mount {
        id: "closure-a".into(),
        at: first.at,
        kind: MountKind::Hole,
        hole_diameter: 3.0,
        boss_diameter: Some(6.0),
        height: None,
    };
    configuration.closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Screw,
        mount.clone(),
    )]);
    let mut document = outlined(&[(120.0, 90.0)], Some(configuration));
    let battery = enable_battery(&mut document, target.clone());
    assert_ne!(battery.at, first.at);
    assert!(
        !crate::mechanical::part_geometry::mount_hits_battery_access(
            &battery_keepout(&battery, 0.5),
            &mount
        )
    );
}

#[test]
fn placement_moves_cell_and_exit_atomically_and_rejects_bad_coordinates() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    enable_battery(&mut document, target.clone());
    let at = Vec2 { x: 110.0, y: 85.0 };
    let cable_exit = Vec2 { x: 127.0, y: 85.0 };
    let placed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPlacement {
            at,
            cable_exit,
            angle_deg: None,
        }),
    )
    .unwrap();
    assert_eq!((placed.at, placed.cable_exit), (at, cable_exit));
    let invalid = MechanicalChange::Battery(BatteryChange::SetPlacement {
        at: Vec2 {
            x: f64::NAN,
            y: 0.0,
        },
        cable_exit,
        angle_deg: None,
    });
    assert!(edit(&mut document, &target, invalid).is_err());
}

#[test]
fn disabling_battery_resets_battery_height_and_restores_shallow_floor() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    let (before, _) = resolved(&document, &target);
    enable_battery(&mut document, target.clone());
    let (with_battery, _) = resolved(&document, &target);
    assert!(floor(&with_battery) < floor(&before));
    apply(
        &mut document,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::Battery(BatteryChange::SetEnabled(false)),
            mounting_hole: None,
        },
    )
    .unwrap();
    let config = effective_inputs(&document, &[], &target)
        .unwrap()
        .configuration;
    assert!(config.battery.is_none());
    assert_eq!(config.battery_height(), 0.0);
    let (after, _) = resolved(&document, &target);
    assert!(
        (floor(&after) - floor(&before)).abs() < 1e-9,
        "disabling battery must restore floor height: {} vs {}",
        floor(&after),
        floor(&before)
    );
}

#[test]
fn dense_hotswap_board_stacks_battery_below_sockets_and_deepens_case() {
    let target = board_target();
    let mut document = ProjectDoc::empty("dense", "Dense Hotswap");
    document
        .outline
        .push(rect("outline-0", 50.0, 40.0, 80.0, 60.0));
    for row in 0..3 {
        for col in 0..4 {
            document.parts.push(part_at(
                &format!("key-{row}-{col}"),
                "mx",
                21.0 + col as f64 * 19.05,
                21.0 + row as f64 * 19.05,
            ));
        }
    }
    let part_ids = document.parts.iter().map(|p| p.id.clone()).collect();
    document.boards.push(board("board", part_ids, 1.6));
    document.boards[0].outline_ids = vec!["outline-0".into()];
    document.definitions.push(mx());

    let battery = enable_battery(&mut document, target.clone());
    let (after, _) = resolved(&document, &target);
    assert!(!after.generation_blocked, "{:?}", after.diagnostics);
    assert_eq!(after.battery, Some(battery.clone()));
    let layer = after
        .stack
        .iter()
        .find(|layer| layer.id == "battery")
        .expect("battery stack layer");
    // Stacked below 2.0 mm hotswap sockets + 0.4 mm clearance: top <= -4.0.
    assert!(
        layer.z + layer.thickness <= -1.6 - 2.0 - 0.4 + 1e-9,
        "battery top must clear hotswap sockets: {layer:?}"
    );
    assert!(
        floor(&after) <= layer.z + 1e-9,
        "case floor must drop beneath the stacked battery: {} vs {layer:?}",
        floor(&after)
    );
}

#[test]
fn battery_search_and_validation_ignore_stale_closure_mounts() {
    let target = board_target();
    let magnets_spec = CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.15,
        min_per_half: 4,
    };
    let gasket_doc_with = |closure: CaseClosureSpec, closure_mounts: Option<Vec<ClosureMount>>| {
        let (mut doc, _) = rectangle_gasket_fixture();
        doc.outline.push(rect("outline-0", 50.0, 35.0, 100.0, 70.0));
        doc.boards[0].outline_ids = vec!["outline-0".into()];
        let cfg = doc.mechanical.as_mut().unwrap();
        cfg.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure,
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        };
        cfg.closure_mounts = closure_mounts;
        doc
    };

    let mut screws_clean = gasket_doc_with(CaseClosureSpec::default_screws(), None);
    let screws_baseline = enable_battery(&mut screws_clean, target.clone());
    let stale_magnet = Mount {
        id: "magnet:outline-0:0".into(),
        at: screws_baseline.at,
        kind: MountKind::Hole,
        hole_diameter: 3.1,
        boss_diameter: Some(5.5),
        height: None,
    };
    let mut screws_stale = gasket_doc_with(
        CaseClosureSpec::default_screws(),
        Some(vec![ClosureMount::new(
            ClosureMountKind::Magnet,
            stale_magnet,
        )]),
    );
    let screws_actual = enable_battery(&mut screws_stale, target.clone());
    assert_eq!(screws_actual.at, screws_baseline.at);
    let (screws_assembly, _) = resolved(&screws_stale, &target);
    assert!(
        !screws_assembly.generation_blocked,
        "{:?}",
        screws_assembly.diagnostics
    );
    assert!(
        !screws_assembly
            .diagnostics
            .iter()
            .any(|f| f.id.contains("battery-mount:") || f.id.contains("mount-geometry")),
        "stale magnet mount must not trigger battery-mount or geometry conflict: {:?}",
        screws_assembly.diagnostics
    );

    let invalid_stale_magnet = Mount {
        id: "magnet:outline-0:0".into(),
        at: screws_baseline.at,
        kind: MountKind::Hole,
        hole_diameter: 0.0,
        boss_diameter: None,
        height: None,
    };
    let mut screws_zero_diam = gasket_doc_with(
        CaseClosureSpec::default_screws(),
        Some(vec![ClosureMount::new(
            ClosureMountKind::Magnet,
            invalid_stale_magnet,
        )]),
    );
    let screws_zero_actual = enable_battery(&mut screws_zero_diam, target.clone());
    assert_eq!(screws_zero_actual.at, screws_baseline.at);
    let (screws_zero_assembly, _) = resolved(&screws_zero_diam, &target);
    assert!(
        !screws_zero_assembly
            .diagnostics
            .iter()
            .any(|f| f.id.contains("battery-mount:") || f.id.contains("mount-geometry")),
        "inactive zero-diameter magnet must not fail mount-geometry or battery-mount: {:?}",
        screws_zero_assembly.diagnostics
    );

    let mut magnets_clean = gasket_doc_with(magnets_spec.clone(), None);
    let magnets_baseline = enable_battery(&mut magnets_clean, target.clone());
    let stale_screw = Mount {
        id: "closure:outline-0:0".into(),
        at: magnets_baseline.at,
        kind: MountKind::Hole,
        hole_diameter: 2.2,
        boss_diameter: Some(4.8),
        height: None,
    };
    let stale_auto_closure = Mount {
        id: "auto-closure/left-front".into(),
        at: magnets_baseline.at,
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.8),
        height: Some(8.0),
    };
    let stale_zero_closure = Mount {
        id: "closure:outline-0:1".into(),
        at: magnets_baseline.at,
        kind: MountKind::Hole,
        hole_diameter: 0.0,
        boss_diameter: None,
        height: None,
    };
    let mut magnets_stale = gasket_doc_with(
        magnets_spec.clone(),
        Some(vec![
            ClosureMount::new(ClosureMountKind::Screw, stale_auto_closure),
            ClosureMount::new(ClosureMountKind::GasketScrew, stale_zero_closure),
        ]),
    );
    let magnets_actual = enable_battery(&mut magnets_stale, target.clone());
    assert_eq!(magnets_actual.at, magnets_baseline.at);
    let (magnets_assembly, _) = resolved(&magnets_stale, &target);
    assert!(
        !magnets_assembly.generation_blocked,
        "{:?}",
        magnets_assembly.diagnostics
    );
    assert!(
        !magnets_assembly.diagnostics.iter().any(|f| {
            f.id.contains("battery-mount:")
                || f.id.contains("mount-geometry")
                || f.id.contains("gasket-layout")
        }),
        "stale auto-closure/zero-diam closure mounts must not affect Magnets battery or planning: {:?}",
        magnets_assembly.diagnostics
    );
    assert!(
        magnets_assembly.pcb_mount_requirements.is_empty(),
        "Magnets must emit zero PCB mount requirements even with stale auto-closure screw: {:?}",
        magnets_assembly.pcb_mount_requirements
    );
    let board_id = magnets_stale.boards[0].id.clone();
    assert!(
        crate::mechanical::clearance::desired_board_holes(&magnets_stale, &[], &board_id)
            .is_empty(),
        "desired_board_holes must ignore stale auto-closure mounts under Magnets"
    );

    // Saved active discrete magnet whose envelope overlaps the board must still emit
    // zero desired PCB holes and classify as `CaseOnlyOutboard` (never `TransferablePcbMount`).
    let active_magnet = Mount {
        id: "magnet:outline-0:0".into(),
        at: magnets_baseline.at,
        kind: MountKind::Hole,
        hole_diameter: 3.1,
        boss_diameter: Some(5.5),
        height: None,
    };
    let active_mag_doc = gasket_doc_with(
        magnets_spec,
        Some(vec![ClosureMount::new(
            ClosureMountKind::Magnet,
            active_magnet,
        )]),
    );
    assert!(
        crate::mechanical::clearance::desired_board_holes(&active_mag_doc, &[], &board_id)
            .is_empty(),
        "active magnet mount must never emit PCB holes"
    );
    let classifications = crate::mechanical::clearance::classify_closure_mounts(
        &active_mag_doc,
        &[],
        active_mag_doc.mechanical.as_ref().unwrap(),
        false,
    );
    assert_eq!(classifications.len(), 1, "{classifications:?}");
    assert_eq!(classifications[0].mount_id, "magnet:outline-0:0");
    assert_eq!(
        classifications[0].transfer,
        crate::mechanical::clearance::ClosureMountTransfer::CaseOnlyOutboard
    );

    let rails_spec = CaseClosureSpec::default_magnetic_rails();
    let mut rails_clean = gasket_doc_with(rails_spec.clone(), None);
    let rails_baseline = enable_battery(&mut rails_clean, target.clone());
    let mut rails_stale = gasket_doc_with(
        rails_spec,
        Some(vec![
            ClosureMount::new(
                ClosureMountKind::GasketScrew,
                Mount {
                    id: "closure:outline-0:0".into(),
                    at: rails_baseline.at,
                    ..stale_screw
                },
            ),
            ClosureMount::new(
                ClosureMountKind::Magnet,
                Mount {
                    id: "magnet:outline-0:0".into(),
                    at: rails_baseline.at,
                    kind: MountKind::Hole,
                    hole_diameter: 3.1,
                    boss_diameter: Some(5.5),
                    height: None,
                },
            ),
        ]),
    );
    let rails_actual = enable_battery(&mut rails_stale, target.clone());
    assert_eq!(rails_actual.at, rails_baseline.at);
    let (rails_assembly, _) = resolved(&rails_stale, &target);
    assert!(
        !rails_assembly
            .diagnostics
            .iter()
            .any(|f| f.id.contains("battery-mount:")),
        "stale closure/magnet mounts under MagneticRails must not trigger battery-mount conflict: {:?}",
        rails_assembly.diagnostics
    );
}

#[test]
fn auto_place_moves_battery_from_valid_suboptimal_spot_to_optimal_location() {
    let target = board_target();
    let mut document = ProjectDoc::empty("reopt", "Reoptimize");
    document
        .outline
        .push(rect("outline-0", 60.0, 40.0, 120.0, 80.0));
    // Populate hotswap switches on the left two-thirds, leaving a clear flush bay on the right.
    for row in 0..3 {
        for col in 0..3 {
            document.parts.push(part_at(
                &format!("key-{row}-{col}"),
                "mx",
                20.0 + col as f64 * 19.05,
                20.0 + row as f64 * 19.05,
            ));
        }
    }
    let part_ids = document.parts.iter().map(|p| p.id.clone()).collect();
    document.boards.push(board("board", part_ids, 1.6));
    document.boards[0].outline_ids = vec!["outline-0".into()];
    document.definitions.push(mx());

    let mut cfg = edit_configuration();
    cfg.closure_mounts = Some(vec![]);
    // Place the battery at a valid-but-deep spot under the hotswap sockets.
    cfg.battery = Some(MechanicalBattery {
        at: Vec2 { x: 35.0, y: 35.0 },
        cable_exit: Vec2 { x: 52.0, y: 35.0 },
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        cable_width: Some(2.0),
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    document.mechanical = Some(cfg);

    let placed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::AutoPlace),
    )
    .unwrap();
    assert!(
        placed.at.x > 70.0,
        "auto-place should relocate from deep hotswap zone into the flush-under-PCB bay: {placed:?}"
    );
    let (after, _) = resolved(&document, &target);
    let layer = after
        .stack
        .iter()
        .find(|layer| layer.id == "battery")
        .unwrap();
    assert!(
        (layer.z + layer.thickness - (-1.6)).abs() < 1e-6,
        "relocated battery should sit flush under PCB (-1.6 mm), got {layer:?}"
    );
}

#[test]
fn battery_angle_dimension_rejects_non_finite_and_out_of_range_values() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let before = enable_battery(&mut document, target.clone());
    for bad in [361.0, -361.0, f64::NAN, f64::INFINITY] {
        assert!(
            edit(&mut document, &target, turn_battery(&before, bad)).is_err(),
            "angle {bad} must be rejected"
        );
    }
    // A full turn normalizes to zero and returns the cable exit to its start.
    let wrapped = edit(&mut document, &target, turn_battery(&before, 360.0)).unwrap();
    assert_eq!(wrapped.angle_deg, 0.0);
    assert_eq!(wrapped.cable_exit, before.cable_exit);
}

#[test]
fn preset_refit_preserves_the_yaw_and_wedge_recess() {
    let target = board_target();
    // A flat, switch-free board so the preferred yaw can be honored unobstructed.
    let mut document = outlined(&[(120.0, 90.0)], Some(configuration("board")));
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    document.parts.clear();
    document.boards[0].part_ids.clear();
    enable_battery(&mut document, target.clone());
    let tilted = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPlacement {
            at: Vec2 { x: 110.0, y: 85.0 },
            cable_exit: Vec2 { x: 127.0, y: 85.0 },
            angle_deg: Some(30.0),
        }),
    )
    .unwrap();
    assert_eq!(tilted.angle_deg, 30.0);
    edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetRecessInWedge(false)),
    )
    .unwrap();
    let sized = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPreset(Some("302025".into()))),
    )
    .unwrap();
    assert_eq!(sized.preset.as_deref(), Some("302025"));
    assert_eq!(sized.angle_deg, 30.0, "the refit keeps the yaw");
    assert!(
        !sized.recess_in_wedge,
        "the refit preserves the wedge-recess choice"
    );
}

#[test]
fn auto_place_preserves_the_wedge_recess_choice() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    enable_battery(&mut document, target.clone());
    edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetRecessInWedge(false)),
    )
    .unwrap();
    let placed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::AutoPlace),
    )
    .unwrap();
    assert!(!placed.recess_in_wedge);
}

#[test]
fn follow_underside_toggle_requires_an_envelope_and_updates_the_cell() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let before = enable_battery(&mut document, target.clone());
    assert!(!before.follow_underside);
    let sloped = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetFollowUnderside(true)),
    )
    .unwrap();
    assert!(sloped.follow_underside);
    // The stored choice round-trips through a fresh resolution.
    assert!(
        effective_inputs(&document, &[], &target)
            .unwrap()
            .configuration
            .battery
            .as_ref()
            .expect("the battery envelope stays configured")
            .follow_underside
    );
    let flush = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetFollowUnderside(false)),
    )
    .unwrap();
    assert!(!flush.follow_underside);
    apply(
        &mut document,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::Battery(BatteryChange::SetEnabled(false)),
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )
    .unwrap();
    // Disabling leaves no envelope, so the toggle reports the missing battery.
    assert!(
        edit(
            &mut document,
            &target,
            MechanicalChange::Battery(BatteryChange::SetFollowUnderside(true))
        )
        .is_err()
    );
}

#[test]
fn preset_and_auto_place_preserve_the_follow_underside_choice() {
    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    enable_battery(&mut document, target.clone());
    edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetFollowUnderside(true)),
    )
    .unwrap();
    let sized = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPreset(Some("302025".into()))),
    )
    .unwrap();
    assert!(
        sized.follow_underside,
        "the refit preserves the sloped-bay choice"
    );
    let placed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::AutoPlace),
    )
    .unwrap();
    assert!(
        placed.follow_underside,
        "auto-place preserves the sloped-bay choice"
    );
}

#[test]
fn follow_underside_toggle_and_auto_place_keep_sloped_shadow_inside_outline() {
    use boardstudio_model::model::ExteriorProfileSpec;

    let target = board_target();
    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 80.0, 60.0)];
    apply(
        &mut document,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                typing_angle_deg: 10.0,
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .unwrap();
    enable_battery(&mut document, target.clone());
    // Place flush against the uphill rear wall where the flat box fits but the
    // 10° tilted top corner overhangs past the outline.
    let (_, contours) = resolved(&document, &target);
    let (_, hi) = crate::geometry2d::contour_bounds(&contours);
    let at = Vec2 {
        x: 120.0,
        y: hi.y - 10.5,
    };
    edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPlacement {
            at,
            cable_exit: Vec2 {
                x: at.x,
                y: at.y - 12.0,
            },
            angle_deg: Some(0.0),
        }),
    )
    .unwrap();
    let nudged = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetFollowUnderside(true)),
    )
    .unwrap();
    assert!(nudged.follow_underside);
    assert!(
        battery_errors(&document, &target).is_empty(),
        "toggling follow_underside should nudge an uphill-overhanging cell inward: {:?}",
        battery_errors(&document, &target)
    );
    let placed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::AutoPlace),
    )
    .unwrap();
    assert!(placed.follow_underside);
    assert!(
        battery_errors(&document, &target).is_empty(),
        "auto-place must respect the 8-corner sloped shadow: {:?}",
        battery_errors(&document, &target)
    );
}

#[test]
fn max_height_mm_edit_enforcement_partial_repair_and_split_pair() {
    use boardstudio_model::mechanical::change::MechanicalDimension;
    use boardstudio_model::model::{
        EnclosureArchitecture, ExteriorProfileSpec, MechanicalMirrorPair, Pose2,
    };

    let target = board_target();
    let mut doc = outlined(&[(120.0, 90.0)], None);
    doc.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let mut cfg = edit_configuration();
    cfg.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Shell,
        middle_frame: true,
    };
    cfg.closure_mounts = None;
    doc.mechanical = Some(cfg);
    let cell = enable_battery(&mut doc, target.clone());
    // Move cell flush off the center switch so baseline is cleanly flush.
    edit(
        &mut doc,
        &target,
        move_battery(&cell, Vec2 { x: 80.0, y: 90.0 }),
    )
    .unwrap();
    let baseline_height = resolved(&doc, &target)
        .0
        .enclosure_height_mm
        .expect("resolved height");

    // 1. Tighter impossible SetExteriorProfile { max_height_mm } is rejected and names required height.
    let err = apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some(baseline_height - 1.0),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .expect_err("tighter cap rejected");
    assert!(
        err.contains(&format!("{baseline_height:.1} mm")),
        "error should name minimum required height: {err}"
    );
    // Within 0.05 mm uses 2 decimals.
    let err_close = apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some(baseline_height - 0.02),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .expect_err("near-boundary cap rejected");
    assert!(
        err_close.contains(&format!("{baseline_height:.2} mm")),
        "error within 0.05 mm should use 2 decimals: {err_close}"
    );

    // Setting exact cap succeeds; non-battery height-increasing edit is then rejected.
    apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some(baseline_height),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .unwrap();
    let grow_err = apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetDimension {
                field: MechanicalDimension::BottomThickness,
                value: 4.0,
            },
            mounting_hole: None,
        },
    )
    .expect_err("height-increasing bottom thickness edit rejected");
    assert!(grow_err.contains("mm"), "{grow_err}");

    // 2. Loaded over-limit document partial-repair policy.
    let mut loaded = doc.clone();
    loaded
        .mechanical
        .as_mut()
        .unwrap()
        .exterior_profile
        .max_height_mm = Some(baseline_height - 2.0);
    // Unrelated edit (wall thickness) does not worsen height -> permitted.
    apply(
        &mut loaded,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetDimension {
                field: MechanicalDimension::WallThickness,
                value: 2.5,
            },
            mounting_hole: None,
        },
    )
    .expect("unrelated edit permitted on already over-limit document");
    // Partial repair reducing battery height from 6.0 -> 5.0 (still > baseline - 2.0) -> permitted.
    edit(
        &mut loaded,
        &target,
        MechanicalChange::Battery(BatteryChange::SetSize(Vec3 {
            x: 30.0,
            y: 20.0,
            z: 5.0,
        })),
    )
    .expect("partial repair strictly reducing height permitted");
    // Worsening edit on already over-limit document -> rejected.
    assert!(
        edit(
            &mut loaded,
            &target,
            MechanicalChange::Battery(BatteryChange::SetSize(Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            })),
        )
        .is_err()
    );
    // Tightening cap on already over-limit document -> rejected.
    assert!(
        apply(
            &mut loaded,
            &[],
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                    max_height_mm: Some(baseline_height - 2.5),
                    ..ExteriorProfileSpec::default()
                }),
                mounting_hole: None,
            },
        )
        .is_err()
    );
    // Raising/clearing cap -> permitted.
    apply(
        &mut loaded,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec::default()),
            mounting_hole: None,
        },
    )
    .expect("clearing cap permitted");

    // 3. Split pair sharing max_height_mm with asymmetric batteries: Left (8 mm) > Right (5 mm).
    let mut split_doc = outlined(&[(120.0, 90.0)], None);
    split_doc.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let mut left_cfg = edit_configuration();
    left_cfg.closure_mounts = None;
    let mut left_cell = cell.clone();
    left_cell.at = Vec2 { x: 80.0, y: 90.0 };
    left_cell.cable_exit = Vec2 { x: 95.0, y: 90.0 };
    left_cell.size.z = 8.0;
    left_cfg.battery = Some(left_cell);

    let mut right_cfg = edit_configuration();
    right_cfg.closure_mounts = None;
    let mut right_cell = cell;
    right_cell.at = Vec2 { x: -80.0, y: 90.0 };
    right_cell.cable_exit = Vec2 { x: -95.0, y: 90.0 };
    right_cell.size.z = 5.0;
    right_cfg.battery = Some(right_cell);

    let mut left_inst = instance(
        "left",
        "board",
        MechanicalConstructionOwnership::Pair,
        Some(left_cfg.clone()),
    );
    left_inst.name = "Left".into();
    let mut right_inst = instance(
        "right",
        "board",
        MechanicalConstructionOwnership::Pair,
        Some(right_cfg),
    );
    right_inst.name = "Right".into();
    right_inst.flipped = true;

    let mut hw = hardware(vec![left_inst, right_inst], HardwareTransport::Wired);
    hw.pairs.push(MechanicalMirrorPair {
        id: "pair-lr".into(),
        members: ["left".into(), "right".into()],
        mapping: Pose2 {
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
        construction: SharedEnclosureSpec::from_configuration(&left_cfg),
        construction_source: "left".into(),
        halves: None,
        features: Vec::<MechanicalFeature>::new(),
    });
    split_doc.hardware = Some(hw);

    let right_target = MechanicalTarget::Instance {
        instance_id: "right".into(),
    };
    let left_target = MechanicalTarget::Instance {
        instance_id: "left".into(),
    };
    let left_h = resolved(&split_doc, &left_target)
        .0
        .enclosure_height_mm
        .unwrap();
    let right_h = resolved(&split_doc, &right_target)
        .0
        .enclosure_height_mm
        .unwrap();
    assert!(
        left_h > right_h + 2.0,
        "Left ({left_h}) > Right ({right_h})"
    );

    // Editing Right to set a cap between Right and Left heights must fail and attribute Left!
    let split_err = apply(
        &mut split_doc,
        &[],
        &MechanicalEdit {
            target: right_target,
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some((left_h + right_h) * 0.5),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .expect_err("split cap exceeding Left must fail");
    assert!(
        split_err.contains("Left"),
        "split rejection must name limiting half Left: {split_err}"
    );
}

#[test]
fn max_height_mm_architecture_switch_local_split_tolerance_and_roundtrip() {
    use boardstudio_model::mechanical::change::MechanicalDimension;
    use boardstudio_model::model::{
        EnclosureArchitecture, ExteriorProfileSpec, MechanicalMirrorPair, Pose2, TwoPieceSpec,
    };

    let target = board_target();
    let mut doc = outlined(&[(120.0, 90.0)], None);
    doc.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let mut cfg = edit_configuration();
    cfg.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Shell,
        middle_frame: true,
    };
    cfg.closure_mounts = None;
    doc.mechanical = Some(cfg);
    let cell = enable_battery(&mut doc, target.clone());
    edit(
        &mut doc,
        &target,
        move_battery(&cell, Vec2 { x: 80.0, y: 90.0 }),
    )
    .unwrap();
    let baseline_h = resolved(&doc, &target)
        .0
        .enclosure_height_mm
        .expect("resolved height");

    // 1. Tolerance edges: +5e-7 allowed, +0.002 rejected with 3-decimal violation text,
    //    and non-finite / non-positive limits rejected at validation.
    for bad_limit in [f64::NAN, f64::INFINITY, 0.0, -5.0] {
        assert!(
            apply(
                &mut doc,
                &[],
                &MechanicalEdit {
                    target: target.clone(),
                    change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                        max_height_mm: Some(bad_limit),
                        ..ExteriorProfileSpec::default()
                    }),
                    mounting_hole: None,
                },
            )
            .is_err(),
            "non-finite/non-positive cap {bad_limit:?} must be rejected"
        );
    }

    apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some(baseline_h - 5e-7),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .expect("inside 1e-6 tolerance succeeds");

    let near_err = apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some(baseline_h - 0.002),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .expect_err("0.002 mm outside cap must be rejected");
    assert!(
        near_err.contains(&format!("{baseline_h:.3}")),
        "0.002 mm excess should format with 3 decimals: {near_err}"
    );

    // 2. Non-battery height-increasing edit (BottomFoamThickness) is blocked when exact cap is active.
    apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some(baseline_h),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .unwrap();
    let foam_err = apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetDimension {
                field: MechanicalDimension::BottomFoamThickness,
                value: 10.0,
            },
            mounting_hole: None,
        },
    )
    .expect_err("bottom foam growth past cap rejected");
    assert!(foam_err.contains("mm"), "{foam_err}");

    // 3. Architecture switch (Rigid -> taller TwoPiece) rejected under tight cap, allowed after raising cap.
    let tall_two_piece = EnclosureArchitecture::TwoPiece {
        spec: TwoPieceSpec {
            bezel_top_height: 12.0,
            bezel_margin: 1.5,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
            overlap: None,
        },
    };
    assert!(
        apply(
            &mut doc,
            &[],
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::SetArchitecture(tall_two_piece.clone()),
                mounting_hole: None,
            },
        )
        .is_err(),
        "taller architecture switch must be rejected under tight cap"
    );
    let gasket = EnclosureArchitecture::plate_tab_gasket_default();
    let mut probe = doc.clone();
    probe
        .mechanical
        .as_mut()
        .unwrap()
        .exterior_profile
        .max_height_mm = None;
    let gasket_h = {
        let mut p = probe.clone();
        apply(
            &mut p,
            &[],
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::SetArchitecture(gasket.clone()),
                mounting_hole: None,
            },
        )
        .unwrap();
        resolved(&p, &target).0.enclosure_height_mm.unwrap()
    };
    // JSON save/reopen round-trip preserves max_height_mm and keeps enforcing it.
    let saved_json = serde_json::to_string(&doc).expect("serialize project");
    let mut reopened: ProjectDoc = serde_json::from_str(&saved_json).expect("reopen project");
    assert_eq!(
        reopened
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        Some(baseline_h)
    );
    if gasket_h > baseline_h + 1e-6 {
        assert!(
            apply(
                &mut reopened,
                &[],
                &MechanicalEdit {
                    target: target.clone(),
                    change: MechanicalChange::SetArchitecture(gasket.clone()),
                    mounting_hole: None,
                },
            )
            .is_err()
        );
    }
    apply(
        &mut reopened,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some(gasket_h.max(baseline_h) + 5.0),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .unwrap();
    apply(
        &mut reopened,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetArchitecture(gasket),
            mounting_hole: None,
        },
    )
    .expect("gasket switch succeeds once cap allows it");

    // 4. Local-owned split halves enforce independent per-half limits.
    let mut local_doc = outlined(&[(120.0, 90.0)], None);
    local_doc.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let mut left_cfg = edit_configuration();
    left_cfg.closure_mounts = None;
    let mut left_cell = cell.clone();
    left_cell.at = Vec2 { x: 80.0, y: 90.0 };
    left_cell.cable_exit = Vec2 { x: 95.0, y: 90.0 };
    left_cell.size.z = 8.0;
    left_cfg.battery = Some(left_cell);

    let mut right_cfg = edit_configuration();
    right_cfg.closure_mounts = None;
    let mut right_cell = cell;
    right_cell.at = Vec2 { x: -80.0, y: 90.0 };
    right_cell.cable_exit = Vec2 { x: -95.0, y: 90.0 };
    right_cell.size.z = 5.0;
    right_cfg.battery = Some(right_cell);

    let mut left_inst = instance(
        "left",
        "board",
        MechanicalConstructionOwnership::Local,
        Some(left_cfg.clone()),
    );
    left_inst.name = "Left".into();
    let mut right_inst = instance(
        "right",
        "board",
        MechanicalConstructionOwnership::Local,
        Some(right_cfg),
    );
    right_inst.name = "Right".into();
    right_inst.flipped = true;
    let mut hw = hardware(vec![left_inst, right_inst], HardwareTransport::Wired);
    hw.pairs.push(MechanicalMirrorPair {
        id: "pair-lr".into(),
        members: ["left".into(), "right".into()],
        mapping: Pose2 {
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
        construction: SharedEnclosureSpec::from_configuration(&left_cfg),
        construction_source: "left".into(),
        halves: None,
        features: Vec::<MechanicalFeature>::new(),
    });
    local_doc.hardware = Some(hw);

    let left_target = MechanicalTarget::Instance {
        instance_id: "left".into(),
    };
    let right_target = MechanicalTarget::Instance {
        instance_id: "right".into(),
    };
    let local_left_h = resolved(&local_doc, &left_target)
        .0
        .enclosure_height_mm
        .unwrap();
    let local_right_h = resolved(&local_doc, &right_target)
        .0
        .enclosure_height_mm
        .unwrap();
    assert!(local_left_h > local_right_h + 2.0);
    // Right sets a cap below Left's height -> succeeds independently under Local ownership!
    apply(
        &mut local_doc,
        &[],
        &MechanicalEdit {
            target: right_target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some((local_left_h + local_right_h) * 0.5),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .expect("Local ownership allows per-half cap on Right below Left height");
    assert!(
        effective_inputs(&local_doc, &[], &left_target)
            .unwrap()
            .configuration
            .exterior_profile
            .max_height_mm
            .is_none(),
        "Left remains uncapped when Right is Local-owned"
    );

    // 5. Micro-violation (2e-6 mm) displays distinct 6-decimal required vs limit in edit boundary error.
    let mut micro_doc = doc.clone();
    let base_h = resolved(&micro_doc, &target).0.enclosure_height_mm.unwrap();
    let micro_err = apply(
        &mut micro_doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                max_height_mm: Some(base_h - 0.000002),
                ..ExteriorProfileSpec::default()
            }),
            mounting_hole: None,
        },
    )
    .expect_err("2e-6 mm violation outside 1e-6 tolerance must reject");
    assert!(
        micro_err.contains(&format!("{base_h:.6}"))
            && micro_err.contains(&format!("{:.6}", base_h - 0.000002)),
        "expected 6-decimal distinct required vs limit strings: {micro_err}"
    );
}

#[test]
fn flat_floor_recess_toggle_requires_envelope_and_persists_across_refits() {
    let target = board_target();
    let mut empty_doc = outlined(&[(120.0, 90.0)], None);
    let err = apply(
        &mut empty_doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::Battery(BatteryChange::SetRecessInFloor(true)),
            mounting_hole: None,
        },
    )
    .expect_err("setting recess_in_floor without a battery must fail");
    assert!(err.contains("battery"), "{err}");

    let mut document = outlined(&[(120.0, 90.0)], None);
    document.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let before = enable_battery(&mut document, target.clone());
    assert!(!before.recess_in_floor);

    let recessed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetRecessInFloor(true)),
    )
    .unwrap();
    assert!(recessed.recess_in_floor);

    let preset = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetPreset(Some("302025".into()))),
    )
    .unwrap();
    assert!(
        preset.recess_in_floor,
        "SetPreset must preserve recess_in_floor"
    );

    let followed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetFollowUnderside(true)),
    )
    .unwrap();
    assert!(
        followed.recess_in_floor,
        "SetFollowUnderside must preserve recess_in_floor"
    );

    let auto_placed = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::AutoPlace),
    )
    .unwrap();
    assert!(
        auto_placed.recess_in_floor,
        "AutoPlace must preserve recess_in_floor"
    );

    let cleared = edit(
        &mut document,
        &target,
        MechanicalChange::Battery(BatteryChange::SetRecessInFloor(false)),
    )
    .unwrap();
    assert!(!cleared.recess_in_floor);
}

#[test]
fn enabling_flat_floor_recess_rescues_tight_max_height_cap_and_supports_partial_repair() {
    let target = board_target();
    let mut doc = outlined(&[(120.0, 90.0)], None);
    doc.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    let mut cfg = edit_configuration();
    cfg.architecture = EnclosureArchitecture::Tray {
        profile: TrayProfile::Recessed,
        rim_height_mm: None,
    };
    cfg.exterior_profile = ExteriorProfileSpec::default();
    cfg.bottom_thickness = 3.0;
    doc.mechanical = Some(cfg);

    enable_battery(&mut doc, target.clone());
    let flat_h = resolved(&doc, &target).0.enclosure_height_mm.unwrap();

    // Verify exact 1.8 mm height savings (3.0 mm bottom slab -> 1.2 mm FDM target pocket floor).
    let mut probe_recess = doc.clone();
    edit(
        &mut probe_recess,
        &target,
        MechanicalChange::Battery(BatteryChange::SetRecessInFloor(true)),
    )
    .unwrap();
    let recessed_h = resolved(&probe_recess, &target)
        .0
        .enclosure_height_mm
        .unwrap();
    assert!(
        ((flat_h - recessed_h) - 1.8).abs() < 1e-6,
        "expected exact 1.8 mm height reduction on 3.0 mm slab: flat={flat_h}, recessed={recessed_h}"
    );

    // Loaded document already over a tight cap achievable ONLY with recess_in_floor = true.
    let tight_cap = recessed_h + 0.05;
    doc.mechanical
        .as_mut()
        .unwrap()
        .exterior_profile
        .max_height_mm = Some(tight_cap);
    edit(
        &mut doc,
        &target,
        MechanicalChange::Battery(BatteryChange::SetRecessInFloor(true)),
    )
    .expect("enabling flat-floor recess satisfies tight max_height_mm cap");
    assert!(resolved(&doc, &target).0.enclosure_height_mm.unwrap() <= tight_cap + 1e-6);
    assert!(
        edit(
            &mut doc,
            &target,
            MechanicalChange::Battery(BatteryChange::SetRecessInFloor(false)),
        )
        .is_err(),
        "turning flat-floor recess off would breach the cap again and must reject"
    );

    // Partial-repair policy: an even tighter already-violated cap permits enabling
    // recess_in_floor because height strictly decreases, while disabling it later rejects.
    let mut strict_doc = outlined(&[(120.0, 90.0)], None);
    strict_doc.outline = vec![rect("outline-0", 120.0, 90.0, 120.0, 80.0)];
    strict_doc.mechanical = doc.mechanical.clone();
    strict_doc
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .recess_in_floor = false;
    strict_doc
        .mechanical
        .as_mut()
        .unwrap()
        .exterior_profile
        .max_height_mm = Some(recessed_h - 0.5);
    edit(
        &mut strict_doc,
        &target,
        MechanicalChange::Battery(BatteryChange::SetRecessInFloor(true)),
    )
    .expect("partial height reduction via SetRecessInFloor(true) must be permitted");
    assert!(
        edit(
            &mut strict_doc,
            &target,
            MechanicalChange::Battery(BatteryChange::SetRecessInFloor(false)),
        )
        .is_err(),
        "reverting partial repair must reject"
    );
}
