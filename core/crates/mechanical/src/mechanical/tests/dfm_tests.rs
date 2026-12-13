use crate::case::readers::BodyDetails;
use crate::mechanical::dfm::*;
use crate::mechanical::{default_layer_process, plate_case_ir, resolve};
use crate::model::*;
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
            body.body.role = BodyRole::BottomCase;
            body.body.wall_height = Some(4.0);
            body.body.wall_thickness = Some(wall_value);
            let floor_value = value(floor);
            body.body.thickness = floor_value;
            let diameter = value(hole);
            let mount_at = Vec2 {
                x: diameter / 2.0 + value(web),
                y: 25.0,
            };
            let stock_top = floor_value + 4.0;
            body.body.ops = vec![
                BodyOp::Extrude {
                    id: "stock".into(),
                    outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 50.0, 50.0).points),
                    holes: vec![],
                    z_min: 0.0,
                    z_max: stock_top,
                    semantic: None,
                },
                BodyOp::UnionCylinder {
                    id: "boss:boss".into(),
                    at: mount_at,
                    radius: (diameter + 2.0 * boss.map_or(0.1, |wall| wall + step)) / 2.0,
                    z_min: 0.0,
                    z_max: 1.0,
                    semantic: None,
                },
                BodyOp::SubtractCylinder {
                    id: "hole:boss".into(),
                    at: mount_at,
                    radius: diameter / 2.0,
                    z_min: 0.0,
                    z_max: stock_top,
                    semantic: None,
                },
                BodyOp::SubtractCylinder {
                    id: "pocket".into(),
                    at: Vec2 { x: 25.0, y: 25.0 },
                    radius: 1.5,
                    z_min: floor_value,
                    z_max: stock_top,
                    semantic: None,
                },
            ];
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
        body.body.role = BodyRole::BottomCase;
        body.body.ops = vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 50.0, 50.0).points),
                holes: vec![],
                z_min: 0.0,
                z_max: 8.0,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "opening:0".into(),
                ring: ExactRing::from_polygon(&rectangle(-2.0, 10.0, 3.0, 20.1).points),
                z_min: 2.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "insert:test".into(),
                at: Vec2 { x: 24.0, y: 24.0 },
                radius: 0.9,
                z_min: 6.0,
                z_max: 8.0,
                semantic: Some(FeatureSemantic::HeatSetInsert),
            },
            BodyOp::SubtractCylinder {
                id: "tap:test".into(),
                at: Vec2 { x: 32.0, y: 24.0 },
                radius: 1.0,
                z_min: 6.0,
                z_max: 8.0,
                semantic: Some(FeatureSemantic::TappedHole),
            },
        ];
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
        let opening = body
            .body
            .ops
            .iter_mut()
            .find(|op| op.id() == "opening:0")
            .unwrap();
        let BodyOp::SubtractPrism { ring, .. } = opening else {
            panic!("expected the side-port prism");
        };
        *ring = ExactRing::from_polygon(&rectangle(-2.0, 10.0, 3.0, 20.0).points);
        assert_eq!(
            diagnostic(&check_part(&config, &body), "bridge", "opening:0"),
            None
        );
        let opening = body
            .body
            .ops
            .iter_mut()
            .find(|op| op.id() == "opening:0")
            .unwrap();
        let BodyOp::SubtractPrism { z_max, .. } = opening else {
            panic!("expected the side-port prism");
        };
        *z_max = 8.0;
        let findings = check_part(&config, &body);
        assert_eq!(diagnostic(&findings, "bridge", "opening:0"), None);
        assert_eq!(diagnostic(&findings, "side-port", "opening:0"), None);
    }
}

/// Counter-clockwise rounded rectangle; `None` builds sharp corners.
fn pocket_ring(x0: f64, y0: f64, x1: f64, y1: f64, radius: Option<f64>) -> ExactRing {
    let Some(r) = radius else {
        return ExactRing::from_polygon(&rectangle(x0, y0, x1, y1).points);
    };
    let line = |x, y| RingSegment::Line { end: Vec2 { x, y } };
    let arc = |x, y, cx, cy| RingSegment::Arc {
        end: Vec2 { x, y },
        center: Vec2 { x: cx, y: cy },
        ccw: true,
    };
    ExactRing {
        start: Vec2 { x: x0 + r, y: y0 },
        segments: vec![
            line(x1 - r, y0),
            arc(x1, y0 + r, x1 - r, y0 + r),
            line(x1, y1 - r),
            arc(x1 - r, y1, x1 - r, y1 - r),
            line(x0 + r, y1),
            arc(x0, y1 - r, x0 + r, y1 - r),
            line(x0, y0 + r),
            arc(x0 + r, y0, x0 + r, y0 + r),
        ],
    }
}

#[test]
fn cnc_pocket_depth_and_radius_are_checked_independently() {
    use ManufacturingProcessProfile::*;
    for (profile, min_radius, recommended, ratio) in
        [(JlcCncMetal, 1.0, 1.5, 6.0), (JlcCncPlastic, 1.5, 2.0, 4.0)]
    {
        let (config, mut body) = fixture(profile);
        body.body.role = BodyRole::BottomCase;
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
            body.body.wall_height = Some(depth);
            let stock_top = 3.0 + depth;
            body.body.ops = vec![
                BodyOp::Extrude {
                    id: "stock".into(),
                    outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 50.0, 50.0).points),
                    holes: vec![],
                    z_min: 0.0,
                    z_max: stock_top,
                    semantic: None,
                },
                BodyOp::SubtractPrism {
                    id: "cavity:0".into(),
                    ring: pocket_ring(5.0, 5.0, 45.0, 45.0, radius),
                    z_min: 3.0,
                    z_max: stock_top,
                    semantic: None,
                },
            ];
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
fn screens_every_manufactured_body_and_uses_its_own_profile() {
    use ManufacturingProcessProfile::*;
    let mut config = config();
    config.part_processes = Some(
        [
            ("plate", Jlc3dpFdm),
            ("bottom", Jlc3dpFdm),
            ("top-case", JlcCncPlastic),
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
        "top-case",
        "middle-frame",
        "spacer:mount",
        "bottom-foam",
    ];
    let case = CaseAssemblyIR {
        revision: 0,
        bodies: ids
            .into_iter()
            .map(|id| {
                let mut body = plate_case_ir(
                    0,
                    id,
                    id,
                    "board",
                    Some(0.),
                    0.9,
                    vec![rectangle(0., 0., 8., 8.)],
                );
                body.body.ops = vec![BodyOp::Extrude {
                    id: "base".into(),
                    outer: ExactRing::from_polygon(&body.contours[0].points),
                    holes: vec![],
                    z_min: 0.0,
                    z_max: 0.9,
                    semantic: None,
                }];
                body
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
            change: MechanicalChange::Process(
                boardstudio_model::mechanical::change::ProcessChange::SetPreset {
                    part_id: "plate".into(),
                    profile: ManufacturingProcessProfile::JlcPcbFr4,
                },
            ),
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

fn cross_bore(id: &str, axis: Vec3, radius: f64) -> BodyOp {
    BodyOp::CrossBore {
        id: id.into(),
        origin: Vec3 {
            x: 0.0,
            y: 25.0,
            z: 1.5,
        },
        axis,
        radius,
        depth: 2.0,
        semantic: Some(FeatureSemantic::CrossBore),
    }
}

fn clip_plane(id: &str, normal: Vec3) -> BodyOp {
    BodyOp::ClipPlane {
        id: id.into(),
        origin: Vec3 {
            x: 25.0,
            y: 0.0,
            z: 0.0,
        },
        normal,
        semantic: Some(FeatureSemantic::TypingWedge),
    }
}

fn with_ops(
    profile: ManufacturingProcessProfile,
    mut ops: Vec<BodyOp>,
) -> (MechanicalConfiguration, CaseIR) {
    let (config, mut body) = fixture(profile);
    let base = BodyOp::Extrude {
        id: "base".into(),
        outer: ExactRing::from_polygon(&body.contours[0].points),
        holes: vec![],
        z_min: body.body.z.unwrap_or(0.0),
        z_max: body.body.z.unwrap_or(0.0) + body.body.thickness,
        semantic: None,
    };
    ops.insert(0, base);
    body.body.ops = ops;
    (config, body)
}

#[test]
fn cnc_cross_bores_and_oblique_clips_need_multi_setup() {
    use ManufacturingProcessProfile::*;
    let theta = 6.0f64.to_radians();
    let wedge = Vec3 {
        x: 0.0,
        y: -theta.sin(),
        z: -theta.cos(),
    };
    for profile in [JlcCncMetal, JlcCncPlastic] {
        // Flat shells without sculpting ops stay silent.
        let (config, body) = with_ops(profile, vec![]);
        let clean = check_part(&config, &body);
        assert!(
            clean
                .iter()
                .all(|finding| !finding.id.starts_with("mechanical:dfm:multi-setup")),
            "{profile:?} {clean:?}"
        );
        for (ops, expected) in [
            (
                vec![cross_bore(
                    "bore",
                    Vec3 {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    1.1,
                )],
                Some(Severity::Warning),
            ),
            (vec![clip_plane("wedge", wedge)], Some(Severity::Warning)),
            // Vertical bores and axis-aligned clips machine in one setup.
            (
                vec![cross_bore(
                    "bore",
                    Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: 1.0,
                    },
                    1.1,
                )],
                None,
            ),
            (
                vec![clip_plane(
                    "face",
                    Vec3 {
                        x: 0.0,
                        y: -1.0,
                        z: 0.0,
                    },
                )],
                None,
            ),
        ] {
            let (config, body) = with_ops(profile, ops);
            let findings = check_part(&config, &body);
            assert_eq!(
                diagnostic(&findings, "multi-setup", "bottom"),
                expected,
                "{profile:?} {findings:?}"
            );
        }
    }
}

#[test]
fn printed_overhangs_flag_steep_clips_and_large_horizontal_bores() {
    use ManufacturingProcessProfile::*;
    let theta = 6.0f64.to_radians();
    let wedge = Vec3 {
        x: 0.0,
        y: -theta.sin(),
        z: -theta.cos(),
    };
    for profile in [Jlc3dpFdm, Jlc3dpSla, Jlc3dpMjfSls] {
        let (config, body) = with_ops(profile, vec![]);
        let clean = check_part(&config, &body);
        assert!(
            clean
                .iter()
                .all(|finding| !finding.id.starts_with("mechanical:dfm:overhang")),
            "{profile:?} {clean:?}"
        );
        for (ops, expected) in [
            // A 6-degree typing wedge reads 84 degrees from vertical.
            (vec![clip_plane("wedge", wedge)], Some(Severity::Warning)),
            // Small side-panel pilot bores print without support.
            (
                vec![cross_bore(
                    "bore",
                    Vec3 {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    1.1,
                )],
                None,
            ),
            (
                vec![cross_bore(
                    "bore",
                    Vec3 {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    2.5,
                )],
                Some(Severity::Warning),
            ),
            // Vertical holes and upward-facing bevels are self-supporting.
            (
                vec![cross_bore(
                    "bore",
                    Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: 1.0,
                    },
                    3.0,
                )],
                None,
            ),
            (
                vec![clip_plane(
                    "bevel",
                    Vec3 {
                        x: 0.0,
                        y: std::f64::consts::FRAC_1_SQRT_2,
                        z: std::f64::consts::FRAC_1_SQRT_2,
                    },
                )],
                None,
            ),
        ] {
            let (config, body) = with_ops(profile, ops);
            let findings = check_part(&config, &body);
            assert_eq!(
                diagnostic(&findings, "overhang", "bottom"),
                expected,
                "{profile:?} {findings:?}"
            );
        }
    }
}

#[test]
fn profiled_cnc_cavities_clear_sharp_pcb_corners() {
    use ManufacturingProcessProfile::*;
    let pcb = rectangle(0., 0., 80., 60.);
    // Recessed tray: the +8.0 mm rim deepens the pocket, so the corner radius
    // is solved for the true wall depth under the CNC depth-to-radius rule.
    for (profile, radius) in [(JlcCncMetal, 2.1), (JlcCncPlastic, 3.1)] {
        for clearance in [0.3, 0.4] {
            let (mut config, _) = fixture(profile);
            config.clearance = clearance;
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
            let details = BodyDetails::new(bottom);
            let corner = details.regions[0].cavities[0].corner_radius;
            assert!(
                corner.is_some_and(|corner| (corner - radius).abs() < 1e-9),
                "{profile:?}: expected cavity corner radius {radius}, got {corner:?}"
            );
            let pocket = details.regions[0].cavities[0].points.as_ref();
            assert!(pocket.len() > pcb.points.len());
            let pocket = Contour {
                hole: false,
                points: pocket.to_vec(),
            };
            assert!(
                crate::geometry2d::polygon_within_contours(&pcb.points, &[pocket]),
                "{profile:?} cavity intersects the PCB with {clearance} mm clearance"
            );
        }
    }
}

#[test]
fn dfm_screens_cnc_square_magnet_rails_tool_diameter_pocket_floor_and_powder_cavity() {
    use ManufacturingProcessProfile::*;

    // 1. Sharp rectangular CNC magnetic bar pocket triggers square-end warning and thin floor error.
    let sharp_bar = ExactRing::from_polygon(&crate::test_support::rect_points(5.0, 5.0, 35.0, 8.2));
    let (config, body) = with_ops(
        JlcCncMetal,
        vec![BodyOp::SubtractPrism {
            id: "magnet-rail-lower:top:0".into(),
            ring: sharp_bar.clone(),
            z_min: 0.3,
            z_max: 2.4,
            semantic: Some(FeatureSemantic::MagnetRail),
        }],
    );
    let findings = check_part(&config, &body);
    assert!(
        findings.iter().any(
            |f| f.id.starts_with("mechanical:dfm:magnet-rail-square-end:")
                && f.severity == Severity::Warning
        ),
        "expected CNC square-end magnet rail warning: {findings:?}"
    );
    assert!(
        findings
            .iter()
            .any(|f| f.id.starts_with("mechanical:dfm:pocket-floor:")
                && f.severity == Severity::Error),
        "expected thin pocket-floor error: {findings:?}"
    );

    // 2. Narrow CNC magnetic rail channel (< 2.0 mm) fails CNC tool-diameter check.
    let narrow_bar =
        ExactRing::from_polygon(&crate::test_support::rect_points(5.0, 5.0, 35.0, 6.5));
    let (cnc_cfg, cnc_narrow) = with_ops(
        JlcCncMetal,
        vec![BodyOp::SubtractPrism {
            id: "magnet-rail-lower:narrow:0".into(),
            ring: narrow_bar.clone(),
            z_min: 1.2,
            z_max: 3.0,
            semantic: Some(FeatureSemantic::MagnetRail),
        }],
    );
    let cnc_findings = check_part(&cnc_cfg, &cnc_narrow);
    assert!(
        cnc_findings
            .iter()
            .any(|f| f.id.starts_with("mechanical:dfm:magnet-tool-diameter:")
                && f.severity == Severity::Error),
        "expected CNC tool-diameter error: {cnc_findings:?}"
    );

    // 3. Narrow MJF powder cavity (< 2.0 mm) fails powder-cavity check.
    let (mjf_cfg, mjf_narrow) = with_ops(
        Jlc3dpMjfSls,
        vec![BodyOp::SubtractPrism {
            id: "magnet-pocket-lower:narrow:0".into(),
            ring: narrow_bar,
            z_min: 1.2,
            z_max: 3.0,
            semantic: Some(FeatureSemantic::MagnetPocket),
        }],
    );
    let mjf_findings = check_part(&mjf_cfg, &mjf_narrow);
    assert!(
        mjf_findings
            .iter()
            .any(|f| f.id.starts_with("mechanical:dfm:powder-cavity:")
                && f.severity == Severity::Warning),
        "expected MJF powder-cavity warning: {mjf_findings:?}"
    );
}

/// A wedge-sculpted CNC bottom whose battery pocket floor follows the sloped
/// underside at `floor_stock` perpendicular distance.
fn sloped_pocket_bottom(floor_stock: f64) -> (MechanicalConfiguration, CaseIR) {
    let mut config = config();
    let mut process = default_layer_process("bottom", PlateMethod::Cnc, 7.0);
    process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
    process.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
    process.constraints_version = JLC_VERSION.into();
    config.part_processes = Some(vec![process]);
    let mut body = plate_case_ir(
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
            outer: ExactRing::from_polygon(&crate::test_support::rect_points(0.0, 0.0, 50.0, 50.0)),
            holes: vec![],
            z_min: -4.0,
            z_max: 3.0,
            semantic: None,
        },
        BodyOp::SubtractSlopedPocket {
            id: "battery-pocket".into(),
            ring: ExactRing::from_polygon(&crate::test_support::rect_points(10.0, 2.0, 40.0, 18.0)),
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
fn sloped_battery_pocket_requires_multi_setup() {
    let (config, body) = sloped_pocket_bottom(1.2);
    let findings = check_part(&config, &body);
    assert!(
        findings.iter().any(|finding| {
            finding.id.starts_with("mechanical:dfm:multi-setup:bottom")
                && finding.severity == Severity::Warning
        }),
        "a sloped pocket must force multi-setup: {findings:?}"
    );
}

#[test]
fn sloped_battery_pocket_floor_passes_at_minimum_and_errors_below() {
    let (config, body) = sloped_pocket_bottom(1.2);
    let findings = check_part(&config, &body);
    assert!(
        !findings
            .iter()
            .any(|finding| finding.id.starts_with("mechanical:dfm:pocket-floor:bottom")),
        "uniform floor at the minimum must pass: {findings:?}"
    );

    let (config, body) = sloped_pocket_bottom(0.5);
    let findings = check_part(&config, &body);
    let finding = findings
        .iter()
        .find(|finding| finding.id == "mechanical:dfm:pocket-floor:bottom:opening:0")
        .unwrap_or_else(|| panic!("expected a pocket-floor finding, got {findings:?}"));
    assert_eq!(finding.severity, Severity::Error);
    assert!(finding.message.contains("0.500 mm"), "{}", finding.message);
}

#[test]
fn blind_magnet_and_receiver_dfm_enforces_directional_roof_and_stock_containment() {
    use boardstudio_core_mechanical_base::mechanical::joints::MIN_BLIND_ROOF_MM;

    fn stadium_ring(cx: f64, cy: f64, length: f64, width: f64, rounded: bool) -> ExactRing {
        let hx = length / 2.0;
        let hy = width / 2.0;
        if !rounded {
            return ExactRing::from_polygon(&crate::test_support::rect_points(
                cx - hx,
                cy - hy,
                cx + hx,
                cy + hy,
            ));
        }
        let r = hy;
        let ix = hx - r;
        ExactRing {
            start: Vec2 {
                x: cx - ix,
                y: cy - r,
            },
            segments: vec![
                RingSegment::Line {
                    end: Vec2 {
                        x: cx + ix,
                        y: cy - r,
                    },
                },
                RingSegment::Arc {
                    end: Vec2 {
                        x: cx + ix,
                        y: cy + r,
                    },
                    center: Vec2 { x: cx + ix, y: cy },
                    ccw: true,
                },
                RingSegment::Line {
                    end: Vec2 {
                        x: cx - ix,
                        y: cy + r,
                    },
                },
                RingSegment::Arc {
                    end: Vec2 {
                        x: cx - ix,
                        y: cy - r,
                    },
                    center: Vec2 { x: cx - ix, y: cy },
                    ccw: true,
                },
            ],
        }
    }

    fn check_ops_case(role: BodyRole, ops: Vec<BodyOp>) -> Vec<Finding> {
        let (config, mut body) = fixture(ManufacturingProcessProfile::Jlc3dpFdm);
        body.body.role = role;
        body.body.allow_multi_shell = true;
        body.body.ops = ops;
        check_part(&config, &body)
    }

    let rect_ring =
        |x0, y0, x1, y1| ExactRing::from_polygon(&crate::test_support::rect_points(x0, y0, x1, y1));

    // 1. Bottom MagnetRail with < 1.0 mm floor is rejected.
    let bad_floor = check_ops_case(
        BodyRole::BottomCase,
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: rect_ring(0.0, 0.0, 40.0, 24.0),
                holes: vec![],
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "cavity-0".into(),
                ring: rect_ring(2.0, 2.0, 18.0, 14.0),
                z_min: 2.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:thin".into(),
                ring: stadium_ring(20.0, 6.0, 20.0, 3.2, true),
                z_min: 0.5,
                z_max: 6.0,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
    );
    assert_eq!(
        diagnostic(&bad_floor, "blind-roof", "magnet-rail-lower:thin"),
        Some(Severity::Error),
        "bottom magnet rail must preserve 1.0 mm floor: {bad_floor:?}"
    );

    // 2. Top MagnetPocket with < 1.0 mm roof is rejected.
    let bad_top_roof = check_ops_case(
        BodyRole::TopCase,
        vec![
            BodyOp::Extrude {
                id: "plate".into(),
                outer: rect_ring(0.0, 0.0, 20.0, 16.0),
                holes: vec![],
                z_min: 2.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "magnet-pocket-upper:0".into(),
                at: Vec2 { x: 10.0, y: 8.0 },
                radius: 1.55,
                z_min: 2.0,
                z_max: 5.2,
                semantic: Some(FeatureSemantic::MagnetPocket),
            },
        ],
    );
    assert_eq!(
        diagnostic(&bad_top_roof, "blind-roof", "magnet-pocket-upper:0"),
        Some(Severity::Error),
        "top magnet pocket must preserve 1.0 mm roof: {bad_top_roof:?}"
    );

    // 3. Out-of-stock and multi-region shorter-region blind magnet pockets are rejected.
    let out_of_stock = check_ops_case(
        BodyRole::BottomCase,
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: rect_ring(0.0, 0.0, 40.0, 24.0),
                holes: vec![],
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:oob".into(),
                ring: stadium_ring(20.0, 6.0, 20.0, 3.2, false),
                z_min: 4.0,
                z_max: 7.0,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
    );
    assert_eq!(
        diagnostic(&out_of_stock, "blind-containment", "magnet-rail-lower:oob"),
        Some(Severity::Error),
        "magnet rail extending above stock must fail containment: {out_of_stock:?}"
    );

    let disjoint_short_oob = check_ops_case(
        BodyRole::BottomCase,
        vec![
            BodyOp::Extrude {
                id: "tall".into(),
                outer: rect_ring(0.0, 0.0, 40.0, 40.0),
                holes: vec![],
                z_min: 0.0,
                z_max: 10.0,
                semantic: None,
            },
            BodyOp::Extrude {
                id: "short".into(),
                outer: rect_ring(60.0, 0.0, 100.0, 40.0),
                holes: vec![],
                z_min: 0.0,
                z_max: 4.0,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:disjoint-oob".into(),
                ring: stadium_ring(80.0, 20.0, 20.0, 3.2, false),
                z_min: 2.0,
                z_max: 5.0,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
    );
    assert_eq!(
        diagnostic(
            &disjoint_short_oob,
            "blind-containment",
            "magnet-rail-lower:disjoint-oob"
        ),
        Some(Severity::Error),
        "disjoint shorter-region magnet rail must fail containment: {disjoint_short_oob:?}"
    );

    // 4. Blind HeatSetInsert / TappedHole with < 1.5 mm roof is rejected.
    let bad_insert = check_ops_case(
        BodyRole::BottomCase,
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: rect_ring(0.0, 0.0, 30.0, 30.0),
                holes: vec![],
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "insert:thin".into(),
                at: Vec2 { x: 15.0, y: 15.0 },
                radius: 1.6,
                z_min: MIN_BLIND_ROOF_MM - 0.2,
                z_max: 6.0,
                semantic: Some(FeatureSemantic::HeatSetInsert),
            },
        ],
    );
    assert_eq!(
        diagnostic(&bad_insert, "blind-roof", "insert:thin"),
        Some(Severity::Error),
        "blind insert with < 1.5 mm floor must fail: {bad_insert:?}"
    );

    let bad_tap = check_ops_case(
        BodyRole::TopCase,
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: rect_ring(0.0, 0.0, 30.0, 30.0),
                holes: vec![],
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "tap:thin".into(),
                at: Vec2 { x: 15.0, y: 15.0 },
                radius: 1.0,
                z_min: 0.0,
                z_max: 6.0 - (MIN_BLIND_ROOF_MM - 0.2),
                semantic: Some(FeatureSemantic::TappedHole),
            },
        ],
    );
    assert_eq!(
        diagnostic(&bad_tap, "blind-roof", "tap:thin"),
        Some(Severity::Error),
        "blind top tap with < 1.5 mm roof must fail: {bad_tap:?}"
    );

    // 5. Valid blind magnet pocket (>= 1.0 mm) and valid blind insert + lead-in cone (>= 1.5 mm) pass.
    let valid_bottom = check_ops_case(
        BodyRole::BottomCase,
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: rect_ring(0.0, 0.0, 50.0, 30.0),
                holes: vec![],
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "magnet-pocket-lower:ok".into(),
                at: Vec2 { x: 12.0, y: 15.0 },
                radius: 1.6,
                z_min: 1.0,
                z_max: 6.0,
                semantic: Some(FeatureSemantic::MagnetPocket),
            },
            BodyOp::SubtractCylinder {
                id: "insert:ok".into(),
                at: Vec2 { x: 35.0, y: 15.0 },
                radius: 1.4,
                z_min: 1.5,
                z_max: 6.0,
                semantic: Some(FeatureSemantic::HeatSetInsert),
            },
            BodyOp::SubtractCone {
                id: "insert-lead:ok".into(),
                at: Vec2 { x: 35.0, y: 15.0 },
                r_bottom: 1.4,
                r_top: 1.5,
                z_min: 5.75,
                z_max: 6.0,
                semantic: Some(FeatureSemantic::HeatSetInsertLead),
            },
        ],
    );
    assert!(
        valid_bottom.iter().all(|finding| {
            !finding.id.starts_with("mechanical:dfm:blind-roof")
                && !finding.id.starts_with("mechanical:dfm:blind-containment")
        }),
        "valid blind magnet pocket and insert+lead must pass: {valid_bottom:?}"
    );

    // 6. Custom gasket closure hardware.roof governs insert/tap seats rather than flat 1.5 mm.
    let mut custom_cfg = config();
    let mut custom_hw = InternalClosureHardware::default_m2();
    custom_hw.roof = 1.0;
    custom_cfg.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::Screws {
            hardware_id: None,
            hardware: Box::new(custom_hw),
        },
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let make_custom_top = |z_max: f64| {
        let (_, mut body) = fixture(ManufacturingProcessProfile::Jlc3dpFdm);
        body.body.id = "top-case".into();
        body.body.role = BodyRole::TopCase;
        body.body.ops = vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: rect_ring(0.0, 0.0, 30.0, 30.0),
                holes: vec![],
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "insert:c1".into(),
                at: Vec2 { x: 15.0, y: 15.0 },
                radius: 1.6,
                z_min: 0.0,
                z_max,
                semantic: Some(FeatureSemantic::HeatSetInsert),
            },
        ];
        check_part(&custom_cfg, &body)
    };
    let has_blind_roof = |findings: &[Finding]| {
        findings
            .iter()
            .find(|f| f.id == "mechanical:dfm:blind-roof:top-case:insert:c1")
            .map(|f| f.severity.clone())
    };
    assert_eq!(
        has_blind_roof(&make_custom_top(5.0)),
        None,
        "custom hardware.roof = 1.0 mm must pass when 1.0 mm roof remains"
    );
    assert_eq!(
        has_blind_roof(&make_custom_top(5.2)),
        Some(Severity::Error),
        "custom hardware.roof = 1.0 mm must fail when only 0.8 mm roof remains"
    );

    // 7. Trailing ClipPlane cutting into a blind pocket's required floor triggers blind-roof.
    let clipped_floor = check_ops_case(
        BodyRole::BottomCase,
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: rect_ring(0.0, 0.0, 40.0, 24.0),
                holes: vec![],
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "magnet-pocket-lower:clipped".into(),
                at: Vec2 { x: 20.0, y: 12.0 },
                radius: 1.5,
                z_min: 1.2,
                z_max: 6.0,
                semantic: Some(FeatureSemantic::MagnetPocket),
            },
            BodyOp::ClipPlane {
                id: "wedge".into(),
                origin: Vec3 {
                    x: 20.0,
                    y: 12.0,
                    z: 0.5,
                },
                normal: Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: -1.0,
                },
                semantic: None,
            },
        ],
    );
    assert_eq!(
        diagnostic(&clipped_floor, "blind-roof", "magnet-pocket-lower:clipped"),
        Some(Severity::Error),
        "trailing ClipPlane removing floor below blind pocket must fail blind-roof: {clipped_floor:?}"
    );
}

#[test]
fn exposed_weight_on_sheet_bottom_retains_receiver_drills() {
    use crate::mechanical::resolve;
    let mut doc = mx_document();
    let mut cfg = config();
    cfg.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Sheet,
        middle_frame: false,
    };
    cfg.part_processes = Some(vec![default_layer_process(
        "bottom",
        PlateMethod::CutSheet,
        2.0,
    )]);
    cfg.attachments.weights = vec![WeightBaySpec {
        id: "w1".into(),
        name: "Weight".into(),
        exposed: true,
        width: 30.0,
        depth: 15.0,
        thickness: 1.5,
        offset: Vec2 { x: 0.0, y: 0.0 },
    }];
    doc.mechanical = Some(cfg);
    let contours = vec![rectangle(0.0, 0.0, 90.0, 60.0)];
    let assembly = resolve(&doc, &contours);
    let bottom = assembly
        .case
        .bodies
        .iter()
        .find(|body| body.body.id == "bottom")
        .expect("sheet bottom body");
    let drills = bottom
        .body
        .ops
        .iter()
        .filter(|op| {
            matches!(
                op,
                BodyOp::SubtractCylinder { id, .. }
                if id.starts_with("hole:weight-fastener:w1:")
                    || id.starts_with("seat:weight-fastener:w1:")
            )
        })
        .count();
    assert_eq!(
        drills, 4,
        "exposed weight on a sheet bottom must keep its 4 receiver drills: {:?}",
        bottom.body.ops
    );
}
