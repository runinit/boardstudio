//! Collapse-aware 2D miter inset and planar polygon proximity predicates.
//!
//! Canonical implementation shared by the exact CAD B-rep (`boardstudio-cad`)
//! and the Tier 1 body preview (`boardstudio-body-preview`). The inset
//! arithmetic preserves the exact non-axis floating-point operation order of
//! the original `cad/core/src/layered/chamfer_geom.rs` implementation so
//! STEP/CAD coordinates stay bit-for-bit identical; the
//! `non_axis_inset_coordinates_are_bit_exact` test pins that order.

/// Mitered-with-collapse 2D inward offset of a CCW closed polygon.
#[derive(Clone, Debug)]
pub struct PolygonInset {
    pub points: Vec<[f64; 2]>,
    /// For each original edge `i` (`orig[i] -> orig[(i + 1) % m]`), `(start_idx, end_idx)` into `points`.
    /// When `start_idx == end_idx`, original edge `i` collapsed to a single corner vertex.
    pub edge_spans: Vec<(usize, usize)>,
}

const EPS: f64 = 1e-9;
const COLLAPSE_LEN_EPS: f64 = 1e-6;

fn cross2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dot2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn sub2(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn intersect_offset_lines(
    anchor: [f64; 2],
    u_prev: [f64; 2],
    in_prev: [f64; 2],
    u_next: [f64; 2],
    in_next: [f64; 2],
    offset: f64,
    from_same_corner: bool,
) -> Option<[f64; 2]> {
    let det = cross2(u_prev, u_next);
    if det.abs() <= 1e-9 {
        if dot2(u_prev, u_next) > 0.0 && from_same_corner {
            return Some([
                anchor[0] + offset * in_next[0],
                anchor[1] + offset * in_next[1],
            ]);
        }
        return None;
    }
    if from_same_corner {
        let dx = offset * (in_next[1] - in_prev[1]) / det;
        let dy = offset * (in_prev[0] - in_next[0]) / det;
        let q = [anchor[0] + dx, anchor[1] + dy];
        return (q[0].is_finite() && q[1].is_finite()).then_some(q);
    }
    None
}

/// Intersects two general offset lines `L_a: (p_a + offset * in_a) + s * u_a`
/// and `L_b: (p_b + offset * in_b) + t * u_b`.
fn intersect_general_offset_lines(
    p_a: [f64; 2],
    u_a: [f64; 2],
    in_a: [f64; 2],
    p_b: [f64; 2],
    u_b: [f64; 2],
    in_b: [f64; 2],
    offset: f64,
) -> Option<[f64; 2]> {
    let a0 = [p_a[0] + offset * in_a[0], p_a[1] + offset * in_a[1]];
    let b0 = [p_b[0] + offset * in_b[0], p_b[1] + offset * in_b[1]];
    let det = cross2(u_a, u_b);
    if det.abs() <= 1e-9 {
        if dot2(u_a, u_b) > 0.0 {
            let mid = [0.5 * (p_a[0] + p_b[0]), 0.5 * (p_a[1] + p_b[1])];
            return Some([mid[0] + offset * in_b[0], mid[1] + offset * in_b[1]]);
        }
        return None;
    }
    let d = sub2(b0, a0);
    let s = cross2(d, u_b) / det;
    let q = [a0[0] + s * u_a[0], a0[1] + s * u_a[1]];
    (q[0].is_finite() && q[1].is_finite()).then_some(q)
}

fn polygon_signed_area2(pts: &[[f64; 2]]) -> f64 {
    let mut area2 = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        area2 += cross2(a, b);
    }
    area2
}

fn orient2(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    cross2(sub2(b, a), sub2(c, a))
}

fn segments_intersect_proper(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> bool {
    let max_x_a = a0[0].max(a1[0]);
    let min_x_b = b0[0].min(b1[0]);
    if max_x_a + EPS < min_x_b {
        return false;
    }
    let max_x_b = b0[0].max(b1[0]);
    let min_x_a = a0[0].min(a1[0]);
    if max_x_b + EPS < min_x_a {
        return false;
    }
    let max_y_a = a0[1].max(a1[1]);
    let min_y_b = b0[1].min(b1[1]);
    if max_y_a + EPS < min_y_b {
        return false;
    }
    let max_y_b = b0[1].max(b1[1]);
    let min_y_a = a0[1].min(a1[1]);
    if max_y_b + EPS < min_y_a {
        return false;
    }
    let o1 = orient2(a0, a1, b0);
    let o2 = orient2(a0, a1, b1);
    let o3 = orient2(b0, b1, a0);
    let o4 = orient2(b0, b1, a1);
    (o1 * o2 < -1e-12 && o3 * o4 < -1e-12)
        || (o1.abs() <= 1e-10 && dot2(sub2(b0, a0), sub2(b0, a1)) <= 1e-10)
        || (o2.abs() <= 1e-10 && dot2(sub2(b1, a0), sub2(b1, a1)) <= 1e-10)
        || (o3.abs() <= 1e-10 && dot2(sub2(a0, b0), sub2(a0, b1)) <= 1e-10)
        || (o4.abs() <= 1e-10 && dot2(sub2(a1, b0), sub2(a1, b1)) <= 1e-10)
}

/// Computes a collapse-aware 2D mitered inward offset of a CCW polygon.
pub fn inset_ccw_polygon(orig: &[[f64; 2]], size: f64) -> Result<PolygonInset, String> {
    let m = orig.len();
    if m < 3 {
        return Err("perimeter chamfer loop requires at least three vertices".into());
    }
    if polygon_signed_area2(orig) <= 0.0 {
        return Err("perimeter chamfer loop must be counter-clockwise".into());
    }

    let mut tangents = Vec::with_capacity(m);
    let mut in_normals = Vec::with_capacity(m);
    let mut lengths = Vec::with_capacity(m);
    for i in 0..m {
        let d = sub2(orig[(i + 1) % m], orig[i]);
        let len = d[0].hypot(d[1]);
        if !len.is_finite() || len <= COLLAPSE_LEN_EPS {
            return Err("perimeter chamfer loop contains a degenerate edge".into());
        }
        let u = [d[0] / len, d[1] / len];
        tangents.push(u);
        in_normals.push([-u[1], u[0]]);
        lengths.push(len);
    }

    let mut alive = vec![true; m];
    let mut alive_count = m;
    let mut prev: Vec<usize> = (0..m).map(|i| (i + m - 1) % m).collect();
    let mut next: Vec<usize> = (0..m).map(|i| (i + 1) % m).collect();
    let mut start_q: Vec<[f64; 2]> = Vec::with_capacity(m);
    for i in 0..m {
        let p_i = prev[i];
        let q = intersect_offset_lines(
            orig[i],
            tangents[p_i],
            in_normals[p_i],
            tangents[i],
            in_normals[i],
            size,
            true,
        )
        .ok_or("perimeter chamfer encountered a 180-degree corner")?;
        start_q.push(q);
    }

    // Collapse short/tight corners in earliest collapse-time order so bevel faces
    // fan into a clean apex instead of flipping edges inside-out.
    loop {
        let mut worst: Option<(f64, usize)> = None;
        for i in 0..m {
            if !alive[i] {
                continue;
            }
            let n_i = next[i];
            let chord_len = dot2(sub2(start_q[n_i], start_q[i]), tangents[i]);
            if chord_len <= COLLAPSE_LEN_EPS {
                // Edge collapses before `size`. Compute exact collapse distance from
                // the offset=0 intersection span of the current surviving neighbors.
                let p_i = prev[i];
                let s0 = intersect_general_offset_lines(
                    orig[p_i],
                    tangents[p_i],
                    in_normals[p_i],
                    orig[i],
                    tangents[i],
                    in_normals[i],
                    0.0,
                )
                .unwrap_or(orig[i]);
                let e0 = intersect_general_offset_lines(
                    orig[i],
                    tangents[i],
                    in_normals[i],
                    orig[n_i],
                    tangents[n_i],
                    in_normals[n_i],
                    0.0,
                )
                .unwrap_or(orig[(i + 1) % m]);
                let len0 = dot2(sub2(e0, s0), tangents[i]).max(0.0);
                let rate = chord_len - len0;
                let t_collapse = if rate < -1e-12 {
                    -len0 * size / rate
                } else {
                    0.0
                };
                if worst.is_none_or(|(best_t, _)| t_collapse < best_t) {
                    worst = Some((t_collapse, i));
                }
            }
        }
        let Some((_, drop_idx)) = worst else {
            break;
        };
        if alive_count <= 3 {
            return Err("perimeter chamfer collapses the shell contour".into());
        }
        let p_i = prev[drop_idx];
        let n_i = next[drop_idx];
        alive[drop_idx] = false;
        alive_count -= 1;
        next[p_i] = n_i;
        prev[n_i] = p_i;
        let corner = intersect_general_offset_lines(
            orig[p_i],
            tangents[p_i],
            in_normals[p_i],
            orig[n_i],
            tangents[n_i],
            in_normals[n_i],
            size,
        )
        .ok_or("perimeter chamfer collapsed to parallel opposite walls")?;
        start_q[n_i] = corner;
    }

    let first_alive = alive
        .iter()
        .position(|&ok| ok)
        .ok_or("perimeter chamfer left no edges")?;
    let mut surviving_edges = Vec::with_capacity(alive_count);
    let mut cur = first_alive;
    loop {
        surviving_edges.push(cur);
        cur = next[cur];
        if cur == first_alive {
            break;
        }
    }
    if surviving_edges.len() < 3 {
        return Err("perimeter chamfer collapses the shell contour".into());
    }

    let mut points = Vec::with_capacity(surviving_edges.len());
    let mut start_inset_idx = vec![0usize; m];
    for (out_idx, &orig_edge) in surviving_edges.iter().enumerate() {
        points.push(start_q[orig_edge]);
        start_inset_idx[orig_edge] = out_idx;
    }

    // Any collapsed edges share the corner vertex of the next surviving edge.
    let mut next_surv = vec![0usize; m];
    let mut current_target = start_inset_idx[surviving_edges[0]];
    for step in (0..m).rev() {
        let edge = (surviving_edges[0] + step) % m;
        if alive[edge] {
            current_target = start_inset_idx[edge];
        }
        next_surv[edge] = current_target;
    }
    let edge_spans = (0..m)
        .map(|i| {
            let start = next_surv[i];
            let end = next_surv[(i + 1) % m];
            (start, end)
        })
        .collect();

    if polygon_signed_area2(&points) <= 1e-6 {
        return Err("perimeter chamfer leaves nonpositive inset area".into());
    }
    let k = points.len();
    for i in 0..k {
        let a0 = points[i];
        let a1 = points[(i + 1) % k];
        for j in (i + 2)..k {
            if i == 0 && j == k - 1 {
                continue;
            }
            if segments_intersect_proper(a0, a1, points[j], points[(j + 1) % k]) {
                return Err("perimeter chamfer inset loop self-intersects".into());
            }
        }
    }

    Ok(PolygonInset { points, edge_spans })
}

/// Signed shoelace area of a ring: positive when counter-clockwise.
pub fn signed_area_2d(pts: &[[f64; 2]]) -> f64 {
    crate::polygon::path_signed_area(pts)
}

pub fn seg_dist(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 {
        0.0
    } else {
        (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    };
    (q[0] - (a[0] + t * dx)).hypot(q[1] - (a[1] + t * dy))
}

pub fn poly_dist(q: [f64; 2], p: &[[f64; 2]]) -> f64 {
    (0..p.len())
        .map(|i| seg_dist(q, p[i], p[(i + 1) % p.len()]))
        .fold(f64::INFINITY, f64::min)
}

pub fn in_poly(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
    (0..poly.len()).fold(false, |inside, i| {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
        {
            !inside
        } else {
            inside
        }
    })
}

pub fn edges_cross(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    (0..a.len()).any(|i| {
        (0..b.len()).any(|j| {
            segments_intersect_proper(a[i], a[(i + 1) % a.len()], b[j], b[(j + 1) % b.len()])
        })
    })
}

pub fn box2(pts: &[[f64; 2]]) -> [f64; 4] {
    pts.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[x0, y0, x1, y1], p| [x0.min(p[0]), y0.min(p[1]), x1.max(p[0]), y1.max(p[1])],
    )
}

pub fn box_hit(a: [f64; 4], b: [f64; 4], pad: f64) -> bool {
    a[0] <= b[2] + pad && b[0] <= a[2] + pad && a[1] <= b[3] + pad && b[1] <= a[3] + pad
}

pub fn strictly_inside(pts: &[[f64; 2]], poly: &[[f64; 2]], pad: f64) -> bool {
    pts.iter()
        .all(|&p| in_poly(p, poly) && poly_dist(p, poly) > pad)
        && !edges_cross(pts, poly)
}

pub fn strictly_outside(pts: &[[f64; 2]], poly: &[[f64; 2]], pad: f64) -> bool {
    pts.iter()
        .all(|&p| !in_poly(p, poly) && poly_dist(p, poly) > pad)
        && !edges_cross(pts, poly)
}

pub fn simplify_collinear(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    loop {
        let mut changed = false;
        let mut i = 0;
        while pts.len() > 3 && i < pts.len() {
            let n = pts.len();
            let (p, c, q) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
            let (d1, d2) = (sub2(c, p), sub2(q, c));
            let (l1, l2) = (d1[0].hypot(d1[1]), d2[0].hypot(d2[1]));
            if l1 <= 1e-12
                || l2 <= 1e-12
                || (dot2(d1, d2) > 0.0
                    && cross2(d1, d2).abs() <= 1e-4 * l1 * l2
                    && seg_dist(c, p, q) <= 1e-4)
            {
                pts.remove(i);
                changed = true;
            } else {
                i += 1;
            }
        }
        if !changed {
            return pts;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inset_rect_preserves_four_edges() {
        let rect = [[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]];
        let inset = inset_ccw_polygon(&rect, 1.5).unwrap();
        assert_eq!(inset.points.len(), 4);
        assert_eq!(inset.edge_spans, vec![(0, 1), (1, 2), (2, 3), (3, 0)]);
        assert!((inset.points[0][0] - 1.5).abs() < 1e-9);
        assert!((inset.points[0][1] - 1.5).abs() < 1e-9);
        assert!((inset.points[2][0] - 18.5).abs() < 1e-9);
        assert!((inset.points[2][1] - 8.5).abs() < 1e-9);
    }

    #[test]
    fn inset_tight_rounded_corner_collapses_smoothly_to_sharp_corner() {
        // 40x40 box with R=0.5 corner arcs sampled into 6 chords, inset by 1.2 mm.
        let mut pts = Vec::new();
        let r = 0.5;
        let corners = [
            ([40.0 - r, r], -std::f64::consts::FRAC_PI_2, 0.0),
            ([40.0 - r, 40.0 - r], 0.0, std::f64::consts::FRAC_PI_2),
            (
                [r, 40.0 - r],
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI,
            ),
            ([r, r], std::f64::consts::PI, 1.5 * std::f64::consts::PI),
        ];
        for (c, a0, a1) in corners {
            for s in 0..=6 {
                let a = a0 + (a1 - a0) * (s as f64 / 6.0);
                pts.push([c[0] + r * a.cos(), c[1] + r * a.sin()]);
            }
        }
        let inset = inset_ccw_polygon(&pts, 1.2).unwrap();
        assert_eq!(inset.points.len(), 4);
        for p in &inset.points {
            assert!(
                (p[0] - 1.2).abs() < 1e-6 || (p[0] - 38.8).abs() < 1e-6,
                "corner {p:?}"
            );
            assert!(
                (p[1] - 1.2).abs() < 1e-6 || (p[1] - 38.8).abs() < 1e-6,
                "corner {p:?}"
            );
        }
    }

    #[test]
    fn non_axis_inset_coordinates_are_bit_exact() {
        // Pins the original cad chamfer_geom floating-point operation order:
        // expected bits were captured from that implementation before the move.
        // Any reorder of the offset-line intersections fails here immediately.
        let poly = [
            [0.0, 0.0],
            [10.0, 1.0],
            [12.0, 7.0],
            [5.0, 12.0],
            [-2.0, 6.0],
        ];
        let inset = inset_ccw_polygon(&poly, 1.3).unwrap();
        let expected_bits: [[u64; 2]; 5] = [
            [0x3fec_f30e_9609_0e64, 0x3ff6_59e9_1e5d_57db],
            [0x4022_10dd_5ecd_bd62, 0x4001_ad9f_f15a_5752],
            [0x4024_ed19_ae56_f18b, 0x401a_0039_d5e4_64a0],
            [0x4014_4ab1_dac1_4bdf, 0x4024_b35d_74c6_b176],
            [0xbfdf_60ee_d294_9fd4, 0x4016_53cc_8756_9954],
        ];
        assert_eq!(inset.points.len(), expected_bits.len());
        for (point, expected) in inset.points.iter().zip(expected_bits) {
            assert_eq!([point[0].to_bits(), point[1].to_bits()], expected);
        }
        assert_eq!(
            inset.edge_spans,
            vec![(0, 1), (1, 2), (2, 3), (3, 4), (4, 0)]
        );
    }
}
