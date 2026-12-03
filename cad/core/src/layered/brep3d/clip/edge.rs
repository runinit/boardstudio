//! Edge-level clip operations: signed-distance extrema, single-edge clipping,
//! and analytic edge tangents.
use super::super::B_REP_EPS;
use super::types::{ClipBuilder, ClipPlane, ClippedEdge};

use crate::layered::brep::{Edge, EdgeCurve, EdgeUse, Face, Point3, Topology, Vector3};
use cgmath::InnerSpace;
use std::collections::HashMap;
use std::f64::consts::PI;

/// Returns `(min_sd, max_sd)` of an edge over `[0, 1]`.
fn edge_sd_extrema(
    edge: &Edge,
    topology: &Topology,
    origin: Point3,
    unit_n: Vector3,
) -> (f64, f64) {
    let [a, b] = edge.vertices.map(|i| topology.vertices[i]);
    let sd_a = (a - origin).dot(unit_n);
    let sd_b = (b - origin).dot(unit_n);
    let mut min_sd = sd_a.min(sd_b);
    let mut max_sd = sd_a.max(sd_b);
    match edge.curve {
        EdgeCurve::Line => {}
        EdgeCurve::Circle {
            center,
            normal,
            ref_x,
            radius,
            sweep,
        } => {
            let ref_y = normal.cross(ref_x);
            let d = a - center;
            let start = d.dot(ref_y).atan2(d.dot(ref_x));
            let c0 = (center - origin).dot(unit_n);
            let c1 = radius * ref_x.dot(unit_n);
            let c2 = radius * ref_y.dot(unit_n);
            update_trig_extrema(c0, c1, c2, start, sweep, &mut min_sd, &mut max_sd);
        }
        EdgeCurve::Ellipse {
            center,
            normal,
            major_axis,
            major_radius,
            minor_radius,
            start_angle,
            sweep,
        } => {
            let minor_axis = normal.cross(major_axis);
            let c0 = (center - origin).dot(unit_n);
            let c1 = major_radius * major_axis.dot(unit_n);
            let c2 = minor_radius * minor_axis.dot(unit_n);
            update_trig_extrema(c0, c1, c2, start_angle, sweep, &mut min_sd, &mut max_sd);
        }
    }
    (min_sd, max_sd)
}

fn update_trig_extrema(
    c0: f64,
    c1: f64,
    c2: f64,
    start: f64,
    sweep: f64,
    min_sd: &mut f64,
    max_sd: &mut f64,
) {
    let r = c1.hypot(c2);
    if r <= B_REP_EPS || sweep == 0. {
        return;
    }
    let phi = c2.atan2(c1);
    for target in [phi, phi + PI] {
        for k in -2..=2 {
            let theta = target + (k as f64) * 2. * PI;
            let u = (theta - start) / sweep;
            if u > 0. && u < 1. {
                let val = c0 + c1 * theta.cos() + c2 * theta.sin();
                *min_sd = min_sd.min(val);
                *max_sd = max_sd.max(val);
            }
        }
    }
}

/// Cached per-edge `(min_sd, max_sd)` for one clip plane.
///
/// Faces share edges, so computing each edge's trigonometric extrema once per
/// shell keeps the face loop linear instead of re-solving the same edge per face.
pub(super) fn edge_sd_cached(
    cache: &mut HashMap<usize, (f64, f64)>,
    index: usize,
    edge: &Edge,
    topology: &Topology,
    origin: Point3,
    unit_n: Vector3,
) -> (f64, f64) {
    if let Some(&extrema) = cache.get(&index) {
        return extrema;
    }
    let extrema = edge_sd_extrema(edge, topology, origin, unit_n);
    cache.insert(index, extrema);
    extrema
}

pub(super) fn clip_single_edge(
    edge: &Edge,
    orig_topology: &Topology,
    builder: &mut ClipBuilder,
    map_vertex: &mut impl FnMut(&mut ClipBuilder, usize) -> usize,
    origin: Point3,
    unit_n: Vector3,
) -> ClippedEdge {
    let [v0_orig, v1_orig] = edge.vertices;
    let [p0, p1] = [
        orig_topology.vertices[v0_orig],
        orig_topology.vertices[v1_orig],
    ];
    let sd0 = (p0 - origin).dot(unit_n);
    let sd1 = (p1 - origin).dot(unit_n);

    match edge.curve {
        EdgeCurve::Line => {
            if sd0.abs() <= B_REP_EPS && sd1.abs() <= B_REP_EPS {
                let a = map_vertex(builder, v0_orig);
                let b = map_vertex(builder, v1_orig);
                let idx = builder.add_edge([a, b], EdgeCurve::Line);
                ClippedEdge::OnPlane(idx)
            } else if sd0 <= B_REP_EPS && sd1 <= B_REP_EPS {
                let a = map_vertex(builder, v0_orig);
                let b = map_vertex(builder, v1_orig);
                let idx = builder.add_edge([a, b], EdgeCurve::Line);
                ClippedEdge::Kept(idx)
            } else if sd0 >= -B_REP_EPS && sd1 >= -B_REP_EPS {
                ClippedEdge::Discarded
            } else {
                let t = (-sd0 / (sd1 - sd0)).clamp(0., 1.);
                let mut p_int = p0 + (p1 - p0) * t;
                p_int -= unit_n * (p_int - origin).dot(unit_n);
                let v_int = builder.add_vertex(p_int, true);
                if sd0 < -B_REP_EPS {
                    let a = map_vertex(builder, v0_orig);
                    let idx = builder.add_edge([a, v_int], EdgeCurve::Line);
                    ClippedEdge::Split(vec![EdgeUse {
                        index: idx,
                        forward: true,
                    }])
                } else {
                    let b = map_vertex(builder, v1_orig);
                    let idx = builder.add_edge([v_int, b], EdgeCurve::Line);
                    ClippedEdge::Split(vec![EdgeUse {
                        index: idx,
                        forward: true,
                    }])
                }
            }
        }
        EdgeCurve::Circle {
            center,
            normal,
            ref_x,
            radius,
            sweep,
        } => {
            let ref_y = normal.cross(ref_x);
            let d = p0 - center;
            let start = d.dot(ref_y).atan2(d.dot(ref_x));
            let c0 = (center - origin).dot(unit_n);
            let c1 = radius * ref_x.dot(unit_n);
            let c2 = radius * ref_y.dot(unit_n);
            clip_conic_edge(
                ConicClip {
                    verts: [v0_orig, v1_orig],
                    sd: [sd0, sd1],
                    start,
                    sweep,
                    coeffs: [c0, c1, c2],
                },
                builder,
                map_vertex,
                ClipPlane { origin, unit_n },
                |u| {
                    let angle = start + u * sweep;
                    let (sin, cos) = angle.sin_cos();
                    center + (radius * cos) * ref_x + (radius * sin) * ref_y
                },
                |ua, ub| EdgeCurve::Circle {
                    center,
                    normal,
                    ref_x,
                    radius,
                    sweep: (ub - ua) * sweep,
                },
            )
        }
        EdgeCurve::Ellipse {
            center,
            normal,
            major_axis,
            major_radius,
            minor_radius,
            start_angle,
            sweep,
        } => {
            let minor_axis = normal.cross(major_axis);
            let c0 = (center - origin).dot(unit_n);
            let c1 = major_radius * major_axis.dot(unit_n);
            let c2 = minor_radius * minor_axis.dot(unit_n);
            clip_conic_edge(
                ConicClip {
                    verts: [v0_orig, v1_orig],
                    sd: [sd0, sd1],
                    start: start_angle,
                    sweep,
                    coeffs: [c0, c1, c2],
                },
                builder,
                map_vertex,
                ClipPlane { origin, unit_n },
                |u| {
                    let angle = start_angle + u * sweep;
                    let (sin, cos) = angle.sin_cos();
                    center + (major_radius * cos) * major_axis + (minor_radius * sin) * minor_axis
                },
                |ua, ub| EdgeCurve::Ellipse {
                    center,
                    normal,
                    major_axis,
                    major_radius,
                    minor_radius,
                    start_angle: start_angle + ua * sweep,
                    sweep: (ub - ua) * sweep,
                },
            )
        }
    }
}

struct ConicClip {
    verts: [usize; 2],
    sd: [f64; 2],
    start: f64,
    sweep: f64,
    coeffs: [f64; 3],
}

fn clip_conic_edge(
    conic: ConicClip,
    builder: &mut ClipBuilder,
    map_vertex: &mut impl FnMut(&mut ClipBuilder, usize) -> usize,
    plane: ClipPlane,
    eval_u: impl Fn(f64) -> Point3,
    make_curve: impl Fn(f64, f64) -> EdgeCurve,
) -> ClippedEdge {
    let ConicClip {
        verts: [v0_orig, v1_orig],
        sd: [sd0, sd1],
        start,
        sweep,
        coeffs: [c0, c1, c2],
    } = conic;
    let ClipPlane { origin, unit_n } = plane;
    let r = c1.hypot(c2);
    if r <= B_REP_EPS {
        if c0.abs() <= B_REP_EPS {
            let a = map_vertex(builder, v0_orig);
            let b = map_vertex(builder, v1_orig);
            let idx = builder.add_edge([a, b], make_curve(0., 1.));
            return ClippedEdge::OnPlane(idx);
        } else if c0 < -B_REP_EPS {
            let a = map_vertex(builder, v0_orig);
            let b = map_vertex(builder, v1_orig);
            let idx = builder.add_edge([a, b], make_curve(0., 1.));
            return ClippedEdge::Kept(idx);
        } else {
            return ClippedEdge::Discarded;
        }
    }

    let ratio = -c0 / r;
    let mut roots = Vec::new();
    if ratio.abs() < 1. - 1e-12 {
        let phi = c2.atan2(c1);
        let alpha = ratio.acos();
        for target in [phi + alpha, phi - alpha] {
            for k in -2..=2 {
                let theta = target + (k as f64) * 2. * PI;
                let u = (theta - start) / sweep;
                if u > 1e-8 && u < 1. - 1e-8 {
                    let near_start = u < 1e-4 && sd0.abs() <= B_REP_EPS;
                    let near_end = u > 1. - 1e-4 && sd1.abs() <= B_REP_EPS;
                    if !near_start && !near_end {
                        roots.push(u);
                    }
                }
            }
        }
    }
    roots.sort_by(f64::total_cmp);
    roots.dedup_by(|a, b| (*a - *b).abs() < 1e-7);

    if roots.is_empty() {
        let sd_mid = (eval_u(0.5) - origin).dot(unit_n);
        if sd0 <= B_REP_EPS && sd1 <= B_REP_EPS && sd_mid <= B_REP_EPS {
            let a = map_vertex(builder, v0_orig);
            let b = map_vertex(builder, v1_orig);
            let idx = builder.add_edge([a, b], make_curve(0., 1.));
            return ClippedEdge::Kept(idx);
        }
        return ClippedEdge::Discarded;
    }

    let mut bounds = Vec::with_capacity(roots.len() + 2);
    bounds.push(0.0);
    bounds.extend(roots);
    bounds.push(1.0);

    let mut subs = Vec::new();
    for w in bounds.windows(2) {
        let [ua, ub] = [w[0], w[1]];
        let u_mid = 0.5 * (ua + ub);
        let sd_mid = (eval_u(u_mid) - origin).dot(unit_n);
        if sd_mid <= B_REP_EPS {
            let va = if ua == 0.0 {
                map_vertex(builder, v0_orig)
            } else {
                let mut p = eval_u(ua);
                p -= unit_n * (p - origin).dot(unit_n);
                builder.add_vertex(p, true)
            };
            let vb = if ub == 1.0 {
                map_vertex(builder, v1_orig)
            } else {
                let mut p = eval_u(ub);
                p -= unit_n * (p - origin).dot(unit_n);
                builder.add_vertex(p, true)
            };
            if va != vb {
                let idx = builder.add_edge([va, vb], make_curve(ua, ub));
                subs.push(EdgeUse {
                    index: idx,
                    forward: true,
                });
            }
        }
    }

    if subs.is_empty() {
        ClippedEdge::Discarded
    } else {
        ClippedEdge::Split(subs)
    }
}

pub(super) fn append_directed(out: &mut Vec<EdgeUse>, subs: &[EdgeUse], forward: bool) {
    if forward {
        out.extend(subs.iter().copied());
    } else {
        out.extend(subs.iter().rev().map(|eu| eu.inverse()));
    }
}

/// Analytic unit tangent of a directed `EdgeUse` at directed parameter `u`.
///
/// Closed-form curve derivatives replace the old `eval(u) - eval(u + 0.05)`
/// secants: exact at arc endpoints, so loop-chaining turn scores no longer
/// depend on an arbitrary 5% chord.
pub(super) fn edge_tangent_at(edge_use: EdgeUse, topology: &Topology, u: f64) -> Vector3 {
    let edge = &topology.edges[edge_use.index];
    // Map the directed parameter onto the stored `vertices[0] -> vertices[1]`
    // parameterization before differentiating.
    let stored_u = if edge_use.forward { u } else { 1.0 - u };
    let dir = match edge.curve {
        EdgeCurve::Line => {
            let [a, b] = edge.vertices.map(|i| topology.vertices[i]);
            b - a
        }
        EdgeCurve::Circle {
            center,
            normal,
            ref_x,
            radius,
            sweep,
        } => {
            let ref_y = normal.cross(ref_x);
            let [a, _] = edge.vertices.map(|i| topology.vertices[i]);
            let d = a - center;
            let start = d.dot(ref_y).atan2(d.dot(ref_x));
            let angle = start + stored_u * sweep;
            let (sin, cos) = angle.sin_cos();
            radius * sweep * (cos * ref_y - sin * ref_x)
        }
        EdgeCurve::Ellipse {
            normal,
            major_axis,
            major_radius,
            minor_radius,
            start_angle,
            sweep,
            ..
        } => {
            let minor_axis = normal.cross(major_axis);
            let angle = start_angle + stored_u * sweep;
            let (sin, cos) = angle.sin_cos();
            sweep * (minor_radius * cos * minor_axis - major_radius * sin * major_axis)
        }
    };
    let v = if edge_use.forward { dir } else { -dir };
    let len = v.magnitude();
    if len > 0. { v / len } else { Vector3::unit_x() }
}

pub(super) fn start_tangent(edge_use: EdgeUse, topology: &Topology) -> Vector3 {
    edge_tangent_at(edge_use, topology, 0.0)
}

pub(super) fn end_tangent(edge_use: EdgeUse, topology: &Topology) -> Vector3 {
    edge_tangent_at(edge_use, topology, 1.0)
}

pub(super) fn edge_midpoint_tangent(edge_use: EdgeUse, topology: &Topology) -> Vector3 {
    edge_tangent_at(edge_use, topology, 0.5)
}

pub(super) fn face_sd_extrema(
    face: &Face,
    topology: &Topology,
    origin: Point3,
    unit_n: Vector3,
    cache: &mut HashMap<usize, (f64, f64)>,
) -> (f64, f64) {
    let mut min_sd = f64::INFINITY;
    let mut max_sd = f64::NEG_INFINITY;
    for ring in &face.rings {
        for edge_use in ring {
            let (emin, emax) = edge_sd_cached(
                cache,
                edge_use.index,
                &topology.edges[edge_use.index],
                topology,
                origin,
                unit_n,
            );
            min_sd = min_sd.min(emin);
            max_sd = max_sd.max(emax);
        }
    }
    (min_sd, max_sd)
}
