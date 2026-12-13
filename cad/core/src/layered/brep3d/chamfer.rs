//! Exact 3D perimeter beveling (`BodyOp::PerimeterChamfer`) on validated layer shells.

use super::geom::{
    B_REP_EPS, plane_basis, point_in_poly_2d, project_2d, sample_ring_2d, z_on_plane,
};
use crate::layered::brep::{
    Edge, EdgeCurve, EdgeUse, Face, Point3, Region, Ring, Strip, Support, Topology, Vector3,
};
use crate::layered::chamfer_geom::inset_ccw_polygon;
use cgmath::InnerSpace;
use std::collections::{HashMap, HashSet};

pub(super) fn chamfer_region(
    region: Region,
    id: &str,
    size: f64,
    top: bool,
    target_normal: Option<Vector3>,
) -> Result<Region, String> {
    if !size.is_finite() || size <= B_REP_EPS {
        return Err(format!(
            "PerimeterChamfer '{id}' size must be finite and positive"
        ));
    }

    let mut topology = region.topology;
    let mut all_faces = Vec::new();
    for shell in region.shells {
        let chamfered = chamfer_shell(&mut topology, shell, id, size, top, target_normal)?;
        all_faces.extend(chamfered);
    }
    Region::new(topology, all_faces)
}

fn face_outward_normal(face: &Face) -> Result<(Point3, Vector3, Vector3, Vector3), String> {
    let Support::Plane { origin, u, v } = face.support else {
        return Err("expected planar cap face".into());
    };
    let (u_hat, v_hat, n_sup) = plane_basis(u, v)?;
    let n = if face.forward { n_sup } else { -n_sup };
    Ok((origin, u_hat, v_hat, n))
}

fn select_target_caps(
    topology: &Topology,
    faces: &[Face],
    top: bool,
    target_normal: Option<Vector3>,
) -> Result<Vec<usize>, String> {
    let mut shell_min_z = f64::INFINITY;
    let mut shell_max_z = f64::NEG_INFINITY;
    for face in faces {
        for ring in &face.rings {
            for &eu in ring {
                let z = topology.vertices[eu.vertices(topology)[0]].z;
                shell_min_z = shell_min_z.min(z);
                shell_max_z = shell_max_z.max(z);
            }
        }
    }

    let target_dir = target_normal
        .map(|raw| {
            let len = raw.magnitude();
            if !len.is_finite() || len <= 1e-9 {
                return Err("PerimeterChamfer target_normal must be finite and non-zero".into());
            }
            let dir = raw / len;
            let hemisphere_ok = if top { dir.z > 0.5 } else { dir.z < -0.5 };
            if !hemisphere_ok {
                return Err(format!(
                    "PerimeterChamfer target_normal z must match the {} cap hemisphere",
                    if top { "top" } else { "bottom" }
                ));
            }
            Ok(dir)
        })
        .transpose()?;

    let target_z = if top { shell_max_z } else { shell_min_z };
    let touches_target_z = |face: &Face| -> bool {
        face.rings[0].iter().all(|&eu| {
            let p = topology.vertices[eu.vertices(topology)[0]];
            (p.z - target_z).abs() <= B_REP_EPS
        })
    };

    let mut caps = Vec::new();
    match target_dir {
        Some(dir) => {
            for (idx, face) in faces.iter().enumerate() {
                if !matches!(face.support, Support::Plane { .. }) || face.rings.is_empty() {
                    continue;
                }
                let (_, _, _, n) = face_outward_normal(face)?;
                if n.dot(dir) <= 1.0 - 1e-4 {
                    continue;
                }
                let face_extreme_z = face.rings[0]
                    .iter()
                    .map(|&eu| topology.vertices[eu.vertices(topology)[0]].z)
                    .fold(
                        if top {
                            f64::NEG_INFINITY
                        } else {
                            f64::INFINITY
                        },
                        if top { f64::max } else { f64::min },
                    );
                if (face_extreme_z - target_z).abs() <= B_REP_EPS {
                    caps.push(idx);
                }
            }
        }
        None => {
            for (idx, face) in faces.iter().enumerate() {
                if !matches!(face.support, Support::Plane { .. }) || face.rings.is_empty() {
                    continue;
                }
                let (_, _, _, n) = face_outward_normal(face)?;
                let horizontal = if top {
                    n.z > 1.0 - 1e-6
                } else {
                    n.z < -1.0 + 1e-6
                };
                if !horizontal {
                    continue;
                }
                if touches_target_z(face) {
                    caps.push(idx);
                }
            }
        }
    }
    Ok(caps)
}

fn chamfer_shell(
    topology: &mut Topology,
    mut faces: Vec<Face>,
    id: &str,
    size: f64,
    top: bool,
    target_normal: Option<Vector3>,
) -> Result<Vec<Face>, String> {
    let cap_indices = select_target_caps(topology, &faces, top, target_normal)?;
    if cap_indices.is_empty() {
        return Err(format!(
            "PerimeterChamfer '{id}': no exterior {} cap face found",
            if top { "top" } else { "bottom" }
        ));
    }

    for cap_idx in cap_indices {
        chamfer_cap_face(topology, &mut faces, cap_idx, id, size, top)?;
    }
    Ok(faces)
}

fn verify_vertical_side_face(face: &Face, id: &str) -> Result<(), String> {
    match face.support {
        Support::Plane { u, v, .. } => {
            let (_, _, n) = plane_basis(u, v)?;
            if n.z.abs() > 1e-6 {
                return Err(format!(
                    "PerimeterChamfer '{id}' requires vertical adjacent walls (found non-vertical plane)"
                ));
            }
            Ok(())
        }
        Support::Round {
            axis,
            lower: [_, r0],
            upper: [_, r1],
            ..
        } => {
            if (axis - Vector3::unit_z()).magnitude() > 1e-6 || (r0 - r1).abs() > 1e-9 {
                return Err(format!(
                    "PerimeterChamfer '{id}' cannot bevel into non-cylindrical round face"
                ));
            }
            Ok(())
        }
    }
}

fn planar_face(rings: Vec<Ring>, topology: &Topology, out_n_hint: Vector3) -> Result<Face, String> {
    let ring = &rings[0];
    let pts: Vec<Point3> = ring
        .iter()
        .map(|&eu| topology.vertices[eu.vertices(topology)[0]])
        .collect();
    if pts.len() < 3 {
        return Err("bevel face needs at least three vertices".into());
    }
    let origin = pts[0];
    let u = pts[1] - origin;
    let mut v = pts[pts.len() - 1] - origin;
    // Use diagonal vertex if the first and last edges are collinear.
    if u.cross(v).magnitude() <= 1e-12 {
        v = pts
            .iter()
            .skip(2)
            .map(|&p| p - origin)
            .find(|cand| u.cross(*cand).magnitude() > 1e-12)
            .ok_or("degenerate planar bevel face")?;
    }
    let w = u.cross(v);
    let (u, v) = if w.dot(out_n_hint) >= 0.0 {
        (u, v)
    } else {
        (v, u)
    };
    Ok(Face {
        rings,
        support: Support::Plane { origin, u, v },
        forward: true,
        strips: Vec::new(),
    })
}

fn chamfer_cap_face(
    topology: &mut Topology,
    faces: &mut Vec<Face>,
    cap_idx: usize,
    id: &str,
    size: f64,
    top: bool,
) -> Result<(), String> {
    let (cap_origin, u_hat, v_hat, n_cap) = face_outward_normal(&faces[cap_idx])?;
    let cap_forward = faces[cap_idx].forward;

    // Build CCW-from-+Z chained edge loop around the exterior boundary `rings[0]`.
    let mut ccw_uses = faces[cap_idx].rings[0].clone();
    let invert_loop = (!cap_forward) ^ (n_cap.z < 0.0);
    if invert_loop {
        ccw_uses.reverse();
        for eu in &mut ccw_uses {
            *eu = eu.inverse();
        }
    }

    let m = ccw_uses.len();
    if m < 3 {
        // Note: a 2-edge full circle cap is possible if a standalone cylinder is chamfered.
        let has_arcs = ccw_uses
            .iter()
            .any(|eu| matches!(topology.edges[eu.index].curve, EdgeCurve::Circle { .. }));
        if !has_arcs {
            return Err(format!(
                "PerimeterChamfer '{id}': exterior cap loop has fewer than three edges"
            ));
        }
    }

    if ccw_uses
        .iter()
        .any(|eu| matches!(topology.edges[eu.index].curve, EdgeCurve::Ellipse { .. }))
    {
        return Err(format!(
            "PerimeterChamfer '{id}': elliptical outer edges are not supported"
        ));
    }

    let mut edge_owners: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut shell_edges: HashSet<usize> = HashSet::new();
    for (f_idx, face) in faces.iter().enumerate() {
        for ring in &face.rings {
            for &eu in ring {
                shell_edges.insert(eu.index);
                edge_owners.entry(eu.index).or_default().push(f_idx);
            }
        }
    }

    let cap_edge_set: HashSet<usize> = ccw_uses.iter().map(|eu| eu.index).collect();
    let mut side_face_indices = HashSet::new();
    for &eu in &ccw_uses {
        let owners = &edge_owners[&eu.index];
        if owners.len() != 2 {
            return Err(format!(
                "PerimeterChamfer '{id}': boundary edge {} is not manifold",
                eu.index
            ));
        }
        let side_idx = if owners[0] == cap_idx {
            owners[1]
        } else {
            owners[0]
        };
        verify_vertical_side_face(&faces[side_idx], id)?;
        side_face_indices.insert(side_idx);
    }

    let perimeter_verts: Vec<usize> = ccw_uses.iter().map(|eu| eu.vertices(topology)[0]).collect();
    let perimeter_vert_set: HashSet<usize> = perimeter_verts.iter().copied().collect();
    let dz = if top { -size } else { size };

    // Verify vertical wall headroom along every edge descending/ascending from the perimeter.
    for &edge_idx in &shell_edges {
        if cap_edge_set.contains(&edge_idx) {
            continue;
        }
        let edge = topology.edges[edge_idx];
        for (v, other) in [
            (edge.vertices[0], edge.vertices[1]),
            (edge.vertices[1], edge.vertices[0]),
        ] {
            if !perimeter_vert_set.contains(&v) {
                continue;
            }
            if !matches!(edge.curve, EdgeCurve::Line) {
                return Err(format!(
                    "PerimeterChamfer '{id}': non-linear side seam edge touches chamfer boundary"
                ));
            }
            let pv = topology.vertices[v];
            let po = topology.vertices[other];
            if (po.x - pv.x).hypot(po.y - pv.y) > 1e-6 {
                return Err(format!(
                    "PerimeterChamfer '{id}': non-vertical side edge at ({:.2}, {:.2}, {:.2})",
                    pv.x, pv.y, pv.z
                ));
            }
            if (po.z - pv.z) * dz.signum() <= size + B_REP_EPS {
                return Err(format!(
                    "PerimeterChamfer '{id}': chamfer size {size:.2} mm exceeds adjacent wall height"
                ));
            }
        }
    }

    let has_arcs = ccw_uses
        .iter()
        .any(|eu| matches!(topology.edges[eu.index].curve, EdgeCurve::Circle { .. }));
    if has_arcs {
        return chamfer_cap_with_arcs(
            topology,
            faces,
            cap_idx,
            id,
            size,
            top,
            dz,
            cap_origin,
            n_cap,
            u_hat,
            v_hat,
            &ccw_uses,
            &perimeter_verts,
            &side_face_indices,
        );
    }

    let orig_2d: Vec<[f64; 2]> = perimeter_verts
        .iter()
        .map(|&v| [topology.vertices[v].x, topology.vertices[v].y])
        .collect();
    let inset = inset_ccw_polygon(&orig_2d, size)?;

    // Check any interior holes remain strictly inside the inset perimeter.
    if faces[cap_idx].rings.len() > 1 {
        let inset_projected: Vec<[f64; 2]> = inset
            .points
            .iter()
            .map(|&[x, y]| {
                let p = Point3::new(x, y, z_on_plane(cap_origin, n_cap, x, y));
                project_2d(p, cap_origin, u_hat, v_hat)
            })
            .collect();
        for hole_ring in &faces[cap_idx].rings[1..] {
            let hole_pts = sample_ring_2d(hole_ring, topology, cap_origin, u_hat, v_hat);
            if hole_pts
                .iter()
                .any(|&p| !point_in_poly_2d(p, &inset_projected))
            {
                return Err(format!(
                    "PerimeterChamfer '{id}': chamfer size {size:.2} mm encroaches on interior cavity or opening"
                ));
            }
        }
    }

    // Create inset cap vertices and shift wall boundary vertices vertically.
    let top_verts: Vec<usize> = inset
        .points
        .iter()
        .map(|&[x, y]| {
            let z = z_on_plane(cap_origin, n_cap, x, y);
            let idx = topology.vertices.len();
            topology.vertices.push(Point3::new(x, y, z));
            idx
        })
        .collect();
    for &v in &perimeter_verts {
        topology.vertices[v].z += dz;
    }
    for &side_idx in &side_face_indices {
        faces[side_idx].strips.clear();
    }

    let k = top_verts.len();
    let mut top_edges = Vec::with_capacity(k);
    for j in 0..k {
        let idx = topology.edges.len();
        topology.edges.push(Edge {
            vertices: [top_verts[j], top_verts[(j + 1) % k]],
            curve: EdgeCurve::Line,
        });
        top_edges.push(idx);
    }

    let mut miter_edges = Vec::with_capacity(m);
    for i in 0..m {
        let b_v = perimeter_verts[i];
        let t_v = top_verts[inset.edge_spans[i].0];
        let idx = topology.edges.len();
        topology.edges.push(Edge {
            vertices: [b_v, t_v],
            curve: EdgeCurve::Line,
        });
        miter_edges.push(idx);
    }

    // Build new bevel faces (quads for surviving edges, fan triangles for collapsed edges).
    let mut new_bevels = Vec::with_capacity(m);
    for i in 0..m {
        let (s_idx, e_idx) = inset.edge_spans[i];
        let edge_b = ccw_uses[i];
        let miter_start = miter_edges[i];
        let miter_end = miter_edges[(i + 1) % m];
        let p0 = topology.vertices[perimeter_verts[i]];
        let p1 = topology.vertices[perimeter_verts[(i + 1) % m]];
        let dx = p1.x - p0.x;
        let dy = p1.y - p0.y;
        let out_xy = Vector3::new(dy, -dx, 0.0);
        let out_hint = out_xy + Vector3::new(0.0, 0.0, if top { 1.0 } else { -1.0 });

        let wire = if s_idx == e_idx {
            if top {
                vec![
                    edge_b,
                    EdgeUse {
                        index: miter_end,
                        forward: true,
                    },
                    EdgeUse {
                        index: miter_start,
                        forward: false,
                    },
                ]
            } else {
                vec![
                    edge_b.inverse(),
                    EdgeUse {
                        index: miter_start,
                        forward: true,
                    },
                    EdgeUse {
                        index: miter_end,
                        forward: false,
                    },
                ]
            }
        } else if top {
            vec![
                edge_b,
                EdgeUse {
                    index: miter_end,
                    forward: true,
                },
                EdgeUse {
                    index: top_edges[s_idx],
                    forward: false,
                },
                EdgeUse {
                    index: miter_start,
                    forward: false,
                },
            ]
        } else {
            vec![
                edge_b.inverse(),
                EdgeUse {
                    index: miter_start,
                    forward: true,
                },
                EdgeUse {
                    index: top_edges[s_idx],
                    forward: true,
                },
                EdgeUse {
                    index: miter_end,
                    forward: false,
                },
            ]
        };
        new_bevels.push(planar_face(vec![wire], topology, out_hint)?);
    }

    update_cap_outer_ring(&mut faces[cap_idx], &top_edges, n_cap.z < 0.0);
    faces.extend(new_bevels);
    Ok(())
}

fn update_cap_outer_ring(cap: &mut Face, ccw_top_edges: &[usize], reverse_for_bottom: bool) {
    let mut ring: Vec<EdgeUse> = ccw_top_edges
        .iter()
        .map(|&index| EdgeUse {
            index,
            forward: true,
        })
        .collect();
    if reverse_for_bottom && cap.forward {
        ring.reverse();
        for eu in &mut ring {
            *eu = eu.inverse();
        }
    }
    cap.rings[0] = ring;
}

#[derive(Clone, Copy)]
enum OffsetSegment {
    Line {
        p: [f64; 2],
        u: [f64; 2],
        in_n: [f64; 2],
    },
    Circle {
        center: [f64; 2],
        radius: f64,
        ccw: bool,
        orig_normal: Vector3,
        ref_x: Vector3,
    },
}

impl OffsetSegment {
    fn tangent_at(&self, pt: [f64; 2]) -> [f64; 2] {
        match *self {
            Self::Line { u, .. } => u,
            Self::Circle { center, ccw, .. } => {
                let dx = pt[0] - center[0];
                let dy = pt[1] - center[1];
                let len = dx.hypot(dy).max(1e-12);
                if ccw {
                    [-dy / len, dx / len]
                } else {
                    [dy / len, -dx / len]
                }
            }
        }
    }

    fn inward_at(&self, pt: [f64; 2]) -> [f64; 2] {
        let t = self.tangent_at(pt);
        [-t[1], t[0]]
    }
}

fn line_circle_roots(
    l_pt: [f64; 2],
    u: [f64; 2],
    c: [f64; 2],
    r: f64,
) -> Option<([f64; 2], [f64; 2])> {
    let oc = [l_pt[0] - c[0], l_pt[1] - c[1]];
    let b = oc[0] * u[0] + oc[1] * u[1];
    let cc = oc[0] * oc[0] + oc[1] * oc[1] - r * r;
    let disc = b * b - cc;
    if disc < -1e-6 {
        return None;
    }
    let sqrt_d = disc.max(0.0).sqrt();
    let t1 = -b - sqrt_d;
    let t2 = -b + sqrt_d;
    Some((
        [l_pt[0] + t1 * u[0], l_pt[1] + t1 * u[1]],
        [l_pt[0] + t2 * u[0], l_pt[1] + t2 * u[1]],
    ))
}

fn circle_circle_roots(
    c1: [f64; 2],
    r1: f64,
    c2: [f64; 2],
    r2: f64,
) -> Option<([f64; 2], [f64; 2])> {
    let dx = c2[0] - c1[0];
    let dy = c2[1] - c1[1];
    let d = dx.hypot(dy);
    if d <= 1e-12 || d > r1 + r2 + 1e-6 || d < (r1 - r2).abs() - 1e-6 {
        return None;
    }
    let a = ((r1 * r1 - r2 * r2 + d * d) / (2.0 * d)).clamp(-r1, r1);
    let h = (r1 * r1 - a * a).max(0.0).sqrt();
    let ex = dx / d;
    let ey = dy / d;
    let px = c1[0] + a * ex;
    let py = c1[1] + a * ey;
    Some(([px - h * ey, py + h * ex], [px + h * ey, py - h * ex]))
}

#[allow(clippy::too_many_arguments)]
fn chamfer_cap_with_arcs(
    topology: &mut Topology,
    faces: &mut Vec<Face>,
    cap_idx: usize,
    id: &str,
    size: f64,
    top: bool,
    dz: f64,
    cap_origin: Point3,
    n_cap: Vector3,
    u_hat: Vector3,
    v_hat: Vector3,
    ccw_uses: &[EdgeUse],
    perimeter_verts: &[usize],
    side_face_indices: &HashSet<usize>,
) -> Result<(), String> {
    if n_cap.z.abs() <= 1.0 - 1e-6 {
        return Err(format!(
            "PerimeterChamfer '{id}': analytic arcs cannot chamfer a tilted cap"
        ));
    }
    let m = ccw_uses.len();
    let mut segs = Vec::with_capacity(m);
    for (i, &eu) in ccw_uses.iter().enumerate() {
        let p0 = [
            topology.vertices[perimeter_verts[i]].x,
            topology.vertices[perimeter_verts[i]].y,
        ];
        let p1 = [
            topology.vertices[perimeter_verts[(i + 1) % m]].x,
            topology.vertices[perimeter_verts[(i + 1) % m]].y,
        ];
        match topology.edges[eu.index].curve {
            EdgeCurve::Line => {
                let d = [p1[0] - p0[0], p1[1] - p0[1]];
                let len = d[0].hypot(d[1]);
                if len <= 1e-9 {
                    return Err(format!("PerimeterChamfer '{id}': degenerate line edge"));
                }
                let u = [d[0] / len, d[1] / len];
                segs.push(OffsetSegment::Line {
                    p: [p0[0] + size * (-u[1]), p0[1] + size * u[0]],
                    u,
                    in_n: [-u[1], u[0]],
                });
            }
            EdgeCurve::Circle {
                center,
                normal,
                ref_x,
                radius,
                sweep,
            } => {
                let ccw = (if eu.forward { sweep } else { -sweep }) * normal.z.signum() > 0.0;
                let inset_r = if ccw { radius - size } else { radius + size };
                if inset_r <= B_REP_EPS {
                    return Err(format!(
                        "PerimeterChamfer '{id}': chamfer size {size:.2} mm exceeds corner radius {radius:.2} mm"
                    ));
                }
                segs.push(OffsetSegment::Circle {
                    center: [center.x, center.y],
                    radius: inset_r,
                    ccw,
                    orig_normal: normal,
                    ref_x,
                });
            }
            EdgeCurve::Ellipse { .. } => {
                return Err(format!(
                    "PerimeterChamfer '{id}': elliptical edges are not supported"
                ));
            }
        }
    }

    let z_cap = cap_origin.z;
    let mut inset_2d = Vec::with_capacity(m);
    for i in 0..m {
        let prev_seg = segs[(i + m - 1) % m];
        let next_seg = segs[i];
        let p = [
            topology.vertices[perimeter_verts[i]].x,
            topology.vertices[perimeter_verts[i]].y,
        ];
        let in_a = prev_seg.inward_at(p);
        let in_b = next_seg.inward_at(p);
        let tangent_match = (in_a[0] - in_b[0]).hypot(in_a[1] - in_b[1]) <= 1e-6;
        let q = if tangent_match {
            [p[0] + size * in_b[0], p[1] + size * in_b[1]]
        } else {
            let guess = [
                p[0] + size * 0.5 * (in_a[0] + in_b[0]),
                p[1] + size * 0.5 * (in_a[1] + in_b[1]),
            ];
            let pick = |(r1, r2): ([f64; 2], [f64; 2])| {
                let d1 = (r1[0] - guess[0]).hypot(r1[1] - guess[1]);
                let d2 = (r2[0] - guess[0]).hypot(r2[1] - guess[1]);
                if d1 <= d2 { r1 } else { r2 }
            };
            match (prev_seg, next_seg) {
                (
                    OffsetSegment::Line { p: pa, u: ua, .. },
                    OffsetSegment::Line { p: pb, u: ub, .. },
                ) => {
                    let det = ua[0] * ub[1] - ua[1] * ub[0];
                    if det.abs() <= 1e-9 {
                        return Err(format!("PerimeterChamfer '{id}': parallel offset corner"));
                    }
                    let d = [pb[0] - pa[0], pb[1] - pa[1]];
                    let s = (d[0] * ub[1] - d[1] * ub[0]) / det;
                    [pa[0] + s * ua[0], pa[1] + s * ua[1]]
                }
                (
                    OffsetSegment::Line { p: pa, u: ua, .. },
                    OffsetSegment::Circle { center, radius, .. },
                )
                | (
                    OffsetSegment::Circle { center, radius, .. },
                    OffsetSegment::Line { p: pa, u: ua, .. },
                ) => pick(line_circle_roots(pa, ua, center, radius).ok_or_else(|| {
                    format!("PerimeterChamfer '{id}': inset line misses offset arc")
                })?),
                (
                    OffsetSegment::Circle {
                        center: c1,
                        radius: r1,
                        ..
                    },
                    OffsetSegment::Circle {
                        center: c2,
                        radius: r2,
                        ..
                    },
                ) => pick(circle_circle_roots(c1, r1, c2, r2).ok_or_else(|| {
                    format!("PerimeterChamfer '{id}': inset arcs do not intersect")
                })?),
            }
        };
        inset_2d.push(q);
    }

    if faces[cap_idx].rings.len() > 1 {
        let inset_projected: Vec<[f64; 2]> = inset_2d
            .iter()
            .map(|&[x, y]| project_2d(Point3::new(x, y, z_cap), cap_origin, u_hat, v_hat))
            .collect();
        for hole_ring in &faces[cap_idx].rings[1..] {
            let hole_pts = sample_ring_2d(hole_ring, topology, cap_origin, u_hat, v_hat);
            if hole_pts
                .iter()
                .any(|&p| !point_in_poly_2d(p, &inset_projected))
            {
                return Err(format!(
                    "PerimeterChamfer '{id}': chamfer size {size:.2} mm encroaches on interior cavity or opening"
                ));
            }
        }
    }

    let z_wall = z_cap + dz;
    let top_verts: Vec<usize> = inset_2d
        .iter()
        .map(|&[x, y]| {
            let idx = topology.vertices.len();
            topology.vertices.push(Point3::new(x, y, z_cap));
            idx
        })
        .collect();
    for &v in perimeter_verts {
        topology.vertices[v].z += dz;
    }
    for &eu in ccw_uses {
        if let EdgeCurve::Circle { center, .. } = &mut topology.edges[eu.index].curve {
            center.z = z_wall;
        }
    }
    for &side_idx in side_face_indices {
        faces[side_idx].strips.clear();
    }

    let mut top_edges = Vec::with_capacity(m);
    for (i, &seg) in segs.iter().enumerate() {
        let va = top_verts[i];
        let vb = top_verts[(i + 1) % m];
        let curve = match seg {
            OffsetSegment::Line { .. } => EdgeCurve::Line,
            OffsetSegment::Circle {
                center,
                radius,
                ccw,
                orig_normal,
                ref_x,
                ..
            } => {
                let pa = topology.vertices[va];
                let pb = topology.vertices[vb];
                let a = [pa.x - center[0], pa.y - center[1]];
                let b = [pb.x - center[0], pb.y - center[1]];
                let cross_ab = a[0] * b[1] - a[1] * b[0];
                let dot_ab = a[0] * b[0] + a[1] * b[1];
                let sign = if ccw { 1.0 } else { -1.0 };
                let sweep = (sign * cross_ab)
                    .atan2(dot_ab)
                    .rem_euclid(std::f64::consts::TAU);
                if sweep <= 1e-9 || sweep > std::f64::consts::PI + 1e-9 {
                    return Err(format!(
                        "PerimeterChamfer '{id}': inset arc sweep {sweep} out of supported range"
                    ));
                }
                EdgeCurve::Circle {
                    center: Point3::new(center[0], center[1], z_cap),
                    normal: Vector3::new(0.0, 0.0, orig_normal.z.signum()),
                    ref_x,
                    radius,
                    sweep: if orig_normal.z >= 0.0 {
                        sign * sweep
                    } else {
                        -sign * sweep
                    },
                }
            }
        };
        let idx = topology.edges.len();
        topology.edges.push(Edge {
            vertices: [va, vb],
            curve,
        });
        top_edges.push(idx);
    }

    let mut miter_edges = Vec::with_capacity(m);
    for i in 0..m {
        let idx = topology.edges.len();
        topology.edges.push(Edge {
            vertices: [perimeter_verts[i], top_verts[i]],
            curve: EdgeCurve::Line,
        });
        miter_edges.push(idx);
    }

    let mut new_bevels = Vec::with_capacity(m);
    for (i, &seg) in segs.iter().enumerate() {
        let edge_b = ccw_uses[i];
        let miter_start = miter_edges[i];
        let miter_end = miter_edges[(i + 1) % m];
        let top_eu = EdgeUse {
            index: top_edges[i],
            forward: true,
        };
        match seg {
            OffsetSegment::Line { in_n, .. } => {
                let out_hint = Vector3::new(-in_n[0], -in_n[1], if top { 1.0 } else { -1.0 });
                let wire = if top {
                    vec![
                        edge_b,
                        EdgeUse {
                            index: miter_end,
                            forward: true,
                        },
                        top_eu.inverse(),
                        EdgeUse {
                            index: miter_start,
                            forward: false,
                        },
                    ]
                } else {
                    vec![
                        edge_b.inverse(),
                        EdgeUse {
                            index: miter_start,
                            forward: true,
                        },
                        top_eu,
                        EdgeUse {
                            index: miter_end,
                            forward: false,
                        },
                    ]
                };
                new_bevels.push(planar_face(vec![wire], topology, out_hint)?);
            }
            OffsetSegment::Circle {
                center,
                radius: r_inset,
                ccw,
                ..
            } => {
                let r_wall = if ccw { r_inset + size } else { r_inset - size };
                let (lower, upper, [z0, r0], [z1, r1], wire) = if top {
                    (
                        edge_b,
                        top_eu,
                        [z_wall, r_wall],
                        [z_cap, r_inset],
                        vec![
                            edge_b,
                            EdgeUse {
                                index: miter_end,
                                forward: true,
                            },
                            top_eu.inverse(),
                            EdgeUse {
                                index: miter_start,
                                forward: false,
                            },
                        ],
                    )
                } else {
                    (
                        top_eu,
                        edge_b,
                        [z_cap, r_inset],
                        [z_wall, r_wall],
                        vec![
                            top_eu,
                            EdgeUse {
                                index: miter_end,
                                forward: false,
                            },
                            edge_b.inverse(),
                            EdgeUse {
                                index: miter_start,
                                forward: true,
                            },
                        ],
                    )
                };
                new_bevels.push(Face {
                    rings: vec![wire],
                    support: Support::vertical_round(center, [z0, r0], [z1, r1], ccw),
                    forward: true,
                    strips: vec![Strip { lower, upper }],
                });
            }
        }
    }

    update_cap_outer_ring(&mut faces[cap_idx], &top_edges, n_cap.z < 0.0);
    faces.extend(new_bevels);
    Ok(())
}
