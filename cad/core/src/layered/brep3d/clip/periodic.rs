//! Periodic round-face seam splitting before clip-plane trimming.
use super::super::{B_REP_EPS, eval_edge_point, wrap_angle};
use super::edge::face_sd_extrema;
use crate::layered::brep::{
    Edge, EdgeCurve, EdgeUse, Face, Point3, Ring, Support, Topology, Vector3,
};
use cgmath::InnerSpace;
use std::collections::HashMap;
use std::f64::consts::PI;

pub(super) fn split_cut_periodic_round_faces(
    topology: &mut Topology,
    faces: &mut Vec<Face>,
    id: &str,
    origin: Point3,
    unit_n: Vector3,
) -> Result<(), String> {
    let mut index = 0;
    let mut sd_cache = HashMap::new();
    while index < faces.len() {
        let (min_sd, max_sd) =
            face_sd_extrema(&faces[index], topology, origin, unit_n, &mut sd_cache);
        let is_cut = min_sd < -B_REP_EPS && max_sd > B_REP_EPS;
        let is_periodic_round = matches!(faces[index].support, Support::Round { .. })
            && faces[index].rings.len() == 2
            && faces[index]
                .rings
                .iter()
                .flatten()
                .all(|eu| !matches!(topology.edges[eu.index].curve, EdgeCurve::Line));
        if !(is_cut && is_periodic_round) {
            index += 1;
            continue;
        }
        let Support::Round {
            origin: c_origin,
            axis,
            ref_x,
            lower: [_, r0],
            upper: [_, r1],
            ..
        } = faces[index].support
        else {
            unreachable!();
        };
        if r0 != r1 {
            return Err(format!("ClipPlane '{id}' cannot trim conical surface"));
        }
        let ref_y = axis.cross(ref_x);
        let angle_at = |p: Point3| {
            let t = (p - c_origin).dot(axis);
            let radial = p - (c_origin + axis * t);
            radial.dot(ref_y).atan2(radial.dot(ref_x))
        };

        // Pick two well-separated angles from ring 0's vertices.
        let ring0_verts: Vec<usize> = faces[index].rings[0]
            .iter()
            .map(|eu| eu.vertices(topology)[0])
            .collect();
        let va0 = ring0_verts[0];
        let theta_a = angle_at(topology.vertices[va0]);
        let va1 = *ring0_verts
            .iter()
            .max_by(|&&x, &&y| {
                wrap_angle(angle_at(topology.vertices[x]) - theta_a)
                    .abs()
                    .total_cmp(&wrap_angle(angle_at(topology.vertices[y]) - theta_a).abs())
            })
            .ok_or("empty periodic round ring")?;
        let theta_b = angle_at(topology.vertices[va1]);

        let vb0 = ensure_ring_vertex_at_angle(topology, faces, index, 1, theta_a)?;
        let vb1 = ensure_ring_vertex_at_angle(topology, faces, index, 1, theta_b)?;

        let seam0 = topology.edges.len();
        topology.edges.push(Edge {
            vertices: [va0, vb0],
            curve: EdgeCurve::Line,
        });
        let seam1 = topology.edges.len();
        topology.edges.push(Edge {
            vertices: [va1, vb1],
            curve: EdgeCurve::Line,
        });

        let face = faces.remove(index);
        let [chain_a0, chain_a1] = split_ring_at_vertices(&face.rings[0], topology, va0, va1)?;
        let [chain_b0, chain_b1] = split_ring_at_vertices(&face.rings[1], topology, vb1, vb0)?;

        let mut ring_h0 = chain_a0;
        ring_h0.push(EdgeUse {
            index: seam1,
            forward: true,
        });
        ring_h0.extend(chain_b0);
        ring_h0.push(EdgeUse {
            index: seam0,
            forward: false,
        });

        let mut ring_h1 = chain_a1;
        ring_h1.push(EdgeUse {
            index: seam0,
            forward: true,
        });
        ring_h1.extend(chain_b1);
        ring_h1.push(EdgeUse {
            index: seam1,
            forward: false,
        });

        faces.insert(
            index,
            Face {
                rings: vec![ring_h1],
                support: face.support,
                forward: face.forward,
                strips: Vec::new(),
            },
        );
        faces.insert(
            index,
            Face {
                rings: vec![ring_h0],
                support: face.support,
                forward: face.forward,
                strips: Vec::new(),
            },
        );
        index += 2;
    }
    Ok(())
}

fn ensure_ring_vertex_at_angle(
    topology: &mut Topology,
    faces: &mut [Face],
    face_idx: usize,
    ring_idx: usize,
    target_theta: f64,
) -> Result<usize, String> {
    let Support::Round {
        origin: c_origin,
        axis,
        ref_x,
        ..
    } = faces[face_idx].support
    else {
        return Err("expected round support".into());
    };
    let ref_y = axis.cross(ref_x);
    let angle_at = |p: Point3| {
        let t = (p - c_origin).dot(axis);
        let radial = p - (c_origin + axis * t);
        radial.dot(ref_y).atan2(radial.dot(ref_x))
    };
    for eu in &faces[face_idx].rings[ring_idx] {
        let v = eu.vertices(topology)[0];
        if wrap_angle(angle_at(topology.vertices[v]) - target_theta).abs() <= 1e-8 {
            return Ok(v);
        }
    }
    // Find the edge in this ring whose angular span contains target_theta and split it.
    let ring = faces[face_idx].rings[ring_idx].clone();
    for eu in ring {
        let edge = topology.edges[eu.index];
        let [v0, _v1] = edge.vertices;
        let theta0 = angle_at(topology.vertices[v0]);
        let sweep = match edge.curve {
            EdgeCurve::Circle { normal, sweep, .. } => {
                if normal.dot(axis) >= 0. {
                    sweep
                } else {
                    -sweep
                }
            }
            _ => continue,
        };
        let delta = if sweep > 0. {
            (target_theta - theta0).rem_euclid(2. * PI)
        } else {
            -((theta0 - target_theta).rem_euclid(2. * PI))
        };
        let u = delta / sweep;
        if u > 1e-8 && u < 1. - 1e-8 {
            return split_circle_edge_propagating(topology, faces, eu.index, u);
        }
    }
    Err("could not locate angle on periodic cylinder ring".into())
}

fn split_circle_edge_propagating(
    topology: &mut Topology,
    faces: &mut [Face],
    seed_edge: usize,
    seed_u: f64,
) -> Result<usize, String> {
    let mut split_map: HashMap<usize, (usize, usize)> = HashMap::new();
    let mut queue: Vec<(usize, f64)> = vec![(seed_edge, seed_u)];
    let mut seed_vm = None;

    while let Some((edge_idx, u)) = queue.pop() {
        if split_map.contains_key(&edge_idx) {
            continue;
        }
        let edge = topology.edges[edge_idx];
        let [v0, v1] = edge.vertices;
        let EdgeCurve::Circle {
            center,
            normal,
            ref_x: c_ref_x,
            radius,
            sweep,
        } = edge.curve
        else {
            return Err("expected circular edge when splitting periodic seam".into());
        };
        let p_mid = eval_edge_point(&edge, topology, u);
        let vm = topology.vertices.len();
        topology.vertices.push(p_mid);
        if edge_idx == seed_edge {
            seed_vm = Some(vm);
        }
        let e1 = topology.edges.len();
        let e2 = e1 + 1;
        topology.edges.push(Edge {
            vertices: [v0, vm],
            curve: EdgeCurve::Circle {
                center,
                normal,
                ref_x: c_ref_x,
                radius,
                sweep: sweep * u,
            },
        });
        topology.edges.push(Edge {
            vertices: [vm, v1],
            curve: EdgeCurve::Circle {
                center,
                normal,
                ref_x: c_ref_x,
                radius,
                sweep: sweep * (1. - u),
            },
        });
        split_map.insert(edge_idx, (e1, e2));

        // Propagate the split across any coaxial strip pairing `edge_idx` with a
        // circular partner edge so neighboring stacked cylinders/cones keep valid strips.
        for f in faces.iter() {
            for strip in &f.strips {
                if strip.lower.index == edge_idx
                    && !split_map.contains_key(&strip.upper.index)
                    && matches!(
                        topology.edges[strip.upper.index].curve,
                        EdgeCurve::Circle { .. }
                    )
                {
                    let u_dir = if strip.lower.forward { u } else { 1. - u };
                    let u_partner = if strip.upper.forward {
                        u_dir
                    } else {
                        1. - u_dir
                    };
                    queue.push((strip.upper.index, u_partner));
                } else if strip.upper.index == edge_idx
                    && !split_map.contains_key(&strip.lower.index)
                    && matches!(
                        topology.edges[strip.lower.index].curve,
                        EdgeCurve::Circle { .. }
                    )
                {
                    let u_dir = if strip.upper.forward { u } else { 1. - u };
                    let u_partner = if strip.lower.forward {
                        u_dir
                    } else {
                        1. - u_dir
                    };
                    queue.push((strip.lower.index, u_partner));
                }
            }
        }
    }

    let split_edge_use = |eu: EdgeUse| -> Option<[EdgeUse; 2]> {
        let &(e1, e2) = split_map.get(&eu.index)?;
        Some(if eu.forward {
            [
                EdgeUse {
                    index: e1,
                    forward: true,
                },
                EdgeUse {
                    index: e2,
                    forward: true,
                },
            ]
        } else {
            [
                EdgeUse {
                    index: e2,
                    forward: false,
                },
                EdgeUse {
                    index: e1,
                    forward: false,
                },
            ]
        })
    };

    for f in faces.iter_mut() {
        for r in &mut f.rings {
            let mut i = 0;
            while i < r.len() {
                if let Some(rep) = split_edge_use(r[i]) {
                    r.splice(i..=i, rep);
                    i += 2;
                } else {
                    i += 1;
                }
            }
        }
        let mut i = 0;
        while i < f.strips.len() {
            let s = f.strips[i];
            match (split_edge_use(s.lower), split_edge_use(s.upper)) {
                (Some([l0, l1]), Some([u0, u1])) => {
                    f.strips.splice(
                        i..=i,
                        [
                            crate::layered::brep::Strip {
                                lower: l0,
                                upper: u0,
                            },
                            crate::layered::brep::Strip {
                                lower: l1,
                                upper: u1,
                            },
                        ],
                    );
                    i += 2;
                }
                (None, None) => i += 1,
                _ => {
                    f.strips.clear();
                    break;
                }
            }
        }
    }

    seed_vm.ok_or_else(|| "missing split vertex on periodic cylinder ring".into())
}

fn split_ring_at_vertices(
    ring: &Ring,
    topology: &Topology,
    v_start: usize,
    v_end: usize,
) -> Result<[Vec<EdgeUse>; 2], String> {
    let pos_start = ring
        .iter()
        .position(|eu| eu.vertices(topology)[0] == v_start)
        .ok_or("missing split start vertex on periodic ring")?;
    let mut rotated = Vec::with_capacity(ring.len());
    rotated.extend_from_slice(&ring[pos_start..]);
    rotated.extend_from_slice(&ring[..pos_start]);
    let pos_end = rotated
        .iter()
        .position(|eu| eu.vertices(topology)[0] == v_end)
        .ok_or("missing split end vertex on periodic ring")?;
    Ok([rotated[..pos_end].to_vec(), rotated[pos_end..].to_vec()])
}
