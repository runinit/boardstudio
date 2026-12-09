//! Automatic gap repair using morphological closing (`offset(+R)` → `offset(-R)`).
//!
//! Closing fills concave pockets, corner-to-edge recesses, oblique thumb-cluster valleys,
//! and bridge V-notches up to `maximum_gap_span` without expanding the outer boundary.
//! `Difference(closed, raw)` yields individual candidate gap polygons so users can
//! selectively reopen/protect any gap via `keep_gaps`.
use super::path_bounds;
use crate::geometry2d::{
    FloatPath as Path, FloatShapes as Shapes, SCALE, check_persisted_path_size,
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

/// Arc discretization step (radians) for rounded morphological closing (~7 segments per 90°).
const CLOSING_ROUND_STEP_RAD: f64 = 0.22;
/// Minimum area (mm²) for a closed difference component to count as a real gap rather than
/// a sub-pixel discretization sliver at an outer corner.
const MIN_GAP_AREA_MM2: f64 = 0.05;
/// Minimum recess depth (mm) to distinguish real notches/steps from outer-corner arc slivers.
const MIN_GAP_DEPTH_MM: f64 = 0.2;
/// Tolerance (mm) for classifying whether a pocket edge lies on the original raw boundary.
const ON_RAW_BOUNDARY_TOL_MM: f64 = 0.03;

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

pub(super) fn bridge_metadata(
    doc: &ProjectDoc,
    feature: &str,
    authored: Option<&str>,
    width: f64,
    path: &Path,
    ends: &[Vec2],
    envelopes: &[(&str, Shapes)],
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
    OutlineBridge {
        id: authored
            .map(|id| format!("{feature}:bridge:{id}"))
            .unwrap_or_else(|| identity(&format!("{feature}:bridge"), &controls)),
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

/// Clean snapped ring: snap coordinates, remove consecutive micro-edges and collinear points.
/// Removes sub-`min_edge_mm` micro-edges/jaggies left when clipping or unioning morphological
/// closings back onto slanted or orthogonal original edges, while keeping `simple` geometry.
pub(crate) fn clean_ring(raw: &Path, min_edge_mm: f64) -> Path {
    let mut pts: Path = raw.iter().map(|&[x, y]| [snap(x), snap(y)]).collect();
    let dedup_tol = 0.01;
    for _ in 0..8 {
        let mut deduped: Path = Vec::with_capacity(pts.len());
        for pt in pts {
            if let Some(&last) = deduped.last()
                && (pt[0] - last[0]).hypot(pt[1] - last[1]) < dedup_tol
            {
                continue;
            }
            deduped.push(pt);
        }
        while deduped.len() > 3 {
            let first = deduped[0];
            let last = deduped[deduped.len() - 1];
            if (first[0] - last[0]).hypot(first[1] - last[1]) < dedup_tol {
                deduped.pop();
            } else {
                break;
            }
        }
        if deduped.len() < 4 {
            return deduped;
        }
        let n = deduped.len();
        let mut out = Vec::with_capacity(n);
        let mut changed = false;
        let mut i = 0;
        while i < n {
            let prev = *out.last().unwrap_or(&deduped[(i + n - 1) % n]);
            let curr = deduped[i];
            let next = deduped[(i + 1) % n];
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
            let micro_sliver = min_edge_mm > dedup_tol
                && lu.min(lv) < min_edge_mm
                && (perp <= 0.12 || (dot < 0.0 && chord_len < min_edge_mm * 1.5 && perp <= 0.25));
            if forward_collinear || micro_sliver {
                // Skip only one vertex at a time if removing two in a row would skip a corner.
                if micro_sliver && i + 1 < n {
                    let next2 = deduped[(i + 2) % n];
                    let next_chord = sub(next2, curr);
                    let next_len = next_chord[0].hypot(next_chord[1]);
                    let next_perp = if next_len > 1e-9 {
                        cross(next_chord, v).abs() / next_len
                    } else {
                        0.0
                    };
                    if lv < min_edge_mm && next_perp < perp {
                        out.push(curr);
                        i += 1;
                        continue;
                    }
                }
                changed = true;
                i += 1;
                continue;
            }
            out.push(curr);
            i += 1;
        }
        if out.len() < 3 || (min_edge_mm > dedup_tol && !simple(&out)) {
            return deduped;
        }
        pts = out;
        if !changed {
            break;
        }
    }
    pts
}

fn clean_repaired_ring(raw: &Path) -> Path {
    clean_ring(raw, 0.35)
}

fn simplify_gap_ring(raw: &Path) -> Path {
    let mut pts: Path = raw.iter().map(|&[x, y]| [snap(x), snap(y)]).collect();
    pts.dedup();
    if pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 3 {
        return pts;
    }
    let mut out = Vec::with_capacity(pts.len());
    let n = pts.len();
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let curr = pts[i];
        let next = pts[(i + 1) % n];
        let u = sub(curr, prev);
        let v = sub(next, curr);
        let lu = u[0].hypot(u[1]);
        let lv = v[0].hypot(v[1]);
        if lu < 1e-6 || lv < 1e-6 {
            continue;
        }
        // Drop strictly collinear interior vertices along straight segments.
        if cross(u, v).abs() <= 1e-6 * lu * lv && (u[0] * v[0] + u[1] * v[1]) > 0.0 {
            continue;
        }
        out.push(curr);
    }
    out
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

/// Measures a candidate gap polygon's mouth `(span, depth, raw_turn_rad)` relative to
/// the original raw boundary. `raw_turn_rad` is the cumulative turning angle along
/// consecutive raw-boundary edges (~pi/2 for an open 90° stair-step, ~pi for a U-pocket).
/// Returns `None` if the polygon is a tiny discretization sliver with no meaningful mouth.
fn measure_gap_mouth(path: &Path, raw_rings: &[(&Path, [f64; 4])]) -> Option<(f64, f64, f64)> {
    let n = path.len();
    if n < 3 {
        return None;
    }
    let edge_on_raw: Vec<bool> = (0..n)
        .map(|i| {
            let a = path[i];
            let b = path[(i + 1) % n];
            let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            on_raw_boundary(mid, raw_rings)
        })
        .collect();

    let mut signed_raw_turn = 0.0;
    for i in 0..n {
        let next = (i + 1) % n;
        if edge_on_raw[i] && edge_on_raw[next] {
            let u = sub(path[next], path[i]);
            let v = sub(path[(next + 1) % n], path[next]);
            if u[0].hypot(u[1]) > 1e-6 && v[0].hypot(v[1]) > 1e-6 {
                signed_raw_turn += cross(u, v).atan2(u[0] * v[0] + u[1] * v[1]);
            }
        }
    }
    let raw_turn_rad = signed_raw_turn.abs();

    // Find the longest contiguous run of edges NOT on the raw boundary (the closing mouth).
    let first_raw = edge_on_raw.iter().position(|&on| on)?;
    let mut best_run: Option<(usize, usize, f64)> = None;
    let mut idx = 0;
    while idx < n {
        let cur = (first_raw + idx) % n;
        if edge_on_raw[cur] {
            idx += 1;
            continue;
        }
        let run_start = cur;
        let mut run_len = 0;
        let mut arc_len = 0.0;
        while idx < n {
            let e = (first_raw + idx) % n;
            if edge_on_raw[e] {
                break;
            }
            let a = path[e];
            let b = path[(e + 1) % n];
            arc_len += (b[0] - a[0]).hypot(b[1] - a[1]);
            run_len += 1;
            idx += 1;
        }
        let run_end = (run_start + run_len) % n;
        if best_run.is_none_or(|(_, _, best_len)| arc_len > best_len) {
            best_run = Some((run_start, run_end, arc_len));
        }
    }
    let (mouth_start, mouth_end, _) = best_run?;
    let a = path[mouth_start];
    let b = path[mouth_end];
    let chord = sub(b, a);
    let span = chord[0].hypot(chord[1]);
    if span < 0.05 {
        return None;
    }
    let depth = path
        .iter()
        .map(|&p| cross(chord, sub(p, a)).abs() / span)
        .fold(0.0, f64::max);
    Some((span, depth, raw_turn_rad))
}

struct ClosedAnalysis {
    closed: Shapes,
    candidates: Vec<(Path, Path, f64)>,
    rejected: Vec<Path>,
}

fn closed_candidates(
    shapes: &Shapes,
    settings: &OutlineRepairSettings,
) -> Result<ClosedAnalysis, String> {
    if settings.maximum_gap_span <= 0.0 || shapes.is_empty() {
        return Ok(ClosedAnalysis {
            closed: vec![],
            candidates: vec![],
            rejected: vec![],
        });
    }
    let radius = settings.maximum_gap_span / 2.0;
    let dilate_style = OutlineStyle::new(radius).line_join(LineJoin::Round(CLOSING_ROUND_STEP_RAD));
    let dilated = shapes
        .outline_fixed_scale(&dilate_style, SCALE)
        .map_err(|_| "Gap cleanup dilation is outside supported coordinate range")?;
    let erode_join = match settings.gap_join {
        OutlineGapJoin::Round => LineJoin::Round(CLOSING_ROUND_STEP_RAD),
        OutlineGapJoin::Bevel => LineJoin::Bevel,
    };
    let erode_style = OutlineStyle::new(-radius).line_join(erode_join);
    let closed = dilated
        .outline_fixed_scale(&erode_style, SCALE)
        .map_err(|_| "Gap cleanup erosion is outside supported coordinate range")?;
    if closed.is_empty() {
        return Ok(ClosedAnalysis {
            closed,
            candidates: vec![],
            rejected: vec![],
        });
    }
    // Pad `shapes` by 5 µm before taking the difference so ±1 µm rounding along
    // slanted edges cannot attach hairpin slivers to real gap polygons.
    let sliver_pad = OutlineStyle::new(0.005).line_join(LineJoin::Miter(0.1));
    let padded_shapes = shapes
        .outline_fixed_scale(&sliver_pad, SCALE)
        .unwrap_or_else(|_| shapes.clone());
    let diff = closed.overlay(&padded_shapes, OverlayRule::Difference, FillRule::EvenOdd);
    let raw_rings: Vec<(&Path, [f64; 4])> = shapes
        .iter()
        .filter_map(|shape| shape.first().map(|ring| (ring, path_bounds(ring))))
        .collect();

    let mut candidates: Vec<(Path, Path, f64, f64)> = Vec::new();
    let mut rejected: Vec<Path> = Vec::new();
    for shape in diff {
        let Some(outer) = shape.into_iter().next() else {
            continue;
        };
        let path = simplify_gap_ring(&outer);
        if path.len() < 3 {
            continue;
        }
        let area = path_signed_area(&path).abs();
        if area < MIN_GAP_AREA_MM2 {
            continue;
        }
        let Some((span, depth, raw_turn_rad)) = measure_gap_mouth(&path, &raw_rings) else {
            continue;
        };
        if depth < MIN_GAP_DEPTH_MM {
            continue;
        }
        // Stepped style preserves open stair-steps (~90° single-turn L-steps) and shallow
        // recesses, while still filling true enclosed pockets/slots (~180° U-pockets).
        if settings.style == OutlineCleanupStyle::Stepped
            && (raw_turn_rad < 2.2 || depth < span * 0.25)
        {
            rejected.push(outer);
            continue;
        }
        if !simple(&path) {
            rejected.push(outer);
            continue;
        }
        candidates.push((outer, path, span, area));
    }
    // Larger gaps first with deterministic tie-breaking by discovery order.
    let mut indexed = candidates.into_iter().enumerate().collect::<Vec<_>>();
    indexed.sort_unstable_by(|(ai, (_, _, _, area_a)), (bi, (_, _, _, area_b))| {
        area_b.total_cmp(area_a).then_with(|| ai.cmp(bi))
    });
    Ok(ClosedAnalysis {
        closed,
        candidates: indexed
            .into_iter()
            .map(|(_, (outer, path, span, _))| (outer, path, span))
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
        closed,
        candidates,
        mut rejected,
    } = closed_candidates(shapes, settings)?;
    let indexed_envelopes = index_envelopes(envelopes);
    let protected_bounds: Vec<[f64; 4]> = protected.iter().map(path_bounds).collect();
    let mut gaps = Vec::with_capacity(candidates.len());
    let mut accepted_fills: Vec<Path> = Vec::new();
    for (raw_fill, path, span) in candidates {
        let points: Vec<_> = path
            .iter()
            .map(|p| control_indexed(doc, *p, &indexed_envelopes))
            .collect();
        let id = identity(&format!("{feature}:gap"), &points);
        let region = vec![vec![path.clone()]];
        let region_bounds = path_bounds(&path);
        let protected_ids: Vec<_> = settings
            .keep_gaps
            .iter()
            .zip(protected.iter().zip(&protected_bounds))
            .filter(|(gap, (p, pb))| {
                if gap.id == id {
                    return true;
                }
                if region_bounds[2] < pb[0]
                    || pb[2] < region_bounds[0]
                    || region_bounds[3] < pb[1]
                    || pb[3] < region_bounds[1]
                {
                    return false;
                }
                !region
                    .overlay(
                        &vec![vec![(*p).clone()]],
                        OverlayRule::Intersect,
                        FillRule::EvenOdd,
                    )
                    .is_empty()
            })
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
        if settings.enabled && !keep {
            accepted_fills.push(raw_fill);
        } else {
            rejected.push(raw_fill);
        }
    }
    if settings.enabled && !accepted_fills.is_empty() && !closed.is_empty() {
        // Intersect `closed` with a slightly padded mask of only accepted gap fills
        // (excluding rejected/kept gaps and convex-corner discretization slivers) so
        // rotated boundaries keep zero 1-ULP seams without welding bevel/arc garbage.
        let bridge_style = OutlineStyle::new(0.05).line_join(LineJoin::Miter(0.1));
        let accepted_shapes: Shapes = accepted_fills.into_iter().map(|path| vec![path]).collect();
        let fill_mask = accepted_shapes
            .outline_fixed_scale(&bridge_style, SCALE)
            .unwrap_or(accepted_shapes);
        let mut fill_body = closed.overlay(&fill_mask, OverlayRule::Intersect, FillRule::EvenOdd);
        if !rejected.is_empty() {
            let cut_style = OutlineStyle::new(0.02).line_join(LineJoin::Miter(0.1));
            let rejected_shapes: Shapes = rejected.into_iter().map(|path| vec![path]).collect();
            let unfilled = rejected_shapes
                .outline_fixed_scale(&cut_style, SCALE)
                .unwrap_or(rejected_shapes);
            fill_body = fill_body.overlay(&unfilled, OverlayRule::Difference, FillRule::EvenOdd);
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
    Ok(gaps)
}
