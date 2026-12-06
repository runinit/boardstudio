//! Quantized analytic feature edges: deterministic `Fx` edge sets, per-prism
//! wall/cap edge derivation and the cross-prism body merge.
use super::DraftMesh;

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

/// Posed `(bottom, top)` vertex pair for one ring position.
pub(super) type VertexPair = ([f32; 3], [f32; 3]);

/// Surviving cap-triangulation edge counts of one prism, from which its
/// analytic feature edges, interior cap diagonals and wall-only sub-segments
/// are derived.
pub(super) struct CapOutline {
    top_counts: CapEdgeCounts,
    /// `None` when the bottom cap is flat and unposed: it then shares the top
    /// cap's surviving triangles and counts.
    bottom_counts: Option<CapEdgeCounts>,
    z_top: f64,
    top_z_key: i32,
    bottom_z: Option<f64>,
    bottom_flat: bool,
}

impl CapOutline {
    pub(super) fn new(
        caps: &[VertexPair],
        triangles: &[[usize; 3]],
        z_top: f64,
        bottom_z: Option<f64>,
        bottom_flat: bool,
        unposed: bool,
    ) -> Self {
        let cap_top_keys: Vec<[i32; 3]> = caps
            .iter()
            .map(|(_, hi)| quantize_draft_point(*hi))
            .collect();
        let top_counts = count_cap_edges(caps, &cap_top_keys, triangles, true);
        // When the bottom cap is flat and unposed, every vertex has the exact same
        // `(x, y)` as the top cap (only `z` differs), so top and bottom caps have
        // identical surviving triangles and counts — skip building a second map.
        let shared_flat_bottom = bottom_flat && unposed;
        let bottom_counts = if shared_flat_bottom {
            None
        } else {
            let cap_bot_keys: Vec<[i32; 3]> = caps
                .iter()
                .map(|(lo, _)| quantize_draft_point(*lo))
                .collect();
            Some(count_cap_edges(caps, &cap_bot_keys, triangles, false))
        };
        Self {
            top_counts,
            bottom_counts,
            z_top,
            top_z_key: quantize_coord(z_top as f32),
            bottom_z,
            bottom_flat,
        }
    }

    fn is_top_outline(&self, ka: [i32; 3], kb: [i32; 3]) -> bool {
        matches!(
            self.top_counts.get(&(ka.min(kb), ka.max(kb))),
            Some((1, _, _))
        )
    }

    fn is_bottom_outline(&self, ka: [i32; 3], kb: [i32; 3]) -> bool {
        match &self.bottom_counts {
            Some(counts) => matches!(counts.get(&(ka.min(kb), ka.max(kb))), Some((1, _, _))),
            None => self.is_top_outline(
                [ka[0], ka[1], self.top_z_key],
                [kb[0], kb[1], self.top_z_key],
            ),
        }
    }

    /// Package the prism soup with its analytic edges.
    pub(super) fn into_mesh(
        self,
        walls: &[Vec<VertexPair>],
        positions: Vec<f32>,
        normals: Vec<f32>,
    ) -> DraftMesh {
        let wall_vertex_count: usize = walls.iter().map(Vec::len).sum();
        let mut edges: DraftEdgeSet =
            DraftEdgeSet::with_capacity_and_hasher(wall_vertex_count * 3, FxBuildHasher);
        let mut wall_only = Vec::new();
        for pairs in walls {
            self.wall_edges(pairs, &mut edges, &mut wall_only);
        }
        let cap_diagonals = self.cap_edges(&mut edges);
        DraftMesh {
            positions,
            normals,
            edges: edges.into_iter().collect(),
            cap_diagonals,
            wall_only,
        }
    }

    /// Top/bottom outline edges and surviving verticals of one wall ring.
    fn wall_edges(
        &self,
        pairs: &[VertexPair],
        edges: &mut DraftEdgeSet,
        wall_only: &mut Vec<VertexPair>,
    ) {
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
                if self.is_top_outline(prev_k.1, next_k.1) {
                    edges
                        .entry((prev_k.1.min(next_k.1), prev_k.1.max(next_k.1)))
                        .or_insert((prev.1, next.1));
                } else {
                    wall_only.push((prev.1, next.1));
                }
            }
            if n1.is_some() && prev_k.0 != next_k.0 {
                if self.is_bottom_outline(prev_k.0, next_k.0) {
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

    /// Cap outline edges (and their mirrored flat-bottom twins), returning the
    /// interior cap diagonals for the cross-prism merge.
    fn cap_edges(&self, edges: &mut DraftEdgeSet) -> Vec<CapDiagonal> {
        let shared_flat_bottom = self.bottom_counts.is_none();
        let bottom_z_f32 = self.bottom_z.unwrap_or(self.z_top) as f32;
        // Triangulation outline edges (count 1) are feature edges on each cap:
        // with an adjacent wall they crease against it; long edges spanning
        // cleaned collinear middles or dropped tiny walls are cap-only boundaries.
        let mut cap_diagonals = Vec::new();
        let bot_z_key = quantize_coord(bottom_z_f32);
        let bottom_plane = self.bottom_z.unwrap_or(self.z_top).to_bits();
        for (&key, &(count, a, b)) in &self.top_counts {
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
                    plane: self.z_top.to_bits(),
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
        if let Some(bottom_counts) = &self.bottom_counts {
            for (&key, &(count, a, b)) in bottom_counts {
                if count == 1 {
                    edges.entry(key).or_insert((a, b));
                } else if count == 2 && self.bottom_flat {
                    cap_diagonals.push(CapDiagonal {
                        a,
                        b,
                        plane: bottom_plane,
                        up: false,
                    });
                }
            }
        }
        cap_diagonals
    }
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
