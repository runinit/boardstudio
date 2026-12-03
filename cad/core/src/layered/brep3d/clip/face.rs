//! Transverse face clipping against the half-space plane.
use super::super::{eval_edge_use_point, group_planar_loops, plane_basis, wrap_angle};
use super::cap::chain_directed_loops;
use super::edge::{append_directed, edge_midpoint_tangent};
use super::types::{ClipBuilder, ClipPlane, ClippedEdge};
use crate::layered::brep::{EdgeCurve, EdgeUse, Face, Point3, Topology, Vector3};
use cgmath::InnerSpace;
use std::collections::HashMap;
use std::f64::consts::PI;

pub(super) fn clip_planar_face(
    face: &Face,
    (f_origin, u, v): (Point3, Vector3, Vector3),
    edge_results: &[ClippedEdge],
    builder: &mut ClipBuilder,
    plane: ClipPlane,
) -> Result<Vec<Face>, String> {
    let ClipPlane { origin, unit_n } = plane;
    let (u_hat, v_hat, n_hat) = plane_basis(u, v)?;
    let line_cross = n_hat.cross(unit_n);
    let line_len = line_cross.magnitude();
    if line_len <= 1e-12 {
        return Ok(Vec::new());
    }
    let d_line = line_cross / line_len;

    let mut kept_uses = Vec::new();
    for ring in &face.rings {
        for &eu in ring {
            match &edge_results[eu.index] {
                ClippedEdge::Discarded => {}
                ClippedEdge::Kept(idx) => kept_uses.push(EdgeUse {
                    index: *idx,
                    forward: eu.forward,
                }),
                ClippedEdge::Split(subs) => append_directed(&mut kept_uses, subs, eu.forward),
                ClippedEdge::OnPlane(idx) => {
                    let mapped = EdgeUse {
                        index: *idx,
                        forward: eu.forward,
                    };
                    let tangent = edge_midpoint_tangent(mapped, &builder.topology);
                    let left = n_hat.cross(tangent);
                    if left.dot(unit_n) < 0. {
                        kept_uses.push(mapped);
                    }
                }
            }
        }
    }

    if kept_uses.is_empty() {
        return Ok(Vec::new());
    }

    let (exits, entries) = find_open_endpoints(&kept_uses, &builder.topology);
    if exits.len() != entries.len() {
        return Err("planar face clip produced unmatched open endpoints".into());
    }
    let mut all_uses = kept_uses;
    if !exits.is_empty() {
        let mut sorted_exits = exits;
        let mut sorted_entries = entries;
        sorted_exits.sort_by(|&a, &b| {
            (builder.topology.vertices[a] - origin)
                .dot(d_line)
                .total_cmp(&(builder.topology.vertices[b] - origin).dot(d_line))
        });
        sorted_entries.sort_by(|&a, &b| {
            (builder.topology.vertices[a] - origin)
                .dot(d_line)
                .total_cmp(&(builder.topology.vertices[b] - origin).dot(d_line))
        });
        for (v_exit, v_entry) in sorted_exits.into_iter().zip(sorted_entries) {
            if v_exit != v_entry {
                let idx = builder.add_edge([v_exit, v_entry], EdgeCurve::Line);
                all_uses.push(EdgeUse {
                    index: idx,
                    forward: true,
                });
            }
        }
    }

    let loops = chain_directed_loops(all_uses, &builder.topology, |dir_prev, dir_next| {
        // Minimum CCW turn around n_hat.
        let sin = n_hat.dot(dir_prev.cross(dir_next));
        let cos = dir_prev.dot(dir_next);
        sin.atan2(cos)
    })?;
    let grouped = group_planar_loops(loops, &builder.topology, f_origin, u_hat, v_hat, n_hat)?;
    Ok(grouped
        .into_iter()
        .map(|rings| Face {
            rings,
            support: face.support,
            forward: face.forward,
            strips: Vec::new(),
        })
        .collect())
}

pub(super) fn clip_round_face(
    face: &Face,
    (c_origin, axis, ref_x, radius, outward): (Point3, Vector3, Vector3, f64, bool),
    edge_results: &[ClippedEdge],
    builder: &mut ClipBuilder,
    id: &str,
    plane: ClipPlane,
) -> Result<Vec<Face>, String> {
    let ClipPlane { origin, unit_n } = plane;
    let ref_y = axis.cross(ref_x);
    let cyl_normal_at = |p: Point3| {
        let t = (p - c_origin).dot(axis);
        let r = (p - (c_origin + axis * t)).normalize();
        if outward { r } else { -r }
    };
    let angle_at = |p: Point3| {
        let t = (p - c_origin).dot(axis);
        let r = p - (c_origin + axis * t);
        r.dot(ref_y).atan2(r.dot(ref_x))
    };

    let mut kept_uses = Vec::new();
    for ring in &face.rings {
        for &eu in ring {
            match &edge_results[eu.index] {
                ClippedEdge::Discarded => {}
                ClippedEdge::Kept(idx) => kept_uses.push(EdgeUse {
                    index: *idx,
                    forward: eu.forward,
                }),
                ClippedEdge::Split(subs) => append_directed(&mut kept_uses, subs, eu.forward),
                ClippedEdge::OnPlane(idx) => {
                    let mapped = EdgeUse {
                        index: *idx,
                        forward: eu.forward,
                    };
                    let mid = eval_edge_use_point(mapped, &builder.topology, 0.5);
                    let n_cyl = cyl_normal_at(mid);
                    let tangent = edge_midpoint_tangent(mapped, &builder.topology);
                    let left = n_cyl.cross(tangent);
                    if left.dot(unit_n) < 0. {
                        kept_uses.push(mapped);
                    }
                }
            }
        }
    }

    if kept_uses.is_empty() {
        return Ok(Vec::new());
    }

    let (exits, entries) = find_open_endpoints(&kept_uses, &builder.topology);
    if exits.len() != entries.len() {
        return Err(format!(
            "ClipPlane '{id}': round face clip produced unmatched open endpoints"
        ));
    }

    let mut all_uses = kept_uses;
    if !exits.is_empty() {
        let dot = axis.dot(unit_n);
        if dot.abs() <= 1e-8 {
            // Clip plane parallel to cylinder axis -> longitudinal ruling lines.
            let mut endpoints: Vec<(f64, bool, usize)> = Vec::with_capacity(exits.len() * 2);
            for v in exits {
                let p = builder.topology.vertices[v];
                endpoints.push((angle_at(p), true, v));
            }
            for v in entries {
                let p = builder.topology.vertices[v];
                endpoints.push((angle_at(p), false, v));
            }
            // Group into ruling lines by angle.
            let mut groups: Vec<(f64, Vec<usize>, Vec<usize>)> = Vec::new();
            for (ang, is_exit, v) in endpoints {
                if let Some(g) = groups
                    .iter_mut()
                    .find(|(ga, _, _)| wrap_angle(ang - *ga).abs() <= 1e-4)
                {
                    if is_exit {
                        g.1.push(v);
                    } else {
                        g.2.push(v);
                    }
                } else {
                    let mut g = (ang, Vec::new(), Vec::new());
                    if is_exit {
                        g.1.push(v);
                    } else {
                        g.2.push(v);
                    }
                    groups.push(g);
                }
            }
            for (ang, mut g_exits, mut g_entries) in groups {
                if g_exits.len() != g_entries.len() {
                    return Err(format!(
                        "ClipPlane '{id}': parallel ruling endpoints unbalanced"
                    ));
                }
                let radial = ref_x * ang.cos() + ref_y * ang.sin();
                let n_cyl = if outward { radial } else { -radial };
                let t_sign = if n_cyl.cross(axis).dot(unit_n) < 0. {
                    1.
                } else {
                    -1.
                };
                let t_key = |v: usize| (builder.topology.vertices[v] - c_origin).dot(axis) * t_sign;
                g_exits.sort_by(|&a, &b| t_key(a).total_cmp(&t_key(b)));
                g_entries.sort_by(|&a, &b| t_key(a).total_cmp(&t_key(b)));
                for (ve, vn) in g_exits.into_iter().zip(g_entries) {
                    if ve != vn {
                        let idx = builder.add_edge([ve, vn], EdgeCurve::Line);
                        all_uses.push(EdgeUse {
                            index: idx,
                            forward: true,
                        });
                    }
                }
            }
        } else {
            // Clip plane oblique or perpendicular to cylinder axis -> Circle or Ellipse arc(s).
            let t_c = (origin - c_origin).dot(unit_n) / dot;
            let c_e = c_origin + axis * t_c;
            let proj = axis - unit_n * dot;
            let theta_sign = if outward { -dot.signum() } else { dot.signum() };

            // Unwrap all kept vertex angles continuously relative to mean kept angle.
            let anchor_theta = compute_anchor_theta(&all_uses, &builder.topology, angle_at);
            let unwrap = |topology: &Topology, v: usize| -> f64 {
                let raw = angle_at(topology.vertices[v]);
                anchor_theta + wrap_angle(raw - anchor_theta)
            };

            let mut sorted_exits = exits;
            let mut sorted_entries = entries;
            sorted_exits.sort_by(|&a, &b| {
                (unwrap(&builder.topology, a) * theta_sign)
                    .total_cmp(&(unwrap(&builder.topology, b) * theta_sign))
            });
            sorted_entries.sort_by(|&a, &b| {
                (unwrap(&builder.topology, a) * theta_sign)
                    .total_cmp(&(unwrap(&builder.topology, b) * theta_sign))
            });

            if proj.magnitude() <= 1e-9 {
                // Perpendicular plane -> exact Circle arcs.
                for (ve, vn) in sorted_exits.into_iter().zip(sorted_entries) {
                    if ve == vn {
                        continue;
                    }
                    let d_theta = unwrap(&builder.topology, vn) - unwrap(&builder.topology, ve);
                    add_split_circle_arc(
                        builder,
                        &mut all_uses,
                        [ve, vn],
                        SplitCircleArc {
                            center: c_e,
                            normal: axis,
                            ref_x,
                            radius,
                            sweep: d_theta,
                        },
                    );
                }
            } else {
                // Oblique plane -> exact Ellipse arcs.
                let major_axis = proj.normalize();
                let ellipse_normal = if dot > 0. { unit_n } else { -unit_n };
                let minor_axis = ellipse_normal.cross(major_axis);
                let major_radius = radius / dot.abs();
                let minor_radius = radius;
                let s_at = |p: Point3| -> f64 {
                    let d = p - c_e;
                    (d.dot(minor_axis) / minor_radius).atan2(d.dot(major_axis) / major_radius)
                };
                for (ve, vn) in sorted_exits.into_iter().zip(sorted_entries) {
                    if ve == vn {
                        continue;
                    }
                    let s0 = s_at(builder.topology.vertices[ve]);
                    let s1_raw = s_at(builder.topology.vertices[vn]);
                    let mut ds = wrap_angle(s1_raw - s0);
                    if ds * theta_sign <= 0. {
                        ds += theta_sign * 2. * PI;
                    }
                    add_split_ellipse_arc(
                        builder,
                        &mut all_uses,
                        [ve, vn],
                        SplitEllipseArc {
                            center: c_e,
                            normal: ellipse_normal,
                            major_axis,
                            major_radius,
                            minor_radius,
                            start_angle: s0,
                            sweep: ds,
                        },
                    );
                }
            }
        }
    }

    let loops = chain_directed_loops(all_uses, &builder.topology, |dir_prev, dir_next| {
        let sin = ref_x.cross(ref_y).dot(dir_prev.cross(dir_next));
        let cos = dir_prev.dot(dir_next);
        sin.atan2(cos)
    })?;
    Ok(loops
        .into_iter()
        .map(|ring| Face {
            rings: vec![ring],
            support: face.support,
            forward: face.forward,
            strips: Vec::new(),
        })
        .collect())
}

fn compute_anchor_theta(
    uses: &[EdgeUse],
    topology: &Topology,
    angle_at: impl Fn(Point3) -> f64,
) -> f64 {
    let mut sum_cos = 0.0_f64;
    let mut sum_sin = 0.0_f64;
    for &eu in uses {
        let p = eval_edge_use_point(eu, topology, 0.5);
        let a = angle_at(p);
        sum_cos += a.cos();
        sum_sin += a.sin();
    }
    sum_sin.atan2(sum_cos)
}

struct SplitCircleArc {
    center: Point3,
    normal: Vector3,
    ref_x: Vector3,
    radius: f64,
    sweep: f64,
}

impl SplitCircleArc {
    fn curve(&self, sweep: f64) -> EdgeCurve {
        EdgeCurve::Circle {
            center: self.center,
            normal: self.normal,
            ref_x: self.ref_x,
            radius: self.radius,
            sweep,
        }
    }
}

fn add_split_circle_arc(
    builder: &mut ClipBuilder,
    out: &mut Vec<EdgeUse>,
    [v_start, v_end]: [usize; 2],
    arc: SplitCircleArc,
) {
    if arc.sweep.abs() <= PI + 1e-9 {
        let idx = builder.add_edge([v_start, v_end], arc.curve(arc.sweep));
        out.push(EdgeUse {
            index: idx,
            forward: true,
        });
        return;
    }
    let ref_y = arc.normal.cross(arc.ref_x);
    let d = builder.topology.vertices[v_start] - arc.center;
    let start = d.dot(ref_y).atan2(d.dot(arc.ref_x));
    let mid_angle = start + 0.5 * arc.sweep;
    let p_mid = arc.center
        + (arc.radius * mid_angle.cos()) * arc.ref_x
        + (arc.radius * mid_angle.sin()) * ref_y;
    let vm = builder.add_vertex(p_mid, true);
    let half = 0.5 * arc.sweep;
    for pair in [[v_start, vm], [vm, v_end]] {
        let idx = builder.add_edge(pair, arc.curve(half));
        out.push(EdgeUse {
            index: idx,
            forward: true,
        });
    }
}

struct SplitEllipseArc {
    center: Point3,
    normal: Vector3,
    major_axis: Vector3,
    major_radius: f64,
    minor_radius: f64,
    start_angle: f64,
    sweep: f64,
}

impl SplitEllipseArc {
    fn curve(&self, start_angle: f64, sweep: f64) -> EdgeCurve {
        EdgeCurve::Ellipse {
            center: self.center,
            normal: self.normal,
            major_axis: self.major_axis,
            major_radius: self.major_radius,
            minor_radius: self.minor_radius,
            start_angle,
            sweep,
        }
    }
}

fn add_split_ellipse_arc(
    builder: &mut ClipBuilder,
    out: &mut Vec<EdgeUse>,
    [v_start, v_end]: [usize; 2],
    arc: SplitEllipseArc,
) {
    if arc.sweep.abs() <= PI + 1e-9 {
        let idx = builder.add_edge([v_start, v_end], arc.curve(arc.start_angle, arc.sweep));
        out.push(EdgeUse {
            index: idx,
            forward: true,
        });
        return;
    }
    let minor_axis = arc.normal.cross(arc.major_axis);
    let mid_angle = arc.start_angle + 0.5 * arc.sweep;
    let p_mid = arc.center
        + (arc.major_radius * mid_angle.cos()) * arc.major_axis
        + (arc.minor_radius * mid_angle.sin()) * minor_axis;
    let vm = builder.add_vertex(p_mid, true);
    let half = 0.5 * arc.sweep;
    for ([va, vb], sa) in [([v_start, vm], arc.start_angle), ([vm, v_end], mid_angle)] {
        let idx = builder.add_edge([va, vb], arc.curve(sa, half));
        out.push(EdgeUse {
            index: idx,
            forward: true,
        });
    }
}

fn find_open_endpoints(uses: &[EdgeUse], topology: &Topology) -> (Vec<usize>, Vec<usize>) {
    let mut in_deg: HashMap<usize, usize> = HashMap::new();
    let mut out_deg: HashMap<usize, usize> = HashMap::new();
    for &eu in uses {
        let [a, b] = eu.vertices(topology);
        *out_deg.entry(a).or_insert(0) += 1;
        *in_deg.entry(b).or_insert(0) += 1;
    }
    let mut exits = Vec::new();
    let mut entries = Vec::new();
    for (&v, &ind) in &in_deg {
        let outd = out_deg.get(&v).copied().unwrap_or(0);
        for _ in 0..ind.saturating_sub(outd) {
            exits.push(v);
        }
    }
    for (&v, &outd) in &out_deg {
        let ind = in_deg.get(&v).copied().unwrap_or(0);
        for _ in 0..outd.saturating_sub(ind) {
            entries.push(v);
        }
    }
    (exits, entries)
}
