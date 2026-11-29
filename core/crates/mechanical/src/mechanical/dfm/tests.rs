use super::*;
use crate::mechanical::{default_layer_process, plate_case_ir, resolve};
use crate::test_support::{board, config, rectangle};

fn diagnostic(findings: &[Finding], code: &str, target: &str) -> Option<Severity> {
    let prefix = format!("mechanical:dfm:{code}:bottom");
    findings
        .iter()
        .find(|finding| {
            (finding.id == prefix
                || finding
                    .id
                    .strip_prefix(&prefix)
                    .is_some_and(|suffix| suffix.starts_with(':')))
                && finding.target_ids.iter().any(|id| id == target)
        })
        .map(|finding| finding.severity.clone())
}

fn fixture(profile: ManufacturingProcessProfile) -> (MechanicalConfiguration, CaseIR) {
    let mut config = config();
    config.method = profile.method();
    let mut process = default_layer_process("bottom", profile.method(), 3.0);
    process.profile = Some(profile);
    process.material = profile.material_options()[0].into();
    process.constraints_version = JLC_VERSION.into();
    config.part_processes = Some(vec![process]);
    let body = plate_case_ir(
        0,
        "bottom",
        "Bottom",
        "board",
        Some(0.0),
        3.0,
        vec![rectangle(0.0, 0.0, 50.0, 50.0)],
    );
    (config, body)
}

fn check_part(config: &MechanicalConfiguration, body: &CaseIR) -> Vec<Finding> {
    let prepared = crate::case::prepare(&CaseAssemblyIR {
        revision: 0,
        bodies: vec![body.clone()],
    })
    .unwrap();
    check(
        config,
        &crate::mechanical::empty_assembly(0, &[]),
        &prepared,
    )
}

#[test]
fn body_checks_enforce_each_profiles_error_and_warning_boundaries() {
    use ManufacturingProcessProfile::*;
    for (profile, wall, floor, web, hole, boss) in [
        (
            Jlc3dpFdm,
            Some((0.8, 1.2)),
            (0.8, 1.2),
            (0.8, 1.2),
            (1.0, 1.5),
            Some(1.2),
        ),
        (
            Jlc3dpSla,
            Some((0.8, 1.0)),
            (0.8, 1.0),
            (0.6, 0.8),
            (0.8, 1.0),
            Some(1.0),
        ),
        (
            Jlc3dpMjfSls,
            Some((0.8, 1.0)),
            (0.8, 1.0),
            (0.6, 0.8),
            (1.0, 1.5),
            Some(1.0),
        ),
        (
            JlcCncMetal,
            Some((0.8, 1.0)),
            (0.8, 1.0),
            (0.8, 1.0),
            (1.0, 1.5),
            Some(1.0),
        ),
        (
            JlcCncPlastic,
            Some((1.2, 1.5)),
            (1.2, 1.5),
            (1.2, 1.5),
            (1.2, 1.5),
            Some(1.5),
        ),
        (JlcPcbFr4, None, (0.8, 1.6), (1.0, 1.2), (0.5, 0.5), None),
    ] {
        let (config, mut body) = fixture(profile);
        for (index, step) in [-0.01, 0.0, 1.0].into_iter().enumerate() {
            let value = |(error, warning)| if index == 2 { warning } else { error + step };
            let expected = |(error, warning)| match index {
                0 => Some(Severity::Error),
                1 if warning > error => Some(Severity::Warning),
                _ => None,
            };
            let wall_value = wall.map_or(0.8, value);
            body.body.kind = CaseKind::Tray;
            body.body.wall_height = Some(4.0);
            body.body.wall_thickness = Some(wall_value);
            body.body.thickness = value(floor);
            body.body.cavity_corner_radius = cavity_corner_radius(&config, "bottom", 4.0);
            let diameter = value(hole);
            body.body.mounts = Some(vec![Mount {
                id: "boss".into(),
                at: Vec2 {
                    x: diameter / 2.0 + value(web),
                    y: 25.0,
                },
                kind: MountKind::Boss,
                hole_diameter: diameter,
                boss_diameter: Some(diameter + 2.0 * boss.map_or(0.1, |wall| wall + step)),
                height: Some(1.0),
            }]);
            body.body.features = Some(vec![CaseFeature::RoundSeat {
                id: "pocket".into(),
                at: Vec2 { x: 25.0, y: 25.0 },
                z: value(floor),
                height: 4.0,
                diameter: 3.0,
            }]);
            let findings = check_part(&config, &body);
            for (code, target, severity) in [
                ("wall", "bottom", wall.and_then(expected)),
                ("floor", "bottom", expected(floor)),
                ("pocket-floor", "pocket", expected(floor)),
                ("hole", "boss", expected(hole)),
                ("web", "boss", expected(web)),
                (
                    "boss-wall",
                    "boss",
                    boss.and_then(|wall| expected((wall, wall))),
                ),
            ] {
                assert_eq!(
                    diagnostic(&findings, code, target),
                    severity,
                    "{profile:?} {code} {findings:?}"
                );
            }
        }
    }
}

#[test]
fn process_rules_cover_heat_set_taps_powder_and_side_access() {
    use ManufacturingProcessProfile::*;
    for (profile, material, port, heat_set, powder, acrylic) in [
        (Jlc3dpFdm, "PLA", "bridge", false, false, false),
        (Jlc3dpSla, "Resin", "", true, false, false),
        (Jlc3dpMjfSls, "PA12", "", false, true, false),
        (JlcCncMetal, "Aluminium", "side-port", true, false, false),
        (JlcCncPlastic, "Acrylic", "side-port", true, false, true),
    ] {
        let (mut config, mut body) = fixture(profile);
        config.part_processes.as_mut().unwrap()[0].material = material.into();
        body.body.thickness = 8.0;
        body.body.openings = Some(vec![CaseOpening {
            points: rectangle(-2.0, 10.0, 3.0, 20.1).points,
            z: 2.0,
            height: 4.0,
        }]);
        body.body.features = Some(vec![
            CaseFeature::RoundSeat {
                id: "insert:test".into(),
                at: Vec2 { x: 24.0, y: 24.0 },
                z: 6.0,
                height: 2.0,
                diameter: 1.8,
            },
            CaseFeature::RoundSeat {
                id: "tap:test".into(),
                at: Vec2 { x: 32.0, y: 24.0 },
                z: 6.0,
                height: 2.0,
                diameter: 2.0,
            },
        ]);
        let findings = check_part(&config, &body);
        assert_eq!(
            diagnostic(&findings, "heat-set", "insert:test"),
            heat_set.then_some(Severity::Error)
        );
        assert_eq!(
            diagnostic(&findings, "powder-cavity", "insert:test"),
            powder.then_some(Severity::Warning)
        );
        assert_eq!(
            diagnostic(&findings, "acrylic-tap", "tap:test"),
            acrylic.then_some(Severity::Warning)
        );
        for code in ["bridge", "side-port"] {
            assert_eq!(
                diagnostic(&findings, code, "opening:0"),
                (port == code).then_some(Severity::Warning)
            );
        }
        let opening = &mut body.body.openings.as_mut().unwrap()[0];
        opening.points = rectangle(-2.0, 10.0, 3.0, 20.0).points;
        assert_eq!(
            diagnostic(&check_part(&config, &body), "bridge", "opening:0"),
            None
        );
        body.body.openings.as_mut().unwrap()[0].height = 6.0;
        let findings = check_part(&config, &body);
        assert_eq!(diagnostic(&findings, "bridge", "opening:0"), None);
        assert_eq!(diagnostic(&findings, "side-port", "opening:0"), None);
    }
}

#[test]
fn cnc_pocket_depth_and_radius_are_checked_independently() {
    use ManufacturingProcessProfile::*;
    for (profile, min_radius, recommended, ratio) in
        [(JlcCncMetal, 1.0, 1.5, 6.0), (JlcCncPlastic, 1.5, 2.0, 4.0)]
    {
        let (config, mut body) = fixture(profile);
        body.body.kind = CaseKind::Tray;
        body.body.wall_thickness = Some(2.0);
        for (radius, depth, radius_severity, depth_severity) in [
            (None, 3.0, Some(Severity::Error), None),
            (Some(min_radius - 0.1), 3.0, Some(Severity::Error), None),
            (
                Some(min_radius),
                min_radius * ratio,
                Some(Severity::Warning),
                None,
            ),
            (
                Some(recommended),
                recommended * ratio + 0.01,
                None,
                Some(Severity::Error),
            ),
        ] {
            body.body.cavity_corner_radius = radius;
            body.body.wall_height = Some(depth);
            let findings = check_part(&config, &body);
            assert_eq!(
                diagnostic(&findings, "cavity-radius", "bottom"),
                radius_severity
            );
            assert_eq!(
                diagnostic(&findings, "cavity-depth", "bottom"),
                depth_severity
            );
        }
    }
}

#[test]
fn outer_gasket_cnc_uses_fillet_ready_tray_and_blind_taps() {
    use ManufacturingProcessProfile::*;
    for (profile, material, ratio) in [
        (JlcCncMetal, "Aluminium", 6.0),
        (JlcCncPlastic, "Acrylic", 4.0),
    ] {
        let mut doc = mx_document();
        let mut config = crate::mechanical::edit::default_configuration(&doc, "board").unwrap();
        config.mount = MechanicalMount::Gasket;
        let process = config
            .part_processes
            .as_mut()
            .unwrap()
            .iter_mut()
            .find(|process| process.part_id == "bottom")
            .unwrap();
        process.method = profile.method();
        process.profile = Some(profile);
        process.material = material.into();
        doc.mechanical = Some(config);
        let assembly = resolve(&doc, &[rectangle(0., 0., 130., 90.)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let prepared = crate::case::prepare(&assembly.case).unwrap();
        let bottom = prepared
            .bodies
            .iter()
            .find(|body| body.body.id == "bottom")
            .unwrap();
        let radius = bottom.body.cavity_corner_radius.unwrap();
        assert!(bottom.body.wall_height.unwrap() / radius <= ratio);
        if profile == JlcCncPlastic {
            assert!(radius > 2.0);
            assert_eq!(
                diagnostic(&assembly.diagnostics, "cavity-radius-adapted", "bottom"),
                Some(Severity::Info)
            );
        }
        let mut sharp_case = assembly.case.clone();
        sharp_case
            .bodies
            .iter_mut()
            .find(|body| body.body.id == "bottom")
            .unwrap()
            .body
            .cavity_corner_radius = None;
        let sharp = crate::case::prepare(&sharp_case).unwrap();
        let sharp_bottom = sharp
            .bodies
            .iter()
            .find(|body| body.body.id == "bottom")
            .unwrap();
        assert!(bottom.regions[0].cavities[0].len() > sharp_bottom.regions[0].cavities[0].len());
        assert!(diagnostic(&assembly.diagnostics, "cavity-radius", "bottom").is_none());
        let features = bottom.body.features.as_ref().unwrap();
        assert!(!assembly.gasket_supports.is_empty());
        for support in &assembly.gasket_supports {
            let closure = format!("closure:{}", support.id);
            assert!(features.iter().any(|feature| matches!(
                feature, CaseFeature::RoundSeat { id, diameter, height, .. }
                    if *id == format!("tap:{closure}") && *diameter == 1.6 && *height == 2.5
            )));
            assert!(
                !bottom
                    .body
                    .mounts
                    .iter()
                    .flatten()
                    .any(|mount| mount.id == closure)
            );
            let screw = assembly
                .generated_hardware
                .iter()
                .find(|spec| spec.feature_id == closure)
                .unwrap();
            assert_eq!(
                (&*screw.designation, &*screw.thread, screw.length),
                ("Socket screw", "M2 × 0.4", 5.0)
            );
        }
        assert!(
            assembly
                .generated_hardware
                .iter()
                .all(|spec| !spec.id.starts_with("nut:"))
        );
        assert!(
            bottom
                .body
                .openings
                .iter()
                .flatten()
                .all(|opening| opening.points.len() != 6)
        );
    }
}

#[test]
fn legacy_outer_gasket_floor_diagnostics_are_advisory_until_profiled() {
    let mut config = config();
    config.mount = MechanicalMount::Gasket;
    let mut doc = ProjectDoc::empty("gaskets", "Gaskets");
    doc.boards.push(board("board", vec![], 1.6));
    doc.mechanical = Some(config.clone());
    let contours = [rectangle(0., 0., 130., 90.)];
    let legacy = resolve(&doc, &contours);
    assert!(!legacy.generation_blocked, "{:?}", legacy.diagnostics);
    assert_eq!(
        diagnostic(&legacy.diagnostics, "pocket-floor", "bottom"),
        Some(Severity::Warning)
    );

    config.part_processes = Some(vec![MechanicalPartProcess {
        profile: Some(ManufacturingProcessProfile::Jlc3dpFdm),
        ..default_layer_process("bottom", PlateMethod::Printed, 2.0)
    }]);
    doc.mechanical = Some(config);
    let profiled = resolve(&doc, &contours);
    assert!(profiled.generation_blocked);
    assert_eq!(
        diagnostic(&profiled.diagnostics, "pocket-floor", "bottom"),
        Some(Severity::Error)
    );
}

#[test]
fn screens_every_manufactured_body_and_uses_its_own_profile() {
    use ManufacturingProcessProfile::*;
    let mut config = config();
    config.part_processes = Some(
        [
            ("plate", Jlc3dpFdm),
            ("bottom", Jlc3dpFdm),
            ("retainer", JlcCncPlastic),
            ("middle-frame", Jlc3dpSla),
        ]
        .into_iter()
        .map(|(id, profile)| MechanicalPartProcess {
            profile: Some(profile),
            ..default_layer_process(id, profile.method(), 0.9)
        })
        .collect(),
    );
    let ids = [
        "plate",
        "bottom",
        "retainer",
        "middle-frame",
        "spacer:mount",
        "bottom-foam",
    ];
    let case = CaseAssemblyIR {
        revision: 0,
        bodies: ids
            .into_iter()
            .map(|id| {
                plate_case_ir(
                    0,
                    id,
                    id,
                    "board",
                    Some(0.),
                    0.9,
                    vec![rectangle(0., 0., 8., 8.)],
                )
            })
            .collect(),
    };
    let prepared = crate::case::prepare(&case).unwrap();
    let findings = check(
        &config,
        &crate::mechanical::empty_assembly(0, &[]),
        &prepared,
    );
    for (id, expected) in ids.into_iter().zip([
        Some(Severity::Warning),
        Some(Severity::Warning),
        Some(Severity::Error),
        Some(Severity::Warning),
        Some(Severity::Warning),
        None,
    ]) {
        let id = format!("mechanical:dfm:floor:{id}");
        assert_eq!(
            findings
                .iter()
                .find(|f| f.id == id)
                .map(|f| f.severity.clone()),
            expected
        );
    }
}

fn mx_document() -> ProjectDoc {
    use crate::test_support::{generator_definition, part_at, switch_document};
    switch_document(
        vec![part_at("key", "mx", 60.0, 42.0)],
        vec![generator_definition(
            "mx",
            "ceoloide/switch_mx",
            serde_json::json!({}),
        )],
    )
}

#[test]
fn fr4_stock_and_cam_corner_relief_advise_on_a_real_mx_plate() {
    use crate::mechanical::{MechanicalChange, MechanicalEdit, MechanicalTarget, edit};
    let mut doc = mx_document();
    edit::apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: MechanicalTarget::Board {
                board_id: "board".into(),
            },
            change: MechanicalChange::SetManufacturingPreset {
                part_id: "plate".into(),
                profile: ManufacturingProcessProfile::JlcPcbFr4,
            },
            mounting_hole: None,
        },
    )
    .unwrap();
    // Keep the bottom on its printed process and exercise the real switch cutout.
    let assembly = resolve(&doc, &[rectangle(0., 0., 120., 84.)]);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(assembly.plate_contours.iter().any(|ring| ring.hole));
    for prefix in [
        "mechanical:dfm:floor:plate",
        "mechanical:dfm:routed-radius:plate:",
    ] {
        assert!(assembly.diagnostics.iter().any(|finding| {
            finding.id.starts_with(prefix) && finding.severity == Severity::Warning
        }));
    }
}

#[test]
fn profiled_cnc_cavities_clear_sharp_pcb_corners() {
    use ManufacturingProcessProfile::*;
    let pcb = rectangle(0., 0., 80., 60.);
    for (profile, radius) in [(JlcCncMetal, 1.5), (JlcCncPlastic, 2.0)] {
        for clearance in [0.3, 0.4] {
            let (mut config, _) = fixture(profile);
            config.clearance = clearance;
            config.battery_height = 0.;
            config.plate_to_pcb = 2.5;
            let mut doc = ProjectDoc::empty("pocket", "Pocket");
            doc.boards.push(board("board", vec![], 1.6));
            doc.mechanical = Some(config);
            let assembly = resolve(&doc, std::slice::from_ref(&pcb));
            assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
            let prepared = crate::case::prepare(&assembly.case).unwrap();
            let bottom = prepared
                .bodies
                .iter()
                .find(|body| body.body.id == "bottom")
                .unwrap();
            assert_eq!(bottom.body.cavity_corner_radius, Some(radius));
            let pocket = &bottom.regions[0].cavities[0];
            assert!(pocket.len() > pcb.points.len());
            let pocket = Contour {
                hole: false,
                points: pocket.clone(),
            };
            assert!(
                crate::geometry2d::polygon_within_contours(&pcb.points, &[pocket]),
                "{profile:?} cavity intersects the PCB with {clearance} mm clearance"
            );
        }
    }
}
