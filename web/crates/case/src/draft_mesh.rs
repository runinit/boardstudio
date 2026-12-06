//! Draft-mesh builders for the pre-exact Case scene and live drag proxies.
mod edges;
mod prism;
mod proxy;
mod triangulate;

pub(crate) use edges::merge_draft_meshes;
use edges::{CapDiagonal, EdgeEndpoints, EdgeKey};
#[cfg(test)]
pub(crate) use edges::{analytic_edge_set, triangle_feature_edge_set};
pub(crate) use prism::{extruded_polygon_mesh, hollow_rim_mesh, sloped_prism_mesh};
#[cfg(test)]
use proxy::BOSS_PROXY_SEGMENTS;
pub(crate) use proxy::{boss_cylinder_proxy, oriented_box_proxy};
pub(crate) use triangulate::is_strict_inset;
#[cfg(test)]
use triangulate::{triangulate_simple_polygon, turn};

/// Append one flat-shaded triangle; degenerate (zero-area) triangles are skipped.
fn push_triangle(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
) {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let normal = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
    if !length.is_finite() || length <= 1e-12 {
        return;
    }
    let normal = [normal[0] / length, normal[1] / length, normal[2] / length];
    for point in [a, b, c] {
        positions.extend_from_slice(&point);
        normals.extend_from_slice(&normal);
    }
}

fn push_quad(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    d: [f32; 3],
) {
    push_triangle(positions, normals, a, b, c);
    push_triangle(positions, normals, a, c, d);
}

/// Tessellated draft prism with analytic feature edges.
///
/// `edges` holds the quantized undirected feature-edge entries that
/// triangle-based feature extraction would report for `positions`, derived
/// analytically from the wall rings and cap triangulation in `O(vertices)`
/// average time instead of `O(triangles)` hash grouping. `cap_diagonals`
/// carries the interior cap edges (dropped within one prism) so stacked prisms
/// can keep the ones that coincide with an opposite-winding cap (see below).
pub(crate) struct DraftMesh {
    pub(crate) positions: Vec<f32>,
    pub(crate) normals: Vec<f32>,
    pub(crate) edges: Vec<(EdgeKey, EdgeEndpoints)>,
    pub(crate) cap_diagonals: Vec<CapDiagonal>,
    /// Wall top/bottom edges that are NOT cap-triangulation outline edges
    /// (sub-segments spanning cleaned collinear middles). Alone they are
    /// wall-only boundaries, but a stacked prism carrying the same directed
    /// edge makes a coplanar same-winding pair that extraction drops, so the
    /// body merge decides them (see `merge_draft_meshes`).
    pub(crate) wall_only: Vec<([f32; 3], [f32; 3])>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::{Pose3, Vec2, Vec3};
    use boardstudio_web_host::renderer_host::SceneMeshEntry;

    fn points(coords: &[[f64; 2]]) -> Vec<Vec2> {
        coords.iter().map(|&[x, y]| Vec2 { x, y }).collect()
    }

    /// Merged analytic edges must equal triangle extraction exactly
    /// (quantized undirected set), with matching alignment and finiteness.
    /// Single prisms merge exactly like production bodies, so wall-only
    /// sub-segments and cap diagonals take the same path.
    fn assert_edges_match(mesh: DraftMesh) {
        let (positions, _, edge_starts, edge_ends) = merge_draft_meshes(vec![mesh]);
        assert_eq!(edge_starts.len(), edge_ends.len());
        assert!(edge_starts.len().is_multiple_of(3));
        assert!(edge_starts.iter().chain(&edge_ends).all(|v| v.is_finite()));
        assert_eq!(
            analytic_edge_set(&edge_starts, &edge_ends),
            triangle_feature_edge_set(&positions),
        );
    }

    /// Poses under test: identity, translation, and a rotated frame.
    fn test_poses() -> Vec<Option<Pose3>> {
        let (sin, cos) = 30f64.to_radians().sin_cos();
        vec![
            None,
            Some(Pose3::translation(2., -3., 5.)),
            Some(Pose3 {
                origin: Vec3 {
                    x: 10.,
                    y: -5.,
                    z: 3.,
                },
                x_axis: Vec3 {
                    x: cos,
                    y: sin,
                    z: 0.,
                },
                y_axis: Vec3 {
                    x: -sin,
                    y: cos,
                    z: 0.,
                },
                z_axis: Vec3 {
                    x: 0.,
                    y: 0.,
                    z: 1.,
                },
            }),
        ]
    }

    #[test]
    fn triangulates_simple_rings_in_either_winding() {
        let square = [[0., 0.], [4., 0.], [4., 4.], [0., 4.]];
        let l = [[0., 0.], [4., 0.], [4., 1.], [1., 1.], [1., 4.], [0., 4.]];
        let thumb = [[0., 1.], [2., 1.], [2., 0.], [4., 0.], [4., 4.], [0., 4.]];
        let c = [
            [0., 0.],
            [4., 0.],
            [4., 1.],
            [1., 1.],
            [1., 3.],
            [4., 3.],
            [4., 4.],
            [0., 4.],
        ];
        let star = [
            [0., -4.],
            [1., -1.],
            [4., 0.],
            [1., 1.],
            [0., 4.],
            [-1., 1.],
            [-4., 0.],
            [-1., -1.],
        ];
        let collinear = [
            [0., 0.],
            [1e-9, 0.],
            [2., 0.],
            [4., 0.],
            [4., 4.],
            [0., 4.],
            [0., 0.],
        ];
        let line = [[0., 0.], [1., 1.], [2., 2.]];
        for (coords, expected_area) in [
            (square.as_slice(), 16.),
            (l.as_slice(), 7.),
            (c.as_slice(), 10.),
            (star.as_slice(), 16.),
            (thumb.as_slice(), 14.),
            (collinear.as_slice(), 16.),
            (line.as_slice(), 0.),
        ] {
            let mut ring = points(coords);
            for _ in 0..2 {
                let triangles = triangulate_simple_polygon(&ring);
                let area = triangles
                    .iter()
                    .map(|triangle| {
                        let [a, b, c] = triangle.map(|i| ring[i]);
                        let center = Vec2 {
                            x: (a.x + b.x + c.x) / 3.,
                            y: (a.y + b.y + c.y) / 3.,
                        };
                        assert!(boardstudio_model::model::polygon_contains(&ring, center));
                        let area = turn(a, b, c) / 2.;
                        assert!(area > 0.);
                        area
                    })
                    .sum::<f64>();
                assert_eq!(area, expected_area);
                ring.reverse();
            }
        }
        let bow_tie = points(&[[0., 0.], [4., 4.], [4., 0.], [0., 4.]]);
        assert!(triangulate_simple_polygon(&bow_tie).is_empty());
        let mesh = extruded_polygon_mesh(&bow_tie, 0., 1., None).unwrap();
        assert_eq!(
            mesh.positions.len(),
            12 * 9,
            "degenerate stock uses its XY bounds"
        );
        assert!(extruded_polygon_mesh(&points(&[[0., 0.], [2., 0.]]), 0., 1., None).is_none());
    }

    #[test]
    fn triangulates_a_dense_rounded_concave_ring_with_its_original_area() {
        let ring: Vec<_> = (0..512)
            .map(|i| {
                let angle = std::f64::consts::TAU * f64::from(i) / 512.;
                let (sin, cos) = angle.sin_cos();
                let radius = 30. + 5. * (6. * angle).cos();
                Vec2 {
                    x: radius * cos,
                    y: radius * sin,
                }
            })
            .collect();
        let triangles = triangulate_simple_polygon(&ring);
        assert_eq!(triangles.len(), ring.len() - 2);
        let area = triangles
            .into_iter()
            .map(|indices| {
                let [a, b, c] = indices.map(|i| ring[i]);
                let area = turn(a, b, c) / 2.;
                assert!(area > 0.);
                area
            })
            .sum::<f64>();
        let expected = boardstudio_model::model::polygon_signed_area(&ring);
        assert!((area - expected).abs() < expected * 1e-12);
    }

    #[test]
    fn wedge_faces_match_the_typing_plane_and_point_outward() {
        let mut ring = points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]);
        let origin = Vec3 {
            x: 0.,
            y: 0.,
            z: 2.,
        };
        for (degrees, pose) in [
            (0_f64, None),
            (7., Some(Pose3::translation(2., 3., 5.))),
            (15., None),
        ] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let normal = Vec3 {
                x: 0.,
                y: -sin,
                z: -cos,
            };
            let mesh = sloped_prism_mesh(&ring, 5., (origin, normal), pose).unwrap();
            assert_eq!(mesh.positions.len(), 12 * 9);
            let shift = pose.unwrap_or_default().origin;
            for (point, faced) in mesh
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .zip(mesh.normals.as_chunks::<3>().0)
            {
                let [x, y, z] = [
                    f64::from(point[0]) - shift.x,
                    f64::from(point[1]) - shift.y,
                    f64::from(point[2]) - shift.z,
                ];
                assert!(point.iter().chain(faced).all(|v| v.is_finite()));
                assert!((faced.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-6);
                if faced[2] < 0. {
                    assert!((z - (2. - y * degrees.to_radians().tan())).abs() < 1e-6);
                    assert!((f64::from(faced[1]) + sin).abs() < 1e-6);
                    assert!((f64::from(faced[2]) + cos).abs() < 1e-6);
                } else if faced[2] > 0. {
                    assert_eq!(z, 5.);
                } else {
                    assert!(f64::from(faced[0]) * (x - 2.) + f64::from(faced[1]) * (y - 2.) > 0.);
                }
            }
            ring.reverse();
        }
        assert!(
            sloped_prism_mesh(
                &ring,
                5.,
                (
                    origin,
                    Vec3 {
                        x: 1.,
                        y: 0.,
                        z: 0.
                    }
                ),
                None
            )
            .is_none()
        );
    }

    #[test]
    fn rim_caps_leave_the_cavity_open_and_wall_normals_face_it() {
        let outer = points(&[[0., 0.], [5., 0.], [5., 5.], [0., 5.]]);
        let inner = points(&[[1., 1.], [4., 1.], [2., 4.]]);
        let mesh = hollow_rim_mesh(&outer, &inner, 0., 2., None).unwrap();
        let mut top_area = 0.;
        let mut cavity_faces = 0;
        for (triangle, normals) in mesh
            .positions
            .as_chunks::<9>()
            .0
            .iter()
            .zip(mesh.normals.as_chunks::<9>().0)
        {
            if normals[2] > 0. {
                let [a, b, c] = [0, 3, 6].map(|i| Vec2 {
                    x: f64::from(triangle[i]),
                    y: f64::from(triangle[i + 1]),
                });
                top_area += turn(a, b, c) / 2.;
                let center = Vec2 {
                    x: (a.x + b.x + c.x) / 3.,
                    y: (a.y + b.y + c.y) / 3.,
                };
                assert!(!boardstudio_model::model::polygon_contains(&inner, center));
            } else if normals[2] == 0.
                && triangle.as_chunks::<3>().0.iter().all(|p| {
                    inner.contains(&Vec2 {
                        x: f64::from(p[0]),
                        y: f64::from(p[1]),
                    })
                })
            {
                cavity_faces += 1;
                assert!(normals[0] * (2. - triangle[0]) + normals[1] * (2. - triangle[1]) > 0.);
            }
        }
        assert_eq!(top_area, 20.5);
        assert_eq!(cavity_faces, 6);
    }

    fn proxy_bounds(entry: &SceneMeshEntry) -> ([f32; 3], [f32; 3]) {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for point in entry.positions.as_chunks::<3>().0 {
            for axis in 0..3 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
        }
        (low, high)
    }

    fn assert_proxy_well_formed(entry: &SceneMeshEntry, triangles: usize) {
        assert_eq!(entry.positions.len(), triangles * 9);
        assert_eq!(entry.positions.len(), entry.normals.len());
        assert!(
            entry
                .positions
                .iter()
                .chain(entry.normals.iter())
                .all(|v: &f32| v.is_finite())
        );
        for normal in entry.normals.as_chunks::<3>().0 {
            let length =
                (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
            assert!((length - 1.0).abs() < 1e-5, "unit normal: {normal:?}");
        }
    }

    #[test]
    fn oriented_box_proxy_spans_its_footprint_and_z_band() {
        let entry = oriented_box_proxy(
            "live-proxy:gasket:g1",
            Vec2 { x: 10., y: 20. },
            Vec2 { x: 1., y: 0. },
            6.,
            4.,
            (1., 3.),
        )
        .unwrap();
        assert_eq!(entry.id, "live-proxy:gasket:g1");
        assert_proxy_well_formed(&entry, 12);
        let (low, high) = proxy_bounds(&entry);
        assert_eq!(low, [7., 18., 1.]);
        assert_eq!(high, [13., 22., 3.]);

        let diagonal = oriented_box_proxy(
            "p",
            Vec2 { x: 0., y: 0. },
            Vec2 { x: 1., y: 1. },
            6.,
            2.,
            (0., 1.),
        )
        .unwrap();
        let farthest = diagonal
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| (p[0] * p[0] + p[1] * p[1]).sqrt())
            .fold(0.0_f32, f32::max);
        assert!((farthest - 10.0_f32.sqrt()).abs() < 1e-5);

        let center = Vec2 { x: 0., y: 0. };
        let east = Vec2 { x: 1., y: 0. };
        for (tangent, length, width, z) in [
            (Vec2 { x: 0., y: 0. }, 6., 4., (0., 1.)),
            (east, 0., 4., (0., 1.)),
            (east, 6., f64::NAN, (0., 1.)),
            (east, 6., 4., (2., 2.)),
            (east, 6., 4., (0., f64::INFINITY)),
        ] {
            assert!(oriented_box_proxy("p", center, tangent, length, width, z).is_none());
        }
    }

    #[test]
    fn boss_cylinder_proxy_is_a_32_gon_with_hole_rings() {
        let entry = boss_cylinder_proxy(
            "live-proxy:mount:m1",
            Vec2 { x: 0., y: 0. },
            2.5,
            (0., 4.),
            Some(1.),
        )
        .unwrap();
        assert_proxy_well_formed(&entry, 128);
        let (low, high) = proxy_bounds(&entry);
        assert_eq!(low, [-2.5, -2.5, 0.]);
        assert_eq!(high, [2.5, 2.5, 4.]);
        let lines = entry.lines.as_deref().unwrap();
        assert_eq!(lines.len(), 2 * BOSS_PROXY_SEGMENTS * 6);
        for point in lines.as_chunks::<3>().0 {
            let radius = (point[0] * point[0] + point[1] * point[1]).sqrt();
            assert!((radius - 1.0).abs() < 1e-5, "hole ring radius: {point:?}");
            assert!(point[2] == 0. || point[2] == 4.);
        }

        let solid = boss_cylinder_proxy("p", Vec2 { x: 5., y: -2. }, 1.5, (-1., 1.), None).unwrap();
        assert!(solid.lines.is_none());
        let (low, high) = proxy_bounds(&solid);
        assert_eq!((low[2], high[2]), (-1., 1.));

        let center = Vec2 { x: 0., y: 0. };
        for (radius, hole) in [(0., None), (2., Some(2.)), (2., Some(3.)), (2., Some(0.))] {
            assert!(boss_cylinder_proxy("p", center, radius, (0., 1.), hole).is_none());
        }
    }

    #[test]
    fn strict_inset_accepts_valid_hole_and_rejects_crossings_and_outside() {
        let p = |x, y| Vec2 { x, y };
        let outer = vec![p(0., 0.), p(10., 0.), p(10., 10.), p(0., 10.)];
        assert!(is_strict_inset(
            &outer,
            &[p(2., 2.), p(8., 2.), p(8., 8.), p(2., 8.)]
        ));
        assert!(!is_strict_inset(
            &outer,
            &[p(0., 2.), p(8., 2.), p(8., 8.), p(2., 8.)]
        ));
        assert!(!is_strict_inset(
            &outer,
            &[p(2., 2.), p(12., 2.), p(12., 8.), p(2., 8.)]
        ));
        assert!(!is_strict_inset(
            &outer,
            &[p(12., 2.), p(18., 2.), p(18., 8.), p(12., 8.)]
        ));
        // Bow-tie self-intersection inside the outer ring must be rejected.
        assert!(!is_strict_inset(
            &outer,
            &[p(2., 2.), p(8., 8.), p(8., 2.), p(2., 8.)]
        ));
        // Self-touching collapsed neck inside outer ring must be rejected.
        assert!(!is_strict_inset(
            &outer,
            &[
                p(1., 1.),
                p(9., 1.),
                p(9., 9.),
                p(5., 9.),
                p(5., 5.),
                p(9., 5.),
                p(1., 5.),
            ]
        ));
    }

    #[test]
    fn analytic_edges_match_extraction_for_extruded_prisms() {
        let rings = [
            // Rectangle, L, concave C, triangle, and a rectangle with a
            // collinear midpoint (long triangulation edge over wall halves).
            vec![[0., 0.], [4., 0.], [4., 4.], [0., 4.]],
            vec![[0., 0.], [4., 0.], [4., 1.], [1., 1.], [1., 4.], [0., 4.]],
            vec![
                [0., 0.],
                [4., 0.],
                [4., 1.],
                [1., 1.],
                [1., 3.],
                [4., 3.],
                [4., 4.],
                [0., 4.],
            ],
            vec![[0., 0.], [5., 0.], [2., 4.]],
            vec![[0., 0.], [2., 0.], [4., 0.], [4., 4.], [0., 4.]],
        ];
        for coords in rings {
            let mut ring = points(&coords);
            for _ in 0..2 {
                for pose in test_poses() {
                    let mesh = extruded_polygon_mesh(&ring, 0., 2., pose).unwrap();
                    assert_edges_match(mesh);
                }
                ring.reverse();
            }
        }
        // Rectangle: 4 top + 4 bottom + 4 verticals, no cap diagonals.
        let (_, _, starts, _) = merge_draft_meshes(vec![
            extruded_polygon_mesh(
                &points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]),
                0.,
                2.,
                None,
            )
            .unwrap(),
        ]);
        assert_eq!(starts.len(), 12 * 3);
        // L footprint: 6 + 6 + 6, including the concave vertical crease.
        let (_, _, starts, _) = merge_draft_meshes(vec![
            extruded_polygon_mesh(
                &points(&[[0., 0.], [4., 0.], [4., 1.], [1., 1.], [1., 4.], [0., 4.]]),
                0.,
                2.,
                None,
            )
            .unwrap(),
        ]);
        assert_eq!(starts.len(), 18 * 3);
    }

    #[test]
    fn analytic_edges_match_extraction_for_hollow_rims() {
        let outer = points(&[[0., 0.], [6., 0.], [6., 6.], [0., 6.]]);
        let inners = [
            points(&[[2., 2.], [4., 2.], [3., 4.]]),
            points(&[[1., 1.], [5., 1.], [5., 5.], [1., 5.]]),
            points(&[[1., 2.], [3., 1.], [5., 2.], [4., 5.], [2., 5.]]),
        ];
        for inner in &inners {
            for pose in test_poses() {
                let mesh = hollow_rim_mesh(&outer, inner, 0., 2., pose).unwrap();
                assert_edges_match(mesh);
            }
        }
        // Rect ring: 14 outer (the bridge splits one wall edge and the
        // dropped collinear hole leaves a long triangulation edge plus the
        // slit) + 12 inner + 2 slit/long top/bottom pairs = 30.
        let (_, _, starts, _) = merge_draft_meshes(vec![
            hollow_rim_mesh(
                &outer,
                &points(&[[1., 1.], [5., 1.], [5., 5.], [1., 5.]]),
                0.,
                2.,
                None,
            )
            .unwrap(),
        ]);
        assert_eq!(starts.len(), 30 * 3);
        // With a triangular cavity whose hole vertex is not collinear with
        // the bridge, the bridge stays interior to two coplanar cap
        // triangles: the rim carries no edge across the annulus.
        let (_, _, starts, ends) = merge_draft_meshes(vec![
            hollow_rim_mesh(
                &outer,
                &points(&[[2., 2.], [4., 3.], [3., 5.]]),
                0.,
                2.,
                None,
            )
            .unwrap(),
        ]);
        for (a, b) in starts
            .as_chunks::<3>()
            .0
            .iter()
            .zip(ends.as_chunks::<3>().0.iter())
        {
            let outer_vertex = |p: &[f32; 3]| {
                (p[0] == 0. || p[0] == 6. || p[1] == 0. || p[1] == 6.) && (p[2] == 0. || p[2] == 2.)
            };
            let inner_vertex = |p: &[f32; 3]| {
                [[2., 2.], [4., 3.], [3., 5.]].contains(&[p[0], p[1]]) && (p[2] == 0. || p[2] == 2.)
            };
            assert!(
                (outer_vertex(a) && outer_vertex(b)) || (inner_vertex(a) && inner_vertex(b)),
                "no bridge edge across the annulus: {a:?}-{b:?}"
            );
        }
    }

    #[test]
    fn analytic_edges_match_extraction_for_sloped_prisms() {
        let mut ring = points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]);
        let l_ring = points(&[[0., 0.], [4., 0.], [4., 1.], [1., 1.], [1., 4.], [0., 4.]]);
        let origin = Vec3 {
            x: 0.,
            y: 0.,
            z: 2.,
        };
        for _ in 0..2 {
            for degrees in [0f64, 7., 15.] {
                let (sin, cos) = degrees.to_radians().sin_cos();
                let normal = Vec3 {
                    x: 0.,
                    y: -sin,
                    z: -cos,
                };
                for pose in test_poses() {
                    assert_edges_match(
                        sloped_prism_mesh(&ring, 5., (origin, normal), pose).unwrap(),
                    );
                    assert_edges_match(
                        sloped_prism_mesh(&l_ring, 5., (origin, normal), pose).unwrap(),
                    );
                }
            }
            ring.reverse();
        }
        // Wedge contact: the bottom plane meets the top along the y=0 wall
        // segment (both ends at z=5)...
        let contact = sloped_prism_mesh(
            &points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]),
            5.,
            (
                Vec3 {
                    x: 0.,
                    y: 0.,
                    z: 5.,
                },
                Vec3 {
                    x: 0.,
                    y: 0.5,
                    z: 1.,
                },
            ),
            None,
        )
        .unwrap();
        assert_edges_match(contact);
        // ...and at the single corner (0, 0) for a doubly-sloped plane.
        let corner = sloped_prism_mesh(
            &points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]),
            5.,
            (
                Vec3 {
                    x: 0.,
                    y: 0.,
                    z: 5.,
                },
                Vec3 {
                    x: 0.25,
                    y: 0.25,
                    z: 1.,
                },
            ),
            None,
        )
        .unwrap();
        assert_edges_match(corner);
        for pose in test_poses() {
            assert_edges_match(
                sloped_prism_mesh(
                    &points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]),
                    5.,
                    (
                        Vec3 {
                            x: 0.,
                            y: 0.,
                            z: 5.,
                        },
                        Vec3 {
                            x: 0.,
                            y: 0.5,
                            z: 1.,
                        },
                    ),
                    pose,
                )
                .unwrap(),
            );
        }
    }

    #[test]
    fn analytic_edges_preserve_boundary_vertical_next_to_subthreshold_wall_span() {
        // The first span `(0.0000499, 0) -> (0.0000501, 0)` on a 1 mm prism has
        // `len_sq < 1e-12`, so triangle extraction skips its wall triangles and
        // retains the surviving neighbor's vertical at `(0.0000501, 0)` as a
        // `count == 1` boundary edge.
        let ring = points(&[
            [0.0000499, 0.0],
            [0.0000501, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
        ]);
        let mesh = extruded_polygon_mesh(&ring, 0.0, 1.0, None).unwrap();
        assert_edges_match(mesh);
    }
}
