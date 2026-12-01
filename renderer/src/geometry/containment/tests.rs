use super::*;
use crate::geometry::{polygon_contains, polygon_near_edge};

#[test]
fn indexed_containment_matches_linear_precision_and_boundaries() {
    verify();
}

fn verify() -> (usize, usize) {
    fn subdivide(corners: &[[f32; 2]], splits: usize) -> Vec<[f32; 2]> {
        let mut ring = Vec::new();
        for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            for i in 0..splits {
                let t = i as f32 / splits as f32;
                ring.push(std::array::from_fn(|axis| {
                    a[axis] + t * (b[axis] - a[axis])
                }));
            }
        }
        ring
    }

    let notch = subdivide(
        &[
            [0., 0.],
            [4., 0.],
            [4., 4.],
            [3., 4.],
            [3., 1.],
            [1., 1.],
            [1., 4.],
            [0., 4.],
        ],
        3,
    );
    let index = EdgeIndex::new(&notch).unwrap();
    let across = [[0.5, 3.], [3.5, 3.], [2., 0.5]];
    assert!(across.iter().all(|&p| polygon_contains(p, &notch)));
    assert!(!triangle_fully_inside(&across, &notch));
    assert!(!index.contains(&across, &notch));
    let corner = [4., 4.];
    assert!(!index.ray(corner));
    assert!(index.near(corner));
    assert!(index.contains(&[corner; 3], &notch));
    assert!(!edge_near_point(
        [0., 0.],
        [0.0002, 0.],
        [0.0002, 0.],
        TOLERANCE_SQ
    ));
    let tiny = [[0., 0.], [2e-12, 2e-12], [0., 2e-12]];
    let side = Side::new(tiny[2], [2e-12, 0.]);
    assert!(!segments_cross(tiny[0], tiny[1], side.a, side.b));
    assert!(!EdgeIndex::new(&tiny).unwrap().any_cross(
        0,
        &[
            side,
            Side::new(tiny[0], tiny[1]),
            Side::new(tiny[1], tiny[2])
        ],
        1,
    ));
    let a = [1., 0.];
    let b = [-1e-7, 0.];
    let p: [f32; 2] = [-1.011e-5, 0.];
    assert!((p[0] - b[0]).powi(2) > TOLERANCE_SQ);
    let rounded_endpoint = EdgeIndex::new(&[a, b, [1., 1.]]).unwrap();
    assert!(rounded_endpoint.near(p));

    // Exercise the three broad phases independently so an early point
    // rejection cannot hide a bad crossing prune.
    let mut seed = 0x8d47_19f2u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut rings = 0;
    let mut triangles = 0;
    for i in 0..768 {
        let exponent = (i % 254) as u32 + 1;
        let unit = f32::from_bits(exponent << 23);
        let mut coordinate = || {
            let sign = next() & 0x8000_0000;
            let bits = next();
            if i % 3 == 0 {
                f32::from_bits(sign | (bits % 0x7f7f_ffff))
            } else {
                f32::from_bits(sign | (unit.to_bits() | (bits & 0x007f_ffff)))
            }
        };
        let mut point = || [coordinate(), coordinate()];
        let mut ring = (0..29).map(|_| point()).collect::<Vec<_>>();
        ring[8] = ring[7];
        ring[16] = ring[0];
        let Some(index) = EdgeIndex::new(&ring) else {
            continue;
        };
        rings += 1;
        for j in 0..24 {
            let p = match j % 4 {
                0 => ring[j],
                1 => [ring[j][0].next_up(), ring[j][1].next_down()],
                2 => [ring[j][0], point()[1]],
                _ => point(),
            };
            assert_eq!(index.ray(p), polygon_contains(p, &ring), "ray {i}/{j}");
            assert_eq!(
                index.near(p),
                polygon_near_edge(p, &ring, CONTAINMENT_TOLERANCE),
                "near {i}/{j}"
            );
            let polygon = [p, point(), if j % 7 == 0 { p } else { ring[j / 3] }];
            let [a, b, c] = polygon;
            let sides = [Side::new(a, b), Side::new(b, c), Side::new(c, a)];
            if polygon.iter().flatten().copied().all(f32::is_finite)
                && sides.iter().all(|s| s.dx.is_finite() && s.dy.is_finite())
            {
                let baseline = ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .any(|(&u, &v)| sides.iter().any(|s| segments_cross(u, v, s.a, s.b)));
                assert_eq!(baseline, index.any_cross(0, &sides, 0b111), "cross {i}/{j}");
            }
            assert_eq!(
                triangle_fully_inside(&polygon, &ring),
                index.contains(&polygon, &ring),
                "triangle {i}/{j}",
            );
            triangles += 1;
        }
    }
    assert!(rings >= 750 && triangles >= 18000);

    let nonfinite = [[f32::NAN, 1.], [4., 4.], [4., 0.]];
    assert_eq!(
        index.contains(&nonfinite, &notch),
        triangle_fully_inside(&nonfinite, &notch)
    );
    let overflowing = [[-f32::MAX, 0.], [f32::MAX, 0.], [4., 0.]];
    assert_eq!(
        index.contains(&overflowing, &notch),
        triangle_fully_inside(&overflowing, &notch)
    );
    let mut outside_domain = notch;
    outside_domain[0][1] = f32::INFINITY;
    assert!(EdgeIndex::new(&outside_domain).is_none());
    assert!(EdgeIndex::new(&[[-f32::MAX, 0.], [f32::MAX, 0.], [0., 1.]]).is_none());
    (rings, triangles)
}
