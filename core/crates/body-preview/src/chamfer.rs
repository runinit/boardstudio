//! Mesh-level 45-degree perimeter chamfer (`BodyOp::PerimeterChamfer`) for flat and sloped caps.

use std::collections::HashMap;

use crate::PreviewOptions;
use crate::clip;
use crate::face::{
    AREA_EPS, Edge, PLANE_EPS, Tri, TriMesh, V3, normalize, polygon_normal, signed_area_2d,
    split_poly_halfspace, v_add, v_dot, v_lerp, v_scale, v_sub,
};
use crate::inset::{
    PolygonInset, box_hit, box2, in_poly, inset_ccw_polygon, poly_dist, seg_dist,
    simplify_collinear, strictly_inside, strictly_outside,
};
use crate::{rings, triangulate};

const XY_MATCH_EPS: f64 = 5e-4;
const DIST_EPS: f64 = 1e-4;

struct CapRegion {
    orig: Vec<[f64; 2]>,
    aabb: [f64; 4],
    holes: Vec<Vec<[f64; 2]>>,
    inset: PolygonInset,
}

fn z_on_plane(o: V3, n: V3, x: f64, y: f64) -> f64 {
    if n[0] == 0.0 && n[1] == 0.0 {
        o[2]
    } else {
        (v_dot(o, n) - x * n[0] - y * n[1]) / n[2]
    }
}

fn select_cap(
    tris: &[Tri],
    id: &str,
    top: bool,
    target_normal: Option<V3>,
) -> Result<(V3, V3, Vec<bool>), String> {
    let err = |w: &str| format!("PerimeterChamfer '{id}': {w}");
    let (dir, tol) = match target_normal {
        Some(raw) => {
            if !raw.into_iter().all(f64::is_finite) {
                return Err(err("target_normal must be finite"));
            }
            let d = normalize(raw).ok_or_else(|| err("target_normal must be non-zero"))?;
            if (top && d[2] <= 0.5) || (!top && d[2] >= -0.5) {
                return Err(err("target_normal z mismatches cap hemisphere"));
            }
            (d, 1e-4)
        }
        None => ([0.0, 0.0, if top { 1.0 } else { -1.0 }], 1e-6),
    };
    let max_d = |t: &Tri| {
        v_dot(t.p[0], dir)
            .max(v_dot(t.p[1], dir))
            .max(v_dot(t.p[2], dir))
    };
    let d_ext = tris.iter().map(max_d).fold(f64::NEG_INFINITY, f64::max);
    let seed = tris
        .iter()
        .enumerate()
        .filter(|(_, t)| v_dot(t.face_n, dir) >= 1.0 - tol)
        .map(|(i, t)| (max_d(t), i))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|&(d, _)| d >= d_ext - DIST_EPS)
        .map(|(_, i)| i)
        .ok_or_else(|| err("no exterior cap face found"))?;
    let n_cap = normalize(tris[seed].face_n)
        .filter(|n| if top { n[2] > 0.5 } else { n[2] < -0.5 })
        .ok_or_else(|| err("cap normal is invalid"))?;
    let cap_o = tris[seed].p[0];
    let is_cap = tris
        .iter()
        .map(|t| {
            v_dot(t.face_n, n_cap) >= 1.0 - 1e-6
                && t.p
                    .iter()
                    .all(|&p| v_dot(v_sub(p, cap_o), n_cap).abs() <= DIST_EPS)
        })
        .collect();
    Ok((cap_o, n_cap, is_cap))
}

fn collect_regions(
    tris: &[Tri],
    is_cap: &[bool],
    n_cap: V3,
    id: &str,
    size: f64,
) -> Result<Vec<CapRegion>, String> {
    let err = |w: &str| format!("PerimeterChamfer '{id}': {w}");
    let qkey = |p: V3| [(p[0] * 1e9).round() as i64, (p[1] * 1e9).round() as i64];
    let (mut raw, mut open) = (Vec::new(), HashMap::<_, Vec<usize>>::new());
    for (tri, _) in tris.iter().zip(is_cap).filter(|(_, c)| **c) {
        for k in 0..3 {
            let (p0, p1) = (tri.p[k], tri.p[(k + 1) % 3]);
            let (a, b) = if n_cap[2] > 0.0 { (p1, p0) } else { (p0, p1) };
            let (ka, kb) = (qkey(a), qkey(b));
            if ka != kb {
                if let Some(idx) = open.get_mut(&(kb, ka)).and_then(Vec::pop) {
                    raw[idx] = None;
                } else {
                    open.entry((ka, kb)).or_default().push(raw.len());
                    raw.push(Some((a, b)));
                }
            }
        }
    }
    let segs: Vec<_> = raw.into_iter().flatten().collect();
    let loops = clip::assemble_2d_loops(&segs, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])?;
    let (mut outers, mut holes) = (Vec::new(), Vec::new());
    for r in loops {
        let r = simplify_collinear(r);
        let area = signed_area_2d(&r);
        if area > AREA_EPS {
            let inset = inset_ccw_polygon(&r, size).map_err(|e| err(&e))?;
            outers.push((
                area,
                CapRegion {
                    aabb: box2(&r),
                    orig: r,
                    holes: Vec::new(),
                    inset,
                },
            ));
        } else if area < -AREA_EPS {
            holes.push(r);
        }
    }
    if outers.is_empty() {
        return Err(err("cap has no outer boundary loop"));
    }
    for h in holes {
        let host = outers
            .iter_mut()
            .filter(|(_, r)| in_poly(h[0], &r.orig))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .ok_or_else(|| err("cap hole lacks enclosing outer loop"))?;
        if !strictly_inside(&h, &host.1.inset.points, DIST_EPS) {
            return Err(err("chamfer encroaches on interior cavity or opening"));
        }
        host.1.holes.push(h);
    }
    Ok(outers.into_iter().map(|(_, r)| r).collect())
}

fn match_wall(tri: &Tri, regions: &[CapRegion]) -> Option<usize> {
    if tri.face_n[2].abs() > 1e-3 {
        return None;
    }
    let tbox = box2(&tri.p.map(|p| [p[0], p[1]]));
    let (mut a, mut b, mut best2) = (tri.p[0], tri.p[1], -1.0_f64);
    for k in 0..3 {
        let (p, q) = (tri.p[k], tri.p[(k + 1) % 3]);
        let l2 = (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2);
        if l2 > best2 {
            (a, b, best2) = (p, q, l2);
        }
    }
    let mid = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
    regions.iter().position(|r| {
        box_hit(tbox, r.aabb, XY_MATCH_EPS)
            && tri
                .p
                .iter()
                .all(|&p| poly_dist([p[0], p[1]], &r.orig) <= XY_MATCH_EPS)
            && (0..r.orig.len()).any(|i| {
                let (ea, eb) = (r.orig[i], r.orig[(i + 1) % r.orig.len()]);
                let (dx, dy) = (eb[0] - ea[0], eb[1] - ea[1]);
                let l = dx.hypot(dy);
                l > 1e-12
                    && seg_dist(mid, ea, eb) <= XY_MATCH_EPS
                    && (dy / l) * tri.face_n[0] + (-dx / l) * tri.face_n[1] > 0.5
            })
    })
}

fn emit_bevel(
    reg: &CapRegion,
    cap_o: V3,
    n_cap: V3,
    dz: f64,
    top: bool,
    crease: f64,
    out: &mut TriMesh,
) -> Result<(), String> {
    let mut xy_loops = vec![reg.inset.points.clone()];
    xy_loops.extend(reg.holes.iter().cloned());
    let (verts, tris) = triangulate::tessellate_2d(&xy_loops)?;
    let lift = |p: [f64; 2], z_off| [p[0], p[1], z_on_plane(cap_o, n_cap, p[0], p[1]) + z_off];
    for [a, b, c] in tris {
        out.push_tri(
            [a, b, c].map(|i| lift(verts[i as usize], 0.0)),
            [n_cap; 3],
            n_cap,
        );
    }
    let m = reg.orig.len();
    let seam: Vec<V3> = reg.orig.iter().map(|&p| lift(p, dz)).collect();
    let cap_v: Vec<V3> = reg.inset.points.iter().map(|&p| lift(p, 0.0)).collect();
    let smooth: Vec<bool> = (0..m)
        .map(|i| {
            let (p, c, q) = (
                reg.orig[(i + m - 1) % m],
                reg.orig[i],
                reg.orig[(i + 1) % m],
            );
            let (ax, ay, bx, by) = (c[0] - p[0], c[1] - p[1], q[0] - c[0], q[1] - c[1]);
            (ax * by - ay * bx).atan2(ax * bx + ay * by).abs() <= crease
        })
        .collect();
    let seg_n: Vec<Option<V3>> = (0..m)
        .map(|i| {
            let j = (i + 1) % m;
            let (s, e) = reg.inset.edge_spans[i];
            let n = if s != e {
                polygon_normal(&[seam[i], seam[j], cap_v[e], cap_v[s]])
            } else {
                polygon_normal(&[seam[i], seam[j], cap_v[s]])
            };
            if top { n } else { n.map(|v| v_scale(v, -1.0)) }
        })
        .collect();
    let vn: Vec<Option<V3>> = (0..m)
        .map(|i| {
            smooth[i]
                .then(|| normalize(v_add(seg_n[(i + m - 1) % m]?, seg_n[i]?)))
                .flatten()
        })
        .collect();
    for i in 0..m {
        let Some(face_n) = seg_n[i] else { continue };
        let j = (i + 1) % m;
        let (s, e) = reg.inset.edge_spans[i];
        let (p0, p1, q0, q1) = (seam[i], seam[j], cap_v[s], cap_v[e]);
        let (ni, nj) = (vn[i].unwrap_or(face_n), vn[j].unwrap_or(face_n));
        if s != e {
            out.push_tri([p0, p1, q1], [ni, nj, nj], face_n);
            out.push_tri([p0, q1, q0], [ni, nj, ni], face_n);
        } else {
            out.push_tri([p0, p1, q0], [ni, nj, face_n], face_n);
        }
        for (a, b, ok) in [
            (q0, q1, s != e),
            (p0, p1, true),
            (p0, q0, !smooth[i]),
            (p1, q1, !smooth[j]),
        ] {
            if ok {
                out.edges.push(Edge { a, b, face_n });
            }
        }
    }
    Ok(())
}

/// Applies a 45-degree perimeter chamfer directly onto the target extreme cap of `mesh`.
pub(crate) fn chamfer_mesh_cap(
    mesh: &mut TriMesh,
    id: &str,
    size: f64,
    top: bool,
    target_normal: Option<V3>,
    options: &PreviewOptions,
) -> Result<(), String> {
    let err = |w: &str| format!("PerimeterChamfer '{id}': {w}");
    if !size.is_finite() || size <= 1e-9 || mesh.tris.is_empty() {
        return Err(err("invalid chamfer size or empty body"));
    }
    let (cap_o, n_cap, is_cap) = select_cap(&mesh.tris, id, top, target_normal)?;
    let regions = collect_regions(&mesh.tris, &is_cap, n_cap, id, size)?;
    let dz = if top { -size } else { size };
    let shifted_o = [cap_o[0], cap_o[1], cap_o[2] + dz];
    let shifted_eps = v_sub(shifted_o, v_scale(n_cap, DIST_EPS));
    let sd_shift = |p: V3| v_dot(v_sub(p, shifted_o), n_cap);
    let mut out = TriMesh::default();
    out.tris.reserve(mesh.tris.len());
    let mut wall_hits = vec![0usize; regions.len()];
    for (tri, _) in mesh.tris.iter().zip(&is_cap).filter(|(_, c)| !**c) {
        let [s0, s1, s2] = tri.p.map(sd_shift);
        let max_sd = s0.max(s1).max(s2);
        if max_sd < -DIST_EPS {
            out.tris.push(*tri);
            continue;
        }
        let pv = [0, 1, 2].map(|k| (tri.p[k], tri.n[k]));
        if let Some(r_idx) = match_wall(tri, &regions) {
            wall_hits[r_idx] += 1;
            if max_sd <= PLANE_EPS {
                out.tris.push(*tri);
            } else {
                let (_, kept) = split_poly_halfspace(&pv, shifted_o, n_cap);
                for k in 1..kept.len().saturating_sub(1) {
                    let idx = [0, k, k + 1];
                    out.push_tri(idx.map(|i| kept[i].0), idx.map(|i| kept[i].1), tri.face_n);
                }
            }
            continue;
        }
        let (ge, _) = split_poly_halfspace(&pv, shifted_eps, n_cap);
        if ge.len() >= 3 {
            let xy: Vec<[f64; 2]> = ge.iter().map(|&(p, _)| [p[0], p[1]]).collect();
            let pbox = box2(&xy);
            for r in regions.iter().filter(|r| box_hit(pbox, r.aabb, DIST_EPS)) {
                if !strictly_inside(&xy, &r.inset.points, DIST_EPS)
                    && !strictly_outside(&xy, &r.orig, DIST_EPS)
                {
                    return Err(err("adjacent wall or feature conflicts with chamfer"));
                }
            }
        }
        out.tris.push(*tri);
    }
    if wall_hits.contains(&0) {
        return Err(err("missing vertical exterior wall along cap"));
    }
    for &edge in &mesh.edges {
        let (sa, sb) = (sd_shift(edge.a), sd_shift(edge.b));
        if sa <= PLANE_EPS && sb <= PLANE_EPS {
            out.edges.push(edge);
        } else if regions.iter().any(|r| {
            poly_dist([edge.a[0], edge.a[1]], &r.orig) <= XY_MATCH_EPS
                && poly_dist([edge.b[0], edge.b[1]], &r.orig) <= XY_MATCH_EPS
        }) {
            if sa < -PLANE_EPS || sb < -PLANE_EPS {
                let mid = v_lerp(edge.a, edge.b, sa / (sa - sb));
                let (a, b) = if sa <= 0.0 {
                    (edge.a, mid)
                } else {
                    (mid, edge.b)
                };
                out.edges.push(Edge { a, b, ..edge });
            }
        } else {
            out.edges.push(edge);
        }
    }
    let crease = rings::crease_turn(options);
    for reg in &regions {
        emit_bevel(reg, cap_o, n_cap, dz, top, crease, &mut out)?;
    }
    *mesh = out;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::bands::test_support::*;
    use crate::{PreviewOptions, mesh_body};
    use boardstudio_contracts::{BodyOp, Pose3, Vec3};
    use std::f64::consts::PI;

    fn vec(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3 { x, y, z }
    }

    fn chamfer(id: &str, size: f64, top: bool, target_normal: Option<Vec3>) -> BodyOp {
        BodyOp::PerimeterChamfer {
            id: id.into(),
            size,
            top,
            target_normal,
            semantic: None,
        }
    }

    fn wedge_normal(deg: f64) -> Vec3 {
        let rad = deg.to_radians();
        vec(0.0, -rad.sin(), -rad.cos())
    }

    #[test]
    fn tilted_bottom_chamfer_solid_volume_bbox_holes_and_tight_corners() {
        let n = wedge_normal(6.0);
        let angle = 6.0_f64.to_radians();
        let z_mid = 2.0 - 15.0 * angle.tan();
        let unchamfered_vol = 40.0 * 30.0 * (12.0 - z_mid);
        let s = 0.8;
        let bevel_vol = (40.0 + 30.0) * s * s - 4.0 / 3.0 * s * s * s;

        let plain = mesh(vec![
            extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], -5.0, 12.0),
            BodyOp::ClipPlane {
                id: "w".into(),
                origin: vec(0.0, 0.0, 2.0),
                normal: n,
                semantic: None,
            },
            chamfer("cb", s, false, Some(n)),
        ]);
        assert_solid(&plain, unchamfered_vol - bevel_vol, 1e-4);
        assert_bbox(
            &plain,
            [0.0, 0.0, 2.0 - (30.0 - s) * angle.tan()],
            [40.0, 30.0, 12.0],
        );
        assert_eq!(edge_count(&plain), 20);

        let hole_base_ops = vec![
            extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], -5.0, 12.0),
            BodyOp::SubtractCylinder {
                id: "h".into(),
                at: v2(20.0, 15.0),
                radius: 2.0,
                z_min: -5.0,
                z_max: 12.0,
                semantic: None,
            },
            BodyOp::SubtractCone {
                id: "c".into(),
                at: v2(20.0, 15.0),
                r_bottom: 3.0,
                r_top: 2.0,
                z_min: z_mid - 1.0,
                z_max: z_mid + 1.0,
                semantic: None,
            },
            BodyOp::ClipPlane {
                id: "w".into(),
                origin: vec(0.0, 0.0, 2.0),
                normal: n,
                semantic: None,
            },
        ];
        let unchamfered_hole = mesh(hole_base_ops.clone());
        let unchamfered_hole_vol: f64 = unchamfered_hole
            .positions
            .chunks(9)
            .map(|ch| {
                let p = |k: usize| [0, 1, 2].map(|i| f64::from(ch[k * 3 + i]));
                let (a, b, c) = (p(0), p(1), p(2));
                (a[0] * (b[1] * c[2] - b[2] * c[1])
                    + a[1] * (b[2] * c[0] - b[0] * c[2])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
                    / 6.0
            })
            .sum();
        let mut with_hole_ops = hole_base_ops;
        with_hole_ops.push(chamfer("cb", s, false, Some(n)));
        assert_solid(&mesh(with_hole_ops), unchamfered_hole_vol - bevel_vol, 5e-4);

        let rounded = mesh(vec![
            extrude(rounded_rect(0.0, 0.0, 40.0, 30.0, 0.5), vec![], -5.0, 12.0),
            BodyOp::SubtractPrism {
                id: "pocket".into(),
                ring: rect(10.0, 10.0, 30.0, 20.0),
                z_min: 11.5,
                z_max: 12.0,
                semantic: None,
            },
            BodyOp::ClipPlane {
                id: "w".into(),
                origin: vec(0.0, 0.0, 2.0),
                normal: n,
                semantic: None,
            },
            chamfer("ct", 1.0, true, None),
            chamfer("cb", 1.0, false, Some(n)),
        ]);
        let r_area = 40.0 * 30.0 - (4.0 - PI) * 0.25;
        let expected_rounded =
            r_area * (12.0 - z_mid) - 200.0 * 0.5 - 2.0 * ((40.0 + 30.0) - 4.0 / 3.0);
        assert_solid(&rounded, expected_rounded, 5e-3);
    }

    #[test]
    fn chamfer_mesh_cap_rejects_invalid_inputs() {
        let n = wedge_normal(8.0);
        let base_wedged = vec![
            extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], -5.0, 12.0),
            BodyOp::ClipPlane {
                id: "w".into(),
                origin: vec(0.0, 0.0, 2.0),
                normal: n,
                semantic: None,
            },
        ];
        let cases: Vec<(&str, Vec<BodyOp>)> = vec![
            ("no target_normal on tilted cap", {
                let mut ops = base_wedged.clone();
                ops.push(chamfer("cb", 0.5, false, None));
                ops
            }),
            ("oversized collapses contour", {
                let mut ops = base_wedged.clone();
                ops.push(chamfer("cb", 20.0, false, Some(n)));
                ops
            }),
            (
                "exceeds wall height",
                vec![
                    extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], -5.0, 2.0),
                    BodyOp::ClipPlane {
                        id: "w".into(),
                        origin: vec(0.0, 0.0, 0.5),
                        normal: n,
                        semantic: None,
                    },
                    chamfer("cb", 3.0, false, Some(n)),
                ],
            ),
            (
                "exact wall height equal to size",
                vec![
                    extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], 0.0, 2.0),
                    BodyOp::ClipPlane {
                        id: "w".into(),
                        origin: vec(0.0, 0.0, 1.0),
                        normal: wedge_normal(0.0),
                        semantic: None,
                    },
                    chamfer("cb", 1.0, false, Some(wedge_normal(0.0))),
                ],
            ),
            (
                "interior hole encroachment",
                vec![
                    extrude(
                        rect(0.0, 0.0, 40.0, 30.0),
                        vec![rect(1.0, 1.0, 39.0, 29.0)],
                        -5.0,
                        12.0,
                    ),
                    BodyOp::ClipPlane {
                        id: "w".into(),
                        origin: vec(0.0, 0.0, 2.0),
                        normal: n,
                        semantic: None,
                    },
                    chamfer("cb", 1.2, false, Some(n)),
                ],
            ),
            ("wrong hemisphere bottom", {
                let mut ops = base_wedged.clone();
                ops.push(chamfer("cb", 0.5, false, Some(vec(0.0, 0.0, 1.0))));
                ops
            }),
            ("wrong hemisphere top", {
                let mut ops = base_wedged.clone();
                ops.push(chamfer("ct", 0.5, true, Some(n)));
                ops
            }),
            ("near vertical target_normal", {
                let mut ops = base_wedged.clone();
                ops.push(chamfer("cb", 0.5, false, Some(vec(1.0, 0.0, -0.1))));
                ops
            }),
            ("non-vertical adjacent wall via double chamfer", {
                let mut ops = base_wedged;
                ops.push(chamfer("cb1", 0.5, false, Some(n)));
                ops.push(chamfer("cb2", 0.5, false, Some(n)));
                ops
            }),
            (
                "non-vertical side clip touching cap",
                vec![
                    extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], 0.0, 12.0),
                    BodyOp::ClipPlane {
                        id: "side".into(),
                        origin: vec(38.0, 0.0, 12.0),
                        normal: vec(1.0, 0.0, -0.5),
                        semantic: None,
                    },
                    chamfer("ct", 1.0, true, None),
                ],
            ),
        ];
        for (label, ops) in cases {
            assert!(
                mesh_body(&body(ops, Pose3::IDENTITY), &PreviewOptions::default()).is_err(),
                "expected error for {label}"
            );
        }
    }
}
