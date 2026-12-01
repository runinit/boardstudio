use crate::model::{
    Board, BoardContours, BoardOutlineScene, CaseOutlineProjection, CasePcbFeatures, Contour,
    ExactRing, Finding, FindingMarker, Operation, OutlineFeature, OutlineSettings, Part, Pose2,
    ProjectDoc, ResolvedMountingTab, RingSegment, Scope, Severity, Side, Vec2,
};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::ShapeType;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::i_float::{adapter::FloatPointAdapter, float::rect::FloatRect};
use i_overlay::i_shape::source::float::resource::ShapeResource;
use i_overlay::mesh::float::{
    outline::offset::OutlineOffset,
    style::{LineJoin, OutlineStyle},
};
use std::collections::{BTreeMap, BTreeSet};

pub use boardstudio_contracts::normalize_case_profile_region;
#[path = "outline.rs"]
pub(crate) mod automatic;
pub use automatic::{EnvelopeCache, fallback_case_contours};
#[path = "outline_cleanup.rs"]
mod cleanup;

// Millimetre coordinates are quantized to a micrometre before clipping.
const SCALE: f64 = 1_000.0;
const MAX_CHORD_ERROR_MM: f64 = 0.05;
const MAX_ARC_SEGMENTS: usize = 1024;
type Path = Vec<[f64; 2]>;
type Shapes = Vec<Vec<Path>>;

/// Boolean operations supported by the shared contour geometry operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooleanOverlayRule {
    Union,
    Difference,
    Intersect,
}

impl From<BooleanOverlayRule> for OverlayRule {
    fn from(rule: BooleanOverlayRule) -> Self {
        match rule {
            BooleanOverlayRule::Union => OverlayRule::Union,
            BooleanOverlayRule::Difference => OverlayRule::Difference,
            BooleanOverlayRule::Intersect => OverlayRule::Intersect,
        }
    }
}

/// Even-odd boolean overlay between any two geometric resources: single
/// contours, contour collections or shape collections.
pub fn overlay(
    subject: &impl ShapeResource<[f64; 2]>,
    clip: &impl ShapeResource<[f64; 2]>,
    rule: BooleanOverlayRule,
) -> Vec<Vec<Vec<[f64; 2]>>> {
    subject.overlay(clip, rule.into(), FillRule::EvenOdd)
}

/// Signed (shoelace) area of a ring; positive is counter-clockwise.
fn signed_ring_area(path: &[[f64; 2]]) -> f64 {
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
/// oriented polygons here expecting even-odd semantics: use [`overlay`] for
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

/// Place one part-local point in board space: mirror X on the back face, then
/// rotate and translate by the pose.
///
/// This is the single shared part-to-world 2D transform. Its floating-point
/// evaluation order is pinned (poses are persisted and hashed): keep
/// `pose.at.x + x * cos - point.y * sin` /
/// `pose.at.y + x * sin + point.y * cos` with
/// `(pose.rotation.to_radians()).sin_cos()`, as `part_to_world_bit_order` pins.
pub fn part_to_world(point: Vec2, pose: &Pose2, side: Side) -> Vec2 {
    let x = if side == Side::Back {
        -point.x
    } else {
        point.x
    };
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    Vec2 {
        x: pose.at.x + x * cos - point.y * sin,
        y: pose.at.y + x * sin + point.y * cos,
    }
}

/// Working buffers for a sequence of outline operations.
pub struct OutlineClipper(FloatOverlay<[f64; 2]>);

impl Default for OutlineClipper {
    fn default() -> Self {
        Self(FloatOverlay::new_empty(
            Default::default(),
            Default::default(),
            0,
        ))
    }
}

impl OutlineClipper {
    fn overlay(
        &mut self,
        subject: &(impl ShapeResource<[f64; 2]> + ?Sized),
        clip: &(impl ShapeResource<[f64; 2]> + ?Sized),
        rule: OverlayRule,
        fill: FillRule,
    ) -> Shapes {
        // Recompute the adapter from exactly these inputs, as SingleFloatOverlay
        // does. Reusing the buffers preserves ordered clipping and rounding.
        self.0.reinit_with_subj_and_clip(subject, clip);
        self.0.overlay(rule, fill)
    }

    /// Non-zero overlay reusing this clipper's buffers. Same orientation
    /// invariant as [`overlay_non_zero`]: every subject and clip shape must be
    /// CCW outer / CW hole so winding stays in `{0, 1}` per shape.
    pub fn overlay_non_zero(
        &mut self,
        subject: &(impl ShapeResource<[f64; 2]> + ?Sized),
        clip: &(impl ShapeResource<[f64; 2]> + ?Sized),
        rule: BooleanOverlayRule,
    ) -> Shapes {
        self.overlay(subject, clip, rule.into(), FillRule::NonZero)
    }

    /// Even-odd union reusing this clipper's buffers (bit-identical to a
    /// fresh [`overlay`] call on the same inputs; see `overlay`).
    pub fn union(
        &mut self,
        subject: &(impl ShapeResource<[f64; 2]> + ?Sized),
        clip: &(impl ShapeResource<[f64; 2]> + ?Sized),
    ) -> Shapes {
        self.overlay(subject, clip, OverlayRule::Union, FillRule::EvenOdd)
    }

    /// Even-odd intersection reusing this clipper's buffers (bit-identical
    /// to a fresh [`overlay`] call on the same inputs; see `overlay`).
    pub fn intersect(
        &mut self,
        subject: &(impl ShapeResource<[f64; 2]> + ?Sized),
        clip: &(impl ShapeResource<[f64; 2]> + ?Sized),
    ) -> Shapes {
        self.overlay(subject, clip, OverlayRule::Intersect, FillRule::EvenOdd)
    }

    /// Even-odd difference from the current board's material contours.
    pub fn difference(
        &mut self,
        required: &(impl ShapeResource<[f64; 2]> + ?Sized),
        material: &(impl ShapeResource<[f64; 2]> + ?Sized),
    ) -> Shapes {
        self.overlay(
            required,
            material,
            OverlayRule::Difference,
            FillRule::EvenOdd,
        )
    }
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

fn snap(value: f64) -> f64 {
    (value * SCALE).round() / SCALE
}

fn snap_path(path: &mut Path) {
    for p in path.iter_mut() {
        *p = [snap(p[0]), snap(p[1])];
    }
    path.dedup();
    if path.len() > 1 && path.first() == path.last() {
        path.pop();
    }
}
fn point(p: Vec2) -> [f64; 2] {
    [snap(p.x), snap(p.y)]
}

fn rect(center: Vec2, size: Vec2, radius: f64) -> Path {
    let hx = size.x / 2.0;
    let hy = size.y / 2.0;
    let r = radius.max(0.0).min(hx).min(hy);
    if r == 0.0 {
        return vec![
            point(Vec2 {
                x: center.x - hx,
                y: center.y - hy,
            }),
            point(Vec2 {
                x: center.x + hx,
                y: center.y - hy,
            }),
            point(Vec2 {
                x: center.x + hx,
                y: center.y + hy,
            }),
            point(Vec2 {
                x: center.x - hx,
                y: center.y + hy,
            }),
        ];
    }
    let corners = [
        (center.x + hx - r, center.y + hy - r, 0.0),
        (center.x - hx + r, center.y + hy - r, 90.0),
        (center.x - hx + r, center.y - hy + r, 180.0),
        (center.x + hx - r, center.y - hy + r, 270.0),
    ];
    let max_angle = 2.0 * (1.0 - MAX_CHORD_ERROR_MM / r).clamp(-1.0, 1.0).acos();
    let segments =
        ((std::f64::consts::FRAC_PI_2 / max_angle).ceil() as usize).clamp(1, MAX_ARC_SEGMENTS);
    let mut path = Vec::with_capacity((segments + 1) * 4);
    for (cx, cy, start) in corners {
        for step in 0..=segments {
            let angle = (start + step as f64 * 90.0 / segments as f64).to_radians();
            path.push([snap(cx + r * angle.cos()), snap(cy + r * angle.sin())]);
        }
    }
    path
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct FeatureShape {
    shapes: Shapes,
    notices: Vec<String>,
    bridges: Vec<crate::model::OutlineBridge>,
    gaps: Vec<crate::model::OutlineGap>,
}
type FeatureGeometry = Result<FeatureShape, String>;
fn feature_geometry(doc: &ProjectDoc, feature: &OutlineFeature) -> FeatureGeometry {
    feature_geometry_with_reuse(doc, feature, None)
}

fn feature_geometry_with_reuse(
    doc: &ProjectDoc,
    feature: &OutlineFeature,
    reuse: Option<&mut automatic::EnvelopeReuse<'_>>,
) -> FeatureGeometry {
    if let OutlineFeature::Polygon { points, .. } = feature {
        automatic::check_persisted_path_size(points.len())?;
    }
    crate::outline_controls::validate(doc, feature)?;
    let mut path = match feature {
        OutlineFeature::Polygon { points, .. } => points.iter().copied().map(point).collect(),
        OutlineFeature::Rect {
            center,
            size,
            radius,
            ..
        } => {
            if !size.x.is_finite()
                || !size.y.is_finite()
                || size.x <= 0.0
                || size.y <= 0.0
                || !radius.is_finite()
                || *radius < 0.0
            {
                return Err("Rectangle dimensions must be positive and radius nonnegative".into());
            }
            rect(*center, *size, *radius)
        }
        OutlineFeature::PartEnvelope {
            part_ids,
            connections,
            margin,
            settings,
            ..
        } => {
            let mut axes: Vec<f64> = doc
                .layouts
                .iter()
                .filter_map(|layout| {
                    let link = layout.mirror_link.as_ref()?;
                    let board = doc.boards.iter().find(|board| board.id == layout.board_id);
                    if board
                        .is_some_and(|board| !part_ids.iter().any(|id| board.part_ids.contains(id)))
                    {
                        return None;
                    }
                    Some(link.axis_x)
                })
                .chain(doc.mirrored_pairs.iter().filter_map(|pair| {
                    let boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(
                        layout_id,
                    ) = &pair.destination
                    else {
                        return None;
                    };
                    if pair.mapping.rotation != 0.0 {
                        return None;
                    }
                    let layout = doc.layouts.iter().find(|layout| &layout.id == layout_id)?;
                    let board = doc.boards.iter().find(|board| board.id == layout.board_id);
                    if board
                        .is_some_and(|board| !part_ids.iter().any(|id| board.part_ids.contains(id)))
                    {
                        return None;
                    }
                    Some(pair.mapping.at.x / 2.0)
                }))
                .collect();
            axes.sort_unstable_by(f64::total_cmp);
            axes.dedup();
            // An authored bridge across an axis opts this feature into one connected
            // envelope there. Automatic bridges still respect every other split.
            for connection in connections {
                let mut minimum_x = f64::INFINITY;
                let mut maximum_x = f64::NEG_INFINITY;
                for control in &connection.points {
                    let point = crate::outline_controls::point(doc, control)?;
                    minimum_x = minimum_x.min(point.x);
                    maximum_x = maximum_x.max(point.x);
                }
                axes.retain(|axis| !(minimum_x < *axis && *axis < maximum_x));
            }
            if axes.is_empty() {
                return automatic::envelope(
                    doc,
                    Some(feature.id()),
                    part_ids,
                    *margin,
                    settings,
                    connections,
                    reuse,
                );
            }
            // Build each physical half independently so automatic bridges never cross a split.
            let mut groups: BTreeMap<Vec<bool>, Vec<String>> = BTreeMap::new();
            for id in part_ids {
                let Some(part) = doc.parts.iter().find(|part| &part.id == id) else {
                    continue;
                };
                let x = split_x(doc, part)?;
                groups
                    .entry(axes.iter().map(|axis| x < *axis).collect())
                    .or_default()
                    .push(id.clone());
            }
            let mut shapes = vec![];
            let mut warnings = vec![];
            let mut bridges = vec![];
            let mut gaps = vec![];
            let mut grouped_connections: BTreeMap<Vec<bool>, Vec<crate::model::OutlineConnection>> =
                BTreeMap::new();
            for connection in connections {
                let mut group = None;
                for control in &connection.points {
                    let point = crate::outline_controls::point(doc, control)?;
                    let key: Vec<_> = axes.iter().map(|axis| point.x < *axis).collect();
                    if axes
                        .iter()
                        .any(|axis| (point.x - axis).abs() <= connection.width / 2.0)
                        || group.as_ref().is_some_and(|previous| previous != &key)
                    {
                        return Err("Manual bridges cannot cross split boundaries".into());
                    }
                    group = Some(key);
                }
                if let Some(key) = group {
                    grouped_connections
                        .entry(key)
                        .or_default()
                        .push(connection.clone());
                }
            }
            if grouped_connections
                .keys()
                .any(|key| !groups.contains_key(key))
            {
                return Err("Manual bridge has no included parts on this side of the split".into());
            }
            for (group, ids) in &groups {
                let connections = grouped_connections
                    .get(group)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let half = automatic::envelope(
                    doc,
                    Some(feature.id()),
                    ids,
                    *margin,
                    settings,
                    connections,
                    None,
                )?;
                shapes.extend(half.shapes);
                warnings.extend(half.notices);
                bridges.extend(half.bridges);
                gaps.extend(half.gaps);
            }
            return Ok(FeatureShape {
                shapes,
                notices: warnings,
                bridges,
                gaps,
            });
        }
    };
    if let OutlineFeature::Rect {
        center,
        rotation: Some(rotation),
        ..
    } = feature
    {
        if !rotation.is_finite() {
            return Err("Rectangle rotation must be finite".into());
        }
        let (sin, cos) = rotation.to_radians().sin_cos();
        path = path
            .into_iter()
            .map(|p| {
                let x = p[0] - center.x;
                let y = p[1] - center.y;
                point(Vec2 {
                    x: center.x + x * cos - y * sin,
                    y: center.y + x * sin + y * cos,
                })
            })
            .collect();
    }
    let anchor = match feature {
        OutlineFeature::Polygon { anchor_part_id, .. }
        | OutlineFeature::Rect { anchor_part_id, .. } => anchor_part_id.as_ref(),
        _ => None,
    };
    if let Some(id) = anchor {
        let part = doc
            .parts
            .iter()
            .find(|part| &part.id == id)
            .ok_or("Outline attachment is missing")?;
        path = path
            .into_iter()
            .map(|p| {
                // Ticket 12: anchored paths compose at the evaluated board pose.
                let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
                point(crate::outline_controls::world(
                    Vec2 { x: p[0], y: p[1] },
                    &pose,
                    part.side.clone(),
                ))
            })
            .collect();
    }
    let simple = if matches!(feature, OutlineFeature::Polygon { .. }) {
        automatic::persisted_simple(&path)?
    } else {
        automatic::simple(&path)
    };
    if !simple {
        return Err(
            "Outline requires a non-self-intersecting polygon with three distinct finite points"
                .into(),
        );
    }
    Ok(FeatureShape {
        shapes: vec![vec![path]],
        notices: vec![],
        bridges: vec![],
        gaps: vec![],
    })
}
#[derive(Clone, Default)]
pub struct OutlineCache {
    layouts: Vec<crate::model::Layout>,
    paths: BTreeMap<String, (OutlineFeature, FeatureGeometry)>,
    shadowed: BTreeSet<String>,
}

/// A linked refinement whose current projection does not resolve.
///
/// The link stays active: the refinement keeps its settings and choices, the board
/// shows its last valid projection, and a located finding names the board, version and
/// cause. It is not manufactured into a valid current result, so it blocks the
/// affected exports while saving and further editing remain available.
pub struct LinkedProblem {
    pub version_id: String,
    pub version_name: String,
    pub message: String,
}

impl LinkedProblem {
    pub fn finding_id(&self, board_id: &str) -> String {
        format!("board:{board_id}:outline:linked:{}", self.version_id)
    }

    pub fn finding(&self, board_id: &str) -> Finding {
        Finding {
            id: self.finding_id(board_id),
            severity: Severity::Error,
            scope: Scope::Pcb,
            message: format!(
                "Linked refinement {} cannot resolve from the board's current components: {}. Showing its last valid shape; the refinement stays linked and exports stay blocked until it resolves.",
                self.version_name, self.message
            ),
            target_ids: vec![board_id.to_owned(), self.version_id.clone()],
        }
    }
}

/// Compose one board, keeping the link and falling back to the last valid projection
/// when a linked refinement cannot resolve from the current components.
fn base_board_composition(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board: &crate::model::Board,
) -> (ComposedOutline, Option<LinkedProblem>) {
    let result = compose(
        crate::outline_versions::features(doc, board).iter(),
        cache,
        crate::outline_versions::settings(doc, &board.id),
    );
    let Some(version) = crate::outline_versions::active_version(doc, &board.id) else {
        return (result, None);
    };
    if version.ownership.is_fixed() {
        return (result, None);
    }
    // Only an outline-composition failure is a resolution failure. Clearance,
    // support and overhang findings come from the separate fabrication checks and
    // must report the *current* projection instead of pinning a stale one.
    let failure = result
        .findings
        .iter()
        .find(|finding| {
            finding.severity == Severity::Error && matches!(finding.scope, Scope::Outline)
        })
        .map(|finding| finding.message.clone())
        .or_else(|| {
            result
                .contours
                .is_empty()
                .then(|| "the current components resolve to no board area".to_owned())
        });
    let Some(message) = failure else {
        return (result, None);
    };
    let problem = LinkedProblem {
        version_id: version.id.clone(),
        version_name: version.name.clone(),
        message,
    };
    let mut last_valid = cache.clone();
    for feature in &version.geometry.features {
        let geometry = feature_geometry(doc, feature);
        last_valid
            .paths
            .insert(feature.id().into(), (feature.clone(), geometry));
    }
    let fallback = compose(
        version.geometry.features.iter(),
        &last_valid,
        Some(&version.geometry.settings),
    );
    (fallback, Some(problem))
}

fn board_composition(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board: &Board,
) -> (ComposedOutline, Option<LinkedProblem>) {
    let (mut result, problem) = base_board_composition(doc, cache, board);
    if problem.is_none()
        && !result
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error)
        && automatic::has_pcb_features(doc)
    {
        let fixed = crate::outline_versions::active_version(doc, &board.id)
            .is_some_and(|version| version.ownership.is_fixed());
        match automatic::compose_pcb_features(doc, board, &result.contours, fixed) {
            Ok(features) => {
                if let Some(contours) = features.contours {
                    result.base_contours = Some(std::mem::replace(&mut result.contours, contours));
                }
                result.mounting_tabs = features.tabs;
            }
            Err(message) => result.findings.push(Finding {
                id: "outline:pcb-features:invalid".into(),
                severity: Severity::Error,
                scope: Scope::Outline,
                message,
                target_ids: vec![board.id.clone()],
            }),
        }
    }
    (result, problem)
}

#[derive(Default)]
struct PcbFeatures {
    contours: Option<Vec<Contour>>,
    tabs: Vec<ResolvedMountingTab>,
}

/// Accepted board fabrication geometry and its independently usable plate source.
pub struct ResolvedBoardOutline {
    /// Finished body before PCB features. Fixed owners supply their authored perimeter.
    pub base_board_contours: Vec<Contour>,
    pub board_contours: Vec<Contour>,
    pub resolved_mounting_tabs: Vec<ResolvedMountingTab>,
}

pub fn resolve_board_outline(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board_id: &str,
) -> Result<ResolvedBoardOutline, String> {
    let board = doc
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or_else(|| format!("Unknown board {board_id}"))?;
    let (result, problem) = board_composition(doc, cache, board);
    if let Some(problem) = problem {
        return Err(problem.message);
    }
    if let Some(finding) = result
        .findings
        .into_iter()
        .find(|finding| finding.severity == Severity::Error)
    {
        return Err(finding.message);
    }
    Ok(ResolvedBoardOutline {
        base_board_contours: result
            .base_contours
            .unwrap_or_else(|| result.contours.clone()),
        board_contours: result.contours,
        resolved_mounting_tabs: result.mounting_tabs,
    })
}

fn board_outline_cache(doc: &ProjectDoc, board: &Board) -> OutlineCache {
    let wanted: Vec<OutlineFeature> = crate::outline_versions::features(doc, board);
    let wanted_ids: std::collections::BTreeSet<&str> =
        wanted.iter().map(OutlineFeature::id).collect();
    let mut cache = OutlineCache {
        layouts: doc.layouts.clone(),
        ..Default::default()
    };
    for feature in doc
        .outline
        .iter()
        .filter(|feature| wanted_ids.contains(feature.id()))
        .cloned()
        .chain(
            crate::outline_versions::active_snapshot(doc, &board.id)
                .map(|_| wanted.clone())
                .unwrap_or_default(),
        )
    {
        let paths = feature_geometry(doc, &feature);
        cache.paths.insert(feature.id().into(), (feature, paths));
    }
    cache
}

/// Resolve one board's outline directly, computing feature geometry only for
/// that board's features. Equivalent to `outlines(doc, None, &[])` followed by
/// [`resolve_board_outline`] for `board_id`, without composing (and discarding)
/// every other board / unowned outline feature. Cache entries are built in the
/// same order `project_outlines` uses (document features first, then the active
/// snapshot's features overwriting by id) so results are identical.
pub fn resolve_board_outline_direct(
    doc: &ProjectDoc,
    board_id: &str,
) -> Result<ResolvedBoardOutline, String> {
    let board = doc
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or_else(|| format!("Unknown board {board_id}"))?;
    let cache = board_outline_cache(doc, board);
    resolve_board_outline(doc, &cache, board_id)
}

/// Re-compose gasket-tab contours at KiCad's `0.00025 mm` arc-fitting precision
/// when `contours` matches this board's resolved `0.005 mm` runtime outline,
/// preserving exact circle intersections for clipped tab fillets.
pub fn fabrication_board_contours(
    doc: &ProjectDoc,
    board: &Board,
    contours: &[Contour],
) -> Option<Vec<Contour>> {
    if !automatic::has_pcb_tabs(doc) {
        return None;
    }
    let cache = board_outline_cache(doc, board);
    let (base, problem) = base_board_composition(doc, &cache, board);
    if problem.is_some()
        || base
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error)
    {
        return None;
    }
    let fixed = crate::outline_versions::active_version(doc, &board.id)
        .is_some_and(|version| version.ownership.is_fixed());
    let coarse = automatic::compose_pcb_features(doc, board, &base.contours, fixed).ok()?;
    if coarse.contours.as_deref().unwrap_or(&base.contours) != contours {
        return None;
    }
    automatic::compose_exact_pcb_features(doc, board, &base.contours, fixed)
        .ok()?
        .contours
}

/// Nominal circular supports for the tab and slot vertices surviving clipping.
/// The exporter only uses candidates which match the accepted contours.
pub fn pcb_feature_arcs(doc: &ProjectDoc, board: &Board) -> Vec<[Vec2; 3]> {
    if automatic::has_pcb_features(doc) {
        automatic::pcb_feature_arcs(doc, board)
    } else {
        Vec::new()
    }
}

/// Recompute every linked alternative and report its failures without letting them
/// block the selected outline or another board (ADR-0001/0002).
fn alternative_findings(doc: &ProjectDoc) -> Vec<Finding> {
    let mut findings = vec![];
    for board in &doc.boards {
        let Some(state) = doc
            .board_outlines
            .iter()
            .find(|state| state.board_id == board.id)
        else {
            continue;
        };
        for version in &state.versions {
            if version.ownership.is_fixed()
                || state.active_version_id.as_deref() == Some(version.id.as_str())
            {
                continue;
            }
            let features = crate::outline_versions::resolved_features(doc, &board.id, version);
            let failure = features
                .iter()
                .find_map(|feature| feature_geometry(doc, feature).err())
                .or_else(|| {
                    features
                        .is_empty()
                        .then(|| "it has no boundary features".to_owned())
                });
            let Some(message) = failure else {
                continue;
            };
            findings.push(Finding {
                id: format!("board:{}:outline:linked:{}", board.id, version.id),
                severity: Severity::Error,
                scope: Scope::Pcb,
                message: format!(
                    "Linked refinement {} cannot resolve from the board's current components: {}. It is not selected, so it does not block current output.",
                    version.name, message
                ),
                target_ids: vec![board.id.clone(), version.id.clone()],
            });
        }
    }
    findings
}

pub type OutlineProjection = (OutlineCache, Vec<Contour>, Vec<Finding>);

pub fn outlines(
    doc: &ProjectDoc,
    previous: Option<&OutlineCache>,
    moved: &[String],
) -> OutlineProjection {
    project_outlines(doc, previous, moved, None).0
}

/// Project the draft's outlines and share the composition with the board scene
/// when the board consumes exactly the project's ordered feature list.
///
/// Keep the cache within one accepted document with stable feature and part
/// order, membership, and envelope sources. Parts outside `moved` must have
/// stationary evaluated poses. Each feature retains at most one union prefix.
pub fn outlines_with_board_reuse(
    doc: &ProjectDoc,
    previous: &OutlineCache,
    moved: &[String],
    cache: &mut EnvelopeCache,
) -> (OutlineProjection, Option<BoardSceneGeometry>) {
    project_outlines(doc, Some(previous), moved, Some(cache))
}

fn shared_outline_board(doc: &ProjectDoc) -> Option<&Board> {
    let [board] = doc.boards.as_slice() else {
        return None;
    };
    // Saved outlines and protected gaps can select different sources or
    // refresh recovery between composition and publication.
    (doc.board_outlines.is_empty()
        && board
            .outline_ids
            .iter()
            .map(String::as_str)
            .eq(doc.outline.iter().map(OutlineFeature::id))
        && !doc.outline.iter().any(|feature| {
            matches!(feature, OutlineFeature::PartEnvelope { settings, .. }
                if settings.repair.as_ref().is_some_and(|repair| !repair.keep_gaps.is_empty()))
        }))
    .then_some(board)
}

fn project_outlines(
    doc: &ProjectDoc,
    previous: Option<&OutlineCache>,
    moved: &[String],
    envelopes: Option<&mut EnvelopeCache>,
) -> (OutlineProjection, Option<BoardSceneGeometry>) {
    let mut cache = OutlineCache {
        layouts: doc.layouts.clone(),
        ..Default::default()
    };
    let mut features: Vec<OutlineFeature> = doc.outline.clone();
    for board in &doc.boards {
        if crate::outline_versions::active_snapshot(doc, &board.id).is_some() {
            features.extend(crate::outline_versions::features(doc, board));
        }
    }
    let shared_board = envelopes.as_ref().and_then(|_| shared_outline_board(doc));
    let mut reuse = envelopes.and_then(|cache| {
        shared_board.map(|_| automatic::EnvelopeReuse {
            moved: moved.iter().map(String::as_str).collect(),
            cache,
            feature_index: 0,
        })
    });
    for (feature_index, feature) in features.into_iter().enumerate() {
        let paths = previous
            .filter(|old| old.layouts == doc.layouts)
            .and_then(|old| old.paths.get(feature.id()))
            .filter(|(old_feature, _)| old_feature == &feature && !depends_on(&feature, moved))
            .map(|(_, paths)| paths.clone())
            .unwrap_or_else(|| {
                if let Some(reuse) = &mut reuse {
                    reuse.feature_index = feature_index;
                }
                feature_geometry_with_reuse(doc, &feature, reuse.as_mut())
            });
        if let Some((shadowed, _)) = cache.paths.insert(feature.id().into(), (feature, paths)) {
            cache.shadowed.insert(shadowed.id().into());
        }
    }
    // Independent board composition takes the first feature for a duplicate ID.
    let pcb_features = automatic::has_pcb_features(doc);
    if let Some(board) = shared_board.filter(|_| cache.paths.len() == doc.outline.len()) {
        let result = if pcb_features {
            board_composition(doc, &cache, board).0
        } else {
            compose(doc.outline.iter(), &cache, None)
        };
        let contours = result.contours.clone();
        let findings = result.findings.clone();
        let mut geometry = BoardSceneGeometry::default();
        geometry.push_board(doc, &cache, board, result, None);
        return ((cache, contours, findings), Some(geometry));
    }
    let (contours, mut findings) = if doc
        .boards
        .iter()
        .any(|board| crate::outline_versions::active_snapshot(doc, &board.id).is_some())
        || pcb_features
    {
        let mut contours = vec![];
        let mut findings = vec![];
        for board in &doc.boards {
            let (result, problem) = board_composition(doc, &cache, board);
            if let Some(problem) = &problem {
                findings.push(problem.finding(&board.id));
            }
            contours.extend(result.contours);
            findings.extend(result.findings);
        }
        // Outlines without a board owner retain their existing scripting behavior.
        let result = compose(
            doc.outline.iter().filter(|feature| {
                !doc.boards
                    .iter()
                    .any(|board| board.outline_ids.iter().any(|id| id == feature.id()))
            }),
            &cache,
            None,
        );
        contours.extend(result.contours);
        findings.extend(result.findings);
        (contours, findings)
    } else {
        let result = compose(doc.outline.iter(), &cache, None);
        (result.contours, result.findings)
    };
    findings.extend(alternative_findings(doc));
    ((cache, contours, findings), None)
}

fn depends_on(feature: &OutlineFeature, moved: &[String]) -> bool {
    crate::outline_controls::dependencies(feature)
        .iter()
        .any(|id| moved.iter().any(|moved| moved == id))
}

pub struct ComposedOutline {
    pub source: Vec<Contour>,
    pub contours: Vec<Contour>,
    pub findings: Vec<Finding>,
    pub bridges: Vec<crate::model::OutlineBridge>,
    pub gaps: Vec<crate::model::OutlineGap>,
    pub corner_locations: Vec<Vec2>,
    base_contours: Option<Vec<Contour>>,
    mounting_tabs: Vec<ResolvedMountingTab>,
}
fn compose<'a>(
    features: impl Iterator<Item = &'a OutlineFeature>,
    cache: &OutlineCache,
    settings: Option<&'a OutlineSettings>,
) -> ComposedOutline {
    let mut clipper = OutlineClipper::default();
    let mut shapes: Shapes = vec![];
    let mut findings = vec![];
    let mut finishing = settings;
    let mut target_ids = Vec::new();
    let mut bridges = vec![];
    let mut gaps = vec![];
    for feature in features {
        target_ids.push(feature.id().to_owned());
        if let OutlineFeature::PartEnvelope { settings, .. } = feature {
            finishing.get_or_insert(settings);
        }
        let Some((_, geometry)) = cache.paths.get(feature.id()) else {
            continue;
        };
        let result = match geometry {
            Ok(value) => value,
            Err(message) => {
                findings.push(Finding {
                    id: format!("outline:{}:invalid", feature.id()),
                    severity: Severity::Error,
                    scope: Scope::Outline,
                    message: message.clone(),
                    target_ids: vec![feature.id().into()],
                });
                continue;
            }
        };
        bridges.extend(result.bridges.clone());
        gaps.extend(result.gaps.clone());
        for (i, message) in result.notices.iter().enumerate() {
            findings.push(Finding {
                id: format!("outline:{}:notice:{i}", feature.id()),
                severity: Severity::Warning,
                scope: Scope::Outline,
                message: message.clone(),
                target_ids: vec![feature.id().into()],
            });
        }
        let rule = match feature.operation() {
            Operation::Add => OverlayRule::Union,
            Operation::Subtract => OverlayRule::Difference,
        };
        // An addition is material, never an implicit cutout. Closing a recess
        // can introduce a new enclosed ring; restore existing/authored holes.
        let addition = settings.is_some()
            && matches!(
                feature,
                OutlineFeature::Polygon {
                    operation: Operation::Add,
                    ..
                }
            );
        let retained_holes: Shapes = if addition {
            shapes
                .iter()
                .chain(result.shapes.iter())
                .flat_map(|shape| shape.iter().skip(1).map(|hole| vec![hole.clone()]))
                .collect()
        } else {
            vec![]
        };
        shapes = clipper.overlay(&shapes, &result.shapes, rule, FillRule::EvenOdd);
        if addition {
            for shape in &mut shapes {
                shape.truncate(1);
            }
            if !retained_holes.is_empty() {
                shapes = clipper.overlay(
                    &shapes,
                    &retained_holes,
                    OverlayRule::Difference,
                    FillRule::EvenOdd,
                );
            }
        }
    }
    // Float clipping may introduce sub-grid vertices on straight shared edges.
    // Resolve those at our document precision before measuring corner lengths.
    for path in shapes.iter_mut().flatten() {
        snap_path(path);
        let original = path.clone();
        let n = original.len();
        if n >= 3 {
            *path = (0..n)
                .filter_map(|i| {
                    let a = original[(i + n - 1) % n];
                    let b = original[i];
                    let c = original[(i + 1) % n];
                    let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
                    (cross.abs() > 1e-8).then_some(b)
                })
                .collect();
        }
    }
    if shapes.iter().flatten().any(|path| !automatic::simple(path)) {
        findings.push(Finding {
            id: "outline:precision:invalid".into(),
            severity: Severity::Error,
            scope: Scope::Outline,
            message: "Outline becomes invalid at 0.001 mm precision; increase narrow features"
                .into(),
            target_ids: target_ids.clone(),
        });
    }
    let source = crate::geometry2d::shapes_ref_to_contours(&shapes);
    let mut corner_locations = vec![];
    if let Some(settings) = finishing {
        match automatic::finish(shapes.clone(), settings) {
            Ok((finished, reduced, locations)) => {
                corner_locations = locations;
                shapes = finished;
                if let Some(actual) = reduced {
                    findings.push(Finding {id:"outline:corners:fitted".into(),severity:Severity::Warning,scope:Scope::Outline,message:format!("Corner size reduced from {} mm to as little as {:.3} mm to fit nearby edges",settings.size,actual),target_ids:target_ids.clone()});
                }
            }
            Err(message) => findings.push(Finding {
                id: "outline:corners:invalid".into(),
                severity: Severity::Error,
                scope: Scope::Outline,
                message,
                target_ids: target_ids.clone(),
            }),
        }
    }
    ComposedOutline {
        source,
        corner_locations,
        contours: crate::geometry2d::shapes_ref_to_contours(&shapes),
        findings,
        bridges,
        gaps,
        base_contours: None,
        mounting_tabs: vec![],
    }
}

pub fn retained_cutout(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board: &crate::model::Board,
    hole: &Contour,
    id: String,
) -> Option<OutlineFeature> {
    let target = vec![vec![
        hole.points.iter().copied().map(point).collect::<Path>(),
    ]];
    for original in board
        .outline_ids
        .iter()
        .filter_map(|id| doc.outline.iter().find(|feature| feature.id() == id))
    {
        let OutlineFeature::Rect {
            center,
            size,
            radius,
            rotation,
            anchor_part_id,
            operation: Operation::Subtract,
            ..
        } = original
        else {
            continue;
        };
        let Ok(shape) = &cache.paths.get(original.id())?.1 else {
            continue;
        };
        let difference = shape
            .shapes
            .overlay(&target, OverlayRule::Xor, FillRule::EvenOdd);
        if !difference.is_empty() {
            continue;
        }
        let anchor = anchor_part_id
            .as_ref()
            .and_then(|id| doc.parts.iter().find(|part| &part.id == id));
        let center = anchor.map_or(*center, |part| {
            // Ticket 12: anchored islands center on the evaluated board pose.
            let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
            crate::outline_controls::world(*center, &pose, part.side.clone())
        });
        let rotation = anchor.map_or(rotation.unwrap_or_default(), |part| {
            part.pose.rotation
                + rotation.unwrap_or_default()
                    * if part.side == crate::model::Side::Back {
                        -1.0
                    } else {
                        1.0
                    }
        });
        return Some(OutlineFeature::Rect {
            id,
            anchor_part_id: None,
            center,
            size: *size,
            radius: *radius,
            rotation: Some(rotation),
            operation: Operation::Subtract,
        });
    }
    None
}

pub fn generated_source(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board: &crate::model::Board,
) -> ComposedOutline {
    compose(
        board
            .outline_ids
            .iter()
            .filter_map(|id| doc.outline.iter().find(|feature| feature.id() == id)),
        cache,
        None,
    )
}

/// Source contours of an arbitrary feature set, resolving geometry the accepted cache
/// does not hold (an inactive version's current projection).
///
/// Used by settlement to compare a reviewed projection with the current one: the
/// composition is the same one the board path uses, so a reviewed shape and its later
/// recomputation are comparable without exposing the private cache.
pub fn feature_source_contours(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    features: &[OutlineFeature],
) -> Vec<Contour> {
    let mut local = cache.clone();
    for feature in features {
        local.paths.insert(
            feature.id().into(),
            (feature.clone(), feature_geometry(doc, feature)),
        );
    }
    compose(features.iter(), &local, None).source
}
pub fn valid_polygon(points: &[Vec2]) -> bool {
    if automatic::check_persisted_path_size(points.len()).is_err() {
        return false;
    }
    automatic::persisted_simple(&points.iter().copied().map(point).collect()).unwrap_or(false)
}

pub fn board_outline_scenes(doc: &ProjectDoc, cache: &OutlineCache) -> Vec<BoardOutlineScene> {
    doc.boards
        .iter()
        .map(|board| {
            let (mut result, _) = board_composition(doc, cache, board);
            take_board_outline_scene(doc, board, &mut result)
        })
        .collect()
}

fn take_board_outline_scene(
    doc: &ProjectDoc,
    board: &Board,
    result: &mut ComposedOutline,
) -> BoardOutlineScene {
    // A linked refinement's material bridges follow its current projection.
    let bridges = match crate::outline_versions::active_version(doc, &board.id) {
        Some(version) if version.ownership.is_fixed() => {
            crate::outline_versions::active_snapshot(doc, &board.id)
                .map(|snapshot| snapshot.bridges.clone())
                .unwrap_or_else(|| std::mem::take(&mut result.bridges))
        }
        _ => std::mem::take(&mut result.bridges),
    };
    BoardOutlineScene {
        board_id: board.id.clone(),
        source_contours: std::mem::take(&mut result.source),
        bridges,
        gaps: std::mem::take(&mut result.gaps),
        case_outline: None,
    }
}

fn take_case_outline(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board: &Board,
    result: &mut ComposedOutline,
) -> Option<CaseOutlineProjection> {
    // Case drops second-board pair records after materializing them. Keep those
    // scopes on the direct path until their projected outline inputs are proven equal.
    if doc.mirrored_pairs.iter().any(|pair| {
        matches!(
            pair.destination,
            boardstudio_model::mirrored_half::MirrorDestination::SecondBoard(_)
        )
    }) || crate::outline_versions::active_snapshot(doc, &board.id).is_some()
    {
        return None;
    }
    // A generated board reads its ordered IDs from the document. A project-wide
    // cache entry can instead come from a different board's active snapshot.
    if board.outline_ids.iter().enumerate().any(|(index, id)| {
        cache.shadowed.contains(id)
            || board.outline_ids[..index].contains(id)
            || !cache.paths.get(id).is_some_and(|(cached, _)| {
                doc.outline.iter().find(|feature| feature.id() == id) == Some(cached)
            })
    }) {
        return None;
    }
    Some(
        if let Some(finding) = result
            .findings
            .iter()
            .find(|finding| finding.severity == Severity::Error)
        {
            CaseOutlineProjection::Failed(finding.message.as_str().into())
        } else if result.base_contours.is_some() || !result.mounting_tabs.is_empty() {
            CaseOutlineProjection::PcbFeatures(std::sync::Arc::new(CasePcbFeatures {
                base_contours: result.base_contours.take(),
                mounting_tabs: std::mem::take(&mut result.mounting_tabs),
            }))
        } else {
            CaseOutlineProjection::Unchanged
        },
    )
}

#[derive(Clone, Default)]
pub struct BoardSceneGeometry {
    pub contours: Vec<BoardContours>,
    pub outlines: Vec<BoardOutlineScene>,
    pub findings: Vec<Finding>,
    pub markers: Vec<FindingMarker>,
}

impl BoardSceneGeometry {
    fn push_board(
        &mut self,
        doc: &ProjectDoc,
        cache: &OutlineCache,
        board: &Board,
        mut result: ComposedOutline,
        problem: Option<LinkedProblem>,
    ) {
        let mut outline = take_board_outline_scene(doc, board, &mut result);
        if problem.is_none() {
            outline.case_outline = take_case_outline(doc, cache, board, &mut result);
        }
        self.outlines.push(outline);
        self.contours.push(finish_board_contours(
            board,
            result,
            problem,
            &mut self.findings,
            &mut self.markers,
        ));
    }
}

/// Project the source and fabricated outlines from one composition per board.
pub fn board_scene_geometry(doc: &ProjectDoc, cache: &OutlineCache) -> BoardSceneGeometry {
    let mut scene = BoardSceneGeometry::default();
    for board in &doc.boards {
        let (result, problem) = board_composition(doc, cache, board);
        scene.push_board(doc, cache, board, result, problem);
    }
    scene
}

pub fn board_contours(
    doc: &ProjectDoc,
    cache: &OutlineCache,
) -> (Vec<BoardContours>, Vec<Finding>, Vec<FindingMarker>) {
    let mut boards = Vec::with_capacity(doc.boards.len());
    let mut findings = vec![];
    let mut markers = vec![];
    for board in &doc.boards {
        let (result, problem) = board_composition(doc, cache, board);
        boards.push(finish_board_contours(
            board,
            result,
            problem,
            &mut findings,
            &mut markers,
        ));
    }
    (boards, findings, markers)
}

fn finish_board_contours(
    board: &Board,
    result: ComposedOutline,
    problem: Option<LinkedProblem>,
    findings: &mut Vec<Finding>,
    markers: &mut Vec<FindingMarker>,
) -> BoardContours {
    markers.extend(corner_markers_for(&board.id, &result.corner_locations));
    if let Some(problem) = problem {
        // The last valid shape is what the board displays; the finding identifies
        // the board and version it belongs to and locates it on the workbench.
        markers.push(FindingMarker {
            finding_id: problem.finding_id(&board.id),
            board_id: board.id.clone(),
            contours: result
                .contours
                .iter()
                .filter(|contour| !contour.hole)
                .cloned()
                .collect(),
        });
    }
    findings.extend(result.findings.into_iter().map(|problem| {
        Finding {
            id: format!("board:{}:feature:{}", board.id, problem.id),
            severity: problem.severity,
            scope: Scope::Pcb,
            message: problem.message,
            target_ids: vec![board.id.clone()]
                .into_iter()
                .chain(problem.target_ids)
                .collect(),
        }
    }));
    BoardContours {
        board_id: board.id.clone(),
        contours: result.contours,
    }
}

pub fn part_valid(part: &Part, doc: &ProjectDoc) -> bool {
    doc.definitions
        .iter()
        .any(|def| def.id == part.definition_id)
}

/// Mark only the vertices where finishing actually reduced the requested size.
fn corner_markers_for(board_id: &str, locations: &[Vec2]) -> Vec<crate::model::FindingMarker> {
    if locations.is_empty() {
        return vec![];
    }
    let contours: Vec<_> = locations
        .iter()
        .map(|p| Contour {
            hole: false,
            points: vec![
                Vec2 {
                    x: p.x - 0.8,
                    y: p.y - 0.8,
                },
                Vec2 {
                    x: p.x + 0.8,
                    y: p.y - 0.8,
                },
                Vec2 {
                    x: p.x + 0.8,
                    y: p.y + 0.8,
                },
                Vec2 {
                    x: p.x - 0.8,
                    y: p.y + 0.8,
                },
            ],
        })
        .collect();
    [
        "outline:corners:fitted".to_owned(),
        format!("board:{board_id}:feature:outline:corners:fitted"),
    ]
    .into_iter()
    .map(|finding_id| crate::model::FindingMarker {
        finding_id,
        board_id: board_id.to_owned(),
        contours: contours.clone(),
    })
    .collect()
}

/// The split coordinate of a part: the origin of the unanchored root of the matrix that owns
/// it. A part outside any matrix has only its own pose.
fn split_x(doc: &ProjectDoc, part: &Part) -> Result<f64, String> {
    let Some(owner) = doc
        .matrices
        .iter()
        .find(|matrix| matrix.part_ids.contains(&part.id))
    else {
        // Ticket 12: independent parts group by their evaluated board pose,
        // so a half-frame part stays on its own half's island.
        return Ok(crate::matrix::layout::evaluated_part_pose(doc, part).at.x);
    };
    let mut root = crate::matrix::evaluation::logical_matrix(&owner.id, doc)?;
    for _ in 0..=doc.matrices.len() {
        let Some(anchor) = root.anchor.as_ref() else {
            // Half-frame origins are relative to the half offset; compare in
            // board space so each half still groups on its own side.
            return Ok(match crate::matrix::layout::half_offset(doc, &root.id) {
                Some(offset) => root.origin.x + offset.x,
                None => root.origin.x,
            });
        };
        root = crate::matrix::evaluation::logical_matrix(&anchor.matrix_id, doc)?;
    }
    Err(format!("Matrix anchors of {} form a cycle", owner.id))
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
                let angle = if ccw {
                    (finish - start).rem_euclid(TAU)
                } else {
                    -(start - finish).rem_euclid(TAU)
                };
                let radius = crate::geometry2d::distance(from, center);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_scale_overlay_reports_invalid_subject_and_clip_coordinates() {
        let valid = [[0., 0.], [1., 0.], [0., 1.]];
        for invalid in [f64::NAN, f64::INFINITY, 1e20] {
            let bad = [[0., 0.], [invalid, 0.], [0., 1.]];
            for (subject, clip) in [(&bad, &valid), (&valid, &bad)] {
                assert!(
                    overlay_fixed_scale(
                        &subject.as_slice(),
                        &clip.as_slice(),
                        BooleanOverlayRule::Union
                    )
                    .is_err()
                );
            }
        }
        assert_eq!(
            overlay_fixed_scale(
                &valid.as_slice(),
                &valid.as_slice(),
                BooleanOverlayRule::Difference
            ),
            Ok(vec![]),
        );
    }
    use crate::model::{PartDefinition, PartKind, Pose2, Side};

    #[test]
    fn linked_halves_do_not_bridge_automatic_envelopes() {
        let mut doc = fixture(2);
        doc.parts[1].pose.at.x = 40.0;
        doc.outline.truncate(1);
        if let OutlineFeature::PartEnvelope {
            part_ids, settings, ..
        } = &mut doc.outline[0]
        {
            *part_ids = vec!["key-0".into(), "key-1".into()];
            settings.bridge_width = 10.0;
        }
        doc.layouts = serde_json::from_value(serde_json::json!([
            {"id":"left","name":"Left","boardId":"board","matrixIds":["left-matrix"],"partIds":["key-0"]},
            {"id":"right","name":"Right","boardId":"board","matrixIds":["right-matrix"],"partIds":["key-1"],"mirrorLink":{"sourceId":"left","axisX":20.0}}
        ])).unwrap();
        let shapes = feature_geometry(&doc, &doc.outline[0]).unwrap().shapes;
        assert_eq!(
            shapes.len(),
            2,
            "split halves must retain separate outlines"
        );
    }

    #[test]
    fn outline_clipper_matches_fresh_overlays_in_order_and_coordinate_bits() {
        let mut clipper = OutlineClipper::default();
        let exterior = [[-17.005, -9.0], [15.1, -9.0], [15.1, 10.0], [-17.005, 10.0]];
        let hole = [[-2.0, -2.0], [-2.0, 2.0], [2.0, 2.0], [2.0, -2.0]];
        let near_edge = [[15.0999, -5.0], [20.0, 2.25], [40.0, 4.5], [8.75, 5.0]];
        let island = [[800.0, 1.0], [825.0, 1.0], [825.0, 2.0], [800.0, 2.0]];
        let mut shapes = Shapes::new();
        for (path, rule, fill) in [
            (&exterior, OverlayRule::Union, FillRule::NonZero),
            (&hole, OverlayRule::Difference, FillRule::EvenOdd),
            (&near_edge, OverlayRule::Union, FillRule::NonZero),
            (&island, OverlayRule::Union, FillRule::EvenOdd),
            (&exterior, OverlayRule::Difference, FillRule::EvenOdd),
        ] {
            let fresh = shapes.overlay(path, rule, fill);
            shapes = clipper.overlay(&shapes, path, rule, fill);
            assert_eq!(shapes, fresh);
            assert!(
                shapes
                    .iter()
                    .flatten()
                    .flatten()
                    .zip(fresh.iter().flatten().flatten())
                    .all(
                        |(actual, expected)| actual.map(f64::to_bits) == expected.map(f64::to_bits)
                    )
            );
        }
    }

    #[test]
    fn ensure_ccw_and_cw_orient_rings() {
        let cw = [[0.0, 0.0], [0.0, 2.0], [2.0, 2.0], [2.0, 0.0]];
        let ccw = ensure_ccw(&cw);
        assert!(signed_ring_area(&ccw) > 0.0);
        assert_eq!(ensure_ccw(&ccw), ccw);
        assert!(signed_ring_area(&ensure_cw(&ccw)) < 0.0);
        assert_eq!(ensure_ccw(&[[1.0, 1.0]]), vec![[1.0, 1.0]]);
    }

    #[test]
    fn non_zero_overlay_unions_overlapping_ccw_shapes_in_one_call() {
        let a = ensure_ccw(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]);
        let b = ensure_ccw(&[[2.0, 0.0], [6.0, 0.0], [6.0, 4.0], [2.0, 4.0]]);
        let subject: Vec<Vec<[f64; 2]>> = vec![a, b];
        let empty: Vec<[f64; 2]> = vec![];
        let shapes = overlay_non_zero(&subject, &empty, BooleanOverlayRule::Union);
        assert_eq!(shapes.len(), 1);
        let area: f64 = shapes[0]
            .iter()
            .map(|path| signed_ring_area(path).abs())
            .sum();
        assert!((area - 24.0).abs() < 1e-9, "union area {area}");
        let mut clipper = OutlineClipper::default();
        assert_eq!(
            clipper.overlay_non_zero(&subject, &empty, BooleanOverlayRule::Union),
            shapes
        );
    }

    #[test]
    fn direct_board_outline_matches_full_projection() {
        let mut doc = fixture(3);
        doc.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: doc.outline.iter().map(|f| f.id().to_owned()).collect(),
            part_ids: doc.parts.iter().map(|part| part.id.clone()).collect(),
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let (cache, _, _) = outlines(&doc, None, &[]);
        let full = resolve_board_outline(&doc, &cache, "board").unwrap();
        let direct = resolve_board_outline_direct(&doc, "board").unwrap();
        assert_eq!(
            serde_json::to_value(&direct.board_contours).unwrap(),
            serde_json::to_value(&full.board_contours).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&direct.base_board_contours).unwrap(),
            serde_json::to_value(&full.base_board_contours).unwrap()
        );
        assert!(resolve_board_outline_direct(&doc, "missing").is_err());
    }

    #[test]
    fn generated_case_outline_omits_a_feature_shadowed_by_another_board() {
        let mut doc = fixture(1);
        doc.boards = serde_json::from_value(serde_json::json!([
            {"id":"generated","name":"Generated","outlineIds":["edge-0"],"partIds":["key-0"],"netIds":[],"thickness":1.6},
            {"id":"fixed","name":"Fixed","outlineIds":[],"partIds":[],"netIds":[],"thickness":1.6}
        ])).unwrap();
        doc.board_outlines = serde_json::from_value(serde_json::json!([
            {"boardId":"fixed","activeVersionId":"fixed-version","versions":[
                {"id":"fixed-version","name":"Fixed","source":{"revision":0},"geometry":{
                    "features":[{"id":"edge-0","kind":"rect","center":{"x":50,"y":50},
                        "size":{"x":10,"y":10},"radius":0,"operation":"add"}],
                    "settings":{},"expectedRegions":1
                }}
            ]}
        ]))
        .unwrap();
        let (cache, _, _) = outlines(&doc, None, &[]);
        let projected = board_scene_geometry(&doc, &cache);
        let direct = resolve_board_outline_direct(&doc, "generated").unwrap();
        assert_ne!(projected.contours[0].contours, direct.board_contours);
        assert!(projected.outlines[0].case_outline.is_none());
    }

    #[test]
    fn repeated_envelopes_still_resolve_each_side_and_keycap_override() {
        let mut doc = fixture(5);
        doc.definitions[0].courtyard = vec![
            Vec2 { x: -1.0, y: -2.0 },
            Vec2 { x: 4.0, y: -2.0 },
            Vec2 { x: 4.0, y: 2.0 },
            Vec2 { x: -1.0, y: 2.0 },
        ];
        for (part, x) in doc.parts.iter_mut().zip([0.0, 1.0, 2.0, 3.0, 4.0]) {
            part.pose.at.x = x;
        }
        doc.parts[2].side = Side::Back;
        doc.parts[3].keycap = Some(Vec2 { x: 2.0, y: 4.0 });
        doc.parts[4].keycap = Some(Vec2 { x: 4.0, y: 4.0 });
        doc.outline.truncate(1);
        let OutlineFeature::PartEnvelope {
            part_ids, margin, ..
        } = &mut doc.outline[0]
        else {
            unreachable!();
        };
        *part_ids = doc.parts.iter().map(|part| part.id.clone()).collect();
        *margin = 0.0;

        let (_, contours, _) = outlines(&doc, None, &[]);
        assert_eq!(contours.len(), 1);
        let x: Vec<_> = contours[0].points.iter().map(|point| point.x).collect();
        assert_eq!(x.iter().copied().reduce(f64::min), Some(-2.0));
        assert_eq!(x.into_iter().reduce(f64::max), Some(6.0));

        doc.parts[4].keycap.as_mut().unwrap().x = 0.0;
        let (_, contours, findings) = outlines(&doc, None, &[]);
        assert!(contours.is_empty());
        assert!(findings.iter().any(|finding| {
            finding.id == "outline:edge-0:invalid"
                && finding.message == "Keycap dimensions must be positive"
        }));
    }

    #[test]
    fn oversized_authored_outline_stays_saved_and_reports_a_finding() {
        let mut doc = fixture(1);
        let points = (0..=automatic::MAX_PERSISTED_OUTLINE_POINTS)
            .map(|index| {
                let angle = std::f64::consts::TAU * index as f64
                    / (automatic::MAX_PERSISTED_OUTLINE_POINTS + 1) as f64;
                Vec2 {
                    x: angle.cos() * 20.0,
                    y: angle.sin() * 20.0,
                }
            })
            .collect();
        doc.outline[0] = OutlineFeature::Polygon {
            anchor_part_id: None,
            id: "large-outline".into(),
            points,
            operation: crate::model::Operation::Add,
        };

        let (cache, _, findings) = outlines(&doc, None, &[]);

        assert!(matches!(
            &doc.outline[0],
            OutlineFeature::Polygon { points, .. }
                if points.len() == automatic::MAX_PERSISTED_OUTLINE_POINTS + 1
        ));
        assert!(findings.iter().any(|finding| {
            finding.id == "outline:large-outline:invalid" && finding.message.contains("1024 points")
        }));
        assert!(cache.paths["large-outline"].1.is_err());
    }

    const PITCH: f64 = 19.05;

    fn fixture(keys: usize) -> ProjectDoc {
        let mut doc = ProjectDoc::empty("bench", "Benchmark");
        doc.definitions.push(PartDefinition {
            hardware_profile: None,
            input_profile: None,
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
            id: "switch".into(),
            name: "Switch".into(),
            kind: PartKind::Switch,
            courtyard: vec![
                Vec2 { x: -7.0, y: -7.0 },
                Vec2 { x: 7.0, y: -7.0 },
                Vec2 { x: 7.0, y: 7.0 },
                Vec2 { x: -7.0, y: 7.0 },
            ],
            pads: vec![],
            models: None,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: Default::default(),
            matrix_terminals: None,
            envelope_notice: None,
            generator: None,
        });
        for index in 0..keys {
            let id = format!("key-{index}");
            doc.parts.push(Part {
                anchor: None,
                id: id.clone(),
                definition_id: "switch".into(),
                reference: format!("SW{}", index + 1),
                pose: Pose2 {
                    at: Vec2 {
                        x: (index % 20) as f64 * PITCH,
                        y: (index / 20) as f64 * PITCH,
                    },
                    rotation: 0.0,
                },
                side: Side::Front,
                locked: None,
                keycap: None,
                outline: None,
                properties: None,
                generator_parameters: None,
            });
            doc.outline.push(OutlineFeature::PartEnvelope {
                connections: vec![],
                id: format!("edge-{index}"),
                part_ids: vec![id],
                settings: Default::default(),
                margin: 1.0,
                operation: Operation::Add,
            });
        }
        doc
    }

    #[test]
    fn finishing_findings_retain_outline_targets() {
        let mut doc = fixture(1);
        if let OutlineFeature::PartEnvelope { settings, .. } = &mut doc.outline[0] {
            settings.size = 100.0;
            settings.corners = crate::model::CornerStyle::Fillet;
        }
        let (cache, _, findings) = outlines(&doc, None, &[]);
        let fitted = findings
            .iter()
            .find(|finding| finding.id == "outline:corners:fitted")
            .expect("oversized corners should be fitted");
        assert_eq!(fitted.target_ids, vec!["edge-0"]);
        let (_, _, cached) = outlines(&doc, Some(&cache), &[]);
        assert_eq!(
            serde_json::to_value(findings).unwrap(),
            serde_json::to_value(cached).unwrap()
        );
    }

    #[test]
    fn rounded_rect_uses_physical_chord_tolerance() {
        let small = rect(Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 2.0, y: 2.0 }, 0.5);
        let large = rect(Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 200.0, y: 200.0 }, 50.0);
        assert!(large.len() > small.len());
        assert!(large.len() <= (MAX_ARC_SEGMENTS + 1) * 4);
        for (radius, path) in [(0.5, small), (50.0, large)] {
            let segments = path.len() / 4 - 1;
            let sagitta =
                radius * (1.0 - (std::f64::consts::FRAC_PI_2 / segments as f64 / 2.0).cos());
            assert!(sagitta <= MAX_CHORD_ERROR_MM);
        }
    }

    #[test]
    fn cached_move_matches_full_and_reuses_paths() {
        let mut doc = fixture(4);
        let (old, _, _) = outlines(&doc, None, &[]);
        doc.parts[0].pose.at.x += 3.0;
        let (cached, contours, findings) = outlines(&doc, Some(&old), &["key-0".into()]);
        let (full, expected, expected_findings) = outlines(&doc, None, &[]);
        assert_eq!(contours, expected);
        assert_eq!(findings, expected_findings);
        assert_ne!(cached.paths["edge-0"].1, old.paths["edge-0"].1);
        assert_eq!(cached.paths["edge-1"].1, old.paths["edge-1"].1);
        assert_eq!(cached.paths["edge-0"].1, full.paths["edge-0"].1);
    }

    #[test]
    fn stagger_envelope_cache_keeps_only_stationary_offsets_and_one_ordered_prefix() {
        let mut doc = fixture(4);
        doc.outline.truncate(1);
        let OutlineFeature::PartEnvelope { part_ids, .. } = &mut doc.outline[0] else {
            unreachable!();
        };
        // Union order follows the document's parts, regardless of feature membership order.
        *part_ids = doc.parts.iter().rev().map(|part| part.id.clone()).collect();
        doc.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec!["edge-0".into()],
            part_ids: part_ids.clone(),
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        doc.parts[0].pose.rotation = 7.0;
        doc.parts[1].side = Side::Back;
        let (accepted, _, _) = outlines(&doc, None, &[]);
        let mut envelopes = EnvelopeCache::default();
        for (index, value, prefix_len, offset_count) in [
            (3, 0.125, 3, 3),
            (3, -4.0, 3, 3),
            (0, 27.123, 3, 4),
            (3, 4.125, 3, 4),
            (2, -7.0, 2, 4),
            (2, 1.125, 2, 4),
            (3, 3.125, 3, 4),
        ] {
            doc.parts[index].pose.at.y = value;
            let moved = [doc.parts[index].id.clone()];
            let ((cache, contours, findings), board) =
                outlines_with_board_reuse(&doc, &accepted, &moved, &mut envelopes);
            let (expected, cold_contours, cold_findings) = outlines(&doc, None, &[]);
            assert_eq!(cache.paths, expected.paths);
            let board = board.unwrap();
            assert_eq!(board.contours, board_contours(&doc, &expected).0);
            assert_eq!(board.outlines, board_outline_scenes(&doc, &expected));
            assert_eq!(contours, cold_contours);
            assert_eq!(findings, cold_findings);
            assert_eq!(envelopes.offsets.len(), offset_count);
            assert_eq!(envelopes.prefixes.len(), 1);
            assert_eq!(envelopes.prefixes[&0].0, prefix_len);
            doc.parts[index].pose.at.y = 0.0;
        }
    }

    #[test]
    fn part_to_world_bit_order() {
        // Pinned bitwise: poses are persisted and hashed, so even a 1-ULP
        // drift from reordering the transform breaks saved geometry.
        let pose = Pose2 {
            at: Vec2 { x: 10.5, y: -3.75 },
            rotation: 90.0,
        };
        // These inputs are order-sensitive: at 90 deg, reassociating Y changes
        // the last bit; at 123 deg (back face), reassociating either axis
        // changes the last bit, so the pins below catch any reordering.
        let point = Vec2 { x: 1.1, y: -2.25 };
        let front = part_to_world(point, &pose, Side::Front);
        assert_eq!(front.x.to_bits(), 0x4029800000000000);
        assert_eq!(front.y.to_bits(), 0xc005333333333333);
        let back = part_to_world(point, &pose, Side::Back);
        assert_eq!(back.x.to_bits(), 0x4029800000000000);
        assert_eq!(back.y.to_bits(), 0xc013666666666666);
        let rotated = Pose2 {
            at: pose.at,
            rotation: 123.0,
        };
        let front_rotated = part_to_world(point, &rotated, Side::Front);
        assert_eq!(front_rotated.x.to_bits(), 0x4027936864e8c357);
        assert_eq!(front_rotated.y.to_bits(), 0xbff9a1e47da812df);
        let back_rotated = part_to_world(point, &rotated, Side::Back);
        assert_eq!(back_rotated.x.to_bits(), 0x4029f8e3a2883a1f);
        assert_eq!(back_rotated.y.to_bits(), 0xc00b93a90ecd7090);
        // The outline-controls entry point delegates bit-identically.
        assert_eq!(
            crate::outline_controls::world(point, &pose, Side::Front),
            front
        );
        assert_eq!(
            crate::outline_controls::world(point, &pose, Side::Back),
            back
        );
    }
}
