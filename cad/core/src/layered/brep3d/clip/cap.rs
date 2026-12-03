//! Clip-plane cap assembly: directed loop chaining and cap faces.
use super::super::B_REP_EPS;
use super::super::{group_planar_loops, orthonormal_frame};
use super::edge::{end_tangent, start_tangent};
use super::types::ClipBuilder;
use crate::layered::brep::{EdgeCurve, EdgeUse, Face, Point3, Ring, Support, Topology, Vector3};
use cgmath::InnerSpace;
use std::collections::BTreeMap;

pub(super) fn chain_directed_loops(
    mut uses: Vec<EdgeUse>,
    topology: &Topology,
    turn_score: impl Fn(Vector3, Vector3) -> f64,
) -> Result<Vec<Ring>, String> {
    let mut outgoing: BTreeMap<usize, Vec<EdgeUse>> = BTreeMap::new();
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

pub(super) fn build_clip_cap(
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
