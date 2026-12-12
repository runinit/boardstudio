//! Automatic gap repair by direct concave-pocket bridging.
//!
//! Pockets are detected directly on the raw boundary (concave mouth chords spanning
//! corner-to-edge recesses, oblique thumb-cluster valleys and bridge V-notches up to
//! `maximum_gap_span`) and filled with G1-continuous cubic bridges (`Round`) or straight
//! tangent chords (`Bevel`) without expanding the outer boundary. Each mouth yields an
//! individual candidate gap polygon so users can selectively reopen/protect any gap via
//! `keep_gaps`. Direct detection keeps mouths mirror-covariant where morphological
//! closing arcs would hinge on overlay segmentation phases.
use super::path_bounds;
use crate::geometry2d::{
    FloatPath as Path, FloatShapes as Shapes, MAX_CHORD_ERROR_MM, SCALE, check_persisted_path_size,
    path_cross as cross, path_sub as sub, persisted_simple, quantize_point as point, simple, snap,
};
use crate::{model::*, outline_controls};
use boardstudio_contracts::{path_contains, path_signed_area};
use i_overlay::{
    core::{fill_rule::FillRule, overlay_rule::OverlayRule},
    float::single::SingleFloatOverlay,
    mesh::float::{
        outline::offset::OutlineOffset,
        style::{LineJoin, OutlineStyle},
    },
};
use std::collections::BTreeSet;

/// Minimum area (mm²) for a pocket mouth to count as a real gap rather than a
/// sub-pixel discretization sliver at an outer corner.
const MIN_GAP_AREA_MM2: f64 = 0.05;
/// Minimum recess depth (mm) to distinguish real notches/steps from outer-corner arc slivers.
const MIN_GAP_DEPTH_MM: f64 = 0.2;
/// Tolerance (mm) for classifying whether a pocket edge lies on the original raw boundary.
const ON_RAW_BOUNDARY_TOL_MM: f64 = 0.03;
/// Cyclic dedup tolerance (mm) for `clean_ring`'s canonical near-duplicate collapse.
const DEDUP_TOL_MM: f64 = 0.01;

fn distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let pt = |[x, y]: [f64; 2]| Vec2 { x, y };
    crate::geometry2d::point_segment_distance(pt(p), pt(a), pt(b))
}

fn point_to_bounds_distance(p: [f64; 2], b: [f64; 4]) -> f64 {
    let dx = (b[0] - p[0]).max(p[0] - b[2]).max(0.0);
    let dy = (b[1] - p[1]).max(p[1] - b[3]).max(0.0);
    dx.hypot(dy)
}

pub(super) fn validate(settings: &OutlineRepairSettings) -> Result<(), String> {
    if !settings.maximum_gap_span.is_finite()
        || settings.maximum_gap_span < 0.0
        || !settings.minimum_connection_width.is_finite()
        || settings.minimum_connection_width < 0.0
        || !settings.edge_clearance.is_finite()
        || settings.edge_clearance < 0.0
    {
        return Err(
            "Gap span, minimum connection width and edge clearance must be finite and nonnegative"
                .into(),
        );
    }
    Ok(())
}

struct EnvelopeBounds<'a> {
    id: &'a str,
    shapes: &'a Shapes,
    bounds: Vec<[f64; 4]>,
}

fn index_envelopes<'a>(envelopes: &'a [(&'a str, Shapes)]) -> Vec<EnvelopeBounds<'a>> {
    envelopes
        .iter()
        .map(|(id, shapes)| EnvelopeBounds {
            id,
            shapes,
            bounds: shapes.iter().map(|shape| path_bounds(&shape[0])).collect(),
        })
        .collect()
}

fn owner_indexed<'a>(p: [f64; 2], indexed: &[EnvelopeBounds<'a>]) -> Option<&'a str> {
    let mut best: Option<(&'a str, f64)> = None;
    for entry in indexed {
        let mut best_for_part = f64::INFINITY;
        for (shape, &b) in entry.shapes.iter().zip(&entry.bounds) {
            if let Some((_, best_d)) = best
                && point_to_bounds_distance(p, b) > best_d
            {
                continue;
            }
            if p[0] >= b[0]
                && p[0] <= b[2]
                && p[1] >= b[1]
                && p[1] <= b[3]
                && path_contains(&shape[0], p)
            {
                best_for_part = 0.0;
                break;
            }
            let d = shape[0]
                .iter()
                .zip(shape[0].iter().cycle().skip(1))
                .take(shape[0].len())
                .map(|(a, b)| distance(p, *a, *b))
                .fold(f64::INFINITY, f64::min);
            best_for_part = best_for_part.min(d);
        }
        let replace = match best {
            None => true,
            Some((best_id, best_d)) => best_for_part
                .total_cmp(&best_d)
                .then_with(|| entry.id.cmp(best_id))
                .is_lt(),
        };
        if replace {
            best = Some((entry.id, best_for_part));
        }
    }
    best.map(|(id, _)| id)
}

fn control_indexed(
    doc: &ProjectDoc,
    p: [f64; 2],
    indexed: &[EnvelopeBounds<'_>],
) -> OutlineControlPoint {
    let part = owner_indexed(p, indexed).and_then(|id| doc.parts.iter().find(|part| part.id == id));
    let at = Vec2 { x: p[0], y: p[1] };
    if let Some(part) = part {
        // Ticket 12: envelope points are world-space; relativize against the
        // evaluated board pose so half-frame parts keep stable controls.
        let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
        let (sin, cos) = pose.rotation.to_radians().sin_cos();
        let dx = at.x - pose.at.x;
        let dy = at.y - pose.at.y;
        let x = dx * cos + dy * sin;
        OutlineControlPoint {
            at: Vec2 {
                x: snap(if part.side == Side::Back { -x } else { x }),
                y: snap(-dx * sin + dy * cos),
            },
            part_id: Some(part.id.clone()),
        }
    } else {
        OutlineControlPoint { at, part_id: None }
    }
}

// Deterministic identity in component frames, independent of contour start/order.
fn identity(prefix: &str, points: &[OutlineControlPoint]) -> String {
    let mut frames: Vec<_> = points
        .iter()
        .map(|p| {
            format!(
                "{}:{:.3},{:.3}",
                p.part_id.as_deref().unwrap_or("world"),
                p.at.x,
                p.at.y
            )
        })
        .collect();
    frames.sort();
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in frames.join("|").bytes() {
        hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
    }
    format!("{prefix}:{hash:016x}")
}

/// Deterministic identity of one automatic bridge from its connected parts: the same
/// FNV-1a 64-bit hash as [`identity`] over the sorted unique part ids plus the ordinal,
/// in the `{feature}:bridge:{hash:016x}` namespace. The ordinal counts earlier automatic
/// bridges joining the same part set in the same solve, so a pure-mirror envelope and
/// an independent per-half solve assign the same id to the same connection and bridge
/// ids stay stable across the mode switch. Gaps keep [`identity`]-based ids.
pub(crate) fn automatic_bridge_id(feature: &str, part_ids: &[String], ordinal: usize) -> String {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in part_ids.join("|").bytes() {
        hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
    }
    for byte in (ordinal as u64).to_le_bytes() {
        hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
    }
    format!("{feature}:bridge:{hash:016x}")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn bridge_metadata(
    doc: &ProjectDoc,
    feature: &str,
    authored: Option<&str>,
    width: f64,
    path: &Path,
    ends: &[Vec2],
    envelopes: &[(&str, Shapes)],
    existing: &[OutlineBridge],
) -> OutlineBridge {
    let indexed = index_envelopes(envelopes);
    let controls: Vec<_> = ends
        .iter()
        .map(|p| control_indexed(doc, [p.x, p.y], &indexed))
        .collect();
    let part_ids: Vec<_> = controls
        .iter()
        .filter_map(|p| p.part_id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let matrix_ids = doc
        .matrices
        .iter()
        .filter(|matrix| {
            part_ids.iter().any(|id| {
                matrix.part_ids.contains(id)
                    || doc.layouts.iter().any(|layout| {
                        layout.matrix_ids.contains(&matrix.id) && layout.part_ids.contains(id)
                    })
            })
        })
        .map(|matrix| matrix.id.clone())
        .collect();
    let id = match authored {
        Some(id) => format!("{feature}:bridge:{id}"),
        None if !part_ids.is_empty() => {
            let ordinal = existing
                .iter()
                .filter(|bridge| !bridge.authored && bridge.part_ids == part_ids)
                .count();
            automatic_bridge_id(feature, &part_ids, ordinal)
        }
        None => identity(&format!("{feature}:bridge"), &controls),
    };
    OutlineBridge {
        id,
        width,
        points: path
            .iter()
            .map(|p| Vec2 {
                x: snap(p[0]),
                y: snap(p[1]),
            })
            .collect(),
        part_ids,
        matrix_ids,
        authored: authored.is_some(),
    }
}

fn coord_less(a: [f64; 2], b: [f64; 2]) -> bool {
    a[0].total_cmp(&b[0])
        .then_with(|| a[1].total_cmp(&b[1]))
        .is_lt()
}

/// Clean snapped ring: snap coordinates, remove consecutive micro-edges and collinear points.
/// Removes sub-`min_edge_mm` micro-edges/jaggies left when clipping or unioning morphological
/// closings back onto slanted or orthogonal original edges, while keeping `simple` geometry.
///
/// Every decision is start-vertex- and winding-order-independent: deduplication drops the
/// lexicographically larger endpoint of each sub-tolerance adjacent pair, and sliver
/// removal repeatedly extracts the globally smallest-deviation eligible vertex (with
/// coordinate tie-breaking), re-evaluating neighbors after each removal. Mirrored rings
/// therefore simplify identically, and seam micro-facets can no longer throttle one
/// side's corner finishing while leaving the other side rounded.
pub(crate) fn clean_ring(raw: &Path, min_edge_mm: f64) -> Path {
    let mut pts: Path = raw.iter().map(|&[x, y]| [snap(x), snap(y)]).collect();
    // Canonical dedup: drop the lexicographically larger endpoint of every
    // sub-tolerance cyclic-adjacent pair, so the survivor never depends on the
    // ring's start vertex or winding.
    loop {
        if pts.len() < 2 {
            return pts;
        }
        let n = pts.len();
        let mut drop = vec![false; n];
        let mut any = false;
        for i in 0..n {
            let j = (i + 1) % n;
            if (pts[i][0] - pts[j][0]).hypot(pts[i][1] - pts[j][1]) < DEDUP_TOL_MM {
                drop[if coord_less(pts[i], pts[j]) { j } else { i }] = true;
                any = true;
            }
        }
        if !any {
            break;
        }
        let kept: Path = pts
            .iter()
            .enumerate()
            .filter(|(index, _)| !drop[*index])
            .map(|(_, point)| *point)
            .collect();
        if kept.len() < 3 {
            return if kept.is_empty() {
                pts[..1].to_vec()
            } else {
                kept
            };
        }
        pts = kept;
    }
    let aggressive = min_edge_mm > DEDUP_TOL_MM;
    loop {
        let n = pts.len();
        if n < 4 {
            break;
        }
        let mut best: Option<(f64, f64, [f64; 2], usize)> = None;
        for i in 0..n {
            let Some(perp) =
                removal_deviation(pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n], min_edge_mm)
            else {
                continue;
            };
            let lu = sub(pts[i], pts[(i + n - 1) % n]);
            let lv = sub(pts[(i + 1) % n], pts[i]);
            let key = (perp, lu[0].hypot(lu[1]).min(lv[0].hypot(lv[1])), pts[i]);
            let replace = best.is_none_or(|(best_perp, best_edge, best_pt, _)| {
                key.0
                    .total_cmp(&best_perp)
                    .then_with(|| {
                        key.1.total_cmp(&best_edge).then_with(|| {
                            key.2[0]
                                .total_cmp(&best_pt[0])
                                .then_with(|| key.2[1].total_cmp(&best_pt[1]))
                        })
                    })
                    .is_lt()
            });
            if replace {
                best = Some((key.0, key.1, key.2, i));
            }
        }
        let Some((_, _, _, index)) = best else {
            break;
        };
        let mut candidate = pts.clone();
        candidate.remove(index);
        if candidate.len() >= 3 && (!aggressive || simple(&candidate)) {
            pts = candidate;
        } else {
            break;
        }
    }
    pts
}

/// Deviation of `curr` from the chord through its neighbors when it is eligible for
/// removal (forward-collinear, or a sub-`min_edge_mm` micro-sliver); `None` otherwise.
/// All measures are symmetric under neighbor swap, hence winding-independent.
fn removal_deviation(
    prev: [f64; 2],
    curr: [f64; 2],
    next: [f64; 2],
    min_edge_mm: f64,
) -> Option<f64> {
    let u = sub(curr, prev);
    let v = sub(next, curr);
    let lu = u[0].hypot(u[1]);
    let lv = v[0].hypot(v[1]);
    let chord = sub(next, prev);
    let chord_len = chord[0].hypot(chord[1]);
    let perp = if chord_len > 1e-9 {
        cross(chord, u).abs() / chord_len
    } else {
        lu.min(lv)
    };
    let dot = u[0] * v[0] + u[1] * v[1];
    let forward_collinear = chord_len > 1e-9 && dot > 0.0 && perp <= 0.005;
    let micro_sliver = min_edge_mm > DEDUP_TOL_MM
        && lu.min(lv) < min_edge_mm
        && (perp <= 0.12 || (dot < 0.0 && chord_len < min_edge_mm * 1.5 && perp <= 0.25));
    (forward_collinear || micro_sliver).then_some(perp)
}

fn clean_repaired_ring(raw: &Path) -> Path {
    clean_ring(raw, 0.35)
}

/// Returns true if `pt` lies within `ON_RAW_BOUNDARY_TOL_MM` of any edge of `raw_rings`.
fn on_raw_boundary(pt: [f64; 2], raw_rings: &[(&Path, [f64; 4])]) -> bool {
    for &(ring, bounds) in raw_rings {
        if point_to_bounds_distance(pt, bounds) > ON_RAW_BOUNDARY_TOL_MM {
            continue;
        }
        let n = ring.len();
        for i in 0..n {
            if distance(pt, ring[i], ring[(i + 1) % n]) <= ON_RAW_BOUNDARY_TOL_MM {
                return true;
            }
        }
    }
    false
}

/// A concave pocket mouth detected directly on a raw boundary ring: the chord from
/// `start` to `end` spans the pocket (the forward chain between them), with unit raw
/// tangents for G1-continuous cohesive bridges. Direct detection keeps mouths
/// mirror-covariant: morphological closing arcs hinge on overlay segmentation phases
/// that differ across mirrored solves, shifting grazing mouth intersections by tenths
/// of a millimeter, while raw rings themselves mirror exactly.
struct GapMouth {
    span: f64,
    depth: f64,
    raw_turn_rad: f64,
    start: usize,
    end: usize,
    tan_in: [f64; 2],
    tan_out: [f64; 2],
}

/// Maximum raw edge length (mm) before equal subdivision for mouth detection. Partial
/// V-notch mouths open mid-edge, so detection runs on a subdivided frame; equal parts
/// keep the subdivision mirror-covariant (unlike arc-length phases from one endpoint).
const DETECT_EDGE_MM: f64 = 2.0;

/// Splits long edges into equal parts. Points use the symmetric form
/// `(u*(n-k) + v*k)/n` so both traversal directions compute bit-identical vertices.
fn subdivide_ring(ring: &Path) -> Path {
    let n = ring.len();
    let mut out = Path::with_capacity(n);
    for i in 0..n {
        let u = ring[i];
        let v = ring[(i + 1) % n];
        out.push(u);
        let parts = ((u[0] - v[0]).hypot(u[1] - v[1]) / DETECT_EDGE_MM).ceil() as usize;
        if parts > 1 {
            let n = parts as f64;
            for k in 1..parts {
                let (a, b) = ((parts - k) as f64, k as f64);
                out.push([(u[0] * a + v[0] * b) / n, (u[1] * a + v[1] * b) / n]);
            }
        }
    }
    out
}

/// Pocket turning angle (radians) at or above which a mouth counts as enclosed (U,
/// slot, staircase, V) rather than an open corner fillet. Enclosed mouths bridge fully
/// with no depth cap; open mouths are capped at half `maximum_gap_span` so sliding
/// chords cannot balloon across open reflex corners.
const ENCLOSED_TURN_RAD: f64 = 2.0;

/// Detects fillable pocket mouths on one raw ring. Each start vertex emits its
/// largest-area valid gap ring: chords must stay outside the raw material, span at
/// most `maximum_gap_span`, and bound a pocket deep enough to matter. Starts need not be
/// concave (partial V mouths open mid-edge on subdivided walls); chords cutting through
/// material are rejected, so convex corners never seed mouths. Open mouths are
/// depth-capped like a closing ball radius; overlapping mouths collapse to the largest
/// (a staircase reports its whole mouth, not each step or sliding window).
fn detect_mouths(
    ring: &Path,
    raw_rings: &[(&Path, [f64; 4])],
    settings: &OutlineRepairSettings,
) -> Vec<GapMouth> {
    let n = ring.len();
    let ring_area = path_signed_area(ring);
    if n < 4 || ring_area.abs() < 1e-9 {
        return vec![];
    }
    let ring_sign = ring_area.signum();
    // Collect the largest-span valid mouth per start vertex `a`, then filter to maximal
    // (non-dominated) mouths by pocket containment so the resulting mouth set is invariant
    // under ring reversal and mirror reflection.
    let mut candidates: Vec<(usize, usize, usize, f64, f64, f64)> = vec![];
    for a in 0..n {
        for k in (2..n).rev() {
            let b = (a + k) % n;
            if (ring[b][0] - ring[a][0]).abs() > settings.maximum_gap_span
                || (ring[b][1] - ring[a][1]).abs() > settings.maximum_gap_span
            {
                continue;
            }
            let chord = sub(ring[b], ring[a]);
            let span = chord[0].hypot(chord[1]);
            if span < 0.05 || span > settings.maximum_gap_span {
                continue;
            }
            // Metrics walk the forward chain lazily: long-way-around candidates escape
            // the chord bounds within a few vertices, so they never allocate a pocket.
            let Some((depth, turn)) = pocket_metrics(ring, a, b, chord, span) else {
                continue;
            };
            if depth < MIN_GAP_DEPTH_MM
                || (turn < ENCLOSED_TURN_RAD
                    && (span > settings.maximum_gap_span * (turn / 2.0).sin() + 1e-6
                        || depth > settings.maximum_gap_span / 2.0))
            {
                continue;
            }
            let pocket = pocket_indices(n, a, b);
            let mut gap_ring = Path::with_capacity(pocket.len() + 2);
            gap_ring.push(ring[a]);
            gap_ring.extend(pocket.iter().map(|&i| ring[i]));
            gap_ring.push(ring[b]);
            // An exterior concave pocket lies on the outside of `ring` and therefore winds
            // opposite to `ring` itself; chains wrapping the long way around the body share
            // `ring`'s sign and must be rejected.
            let gap_signed_area = path_signed_area(&gap_ring);
            if gap_signed_area * ring_sign >= -MIN_GAP_AREA_MM2 {
                continue;
            }
            if !chord_outside(ring[a], ring[b], span, raw_rings) {
                continue;
            }
            if !simple(&gap_ring) {
                continue;
            }
            if isolates_material(&gap_ring, ring, a, b, &pocket, raw_rings) {
                continue;
            }
            candidates.push((a, b, k, span, depth, turn));
            break;
        }
    }
    candidates
        .iter()
        .filter(|&&(a1, _, k1, ..)| {
            !candidates
                .iter()
                .any(|&(a2, _, k2, ..)| k2 > k1 && ((a1 + n - a2) % n) + k1 <= k2)
        })
        .map(|&(a, b, _, span, depth, turn)| GapMouth {
            span,
            depth,
            raw_turn_rad: turn,
            start: a,
            end: b,
            tan_in: raw_tangent(ring, a, false),
            tan_out: raw_tangent(ring, b, true),
        })
        .collect()
}

/// Forward pocket vertex indices from `a` to `b`, exclusive of both endpoints.
fn pocket_indices(n: usize, a: usize, b: usize) -> Vec<usize> {
    let mut indices = vec![];
    let mut i = (a + 1) % n;
    while i != b {
        indices.push(i);
        i = (i + 1) % n;
    }
    indices
}

/// `(depth, turn)` of the forward pocket strictly between `start` and `end`, or `None`
/// when it is empty or a pocket vertex escapes the chord segment bounds (the long way
/// around the ring rather than a true pocket).
fn pocket_metrics(
    ring: &Path,
    start: usize,
    end: usize,
    chord: [f64; 2],
    span: f64,
) -> Option<(f64, f64)> {
    let n = ring.len();
    let pocket = || {
        std::iter::successors(Some((start + 1) % n), move |&i| Some((i + 1) % n))
            .take_while(move |&i| i != end)
    };
    let a = ring[start];
    let unit = [chord[0] / span, chord[1] / span];
    let mut depth = 0.0_f64;
    let mut any = false;
    for i in pocket() {
        any = true;
        let v = sub(ring[i], a);
        let along = v[0] * unit[0] + v[1] * unit[1];
        if along < -0.05 || along > span + 0.05 {
            return None;
        }
        depth = depth.max((cross(chord, v) / span).abs());
    }
    if !any {
        return None;
    }
    let mut turn = 0.0;
    for i in pocket() {
        let u = sub(ring[i], ring[(i + n - 1) % n]);
        let v = sub(ring[(i + 1) % n], ring[i]);
        if u[0].hypot(u[1]) > 1e-6 && v[0].hypot(v[1]) > 1e-6 {
            turn += cross(u, v).atan2(u[0] * v[0] + u[1] * v[1]);
        }
    }
    Some((depth, turn.abs()))
}

/// Whether the mouth chord stays outside the raw material. Samples every ~0.5 mm;
/// samples on the raw boundary are exempt so wall-hugging chords validate.
fn chord_outside(a: [f64; 2], b: [f64; 2], span: f64, raw_rings: &[(&Path, [f64; 4])]) -> bool {
    let steps = (span / 0.5).ceil().max(1.0) as usize;
    (0..=steps).all(|k| {
        let t = k as f64 / steps as f64;
        let p = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
        on_raw_boundary(p, raw_rings) || !inside_any_raw(p, raw_rings)
    })
}

fn inside_any_raw(p: [f64; 2], raw_rings: &[(&Path, [f64; 4])]) -> bool {
    raw_rings.iter().any(|(ring, bounds)| {
        p[0] >= bounds[0]
            && p[0] <= bounds[2]
            && p[1] >= bounds[1]
            && p[1] <= bounds[3]
            && path_contains(ring, p)
    })
}

/// Whether `region` and `other` (with precomputed `other_bounds`) share area.
fn overlaps(region: &Path, other: &Path, other_bounds: &[f64; 4]) -> bool {
    let rb = path_bounds(region);
    if rb[2] < other_bounds[0]
        || other_bounds[2] < rb[0]
        || rb[3] < other_bounds[1]
        || other_bounds[3] < rb[1]
    {
        return false;
    }
    !vec![vec![region.clone()]]
        .overlay(
            &vec![vec![other.clone()]],
            OverlayRule::Intersect,
            FillRule::EvenOdd,
        )
        .is_empty()
}

/// Whether filling the gap would cover raw-boundary vertices outside its own mouth
/// (another island nested in the pocket, or a fold of the same ring doubling back).
/// The mouth's own endpoints and pocket vertices are exempt: they bound the region.
fn isolates_material(
    gap_ring: &Path,
    ring: &Path,
    start: usize,
    end: usize,
    pocket: &[usize],
    raw_rings: &[(&Path, [f64; 4])],
) -> bool {
    let pocket_set: std::collections::BTreeSet<usize> = pocket.iter().copied().collect();
    let gap_bounds = path_bounds(gap_ring);
    raw_rings.iter().any(|(other, other_bounds)| {
        if other_bounds[2] < gap_bounds[0]
            || gap_bounds[2] < other_bounds[0]
            || other_bounds[3] < gap_bounds[1]
            || gap_bounds[3] < other_bounds[1]
        {
            return false;
        }
        let same = std::ptr::eq(*other, ring);
        other.iter().enumerate().any(|(i, &p)| {
            (!same || (i != start && i != end && !pocket_set.contains(&i)))
                && p[0] >= gap_bounds[0]
                && p[0] <= gap_bounds[2]
                && p[1] >= gap_bounds[1]
                && p[1] <= gap_bounds[3]
                && path_contains(gap_ring, p)
        })
    })
}

/// Groups mouths whose pockets share a pocket edge into gap clusters (union-find, so
/// the grouping is order-independent). Sliding subdivided windows, nested sub-mouths
/// and symmetric tilt-up/tilt-down candidates report once per cluster; choosing one
/// winner by area or span would flip across mirrored solves on symmetric ties, while
/// the cluster union is mirror-covariant. Genuinely adjacent notches share no pocket
/// edge and stay separate.
fn cluster_mouths(n: usize, mouths: &[GapMouth]) -> Vec<Vec<usize>> {
    // Pocket edges as (min, max) index pairs; pockets exclude endpoints.
    let edges: Vec<std::collections::BTreeSet<(usize, usize)>> = mouths
        .iter()
        .map(|mouth| {
            let pocket = pocket_indices(n, mouth.start, mouth.end);
            let mut set = std::collections::BTreeSet::new();
            let mut prev = mouth.start;
            for &i in pocket.iter().chain(std::iter::once(&mouth.end)) {
                set.insert((prev.min(i), prev.max(i)));
                prev = i;
            }
            set
        })
        .collect();
    let mut parent: Vec<usize> = (0..mouths.len()).collect();
    let find = |parent: &mut Vec<usize>, mut i: usize| -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    };
    for i in 0..mouths.len() {
        for j in (i + 1)..mouths.len() {
            if !edges[i].is_disjoint(&edges[j]) {
                let ri = find(&mut parent, i);
                let rj = find(&mut parent, j);
                if ri != rj {
                    parent[rj.min(ri)] = rj.max(ri);
                }
            }
        }
    }
    let mut clusters: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for i in 0..mouths.len() {
        let r = find(&mut parent, i);
        clusters.entry(r).or_default().push(i);
    }
    clusters.into_values().collect()
}

/// Unions cluster member polygons (gap rings or fills) into one outer ring. Members
/// share boundary segments, so the union is connected and mirror-covariant; the
/// largest outer wins if a degenerate pinch splits it. A non-simple union (conflicting
/// mouths in S-folded regions) falls back to the largest member so repair never emits
/// bowtied geometry.
fn union_cluster_outer(polygons: &[Path]) -> Option<Path> {
    let (first, rest) = polygons.split_first()?;
    if rest.is_empty() {
        return Some(first.clone());
    }
    let subject: Shapes = vec![vec![first.clone()]];
    let clip: Shapes = rest.iter().map(|polygon| vec![polygon.clone()]).collect();
    let union = subject.overlay(&clip, OverlayRule::Union, FillRule::NonZero);
    let outer = union
        .iter()
        .filter_map(|shape| shape.first())
        .max_by(|a, b| {
            path_signed_area(a)
                .abs()
                .total_cmp(&path_signed_area(b).abs())
        })
        .cloned()?;
    if simple(&outer) {
        return Some(outer);
    }
    polygons
        .iter()
        .max_by(|a, b| {
            path_signed_area(a)
                .abs()
                .total_cmp(&path_signed_area(b).abs())
        })
        .cloned()
}

/// Maximum drift (mm) for matching a cluster-union fill vertex back to the base-ring
/// vertex it came from. Base vertices sit at least `DEDUP_TOL_MM` apart, so the match
/// is unambiguous and mirror-covariant.
const RESTITCH_SNAP_MM: f64 = 1e-6;
/// Maximum point-to-segment deviation (mm) for re-inserting skipped base
/// intermediates along a fill edge.
const RESTITCH_COLLINEAR_MM: f64 = 1e-9;

/// Re-stitch a cluster-union fill (or gap) ring onto the exact base-ring tessellation
/// it was detected on. Cluster-union overlay output merges collinear pocket
/// intermediates and perturbs shared vertices by float noise; unioning that against
/// the base ring turns the near-coincident pocket edges into hairline slivers that
/// later snapping collapses into non-simple spurs. Snapping pocket-side vertices back
/// to bit-exact base vertices and re-inserting the skipped collinear intermediates
/// restores the exact shared tessellation single-mouth fills already have. Bridge and
/// chord edges fail the collinear-sub-chain test in both directions and pass through
/// untouched; every decision is purely geometric, hence mirror-covariant.
fn restitch_fill_to_base(fill: &Path, base: &Path) -> Path {
    if fill.len() < 3 || base.len() < 3 {
        return fill.clone();
    }
    let snapped: Vec<Option<usize>> = fill
        .iter()
        .map(|&v| {
            let mut best: Option<(f64, usize)> = None;
            for (i, &b) in base.iter().enumerate() {
                let d = (v[0] - b[0]).hypot(v[1] - b[1]);
                if d <= RESTITCH_SNAP_MM && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, i));
                }
            }
            best.map(|(_, i)| i)
        })
        .collect();
    let mut out: Path = Path::with_capacity(fill.len());
    for (i, &v) in fill.iter().enumerate() {
        match (snapped[i], snapped[(i + 1) % fill.len()]) {
            (Some(u), Some(w)) if u == w => {
                // Degenerate overlay sliver edge; the next edge emits the merged vertex.
            }
            (Some(u), Some(w)) => {
                out.push(base[u]);
                if let Some(chain) = collinear_base_chain(base, u, w) {
                    out.extend(chain.into_iter().map(|k| base[k]));
                }
            }
            // A bridge edge starting at a mouth corner still snaps its corner exactly.
            (Some(u), None) => out.push(base[u]),
            _ => out.push(v),
        }
    }
    if out.len() >= 3 { out } else { fill.clone() }
}

/// Base-ring intermediates between `u` and `v` when they all lie on the segment,
/// searching forward first and then backward; `None` for bridge/chord edges whose
/// ring chains leave the segment. Endpoints excluded.
fn collinear_base_chain(base: &Path, u: usize, v: usize) -> Option<Vec<usize>> {
    let n = base.len();
    for forward in [true, false] {
        let (from, to) = if forward { (u, v) } else { (v, u) };
        let mut chain = vec![];
        let mut k = (from + 1) % n;
        while k != to {
            chain.push(k);
            k = (k + 1) % n;
        }
        let a = base[from];
        let b = base[to];
        if chain
            .iter()
            .all(|&k| distance(base[k], a, b) <= RESTITCH_COLLINEAR_MM)
        {
            if !forward {
                chain.reverse();
            }
            return Some(chain);
        }
    }
    None
}

/// Unit raw-boundary tangent at a mouth endpoint, walking up to 3 mm along the ring so
/// short overlay facets cannot tilt the bridge. `forward` selects the leaving direction
/// at `end`; otherwise the arriving direction at `start`.
fn raw_tangent(ring: &Path, from: usize, forward: bool) -> [f64; 2] {
    let n = ring.len();
    let mut walked = 0.0;
    let mut tip = from;
    loop {
        let next = if forward {
            (tip + 1) % n
        } else {
            (tip + n - 1) % n
        };
        if next == from {
            break;
        }
        let step = (ring[next][0] - ring[tip][0]).hypot(ring[next][1] - ring[tip][1]);
        if walked + step > 3.0 {
            break;
        }
        walked += step;
        tip = next;
    }
    let direction = if forward {
        sub(ring[tip], ring[from])
    } else {
        sub(ring[from], ring[tip])
    };
    normalize_mouth_direction(direction).unwrap_or_else(|| {
        let other = if forward {
            (from + 1) % n
        } else {
            (from + n - 1) % n
        };
        let fallback = if forward {
            sub(ring[other], ring[from])
        } else {
            sub(ring[from], ring[other])
        };
        normalize_mouth_direction(fallback).unwrap_or([1.0, 0.0])
    })
}

fn normalize_mouth_direction(direction: [f64; 2]) -> Option<[f64; 2]> {
    let length = direction[0].hypot(direction[1]);
    (length > 1e-9).then(|| [direction[0] / length, direction[1] / length])
}

/// Gap polygon: the pocket chain closed by a straight tangent chord across the mouth
/// (Cohesive + Bevel fill and the listed gap region for every style).
fn mouth_gap_ring(ring: &Path, mouth: &GapMouth) -> Path {
    let n = ring.len();
    let mut gap = Path::with_capacity(n);
    gap.push(ring[mouth.start]);
    gap.extend(
        pocket_indices(n, mouth.start, mouth.end)
            .iter()
            .map(|&i| ring[i]),
    );
    gap.push(ring[mouth.end]);
    gap
}

/// G1 tangent-continuous cubic bridge across the mouth (Cohesive + Round), sampled to
/// chord-error tolerance. Handles shrink until the curve stays valid, simple and clear
/// of raw geometry; falls back to a straight chord when it cannot.
fn bezier_fill(ring: &Path, mouth: &GapMouth, raw_rings: &[(&Path, [f64; 4])]) -> Path {
    let a = ring[mouth.start];
    let b = ring[mouth.end];
    let pocket: Path = pocket_indices(ring.len(), mouth.start, mouth.end)
        .iter()
        .map(|&i| ring[i])
        .collect();
    let mut handle = mouth.span / 3.0;
    for _ in 0..4 {
        let c1 = [
            a[0] + mouth.tan_in[0] * handle,
            a[1] + mouth.tan_in[1] * handle,
        ];
        let c2 = [
            b[0] - mouth.tan_out[0] * handle,
            b[1] - mouth.tan_out[1] * handle,
        ];
        let mut bridge = vec![a];
        sample_cubic(a, c1, c2, b, MAX_CHORD_ERROR_MM, 0, &mut bridge);
        if bridge_bulge_bounded(&bridge, a, b, mouth.span, &pocket)
            && bridge_clear_of_raw(&bridge, raw_rings)
        {
            let mut fill = bridge;
            fill.extend(pocket.iter().rev().copied());
            if fill.len() >= 3 && simple(&fill) && path_signed_area(&fill).abs() > 1e-6 {
                return fill;
            }
        }
        handle *= 0.5;
    }
    mouth_gap_ring(ring, mouth)
}

/// Largest outward bulge past the mouth chord, as a fraction of the span, that a Round
/// fill may add. Splayed mouths with diverging tangents otherwise balloon the curve
/// into open space; handles shrink (or fall back to the chord) instead.
const MAX_BRIDGE_BULGE_RATIO: f64 = 0.25;

/// Whether every bridge sample stays within the allowed bulge on the side of the chord
/// opposite the pocket.
fn bridge_bulge_bounded(bridge: &Path, a: [f64; 2], b: [f64; 2], span: f64, pocket: &Path) -> bool {
    if span <= 1e-9 {
        return true;
    }
    let chord = sub(b, a);
    let side = |p: [f64; 2]| cross(chord, sub(p, a)) / span;
    // The pocket's deepest vertex fixes which side of the chord is inward.
    let inward = pocket
        .iter()
        .map(|&p| side(p))
        .max_by(|x, y| x.abs().total_cmp(&y.abs()))
        .unwrap_or(0.0)
        .signum();
    if inward == 0.0 {
        return true;
    }
    let limit = span * MAX_BRIDGE_BULGE_RATIO;
    bridge.iter().all(|&p| -side(p) * inward <= limit)
}

/// Along-bridge distance (mm) from an endpoint inside which the tangent-departure
/// wedge may hug the raw boundary; shared endpoints keep that union clean.
const BRIDGE_WEDGE_MM: f64 = 0.5;
/// Minimum raw-boundary separation (mm) for bridge samples past the wedge. A bridge
/// hugging raw edges within float noise breaks union topology (sliver folds); samples
/// that cannot separate force handle shrinkage or a chord fallback.
const BRIDGE_SEPARATION_MM: f64 = 0.01;

/// Whether the bridge stays clear of the raw material: interior samples must stay out
/// of the material, and samples past the endpoint wedges must additionally separate
/// decisively from the raw boundary instead of hugging it.
fn bridge_clear_of_raw(bridge: &Path, raw_rings: &[(&Path, [f64; 4])]) -> bool {
    if bridge.len() < 3 {
        return true;
    }
    let mut lengths = Vec::with_capacity(bridge.len());
    lengths.push(0.0);
    for pair in bridge.windows(2) {
        let step = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
        lengths.push(lengths[lengths.len() - 1] + step);
    }
    let total = lengths[lengths.len() - 1];
    for (offset, sample) in bridge[1..bridge.len() - 1].iter().enumerate() {
        let along = lengths[offset + 1];
        let separation = min_raw_distance(*sample, raw_rings);
        if along.min(total - along) < BRIDGE_WEDGE_MM {
            if separation > ON_RAW_BOUNDARY_TOL_MM && inside_any_raw(*sample, raw_rings) {
                return false;
            }
        } else if separation < BRIDGE_SEPARATION_MM || inside_any_raw(*sample, raw_rings) {
            return false;
        }
    }
    true
}

/// Minimum distance from `p` to any raw ring edge.
fn min_raw_distance(p: [f64; 2], raw_rings: &[(&Path, [f64; 4])]) -> f64 {
    raw_rings
        .iter()
        .flat_map(|(ring, _)| {
            (0..ring.len()).map(|i| distance(p, ring[i], ring[(i + 1) % ring.len()]))
        })
        .fold(f64::INFINITY, f64::min)
}

/// Appends cubic samples (interior plus `p3`; `out` already ends with `p0`) until each
/// segment's chord error fits `tolerance`, subdividing at most eight levels deep.
fn sample_cubic(
    p0: [f64; 2],
    c1: [f64; 2],
    c2: [f64; 2],
    p3: [f64; 2],
    tolerance: f64,
    depth: usize,
    out: &mut Path,
) {
    let chord = sub(p3, p0);
    let length = chord[0].hypot(chord[1]);
    let deviation = if length > 1e-9 {
        (cross(chord, sub(c1, p0)).abs() / length).max(cross(chord, sub(c2, p0)).abs() / length)
    } else {
        sub(c1, p0)[0]
            .hypot(sub(c1, p0)[1])
            .max(sub(c2, p0)[0].hypot(sub(c2, p0)[1]))
    };
    if depth >= 8 || deviation <= tolerance {
        out.push(p3);
        return;
    }
    let l1 = [(p0[0] + c1[0]) / 2.0, (p0[1] + c1[1]) / 2.0];
    let mid = [(c1[0] + c2[0]) / 2.0, (c1[1] + c2[1]) / 2.0];
    let r2 = [(c2[0] + p3[0]) / 2.0, (c2[1] + p3[1]) / 2.0];
    let l2 = [(l1[0] + mid[0]) / 2.0, (l1[1] + mid[1]) / 2.0];
    let r1 = [(mid[0] + r2[0]) / 2.0, (mid[1] + r2[1]) / 2.0];
    let split = [(l2[0] + r1[0]) / 2.0, (l2[1] + r1[1]) / 2.0];
    sample_cubic(p0, l1, l2, split, tolerance, depth + 1, out);
    sample_cubic(split, r1, r2, p3, tolerance, depth + 1, out);
}

struct ClosedAnalysis {
    /// Canonical base frame repair detects and unions in.
    base: Shapes,
    /// Accepted-shape candidates as `(gap ring, fill polygon, mouth span)`.
    candidates: Vec<(Path, Path, f64)>,
    rejected: Vec<Path>,
}

/// Canonical repair frame: strip collinear intermediates (overlay segmentation of
/// mirrored inputs differs along straight edges), then subdivide long edges into
/// equal parts so partial V-notch mouths can open mid-edge. Repair detects AND unions
/// in this frame so fill pocket edges share raw vertices bit-exactly; mixing frames
/// leaves micron slivers that break union topology.
fn canonical_base(shapes: &Shapes) -> Shapes {
    shapes
        .iter()
        .map(|shape| {
            shape
                .iter()
                .map(|ring| {
                    let cleaned = clean_ring(ring, DEDUP_TOL_MM);
                    let canonical = if cleaned.len() >= 3 {
                        cleaned
                    } else {
                        ring.clone()
                    };
                    subdivide_ring(&canonical)
                })
                .collect()
        })
        .collect()
}

fn closed_candidates(
    shapes: &Shapes,
    settings: &OutlineRepairSettings,
) -> Result<ClosedAnalysis, String> {
    if settings.maximum_gap_span <= 0.0 || shapes.is_empty() {
        return Ok(ClosedAnalysis {
            base: shapes.clone(),
            candidates: vec![],
            rejected: vec![],
        });
    }
    let base = canonical_base(shapes);
    let raw_rings: Vec<(&Path, [f64; 4])> = base
        .iter()
        .filter_map(|shape| shape.first().map(|ring| (ring, path_bounds(ring))))
        .collect();

    let mut candidates: Vec<(Path, Path, f64, f64)> = Vec::new();
    let mut rejected: Vec<Path> = Vec::new();
    for &(ring, _) in &raw_rings {
        let mouths = detect_mouths(ring, &raw_rings, settings);
        for cluster in cluster_mouths(ring.len(), &mouths) {
            let turn = cluster
                .iter()
                .map(|&i| mouths[i].raw_turn_rad)
                .fold(0.0, f64::max);
            let depth = cluster.iter().map(|&i| mouths[i].depth).fold(0.0, f64::max);
            let span = cluster.iter().map(|&i| mouths[i].span).fold(0.0, f64::max);
            let rings: Vec<Path> = cluster
                .iter()
                .map(|&i| mouth_gap_ring(ring, &mouths[i]))
                .collect();
            let Some(unioned) = union_cluster_outer(&rings) else {
                continue;
            };
            let gap_ring = restitch_fill_to_base(&unioned, ring);
            let area = path_signed_area(&gap_ring).abs();
            // Stepped style preserves open stair-steps (~90° single-turn L-steps) and shallow
            // recesses, while still filling true enclosed pockets/slots (~180° U-pockets).
            if settings.style == OutlineCleanupStyle::Stepped && (turn < 2.2 || depth < span * 0.25)
            {
                rejected.push(gap_ring);
                continue;
            }
            let fill = if settings.style == OutlineCleanupStyle::Cohesive
                && settings.gap_join == OutlineGapJoin::Round
            {
                let fills: Vec<Path> = cluster
                    .iter()
                    .map(|&i| bezier_fill(ring, &mouths[i], &raw_rings))
                    .collect();
                union_cluster_outer(&fills)
                    .map(|unioned| restitch_fill_to_base(&unioned, ring))
                    .unwrap_or_else(|| gap_ring.clone())
            } else {
                gap_ring.clone()
            };
            candidates.push((gap_ring, fill, span, area));
        }
    }
    // Larger gaps first with deterministic tie-breaking by discovery order.
    let mut indexed = candidates.into_iter().enumerate().collect::<Vec<_>>();
    indexed.sort_unstable_by(|(ai, (_, _, _, area_a)), (bi, (_, _, _, area_b))| {
        area_b.total_cmp(area_a).then_with(|| ai.cmp(bi))
    });
    Ok(ClosedAnalysis {
        base,
        candidates: indexed
            .into_iter()
            .map(|(_, (path, fill, span, _))| (path, fill, span))
            .collect(),
        rejected,
    })
}

pub(super) fn repair(
    doc: &ProjectDoc,
    feature: &str,
    shapes: &mut Shapes,
    settings: &OutlineRepairSettings,
    envelopes: &[(&str, Shapes)],
    port_keepouts: &[Path],
) -> Result<Vec<OutlineGap>, String> {
    let protected: Vec<Path> = settings
        .keep_gaps
        .iter()
        .map(|gap| {
            check_persisted_path_size(gap.points.len())?;
            let path = gap
                .points
                .iter()
                .map(|p| outline_controls::point(doc, p).map(point))
                .collect::<Result<Path, _>>()?;
            if !persisted_simple(&path)? {
                return Err(format!(
                    "Protected gap {} no longer has a valid source region",
                    gap.id
                ));
            }
            Ok(path)
        })
        .collect::<Result<_, String>>()?;
    let ClosedAnalysis {
        base,
        candidates,
        mut rejected,
    } = closed_candidates(shapes, settings)?;
    // Unify on the canonical detection frame so fill pocket edges share raw vertices
    // bit-exactly; unioning into the un-subdivided originals leaves micron slivers.
    *shapes = base;
    let indexed_envelopes = index_envelopes(envelopes);
    let protected_bounds: Vec<[f64; 4]> = protected.iter().map(path_bounds).collect();
    let keepout_bounds: Vec<[f64; 4]> = port_keepouts.iter().map(path_bounds).collect();
    let mut gaps = Vec::with_capacity(candidates.len());
    let mut accepted_fills: Vec<Path> = Vec::new();
    for (path, fill, span) in candidates {
        let points: Vec<_> = path
            .iter()
            .map(|p| control_indexed(doc, *p, &indexed_envelopes))
            .collect();
        let id = identity(&format!("{feature}:gap"), &points);
        let protected_ids: Vec<_> = settings
            .keep_gaps
            .iter()
            .zip(protected.iter().zip(&protected_bounds))
            .filter(|(gap, (p, pb))| gap.id == id || overlaps(&path, p, pb))
            .map(|(gap, _)| gap.id.clone())
            .collect();
        let keep = !protected_ids.is_empty();
        gaps.push(OutlineGap {
            id,
            feature_id: feature.into(),
            span: snap(span),
            points,
            protected: keep,
            protected_ids,
        });
        // A fill must never close the opening in front of a flush port. The whole mouth
        // stays open: carving only the port-width strip out of the fill would leave thin
        // slots beside it that no plate or case can be cut around.
        let blocks_port = port_keepouts
            .iter()
            .zip(&keepout_bounds)
            .any(|(keepout, kb)| overlaps(&fill, keepout, kb));
        if blocks_port {
            // Dropped outright rather than cut back out like a kept gap: every fill that
            // reaches a keepout is dropped, so no other fill can cover the port either.
            continue;
        }
        if settings.enabled && !keep {
            accepted_fills.push(fill);
        } else {
            rejected.push(fill);
        }
    }
    if settings.enabled && !accepted_fills.is_empty() {
        // Fills share their pocket edges bit-exactly with the raw rings, so they union
        // with zero seams and need no closing clamp; only rejected/kept gap regions are
        // cut back out (slightly padded so a kept gap reopens cleanly).
        let mut fill_body: Shapes = accepted_fills.into_iter().map(|path| vec![path]).collect();
        if !rejected.is_empty() {
            let cut_style = OutlineStyle::new(0.02).line_join(LineJoin::Miter(0.1));
            let rejected_shapes: Shapes = rejected.into_iter().map(|path| vec![path]).collect();
            let unfilled = rejected_shapes
                .outline_fixed_scale(&cut_style, SCALE)
                .unwrap_or(rejected_shapes);
            // NonZero: accepted fills (and rejected regions) may overlap one another, and
            // EvenOdd would turn every overlap into a hole and leave slivers in the union.
            fill_body = fill_body.overlay(&unfilled, OverlayRule::Difference, FillRule::NonZero);
        }
        if !fill_body.is_empty() {
            *shapes = shapes.overlay(&fill_body, OverlayRule::Union, FillRule::NonZero);
            for shape in shapes.iter_mut() {
                shape.truncate(1);
                if let Some(outer) = shape.first_mut() {
                    let cleaned = clean_repaired_ring(outer);
                    if cleaned.len() >= 3 {
                        *outer = cleaned;
                    }
                }
            }
        }
    }
    if !protected.is_empty() {
        let to_cut: Shapes = protected.into_iter().map(|path| vec![path]).collect();
        *shapes = shapes.overlay(&to_cut, OverlayRule::Difference, FillRule::EvenOdd);
    }
    // Strip the detection frame's equal subdivision (and any overlay collinear points)
    // so callers that finish corners directly never see sub-2 mm edges throttling
    // their fillets. Canonical cleaning keeps the result mirror-covariant.
    for ring in shapes.iter_mut().flatten() {
        let cleaned = clean_ring(ring, DEDUP_TOL_MM);
        if cleaned.len() >= 3 {
            *ring = cleaned;
        }
    }
    Ok(gaps)
}

#[cfg(test)]
mod cohesive_tests {
    use super::super::finish;
    use super::*;

    /// U-notch 12 wide, 10 deep on the top edge (CCW).
    fn u_notch() -> Path {
        vec![
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 30.0],
            [26.0, 30.0],
            [26.0, 20.0],
            [14.0, 20.0],
            [14.0, 30.0],
            [0.0, 30.0],
        ]
    }

    /// Open L stair-step 10 wide, 6 deep (CCW): a single ~90° turn.
    fn stair_step() -> Path {
        vec![
            [0.0, 0.0],
            [16.0, 0.0],
            [16.0, 30.0],
            [10.0, 30.0],
            [10.0, 24.0],
            [0.0, 24.0],
        ]
    }

    fn repair_settings(
        style: OutlineCleanupStyle,
        gap_join: OutlineGapJoin,
    ) -> OutlineRepairSettings {
        OutlineRepairSettings {
            style,
            gap_join,
            ..Default::default()
        }
    }

    fn repaired(
        ring: &Path,
        style: OutlineCleanupStyle,
        gap_join: OutlineGapJoin,
    ) -> (Shapes, Vec<OutlineGap>) {
        let doc = ProjectDoc::empty("case", "Case");
        let mut shapes: Shapes = vec![vec![ring.clone()]];
        let gaps = repair(
            &doc,
            "edge",
            &mut shapes,
            &repair_settings(style, gap_join),
            &[],
            &[],
        )
        .unwrap();
        (shapes, gaps)
    }

    /// Mirror across the vertical line `x = axis`, restoring CCW winding.
    fn mirror_x(ring: &Path, axis: f64) -> Path {
        let mut mirrored: Path = ring.iter().map(|&[x, y]| [2.0 * axis - x, y]).collect();
        mirrored.reverse();
        mirrored
    }

    /// Rotate a ring to start at its lexicographically smallest vertex.
    fn canonical_start(ring: &Path) -> Path {
        let mut best = 0;
        for i in 1..ring.len() {
            if coord_less(ring[i], ring[best]) {
                best = i;
            }
        }
        ring.iter()
            .cycle()
            .skip(best)
            .take(ring.len())
            .copied()
            .collect()
    }

    /// Maximum index-wise deviation after canonical starts; rings must share winding.
    fn ring_deviation(a: &Path, b: &Path) -> f64 {
        assert_eq!(a.len(), b.len(), "rings must share vertex counts");
        let (a, b) = (canonical_start(a), canonical_start(b));
        a.iter()
            .zip(b.iter())
            .map(|(p, q)| (p[0] - q[0]).hypot(p[1] - q[1]))
            .fold(0.0, f64::max)
    }

    /// Unsigned turning angle at `curr` between its neighbors.
    fn turn_angle(prev: [f64; 2], curr: [f64; 2], next: [f64; 2]) -> f64 {
        let u = sub(curr, prev);
        let v = sub(next, curr);
        let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
        if lu < 1e-12 || lv < 1e-12 {
            return 0.0;
        }
        ((u[0] * v[0] + u[1] * v[1]) / (lu * lv))
            .clamp(-1.0, 1.0)
            .acos()
    }

    #[test]
    fn bezier_bridge_is_g1_and_smooth_across_an_oblique_mouth() {
        let ring = stair_step();
        let bounds = path_bounds(&ring);
        // Mouth from the step nose (10, 30) to the lower wall (0, 24): the arriving
        // tangent runs along the top edge while the leaving tangent runs down the
        // wall, so the bridge must curve instead of collapsing to the chord.
        let mouth = GapMouth {
            span: 10.0f64.hypot(6.0),
            depth: 5.0,
            raw_turn_rad: 1.57,
            start: 3,
            end: 5,
            tan_in: [-1.0, 0.0],
            tan_out: [0.0, -1.0],
        };
        let fill = bezier_fill(&ring, &mouth, &[(&ring, bounds)]);
        let end = fill
            .iter()
            .position(|&p| (p[0] - ring[5][0]).hypot(p[1] - ring[5][1]) < 1e-9)
            .unwrap();
        let bridge = &fill[..=end];
        assert!(bridge.len() >= 4, "the curve must sample interior points");
        // G1 continuity: the first and last bridge segments leave along the raw tangents.
        let first = sub(bridge[1], bridge[0]);
        let last = sub(bridge[end], bridge[end - 1]);
        let angle = |u: [f64; 2], v: [f64; 2]| {
            ((u[0] * v[0] + u[1] * v[1]) / (u[0].hypot(u[1]) * v[0].hypot(v[1])))
                .clamp(-1.0, 1.0)
                .acos()
        };
        assert!(
            angle(first, mouth.tan_in) < 0.2,
            "entry must be tangent-continuous"
        );
        assert!(
            angle(last, mouth.tan_out) < 0.2,
            "exit must be tangent-continuous"
        );
        // Smooth and genuinely curved: small turns with real chord deviation.
        let mut max_turn = 0.0f64;
        for window in bridge.windows(3) {
            max_turn = max_turn.max(turn_angle(window[0], window[1], window[2]));
        }
        assert!(max_turn < 0.6, "bridge must not kink (turn {max_turn})");
        let bulge = bridge
            .iter()
            .map(|&p| distance(p, ring[3], ring[5]))
            .fold(0.0, f64::max);
        assert!(bulge > 0.05, "the bridge must curve off the chord");
        assert!(simple(&fill), "the fill must stay a simple polygon");
    }

    #[test]
    fn cohesive_round_repairs_mirror_exact() {
        for ring in [u_notch(), stair_step()] {
            let axis = if ring[1][0] > 20.0 { 20.0 } else { 8.0 };
            let (left, left_gaps) =
                repaired(&ring, OutlineCleanupStyle::Cohesive, OutlineGapJoin::Round);
            let (right, _) = repaired(
                &mirror_x(&ring, axis),
                OutlineCleanupStyle::Cohesive,
                OutlineGapJoin::Round,
            );
            assert!(!left_gaps.is_empty(), "the notch must report a gap");
            let deviation = ring_deviation(&left[0][0], &mirror_x(&right[0][0], axis));
            assert!(
                deviation < 1e-6,
                "round repairs must mirror exactly ({deviation})"
            );
            assert!(simple(&left[0][0]) && simple(&right[0][0]));
        }
    }

    #[test]
    fn cohesive_bevel_bridges_straight_chords_and_mirrors_exact() {
        let ring = u_notch();
        let (shapes, gaps) = repaired(&ring, OutlineCleanupStyle::Cohesive, OutlineGapJoin::Bevel);
        assert!(!gaps.is_empty(), "the notch must report a gap");
        let outer = &shapes[0][0];
        // The notch fills ...
        assert!(path_contains(outer, [20.0, 25.0]));
        // ... with a straight chord: no sampled curve vertices off the base ring.
        let base = canonical_base(&vec![vec![ring.clone()]]);
        for p in outer {
            assert!(
                base[0][0]
                    .iter()
                    .any(|b| (p[0] - b[0]).hypot(p[1] - b[1]) < 1e-6),
                "bevel must add no off-base vertices ({p:?})"
            );
        }
        let (mirrored, _) = repaired(
            &mirror_x(&ring, 20.0),
            OutlineCleanupStyle::Cohesive,
            OutlineGapJoin::Bevel,
        );
        let deviation = ring_deviation(outer, &mirror_x(&mirrored[0][0], 20.0));
        assert!(
            deviation < 1e-6,
            "bevel repairs must mirror exactly ({deviation})"
        );
    }

    #[test]
    fn bevel_chord_corners_fillet_uniformly_on_mirrored_halves() {
        let ring = stair_step();
        let (left_shapes, _) =
            repaired(&ring, OutlineCleanupStyle::Cohesive, OutlineGapJoin::Bevel);
        let (right_shapes, _) = repaired(
            &mirror_x(&ring, 8.0),
            OutlineCleanupStyle::Cohesive,
            OutlineGapJoin::Bevel,
        );
        let settings = OutlineSettings {
            corners: CornerStyle::Fillet,
            ..Default::default()
        };
        let (left_done, left_reduced, _) = finish(left_shapes, &settings, &[]).unwrap();
        let (right_done, right_reduced, _) = finish(right_shapes, &settings, &[]).unwrap();
        match (left_reduced, right_reduced) {
            (None, None) => {}
            (Some(a), Some(b)) => assert!(
                (a.actual - b.actual).abs() < 1e-9,
                "corner throttling must never be one-sided ({a:?} vs {b:?})"
            ),
            other => panic!("corner throttling must never be one-sided ({other:?})"),
        }
        let deviation = ring_deviation(&left_done[0][0], &mirror_x(&right_done[0][0], 8.0));
        assert!(
            deviation < 0.002,
            "finished halves must match ({deviation})"
        );
    }

    #[test]
    fn repair_without_fills_keeps_full_corner_fillets() {
        let rect: Path = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]];
        let (shapes, gaps) = repaired(&rect, OutlineCleanupStyle::Cohesive, OutlineGapJoin::Round);
        assert!(gaps.is_empty());
        assert_eq!(
            shapes,
            vec![vec![rect]],
            "no detection subdivision may leak"
        );
        let settings = OutlineSettings {
            corners: CornerStyle::Fillet,
            size: 2.0,
            ..Default::default()
        };
        let (_, reduced, _) = finish(shapes, &settings, &[]).unwrap();
        assert_eq!(reduced, None, "2 mm fillets must fit the 30 mm edges");
    }

    #[test]
    fn port_keepouts_keep_the_mouth_in_front_of_a_flush_port_open() {
        // A port flush with the notch floor (y = 20) faces up into the notch.
        let keepout: Path = vec![[18.0, 20.0], [22.0, 20.0], [22.0, 60.0], [18.0, 60.0]];
        let doc = ProjectDoc::empty("case", "Case");
        let mut shapes: Shapes = vec![vec![u_notch()]];
        let settings = repair_settings(OutlineCleanupStyle::Cohesive, OutlineGapJoin::Bevel);
        let gaps = repair(&doc, "edge", &mut shapes, &settings, &[], &[keepout]).unwrap();
        assert!(!gaps.is_empty(), "the notch is still detected and listed");
        let outer = &shapes[0][0];
        for point in [[20.0, 25.0], [16.0, 25.0]] {
            assert!(
                !path_contains(outer, point),
                "the whole mouth in front of the port stays open, with no slot beside it"
            );
        }
        // A keepout elsewhere leaves the notch fill alone.
        let far: Path = vec![[80.0, 20.0], [84.0, 20.0], [84.0, 60.0], [80.0, 60.0]];
        let mut shapes: Shapes = vec![vec![u_notch()]];
        repair(&doc, "edge", &mut shapes, &settings, &[], &[far]).unwrap();
        assert!(path_contains(&shapes[0][0], [20.0, 25.0]));
    }

    #[test]
    fn stepped_preserves_open_stairs_but_fills_u_pockets() {
        let (shapes, gaps) = repaired(
            &stair_step(),
            OutlineCleanupStyle::Stepped,
            OutlineGapJoin::Round,
        );
        // Rejected open steps are preserved structurally, never listed as gaps.
        assert!(gaps.is_empty(), "open steps list no gaps under stepped");
        // ... and returned without the detection frame's 2 mm subdivision, which would
        // otherwise throttle every corner fillet of callers that finish directly.
        assert_eq!(
            shapes,
            vec![vec![stair_step()]],
            "stepped must leave open stair-steps unfilled and unsubdivided"
        );
        let (filled, _) = repaired(
            &u_notch(),
            OutlineCleanupStyle::Stepped,
            OutlineGapJoin::Round,
        );
        assert!(
            path_contains(&filled[0][0], [20.0, 25.0]),
            "stepped must still fill enclosed U-pockets"
        );
    }

    #[test]
    fn clean_ring_is_start_and_winding_independent() {
        let faceted: Path = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [5.05, 10.0],
            [5.0, 10.004],
            [0.0, 10.0],
        ];
        let expected = clean_ring(&faceted, 0.35);
        assert_eq!(expected.len(), 4, "the seam micro-facet must go");
        let mut rotated = faceted.clone();
        rotated.rotate_left(3);
        assert_eq!(
            canonical_start(&clean_ring(&rotated, 0.35)),
            canonical_start(&expected)
        );
        let mut reversed = faceted;
        reversed.reverse();
        let mut cleaned_reversed = clean_ring(&reversed, 0.35);
        cleaned_reversed.reverse();
        assert_eq!(
            canonical_start(&cleaned_reversed),
            canonical_start(&expected)
        );
    }

    #[test]
    fn restitch_restores_exact_base_tessellation() {
        let base: Path = vec![
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 30.0],
            [30.0, 30.0],
            [25.0, 30.0],
            [20.0, 30.0],
            [15.0, 30.0],
            [10.0, 30.0],
            [0.0, 30.0],
        ];
        // A cluster-union fill whose pocket edge merged the intermediates and drifted
        // by float noise, plus a bridge the stitch must leave untouched.
        let fill: Path = vec![
            [10.0 + 1e-10, 30.0],
            [20.0 - 1e-10, 30.0],
            [30.0, 30.0 + 1e-10],
            [30.0, 24.0],
            [10.0, 24.0],
        ];
        assert_eq!(
            restitch_fill_to_base(&fill, &base),
            vec![
                [10.0, 30.0],
                [15.0, 30.0],
                [20.0, 30.0],
                [25.0, 30.0],
                [30.0, 30.0],
                [30.0, 24.0],
                [10.0, 24.0],
            ]
        );
        // A pure bridge polygon with no base vertices passes through verbatim.
        let bridge: Path = vec![[11.0, 29.0], [29.0, 29.0], [20.0, 25.0]];
        assert_eq!(restitch_fill_to_base(&bridge, &base), bridge);
    }
}
