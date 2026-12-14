use super::*;
use crate::test_support::{configuration, rect_points, rectangle};

/// A wedge-sculpted bottom whose raw vertical stock is misleadingly thick:
/// the sloped underside eats into the pocket floor toward the rear.
fn wedge_bottom(pocket_z: f64) -> (MechanicalConfiguration, CaseIR) {
    let mut config = configuration("board");
    let mut process =
        crate::mechanical::profiles::default_layer_process("bottom", PlateMethod::Cnc, 7.0);
    process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
    process.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
    process.constraints_version = JLC_VERSION.into();
    config.part_processes = Some(vec![process]);
    let mut body = crate::mechanical::profiles::plate_case_ir(
        0,
        "bottom",
        "Bottom",
        "board",
        Some(-4.0),
        7.0,
        vec![rectangle(0.0, 0.0, 50.0, 50.0)],
    );
    let theta = 10.0f64.to_radians();
    let (sin, cos) = theta.sin_cos();
    body.body.ops = vec![
        BodyOp::Extrude {
            id: "bottom-stock:0".into(),
            outer: ExactRing::from_polygon(&rect_points(0.0, 0.0, 50.0, 50.0)),
            holes: vec![],
            z_min: -4.0,
            z_max: 3.0,
            semantic: None,
        },
        BodyOp::SubtractPrism {
            id: "battery-pocket".into(),
            ring: ExactRing::from_polygon(&rect_points(10.0, 2.0, 40.0, 18.0)),
            z_min: pocket_z,
            z_max: 3.0,
            semantic: Some(FeatureSemantic::BatteryPocket),
        },
        BodyOp::ClipPlane {
            id: "typing-wedge".into(),
            origin: Vec3 {
                x: 25.0,
                y: 0.0,
                z: -3.0,
            },
            normal: Vec3 {
                x: 0.0,
                y: -sin,
                z: -cos,
            },
            semantic: Some(FeatureSemantic::TypingWedge),
        },
    ];
    (config, body)
}

#[test]
fn battery_pocket_floor_is_measured_perpendicular_to_the_typing_wedge() {
    let (config, body) = wedge_bottom(-2.7);
    let prepared = crate::case::prepare(&CaseAssemblyIR {
        revision: 0,
        bodies: vec![body],
    })
    .expect("prepares");
    let findings = check(
        &config,
        &crate::mechanical::empty_assembly(0, &[]),
        &prepared,
    );
    // The raw `z_min - base` stock is 1.3 mm and would pass, but the
    // perpendicular gap to the sloped underside is only ~0.64 mm.
    let finding = findings
        .iter()
        .find(|finding| finding.id == "mechanical:dfm:pocket-floor:bottom:opening:0")
        .unwrap_or_else(|| panic!("expected a pocket-floor finding, got {findings:?}"));
    assert_eq!(finding.severity, Severity::Error);
    assert!(finding.target_ids.iter().any(|id| id == "opening:0"));
}

#[test]
fn battery_pocket_with_thick_wedge_floor_passes() {
    let (config, body) = wedge_bottom(-1.0);
    let prepared = crate::case::prepare(&CaseAssemblyIR {
        revision: 0,
        bodies: vec![body],
    })
    .expect("prepares");
    let findings = check(
        &config,
        &crate::mechanical::empty_assembly(0, &[]),
        &prepared,
    );
    assert!(
        !findings
            .iter()
            .any(|finding| finding.id.starts_with("mechanical:dfm:pocket-floor:bottom")),
        "{findings:?}"
    );
}

/// A wedge-sculpted bottom whose battery pocket floor follows the sloped
/// underside at `floor_stock` perpendicular distance.
fn sloped_pocket_bottom(floor_stock: f64) -> (MechanicalConfiguration, CaseIR) {
    let mut config = configuration("board");
    let mut process =
        crate::mechanical::profiles::default_layer_process("bottom", PlateMethod::Cnc, 7.0);
    process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
    process.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
    process.constraints_version = JLC_VERSION.into();
    config.part_processes = Some(vec![process]);
    let mut body = crate::mechanical::profiles::plate_case_ir(
        0,
        "bottom",
        "Bottom",
        "board",
        Some(-4.0),
        7.0,
        vec![rectangle(0.0, 0.0, 50.0, 50.0)],
    );
    let theta = 10.0f64.to_radians();
    let (sin, cos) = theta.sin_cos();
    let origin = Vec3 {
        x: 25.0,
        y: 0.0,
        z: -1.0,
    };
    let normal = Vec3 {
        x: 0.0,
        y: -sin,
        z: -cos,
    };
    let floor_origin = Vec3 {
        x: origin.x - normal.x * floor_stock,
        y: origin.y - normal.y * floor_stock,
        z: origin.z - normal.z * floor_stock,
    };
    body.body.ops = vec![
        BodyOp::Extrude {
            id: "bottom-stock:0".into(),
            outer: ExactRing::from_polygon(&rect_points(0.0, 0.0, 50.0, 50.0)),
            holes: vec![],
            z_min: -4.0,
            z_max: 3.0,
            semantic: None,
        },
        BodyOp::SubtractSlopedPocket {
            id: "battery-pocket".into(),
            ring: ExactRing::from_polygon(&rect_points(10.0, 2.0, 40.0, 18.0)),
            z_max: 3.0,
            floor_origin,
            floor_normal: normal,
            semantic: Some(FeatureSemantic::BatteryPocket),
        },
        BodyOp::ClipPlane {
            id: "typing-wedge".into(),
            origin,
            normal,
            semantic: Some(FeatureSemantic::TypingWedge),
        },
    ];
    (config, body)
}

#[test]
fn battery_pocket_floor_is_constant_on_a_parallel_sloped_pocket() {
    let floor_stock = 1.2;
    let (config, body) = sloped_pocket_bottom(floor_stock);
    let process = process(&config, "bottom").expect("bottom process");
    let rules = DfmRuleSet::for_profile(process.profile);
    let mut findings = Vec::new();
    let check = BodyCheck {
        body: &body.body,
        process,
        rules,
        findings: &mut findings,
    };
    let opening = CaseOpening {
        points: rect_points(10.0, 2.0, 40.0, 18.0),
        z: -2.0,
        height: 5.0,
    };
    let floor = check
        .battery_pocket_floor(&opening)
        .expect("sloped battery pocket floor");
    assert!(
        (floor - floor_stock).abs() < 1e-9,
        "expected {floor_stock}, got {floor}"
    );
}

#[test]
fn sloped_battery_pocket_with_thick_floor_passes() {
    let (config, body) = sloped_pocket_bottom(1.2);
    let prepared = crate::case::prepare(&CaseAssemblyIR {
        revision: 0,
        bodies: vec![body],
    })
    .expect("prepares");
    let findings = check(
        &config,
        &crate::mechanical::empty_assembly(0, &[]),
        &prepared,
    );
    assert!(
        !findings
            .iter()
            .any(|finding| finding.id.starts_with("mechanical:dfm:pocket-floor:bottom")),
        "{findings:?}"
    );
}

#[test]
fn sloped_battery_pocket_with_thin_floor_errors() {
    let (config, body) = sloped_pocket_bottom(0.5);
    let prepared = crate::case::prepare(&CaseAssemblyIR {
        revision: 0,
        bodies: vec![body],
    })
    .expect("prepares");
    let findings = check(
        &config,
        &crate::mechanical::empty_assembly(0, &[]),
        &prepared,
    );
    let finding = findings
        .iter()
        .find(|finding| finding.id == "mechanical:dfm:pocket-floor:bottom:opening:0")
        .unwrap_or_else(|| panic!("expected a pocket-floor finding, got {findings:?}"));
    assert_eq!(finding.severity, Severity::Error);
    assert!(finding.message.contains("0.500 mm"), "{}", finding.message);
}

#[test]
fn sloped_pocket_requires_multi_setup() {
    let (_, body) = sloped_pocket_bottom(1.2);
    assert!(rules::requires_multi_setup(&body.body));
}

#[test]
fn horizontal_sloped_pocket_does_not_require_multi_setup() {
    let mut body = crate::mechanical::profiles::plate_case_ir(
        0,
        "bottom",
        "Bottom",
        "board",
        Some(-4.0),
        7.0,
        vec![rectangle(0.0, 0.0, 50.0, 50.0)],
    );
    body.body.ops = vec![
        BodyOp::Extrude {
            id: "bottom-stock:0".into(),
            outer: ExactRing::from_polygon(&rect_points(0.0, 0.0, 50.0, 50.0)),
            holes: vec![],
            z_min: -4.0,
            z_max: 3.0,
            semantic: None,
        },
        BodyOp::SubtractSlopedPocket {
            id: "battery-pocket".into(),
            ring: ExactRing::from_polygon(&rect_points(10.0, 2.0, 40.0, 18.0)),
            z_max: 3.0,
            floor_origin: Vec3 {
                x: 25.0,
                y: 10.0,
                z: -2.0,
            },
            floor_normal: Vec3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
            semantic: Some(FeatureSemantic::BatteryPocket),
        },
    ];
    assert!(!rules::requires_multi_setup(&body.body));
}

#[test]
fn strict_cnc_plastic_battery_pocket_near_mount_bore_does_not_fail_web() {
    let (mut config, mut body) = wedge_bottom(-0.5);
    let process = config
        .part_processes
        .as_mut()
        .and_then(|processes| processes.first_mut())
        .expect("bottom process");
    process.profile = Some(ManufacturingProcessProfile::JlcCncPlastic);
    process.material = ManufacturingProcessProfile::JlcCncPlastic.material_options()[0].into();
    // Place a 3 mm mount bore 0.8 mm from the pocket edge (< 1.2 mm CNC-plastic min_web).
    body.body.ops.insert(
        1,
        BodyOp::SubtractCylinder {
            id: "mount:m1".into(),
            at: Vec2 { x: 7.7, y: 10.0 },
            radius: 1.5,
            z_min: -4.0,
            z_max: 3.0,
            semantic: Some(FeatureSemantic::HeatSetInsert),
        },
    );
    let prepared = crate::case::prepare(&CaseAssemblyIR {
        revision: 0,
        bodies: vec![body],
    })
    .expect("prepares");
    let findings = check(
        &config,
        &crate::mechanical::empty_assembly(0, &[]),
        &prepared,
    );
    assert!(
        !findings.iter().any(|finding| {
            finding.id.starts_with("mechanical:dfm:web:bottom")
                || finding.id.starts_with("mechanical:dfm:pocket-floor:bottom")
        }),
        "{findings:?}"
    );
}

#[test]
fn flat_low_rim_tray_battery_pocket_measures_floor_not_cavity_top() {
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::Tray {
        profile: TrayProfile::LowProfile,
        rim_height_mm: Some(0.5),
    };
    config.bottom_thickness = 3.0;
    let mut body = crate::mechanical::profiles::plate_case_ir(
        0,
        "bottom",
        "Bottom",
        "board",
        Some(-3.0),
        3.0,
        vec![rectangle(0.0, 0.0, 50.0, 50.0)],
    );
    body.body.role = BodyRole::BottomCase;
    body.body.ops = vec![
        BodyOp::Extrude {
            id: "bottom-stock:0".into(),
            outer: ExactRing::from_polygon(&rect_points(0.0, 0.0, 50.0, 50.0)),
            holes: vec![],
            z_min: -3.0,
            z_max: 0.0,
            semantic: None,
        },
        BodyOp::Extrude {
            id: "bottom-rim:0".into(),
            outer: ExactRing::from_polygon(&rect_points(0.0, 0.0, 50.0, 50.0)),
            holes: vec![ExactRing::from_polygon(&rect_points(3.0, 3.0, 47.0, 47.0))],
            z_min: 0.0,
            z_max: 0.5,
            semantic: None,
        },
        BodyOp::SubtractPrism {
            id: "battery-pocket".into(),
            ring: ExactRing::from_polygon(&rect_points(10.0, 10.0, 35.0, 30.0)),
            z_min: -1.8, // 1.2 mm remaining floor above bottom_z = -3.0, even with 0.5 mm rim wall above
            z_max: 0.0,
            semantic: Some(FeatureSemantic::BatteryPocket),
        },
    ];
    let prepared = crate::case::prepare(&CaseAssemblyIR {
        revision: 0,
        bodies: vec![body],
    })
    .expect("prepares");
    let findings = check(
        &config,
        &crate::mechanical::empty_assembly(0, &[]),
        &prepared,
    );
    assert!(
        !findings
            .iter()
            .any(|f| f.id.starts_with("mechanical:dfm:pocket-floor:bottom")),
        "flat BatteryPocket with >= 1.2 mm floor must not emit pocket-floor warnings: {findings:?}"
    );
}
