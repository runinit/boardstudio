use super::*;
use crate::model::{CaseBody, Gasket, Mount, MountKind};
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

fn input(kind: CaseKind, contours: Vec<Contour>) -> CaseIR {
    CaseIR {
        revision: 7,
        body: CaseBody {
            features: None,
            openings: None,
            id: "case-a".into(),
            name: "Case A".into(),
            board_id: "board-a".into(),
            kind,
            thickness: 2.0,
            clearance: 0.0,
            material_id: None,
            z: None,
            wall_height: Some(10.0),
            wall_thickness: Some(2.0),
            mounts: None,
            cavity_corner_radius: None,
            pcb_source: None,
            gasket: None,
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
fn zero_clearance_preserves_rectangle_geometry_and_reversed_winding() {
    let mut body = input(
        CaseKind::Plate,
        vec![rectangle(0.0, 0.0, 30.0, 20.0, false)],
    );
    body.contours[0].points.reverse();
    let prepared = prepare(&assembly(body)).unwrap();
    assert_eq!(prepared.bodies[0].regions.len(), 1);
    let outer = &prepared.bodies[0].regions[0].outer;
    assert_eq!(outer.len(), 4);
    assert!((area(outer) - 600.0).abs() < 0.01);

    let fractional = input(
        CaseKind::Plate,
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
        CaseKind::Plate,
        vec![rectangle(999_999.0, 999_999.0, 0.001, 0.001, false)],
    );
    let result = prepare(&assembly(body)).unwrap();
    let outer = &result.bodies[0].regions[0].outer;
    assert_eq!(outer.len(), 4);
    assert!(signed_area_float(outer) > 0.0);
    assert!((signed_area_float(outer) / 2.0 - 1.0e-6).abs() < 1.0e-12);
}

#[test]
fn clearance_offsets_concave_and_sharp_contours_with_bounded_miters() {
    let mut body = input(
        CaseKind::Plate,
        vec![Contour {
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 20.0, y: 0.0 },
                Vec2 { x: 20.0, y: 20.0 },
                Vec2 { x: 10.1, y: 1.0 },
                Vec2 { x: 0.0, y: 20.0 },
            ],
            hole: false,
        }],
    );
    body.body.clearance = 1.0;
    let region = &prepare(&assembly(body)).unwrap().bodies[0].regions[0];
    assert!(area(&region.outer) > 210.0);
    assert!(
        region
            .outer
            .iter()
            .all(|point| point.x.abs() < 30.0 && point.y.abs() < 30.0)
    );
}

#[test]
fn holes_and_nested_islands_are_grouped_by_native_shape_output() {
    let mut body = input(
        CaseKind::Plate,
        vec![
            rectangle(0.0, 0.0, 40.0, 40.0, false),
            rectangle(10.0, 10.0, 20.0, 20.0, true),
            rectangle(15.0, 15.0, 10.0, 10.0, false),
        ],
    );
    body.body.clearance = 0.2;
    let prepared = prepare(&assembly(body)).unwrap();
    assert_eq!(prepared.bodies[0].regions.len(), 2);
    let mut regions = prepared.bodies[0].regions.iter().collect::<Vec<_>>();
    regions.sort_by(|a, b| area(&b.outer).total_cmp(&area(&a.outer)));
    assert_eq!(regions[0].holes.len(), 1);
    assert!((area(&regions[0].outer) - 40.4 * 40.4).abs() < 0.1);
    assert!((area(&regions[0].holes[0]) - 19.6 * 19.6).abs() < 0.1);
    assert!(regions[1].holes.is_empty());
    assert!((area(&regions[1].outer) - 10.4 * 10.4).abs() < 0.1);
}

#[test]
fn disjoint_outers_and_collapsing_cavities_are_reported_as_regions() {
    let mut body = input(
        CaseKind::Tray,
        vec![
            rectangle(0.0, 0.0, 8.0, 8.0, false),
            rectangle(20.0, 0.0, 8.0, 8.0, false),
        ],
    );
    body.body.clearance = 0.1;
    body.body.wall_thickness = Some(5.0);
    let prepared = prepare(&assembly(body)).unwrap();
    assert_eq!(prepared.bodies[0].regions.len(), 2);
    assert!(
        prepared.bodies[0]
            .regions
            .iter()
            .all(|region| region.cavities.is_empty())
    );
}

#[test]
fn inward_offset_splits_a_narrow_neck_into_two_cavities() {
    let mut body = input(
        CaseKind::Tray,
        vec![Contour {
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 10.0, y: 0.0 },
                Vec2 { x: 10.0, y: 4.0 },
                Vec2 { x: 20.0, y: 4.0 },
                Vec2 { x: 20.0, y: 0.0 },
                Vec2 { x: 30.0, y: 0.0 },
                Vec2 { x: 30.0, y: 10.0 },
                Vec2 { x: 20.0, y: 10.0 },
                Vec2 { x: 20.0, y: 6.0 },
                Vec2 { x: 10.0, y: 6.0 },
                Vec2 { x: 10.0, y: 10.0 },
                Vec2 { x: 0.0, y: 10.0 },
            ],
            hole: false,
        }],
    );
    body.body.wall_thickness = Some(1.1);
    let prepared = prepare(&assembly(body)).unwrap();
    assert_eq!(prepared.bodies[0].regions.len(), 1);
    assert_eq!(prepared.bodies[0].regions[0].cavities.len(), 2);
}

#[test]
fn gasket_ring_bounds_match_inset_and_width() {
    let mut body = input(CaseKind::Tray, vec![rectangle(0.0, 0.0, 40.0, 30.0, false)]);
    body.body.gasket = Some(Gasket {
        inset: 0.2,
        width: 0.4,
        depth: 1.0,
    });
    let prepared = prepare(&assembly(body)).unwrap();
    let gasket = &prepared.bodies[0].regions[0].gaskets[0];
    assert!((area(&gasket.outer) - 39.6 * 29.6).abs() < 0.1);
    assert_eq!(gasket.holes.len(), 1);
    assert!((area(&gasket.holes[0]) - 38.8 * 28.8).abs() < 0.1);
}

#[test]
fn rounds_tray_corners_and_wide_grooves_within_their_profiles() {
    let mut body = input(CaseKind::Tray, vec![rectangle(0.0, 0.0, 40.0, 30.0, false)]);
    body.body.wall_thickness = Some(6.0);
    body.body.gasket = Some(Gasket {
        inset: 0.5,
        width: 4.0,
        depth: 1.0,
    });
    let sharp = prepare_body(&body).unwrap();
    body.body.cavity_corner_radius = Some(1.5);
    let rounded = prepare_body(&body).unwrap();
    let region = &rounded.regions[0];
    let cavity = &region.cavities[0];
    assert_eq!(region.outer, sharp.regions[0].outer);
    normalize_case_profile_region(&polygon_path(&region.outer), &[polygon_path(cavity)]).unwrap();
    let corner = 7.5;
    let mut chords = 0;
    for (a, b) in cavity.iter().zip(cavity.iter().cycle().skip(1)) {
        if [a, b]
            .iter()
            .all(|p| p.x <= corner + 1e-9 && p.y <= corner + 1e-9)
        {
            let midpoint_x = (a.x + b.x) / 2.0;
            let midpoint_y = (a.y + b.y) / 2.0;
            let sagitta = 1.5 - (midpoint_x - corner).hypot(midpoint_y - corner);
            assert!((0.0..=0.005).contains(&sagitta), "{sagitta}");
            chords += 1;
        }
    }
    assert!(chords > 1);
    let gasket = &region.gaskets[0];
    normalize_case_profile_region(
        &polygon_path(&gasket.outer),
        &[polygon_path(&gasket.holes[0])],
    )
    .unwrap();
    let corner_area = 1.5_f64.powi(2) * (1.0 - PI / 4.0);
    let sharp_region = &sharp.regions[0];
    let sharp_gasket = &sharp_region.gaskets[0];
    let bits = |ring: &[Vec2]| {
        ring.iter()
            .map(|point| [point.x.to_bits(), point.y.to_bits()])
            .collect::<Vec<_>>()
    };
    for (outer, holes, round_exterior, expected_outer, expected_holes) in [
        (
            &sharp_region.outer,
            &sharp_region.cavities,
            false,
            &region.outer,
            &region.cavities,
        ),
        (
            &sharp_gasket.outer,
            &sharp_gasket.holes,
            true,
            &gasket.outer,
            &gasket.holes,
        ),
    ] {
        let ((sampled_outer, sampled_holes), (exact_outer, exact_holes)) =
            fillet_profile_with_arcs(outer, holes, &sharp_region.outer, 1.5, round_exterior)
                .unwrap();
        assert_eq!(bits(&sampled_outer), bits(expected_outer));
        assert_eq!(
            sampled_holes
                .iter()
                .map(|ring| bits(ring))
                .collect::<Vec<_>>(),
            expected_holes
                .iter()
                .map(|ring| bits(ring))
                .collect::<Vec<_>>()
        );
        let arc_count = |ring: &ExactRing| {
            ring.validate().unwrap();
            ring.segments
                .iter()
                .filter(|segment| matches!(segment, RingSegment::Arc { .. }))
                .count()
        };
        assert_eq!(arc_count(&exact_outer), if round_exterior { 4 } else { 0 });
        assert_eq!(arc_count(&exact_holes[0]), 4);
    }
    for (rounded, sharp) in [
        (cavity, &sharp_region.cavities[0]),
        (&gasket.outer, &sharp_gasket.outer),
        (&gasket.holes[0], &sharp_gasket.holes[0]),
    ] {
        assert!(rounded.len() > sharp.len());
        assert!((area(sharp) - area(rounded) - 4.0 * corner_area).abs() < 0.04);
    }
    // The groove stays sharp when its width is at most twice the radius.
    body.body.gasket.as_mut().unwrap().width = 3.0;
    let narrow = prepare_body(&body).unwrap();
    assert_eq!(narrow.regions[0].gaskets[0].outer.len(), 4);
    assert_eq!(narrow.regions[0].gaskets[0].holes[0].len(), 4);
}

#[test]
fn rejects_nonpositive_or_nonfinite_cavity_radius() {
    let mut body = input(CaseKind::Tray, vec![rectangle(0.0, 0.0, 40.0, 30.0, false)]);
    for radius in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        body.body.cavity_corner_radius = Some(radius);
        assert!(
            validate_features_and_openings(&body.body).is_err(),
            "{radius}"
        );
    }
}

#[test]
fn near_straight_vertices_use_the_configured_bevel_cutoff() {
    let mut body = input(
        CaseKind::Plate,
        vec![Contour {
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 10.0, y: 0.0 },
                Vec2 { x: 20.0, y: 0.001 },
                Vec2 { x: 20.0, y: 10.0 },
                Vec2 { x: 0.0, y: 10.0 },
            ],
            hole: false,
        }],
    );
    body.body.clearance = 0.2;
    let prepared = prepare(&assembly(body)).unwrap();
    assert_eq!(prepared.bodies[0].regions.len(), 1);
    assert!(
        prepared.bodies[0].regions[0]
            .outer
            .iter()
            .all(|point| point.x.abs() < 21.0)
    );
}

#[test]
fn gasket_grooves_are_nested() {
    let mut body = input(CaseKind::Tray, vec![rectangle(0.0, 0.0, 40.0, 30.0, false)]);
    body.body.gasket = Some(Gasket {
        inset: 0.2,
        width: 0.4,
        depth: 1.0,
    });
    let prepared = prepare(&assembly(body)).unwrap();
    let region = &prepared.bodies[0].regions[0];
    assert_eq!(region.gaskets.len(), 1);
    assert_eq!(region.gaskets[0].holes.len(), 1);
}

#[test]
fn mounts_are_claimed_across_regions_and_unclaimed_authored_mounts_are_rejected() {
    let mut body = input(
        CaseKind::Plate,
        vec![
            rectangle(0., 0., 20., 20., false),
            rectangle(30., 0., 20., 20., false),
        ],
    );
    let hole = |id: &str, x| Mount {
        id: id.into(),
        at: Vec2 { x, y: 5. },
        kind: MountKind::Hole,
        hole_diameter: 2.,
        boss_diameter: None,
        height: None,
    };
    let left = hole("left", 5.);
    let right = hole("right", 35.);
    body.body.mounts = Some(vec![left.clone(), right.clone()]);
    let prepared = prepare_body(&body).unwrap();
    assert_eq!(prepared.regions[0].mounts, std::slice::from_ref(&left));
    assert_eq!(prepared.regions[1].mounts, std::slice::from_ref(&right));

    body.body
        .mounts
        .as_mut()
        .unwrap()
        .push(hole("off-body", 25.));
    let error = prepare_body(&body).unwrap_err();
    for fragment in ["case-a", "off-body", "outside the case exterior"] {
        assert!(error.contains(fragment), "{error}");
    }

    body.body.pcb_source = Some(crate::model::CasePcbSource {
        contours: vec![],
        slots: vec![],
    });
    let imported = prepare_body(&body).unwrap();
    assert_eq!(imported.regions[0].mounts, [left]);
    assert_eq!(imported.regions[1].mounts, [right]);
    assert_eq!(imported.body.mounts, body.body.mounts);
}

#[test]
fn rejects_invalid_profile_topologies_at_zero_clearance() {
    let exterior = rectangle(0.0, 0.0, 20.0, 20.0, false);
    let hole = rectangle(3.0, 3.0, 6.0, 6.0, true);
    let crossed = Contour {
        points: [[0., 0.], [8., 8.], [0., 8.], [6., 0.]]
            .map(|[x, y]| Vec2 { x, y })
            .to_vec(),
        hole: false,
    };
    for (label, contours) in [
        ("crossed exterior", vec![crossed]),
        (
            "partially outside hole",
            vec![exterior.clone(), rectangle(18., 4., 3., 6., true)],
        ),
        (
            "touching hole",
            vec![exterior.clone(), rectangle(0., 4., 3., 6., true)],
        ),
        (
            "overlapping holes",
            vec![
                exterior.clone(),
                hole.clone(),
                rectangle(6., 6., 5., 5., true),
            ],
        ),
        (
            "nested holes",
            vec![exterior, hole, rectangle(4., 4., 1., 1., true)],
        ),
    ] {
        let error = prepare(&assembly(input(CaseKind::Plate, contours))).unwrap_err();
        assert!(error.contains("case-a"), "{label}: {error}");
    }
}

#[test]
fn rejects_crossed_openings_and_mounts_inside_holes_while_keeping_edge_merges() {
    let mut body = input(
        CaseKind::Plate,
        vec![
            rectangle(0., 0., 20., 20., false),
            rectangle(8., 8., 4., 4., true),
        ],
    );
    body.body.mounts = Some(
        [("solid", 4., 4.), ("edge-merge", 7.5, 9.)]
            .map(|(id, x, y)| Mount {
                id: id.into(),
                at: Vec2 { x, y },
                kind: MountKind::Boss,
                hole_diameter: 2.,
                boss_diameter: Some(4.),
                height: Some(3.),
            })
            .to_vec(),
    );
    let prepared = prepare(&assembly(body.clone())).unwrap();
    let mounts = &prepared.bodies[0].regions[0].mounts;
    assert_eq!(mounts.len(), 2);

    body.body.mounts.as_mut().unwrap().push(Mount {
        id: "hole".into(),
        at: Vec2 { x: 9., y: 9. },
        kind: MountKind::Hole,
        hole_diameter: 2.,
        boss_diameter: None,
        height: None,
    });
    assert!(
        prepare(&assembly(body.clone()))
            .unwrap_err()
            .contains("hole")
    );

    body.body.mounts.as_mut().unwrap().pop();
    body.body.openings = Some(vec![crate::model::CaseOpening {
        points: [[0., 0.], [8., 8.], [0., 8.], [6., 0.]]
            .map(|[x, y]| Vec2 { x, y })
            .to_vec(),
        z: -1.,
        height: 2.,
    }]);
    assert!(prepare(&assembly(body)).unwrap_err().contains("opening"));
}

#[test]
fn outer_offset_matches_prepare_clearance_path_without_dummy_ir() {
    let outer = rectangle(0.0, 0.0, 30.0, 20.0, false);
    let offset = offset_outer_contours(std::slice::from_ref(&outer), 1.0, "body").unwrap();
    assert_eq!(offset.len(), 1);
    assert!(!offset[0].hole);
    assert_eq!(offset[0].points.len(), 4);
    // Zero amount cleans/groups like `prepare`; an already-clean ring
    // round-trips unchanged, and negative amounts are rejected.
    let same = offset_outer_contours(std::slice::from_ref(&outer), 0.0, "body").unwrap();
    assert_eq!(same, vec![outer.clone()]);
    assert!(
        offset_outer_contours(std::slice::from_ref(&outer), -1.0, "body")
            .unwrap_err()
            .contains("clearance must be non-negative")
    );
    // The direct path agrees with the prepared clearance region outer.
    let mut body = input(CaseKind::Plate, vec![outer]);
    body.body.clearance = 1.0;
    let prepared = prepare(&assembly(body)).unwrap();
    assert_eq!(offset[0].points, prepared.bodies[0].regions[0].outer);
    assert!(offset_outer_contours(&[], 1.0, "body").is_err());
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
        CaseKind::Plate,
        vec![rectangle(0.0, 0.0, 10.0, 10.0, false)],
    ));
    stale.bodies[0].revision += 1;
    assert!(prepare(&stale).unwrap_err().contains("stale revision"));
    let mut invalid = input(
        CaseKind::Plate,
        vec![rectangle(0.0, 0.0, 10.0, 10.0, false)],
    );
    invalid.body.thickness = f64::NAN;
    assert!(
        prepare(&assembly(invalid))
            .unwrap_err()
            .contains("thickness")
    );
    let mut out_of_range = input(
        CaseKind::Plate,
        vec![rectangle(2_000_000.0, 0.0, 10.0, 10.0, false)],
    );
    out_of_range.body.clearance = 0.0;
    assert!(
        prepare(&assembly(out_of_range))
            .unwrap_err()
            .contains("out-of-range")
    );
    let mut huge_wall = input(
        CaseKind::Tray,
        vec![rectangle(0.0, 0.0, 100.0, 100.0, false)],
    );
    huge_wall.body.wall_thickness = Some(1.0e300);
    assert!(
        prepare(&assembly(huge_wall))
            .unwrap_err()
            .contains("derived offset exceeds")
    );
}

#[test]
fn tray_details_distinguish_cavities_and_mount_bosses_from_other_ops() {
    let outer = rectangle(0.0, 0.0, 30.0, 20.0, false);
    let through = rectangle(5.0, 5.0, 4.0, 4.0, true);
    let cavity = rectangle(2.0, 2.0, 26.0, 16.0, true);
    let mut tray = input(CaseKind::Tray, vec![outer.clone()]);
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
            kind: CaseKind::Tray,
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

    // Non-empty contours with ops still prepares regions.
    let mut with_contours = input(
        CaseKind::Plate,
        vec![rectangle(0.0, 0.0, 20.0, 16.0, false)],
    );
    with_contours.body.ops = valid_ops.clone();
    let prepared_regions = prepare(&assembly(with_contours)).unwrap();
    assert_eq!(prepared_regions.bodies[0].regions.len(), 1);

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
    let prepared = prepare(&assembly(input(CaseKind::Plate, expanded))).unwrap();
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
    let mut lonely = input(CaseKind::Tray, vec![outer.clone()]);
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
    let mut trailing = input(CaseKind::Tray, vec![outer.clone()]);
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
    let mut valid = input(CaseKind::Tray, vec![outer.clone()]);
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
    let mut tray = input(CaseKind::Tray, vec![outer.clone()]);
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
