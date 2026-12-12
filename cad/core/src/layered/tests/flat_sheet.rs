use super::*;
use crate::layered::build::{is_pure_flat_sheet, preview_flat_sheet_mesh};
use crate::mesh::MeshBuffers;

fn sheet() -> PreparedCaseIR {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input
}

fn lower(input: &mut PreparedCaseIR) {
    let region = input.regions.remove(0);
    input.body.ops = vec![BodyOp::Extrude {
        id: "sheet".into(),
        outer: ExactRing::from_polygon(&region.outer),
        holes: region
            .holes
            .iter()
            .map(|hole| ExactRing::from_polygon(hole))
            .collect(),
        z_min: 0.5,
        z_max: 2.,
        semantic: None,
    }];
}

#[test]
fn fast_preview_eligibility_is_limited_to_unfeatured_linear_plates() {
    for (id, role) in [
        ("plate", BodyRole::Plate),
        ("plate-foam", BodyRole::Foam),
        ("bottom-foam", BodyRole::Foam),
        ("gasket:test:lower", BodyRole::GasketElement),
        ("spacer", BodyRole::Spacer),
    ] {
        let mut input = sheet();
        input.body.id = id.into();
        input.body.role = Some(role);
        input.body.features = Some(vec![]);
        input.body.openings = Some(vec![]);
        input.body.mounts = Some(vec![]);
        assert!(is_pure_flat_sheet(&input), "{id}");
        lower(&mut input);
        assert!(is_pure_flat_sheet(&input), "lowered {id}");
    }

    type IneligibleSheet = (&'static str, fn(&mut PreparedCaseIR));
    let excluded: [IneligibleSheet; 13] = [
        ("tray", |ir| ir.body.kind = CaseKind::Tray),
        ("lid", |ir| ir.body.kind = CaseKind::Lid),
        ("empty", |ir| ir.regions.clear()),
        ("PCB", |ir| {
            ir.body.pcb_source = Some(CasePcbSource {
                contours: vec![],
                slots: vec![],
                drills: vec![],
            })
        }),
        ("gasket dimensions", |ir| {
            ir.body.gasket = Some(Gasket {
                inset: 1.,
                width: 1.,
                depth: 1.,
            })
        }),
        ("gasket region", |ir| {
            ir.regions[0].gaskets.push(PreparedGasketRegion {
                outer: rectangle(1., 1., 2., 2.),
                holes: vec![],
            })
        }),
        ("cavity", |ir| {
            ir.regions[0].cavities.push(rectangle(1., 1., 2., 2.))
        }),
        ("region mount", |ir| {
            ir.regions[0].mounts.push(hole_mount("hole", 4., 4., 2.))
        }),
        ("body mount", |ir| {
            ir.body.mounts = Some(vec![hole_mount("hole", 4., 4., 2.)])
        }),
        ("blind seat", |ir| {
            ir.body.features = Some(vec![round_seat("seat", 4., 4., 0., 2., 2.)]);
            ir.body
                .feature_semantics
                .insert("seat".into(), FeatureSemantic::HeatSetInsert);
        }),
        ("opening", |ir| {
            ir.body.openings = Some(vec![CaseOpening {
                points: rectangle(1., 1., 2., 2.),
                z: 0.,
                height: 2.,
            }])
        }),
        ("clip", |ir| {
            lower(ir);
            ir.body.ops.push(BodyOp::ClipPlane {
                id: "clip".into(),
                origin: Vec3::default(),
                normal: Pose3::IDENTITY.z_axis,
                semantic: None,
            });
        }),
        ("cross bore", |ir| {
            lower(ir);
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
        let mut input = sheet();
        input.regions[0].holes.push(rectangle(2., 2., 2., 2.));
        lower(&mut input);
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
    let mut plate = sheet();
    plate.regions[0].holes = vec![rectangle(2., 2., 3., 2.), rectangle(9., 3., 2., 4.)];
    plate.regions[0].outer.reverse();
    let mut pad = plate.clone();
    pad.body.id = "gasket:test:upper".into();
    pad.body.role = Some(BodyRole::GasketElement);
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
    lower(&mut pad);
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
