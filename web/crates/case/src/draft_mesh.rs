//! Draft-mesh builders for the pre-exact Case scene and live drag proxies.
use boardstudio_model::model::{Pose3, Vec2, Vec3, polygon_contains, polygon_signed_area};
use boardstudio_web_host::renderer_host::SceneMeshEntry;
use std::collections::VecDeque;

/// Ordered `(low, high)` Z band with positive thickness, in renderer `f32`.
fn z_band(z: (f64, f64)) -> Option<(f32, f32)> {
    let (low, high) = if z.0 <= z.1 { (z.0, z.1) } else { (z.1, z.0) };
    (low.is_finite() && high.is_finite() && high > low).then_some((low as f32, high as f32))
}

/// Append one flat-shaded triangle; degenerate (zero-area) triangles are skipped.
fn push_triangle(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
) {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let normal = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
    if !length.is_finite() || length <= 1e-12 {
        return;
    }
    let normal = [normal[0] / length, normal[1] / length, normal[2] / length];
    for point in [a, b, c] {
        positions.extend_from_slice(&point);
        normals.extend_from_slice(&normal);
    }
}

fn push_quad(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    d: [f32; 3],
) {
    push_triangle(positions, normals, a, b, c);
    push_triangle(positions, normals, a, c, d);
}

fn turn(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn ccw_indices(ring: &[Vec2]) -> Vec<usize> {
    if ring.len() < 3 || !ring.iter().copied().all(Vec2::is_finite) {
        return Vec::new();
    }
    let mut indices = Vec::with_capacity(ring.len());
    for i in 0..ring.len() {
        if ring[i] != ring[(i + 1) % ring.len()] {
            indices.push(i);
        }
    }
    let area = polygon_signed_area(ring);
    if !area.is_finite() || area == 0.0 {
        return Vec::new();
    }
    if area < 0.0 {
        indices.reverse();
    }
    indices
}

// Test whether removing the middle vertex preserves the two edges, including
// tiny straight segments. Keep sharp corners and collinear reversals.
fn is_redundant(a: Vec2, b: Vec2, c: Vec2) -> bool {
    a == b
        || b == c
        || (turn(a, b, c) == 0.0 && (b.x - a.x) * (b.x - c.x) + (b.y - a.y) * (b.y - c.y) <= 0.0)
}

fn remove_collinear_and_tiny(ring: &[Vec2], indices: Vec<usize>) -> Vec<usize> {
    let mut clean = VecDeque::with_capacity(indices.len());
    for i in indices {
        while clean.len() >= 2
            && is_redundant(
                ring[clean[clean.len() - 2]],
                ring[clean[clean.len() - 1]],
                ring[i],
            )
        {
            clean.pop_back();
        }
        clean.push_back(i);
    }
    while clean.len() >= 3 {
        let n = clean.len();
        if is_redundant(ring[clean[n - 1]], ring[clean[0]], ring[clean[1]]) {
            clean.pop_front();
        } else if is_redundant(ring[clean[n - 2]], ring[clean[n - 1]], ring[clean[0]]) {
            clean.pop_back();
        } else {
            break;
        }
    }
    clean.into()
}

#[derive(Clone, Copy)]
struct DraftEdge {
    idx: usize,
    a: Vec2,
    b: Vec2,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

impl DraftEdge {
    fn new(idx: usize, a: Vec2, b: Vec2) -> Self {
        Self {
            idx,
            a,
            b,
            min_x: a.x.min(b.x),
            max_x: a.x.max(b.x),
            min_y: a.y.min(b.y),
            max_y: a.y.max(b.y),
        }
    }

    fn overlaps_y(self, other: Self) -> bool {
        self.max_y >= other.min_y && other.max_y >= self.min_y
    }
}

struct DraftRingBounds {
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

fn validate_draft_ring(ring: &[Vec2]) -> Option<(Vec<Vec2>, Vec<DraftEdge>, DraftRingBounds)> {
    let mut clean: Vec<Vec2> = Vec::with_capacity(ring.len());
    for &point in ring {
        if !point.is_finite() {
            return None;
        }
        if clean.last().is_none_or(|&last| last != point) {
            clean.push(point);
        }
    }
    if clean.len() > 1 && clean.first() == clean.last() {
        clean.pop();
    }
    let n = clean.len();
    if n < 3 {
        return None;
    }
    let area = polygon_signed_area(&clean);
    if !area.is_finite() || area == 0.0 {
        return None;
    }
    for i in 0..n {
        let prev = clean[(i + n - 1) % n];
        let here = clean[i];
        let next = clean[(i + 1) % n];
        let dot = (prev.x - here.x) * (next.x - here.x) + (prev.y - here.y) * (next.y - here.y);
        if turn(prev, here, next) == 0.0 && dot > 0.0 {
            return None;
        }
    }
    let mut bounds = DraftRingBounds {
        min_x: clean[0].x,
        max_x: clean[0].x,
        min_y: clean[0].y,
        max_y: clean[0].y,
    };
    let mut edges: Vec<DraftEdge> = (0..n)
        .map(|i| {
            let edge = DraftEdge::new(i, clean[i], clean[(i + 1) % n]);
            bounds.min_x = bounds.min_x.min(edge.min_x);
            bounds.max_x = bounds.max_x.max(edge.max_x);
            bounds.min_y = bounds.min_y.min(edge.min_y);
            bounds.max_y = bounds.max_y.max(edge.max_y);
            edge
        })
        .collect();
    edges.sort_unstable_by(|a, b| a.min_x.total_cmp(&b.min_x));
    Some((clean, edges, bounds))
}

fn point_on_segment_box(p: Vec2, a: Vec2, b: Vec2) -> bool {
    p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y)
}

fn segments_touch(a0: Vec2, a1: Vec2, b0: Vec2, b1: Vec2) -> bool {
    let d1 = turn(b0, b1, a0);
    let d2 = turn(b0, b1, a1);
    let d3 = turn(a0, a1, b0);
    let d4 = turn(a0, a1, b1);
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    (d1 == 0.0 && point_on_segment_box(a0, b0, b1))
        || (d2 == 0.0 && point_on_segment_box(a1, b0, b1))
        || (d3 == 0.0 && point_on_segment_box(b0, a0, a1))
        || (d4 == 0.0 && point_on_segment_box(b1, a0, a1))
}

fn has_self_contact(edges: &[DraftEdge], n: usize) -> bool {
    for (pos, &a) in edges.iter().enumerate() {
        for &b in edges[pos + 1..].iter().take_while(|b| b.min_x <= a.max_x) {
            let (i, j) = (a.idx.min(b.idx), a.idx.max(b.idx));
            if j == i + 1 || (i == 0 && j == n - 1) || !a.overlaps_y(b) {
                continue;
            }
            if segments_touch(a.a, a.b, b.a, b.b) {
                return true;
            }
        }
    }
    false
}

fn cross_edges_touch(a_edges: &[DraftEdge], b_edges: &[DraftEdge]) -> bool {
    // Standard two-ring sorted sweep matching `cross_ring_candidates`.
    for &a in a_edges {
        for &b in b_edges.iter().take_while(|b| b.min_x <= a.max_x) {
            if b.max_x < a.min_x || !a.overlaps_y(b) {
                continue;
            }
            if segments_touch(a.a, a.b, b.a, b.b) {
                return true;
            }
        }
    }
    false
}

/// Whether two draft rings bound a valid rim with one strictly interior hole.
pub(crate) fn is_strict_inset(outer: &[Vec2], inset: &[Vec2]) -> bool {
    // Sweep AABB-filtered `f64` edges for self-contact and outer-boundary
    // crossings without allocating arbitrary-precision rationals on draft frames.
    let Some((outer_clean, outer_edges, outer_bounds)) = validate_draft_ring(outer) else {
        return false;
    };
    let Some((inset_clean, inset_edges, inset_bounds)) = validate_draft_ring(inset) else {
        return false;
    };
    if inset_bounds.min_x <= outer_bounds.min_x
        || inset_bounds.max_x >= outer_bounds.max_x
        || inset_bounds.min_y <= outer_bounds.min_y
        || inset_bounds.max_y >= outer_bounds.max_y
    {
        return false;
    }
    if has_self_contact(&inset_edges, inset_clean.len())
        || has_self_contact(&outer_edges, outer_clean.len())
        || cross_edges_touch(&outer_edges, &inset_edges)
    {
        return false;
    }
    polygon_contains(&outer_clean, inset_clean[0])
}

/// Triangulate a simple ring with CCW output, using the original vertex indices.
/// An untriangulable ring returns no indices. The solid builder can then use its bounds.
fn triangulate_simple_polygon(ring: &[Vec2]) -> Vec<[usize; 3]> {
    let vertices = remove_collinear_and_tiny(ring, ccw_indices(ring));
    let n = vertices.len();
    if n < 3 {
        return Vec::new();
    }
    let mut triangles = Vec::with_capacity(n - 2);
    let mut prev: Vec<_> = (0..n).map(|i| (i + n - 1) % n).collect();
    let mut next: Vec<_> = (0..n).map(|i| (i + 1) % n).collect();
    let point = |i: usize| ring[vertices[i]];
    let mut reflex = Vec::new();
    // A slot records membership and lets swap_remove keep the scan compact.
    let mut reflex_slot = vec![None; n];
    let mut update_reflex =
        |i: usize, is_reflex, reflex: &mut Vec<usize>| match (is_reflex, reflex_slot[i]) {
            (true, None) => {
                reflex_slot[i] = Some(reflex.len());
                reflex.push(i);
            }
            (false, Some(slot)) => {
                reflex.swap_remove(slot);
                reflex_slot[i] = None;
                if let Some(&moved) = reflex.get(slot) {
                    reflex_slot[moved] = Some(slot);
                }
            }
            _ => {}
        };
    for i in 0..n {
        update_reflex(
            i,
            turn(point(prev[i]), point(i), point(next[i])) <= 0.0,
            &mut reflex,
        );
    }
    if reflex.is_empty() {
        triangles.extend(
            vertices[1..]
                .windows(2)
                .map(|edge| [vertices[0], edge[0], edge[1]]),
        );
        return triangles;
    }

    let mut cursor = 0;
    let mut remaining = n;
    let mut rejected = 0;
    while remaining > 3 {
        let i = cursor;
        let (left, right) = (prev[i], next[i]);
        let (a, b, c) = (point(left), point(i), point(right));
        let area = turn(a, b, c);
        if area > 0.0 && !reflex_in_triangle(a, b, c, reflex.iter().map(|&index| point(index))) {
            triangles.push([vertices[left], vertices[i], vertices[right]]);
        } else if !is_redundant(a, b, c) {
            rejected += 1;
            if rejected == remaining {
                return Vec::new();
            }
            cursor = right;
            continue;
        } else {
            // A straight vertex can appear as the neighbors of a clipped ear
            // meet. Remove it from the reflex list without emitting a triangle.
            update_reflex(i, false, &mut reflex);
        }

        next[left] = right;
        prev[right] = left;
        update_reflex(left, turn(point(prev[left]), a, c) <= 0.0, &mut reflex);
        update_reflex(right, turn(a, c, point(next[right])) <= 0.0, &mut reflex);
        remaining -= 1;
        rejected = 0;
        cursor = right;
    }
    let last = [prev[cursor], cursor, next[cursor]];
    let [a, b, c] = last.map(point);
    if turn(a, b, c) > 0.0 {
        triangles.push(last.map(|i| vertices[i]));
    }
    triangles
}

fn reflex_in_triangle(a: Vec2, b: Vec2, c: Vec2, mut reflex: impl Iterator<Item = Vec2>) -> bool {
    let (min_x, max_x) = (a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x));
    let (min_y, max_y) = (a.y.min(b.y).min(c.y), a.y.max(b.y).max(c.y));
    reflex.any(|p| {
        p.x >= min_x
            && p.x <= max_x
            && p.y >= min_y
            && p.y <= max_y
            // A bridged hole repeats both ends of the bridge.
            && p != a
            && p != b
            && p != c
            && turn(a, b, p) >= 0.0
            && turn(b, c, p) >= 0.0
            && turn(c, a, p) >= 0.0
    })
}

/// Tessellated draft prism with analytic feature edges.
///
/// `edges` holds the quantized undirected feature-edge entries that
/// triangle-based feature extraction would report for `positions`, derived
/// analytically from the wall rings and cap triangulation in `O(vertices)`
/// average time instead of `O(triangles)` hash grouping. `cap_diagonals`
/// carries the interior cap edges (dropped within one prism) so stacked prisms
/// can keep the ones that coincide with an opposite-winding cap (see below).
pub(crate) struct DraftMesh {
    pub(crate) positions: Vec<f32>,
    pub(crate) normals: Vec<f32>,
    pub(crate) edges: Vec<(EdgeKey, EdgeEndpoints)>,
    pub(crate) cap_diagonals: Vec<CapDiagonal>,
    /// Wall top/bottom edges that are NOT cap-triangulation outline edges
    /// (sub-segments spanning cleaned collinear middles). Alone they are
    /// wall-only boundaries, but a stacked prism carrying the same directed
    /// edge makes a coplanar same-winding pair that extraction drops, so the
    /// body merge decides them (see `merge_draft_meshes`).
    pub(crate) wall_only: Vec<([f32; 3], [f32; 3])>,
}

/// Merge prism soups and their analytic edges into one body.
///
/// Positions concatenate; edges merge by quantized undirected key. Two
/// cross-prism rules complete the per-prism set: coincident opposite-winding
/// cap diagonals crease and join the set, while wall-only sub-segments shared
/// by two stacked prisms as the same directed edge cancel (their coplanar
/// same-winding wall pair is dropped by extraction) unless some prism also
/// carries the edge on a cap or the prisms wind it oppositely (crease).
pub(crate) fn merge_draft_meshes(
    mut meshes: Vec<DraftMesh>,
) -> (Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>) {
    // Fast path for single-prism bodies (plate, foams, gaskets — majority of a
    // case assembly): skip building cross-prism `diagonals` and `edges` maps.
    if meshes.len() == 1
        && let Some(mesh) = meshes.pop()
    {
        if mesh.wall_only.is_empty() {
            let mut starts = Vec::with_capacity(mesh.edges.len() * 3);
            let mut ends = Vec::with_capacity(mesh.edges.len() * 3);
            for (_, (a, b)) in mesh.edges {
                starts.extend_from_slice(&a);
                ends.extend_from_slice(&b);
            }
            return (mesh.positions, mesh.normals, starts, ends);
        }
        meshes.push(mesh);
    }
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let total_edges: usize = meshes.iter().map(|m| m.edges.len()).sum();
    let mut edges: DraftEdgeSet =
        DraftEdgeSet::with_capacity_and_hasher(total_edges, FxBuildHasher);
    let mut diagonals: CapDiagonalSet = CapDiagonalSet::with_hasher(FxBuildHasher);
    // Wall-only sub-segments per undirected key: directed occurrences plus
    // first endpoints. A key already in `edges` has a cap occurrence in some
    // prism (wall-only edges never enter per-prism sets), hence a wall/cap
    // crease, and skips cancellation.
    let mut sub: WallOnlySet = WallOnlySet::with_hasher(FxBuildHasher);
    for mesh in meshes {
        if positions.is_empty() {
            positions = mesh.positions;
            normals = mesh.normals;
        } else {
            positions.extend(mesh.positions);
            normals.extend(mesh.normals);
        }
        for (key, endpoints) in mesh.edges {
            edges.entry(key).or_insert(endpoints);
        }
        for diagonal in mesh.cap_diagonals {
            let (ka, kb) = (
                quantize_draft_point(diagonal.a),
                quantize_draft_point(diagonal.b),
            );
            if ka == kb {
                continue;
            }
            let slot = diagonals
                .entry(((ka.min(kb), ka.max(kb)), diagonal.plane))
                .or_insert((false, false, diagonal.a, diagonal.b));
            if diagonal.up {
                slot.0 = true;
            } else {
                slot.1 = true;
            }
        }
        for (a, b) in mesh.wall_only {
            let (ka, kb) = (quantize_draft_point(a), quantize_draft_point(b));
            if ka == kb {
                continue;
            }
            sub.entry((ka.min(kb), ka.max(kb)))
                .or_insert_with(|| (Vec::new(), (a, b)))
                .0
                .push((ka, kb));
        }
    }
    for (_, (up, down, a, b)) in diagonals {
        if up && down {
            insert_draft_edge(&mut edges, a, b);
        }
    }
    for (key, (directed, (a, b))) in &sub {
        if edges.contains_key(key) {
            continue;
        }
        // One occurrence is a wall-only boundary; mixed directions crease;
        // only a repeated same-directed edge cancels.
        let mixed = directed.iter().any(|dir| *dir != directed[0]);
        if mixed || directed.len() < 2 {
            insert_draft_edge(&mut edges, *a, *b);
        }
    }
    let (edge_starts, edge_ends) = flatten_draft_edges(edges);
    (positions, normals, edge_starts, edge_ends)
}

/// An interior cap-triangle edge: shared by two coplanar cap triangles, so it
/// is dropped within one prism. When a stacked prism carries the same
/// quantized edge on the same plane with opposite winding (coincident slab
/// top / rim bottom caps from identical triangulations), the pair creases
/// (`dot == -1`) and triangle extraction keeps it, so the merge must emit it.
pub(crate) struct CapDiagonal {
    pub(crate) a: [f32; 3],
    pub(crate) b: [f32; 3],
    /// Pre-pose cap plane (`z_top`, or the flat bottom `z`) as `f64` bits.
    /// One body shares one pose, so equal plane keys mean coincident
    /// post-pose planes regardless of that pose.
    pub(crate) plane: u64,
    /// Top (`true`) vs bottom (`false`) cap winding.
    pub(crate) up: bool,
}

#[derive(Clone, Default)]
pub(crate) struct FxBuildHasher;

#[derive(Clone)]
pub(crate) struct FxHasher(u64);

impl std::hash::BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;
    fn build_hasher(&self) -> FxHasher {
        FxHasher(0x517c_c1b7_2722_0a95)
    }
}

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let (chunks, tail) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(*chunk)).wrapping_mul(K);
        }
        if !tail.is_empty() {
            let mut word = 0u64;
            for (i, &b) in tail.iter().enumerate() {
                word |= (b as u64) << (8 * i);
            }
            self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(K);
        }
        self.0 ^= bytes.len() as u64;
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.write_u64(i as u64);
    }

    #[inline]
    fn write_i32(&mut self, i: i32) {
        self.write_u64(i as u32 as u64);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(K);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        let mut z = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

pub(crate) type EdgeKey = ([i32; 3], [i32; 3]);
pub(crate) type EdgeEndpoints = ([f32; 3], [f32; 3]);

/// Quantized undirected draft edges under construction, keyed canonically.
pub(crate) type DraftEdgeSet = std::collections::HashMap<EdgeKey, EdgeEndpoints, FxBuildHasher>;

/// Interior cap diagonals per (quantized edge, plane): up/down winding flags
/// plus first endpoints.
type CapDiagonalSet =
    std::collections::HashMap<(EdgeKey, u64), (bool, bool, [f32; 3], [f32; 3]), FxBuildHasher>;

/// Wall-only sub-segments per undirected key: directed occurrences plus first
/// endpoints.
type WallOnlySet =
    std::collections::HashMap<EdgeKey, (Vec<EdgeKey>, ([f32; 3], [f32; 3])), FxBuildHasher>;

/// Cap-triangle edge uses per quantized key: occurrence count plus first
/// endpoints.
type CapEdgeCounts = std::collections::HashMap<EdgeKey, (usize, [f32; 3], [f32; 3]), FxBuildHasher>;

/// Quantize one coordinate to 0.1 µm, matching feature extraction exactly.
fn quantize_coord(value: f32) -> i32 {
    (value as f64 * 10000.0)
        .round()
        .clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

pub(crate) fn quantize_draft_point(point: [f32; 3]) -> [i32; 3] {
    [
        quantize_coord(point[0]),
        quantize_coord(point[1]),
        quantize_coord(point[2]),
    ]
}

/// Insert one undirected edge (`ka <= kb`, zero-length keys skipped),
/// keeping the first endpoints like triangle extraction's `first_a`/`first_b`.
pub(crate) fn insert_draft_edge(edges: &mut DraftEdgeSet, a: [f32; 3], b: [f32; 3]) {
    let (ka, kb) = (quantize_draft_point(a), quantize_draft_point(b));
    if ka == kb {
        return;
    }
    edges.entry((ka.min(kb), ka.max(kb))).or_insert((a, b));
}

/// Flatten a merged edge set into split start/end buffers (`3 * N` each).
/// Fixed-seed `FxBuildHasher` keeps the output deterministic across runs.
pub(crate) fn flatten_draft_edges(edges: DraftEdgeSet) -> (Vec<f32>, Vec<f32>) {
    let mut starts = Vec::with_capacity(edges.len() * 3);
    let mut ends = Vec::with_capacity(edges.len() * 3);
    for (_, (a, b)) in edges {
        starts.extend_from_slice(&a);
        ends.extend_from_slice(&b);
    }
    (starts, ends)
}

/// Unit face normal of one triangle using the exact `f32` operation order and
/// `len_sq < 1e-12` degeneracy threshold of triangle-based feature extraction.
/// Returns `None` when extraction skips the triangle.
fn triangle_face_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> Option<[f32; 3]> {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let len_sq = cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2];
    if len_sq < 1e-12 {
        return None;
    }
    let inv_len = len_sq.sqrt().recip();
    Some([cross[0] * inv_len, cross[1] * inv_len, cross[2] * inv_len])
}

/// Count undirected cap-triangle edges by quantized key for surviving
/// non-degenerate cap triangles (`len_sq >= 1e-12`), matching reference
/// triangle extraction, using pre-quantized cap vertex keys.
fn count_cap_edges(
    caps: &[([f32; 3], [f32; 3])],
    keys: &[[i32; 3]],
    triangles: &[[usize; 3]],
    top: bool,
) -> CapEdgeCounts {
    let mut counts = CapEdgeCounts::with_capacity_and_hasher(triangles.len() * 2, FxBuildHasher);
    for &[a, b, c] in triangles {
        let ((pa, pb, pc), (ka, kb, kc)) = if top {
            (
                (caps[a].1, caps[b].1, caps[c].1),
                (keys[a], keys[b], keys[c]),
            )
        } else {
            (
                (caps[c].0, caps[b].0, caps[a].0),
                (keys[c], keys[b], keys[a]),
            )
        };
        if triangle_face_normal(pa, pb, pc).is_none() {
            continue;
        }
        for ((ea, eb), (ku, kv)) in [
            ((pa, pb), (ka, kb)),
            ((pb, pc), (kb, kc)),
            ((pc, pa), (kc, ka)),
        ] {
            if ku == kv {
                continue;
            }
            counts
                .entry((ku.min(kv), ku.max(kv)))
                .or_insert((0, ea, eb))
                .0 += 1;
        }
    }
    counts
}

fn prism_mesh(
    ring: &[Vec2],
    wall_rings: &[&[Vec2]],
    triangles: &[[usize; 3]],
    z_top: f64,
    bottom: impl Fn(Vec2) -> f64,
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    if triangles.is_empty() || !z_top.is_finite() {
        return None;
    }
    let place = |p: Vec2, z| {
        let p = Vec3 { x: p.x, y: p.y, z };
        let p = pose.map_or(p, |pose| pose.transform_point(p));
        [p.x as f32, p.y as f32, p.z as f32]
    };
    let vertex_pair = |&p: &Vec2| {
        let z = bottom(p);
        let pair = (place(p, z), place(p, z_top));
        (z.is_finite() && z <= z_top && pair.0.iter().chain(&pair.1).all(|value| value.is_finite()))
            .then_some(pair)
    };
    let caps = ring.iter().map(vertex_pair).collect::<Option<Vec<_>>>()?;
    if caps.iter().all(|(low, high)| low == high) {
        return None;
    }
    // Collect posed wall pairs once and reuse them for both triangle emission
    // and analytic edge derivation so rendered walls and edges share exact `f32`
    // vertices without repeating `vertex_pair`.
    let mut walls: Vec<Vec<([f32; 3], [f32; 3])>> = Vec::with_capacity(wall_rings.len());
    for wall in wall_rings {
        if wall.is_empty() {
            return None;
        }
        walls.push(wall.iter().map(&vertex_pair).collect::<Option<Vec<_>>>()?);
    }
    let faces = 2 * (triangles.len() + walls.iter().map(Vec::len).sum::<usize>());
    let (mut positions, mut normals) =
        (Vec::with_capacity(faces * 9), Vec::with_capacity(faces * 9));
    for &[a, b, c] in triangles {
        push_triangle(
            &mut positions,
            &mut normals,
            caps[a].1,
            caps[b].1,
            caps[c].1,
        );
        push_triangle(
            &mut positions,
            &mut normals,
            caps[c].0,
            caps[b].0,
            caps[a].0,
        );
    }
    for pairs in &walls {
        let mut prev = *pairs.last()?;
        for &next in pairs {
            push_quad(&mut positions, &mut normals, prev.0, next.0, next.1, prev.1);
            prev = next;
        }
    }
    if positions.is_empty() {
        return None;
    }
    let bottom_z = ring.first().map(|&p| bottom(p));
    let bottom_flat =
        bottom_z.is_some_and(|z| z.is_finite() && ring.iter().all(|&p| bottom(p) == z));
    let cap_top_keys: Vec<[i32; 3]> = caps
        .iter()
        .map(|(_, hi)| quantize_draft_point(*hi))
        .collect();
    let top_counts = count_cap_edges(&caps, &cap_top_keys, triangles, true);
    // When the bottom cap is flat and unposed, every vertex has the exact same
    // `(x, y)` as the top cap (only `z` differs), so top and bottom caps have
    // identical surviving triangles and counts — skip building a second map.
    let shared_flat_bottom = bottom_flat && pose.is_none();
    let bottom_z_f32 = bottom_z.unwrap_or(z_top) as f32;
    let bottom_counts = if shared_flat_bottom {
        None
    } else {
        let cap_bot_keys: Vec<[i32; 3]> = caps
            .iter()
            .map(|(lo, _)| quantize_draft_point(*lo))
            .collect();
        Some(count_cap_edges(&caps, &cap_bot_keys, triangles, false))
    };
    let top_z_key = quantize_coord(z_top as f32);
    let is_top_outline = |ka: [i32; 3], kb: [i32; 3]| {
        matches!(top_counts.get(&(ka.min(kb), ka.max(kb))), Some((1, _, _)))
    };
    let is_bottom_outline = |ka: [i32; 3], kb: [i32; 3]| match &bottom_counts {
        Some(counts) => matches!(counts.get(&(ka.min(kb), ka.max(kb))), Some((1, _, _))),
        None => {
            let ta = [ka[0], ka[1], top_z_key];
            let tb = [kb[0], kb[1], top_z_key];
            matches!(top_counts.get(&(ta.min(tb), ta.max(tb))), Some((1, _, _)))
        }
    };
    let wall_vertex_count: usize = walls.iter().map(Vec::len).sum();
    let mut edges: DraftEdgeSet =
        DraftEdgeSet::with_capacity_and_hasher(wall_vertex_count * 3, FxBuildHasher);
    let mut wall_only = Vec::new();
    for pairs in &walls {
        let n = pairs.len();
        let wall_keys: Vec<([i32; 3], [i32; 3])> = pairs
            .iter()
            .map(|&(lo, hi)| (quantize_draft_point(lo), quantize_draft_point(hi)))
            .collect();
        // Per-segment surviving wall normals (`tri1` = `(prev.0, next.0, next.1)`
        // carries the bottom edge and incoming vertical; `tri2` = `(prev.0, next.1, prev.1)`
        // carries the top edge and outgoing vertical). Using the exact `len_sq >= 1e-12`
        // threshold keeps boundary edges whenever a tiny sliver wall triangle drops out.
        let mut tri1_normals = Vec::with_capacity(n);
        let mut tri2_normals = Vec::with_capacity(n);
        let mut prev = pairs[n - 1];
        let mut prev_k = wall_keys[n - 1];
        for (&next, &next_k) in pairs.iter().zip(&wall_keys) {
            let n1 = triangle_face_normal(prev.0, next.0, next.1);
            let n2 = triangle_face_normal(prev.0, next.1, prev.1);
            if n2.is_some() && prev_k.1 != next_k.1 {
                if is_top_outline(prev_k.1, next_k.1) {
                    edges
                        .entry((prev_k.1.min(next_k.1), prev_k.1.max(next_k.1)))
                        .or_insert((prev.1, next.1));
                } else {
                    wall_only.push((prev.1, next.1));
                }
            }
            if n1.is_some() && prev_k.0 != next_k.0 {
                if is_bottom_outline(prev_k.0, next_k.0) {
                    edges
                        .entry((prev_k.0.min(next_k.0), prev_k.0.max(next_k.0)))
                        .or_insert((prev.0, next.0));
                } else {
                    wall_only.push((prev.0, next.0));
                }
            }
            tri1_normals.push(n1);
            tri2_normals.push(n2);
            prev = next;
            prev_k = next_k;
        }
        // Verticals survive when exactly one adjacent wall triangle survives
        // (boundary `count == 1`), or when both survive and crease (`dot < 0.866`).
        for j in 0..n {
            let v = pairs[j];
            if v.0 == v.1 {
                continue;
            }
            let incoming = tri1_normals[j];
            let outgoing = tri2_normals[(j + 1) % n];
            let keep = match (incoming, outgoing) {
                (Some(a), Some(b)) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2] < 0.866,
                (Some(_), None) | (None, Some(_)) => true,
                (None, None) => false,
            };
            if keep {
                let (k0, k1) = wall_keys[j];
                if k0 != k1 {
                    edges.entry((k0.min(k1), k0.max(k1))).or_insert((v.0, v.1));
                }
            }
        }
    }
    // Triangulation outline edges (count 1) are feature edges on each cap:
    // with an adjacent wall they crease against it; long edges spanning
    // cleaned collinear middles or dropped tiny walls are cap-only boundaries.
    let mut cap_diagonals = Vec::new();
    let bot_z_key = quantize_coord(bottom_z_f32);
    let bottom_plane = bottom_z.unwrap_or(z_top).to_bits();
    for (&key, &(count, a, b)) in &top_counts {
        if count == 1 {
            edges.entry(key).or_insert((a, b));
            if shared_flat_bottom {
                let ba = [a[0], a[1], bottom_z_f32];
                let bb = [b[0], b[1], bottom_z_f32];
                let kba = [key.0[0], key.0[1], bot_z_key];
                let kbb = [key.1[0], key.1[1], bot_z_key];
                if kba != kbb {
                    edges
                        .entry((kba.min(kbb), kba.max(kbb)))
                        .or_insert((ba, bb));
                }
            }
        } else if count == 2 {
            cap_diagonals.push(CapDiagonal {
                a,
                b,
                plane: z_top.to_bits(),
                up: true,
            });
            if shared_flat_bottom {
                cap_diagonals.push(CapDiagonal {
                    a: [b[0], b[1], bottom_z_f32],
                    b: [a[0], a[1], bottom_z_f32],
                    plane: bottom_plane,
                    up: false,
                });
            }
        }
    }
    if let Some(bottom_counts) = &bottom_counts {
        for (&key, &(count, a, b)) in bottom_counts {
            if count == 1 {
                edges.entry(key).or_insert((a, b));
            } else if count == 2 && bottom_flat {
                cap_diagonals.push(CapDiagonal {
                    a,
                    b,
                    plane: bottom_plane,
                    up: false,
                });
            }
        }
    }
    Some(DraftMesh {
        positions,
        normals,
        edges: edges.into_iter().collect(),
        cap_diagonals,
        wall_only,
    })
}

fn solid_prism(
    ring: &[Vec2],
    z_top: f64,
    bottom: impl Fn(Vec2) -> f64,
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    let triangles = triangulate_simple_polygon(ring);
    if !triangles.is_empty() {
        let wall: Vec<_> = ccw_indices(ring).into_iter().map(|i| ring[i]).collect();
        return prism_mesh(ring, &[&wall], &triangles, z_top, bottom, pose);
    }
    let &first = ring.first()?;
    let mut low = first;
    let mut high = first;
    for &p in ring {
        if !p.is_finite() {
            return None;
        }
        low = Vec2 {
            x: low.x.min(p.x),
            y: low.y.min(p.y),
        };
        high = Vec2 {
            x: high.x.max(p.x),
            y: high.y.max(p.y),
        };
    }
    if low.x == high.x || low.y == high.y {
        return None;
    }
    let bounds = [
        low,
        Vec2 {
            x: high.x,
            y: low.y,
        },
        high,
        Vec2 {
            x: low.x,
            y: high.y,
        },
    ];
    prism_mesh(
        &bounds,
        &[&bounds],
        &[[0, 1, 2], [0, 2, 3]],
        z_top,
        bottom,
        pose,
    )
}

/// Flat-capped solid over a polygon in local body coordinates.
pub(crate) fn extruded_polygon_mesh(
    ring: &[Vec2],
    z_min: f64,
    z_max: f64,
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    solid_prism(ring, z_max, |_| z_min, pose)
}

/// Flat top over the bottom plane (origin, normal), evaluated before applying the pose.
pub(crate) fn sloped_prism_mesh(
    ring: &[Vec2],
    z_top: f64,
    (origin, normal): (Vec3, Vec3),
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    if normal.z == 0.0 || !normal.z.is_finite() {
        return None;
    }
    solid_prism(
        ring,
        z_top,
        |p| origin.z - ((p.x - origin.x) * normal.x + (p.y - origin.y) * normal.y) / normal.z,
        pose,
    )
}

/// Extrude a wall between two nested simple rings. Bridge the cavity into
/// the cap outline for ear clipping, keeping the bridge out of the walls.
pub(crate) fn hollow_rim_mesh(
    outer: &[Vec2],
    inner: &[Vec2],
    z_min: f64,
    z_max: f64,
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    if inner.is_empty() {
        return extruded_polygon_mesh(outer, z_min, z_max, pose);
    }
    let mut outer: Vec<_> = ccw_indices(outer).into_iter().map(|i| outer[i]).collect();
    let mut inner: Vec<_> = ccw_indices(inner)
        .into_iter()
        .rev()
        .map(|i| inner[i])
        .collect();
    let (hole_start, &hole) = inner
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.x.total_cmp(&b.x))?;
    inner.rotate_left(hole_start);
    let (edge_end, x) = outer
        .iter()
        .zip(outer.iter().cycle().skip(1))
        .enumerate()
        .filter_map(|(i, (a, b))| {
            if (a.y > hole.y) == (b.y > hole.y) {
                return None;
            }
            let x = if a.y == hole.y {
                a.x
            } else if b.y == hole.y {
                b.x
            } else {
                a.x + (b.x - a.x) * (hole.y - a.y) / (b.y - a.y)
            };
            (x > hole.x).then_some(((i + 1) % outer.len(), x))
        })
        .min_by(|(_, a), (_, b)| a.total_cmp(b))?;
    let bridge = Vec2 { x, y: hole.y };
    let edge_start = (edge_end + outer.len() - 1) % outer.len();
    let start = if bridge == outer[edge_start] {
        edge_start
    } else {
        if bridge != outer[edge_end] {
            outer.insert(edge_end, bridge);
        }
        edge_end
    };
    outer.rotate_left(start);
    let cap: Vec<_> = [bridge]
        .into_iter()
        .chain(inner.iter().copied())
        .chain([hole])
        .chain(outer.iter().copied())
        .collect();
    let triangles = triangulate_simple_polygon(&cap);
    prism_mesh(&cap, &[&outer, &inner], &triangles, z_max, |_| z_min, pose)
}

/// Package tessellated proxy geometry, rejecting empty or non-finite output.
fn proxy_entry(
    id: &str,
    positions: Vec<f32>,
    normals: Vec<f32>,
    lines: Option<Vec<f32>>,
) -> Option<SceneMeshEntry> {
    let valid = !positions.is_empty()
        && positions.len() == normals.len()
        && positions.len().is_multiple_of(9)
        && positions.iter().chain(&normals).all(|v| v.is_finite())
        && lines.as_ref().is_none_or(|lines| {
            lines.len().is_multiple_of(6) && lines.iter().all(|v| v.is_finite())
        });
    valid.then_some(SceneMeshEntry {
        id: id.to_owned(),
        name: None,
        color: None,
        explosion_group: None,
        positions: positions.into(),
        normals: normals.into(),
        colors: None,
        lines: lines.map(std::rc::Rc::from),
        edge_starts: None,
        edge_ends: None,
    })
}

/// Oriented box proxy (`length` along `tangent`, `width` along its CCW normal)
/// centred at `center` over `z` — the gasket-pad stand-in. Geometry is
/// authored in place at the gesture-start pose; frames pose it thereafter
/// with `rigid_2d_delta_matrix`. `None` for non-finite/degenerate input.
#[must_use]
pub(crate) fn oriented_box_proxy(
    id: &str,
    center: Vec2,
    tangent: Vec2,
    length: f64,
    width: f64,
    z: (f64, f64),
) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    let tangent_len = tangent.x.hypot(tangent.y);
    if !center.is_finite()
        || !tangent.is_finite()
        || !tangent_len.is_finite()
        || tangent_len <= f64::EPSILON
        || !length.is_finite()
        || length <= 0.0
        || !width.is_finite()
        || width <= 0.0
    {
        return None;
    }
    let (tx, ty) = (tangent.x / tangent_len, tangent.y / tangent_len);
    let (nx, ny) = (-ty, tx);
    let corner = |along: f64, across: f64, z: f32| {
        [
            (center.x + tx * along + nx * across) as f32,
            (center.y + ty * along + ny * across) as f32,
            z,
        ]
    };
    let (hl, hw) = (length / 2.0, width / 2.0);
    let c = [
        corner(-hl, -hw, z0),
        corner(hl, -hw, z0),
        corner(hl, hw, z0),
        corner(-hl, hw, z0),
        corner(-hl, -hw, z1),
        corner(hl, -hw, z1),
        corner(hl, hw, z1),
        corner(-hl, hw, z1),
    ];
    let (mut positions, mut normals) = (Vec::new(), Vec::new());
    push_triangle(&mut positions, &mut normals, c[0], c[2], c[1]);
    push_triangle(&mut positions, &mut normals, c[0], c[3], c[2]);
    push_triangle(&mut positions, &mut normals, c[4], c[5], c[6]);
    push_triangle(&mut positions, &mut normals, c[4], c[6], c[7]);
    push_quad(&mut positions, &mut normals, c[0], c[1], c[5], c[4]);
    push_quad(&mut positions, &mut normals, c[1], c[2], c[6], c[5]);
    push_quad(&mut positions, &mut normals, c[2], c[3], c[7], c[6]);
    push_quad(&mut positions, &mut normals, c[3], c[0], c[4], c[7]);
    proxy_entry(id, positions, normals, None)
}

/// Sides of the boss-cylinder proxy, matching the compiler's mount tessellation.
const BOSS_PROXY_SEGMENTS: usize = 32;

/// Boss-cylinder proxy (32-gon) centred at `center` over `z` — the mount /
/// tray-standoff stand-in. `hole_radius` adds screw-hole ring line loops on
/// both caps (visual only; the proxy cap stays solid). Authored in place at
/// the gesture-start pose; pose thereafter with `live_translation_matrix`.
#[must_use]
pub(crate) fn boss_cylinder_proxy(
    id: &str,
    center: Vec2,
    radius: f64,
    z: (f64, f64),
    hole_radius: Option<f64>,
) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    if !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    if let Some(hole) = hole_radius
        && (!hole.is_finite() || hole <= 0.0 || hole >= radius)
    {
        return None;
    }
    let ring = |r: f64, z: f32| {
        (0..BOSS_PROXY_SEGMENTS)
            .map(|i| {
                let angle = i as f64 * std::f64::consts::TAU / BOSS_PROXY_SEGMENTS as f64;
                [
                    (center.x + r * angle.cos()) as f32,
                    (center.y + r * angle.sin()) as f32,
                    z,
                ]
            })
            .collect::<Vec<_>>()
    };
    let (bottom, top) = (ring(radius, z0), ring(radius, z1));
    let (center_bottom, center_top) = (
        [center.x as f32, center.y as f32, z0],
        [center.x as f32, center.y as f32, z1],
    );
    let (mut positions, mut normals) = (Vec::new(), Vec::new());
    for i in 0..BOSS_PROXY_SEGMENTS {
        let j = (i + 1) % BOSS_PROXY_SEGMENTS;
        push_quad(
            &mut positions,
            &mut normals,
            bottom[i],
            bottom[j],
            top[j],
            top[i],
        );
        push_triangle(&mut positions, &mut normals, center_top, top[i], top[j]);
        push_triangle(
            &mut positions,
            &mut normals,
            center_bottom,
            bottom[j],
            bottom[i],
        );
    }
    let lines = hole_radius.map(|hole| {
        let mut lines = Vec::new();
        for cap in [ring(hole, z0), ring(hole, z1)] {
            for i in 0..BOSS_PROXY_SEGMENTS {
                let j = (i + 1) % BOSS_PROXY_SEGMENTS;
                lines.extend_from_slice(&cap[i]);
                lines.extend_from_slice(&cap[j]);
            }
        }
        lines
    });
    proxy_entry(id, positions, normals, lines)
}

/// Independent triangle-based feature-edge reference for parity tests: the
/// same degenerate skip, face normal, canonical key and boundary-or-crease
/// rule as production extraction, grouped by a `BTreeMap` instead of the
/// `Fx` hash map (order-free set comparison).
#[cfg(test)]
pub(crate) fn triangle_feature_edge_set(
    positions: &[f32],
) -> std::collections::BTreeSet<([i32; 3], [i32; 3])> {
    struct Entry {
        normal: [f32; 3],
        count: usize,
        crease: bool,
    }
    let mut edges: std::collections::BTreeMap<([i32; 3], [i32; 3]), Entry> =
        std::collections::BTreeMap::new();
    for flat in positions.as_chunks::<9>().0 {
        let p = [
            [flat[0], flat[1], flat[2]],
            [flat[3], flat[4], flat[5]],
            [flat[6], flat[7], flat[8]],
        ];
        let a = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let b = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let len_sq = cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2];
        if len_sq < 1e-12 {
            continue;
        }
        let inv_len = len_sq.sqrt().recip();
        let normal = [cross[0] * inv_len, cross[1] * inv_len, cross[2] * inv_len];
        for i in 0..3 {
            let (ea, eb) = (p[i], p[(i + 1) % 3]);
            let (ka, kb) = (quantize_draft_point(ea), quantize_draft_point(eb));
            let key = if ka <= kb { (ka, kb) } else { (kb, ka) };
            match edges.entry(key) {
                std::collections::btree_map::Entry::Occupied(mut slot) => {
                    let entry = slot.get_mut();
                    let first = entry.normal;
                    let dot = first[0] * normal[0] + first[1] * normal[1] + first[2] * normal[2];
                    entry.crease |= dot < 0.866;
                    entry.count += 1;
                }
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(Entry {
                        normal,
                        count: 1,
                        crease: false,
                    });
                }
            }
        }
    }
    edges
        .into_iter()
        .filter(|(_, entry)| entry.crease || entry.count == 1)
        .map(|(key, _)| key)
        .collect()
}

/// Quantized undirected set of analytic split edge halves.
#[cfg(test)]
pub(crate) fn analytic_edge_set(
    starts: &[f32],
    ends: &[f32],
) -> std::collections::BTreeSet<([i32; 3], [i32; 3])> {
    assert_eq!(starts.len(), ends.len());
    assert!(starts.len().is_multiple_of(3));
    starts
        .as_chunks::<3>()
        .0
        .iter()
        .zip(ends.as_chunks::<3>().0.iter())
        .map(|(a, b)| {
            let (ka, kb) = (quantize_draft_point(*a), quantize_draft_point(*b));
            assert_ne!(ka, kb, "analytic edges never collapse a key");
            if ka <= kb { (ka, kb) } else { (kb, ka) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(coords: &[[f64; 2]]) -> Vec<Vec2> {
        coords.iter().map(|&[x, y]| Vec2 { x, y }).collect()
    }

    /// Merged analytic edges must equal triangle extraction exactly
    /// (quantized undirected set), with matching alignment and finiteness.
    /// Single prisms merge exactly like production bodies, so wall-only
    /// sub-segments and cap diagonals take the same path.
    fn assert_edges_match(mesh: DraftMesh) {
        let (positions, _, edge_starts, edge_ends) = merge_draft_meshes(vec![mesh]);
        assert_eq!(edge_starts.len(), edge_ends.len());
        assert!(edge_starts.len().is_multiple_of(3));
        assert!(edge_starts.iter().chain(&edge_ends).all(|v| v.is_finite()));
        assert_eq!(
            analytic_edge_set(&edge_starts, &edge_ends),
            triangle_feature_edge_set(&positions),
        );
    }

    /// Poses under test: identity, translation, and a rotated frame.
    fn test_poses() -> Vec<Option<Pose3>> {
        let (sin, cos) = 30f64.to_radians().sin_cos();
        vec![
            None,
            Some(Pose3::translation(2., -3., 5.)),
            Some(Pose3 {
                origin: Vec3 {
                    x: 10.,
                    y: -5.,
                    z: 3.,
                },
                x_axis: Vec3 {
                    x: cos,
                    y: sin,
                    z: 0.,
                },
                y_axis: Vec3 {
                    x: -sin,
                    y: cos,
                    z: 0.,
                },
                z_axis: Vec3 {
                    x: 0.,
                    y: 0.,
                    z: 1.,
                },
            }),
        ]
    }

    #[test]
    fn triangulates_simple_rings_in_either_winding() {
        let square = [[0., 0.], [4., 0.], [4., 4.], [0., 4.]];
        let l = [[0., 0.], [4., 0.], [4., 1.], [1., 1.], [1., 4.], [0., 4.]];
        let thumb = [[0., 1.], [2., 1.], [2., 0.], [4., 0.], [4., 4.], [0., 4.]];
        let c = [
            [0., 0.],
            [4., 0.],
            [4., 1.],
            [1., 1.],
            [1., 3.],
            [4., 3.],
            [4., 4.],
            [0., 4.],
        ];
        let star = [
            [0., -4.],
            [1., -1.],
            [4., 0.],
            [1., 1.],
            [0., 4.],
            [-1., 1.],
            [-4., 0.],
            [-1., -1.],
        ];
        let collinear = [
            [0., 0.],
            [1e-9, 0.],
            [2., 0.],
            [4., 0.],
            [4., 4.],
            [0., 4.],
            [0., 0.],
        ];
        let line = [[0., 0.], [1., 1.], [2., 2.]];
        for (coords, expected_area) in [
            (square.as_slice(), 16.),
            (l.as_slice(), 7.),
            (c.as_slice(), 10.),
            (star.as_slice(), 16.),
            (thumb.as_slice(), 14.),
            (collinear.as_slice(), 16.),
            (line.as_slice(), 0.),
        ] {
            let mut ring = points(coords);
            for _ in 0..2 {
                let triangles = triangulate_simple_polygon(&ring);
                let area = triangles
                    .iter()
                    .map(|triangle| {
                        let [a, b, c] = triangle.map(|i| ring[i]);
                        let center = Vec2 {
                            x: (a.x + b.x + c.x) / 3.,
                            y: (a.y + b.y + c.y) / 3.,
                        };
                        assert!(boardstudio_model::model::polygon_contains(&ring, center));
                        let area = turn(a, b, c) / 2.;
                        assert!(area > 0.);
                        area
                    })
                    .sum::<f64>();
                assert_eq!(area, expected_area);
                ring.reverse();
            }
        }
        let bow_tie = points(&[[0., 0.], [4., 4.], [4., 0.], [0., 4.]]);
        assert!(triangulate_simple_polygon(&bow_tie).is_empty());
        let mesh = extruded_polygon_mesh(&bow_tie, 0., 1., None).unwrap();
        assert_eq!(
            mesh.positions.len(),
            12 * 9,
            "degenerate stock uses its XY bounds"
        );
        assert!(extruded_polygon_mesh(&points(&[[0., 0.], [2., 0.]]), 0., 1., None).is_none());
    }

    #[test]
    fn triangulates_a_dense_rounded_concave_ring_with_its_original_area() {
        let ring: Vec<_> = (0..512)
            .map(|i| {
                let angle = std::f64::consts::TAU * f64::from(i) / 512.;
                let (sin, cos) = angle.sin_cos();
                let radius = 30. + 5. * (6. * angle).cos();
                Vec2 {
                    x: radius * cos,
                    y: radius * sin,
                }
            })
            .collect();
        let triangles = triangulate_simple_polygon(&ring);
        assert_eq!(triangles.len(), ring.len() - 2);
        let area = triangles
            .into_iter()
            .map(|indices| {
                let [a, b, c] = indices.map(|i| ring[i]);
                let area = turn(a, b, c) / 2.;
                assert!(area > 0.);
                area
            })
            .sum::<f64>();
        let expected = boardstudio_model::model::polygon_signed_area(&ring);
        assert!((area - expected).abs() < expected * 1e-12);
    }

    #[test]
    fn wedge_faces_match_the_typing_plane_and_point_outward() {
        let mut ring = points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]);
        let origin = Vec3 {
            x: 0.,
            y: 0.,
            z: 2.,
        };
        for (degrees, pose) in [
            (0_f64, None),
            (7., Some(Pose3::translation(2., 3., 5.))),
            (15., None),
        ] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let normal = Vec3 {
                x: 0.,
                y: -sin,
                z: -cos,
            };
            let mesh = sloped_prism_mesh(&ring, 5., (origin, normal), pose).unwrap();
            assert_eq!(mesh.positions.len(), 12 * 9);
            let shift = pose.unwrap_or_default().origin;
            for (point, faced) in mesh
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .zip(mesh.normals.as_chunks::<3>().0)
            {
                let [x, y, z] = [
                    f64::from(point[0]) - shift.x,
                    f64::from(point[1]) - shift.y,
                    f64::from(point[2]) - shift.z,
                ];
                assert!(point.iter().chain(faced).all(|v| v.is_finite()));
                assert!((faced.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-6);
                if faced[2] < 0. {
                    assert!((z - (2. - y * degrees.to_radians().tan())).abs() < 1e-6);
                    assert!((f64::from(faced[1]) + sin).abs() < 1e-6);
                    assert!((f64::from(faced[2]) + cos).abs() < 1e-6);
                } else if faced[2] > 0. {
                    assert_eq!(z, 5.);
                } else {
                    assert!(f64::from(faced[0]) * (x - 2.) + f64::from(faced[1]) * (y - 2.) > 0.);
                }
            }
            ring.reverse();
        }
        assert!(
            sloped_prism_mesh(
                &ring,
                5.,
                (
                    origin,
                    Vec3 {
                        x: 1.,
                        y: 0.,
                        z: 0.
                    }
                ),
                None
            )
            .is_none()
        );
    }

    #[test]
    fn rim_caps_leave_the_cavity_open_and_wall_normals_face_it() {
        let outer = points(&[[0., 0.], [5., 0.], [5., 5.], [0., 5.]]);
        let inner = points(&[[1., 1.], [4., 1.], [2., 4.]]);
        let mesh = hollow_rim_mesh(&outer, &inner, 0., 2., None).unwrap();
        let mut top_area = 0.;
        let mut cavity_faces = 0;
        for (triangle, normals) in mesh
            .positions
            .as_chunks::<9>()
            .0
            .iter()
            .zip(mesh.normals.as_chunks::<9>().0)
        {
            if normals[2] > 0. {
                let [a, b, c] = [0, 3, 6].map(|i| Vec2 {
                    x: f64::from(triangle[i]),
                    y: f64::from(triangle[i + 1]),
                });
                top_area += turn(a, b, c) / 2.;
                let center = Vec2 {
                    x: (a.x + b.x + c.x) / 3.,
                    y: (a.y + b.y + c.y) / 3.,
                };
                assert!(!boardstudio_model::model::polygon_contains(&inner, center));
            } else if normals[2] == 0.
                && triangle.as_chunks::<3>().0.iter().all(|p| {
                    inner.contains(&Vec2 {
                        x: f64::from(p[0]),
                        y: f64::from(p[1]),
                    })
                })
            {
                cavity_faces += 1;
                assert!(normals[0] * (2. - triangle[0]) + normals[1] * (2. - triangle[1]) > 0.);
            }
        }
        assert_eq!(top_area, 20.5);
        assert_eq!(cavity_faces, 6);
    }

    fn proxy_bounds(entry: &SceneMeshEntry) -> ([f32; 3], [f32; 3]) {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for point in entry.positions.as_chunks::<3>().0 {
            for axis in 0..3 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
        }
        (low, high)
    }

    fn assert_proxy_well_formed(entry: &SceneMeshEntry, triangles: usize) {
        assert_eq!(entry.positions.len(), triangles * 9);
        assert_eq!(entry.positions.len(), entry.normals.len());
        assert!(
            entry
                .positions
                .iter()
                .chain(entry.normals.iter())
                .all(|v: &f32| v.is_finite())
        );
        for normal in entry.normals.as_chunks::<3>().0 {
            let length =
                (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
            assert!((length - 1.0).abs() < 1e-5, "unit normal: {normal:?}");
        }
    }

    #[test]
    fn oriented_box_proxy_spans_its_footprint_and_z_band() {
        let entry = oriented_box_proxy(
            "live-proxy:gasket:g1",
            Vec2 { x: 10., y: 20. },
            Vec2 { x: 1., y: 0. },
            6.,
            4.,
            (1., 3.),
        )
        .unwrap();
        assert_eq!(entry.id, "live-proxy:gasket:g1");
        assert_proxy_well_formed(&entry, 12);
        let (low, high) = proxy_bounds(&entry);
        assert_eq!(low, [7., 18., 1.]);
        assert_eq!(high, [13., 22., 3.]);

        let diagonal = oriented_box_proxy(
            "p",
            Vec2 { x: 0., y: 0. },
            Vec2 { x: 1., y: 1. },
            6.,
            2.,
            (0., 1.),
        )
        .unwrap();
        let farthest = diagonal
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| (p[0] * p[0] + p[1] * p[1]).sqrt())
            .fold(0.0_f32, f32::max);
        assert!((farthest - 10.0_f32.sqrt()).abs() < 1e-5);

        let center = Vec2 { x: 0., y: 0. };
        let east = Vec2 { x: 1., y: 0. };
        for (tangent, length, width, z) in [
            (Vec2 { x: 0., y: 0. }, 6., 4., (0., 1.)),
            (east, 0., 4., (0., 1.)),
            (east, 6., f64::NAN, (0., 1.)),
            (east, 6., 4., (2., 2.)),
            (east, 6., 4., (0., f64::INFINITY)),
        ] {
            assert!(oriented_box_proxy("p", center, tangent, length, width, z).is_none());
        }
    }

    #[test]
    fn boss_cylinder_proxy_is_a_32_gon_with_hole_rings() {
        let entry = boss_cylinder_proxy(
            "live-proxy:mount:m1",
            Vec2 { x: 0., y: 0. },
            2.5,
            (0., 4.),
            Some(1.),
        )
        .unwrap();
        assert_proxy_well_formed(&entry, 128);
        let (low, high) = proxy_bounds(&entry);
        assert_eq!(low, [-2.5, -2.5, 0.]);
        assert_eq!(high, [2.5, 2.5, 4.]);
        let lines = entry.lines.as_deref().unwrap();
        assert_eq!(lines.len(), 2 * BOSS_PROXY_SEGMENTS * 6);
        for point in lines.as_chunks::<3>().0 {
            let radius = (point[0] * point[0] + point[1] * point[1]).sqrt();
            assert!((radius - 1.0).abs() < 1e-5, "hole ring radius: {point:?}");
            assert!(point[2] == 0. || point[2] == 4.);
        }

        let solid = boss_cylinder_proxy("p", Vec2 { x: 5., y: -2. }, 1.5, (-1., 1.), None).unwrap();
        assert!(solid.lines.is_none());
        let (low, high) = proxy_bounds(&solid);
        assert_eq!((low[2], high[2]), (-1., 1.));

        let center = Vec2 { x: 0., y: 0. };
        for (radius, hole) in [(0., None), (2., Some(2.)), (2., Some(3.)), (2., Some(0.))] {
            assert!(boss_cylinder_proxy("p", center, radius, (0., 1.), hole).is_none());
        }
    }

    #[test]
    fn strict_inset_accepts_valid_hole_and_rejects_crossings_and_outside() {
        let p = |x, y| Vec2 { x, y };
        let outer = vec![p(0., 0.), p(10., 0.), p(10., 10.), p(0., 10.)];
        assert!(is_strict_inset(
            &outer,
            &[p(2., 2.), p(8., 2.), p(8., 8.), p(2., 8.)]
        ));
        assert!(!is_strict_inset(
            &outer,
            &[p(0., 2.), p(8., 2.), p(8., 8.), p(2., 8.)]
        ));
        assert!(!is_strict_inset(
            &outer,
            &[p(2., 2.), p(12., 2.), p(12., 8.), p(2., 8.)]
        ));
        assert!(!is_strict_inset(
            &outer,
            &[p(12., 2.), p(18., 2.), p(18., 8.), p(12., 8.)]
        ));
        // Bow-tie self-intersection inside the outer ring must be rejected.
        assert!(!is_strict_inset(
            &outer,
            &[p(2., 2.), p(8., 8.), p(8., 2.), p(2., 8.)]
        ));
        // Self-touching collapsed neck inside outer ring must be rejected.
        assert!(!is_strict_inset(
            &outer,
            &[
                p(1., 1.),
                p(9., 1.),
                p(9., 9.),
                p(5., 9.),
                p(5., 5.),
                p(9., 5.),
                p(1., 5.),
            ]
        ));
    }

    #[test]
    fn analytic_edges_match_extraction_for_extruded_prisms() {
        let rings = [
            // Rectangle, L, concave C, triangle, and a rectangle with a
            // collinear midpoint (long triangulation edge over wall halves).
            vec![[0., 0.], [4., 0.], [4., 4.], [0., 4.]],
            vec![[0., 0.], [4., 0.], [4., 1.], [1., 1.], [1., 4.], [0., 4.]],
            vec![
                [0., 0.],
                [4., 0.],
                [4., 1.],
                [1., 1.],
                [1., 3.],
                [4., 3.],
                [4., 4.],
                [0., 4.],
            ],
            vec![[0., 0.], [5., 0.], [2., 4.]],
            vec![[0., 0.], [2., 0.], [4., 0.], [4., 4.], [0., 4.]],
        ];
        for coords in rings {
            let mut ring = points(&coords);
            for _ in 0..2 {
                for pose in test_poses() {
                    let mesh = extruded_polygon_mesh(&ring, 0., 2., pose).unwrap();
                    assert_edges_match(mesh);
                }
                ring.reverse();
            }
        }
        // Rectangle: 4 top + 4 bottom + 4 verticals, no cap diagonals.
        let (_, _, starts, _) = merge_draft_meshes(vec![
            extruded_polygon_mesh(
                &points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]),
                0.,
                2.,
                None,
            )
            .unwrap(),
        ]);
        assert_eq!(starts.len(), 12 * 3);
        // L footprint: 6 + 6 + 6, including the concave vertical crease.
        let (_, _, starts, _) = merge_draft_meshes(vec![
            extruded_polygon_mesh(
                &points(&[[0., 0.], [4., 0.], [4., 1.], [1., 1.], [1., 4.], [0., 4.]]),
                0.,
                2.,
                None,
            )
            .unwrap(),
        ]);
        assert_eq!(starts.len(), 18 * 3);
    }

    #[test]
    fn analytic_edges_match_extraction_for_hollow_rims() {
        let outer = points(&[[0., 0.], [6., 0.], [6., 6.], [0., 6.]]);
        let inners = [
            points(&[[2., 2.], [4., 2.], [3., 4.]]),
            points(&[[1., 1.], [5., 1.], [5., 5.], [1., 5.]]),
            points(&[[1., 2.], [3., 1.], [5., 2.], [4., 5.], [2., 5.]]),
        ];
        for inner in &inners {
            for pose in test_poses() {
                let mesh = hollow_rim_mesh(&outer, inner, 0., 2., pose).unwrap();
                assert_edges_match(mesh);
            }
        }
        // Rect ring: 14 outer (the bridge splits one wall edge and the
        // dropped collinear hole leaves a long triangulation edge plus the
        // slit) + 12 inner + 2 slit/long top/bottom pairs = 30.
        let (_, _, starts, _) = merge_draft_meshes(vec![
            hollow_rim_mesh(
                &outer,
                &points(&[[1., 1.], [5., 1.], [5., 5.], [1., 5.]]),
                0.,
                2.,
                None,
            )
            .unwrap(),
        ]);
        assert_eq!(starts.len(), 30 * 3);
        // With a triangular cavity whose hole vertex is not collinear with
        // the bridge, the bridge stays interior to two coplanar cap
        // triangles: the rim carries no edge across the annulus.
        let (_, _, starts, ends) = merge_draft_meshes(vec![
            hollow_rim_mesh(
                &outer,
                &points(&[[2., 2.], [4., 3.], [3., 5.]]),
                0.,
                2.,
                None,
            )
            .unwrap(),
        ]);
        for (a, b) in starts
            .as_chunks::<3>()
            .0
            .iter()
            .zip(ends.as_chunks::<3>().0.iter())
        {
            let outer_vertex = |p: &[f32; 3]| {
                (p[0] == 0. || p[0] == 6. || p[1] == 0. || p[1] == 6.) && (p[2] == 0. || p[2] == 2.)
            };
            let inner_vertex = |p: &[f32; 3]| {
                [[2., 2.], [4., 3.], [3., 5.]].contains(&[p[0], p[1]]) && (p[2] == 0. || p[2] == 2.)
            };
            assert!(
                (outer_vertex(a) && outer_vertex(b)) || (inner_vertex(a) && inner_vertex(b)),
                "no bridge edge across the annulus: {a:?}-{b:?}"
            );
        }
    }

    #[test]
    fn analytic_edges_match_extraction_for_sloped_prisms() {
        let mut ring = points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]);
        let l_ring = points(&[[0., 0.], [4., 0.], [4., 1.], [1., 1.], [1., 4.], [0., 4.]]);
        let origin = Vec3 {
            x: 0.,
            y: 0.,
            z: 2.,
        };
        for _ in 0..2 {
            for degrees in [0f64, 7., 15.] {
                let (sin, cos) = degrees.to_radians().sin_cos();
                let normal = Vec3 {
                    x: 0.,
                    y: -sin,
                    z: -cos,
                };
                for pose in test_poses() {
                    assert_edges_match(
                        sloped_prism_mesh(&ring, 5., (origin, normal), pose).unwrap(),
                    );
                    assert_edges_match(
                        sloped_prism_mesh(&l_ring, 5., (origin, normal), pose).unwrap(),
                    );
                }
            }
            ring.reverse();
        }
        // Wedge contact: the bottom plane meets the top along the y=0 wall
        // segment (both ends at z=5)...
        let contact = sloped_prism_mesh(
            &points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]),
            5.,
            (
                Vec3 {
                    x: 0.,
                    y: 0.,
                    z: 5.,
                },
                Vec3 {
                    x: 0.,
                    y: 0.5,
                    z: 1.,
                },
            ),
            None,
        )
        .unwrap();
        assert_edges_match(contact);
        // ...and at the single corner (0, 0) for a doubly-sloped plane.
        let corner = sloped_prism_mesh(
            &points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]),
            5.,
            (
                Vec3 {
                    x: 0.,
                    y: 0.,
                    z: 5.,
                },
                Vec3 {
                    x: 0.25,
                    y: 0.25,
                    z: 1.,
                },
            ),
            None,
        )
        .unwrap();
        assert_edges_match(corner);
        for pose in test_poses() {
            assert_edges_match(
                sloped_prism_mesh(
                    &points(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]),
                    5.,
                    (
                        Vec3 {
                            x: 0.,
                            y: 0.,
                            z: 5.,
                        },
                        Vec3 {
                            x: 0.,
                            y: 0.5,
                            z: 1.,
                        },
                    ),
                    pose,
                )
                .unwrap(),
            );
        }
    }

    #[test]
    fn analytic_edges_preserve_boundary_vertical_next_to_subthreshold_wall_span() {
        // The first span `(0.0000499, 0) -> (0.0000501, 0)` on a 1 mm prism has
        // `len_sq < 1e-12`, so triangle extraction skips its wall triangles and
        // retains the surviving neighbor's vertical at `(0.0000501, 0)` as a
        // `count == 1` boundary edge.
        let ring = points(&[
            [0.0000499, 0.0],
            [0.0000501, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
        ]);
        let mesh = extruded_polygon_mesh(&ring, 0.0, 1.0, None).unwrap();
        assert_edges_match(mesh);
    }
}
