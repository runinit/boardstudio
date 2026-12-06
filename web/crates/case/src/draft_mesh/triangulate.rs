//! Draft-ring validation, cleaning and ear-clipping triangulation.
use boardstudio_model::model::{Vec2, polygon_contains, polygon_signed_area};
use std::collections::VecDeque;

pub(super) fn turn(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

pub(super) fn ccw_indices(ring: &[Vec2]) -> Vec<usize> {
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
pub(super) fn triangulate_simple_polygon(ring: &[Vec2]) -> Vec<[usize; 3]> {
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
