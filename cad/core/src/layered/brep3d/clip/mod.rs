//! Exact 3D half-space B-rep trimming (`BodyOp::ClipPlane`).
//!
//! Split by stage: [`edge`] clips single edges, [`periodic`] splits periodic
//! round faces at seam vertices, [`face`] clips transverse faces, and [`cap`]
//! chains the cut loop and builds the cap face. All `pub` paths from the old
//! single `clip.rs` are preserved through this module.
pub(super) mod cap;
pub(super) mod edge;
pub(super) mod face;
pub(super) mod periodic;
mod types;

use self::cap::build_clip_cap;
use self::edge::{append_directed, clip_single_edge, edge_sd_cached, face_sd_extrema};
use self::face::{clip_planar_face, clip_round_face};
use self::periodic::split_cut_periodic_round_faces;
use self::types::{ClipBuilder, ClipPlane, ClippedEdge};
use super::B_REP_EPS;
use crate::layered::brep::{EdgeUse, Face, Point3, Region, Support, Topology, Vector3};
use cgmath::InnerSpace;
use std::collections::HashMap;

enum ShellOutput {
    Orig(Vec<Face>),
    Clipped(Topology, Vec<Face>),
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
    let plane = ClipPlane {
        origin,
        unit_n: normal / n_len,
    };

    let orig_topology = region.topology;
    let mut kept_shells: Vec<ShellOutput> = Vec::with_capacity(region.shells.len());
    let mut any_modified = false;

    for shell in region.shells {
        let (min_sd, max_sd) = shell_sd_extrema(&orig_topology, &shell, plane.origin, plane.unit_n);
        if max_sd <= B_REP_EPS {
            kept_shells.push(ShellOutput::Orig(shell));
            continue;
        }
        if min_sd >= -B_REP_EPS {
            any_modified = true;
            continue;
        }
        any_modified = true;
        let (shell_topo, clipped_faces) = clip_shell(&orig_topology, shell, id, plane)?;
        if !clipped_faces.is_empty() {
            kept_shells.push(ShellOutput::Clipped(shell_topo, clipped_faces));
        }
    }

    finalize_clipped_region(orig_topology, kept_shells, any_modified, id)
}

fn finalize_clipped_region(
    orig_topology: Topology,
    mut kept_shells: Vec<ShellOutput>,
    any_modified: bool,
    id: &str,
) -> Result<Region, String> {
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
    if kept_shells.len() == 1 {
        // A single kept shell already owns a deduplicated topology, so the
        // second re-compaction below would only renumber vertices. Validate
        // it directly through Region::new.
        let (topology, faces) = match kept_shells.pop() {
            Some(ShellOutput::Orig(faces)) => (orig_topology, faces),
            Some(ShellOutput::Clipped(topology, faces)) => (topology, faces),
            None => unreachable!(),
        };
        return Region::new(topology, faces);
    }
    recompact_shells(kept_shells, &orig_topology)
}

/// Re-compact every kept and clipped shell into a single shared topology
/// and validate the whole region through Region::new.
fn recompact_shells(
    kept_shells: Vec<ShellOutput>,
    orig_topology: &Topology,
) -> Result<Region, String> {
    let mut builder = ClipBuilder::new();
    let mut new_faces = Vec::new();
    for shell_out in kept_shells {
        let (src_topo, faces) = match shell_out {
            ShellOutput::Orig(faces) => (orig_topology, faces),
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
    let mut cache = HashMap::new();
    for face in faces {
        for ring in &face.rings {
            for edge_use in ring {
                if !cache.contains_key(&edge_use.index) {
                    let (emin, emax) = edge_sd_cached(
                        &mut cache,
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
        }
    }
    (min_sd, max_sd)
}

fn clip_shell(
    orig_topology: &Topology,
    mut faces: Vec<Face>,
    id: &str,
    plane: ClipPlane,
) -> Result<(Topology, Vec<Face>), String> {
    let mut local_topology = orig_topology.clone();
    split_cut_periodic_round_faces(
        &mut local_topology,
        &mut faces,
        id,
        plane.origin,
        plane.unit_n,
    )?;
    let (mut builder, edge_results) = clip_shell_edges(&local_topology, plane);

    let mut sd_cache = HashMap::new();
    let mut new_faces = Vec::new();
    for face in faces {
        let (f_min, f_max) = face_sd_extrema(
            &face,
            &local_topology,
            plane.origin,
            plane.unit_n,
            &mut sd_cache,
        );
        if f_min >= -B_REP_EPS {
            // Entire face lies on sd >= 0 (including coplanar faces on sd == 0).
            continue;
        }
        if f_max <= B_REP_EPS {
            // Entire face lies in sd <= 0; remap kept edges directly.
            new_faces.push(remap_kept_face(&face, &edge_results, id)?);
            continue;
        }
        new_faces.extend(clip_transverse_face(
            &face,
            &edge_results,
            &mut builder,
            id,
            plane,
        )?);
    }

    // Build clip-plane cap face(s) from all on-plane edges with exactly 1 kept face use.
    let cap_faces = build_clip_cap(&new_faces, &mut builder, plane.origin, plane.unit_n)?;
    new_faces.extend(cap_faces);

    Ok((builder.topology, new_faces))
}

fn clip_shell_edges(topology: &Topology, plane: ClipPlane) -> (ClipBuilder, Vec<ClippedEdge>) {
    let mut builder = ClipBuilder::new();
    let mut v_map: Vec<Option<usize>> = vec![None; topology.vertices.len()];
    let mut map_vertex = |builder: &mut ClipBuilder, vi: usize| -> usize {
        if let Some(mapped) = v_map[vi] {
            return mapped;
        }
        let p = topology.vertices[vi];
        let sd = (p - plane.origin).dot(plane.unit_n);
        let mapped = builder.add_vertex(p, sd.abs() <= B_REP_EPS);
        v_map[vi] = Some(mapped);
        mapped
    };

    let edge_results = topology
        .edges
        .iter()
        .map(|edge| {
            clip_single_edge(
                edge,
                topology,
                &mut builder,
                &mut map_vertex,
                plane.origin,
                plane.unit_n,
            )
        })
        .collect();
    (builder, edge_results)
}

fn remap_kept_face(face: &Face, edge_results: &[ClippedEdge], id: &str) -> Result<Face, String> {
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

    Ok(Face {
        rings: remapped_rings,
        support: face.support,
        forward: face.forward,
        strips: if strips_valid {
            remapped_strips
        } else {
            Vec::new()
        },
    })
}

/// Face is transversely cut by the clip plane.
fn clip_transverse_face(
    face: &Face,
    edge_results: &[ClippedEdge],
    builder: &mut ClipBuilder,
    id: &str,
    plane: ClipPlane,
) -> Result<Vec<Face>, String> {
    match face.support {
        Support::Plane {
            origin: f_origin,
            u,
            v,
        } => clip_planar_face(face, (f_origin, u, v), edge_results, builder, plane),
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
            clip_round_face(
                face,
                (c_origin, axis, ref_x, r0, outward),
                edge_results,
                builder,
                id,
                plane,
            )
        }
    }
}
