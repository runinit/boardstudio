use super::*;
use crate::mesh::MeshBuffers;
use crate::{
    layered::{build_layered_case as build_case, preview::build as preview_layered_mesh},
    profile::mesh_profile,
};

fn parity(input: &PreparedCaseIR) {
    let exact = mesh_profile(&build_case(input).unwrap()).unwrap();
    let preview = preview_layered_mesh(input)
        .unwrap()
        .unwrap_or_else(|| panic!("{} must take the fast layered preview", input.body.id));
    let triangles = |mesh: &MeshBuffers| -> Vec<[Point3; 3]> {
        mesh.positions
            .as_chunks::<9>()
            .0
            .iter()
            .map(|coords| {
                std::array::from_fn(|i| {
                    Point3::new(
                        f64::from(coords[i * 3]),
                        f64::from(coords[i * 3 + 1]),
                        f64::from(coords[i * 3 + 2]),
                    )
                })
            })
            .collect()
    };
    let preview = triangles(&preview);
    let exact = triangles(&exact);
    assert!(
        crate::profile::closed_oriented_shell_triangles(&preview),
        "preview must be watertight"
    );
    for (p, e) in point_bounds(preview.iter().flatten().copied())
        .into_iter()
        .flatten()
        .zip(
            point_bounds(exact.iter().flatten().copied())
                .into_iter()
                .flatten(),
        )
    {
        assert!((p - e).abs() <= 0.05, "preview bounds {p} vs exact {e}");
    }
    let p = crate::profile::shell_signed_volume(preview.into_iter());
    let e = crate::profile::shell_signed_volume(exact.into_iter());
    assert!(
        p > 0. && (p - e).abs() <= e * 0.005,
        "preview volume {p} vs exact {e}"
    );
}

fn gasket_pair() -> PreparedCaseAssemblyIR {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/layered/gasketed-pair.prepared.json"
    ))
    .unwrap()
}

#[test]
fn prepared_internal_gasket_matrix_housings_use_the_fast_path() {
    let matrix: Vec<(serde_json::Value, PreparedCaseAssemblyIR)> = serde_json::from_str(
        include_str!("../../../tests/fixtures/layered/mechanical-matrix.prepared.json"),
    )
    .unwrap();
    let (_, assembly) = matrix
        .iter()
        .find(|(settings, _)| settings["internalGasket"] == true && settings["flipped"] == true)
        .unwrap();
    for id in ["bottom", "top-case"] {
        parity(
            assembly
                .bodies
                .iter()
                .find(|body| body.body.id == id)
                .unwrap(),
        );
    }
}

#[test]
fn legacy_housings_keep_only_exposed_surfaces_with_mounts_seats_and_openings() {
    let [mut tray, mut lid] = gasket_pair().bodies.try_into().unwrap();
    let boss = Mount {
        kind: MountKind::Boss,
        height: Some(3.),
        boss_diameter: Some(4.),
        ..hole_mount("boss", 16., 14., 2.)
    };
    tray.regions[0].mounts = vec![boss, hole_mount("blind", 33., 17., 1.7)];
    tray.body.features = Some(vec![
        CaseFeature::SupportPrism {
            id: "land".into(),
            points: rectangle(30., 14., 6., 7.),
            z: 2.,
            height: 3.,
        },
        round_seat("round", 50., 27., 1., 1., 2.),
        conical_seat("blind", 33., 17., 3., 2., 3.2, 1.7),
    ]);
    tray.body
        .feature_semantics
        .insert("blind".into(), FeatureSemantic::HeatSetInsert);
    tray.body.openings = Some(vec![CaseOpening {
        points: rectangle(-1., 12., 6., 5.),
        z: 3.,
        height: 2.5,
    }]);
    parity(&tray);

    lid.regions[0].holes.push(rectangle(15., 10., 12., 8.));
    lid.regions[0]
        .mounts
        .push(hole_mount("lid-hole", 50., 27., 2.));
    lid.body.openings = Some(vec![CaseOpening {
        points: rectangle(-1., 13., 6., 5.),
        z: 13.,
        height: 2.5,
    }]);
    parity(&lid);

    let CaseFeature::ConicalSeat { z, .. } = &mut tray.body.features.as_mut().unwrap()[2] else {
        unreachable!();
    };
    *z = 0.8;
    assert!(preview_layered_mesh(&tray).unwrap().is_none());
    assert!(build_case(&tray).err().unwrap().contains("solid roof"));
}

#[test]
fn ordered_ops_keep_rabbet_lip_and_pocket_and_join_round_and_conical_walls() {
    let body = ops_case(
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: exact_rounded_rect(0., 0., 42., 30., 2.),
                holes: vec![],
                z_min: 0.,
                z_max: 8.,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "cavity".into(),
                ring: exact_rect(4., 4., 38., 26.),
                z_min: 4.,
                z_max: 8.,
                semantic: None,
            },
            BodyOp::StepRabbet {
                id: "lip".into(),
                ring: exact_rounded_rect(0., 0., 42., 30., 2.),
                z_min: 7.,
                z_max: 8.,
                inset: 1.,
                semantic: None,
            },
            BodyOp::StepRabbet {
                id: "pocket".into(),
                ring: exact_rect(18., 8., 28., 18.),
                z_min: 3.,
                z_max: 4.,
                inset: -1.,
                semantic: None,
            },
            BodyOp::UnionPrism {
                id: "support".into(),
                ring: exact_rect(2., 10., 7., 15.),
                z_min: 4.,
                z_max: 6.,
                allow_exterior: false,
                semantic: None,
            },
            BodyOp::UnionCylinder {
                id: "boss".into(),
                at: Vec2 { x: 12., y: 20. },
                radius: 2.,
                z_min: 4.,
                z_max: 7.,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "bore".into(),
                at: Vec2 { x: 12., y: 20. },
                radius: 0.8,
                z_min: 0.,
                z_max: 7.,
                semantic: None,
            },
            BodyOp::SubtractCone {
                id: "countersink".into(),
                at: Vec2 { x: 12., y: 20. },
                r_bottom: 0.8,
                r_top: 1.5,
                z_min: 6.,
                z_max: 7.,
                semantic: None,
            },
        ],
        false,
    );
    parity(&body);
}

fn plane(id: &str, origin: [f64; 3], normal: [f64; 3]) -> BodyOp {
    let [x, y, z] = origin;
    let origin = Vec3 { x, y, z };
    let [x, y, z] = normal;
    BodyOp::ClipPlane {
        id: id.into(),
        origin,
        normal: Vec3 { x, y, z },
        semantic: None,
    }
}

#[test]
fn wedge_and_chamfer_caps_close_a_hollow_body_before_pose_is_applied() {
    let mut body = ops_case(
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: exact_rect(0., 0., 40., 30.),
                holes: vec![],
                z_min: 0.,
                z_max: 12.,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "cavity".into(),
                ring: exact_rect(5., 5., 35., 25.),
                z_min: 4.,
                z_max: 12.,
                semantic: None,
            },
            plane("wedge", [0., 0., 0.], [0., 0.27, -1.]),
            plane("left-chamfer", [0., 0., 10.], [-1., 0., 1.]),
            plane("right-chamfer", [40., 0., 10.], [1., 0., 1.]),
        ],
        false,
    );
    body.body.pose = Pose3 {
        origin: Vec3 {
            x: 11.,
            y: 12.,
            z: -3.,
        },
        y_axis: Vec3 {
            x: 0.,
            y: 0.,
            z: 1.,
        },
        z_axis: Vec3 {
            x: 0.,
            y: -1.,
            z: 0.,
        },
        ..Pose3::IDENTITY
    };
    parity(&body);
    body.body
        .ops
        .push(plane("empty", [-1., 0., 0.], [1., 0., 0.]));
    assert_eq!(preview_layered_mesh(&body), build_case(&body).map(|_| None));
}

#[test]
fn unsupported_geometry_defers_and_coordinate_errors_precede_fallback() {
    let mut pcb: PreparedCaseIR = serde_json::from_str(include_str!(
        "../../../tests/fixtures/pcb-source/circle-tracer.json"
    ))
    .unwrap();
    assert!(preview_layered_mesh(&pcb).unwrap().is_none());
    pcb.body.thickness = f64::INFINITY;
    assert_eq!(preview_layered_mesh(&pcb), build_case(&pcb).map(|_| None));

    let mut cross_bore = ops_case(
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: exact_rect(0., 0., 20., 16.),
                holes: vec![],
                z_min: 0.,
                z_max: 4.,
                semantic: None,
            },
            BodyOp::CrossBore {
                id: "bore".into(),
                origin: Vec3 {
                    x: 0.,
                    y: 8.,
                    z: 2.,
                },
                axis: Vec3 {
                    x: 1.,
                    y: 0.,
                    z: 0.,
                },
                radius: 1.,
                depth: 2.,
                semantic: None,
            },
        ],
        false,
    );
    assert!(build_case(&cross_bore).is_ok());
    assert!(preview_layered_mesh(&cross_bore).unwrap().is_none());
    cross_bore.body.z = Some(MAX_COORDINATE_MM + 1.);
    assert_eq!(
        preview_layered_mesh(&cross_bore),
        build_case(&cross_bore).map(|_| None)
    );
}

#[test]
fn sealed_internal_void_defers_to_exact_shell_validation() {
    let body = ops_case(
        vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: exact_rect(0., 0., 20., 16.),
                holes: vec![],
                z_min: 0.,
                z_max: 4.,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "sealed-void".into(),
                at: Vec2 { x: 10., y: 8. },
                radius: 2.,
                z_min: 1.,
                z_max: 3.,
                semantic: None,
            },
        ],
        true,
    );
    assert!(preview_layered_mesh(&body).unwrap().is_none());
    assert!(
        build_case(&body)
            .err()
            .unwrap()
            .contains("sealed void shell")
    );
}

#[test]
fn corner_and_edge_only_touching_prisms_defer_to_exact_validation() {
    let corner_touch = ops_case(
        vec![
            BodyOp::Extrude {
                id: "lower".into(),
                outer: exact_rect(0., 0., 4., 4.),
                holes: vec![],
                z_min: 0.,
                z_max: 2.,
                semantic: None,
            },
            BodyOp::UnionPrism {
                id: "diag".into(),
                ring: exact_rect(4., 4., 8., 8.),
                z_min: 2.,
                z_max: 4.,
                allow_exterior: true,
                semantic: None,
            },
        ],
        false,
    );
    assert!(preview_layered_mesh(&corner_touch).unwrap().is_none());
    assert!(build_case(&corner_touch).is_err());

    let edge_touch = ops_case(
        vec![
            BodyOp::Extrude {
                id: "lower".into(),
                outer: exact_rect(0., 0., 4., 4.),
                holes: vec![],
                z_min: 0.,
                z_max: 2.,
                semantic: None,
            },
            BodyOp::UnionPrism {
                id: "adjacent".into(),
                ring: exact_rect(4., 0., 8., 4.),
                z_min: 2.,
                z_max: 4.,
                allow_exterior: true,
                semantic: None,
            },
        ],
        false,
    );
    assert!(preview_layered_mesh(&edge_touch).unwrap().is_none());
    assert!(build_case(&edge_touch).is_err());
}

#[test]
fn preview_magnetic_rails_and_discrete_magnets_match_exact_with_step_rabbet() {
    // 1. Legacy PrismPocket (both square and rounded stadium) takes fast preview and matches exact.
    for rounded in [false, true] {
        let mut legacy = tray_input();
        legacy.body.role = Some(boardstudio_contracts::BodyRole::BottomCase);
        legacy.regions[0].outer = rectangle(0., 0., 40., 24.);
        legacy.regions[0].cavities = vec![rectangle(2., 2., 36., 20.)];
        legacy.regions[0].mounts.clear();
        legacy.body.features = Some(vec![
            CaseFeature::SupportPrism {
                id: "magnet-rail-land:0".into(),
                points: rectangle(6., 2., 28., 8.),
                z: 2.0,
                height: 4.0,
            },
            CaseFeature::PrismPocket {
                id: "magnet-rail-lower:0".into(),
                ring: stadium_ring(20., 6., 20., 3.2, rounded),
                z: 3.9,
                height: 2.1,
            },
        ]);
        legacy
            .body
            .feature_semantics
            .insert("magnet-rail-lower:0".into(), FeatureSemantic::MagnetRail);
        parity(&legacy);
    }

    // 2. Compiled BodyOp pairs (bottom + top-case with StepRabbet) for Bar (square + rounded),
    //    DiscArray, and discrete MagnetPocket closures.
    let outer = exact_rect(0., 0., 120., 60.);
    let rabbet_outer = exact_rect(-0.2, -0.2, 120.2, 60.2);
    let cavity = exact_rect(2., 2., 118., 58.);
    let window = exact_rect(12., 12., 108., 48.);
    let interior_outer = exact_rect(2., 2., 118., 58.);

    let rail_land = exact_rect(28., 0.05, 92., 9.5);
    let bottom_base = || {
        vec![
            extrude("bottom-stock:0", outer.clone(), -5.6, 4.7),
            subtract_prism("cavity:0", cavity.clone(), -3.6, 4.7),
            step_rabbet("alignment-lip:0", outer.clone(), 1.7, 4.7, 1.0),
        ]
    };
    let top_base = || {
        vec![
            extrude_holed("top-stock:0", outer.clone(), vec![window.clone()], 1.7, 8.5),
            step_rabbet("alignment-rabbet:0", rabbet_outer.clone(), 1.7, 4.85, -1.2),
            extrude_holed(
                "alignment-interior:0:0",
                interior_outer.clone(),
                vec![window.clone()],
                1.7,
                4.85,
            ),
        ]
    };

    let make_body = |id: &str, role: boardstudio_contracts::BodyRole, ops: Vec<BodyOp>| {
        let mut body = ops_case(ops, false);
        body.body.id = id.into();
        body.body.role = Some(role);
        body
    };

    // (a) Bar magnetic rail: square and arc-capped stadium.
    for rounded in [false, true] {
        let mut b_ops = bottom_base();
        b_ops.push(BodyOp::UnionPrism {
            id: "magnet-rail-land:0".into(),
            ring: rail_land.clone(),
            z_min: -3.6,
            z_max: 1.7,
            allow_exterior: false,
            semantic: None,
        });
        b_ops.push(BodyOp::SubtractPrism {
            id: "magnet-rail-lower:0".into(),
            ring: stadium_ring(60., 6.1, 40., 3.2, rounded),
            z_min: -0.4,
            z_max: 1.7,
            semantic: Some(FeatureSemantic::MagnetRail),
        });
        parity(&make_body(
            "bottom",
            boardstudio_contracts::BodyRole::BottomCase,
            b_ops,
        ));

        let mut t_ops = top_base();
        t_ops.push(BodyOp::SubtractPrism {
            id: "magnet-rail-upper:0".into(),
            ring: stadium_ring(60., 6.1, 40., 3.2, rounded),
            z_min: 1.7,
            z_max: 3.8,
            semantic: Some(FeatureSemantic::MagnetRail),
        });
        parity(&make_body(
            "top-case",
            boardstudio_contracts::BodyRole::TopCase,
            t_ops,
        ));
    }

    // (b) DiscArray magnetic rail: union land + opposed circular SubtractCylinders.
    let disc_xs = [40.0, 50.0, 60.0, 70.0, 80.0];
    let mut disc_b_ops = bottom_base();
    disc_b_ops.push(BodyOp::UnionPrism {
        id: "magnet-rail-land:0".into(),
        ring: rail_land,
        z_min: -3.6,
        z_max: 1.7,
        allow_exterior: false,
        semantic: None,
    });
    let mut disc_t_ops = top_base();
    for (i, x) in disc_xs.into_iter().enumerate() {
        disc_b_ops.push(BodyOp::SubtractCylinder {
            id: format!("magnet-rail-disc-lower:0:{i}"),
            at: Vec2 { x, y: 6.1 },
            radius: 2.6,
            z_min: -0.4,
            z_max: 1.7,
            semantic: Some(FeatureSemantic::MagnetRail),
        });
        disc_t_ops.push(BodyOp::SubtractCylinder {
            id: format!("magnet-rail-disc-upper:0:{i}"),
            at: Vec2 { x, y: 6.1 },
            radius: 2.6,
            z_min: 1.7,
            z_max: 3.8,
            semantic: Some(FeatureSemantic::MagnetRail),
        });
    }
    parity(&make_body(
        "bottom",
        boardstudio_contracts::BodyRole::BottomCase,
        disc_b_ops,
    ));
    parity(&make_body(
        "top-case",
        boardstudio_contracts::BodyRole::TopCase,
        disc_t_ops,
    ));

    // (c) Discrete circular MagnetPocket closure + StepRabbet.
    let mut mag_b_ops = bottom_base();
    let mut mag_t_ops = top_base();
    for (i, (x, y)) in [(25., 5.5), (95., 5.5), (25., 54.5), (95., 54.5)]
        .into_iter()
        .enumerate()
    {
        let land_y0 = if y < 30. { 0.05 } else { 51.0 };
        let land_y1 = if y < 30. { 9.0 } else { 59.95 };
        mag_b_ops.push(BodyOp::UnionPrism {
            id: format!("magnet-land:{i}"),
            ring: exact_rect(x - 3.5, land_y0, x + 3.5, land_y1),
            z_min: -3.6,
            z_max: 1.7,
            allow_exterior: false,
            semantic: None,
        });
        mag_b_ops.push(BodyOp::SubtractCylinder {
            id: format!("magnet-pocket-lower:{i}"),
            at: Vec2 { x, y },
            radius: 1.55,
            z_min: -0.4,
            z_max: 1.7,
            semantic: Some(FeatureSemantic::MagnetPocket),
        });
        mag_t_ops.push(BodyOp::SubtractCylinder {
            id: format!("magnet-pocket-upper:{i}"),
            at: Vec2 { x, y },
            radius: 1.55,
            z_min: 1.7,
            z_max: 3.8,
            semantic: Some(FeatureSemantic::MagnetPocket),
        });
    }
    parity(&make_body(
        "bottom",
        boardstudio_contracts::BodyRole::BottomCase,
        mag_b_ops,
    ));
    parity(&make_body(
        "top-case",
        boardstudio_contracts::BodyRole::TopCase,
        mag_t_ops,
    ));

    // Blind roof breach in BodyOp defers in preview and fails in build_case.
    let mut bad_top = make_body(
        "top-case",
        boardstudio_contracts::BodyRole::TopCase,
        top_base(),
    );
    bad_top.body.ops.push(BodyOp::SubtractPrism {
        id: "magnet-rail-upper:breach".into(),
        ring: stadium_ring(60., 6.1, 40., 3.2, true),
        z_min: 1.7,
        z_max: 7.9, // leaves 0.6 mm < 1.0 mm roof
        semantic: Some(FeatureSemantic::MagnetRail),
    });
    assert!(preview_layered_mesh(&bad_top).unwrap().is_none());
    assert!(build_case(&bad_top).err().unwrap().contains("solid roof"));

    // Rounded outer + StepRabbet + angled stadium + length==width 2-arc stadium.
    let rounded_outer = exact_rounded_rect(0., 0., 120., 60., 3.);
    let rounded_rabbet = exact_rounded_rect(-0.2, -0.2, 120.2, 60.2, 3.2);
    let rounded_cavity = exact_rounded_rect(2., 2., 118., 58., 1.);
    let (sin, cos) = 0.15_f64.sin_cos();
    let angled_stadium = {
        let cx = 60.0;
        let cy = 6.1;
        let half_straight = 12.0;
        let r = 1.6;
        let c_neg = Vec2 {
            x: cx - half_straight * cos,
            y: cy - half_straight * sin,
        };
        let c_pos = Vec2 {
            x: cx + half_straight * cos,
            y: cy + half_straight * sin,
        };
        let nx = -sin * r;
        let ny = cos * r;
        let p0 = Vec2 {
            x: c_neg.x + nx,
            y: c_neg.y + ny,
        };
        let p1 = Vec2 {
            x: c_neg.x - nx,
            y: c_neg.y - ny,
        };
        let p2 = Vec2 {
            x: c_pos.x - nx,
            y: c_pos.y - ny,
        };
        let p3 = Vec2 {
            x: c_pos.x + nx,
            y: c_pos.y + ny,
        };
        ExactRing {
            start: p0,
            segments: vec![
                RingSegment::Arc {
                    end: p1,
                    center: c_neg,
                    ccw: true,
                },
                RingSegment::Line { end: p2 },
                RingSegment::Arc {
                    end: p3,
                    center: c_pos,
                    ccw: true,
                },
                RingSegment::Line { end: p0 },
            ],
        }
    };
    let degenerate_stadium = stadium_ring(60., 53.9, 3.2, 3.2, true);
    let angled_bottom = make_body(
        "bottom",
        boardstudio_contracts::BodyRole::BottomCase,
        vec![
            extrude("bottom-stock:0", rounded_outer.clone(), -5.6, 4.7),
            subtract_prism("cavity:0", rounded_cavity.clone(), -3.6, 4.7),
            step_rabbet("alignment-lip:0", rounded_outer.clone(), 1.7, 4.7, 1.0),
            BodyOp::UnionPrism {
                id: "magnet-rail-land:angled".into(),
                ring: exact_rect(36., 0.1, 84., 14.),
                z_min: -3.6,
                z_max: 1.7,
                allow_exterior: false,
                semantic: None,
            },
            BodyOp::UnionPrism {
                id: "magnet-rail-land:circle".into(),
                ring: exact_rect(54., 48., 66., 59.9),
                z_min: -3.6,
                z_max: 1.7,
                allow_exterior: false,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:angled".into(),
                ring: angled_stadium.clone(),
                z_min: -0.4,
                z_max: 1.7,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:circle".into(),
                ring: degenerate_stadium.clone(),
                z_min: -0.4,
                z_max: 1.7,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
    );
    parity(&angled_bottom);

    let angled_top = make_body(
        "top-case",
        boardstudio_contracts::BodyRole::TopCase,
        vec![
            extrude_holed("top-stock:0", rounded_outer, vec![window.clone()], 1.7, 8.5),
            step_rabbet("alignment-rabbet:0", rounded_rabbet, 1.7, 4.85, -1.2),
            extrude_holed(
                "alignment-interior:0:0",
                rounded_cavity,
                vec![window],
                1.7,
                4.85,
            ),
            BodyOp::SubtractPrism {
                id: "magnet-rail-upper:angled".into(),
                ring: angled_stadium,
                z_min: 1.7,
                z_max: 3.8,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
            BodyOp::SubtractPrism {
                id: "magnet-rail-upper:circle".into(),
                ring: degenerate_stadium,
                z_min: 1.7,
                z_max: 3.8,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
    );
    parity(&angled_top);

    // Groove breach (steep angle intersecting open alignment rabbet) defers preview & fails exact.
    let (bad_sin, bad_cos) = 0.35_f64.sin_cos();
    let groove_breach_stadium = {
        let cx = 60.0;
        let cy = 6.1;
        let half_straight = 12.0;
        let r = 1.6;
        let c_neg = Vec2 {
            x: cx - half_straight * bad_cos,
            y: cy - half_straight * bad_sin,
        };
        let c_pos = Vec2 {
            x: cx + half_straight * bad_cos,
            y: cy + half_straight * bad_sin,
        };
        let nx = -bad_sin * r;
        let ny = bad_cos * r;
        let p0 = Vec2 {
            x: c_neg.x + nx,
            y: c_neg.y + ny,
        };
        let p1 = Vec2 {
            x: c_neg.x - nx,
            y: c_neg.y - ny,
        };
        let p2 = Vec2 {
            x: c_pos.x - nx,
            y: c_pos.y - ny,
        };
        let p3 = Vec2 {
            x: c_pos.x + nx,
            y: c_pos.y + ny,
        };
        ExactRing {
            start: p0,
            segments: vec![
                RingSegment::Arc {
                    end: p1,
                    center: c_neg,
                    ccw: true,
                },
                RingSegment::Line { end: p2 },
                RingSegment::Arc {
                    end: p3,
                    center: c_pos,
                    ccw: true,
                },
                RingSegment::Line { end: p0 },
            ],
        }
    };
    let mut groove_breach_top = angled_top.clone();
    groove_breach_top.body.ops[3] = BodyOp::SubtractPrism {
        id: "magnet-rail-upper:angled".into(),
        ring: groove_breach_stadium,
        z_min: 1.7,
        z_max: 3.8,
        semantic: Some(FeatureSemantic::MagnetRail),
    };
    assert!(preview_layered_mesh(&groove_breach_top).unwrap().is_none());
    assert!(
        build_case(&groove_breach_top)
            .err()
            .unwrap()
            .contains("solid roof")
    );

    // Disjoint multi-region stock + through-hole backing checks in both preview & exact.
    let mut disjoint_oob = make_body(
        "bottom",
        boardstudio_contracts::BodyRole::BottomCase,
        vec![
            extrude("tall", exact_rect(0., 0., 40., 40.), 0., 10.),
            extrude("short", exact_rect(60., 0., 100., 40.), 0., 4.),
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:short-oob".into(),
                ring: stadium_ring(80., 20., 20., 3.2, false),
                z_min: 2.0,
                z_max: 5.0,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
    );
    disjoint_oob.body.allow_multi_shell = true;
    assert!(preview_layered_mesh(&disjoint_oob).unwrap().is_none());
    assert!(
        build_case(&disjoint_oob)
            .err()
            .unwrap()
            .contains("outside body stock")
    );

    let under_hole = make_body(
        "bottom",
        boardstudio_contracts::BodyRole::BottomCase,
        vec![
            extrude("stock", exact_rect(0., 0., 80., 40.), 0., 6.),
            subtract_prism("thru-hole", exact_rect(35., 15., 45., 25.), 0., 3.5),
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:over-hole".into(),
                ring: stadium_ring(40., 20., 20., 3.2, true),
                z_min: 3.5,
                z_max: 6.0,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
    );
    assert!(preview_layered_mesh(&under_hole).unwrap().is_none());
    assert!(
        build_case(&under_hole)
            .err()
            .unwrap()
            .contains("solid roof")
    );

    let valid_land = make_body(
        "bottom",
        boardstudio_contracts::BodyRole::BottomCase,
        vec![
            extrude("stock", exact_rect(0., 0., 80., 40.), 0., 2.),
            BodyOp::UnionPrism {
                id: "magnet-rail-land:valid".into(),
                ring: exact_rect(25., 14., 55., 26.),
                z_min: 2.0,
                z_max: 6.0,
                allow_exterior: false,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:valid".into(),
                ring: stadium_ring(40., 20., 20., 3.2, true),
                z_min: 3.9,
                z_max: 6.0,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
    );
    parity(&valid_land);
}

#[test]
fn perimeter_chamfer_preview_matches_exact_across_concave_split_and_wedged_shells() {
    use boardstudio_contracts::{ExactRing, Vec2};
    let concave = |dx: f64| {
        ExactRing::from_polygon(&[
            Vec2 { x: dx, y: 0.0 },
            Vec2 {
                x: dx + 50.0,
                y: 0.0,
            },
            Vec2 {
                x: dx + 50.0,
                y: 22.0,
            },
            Vec2 {
                x: dx + 32.0,
                y: 22.0,
            },
            Vec2 {
                x: dx + 32.0,
                y: 40.0,
            },
            Vec2 { x: dx, y: 40.0 },
        ])
    };
    let mut split = ops_case(
        vec![
            extrude_holed(
                "left",
                concave(0.0),
                vec![exact_rect(4.0, 4.0, 26.0, 36.0)],
                -5.0,
                14.0,
            ),
            extrude_holed(
                "right",
                concave(60.0),
                vec![exact_rect(64.0, 4.0, 86.0, 36.0)],
                -5.0,
                14.0,
            ),
            clip_plane(
                "typing-wedge",
                [45.0, 0.0, 0.0],
                [
                    0.0,
                    -(5.0_f64.to_radians().sin()),
                    -(5.0_f64.to_radians().cos()),
                ],
            ),
            crate::test_support::perimeter_chamfer("chamfer:top", 1.2, true),
            crate::test_support::perimeter_chamfer("chamfer:bottom", 1.0, false),
        ],
        true,
    );
    split.body.id = "bottom".into();
    split.body.role = Some(boardstudio_contracts::BodyRole::BottomCase);
    parity(&split);
}
