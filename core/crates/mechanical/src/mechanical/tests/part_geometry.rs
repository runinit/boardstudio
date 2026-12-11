use super::*;
use crate::test_support::*;
use serde_json::json;

fn has(assembly: &MechanicalAssembly, id: &str, severity: Severity) -> bool {
    assembly
        .diagnostics
        .iter()
        .any(|finding| finding.id == id && finding.severity == severity)
}

fn clearance_profile(definition_id: &str, z: f64, height: f64) -> MechanicalPartProfile {
    let mut profile = profile(definition_id);
    profile.clearance_volumes = Some(vec![CaseOpening {
        z,
        height,
        points: rectangle(-1.0, -1.0, 1.0, 1.0).points,
    }]);
    profile
}

#[test]
fn back_surface_volumes_flip_below_the_pcb_and_degenerate_volumes_are_reported() {
    let mut surface = definition("surface", "connector", None);
    surface.hardware_profile = Some(
        serde_json::from_value(json!({
            "source": {"repository": "r", "revision": "1", "path": "p", "license": "MIT"},
            "footprintSurfaceVolumes": true
        }))
        .unwrap(),
    );
    let mut doc = ProjectDoc::empty("volumes", "volumes");
    doc.definitions = vec![surface, definition("plain", "connector", None)];
    doc.parts = vec![
        part_full("front", "surface", "J1", 20.0, 20.0, 0.0, Side::Front),
        part_full("back", "surface", "J2", 40.0, 20.0, 0.0, Side::Back),
        part_full("flat", "plain", "J3", 60.0, 20.0, 0.0, Side::Front),
    ];
    doc.boards.push(board(
        "board",
        doc.parts.iter().map(|part| part.id.clone()).collect(),
        1.6,
    ));
    let mut configuration = config();
    // The volume reaches the plate layer when it is measured above the board.
    configuration.profiles = vec![
        clearance_profile("surface", 3.0, 2.0),
        // A zero-height volume is degenerate for any part.
        clearance_profile("plain", 1.0, 0.0),
    ];
    doc.mechanical = Some(configuration);
    let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 80.0, 40.0)]);

    assert!(has(
        &assembly,
        "mechanical:component-plate:front",
        Severity::Warning
    ));
    // A back-side footprint-surface volume is measured downward from the PCB,
    // so the same profile no longer reaches the plate.
    assert!(!has(
        &assembly,
        "mechanical:component-plate:back",
        Severity::Warning
    ));
    assert!(has(
        &assembly,
        "mechanical:clearance-volume:flat",
        Severity::Error
    ));
    assert!(assembly.generation_blocked);
}

#[test]
fn custom_plate_stabilizers_rotate_into_the_plate_and_invalid_overrides_are_reported() {
    let custom = |plate_to_pcb: f64| {
        let mut profile = profile("custom-stabilizer");
        profile.plate_to_pcb = plate_to_pcb;
        profile.cutouts = vec![vec![
            Vec2 { x: 10.0, y: 0.0 },
            Vec2 { x: 14.0, y: 0.0 },
            Vec2 { x: 10.0, y: 1.0 },
        ]];
        profile
    };
    let resolve_with = |kind: MechanicalStabilizerKind, units: f64, profile| {
        let mut doc = switch_document(
            vec![part_at("key", "switch", 20.0, 20.0)],
            vec![definition("switch", "switch", None)],
        );
        let mut configuration = config();
        configuration.profiles.push(
            builtin_profile("switch".into(), MechanicalBuiltinProfile::MxSwitch, 3.5).unwrap(),
        );
        configuration.stabilizers = Some(vec![MechanicalStabilizerOverride {
            part_id: "key".into(),
            kind,
            units,
            rotation: Some(90.0),
            profile,
        }]);
        doc.mechanical = Some(configuration);
        resolve(&doc, &[rectangle(0.0, 0.0, 45.0, 45.0)])
    };

    let accepted = resolve_with(MechanicalStabilizerKind::PlateMount, 2.0, Some(custom(3.5)));
    assert!(has(
        &accepted,
        "mechanical:custom-stabilizer:key",
        Severity::Warning
    ));
    let holes: Vec<_> = accepted.plate_contours.iter().filter(|c| c.hole).collect();
    assert_eq!(holes.len(), 2, "the switch cutout plus the custom cutout");
    // The 4 x 1 triangle is rotated a quarter turn, so it is taller than wide.
    let extent = |contour: &Contour, axis: fn(&Vec2) -> f64| {
        let values = contour.points.iter().map(axis);
        values.clone().fold(f64::NEG_INFINITY, f64::max) - values.fold(f64::INFINITY, f64::min)
    };
    assert!(holes.iter().any(|hole| {
        (extent(hole, |p| p.x) - 1.0).abs() < 1e-9 && (extent(hole, |p| p.y) - 4.0).abs() < 1e-9
    }));

    for (label, kind, units, profile, finding, severity) in [
        (
            "mismatched engagement",
            MechanicalStabilizerKind::PlateMount,
            2.0,
            Some(custom(9.0)),
            "mechanical:plate-stabilizer:key",
            Severity::Error,
        ),
        (
            "missing custom profile",
            MechanicalStabilizerKind::PlateMount,
            2.0,
            None,
            "mechanical:plate-stabilizer:key",
            Severity::Error,
        ),
        (
            "unqualified size",
            MechanicalStabilizerKind::PcbMount,
            3.0,
            None,
            "mechanical:stabilizer-size:key",
            Severity::Warning,
        ),
    ] {
        let rejected = resolve_with(kind, units, profile);
        assert!(has(&rejected, finding, severity.clone()), "{label}");
        assert_eq!(
            rejected.generation_blocked,
            severity == Severity::Error,
            "{label}"
        );
        assert_eq!(
            rejected.plate_contours.iter().filter(|c| c.hole).count(),
            1,
            "{label}: only the switch cutout remains"
        );
    }
}

#[test]
fn foam_fallback_uses_the_shared_effective_courtyard() {
    let definition: PartDefinition = serde_json::from_value(json!({
        "id": "pad-part", "name": "Pad part", "kind": "custom", "courtyard": [],
        "keycap": {"x": 10, "y": 6},
        "pads": [{"id": "a", "number": "1", "shape": "rect",
            "at": {"x": -6, "y": 0}, "size": {"x": 2, "y": 2}}]
    }))
    .unwrap();
    let part = part_at("u1", "pad-part", 0.0, 0.0);
    let (polygon, source) = fallback_foam_geometry(&part, &definition).unwrap();
    assert_eq!(source, CourtyardSource::Inferred);
    assert_eq!(
        polygon,
        definition
            .effective_courtyard(part.keycap)
            .points
            .into_owned()
    );
    assert_eq!(polygon[0], Vec2 { x: -7.25, y: -3.0 });
    assert_eq!(polygon[2], Vec2 { x: 5.0, y: 3.0 });

    let bare = crate::test_support::definition("bare", "custom", None);
    assert!(fallback_foam_geometry(&part, &bare).is_none());
}

#[test]
fn battery_edges_crossing_a_notch_or_enclosing_a_hole_are_reported() {
    let mut doc = ProjectDoc::empty("battery", "Battery");
    doc.boards.push(board("board", vec![], 1.6));
    let mut configuration = config();
    configuration.clearance = 0.;
    configuration.battery = Some(MechanicalBattery {
        at: Vec2 { x: 10., y: 14. },
        size: Vec3 {
            x: 10.,
            y: 4.,
            z: 3.,
        },
        cable_exit: Vec2 { x: 15., y: 14. },
        cable_width: Some(1.),
        angle_deg: 0.0,
        recess_in_wedge: true,
        preset: None,
    });
    doc.mechanical = Some(configuration);
    let outer = rectangle(0., 0., 20., 20.);
    let notch = Contour {
        hole: false,
        points: [
            [0., 0.],
            [20., 0.],
            [20., 20.],
            [11., 20.],
            [11., 13.],
            [9., 13.],
            [9., 20.],
            [0., 20.],
        ]
        .map(|[x, y]| Vec2 { x, y })
        .to_vec(),
    };
    let mut hole = rectangle(9.5, 13.5, 10.5, 14.5);
    hole.hole = true;
    for outline in [vec![notch], vec![outer.clone(), hole]] {
        let assembly = resolve(&doc, &outline);
        assert!(assembly.generation_blocked);
        assert!(has(
            &assembly,
            "mechanical:battery-containment",
            Severity::Error
        ));
    }
    let assembly = resolve(&doc, &[outer]);
    assert!(!has(
        &assembly,
        "mechanical:battery-containment",
        Severity::Error
    ));
}

fn rotated_cell(angle_deg: f64) -> MechanicalBattery {
    MechanicalBattery {
        at: Vec2 { x: 1.0, y: 2.0 },
        cable_exit: Vec2 { x: 21.0, y: 2.0 },
        size: Vec3 {
            x: 20.0,
            y: 10.0,
            z: 6.0,
        },
        cable_width: Some(2.0),
        angle_deg,
        recess_in_wedge: true,
        preset: None,
    }
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn battery_local_frame_is_identity_at_zero_and_orthonormal_at_every_yaw() {
    assert_eq!(
        battery_local_frame(0.0),
        (Vec2 { x: 1.0, y: 0.0 }, Vec2 { x: 0.0, y: 1.0 })
    );
    for angle in [45.0, 90.0, -30.0] {
        let (x_axis, y_axis) = battery_local_frame(angle);
        let theta = angle.to_radians();
        assert_close(x_axis.x, theta.cos());
        assert_close(x_axis.y, theta.sin());
        assert_close(y_axis.x, -theta.sin());
        assert_close(y_axis.y, theta.cos());
        assert_close(x_axis.x * x_axis.x + x_axis.y * x_axis.y, 1.0);
        assert_close(x_axis.x * y_axis.x + x_axis.y * y_axis.y, 0.0);
    }
}

#[test]
fn rotated_battery_exit_swings_the_cable_exit_by_the_angle_delta() {
    let mut battery = rotated_cell(0.0);
    battery.at = Vec2 { x: 0.0, y: 0.0 };
    battery.cable_exit = Vec2 { x: 12.0, y: 0.0 };
    let diagonal = 12.0 / 2.0_f64.sqrt();
    let radians = (-30.0_f64).to_radians();
    for (next, expected) in [
        (0.0, (12.0, 0.0)),
        (45.0, (diagonal, diagonal)),
        (90.0, (0.0, 12.0)),
        (-30.0, (12.0 * radians.cos(), 12.0 * radians.sin())),
    ] {
        let exit = rotated_battery_exit(&battery, next);
        assert_close(exit.x, expected.0);
        assert_close(exit.y, expected.1);
    }
}

#[test]
fn battery_edge_exits_rotate_with_the_cell_at_every_candidate_yaw() {
    let at = Vec2 { x: 1.0, y: 2.0 };
    let size = Vec2 { x: 20.0, y: 10.0 };
    let local_offsets = [(12.0, 0.0), (-12.0, 0.0), (0.0, 7.0), (0.0, -7.0)];
    for angle in [0.0, 45.0, 90.0, -30.0] {
        let (x_axis, y_axis) = battery_local_frame(angle);
        let exits = battery_edge_exits(at, size, angle, 2.0);
        for (exit, (ox, oy)) in exits.iter().zip(local_offsets) {
            assert_close(exit.x, at.x + x_axis.x * ox + y_axis.x * oy);
            assert_close(exit.y, at.y + x_axis.y * ox + y_axis.y * oy);
        }
    }
}

#[test]
fn rotated_battery_envelope_matches_local_corners_at_each_yaw() {
    let local_corners = [(-10.0, -5.0), (10.0, -5.0), (10.0, 5.0), (-10.0, 5.0)];
    for angle in [0.0, 45.0, 90.0, -30.0] {
        let battery = rotated_cell(angle);
        let envelope = crate::mechanical::part_geometry::battery_envelope(&battery, 0.0);
        assert_eq!(envelope.len(), 4);
        let (x_axis, y_axis) = battery_local_frame(angle);
        for (point, (lx, ly)) in envelope.iter().zip(local_corners) {
            assert_close(point.x, battery.at.x + x_axis.x * lx + y_axis.x * ly);
            assert_close(point.y, battery.at.y + x_axis.y * lx + y_axis.y * ly);
        }
        let (lo, hi) = crate::geometry2d::points_bounds(&envelope);
        assert_close((lo.x + hi.x) * 0.5, battery.at.x);
        assert_close((lo.y + hi.y) * 0.5, battery.at.y);
    }
}

#[test]
fn rotated_battery_keepout_contains_the_cell_inside_the_outline_at_each_yaw() {
    let outer = [rectangle(-100.0, -100.0, 100.0, 100.0)];
    for angle in [0.0, 45.0, 90.0, -30.0] {
        let battery = rotated_cell(angle);
        let keepout = battery_keepout(&battery, 0.4);
        assert!(keepout.len() >= 4);
        assert!(crate::geometry2d::polygon_within_contours(&keepout, &outer));
        for corner in crate::mechanical::part_geometry::battery_envelope(&battery, 0.0) {
            assert!(
                inside_outline(
                    corner,
                    &[Contour {
                        hole: false,
                        points: keepout.clone(),
                    }]
                ),
                "angle {angle}: corner {corner:?} escapes the keepout"
            );
        }
    }
}

#[test]
fn rotated_resized_battery_exit_keeps_the_same_cell_edge_at_each_yaw() {
    let new_size = Vec3 {
        x: 30.0,
        y: 10.0,
        z: 6.0,
    };
    for angle in [0.0, 45.0, 90.0, -30.0] {
        let mut battery = rotated_cell(angle);
        battery.at = Vec2 { x: 0.0, y: 0.0 };
        let (x_axis, _) = battery_local_frame(angle);
        // A 12 mm local +x exit is 2 mm past the 20 mm edge; resizing to 30 mm
        // keeps that stub, landing 17 mm out along the same rotated edge.
        battery.cable_exit = Vec2 {
            x: x_axis.x * 12.0,
            y: x_axis.y * 12.0,
        };
        let exit = resized_battery_exit(&battery, new_size);
        assert_close(exit.x, x_axis.x * 17.0);
        assert_close(exit.y, x_axis.y * 17.0);
    }
}

#[test]
fn profile_openings_use_component_side_and_reject_invalid_extrusions() {
    let mut doc = ProjectDoc::empty("profile-opening", "Profile opening");
    doc.boards
        .push(board("board", vec!["connector".into()], 1.6));
    doc.parts.push(part_full(
        "connector",
        "connector",
        "J1",
        20.0,
        20.0,
        0.0,
        Side::Back,
    ));
    let mut configuration = config();
    let mut profile = profile("connector");
    profile.openings = Some(vec![CaseOpening {
        points: rectangle(-2., -2., 2., 2.).points,
        z: 0.4,
        height: 2.0,
    }]);
    configuration.profiles = vec![profile];
    doc.mechanical = Some(configuration);
    let outline = [rectangle(0.0, 0.0, 40.0, 40.0)];
    let assembly = resolve(&doc, &outline);
    let bottom = assembly
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom")
        .unwrap();
    assert!((body_openings(bottom)[0].z + 4.0).abs() < 1e-9);

    doc.mechanical.as_mut().unwrap().profiles[0]
        .openings
        .as_mut()
        .unwrap()[0]
        .height = 0.;
    doc.mechanical.as_mut().unwrap().profiles[0]
        .openings
        .as_mut()
        .unwrap()
        .push(CaseOpening {
            points: rectangle(-1., -1., 1., 1.).points,
            z: 0.0,
            height: -1.0,
        });
    let assembly = resolve(&doc, &outline);
    assert!(assembly.generation_blocked);
    assert!(has(
        &assembly,
        "mechanical:profile-opening:0:connector",
        Severity::Error
    ));
    assert!(has(
        &assembly,
        "mechanical:profile-opening:1:connector",
        Severity::Error
    ));
}
