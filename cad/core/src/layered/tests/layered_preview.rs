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
