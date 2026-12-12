//! Automatic perimeter construction in board coordinates. Authored cutouts are composed later.
#[path = "outline_cleanup.rs"]
mod cleanup;
#[path = "outline/pcb_features.rs"]
mod pcb_features;
use crate::geometry2d::{
    FloatPath as Path, FloatShapes as Shapes, MAX_ARC_SEGMENTS, MAX_CHORD_ERROR_MM, OutlineClipper,
    SCALE, add, check_persisted_path_size, distance, path_cross as cross, path_sub as sub,
    persisted_simple, polygon_path, rounded_rect_path as rect, scale, shapes_ref_to_contours,
    simple, snap, sub as delta,
};
use crate::model::{
    Board, Contour, CornerStyle, CourtyardSource, ExactRing, FlexSlotSpec, MountingTabInterface,
    OutlineSettings, Part, PartDefinition, PartKind, Pose2, ProjectDoc, ResolvedMountingTab,
    RingSegment, Side, Vec2,
};
use boardstudio_contracts::{path_contains, path_signed_area};
pub(super) use cleanup::automatic_bridge_id;
pub(crate) use cleanup::clean_ring;
use i_overlay::{
    core::{fill_rule::FillRule, overlay_rule::OverlayRule},
    i_float::{
        adapter::FloatPointAdapter,
        float::rect::FloatRect,
        int::{angle::Angle, point::IntPoint},
    },
    i_shape::{float::adapter::ShapesToFloat, int::shape::IntShapes},
    mesh::{
        float::{
            outline::offset::OutlineOffset,
            style::{LineJoin, OutlineStyle},
        },
        int::{
            outline::offset::IntOutlineOffset,
            style::{IntLineJoin, IntOutlineStyle},
        },
    },
};
pub(super) use pcb_features::{
    compose_exact_pcb_features, compose_pcb_features, has_pcb_features, has_pcb_tabs,
    pcb_feature_arcs,
};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct FeatureShape {
    pub(super) shapes: Shapes,
    pub(super) notices: Vec<String>,
    pub(super) bridges: Vec<crate::model::OutlineBridge>,
    pub(super) gaps: Vec<crate::model::OutlineGap>,
    /// World component bodies (courtyards) that corner finishing must not cut into.
    pub(super) protected: Vec<Path>,
}

#[derive(Default)]
pub(super) struct PcbFeatures {
    pub(super) contours: Option<Vec<Contour>>,
    pub(super) tabs: Vec<ResolvedMountingTab>,
}

fn length(a: [f64; 2]) -> f64 {
    a[0].hypot(a[1])
}
fn on_segment(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> bool {
    cross(sub(b, a), sub(p, a)).abs() < 1e-8
        && (0..2).all(|i| p[i] >= a[i].min(b[i]) - 1e-8 && p[i] <= a[i].max(b[i]) + 1e-8)
}

fn snap_shapes(shapes: &mut Shapes) {
    for shape in shapes {
        for ring in shape {
            for point in ring {
                point[0] = snap(point[0]);
                point[1] = snap(point[1]);
            }
        }
    }
}

fn path_bounds(path: &Path) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &[x, y] in path {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    [min_x, min_y, max_x, max_y]
}

fn bounds_min_distance(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dx = (a[0] - b[2]).max(b[0] - a[2]).max(0.0);
    let dy = (a[1] - b[3]).max(b[1] - a[3]).max(0.0);
    dx.hypot(dy)
}

fn nearest(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let d = sub(b, a);
    let v = sub(p, a);
    let t = ((v[0] * d[0] + v[1] * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0.0, 1.0);
    [a[0] + t * d[0], a[1] + t * d[1]]
}
fn bridge_endpoint_less(p: [f64; 2], n: [f64; 2], best: [[f64; 2]; 2]) -> bool {
    // Canonical unordered endpoint order so near-tied bridge sites resolve
    // identically regardless of shape/vertex iteration order or ring direction.
    let mut candidate = [p, n];
    candidate.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    let mut current = best;
    current.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    candidate[0][0]
        .total_cmp(&current[0][0])
        .then_with(|| candidate[0][1].total_cmp(&current[0][1]))
        .then_with(|| candidate[1][0].total_cmp(&current[1][0]))
        .then_with(|| candidate[1][1].total_cmp(&current[1][1]))
        .is_lt()
}

fn polygon_centroid(ring: &Path) -> [f64; 2] {
    let mut area2 = 0.0;
    let mut cx = 0.0;
    let mut cy = 0.0;
    for (p, q) in ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .take(ring.len())
    {
        let cross = p[0] * q[1] - q[0] * p[1];
        area2 += cross;
        cx += (p[0] + q[0]) * cross;
        cy += (p[1] + q[1]) * cross;
    }
    if area2.abs() > 1e-12 {
        [cx / (3.0 * area2), cy / (3.0 * area2)]
    } else if !ring.is_empty() {
        let inv = 1.0 / ring.len() as f64;
        [
            ring.iter().map(|p| p[0]).sum::<f64>() * inv,
            ring.iter().map(|p| p[1]).sum::<f64>() * inv,
        ]
    } else {
        [0.0, 0.0]
    }
}

fn bridge_tie_less(
    p: [f64; 2],
    n: [f64; 2],
    pair_center: [f64; 2],
    best: &([f64; 2], [f64; 2], f64),
) -> bool {
    let mid = [(p[0] + n[0]) * 0.5, (p[1] + n[1]) * 0.5];
    let center_dist = length(sub(mid, pair_center));
    if center_dist < best.2 - 1e-9 {
        return true;
    }
    if (center_dist - best.2).abs() <= 1e-9 {
        return bridge_endpoint_less(p, n, [best.0, best.1]);
    }
    false
}

fn bridge(shapes: &Shapes, width: f64) -> (Path, [[f64; 2]; 2]) {
    let bounds: Vec<[f64; 4]> = shapes.iter().map(|s| path_bounds(&s[0])).collect();
    let centroids: Vec<[f64; 2]> = shapes.iter().map(|s| polygon_centroid(&s[0])).collect();
    let mut best = (f64::INFINITY, [0.0; 2], [0.0; 2], f64::INFINITY);
    for i in 0..shapes.len() {
        for j in i + 1..shapes.len() {
            if bounds_min_distance(bounds[i], bounds[j]) > best.0 + 1e-9 {
                continue;
            }
            let pair_center = [
                (centroids[i][0] + centroids[j][0]) * 0.5,
                (centroids[i][1] + centroids[j][1]) * 0.5,
            ];
            for (a, b) in [
                (&shapes[i][0], &shapes[j][0]),
                (&shapes[j][0], &shapes[i][0]),
            ] {
                let samples = a
                    .iter()
                    .zip(a.iter().cycle().skip(1))
                    .take(a.len())
                    .map(|(p, q)| [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0])
                    .chain(a.iter().copied());
                for p in samples {
                    for (q, r) in b.iter().zip(b.iter().cycle().skip(1)).take(b.len()) {
                        let n = nearest(p, *q, *r);
                        let distance = length(sub(n, p));
                        let mid = [(p[0] + n[0]) * 0.5, (p[1] + n[1]) * 0.5];
                        let center_dist = length(sub(mid, pair_center));
                        if distance < best.0 - 1e-9 {
                            best = (distance, p, n, center_dist);
                        } else if (distance - best.0).abs() <= 1e-9
                            && bridge_tie_less(p, n, pair_center, &(best.1, best.2, best.3))
                        {
                            best = (best.0.min(distance), p, n, center_dist);
                        }
                    }
                }
            }
        }
    }
    let (distance, a, b, _) = best;
    if distance < 1e-9 {
        // A point contact still needs a web with positive area.
        return (
            rect(Vec2 { x: a[0], y: a[1] }, Vec2 { x: width, y: width }, 0.0),
            [a, b],
        );
    }
    let u = [(b[0] - a[0]) / distance, (b[1] - a[1]) / distance];
    let v = [-u[1] * width / 2.0, u[0] * width / 2.0];
    // Extend into both islands so quantization cannot leave a point-only connection.
    let a = [a[0] - u[0] * width / 2.0, a[1] - u[1] * width / 2.0];
    let b = [b[0] + u[0] * width / 2.0, b[1] + u[1] * width / 2.0];
    (
        vec![
            [a[0] - v[0], a[1] - v[1]],
            [b[0] - v[0], b[1] - v[1]],
            [b[0] + v[0], b[1] + v[1]],
            [a[0] + v[0], a[1] + v[1]],
        ],
        [best.1, best.2],
    )
}
#[derive(PartialEq)]
enum LocalEnvelope<'a> {
    Keycap(Vec2),
    /// The definition plus the part keycap that can size an inferred courtyard.
    Courtyard(&'a str, Option<Vec2>),
}

type OffsetKey = (u64, Vec<[u64; 2]>);
type QuadOffsetKey = (i32, [IntPoint<i32>; 4]);
const ENVELOPE_MITER_JOIN: LineJoin<f64> = LineJoin::Miter(0.1);

// The common switch/keycap path has four points. Within a projection, reuse
// only the integer offset solution of the last matching input. Conversion in
// both directions still uses the current world path's adapter.
struct QuadOffsets {
    style: IntOutlineStyle,
    padding: f64,
    previous: Option<(QuadOffsetKey, IntShapes<i32>)>,
}

impl QuadOffsets {
    fn new() -> Self {
        let float_style = OutlineStyle::default().line_join(ENVELOPE_MITER_JOIN);
        let join = IntLineJoin::from(&float_style.join);
        let IntLineJoin::Miter(angle) = join else {
            unreachable!()
        };
        // Match i_overlay 9's OutlineSolver::prepare and int_style for
        // expand_envelope, including the padded bounds and join angle.
        let padding = 1.1 * (1_u32 << 30) as f64 / Angle::from_bits(angle.bits() / 2).sin() as f64;
        let mut style = IntOutlineStyle::new(0)
            .line_join(join)
            .math(float_style.math);
        if let Some(min_turn) = Angle::from_radians(float_style.miter_min_turn) {
            style = style.miter_min_turn(min_turn);
        }
        Self {
            style,
            padding,
            previous: None,
        }
    }

    fn expand(&mut self, path: &[[f64; 2]; 4], margin: f64) -> Option<Shapes> {
        let mut bounds = FloatRect::with_iter(path.iter()).ok()??;
        bounds.add_offset((margin + margin) * self.padding).ok()?;
        let adapter =
            FloatPointAdapter::<_, i32>::try_with_scale_conservative(bounds, SCALE).ok()?;
        let key = (
            adapter.round_len_to_int(margin),
            path.map(|point| adapter.float_to_int(&point)),
        );
        if let Some((previous, shapes)) = &self.previous
            && *previous == key
        {
            return Some(shapes.to_float(&adapter));
        }
        // These are the same default CCW/positive-fill integer offset and
        // extraction options as the float solver. Its f64/i32 route has no
        // float cleanup pass. Keep the output in the solver's contour order.
        let shapes = key.1.outline(&self.style.offset(key.0)).ok()?;
        let expanded = shapes.to_float(&adapter);
        self.previous = Some((key, shapes));
        Some(expanded)
    }
}

#[derive(Default)]
pub struct EnvelopeCache {
    pub(super) offsets: BTreeMap<OffsetKey, Shapes>,
    pub(super) prefixes: BTreeMap<usize, (usize, Shapes)>,
}

pub(super) struct EnvelopeReuse<'a> {
    pub moved: BTreeSet<&'a str>,
    pub cache: &'a mut EnvelopeCache,
    pub feature_index: usize,
}

impl EnvelopeReuse<'_> {
    fn expand(&mut self, path: &Path, margin: f64) -> Result<Shapes, String> {
        // Offset depends only on the ordered world vertices and the margin.
        // Key after orientation and rounding to preserve the original offset
        // inputs even when a part moves by less than one grid point.
        let key = (
            margin.to_bits(),
            path.iter().map(|p| p.map(f64::to_bits)).collect(),
        );
        match self.cache.offsets.entry(key) {
            std::collections::btree_map::Entry::Occupied(entry) => Ok(entry.get().clone()),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let expanded = expand_envelope(path, margin)?;
                entry.insert(expanded.clone());
                Ok(expanded)
            }
        }
    }
}

fn expand_envelope(path: &Path, margin: f64) -> Result<Shapes, String> {
    path.outline_fixed_scale(
        &OutlineStyle::new(margin).line_join(ENVELOPE_MITER_JOIN),
        SCALE,
    )
    .map_err(|_| "Outline offset is outside supported coordinate range".into())
}

/// Derive a temporary Case perimeter from one board's physical components.
pub fn fallback_case_contours(doc: &ProjectDoc, board_id: &str) -> Result<Vec<Contour>, String> {
    let board = doc
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or_else(|| format!("Unknown board {board_id}"))?;
    let settings = OutlineSettings {
        corners: CornerStyle::Fillet,
        size: 2.0,
        bridge_width: 6.0,
        ..Default::default()
    };
    let margin = if board.part_ids.len() > 1 { 7.0 } else { 4.0 };
    let FeatureShape {
        shapes, protected, ..
    } = envelope(doc, None, &board.part_ids, margin, &settings, &[], None)?;
    let shapes = match finish(shapes.clone(), &settings, &protected) {
        Ok((finished, _, _)) => finished,
        Err(_) => {
            validate_finished_shapes(&shapes)?;
            shapes
        }
    };
    Ok(crate::geometry2d::shapes_ref_to_contours(&shapes))
}

pub(super) fn envelope(
    doc: &ProjectDoc,
    feature_id: Option<&str>,
    ids: &[String],
    margin: f64,
    settings: &OutlineSettings,
    connections: &[crate::model::OutlineConnection],
    reuse: Option<&mut EnvelopeReuse<'_>>,
) -> Result<FeatureShape, String> {
    let repair = settings.repair.clone().unwrap_or_default();
    cleanup::validate(&repair)?;
    if !margin.is_finite()
        || margin < 0.0
        || !settings.bridge_width.is_finite()
        || settings.bridge_width < 0.001
    {
        return Err(
            "Margins must be nonnegative and bridge width must be at least 0.001 mm".into(),
        );
    }
    let members: BTreeSet<_> = ids.iter().collect();
    let defs: BTreeMap<_, _> = doc.definitions.iter().map(|d| (&d.id, d)).collect();
    let selected: Vec<_> = doc
        .parts
        .iter()
        .filter(|p| {
            members.contains(&p.id)
                && defs.get(&p.definition_id).is_some_and(|definition| {
                    crate::outline_versions::contributes_to_base(p, definition)
                })
        })
        .collect();
    if selected.is_empty() && feature_id.is_none() {
        return Ok(FeatureShape {
            shapes: vec![],
            notices: vec![],
            bridges: vec![],
            gaps: vec![],
            protected: vec![],
        });
    }
    if feature_id.is_some() {
        let boards: BTreeSet<_> = doc
            .boards
            .iter()
            .filter(|b| selected.iter().any(|p| b.part_ids.contains(&p.id)))
            .map(|b| &b.id)
            .collect();
        if boards.len() > 1 {
            return Err("An automatic outline cannot bridge separate boards".into());
        }
    }
    let feature = feature_id.unwrap_or("case-fallback");
    let mut clipper = OutlineClipper::default();
    let (mut shapes, notices, envelopes, port_keepouts, protected) = union_part_envelopes(
        doc,
        &selected,
        &defs,
        feature_id,
        margin,
        repair.edge_clearance,
        reuse,
        &mut clipper,
    )?;
    if shapes.is_empty() {
        return Err("Outline has no included physical envelopes".into());
    }
    let mut bridging = Bridging {
        doc,
        feature,
        envelopes: &envelopes,
        clipper,
        bridges: vec![],
    };
    bridging.connect(connections, &mut shapes)?;
    let width = if repair.enabled {
        settings.bridge_width.max(repair.minimum_connection_width)
    } else {
        settings.bridge_width
    };
    bridging.join_islands(&mut shapes, width, feature_id.is_some())?;
    // Only automatic voids are filled; later authored differences remain holes.
    for shape in &mut shapes {
        shape.truncate(1);
    }
    // Repair an existing narrow neck before protections/cutouts are applied.
    // A protected conflict remains visible and is reported by active-outline validation.
    if repair.enabled && repair.minimum_connection_width > 0.0 {
        bridging.widen_necks(&mut shapes, repair.minimum_connection_width, selected.len())?;
    }
    let bridges = bridging.bridges;
    let gaps = cleanup::repair(
        doc,
        feature,
        &mut shapes,
        &repair,
        &envelopes,
        &port_keepouts,
    )?;
    Ok(FeatureShape {
        shapes,
        notices,
        bridges,
        gaps,
        protected,
    })
}

/// The union, missing-keycap notices, each part's envelope, the no-fill strips in
/// front of flushed ports, and each part's world body.
type PartEnvelopes<'a> = (
    Shapes,
    Vec<String>,
    Vec<(&'a str, Shapes)>,
    Vec<Path>,
    Vec<Path>,
);

/// Expand every selected part's envelope and union them in selection order,
/// returning the union, the missing-keycap notices and each part's envelope.
#[allow(clippy::too_many_arguments)]
fn union_part_envelopes<'a>(
    doc: &ProjectDoc,
    selected: &[&'a Part],
    defs: &BTreeMap<&String, &PartDefinition>,
    feature_id: Option<&str>,
    margin: f64,
    edge_clearance: f64,
    mut reuse: Option<&mut EnvelopeReuse<'_>>,
    clipper: &mut OutlineClipper,
) -> Result<PartEnvelopes<'a>, String> {
    // Every union chooses its coordinate transform from its own operands.
    // Resume with the exact accumulator before the first moved envelope.
    let prefix_len = reuse
        .as_ref()
        .map(|reuse| {
            selected
                .iter()
                .take_while(|part| !reuse.moved.contains(part.id.as_str()))
                .count()
        })
        .filter(|&len| len >= 2)
        .unwrap_or(0);
    let prefix = reuse
        .as_ref()
        .and_then(|reuse| reuse.cache.prefixes.get(&reuse.feature_index))
        .filter(|(len, _)| *len <= prefix_len);
    let (reused_len, mut shapes) = prefix.cloned().unwrap_or_default();
    let mut notices = vec![];
    let mut fallback_definitions = BTreeSet::new();
    let mut envelopes = vec![];
    let mut port_keepouts = vec![];
    let mut bodies = vec![];
    // Ticket 12: envelopes read the evaluated board pose, so half-frame
    // parts outline where the canvas draws them.
    let pose_index = crate::matrix::layout::EvaluatedPartIndex::build(doc);
    let poses: BTreeMap<&str, Pose2> = selected
        .iter()
        .map(|p| (p.id.as_str(), pose_index.evaluated_part_pose(p)))
        .collect();
    let mut last_local = None;
    let mut local_path = Vec::new();
    let mut path = Vec::new();
    let mut quad_offsets = None;
    let mut pending_batch: Shapes = Vec::new();
    for (index, p) in selected.iter().enumerate() {
        let d = defs
            .get(&p.definition_id)
            .ok_or("Outline part definition is missing")?;
        let keycap_size = if d.kind == PartKind::Switch {
            p.keycap.or(d.keycap)
        } else {
            None
        };
        if keycap_size.is_none() && d.kind == PartKind::Switch && fallback_definitions.insert(&d.id)
        {
            notices.push(format!(
                "{}: keycap dimensions are missing; using the courtyard",
                d.name
            ));
        }
        let source = (
            keycap_size.map_or(
                LocalEnvelope::Courtyard(&d.id, p.keycap),
                LocalEnvelope::Keycap,
            ),
            &p.side,
        );
        // Local validation depends only on the resolved dimensions or definition
        // courtyard and the side. World rounding and offset still use each part's pose.
        if last_local.as_ref() != Some(&source) {
            local_path = local_envelope(p, d, keycap_size)?;
            last_local = Some(source);
        }
        path.clone_from(&local_path);
        let pose = poses.get(p.id.as_str()).copied().unwrap_or(p.pose);
        bodies.extend(world_body(p, d, &pose));
        let (sin, cos) = pose.rotation.to_radians().sin_cos();
        for q in &mut path {
            let [x, y] = *q;
            *q = [
                snap(pose.at.x + x * cos - y * sin),
                snap(pose.at.y + x * sin + y * cos),
            ];
        }
        if path_signed_area(&path) < 0.0 {
            path.reverse();
        }
        let m = feature_id
            .and(p.outline.as_ref())
            .and_then(|o| o.margin)
            .unwrap_or(margin);
        if !m.is_finite() || m < 0.0 {
            return Err("Component margin must be nonnegative".into());
        }
        let expanded = expand_part(
            &mut path,
            p.id.as_str(),
            m,
            reuse.as_deref_mut(),
            &mut quad_offsets,
        )?;
        let expanded = flush_port_envelope(
            p,
            d,
            &pose,
            feature_id.is_some(),
            edge_clearance,
            expanded,
            &mut port_keepouts,
        );
        if index >= reused_len {
            pending_batch.extend(expanded.iter().cloned());
            if index + 1 == prefix_len
                && let Some(reuse) = reuse.as_deref_mut()
            {
                shapes = clipper.overlay(
                    &shapes,
                    &pending_batch,
                    OverlayRule::Union,
                    FillRule::NonZero,
                );
                snap_shapes(&mut shapes);
                pending_batch.clear();
                reuse
                    .cache
                    .prefixes
                    .insert(reuse.feature_index, (prefix_len, shapes.clone()));
            }
        }
        envelopes.push((p.id.as_str(), expanded));
    }
    if !pending_batch.is_empty() {
        shapes = clipper.overlay(
            &shapes,
            &pending_batch,
            OverlayRule::Union,
            FillRule::NonZero,
        );
        snap_shapes(&mut shapes);
    }
    Ok((shapes, notices, envelopes, port_keepouts, bodies))
}

/// One part's courtyard at its evaluated board pose (mirrored on the back side),
/// the body the finished outline must keep covering wherever the envelope did.
/// Only bodies whose overhang the outline validator blocks on are protected:
/// authored courtyards on parts that do not allow body overhang.
fn world_body(p: &Part, d: &PartDefinition, pose: &Pose2) -> Option<Path> {
    let courtyard = d.effective_courtyard(p.keycap);
    let overhang_allowed = p
        .outline
        .as_ref()
        .is_some_and(|outline| outline.allow_body_overhang);
    if courtyard.source != CourtyardSource::Authored
        || overhang_allowed
        || courtyard.points.len() < 3
    {
        return None;
    }
    let mirror = matches!(p.side, Side::Back);
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    Some(
        courtyard
            .points
            .iter()
            .map(|q| {
                let x = if mirror { -q.x } else { q.x };
                [
                    pose.at.x + x * cos - q.y * sin,
                    pose.at.y + x * sin + q.y * cos,
                ]
            })
            .collect(),
    )
}

/// The validated local envelope of one part: its keycap rectangle, or else its
/// definition courtyard, snapped and mirrored for the back side.
fn local_envelope(p: &Part, d: &PartDefinition, keycap_size: Option<Vec2>) -> Result<Path, String> {
    let mut local_path = if let Some(size) = keycap_size {
        if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
            return Err("Keycap dimensions must be positive".into());
        }
        rect(Vec2::default(), size, 0.0)
    } else {
        let courtyard = d.effective_courtyard(p.keycap);
        if courtyard.source == CourtyardSource::Missing {
            return Err(format!(
                "{}: footprint has no courtyard, pads or keycap to size its outline envelope",
                p.reference
            ));
        }
        check_persisted_path_size(courtyard.points.len())
            .map_err(|error| format!("{}: {error}", p.reference))?;
        courtyard.points.iter().map(|p| [p.x, p.y]).collect()
    };
    for point in &mut local_path {
        point[0] = snap(point[0]);
        point[1] = snap(point[1]);
    }
    if matches!(p.side, crate::model::Side::Back) {
        for point in &mut local_path {
            point[0] = -point[0];
        }
    }
    if !persisted_simple(&local_path).map_err(|error| format!("{}: {error}", p.reference))? {
        return Err(format!(
            "{}: outline envelope must be a simple polygon",
            p.reference
        ));
    }
    Ok(local_path)
}

/// One part's world envelope source (keycap rectangle or courtyard, before margin) and
/// its flush port datums at the evaluated board pose, as the automatic envelope sees
/// them. `None` when the part has no valid envelope source.
pub(crate) fn part_world_footprint(
    doc: &ProjectDoc,
    part: &Part,
    definition: &PartDefinition,
) -> Option<(Path, Vec<crate::ports::PortDatum>)> {
    let keycap = if definition.kind == PartKind::Switch {
        part.keycap.or(definition.keycap)
    } else {
        None
    };
    let mut path = local_envelope(part, definition, keycap).ok()?;
    let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    for q in &mut path {
        let [x, y] = *q;
        *q = [pose.at.x + x * cos - y * sin, pose.at.y + x * sin + y * cos];
    }
    let datums = crate::ports::resolve_interfaces(part, definition)
        .iter()
        .filter_map(|interface| crate::ports::datum_world(part.side.clone(), &pose, interface))
        .collect();
    Some((path, datums))
}

/// Offset one world envelope by its margin, reusing the cached offset of an
/// unmoved part or the last matching quad solution of a moved one.
fn expand_part(
    path: &mut Path,
    part_id: &str,
    margin: f64,
    reuse: Option<&mut EnvelopeReuse<'_>>,
    quad_offsets: &mut Option<QuadOffsets>,
) -> Result<Shapes, String> {
    if margin == 0.0 {
        return Ok(vec![vec![std::mem::take(path)]]);
    }
    let Some(reuse) = reuse else {
        return expand_envelope(path, margin);
    };
    if !reuse.moved.contains(part_id) {
        return reuse.expand(path, margin);
    }
    if let Ok(quad) = path.as_slice().try_into()
        && let Some(expanded) = quad_offsets
            .get_or_insert_with(QuadOffsets::new)
            .expand(quad, margin)
    {
        return Ok(expanded);
    }
    expand_envelope(path, margin)
}

/// Clips one part's expanded envelope flush at its edge-access port datums so the
/// PCB outline stops at the USB-C port, side-switch actuator or TRRS edge instead of
/// wrapping margin past it. Full board margin survives on every non-port side. An
/// explicit per-part `outline.margin` override keeps the unclipped envelope, and a
/// datum that would exclude required pads or drills, or leave them closer to the cut
/// than `edge_clearance`, is skipped (never clip behind pads). Every applied datum
/// records its port-width strip in `keepouts` so later gap cleanup cannot fill the
/// opening back in front of the port.
fn flush_port_envelope(
    part: &Part,
    definition: &PartDefinition,
    pose: &Pose2,
    honor_margin_override: bool,
    edge_clearance: f64,
    expanded: Shapes,
    keepouts: &mut Vec<Path>,
) -> Shapes {
    if honor_margin_override
        && part
            .outline
            .as_ref()
            .is_some_and(|outline| outline.margin.is_some())
    {
        return expanded;
    }
    let interfaces = crate::ports::resolve_interfaces(part, definition);
    if interfaces.is_empty() {
        return expanded;
    }
    let required = required_support_points(part, definition, pose);
    let mut clipped = expanded;
    for interface in &interfaces {
        let Some(datum) = crate::ports::datum_world(part.side.clone(), pose, interface) else {
            continue;
        };
        let clearance = if edge_clearance.is_finite() {
            edge_clearance.max(0.0)
        } else {
            0.0
        };
        if required.iter().any(|point| {
            (point[0] - datum.at.x) * datum.out.x + (point[1] - datum.at.y) * datum.out.y
                > 1e-9 - clearance
        }) {
            continue;
        }
        let Some(candidate) = crate::ports::clip_shapes_to_datum(&clipped, &datum) else {
            continue;
        };
        if required
            .iter()
            .any(|point| !shapes_contain(&candidate, *point))
        {
            continue;
        }
        clipped = candidate;
        if interface.width.is_finite() && interface.width > 0.0 {
            keepouts.push(port_keepout(&datum, interface.width));
        }
    }
    clipped
}

/// Depth (mm) of the no-fill strip in front of a flushed port: the plug and cable need
/// the whole line of sight, so any automatic fill anywhere along it would block them.
const PORT_KEEPOUT_DEPTH_MM: f64 = 200.0;

/// The CCW strip, one port width wide, from the flush datum outward.
fn port_keepout(datum: &crate::ports::PortDatum, width: f64) -> Path {
    let half = width / 2.0;
    let tangent = [-datum.out.y, datum.out.x];
    let at = [datum.at.x, datum.at.y];
    let far = [
        at[0] + datum.out.x * PORT_KEEPOUT_DEPTH_MM,
        at[1] + datum.out.y * PORT_KEEPOUT_DEPTH_MM,
    ];
    vec![
        [at[0] - tangent[0] * half, at[1] - tangent[1] * half],
        [far[0] - tangent[0] * half, far[1] - tangent[1] * half],
        [far[0] + tangent[0] * half, far[1] + tangent[1] * half],
        [at[0] + tangent[0] * half, at[1] + tangent[1] * half],
    ]
}

/// World-space points the port-flush clip must keep: pad corners, drill centers and
/// PCB hole rims, transformed at the part's evaluated pose.
fn required_support_points(
    part: &Part,
    definition: &PartDefinition,
    pose: &Pose2,
) -> Vec<[f64; 2]> {
    let world = |local: Vec2| {
        let world = crate::geometry::part_to_world(local, pose, part.side.clone());
        [world.x, world.y]
    };
    let mut points = Vec::new();
    for pad in &definition.pads {
        if ![pad.at.x, pad.at.y, pad.size.x, pad.size.y]
            .iter()
            .all(|v| v.is_finite())
        {
            continue;
        }
        let rotation = pad.rotation.unwrap_or_default();
        if !rotation.is_finite() {
            continue;
        }
        let (sin, cos) = rotation.to_radians().sin_cos();
        let (hx, hy) = (pad.size.x / 2.0, pad.size.y / 2.0);
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            points.push(world(Vec2 {
                x: pad.at.x + sx * hx * cos - sy * hy * sin,
                y: pad.at.y + sx * hx * sin + sy * hy * cos,
            }));
        }
        if pad
            .drill
            .is_some_and(|drill| drill.is_finite() && drill > 0.0)
        {
            points.push(world(pad.at));
        }
    }
    for hole in definition
        .mechanical_profile
        .iter()
        .flat_map(|profile| profile.pcb_holes.iter().flatten())
    {
        if ![hole.at.x, hole.at.y, hole.diameter]
            .iter()
            .all(|v| v.is_finite())
            || hole.diameter <= 0.0
        {
            continue;
        }
        // Sixteen rim samples bound the chord sag below 2% of the radius, so a datum
        // at any angle cannot cut a hole between samples unnoticed.
        let radius = hole.diameter / 2.0;
        for step in 0..16 {
            let (sin, cos) = (f64::from(step) * std::f64::consts::TAU / 16.0).sin_cos();
            points.push(world(Vec2 {
                x: hole.at.x + radius * cos,
                y: hole.at.y + radius * sin,
            }));
        }
    }
    points
}

fn shapes_contain(shapes: &Shapes, point: [f64; 2]) -> bool {
    shapes.iter().any(|shape| {
        shape
            .first()
            .is_some_and(|outer| path_contains(outer, point))
            && !shape.iter().skip(1).any(|hole| path_contains(hole, point))
    })
}

/// Joins the unioned part islands and records each bridge's metadata against
/// the per-part envelopes, sharing one clipper with the part union.
struct Bridging<'a> {
    doc: &'a ProjectDoc,
    feature: &'a str,
    envelopes: &'a [(&'a str, Shapes)],
    clipper: OutlineClipper,
    bridges: Vec<crate::model::OutlineBridge>,
}

impl Bridging<'_> {
    fn record(&mut self, authored: Option<&str>, width: f64, path: &Path, ends: &[Vec2]) {
        let bridge = cleanup::bridge_metadata(
            self.doc,
            self.feature,
            authored,
            width,
            path,
            ends,
            self.envelopes,
            &self.bridges,
        );
        self.bridges.push(bridge);
    }

    /// Authored paths join islands before the nearest automatic bridges are chosen.
    fn connect(
        &mut self,
        connections: &[crate::model::OutlineConnection],
        shapes: &mut Shapes,
    ) -> Result<(), String> {
        for connection in connections {
            if !connection.width.is_finite() || connection.width < 0.001 {
                return Err("Bridge width must be at least 0.001 mm".into());
            }
            let points = connection
                .points
                .iter()
                .map(|point| crate::outline_controls::point(self.doc, point))
                .collect::<Result<Vec<_>, _>>()?;
            let mut corridors: Shapes = vec![];
            for pair in points.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let distance = (b.x - a.x).hypot(b.y - a.y);
                if distance < 0.001 {
                    return Err("Bridge points must be distinct at board precision".into());
                }
                let ux = (b.x - a.x) / distance;
                let uy = (b.y - a.y) / distance;
                let h = connection.width / 2.0;
                let path = vec![
                    [a.x - ux * h - uy * h, a.y - uy * h + ux * h],
                    [b.x + ux * h - uy * h, b.y + uy * h + ux * h],
                    [b.x + ux * h + uy * h, b.y + uy * h - ux * h],
                    [a.x - ux * h + uy * h, a.y - uy * h - ux * h],
                ];
                *shapes =
                    self.clipper
                        .overlay(&*shapes, &path, OverlayRule::Union, FillRule::NonZero);
                corridors =
                    self.clipper
                        .overlay(&corridors, &path, OverlayRule::Union, FillRule::NonZero);
            }
            if let Some(path) = corridors.first().and_then(|shape| shape.first()) {
                self.record(Some(&connection.id), connection.width, path, &points);
            }
        }
        Ok(())
    }

    /// Bridge the nearest islands until one region remains. `required` refuses
    /// a web that fails to join them instead of leaving separate regions.
    fn join_islands(
        &mut self,
        shapes: &mut Shapes,
        width: f64,
        required: bool,
    ) -> Result<(), String> {
        while shapes.len() > 1 {
            let (web, ends) = bridge(shapes, width);
            let bridged =
                self.clipper
                    .overlay(&*shapes, &web, OverlayRule::Union, FillRule::NonZero);
            // Case preparation accepts separate regions when the default web
            // fails to join the islands or would introduce an invalid ring.
            if !required
                && (bridged.is_empty()
                    || bridged.len() >= shapes.len()
                    || validate_finished_shapes(&bridged).is_err())
            {
                break;
            }
            if bridged.len() >= shapes.len() {
                return Err(
                    "Unable to connect outline groups; adjust bridge width or placement".into(),
                );
            }
            self.record(None, width, &web, &ends.map(|p| Vec2 { x: p[0], y: p[1] }));
            *shapes = bridged;
        }
        Ok(())
    }

    /// Widen narrow necks to `minimum_width`, at most once per selected part.
    fn widen_necks(
        &mut self,
        shapes: &mut Shapes,
        minimum_width: f64,
        rounds: usize,
    ) -> Result<(), String> {
        for _ in 0..rounds {
            let style = OutlineStyle::new(-minimum_width / 2.0).line_join(LineJoin::Miter(0.1));
            let cores = shapes
                .outline_fixed_scale(&style, SCALE)
                .map_err(|_| "Connection measurement is outside supported coordinates")?;
            if cores.len() <= shapes.len() {
                break;
            }
            let width = minimum_width + 0.01;
            let (web, ends) = bridge(&cores, width);
            let widened =
                self.clipper
                    .overlay(&*shapes, &web, OverlayRule::Union, FillRule::NonZero);
            let after = widened
                .outline_fixed_scale(&style, SCALE)
                .map_err(|_| "Connection repair is outside supported coordinates")?;
            if after.len() >= cores.len() {
                break;
            }
            self.record(None, width, &web, &ends.map(|p| Vec2 { x: p[0], y: p[1] }));
            *shapes = widened;
        }
        Ok(())
    }
}
// Finishing must not make a cutout cross an exterior or another cutout.
fn rings_intersect(a: &Path, b: &Path) -> bool {
    for (p, q) in a.iter().zip(a.iter().cycle().skip(1)).take(a.len()) {
        for (r, s) in b.iter().zip(b.iter().cycle().skip(1)).take(b.len()) {
            let c1 = cross(sub(*q, *p), sub(*r, *p));
            let c2 = cross(sub(*q, *p), sub(*s, *p));
            let c3 = cross(sub(*s, *r), sub(*p, *r));
            let c4 = cross(sub(*s, *r), sub(*q, *r));
            if (c1 * c2 < 0.0 && c3 * c4 < 0.0)
                || on_segment(*p, *q, *r)
                || on_segment(*p, *q, *s)
                || on_segment(*r, *s, *p)
                || on_segment(*r, *s, *q)
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn finish(
    shapes: Shapes,
    settings: &OutlineSettings,
    protected: &[Path],
) -> Result<(Shapes, Option<CornerReduction>, Vec<Vec2>), String> {
    if !settings.size.is_finite() || settings.size < 0.0 {
        return Err("Corner size must be nonnegative".into());
    }
    if let Some(radii) = &settings.progressive_radii
        && (radii.is_empty() || radii.iter().any(|r| !r.is_finite() || *r < 0.0))
    {
        return Err("Progressive fillet radii must be finite nonnegative numbers".into());
    }
    let progressive_tiers = if settings.corners == CornerStyle::Progressive {
        settings.progressive_tiers_sorted()
    } else {
        vec![]
    };
    if settings.corners == CornerStyle::Sharp
        || (settings.corners == CornerStyle::Progressive && progressive_tiers.is_empty())
        || (settings.corners != CornerStyle::Progressive && settings.size == 0.0)
    {
        return Ok((shapes, None, vec![]));
    }
    let mut reduced: Option<CornerReduction> = None;
    let mut locations = vec![];
    let mut result = vec![];
    let bodies: Vec<_> = protected
        .iter()
        .filter(|body| body.len() >= 3)
        .map(|body| (path_bounds(body), body))
        .collect();
    let mut clipper = OutlineClipper::default();
    // A corner cuts a body when the material it removes overlaps that body by more
    // than the active-outline overhang tolerance.
    let mut cuts_body = |removed: &Path| {
        let bounds = path_bounds(removed);
        bodies.iter().any(|(body_bounds, body)| {
            body_bounds[0] < bounds[2]
                && body_bounds[2] > bounds[0]
                && body_bounds[1] < bounds[3]
                && body_bounds[3] > bounds[1]
                && clipper
                    .intersect(removed, body.as_slice())
                    .iter()
                    .flatten()
                    .map(|ring| path_signed_area(ring).abs())
                    .sum::<f64>()
                    > 1e-7
        })
    };
    for shape in shapes {
        let mut finished = vec![];
        for (index, path) in shape.into_iter().enumerate() {
            // Outer rings hold material inside, holes outside; with the ring's own
            // winding that tells which side of travel the material is on.
            let material_left = (index == 0) == (path_signed_area(&path) > 0.0);
            let mut out = finish_ring(
                &path,
                settings.corners,
                settings.size,
                &progressive_tiers,
                MAX_CHORD_ERROR_MM,
                MAX_ARC_SEGMENTS,
                Some((material_left, &mut cuts_body)),
                |actual, [x, y], by_body| {
                    let entry = reduced.get_or_insert(CornerReduction {
                        actual,
                        edges: false,
                        bodies: false,
                    });
                    entry.actual = entry.actual.min(actual);
                    if by_body {
                        entry.bodies = true;
                    } else {
                        entry.edges = true;
                    }
                    locations.push(Vec2 { x, y });
                },
                |_, _| {},
            );
            for p in &mut out {
                p[0] = snap(p[0]);
                p[1] = snap(p[1]);
            }
            out.dedup();
            if out.len() > 1 && out.first() == out.last() {
                out.pop();
            }
            finished.push(out);
        }
        result.push(finished);
    }
    validate_finished_shapes(&result)?;
    Ok((result, reduced, locations))
}

/// A ring's material side (`true` = left of travel) and the test for whether a
/// removed corner region cuts into a protected body.
type CornerGuard<'a> = (bool, &'a mut dyn FnMut(&Path) -> bool);

/// The smallest corner size finishing applied, and what limited it: short
/// adjacent edges, or component bodies the corner would otherwise cut into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CornerReduction {
    pub(super) actual: f64,
    pub(super) edges: bool,
    pub(super) bodies: bool,
}

/// The rounded corner at `p` for `tangent`: centre, signed sweep and the
/// chord-error-segmented arc points `finish_ring` emits, from start to end tangent.
struct CornerArc {
    center: [f64; 2],
    sweep: f64,
    points: Vec<[f64; 2]>,
}

fn corner_arc(
    p: [f64; 2],
    u: [f64; 2],
    v: [f64; 2],
    theta: f64,
    tangent: f64,
    chord_error: f64,
    max_segments: usize,
) -> CornerArc {
    let start = [p[0] + u[0] * tangent, p[1] + u[1] * tangent];
    let end = [p[0] + v[0] * tangent, p[1] + v[1] * tangent];
    let r = tangent * (theta / 2.0).tan();
    let bisector = [u[0] + v[0], u[1] + v[1]];
    let l = length(bisector);
    let center = [
        p[0] + bisector[0] / l * r / (theta / 2.0).sin(),
        p[1] + bisector[1] / l * r / (theta / 2.0).sin(),
    ];
    let a0 = (start[1] - center[1]).atan2(start[0] - center[0]);
    let a1 = (end[1] - center[1]).atan2(end[0] - center[0]);
    let mut sweep = a1 - a0;
    while sweep > std::f64::consts::PI {
        sweep -= std::f64::consts::TAU;
    }
    while sweep < -std::f64::consts::PI {
        sweep += std::f64::consts::TAU;
    }
    let step = 2.0 * (1.0 - chord_error / r).clamp(-1.0, 1.0).acos();
    let segments = ((sweep.abs() / step).ceil() as usize).clamp(1, max_segments);
    let points = (0..=segments)
        .map(|j| {
            let angle = a0 + sweep * j as f64 / segments as f64;
            [center[0] + r * angle.cos(), center[1] + r * angle.sin()]
        })
        .collect();
    CornerArc {
        center,
        sweep,
        points,
    }
}

/// Material a convex corner removes at `tangent`: the corner point, the tangent
/// points and (for rounded corners) the same segmented arc `finish_ring` emits, so
/// the tested region is exactly the material the finished ring loses.
#[allow(clippy::too_many_arguments)]
fn removed_corner_region(
    p: [f64; 2],
    u: [f64; 2],
    v: [f64; 2],
    theta: f64,
    tangent: f64,
    chamfer: bool,
    chord_error: f64,
    max_segments: usize,
) -> Path {
    if chamfer {
        let start = [p[0] + u[0] * tangent, p[1] + u[1] * tangent];
        let end = [p[0] + v[0] * tangent, p[1] + v[1] * tangent];
        return vec![p, start, end];
    }
    let mut region = vec![p];
    region.extend(corner_arc(p, u, v, theta, tangent, chord_error, max_segments).points);
    region
}

/// Rounds or chamfers every corner of `path`. With `protect`, a corner that
/// removes material (by the ring's material side) shrinks until it no longer
/// cuts into a protected body, and the shrink is reported as a reduction.
#[allow(clippy::too_many_arguments)]
fn finish_ring(
    path: &[[f64; 2]],
    corners: CornerStyle,
    size: f64,
    progressive_tiers: &[f64],
    chord_error: f64,
    max_segments: usize,
    mut protect: Option<CornerGuard<'_>>,
    mut report_reduction: impl FnMut(f64, [f64; 2], bool),
    mut emit_corner: impl FnMut([f64; 2], Option<RingSegment>),
) -> Path {
    let mut out = vec![];
    for i in 0..path.len() {
        let p = path[i];
        let a = sub(path[(i + path.len() - 1) % path.len()], p);
        let b = sub(path[(i + 1) % path.len()], p);
        let la = length(a);
        let lb = length(b);
        let u = [a[0] / la, a[1] / la];
        let v = [b[0] / lb, b[1] / lb];
        let theta = (u[0] * v[0] + u[1] * v[1]).clamp(-1.0, 1.0).acos();
        if (std::f64::consts::PI - theta).abs() < 1e-6 {
            out.push(p);
            emit_corner(p, None);
            continue;
        }
        let tan_half = (theta / 2.0).tan();
        let max_tangent = (la * 0.45).min(lb * 0.45);
        let (requested, tangent) = match corners {
            CornerStyle::Fillet => {
                let req = size / tan_half;
                (req, req.min(max_tangent))
            }
            CornerStyle::Progressive => {
                if let Some(&tier) = progressive_tiers
                    .iter()
                    .find(|&&r| r / tan_half <= max_tangent + 1e-6)
                {
                    let req = tier / tan_half;
                    (req, req.min(max_tangent))
                } else {
                    let fallback = progressive_tiers.last().copied().unwrap_or(0.0);
                    (fallback / tan_half, max_tangent)
                }
            }
            CornerStyle::Chamfer | CornerStyle::Sharp => (size, size.min(max_tangent)),
        };
        let edge_tangent = tangent;
        let mut tangent = tangent;
        if let Some((material_left, cuts)) = protect.as_mut() {
            // Travelling prev -> p -> next, a left turn bends around material on the left.
            let turn = cross([-a[0], -a[1]], b);
            let chamfer = corners == CornerStyle::Chamfer;
            if tangent > 0.0
                && (turn > 0.0) == *material_left
                && cuts(&removed_corner_region(
                    p,
                    u,
                    v,
                    theta,
                    tangent,
                    chamfer,
                    chord_error,
                    max_segments,
                ))
            {
                let (mut lo, mut hi) = (0.0, tangent);
                for _ in 0..16 {
                    let mid = (lo + hi) / 2.0;
                    if cuts(&removed_corner_region(
                        p,
                        u,
                        v,
                        theta,
                        mid,
                        chamfer,
                        chord_error,
                        max_segments,
                    )) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                // Leave room for the 0.001 mm grid snap of the finished ring.
                tangent = (lo - 0.01).max(0.0);
            }
        }
        if tangent + 0.001 < requested {
            let actual = if matches!(corners, CornerStyle::Fillet | CornerStyle::Progressive) {
                tangent * tan_half
            } else {
                tangent
            };
            report_reduction(actual, p, tangent < edge_tangent);
        }
        let start = [p[0] + u[0] * tangent, p[1] + u[1] * tangent];
        let end = [p[0] + v[0] * tangent, p[1] + v[1] * tangent];
        if corners == CornerStyle::Chamfer {
            out.extend([start, end]);
            continue;
        }
        let r = tangent * tan_half;
        if r <= 1e-6 {
            out.push(p);
            emit_corner(p, None);
            continue;
        }
        let CornerArc {
            center,
            sweep,
            points,
        } = corner_arc(p, u, v, theta, tangent, chord_error, max_segments);
        emit_corner(
            start,
            (start != end && points.len() > 2).then_some(RingSegment::Arc {
                end: Vec2 {
                    x: end[0],
                    y: end[1],
                },
                center: Vec2 {
                    x: center[0],
                    y: center[1],
                },
                ccw: sweep > 0.0,
            }),
        );
        out.extend(points);
    }
    out
}

pub(crate) fn fillet_case_ring(
    path: &[[f64; 2]],
    radius: f64,
    exact: Option<&mut ExactRing>,
) -> Path {
    const CASE_CHORD_ERROR_MM: f64 = 0.005;
    let mut exact = exact;
    let mut previous_end = None;
    let mut rounded = finish_ring(
        path,
        CornerStyle::Fillet,
        radius,
        &[],
        CASE_CHORD_ERROR_MM,
        usize::MAX,
        None,
        |_, _, _| {},
        |[x, y], arc| {
            if let Some(ring) = exact.as_deref_mut() {
                let start = Vec2 { x, y };
                match previous_end {
                    None => ring.start = start,
                    Some(end) if end != start => {
                        ring.segments.push(RingSegment::Line { end: start })
                    }
                    _ => {}
                }
                previous_end = Some(if let Some(arc @ RingSegment::Arc { end, .. }) = arc {
                    ring.segments.push(arc);
                    end
                } else {
                    start
                });
            }
        },
    );
    if let Some(ring) = exact
        && previous_end.is_some_and(|end| end != ring.start)
    {
        ring.segments.push(RingSegment::Line { end: ring.start });
    }
    rounded.dedup();
    if rounded.len() > 1 && rounded.first() == rounded.last() {
        rounded.pop();
    }
    rounded
}

fn validate_finished_shapes(shapes: &Shapes) -> Result<(), String> {
    if shapes.iter().flatten().any(|path| !simple(path)) {
        return Err("Corner finishing creates invalid geometry; reduce its size".into());
    }
    for shape in shapes {
        if shape
            .iter()
            .skip(1)
            .any(|hole| !path_contains(&shape[0], hole[0]))
        {
            return Err(
                "Corner finishing moves a cutout outside its outline; reduce its size".into(),
            );
        }
    }
    let rings: Vec<_> = shapes.iter().flatten().collect();
    let ring_bounds: Vec<[f64; 4]> = rings.iter().map(|ring| path_bounds(ring)).collect();
    for (i, a) in rings.iter().enumerate() {
        let ba = ring_bounds[i];
        if rings.iter().enumerate().skip(i + 1).any(|(j, b)| {
            let bb = ring_bounds[j];
            !(ba[2] + 1e-8 < bb[0]
                || bb[2] + 1e-8 < ba[0]
                || ba[3] + 1e-8 < bb[1]
                || bb[3] + 1e-8 < ba[1])
                && rings_intersect(a, b)
        }) {
            return Err("Corner finishing intersects another contour; reduce its size".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod validation_tests {
    use super::*;
    use crate::geometry2d::MAX_PERSISTED_OUTLINE_POINTS;
    use crate::model::{
        Board, ColumnLayout, Matrix, Part, PartDefinition, PartOutline, Side, Vec2,
    };

    #[test]
    fn fallback_encloses_bare_matrix_mcu_and_splayed_islands() {
        let switch_id = "generator:ceoloide/switch_mx";
        let mcu_id = "generator:ceoloide/mcu_nice_nano";
        let definitions: Vec<_> = crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .filter(|definition| [switch_id, mcu_id].contains(&definition.id.as_str()))
            .collect();
        for (rows, columns, with_mcu, split) in [
            (3, 3, false, false),
            (2, 2, true, false),
            (2, 2, false, true),
        ] {
            let mut doc = ProjectDoc::empty("case", "Case");
            doc.definitions.clone_from(&definitions);
            doc.boards.push(
                serde_json::from_value(serde_json::json!({
                    "id": "main", "name": "Main", "outlineIds": [], "partIds": [],
                    "netIds": [], "thickness": 1.6
                }))
                .unwrap(),
            );
            assert!(fallback_case_contours(&doc, "main").unwrap().is_empty());
            let mut matrix: Matrix = serde_json::from_value(serde_json::json!({
                "id": "mx", "rows": rows, "columns": columns, "boardId": "main",
                "pitch": {"x": 19.05, "y": 19.05}, "origin": {"x": 0.0, "y": 0.0},
                "definitionId": switch_id, "partIds": []
            }))
            .unwrap();
            if split {
                matrix.column_layout = vec![
                    ColumnLayout::default(),
                    ColumnLayout {
                        splay: 18.0,
                        stagger: 3.0,
                        ..Default::default()
                    },
                ];
            }
            crate::matrix::set_matrix(&mut doc, &matrix).unwrap();
            if split {
                matrix.id = "splayed-right".into();
                matrix.origin = Vec2 { x: 120.0, y: 32.0 };
                matrix.rotation = Some(-21.0);
                crate::matrix::set_matrix(&mut doc, &matrix).unwrap();
            }
            if with_mcu {
                let part: Part = serde_json::from_value(serde_json::json!({
                    "id": "mcu", "definitionId": mcu_id, "reference": "U1", "side": "front",
                    "pose": {"at": {"x": 43.0, "y": 8.0}, "rotation": 15.0}
                }))
                .unwrap();
                doc.boards[0].part_ids.push(part.id.clone());
                doc.parts.push(part);
            }
            let mut other: Board = doc.boards[0].clone();
            other.id = "other".into();
            let excluded = Part {
                id: "other-part".into(),
                side: Side::Front,
                pose: Pose2 {
                    at: Vec2 {
                        x: -200.0,
                        y: -200.0,
                    },
                    rotation: 0.0,
                },
                ..doc.parts[0].clone()
            };
            other.part_ids = vec![excluded.id.clone()];
            doc.parts.push(excluded);
            doc.boards.push(other);

            let contours = fallback_case_contours(&doc, "main").unwrap();
            assert!(doc.outline.is_empty());
            assert!(doc.boards[0].outline_ids.is_empty());
            assert!(!contours.is_empty());
            for contour in &contours {
                assert!(simple(&crate::geometry2d::polygon_path(&contour.points)));
            }
            let covered = |at| {
                contours.iter().any(|contour| {
                    !contour.hole && boardstudio_contracts::polygon_contains(&contour.points, at)
                })
            };
            assert!(!covered(doc.parts.last().unwrap().pose.at));
            for part in &doc.parts[..doc.parts.len() - 1] {
                let pose = crate::matrix::layout::evaluated_part_pose(&doc, part);
                assert!(covered(pose.at), "missing envelope for {}", part.id);
            }
            if !with_mcu && !split {
                assert_eq!(contours.iter().filter(|contour| !contour.hole).count(), 1);
                assert!(contours[0].points.len() > 4, "expected rounded corners");
            }
        }
    }

    #[test]
    fn quad_offset_matches_world_offset_bits_with_distinct_adapters() {
        let mut offsets = QuadOffsets::new();
        let local = [[-9.0, -7.0], [9.0, -7.0], [9.0, 7.0], [-9.0, 7.0]];
        let mut matched = 0;
        for (rotation, margin) in [(0.0_f64, 4.0), (0.0, 3.9995), (27.185, 1.5065)] {
            let (sin, cos) = rotation.to_radians().sin_cos();
            for (x, y) in [
                (0.0, -0.0),
                (128.0, 16.0),
                (-384.0, 17.1255),
                (-0.0005, 2.0005),
                (65536.25, -98214.75),
                (1e15, -1e15),
            ] {
                let path = local
                    .map(|[dx, dy]| [snap(x + dx * cos - dy * sin), snap(y + dx * sin + dy * cos)]);
                let before = offsets.previous.as_ref().map(|(key, _)| *key);
                let actual = offsets.expand(&path, margin).unwrap();
                matched += usize::from(before == offsets.previous.as_ref().map(|(key, _)| *key));
                let expected = expand_envelope(&path.to_vec(), margin).unwrap();
                assert_eq!(
                    serde_json::to_vec(&actual).unwrap(),
                    serde_json::to_vec(&expected).unwrap(),
                    "{path:?}, margin {margin}",
                );
            }
        }
        assert!(
            matched > 0,
            "distinct world paths must share integer operands"
        );
        assert!(offsets.expand(&local, 1e12).is_none());
        assert!(expand_envelope(&local.to_vec(), 1e12).is_err());
    }

    #[test]
    fn sweep_and_persisted_simplicity_contracts_and_point_budget() {
        let cases: &[(&str, &[[f64; 2]], bool)] = &[
            (
                "crossing",
                &[[0.0, 0.0], [2.0, 2.0], [0.0, 2.0], [2.0, 0.0]],
                false,
            ),
            (
                "non-adjacent contact",
                &[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [1.0, 0.0], [0.0, 2.0]],
                false,
            ),
            (
                "adjacent continuing edges",
                &[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]],
                true,
            ),
            (
                "adjacent overlapping edges",
                &[[0.0, 0.0], [2.0, 0.0], [1.0, 0.0], [1.0, 2.0], [0.0, 2.0]],
                false,
            ),
            (
                "grid zero-length edge",
                &[[0.0, 0.0], [0.0004, 0.0], [1.0, 1.0], [0.0, 1.0]],
                false,
            ),
            (
                "grid non-adjacent contact",
                &[
                    [0.0, 0.0],
                    [2.0, 0.0],
                    [2.0, 2.0],
                    [1.0004, 0.0],
                    [0.0, 2.0],
                ],
                false,
            ),
        ];
        for (label, ring, expected) in cases {
            assert_eq!(simple(&ring.to_vec()), *expected, "{label}");
        }
        assert!(persisted_simple(&vec![[0.0, 0.0]; MAX_PERSISTED_OUTLINE_POINTS + 1]).is_err());
    }

    fn catalogue_definition(id: &str) -> PartDefinition {
        crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|definition| definition.id == id)
            .unwrap()
    }

    fn port_test_part(definition_id: &str, side: Side) -> Part {
        serde_json::from_value(serde_json::json!({
            "id": "port-part", "definitionId": definition_id, "reference": "J1",
            "side": if side == Side::Back { "back" } else { "front" },
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}
        }))
        .unwrap()
    }

    /// World envelope expanded by `margin`, mirroring the `union_part_envelopes` pipeline.
    fn expanded_world_envelope(part: &Part, definition: &PartDefinition, margin: f64) -> Shapes {
        let mut path = local_envelope(part, definition, None).unwrap();
        let pose = part.pose;
        let (sin, cos) = pose.rotation.to_radians().sin_cos();
        for q in &mut path {
            let [x, y] = *q;
            *q = [
                snap(pose.at.x + x * cos - y * sin),
                snap(pose.at.y + x * sin + y * cos),
            ];
        }
        if path_signed_area(&path) < 0.0 {
            path.reverse();
        }
        expand_envelope(&path, margin).unwrap()
    }

    fn datum_extent(shapes: &Shapes, datum: &crate::ports::PortDatum) -> f64 {
        shapes
            .iter()
            .flatten()
            .flatten()
            .map(|p| (p[0] - datum.at.x) * datum.out.x + (p[1] - datum.at.y) * datum.out.y)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    fn shapes_bounds(shapes: &Shapes) -> [f64; 4] {
        shapes.iter().flatten().flatten().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |[x0, y0, x1, y1], p| [x0.min(p[0]), y0.min(p[1]), x1.max(p[0]), y1.max(p[1])],
        )
    }

    #[test]
    fn port_flush_envelopes_stop_at_the_port_face_for_edge_access_footprints() {
        for source in [
            "generator:ceoloide/mcu_nice_nano",
            "generator:ceoloide/power_switch_smd_side",
            "generator:ceoloide/reset_switch_smd_side",
            "generator:ceoloide/trrs_pj320a",
        ] {
            let mut definition = catalogue_definition(source);
            // Saved definitions predate port metadata; clear the declared copy so the
            // registry fallback supplies the interfaces under test.
            definition.port_interfaces.clear();
            let part = port_test_part(source, Side::Front);
            let interfaces = crate::ports::resolve_interfaces(&part, &definition);
            assert_eq!(interfaces.len(), 1, "{source}: expected one registry port");
            let datum =
                crate::ports::datum_world(part.side.clone(), &part.pose, &interfaces[0]).unwrap();
            let expanded = expanded_world_envelope(&part, &definition, 3.0);
            assert!(
                datum_extent(&expanded, &datum) > 1.0,
                "{source}: the 3 mm margin must carry the envelope past the datum"
            );
            let flushed = flush_port_envelope(
                &part,
                &definition,
                &part.pose,
                true,
                0.0,
                expanded.clone(),
                &mut vec![],
            );
            let flush = datum_extent(&flushed, &datum);
            assert!(
                flush.abs() < 0.001,
                "{source}: envelope must stop flush at the datum, extent {flush}"
            );
            // Every non-port side keeps its full margin: only the port-facing bound moves.
            let before = shapes_bounds(&expanded);
            let after = shapes_bounds(&flushed);
            for (outward, bounds) in [
                (datum.out.x, [0usize, 2usize]),
                (datum.out.y, [1usize, 3usize]),
            ] {
                let [lo, hi] = bounds;
                if outward > 0.5 {
                    assert!(
                        (after[lo] - before[lo]).abs() < 0.001 && after[hi] < before[hi],
                        "{source}: only the port-facing bound may move ({before:?} -> {after:?})"
                    );
                } else if outward < -0.5 {
                    assert!(
                        (after[hi] - before[hi]).abs() < 0.001 && after[lo] > before[lo],
                        "{source}: only the port-facing bound may move ({before:?} -> {after:?})"
                    );
                } else {
                    assert!(
                        (after[lo] - before[lo]).abs() < 0.001
                            && (after[hi] - before[hi]).abs() < 0.001,
                        "{source}: non-port bounds must keep full margin ({before:?} -> {after:?})"
                    );
                }
            }
            for point in required_support_points(&part, &definition, &part.pose) {
                assert!(
                    shapes_contain(&flushed, point),
                    "{source}: required support must stay enclosed"
                );
            }
        }
    }

    #[test]
    fn port_flush_mirrors_datum_on_back_side_parts() {
        let source = "generator:ceoloide/power_switch_smd_side";
        let definition = catalogue_definition(source);
        let part = port_test_part(source, Side::Back);
        let interfaces = crate::ports::resolve_interfaces(&part, &definition);
        let datum =
            crate::ports::datum_world(part.side.clone(), &part.pose, &interfaces[0]).unwrap();
        // The local +X exit mirrors to world -X on the back side.
        assert!((datum.out.x + 1.0).abs() < 1e-9 && datum.out.y.abs() < 1e-9);
        assert!((datum.at.x + 2.845).abs() < 1e-9);
        let expanded = expanded_world_envelope(&part, &definition, 3.0);
        let flushed = flush_port_envelope(
            &part,
            &definition,
            &part.pose,
            true,
            0.0,
            expanded,
            &mut vec![],
        );
        assert!(datum_extent(&flushed, &datum).abs() < 0.001);
        for point in required_support_points(&part, &definition, &part.pose) {
            assert!(shapes_contain(&flushed, point));
        }
    }

    #[test]
    fn explicit_part_margin_override_skips_port_flush() {
        let source = "generator:ceoloide/mcu_nice_nano";
        let definition = catalogue_definition(source);
        let mut part = port_test_part(source, Side::Front);
        let expanded = expanded_world_envelope(&part, &definition, 3.0);
        part.outline = Some(PartOutline {
            excluded: false,
            margin: Some(5.0),
            allow_body_overhang: false,
        });
        let kept = flush_port_envelope(
            &part,
            &definition,
            &part.pose,
            true,
            0.0,
            expanded.clone(),
            &mut vec![],
        );
        assert_eq!(
            kept, expanded,
            "an explicit margin keeps the unclipped envelope"
        );
        let reclipped = flush_port_envelope(
            &part,
            &definition,
            &part.pose,
            false,
            0.0,
            expanded,
            &mut vec![],
        );
        let interfaces = crate::ports::resolve_interfaces(&part, &definition);
        let datum =
            crate::ports::datum_world(part.side.clone(), &part.pose, &interfaces[0]).unwrap();
        assert!(datum_extent(&reclipped, &datum).abs() < 0.001);
    }

    #[test]
    fn port_flush_skips_datums_behind_required_pads() {
        let source = "generator:ceoloide/mcu_nice_nano";
        let mut definition = catalogue_definition(source);
        definition.pads.push(boardstudio_contracts::Pad {
            id: "beyond".into(),
            number: "".into(),
            at: Vec2 { x: 0.0, y: 30.0 },
            size: Vec2 { x: 2.0, y: 2.0 },
            shape: boardstudio_contracts::PadShape::Rect,
            drill: None,
            plated: None,
            side: None,
            rotation: None,
            net_id: None,
        });
        let part = port_test_part(source, Side::Front);
        let expanded = expanded_world_envelope(&part, &definition, 3.0);
        let flushed = flush_port_envelope(
            &part,
            &definition,
            &part.pose,
            true,
            0.0,
            expanded.clone(),
            &mut vec![],
        );
        assert_eq!(
            flushed, expanded,
            "the clip must never run behind required pads"
        );
    }

    #[test]
    fn trrs_registry_shift_applies_to_reversible_placements() {
        let source = "generator:ceoloide/trrs_pj320a";
        let definition = catalogue_definition(source);
        let plain = port_test_part(source, Side::Front);
        let plain_interfaces = crate::ports::resolve_interfaces(&plain, &definition);
        assert_eq!(plain_interfaces.len(), 1);
        let mut staggered = port_test_part(source, Side::Front);
        staggered.generator_parameters = Some(std::collections::BTreeMap::from([(
            "reversible".to_owned(),
            serde_json::json!(true),
        )]));
        let shifted = crate::ports::resolve_interfaces(&staggered, &definition);
        assert_eq!(shifted.len(), 1);
        assert!((shifted[0].at.x - 1.15).abs() < 1e-9);
        staggered.generator_parameters = Some(std::collections::BTreeMap::from([
            ("reversible".to_owned(), serde_json::json!(true)),
            ("symmetric".to_owned(), serde_json::json!(true)),
        ]));
        let symmetric = crate::ports::resolve_interfaces(&staggered, &definition);
        assert_eq!(symmetric.len(), 1);
        assert!((symmetric[0].at.x - plain_interfaces[0].at.x).abs() < 1e-9);
    }

    /// A body whose outer corner sits `inset` inside the ideal fillet arc of the
    /// 40 mm square's origin corner, at the midpoint of the first emitted chord.
    fn body_inside_fillet(radius: f64, inset: f64) -> Path {
        let center = [radius, radius];
        // The arc runs from 180° to 270°; a 2 mm fillet at 0.05 mm chord error
        // emits 4 chords, so the first chord's midpoint is at 191.25°.
        let angle = (180.0f64 + 11.25).to_radians();
        let d = [angle.cos(), angle.sin()];
        let q = [
            center[0] + (radius - inset) * d[0],
            center[1] + (radius - inset) * d[1],
        ];
        let inward = [-d[0], -d[1]];
        let rotate = |v: [f64; 2], a: f64| {
            let (sin, cos) = a.sin_cos();
            [v[0] * cos - v[1] * sin, v[0] * sin + v[1] * cos]
        };
        let side = 0.5;
        let a = rotate(inward, std::f64::consts::FRAC_PI_4);
        let b = rotate(inward, -std::f64::consts::FRAC_PI_4);
        vec![
            q,
            [q[0] + a[0] * side, q[1] + a[1] * side],
            [
                q[0] + inward[0] * side * std::f64::consts::SQRT_2,
                q[1] + inward[1] * side * std::f64::consts::SQRT_2,
            ],
            [q[0] + b[0] * side, q[1] + b[1] * side],
        ]
    }

    #[test]
    fn protected_corner_never_cuts_a_body_with_the_emitted_chords() {
        // The emitted 4-chord arc sags 0.038 mm inside the true arc; a body
        // 0.02 mm inside it is clear of a finely sampled arc but not of the
        // chords finishing actually emits.
        let square: Path = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]];
        let body = body_inside_fillet(2.0, 0.02);
        let settings = OutlineSettings {
            corners: CornerStyle::Fillet,
            size: 2.0,
            ..Default::default()
        };
        let (finished, reduced, _) =
            finish(vec![vec![square]], &settings, std::slice::from_ref(&body)).unwrap();
        let mut clipper = OutlineClipper::default();
        let uncovered: f64 = clipper
            .difference(body.as_slice(), &finished)
            .iter()
            .flatten()
            .map(|ring| path_signed_area(ring).abs())
            .sum();
        assert!(uncovered < 1e-6, "body cut by {uncovered} mm²");
        let reduction = reduced.expect("the corner must shrink to clear the body");
        assert!(reduction.bodies && !reduction.edges, "{reduction:?}");
    }

    #[test]
    fn corner_protection_matches_the_validator_blocking_rule() {
        let authored: PartDefinition = serde_json::from_value(serde_json::json!({
            "id": "authored", "name": "Authored", "kind": "custom",
            "courtyard": [{"x": -1, "y": -1}, {"x": 1, "y": -1}, {"x": 1, "y": 1}, {"x": -1, "y": 1}],
            "pads": []
        }))
        .unwrap();
        let derived: PartDefinition = serde_json::from_value(serde_json::json!({
            "id": "derived", "name": "Derived", "kind": "custom", "courtyard": [],
            "pads": [{"id": "p0", "number": "1", "at": {"x": 0, "y": 0},
                      "size": {"x": 1, "y": 1}, "shape": "rect"}]
        }))
        .unwrap();
        let part = |definition: &str, allow: bool| -> Part {
            let mut part: Part = serde_json::from_value(serde_json::json!({
                "id": "p", "definitionId": definition, "reference": "P1",
                "pose": {"at": {"x": 0, "y": 0}, "rotation": 0}, "side": "front"
            }))
            .unwrap();
            if allow {
                part.outline = Some(PartOutline {
                    allow_body_overhang: true,
                    ..Default::default()
                });
            }
            part
        };
        let pose = Pose2 {
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        };
        assert!(world_body(&part("authored", false), &authored, &pose).is_some());
        assert!(
            world_body(&part("authored", true), &authored, &pose).is_none(),
            "allowed body overhang never blocks, so it is not protected"
        );
        assert_ne!(
            derived.effective_courtyard(None).source,
            CourtyardSource::Authored
        );
        assert!(
            world_body(&part("derived", false), &derived, &pose).is_none(),
            "only authored courtyards block validation"
        );
    }
}
