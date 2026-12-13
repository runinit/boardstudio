use crate::layered::brep::{
    Edge, EdgeCurve, EdgeUse, Face, Point3, Ring, Support, Topology, Vector3, curved_segment_area2,
};
use cgmath::{EuclideanSpace, InnerSpace};

pub(in crate::layered) const B_REP_EPS: f64 = 1e-9;

/// Constructs right-handed orthonormal `(u, v)` perpendicular to `unit_axis` (`u x v == unit_axis`).
pub(in crate::layered) fn orthonormal_frame(unit_axis: Vector3) -> (Vector3, Vector3) {
    let ax = unit_axis.x.abs();
    let ay = unit_axis.y.abs();
    let az = unit_axis.z.abs();
    let basis = if ax <= ay && ax <= az {
        Vector3::unit_x()
    } else if ay <= az {
        Vector3::unit_y()
    } else {
        Vector3::unit_z()
    };
    let u = basis.cross(unit_axis).normalize();
    let v = unit_axis.cross(u);
    (u, v)
}

/// Returns `(u_hat, v_hat, n_hat)` with `u_hat x v_hat == n_hat` for a `Support::Plane`.
pub(in crate::layered) fn plane_basis(
    u: Vector3,
    v: Vector3,
) -> Result<(Vector3, Vector3, Vector3), String> {
    let w = u.cross(v);
    let w_len = w.magnitude();
    let u_len = u.magnitude();
    if !w_len.is_finite() || w_len <= 1e-12 || !u_len.is_finite() || u_len <= 1e-12 {
        return Err("degenerate planar support basis".into());
    }
    let u_hat = u / u_len;
    let n_hat = w / w_len;
    let v_hat = n_hat.cross(u_hat);
    Ok((u_hat, v_hat, n_hat))
}

pub(in crate::layered) fn project_2d(
    p: Point3,
    origin: Point3,
    u_hat: Vector3,
    v_hat: Vector3,
) -> [f64; 2] {
    let d = p - origin;
    [d.dot(u_hat), d.dot(v_hat)]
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

/// Evaluates an `Edge` at parameter `u in [0.0, 1.0]` in its stored direction (`vertices[0] -> vertices[1]`).
pub(in crate::layered) fn eval_edge_point(edge: &Edge, topology: &Topology, u: f64) -> Point3 {
    let [a, b] = edge.vertices.map(|idx| topology.vertices[idx]);
    match ConicFrame::from_curve(edge.curve, a) {
        Some(frame) => frame.eval(u),
        None => a + (b - a) * u,
    }
}

/// Evaluates an `EdgeUse` at `u in [0.0, 1.0]` in the `EdgeUse`'s directed orientation.
pub(in crate::layered) fn eval_edge_use_point(
    edge_use: EdgeUse,
    topology: &Topology,
    u: f64,
) -> Point3 {
    let edge = &topology.edges[edge_use.index];
    eval_edge_point(edge, topology, if edge_use.forward { u } else { 1.0 - u })
}

pub(in crate::layered) fn ring_signed_area2_plane(
    ring: &Ring,
    topology: &Topology,
    n_hat: Vector3,
) -> Result<f64, String> {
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

/// Samples a closed planar `ring` into a 2D polygon in `(u_hat, v_hat)` for point-in-ring tests.
pub(in crate::layered) fn sample_ring_2d(
    ring: &Ring,
    topology: &Topology,
    origin: Point3,
    u_hat: Vector3,
    v_hat: Vector3,
) -> Vec<[f64; 2]> {
    let mut pts = Vec::new();
    for &edge_use in ring {
        let steps = match topology.edges[edge_use.index].curve {
            EdgeCurve::Line => 1,
            EdgeCurve::Circle { radius, sweep, .. } => {
                let target = 1e-6_f64;
                let span = 4. * (0.5 * (target / radius.max(1e-9))).sqrt().min(1.).asin();
                ((sweep.abs() / span.max(1e-4)).ceil() as usize).clamp(4, 256)
            }
            EdgeCurve::Ellipse {
                major_radius,
                sweep,
                ..
            } => {
                let target = 1e-6_f64;
                let span = 4.
                    * (0.5 * (target / major_radius.max(1e-9)))
                        .sqrt()
                        .min(1.)
                        .asin();
                ((sweep.abs() / span.max(1e-4)).ceil() as usize).clamp(4, 256)
            }
        };
        for step in 0..steps {
            let u = step as f64 / steps as f64;
            let p = eval_edge_use_point(edge_use, topology, u);
            pts.push(project_2d(p, origin, u_hat, v_hat));
        }
    }
    pts
}

pub(in crate::layered) fn point_in_poly_2d(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x_int = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if p[0] < x_int {
                inside = !inside;
            }
        }
    }
    inside
}

/// Groups closed planar loops (positive signed area = outer, negative = hole) into `(outer, holes...)` faces.
pub(in crate::layered) fn group_planar_loops(
    loops: Vec<Ring>,
    topology: &Topology,
    origin: Point3,
    u_hat: Vector3,
    v_hat: Vector3,
    n_hat: Vector3,
) -> Result<Vec<Vec<Ring>>, String> {
    let mut outers: Vec<(f64, Vec<[f64; 2]>, Vec<Ring>)> = Vec::new();
    let mut holes: Vec<(Ring, [f64; 2])> = Vec::new();

    for ring in loops {
        let area2 = ring_signed_area2_plane(&ring, topology, n_hat)?;
        if area2.abs() <= 1e-12 {
            continue;
        }
        let poly = sample_ring_2d(&ring, topology, origin, u_hat, v_hat);
        if area2 > 0. {
            outers.push((area2, poly, vec![ring]));
        } else {
            let sample = poly
                .first()
                .copied()
                .ok_or("empty hole ring in planar grouping")?;
            holes.push((ring, sample));
        }
    }

    for (hole_ring, sample) in holes {
        let host = outers
            .iter_mut()
            .filter(|(_, poly, _)| point_in_poly_2d(sample, poly))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let (_, _, rings) = host.ok_or("hole loop has no enclosing outer loop")?;
        rings.push(hole_ring);
    }

    Ok(outers.into_iter().map(|(_, _, rings)| rings).collect())
}

pub(in crate::layered) fn z_on_plane(origin: Point3, unit_n: Vector3, x: f64, y: f64) -> f64 {
    if unit_n.y == 0.0 && unit_n.x == 0.0 {
        origin.z
    } else {
        (origin.to_vec().dot(unit_n) - x * unit_n.x - y * unit_n.y) / unit_n.z
    }
}

pub(in crate::layered) fn segment_dist_2d(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len2 = dx * dx + dy * dy;
    if len2 == 0. {
        return (q[0] - a[0]).hypot(q[1] - a[1]);
    }
    let t = (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    let px = a[0] + t * dx;
    let py = a[1] + t * dy;
    (q[0] - px).hypot(q[1] - py)
}

pub(in crate::layered) fn polyline_distance(p: [f64; 2], polyline: &[[f64; 2]]) -> f64 {
    if polyline.len() < 2 {
        return f64::INFINITY;
    }
    let mut best = f64::INFINITY;
    for i in 0..polyline.len() {
        best = best.min(segment_dist_2d(
            p,
            polyline[i],
            polyline[(i + 1) % polyline.len()],
        ));
    }
    best
}

pub(in crate::layered) fn segments_cross(
    a0: [f64; 2],
    a1: [f64; 2],
    b0: [f64; 2],
    b1: [f64; 2],
) -> bool {
    let orient = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let d0 = orient(b0, b1, a0);
    let d1 = orient(b0, b1, a1);
    let d2 = orient(a0, a1, b0);
    let d3 = orient(a0, a1, b1);
    ((d0 > 0.0) != (d1 > 0.0)) && ((d2 > 0.0) != (d3 > 0.0))
}

pub(in crate::layered) fn bounds(polyline: &[[f64; 2]]) -> [f64; 4] {
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for p in polyline {
        bounds[0] = bounds[0].min(p[0]);
        bounds[1] = bounds[1].min(p[1]);
        bounds[2] = bounds[2].max(p[0]);
        bounds[3] = bounds[3].max(p[1]);
    }
    bounds
}

pub(in crate::layered) fn bounds_gap(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dx = (a[0] - b[2]).max(b[0] - a[2]).max(0.0);
    let dy = (a[1] - b[3]).max(b[1] - a[3]).max(0.0);
    dx.hypot(dy)
}

pub(in crate::layered) fn bounds_disjoint(a: [f64; 4], b: [f64; 4]) -> bool {
    bounds_gap(a, b) > B_REP_EPS
}

pub(in crate::layered) fn polylines_distance(a: &[[f64; 2]], b: &[[f64; 2]]) -> f64 {
    if a.len() < 2 || b.len() < 2 {
        return f64::INFINITY;
    }
    // Box separation is a true lower bound: no pair of segments can be closer.
    let gap = bounds_gap(bounds(a), bounds(b));
    if gap > B_REP_EPS {
        return gap;
    }
    let mut best = f64::INFINITY;
    for i in 0..a.len() {
        let a0 = a[i];
        let a1 = a[(i + 1) % a.len()];
        for j in 0..b.len() {
            let b0 = b[j];
            let b1 = b[(j + 1) % b.len()];
            if segments_cross(a0, a1, b0, b1) {
                return 0.0;
            }
            best = best
                .min(segment_dist_2d(a0, b0, b1))
                .min(segment_dist_2d(a1, b0, b1))
                .min(segment_dist_2d(b0, a0, a1))
                .min(segment_dist_2d(b1, a0, a1));
        }
    }
    best
}

pub(in crate::layered) fn parity_inside(p: [f64; 2], rings: &[Vec<[f64; 2]>]) -> bool {
    let mut inside = false;
    for ring in rings {
        if point_in_poly_2d(p, ring) {
            inside = !inside;
        }
    }
    inside
}

pub(in crate::layered) fn segment_contact_point(
    a0: [f64; 2],
    a1: [f64; 2],
    b0: [f64; 2],
    b1: [f64; 2],
) -> Option<[f64; 2]> {
    if segments_cross(a0, a1, b0, b1) {
        let r = [a1[0] - a0[0], a1[1] - a0[1]];
        let s = [b1[0] - b0[0], b1[1] - b0[1]];
        let denom = r[0] * s[1] - r[1] * s[0];
        if denom.abs() > 1e-18 {
            let t = (((b0[0] - a0[0]) * s[1] - (b0[1] - a0[1]) * s[0]) / denom).clamp(0.0, 1.0);
            return Some([a0[0] + t * r[0], a0[1] + t * r[1]]);
        }
        return Some([0.5 * (a0[0] + a1[0]), 0.5 * (a0[1] + a1[1])]);
    }
    for (p, s0, s1) in [(a0, b0, b1), (a1, b0, b1), (b0, a0, a1), (b1, a0, a1)] {
        if segment_dist_2d(p, s0, s1) <= B_REP_EPS {
            return Some(p);
        }
    }
    None
}

pub(in crate::layered) fn polyline_crossing_overlaps_floor(
    ring: &[[f64; 2]],
    polygon: &[[f64; 2]],
    overlaps_above_local_floor: &dyn Fn(f64, f64) -> bool,
) -> bool {
    if ring.len() < 2 || polygon.len() < 2 {
        return false;
    }
    if bounds_gap(bounds(ring), bounds(polygon)) > B_REP_EPS {
        return false;
    }
    for i in 0..ring.len() {
        let a0 = ring[i];
        let a1 = ring[(i + 1) % ring.len()];
        for j in 0..polygon.len() {
            let b0 = polygon[j];
            let b1 = polygon[(j + 1) % polygon.len()];
            if let Some(contact) = segment_contact_point(a0, a1, b0, b1)
                && overlaps_above_local_floor(contact[0], contact[1])
            {
                return true;
            }
        }
    }
    false
}

pub(in crate::layered) fn face_z_range(face: &Face, topology: &Topology) -> (f64, f64) {
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for ring in &face.rings {
        for &edge_use in ring {
            let edge = &topology.edges[edge_use.index];
            for vertex in edge.vertices {
                let z = topology.vertices[vertex].z;
                low = low.min(z);
                high = high.max(z);
            }
            match edge.curve {
                EdgeCurve::Line => {}
                EdgeCurve::Circle {
                    center,
                    normal,
                    ref_x,
                    radius,
                    ..
                } => {
                    // Full-carrier amplitude is conservative for partial arcs.
                    let ref_y = normal.cross(ref_x);
                    let amplitude = radius * ref_x.z.hypot(ref_y.z);
                    low = low.min(center.z - amplitude);
                    high = high.max(center.z + amplitude);
                }
                EdgeCurve::Ellipse {
                    center,
                    normal,
                    major_axis,
                    major_radius,
                    minor_radius,
                    ..
                } => {
                    let minor_axis = normal.cross(major_axis);
                    let amplitude =
                        (major_radius * major_axis.z).hypot(minor_radius * minor_axis.z);
                    low = low.min(center.z - amplitude);
                    high = high.max(center.z + amplitude);
                }
            }
        }
    }
    if let Support::Round {
        origin,
        axis,
        lower: [t0, r0],
        upper: [t1, r1],
        ..
    } = face.support
    {
        let radial = (1.0 - axis.z * axis.z).max(0.0).sqrt();
        let radius = r0.max(r1);
        let z0 = origin.z + t0 * axis.z;
        let z1 = origin.z + t1 * axis.z;
        low = low.min(z0.min(z1) - radius * radial);
        high = high.max(z0.max(z1) + radius * radial);
    }
    (low, high)
}
