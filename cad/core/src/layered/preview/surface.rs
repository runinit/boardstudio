//! Mesh surface component checking and half-space plane clipping for layered previews.
use super::super::{
    bands::{Z_EPS, canonical_f64_bits},
    brep3d::geom::orthonormal_frame,
    tessellation::triangulate_planar_rings,
};
use super::ring::{JOIN_EPS, Triangle};
use crate::mesh::{Point3, Vector3};
use cgmath::InnerSpace;
use spade::Point2;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Components {
    parents: Vec<usize>,
    pub(super) count: usize,
}

impl Components {
    pub(super) fn add(&mut self) -> usize {
        let index = self.parents.len();
        self.parents.push(index);
        self.count += 1;
        index
    }

    pub(super) fn root(&mut self, mut i: usize) -> usize {
        while self.parents[i] != i {
            self.parents[i] = self.parents[self.parents[i]];
            i = self.parents[i];
        }
        i
    }

    pub(super) fn join(&mut self, a: usize, b: usize) {
        let a = self.root(a);
        let b = self.root(b);
        if a != b {
            self.parents[a] = b;
            self.count -= 1;
        }
    }
}

// Shared undirected edges identify boundary components and reject non-manifold
// edge touches (> 2 incident triangles) or corner-only touches (0 shared edges).
type EdgeUse = (usize, u8, i8);

pub(super) fn surface_components(triangles: &[Triangle], require_single: bool) -> bool {
    let mut components = Components::default();
    let mut edges: HashMap<([u64; 3], [u64; 3]), EdgeUse> =
        HashMap::with_capacity((triangles.len() * 3) / 2);
    let vertex_key = |p: Point3| [p.x, p.y, p.z].map(canonical_f64_bits);
    for triangle in triangles {
        let id = components.add();
        let keys = triangle.map(vertex_key);
        for (a, b) in [(keys[0], keys[1]), (keys[1], keys[2]), (keys[2], keys[0])] {
            // Directed winding must cancel across a shared edge: +1 for a < b,
            // -1 for a > b. Equal orientations mark inverted adjacent triangles.
            let (key, direction) = if a <= b { ((a, b), 1i8) } else { ((b, a), -1) };
            match edges.get_mut(&key) {
                Some(&mut (owner, ref mut uses, ref mut balance)) => {
                    *uses = uses.saturating_add(1);
                    *balance = balance.saturating_add(direction);
                    if *uses > 2 {
                        return false;
                    }
                    components.join(id, owner);
                }
                None => {
                    edges.insert(key, (id, 1, direction));
                }
            }
        }
    }
    // Open cracks leave boundary edges used once; inverted pairs keep two uses
    // but carry a non-zero winding balance.
    if !edges
        .values()
        .all(|&(_, uses, balance)| uses == 2 && balance == 0)
    {
        return false;
    }
    if components.count == 0 || (require_single && components.count != 1) {
        return false;
    }
    if components.count > 1 {
        // Distinct shells sharing a vertex are non-manifold at STL export
        // (brep.rs); reject corner-only contacts the edge map cannot see.
        let mut owner: HashMap<[u64; 3], usize> = HashMap::with_capacity(triangles.len());
        for (i, triangle) in triangles.iter().enumerate() {
            let root = components.root(i);
            for key in triangle.map(vertex_key) {
                match owner.get(&key) {
                    Some(&first) if first != root => return false,
                    Some(_) => {}
                    None => {
                        owner.insert(key, root);
                    }
                }
            }
        }
    }
    let mut volumes = vec![0.; triangles.len()];
    for (i, &[a, b, c]) in triangles.iter().enumerate() {
        let root = components.root(i);
        let o = triangles[root][0];
        volumes[root] += (a - o).dot((b - o).cross(c - o));
    }
    volumes
        .iter()
        .enumerate()
        .all(|(i, &volume)| components.root(i) != i || volume.is_finite() && volume > 0.)
}

/// Cut-loop vertex welding in the clip plane's own 2D frame.
///
/// Every `node` input lies exactly on the clip plane, so hashing the
/// plane-frame `(u, v)` coordinates needs only a 9-cell neighborhood instead
/// of the 27 cells a raw 3D hash would visit. Join comparisons stay in 3D.
struct ClipBoundary {
    points: Vec<Point3>,
    origin: Point3,
    u: Vector3,
    v: Vector3,
    cells: HashMap<[i64; 2], Vec<usize>>,
    edges: HashSet<(usize, usize)>,
}

impl ClipBoundary {
    fn new(origin: Point3, n: Vector3) -> Self {
        let (u, v) = orthonormal_frame(n);
        Self {
            points: vec![],
            origin,
            u,
            v,
            cells: HashMap::new(),
            edges: HashSet::new(),
        }
    }

    fn frame(&self, point: Point3) -> [f64; 2] {
        let d = point - self.origin;
        [self.u.dot(d), self.v.dot(d)]
    }

    fn node(&mut self, point: Point3) -> usize {
        let [s, t] = self.frame(point);
        let cell = [s, t].map(|v| (v / JOIN_EPS).floor() as i64);
        let [x, y] = cell;
        for x in x - 1..=x + 1 {
            for y in y - 1..=y + 1 {
                if let Some(&index) = self
                    .cells
                    .get(&[x, y])
                    .into_iter()
                    .flatten()
                    .find(|&&i| (self.points[i] - point).magnitude2() <= JOIN_EPS.powi(2))
                {
                    return index;
                }
            }
        }
        let index = self.points.len();
        self.points.push(point);
        self.cells.entry(cell).or_default().push(index);
        index
    }

    fn edge(&mut self, from: usize, to: usize) -> Option<()> {
        if !self.edges.remove(&(to, from)) && !self.edges.insert((from, to)) {
            return None;
        }
        Some(())
    }

    fn loops(self) -> Option<Vec<Vec<Point3>>> {
        let mut outgoing = vec![None; self.points.len()];
        let mut incoming = vec![false; self.points.len()];
        for (from, to) in self.edges {
            if outgoing[from].replace(to).is_some() || std::mem::replace(&mut incoming[to], true) {
                return None;
            }
        }
        let mut rings = vec![];
        for seed in 0..outgoing.len() {
            let Some(mut next) = outgoing[seed].take() else {
                continue;
            };
            let mut ring = vec![self.points[seed]];
            while next != seed {
                ring.push(self.points[next]);
                next = outgoing[next].take()?;
            }
            if ring.len() < 3 {
                return None;
            }
            rings.push(ring);
        }
        Some(rings)
    }
}

pub(super) enum ClipError {
    Ambiguous,
    Removed,
}

pub(super) fn clip(
    triangles: &mut Vec<Triangle>,
    origin: Point3,
    normal: Vector3,
) -> Result<bool, ClipError> {
    let length = normal.magnitude();
    if !length.is_finite() || length <= 1e-12 {
        return Err(ClipError::Ambiguous);
    }
    let n = normal / length;
    let signed = |p| n.dot(p - origin);
    let [min, max] = triangles
        .iter()
        .flatten()
        .copied()
        .map(signed)
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[min, max], d| {
            [min.min(d), max.max(d)]
        });
    if max <= Z_EPS {
        return Ok(false);
    }
    if min >= -Z_EPS {
        return Err(ClipError::Removed);
    }
    let mut boundary = ClipBoundary::new(origin, n);
    let mut kept = Vec::with_capacity(triangles.len());
    for &triangle in triangles.iter() {
        let distances = triangle.map(|p| {
            let d = signed(p);
            if d.abs() <= Z_EPS { 0. } else { d }
        });
        if distances.iter().all(|&d| d < 0.) {
            kept.push(triangle);
            continue;
        }
        if distances.iter().all(|&d| d >= 0.)
            && (distances != [0.; 3]
                || (triangle[1] - triangle[0])
                    .cross(triangle[2] - triangle[0])
                    .dot(n)
                    <= 0.)
        {
            continue;
        }
        let mut polygon = [(origin, None); 4];
        let mut count = 0;
        for i in 0..3 {
            let j = (i + 1) % 3;
            let [a, b] = [triangle[i], triangle[j]];
            let [da, db] = [distances[i], distances[j]];
            if da <= 0. {
                polygon[count] = if da == 0. {
                    let node = boundary.node(a - n * signed(a));
                    (boundary.points[node], Some(node))
                } else {
                    (a, None)
                };
                count += 1;
            }
            if (da < 0. && db > 0.) || (da > 0. && db < 0.) {
                let point = a + (b - a) * (da / (da - db));
                let node = boundary.node(point);
                polygon[count] = (boundary.points[node], Some(node));
                count += 1;
            }
        }
        let polygon = &polygon[..count];
        for i in 0..count {
            if let (Some(a), Some(b)) = (polygon[i].1, polygon[(i + 1) % count].1) {
                if a == b {
                    return Err(ClipError::Ambiguous);
                }
                // Reverse the kept face's oriented cut edge for the cap.
                boundary.edge(b, a).ok_or(ClipError::Ambiguous)?;
            }
        }
        for i in 1..count - 1 {
            kept.push([polygon[0].0, polygon[i].0, polygon[i + 1].0]);
        }
    }
    let rings = boundary.loops().ok_or(ClipError::Ambiguous)?;
    if !rings.is_empty() {
        let (u, v) = orthonormal_frame(n);
        let mut lifted = vec![];
        let rings = rings
            .into_iter()
            .map(|ring| {
                ring.into_iter()
                    .map(|p| {
                        lifted.push(p);
                        let offset = p - origin;
                        Point2::new(u.dot(offset), v.dot(offset))
                    })
                    .collect()
            })
            .collect();
        // Parity groups nested loops into cap material and voids in one pass.
        // Use the original 3D join coordinates to avoid a projection round-trip.
        let faces = triangulate_planar_rings(rings).map_err(|_| ClipError::Ambiguous)?;
        if faces.is_empty() {
            return Err(ClipError::Ambiguous);
        }
        kept.extend(faces.into_iter().map(|face| face.map(|i| lifted[i])));
    }
    *triangles = kept;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> Triangle {
        [
            Point3::new(a[0], a[1], a[2]),
            Point3::new(b[0], b[1], b[2]),
            Point3::new(c[0], c[1], c[2]),
        ]
    }

    /// Closed unit tetrahedron with consistent outward winding.
    fn tetra() -> Vec<Triangle> {
        let (a, b, c, d) = ([0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
        vec![tri(a, c, b), tri(a, b, d), tri(a, d, c), tri(b, c, d)]
    }

    #[test]
    fn closed_tetrahedron_is_a_single_component() {
        assert!(surface_components(&tetra(), true));
    }

    #[test]
    fn open_crack_leaves_boundary_edges() {
        // A lone triangle and a tetrahedron missing one face both leave edges
        // with a single use that the volume check alone cannot always catch.
        assert!(!surface_components(
            &[tri([0., 0., 0.], [1., 0., 0.], [0., 1., 0.])],
            false
        ));
        let mut open = tetra();
        open.pop();
        assert!(!surface_components(&open, true));
        assert!(!surface_components(&open, false));
    }

    #[test]
    fn inverted_adjacent_winding_keeps_two_uses_with_balance() {
        // Flipping one face keeps every edge doubly used but breaks winding
        // cancellation across its three shared edges.
        let mut inverted = tetra();
        inverted[1] = tri([0., 0., 0.], [0., 0., 1.], [1., 0., 0.]);
        assert!(!surface_components(&inverted, true));
        assert!(!surface_components(&inverted, false));
    }

    #[test]
    fn corner_touching_shells_share_no_edge_but_share_a_vertex() {
        // Two tetrahedra meeting at exactly one vertex form two closed shells
        // that are non-manifold at STL export (brep.rs): every edge is doubly
        // used with balanced winding, so only the vertex check can reject them.
        let mut second = tetra();
        for triangle in &mut second {
            for point in triangle {
                // Translation preserves outward winding; B == C'' is the only
                // shared vertex.
                *point = Point3::new(point.x + 1., point.y - 1., point.z);
            }
        }
        let mut touching = tetra();
        touching.extend(second);
        assert!(!surface_components(&touching, false));

        // Disjoint shells stay accepted when multi-shell output is allowed.
        let mut separate = tetra();
        let mut shifted = tetra();
        for triangle in &mut shifted {
            for point in triangle {
                *point = Point3::new(point.x + 10., point.y, point.z);
            }
        }
        separate.extend(shifted);
        assert!(!surface_components(&separate, true));
        assert!(surface_components(&separate, false));
    }
}
