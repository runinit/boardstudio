//! Exact 3D B-rep operations (`ClipPlane`, `CrossBore`) on validated layer shells.

use super::brep::{Edge, EdgeCurve, EdgeUse, Point3, Region, Ring, Topology, Vector3};
use boardstudio_contracts::BodyOp;
use cgmath::InnerSpace;
use std::f64::consts::{PI, TAU};

pub(super) mod clip;
pub(super) mod cross_bore;

pub(super) const B_REP_EPS: f64 = 1e-9;

pub(super) fn apply_op(region: Region, op: &BodyOp) -> Result<Region, String> {
    match op {
        BodyOp::ClipPlane {
            id, origin, normal, ..
        } => clip::clip_region(
            region,
            id,
            Point3::new(origin.x, origin.y, origin.z),
            Vector3::new(normal.x, normal.y, normal.z),
        ),
        BodyOp::CrossBore {
            id,
            origin,
            axis,
            radius,
            depth,
            ..
        } => cross_bore::cross_bore_region(
            region,
            id,
            Point3::new(origin.x, origin.y, origin.z),
            Vector3::new(axis.x, axis.y, axis.z),
            *radius,
            *depth,
        ),
        _ => Err("unsupported non-3D op in brep3d".into()),
    }
}

pub(super) fn wrap_angle(angle: f64) -> f64 {
    let wrapped = angle.rem_euclid(TAU);
    if wrapped > PI { wrapped - TAU } else { wrapped }
}

/// Constructs right-handed orthonormal `(u, v)` perpendicular to `unit_axis` (`u x v == unit_axis`).
pub(super) fn orthonormal_frame(unit_axis: Vector3) -> (Vector3, Vector3) {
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
pub(super) fn plane_basis(u: Vector3, v: Vector3) -> Result<(Vector3, Vector3, Vector3), String> {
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

pub(super) fn project_2d(p: Point3, origin: Point3, u_hat: Vector3, v_hat: Vector3) -> [f64; 2] {
    let d = p - origin;
    [d.dot(u_hat), d.dot(v_hat)]
}

/// Evaluates an `Edge` at parameter `u in [0.0, 1.0]` in its stored direction (`vertices[0] -> vertices[1]`).
pub(super) fn eval_edge_point(edge: &Edge, topology: &Topology, u: f64) -> Point3 {
    let [a, b] = edge.vertices.map(|idx| topology.vertices[idx]);
    match edge.curve {
        EdgeCurve::Line => a + (b - a) * u,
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
            let angle = start + u * sweep;
            let (sin, cos) = angle.sin_cos();
            center + (radius * cos) * ref_x + (radius * sin) * ref_y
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
            let angle = start_angle + u * sweep;
            let (sin, cos) = angle.sin_cos();
            center + (major_radius * cos) * major_axis + (minor_radius * sin) * minor_axis
        }
    }
}

/// Evaluates an `EdgeUse` at `u in [0.0, 1.0]` in the `EdgeUse`'s directed orientation.
pub(super) fn eval_edge_use_point(edge_use: EdgeUse, topology: &Topology, u: f64) -> Point3 {
    let edge = &topology.edges[edge_use.index];
    eval_edge_point(edge, topology, if edge_use.forward { u } else { 1.0 - u })
}

/// Curved-edge contribution `r_a * r_b * (s - sin s)` to `2 * signed_area`.
///
/// Shared by `ring_signed_area2_plane` and `brep::shell_signed_volume` so the
/// exact circle/ellipse segment term cannot drift between the two call sites.
/// The caller applies the directed sweep `s` and the support-orientation sign.
pub(super) fn curved_segment_area2(radius_product: f64, sweep: f64) -> f64 {
    radius_product * (sweep - sweep.sin())
}
pub(super) fn ring_signed_area2_plane(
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
            EdgeCurve::Line => 0.,
            EdgeCurve::Circle {
                normal,
                radius,
                sweep,
                ..
            } => {
                let s = if edge_use.forward { sweep } else { -sweep };
                let sign = if normal.dot(n_hat) >= 0. { 1. } else { -1. };
                sign * curved_segment_area2(radius * radius, s)
            }
            EdgeCurve::Ellipse {
                normal,
                major_radius,
                minor_radius,
                sweep,
                ..
            } => {
                let s = if edge_use.forward { sweep } else { -sweep };
                let sign = if normal.dot(n_hat) >= 0. { 1. } else { -1. };
                sign * curved_segment_area2(major_radius * minor_radius, s)
            }
        };
        area2 += (a - r0).cross(b - r0).dot(n_hat) + seg;
    }
    Ok(area2)
}

/// Samples a closed planar `ring` into a 2D polygon in `(u_hat, v_hat)` for point-in-ring tests.
pub(super) fn sample_ring_2d(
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

pub(super) fn point_in_poly_2d(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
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
pub(super) fn group_planar_loops(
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
