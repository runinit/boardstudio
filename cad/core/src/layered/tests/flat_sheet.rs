use super::*;
use crate::layered::build::{is_pure_flat_sheet, preview_flat_sheet_mesh};
use crate::mesh::MeshBuffers;

fn sheet() -> PreparedCaseIR {
    let mut input = plate();
    input.body.ops.truncate(1);
    input
}

fn sheet_with(outer: &[Vec2], holes: &[Vec<Vec2>], z_min: f64, z_max: f64) -> PreparedCaseIR {
    let mut input = sheet();
    input.body.ops = vec![extrude_holed(
        "sheet",
        ExactRing::from_polygon(outer),
        holes
            .iter()
            .map(|hole| ExactRing::from_polygon(hole))
            .collect(),
        z_min,
        z_max,
    )];
    input
}

#[test]
fn fast_preview_eligibility_is_limited_to_one_linear_extrude() {
    for (id, role) in [
        ("plate", BodyRole::Plate),
        ("plate-foam", BodyRole::Foam),
        ("bottom-foam", BodyRole::Foam),
        ("gasket:test:lower", BodyRole::GasketElement),
        ("spacer", BodyRole::Spacer),
    ] {
        let mut input = sheet();
        input.body.id = id.into();
        input.body.role = role;
        assert!(is_pure_flat_sheet(&input), "{id}");
    }

    type IneligibleSheet = (&'static str, fn(&mut PreparedCaseIR));
    let excluded: [IneligibleSheet; 7] = [
        ("empty", |ir| ir.body.ops.clear()),
        ("PCB", |ir| {
            ir.body.pcb_source = Some(CasePcbSource {
                contours: vec![],
                slots: vec![],
                drills: vec![],
            })
        }),
        ("second extrude", |ir| {
            ir.body
                .ops
                .push(extrude("upper", exact_rect(0., 0., 20., 16.), 4., 6.))
        }),
        ("cavity", |ir| {
            ir.body
                .ops
                .push(subtract_prism("cavity", exact_rect(1., 1., 3., 3.), 2., 4.))
        }),
        ("blind seat", |ir| {
            ir.body.ops.push(BodyOp::SubtractCylinder {
                id: "seat".into(),
                at: Vec2 { x: 4., y: 4. },
                radius: 1.,
                z_min: 0.,
                z_max: 2.,
                semantic: Some(FeatureSemantic::HeatSetInsert),
            })
        }),
        ("clip", |ir| {
            ir.body.ops.push(BodyOp::ClipPlane {
                id: "clip".into(),
                origin: Vec3::default(),
                normal: Pose3::IDENTITY.z_axis,
                semantic: None,
            });
        }),
        ("cross bore", |ir| {
            ir.body.ops.push(BodyOp::CrossBore {
                id: "bore".into(),
                origin: Vec3::default(),
                axis: Pose3::IDENTITY.x_axis,
                radius: 1.,
                depth: 2.,
                semantic: None,
            });
        }),
    ];
    for (name, edit) in excluded {
        let mut input = sheet();
        edit(&mut input);
        assert!(!is_pure_flat_sheet(&input), "{name}");
    }

    for arc_in_hole in [false, true] {
        let mut input = sheet_with(
            &rectangle(0., 0., 20., 16.),
            &[rectangle(2., 2., 2., 2.)],
            0.,
            4.,
        );
        let BodyOp::Extrude { outer, holes, .. } = &mut input.body.ops[0] else {
            unreachable!()
        };
        let ring = if arc_in_hole { &mut holes[0] } else { outer };
        let RingSegment::Line { end } = ring.segments[0] else {
            unreachable!()
        };
        ring.segments[0] = RingSegment::Arc {
            end,
            center: Vec2::default(),
            ccw: true,
        };
        assert!(!is_pure_flat_sheet(&input), "arc in hole: {arc_in_hole}");
    }
}

#[test]
fn fast_preview_matches_exact_sheet_bounds_volume_and_cap_planes() {
    let mut outer = rectangle(0., 0., 20., 16.);
    outer.reverse();
    let holes = [rectangle(2., 2., 3., 2.), rectangle(9., 3., 2., 4.)];
    let plate = sheet_with(&outer, &holes, 0., 4.);
    let mut pad = sheet_with(&outer, &holes, 0.5, 2.);
    pad.body.id = "gasket:test:upper".into();
    pad.body.role = BodyRole::GasketElement;
    // Tilt 30 degrees about X and translate to exercise placement of caps and walls.
    let (sin, cos) = (std::f64::consts::PI / 6.).sin_cos();
    pad.body.pose = Pose3 {
        origin: Vec3 {
            x: 3.,
            y: 4.,
            z: -2.,
        },
        y_axis: Vec3 {
            x: 0.,
            y: cos,
            z: sin,
        },
        z_axis: Vec3 {
            x: 0.,
            y: -sin,
            z: cos,
        },
        ..Pose3::IDENTITY
    };
    let tolerance = 1e-4;
    for (input, levels) in [(plate, [0., 4.]), (pad, [0.5, 2.])] {
        let fast = preview_flat_sheet_mesh(&input).unwrap().unwrap();
        assert_eq!(
            crate::layered::preview::build(&input).unwrap(),
            Some(fast.clone())
        );
        let exact =
            crate::profile::mesh_profile(&crate::layered::build_layered_case(&input).unwrap())
                .unwrap();
        let triangles = |mesh: &MeshBuffers| {
            mesh.positions
                .as_chunks::<9>()
                .0
                .iter()
                .map(|coords| {
                    let [a, b, c] = *coords.as_chunks::<3>().0 else {
                        unreachable!()
                    };
                    [a, b, c].map(|p| Point3::from(p.map(f64::from)))
                })
                .collect::<Vec<_>>()
        };
        let fast_triangles = triangles(&fast);
        let exact_triangles = triangles(&exact);
        assert!(crate::profile::closed_oriented_shell_triangles(
            &fast_triangles
        ));
        let bounds = |triangles: &[[Point3; 3]]| point_bounds(triangles.iter().flatten().copied());
        for (a, b) in bounds(&fast_triangles)
            .into_iter()
            .flatten()
            .zip(bounds(&exact_triangles).into_iter().flatten())
        {
            assert!((a - b).abs() < tolerance);
        }
        let volume =
            |tris: &[[Point3; 3]]| crate::profile::shell_signed_volume(tris.iter().copied());
        assert!((volume(&fast_triangles) - volume(&exact_triangles)).abs() < tolerance);
        assert!((volume(&fast_triangles) - 306. * (levels[1] - levels[0])).abs() < tolerance);

        let Vec3 { x, y, z } = input.body.pose.z_axis;
        let axis = Vector3::new(x, y, z);
        let Vec3 { x, y, z } = input.body.pose.origin;
        let origin = Point3::new(x, y, z);
        for triangles in [&fast_triangles, &exact_triangles] {
            let mut cap_counts = [0, 0];
            for &[a, b, c] in triangles {
                let normal = (b - a).cross(c - a).normalize();
                if normal.dot(axis).abs() > 0.99 {
                    let cap = usize::from(normal.dot(axis) > 0.);
                    for p in [a, b, c] {
                        assert!(((p - origin).dot(axis) - levels[cap]).abs() < tolerance);
                    }
                    cap_counts[cap] += 1;
                }
            }
            assert!(cap_counts.into_iter().all(|count| count > 0));
        }
    }
}
