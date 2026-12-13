//! Exact boundary of generated layer solids. Edge indices belong to one region.

use cgmath::InnerSpace;
use std::f64::consts::{PI, TAU};

pub(super) fn wrap_angle(angle: f64) -> f64 {
    let wrapped = angle.rem_euclid(TAU);
    if wrapped > PI { wrapped - TAU } else { wrapped }
}

/// Curved-edge contribution `r_a * r_b * (s - sin s)` to `2 * signed_area`.
///
/// Shared by `ring_signed_area2_plane` and `brep::shell_signed_volume` so the
/// exact circle/ellipse segment term cannot drift between the two call sites.
pub(super) fn curved_segment_area2(radius_product: f64, sweep: f64) -> f64 {
    radius_product * (sweep - sweep.sin())
}

pub(crate) type Point3 = cgmath::Point3<f64>;
pub(crate) type Vector3 = cgmath::Vector3<f64>;

#[allow(unused_imports)]
pub(crate) use crate::fx_hash::{
    FxHashMap, FxHashSet, FxHasher, fx_map_with_capacity, fx_set_with_capacity,
};

pub(crate) struct Region {
    pub topology: Topology,
    pub shells: Vec<Vec<Face>>,
}

#[derive(Clone, Default)]
pub(crate) struct Topology {
    pub vertices: Vec<Point3>,
    pub edges: Vec<Edge>,
}

#[derive(Clone, Copy)]
pub(crate) enum EdgeCurve {
    Line,
    Circle {
        center: Point3,
        normal: Vector3,
        ref_x: Vector3,
        radius: f64,
        sweep: f64,
    },
    Ellipse {
        center: Point3,
        normal: Vector3,
        major_axis: Vector3,
        major_radius: f64,
        minor_radius: f64,
        start_angle: f64,
        sweep: f64,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct Edge {
    pub vertices: [usize; 2],
    pub curve: EdgeCurve,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct EdgeUse {
    pub index: usize,
    pub forward: bool,
}

impl EdgeUse {
    pub fn inverse(self) -> Self {
        Self {
            forward: !self.forward,
            ..self
        }
    }

    pub fn vertices(self, topology: &Topology) -> [usize; 2] {
        let [a, b] = topology.edges[self.index].vertices;
        if self.forward { [a, b] } else { [b, a] }
    }
}

pub(crate) type Ring = Vec<EdgeUse>;

pub(crate) fn reverse(ring: &mut Ring) {
    ring.reverse();
    for edge in ring {
        *edge = edge.inverse();
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Support {
    Plane {
        origin: Point3,
        u: Vector3,
        v: Vector3,
    },
    Round {
        origin: Point3,
        axis: Vector3,
        ref_x: Vector3,
        lower: [f64; 2], // axial coord, radius
        upper: [f64; 2],
        outward: bool,
    },
}

impl Support {
    pub(crate) fn vertical_round(
        center: [f64; 2],
        lower: [f64; 2],
        upper: [f64; 2],
        outward: bool,
    ) -> Self {
        Self::Round {
            origin: Point3::new(center[0], center[1], 0.),
            axis: Vector3::unit_z(),
            ref_x: Vector3::unit_x(),
            lower,
            upper,
            outward,
        }
    }
}

pub(crate) struct Face {
    // In support orientation. Reverse the rings for an inward use of the support.
    pub rings: Vec<Ring>,
    pub support: Support,
    pub forward: bool,
    pub strips: Vec<Strip>,
}

#[derive(Clone, Copy)]
pub(crate) struct Strip {
    pub lower: EdgeUse,
    pub upper: EdgeUse,
}

type Result<T> = std::result::Result<T, String>;

impl Region {
    pub(super) fn new(topology: Topology, faces: Vec<Face>) -> Result<Self> {
        let mut uses = vec![[None; 2]; topology.edges.len()];
        let mut vertex_stamp = vec![0usize; topology.vertices.len()];
        for (face_index, face) in faces.iter().enumerate() {
            let stamp = face_index + 1;
            for ring in &face.rings {
                if ring.len() < 2 {
                    return Err("layered face ring has fewer than two edges".into());
                }
                for (edge, next) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                    let [start, end] = edge.vertices(&topology);
                    if end != next.vertices(&topology)[0] || vertex_stamp[start] == stamp {
                        return Err(format!(
                            "layered face {face_index} rings are open or touch on edge {:?}",
                            [start, end].map(|vertex| topology.vertices[vertex])
                        ));
                    }
                    vertex_stamp[start] = stamp;
                    let use_slot = uses[edge.index]
                        .iter_mut()
                        .find(|slot| slot.is_none())
                        .ok_or("layered edge has more than two face uses")?;
                    *use_slot = Some((face_index, edge.forward == face.forward));
                }
            }
        }
        let mut adjacency = vec![Vec::new(); faces.len()];
        let mut seen = vec![false; uses.len()];
        // Traverse first edge uses in face order to keep face occurrences stable.
        for edge in faces.iter().flat_map(|face| face.rings.iter().flatten()) {
            if std::mem::replace(&mut seen[edge.index], true) {
                continue;
            }
            match uses[edge.index] {
                [Some((a, fa)), Some((b, fb))] if a != b && fa != fb => {
                    if !adjacency[a].contains(&b) {
                        adjacency[a].push(b);
                        adjacency[b].push(a);
                    }
                }
                _ => {
                    return Err(format!(
                        "layered exact solid is not a closed oriented shell at edge {:?}",
                        edge.vertices(&topology)
                            .map(|vertex| topology.vertices[vertex])
                    ));
                }
            }
        }

        let mut faces: Vec<_> = faces.into_iter().map(Some).collect();
        let mut shells = Vec::new();
        for seed in 0..faces.len() {
            if faces[seed].is_none() {
                continue;
            }
            let mut stack = vec![seed];
            let mut shell = Vec::new();
            while let Some(index) = stack.pop() {
                if let Some(face) = faces[index].take() {
                    shell.push(face);
                    stack.extend(adjacency[index].iter().copied());
                }
            }
            check_shell(&topology, &shell)?;
            shells.push(shell);
        }
        if shells.len() > 1 {
            // Two distinct shells sharing a vertex are non-manifold at STL export.
            let mut vertex_owner: Vec<Option<usize>> = vec![None; topology.vertices.len()];
            for (shell_index, shell) in shells.iter().enumerate() {
                for edge in shell.iter().flat_map(|face| face.rings.iter().flatten()) {
                    for vertex in edge.vertices(&topology) {
                        match vertex_owner[vertex] {
                            Some(other) if other != shell_index => {
                                return Err(format!(
                                    "layered exact solid has touching shells sharing non-manifold vertex {:?}",
                                    topology.vertices[vertex]
                                ));
                            }
                            None => vertex_owner[vertex] = Some(shell_index),
                            Some(_) => {}
                        }
                    }
                }
            }
        }
        Ok(Self { topology, shells })
    }
}

/// Unified `(center, axis_u, axis_v, r_u, r_v, start, sweep)` frame for `Circle` and `Ellipse` edges.
pub(in crate::layered) struct ConicFrame {
    pub center: Point3,
    pub axis_u: Vector3,
    pub axis_v: Vector3,
    pub r_u: f64,
    pub r_v: f64,
    pub start: f64,
    pub sweep: f64,
}

impl ConicFrame {
    pub(in crate::layered) fn from_curve(curve: EdgeCurve, start_point: Point3) -> Option<Self> {
        match curve {
            EdgeCurve::Line => None,
            EdgeCurve::Circle {
                center,
                normal,
                ref_x,
                radius,
                sweep,
            } => {
                let axis_v = normal.cross(ref_x);
                let d = start_point - center;
                let start = d.dot(axis_v).atan2(d.dot(ref_x));
                Some(Self {
                    center,
                    axis_u: ref_x,
                    axis_v,
                    r_u: radius,
                    r_v: radius,
                    start,
                    sweep,
                })
            }
            EdgeCurve::Ellipse {
                center,
                normal,
                major_axis,
                major_radius,
                minor_radius,
                start_angle,
                sweep,
            } => Some(Self {
                center,
                axis_u: major_axis,
                axis_v: normal.cross(major_axis),
                r_u: major_radius,
                r_v: minor_radius,
                start: start_angle,
                sweep,
            }),
        }
    }

    pub(in crate::layered) fn eval(&self, u: f64) -> Point3 {
        let (sin, cos) = (self.start + u * self.sweep).sin_cos();
        self.center + (self.r_u * cos) * self.axis_u + (self.r_v * sin) * self.axis_v
    }

    pub(in crate::layered) fn tangent(&self, u: f64) -> Vector3 {
        let (sin, cos) = (self.start + u * self.sweep).sin_cos();
        self.sweep * (self.r_v * cos * self.axis_v - self.r_u * sin * self.axis_u)
    }

    pub(in crate::layered) fn sub_curve(mut curve: EdgeCurve, ua: f64, ub: f64) -> EdgeCurve {
        match &mut curve {
            EdgeCurve::Circle { sweep, .. } => *sweep *= ub - ua,
            EdgeCurve::Ellipse {
                start_angle, sweep, ..
            } => {
                *start_angle += ua * *sweep;
                *sweep *= ub - ua;
            }
            EdgeCurve::Line => {}
        }
        curve
    }
}

pub(in crate::layered) fn ring_signed_area2_plane(
    ring: &Ring,
    topology: &Topology,
    n_hat: Vector3,
) -> Result<f64> {
    let first = ring.first().ok_or("empty ring")?;
    let r0 = topology.vertices[first.vertices(topology)[0]];
    let mut area2 = 0.0_f64;
    for &edge_use in ring {
        let [a, b] = edge_use.vertices(topology).map(|i| topology.vertices[i]);
        let seg = match topology.edges[edge_use.index].curve {
            EdgeCurve::Line => None,
            EdgeCurve::Circle {
                normal,
                radius,
                sweep,
                ..
            } => Some((normal, radius * radius, sweep)),
            EdgeCurve::Ellipse {
                normal,
                major_radius,
                minor_radius,
                sweep,
                ..
            } => Some((normal, major_radius * minor_radius, sweep)),
        }
        .map_or(0., |(normal, r_prod, sweep)| {
            let s = if edge_use.forward { sweep } else { -sweep };
            let sign = if normal.dot(n_hat) >= 0. { 1. } else { -1. };
            sign * curved_segment_area2(r_prod, s)
        });
        area2 += (a - r0).cross(b - r0).dot(n_hat) + seg;
    }
    Ok(area2)
}

/// Computes the exact signed volume of a closed oriented shell using the 3D
/// divergence theorem over planar and cylindrical/conical face boundary loops.
pub(crate) fn shell_signed_volume(topology: &Topology, faces: &[Face]) -> Result<f64> {
    let p0 = faces
        .iter()
        .flat_map(|face| face.rings.iter().flatten())
        .map(|edge| topology.vertices[edge.vertices(topology)[0]])
        .next()
        .ok_or("empty exact shell")?;

    let mut volume3 = 0.0_f64;
    for face in faces {
        match face.support {
            Support::Plane { origin, u, v } => {
                let w = u.cross(v);
                let w_len = w.magnitude();
                if !w_len.is_finite() || w_len <= 1e-12 {
                    return Err("degenerate planar support".into());
                }
                let n_sup = w / w_len;
                let orientation = if face.forward { 1. } else { -1. };
                let height = (origin - p0).dot(n_sup) * orientation;
                let mut area2 = 0.0_f64;
                for ring in &face.rings {
                    area2 += ring_signed_area2_plane(ring, topology, n_sup)?;
                }
                volume3 += height * area2 * 0.5;
            }
            Support::Round {
                origin,
                axis,
                ref_x,
                lower: [t0, r0],
                upper: [t1, r1],
                ..
            } => {
                if ![t0, t1, r0, r1].into_iter().all(f64::is_finite)
                    || t1 <= t0
                    || r0 <= 0.
                    || r1 <= 0.
                {
                    return Err("invalid cylindrical or conical support dimensions".into());
                }
                let ref_y = axis.cross(ref_x);
                let d0 = origin - p0;
                let dx = d0.dot(ref_x);
                let dy = d0.dot(ref_y);
                let da = d0.dot(axis);
                let k = (r1 - r0) / (t1 - t0);

                for ring in &face.rings {
                    for edge in ring {
                        let eff = edge.forward == face.forward;
                        let [va, vb] = {
                            let [a, b] = topology.edges[edge.index].vertices;
                            if eff { [a, b] } else { [b, a] }
                        };
                        let pa = topology.vertices[va];
                        let pb = topology.vertices[vb];
                        match topology.edges[edge.index].curve {
                            EdgeCurve::Line => {}
                            EdgeCurve::Circle { normal, sweep, .. } => {
                                let t = (pa - origin).dot(axis);
                                let u = t - t0;
                                let r = r0 + k * u;
                                let s = if eff { sweep } else { -sweep };
                                let sign = if normal.dot(axis) >= 0. { 1. } else { -1. };
                                let d_theta = s * sign;
                                let ra = pa - (origin + axis * t);
                                let theta0 = ra.dot(ref_y).atan2(ra.dot(ref_x));
                                let theta1 = theta0 + d_theta;
                                let c0 = u * (r0 * r0 + r0 * r + r * r) / 3.
                                    - k * (r0 * (da + t0) * u
                                        + 0.5 * (r0 + k * (da + t0)) * u * u
                                        + (k * u * u * u) / 3.);
                                let c1 = 0.5 * u * (r0 + r);
                                volume3 -= c0 * d_theta
                                    + c1 * (dx * (theta1.sin() - theta0.sin())
                                        - dy * (theta1.cos() - theta0.cos()));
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
                                if r0 != r1 {
                                    return Err("elliptical trim on conical support".into());
                                }
                                let na = normal.dot(axis);
                                if na.abs() <= 1e-12 {
                                    return Err("degenerate ellipse on round support".into());
                                }
                                let a_coeff = normal.dot(center - origin) / na - t0;
                                let b_coeff = -r0 * normal.dot(ref_x) / na;
                                let c_coeff = -r0 * normal.dot(ref_y) / na;

                                let angle_at = |p: Point3| {
                                    let t = (p - origin).dot(axis);
                                    let r = p - (origin + axis * t);
                                    r.dot(ref_y).atan2(r.dot(ref_x))
                                };
                                let theta0 = angle_at(pa);
                                let theta1_raw = angle_at(pb);
                                let minor_axis = normal.cross(major_axis);
                                let s_mid = start_angle + 0.5 * sweep;
                                let p_mid = center
                                    + (major_radius * s_mid.cos()) * major_axis
                                    + (minor_radius * s_mid.sin()) * minor_axis;
                                let theta_mid = angle_at(p_mid);
                                let d1 = wrap_angle(theta_mid - theta0);
                                let d2 = wrap_angle(theta1_raw - theta_mid);
                                let theta1 = theta0 + d1 + d2;

                                let c_const =
                                    r0 * r0 * a_coeff + 0.5 * r0 * (b_coeff * dx + c_coeff * dy);
                                let c_cos = r0 * r0 * b_coeff + r0 * a_coeff * dx;
                                let c_sin = r0 * r0 * c_coeff + r0 * a_coeff * dy;
                                let c_cos2 = 0.5 * r0 * (b_coeff * dx - c_coeff * dy);
                                let c_sin2 = 0.5 * r0 * (b_coeff * dy + c_coeff * dx);
                                let antideriv = |th: f64| {
                                    c_const * th + c_cos * th.sin() - c_sin * th.cos()
                                        + 0.5 * c_cos2 * (2. * th).sin()
                                        - 0.5 * c_sin2 * (2. * th).cos()
                                };
                                volume3 -= antideriv(theta1) - antideriv(theta0);
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(volume3 / 3.)
}

fn check_shell(topology: &Topology, faces: &[Face]) -> Result<()> {
    let mut links: Vec<Vec<(usize, usize)>> = vec![Vec::new(); topology.vertices.len()];
    for ring in faces.iter().flat_map(|face| &face.rings) {
        for (edge, next) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let vertex = edge.vertices(topology)[1];
            links[vertex].push((edge.index, next.index));
        }
    }

    let volume = shell_signed_volume(topology, faces)?;
    if !volume.is_finite() || volume <= 0. {
        return Err(format!(
            "disconnected sealed void shell has nonpositive volume {volume}"
        ));
    }

    // Every vertex link must be one connected cycle within this material shell.
    let mut visited_edges: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for (vertex, pairs) in links.into_iter().enumerate() {
        if pairs.is_empty() {
            continue;
        }
        visited_edges.clear();
        stack.clear();
        let start = pairs[0].0;
        visited_edges.push(start);
        stack.push(start);
        while let Some(edge) = stack.pop() {
            for &(a, b) in &pairs {
                let neighbor = if a == edge {
                    b
                } else if b == edge {
                    a
                } else {
                    continue;
                };
                if !visited_edges.contains(&neighbor) {
                    visited_edges.push(neighbor);
                    stack.push(neighbor);
                }
            }
        }
        if pairs
            .iter()
            .any(|&(a, b)| !visited_edges.contains(&a) || !visited_edges.contains(&b))
        {
            return Err(format!(
                "layered exact solid has a non-manifold vertex at {:?}",
                topology.vertices[vertex]
            ));
        }
    }
    Ok(())
}
