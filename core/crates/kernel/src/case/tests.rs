use super::*;
use crate::model::{BodyRole, CaseBody, FeatureSemantic, Gasket};
use boardstudio_contracts::{BodyOp, ExactRing, Pose3, RingSegment, Vec3};

fn area(points: &[Vec2]) -> f64 {
    crate::model::polygon_signed_area(points).abs()
}

fn rectangle(x: f64, y: f64, width: f64, height: f64, hole: bool) -> Contour {
    Contour {
        points: vec![
            Vec2 { x, y },
            Vec2 { x: x + width, y },
            Vec2 {
                x: x + width,
                y: y + height,
            },
            Vec2 { x, y: y + height },
        ],
        hole,
    }
}

fn input(role: BodyRole, contours: Vec<Contour>) -> CaseIR {
    CaseIR {
        revision: 7,
        body: CaseBody {
            id: "case-a".into(),
            name: "Case A".into(),
            board_id: "board-a".into(),
            role,
            thickness: 2.0,
            material_id: None,
            z: None,
            wall_height: Some(10.0),
            wall_thickness: Some(2.0),
            pcb_source: Some(crate::model::CasePcbSource {
                contours: vec![],
                slots: vec![],
                drills: vec![],
            }),
            ..CaseBody::default()
        },
        contours,
    }
}

fn assembly(body: CaseIR) -> CaseAssemblyIR {
    CaseAssemblyIR {
        revision: 7,
        bodies: vec![body],
    }
}

#[test]
fn pcb_source_preserves_rectangle_geometry_and_reversed_winding() {
    let mut body = input(
        BodyRole::Plate,
        vec![rectangle(0.0, 0.0, 30.0, 20.0, false)],
    );
    body.contours[0].points.reverse();
    let prepared = prepare(&assembly(body)).unwrap();
    assert_eq!(prepared.bodies[0].regions.len(), 1);
    let outer = &prepared.bodies[0].regions[0].outer;
    assert_eq!(outer.len(), 4);
    assert!((area(outer) - 600.0).abs() < 0.01);

    let fractional = input(
        BodyRole::Plate,
        vec![Contour {
            points: vec![
                Vec2 {
                    x: 0.0004,
                    y: 0.0007,
                },
                Vec2 {
                    x: 10.0004,
                    y: 0.0007,
                },
                Vec2 {
                    x: 10.0004,
                    y: 10.0007,
                },
                Vec2 {
                    x: 0.0004,
                    y: 10.0007,
                },
            ],
            hole: false,
        }],
    );
    let output = prepare(&assembly(fractional)).unwrap();
    assert!(
        output.bodies[0].regions[0]
            .outer
            .iter()
            .any(|point| point.x == 0.0004)
    );
}

#[test]
fn tiny_contour_near_coordinate_bound_keeps_its_area_and_winding() {
    let body = input(
        BodyRole::Plate,
        vec![rectangle(999_999.0, 999_999.0, 0.001, 0.001, false)],
    );
    let result = prepare(&assembly(body)).unwrap();
    let outer = &result.bodies[0].regions[0].outer;
    assert_eq!(outer.len(), 4);
    assert!(signed_area_float(outer) > 0.0);
    assert!((signed_area_float(outer) / 2.0 - 1.0e-6).abs() < 1.0e-12);
}

#[test]
fn holes_and_nested_islands_are_grouped_by_native_shape_output() {
    let body = input(
        BodyRole::Plate,
        vec![
            rectangle(0.0, 0.0, 40.0, 40.0, false),
            rectangle(10.0, 10.0, 20.0, 20.0, true),
            rectangle(15.0, 15.0, 10.0, 10.0, false),
        ],
    );
    let prepared = prepare(&assembly(body)).unwrap();
    assert_eq!(prepared.bodies[0].regions.len(), 2);
    let mut regions = prepared.bodies[0].regions.iter().collect::<Vec<_>>();
    regions.sort_by(|a, b| area(&b.outer).total_cmp(&area(&a.outer)));
    assert_eq!(regions[0].holes.len(), 1);
    assert!((area(&regions[0].outer) - 40.0 * 40.0).abs() < 0.1);
    assert!((area(&regions[0].holes[0]) - 20.0 * 20.0).abs() < 0.1);
    assert!(regions[1].holes.is_empty());
    assert!((area(&regions[1].outer) - 10.0 * 10.0).abs() < 0.1);
}

#[test]
fn disjoint_outers_are_reported_as_regions() {
    let body = input(
        BodyRole::BottomCase,
        vec![
            rectangle(0.0, 0.0, 8.0, 8.0, false),
            rectangle(20.0, 0.0, 8.0, 8.0, false),
        ],
    );
    let prepared = prepare(&assembly(body)).unwrap();
    assert_eq!(prepared.bodies[0].regions.len(), 2);
}

/// Test-only annular rim derivation: the production path lowers gasket cuts to
/// `BodyOp`s, so this keeps the legacy inset/width geometry check independent.
type RingProfile = (Vec<Vec2>, Vec<Vec<Vec2>>);

fn gasket_ring_profiles(
    exterior: &[Vec2],
    gasket: &Gasket,
    id: &str,
) -> Result<Vec<RingProfile>, String> {
    let outer = offset_single(exterior, -gasket.inset, id)?;
    let inner = offset_single(exterior, -(gasket.inset + gasket.width), id)?;
    Ok(outer
        .into_iter()
        .map(|groove| {
            let holes = inner
                .iter()
                .filter(|inner| inner.iter().all(|&point| polygon_contains(&groove, point)))
                .cloned()
                .collect();
            (groove, holes)
        })
        .collect())
}

#[test]
fn gasket_ring_bounds_match_inset_and_width() {
    let exterior = rectangle(0.0, 0.0, 40.0, 30.0, false);
    let profiles = gasket_ring_profiles(
        &exterior.points,
        &Gasket {
            inset: 0.2,
            width: 0.4,
            depth: 1.0,
        },
        "case-a",
    )
    .unwrap();
    assert_eq!(profiles.len(), 1);
    let (groove, holes) = &profiles[0];
    assert!((area(groove) - 39.6 * 29.6).abs() < 0.1);
    assert_eq!(holes.len(), 1);
    assert!((area(&holes[0]) - 38.8 * 28.8).abs() < 0.1);
}

#[test]
fn rejects_hole_outside_exterior_through_prepare() {
    let contours = vec![
        rectangle(0.0, 0.0, 20.0, 20.0, false),
        rectangle(18., 4., 3., 6., true),
    ];
    let error = prepare(&assembly(input(BodyRole::Plate, contours))).unwrap_err();
    assert!(error.contains("case-a"), "{error}");
    assert!(error.contains("hole outside its exterior"), "{error}");
}

#[test]
fn outer_offset_expands_exteriors_and_validates_amounts() {
    let outer = rectangle(0.0, 0.0, 30.0, 20.0, false);
    let offset = offset_outer_contours(std::slice::from_ref(&outer), 1.0, "body").unwrap();
    assert_eq!(offset.len(), 1);
    assert!(!offset[0].hole);
    assert_eq!(offset[0].points.len(), 4);
    // Zero amount cleans/groups; an already-clean ring round-trips unchanged,
    // and negative amounts are rejected.
    let same = offset_outer_contours(std::slice::from_ref(&outer), 0.0, "body").unwrap();
    assert_eq!(same, vec![outer.clone()]);
    assert!(
        offset_outer_contours(std::slice::from_ref(&outer), -1.0, "body")
            .unwrap_err()
            .contains("clearance must be non-negative")
    );
    assert!(offset_outer_contours(&[], 1.0, "body").is_err());
}

#[test]
fn offset_contours_at_zero_clearance_preserves_winding_and_rejects_bad_topologies() {
    // Zero clearance cleans and groups exactly like `prepare`: reversed input
    // winding is fixed while geometry and fractional coordinates survive.
    let mut reversed = rectangle(0.0, 0.0, 30.0, 20.0, false);
    reversed.points.reverse();
    let out = offset_contours(std::slice::from_ref(&reversed), 0.0, "case-a").unwrap();
    assert_eq!(out.len(), 1);
    assert!(!out[0].hole);
    assert_eq!(out[0].points.len(), 4);
    assert!((area(&out[0].points) - 600.0).abs() < 0.01);

    let fractional = Contour {
        points: vec![
            Vec2 {
                x: 0.0004,
                y: 0.0007,
            },
            Vec2 {
                x: 10.0004,
                y: 0.0007,
            },
            Vec2 {
                x: 10.0004,
                y: 10.0007,
            },
            Vec2 {
                x: 0.0004,
                y: 10.0007,
            },
        ],
        hole: false,
    };
    let out = offset_contours(&[fractional], 0.0, "case-a").unwrap();
    assert!(out[0].points.iter().any(|point| point.x == 0.0004));

    // Crossed exteriors and orphan holes are rejected by the shared profile
    // validation instead of silently becoming solid material.
    let crossed = Contour {
        points: [[0., 0.], [8., 8.], [0., 8.], [6., 0.]]
            .map(|[x, y]| Vec2 { x, y })
            .to_vec(),
        hole: false,
    };
    assert!(
        offset_contours(&[crossed], 0.0, "case-a")
            .unwrap_err()
            .contains("case-a")
    );
    let orphan = rectangle(18.0, 4.0, 3.0, 6.0, true);
    assert!(
        offset_contours(
            &[rectangle(0.0, 0.0, 20.0, 20.0, false), orphan],
            0.0,
            "case-a"
        )
        .unwrap_err()
        .contains("hole outside its exterior")
    );
}

#[test]
fn offset_contours_bounds_miters_on_concave_and_sharp_contours() {
    let contour = Contour {
        points: vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 20.0, y: 0.0 },
            Vec2 { x: 20.0, y: 20.0 },
            Vec2 { x: 10.1, y: 1.0 },
            Vec2 { x: 0.0, y: 20.0 },
        ],
        hole: false,
    };
    let out = offset_contours(&[contour], 1.0, "case-a").unwrap();
    assert_eq!(out.len(), 1);
    assert!(area(&out[0].points) > 210.0);
    assert!(
        out[0]
            .points
            .iter()
            .all(|point| point.x.abs() < 30.0 && point.y.abs() < 30.0)
    );
}

#[test]
fn offset_contours_bevels_near_straight_vertices() {
    let contour = Contour {
        points: vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 10.0, y: 0.0 },
            Vec2 { x: 20.0, y: 0.001 },
            Vec2 { x: 20.0, y: 10.0 },
            Vec2 { x: 0.0, y: 10.0 },
        ],
        hole: false,
    };
    let out = offset_contours(&[contour], 0.2, "case-a").unwrap();
    assert_eq!(out.len(), 1);
    assert!(out[0].points.iter().all(|point| point.x.abs() < 21.0));
}

#[test]
fn outer_and_hole_grouping_nests_without_revalidation() {
    let outer = rectangle(0.0, 0.0, 40.0, 40.0, false);
    let hole = rectangle(10.0, 10.0, 20.0, 20.0, true);
    let island = rectangle(15.0, 15.0, 10.0, 10.0, false);
    let grouped =
        group_outer_and_holes(&[outer.clone(), hole.clone(), island.clone()], "body").unwrap();
    assert_eq!(grouped.len(), 2);
    let big = grouped
        .iter()
        .find(|(o, _)| o.len() == 4 && area(o) > 1000.0)
        .unwrap();
    assert_eq!(big.1.len(), 1);
    // Cleaning fixes hole winding to clockwise, reversing the CCW input.
    let mut expected_hole = hole.points.clone();
    expected_hole.reverse();
    assert_eq!(big.1[0], expected_hole);
    let small = grouped
        .iter()
        .find(|(o, _)| o.len() == 4 && area(o) < 1000.0)
        .unwrap();
    assert!(small.1.is_empty());
    // Orphan holes error instead of silently becoming solid material.
    let orphan = rectangle(100.0, 100.0, 5.0, 5.0, true);
    assert!(
        group_outer_and_holes(&[outer, orphan], "body")
            .unwrap_err()
            .contains("hole outside its exterior")
    );
}

#[test]
fn rejects_revision_mismatch_empty_assembly_invalid_geometry_and_out_of_range_coordinates() {
    assert!(
        prepare(&CaseAssemblyIR {
            revision: 1,
            bodies: vec![]
        })
        .unwrap_err()
        .contains("at least one body")
    );
    let mut stale = assembly(input(
        BodyRole::Plate,
        vec![rectangle(0.0, 0.0, 10.0, 10.0, false)],
    ));
    stale.bodies[0].revision += 1;
    assert!(prepare(&stale).unwrap_err().contains("stale revision"));
    let mut invalid = input(
        BodyRole::Plate,
        vec![rectangle(0.0, 0.0, 10.0, 10.0, false)],
    );
    invalid.body.thickness = f64::NAN;
    assert!(
        prepare(&assembly(invalid))
            .unwrap_err()
            .contains("thickness")
    );
    let out_of_range = input(
        BodyRole::Plate,
        vec![rectangle(2_000_000.0, 0.0, 10.0, 10.0, false)],
    );
    assert!(
        prepare(&assembly(out_of_range))
            .unwrap_err()
            .contains("out-of-range")
    );
}

#[test]
fn tray_details_distinguish_cavities_and_mount_bosses_from_other_ops() {
    let outer = rectangle(0.0, 0.0, 30.0, 20.0, false);
    let through = rectangle(5.0, 5.0, 4.0, 4.0, true);
    let cavity = rectangle(2.0, 2.0, 26.0, 16.0, true);
    let mut tray = input(BodyRole::BottomCase, vec![outer.clone()]);
    tray.body.pcb_source = None;
    let stock = |id: &str, hole: &Contour, z_min| BodyOp::Extrude {
        id: id.into(),
        outer: ExactRing::from_polygon(&outer.points),
        holes: vec![ExactRing::from_polygon(&hole.points)],
        z_min,
        z_max: 12.0,
        semantic: None,
    };
    let post = |id: &str, x| BodyOp::UnionCylinder {
        id: id.into(),
        at: Vec2 { x, y: 10.0 },
        radius: 1.0,
        z_min: 2.0,
        z_max: 4.0,
        semantic: None,
    };
    tray.body.ops = vec![
        stock("stock", &through, 0.0),
        stock("wall", &cavity, 2.0),
        post("support-post", 8.0),
        post("boss:mount", 12.0),
    ];

    let prepared = prepare(&assembly(tray)).unwrap();
    let details = readers::BodyDetails::new(&prepared.bodies[0]);
    let region = &details.regions[0];
    let [cavity] = region.cavities.as_slice() else {
        panic!("expected only the raised wall cavity");
    };
    assert_eq!(cavity.span.low, 2.0);
    let [mount] = region.mounts.as_slice() else {
        panic!("expected only the mount boss");
    };
    assert_eq!(mount.id, "mount");
    assert!(mount.boss.is_some());
}

#[test]
fn prepares_self_contained_ops_body_with_empty_contours_and_validates_pose_and_ops() {
    use boardstudio_contracts::Vec3;
    let rect_ring = ExactRing::from_polygon(&[
        Vec2 { x: 0.0, y: 0.0 },
        Vec2 { x: 20.0, y: 0.0 },
        Vec2 { x: 20.0, y: 16.0 },
        Vec2 { x: 0.0, y: 16.0 },
    ]);
    let ops_body = |ops: Vec<BodyOp>, pose: Pose3| CaseIR {
        revision: 7,
        body: CaseBody {
            id: "ops-case".into(),
            name: "Ops Case".into(),
            board_id: "board-a".into(),
            pose,
            ops,
            ..CaseBody::default()
        },
        contours: vec![],
    };
    let valid_ops = vec![
        BodyOp::Extrude {
            id: "base".into(),
            outer: rect_ring.clone(),
            holes: vec![],
            z_min: 0.0,
            z_max: 4.0,
            semantic: None,
        },
        BodyOp::SubtractCone {
            id: "cone".into(),
            at: Vec2 { x: 10.0, y: 8.0 },
            r_bottom: 1.5,
            r_top: 2.5,
            z_min: 0.0,
            z_max: 4.0,
            semantic: None,
        },
    ];

    // Self-contained ops with empty contours prepares cleanly with empty regions.
    let mut rotated = Pose3::translation(10.0, 20.0, 5.0);
    rotated.x_axis = Vec3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    rotated.y_axis = Vec3 {
        x: -1.0,
        y: 0.0,
        z: 0.0,
    };
    let prepared = prepare(&assembly(ops_body(valid_ops.clone(), rotated))).unwrap();
    assert!(prepared.bodies[0].regions.is_empty());
    assert_eq!(prepared.bodies[0].body.ops.len(), 2);
    assert_eq!(prepared.bodies[0].body.pose, rotated);

    // Reject reflected (left-handed) Pose3.
    let mut reflected = Pose3::IDENTITY;
    reflected.z_axis.z = -1.0;
    assert!(
        prepare(&assembly(ops_body(valid_ops.clone(), reflected)))
            .unwrap_err()
            .contains("right-handed")
    );

    // Reject non-orthonormal Pose3 (scaled axis & non-orthogonal).
    let mut scaled = Pose3::IDENTITY;
    scaled.x_axis.x = 2.0;
    assert!(
        prepare(&assembly(ops_body(valid_ops.clone(), scaled)))
            .unwrap_err()
            .contains("unit vectors")
    );
    let mut skewed = Pose3::IDENTITY;
    skewed.y_axis = boardstudio_contracts::Vec3 {
        x: 0.1,
        y: (1.0 - 0.01_f64).sqrt(),
        z: 0.0,
    };
    assert!(
        prepare(&assembly(ops_body(valid_ops.clone(), skewed)))
            .unwrap_err()
            .contains("orthogonal")
    );

    // Reject non-finite Pose3 origin.
    let mut bad_origin = Pose3::IDENTITY;
    bad_origin.origin.x = f64::NAN;
    assert!(
        prepare(&assembly(ops_body(valid_ops, bad_origin)))
            .unwrap_err()
            .contains("origin")
    );

    // Reject invalid ops: inverted Z span, equal cone radii, zero rabbet inset, open ring.
    let bad_z = vec![BodyOp::UnionCylinder {
        id: "bad-z".into(),
        at: Vec2 { x: 0.0, y: 0.0 },
        radius: 1.0,
        z_min: 4.0,
        z_max: 2.0,
        semantic: None,
    }];
    assert!(prepare(&assembly(ops_body(bad_z, Pose3::IDENTITY))).is_err());

    let equal_cone = vec![BodyOp::SubtractCone {
        id: "eq-cone".into(),
        at: Vec2 { x: 0.0, y: 0.0 },
        r_bottom: 2.0,
        r_top: 2.0,
        z_min: 0.0,
        z_max: 2.0,
        semantic: None,
    }];
    assert!(prepare(&assembly(ops_body(equal_cone, Pose3::IDENTITY))).is_err());

    let zero_inset = vec![BodyOp::StepRabbet {
        id: "zero-inset".into(),
        ring: rect_ring.clone(),
        z_min: 0.0,
        z_max: 2.0,
        inset: 0.0,
        semantic: None,
    }];
    assert!(prepare(&assembly(ops_body(zero_inset, Pose3::IDENTITY))).is_err());

    // Reject 3D op before any 2.5D base op, and reject 2.5D op after a 3D op.
    let clip_first = vec![BodyOp::ClipPlane {
        id: "early-clip".into(),
        origin: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        normal: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        semantic: None,
    }];
    assert!(
        prepare(&assembly(ops_body(clip_first, Pose3::IDENTITY)))
            .unwrap_err()
            .contains("preceding 2.5D")
    );

    let extrude_after_clip = vec![
        BodyOp::Extrude {
            id: "base".into(),
            outer: rect_ring.clone(),
            holes: vec![],
            z_min: 0.0,
            z_max: 4.0,
            semantic: None,
        },
        BodyOp::ClipPlane {
            id: "clip".into(),
            origin: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 2.0,
            },
            normal: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            semantic: None,
        },
        BodyOp::SubtractCylinder {
            id: "late-hole".into(),
            at: Vec2 { x: 10.0, y: 8.0 },
            radius: 1.5,
            z_min: 0.0,
            z_max: 4.0,
            semantic: None,
        },
    ];
    assert!(
        prepare(&assembly(ops_body(extrude_after_clip, Pose3::IDENTITY)))
            .unwrap_err()
            .contains("cannot appear after a 3D op")
    );

    let open_ring = vec![BodyOp::UnionPrism {
        id: "open".into(),
        ring: ExactRing {
            start: Vec2 { x: 0.0, y: 0.0 },
            segments: vec![
                RingSegment::Line {
                    end: Vec2 { x: 5.0, y: 0.0 },
                },
                RingSegment::Line {
                    end: Vec2 { x: 5.0, y: 5.0 },
                },
            ],
        },
        z_min: 0.0,
        z_max: 2.0,
        allow_exterior: true,
        semantic: None,
    }];
    assert!(prepare(&assembly(ops_body(open_ring, Pose3::IDENTITY))).is_err());
}

/// Concave tab with arc-approximated rounded corners and a re-entrant notch.
fn rounded_tab() -> Vec<Vec2> {
    let mut points = vec![
        Vec2 { x: 0.0, y: 0.0 },
        Vec2 { x: 30.0, y: 0.0 },
        Vec2 { x: 30.0, y: 8.0 },
        Vec2 { x: 18.0, y: 8.0 },
        Vec2 { x: 15.0, y: 5.0 },
        Vec2 { x: 12.0, y: 8.0 },
        Vec2 { x: 0.0, y: 8.0 },
    ];
    // Arc-approximated top-left corner (radius 2, 9 segments).
    let mut arc: Vec<Vec2> = (0..=8)
        .map(|i| {
            let a = std::f64::consts::PI / 2.0 + i as f64 * (std::f64::consts::PI / 2.0) / 8.0;
            Vec2 {
                x: 2.0 + 2.0 * a.cos(),
                y: 8.0 + 2.0 * a.sin(),
            }
        })
        .collect();
    arc.pop();
    points.splice(6..6, arc);
    points
}

fn assert_offset_parity(polygon: &[Vec2], distance: f64, label: &str) {
    let input = vec![to_int_path(polygon)];
    let scaled = scaled_distance(distance, "parity", "parity").unwrap();
    let expected = offset_shapes_i64(&input, scaled, "parity", "parity").unwrap();
    assert!(
        use_i32_offset(&input, distance),
        "{label}: expected the i32 fast path"
    );
    let fast = offset_shapes_i32(&input, scaled, "parity", "parity").unwrap();
    assert_eq!(fast, expected, "{label}: i32 output differs from i64");
    let dispatched = offset_shapes(&input, distance, "parity", "parity").unwrap();
    assert_eq!(dispatched, expected, "{label}: dispatch differs from i64");
}

#[test]
fn i32_offset_fast_path_is_bit_identical_to_i64() {
    let tab = rounded_tab();
    // Concave rounded tabs, outward and inward.
    assert_offset_parity(&tab, 1.0, "concave tab outward");
    assert_offset_parity(&tab, -0.5, "concave tab inward");
    // Sharp miter: acute spike exercises the bounded miter policy.
    assert_offset_parity(
        &[
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 0.5, y: 10.0 },
            Vec2 { x: 1.0, y: 0.0 },
        ],
        0.5,
        "sharp miter spike",
    );
    // Zero offset takes the fast path with unchanged output.
    assert_offset_parity(&tab, 0.0, "zero offset");
    // Large but in-bound coordinates (9e8 scaled) take the fast path exactly.
    assert_offset_parity(
        &[
            Vec2 {
                x: 900_000.0,
                y: 0.0,
            },
            Vec2 {
                x: 900_010.0,
                y: 0.0,
            },
            Vec2 {
                x: 900_010.0,
                y: 10.0,
            },
            Vec2 {
                x: 900_000.0,
                y: 10.0,
            },
        ],
        1.0,
        "large coordinates in bound",
    );
    // Huge distances exceed the i32 headroom and stay on i64.
    let near = vec![to_int_path(&[
        Vec2 { x: 0.0, y: 0.0 },
        Vec2 { x: 10.0, y: 0.0 },
        Vec2 { x: 10.0, y: 10.0 },
        Vec2 { x: 0.0, y: 10.0 },
    ])];
    assert!(
        !use_i32_offset(&near, 900_000.0),
        "huge distance falls back"
    );
    let scaled = scaled_distance(900_000.0, "parity", "parity").unwrap();
    let expected = offset_shapes_i64(&near, scaled, "parity", "parity").unwrap();
    assert_eq!(
        offset_shapes(&near, 900_000.0, "parity", "parity").unwrap(),
        expected,
        "huge distance dispatch matches i64"
    );
    assert!((area(&from_path(&expected[0][0])) - 1_800_010.0 * 1_800_010.0).abs() < 1.0);
    // Coordinates past the i32 bound fall back to i64: same path, same error.
    let far = vec![to_int_path(&[
        Vec2 {
            x: 2_100_000.0,
            y: 0.0,
        },
        Vec2 {
            x: 2_100_010.0,
            y: 0.0,
        },
        Vec2 {
            x: 2_100_010.0,
            y: 10.0,
        },
        Vec2 {
            x: 2_100_000.0,
            y: 10.0,
        },
    ])];
    assert!(!use_i32_offset(&far, 1.0), "far coordinates fall back");
    assert_eq!(
        offset_shapes(&far, 1.0, "parity", "parity").unwrap_err(),
        offset_shapes_i64(
            &far,
            scaled_distance(1.0, "parity", "parity").unwrap(),
            "parity",
            "parity"
        )
        .unwrap_err()
    );
}

#[test]
fn i32_fast_path_preserves_ordered_case_offset() {
    let outer: Vec<_> = (0..480)
        .map(|index| {
            let angle = f64::from(index) * std::f64::consts::TAU / 480.0;
            let radius = f64::from(20_000 + (index % 3) * 200);
            let (y, x) = angle.sin_cos();
            IntPoint::new((radius * x).round() as i32, (radius * y).round() as i32)
        })
        .collect();
    let translate = |x| {
        outer
            .iter()
            .map(|point| IntPoint::new(point.x + x, point.y))
            .collect::<Vec<_>>()
    };
    let hole = outer
        .iter()
        .rev()
        .map(|point| IntPoint::new(point.x / 2, point.y / 2))
        .collect();
    let mirrored = outer
        .iter()
        .rev()
        .map(|point| IntPoint::new(-point.x, point.y))
        .collect();
    let inputs = [
        ("dense ring and hole", vec![outer.clone(), hole]),
        (
            "nearby solids merge",
            vec![outer.clone(), translate(42_000)],
        ),
        ("overlapping solids", vec![outer.clone(), translate(39_000)]),
        ("mirrored", vec![mirrored]),
        ("near range limit", vec![translate(999_975_000)]),
    ];
    for (label, rings) in inputs {
        let wide = rings
            .iter()
            .map(|ring| {
                ring.iter()
                    .map(|p| IntPoint::new(i64::from(p.x), i64::from(p.y)))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        for distance in [0.0, 0.1, 2.9, -0.1, -2.9] {
            let scaled = scaled_distance(distance, "parity", "offset").unwrap();
            let style = outline_style(scaled as i32).unwrap();
            let reference = rings.outline(&style).unwrap();
            let actual = offset_shapes(&wide, distance, "parity", "offset").unwrap();
            assert_eq!(
                actual,
                reference
                    .into_iter()
                    .map(|shape| {
                        shape
                            .into_iter()
                            .map(|ring| {
                                ring.into_iter()
                                    .map(|p| IntPoint::new(i64::from(p.x), i64::from(p.y)))
                                    .collect::<Vec<_>>()
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>(),
                "{label}, distance {distance}"
            );
        }
    }
}

#[test]
fn offset_at_a_shallow_concave_bend_produces_a_simple_case_exterior() {
    // The bounded miter meets itself at a single micrometre-grid vertex.
    let outline = Contour {
        hole: false,
        points: [
            (21.590, -24.357),
            (21.894, -25.243),
            (22.376, -27.478),
            (22.466, -28.322),
            (22.466, -30.671),
            (22.383, -31.482),
            (128.731, 49.542),
        ]
        .map(|(x, y)| Vec2 { x, y })
        .to_vec(),
    };
    let expanded = offset_outer_contours(&[outline], 10.55, "bottom").unwrap();
    assert_eq!(expanded.len(), 1);
    let prepared = prepare(&assembly(input(BodyRole::Plate, expanded))).unwrap();
    assert_eq!(prepared.bodies[0].regions.len(), 1);
}

fn sloped_pocket(
    id: &str,
    points: &[Vec2],
    z_max: f64,
    floor_origin: Vec3,
    floor_normal: Vec3,
) -> BodyOp {
    BodyOp::SubtractSlopedPocket {
        id: id.into(),
        ring: ExactRing::from_polygon(points),
        z_max,
        floor_origin,
        floor_normal,
        semantic: Some(boardstudio_contracts::FeatureSemantic::BatteryPocket),
    }
}

fn base_extrude(id: &str, points: &[Vec2]) -> BodyOp {
    BodyOp::Extrude {
        id: id.into(),
        outer: ExactRing::from_polygon(points),
        holes: vec![],
        z_min: 0.0,
        z_max: 10.0,
        semantic: None,
    }
}

#[test]
fn sloped_pocket_is_a_3d_op_that_must_follow_a_2_5d_base() {
    let outer = rectangle(0.0, 0.0, 30.0, 30.0, false);
    let pocket_points = rectangle(0.0, 5.0, 10.0, 10.0, false).points;
    let floor_origin = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    let floor_normal = Vec3 {
        x: 0.0,
        y: 0.5,
        z: -1.0,
    };

    // A sloped pocket cannot precede any 2.5D base op.
    let mut lonely = input(BodyRole::BottomCase, vec![outer.clone()]);
    lonely.body.pcb_source = None;
    lonely.body.ops = vec![sloped_pocket(
        "pocket",
        &pocket_points,
        10.0,
        floor_origin,
        floor_normal,
    )];
    assert!(
        prepare(&assembly(lonely))
            .unwrap_err()
            .contains("preceding 2.5D")
    );

    // A 2.5D op cannot follow the 3D pocket.
    let mut trailing = input(BodyRole::BottomCase, vec![outer.clone()]);
    trailing.body.pcb_source = None;
    trailing.body.ops = vec![
        base_extrude("base", &outer.points),
        sloped_pocket("pocket", &pocket_points, 10.0, floor_origin, floor_normal),
        base_extrude("late", &outer.points),
    ];
    assert!(
        prepare(&assembly(trailing))
            .unwrap_err()
            .contains("cannot appear after a 3D op")
    );

    // A sloped pocket after a valid 2.5D base op prepares.
    let mut valid = input(BodyRole::BottomCase, vec![outer.clone()]);
    valid.body.pcb_source = None;
    valid.body.ops = vec![
        base_extrude("base", &outer.points),
        sloped_pocket("pocket", &pocket_points, 10.0, floor_origin, floor_normal),
    ];
    let prepared = prepare(&assembly(valid)).unwrap();
    assert_eq!(prepared.bodies[0].body.ops.len(), 2);
}

#[test]
fn sloped_pocket_validation_rejects_invalid_payloads() {
    let points = rectangle(0.0, 0.0, 10.0, 10.0, false).points;
    let origin = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    let downward = Vec3 {
        x: 0.0,
        y: 0.5,
        z: -1.0,
    };
    let upward = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };
    let zero = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    for bad in [
        sloped_pocket("", &points, 10.0, origin, downward),
        sloped_pocket("upward", &points, 10.0, origin, upward),
        sloped_pocket("zero", &points, 10.0, origin, zero),
        // Floor plane at z=0 equals z_max, so the ring is not strictly above it.
        sloped_pocket("at-max", &points, 0.0, origin, downward),
    ] {
        assert!(bad.validate().is_err(), "expected rejection for {bad:?}");
    }
    sloped_pocket("valid", &points, 10.0, origin, downward)
        .validate()
        .unwrap();
}

#[test]
fn body_details_read_sloped_battery_pocket_to_its_lowest_floor() {
    let outer = rectangle(0.0, 0.0, 30.0, 30.0, false);
    let pocket_points = rectangle(0.0, 5.0, 10.0, 10.0, false).points;
    let mut tray = input(BodyRole::BottomCase, vec![outer.clone()]);
    tray.body.pcb_source = None;
    tray.body.ops = vec![
        base_extrude("base", &outer.points),
        // floor_z = 0.5 * y, so the ring's lowest floor is 2.5 mm at y = 5.
        sloped_pocket(
            "opening:pocket",
            &pocket_points,
            10.0,
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.5,
                z: -1.0,
            },
        ),
    ];
    let prepared = prepare(&assembly(tray)).unwrap();
    let details = readers::BodyDetails::new(&prepared.bodies[0]);
    let [opening] = details.openings.as_slice() else {
        panic!("expected the sloped battery pocket opening");
    };
    assert!((opening.opening.z - 2.5).abs() < 1e-9);
    assert!((opening.opening.height - 7.5).abs() < 1e-9);
    assert_eq!(
        opening.semantic,
        Some(boardstudio_contracts::FeatureSemantic::BatteryPocket)
    );
}

#[test]
fn sloped_pocket_validation_rejects_arc_crest_reaching_z_max() {
    use boardstudio_contracts::{ExactRing, RingSegment};

    // Both endpoints sit at y = 0 (floor_z = 0 < z_max = 4), while the CCW upper
    // semicircle crests at y = 10 where floor_z = 0.5 * 10 = 5.0 > z_max.
    let crest_arc = BodyOp::SubtractSlopedPocket {
        id: "arc-crest".into(),
        ring: ExactRing {
            start: Vec2 { x: 10.0, y: 0.0 },
            segments: vec![
                RingSegment::Arc {
                    end: Vec2 { x: -10.0, y: 0.0 },
                    center: Vec2 { x: 0.0, y: 0.0 },
                    ccw: true,
                },
                RingSegment::Line {
                    end: Vec2 { x: 10.0, y: 0.0 },
                },
            ],
        },
        z_max: 4.0,
        floor_origin: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        floor_normal: Vec3 {
            x: 0.0,
            y: 0.5,
            z: -1.0,
        },
        semantic: Some(boardstudio_contracts::FeatureSemantic::BatteryPocket),
    };
    let err = crest_arc
        .validate()
        .expect_err("arc crest exceeds z_max and must be rejected");
    assert!(
        err.contains("floor plane at ring arc"),
        "unexpected error: {err}"
    );
}

#[test]
fn offset_contours_shrinks_surviving_holes_and_drops_collapsed_ones() {
    let contours = [
        rectangle(0.0, 0.0, 20.0, 20.0, false),
        rectangle(5.0, 5.0, 10.0, 10.0, true),
        // Its 0.5 mm inradius collapses under a 1 mm clearance.
        rectangle(2.0, 2.0, 1.0, 1.0, true),
    ];
    let offset = offset_contours(&contours, 1.0, "envelope").unwrap();
    let [exterior, window] = offset.as_slice() else {
        panic!("expected one exterior and one surviving hole, got {offset:?}");
    };
    assert!(!exterior.hole && window.hole);
    assert!((area(&window.points) - 64.0).abs() < 1e-6);
    let min_x = exterior
        .points
        .iter()
        .map(|p| p.x)
        .fold(f64::INFINITY, f64::min);
    assert!((min_x + 1.0).abs() < 1e-6);
}

#[test]
fn offset_contours_at_zero_clearance_returns_the_grouped_input() {
    let outer = rectangle(0.0, 0.0, 20.0, 20.0, false);
    let hole = rectangle(5.0, 5.0, 10.0, 10.0, true);
    let offset = offset_contours(&[hole.clone(), outer.clone()], 0.0, "envelope").unwrap();
    let [exterior, window] = offset.as_slice() else {
        panic!("expected the exterior followed by its hole, got {offset:?}");
    };
    assert_eq!(
        (exterior.hole, area(&exterior.points)),
        (false, area(&outer.points))
    );
    assert_eq!(
        (window.hole, area(&window.points)),
        (true, area(&hole.points))
    );
}

#[test]
fn offset_contours_rejects_negative_or_nonfinite_clearance() {
    let outer = rectangle(0.0, 0.0, 20.0, 20.0, false);
    for amount in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            offset_contours(std::slice::from_ref(&outer), amount, "envelope")
                .unwrap_err()
                .contains("clearance must be non-negative"),
            "{amount}"
        );
    }
}

fn point(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

/// Counter-clockwise rectangle with circular corner fillets of `radius`.
fn rounded_ring(x0: f64, y0: f64, x1: f64, y1: f64, radius: f64) -> ExactRing {
    let r = radius;
    let line = |x, y| RingSegment::Line { end: point(x, y) };
    let arc = |x, y, cx, cy| RingSegment::Arc {
        end: point(x, y),
        center: point(cx, cy),
        ccw: true,
    };
    ExactRing {
        start: point(x0 + r, y0),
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

fn rect_ring(x0: f64, y0: f64, x1: f64, y1: f64) -> ExactRing {
    ExactRing::from_polygon(&rectangle(x0, y0, x1 - x0, y1 - y0, false).points)
}

/// Prepare a self-contained ops body with no contours: preparation keeps
/// the ops untouched and emits no source regions.
fn prepare_ops_body(role: BodyRole, ops: Vec<BodyOp>) -> PreparedCaseIR {
    let body = CaseIR {
        revision: 7,
        body: CaseBody {
            id: "ops-body".into(),
            name: "Ops body".into(),
            board_id: "board-a".into(),
            role,
            ops,
            ..CaseBody::default()
        },
        contours: vec![],
    };
    let mut prepared = prepare(&assembly(body)).unwrap();
    let part = prepared.bodies.remove(0);
    assert!(part.regions.is_empty());
    part
}

fn extrude(id: &str, outer: ExactRing, holes: Vec<ExactRing>, z_min: f64, z_max: f64) -> BodyOp {
    BodyOp::Extrude {
        id: id.into(),
        outer,
        holes,
        z_min,
        z_max,
        semantic: None,
    }
}

fn cylinder(
    id: &str,
    at: Vec2,
    radius: f64,
    z: (f64, f64),
    semantic: Option<FeatureSemantic>,
) -> BodyOp {
    BodyOp::SubtractCylinder {
        id: id.into(),
        at,
        radius,
        z_min: z.0,
        z_max: z.1,
        semantic,
    }
}

/// A bottom case: 2 mm floor with one through cut, a filleted cavity over the
/// wall band, a bossed mount, a side opening and a heat-set seat.
fn bottom_case_ops() -> Vec<BodyOp> {
    vec![
        extrude(
            "shell-stock:0",
            rect_ring(0.0, 0.0, 40.0, 30.0),
            vec![rect_ring(30.0, 20.0, 34.0, 24.0)],
            0.0,
            12.0,
        ),
        BodyOp::SubtractPrism {
            id: "cavity:0:0".into(),
            ring: rounded_ring(2.0, 2.0, 38.0, 28.0, 1.5),
            z_min: 2.0,
            z_max: 12.0,
            semantic: None,
        },
        BodyOp::UnionCylinder {
            id: "boss:m".into(),
            at: point(10.0, 10.0),
            radius: 3.0,
            z_min: 2.0,
            z_max: 6.0,
            semantic: None,
        },
        cylinder("hole:m", point(10.0, 10.0), 1.0, (0.0, 6.0), None),
        BodyOp::SubtractPrism {
            id: "opening:0:4".into(),
            ring: rect_ring(-1.0, 10.0, 3.0, 14.0),
            z_min: 4.0,
            z_max: 8.0,
            semantic: None,
        },
        cylinder(
            "seat:a",
            point(30.0, 10.0),
            1.5,
            (2.0, 5.0),
            Some(FeatureSemantic::HeatSetInsert),
        ),
    ]
}

#[test]
fn body_details_infer_stock_and_regions_from_slab_extrusions_without_source_regions() {
    let part = prepare_ops_body(BodyRole::BottomCase, bottom_case_ops());
    let details = readers::BodyDetails::new(&part);
    assert_eq!((details.stock.low, details.stock.high), (0.0, 12.0));
    let [region] = details.regions.as_slice() else {
        panic!("expected one region from the floor slab");
    };
    assert_eq!(area(&region.outer), 1200.0);
    let [through] = region.holes.as_ref() else {
        panic!("expected the slab through cut");
    };
    assert_eq!(area(through), 16.0);
}

#[test]
fn body_details_infer_filleted_cavity_from_ops_without_source_regions() {
    let part = prepare_ops_body(BodyRole::BottomCase, bottom_case_ops());
    let details = readers::BodyDetails::new(&part);
    let [cavity] = details.regions[0].cavities.as_slice() else {
        panic!("expected the wall-band cavity");
    };
    assert_eq!((cavity.span.low, cavity.span.high), (2.0, 12.0));
    assert_eq!(cavity.corner_radius, Some(1.5));
}

#[test]
fn body_details_infer_bossed_mount_from_ops_without_source_regions() {
    let part = prepare_ops_body(BodyRole::BottomCase, bottom_case_ops());
    let details = readers::BodyDetails::new(&part);
    let [mount] = details.regions[0].mounts.as_slice() else {
        panic!("expected one mount");
    };
    assert_eq!((mount.id, mount.at), ("m", point(10.0, 10.0)));
    let (Some(bore), Some(boss)) = (mount.bore, mount.boss) else {
        panic!("expected a bore and a boss");
    };
    assert_eq!(
        (bore.diameter, bore.span.low, bore.span.high),
        (2.0, 0.0, 6.0)
    );
    assert_eq!(
        (boss.diameter, boss.span.low, boss.span.high),
        (6.0, 2.0, 6.0)
    );
}

#[test]
fn body_details_infer_openings_and_seats_from_ops_without_source_regions() {
    let part = prepare_ops_body(BodyRole::BottomCase, bottom_case_ops());
    let details = readers::BodyDetails::new(&part);
    let [opening] = details.openings.as_slice() else {
        panic!("expected the side opening");
    };
    assert_eq!((opening.opening.z, opening.opening.height), (4.0, 4.0));
    let [seat] = details.features.as_slice() else {
        panic!("expected only the heat-set seat");
    };
    assert_eq!(seat.semantic, Some(FeatureSemantic::HeatSetInsert));
    assert!(matches!(
        &seat.kind,
        readers::OpFeatureKind::RoundSeat {
            diameter,
            z,
            height,
            ..
        } if seat.id == "seat:a" && *diameter == 3.0 && *z == 2.0 && *height == 3.0
    ));
}

#[test]
fn body_details_recover_cavity_corner_radius_from_exact_arcs() {
    for radius in [0.5, 1.5, 4.0] {
        let part = prepare_ops_body(
            BodyRole::BottomCase,
            vec![
                extrude(
                    "shell-stock:0",
                    rect_ring(0.0, 0.0, 40.0, 30.0),
                    vec![],
                    0.0,
                    12.0,
                ),
                BodyOp::SubtractPrism {
                    id: "cavity:0:0".into(),
                    ring: rounded_ring(2.0, 2.0, 38.0, 28.0, radius),
                    z_min: 2.0,
                    z_max: 12.0,
                    semantic: None,
                },
            ],
        );
        let details = readers::BodyDetails::new(&part);
        let corner = details.regions[0].cavities[0].corner_radius;
        assert!(
            corner.is_some_and(|corner| (corner - radius).abs() < 1e-9),
            "{radius}: {corner:?}"
        );
    }
}

#[test]
fn body_details_read_top_case_footprint_from_its_top_slab() {
    let window = rect_ring(10.0, 8.0, 30.0, 22.0);
    let part = prepare_ops_body(
        BodyRole::TopCase,
        vec![
            extrude(
                "lower-bezel:0",
                rect_ring(0.0, 0.0, 40.0, 30.0),
                vec![rounded_ring(2.0, 2.0, 38.0, 28.0, 1.0)],
                0.0,
                8.0,
            ),
            extrude(
                "upper-bezel:0",
                rect_ring(0.0, 0.0, 40.0, 30.0),
                vec![window],
                8.0,
                10.0,
            ),
        ],
    );
    let details = readers::BodyDetails::new(&part);
    let [region] = details.regions.as_slice() else {
        panic!("expected one region from the top slab");
    };
    let [hole] = region.holes.as_ref() else {
        panic!("expected the top window");
    };
    assert_eq!(area(hole), 280.0);
    let [cavity] = region.cavities.as_slice() else {
        panic!("expected the bezel cavity");
    };
    assert_eq!((cavity.span.low, cavity.span.high), (0.0, 8.0));
    assert_eq!(cavity.corner_radius, Some(1.0));
}

#[test]
fn body_details_read_wall_less_plate_mounts_without_source_regions() {
    let part = prepare_ops_body(
        BodyRole::Plate,
        vec![
            extrude("plate:0", rect_ring(0.0, 0.0, 40.0, 30.0), vec![], 0.0, 1.5),
            cylinder("hole:left", point(5.0, 5.0), 1.1, (0.0, 1.5), None),
            cylinder("hole:right", point(35.0, 5.0), 1.1, (0.0, 1.5), None),
        ],
    );
    let details = readers::BodyDetails::new(&part);
    let [region] = details.regions.as_slice() else {
        panic!("expected the plate footprint");
    };
    assert!(region.cavities.is_empty());
    let ids: Vec<_> = region.mounts.iter().map(|mount| mount.id).collect();
    assert_eq!(ids, ["left", "right"]);
}

#[test]
fn body_mount_drills_keep_only_hole_prefixed_bore_cuts() {
    let at = point(4.0, 6.0);
    let cases = [
        (cylinder("hole:a", at, 1.0, (0.0, 2.0), None), Some("a")),
        (
            cylinder(
                "hole:b",
                at,
                1.0,
                (0.0, 2.0),
                Some(FeatureSemantic::AccessHole),
            ),
            Some("b"),
        ),
        (
            cylinder(
                "hole:c",
                at,
                1.0,
                (0.0, 2.0),
                Some(FeatureSemantic::HeatSetInsert),
            ),
            None,
        ),
        (cylinder("seat:d", at, 1.0, (0.0, 2.0), None), None),
        (
            BodyOp::UnionCylinder {
                id: "hole:e".into(),
                at,
                radius: 1.0,
                z_min: 0.0,
                z_max: 2.0,
                semantic: None,
            },
            None,
        ),
    ];
    for (op, expected) in cases {
        let body = CaseBody {
            ops: vec![op],
            ..CaseBody::default()
        };
        let drills = readers::body_mount_drills(&body);
        let expected: Vec<_> = expected
            .map(|id| readers::MountDrill {
                id,
                at,
                diameter: 2.0,
            })
            .into_iter()
            .collect();
        assert_eq!(drills, expected, "{:?}", body.ops[0].id());
    }
}
