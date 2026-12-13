//! Cylindrical cross-bore subtraction (`BodyOp::CrossBore`).

use std::f64::consts::{PI, TAU};

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;

use crate::PreviewOptions;
use crate::clip;
use crate::face::{
    AREA_EPS, Edge, PLANE_EPS, TriMesh, V3, WELD_EPS, aabb_overlaps, clip_edges_outside, lift_2d,
    normalize, orient_2d, orthonormal_frame, signed_area_2d, split_poly_halfspace, v_add, v_cross,
    v_dot, v_scale, v_sub,
};
use crate::triangulate;

/// Subtracts a finite cylindrical bore from `mesh` using half-space subtraction + sliced tube/caps.
pub(crate) fn cross_bore(
    mesh: &mut TriMesh,
    origin: V3,
    axis: V3,
    radius: f64,
    depth: f64,
    options: &PreviewOptions,
) -> Result<(), String> {
    if !origin.iter().chain(&axis).all(|v| v.is_finite())
        || !radius.is_finite()
        || radius <= 1e-6
        || !depth.is_finite()
        || depth <= 1e-6
    {
        return Err("CrossBore requires finite parameters with radius, depth > 1e-6 mm".into());
    }
    let unit_axis = normalize(axis).ok_or("CrossBore has zero or degenerate axis")?;
    if mesh.tris.is_empty() {
        return Ok(());
    }
    let n_seg = (options.cross_bore_segments as usize).max(3);
    let (u_bore, v_bore) = orthonormal_frame(unit_axis);
    let (d_chord, hw) = (
        radius * (PI / n_seg as f64).cos(),
        radius * (PI / n_seg as f64).sin(),
    );
    let end_p = v_add(origin, v_scale(unit_axis, depth));
    let pad = unit_axis.map(|c| radius * (1.0 - c * c).max(0.0).sqrt() + 1e-3);
    let (b_lo, b_hi) = (
        [0, 1, 2].map(|i| origin[i].min(end_p[i]) - pad[i]),
        [0, 1, 2].map(|i| origin[i].max(end_p[i]) + pad[i]),
    );
    if !mesh.tris.iter().any(|t| aabb_overlaps(&t.p, b_lo, b_hi)) {
        return Ok(());
    }
    let side_n: Vec<V3> = (0..n_seg)
        .map(|k| {
            let (s, c) = (TAU * (k as f64 + 0.5) / n_seg as f64).sin_cos();
            v_add(v_scale(u_bore, c), v_scale(v_bore, s))
        })
        .collect();
    let mut hs = vec![
        (
            v_sub(origin, v_scale(unit_axis, PLANE_EPS)),
            v_scale(unit_axis, -1.0),
        ),
        (end_p, unit_axis),
    ];
    hs.extend(
        side_n
            .iter()
            .map(|&n| (v_add(origin, v_scale(n, d_chord)), n)),
    );

    let mut local = mesh.clone();
    clip::clip_plane(&mut local, v_add(end_p, unit_axis), unit_axis)?;
    clip::clip_plane(
        &mut local,
        v_sub(origin, unit_axis),
        v_scale(unit_axis, -1.0),
    )?;
    let mut out = TriMesh {
        tris: Vec::with_capacity(mesh.tris.len()),
        edges: clip_edges_outside(&mesh.edges, &hs, Some((b_lo, b_hi)), -1.0 + 1e-6),
    };
    let push_poly = |p: &[(V3, V3)], fnm, o: &mut TriMesh| {
        for i in 1..p.len().saturating_sub(1) {
            o.push_tri(
                [p[0].0, p[i].0, p[i + 1].0],
                [p[0].1, p[i].1, p[i + 1].1],
                fnm,
            );
        }
    };
    for tri in &mesh.tris {
        if !aabb_overlaps(&tri.p, b_lo, b_hi) {
            out.tris.push(*tri);
            continue;
        }
        let mut poly: Vec<_> = (0..3).map(|i| (tri.p[i], tri.n[i])).collect();
        for &(ho, hn) in &hs {
            let (lo, hi) =
                poly.iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &(p, _)| {
                        let d = v_dot(v_sub(p, ho), hn);
                        (l.min(d), h.max(d))
                    });
            if lo > PLANE_EPS
                || (lo >= -PLANE_EPS && hi <= PLANE_EPS && v_dot(tri.face_n, hn) < -1.0 + 1e-6)
            {
                push_poly(&poly, tri.face_n, &mut out);
                break;
            }
            if hi <= PLANE_EPS {
                continue;
            }
            let (out_ge, in_le) = split_poly_halfspace(&poly, ho, hn);
            push_poly(&out_ge, tri.face_n, &mut out);
            poly = in_le;
            if poly.len() < 3 {
                break;
            }
        }
    }
    let quad = vec![vec![[-hw, 0.0], [hw, 0.0], [hw, depth], [-hw, depth]]];
    let disc: Vec<_> = (0..n_seg)
        .map(|k| {
            let (s, c) = (TAU * k as f64 / n_seg as f64).sin_cos();
            [radius * c, radius * s]
        })
        .collect();
    let mut emit_panel = |p_slice,
                          p_o,
                          u,
                          v,
                          sn,
                          face_n,
                          clip: &Vec<Vec<[f64; 2]>>,
                          tube: bool|
     -> Result<(), String> {
        let Ok(slice) = clip::slice_cap_2d(&local.tris, p_slice, u, v, sn) else {
            return Ok(());
        };
        if slice.is_empty() {
            return Ok(());
        }
        for raw in slice.overlay(clip, OverlayRule::Intersect, FillRule::NonZero) {
            let Some(mut outer) = raw.first().cloned() else {
                continue;
            };
            orient_2d(&mut outer, true);
            if outer.len() < 3 || signed_area_2d(&outer) <= AREA_EPS {
                continue;
            }
            let mut shape = vec![outer];
            for mut h in raw.into_iter().skip(1) {
                orient_2d(&mut h, false);
                if h.len() >= 3 && signed_area_2d(&h) < -AREA_EPS {
                    shape.push(h);
                }
            }
            let (verts, tris) = triangulate::tessellate_2d(&shape)?;
            let pts3: Vec<_> = verts.iter().map(|&uv| lift_2d(uv, p_o, u, v)).collect();
            let norms: Vec<_> = pts3
                .iter()
                .map(|&p| {
                    if !tube {
                        return face_n;
                    }
                    let d = v_sub(p, origin);
                    normalize(v_scale(
                        v_sub(d, v_scale(unit_axis, v_dot(d, unit_axis))),
                        -1.0,
                    ))
                    .unwrap_or(face_n)
                })
                .collect();
            for [ia, ib, ic] in tris {
                let idx = [ia as usize, ib as usize, ic as usize];
                out.push_tri(idx.map(|i| pts3[i]), idx.map(|i| norms[i]), face_n);
            }
            for ring in &shape {
                for i in 0..ring.len() {
                    let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                    if !tube
                        || ((a[0] + hw).abs().min((a[0] - hw).abs()) > WELD_EPS
                            || (b[0] + hw).abs().min((b[0] - hw).abs()) > WELD_EPS)
                    {
                        out.edges.push(Edge {
                            a: lift_2d(a, p_o, u, v),
                            b: lift_2d(b, p_o, u, v),
                            face_n,
                        });
                    }
                }
            }
        }
        Ok(())
    };
    for &m in &side_n {
        let (p, fnm) = (v_add(origin, v_scale(m, d_chord)), v_scale(m, -1.0));
        emit_panel(
            p,
            p,
            v_cross(unit_axis, fnm),
            unit_axis,
            m,
            fnm,
            &quad,
            true,
        )?;
    }
    let neg_ax = v_scale(unit_axis, -1.0);
    let mut rev_disc = disc.clone();
    rev_disc.reverse();
    emit_panel(
        v_add(end_p, v_scale(unit_axis, PLANE_EPS)),
        end_p,
        u_bore,
        v_scale(v_bore, -1.0),
        unit_axis,
        neg_ax,
        &vec![rev_disc],
        false,
    )?;
    emit_panel(
        v_sub(origin, v_scale(unit_axis, PLANE_EPS)),
        origin,
        u_bore,
        v_bore,
        neg_ax,
        unit_axis,
        &vec![disc],
        false,
    )?;
    *mesh = out;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{PreviewOptions, bands::test_support::*};
    use boardstudio_contracts::{BodyOp, Vec3};
    use std::f64::consts::PI;

    #[test]
    fn bores_and_graze_match_analytic_volumes() {
        let pt = |x, y, z| Vec3 { x, y, z };
        let wall = |depth, axis, origin| {
            vec![
                extrude(rect(0.0, 0.0, 20.0, 4.0), vec![], 0.0, 20.0),
                BodyOp::CrossBore {
                    id: "b".into(),
                    origin,
                    axis,
                    radius: 1.5,
                    depth,
                    semantic: None,
                },
            ]
        };
        assert_solid(
            &mesh(wall(6.0, pt(0.0, 1.0, 0.0), pt(10.0, 0.0, 10.0))),
            1600.0 - PI * 2.25 * 4.0,
            5e-3,
        );
        assert_solid(
            &mesh(wall(2.5, pt(0.0, 1.0, 0.0), pt(10.0, 0.0, 10.0))),
            1600.0 - PI * 2.25 * 2.5,
            5e-3,
        );
        let ang = 30.0_f64.to_radians();
        let axis = pt(ang.sin(), ang.cos(), 0.0);
        assert_solid(
            &mesh(wall(
                10.0,
                axis,
                pt(8.0 - 2.0 * axis.x / axis.y, -2.0, 10.0),
            )),
            1600.0 - PI * 2.25 * (4.0 / ang.cos()),
            5e-3,
        );
        let graze = vec![
            BodyOp::UnionCylinder {
                id: "c".into(),
                at: v2(0.0, 0.0),
                radius: 8.0,
                z_min: 0.0,
                z_max: 10.0,
                semantic: None,
            },
            BodyOp::CrossBore {
                id: "s".into(),
                origin: pt(9.08, -6.0, 5.0),
                axis: pt(0.0, 1.0, 0.05),
                radius: 1.1,
                depth: 12.0,
                semantic: None,
            },
        ];
        assert!(
            crate::mesh_body(&body(graze, Default::default()), &PreviewOptions::default()).is_ok()
        );
    }
}
