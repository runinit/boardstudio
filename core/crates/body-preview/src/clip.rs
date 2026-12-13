//! Half-space planar clipping (`BodyOp::ClipPlane`) and planar cross-section loop slicing.

use std::f64::consts::PI;

use crate::face::{
    AREA_EPS, PLANE_EPS, Tri, TriMesh, V3, WELD_EPS, clip_edges_outside, lift_2d, normalize,
    orthonormal_frame, project_2d, signed_area_2d, split_poly_halfspace, v_cross, v_dot, v_scale,
    v_sub,
};
use crate::triangulate;

fn slice_tris(
    tris: &[Tri],
    origin: V3,
    unit_n: V3,
    mut out: Option<&mut TriMesh>,
) -> Vec<(V3, V3)> {
    let mut segs = Vec::new();
    for tri in tris {
        let sds = tri.p.map(|p| {
            let d = v_dot(v_sub(p, origin), unit_n);
            if d.abs() <= 1e-12 { 0.0 } else { d }
        });
        let (lo, hi) = (
            sds[0].min(sds[1]).min(sds[2]),
            sds[0].max(sds[1]).max(sds[2]),
        );
        if lo == 0.0 && hi == 0.0 {
            if v_dot(tri.face_n, unit_n) > 0.0 {
                if let Some(m) = out.as_deref_mut() {
                    m.tris.push(*tri);
                }
                segs.extend([
                    (tri.p[0], tri.p[1]),
                    (tri.p[1], tri.p[2]),
                    (tri.p[2], tri.p[0]),
                ]);
            }
        } else if hi <= 0.0 {
            if let Some(m) = out.as_deref_mut() {
                m.tris.push(*tri);
            }
            for i in 0..3 {
                if sds[i] == 0.0 && sds[(i + 1) % 3] == 0.0 {
                    segs.push((tri.p[i], tri.p[(i + 1) % 3]));
                }
            }
        } else if lo < 0.0 {
            let (_, kept) =
                split_poly_halfspace(&[0, 1, 2].map(|i| (tri.p[i], tri.n[i])), origin, unit_n);
            if let Some(m) = out.as_deref_mut() {
                for i in 1..kept.len().saturating_sub(1) {
                    m.push_tri(
                        [kept[0].0, kept[i].0, kept[i + 1].0],
                        [kept[0].1, kept[i].1, kept[i + 1].1],
                        tri.face_n,
                    );
                }
            }
            for i in 0..kept.len() {
                let (a, b) = (kept[i].0, kept[(i + 1) % kept.len()].0);
                if v_dot(v_sub(a, origin), unit_n).abs() <= 1e-12
                    && v_dot(v_sub(b, origin), unit_n).abs() <= 1e-12
                {
                    segs.push((a, b));
                }
            }
        }
    }
    segs
}

/// Keeps `dot(p - origin, normal) <= 0` on `mesh` and caps the cut with `lyon_tessellation`.
pub(crate) fn clip_plane(mesh: &mut TriMesh, origin: V3, normal: V3) -> Result<(), String> {
    if !origin.iter().chain(&normal).all(|v| v.is_finite()) {
        return Err("ClipPlane has non-finite origin or normal".into());
    }
    let unit_n = normalize(normal).ok_or("ClipPlane has zero or degenerate normal")?;
    if mesh.tris.is_empty() {
        return Ok(());
    }
    let (lo, hi) =
        mesh.tris
            .iter()
            .flat_map(|t| t.p)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| {
                let d = v_dot(v_sub(p, origin), unit_n);
                (l.min(d), h.max(d))
            });
    if lo >= -PLANE_EPS {
        mesh.tris.clear();
        mesh.edges.clear();
        return Ok(());
    }
    if hi <= PLANE_EPS {
        return Ok(());
    }
    let mut out = TriMesh {
        tris: Vec::with_capacity(mesh.tris.len()),
        edges: clip_edges_outside(&mesh.edges, &[(origin, v_scale(unit_n, -1.0))], None, 0.0),
    };
    let segs = slice_tris(&mesh.tris, origin, unit_n, Some(&mut out));
    let (u, v) = orthonormal_frame(unit_n);
    let cap = assemble_2d_loops(&segs, origin, u, v)?;
    if !cap.is_empty() {
        triangulate::emit_planar_loops(&cap, origin, u, v, unit_n, &mut out)?;
        for ring in &cap {
            let pts: Vec<_> = ring.iter().map(|&uv| lift_2d(uv, origin, u, v)).collect();
            out.push_loop_edges(&pts, unit_n);
        }
    }
    *mesh = out;
    Ok(())
}

/// Slices `tris` at plane `(origin, unit_n)` and returns closed 2D loops in `(u, v)` (CCW outer, CW holes).
pub(crate) fn slice_cap_2d(
    tris: &[Tri],
    origin: V3,
    u: V3,
    v: V3,
    unit_n: V3,
) -> Result<Vec<Vec<[f64; 2]>>, String> {
    let mut loops = assemble_2d_loops(&slice_tris(tris, origin, unit_n, None), origin, u, v)?;
    if v_dot(v_cross(u, v), unit_n) < 0.0 {
        loops.iter_mut().for_each(|r| r.reverse());
    }
    Ok(loops)
}

pub(crate) fn assemble_2d_loops(
    segs: &[(V3, V3)],
    origin: V3,
    u_d: V3,
    v_d: V3,
) -> Result<Vec<Vec<[f64; 2]>>, String> {
    if segs.is_empty() {
        return Ok(Vec::new());
    }
    let (w2, mut pts) = (WELD_EPS * WELD_EPS, Vec::<[f64; 2]>::new());
    let mut intern = |p: [f64; 2]| {
        let mut best = (usize::MAX, w2);
        for (i, q) in pts.iter().enumerate() {
            let d2 = (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2);
            if d2 <= best.1 {
                best = (i, d2);
            }
        }
        if best.0 != usize::MAX {
            return best.0;
        }
        pts.push(p);
        pts.len() - 1
    };
    let raw: Vec<_> = segs
        .iter()
        .map(|&(a, b)| {
            (
                intern(project_2d(a, origin, u_d, v_d)),
                intern(project_2d(b, origin, u_d, v_d)),
            )
        })
        .filter(|&(a, b)| a != b)
        .collect();
    let mut edges = Vec::<(usize, usize)>::new();
    let mut add = |u: usize, v: usize| {
        if let Some(p) = edges.iter().position(|&e| e == (v, u)) {
            edges.swap_remove(p);
        } else {
            edges.push((u, v));
        }
    };
    for (ia, ib) in raw {
        let (a, b) = (pts[ia], pts[ib]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len2 = dx * dx + dy * dy;
        if len2 <= w2 {
            continue;
        }
        let mut splits = Vec::new();
        for (k, &p) in pts.iter().enumerate() {
            if k == ia || k == ib {
                continue;
            }
            let (px, py) = (p[0] - a[0], p[1] - a[1]);
            let t = (px * dx + py * dy) / len2;
            if t > 0.0
                && t < 1.0
                && (px - t * dx).powi(2) + (py - t * dy).powi(2) <= w2
                && px * px + py * py > w2
                && (p[0] - b[0]).powi(2) + (p[1] - b[1]).powi(2) > w2
            {
                splits.push((t, k));
            }
        }
        splits.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut prev = ia;
        for (_, m) in splits {
            add(prev, m);
            prev = m;
        }
        add(prev, ib);
    }
    let total = edges.len();
    let mut adj = vec![Vec::new(); pts.len()];
    for &(u, v) in &edges {
        adj[v].push(u);
    }
    let mut loops = Vec::new();
    while let Some(start_v) = adj.iter().position(|v| !v.is_empty()) {
        let (mut ring, mut cur_v, mut pd) = (Vec::new(), start_v, [1.0, 0.0]);
        loop {
            if ring.len() > total {
                return Err("loop overflow during cap chaining".into());
            }
            ring.push(pts[cur_v]);
            let cands = &mut adj[cur_v];
            if cands.is_empty() {
                return Err("open edge chain during cap assembly".into());
            }
            let mut pick = 0;
            if ring.len() > 1 && cands.len() > 1 {
                let mut best = f64::INFINITY;
                for (i, &c) in cands.iter().enumerate() {
                    let (dx, dy) = (pts[c][0] - pts[cur_v][0], pts[c][1] - pts[cur_v][1]);
                    let (s, cs) = (pd[0] * dy - pd[1] * dx, pd[0] * dx + pd[1] * dy);
                    let ang = if s.abs() <= 1e-12 && cs < 0.0 {
                        PI
                    } else {
                        s.atan2(cs)
                    };
                    if ang < best {
                        (best, pick) = (ang, i);
                    }
                }
            }
            let next_v = cands.remove(pick);
            let (dx, dy) = (
                pts[next_v][0] - pts[cur_v][0],
                pts[next_v][1] - pts[cur_v][1],
            );
            let l = dx.hypot(dy);
            pd = if l <= 1e-12 {
                [1.0, 0.0]
            } else {
                [dx / l, dy / l]
            };
            cur_v = next_v;
            if cur_v == start_v {
                break;
            }
        }
        if ring.len() >= 3 && signed_area_2d(&ring).abs() > AREA_EPS {
            loops.push(ring);
        }
    }
    Ok(loops)
}

#[cfg(test)]
mod tests {
    use crate::bands::test_support::*;
    use crate::{PreviewOptions, mesh_body};
    use boardstudio_contracts::{BodyOp, Pose3, Vec3};

    #[test]
    fn oblique_and_coincident_clips_stay_closed() {
        let v = |x, y, z| Vec3 { x, y, z };
        let cp = |o, n| BodyOp::ClipPlane {
            id: "c".into(),
            origin: o,
            normal: n,
            semantic: None,
        };
        assert_solid(
            &mesh(vec![
                extrude(rect(0.0, 0.0, 10.0, 20.0), vec![], 0.0, 10.0),
                cp(v(5.0, 0.0, 4.0), v(0.0, -0.25, 1.0)),
            ]),
            1300.0,
            5e-3,
        );
        assert_solid(
            &mesh(vec![
                extrude(rect(0.0, 0.0, 10.0, 10.0), vec![], 0.0, 5.0),
                BodyOp::UnionPrism {
                    id: "t".into(),
                    ring: rect(5.0, 0.0, 10.0, 10.0),
                    z_min: 5.0,
                    z_max: 10.0,
                    allow_exterior: false,
                    semantic: None,
                },
                cp(v(0.0, 0.0, 5.0), v(0.0, 0.0, 1.0)),
            ]),
            500.0,
            1e-4,
        );
        assert!(
            mesh_body(
                &body(
                    vec![
                        extrude(rect(0.0, 0.0, 10.0, 10.0), vec![], 0.0, 10.0),
                        cp(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0))
                    ],
                    Pose3::IDENTITY
                ),
                &PreviewOptions::default()
            )
            .unwrap()
            .positions
            .is_empty()
        );
    }
}
