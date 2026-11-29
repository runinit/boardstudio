//! Exact 3D half-space B-rep trimming (`BodyOp::ClipPlane`).

use super::{
    B_REP_EPS, eval_edge_point, group_planar_loops, orthonormal_frame, plane_basis, wrap_angle,
};
use crate::layered::brep::{
    Edge, EdgeCurve, EdgeUse, Face, Point3, Region, Ring, Support, Topology, Vector3,
};
use cgmath::InnerSpace;
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

fn bits(x: f64) -> u64 {
    if x == 0. { 0 } else { x.to_bits() }
}

fn point_key(p: Point3) -> [u64; 3] {
    [bits(p.x), bits(p.y), bits(p.z)]
}

struct ClipBuilder {
    topology: Topology,
    vertex_map: HashMap<[u64; 3], usize>,
    on_plane: Vec<bool>,
}

impl ClipBuilder {
    fn new() -> Self {
        Self {
            topology: Topology::default(),
            vertex_map: HashMap::new(),
            on_plane: Vec::new(),
        }
    }

    fn add_vertex(&mut self, p: Point3, is_on_plane: bool) -> usize {
        let p = Point3::new(
            if p.x == 0. { 0. } else { p.x },
            if p.y == 0. { 0. } else { p.y },
            if p.z == 0. { 0. } else { p.z },
        );
        let key = point_key(p);
        if let Some(&idx) = self.vertex_map.get(&key) {
            if is_on_plane {
                self.on_plane[idx] = true;
            }
            return idx;
        }
        let idx = self.topology.vertices.len();
        self.topology.vertices.push(p);
        self.on_plane.push(is_on_plane);
        self.vertex_map.insert(key, idx);
        idx
    }

    fn add_edge(&mut self, vertices: [usize; 2], curve: EdgeCurve) -> usize {
        let idx = self.topology.edges.len();
        self.topology.edges.push(Edge { vertices, curve });
        idx
    }
}

#[derive(Clone)]
enum ClippedEdge {
    Discarded,
    OnPlane(usize),
    Kept(usize),
    Split(Vec<EdgeUse>),
}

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

pub(super) fn clip_region(
    region: Region,
    id: &str,
    origin: Point3,
    normal: Vector3,
) -> Result<Region, String> {
    let n_len = normal.magnitude();
    if !n_len.is_finite() || n_len <= 1e-12 {
        return Err(format!("ClipPlane '{id}' has zero or non-finite normal"));
    }
    let unit_n = normal / n_len;

    enum ShellOutput {
        Orig(Vec<Face>),
        Clipped(Topology, Vec<Face>),
    }

    let orig_topology = region.topology;
    let mut kept_shells: Vec<ShellOutput> = Vec::with_capacity(region.shells.len());
    let mut any_modified = false;

    for shell in region.shells {
        let (min_sd, max_sd) = shell_sd_extrema(&orig_topology, &shell, origin, unit_n);
        if max_sd <= B_REP_EPS {
            kept_shells.push(ShellOutput::Orig(shell));
            continue;
        }
        if min_sd >= -B_REP_EPS {
            any_modified = true;
            continue;
        }
        any_modified = true;
        let (shell_topo, clipped_faces) = clip_shell(&orig_topology, shell, id, origin, unit_n)?;
        if !clipped_faces.is_empty() {
            kept_shells.push(ShellOutput::Clipped(shell_topo, clipped_faces));
        }
    }

    if kept_shells.is_empty() {
        return Err(format!("ClipPlane '{id}' removes entire solid"));
    }
    if !any_modified {
        let all_faces = kept_shells
            .into_iter()
            .flat_map(|s| match s {
                ShellOutput::Orig(faces) | ShellOutput::Clipped(_, faces) => faces,
            })
            .collect();
        return Region::new(orig_topology, all_faces);
    }

    // Re-compact every kept and clipped shell into a single shared topology
    // and validate the whole region through Region::new.
    let mut builder = ClipBuilder::new();
    let mut new_faces = Vec::new();
    for shell_out in kept_shells {
        let (src_topo, faces) = match shell_out {
            ShellOutput::Orig(faces) => (&orig_topology, faces),
            ShellOutput::Clipped(ref topo, faces) => (topo, faces),
        };
        let mut v_remap = vec![None; src_topo.vertices.len()];
        let mut e_remap = vec![None; src_topo.edges.len()];
        let mut remap_edge = |edge_idx: usize| -> usize {
            if let Some(new_idx) = e_remap[edge_idx] {
                return new_idx;
            }
            let old_edge = src_topo.edges[edge_idx];
            let new_verts = old_edge.vertices.map(|vi| {
                *v_remap[vi].get_or_insert_with(|| builder.add_vertex(src_topo.vertices[vi], false))
            });
            let new_idx = builder.add_edge(new_verts, old_edge.curve);
            e_remap[edge_idx] = Some(new_idx);
            new_idx
        };
        for mut face in faces {
            for ring in &mut face.rings {
                for edge_use in ring {
                    edge_use.index = remap_edge(edge_use.index);
                }
            }
            for strip in &mut face.strips {
                strip.lower.index = remap_edge(strip.lower.index);
                strip.upper.index = remap_edge(strip.upper.index);
            }
            new_faces.push(face);
        }
    }
    Region::new(builder.topology, new_faces)
}

fn shell_sd_extrema(
    topology: &Topology,
    faces: &[Face],
    origin: Point3,
    unit_n: Vector3,
) -> (f64, f64) {
    let mut min_sd = f64::INFINITY;
    let mut max_sd = f64::NEG_INFINITY;
    let mut seen_edges = HashSet::new();
    for face in faces {
        for ring in &face.rings {
            for edge_use in ring {
                if seen_edges.insert(edge_use.index) {
                    let (emin, emax) =
                        edge_sd_extrema(&topology.edges[edge_use.index], topology, origin, unit_n);
                    min_sd = min_sd.min(emin);
                    max_sd = max_sd.max(emax);
                }
            }
        }
    }
    (min_sd, max_sd)
}

fn clip_shell(
    orig_topology: &Topology,
    mut faces: Vec<Face>,
    id: &str,
    origin: Point3,
    unit_n: Vector3,
) -> Result<(Topology, Vec<Face>), String> {
    let mut local_topology = orig_topology.clone();
    split_cut_periodic_round_faces(&mut local_topology, &mut faces, id, origin, unit_n)?;

    let mut builder = ClipBuilder::new();
    let mut v_map: Vec<Option<usize>> = vec![None; local_topology.vertices.len()];
    let mut map_vertex = |builder: &mut ClipBuilder, vi: usize| -> usize {
        if let Some(mapped) = v_map[vi] {
            return mapped;
        }
        let p = local_topology.vertices[vi];
        let sd = (p - origin).dot(unit_n);
        let mapped = builder.add_vertex(p, sd.abs() <= B_REP_EPS);
        v_map[vi] = Some(mapped);
        mapped
    };

    let mut edge_results = Vec::with_capacity(local_topology.edges.len());
    for edge in &local_topology.edges {
        let res = clip_single_edge(
            edge,
            &local_topology,
            &mut builder,
            &mut map_vertex,
            origin,
            unit_n,
        );
        edge_results.push(res);
    }

    let mut new_faces = Vec::new();
    for face in faces {
        let (f_min, f_max) = face_sd_extrema(&face, &local_topology, origin, unit_n);
        if f_min >= -B_REP_EPS {
            // Entire face lies on sd >= 0 (including coplanar faces on sd == 0).
            continue;
        }
        if f_max <= B_REP_EPS {
            // Entire face lies in sd <= 0; remap kept edges directly.
            let mut remapped_rings = Vec::with_capacity(face.rings.len());
            for ring in &face.rings {
                let mut new_ring = Vec::with_capacity(ring.len());
                for &eu in ring {
                    match &edge_results[eu.index] {
                        ClippedEdge::Kept(idx) | ClippedEdge::OnPlane(idx) => {
                            new_ring.push(EdgeUse {
                                index: *idx,
                                forward: eu.forward,
                            });
                        }
                        ClippedEdge::Split(subs) => {
                            append_directed(&mut new_ring, subs, eu.forward);
                        }
                        ClippedEdge::Discarded => {
                            return Err(format!(
                                "ClipPlane '{id}': kept face unexpectedly had discarded edge"
                            ));
                        }
                    }
                }
                remapped_rings.push(new_ring);
            }
            let mut remapped_strips = Vec::with_capacity(face.strips.len());
            let mut strips_valid = !face.strips.is_empty();
            for strip in &face.strips {
                match (
                    &edge_results[strip.lower.index],
                    &edge_results[strip.upper.index],
                ) {
                    (
                        ClippedEdge::Kept(l) | ClippedEdge::OnPlane(l),
                        ClippedEdge::Kept(u) | ClippedEdge::OnPlane(u),
                    ) => {
                        remapped_strips.push(crate::layered::brep::Strip {
                            lower: EdgeUse {
                                index: *l,
                                forward: strip.lower.forward,
                            },
                            upper: EdgeUse {
                                index: *u,
                                forward: strip.upper.forward,
                            },
                        });
                    }
                    _ => {
                        strips_valid = false;
                        break;
                    }
                }
            }
            new_faces.push(Face {
                rings: remapped_rings,
                support: face.support,
                forward: face.forward,
                strips: if strips_valid {
                    remapped_strips
                } else {
                    Vec::new()
                },
            });
            continue;
        }

        // Face is transversely cut by the clip plane.
        match face.support {
            Support::Plane {
                origin: f_origin,
                u,
                v,
            } => {
                new_faces.extend(clip_planar_face(
                    &face,
                    f_origin,
                    u,
                    v,
                    &edge_results,
                    &mut builder,
                    origin,
                    unit_n,
                )?);
            }
            Support::Round {
                origin: c_origin,
                axis,
                ref_x,
                lower: [_, r0],
                upper: [_, r1],
                outward,
            } => {
                if r0 != r1 {
                    return Err(format!("ClipPlane '{id}' cannot trim conical surface"));
                }
                new_faces.extend(clip_round_face(
                    &face,
                    c_origin,
                    axis,
                    ref_x,
                    r0,
                    outward,
                    &edge_results,
                    &mut builder,
                    id,
                    origin,
                    unit_n,
                )?);
            }
        }
    }

    // Build clip-plane cap face(s) from all on-plane edges with exactly 1 kept face use.
    let cap_faces = build_clip_cap(&new_faces, &mut builder, origin, unit_n)?;
    new_faces.extend(cap_faces);

    Ok((builder.topology, new_faces))
}

fn face_sd_extrema(
    face: &Face,
    topology: &Topology,
    origin: Point3,
    unit_n: Vector3,
) -> (f64, f64) {
    let mut min_sd = f64::INFINITY;
    let mut max_sd = f64::NEG_INFINITY;
    for ring in &face.rings {
        for edge_use in ring {
            let (emin, emax) =
                edge_sd_extrema(&topology.edges[edge_use.index], topology, origin, unit_n);
            min_sd = min_sd.min(emin);
            max_sd = max_sd.max(emax);
        }
    }
    (min_sd, max_sd)
}

fn split_cut_periodic_round_faces(
    topology: &mut Topology,
    faces: &mut Vec<Face>,
    id: &str,
    origin: Point3,
    unit_n: Vector3,
) -> Result<(), String> {
    let mut index = 0;
    while index < faces.len() {
        let (min_sd, max_sd) = face_sd_extrema(&faces[index], topology, origin, unit_n);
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

fn clip_single_edge(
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
                v0_orig,
                v1_orig,
                sd0,
                sd1,
                start,
                sweep,
                c0,
                c1,
                c2,
                builder,
                map_vertex,
                origin,
                unit_n,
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
                v0_orig,
                v1_orig,
                sd0,
                sd1,
                start_angle,
                sweep,
                c0,
                c1,
                c2,
                builder,
                map_vertex,
                origin,
                unit_n,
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

#[allow(clippy::too_many_arguments)]
fn clip_conic_edge(
    v0_orig: usize,
    v1_orig: usize,
    sd0: f64,
    sd1: f64,
    start: f64,
    sweep: f64,
    c0: f64,
    c1: f64,
    c2: f64,
    builder: &mut ClipBuilder,
    map_vertex: &mut impl FnMut(&mut ClipBuilder, usize) -> usize,
    origin: Point3,
    unit_n: Vector3,
    eval_u: impl Fn(f64) -> Point3,
    make_curve: impl Fn(f64, f64) -> EdgeCurve,
) -> ClippedEdge {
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

fn append_directed(out: &mut Vec<EdgeUse>, subs: &[EdgeUse], forward: bool) {
    if forward {
        out.extend(subs.iter().copied());
    } else {
        out.extend(subs.iter().rev().map(|eu| eu.inverse()));
    }
}

fn edge_midpoint_tangent(edge_use: EdgeUse, topology: &Topology) -> Vector3 {
    let p_a = super::eval_edge_use_point(edge_use, topology, 0.45);
    let p_b = super::eval_edge_use_point(edge_use, topology, 0.55);
    let d = p_b - p_a;
    let len = d.magnitude();
    if len > 0. { d / len } else { Vector3::unit_x() }
}

#[allow(clippy::too_many_arguments)]
fn clip_planar_face(
    face: &Face,
    f_origin: Point3,
    u: Vector3,
    v: Vector3,
    edge_results: &[ClippedEdge],
    builder: &mut ClipBuilder,
    origin: Point3,
    unit_n: Vector3,
) -> Result<Vec<Face>, String> {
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

#[allow(clippy::too_many_arguments)]
fn clip_round_face(
    face: &Face,
    c_origin: Point3,
    axis: Vector3,
    ref_x: Vector3,
    radius: f64,
    outward: bool,
    edge_results: &[ClippedEdge],
    builder: &mut ClipBuilder,
    id: &str,
    origin: Point3,
    unit_n: Vector3,
) -> Result<Vec<Face>, String> {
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
                    let mid = super::eval_edge_use_point(mapped, &builder.topology, 0.5);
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
                        ve,
                        vn,
                        c_e,
                        axis,
                        ref_x,
                        radius,
                        d_theta,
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
                        ve,
                        vn,
                        c_e,
                        ellipse_normal,
                        major_axis,
                        major_radius,
                        minor_radius,
                        s0,
                        ds,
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
        let p = super::eval_edge_use_point(eu, topology, 0.5);
        let a = angle_at(p);
        sum_cos += a.cos();
        sum_sin += a.sin();
    }
    sum_sin.atan2(sum_cos)
}

#[allow(clippy::too_many_arguments)]
fn add_split_circle_arc(
    builder: &mut ClipBuilder,
    out: &mut Vec<EdgeUse>,
    v_start: usize,
    v_end: usize,
    center: Point3,
    normal: Vector3,
    ref_x: Vector3,
    radius: f64,
    sweep: f64,
) {
    if sweep.abs() <= PI + 1e-9 {
        let idx = builder.add_edge(
            [v_start, v_end],
            EdgeCurve::Circle {
                center,
                normal,
                ref_x,
                radius,
                sweep,
            },
        );
        out.push(EdgeUse {
            index: idx,
            forward: true,
        });
        return;
    }
    let ref_y = normal.cross(ref_x);
    let d = builder.topology.vertices[v_start] - center;
    let start = d.dot(ref_y).atan2(d.dot(ref_x));
    let mid_angle = start + 0.5 * sweep;
    let p_mid = center + (radius * mid_angle.cos()) * ref_x + (radius * mid_angle.sin()) * ref_y;
    let vm = builder.add_vertex(p_mid, true);
    let half = 0.5 * sweep;
    for (pair, s) in [([v_start, vm], half), ([vm, v_end], half)] {
        let idx = builder.add_edge(
            pair,
            EdgeCurve::Circle {
                center,
                normal,
                ref_x,
                radius,
                sweep: s,
            },
        );
        out.push(EdgeUse {
            index: idx,
            forward: true,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn add_split_ellipse_arc(
    builder: &mut ClipBuilder,
    out: &mut Vec<EdgeUse>,
    v_start: usize,
    v_end: usize,
    center: Point3,
    normal: Vector3,
    major_axis: Vector3,
    major_radius: f64,
    minor_radius: f64,
    start_angle: f64,
    sweep: f64,
) {
    if sweep.abs() <= PI + 1e-9 {
        let idx = builder.add_edge(
            [v_start, v_end],
            EdgeCurve::Ellipse {
                center,
                normal,
                major_axis,
                major_radius,
                minor_radius,
                start_angle,
                sweep,
            },
        );
        out.push(EdgeUse {
            index: idx,
            forward: true,
        });
        return;
    }
    let minor_axis = normal.cross(major_axis);
    let mid_angle = start_angle + 0.5 * sweep;
    let p_mid = center
        + (major_radius * mid_angle.cos()) * major_axis
        + (minor_radius * mid_angle.sin()) * minor_axis;
    let vm = builder.add_vertex(p_mid, true);
    let half = 0.5 * sweep;
    for ([va, vb], sa) in [([v_start, vm], start_angle), ([vm, v_end], mid_angle)] {
        let idx = builder.add_edge(
            [va, vb],
            EdgeCurve::Ellipse {
                center,
                normal,
                major_axis,
                major_radius,
                minor_radius,
                start_angle: sa,
                sweep: half,
            },
        );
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

fn chain_directed_loops(
    mut uses: Vec<EdgeUse>,
    topology: &Topology,
    turn_score: impl Fn(Vector3, Vector3) -> f64,
) -> Result<Vec<Ring>, String> {
    let mut outgoing: HashMap<usize, Vec<EdgeUse>> = HashMap::new();
    for eu in uses.drain(..) {
        let [start, _] = eu.vertices(topology);
        outgoing.entry(start).or_default().push(eu);
    }

    let mut loops = Vec::new();
    while let Some(&start_v) = outgoing.keys().min() {
        let first = {
            let list = outgoing
                .get_mut(&start_v)
                .ok_or("missing outgoing edge during loop chaining")?;
            let edge = list.remove(0);
            if list.is_empty() {
                outgoing.remove(&start_v);
            }
            edge
        };
        let mut ring = vec![first];
        let mut prev_dir = end_tangent(first, topology);
        let mut cur_v = first.vertices(topology)[1];
        while cur_v != start_v {
            let candidates = outgoing
                .get_mut(&cur_v)
                .ok_or("open edge chain during clip loop assembly")?;
            let pick = if candidates.len() == 1 {
                0
            } else {
                let mut best_i = 0;
                let mut best_score = f64::INFINITY;
                for (i, &cand) in candidates.iter().enumerate() {
                    let next_dir = start_tangent(cand, topology);
                    let score = turn_score(prev_dir, next_dir);
                    if score < best_score {
                        best_score = score;
                        best_i = i;
                    }
                }
                best_i
            };
            let next = candidates.remove(pick);
            if candidates.is_empty() {
                outgoing.remove(&cur_v);
            }
            prev_dir = end_tangent(next, topology);
            cur_v = next.vertices(topology)[1];
            ring.push(next);
        }
        loops.push(ring);
    }
    Ok(loops)
}

fn start_tangent(edge_use: EdgeUse, topology: &Topology) -> Vector3 {
    let p_a = super::eval_edge_use_point(edge_use, topology, 0.0);
    let p_b = super::eval_edge_use_point(edge_use, topology, 0.05);
    let d = p_b - p_a;
    let len = d.magnitude();
    if len > 0. { d / len } else { Vector3::unit_x() }
}

fn end_tangent(edge_use: EdgeUse, topology: &Topology) -> Vector3 {
    let p_a = super::eval_edge_use_point(edge_use, topology, 0.95);
    let p_b = super::eval_edge_use_point(edge_use, topology, 1.0);
    let d = p_b - p_a;
    let len = d.magnitude();
    if len > 0. { d / len } else { Vector3::unit_x() }
}

fn build_clip_cap(
    kept_faces: &[Face],
    builder: &mut ClipBuilder,
    origin: Point3,
    unit_n: Vector3,
) -> Result<Vec<Face>, String> {
    let mut use_counts: Vec<usize> = vec![0; builder.topology.edges.len()];
    let mut last_eff: Vec<bool> = vec![false; builder.topology.edges.len()];

    for face in kept_faces {
        for ring in &face.rings {
            for &eu in ring {
                use_counts[eu.index] += 1;
                last_eff[eu.index] = eu.forward == face.forward;
            }
        }
    }

    let mut cap_edges = Vec::new();
    for (idx, edge) in builder.topology.edges.iter().enumerate() {
        if use_counts[idx] != 1 {
            continue;
        }
        let [va, vb] = edge.vertices;
        if !(builder.on_plane[va] && builder.on_plane[vb]) {
            continue;
        }
        let lies_on_plane = match edge.curve {
            EdgeCurve::Line => true,
            EdgeCurve::Circle { center, normal, .. } => {
                (center - origin).dot(unit_n).abs() <= B_REP_EPS
                    && normal.dot(unit_n).abs() > 1. - 1e-7
            }
            EdgeCurve::Ellipse { center, normal, .. } => {
                (center - origin).dot(unit_n).abs() <= B_REP_EPS
                    && normal.dot(unit_n).abs() > 1. - 1e-7
            }
        };
        if lies_on_plane {
            cap_edges.push(EdgeUse {
                index: idx,
                forward: !last_eff[idx],
            });
        }
    }

    if cap_edges.is_empty() {
        return Ok(Vec::new());
    }

    let (u_cap, v_cap) = orthonormal_frame(unit_n);
    let loops = chain_directed_loops(cap_edges, &builder.topology, |dir_prev, dir_next| {
        let sin = unit_n.dot(dir_prev.cross(dir_next));
        let cos = dir_prev.dot(dir_next);
        sin.atan2(cos)
    })?;
    let grouped = group_planar_loops(loops, &builder.topology, origin, u_cap, v_cap, unit_n)?;
    Ok(grouped
        .into_iter()
        .map(|rings| Face {
            rings,
            support: Support::Plane {
                origin,
                u: u_cap,
                v: v_cap,
            },
            forward: true,
            strips: Vec::new(),
        })
        .collect())
}
