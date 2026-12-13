//! Collapse-aware 2D miter inset and planar polygon proximity predicates.

use crate::face::signed_area_2d;

const COLLAPSE_LEN_EPS: f64 = 1e-6;

/// Mitered-with-collapse 2D inward offset of a CCW closed polygon.
pub(crate) struct PolygonInset {
    pub points: Vec<[f64; 2]>,
    pub edge_spans: Vec<(usize, usize)>,
}

#[derive(Clone, Copy)]
struct Ray2 {
    p: [f64; 2],
    u: [f64; 2],
    n: [f64; 2],
}

fn cross2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dot2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn sub2(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn intersect_rays(a: Ray2, b: Ray2, off: f64) -> Option<[f64; 2]> {
    let det = cross2(a.u, b.u);
    if det.abs() <= 1e-9 {
        return (dot2(a.u, b.u) > 0.0).then(|| {
            [
                0.5 * (a.p[0] + b.p[0]) + off * b.n[0],
                0.5 * (a.p[1] + b.p[1]) + off * b.n[1],
            ]
        });
    }
    let (a0, b0) = (
        [a.p[0] + off * a.n[0], a.p[1] + off * a.n[1]],
        [b.p[0] + off * b.n[0], b.p[1] + off * b.n[1]],
    );
    let s = cross2(sub2(b0, a0), b.u) / det;
    let q = [a0[0] + s * a.u[0], a0[1] + s * a.u[1]];
    (q[0].is_finite() && q[1].is_finite()).then_some(q)
}

fn segs_cross(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> bool {
    let eps = 1e-9;
    if a0[0].max(a1[0]) + eps < b0[0].min(b1[0])
        || b0[0].max(b1[0]) + eps < a0[0].min(a1[0])
        || a0[1].max(a1[1]) + eps < b0[1].min(b1[1])
        || b0[1].max(b1[1]) + eps < a0[1].min(a1[1])
    {
        return false;
    }
    let (o1, o2) = (
        cross2(sub2(a1, a0), sub2(b0, a0)),
        cross2(sub2(a1, a0), sub2(b1, a0)),
    );
    let (o3, o4) = (
        cross2(sub2(b1, b0), sub2(a0, b0)),
        cross2(sub2(b1, b0), sub2(a1, b0)),
    );
    let on = |p, s0, s1, o: f64| o.abs() <= 1e-10 && dot2(sub2(p, s0), sub2(p, s1)) <= 1e-10;
    (o1 * o2 < -1e-12 && o3 * o4 < -1e-12)
        || on(b0, a0, a1, o1)
        || on(b1, a0, a1, o2)
        || on(a0, b0, b1, o3)
        || on(a1, b0, b1, o4)
}

/// Computes a collapse-aware 2D mitered inward offset of a CCW polygon.
pub(crate) fn inset_ccw_polygon(orig: &[[f64; 2]], size: f64) -> Result<PolygonInset, String> {
    let m = orig.len();
    if m < 3 || signed_area_2d(orig) <= 0.0 {
        return Err("perimeter chamfer loop must be CCW with >= 3 vertices".into());
    }
    let mut rays = Vec::with_capacity(m);
    for i in 0..m {
        let d = sub2(orig[(i + 1) % m], orig[i]);
        let len = d[0].hypot(d[1]);
        if !len.is_finite() || len <= COLLAPSE_LEN_EPS {
            return Err("perimeter chamfer loop contains a degenerate edge".into());
        }
        let u = [d[0] / len, d[1] / len];
        rays.push(Ray2 {
            p: orig[i],
            u,
            n: [-u[1], u[0]],
        });
    }
    let (mut alive, mut alive_n) = (vec![true; m], m);
    let mut prev: Vec<usize> = (0..m).map(|i| (i + m - 1) % m).collect();
    let mut next: Vec<usize> = (0..m).map(|i| (i + 1) % m).collect();
    let mut sq: Vec<[f64; 2]> = (0..m)
        .map(|i| {
            intersect_rays(
                Ray2 {
                    p: orig[i],
                    ..rays[prev[i]]
                },
                rays[i],
                size,
            )
            .ok_or_else(|| "perimeter chamfer encountered a 180-degree corner".into())
        })
        .collect::<Result<_, String>>()?;
    // Collapse edges in earliest collapse-time order so tight corners fan cleanly.
    loop {
        let mut worst: Option<(f64, usize)> = None;
        for i in (0..m).filter(|&i| alive[i]) {
            let (p_i, n_i) = (prev[i], next[i]);
            let chord = dot2(sub2(sq[n_i], sq[i]), rays[i].u);
            if chord <= COLLAPSE_LEN_EPS {
                let s0 = intersect_rays(rays[p_i], rays[i], 0.0).unwrap_or(rays[i].p);
                let e0 = intersect_rays(rays[i], rays[n_i], 0.0).unwrap_or(rays[(i + 1) % m].p);
                let len0 = dot2(sub2(e0, s0), rays[i].u).max(0.0);
                let rate = chord - len0;
                let t = if rate < -1e-12 {
                    -len0 * size / rate
                } else {
                    0.0
                };
                if worst.is_none_or(|(bt, _)| t < bt) {
                    worst = Some((t, i));
                }
            }
        }
        let Some((_, drop_idx)) = worst else { break };
        if alive_n <= 3 {
            return Err("perimeter chamfer collapses the shell contour".into());
        }
        let (p_i, n_i) = (prev[drop_idx], next[drop_idx]);
        (alive[drop_idx], alive_n) = (false, alive_n - 1);
        (next[p_i], prev[n_i]) = (n_i, p_i);
        sq[n_i] = intersect_rays(rays[p_i], rays[n_i], size)
            .ok_or("perimeter chamfer collapsed to parallel opposite walls")?;
    }
    let first = alive
        .iter()
        .position(|&ok| ok)
        .ok_or("perimeter chamfer left no edges")?;
    let (mut points, mut start_idx, mut cur) = (Vec::with_capacity(alive_n), vec![0; m], first);
    loop {
        start_idx[cur] = points.len();
        points.push(sq[cur]);
        cur = next[cur];
        if cur == first {
            break;
        }
    }
    let (mut next_surv, mut cur_t) = (vec![0; m], start_idx[first]);
    for step in (0..m).rev() {
        let e = (first + step) % m;
        if alive[e] {
            cur_t = start_idx[e];
        }
        next_surv[e] = cur_t;
    }
    let edge_spans = (0..m)
        .map(|i| (next_surv[i], next_surv[(i + 1) % m]))
        .collect();
    if points.len() < 3 || signed_area_2d(&points) <= 0.5 * 1e-6 {
        return Err("perimeter chamfer leaves nonpositive inset area".into());
    }
    let k = points.len();
    for i in 0..k {
        for j in (i + 2)..k {
            if (i != 0 || j != k - 1)
                && segs_cross(
                    points[i],
                    points[(i + 1) % k],
                    points[j],
                    points[(j + 1) % k],
                )
            {
                return Err("perimeter chamfer inset loop self-intersects".into());
            }
        }
    }
    Ok(PolygonInset { points, edge_spans })
}

pub(crate) fn seg_dist(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 {
        0.0
    } else {
        (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    };
    (q[0] - (a[0] + t * dx)).hypot(q[1] - (a[1] + t * dy))
}

pub(crate) fn poly_dist(q: [f64; 2], p: &[[f64; 2]]) -> f64 {
    (0..p.len())
        .map(|i| seg_dist(q, p[i], p[(i + 1) % p.len()]))
        .fold(f64::INFINITY, f64::min)
}

pub(crate) fn in_poly(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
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

pub(crate) fn edges_cross(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    (0..a.len()).any(|i| {
        (0..b.len()).any(|j| segs_cross(a[i], a[(i + 1) % a.len()], b[j], b[(j + 1) % b.len()]))
    })
}

pub(crate) fn box2(pts: &[[f64; 2]]) -> [f64; 4] {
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

pub(crate) fn box_hit(a: [f64; 4], b: [f64; 4], pad: f64) -> bool {
    a[0] <= b[2] + pad && b[0] <= a[2] + pad && a[1] <= b[3] + pad && b[1] <= a[3] + pad
}

pub(crate) fn strictly_inside(pts: &[[f64; 2]], poly: &[[f64; 2]], pad: f64) -> bool {
    pts.iter()
        .all(|&p| in_poly(p, poly) && poly_dist(p, poly) > pad)
        && !edges_cross(pts, poly)
}

pub(crate) fn strictly_outside(pts: &[[f64; 2]], poly: &[[f64; 2]], pad: f64) -> bool {
    pts.iter()
        .all(|&p| !in_poly(p, poly) && poly_dist(p, poly) > pad)
        && !edges_cross(pts, poly)
}

pub(crate) fn simplify_collinear(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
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
