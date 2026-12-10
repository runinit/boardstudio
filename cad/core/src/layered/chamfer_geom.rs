//! Shared 2D perimeter inset/bevel geometry for exact B-rep and fast preview chamfers.

/// Mitered-with-collapse 2D inward offset of a CCW closed polygon.
pub(super) struct PolygonInset {
    pub points: Vec<[f64; 2]>,
    /// For each original edge `i` (`orig[i] -> orig[(i+1)%m]`), `(start_idx, end_idx)` into `points`.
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

pub(super) fn inset_ccw_polygon(orig: &[[f64; 2]], size: f64) -> Result<PolygonInset, String> {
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
}
