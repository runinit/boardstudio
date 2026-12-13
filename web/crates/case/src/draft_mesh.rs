//! Tessellated stand-ins for live drag proxies.
mod proxy;

#[cfg(test)]
use proxy::BOSS_PROXY_SEGMENTS;
pub(crate) use proxy::{boss_cylinder_proxy, convex_prism_proxy, oriented_box_proxy};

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

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::Vec2;
    use boardstudio_web_host::renderer_host::SceneMeshEntry;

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
    fn convex_prism_proxy_closes_either_winding_with_outward_normals() {
        let mut ring = [[0., 0.], [4., 0.], [4., 2.], [0., 2.]].map(|[x, y]| Vec2 { x, y });
        for _ in 0..2 {
            let entry = convex_prism_proxy("p", &ring, (1., 3.)).unwrap();
            assert_proxy_well_formed(&entry, 12);
            assert_eq!(proxy_bounds(&entry), ([0., 0., 1.], [4., 2., 3.]));
            for (point, normal) in entry
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .zip(entry.normals.as_chunks::<3>().0)
            {
                let outward = (point[0] - 2.) * normal[0]
                    + (point[1] - 1.) * normal[1]
                    + (point[2] - 2.) * normal[2];
                assert!(outward > 0., "{point:?} {normal:?}");
            }
            ring.reverse();
        }
        assert!(convex_prism_proxy("p", &ring[..2], (0., 1.)).is_none());
        assert!(convex_prism_proxy("p", &ring, (1., 1.)).is_none());
    }
}
