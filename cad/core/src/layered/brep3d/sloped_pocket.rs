//! Exact blind sloped-floor pocket subtraction (`BodyOp::SubtractSlopedPocket`).
//!
//! The pocket is a vertical prism from the horizontal top entry face at `z_max`
//! down to an arbitrary downward-facing floor plane. A vertical seam and side
//! wall span every ring segment; oblique floor arcs become exact cylinder-plane
//! ellipse trims.

use super::geom::{
    B_REP_EPS, eval_edge_use_point, orthonormal_frame, plane_basis, point_in_poly_2d, project_2d,
    sample_ring_2d,
};
use crate::layered::brep::{
    Edge, EdgeCurve, EdgeUse, Face, Point3, Region, Support, Topology, Vector3, wrap_angle,
};
use crate::layered::contours::{self, Source};
use boardstudio_contracts::ExactRing;
use cavalier_contours::polyline::PlineSource;
use cgmath::InnerSpace;
use std::f64::consts::PI;

const POLYGON_ANGLE_STEP: f64 = PI / 64.0;

#[derive(Clone, Copy)]
enum Seg2 {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    Arc {
        start: [f64; 2],
        end: [f64; 2],
        center: [f64; 2],
        radius: f64,
        sweep: f64,
    },
}

impl Seg2 {
    fn start(self) -> [f64; 2] {
        match self {
            Self::Line { start, .. } | Self::Arc { start, .. } => start,
        }
    }

    fn end(self) -> [f64; 2] {
        match self {
            Self::Line { end, .. } | Self::Arc { end, .. } => end,
        }
    }

    fn midpoint(self) -> [f64; 2] {
        match self {
            Self::Line { start, end } => [0.5 * (start[0] + end[0]), 0.5 * (start[1] + end[1])],
            Self::Arc {
                start,
                center,
                radius,
                sweep,
                ..
            } => {
                let angle = (start[1] - center[1]).atan2(start[0] - center[0]) + 0.5 * sweep;
                [
                    center[0] + radius * angle.cos(),
                    center[1] + radius * angle.sin(),
                ]
            }
        }
    }

    fn sample(self, out: &mut Vec<[f64; 2]>) {
        out.push(self.start());
        if let Self::Arc {
            start,
            center,
            radius,
            sweep,
            ..
        } = self
        {
            let steps = ((sweep.abs() / POLYGON_ANGLE_STEP).ceil() as usize).max(1);
            let angle0 = (start[1] - center[1]).atan2(start[0] - center[0]);
            for step in 1..steps {
                let angle = angle0 + sweep * (step as f64 / steps as f64);
                out.push([
                    center[0] + radius * angle.cos(),
                    center[1] + radius * angle.sin(),
                ]);
            }
        }
    }
}

/// Converts the canonical CCW exact ring into analytic 2D line and arc segments.
fn ring_segments(ring: &ExactRing, id: &str) -> Result<Vec<Seg2>, String> {
    let pline = contours::exact_ring_to_ring(ring, id, false)?;
    let sources = pline.sources();
    let mut segments = Vec::with_capacity(pline.vertex_count());
    for (index, (a, b)) in pline.iter_segments().enumerate() {
        let start = [a.x, a.y];
        let end = [b.x, b.y];
        if a.bulge == 0.0 {
            segments.push(Seg2::Line { start, end });
            continue;
        }
        let Some(Source::Circle(circle)) = sources[index].as_ref() else {
            return Err(format!(
                "SubtractSlopedPocket '{id}': arc segment {index} has no analytic circle source"
            ));
        };
        let center = circle.center;
        let radius = circle.radius;
        let sweep = 4.0 * a.bulge.atan();
        if !radius.is_finite() || radius <= B_REP_EPS || !sweep.is_finite() || sweep.abs() <= 1e-12
        {
            return Err(format!(
                "SubtractSlopedPocket '{id}': arc segment {index} is degenerate"
            ));
        }
        if sweep.abs() > PI {
            // Every top circle and bottom ellipse arc must sweep at most PI so
            // both analytic trims stay well-conditioned.
            let angle0 = (start[1] - center[1]).atan2(start[0] - center[0]);
            let mid_angle = angle0 + 0.5 * sweep;
            let mid = [
                center[0] + radius * mid_angle.cos(),
                center[1] + radius * mid_angle.sin(),
            ];
            let half = 0.5 * sweep;
            segments.push(Seg2::Arc {
                start,
                end: mid,
                center,
                radius,
                sweep: half,
            });
            segments.push(Seg2::Arc {
                start: mid,
                end,
                center,
                radius,
                sweep: half,
            });
        } else {
            segments.push(Seg2::Arc {
                start,
                end,
                center,
                radius,
                sweep,
            });
        }
    }
    if segments.len() < 2 {
        return Err(format!(
            "SubtractSlopedPocket '{id}': ring needs at least two segments"
        ));
    }
    Ok(segments)
}

fn polyline_distance(p: [f64; 2], polyline: &[[f64; 2]]) -> f64 {
    if polyline.len() < 2 {
        return f64::INFINITY;
    }
    let mut best = f64::INFINITY;
    for i in 0..polyline.len() {
        best = best.min(segment_distance(
            p,
            polyline[i],
            polyline[(i + 1) % polyline.len()],
        ));
    }
    best
}

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len2 = dx * dx + dy * dy;
    if len2 == 0.0 {
        return (p[0] - a[0]).hypot(p[1] - a[1]);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    (p[0] - (a[0] + t * dx)).hypot(p[1] - (a[1] + t * dy))
}

fn segments_cross(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> bool {
    let orient = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let d0 = orient(b0, b1, a0);
    let d1 = orient(b0, b1, a1);
    let d2 = orient(a0, a1, b0);
    let d3 = orient(a0, a1, b1);
    ((d0 > 0.0) != (d1 > 0.0)) && ((d2 > 0.0) != (d3 > 0.0))
}

/// Returns a contact point where two 2D segments cross or come within `B_REP_EPS`.
fn segment_contact_point(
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
        if segment_distance(p, s0, s1) <= B_REP_EPS {
            return Some(p);
        }
    }
    None
}

fn polyline_crossing_overlaps_floor(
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

fn bounds(polyline: &[[f64; 2]]) -> [f64; 4] {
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

fn bounds_disjoint(a: [f64; 4], b: [f64; 4]) -> bool {
    bounds_gap(a, b) > B_REP_EPS
}

fn bounds_gap(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dx = (a[0] - b[2]).max(b[0] - a[2]).max(0.0);
    let dy = (a[1] - b[3]).max(b[1] - a[3]).max(0.0);
    dx.hypot(dy)
}

fn polylines_distance(a: &[[f64; 2]], b: &[[f64; 2]]) -> f64 {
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
                .min(segment_distance(a0, b0, b1))
                .min(segment_distance(a1, b0, b1))
                .min(segment_distance(b0, a0, a1))
                .min(segment_distance(b1, a0, a1));
        }
    }
    best
}

fn parity_inside(p: [f64; 2], rings: &[Vec<[f64; 2]>]) -> bool {
    let mut inside = false;
    for ring in rings {
        if point_in_poly_2d(p, ring) {
            inside = !inside;
        }
    }
    inside
}

fn rings_xy(face: &Face, topology: &Topology) -> Vec<Vec<[f64; 2]>> {
    face.rings
        .iter()
        .map(|ring| {
            sample_ring_2d(
                ring,
                topology,
                Point3::new(0.0, 0.0, 0.0),
                Vector3::unit_x(),
                Vector3::unit_y(),
            )
        })
        .collect()
}

enum Fit {
    Inside,
    Outside,
    Collides,
}

fn entry_fit(
    face: &Face,
    topology: &Topology,
    origin: Point3,
    u_hat: Vector3,
    v_hat: Vector3,
    pocket_xy: &[[f64; 2]],
    z_max: f64,
) -> Fit {
    if face.rings.is_empty() {
        return Fit::Outside;
    }
    let rings: Vec<Vec<[f64; 2]>> = face
        .rings
        .iter()
        .map(|ring| sample_ring_2d(ring, topology, origin, u_hat, v_hat))
        .collect();
    let pocket: Vec<[f64; 2]> = pocket_xy
        .iter()
        .map(|&p| project_2d(Point3::new(p[0], p[1], z_max), origin, u_hat, v_hat))
        .collect();
    for &p in &pocket {
        if !point_in_poly_2d(p, &rings[0]) {
            return Fit::Outside;
        }
        for hole in &rings[1..] {
            if point_in_poly_2d(p, hole) {
                return Fit::Outside;
            }
        }
    }
    for ring in &rings {
        if polylines_distance(ring, &pocket) <= B_REP_EPS {
            return Fit::Outside;
        }
    }
    for ring in &rings {
        for &q in ring {
            if point_in_poly_2d(q, &pocket) {
                return Fit::Collides;
            }
        }
    }
    Fit::Inside
}

struct Prism<'a> {
    id: &'a str,
    polygon: &'a [[f64; 2]],
    z_min: f64,
    z_max: f64,
    floor_z: &'a dyn Fn(f64, f64) -> f64,
}

fn face_z_range(face: &Face, topology: &Topology) -> (f64, f64) {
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

fn round_face_collides(face: &Face, topology: &Topology, prism: &Prism<'_>) -> bool {
    let Support::Round {
        origin,
        axis,
        ref_x,
        lower: [t0, r0],
        upper: [t1, r1],
        ..
    } = face.support
    else {
        return false;
    };
    let ref_y = axis.cross(ref_x);
    let radius_at = |t: f64| r0 + (r1 - r0) * (t - t0) / (t1 - t0);

    // Conservative carrier bounds reject distant cylinders before sampling.
    let r_max = r0.max(r1);
    let radial_x = r_max * ref_x.x.hypot(ref_y.x);
    let radial_y = r_max * ref_x.y.hypot(ref_y.y);
    let axial_x = [origin.x + t0 * axis.x, origin.x + t1 * axis.x];
    let axial_y = [origin.y + t0 * axis.y, origin.y + t1 * axis.y];
    let carrier = [
        axial_x[0].min(axial_x[1]) - radial_x,
        axial_y[0].min(axial_y[1]) - radial_y,
        axial_x[0].max(axial_x[1]) + radial_x,
        axial_y[0].max(axial_y[1]) + radial_y,
    ];
    if bounds_disjoint(carrier, bounds(prism.polygon)) {
        return false;
    }

    // Recover the connected angular span covered by the face boundary.
    let mut angles = Vec::new();
    for ring in &face.rings {
        for &edge_use in ring {
            for step in 0..=32 {
                let p = eval_edge_use_point(edge_use, topology, step as f64 / 32.0);
                let t = (p - origin).dot(axis);
                let radial = p - (origin + axis * t);
                angles.push(radial.dot(ref_y).atan2(radial.dot(ref_x)));
            }
        }
    }
    if angles.is_empty() {
        return false;
    }
    angles.sort_by(f64::total_cmp);
    let (mut gap, mut gap_index) = (0.0_f64, 0_usize);
    for index in 0..angles.len() {
        let next = if index + 1 == angles.len() {
            angles[0] + 2.0 * PI
        } else {
            angles[index + 1]
        };
        let gap_here = next - angles[index];
        if gap_here > gap {
            gap = gap_here;
            gap_index = index;
        }
    }
    let theta_start = angles[(gap_index + 1) % angles.len()];
    let span = 2.0 * PI - gap;
    let theta_steps = ((span / 0.05).ceil() as usize).clamp(16, 256);

    // Restrict axial samples to the pocket height when the axis is vertical.
    let t_range = if axis.z.abs() > 1e-9 {
        let ta = (prism.z_min - origin.z) / axis.z;
        let tb = (prism.z_max - origin.z) / axis.z;
        let overlaps = [ta.min(tb).max(t0), ta.max(tb).min(t1)];
        if overlaps[0] <= overlaps[1] {
            overlaps
        } else {
            [t0, t1]
        }
    } else {
        [t0, t1]
    };
    for theta_step in 0..=theta_steps {
        let theta = theta_start + span * (theta_step as f64 / theta_steps as f64);
        let (sin, cos) = theta.sin_cos();
        for t_step in 0..=8 {
            let t = t_range[0] + (t_range[1] - t_range[0]) * (t_step as f64 / 8.0);
            let radius = radius_at(t);
            let p = origin + axis * t + (radius * cos) * ref_x + (radius * sin) * ref_y;
            let local_floor = (prism.floor_z)(p.x, p.y);
            if !local_floor.is_finite()
                || p.z <= local_floor - B_REP_EPS
                || p.z >= prism.z_max + B_REP_EPS
            {
                continue;
            }
            let xy = [p.x, p.y];
            if point_in_poly_2d(xy, prism.polygon)
                || polyline_distance(xy, prism.polygon) <= B_REP_EPS
            {
                return true;
            }
        }
    }
    false
}

fn check_other_faces(
    shell: &[Face],
    entry_face: usize,
    topology: &Topology,
    prism: &Prism<'_>,
) -> Result<(), String> {
    let id = prism.id;
    for (face_index, face) in shell.iter().enumerate() {
        if face_index == entry_face {
            continue;
        }
        match face.support {
            Support::Plane { origin, u, v } => {
                let (_, _, n_sup) = plane_basis(u, v)?;
                let outward = if face.forward { n_sup } else { -n_sup };
                if outward.z < -1e-6 {
                    // Downward planar face: the pocket floor must stay strictly above it.
                    let plane_z = |x: f64, y: f64| {
                        origin.z
                            - ((x - origin.x) * outward.x + (y - origin.y) * outward.y) / outward.z
                    };
                    let rings = rings_xy(face, topology);
                    for &p in prism.polygon {
                        if !parity_inside(p, &rings)
                            && rings
                                .iter()
                                .all(|ring| polyline_distance(p, ring) > B_REP_EPS)
                        {
                            continue;
                        }
                        let floor = (prism.floor_z)(p[0], p[1]);
                        if !floor.is_finite() || floor <= plane_z(p[0], p[1]) + B_REP_EPS {
                            return Err(format!(
                                "SubtractSlopedPocket '{id}' pierces a downward-facing shell face"
                            ));
                        }
                    }
                } else {
                    let (z_low, z_high) = face_z_range(face, topology);
                    if z_high <= prism.z_min + B_REP_EPS || z_low >= prism.z_max - B_REP_EPS {
                        continue;
                    }
                    let rings = rings_xy(face, topology);
                    let upward = outward.z > 1e-6;
                    let overlaps_above_local_floor = |x: f64, y: f64| {
                        let z_ref = if upward {
                            origin.z
                                - ((x - origin.x) * outward.x + (y - origin.y) * outward.y)
                                    / outward.z
                        } else {
                            z_high
                        };
                        let local_floor = (prism.floor_z)(x, y);
                        local_floor.is_finite()
                            && z_ref > local_floor - B_REP_EPS
                            && (!upward || z_ref < prism.z_max + B_REP_EPS)
                    };
                    for &p in prism.polygon {
                        if ((upward && parity_inside(p, &rings))
                            || rings
                                .iter()
                                .any(|ring| polyline_distance(p, ring) <= B_REP_EPS))
                            && overlaps_above_local_floor(p[0], p[1])
                        {
                            return Err(format!(
                                "SubtractSlopedPocket '{id}' collides with existing shell geometry"
                            ));
                        }
                    }
                    for ring in &rings {
                        for &q in ring {
                            if (point_in_poly_2d(q, prism.polygon)
                                || polyline_distance(q, prism.polygon) <= B_REP_EPS)
                                && overlaps_above_local_floor(q[0], q[1])
                            {
                                return Err(format!(
                                    "SubtractSlopedPocket '{id}' collides with existing shell geometry"
                                ));
                            }
                        }
                        if polyline_crossing_overlaps_floor(
                            ring,
                            prism.polygon,
                            &overlaps_above_local_floor,
                        ) {
                            return Err(format!(
                                "SubtractSlopedPocket '{id}' collides with existing shell geometry"
                            ));
                        }
                    }
                }
            }
            Support::Round { .. } => {
                let (z_low, z_high) = face_z_range(face, topology);
                if z_high <= prism.z_min + B_REP_EPS || z_low >= prism.z_max - B_REP_EPS {
                    continue;
                }
                if round_face_collides(face, topology, prism) {
                    return Err(format!(
                        "SubtractSlopedPocket '{id}' collides with existing shell geometry"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Subtracts a blind vertical-walled pocket with an arbitrary sloped floor.
pub(super) fn subtract_sloped_pocket_region(
    region: Region,
    id: &str,
    ring: &ExactRing,
    z_max: f64,
    floor_origin: Point3,
    floor_normal: Vector3,
) -> Result<Region, String> {
    if !z_max.is_finite() {
        return Err(format!("SubtractSlopedPocket '{id}' z_max must be finite"));
    }
    let normal_length = floor_normal.magnitude();
    if !normal_length.is_finite() || normal_length <= 1e-12 {
        return Err(format!(
            "SubtractSlopedPocket '{id}' floor normal must be finite and non-zero"
        ));
    }
    let unit_n = floor_normal / normal_length;
    if unit_n.z >= -1e-6 {
        return Err(format!(
            "SubtractSlopedPocket '{id}' floor normal must point downward"
        ));
    }
    let up = -unit_n;
    let floor_z = |x: f64, y: f64| {
        floor_origin.z
            - ((x - floor_origin.x) * unit_n.x + (y - floor_origin.y) * unit_n.y) / unit_n.z
    };

    let segments = ring_segments(ring, id)?;
    let mut pocket_xy = Vec::new();
    for segment in &segments {
        segment.sample(&mut pocket_xy);
    }
    let check_below_top = |p: [f64; 2]| -> Result<(), String> {
        let z = floor_z(p[0], p[1]);
        if !z.is_finite() || z >= z_max - B_REP_EPS {
            return Err(format!(
                "SubtractSlopedPocket '{id}' floor reaches or exceeds the pocket top at ({}, {})",
                p[0], p[1]
            ));
        }
        Ok(())
    };
    for &p in &pocket_xy {
        check_below_top(p)?;
    }
    let uphill_angle = (unit_n.x.hypot(unit_n.y) > 1e-12).then(|| unit_n.y.atan2(unit_n.x));
    for segment in &segments {
        check_below_top(segment.midpoint())?;
        if let (
            Some(uphill),
            Seg2::Arc {
                start,
                center,
                radius,
                sweep,
                ..
            },
        ) = (uphill_angle, *segment)
        {
            let start_angle = (start[1] - center[1]).atan2(start[0] - center[0]);
            let delta = if sweep > 0.0 {
                (uphill - start_angle).rem_euclid(2.0 * PI)
            } else {
                -((start_angle - uphill).rem_euclid(2.0 * PI))
            };
            if delta.abs() <= sweep.abs() + 1e-12 {
                check_below_top([
                    center[0] + radius * uphill.cos(),
                    center[1] + radius * uphill.sin(),
                ])?;
            }
        }
    }
    let pocket_z_min = pocket_xy
        .iter()
        .map(|p| floor_z(p[0], p[1]))
        .fold(f64::INFINITY, f64::min);

    // Locate the single horizontal planar entry face at z_max that contains the ring.
    let mut entries = Vec::new();
    for (shell_index, shell) in region.shells.iter().enumerate() {
        for (face_index, face) in shell.iter().enumerate() {
            let Support::Plane { origin, u, v } = face.support else {
                continue;
            };
            let Ok((u_hat, v_hat, n_sup)) = plane_basis(u, v) else {
                continue;
            };
            let outward = if face.forward { n_sup } else { -n_sup };
            if outward.z <= 1.0 - 1e-6 || (origin.z - z_max).abs() >= B_REP_EPS {
                continue;
            }
            match entry_fit(
                face,
                &region.topology,
                origin,
                u_hat,
                v_hat,
                &pocket_xy,
                z_max,
            ) {
                Fit::Inside => entries.push((shell_index, face_index)),
                Fit::Collides => {
                    return Err(format!(
                        "SubtractSlopedPocket '{id}' collides with an existing opening or interior boundary"
                    ));
                }
                Fit::Outside => {}
            }
        }
    }
    let [(shell_index, entry_face)] = entries.as_slice() else {
        return if entries.is_empty() {
            Err(format!(
                "SubtractSlopedPocket '{id}' ring does not lie inside a horizontal top entry face"
            ))
        } else {
            Err(format!(
                "SubtractSlopedPocket '{id}' ring matches more than one entry face"
            ))
        };
    };

    let prism = Prism {
        id,
        polygon: &pocket_xy,
        z_min: pocket_z_min,
        z_max,
        floor_z: &floor_z,
    };
    check_other_faces(
        &region.shells[*shell_index],
        *entry_face,
        &region.topology,
        &prism,
    )?;

    let mut topology = region.topology;
    let mut shells = region.shells;
    let mut faces = std::mem::take(&mut shells[*shell_index]);

    // Allocate one shared vertex pair per segment and one seam edge each.
    let count = segments.len();
    let mut top_vertices = Vec::with_capacity(count);
    let mut bottom_vertices = Vec::with_capacity(count);
    for segment in &segments {
        let [x, y] = segment.start();
        top_vertices.push(topology.vertices.len());
        topology.vertices.push(Point3::new(x, y, z_max));
        bottom_vertices.push(topology.vertices.len());
        topology.vertices.push(Point3::new(x, y, floor_z(x, y)));
    }
    let mut seams = Vec::with_capacity(count);
    for index in 0..count {
        seams.push(topology.edges.len());
        topology.edges.push(Edge {
            vertices: [bottom_vertices[index], top_vertices[index]],
            curve: EdgeCurve::Line,
        });
    }

    let mut top_edges = Vec::with_capacity(count);
    let mut bottom_edges = Vec::with_capacity(count);
    let horizontal_floor = up.x.hypot(up.y) <= 1e-12;
    for (index, segment) in segments.iter().enumerate() {
        let next = (index + 1) % count;
        let (curve, bottom_curve) = match *segment {
            Seg2::Line { .. } => (EdgeCurve::Line, EdgeCurve::Line),
            Seg2::Arc {
                center,
                radius,
                sweep,
                ..
            } => {
                let top_curve = EdgeCurve::Circle {
                    center: Point3::new(center[0], center[1], z_max),
                    normal: Vector3::unit_z(),
                    ref_x: Vector3::unit_x(),
                    radius,
                    sweep,
                };
                let bottom_curve = if horizontal_floor {
                    EdgeCurve::Circle {
                        center: Point3::new(center[0], center[1], floor_z(center[0], center[1])),
                        normal: Vector3::unit_z(),
                        ref_x: Vector3::unit_x(),
                        radius,
                        sweep,
                    }
                } else {
                    ellipse_curve(
                        center,
                        radius,
                        sweep,
                        up,
                        floor_z(center[0], center[1]),
                        &topology,
                        [bottom_vertices[index], bottom_vertices[next]],
                    )?
                };
                (top_curve, bottom_curve)
            }
        };
        top_edges.push(topology.edges.len());
        topology.edges.push(Edge {
            vertices: [top_vertices[index], top_vertices[next]],
            curve,
        });
        bottom_edges.push(topology.edges.len());
        topology.edges.push(Edge {
            vertices: [bottom_vertices[index], bottom_vertices[next]],
            curve: bottom_curve,
        });
    }

    // Reverse the CCW top ring into a hole of the horizontal entry face, then
    // flip if the entry face itself is reversed (`forward: false`).
    let mut hole = Vec::with_capacity(count);
    for index in (0..count).rev() {
        hole.push(EdgeUse {
            index: top_edges[index],
            forward: false,
        });
    }
    if !faces[*entry_face].forward {
        crate::layered::brep::reverse(&mut hole);
    }
    faces[*entry_face].strips.clear();
    faces[*entry_face].rings.push(hole);

    // Vertical side walls with an exact line, cylinder or cylinder-ellipse patch.
    for (index, segment) in segments.iter().enumerate() {
        let next = (index + 1) % count;
        let ring = vec![
            EdgeUse {
                index: top_edges[index],
                forward: true,
            },
            EdgeUse {
                index: seams[next],
                forward: false,
            },
            EdgeUse {
                index: bottom_edges[index],
                forward: false,
            },
            EdgeUse {
                index: seams[index],
                forward: true,
            },
        ];
        let support = match *segment {
            Seg2::Line { start, .. } => {
                let [x0, y0] = start;
                let [x1, y1] = segment.end();
                let length = (x1 - x0).hypot(y1 - y0);
                let tangent = Vector3::new((x1 - x0) / length, (y1 - y0) / length, 0.0);
                Support::Plane {
                    origin: Point3::new(x0, y0, floor_z(x0, y0)),
                    u: tangent,
                    v: -Vector3::unit_z(),
                }
            }
            Seg2::Arc {
                center,
                radius,
                sweep,
                ..
            } => {
                let ccw = sweep > 0.0;
                let slope_tan = up.x.hypot(up.y) / up.z;
                let z_lo = (floor_z(center[0], center[1]) - radius * slope_tan)
                    .min(floor_z(segment.start()[0], segment.start()[1]))
                    .min(floor_z(segment.end()[0], segment.end()[1]))
                    - 0.1;
                Support::vertical_round(center, [z_lo, radius], [z_max, radius], !ccw)
            }
        };
        faces.push(Face {
            rings: vec![ring],
            support,
            forward: true,
            strips: Vec::new(),
        });
    }

    // Sloped floor plane with outward normal `up` (into the pocket void).
    let (floor_u, floor_v) = orthonormal_frame(up);
    faces.push(Face {
        rings: vec![
            bottom_edges
                .iter()
                .map(|&index| EdgeUse {
                    index,
                    forward: true,
                })
                .collect(),
        ],
        support: Support::Plane {
            origin: floor_origin,
            u: floor_u,
            v: floor_v,
        },
        forward: true,
        strips: Vec::new(),
    });

    shells[*shell_index] = faces;
    let all_faces = shells.into_iter().flatten().collect();
    Region::new(topology, all_faces)
}

fn ellipse_curve(
    center: [f64; 2],
    radius: f64,
    sweep: f64,
    up: Vector3,
    center_z: f64,
    topology: &Topology,
    vertices: [usize; 2],
) -> Result<EdgeCurve, String> {
    let projection = Vector3::unit_z() - up.z * up;
    let direction = projection.magnitude();
    if !direction.is_finite() || direction <= 1e-12 {
        return Err("sloped pocket floor is vertical".into());
    }
    let major_axis = projection / direction;
    let ellipse_normal = up;
    let minor_axis = ellipse_normal.cross(major_axis);
    let major_radius = radius / up.z;
    let minor_radius = radius;
    let center = Point3::new(center[0], center[1], center_z);
    let s_at = |p: Point3| {
        let d = p - center;
        (d.dot(minor_axis) / minor_radius).atan2(d.dot(major_axis) / major_radius)
    };
    let s0 = s_at(topology.vertices[vertices[0]]);
    let s1 = s_at(topology.vertices[vertices[1]]);
    let sign = if sweep > 0.0 { 1.0 } else { -1.0 };
    let mut ds = wrap_angle(s1 - s0);
    if ds * sign <= 0.0 {
        ds += sign * 2.0 * PI;
    }
    Ok(EdgeCurve::Ellipse {
        center,
        normal: ellipse_normal,
        major_axis,
        major_radius,
        minor_radius,
        start_angle: s0,
        sweep: ds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_contracts::{RingSegment, Vec2};

    #[test]
    fn full_circle_ring_splits_into_semicircle_arcs() {
        let ring = ExactRing {
            start: Vec2 { x: 10.0, y: 0.0 },
            segments: vec![RingSegment::Arc {
                end: Vec2 { x: 10.0, y: 0.0 },
                center: Vec2 { x: 0.0, y: 0.0 },
                ccw: true,
            }],
        };
        let segments = ring_segments(&ring, "circle").expect("full circle ring");
        assert_eq!(segments.len(), 2);
        for segment in segments {
            match segment {
                Seg2::Arc { radius, sweep, .. } => {
                    assert!((radius - 10.0).abs() < 1e-9);
                    assert!(sweep > 0.0 && sweep <= PI);
                }
                Seg2::Line { .. } => panic!("analytic full circle must stay arc-only"),
            }
        }
    }

    #[test]
    fn floor_reaching_the_top_is_rejected_before_topology_changes() {
        let input = crate::test_support::ops_case(
            vec![crate::test_support::extrude(
                "stock",
                crate::test_support::exact_rect(0.0, 0.0, 10.0, 10.0),
                0.0,
                10.0,
            )],
            false,
        );
        let region = crate::layered::build_layered_case(&input)
            .expect("stock model")
            .regions
            .into_iter()
            .next()
            .expect("one region");
        let ring = crate::test_support::exact_rect(2.0, 2.0, 8.0, 8.0);
        let error = match subtract_sloped_pocket_region(
            region,
            "at-top",
            &ring,
            10.0,
            Point3::new(5.0, 5.0, 10.0),
            Vector3::new(0.0, 0.0, -1.0),
        ) {
            Ok(_) => panic!("floor at z_max must be rejected"),
            Err(error) => error,
        };
        assert!(error.contains("floor reaches"), "{error}");
    }

    #[test]
    fn crossing_polylines_report_zero_clearance_and_disjoint_ones_report_distance() {
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let crossing = [[-1.0, 4.0], [5.0, 4.0], [5.0, 6.0], [-1.0, 6.0]];
        assert_eq!(polylines_distance(&square, &crossing), 0.0);
        let disjoint = [[12.0, 0.0], [13.0, 0.0], [13.0, 1.0], [12.0, 1.0]];
        assert!((polylines_distance(&square, &disjoint) - 2.0).abs() < 1e-12);
        let touching = [[10.0, 4.0], [12.0, 4.0], [12.0, 6.0], [10.0, 6.0]];
        assert_eq!(polylines_distance(&square, &touching), 0.0);
    }

    #[test]
    fn subtract_sloped_pocket_handles_reversed_entry_face_orientation() {
        let input = crate::test_support::ops_case(
            vec![crate::test_support::extrude(
                "stock",
                crate::test_support::exact_rect(0.0, 0.0, 30.0, 20.0),
                0.0,
                10.0,
            )],
            false,
        );
        let region = crate::layered::build_layered_case(&input)
            .expect("stock model")
            .regions
            .into_iter()
            .next()
            .expect("one region");
        let topology = region.topology;
        let mut faces: Vec<Face> = region.shells.into_iter().flatten().collect();
        let top_face = faces
            .iter()
            .position(|face| {
                let Support::Plane { origin, u, v } = face.support else {
                    return false;
                };
                let Ok((_, _, n_sup)) = plane_basis(u, v) else {
                    return false;
                };
                let outward = if face.forward { n_sup } else { -n_sup };
                outward.z > 1.0 - 1e-6 && (origin.z - 10.0).abs() < B_REP_EPS
            })
            .expect("top cap face");
        let Support::Plane { origin, u, v } = faces[top_face].support else {
            unreachable!();
        };
        faces[top_face].support = Support::Plane { origin, u, v: -v };
        faces[top_face].forward = !faces[top_face].forward;
        for ring in &mut faces[top_face].rings {
            crate::layered::brep::reverse(ring);
        }
        faces[top_face].strips.clear();
        let flipped_region = Region::new(topology, faces).expect("valid reversed-top region");

        let ring = crate::test_support::exact_rect(5.0, 4.0, 20.0, 14.0);
        let out = subtract_sloped_pocket_region(
            flipped_region,
            "flipped-entry",
            &ring,
            10.0,
            Point3::new(10.0, 4.0, 3.0),
            Vector3::new(0.0, -0.1, -1.0).normalize(),
        )
        .expect("subtract_sloped_pocket_region must orient hole on forward=false face");
        let vol = crate::layered::brep::shell_signed_volume(&out.topology, &out.shells[0])
            .expect("signed volume");
        assert!(
            vol > 0.0 && vol < 30.0 * 20.0 * 10.0,
            "unexpected volume {vol}"
        );
        assert!(!out.topology.edges.is_empty());
    }

    #[test]
    fn rejects_pocket_crossing_long_vertical_wall_with_external_endpoints() {
        // Cut a long recessed shelf across the underside (x: 0..40, y: 12..14, z: 0..6)
        // so its vertical planar walls span y=12 and y=14 from x=0 to x=40.
        // A sloped pocket over x: 10..30, y: 6..20 has NO vertex on those walls and
        // NO wall endpoint inside the pocket, yet crosses straight through them.
        let input = crate::test_support::ops_case(
            vec![
                crate::test_support::extrude(
                    "stock",
                    crate::test_support::exact_rect(0.0, 0.0, 40.0, 30.0),
                    0.0,
                    10.0,
                ),
                boardstudio_contracts::BodyOp::SubtractPrism {
                    id: "under-channel".into(),
                    ring: crate::test_support::exact_rect(1.0, 12.0, 39.0, 14.0),
                    z_min: 0.0,
                    z_max: 6.0,
                    semantic: None,
                },
            ],
            false,
        );
        let region = crate::layered::build_layered_case(&input)
            .expect("stock with under-channel")
            .regions
            .into_iter()
            .next()
            .expect("one region");
        let ring = crate::test_support::exact_rect(10.0, 6.0, 30.0, 20.0);
        let error = match subtract_sloped_pocket_region(
            region,
            "crosses-wall",
            &ring,
            10.0,
            Point3::new(20.0, 6.0, 4.0),
            Vector3::new(0.0, -0.1, -1.0).normalize(),
        ) {
            Ok(_) => panic!("pocket crossing an interior vertical wall must be rejected"),
            Err(error) => error,
        };
        assert!(error.contains("collides"), "{error}");
    }

    #[test]
    fn rejects_arc_whose_interior_uphill_extremum_exceeds_z_max() {
        let input = crate::test_support::ops_case(
            vec![crate::test_support::extrude(
                "stock",
                crate::test_support::exact_rect(0.0, 0.0, 40.0, 40.0),
                0.0,
                10.0,
            )],
            false,
        );
        let region = crate::layered::build_layered_case(&input)
            .expect("stock model")
            .regions
            .into_iter()
            .next()
            .expect("one region");
        // Quarter-circle arc centered at (20, 20), r=10, from (10, 20) to (20, 10) CCW:
        // endpoints are at y=20 and y=10, midpoint is at (20 - 7.07, 20 - 7.07).
        // With pure -Y uphill normal (0, -sin, -cos) and plane z = 10 at y = 10.1,
        // the arc's uphill bulge at y=10 (or along an interior angle) exceeds z_max.
        // Place an arc sweeping from (-135 deg) to (-45 deg) so its uphill (-90 deg)
        // apex sits at (20, 10) while a 120-deg arc from (-150 deg) to (-30 deg) has
        // an off-midpoint interior uphill apex at angle -60 deg under tilted normal.
        let r = 8.0_f64;
        let cx = 20.0_f64;
        let cy = 20.0_f64;
        let a0 = (-160.0_f64).to_radians();
        let a1 = (-40.0_f64).to_radians();
        let p0 = Vec2 {
            x: cx + r * a0.cos(),
            y: cy + r * a0.sin(),
        };
        let p1 = Vec2 {
            x: cx + r * a1.cos(),
            y: cy + r * a1.sin(),
        };
        let p2 = Vec2 { x: 24.0, y: 26.0 };
        let ring = ExactRing {
            start: p0,
            segments: vec![
                RingSegment::Arc {
                    end: p1,
                    center: Vec2 { x: cx, y: cy },
                    ccw: true,
                },
                RingSegment::Line { end: p2 },
                RingSegment::Line { end: p0 },
            ],
        };
        // Uphill direction at -60 deg (interior to [-160, -40], off midpoint -100 deg):
        let uphill = (-60.0_f64).to_radians();
        let slope = 0.25_f64;
        let normal = Vector3::new(slope * uphill.cos(), slope * uphill.sin(), -1.0).normalize();
        // Set plane so the exact -60 deg apex reaches z = 10.05 (> z_max = 10.0)
        // while endpoints and midpoint remain strictly below 10.0.
        let apex = Point3::new(cx + r * uphill.cos(), cy + r * uphill.sin(), 10.05);
        let error = match subtract_sloped_pocket_region(
            region,
            "arc-uphill-breach",
            &ring,
            10.0,
            apex,
            normal,
        ) {
            Ok(_) => panic!("arc whose interior uphill extremum exceeds z_max must be rejected"),
            Err(error) => error,
        };
        assert!(error.contains("floor reaches"), "{error}");
    }
}
