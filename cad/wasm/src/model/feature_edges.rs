//! Off-thread feature-edge extraction for generated case bodies.
//!
//! Mirrors `renderer/board-mesh/src/geometry.rs::feature_edges_from_triangles`
//! exactly (0.1 µm quantization, degenerate skip, canonical undirected keys,
//! boundary-or-crease keep rule) but emits split `edge_starts`/`edge_ends`
//! buffers matching the `BodyInput.edgeStarts`/`edgeEnds` wire contract, so
//! the renderer never runs extraction on the main thread for exact bodies.

fn quantize_coord(value: f32) -> i32 {
    (value as f64 * 10000.0)
        .round()
        .clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

struct EdgeEntry {
    first_a: [f32; 3],
    first_b: [f32; 3],
    first_normal: [f32; 3],
    count: usize,
    crease: bool,
}

/// Unique boundary and crease edges from triangle-soup positions, split into
/// flat `[x0, y0, z0, ...]` start/end buffers (`3 * N` floats each).
///
/// Same boundary (`count == 1`) and crease (any face normal dot the first
/// `< 0.866`) semantics as the renderer's single-pass `O(E)` hash grouping.
/// A trailing partial triangle is ignored, matching the triangle-stream input.
pub(crate) fn extract_split(positions: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let key = |p: [f32; 3]| {
        [
            quantize_coord(p[0]),
            quantize_coord(p[1]),
            quantize_coord(p[2]),
        ]
    };
    let triangles = positions.as_chunks::<9>().0.iter().map(|flat| {
        [
            [flat[0], flat[1], flat[2]],
            [flat[3], flat[4], flat[5]],
            [flat[6], flat[7], flat[8]],
        ]
    });
    let mut edges: boardstudio_cad::fx_hash::FxHashMap<([i32; 3], [i32; 3]), EdgeEntry> =
        boardstudio_cad::fx_hash::fx_map_with_capacity(positions.len() / 6);
    for p in triangles {
        let a = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let b = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let len_sq = cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2];
        if len_sq < 1e-12 {
            continue;
        }
        let inv_len = len_sq.sqrt().recip();
        let normal = [cross[0] * inv_len, cross[1] * inv_len, cross[2] * inv_len];
        for i in 0..3 {
            let (mut ea, mut eb) = (p[i], p[(i + 1) % 3]);
            let (mut ka, mut kb) = (key(ea), key(eb));
            if ka > kb {
                std::mem::swap(&mut ea, &mut eb);
                std::mem::swap(&mut ka, &mut kb);
            }
            match edges.entry((ka, kb)) {
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    let entry = slot.get_mut();
                    let first = entry.first_normal;
                    let dot = first[0] * normal[0] + first[1] * normal[1] + first[2] * normal[2];
                    entry.crease |= dot < 0.866;
                    entry.count += 1;
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(EdgeEntry {
                        first_a: ea,
                        first_b: eb,
                        first_normal: normal,
                        count: 1,
                        crease: false,
                    });
                }
            }
        }
    }
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for entry in edges
        .into_values()
        .filter(|entry| entry.crease || entry.count == 1)
    {
        starts.extend_from_slice(&entry.first_a);
        ends.extend_from_slice(&entry.first_b);
    }
    (starts, ends)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Quantized undirected edge set, independent of emission order/direction.
    fn edge_set(starts: &[f32], ends: &[f32]) -> BTreeSet<([i32; 3], [i32; 3])> {
        assert_eq!(starts.len(), ends.len());
        assert!(starts.len().is_multiple_of(3));
        starts
            .as_chunks::<3>()
            .0
            .iter()
            .zip(ends.as_chunks::<3>().0.iter())
            .map(|(a, b)| {
                let (ka, kb) = (
                    [
                        quantize_coord(a[0]),
                        quantize_coord(a[1]),
                        quantize_coord(a[2]),
                    ],
                    [
                        quantize_coord(b[0]),
                        quantize_coord(b[1]),
                        quantize_coord(b[2]),
                    ],
                );
                if ka <= kb { (ka, kb) } else { (kb, ka) }
            })
            .collect()
    }

    fn quad_edges(a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]) -> Vec<f32> {
        // Two triangles with an interior diagonal, like every tessellated quad.
        vec![
            a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2], a[0], a[1], a[2], c[0], c[1],
            c[2], d[0], d[1], d[2],
        ]
    }

    #[test]
    fn box_keeps_its_twelve_outer_edges_and_drops_face_diagonals() {
        let (x0, x1, y0, y1, z0, z1) = (0f32, 2., 0., 3., 0., 4.);
        let mut positions = Vec::new();
        // Bottom/top.
        positions.extend(quad_edges(
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
        ));
        positions.extend(quad_edges(
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
            [x0, y1, z1],
        ));
        // Four walls.
        for (a, b) in [
            ([x0, y0], [x1, y0]),
            ([x1, y0], [x1, y1]),
            ([x1, y1], [x0, y1]),
            ([x0, y1], [x0, y0]),
        ] {
            positions.extend(quad_edges(
                [a[0], a[1], z0],
                [b[0], b[1], z0],
                [b[0], b[1], z1],
                [a[0], a[1], z1],
            ));
        }
        let (starts, ends) = extract_split(&positions);
        let edges = edge_set(&starts, &ends);
        assert_eq!(edges.len(), 12);
        let q = |x: f32, y: f32, z: f32| [quantize_coord(x), quantize_coord(y), quantize_coord(z)];
        for (a, b) in [
            ([x0, y0, z0], [x1, y0, z0]),
            ([x1, y0, z1], [x1, y1, z1]),
            ([x0, y0, z0], [x0, y0, z1]),
            ([x1, y1, z0], [x1, y1, z1]),
        ] {
            let (ka, kb) = (q(a[0], a[1], a[2]), q(b[0], b[1], b[2]));
            assert!(edges.contains(&(ka.min(kb), ka.max(kb))), "{a:?}-{b:?}");
        }
    }

    #[test]
    fn l_prism_keeps_its_concave_vertical_crease() {
        // L footprint extruded over z 0..1.
        let ring = [[0f32, 0.], [2., 0.], [2., 1.], [1., 1.], [1., 2.], [0., 2.]];
        let mut positions = Vec::new();
        for i in 0..6 {
            let (a, b) = (ring[i], ring[(i + 1) % 6]);
            positions.extend(quad_edges(
                [a[0], a[1], 0.],
                [b[0], b[1], 0.],
                [b[0], b[1], 1.],
                [a[0], a[1], 1.],
            ));
        }
        // Ear triangulation through the concave vertex (all diagonals drop).
        for z in [0f32, 1.] {
            for tri in [
                [[0., 0.], [2., 0.], [2., 1.]],
                [[0., 0.], [2., 1.], [1., 1.]],
                [[0., 0.], [1., 1.], [1., 2.]],
                [[0., 0.], [1., 2.], [0., 2.]],
            ] {
                for [x, y] in tri {
                    positions.extend([x, y, z]);
                }
            }
        }
        let (starts, ends) = extract_split(&positions);
        let edges = edge_set(&starts, &ends);
        // 6 top + 6 bottom + 6 verticals; cap/wall diagonals are coplanar.
        assert_eq!(edges.len(), 18);
        let q = |x: f32, y: f32, z: f32| [quantize_coord(x), quantize_coord(y), quantize_coord(z)];
        let concave = (q(1., 1., 0.), q(1., 1., 1.));
        assert!(edges.contains(&concave));
    }

    #[test]
    fn sloped_prism_keeps_wall_cap_and_vertical_creases() {
        // Flat top at z=3 over the sloped bottom z = 1 + 0.5x.
        let bottom = |x: f32| 1. + 0.5 * x;
        let ring = [[0f32, 0.], [2., 0.], [2., 2.], [0., 2.]];
        let mut positions = Vec::new();
        for i in 0..4 {
            let (a, b) = (ring[i], ring[(i + 1) % 4]);
            positions.extend(quad_edges(
                [a[0], a[1], bottom(a[0])],
                [b[0], b[1], bottom(b[0])],
                [b[0], b[1], 3.],
                [a[0], a[1], 3.],
            ));
        }
        for tri in [
            [[0., 0.], [2., 0.], [2., 2.]],
            [[0., 0.], [2., 2.], [0., 2.]],
        ] {
            for [x, y] in tri {
                positions.extend([x, y, 3.]);
            }
        }
        for tri in [
            [[0., 0.], [2., 0.], [2., 2.]],
            [[0., 0.], [2., 2.], [0., 2.]],
        ] {
            for [x, y] in tri {
                positions.extend([x, y, bottom(x)]);
            }
        }
        let (starts, ends) = extract_split(&positions);
        let edges = edge_set(&starts, &ends);
        assert_eq!(edges.len(), 12);
    }

    #[test]
    fn degenerate_triangles_are_skipped_and_sub_quantum_vertices_merge() {
        // Single triangle plus a zero-area triangle and a micro-perturbed copy.
        let base: Vec<f32> = vec![0., 0., 0., 4., 0., 0., 0., 3., 0.];
        let (starts, ends) = extract_split(&base);
        assert_eq!(edge_set(&starts, &ends).len(), 3);
        let mut soup = base.clone();
        // Zero-area triangle: contributes no edges.
        soup.extend([0., 0., 0., 0., 0., 0., 1., 1., 1.]);
        // Same triangle with a 0.004 µm perturbation: same quantized keys.
        soup.extend([0., 0., 0., 4.000004, 0., 0., 0., 3., 0.]);
        let (starts, ends) = extract_split(&soup);
        // The perturbed copy shares every quantized edge with the base (dot 1,
        // count 2): no boundary edges remain.
        assert!(edge_set(&starts, &ends).is_empty());
    }

    #[test]
    fn crease_threshold_matches_dot_below_0_866() {
        // T1 in the xy-plane; T2 shares its (0,0,0)-(1,0,0) edge, tilted by `t`.
        let pair = |t: f32| {
            vec![
                0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0.5, 0.5, t,
            ]
        };
        let shared = ([0, 0, 0], [10000, 0, 0]);
        // t=0.5: 45° dihedral, dot 0.707 < 0.866 -> shared edge kept.
        let (starts, ends) = extract_split(&pair(0.5));
        let edges = edge_set(&starts, &ends);
        assert_eq!(edges.len(), 5);
        assert!(edges.contains(&shared));
        // t=0.18: ~20° dihedral, dot ~0.94 -> shared edge dropped.
        let (starts, ends) = extract_split(&pair(0.18));
        let edges = edge_set(&starts, &ends);
        assert_eq!(edges.len(), 4);
        assert!(!edges.contains(&shared));
    }
}
