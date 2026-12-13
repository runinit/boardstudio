//! Unified triangle + feature-edge mesh and shared 3D/2D geometry helpers.

use boardstudio_contracts::Vec3;

pub(crate) const PLANE_EPS: f64 = 1e-6;
pub(crate) const WELD_EPS: f64 = 1e-5;
pub(crate) const AREA_EPS: f64 = 1e-10;
pub(crate) type V3 = [f64; 3];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Tri {
    pub p: [V3; 3],
    pub n: [V3; 3],
    pub face_n: V3,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Edge {
    pub a: V3,
    pub b: V3,
    pub face_n: V3,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TriMesh {
    pub tris: Vec<Tri>,
    pub edges: Vec<Edge>,
}

impl TriMesh {
    pub(crate) fn push_tri(&mut self, p: [V3; 3], n: [V3; 3], face_n: V3) {
        let area = v_cross(v_sub(p[1], p[0]), v_sub(p[2], p[0]));
        let len2 = v_dot(area, area);
        if len2.is_nan() || len2 <= 1e-24 {
            return;
        }
        let (p, n) = if v_dot(area, face_n) < 0.0 {
            ([p[0], p[2], p[1]], [n[0], n[2], n[1]])
        } else {
            (p, n)
        };
        self.tris.push(Tri { p, n, face_n });
    }

    pub(crate) fn push_loop_edges(&mut self, pts: &[V3], face_n: V3) {
        for i in 0..pts.len() {
            self.edges.push(Edge {
                a: pts[i],
                b: pts[(i + 1) % pts.len()],
                face_n,
            });
        }
    }
}

pub(crate) fn v3(v: Vec3) -> V3 {
    [v.x, v.y, v.z]
}
pub(crate) fn vec3(p: V3) -> Vec3 {
    Vec3 {
        x: p[0],
        y: p[1],
        z: p[2],
    }
}
pub(crate) fn v_add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn v_sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn v_scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub(crate) fn v_dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn v_lerp(a: V3, b: V3, t: f64) -> V3 {
    v_add(a, v_scale(v_sub(b, a), t))
}
pub(crate) fn v_cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn normalize(v: V3) -> Option<V3> {
    let l = v_dot(v, v).sqrt();
    (l.is_finite() && l > 1e-12).then(|| v_scale(v, 1.0 / l))
}

/// Right-handed orthonormal basis `(u, v)` perpendicular to unit `n` (`u × v = n`).
pub(crate) fn orthonormal_frame(unit_n: V3) -> (V3, V3) {
    let seed = if unit_n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = normalize(v_cross(seed, unit_n)).unwrap_or(seed);
    (u, v_cross(unit_n, u))
}

pub(crate) fn project_2d(p: V3, origin: V3, u: V3, v: V3) -> [f64; 2] {
    let d = v_sub(p, origin);
    [v_dot(d, u), v_dot(d, v)]
}

pub(crate) fn lift_2d(uv: [f64; 2], origin: V3, u: V3, v: V3) -> V3 {
    v_add(origin, v_add(v_scale(u, uv[0]), v_scale(v, uv[1])))
}

pub(crate) fn signed_area_2d(pts: &[[f64; 2]]) -> f64 {
    let Some(&p0) = pts.first() else {
        return 0.0;
    };
    0.5 * (1..pts.len().saturating_sub(1))
        .map(|i| {
            (pts[i][0] - p0[0]) * (pts[i + 1][1] - p0[1])
                - (pts[i][1] - p0[1]) * (pts[i + 1][0] - p0[0])
        })
        .sum::<f64>()
}

pub(crate) fn orient_2d(ring: &mut [[f64; 2]], ccw: bool) {
    if (signed_area_2d(ring) > 0.0) != ccw {
        ring.reverse();
    }
}

pub(crate) fn polygon_normal(pts: &[V3]) -> Option<V3> {
    normalize((0..pts.len()).fold([0.0; 3], |acc, i| {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        [
            acc[0] + (a[1] - b[1]) * (a[2] + b[2]),
            acc[1] + (a[2] - b[2]) * (a[0] + b[0]),
            acc[2] + (a[0] - b[0]) * (a[1] + b[1]),
        ]
    }))
}

pub(crate) fn aabb_overlaps(pts: &[V3], lo: V3, hi: V3) -> bool {
    (0..3).all(|i| {
        let (mut b0, mut b1) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in pts {
            (b0, b1) = (b0.min(p[i]), b1.max(p[i]));
        }
        b0 <= hi[i] + PLANE_EPS && lo[i] <= b1 + PLANE_EPS
    })
}

pub(crate) fn clip_edges_outside(
    edges: &[Edge],
    hs: &[(V3, V3)],
    bbox: Option<(V3, V3)>,
    coinc_cos: f64,
) -> Vec<Edge> {
    let mut out = Vec::new();
    for e in edges {
        if bbox.is_some_and(|(lo, hi)| !aabb_overlaps(&[e.a, e.b], lo, hi)) {
            out.push(*e);
            continue;
        }
        let (mut a, mut b) = (e.a, e.b);
        for &(ho, hn) in hs {
            let (sa, sb) = (v_dot(v_sub(a, ho), hn), v_dot(v_sub(b, ho), hn));
            if (sa > PLANE_EPS && sb > PLANE_EPS)
                || (sa.abs() <= PLANE_EPS
                    && sb.abs() <= PLANE_EPS
                    && v_dot(e.face_n, hn) < coinc_cos)
            {
                out.push(Edge {
                    a,
                    b,
                    face_n: e.face_n,
                });
                break;
            }
            if sa <= PLANE_EPS && sb <= PLANE_EPS {
                continue;
            }
            let mid = v_lerp(a, b, sa / (sa - sb));
            let (keep, rem) = if sa > PLANE_EPS {
                ((a, mid), (mid, b))
            } else {
                ((mid, b), (a, mid))
            };
            out.push(Edge {
                a: keep.0,
                b: keep.1,
                face_n: e.face_n,
            });
            (a, b) = rem;
        }
    }
    out
}

pub(crate) type PolyVerts = Vec<(V3, V3)>;

/// Splits a convex `(position, normal)` polygon by plane `(origin, unit_n)` into `(sd >= 0, sd <= 0)`.
pub(crate) fn split_poly_halfspace(
    poly: &[(V3, V3)],
    origin: V3,
    unit_n: V3,
) -> (PolyVerts, PolyVerts) {
    let n = poly.len();
    let (mut out_ge, mut in_le) = (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
    let sds: Vec<f64> = poly
        .iter()
        .map(|&(p, _)| {
            let d = v_dot(v_sub(p, origin), unit_n);
            if d.abs() <= 1e-12 { 0.0 } else { d }
        })
        .collect();
    for i in 0..n {
        let ((pa, na), (pb, nb), sa, sb) = (poly[i], poly[(i + 1) % n], sds[i], sds[(i + 1) % n]);
        if sa >= 0.0 {
            out_ge.push((pa, na));
        }
        if sa <= 0.0 {
            in_le.push((pa, na));
        }
        if (sa > 0.0 && sb < 0.0) || (sa < 0.0 && sb > 0.0) {
            let t = sa / (sa - sb);
            let cut = (
                v_lerp(pa, pb, t),
                normalize(v_lerp(na, nb, t)).unwrap_or(na),
            );
            out_ge.push(cut);
            in_le.push(cut);
        }
    }
    (out_ge, in_le)
}
