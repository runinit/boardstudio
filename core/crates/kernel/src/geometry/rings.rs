use crate::geometry2d::{
    BooleanOverlayRule, SCALE, check_persisted_path_size, distance, persisted_simple,
};
use crate::model::{ExactRing, Part, ProjectDoc, RingSegment, Vec2};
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
pub(super) fn signed_ring_area(path: &[[f64; 2]]) -> f64 {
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
