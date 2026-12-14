use super::*;
use crate::mechanical::shell_builder::ShellBuilder;
use crate::mechanical::tilt::{ResolvedUnderside, SlopedUnderside};
use crate::test_support::*;

fn ops_plate(id: &str, z: f64, thickness: f64) -> CaseIR {
    ShellBuilder::flat_plate(
        0,
        id,
        id,
        "board",
        if id == "plate" {
            BodyRole::Plate
        } else {
            BodyRole::MidLayer
        },
        z,
        thickness,
        vec![rectangle(0.0, 0.0, 60.0, 40.0)],
    )
    .unwrap()
    .build()
}

fn ops_bottom(z_bottom: f64, floor_z: f64, wall_top: f64) -> CaseIR {
    ShellBuilder::walled_tub(
        0,
        "bottom",
        "bottom",
        "board",
        z_bottom,
        floor_z,
        wall_top,
        2.0,
        None,
        None,
        vec![rectangle(0.0, 0.0, 60.0, 40.0)],
    )
    .unwrap()
    .build()
}

fn ops_lid(id: &str, z_base: f64, thickness: f64, stock_top: f64) -> CaseIR {
    let mut shell = ShellBuilder::multi_band_shell(
        0,
        id,
        id,
        "board",
        BodyRole::TopCase,
        z_base,
        thickness,
        vec![rectangle(0.0, 0.0, 60.0, 40.0)],
    );
    shell
        .extrude_band(
            "shell-stock",
            &[rectangle(0.0, 0.0, 60.0, 40.0)],
            z_base,
            stock_top,
        )
        .unwrap();
    shell.build()
}

fn base_joint(kind: JointKind, id: &str, receiver: &str, pass_through: Vec<&str>) -> JointSpec {
    JointSpec {
        id: id.into(),
        kind,
        at: Vec2 { x: 20.0, y: 20.0 },
        axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        z_from: -4.0,
        z_to: 0.0,
        hole_diameter: 2.2,
        boss_diameter: Some(6.0),
        receiver_body_id: receiver.into(),
        pass_through_body_ids: pass_through.into_iter().map(String::from).collect(),
        needs_pcb_hole: true,
        pcb_keepout_diameter: None,
        hardware: None,
    }
}

fn find_op<'a>(ops: &'a [BodyOp], prefix: &str) -> &'a BodyOp {
    ops.iter()
        .find(|op| op.id().starts_with(prefix))
        .unwrap_or_else(|| panic!("missing {prefix} in {ops:?}"))
}

fn cylinder_span(op: &BodyOp) -> (f64, f64, f64) {
    match op {
        BodyOp::UnionCylinder {
            radius,
            z_min,
            z_max,
            ..
        }
        | BodyOp::SubtractCylinder {
            radius,
            z_min,
            z_max,
            ..
        } => (*radius, *z_min, *z_max),
        other => panic!("expected cylinder, got {other:?}"),
    }
}

#[test]
fn closure_screw_creates_boss_on_walled_bottom_hole_on_plate_and_pcb_requirement() {
    let cfg = config();
    let mut bodies = vec![ops_plate("plate", 3.5, 1.5), ops_bottom(-6.0, -4.0, 2.0)];
    let joints = vec![base_joint(
        JointKind::ClosureScrew,
        "closure-1",
        "bottom",
        vec!["plate"],
    )];

    let compiled = compile_joints(&joints, &bodies, &cfg);
    let bottom_ops = &compiled.ops_by_body["bottom"];
    let (radius, z_min, z_max) = cylinder_span(find_op(bottom_ops, "boss:closure-1"));
    assert!((radius - 3.0).abs() < 1e-9);
    assert!((z_min - -4.0).abs() < 1e-9);
    assert!((z_max - 0.0).abs() < 1e-9);
    let (radius, z_min, z_max) = cylinder_span(find_op(bottom_ops, "hole:closure-1"));
    assert!((radius - 1.1).abs() < 1e-9);
    assert!((z_min - -6.0).abs() < 1e-9);
    assert!((z_max - 2.0).abs() < 1e-9);

    let plate_ops = &compiled.ops_by_body["plate"];
    assert_eq!(plate_ops.len(), 1);
    let (radius, z_min, z_max) = cylinder_span(find_op(plate_ops, "hole:closure-1"));
    assert!((radius - 1.1).abs() < 1e-9);
    assert!((z_min - 3.5).abs() < 1e-9);
    assert!((z_max - 5.0).abs() < 1e-9);

    assert_eq!(compiled.pcb_requirements.len(), 1);
    apply_compiled_joints(&mut bodies, &compiled);
    assert!(
        bodies[1]
            .body
            .ops
            .iter()
            .any(|op| op.id().starts_with("boss:closure-1"))
    );

    assert!((compiled.pcb_requirements[0].requirement.drill_diameter - 6.4).abs() < 1e-9);
    assert!((compiled.pcb_requirements[0].requirement.keepout_diameter - 6.4).abs() < 1e-9);
}

#[test]
fn tray_standoff_and_rigid_support_derive_distinct_pcb_drill_diameters() {
    let tray_cfg = config();
    let bodies = vec![ops_plate("plate", 3.5, 1.5), ops_bottom(-6.0, -4.0, 2.0)];

    let tray_compiled = compile_joints(
        &[base_joint(
            JointKind::TrayStandoff,
            "standoff-1",
            "bottom",
            vec![],
        )],
        &bodies,
        &tray_cfg,
    );
    assert!(matches!(
        find_op(&tray_compiled.ops_by_body["bottom"], "boss:standoff-1"),
        BodyOp::UnionCylinder { .. }
    ));
    assert!(!tray_compiled.ops_by_body.contains_key("plate"));
    assert!((tray_compiled.pcb_requirements[0].requirement.drill_diameter - 2.2).abs() < 1e-9);
    assert!(
        (tray_compiled.pcb_requirements[0]
            .requirement
            .keepout_diameter
            - 6.4)
            .abs()
            < 1e-9
    );

    let rigid_cfg = config();
    let rigid_compiled = compile_joints(
        &[base_joint(
            JointKind::RigidSupport,
            "rigid-1",
            "bottom",
            vec!["plate"],
        )],
        &bodies,
        &rigid_cfg,
    );
    assert!(matches!(
        find_op(&rigid_compiled.ops_by_body["bottom"], "boss:rigid-1"),
        BodyOp::UnionCylinder { .. }
    ));
    assert!(matches!(
        find_op(&rigid_compiled.ops_by_body["plate"], "hole:rigid-1"),
        BodyOp::SubtractCylinder { .. }
    ));
    assert!(
        (rigid_compiled.pcb_requirements[0]
            .requirement
            .drill_diameter
            - 6.4)
            .abs()
            < 1e-9
    );
}

#[test]
fn top_mount_screw_emits_insert_or_tap_and_counterbore_semantics() {
    let mut cfg = config();
    cfg.method = PlateMethod::Printed;
    let bodies = vec![
        ops_plate("plate", 3.5, 2.5),
        ops_lid("top-case", 5.0, 3.0, 14.0),
    ];
    let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec!["plate"]);
    joint.needs_pcb_hole = false;
    joint.z_from = 5.0;
    joint.z_to = 8.0;

    let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
    let seat = find_op(&compiled.ops_by_body["top-case"], "seat:top-1");
    let BodyOp::SubtractCylinder {
        z_min,
        z_max,
        radius,
        semantic,
        ..
    } = seat
    else {
        panic!("expected seat bore, got {seat:?}");
    };
    assert_eq!(*semantic, Some(FeatureSemantic::HeatSetInsert));
    // Pilot diameter for heat-set M2 insert is 3.2 mm (not clearance 2.2 mm).
    assert!((radius * 2.0 - 3.2).abs() < 1e-9);
    assert!((*z_min - 5.0).abs() < 1e-9);
    assert!(*z_max > *z_min);
    let bore = find_op(&compiled.ops_by_body["plate"], "counterbore:top-1");
    assert!(
        matches!(
            bore,
            BodyOp::SubtractCylinder {
                semantic: Some(FeatureSemantic::Counterbore),
                ..
            }
        ),
        "expected counterbore, got {bore:?}"
    );
    assert!(compiled.pcb_requirements.is_empty());

    cfg.method = PlateMethod::Cnc;
    let cnc_compiled = compile_joints(&[joint], &bodies, &cfg);
    let seat = find_op(&cnc_compiled.ops_by_body["top-case"], "seat:top-1");
    let BodyOp::SubtractCylinder {
        radius, semantic, ..
    } = seat
    else {
        panic!("expected seat bore, got {seat:?}");
    };
    assert_eq!(*semantic, Some(FeatureSemantic::TappedHole));
    assert!((radius * 2.0 - 1.7).abs() < 1e-9);
}

#[test]
fn downward_axis_and_flat_head_emit_upper_face_countersink_cone_and_hardware() {
    let cfg = config();
    let bodies = vec![ops_plate("plate", 3.5, 2.5), ops_bottom(-6.0, -4.0, 2.0)];
    let mut joint = base_joint(JointKind::BottomMountScrew, "bm-1", "bottom", vec!["plate"]);
    joint.axis = Vec3 {
        x: 0.0,
        y: 0.0,
        z: -1.0,
    };
    joint.z_from = 3.5;
    joint.z_to = -4.0;
    joint.hardware = Some(JointHardwareSpec {
        designation: "M2 × 6 flat head".into(),
        thread: "M2 × 0.4".into(),
        thread_diameter: 2.0,
        pilot_diameter: 1.6,
        seat_depth: 3.0,
        head_diameter: 4.0,
        head_height: 1.2,
        head_profile: ScrewHeadProfile::Countersunk,
        screw_length: 6.0,
        seat_lead: None,
        seat_entry_z: None,
        seat_semantic: None,
        insert_length: None,
        hardware_notes: None,
    });
    let compiled = compile_joints(&[joint], &bodies, &cfg);
    let cone = find_op(&compiled.ops_by_body["plate"], "countersink:bm-1");
    let BodyOp::SubtractCone {
        z_min,
        z_max,
        r_bottom,
        r_top,
        semantic,
        ..
    } = cone
    else {
        panic!("expected countersink cone, got {cone:?}");
    };
    assert_eq!(*semantic, Some(FeatureSemantic::Countersink));
    // Entry body is plate [3.5, 6.0]; downward screw enters from top face (6.0 - 1.2 = 4.8),
    // flaring from the 2.2 mm shaft at the cone base to the 4.0 mm head at the top face.
    assert!((*z_min - 4.8).abs() < 1e-9);
    assert!((*z_max - 6.0).abs() < 1e-9);
    assert!((r_bottom * 2.0 - 2.2).abs() < 1e-9);
    assert!((r_top * 2.0 - 4.0).abs() < 1e-9);
    // Receiver seat sits at top end of bottom boss [3.5 - 3.0 = 0.5, 3.5].
    let seat = find_op(&compiled.ops_by_body["bottom"], "seat:bm-1");
    let BodyOp::SubtractCylinder { z_min, radius, .. } = seat else {
        panic!("expected receiver seat, got {seat:?}");
    };
    assert!((*z_min - 0.5).abs() < 1e-9);
    assert!((radius * 2.0 - 1.6).abs() < 1e-9);
    assert_eq!(compiled.hardware.len(), 1);
    assert_eq!(compiled.hardware[0].thread, "M2 × 0.4");
}

#[test]
fn upward_countersink_cone_flares_toward_the_lower_entry_face() {
    let cfg = config();
    let bodies = vec![ops_plate("plate", 3.5, 2.5), ops_bottom(-6.0, -4.0, 2.0)];
    let mut joint = base_joint(JointKind::BottomMountScrew, "up-1", "bottom", vec!["plate"]);
    joint.z_from = -4.0;
    joint.z_to = 3.5;
    joint.hardware = Some(JointHardwareSpec {
        designation: "M2 × 6 flat head".into(),
        thread: "M2 × 0.4".into(),
        thread_diameter: 2.0,
        pilot_diameter: 1.6,
        seat_depth: 3.0,
        head_diameter: 4.0,
        head_height: 1.2,
        head_profile: ScrewHeadProfile::Countersunk,
        screw_length: 6.0,
        seat_lead: None,
        seat_entry_z: None,
        seat_semantic: None,
        insert_length: None,
        hardware_notes: None,
    });
    let compiled = compile_joints(&[joint], &bodies, &cfg);
    let cone = find_op(&compiled.ops_by_body["plate"], "countersink:up-1");
    let BodyOp::SubtractCone {
        z_min,
        z_max,
        r_bottom,
        r_top,
        ..
    } = cone
    else {
        panic!("expected countersink cone, got {cone:?}");
    };
    // Upward screw enters the lower face: wide head at the cone base.
    assert!((*z_min - 3.5).abs() < 1e-9);
    assert!((*z_max - 4.7).abs() < 1e-9);
    assert!((r_bottom * 2.0 - 4.0).abs() < 1e-9);
    assert!((r_top * 2.0 - 2.2).abs() < 1e-9);
}

#[test]
fn tray_standoff_emits_bounded_blind_seat_with_solid_roof() {
    let mut cfg = config();
    cfg.method = PlateMethod::Printed;
    // Bottom Tray stock [-6, 2]; post spans floor top (-4) to PCB underside (0).
    let bodies = vec![ops_bottom(-6.0, -4.0, 2.0)];
    let mut joint = base_joint(JointKind::TrayStandoff, "post-1", "bottom", vec![]);
    joint.z_from = -4.0;
    joint.z_to = 0.0;
    joint.needs_pcb_hole = true;

    let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
    assert!(
        compiled.diagnostics.is_empty(),
        "{:?}",
        compiled.diagnostics
    );
    // Top-entry screw seats at the post top, leaving the floor slab solid.
    let seat = find_op(&compiled.ops_by_body["bottom"], "seat:post-1");
    let BodyOp::SubtractCylinder {
        z_min,
        z_max,
        radius,
        semantic,
        ..
    } = seat
    else {
        panic!("expected blind post seat, got {seat:?}");
    };
    assert!((*z_min - -3.5).abs() < 1e-9, "seat z = {z_min}");
    assert!((*z_max - 0.0).abs() < 1e-9, "seat top = {z_max}");
    assert!((radius * 2.0 - 3.2).abs() < 1e-9, "insert pilot");
    assert_eq!(*semantic, Some(FeatureSemantic::HeatSetInsert));
    // Roof below the bore end to the exterior bottom face.
    let roof = z_min - -6.0;
    assert!(roof >= MIN_BLIND_ROOF_MM, "roof = {roof}");
    // Boss union stays so the post itself is still emitted, and the blind
    // drill is replaced by its bounded seat bore.
    assert!(matches!(
        find_op(&compiled.ops_by_body["bottom"], "boss:post-1"),
        BodyOp::UnionCylinder { .. }
    ));
    assert!(
        !compiled.ops_by_body["bottom"]
            .iter()
            .any(|op| op.id().starts_with("hole:post-1")),
        "blind drill must be suppressed: {:?}",
        compiled.ops_by_body["bottom"]
    );
}

#[test]
fn shallow_top_receiver_clamps_seat_to_preserve_blind_roof() {
    let mut cfg = config();
    cfg.method = PlateMethod::Printed;
    // Top-case slab [5, 7]: only 2.0 mm of stock above the plate-top entry.
    let mut slab = ops_plate("top-case", 5.0, 2.0);
    slab.body.role = BodyRole::TopCase;
    let bodies = vec![slab];
    let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec![]);
    joint.z_from = 5.0;
    joint.z_to = 7.0;
    joint.needs_pcb_hole = false;

    let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
    let seat = find_op(&compiled.ops_by_body["top-case"], "seat:top-1");
    let BodyOp::SubtractCylinder {
        z_min,
        z_max,
        radius,
        ..
    } = seat
    else {
        panic!("expected clamped blind seat, got {seat:?}");
    };
    assert!(
        (*z_min - 5.0).abs() < 1e-9,
        "seat stays anchored at entry, z = {z_min}"
    );
    assert!(
        (*z_max - 5.5).abs() < 1e-9,
        "seat clamped to 0.5 mm, top = {z_max}"
    );
    assert!((radius * 2.0 - 3.2).abs() < 1e-9, "insert pilot");
    let roof = 7.0 - z_max;
    assert!(roof >= MIN_BLIND_ROOF_MM - 1e-9, "roof = {roof}");
    assert_eq!(compiled.diagnostics.len(), 1);
    assert_eq!(
        compiled.diagnostics[0].severity,
        Severity::Warning,
        "{:?}",
        compiled.diagnostics
    );
    assert!(
        compiled.diagnostics[0].message.contains("1.50 mm"),
        "{}",
        compiled.diagnostics[0].message
    );
}

#[test]
fn receiver_without_blind_stock_reports_an_error() {
    let mut cfg = config();
    cfg.method = PlateMethod::Cnc;
    // Top-case slab [5, 6]: entry at 5 leaves 1.0 mm, below the 1.5 mm roof.
    let mut slab = ops_plate("top-case", 5.0, 1.0);
    slab.body.role = BodyRole::TopCase;
    let bodies = vec![slab];
    let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec![]);
    joint.z_from = 5.0;
    joint.z_to = 6.0;
    joint.needs_pcb_hole = false;

    let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
    assert!(
        !compiled.ops_by_body["top-case"]
            .iter()
            .any(|op| op.id().starts_with("seat:")),
        "no seat without roof stock"
    );
    assert_eq!(compiled.diagnostics.len(), 1);
    assert_eq!(compiled.diagnostics[0].id, "mechanical:blind-receiver");
    assert_eq!(compiled.diagnostics[0].severity, Severity::Error);
    assert!(
        compiled.diagnostics[0].message.contains("solid roof"),
        "{}",
        compiled.diagnostics[0].message
    );
}

#[test]
fn through_closure_drill_stays_while_blind_post_drill_is_suppressed() {
    let cfg = config();
    let bodies = vec![ops_bottom(-6.0, -4.0, 2.0)];
    let mut post = base_joint(JointKind::TrayStandoff, "post", "bottom", vec![]);
    post.z_from = -4.0;
    post.z_to = 0.0;
    let mut closure = base_joint(JointKind::ClosureScrew, "cl", "bottom", vec![]);
    closure.at = Vec2 { x: 40.0, y: 20.0 };

    let compiled = compile_joints(&[post, closure], &bodies, &cfg);
    let ops = &compiled.ops_by_body["bottom"];
    // Both mounts keep their boss unions.
    for id in ["boss:post", "boss:cl"] {
        assert!(
            ops.iter().any(
                |op| matches!(op, BodyOp::UnionCylinder { id: op_id, .. } if op_id.starts_with(id))
            ),
            "missing {id} in {ops:?}"
        );
    }
    // The blind post drill is replaced by its bounded seat bore; the
    // through closure drill stays.
    assert!(
        !ops.iter().any(
            |op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("hole:post"))
        ),
        "blind drill must be suppressed: {ops:?}"
    );
    assert!(
        ops.iter().any(
            |op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("hole:cl"))
        ),
        "through drill must stay: {ops:?}"
    );
    assert!(
        ops.iter().any(|op| matches!(op, BodyOp::SubtractCylinder { id, semantic, .. } if id.starts_with("seat:post") && *semantic == Some(FeatureSemantic::HeatSetInsert))),
        "bounded seat bore must stay: {ops:?}"
    );
}

#[test]
fn sandwich_through_bolt_and_sheet_bottom_downgrade_bosses_to_holes() {
    let mut cfg = config();
    cfg.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Sheet,
        middle_frame: false,
    };
    let bodies = vec![
        ops_plate("plate", 3.5, 2.0),
        ops_plate("middle-frame", -2.0, 5.5),
        ops_plate("bottom", -4.0, 2.0),
    ];
    let bolt = base_joint(
        JointKind::SandwichThroughBolt,
        "bolt-1",
        "bottom",
        vec!["plate", "middle-frame"],
    );
    let compiled = compile_joints(&[bolt], &bodies, &cfg);

    for body_id in ["plate", "middle-frame", "bottom"] {
        let ops = &compiled.ops_by_body[body_id];
        assert!(
            ops.iter()
                .any(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("hole:bolt-1"))),
            "{body_id} keeps a through hole: {ops:?}"
        );
        assert!(
            !ops.iter()
                .any(|op| matches!(op, BodyOp::UnionCylinder { .. })),
            "{body_id} downgrades bosses: {ops:?}"
        );
    }
    let bore = find_op(&compiled.ops_by_body["plate"], "counterbore:bolt-1");
    assert!(
        matches!(
            bore,
            BodyOp::SubtractCylinder {
                semantic: Some(FeatureSemantic::Counterbore),
                ..
            }
        ),
        "expected counterbore, got {bore:?}"
    );
    assert_eq!(compiled.pcb_requirements.len(), 1);
}

#[test]
fn daughterboard_mount_enters_from_standoff_top_not_sealed_inside() {
    let cfg = config();
    let bodies = vec![ops_bottom(-4.6, -1.6, 4.4)];
    let mut joint = base_joint(JointKind::DaughterboardMount, "db-0", "bottom", vec![]);
    joint.z_from = -1.6;
    joint.z_to = 3.4; // 5.0 mm standoff above floor
    let compiled = compile_joints(&[joint], &bodies, &cfg);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != Severity::Error),
        "{:?}",
        compiled.diagnostics
    );
    let seat = find_op(&compiled.ops_by_body["bottom"], "seat:db-0");
    let BodyOp::SubtractCylinder { z_min, z_max, .. } = seat else {
        panic!("expected daughterboard blind seat, got {seat:?}");
    };
    assert!(
        (z_max - 3.4).abs() < 1e-6,
        "daughterboard seat must open at standoff top 3.4, got [{z_min}, {z_max}]"
    );
    assert!(*z_min > -4.6 + MIN_BLIND_ROOF_MM - 1e-6);
}

#[test]
fn ops_lid_boss_hangs_from_roof_not_base_plus_thickness() {
    let mut cfg = config();
    cfg.method = PlateMethod::Printed;
    // Lid walls span [2, 8] (`wall_z_max = 8`), roof slab spans [8, 10].
    let bodies = vec![ops_lid("top-case", 2.0, 2.0, 10.0)];
    let mut joint = base_joint(JointKind::TopMountScrew, "top-boss", "top-case", vec![]);
    joint.z_from = 5.0;
    joint.z_to = 8.0;
    joint.needs_pcb_hole = false;

    let compiled = compile_joints(&[joint], &bodies, &cfg);

    let boss = find_op(&compiled.ops_by_body["top-case"], "boss:top-boss");
    let (_, z_min, z_max) = cylinder_span(boss);
    assert_eq!((z_min, z_max), (5.0, 8.0));
}

#[test]
fn ops_mounts_sharing_joint_id_emit_unique_op_ids() {
    let cfg = config();
    let mut bodies = vec![ops_bottom(-6.0, -4.0, 2.0)];
    let first = base_joint(JointKind::ClosureScrew, "shared", "bottom", vec![]);
    let mut second = base_joint(JointKind::ClosureScrew, "shared", "bottom", vec![]);
    second.at = Vec2 { x: 40.0, y: 20.0 };

    let compiled = compile_joints(&[first, second], &bodies, &cfg);
    apply_compiled_joints(&mut bodies, &compiled);

    let ids: Vec<&str> = bodies[0].body.ops.iter().map(BodyOp::id).collect();
    let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "duplicate op IDs: {ids:?}");
    assert_eq!(
        bodies[0]
            .body
            .ops
            .iter()
            .filter(|op| matches!(
                op,
                BodyOp::UnionCylinder { id, .. } | BodyOp::SubtractCylinder { id, .. }
                if id.starts_with("boss:shared") || id.starts_with("hole:shared")
            ))
            .count(),
        4,
        "2*(boss+hole): {ids:?}"
    );
}

#[test]
fn tilted_bottom_extends_holes_and_seats_to_stock_z_min() {
    let cfg = config();
    // 6° typing wedge over y = [0, 40]: plane anchored at the flat base
    // (-6.0) drops to z_deepest at the rear; stock pre-extends 1 mm below.
    let plane = SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 30.0, y: 0.0 }, -6.0).unwrap();
    let lo = Vec2 { x: 0.0, y: 0.0 };
    let hi = Vec2 { x: 60.0, y: 40.0 };
    let z_deepest = plane.min_height_over_bounds(lo, hi);
    let stock_z_min = z_deepest - 1.0;
    let resolved = ResolvedUnderside {
        plane,
        lo,
        hi,
        z_front: -6.0,
        z_deepest,
        stock_z_min,
    };
    let bottom = ShellBuilder::walled_tub(
        0,
        "bottom",
        "bottom",
        "board",
        -6.0,
        -4.0,
        2.0,
        2.0,
        None,
        Some(resolved),
        vec![rectangle(0.0, 0.0, 60.0, 40.0)],
    )
    .unwrap()
    .build();
    assert_eq!(bottom.body.z, Some(z_deepest));
    let bodies = vec![bottom];

    // Through closure drill spans the pre-extended stock.
    let mut closure = base_joint(JointKind::ClosureScrew, "cl", "bottom", vec![]);
    closure.at = Vec2 { x: 40.0, y: 20.0 };
    closure.z_from = z_deepest;
    closure.z_to = 0.0;
    // Bottom-entry blind seat starting at the nominal base extends down.
    let mut seat_joint = base_joint(JointKind::BottomMountScrew, "bm", "bottom", vec![]);
    seat_joint.z_from = z_deepest;
    seat_joint.z_to = 0.0;
    seat_joint.needs_pcb_hole = false;
    let compiled = compile_joints(&[closure, seat_joint], &bodies, &cfg);
    let ops = &compiled.ops_by_body["bottom"];
    let hole = find_op(ops, "hole:cl");
    let (_, z_min, _) = cylinder_span(hole);
    assert!(
        (z_min - stock_z_min).abs() < 1e-9,
        "through hole must reach stock_z_min {stock_z_min}, got {z_min}"
    );
    let seat = find_op(ops, "seat:bm");
    let BodyOp::SubtractCylinder { z_min, .. } = seat else {
        panic!("expected blind seat bore, got {seat:?}");
    };
    assert!(
        (*z_min - stock_z_min).abs() < 1e-9,
        "seat must extend to stock_z_min {stock_z_min}, got {z_min}"
    );
}

#[test]
fn tilted_bottom_countersink_gains_downward_clearance_cylinder() {
    let cfg = config();
    let plane = SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 30.0, y: 0.0 }, -6.0).unwrap();
    let lo = Vec2 { x: 0.0, y: 0.0 };
    let hi = Vec2 { x: 60.0, y: 40.0 };
    let z_deepest = plane.min_height_over_bounds(lo, hi);
    let stock_z_min = z_deepest - 1.0;
    let resolved = ResolvedUnderside {
        plane,
        lo,
        hi,
        z_front: -6.0,
        z_deepest,
        stock_z_min,
    };
    let bottom = ShellBuilder::walled_tub(
        0,
        "bottom",
        "bottom",
        "board",
        -6.0,
        -4.0,
        2.0,
        2.0,
        None,
        Some(resolved),
        vec![rectangle(0.0, 0.0, 60.0, 40.0)],
    )
    .unwrap()
    .build();
    let bodies = vec![bottom];

    // Bottom-entry countersunk screw through the tilted bottom shell.
    let mut joint = base_joint(JointKind::BottomMountScrew, "cs", "bottom", vec!["bottom"]);
    joint.z_from = z_deepest;
    joint.z_to = 0.0;
    joint.needs_pcb_hole = false;
    joint.hardware = Some(JointHardwareSpec {
        designation: "M2 × 6 flat head".into(),
        thread: "M2 × 0.4".into(),
        thread_diameter: 2.0,
        pilot_diameter: 1.6,
        seat_depth: 3.0,
        head_diameter: 4.0,
        head_height: 1.2,
        head_profile: ScrewHeadProfile::Countersunk,
        screw_length: 6.0,
        seat_lead: None,
        seat_entry_z: None,
        seat_semantic: None,
        insert_length: None,
        hardware_notes: None,
    });
    let compiled = compile_joints(&[joint], &bodies, &cfg);
    let ops = &compiled.ops_by_body["bottom"];
    let cone = find_op(ops, "countersink:cs");
    let BodyOp::SubtractCone {
        z_min, r_bottom, ..
    } = cone
    else {
        panic!("expected countersink cone, got {cone:?}");
    };
    assert!((*z_min - z_deepest).abs() < 1e-9);
    let ext = find_op(ops, "countersink:cs:wedge-ext");
    let BodyOp::SubtractCylinder {
        z_min: ext_lo,
        z_max: ext_hi,
        radius,
        ..
    } = ext
    else {
        panic!("expected clearance extension, got {ext:?}");
    };
    assert!((*ext_lo - stock_z_min).abs() < 1e-9);
    assert!((*ext_hi - z_deepest).abs() < 1e-9);
    assert!((radius - r_bottom).abs() < 1e-9);
}

#[test]
fn feature_lowering_covers_every_variant_and_reports_invalid_geometry() {
    let features = vec![
        BodyOp::SubtractCylinder {
            id: "round".into(),
            at: Vec2 { x: 1.0, y: 1.0 },
            radius: 1.0,
            z_min: 0.0,
            z_max: 1.0,
            semantic: Some(FeatureSemantic::Counterbore),
        },
        BodyOp::SubtractCone {
            id: "cone".into(),
            at: Vec2 { x: 2.0, y: 2.0 },
            r_bottom: 2.0,
            r_top: 1.0,
            z_min: 0.0,
            z_max: 1.0,
            semantic: Some(FeatureSemantic::Countersink),
        },
        BodyOp::SubtractCone {
            id: "straight".into(),
            at: Vec2 { x: 3.0, y: 3.0 },
            r_bottom: 1.0,
            r_top: 1.0,
            z_min: 0.0,
            z_max: 1.0,
            semantic: None,
        },
        BodyOp::SubtractCylinder {
            id: "broken".into(),
            at: Vec2 { x: 4.0, y: 4.0 },
            radius: -0.5,
            z_min: 0.0,
            z_max: 1.0,
            semantic: None,
        },
    ];
    let mut diagnostics = Vec::new();
    let mut ops = Vec::new();
    lower_features_to_ops(0.0, 0.0, &features, &mut diagnostics, &mut ops);
    assert!(matches!(
        find_op(&ops, "round"),
        BodyOp::SubtractCylinder {
            semantic: Some(FeatureSemantic::Counterbore),
            ..
        }
    ));
    assert!(matches!(
        find_op(&ops, "cone"),
        BodyOp::SubtractCone {
            semantic: Some(FeatureSemantic::Countersink),
            ..
        }
    ));
    assert!(
        matches!(find_op(&ops, "straight"), BodyOp::SubtractCylinder { .. }),
        "equal-diameter cone lowers to a cylinder"
    );
    assert!(!ops.iter().any(|op| op.id() == "broken"));
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].id, "mechanical:joint-geometry");
    assert_eq!(diagnostics[0].severity, Severity::Error);
}

#[test]
fn integrated_lid_plate_hangs_closure_boss_from_roof_and_drills_full_stock() {
    let cfg = config();
    let mut lid_plate = ops_lid("plate", -4.6, 1.5, 5.0);
    lid_plate.body.role = BodyRole::Plate;
    let bodies = vec![lid_plate];
    let mut joint = base_joint(JointKind::ClosureScrew, "closure-1", "plate", vec![]);
    joint.z_from = -7.6;
    joint.z_to = -3.6;
    let compiled = compile_joints(&[joint], &bodies, &cfg);
    let ops = &compiled.ops_by_body["plate"];
    let (radius, z_min, z_max) = cylinder_span(find_op(ops, "boss:closure-1"));
    assert!((radius - 3.0).abs() < 1e-9);
    assert!((z_min - -0.5).abs() < 1e-9);
    assert!((z_max - 3.5).abs() < 1e-9);
    let (radius, z_min, z_max) = cylinder_span(find_op(ops, "hole:closure-1"));
    assert!((radius - 1.1).abs() < 1e-9);
    assert!((z_min - -4.6).abs() < 1e-9);
    assert!((z_max - 5.0).abs() < 1e-9);
}

#[test]
fn bottom_driver_clearance_reports_margin_and_names_each_violation() {
    assert_eq!(bottom_driver_radius(2.0), 2.0);
    assert_eq!(bottom_driver_radius(3.0), 2.5);
    let ring = rect_points(0.0, 0.0, 60.0, 40.0);
    // M2 driver (2.0 mm) + 0.25 clearance needs 2.25 mm to the shroud wall.
    let margin =
        check_bottom_driver_clearance("closure:0", Vec2 { x: 30.0, y: 20.0 }, &ring, 2.0, 0.25)
            .unwrap();
    assert_eq!(margin, 17.75);
    // Exact boundary passes with zero margin.
    let margin =
        check_bottom_driver_clearance("closure:0", Vec2 { x: 30.0, y: 2.25 }, &ring, 2.0, 0.25)
            .unwrap();
    assert_eq!(margin, 0.0);
    for (at, fragment) in [
        (
            Vec2 { x: 30.0, y: 2.0 },
            "needs 2.25 mm; move the closure inboard",
        ),
        (
            Vec2 { x: 70.0, y: 20.0 },
            "lies outside the overlap skirt inner wall",
        ),
    ] {
        let err = check_bottom_driver_clearance("closure:0", at, &ring, 2.0, 0.25).unwrap_err();
        assert!(err.contains(fragment), "{err}");
    }
    let err = check_bottom_driver_clearance(
        "closure:0",
        Vec2 { x: 30.0, y: 20.0 },
        &ring[..2],
        2.0,
        0.25,
    )
    .unwrap_err();
    assert!(err.contains("degenerate shroud ring"), "{err}");
}
