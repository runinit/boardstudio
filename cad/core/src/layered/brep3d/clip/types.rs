use super::super::super::bands::canonical_f64_bits;
use crate::layered::brep::{Edge, EdgeCurve, EdgeUse, Point3, Topology, Vector3};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(super) struct ClipPlane {
    pub(super) origin: Point3,
    pub(super) unit_n: Vector3,
}

fn point_key(p: Point3) -> [u64; 3] {
    [
        canonical_f64_bits(p.x),
        canonical_f64_bits(p.y),
        canonical_f64_bits(p.z),
    ]
}

pub(super) struct ClipBuilder {
    pub(super) topology: Topology,
    vertex_map: HashMap<[u64; 3], usize>,
    pub(super) on_plane: Vec<bool>,
}

impl ClipBuilder {
    pub(super) fn new() -> Self {
        Self {
            topology: Topology::default(),
            vertex_map: HashMap::new(),
            on_plane: Vec::new(),
        }
    }

    pub(super) fn add_vertex(&mut self, p: Point3, is_on_plane: bool) -> usize {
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

    pub(super) fn add_edge(&mut self, vertices: [usize; 2], curve: EdgeCurve) -> usize {
        let idx = self.topology.edges.len();
        self.topology.edges.push(Edge { vertices, curve });
        idx
    }
}

#[derive(Clone)]
pub(super) enum ClippedEdge {
    Discarded,
    OnPlane(usize),
    Kept(usize),
    Split(Vec<EdgeUse>),
}
