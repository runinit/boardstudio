//! Live-preview pose deltas over the accepted canonical 3D scene.
//!
//! While a drag is in flight, [`build_live_preview_buffers`] poses the retained
//! canonical scene with per-object rigid overrides instead of re-projecting it,
//! as long as [`is_pose_only_board_compatible`] still holds.

use super::geometry::{
    PROCEDURAL_KEYCAP_PREFIX, PROCEDURAL_LEGEND_PREFIX, enabled_board_reference,
    legacy_key_bindings, procedural_legend,
};
use boardstudio_model::model::{
    BoardReference, Contour, Part, PartKind, PcbModel, Pose2, Pose3, ProjectDoc, ResolvedModule,
    SceneDelta, Transform, Vec2, Vec3, polygon_contains,
};
use boardstudio_web_host::renderer_host::{
    LivePreviewBuffers, OutlineContour, SceneMeshEntry, TransientBoardOutline,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    rc::Rc,
};

/// Poses closer than this (mm, degrees) count as unmoved, so a part dragged back
/// to its accepted seat gets no override and the renderer returns it to identity.
const LIVE_POSE_EPSILON: f64 = 1e-6;

/// Column-major rigid motion carrying geometry seated at `from` to `to`: a
/// rotation about Z by `to.rotation - from.rotation` plus an XY translation, in
/// board-local millimetres. Geometry already placed through the board
/// `reference` (board-local -> world) gets the conjugated motion `W·Δ·W⁻¹`; the
/// reference's elevation cancels because the motion has no Z component.
#[must_use]
pub fn rigid_2d_delta_matrix(
    from: Pose2,
    to: Pose2,
    reference: Option<&BoardReference>,
) -> [f32; 16] {
    let (sin, cos) = (to.rotation - from.rotation).to_radians().sin_cos();
    let rotate = |x: f64, y: f64, sin: f64, cos: f64| (cos * x - sin * y, sin * x + cos * y);
    let (fx, fy) = rotate(from.at.x, from.at.y, sin, cos);
    let (mut tx, mut ty) = (to.at.x - fx, to.at.y - fy);
    if let Some(reference) = reference {
        // W·Δ·W⁻¹ translation: r + R_ref·t − R_Δ·r.
        let (ref_sin, ref_cos) = reference.pose.rotation.to_radians().sin_cos();
        let (rx, ry) = (reference.pose.at.x, reference.pose.at.y);
        let (wx, wy) = rotate(tx, ty, ref_sin, ref_cos);
        let (dx, dy) = rotate(rx, ry, sin, cos);
        (tx, ty) = (rx + wx - dx, ry + wy - dy);
    }
    let (sin, cos) = (sin as f32, cos as f32);
    [
        cos, sin, 0.0, 0.0, -sin, cos, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx as f32, ty as f32, 0.0, 1.0,
    ]
}

/// Column-major pure XY translation from `from` to `to`, for proxies and
/// parts that slide without rotating (mounts, standoffs). Non-finite inputs
/// yield a non-finite matrix, which the renderer rejects atomically.
#[must_use]
pub fn live_translation_matrix(from: Vec2, to: Vec2) -> [f32; 16] {
    [
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        (to.x - from.x) as f32,
        (to.y - from.y) as f32,
        0.0,
        1.0,
    ]
}

/// Append one posed id to a live frame, keeping `ids` and `matrices` in sync.
pub fn push_live_pose(buffers: &mut LivePreviewBuffers, id: &str, matrix: [f32; 16]) {
    buffers.ids.push(id.to_owned());
    buffers.matrices.extend_from_slice(&matrix);
}

fn finite_point(point: Vec2) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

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
    if ring.len() < 3 || !ring.iter().copied().all(finite_point) {
        return Vec::new();
    }
    let mut indices = Vec::with_capacity(ring.len());
    for i in 0..ring.len() {
        if ring[i] != ring[(i + 1) % ring.len()] {
            indices.push(i);
        }
    }
    let area: f64 = ring[1..]
        .windows(2)
        .map(|edge| turn(ring[0], edge[0], edge[1]))
        .sum();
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
        if !finite_point(point) {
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
    let area: f64 = clean[1..]
        .windows(2)
        .map(|edge| turn(clean[0], edge[0], edge[1]))
        .sum();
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
pub fn is_strict_inset(outer: &[Vec2], inset: &[Vec2]) -> bool {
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
pub fn triangulate_simple_polygon(ring: &[Vec2]) -> Vec<[usize; 3]> {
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

type DraftMesh = (Vec<f32>, Vec<f32>);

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
    let faces = 2 * (triangles.len() + wall_rings.iter().map(|ring| ring.len()).sum::<usize>());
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
    for ring in wall_rings {
        let mut prev = vertex_pair(ring.last()?)?;
        for point in *ring {
            let next = vertex_pair(point)?;
            push_quad(&mut positions, &mut normals, prev.0, next.0, next.1, prev.1);
            prev = next;
        }
    }
    (!positions.is_empty()).then_some((positions, normals))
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
        if !finite_point(p) {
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
pub fn extruded_polygon_mesh(
    ring: &[Vec2],
    z_min: f64,
    z_max: f64,
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    solid_prism(ring, z_max, |_| z_min, pose)
}

/// Flat top over the bottom plane (origin, normal), evaluated before applying the pose.
pub fn sloped_prism_mesh(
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
pub fn hollow_rim_mesh(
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
    })
}

/// Oriented box proxy (`length` along `tangent`, `width` along its CCW normal)
/// centred at `center` over `z` — the gasket-pad stand-in. Geometry is
/// authored in place at the gesture-start pose; frames pose it thereafter
/// with [`rigid_2d_delta_matrix`]. `None` for non-finite/degenerate input.
#[must_use]
pub fn oriented_box_proxy(
    id: &str,
    center: Vec2,
    tangent: Vec2,
    length: f64,
    width: f64,
    z: (f64, f64),
) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    let tangent_len = tangent.x.hypot(tangent.y);
    if !finite_point(center)
        || !finite_point(tangent)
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
pub const BOSS_PROXY_SEGMENTS: usize = 32;

/// Boss-cylinder proxy (32-gon) centred at `center` over `z` — the mount /
/// tray-standoff stand-in. `hole_radius` adds screw-hole ring line loops on
/// both caps (visual only; the proxy cap stays solid). Authored in place at
/// the gesture-start pose; pose thereafter with [`live_translation_matrix`].
#[must_use]
pub fn boss_cylinder_proxy(
    id: &str,
    center: Vec2,
    radius: f64,
    z: (f64, f64),
    hole_radius: Option<f64>,
) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    if !finite_point(center) || !radius.is_finite() || radius <= 0.0 {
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

/// The accepted canonical Layout scene a live frame is posed against.
pub(super) struct LiveBaseline<'a> {
    /// Resolved document the canonical scene was projected from.
    pub document: &'a ProjectDoc,
    pub transforms: &'a [Transform],
    pub module_scenes: &'a [ResolvedModule],
    pub contours: &'a [Contour],
    pub models: &'a [PcbModel],
    pub model_parts: &'a BTreeMap<String, String>,
    /// Parts drawn by a delivered model (no placeholder housing).
    pub delivered_parts: BTreeSet<&'a str>,
    pub board_reference: Option<&'a BoardReference>,
    /// Rendered CAD keycap and legend body ids (`keycap:<part>`, `keycap-legend:<part>`).
    pub keycap_body_ids: BTreeSet<&'a str>,
}

/// How a live frame reaches the renderer's accepted canonical scene.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum LivePreviewResolution {
    /// The frame matches the accepted scene.
    NoChange,
    /// Rigid poses (and maybe a board outline) over the accepted scene.
    Overrides(Rc<LivePreviewBuffers>),
    /// Not a pose-only change of the accepted scene (parts added/removed, a
    /// module moved): re-project the procedural scene instead.
    FallbackToProcedural,
}

fn transform_poses(transforms: &[Transform]) -> BTreeMap<&str, Pose2> {
    transforms.iter().map(|t| (t.id.as_str(), t.pose)).collect()
}

/// Resolved modules hosted by `board_id`, in scene order.
fn board_module_scenes<'a>(
    modules: &'a [ResolvedModule],
    document: &'a ProjectDoc,
    board_id: &'a str,
) -> impl Iterator<Item = &'a ResolvedModule> {
    modules.iter().filter(move |resolved| {
        document
            .modules
            .iter()
            .any(|module| module.id == resolved.id && module.host_board_id == board_id)
    })
}

fn board_contours<'a>(scene: &'a SceneDelta, board_id: &str) -> Option<&'a [Contour]> {
    scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours.as_slice())
}

/// Per-object rigid overrides that move the accepted canonical scene to
/// `target_scene` (over `target_document`, resolved):
/// - placeholders (`part.id`), procedural keycaps, and their legends move about
///   their evaluated seat, through the board reference like their geometry;
/// - delivered models on authored boards (`part.id`) move about their canonical
///   `PcbModel` seat; on imported boards the asset's models stay put (they never
///   follow Layout parts), so a delivered part gets no override;
/// - CAD keycaps and legends move in board-local space, as they are drawn.
///
/// A changed board outline rides along, keeping the accepted drills only while no
/// part moved (pads move with parts; their batched copper refreshes on commit).
pub(super) fn build_live_preview_buffers(
    baseline: &LiveBaseline<'_>,
    target_document: &ProjectDoc,
    target_scene: &SceneDelta,
    board_id: &str,
) -> LivePreviewResolution {
    let base_poses = transform_poses(baseline.transforms);
    let target_poses = transform_poses(&target_scene.transforms);
    fn board_parts<'a>(document: &'a ProjectDoc, board_id: &str) -> Option<BTreeSet<&'a str>> {
        document
            .boards
            .iter()
            .find(|board| board.id == board_id)
            .map(|board| board.part_ids.iter().map(String::as_str).collect())
    }
    if !base_poses.keys().eq(target_poses.keys())
        || board_parts(baseline.document, board_id) != board_parts(target_document, board_id)
        || !board_module_scenes(baseline.module_scenes, baseline.document, board_id).eq(
            board_module_scenes(&target_scene.module_scenes, target_document, board_id),
        )
    {
        return LivePreviewResolution::FallbackToProcedural;
    }
    let base_parts: BTreeMap<_, _> = baseline
        .document
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part.pose))
        .collect();
    let mut model_seats = BTreeMap::new();
    if baseline.board_reference.is_none() {
        for model in baseline.models {
            if let Some(part_id) = baseline.model_parts.get(&model.id) {
                model_seats.entry(part_id.as_str()).or_insert(model.pose.at);
            }
        }
    }
    let switch_definitions: BTreeSet<_> = target_document
        .definitions
        .iter()
        .filter(|definition| definition.kind == PartKind::Switch)
        .map(|definition| definition.id.as_str())
        .collect();
    let mut moved = false;
    let mut ids = Vec::new();
    let mut matrices = Vec::new();
    let mut push = |id: String, matrix: [f32; 16]| {
        ids.push(id);
        matrices.extend_from_slice(&matrix);
    };
    for part in boardstudio_web_ui_model::tree::board_visible_parts(target_document, board_id) {
        let Some(from) = base_poses
            .get(part.id.as_str())
            .or_else(|| base_parts.get(part.id.as_str()))
            .copied()
        else {
            return LivePreviewResolution::FallbackToProcedural;
        };
        let to = target_poses
            .get(part.id.as_str())
            .copied()
            .unwrap_or(part.pose);
        if (to.at.x - from.at.x).abs() <= LIVE_POSE_EPSILON
            && (to.at.y - from.at.y).abs() <= LIVE_POSE_EPSILON
            && (to.rotation - from.rotation).abs() <= LIVE_POSE_EPSILON
        {
            continue;
        }
        moved = true;
        for prefix in ["keycap:", "keycap-legend:"] {
            let id = format!("{prefix}{}", part.id);
            if baseline.keycap_body_ids.contains(id.as_str()) {
                push(id, rigid_2d_delta_matrix(from, to, None));
            }
        }
        let procedural_pose = || rigid_2d_delta_matrix(from, to, baseline.board_reference);
        if switch_definitions.contains(part.definition_id.as_str())
            && !baseline
                .keycap_body_ids
                .contains(format!("keycap:{}", part.id).as_str())
        {
            let pose = procedural_pose();
            push(format!("{PROCEDURAL_KEYCAP_PREFIX}{}", part.id), pose);
            let doc = baseline.document;
            let key = doc
                .keycaps
                .as_ref()
                .and_then(|keys| keys.keys.get(&part.id));
            if procedural_legend(doc, board_id, &part.id, key).is_some() {
                push(format!("{PROCEDURAL_LEGEND_PREFIX}{}", part.id), pose);
            }
        }
        if !baseline.delivered_parts.contains(part.id.as_str()) {
            push(part.id.clone(), procedural_pose());
        } else if baseline.board_reference.is_none() {
            let pivot = Pose2 {
                at: model_seats
                    .get(part.id.as_str())
                    .copied()
                    .unwrap_or(from.at),
                rotation: from.rotation,
            };
            push(part.id.clone(), rigid_2d_delta_matrix(pivot, to, None));
        }
    }
    let board_outline = board_contours(target_scene, board_id)
        .filter(|contours| *contours != baseline.contours)
        .map(|contours| TransientBoardOutline {
            contours: contours
                .iter()
                .map(|contour| OutlineContour {
                    points: contour
                        .points
                        .iter()
                        .map(|point| [point.x as f32, point.y as f32])
                        .collect(),
                    hole: contour.hole,
                })
                .collect(),
            keep_holes: !moved,
        });
    if ids.is_empty() && board_outline.is_none() {
        return LivePreviewResolution::NoChange;
    }
    LivePreviewResolution::Overrides(Rc::new(LivePreviewBuffers {
        ids,
        matrices,
        board_outline,
        highlights: Vec::new(),
        proxies: Vec::new(),
    }))
}

/// Whether `next` still renders `board_id` as the canonical scene captured from
/// `prev` apart from part placement: same parts, nets, routing, thickness, board
/// reference, mounted modules (and their resolved scenes), referenced definitions,
/// matrix membership for keycap profiles, and every board Part equal except
/// `pose`/`anchor`. Only then may a retained
/// canonical scene, posed by live overrides, stand in for `next`.
#[must_use]
pub fn is_pose_only_board_compatible(
    prev: &ProjectDoc,
    next: &ProjectDoc,
    prev_modules: &[ResolvedModule],
    next_modules: &[ResolvedModule],
    board_id: &str,
) -> bool {
    let Some(a) = prev.boards.iter().find(|board| board.id == board_id) else {
        return false;
    };
    let Some(b) = next.boards.iter().find(|board| board.id == board_id) else {
        return false;
    };
    let keycap_matrix_members_changed = prev
        .keycaps
        .as_ref()
        .is_some_and(|keycaps| !keycaps.matrices.is_empty())
        && !prev
            .matrices
            .iter()
            .map(|matrix| (&matrix.id, &matrix.part_ids))
            .eq(next
                .matrices
                .iter()
                .map(|matrix| (&matrix.id, &matrix.part_ids)));
    if a.part_ids != b.part_ids
        || a.net_ids != b.net_ids
        || a.traces != b.traces
        || a.vias != b.vias
        || a.thickness != b.thickness
        || prev.assets != next.assets
        || prev.keycaps != next.keycaps
        || keycap_matrix_members_changed
        || prev.keymap != next.keymap
        || legacy_key_bindings(prev, board_id) != legacy_key_bindings(next, board_id)
        || !prev
            .nets
            .iter()
            .filter(|net| a.net_ids.contains(&net.id))
            .eq(next.nets.iter().filter(|net| b.net_ids.contains(&net.id)))
        || enabled_board_reference(prev, board_id) != enabled_board_reference(next, board_id)
    {
        return false;
    }
    let hosted = prev
        .modules
        .iter()
        .filter(|module| module.host_board_id == board_id);
    if !hosted.clone().eq(next
        .modules
        .iter()
        .filter(|module| module.host_board_id == board_id))
        || !board_module_scenes(prev_modules, prev, board_id).eq(board_module_scenes(
            next_modules,
            next,
            board_id,
        ))
    {
        return false;
    }
    // Pre-index parts, definitions and module definitions once: the pose-only
    // tail below used to `find` linearly per part (`O(P^2)`) and clone a `Part`
    // per id. Index maps make it `O(P)` with zero clones.
    let prev_parts: HashMap<&str, &Part> = prev
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part))
        .collect();
    let next_parts: HashMap<&str, &Part> = next
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part))
        .collect();
    let prev_definitions: HashMap<&str, _> = prev
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let next_definitions: HashMap<&str, _> = next
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let prev_module_definitions: HashMap<&str, _> = prev
        .module_definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let next_module_definitions: HashMap<&str, _> = next
        .module_definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    if hosted.into_iter().any(|module| {
        prev_module_definitions.get(module.definition_id.as_str())
            != next_module_definitions.get(module.definition_id.as_str())
    }) {
        return false;
    }
    a.part_ids.iter().all(|id| {
        let (Some(before), Some(after)) =
            (prev_parts.get(id.as_str()), next_parts.get(id.as_str()))
        else {
            return false;
        };
        same_part_pose_only(before, after)
            && prev_definitions.get(before.definition_id.as_str())
                == next_definitions.get(after.definition_id.as_str())
    })
}

/// Pose-only equivalence for [`is_pose_only_board_compatible`]: every field
/// except the live `pose`/`anchor` must match, checked without cloning.
fn same_part_pose_only(before: &Part, after: &Part) -> bool {
    before.id == after.id
        && before.definition_id == after.definition_id
        && before.reference == after.reference
        && before.side == after.side
        && before.keycap == after.keycap
        && before.outline == after.outline
        && before.locked == after.locked
        && before.properties == after.properties
        && before.generator_parameters == after.generator_parameters
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(coords: &[[f64; 2]]) -> Vec<Vec2> {
        coords.iter().map(|&[x, y]| Vec2 { x, y }).collect()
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
        let (positions, _) = extruded_polygon_mesh(&bow_tie, 0., 1., None).unwrap();
        assert_eq!(
            positions.len(),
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
            let (positions, normals) =
                sloped_prism_mesh(&ring, 5., (origin, normal), pose).unwrap();
            assert_eq!(positions.len(), 12 * 9);
            let shift = pose.unwrap_or_default().origin;
            for (point, faced) in positions
                .as_chunks::<3>()
                .0
                .iter()
                .zip(normals.as_chunks::<3>().0)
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
        let (positions, normals) = hollow_rim_mesh(&outer, &inner, 0., 2., None).unwrap();
        let mut top_area = 0.;
        let mut cavity_faces = 0;
        for (triangle, normals) in positions
            .as_chunks::<9>()
            .0
            .iter()
            .zip(normals.as_chunks::<9>().0)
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
    use crate::viewport_3d::geometry::{
        PrismPlacement, procedural_layout_bodies_filtered, procedural_part_for_pick,
        transformed_module_points,
    };
    use boardstudio_model::model::{
        BoardContours, CopperTrace, CopperVia, ModuleDefinition, MountedModule, Net, PartAnchor,
        PartOutline, Side, Vec2, Vec3,
    };
    use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};
    use serde_json::json;

    fn pose(x: f64, y: f64, rotation: f64) -> Pose2 {
        Pose2 {
            at: Vec2 { x, y },
            rotation,
        }
    }

    fn reference() -> BoardReference {
        BoardReference {
            id: "reference".into(),
            board_id: "board".into(),
            asset_id: "asset".into(),
            enabled: true,
            pose: pose(17.25, -8.5, 31.),
            elevation: 4.75,
            model_assets: BTreeMap::new(),
        }
    }

    #[test]
    fn rigid_delta_carries_front_and_back_geometry_through_board_placement() {
        let reference = reference();
        let from = pose(3., -5., 28.);
        let to = pose(-9., 7., -67.);
        for reference in [None, Some(&reference)] {
            let placement = |pose: Pose2| PrismPlacement {
                center: pose.at,
                rotation_deg: pose.rotation,
                reference: reference.map(|r| (r.pose.at, r.pose.rotation, r.elevation as f32)),
            };
            let matrix = rigid_2d_delta_matrix(from, to, reference);
            for z in [4., -2.] {
                let before = placement(from).apply(1.3, -2.7, z);
                let expected = placement(to).apply(1.3, -2.7, z);
                let actual = transformed_module_points(&before, &matrix.map(f64::from));
                for (a, b) in actual.iter().zip(expected) {
                    assert!((a - b).abs() < 1e-5, "{actual:?} != {expected:?}");
                }
            }
        }
    }

    fn test_module() -> (MountedModule, ResolvedModule, ModuleDefinition) {
        let placement = serde_json::from_value(json!({
            "id": "mount", "definitionId": "module", "hostBoardId": "board",
            "hostFace": "front", "facingFace": "front", "at": {"x": 0, "y": 0},
            "rotation": 0, "gap": 0, "attachment": "board"
        }))
        .unwrap();
        let resolved = serde_json::from_value(json!({
            "id": "mount", "definitionId": "module", "at": {"x": 0, "y": 0},
            "rotation": 0, "midplaneZ": 1, "flipped": false,
            "board": [], "volumes": [], "openings": [], "mounts": [], "models": [], "gates": []
        }))
        .unwrap();
        let definition = serde_json::from_value(json!({
            "id": "module", "name": "Module", "family": "test", "variant": "test",
            "source": {"repository": "fixture", "revision": "fixture", "path": "fixture", "license": "MIT"},
            "board": {"contours": []}, "electrical": {"protocol": "pass-through"}
        })).unwrap();
        (placement, resolved, definition)
    }

    #[test]
    fn live_buffers_follow_mirrored_ids_model_seats_and_keycap_markings() {
        let (mount, module, _) = test_module();
        let document = TestDoc::new("doc")
            .board("board", &["left/sw", "right/sw"])
            .part("left/sw", 2., 5.)
            .part("right/sw", 14., 5.)
            .with(|doc| {
                doc.definitions[0].kind = PartKind::Switch;
                for part in &mut doc.parts {
                    part.reference = "SW1".into();
                }
                let mut map = boardstudio_model::model::KeymapConfiguration::default();
                map.layers[0].bindings.insert(
                    "left/sw".into(),
                    boardstudio_model::model::KeyBinding::KeyPress {
                        keycode: "Q".into(),
                    },
                );
                doc.keymap = Some(map);
                doc.modules.push(mount);
            })
            .build();
        let transforms = document
            .parts
            .iter()
            .map(|part| Transform {
                id: part.id.clone(),
                pose: part.pose,
            })
            .collect::<Vec<_>>();
        let models = [PcbModel {
            id: "model-left".into(),
            reference: "SW1".into(),
            path: "fixture.step".into(),
            pose: pose(3., 5., 0.),
            side: Side::Front,
            offset: Vec3::default(),
            rotation: Vec3::default(),
            scale: Vec3 {
                x: 1.,
                y: 1.,
                z: 1.,
            },
        }];
        let model_parts = BTreeMap::from([("model-left".into(), "left/sw".into())]);
        let module_scenes = [module];
        let baseline = LiveBaseline {
            document: &document,
            transforms: &transforms,
            module_scenes: &module_scenes,
            contours: &[],
            models: &models,
            model_parts: &model_parts,
            delivered_parts: BTreeSet::from(["left/sw"]),
            board_reference: None,
            keycap_body_ids: BTreeSet::from(["keycap:left/sw", "keycap-legend:left/sw"]),
        };
        let mut target = (*empty_scene(1)).clone();
        target.transforms.clone_from(&transforms);
        target.module_scenes = module_scenes.to_vec();
        target.transforms[1].pose.at.y += 0.5e-6;
        assert_eq!(
            build_live_preview_buffers(&baseline, &document, &target, "board"),
            LivePreviewResolution::NoChange
        );

        target.transforms[0].pose = pose(10., 12., 90.);
        let LivePreviewResolution::Overrides(buffers) =
            build_live_preview_buffers(&baseline, &document, &target, "board")
        else {
            panic!("expected rigid overrides");
        };
        assert_eq!(
            buffers.ids,
            ["keycap:left/sw", "keycap-legend:left/sw", "left/sw"]
        );
        let matrices = buffers.matrices.as_chunks::<16>().0;
        assert_eq!(matrices[0], matrices[1]);
        let destination = [10., 12., 3.];
        for (matrix, seat) in [(matrices[0], [2., 5., 3.]), (matrices[2], [3., 5., 3.])] {
            assert_eq!(
                transformed_module_points(&seat, &matrix.map(f64::from)),
                destination
            );
        }

        let reference = reference();
        let imported = LiveBaseline {
            board_reference: Some(&reference),
            delivered_parts: BTreeSet::from(["left/sw", "right/sw"]),
            keycap_body_ids: BTreeSet::new(),
            ..baseline
        };
        for board_reference in [None, Some(&reference)] {
            let procedural_caps = LiveBaseline {
                board_reference,
                delivered_parts: imported.delivered_parts.clone(),
                keycap_body_ids: BTreeSet::new(),
                ..imported
            };
            let LivePreviewResolution::Overrides(buffers) =
                build_live_preview_buffers(&procedural_caps, &document, &target, "board")
            else {
                panic!("expected the procedural cap to follow the switch");
            };
            let cap_id = "keycap-prism:left/sw";
            let legend_id = "keycap-prism-legend:left/sw";
            assert_eq!(buffers.ids[0], cap_id);
            assert_eq!(buffers.ids[1], legend_id);
            assert_eq!(
                buffers.ids.len(),
                if board_reference.is_some() { 2 } else { 3 }
            );
            let placement = |pose: Pose2| PrismPlacement {
                center: pose.at,
                rotation_deg: pose.rotation,
                reference: board_reference
                    .map(|r| (r.pose.at, r.pose.rotation, r.elevation as f32)),
            };
            let before = placement(transforms[0].pose).apply(2., -1., 8.);
            let after = placement(target.transforms[0].pose).apply(2., -1., 8.);
            let matrices = buffers.matrices.as_chunks::<16>().0;
            assert_eq!(matrices[0], matrices[1]);
            let cap_matrix = matrices[1].map(f64::from);
            for (actual, expected) in transformed_module_points(&before, &cap_matrix)
                .iter()
                .zip(after)
            {
                assert!((actual - expected).abs() < 1e-5);
            }
            assert_eq!(
                procedural_part_for_pick(&document, "board", legend_id).as_deref(),
                Some("left/sw")
            );
        }

        let mut changed = target.clone();
        changed.transforms.pop();
        assert_eq!(
            build_live_preview_buffers(&imported, &document, &changed, "board"),
            LivePreviewResolution::FallbackToProcedural
        );
        let fallback = procedural_layout_bodies_filtered(
            &document,
            Some(&changed.transforms),
            true,
            "board",
            1.6,
            "light",
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert_eq!(
            fallback
                .iter()
                .map(|body| body.id.as_str())
                .collect::<Vec<_>>(),
            [
                "left/sw",
                "keycap-prism:left/sw",
                "keycap-prism-legend:left/sw"
            ]
        );
        let mut missing_part = document.clone();
        missing_part.boards[0].part_ids.pop();
        assert_eq!(
            build_live_preview_buffers(&imported, &missing_part, &target, "board"),
            LivePreviewResolution::FallbackToProcedural
        );
        changed = target.clone();
        changed.module_scenes[0].at.x += 3.;
        assert_eq!(
            build_live_preview_buffers(&imported, &document, &changed, "board"),
            LivePreviewResolution::FallbackToProcedural
        );

        target.board_contours.push(BoardContours {
            board_id: "board".into(),
            contours: vec![Contour {
                points: vec![
                    Vec2 { x: 0., y: 0. },
                    Vec2 { x: 5., y: 0. },
                    Vec2 { x: 0., y: 5. },
                ],
                hole: false,
            }],
        });
        for (transforms, keep_holes) in [
            (target.transforms.clone(), false),
            (transforms.clone(), true),
        ] {
            target.transforms = transforms;
            let LivePreviewResolution::Overrides(buffers) =
                build_live_preview_buffers(&imported, &document, &target, "board")
            else {
                panic!("expected changed outline");
            };
            let outline = buffers.board_outline.as_ref().unwrap();
            assert_eq!(outline.keep_holes, keep_holes);
            assert_eq!(outline.contours[0].points, [[0., 0.], [5., 0.], [0., 5.]]);
        }
    }

    #[test]
    fn retained_board_requires_matching_canonical_geometry_inputs() {
        let (mount, module, definition) = test_module();
        let base = TestDoc::new("doc")
            .board("board", &["part"])
            .part("part", 4., 5.)
            .with(|doc| {
                doc.boards[0].net_ids.push("net".into());
                doc.nets.push(Net {
                    id: "net".into(),
                    name: "net".into(),
                    pins: vec![],
                });
                doc.board_references.push(reference());
                doc.modules.push(mount);
                doc.module_definitions.push(definition);
            })
            .build();
        let current = [module];
        let compatible = |next: &ProjectDoc, modules: &[ResolvedModule]| {
            is_pose_only_board_compatible(&base, next, &current, modules, "board")
        };
        let mut moved = base.clone();
        moved.revision += 1;
        moved.parts[0].pose = pose(6., 12., 50.);
        moved.parts[0].anchor = Some(PartAnchor::default());
        assert!(compatible(&moved, &current));
        type DocumentEdit = fn(&mut ProjectDoc);
        let changes: [(&str, DocumentEdit); 17] = [
            ("keymap", |doc| {
                doc.keymap = Some(boardstudio_model::model::KeymapConfiguration::default());
            }),
            ("hardware bindings", |doc| {
                doc.hardware = Some(boardstudio_model::model::HardwareConfiguration {
                    boards: vec![boardstudio_model::model::ElectricalBoardConfiguration {
                        board_id: "board".into(),
                        key_bindings: BTreeMap::from([("part".into(), "&kp Q".into())]),
                        ..Default::default()
                    }],
                    ..Default::default()
                });
            }),
            ("board removal", |doc| {
                doc.boards.clear();
            }),
            ("part membership", |doc| {
                doc.boards[0].part_ids.clear();
            }),
            ("part removal", |doc| {
                doc.parts.clear();
            }),
            ("net membership", |doc| {
                doc.boards[0].net_ids.clear();
            }),
            ("net content", |doc| {
                doc.nets[0].name = "other".into();
            }),
            ("trace", |doc| {
                doc.boards[0].traces.push(CopperTrace {
                    id: "trace".into(),
                    start: Vec2::default(),
                    end: Vec2 { x: 6., y: 7. },
                    width: 0.5,
                    layer: Side::Front,
                    net_id: Some("net".into()),
                })
            }),
            ("via", |doc| {
                doc.boards[0].vias.push(CopperVia {
                    id: "via".into(),
                    at: Vec2::default(),
                    size: 1.,
                    drill: 0.5,
                    net_id: None,
                })
            }),
            ("thickness", |doc| {
                doc.boards[0].thickness = 2.;
            }),
            ("reference", |doc| {
                doc.board_references[0].elevation += 2.;
            }),
            ("module placement", |doc| {
                doc.modules[0].rotation += 20.;
            }),
            ("module definition", |doc| {
                doc.module_definitions[0].board.thickness = Some(2.);
            }),
            ("part definition", |doc| {
                doc.definitions[0].courtyard[0].x += 2.;
            }),
            ("part properties", |doc| {
                doc.parts[0].properties = Some(BTreeMap::new());
            }),
            ("part outline", |doc| {
                doc.parts[0].outline = Some(PartOutline {
                    ..Default::default()
                });
            }),
            ("part side", |doc| {
                doc.parts[0].side = Side::Back;
            }),
        ];
        for (label, change) in changes {
            let mut edited = moved.clone();
            change(&mut edited);
            assert!(!compatible(&edited, &current), "{label}");
        }
        let mut moved_module = current.clone();
        moved_module[0].at.x += 5.;
        assert!(!compatible(&moved, &moved_module));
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
    fn live_frame_helpers_keep_ids_and_matrices_in_sync() {
        let mut buffers = LivePreviewBuffers::default();
        push_live_pose(
            &mut buffers,
            "live-proxy:mount:m1",
            live_translation_matrix(Vec2 { x: 3., y: 4. }, Vec2 { x: 10., y: -2. }),
        );
        push_live_pose(
            &mut buffers,
            "left/sw",
            rigid_2d_delta_matrix(pose(0., 0., 0.), pose(1., 1., 0.), None),
        );
        assert_eq!(buffers.ids, ["live-proxy:mount:m1", "left/sw"]);
        assert_eq!(buffers.matrices.len(), 32);
        let translation = &buffers.matrices[..16];
        assert_eq!(
            [
                translation[0],
                translation[5],
                translation[10],
                translation[15]
            ],
            [1.; 4]
        );
        assert_eq!(
            [translation[12], translation[13], translation[14]],
            [7., -6., 0.]
        );
        assert!(buffers.highlights.is_empty() && buffers.proxies.is_empty());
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
}
