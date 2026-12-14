use crate::geometry2d::{
    BooleanOverlayRule, SCALE, aabbs_overlap, check_persisted_path_size, closest_point_on_segment,
    cross, distance, inside_outline, iter_bounds, overlaps, persisted_simple, point_ring_distance,
    points_bounds, polygon_within_contours, winding_step,
};
use crate::model::{Contour, ExactRing, Part, ProjectDoc, RingSegment, Vec2};
use boardstudio_contracts::polygon_contains;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::ShapeType;
use i_overlay::float::overlay::FloatOverlay;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::i_float::{adapter::FloatPointAdapter, float::rect::FloatRect};
use i_overlay::i_shape::source::float::resource::ShapeResource;
use i_overlay::mesh::float::{
    outline::offset::OutlineOffset,
    style::{LineJoin, OutlineStyle},
};

use crate::geometry2d::FloatShapes as Shapes;

/// Signed (shoelace) area of a ring; positive is counter-clockwise.
pub(crate) fn signed_ring_area(path: &[[f64; 2]]) -> f64 {
    let mut sum = 0.0;
    for index in 0..path.len() {
        let [x1, y1] = path[index];
        let [x2, y2] = path[(index + 1) % path.len()];
        sum += x1 * y2 - x2 * y1;
    }
    sum / 2.0
}

/// Return `path` in counter-clockwise order (reversing it when clockwise).
/// Degenerate rings (fewer than 3 points or zero area) are returned unchanged.
pub fn ensure_ccw(path: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if path.len() >= 3 && signed_ring_area(path) < 0.0 {
        path.iter().rev().copied().collect()
    } else {
        path.to_vec()
    }
}

/// Return `path` in clockwise order (reversing it when counter-clockwise).
/// Degenerate rings (fewer than 3 points or zero area) are returned unchanged.
pub fn ensure_cw(path: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if path.len() >= 3 && signed_ring_area(path) > 0.0 {
        path.iter().rev().copied().collect()
    } else {
        path.to_vec()
    }
}

/// Non-zero boolean overlay between any two geometric resources.
///
/// # Invariant (callers MUST guarantee)
/// Every subject and clip shape must be oriented CCW outer / CW hole so each
/// individual shape contributes winding in `{0, 1}` (a simple solid ring is one
/// CCW path; see [`ensure_ccw`]/[`ensure_cw`]). Under `FillRule::NonZero` many
/// such shapes may then be batched into one overlay call and union/intersect
/// correctly even where they overlap. NEVER batch overlapping or arbitrarily
/// oriented polygons here expecting even-odd semantics: use [`crate::geometry2d::overlay`] for
/// unvalidated input.
pub fn overlay_non_zero(
    subject: &impl ShapeResource<[f64; 2]>,
    clip: &impl ShapeResource<[f64; 2]>,
    rule: BooleanOverlayRule,
) -> Vec<Vec<Vec<[f64; 2]>>> {
    subject.overlay(clip, rule.into(), FillRule::NonZero)
}

/// Even-odd overlay on a shared micrometre grid for mating enclosure profiles.
pub fn overlay_fixed_scale(
    subject: &impl ShapeResource<[f64; 2]>,
    clip: &impl ShapeResource<[f64; 2]>,
    rule: BooleanOverlayRule,
) -> Result<Shapes, String> {
    let mut extent: f64 = 0.0;
    let mut capacity = 0;
    for path in subject.iter_paths().chain(clip.iter_paths()) {
        capacity += path.len();
        for &[x, y] in path {
            if !x.is_finite() || !y.is_finite() {
                return Err("Profile overlay contains a non-finite coordinate.".into());
            }
            extent = extent.max(x.abs()).max(y.abs());
        }
    }
    // Fixed scale alone still centres the grid on the input bounds. Every pass
    // must use the same origin as well, so untouched walls have identical bits.
    let bounds = FloatRect::new(-extent, extent, -extent, extent)
        .map_err(|_| format!("Invalid profile overlay bounds at ±{extent} mm."))?;
    let adapter = FloatPointAdapter::<_, i64>::try_with_scale_conservative(bounds, SCALE)
        .map_err(|_| format!("Profile overlay extent ±{extent} mm exceeds the micrometre grid."))?;
    Ok(FloatOverlay::with_adapter(adapter, capacity)
        .unsafe_add_source(subject, ShapeType::Subject)
        .unsafe_add_source(clip, ShapeType::Clip)
        .overlay(rule.into(), FillRule::EvenOdd))
}

/// Offset one path on the shared micrometre grid with the bounded miter policy
/// used by outline validation.
pub fn miter_offset_path(path: &[[f64; 2]], offset: f64) -> Option<Vec<Vec<Vec<[f64; 2]>>>> {
    path.outline_fixed_scale(
        &OutlineStyle::new(offset).line_join(LineJoin::Miter(0.1)),
        SCALE,
    )
    .ok()
}

/// Offset shapes on the shared micrometre grid with the bounded miter policy
/// used by outline validation. Input coordinates use the shared f64 path form.
pub fn miter_offset_shapes(
    shapes: &[Vec<Vec<[f64; 2]>>],
    offset: f64,
) -> Option<Vec<Vec<Vec<[f64; 2]>>>> {
    shapes
        .outline_fixed_scale(
            &OutlineStyle::new(offset).line_join(LineJoin::Miter(0.1)),
            SCALE,
        )
        .ok()
}

pub fn valid_polygon(points: &[Vec2]) -> bool {
    if check_persisted_path_size(points.len()).is_err() {
        return false;
    }
    persisted_simple(
        &points
            .iter()
            .copied()
            .map(crate::geometry2d::quantize_point)
            .collect(),
    )
    .unwrap_or(false)
}

pub fn part_valid(part: &Part, doc: &ProjectDoc) -> bool {
    doc.definitions
        .iter()
        .any(|def| def.id == part.definition_id)
}

/// Chord an [`ExactRing`] into a polygon with at most `chord_error_mm`
/// deviation per arc segment (at least 2 segments per arc).
///
/// Shared by swept-clearance chording (`gasket::internal::motion`, which
/// pads by twice its chord error so inscribed polygons never read as
/// optimistic). Tab solids (`gasket::internal::tabs`) intentionally keep
/// fixed 15° steps and fabrication paths (`outline::fabrication_path`)
/// keep grid-snapped validation, so neither migrates here: their vertex
/// contracts differ and re-chording would shift resolve output.
///
/// Point math mirrors `kicad_source::sexpr::{arc_subdivision_count,
/// sample_arc}` exactly (same count formula, same sample angles, exact
/// stored endpoints) without adding a kernel dependency on kicad-source.
/// The returned polygon drops the closing duplicate like all boolean inputs.
pub fn tessellate_exact_ring(ring: &ExactRing, chord_error_mm: f64) -> Vec<Vec2> {
    use std::f64::consts::TAU;
    let mut from = ring.start;
    let mut points = vec![from];
    for segment in &ring.segments {
        let end = match *segment {
            RingSegment::Line { end } => end,
            RingSegment::Arc { end, center, ccw } => {
                let start = (from.y - center.y).atan2(from.x - center.x);
                let finish = (end.y - center.y).atan2(end.x - center.x);
                let mut sweep = if ccw {
                    (finish - start).rem_euclid(TAU)
                } else {
                    (start - finish).rem_euclid(TAU)
                };
                if sweep < 1e-9 && distance(from, end) < 1e-6 {
                    sweep = TAU;
                }
                let angle = if ccw { sweep } else { -sweep };
                let radius = distance(from, center);
                let step = 2.0
                    * (1.0 - chord_error_mm / radius.max(chord_error_mm))
                        .clamp(-1.0, 1.0)
                        .acos();
                let count = (angle.abs() / step.max(0.001)).ceil().max(2.0) as usize;
                points.extend((1..count).map(|i| {
                    let sample = start + angle * i as f64 / count as f64;
                    Vec2 {
                        x: center.x + radius * sample.cos(),
                        y: center.y + radius * sample.sin(),
                    }
                }));
                end
            }
        };
        points.push(end);
        from = end;
    }
    points.pop();
    points
}

const EXACT_RING_EPS: f64 = 1e-9;
const EXACT_BOUNDARY_EPS: f64 = 1e-10;
const EXACT_ANGLE_EPS: f64 = 1e-11;

fn arc_params(from: Vec2, end: Vec2, center: Vec2, ccw: bool) -> Option<(f64, f64, f64)> {
    use std::f64::consts::TAU;
    let radius = distance(from, center);
    if !radius.is_finite() || radius <= 1e-12 {
        return None;
    }
    let start_ang = (from.y - center.y).atan2(from.x - center.x);
    let finish = (end.y - center.y).atan2(end.x - center.x);
    let mut sweep = if ccw {
        (finish - start_ang).rem_euclid(TAU)
    } else {
        (start_ang - finish).rem_euclid(TAU)
    };
    if sweep < 1e-9 && distance(from, end) < 1e-6 {
        sweep = TAU;
    }
    Some((radius, start_ang, sweep))
}

fn arc_point(center: Vec2, radius: f64, start_ang: f64, ccw: bool, delta: f64) -> Vec2 {
    let theta = if ccw {
        start_ang + delta
    } else {
        start_ang - delta
    };
    Vec2 {
        x: center.x + radius * theta.cos(),
        y: center.y + radius * theta.sin(),
    }
}

fn angle_delta_along_arc(theta: f64, start_ang: f64, ccw: bool) -> f64 {
    use std::f64::consts::TAU;
    if ccw {
        (theta - start_ang).rem_euclid(TAU)
    } else {
        (start_ang - theta).rem_euclid(TAU)
    }
}

fn angle_on_arc(theta: f64, start_ang: f64, sweep: f64, ccw: bool) -> Option<f64> {
    use std::f64::consts::TAU;
    let delta = angle_delta_along_arc(theta, start_ang, ccw);
    if delta <= sweep + EXACT_ANGLE_EPS {
        Some(delta.min(sweep))
    } else if TAU - delta <= EXACT_ANGLE_EPS {
        Some(0.0)
    } else {
        None
    }
}

/// Exact axis-aligned bounding box `(min, max)` of an [`ExactRing`], including
/// any circular arc cardinal extrema.
pub fn exact_ring_bounds(ring: &ExactRing) -> (Vec2, Vec2) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let mut points = vec![ring.start];
    let mut from = ring.start;
    for segment in &ring.segments {
        match *segment {
            RingSegment::Line { end } => {
                points.push(end);
                from = end;
            }
            RingSegment::Arc { end, center, ccw } => {
                points.push(end);
                if let Some((radius, start_ang, sweep)) = arc_params(from, end, center, ccw) {
                    for cardinal in [0.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2] {
                        if let Some(delta) = angle_on_arc(cardinal, start_ang, sweep, ccw) {
                            points.push(arc_point(center, radius, start_ang, ccw, delta));
                        }
                    }
                }
                from = end;
            }
        }
    }
    iter_bounds(points)
}

/// Closest point on `ring` to `p` and its exact Euclidean distance (no chord approximation).
pub fn point_exact_ring_closest(p: Vec2, ring: &ExactRing) -> (f64, Vec2) {
    if ring.segments.is_empty() {
        return (f64::INFINITY, p);
    }
    let mut best_dist = f64::INFINITY;
    let mut best_pt = ring.start;
    let mut consider = |candidate: Vec2| {
        let d = distance(p, candidate);
        if d < best_dist {
            best_dist = d;
            best_pt = candidate;
        }
    };
    let mut from = ring.start;
    for segment in &ring.segments {
        match *segment {
            RingSegment::Line { end } => {
                consider(closest_point_on_segment(p, from, end));
                from = end;
            }
            RingSegment::Arc { end, center, ccw } => {
                consider(from);
                consider(end);
                if let Some((radius, start_ang, sweep)) = arc_params(from, end, center, ccw) {
                    let dx = p.x - center.x;
                    let dy = p.y - center.y;
                    let radial = dx.hypot(dy);
                    if radial > 1e-12 && angle_on_arc(dy.atan2(dx), start_ang, sweep, ccw).is_some()
                    {
                        consider(Vec2 {
                            x: center.x + radius * (dx / radial),
                            y: center.y + radius * (dy / radial),
                        });
                    }
                }
                from = end;
            }
        }
    }
    (best_dist, best_pt)
}

/// Exact minimum Euclidean distance from `p` to any line or circular arc of `ring`.
pub fn point_exact_ring_distance(p: Vec2, ring: &ExactRing) -> f64 {
    point_exact_ring_closest(p, ring).0
}

fn exact_ring_winding_nonzero(ring: &ExactRing, p: Vec2) -> bool {
    use std::f64::consts::{PI, TAU};
    if ring.segments.is_empty() {
        return false;
    }
    let mut winding = 0.0_f64;
    let mut from = ring.start;
    let sub_arc_winding = |a: Vec2, b: Vec2, center: Vec2, radius: f64, ccw: bool| -> f64 {
        let chord_len = distance(a, b);
        let c = cross(a, b, p);
        let dot = (a.x - p.x) * (b.x - p.x) + (a.y - p.y) * (b.y - p.y);
        if chord_len > 1e-12 && c.abs() <= EXACT_ANGLE_EPS * chord_len && dot < 0.0 {
            return if ccw { PI } else { -PI };
        }
        let in_cap = distance(p, center) < radius && if ccw { c < 0.0 } else { c > 0.0 };
        let cap_turn = if in_cap {
            if ccw { TAU } else { -TAU }
        } else {
            0.0
        };
        winding_step(p, a, b) + cap_turn
    };
    for segment in &ring.segments {
        match *segment {
            RingSegment::Line { end } => {
                winding += winding_step(p, from, end);
                from = end;
            }
            RingSegment::Arc { end, center, ccw } => {
                if let Some((radius, start_ang, sweep)) = arc_params(from, end, center, ccw) {
                    // Split > PI arcs into 3 strict minor sub-arcs so each chord never crosses `center`.
                    if sweep > PI {
                        let p1 = arc_point(center, radius, start_ang, ccw, sweep / 3.0);
                        let p2 = arc_point(center, radius, start_ang, ccw, 2.0 * sweep / 3.0);
                        winding += sub_arc_winding(from, p1, center, radius, ccw);
                        winding += sub_arc_winding(p1, p2, center, radius, ccw);
                        winding += sub_arc_winding(p2, end, center, radius, ccw);
                    } else {
                        winding += sub_arc_winding(from, end, center, radius, ccw);
                    }
                } else {
                    winding += winding_step(p, from, end);
                }
                from = end;
            }
        }
    }
    (winding / TAU).round().abs() >= 1.0
}

/// Exact boundary-inclusive point-in-[`ExactRing`] predicate with zero chord error.
pub fn exact_ring_contains(ring: &ExactRing, p: Vec2) -> bool {
    if !p.is_finite() || ring.segments.is_empty() {
        return false;
    }
    if point_exact_ring_distance(p, ring) <= EXACT_BOUNDARY_EPS {
        return true;
    }
    exact_ring_winding_nonzero(ring, p)
}

/// Exact strict interior point-in-[`ExactRing`] predicate (`false` on boundary).
pub fn exact_ring_contains_strict(ring: &ExactRing, p: Vec2) -> bool {
    if !p.is_finite() || ring.segments.is_empty() {
        return false;
    }
    if point_exact_ring_distance(p, ring) <= EXACT_RING_EPS {
        return false;
    }
    exact_ring_winding_nonzero(ring, p)
}

fn segment_segment_param(p0: Vec2, p1: Vec2, q0: Vec2, q1: Vec2) -> Option<f64> {
    let r = Vec2 {
        x: p1.x - p0.x,
        y: p1.y - p0.y,
    };
    let s = Vec2 {
        x: q1.x - q0.x,
        y: q1.y - q0.y,
    };
    let denom = r.x * s.y - r.y * s.x;
    if denom.abs() <= 1e-12 {
        return None;
    }
    let qp = Vec2 {
        x: q0.x - p0.x,
        y: q0.y - p0.y,
    };
    let t = (qp.x * s.y - qp.y * s.x) / denom;
    let u = (qp.x * r.y - qp.y * r.x) / denom;
    (t > 1e-11 && t < 1.0 - 1e-11 && (-1e-11..=1.0 + 1e-11).contains(&u)).then_some(t)
}

fn segment_circle_intersections(p0: Vec2, p1: Vec2, center: Vec2, radius: f64) -> [Option<f64>; 2] {
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let fx = p0.x - center.x;
    let fy = p0.y - center.y;
    let a = dx * dx + dy * dy;
    if a <= 1e-18 {
        return [None, None];
    }
    let b = 2.0 * (fx * dx + fy * dy);
    let c = fx * fx + fy * fy - radius * radius;
    let disc = b * b - 4.0 * a * c;
    if disc < -1e-12 {
        return [None, None];
    }
    let sqrt_d = disc.max(0.0).sqrt();
    let t0 = (-b - sqrt_d) / (2.0 * a);
    let t1 = (-b + sqrt_d) / (2.0 * a);
    let keep = |t: f64| {
        (-1e-11..=1.0 + 1e-11)
            .contains(&t)
            .then(|| t.clamp(0.0, 1.0))
    };
    [keep(t0), keep(t1)]
}

fn point_strictly_inside_polygon(poly: &[Vec2], p: Vec2) -> bool {
    polygon_contains(poly, p) && point_ring_distance(p, poly) > EXACT_RING_EPS
}

/// Exact positive-area overlap check between an [`ExactRing`] and a simple polygon
/// `poly`, evaluating circular arcs analytically rather than through inscribed chords.
pub fn exact_ring_overlaps_polygon(ring: &ExactRing, poly: &[Vec2]) -> bool {
    if ring.segments.is_empty()
        || poly.len() < 3
        || boardstudio_contracts::polygon_signed_area(poly).abs() <= 1e-12
    {
        return false;
    }
    let (rmin, rmax) = exact_ring_bounds(ring);
    let (pmin, pmax) = points_bounds(poly);
    if !aabbs_overlap(rmin, rmax, pmin, pmax, EXACT_RING_EPS) {
        return false;
    }
    let has_arcs = ring
        .segments
        .iter()
        .any(|seg| matches!(seg, RingSegment::Arc { .. }));
    if !has_arcs {
        let mut pts = Vec::with_capacity(ring.segments.len());
        let mut from = ring.start;
        for seg in &ring.segments {
            pts.push(from);
            if let RingSegment::Line { end } = *seg {
                from = end;
            }
        }
        return overlaps(&pts, poly);
    }
    if poly.iter().any(|&v| exact_ring_contains_strict(ring, v)) {
        return true;
    }
    let mut from = ring.start;
    for segment in &ring.segments {
        match *segment {
            RingSegment::Line { end } => {
                if point_strictly_inside_polygon(poly, from) {
                    return true;
                }
                let mid = Vec2 {
                    x: 0.5 * (from.x + end.x),
                    y: 0.5 * (from.y + end.y),
                };
                if point_strictly_inside_polygon(poly, mid) {
                    return true;
                }
                from = end;
            }
            RingSegment::Arc { end, center, ccw } => {
                if point_strictly_inside_polygon(poly, from) {
                    return true;
                }
                if let Some((radius, start_ang, sweep)) = arc_params(from, end, center, ccw) {
                    let mut deltas = vec![0.0, 0.5 * sweep, sweep];
                    for (i, &e0) in poly.iter().enumerate() {
                        let e1 = poly[(i + 1) % poly.len()];
                        for t in segment_circle_intersections(e0, e1, center, radius)
                            .into_iter()
                            .flatten()
                        {
                            let pt = Vec2 {
                                x: e0.x + t * (e1.x - e0.x),
                                y: e0.y + t * (e1.y - e0.y),
                            };
                            let theta = (pt.y - center.y).atan2(pt.x - center.x);
                            if let Some(delta) = angle_on_arc(theta, start_ang, sweep, ccw) {
                                deltas.push(delta);
                            }
                        }
                    }
                    deltas.sort_by(f64::total_cmp);
                    deltas.dedup_by(|a, b| (*a - *b).abs() <= 1e-10);
                    for pair in deltas.windows(2) {
                        if pair[1] - pair[0] > 1e-10 {
                            let pt = arc_point(
                                center,
                                radius,
                                start_ang,
                                ccw,
                                0.5 * (pair[0] + pair[1]),
                            );
                            if point_strictly_inside_polygon(poly, pt) {
                                return true;
                            }
                        }
                    }
                }
                from = end;
            }
        }
    }
    for (i, &e0) in poly.iter().enumerate() {
        let e1 = poly[(i + 1) % poly.len()];
        let mut params = vec![0.0_f64, 1.0_f64];
        let mut rfrom = ring.start;
        for segment in &ring.segments {
            match *segment {
                RingSegment::Line { end } => {
                    if let Some(t) = segment_segment_param(e0, e1, rfrom, end) {
                        params.push(t);
                    }
                    rfrom = end;
                }
                RingSegment::Arc { end, center, ccw } => {
                    if let Some((radius, start_ang, sweep)) = arc_params(rfrom, end, center, ccw) {
                        for t in segment_circle_intersections(e0, e1, center, radius)
                            .into_iter()
                            .flatten()
                        {
                            let pt = Vec2 {
                                x: e0.x + t * (e1.x - e0.x),
                                y: e0.y + t * (e1.y - e0.y),
                            };
                            let theta = (pt.y - center.y).atan2(pt.x - center.x);
                            if angle_on_arc(theta, start_ang, sweep, ccw).is_some() {
                                params.push(t);
                            }
                        }
                    }
                    rfrom = end;
                }
            }
        }
        params.sort_by(f64::total_cmp);
        params.dedup_by(|a, b| (*a - *b).abs() <= 1e-10);
        for pair in params.windows(2) {
            if pair[1] - pair[0] > 1e-10 {
                let t = 0.5 * (pair[0] + pair[1]);
                let mid = Vec2 {
                    x: e0.x + t * (e1.x - e0.x),
                    y: e0.y + t * (e1.y - e0.y),
                };
                if exact_ring_contains_strict(ring, mid) {
                    return true;
                }
            }
        }
    }
    false
}

/// Exact containment check verifying that both `sampled` (for rapid planar/hole
/// boolean containment) and every true circular arc on `ring` stay inside `contours`.
pub fn exact_ring_within_contours(
    ring: &ExactRing,
    sampled: &[Vec2],
    contours: &[Contour],
) -> bool {
    if !polygon_within_contours(sampled, contours) {
        return false;
    }
    let has_arcs = ring
        .segments
        .iter()
        .any(|seg| matches!(seg, RingSegment::Arc { .. }));
    if !has_arcs {
        return true;
    }
    if contours
        .iter()
        .filter(|c| c.hole)
        .flat_map(|c| &c.points)
        .any(|&v| exact_ring_contains_strict(ring, v))
    {
        return false;
    }
    let point_outside_contours = |pt: Vec2| {
        !inside_outline(pt, contours)
            && contours
                .iter()
                .all(|c| point_ring_distance(pt, &c.points) > EXACT_RING_EPS)
    };
    let mut from = ring.start;
    for segment in &ring.segments {
        match *segment {
            RingSegment::Line { end } => {
                from = end;
            }
            RingSegment::Arc { end, center, ccw } => {
                if let Some((radius, start_ang, sweep)) = arc_params(from, end, center, ccw) {
                    let arc_min = Vec2 {
                        x: center.x - radius,
                        y: center.y - radius,
                    };
                    let arc_max = Vec2 {
                        x: center.x + radius,
                        y: center.y + radius,
                    };
                    let mut deltas = vec![0.0, 0.5 * sweep, sweep];
                    for contour in contours {
                        for (i, &e0) in contour.points.iter().enumerate() {
                            let e1 = contour.points[(i + 1) % contour.points.len()];
                            let emin = Vec2 {
                                x: e0.x.min(e1.x),
                                y: e0.y.min(e1.y),
                            };
                            let emax = Vec2 {
                                x: e0.x.max(e1.x),
                                y: e0.y.max(e1.y),
                            };
                            if !aabbs_overlap(arc_min, arc_max, emin, emax, 1e-6) {
                                continue;
                            }
                            let nx = -(e1.y - e0.y);
                            let ny = e1.x - e0.x;
                            if nx.hypot(ny) > 1e-12 {
                                for theta in [ny.atan2(nx), (-ny).atan2(-nx)] {
                                    if let Some(delta) = angle_on_arc(theta, start_ang, sweep, ccw)
                                    {
                                        deltas.push(delta);
                                    }
                                }
                            }
                            for t in segment_circle_intersections(e0, e1, center, radius)
                                .into_iter()
                                .flatten()
                            {
                                let pt = Vec2 {
                                    x: e0.x + t * (e1.x - e0.x),
                                    y: e0.y + t * (e1.y - e0.y),
                                };
                                let theta = (pt.y - center.y).atan2(pt.x - center.x);
                                if let Some(delta) = angle_on_arc(theta, start_ang, sweep, ccw) {
                                    deltas.push(delta);
                                }
                            }
                        }
                    }
                    deltas.sort_by(f64::total_cmp);
                    deltas.dedup_by(|a, b| (*a - *b).abs() <= 1e-10);
                    for &d in &deltas {
                        let pt = arc_point(center, radius, start_ang, ccw, d);
                        if point_outside_contours(pt) {
                            return false;
                        }
                    }
                    for pair in deltas.windows(2) {
                        if pair[1] - pair[0] > 1e-10 {
                            let pt = arc_point(
                                center,
                                radius,
                                start_ang,
                                ccw,
                                0.5 * (pair[0] + pair[1]),
                            );
                            if point_outside_contours(pt) {
                                return false;
                            }
                        }
                    }
                }
                from = end;
            }
        }
    }
    true
}
