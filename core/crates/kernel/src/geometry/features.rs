use super::automatic::{self, FeatureShape};
use crate::geometry2d::{
    FloatPath as Path, check_persisted_path_size, persisted_simple, quantize_point as point,
    rounded_rect_path as rect, simple,
};
use crate::model::{
    OutlineConnection, OutlineControlPoint, OutlineFeature, OutlineSettings, Part, Pose2,
    ProjectDoc, Vec2,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type FeatureGeometry = Result<FeatureShape, String>;

pub(super) fn feature_geometry(doc: &ProjectDoc, feature: &OutlineFeature) -> FeatureGeometry {
    feature_geometry_with_reuse(doc, feature, None)
}

pub(super) fn feature_geometry_with_reuse(
    doc: &ProjectDoc,
    feature: &OutlineFeature,
    reuse: Option<&mut automatic::EnvelopeReuse<'_>>,
) -> FeatureGeometry {
    if let OutlineFeature::Polygon { points, .. } = feature {
        check_persisted_path_size(points.len())?;
    }
    crate::outline_controls::validate(doc, feature)?;
    let mut path = match feature {
        OutlineFeature::Polygon { points, .. } => points.iter().copied().map(point).collect(),
        OutlineFeature::Rect {
            center,
            size,
            radius,
            ..
        } => rect_path(*center, *size, *radius)?,
        OutlineFeature::PartEnvelope {
            part_ids,
            connections,
            margin,
            settings,
            ..
        } => {
            return part_envelope_geometry(
                doc,
                feature.id(),
                part_ids,
                connections,
                *margin,
                settings,
                reuse,
            );
        }
    };
    if let OutlineFeature::Rect {
        center,
        rotation: Some(rotation),
        ..
    } = feature
    {
        path = rotate_rect_path(path, *center, *rotation)?;
    }
    let anchor = match feature {
        OutlineFeature::Polygon { anchor_part_id, .. }
        | OutlineFeature::Rect { anchor_part_id, .. } => anchor_part_id.as_ref(),
        _ => None,
    };
    if let Some(id) = anchor {
        path = anchor_path_to_world(doc, path, id)?;
    }
    let is_simple = if matches!(feature, OutlineFeature::Polygon { .. }) {
        persisted_simple(&path)?
    } else {
        simple(&path)
    };
    if !is_simple {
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
        protected: vec![],
    })
}

fn rect_path(center: Vec2, size: Vec2, radius: f64) -> Result<Path, String> {
    if !size.x.is_finite()
        || !size.y.is_finite()
        || size.x <= 0.0
        || size.y <= 0.0
        || !radius.is_finite()
        || radius < 0.0
    {
        return Err("Rectangle dimensions must be positive and radius nonnegative".into());
    }
    Ok(rect(center, size, radius))
}

fn rotate_rect_path(path: Path, center: Vec2, rotation: f64) -> Result<Path, String> {
    if !rotation.is_finite() {
        return Err("Rectangle rotation must be finite".into());
    }
    let (sin, cos) = rotation.to_radians().sin_cos();
    Ok(path
        .into_iter()
        .map(|p| {
            let x = p[0] - center.x;
            let y = p[1] - center.y;
            point(Vec2 {
                x: center.x + x * cos - y * sin,
                y: center.y + x * sin + y * cos,
            })
        })
        .collect())
}

fn anchor_path_to_world(
    doc: &ProjectDoc,
    path: Path,
    anchor_part_id: &str,
) -> Result<Path, String> {
    let part = doc
        .parts
        .iter()
        .find(|part| part.id == anchor_part_id)
        .ok_or("Outline attachment is missing")?;
    // Ticket 12: anchored paths compose at the evaluated board pose.
    let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
    Ok(path
        .into_iter()
        .map(|p| {
            point(crate::outline_controls::world(
                Vec2 { x: p[0], y: p[1] },
                &pose,
                part.side.clone(),
            ))
        })
        .collect())
}

fn part_envelope_geometry(
    doc: &ProjectDoc,
    feature_id: &str,
    part_ids: &[String],
    connections: &[OutlineConnection],
    margin: f64,
    settings: &OutlineSettings,
    reuse: Option<&mut automatic::EnvelopeReuse<'_>>,
) -> FeatureGeometry {
    let axes = collect_split_axes(doc, part_ids, connections)?;
    if axes.is_empty() {
        return automatic::envelope(
            doc,
            Some(feature_id),
            part_ids,
            margin,
            settings,
            connections,
            reuse,
        );
    }
    split_envelope_across_axes(
        doc,
        feature_id,
        part_ids,
        connections,
        margin,
        settings,
        &axes,
    )
}

#[derive(Clone, Copy, PartialEq)]
enum SplitAxis {
    /// Legacy layout mirror link: the vertical line `x = axis_x`.
    Vertical(f64),
    /// Same-board mirror pair: the pair's mirror line, including rotated mappings.
    Mirror { mapping: Pose2 },
}

/// Signed distance from a world point to a split axis; the sign selects the half.
fn axis_coordinate(axis: &SplitAxis, point: Vec2) -> f64 {
    match axis {
        SplitAxis::Vertical(x) => point.x - x,
        SplitAxis::Mirror { mapping } => {
            crate::outline_versions::axis_signed_distance(*mapping, point)
        }
    }
}

fn collect_split_axes(
    doc: &ProjectDoc,
    part_ids: &[String],
    connections: &[OutlineConnection],
) -> Result<Vec<SplitAxis>, String> {
    let mut axes: Vec<SplitAxis> = doc
        .layouts
        .iter()
        .filter_map(|layout| {
            let link = layout.mirror_link.as_ref()?;
            let board = doc.boards.iter().find(|board| board.id == layout.board_id);
            if board.is_some_and(|board| !part_ids.iter().any(|id| board.part_ids.contains(id))) {
                return None;
            }
            Some(SplitAxis::Vertical(link.axis_x))
        })
        .chain(doc.mirrored_pairs.iter().filter_map(|pair| {
            let boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(layout_id) =
                &pair.destination
            else {
                return None;
            };
            let layout = doc.layouts.iter().find(|layout| &layout.id == layout_id)?;
            let board = doc.boards.iter().find(|board| board.id == layout.board_id);
            if board.is_some_and(|board| !part_ids.iter().any(|id| board.part_ids.contains(id))) {
                return None;
            }
            Some(SplitAxis::Mirror {
                mapping: pair.mapping,
            })
        }))
        .collect();
    axes.sort_by(|a, b| match (a, b) {
        (SplitAxis::Vertical(x), SplitAxis::Vertical(y)) => x.total_cmp(y),
        (SplitAxis::Vertical(_), SplitAxis::Mirror { .. }) => std::cmp::Ordering::Less,
        (SplitAxis::Mirror { .. }, SplitAxis::Vertical(_)) => std::cmp::Ordering::Greater,
        (SplitAxis::Mirror { mapping: a }, SplitAxis::Mirror { mapping: b }) => {
            a.at.x
                .total_cmp(&b.at.x)
                .then_with(|| a.at.y.total_cmp(&b.at.y))
                .then_with(|| a.rotation.total_cmp(&b.rotation))
        }
    });
    axes.dedup();
    // An authored bridge across an axis opts this feature into one connected
    // envelope there. Automatic bridges still respect every other split.
    for connection in connections {
        let mut points = vec![];
        for control in &connection.points {
            points.push(crate::outline_controls::point(doc, control)?);
        }
        for axis in axes.clone() {
            let mut minimum = f64::INFINITY;
            let mut maximum = f64::NEG_INFINITY;
            for pt in &points {
                let coordinate = axis_coordinate(&axis, *pt);
                minimum = minimum.min(coordinate);
                maximum = maximum.max(coordinate);
            }
            if minimum < 0.0 && 0.0 < maximum {
                axes.retain(|other| other != &axis);
            }
        }
    }
    Ok(axes)
}

/// Side of one part relative to a split axis. Legacy vertical splits keep grouping by
/// the owning matrix root; mirror-line splits use the part's evaluated board pose.
fn part_side(doc: &ProjectDoc, part: &Part, axis: &SplitAxis) -> Result<bool, String> {
    match axis {
        SplitAxis::Vertical(x) => Ok(split_x(doc, part)? < *x),
        SplitAxis::Mirror { mapping } => {
            let at = crate::matrix::layout::evaluated_part_pose(doc, part).at;
            Ok(crate::outline_versions::axis_signed_distance(*mapping, at) < 0.0)
        }
    }
}

fn split_envelope_across_axes(
    doc: &ProjectDoc,
    feature_id: &str,
    part_ids: &[String],
    connections: &[OutlineConnection],
    margin: f64,
    settings: &OutlineSettings,
    axes: &[SplitAxis],
) -> FeatureGeometry {
    if let Some(mirrored) = pure_mirror_envelope(
        doc,
        feature_id,
        part_ids,
        connections,
        margin,
        settings,
        axes,
    ) {
        return mirrored;
    }
    // Build each physical half independently so automatic bridges never cross a split.
    let mut groups: BTreeMap<Vec<bool>, Vec<String>> = BTreeMap::new();
    for id in part_ids {
        let Some(part) = doc.parts.iter().find(|part| &part.id == id) else {
            continue;
        };
        let mut key = Vec::with_capacity(axes.len());
        for axis in axes {
            key.push(part_side(doc, part, axis)?);
        }
        groups.entry(key).or_default().push(id.clone());
    }
    let mut grouped_connections: BTreeMap<Vec<bool>, Vec<OutlineConnection>> = BTreeMap::new();
    for connection in connections {
        let mut group = None;
        for control in &connection.points {
            let pt = crate::outline_controls::point(doc, control)?;
            let key: Vec<_> = axes
                .iter()
                .map(|axis| axis_coordinate(axis, pt) < 0.0)
                .collect();
            if axes
                .iter()
                .any(|axis| axis_coordinate(axis, pt).abs() <= connection.width / 2.0)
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
    let mut shapes = vec![];
    let mut warnings = vec![];
    let mut bridges = vec![];
    let mut gaps = vec![];
    let mut protected = vec![];
    for (group, ids) in &groups {
        let connections = grouped_connections
            .get(group)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let half = automatic::envelope(
            doc,
            Some(feature_id),
            ids,
            margin,
            settings,
            connections,
            None,
        )?;
        shapes.extend(half.shapes);
        warnings.extend(half.notices);
        bridges.extend(half.bridges);
        gaps.extend(half.gaps);
        protected.extend(half.protected);
    }
    Ok(FeatureShape {
        shapes,
        notices: warnings,
        bridges,
        gaps,
        protected,
    })
}

type MirrorPair<'a> = &'a boardstudio_model::mirrored_half::MirroredPair;

/// A same-board mirrored pair whose feature can be solved once on its source half.
struct PureMirrorPlan<'a> {
    pair: MirrorPair<'a>,
    source_ids: Vec<String>,
    source_connections: Vec<OutlineConnection>,
    source_settings: OutlineSettings,
}

/// Maximum world drift (mm) between a reflected source footprint or port anchor and its
/// mirrored destination before the pair stops counting as a pure reflection.
const MIRROR_MATCH_MM: f64 = 0.002;

/// Whether `destination` is the exact geometric reflection of `source`: the same
/// definition and outline options, with the reflected envelope source and port datums
/// landing on the destination's own. Mirrored parts keep their (unmirrored) definition
/// and a reflected heading, so asymmetric courtyards or side-exiting ports fail this
/// and the feature solves each half from its actual parts instead.
fn reflects_exactly(
    doc: &ProjectDoc,
    pair: MirrorPair<'_>,
    source: &Part,
    destination: &Part,
) -> bool {
    use boardstudio_model::mechanical::pair as map;
    if source.definition_id != destination.definition_id || source.outline != destination.outline {
        return false;
    }
    let Some(definition) = doc
        .definitions
        .iter()
        .find(|definition| definition.id == source.definition_id)
    else {
        return false;
    };
    let (Some((source_path, source_datums)), Some((target_path, target_datums))) = (
        automatic::part_world_footprint(doc, source, definition),
        automatic::part_world_footprint(doc, destination, definition),
    ) else {
        return false;
    };
    let near = |a: Vec2, b: Vec2, tolerance: f64| (a.x - b.x).hypot(a.y - b.y) <= tolerance;
    source_path.len() == target_path.len()
        && source_path.iter().all(|p| {
            let reflected = map::forward(pair.mapping, Vec2 { x: p[0], y: p[1] });
            target_path
                .iter()
                .any(|q| near(reflected, Vec2 { x: q[0], y: q[1] }, MIRROR_MATCH_MM))
        })
        && source_datums.len() == target_datums.len()
        && source_datums.iter().all(|datum| {
            let at = map::forward(pair.mapping, datum.at);
            let out = map::forward_vector(pair.mapping, datum.out);
            target_datums
                .iter()
                .any(|other| near(at, other.at, MIRROR_MATCH_MM) && near(out, other.out, 1e-6))
        })
}

/// Plans a pure same-board mirror solve, or `None` (fall back to independent per-half
/// solves) unless the feature splits across exactly one fully linked pair, every
/// included part belongs to one of its two layouts, and each included destination part
/// is the exact reflection of an included source part.
fn pure_mirror_plan<'a>(
    doc: &'a ProjectDoc,
    part_ids: &[String],
    connections: &[OutlineConnection],
    settings: &OutlineSettings,
    axes: &[SplitAxis],
) -> Option<PureMirrorPlan<'a>> {
    use boardstudio_model::mechanical::pair;
    use boardstudio_model::mirrored_half::{MirrorDestination, mirrored_part_id, owns_part};

    let [SplitAxis::Mirror { mapping }] = axes else {
        return None;
    };
    let pair: MirrorPair = doc.mirrored_pairs.iter().find(|pair| {
        matches!(
            (&pair.source, &pair.destination),
            (
                MirrorDestination::SameBoardLayout(_),
                MirrorDestination::SameBoardLayout(_)
            )
        ) && pair.mapping == *mapping
    })?;
    if pair
        .overrides
        .iter()
        .any(|item| part_ids.iter().any(|id| id == &item.source_id))
    {
        return None;
    }
    let (mut source_ids, mut other_ids) = (vec![], vec![]);
    for id in part_ids {
        if owns_part(doc, &pair.source, id) {
            source_ids.push(id.clone());
        } else if owns_part(doc, &pair.destination, id) {
            other_ids.push(id.clone());
        } else {
            return None;
        }
    }
    if source_ids.is_empty() || source_ids.len() != other_ids.len() {
        return None;
    }
    // A bijection of exact reflections: a destination-only part or an asymmetric
    // footprint would otherwise be dropped or drawn on the wrong side.
    let others: std::collections::BTreeSet<&str> = other_ids.iter().map(String::as_str).collect();
    for id in &source_ids {
        let destination_id = mirrored_part_id(doc, pair, id);
        if !others.contains(destination_id.as_str()) {
            return None;
        }
        let source = doc.parts.iter().find(|part| &part.id == id)?;
        let destination = doc.parts.iter().find(|part| part.id == destination_id)?;
        if !reflects_exactly(doc, pair, source, destination) {
            return None;
        }
    }
    let source_part = doc.parts.iter().find(|part| part.id == source_ids[0])?;
    let source_at = crate::matrix::layout::evaluated_part_pose(doc, source_part).at;
    let source_side = crate::outline_versions::axis_signed_distance(pair.mapping, source_at) < 0.0;
    let side_of =
        |point: Vec2| crate::outline_versions::axis_signed_distance(pair.mapping, point) < 0.0;
    // An authored connection on the mirrored half is pulled back into the source
    // frame: world points through the inverse map, part-local points (local X
    // reflection, like `mirrored-half` projection) onto their source part.
    let mut source_connections = Vec::with_capacity(connections.len());
    for connection in connections {
        let mut points = Vec::with_capacity(connection.points.len());
        let mut sides = (false, false);
        for control in &connection.points {
            let world = crate::outline_controls::point(doc, control).ok()?;
            let on_source = side_of(world) == source_side;
            if on_source {
                sides.0 = true;
                points.push(control.clone());
                continue;
            }
            sides.1 = true;
            match &control.part_id {
                None => points.push(OutlineControlPoint {
                    at: pair::inverse(pair.mapping, world),
                    part_id: None,
                }),
                Some(target_id) => {
                    let source_id = part_ids
                        .iter()
                        .find(|id| &mirrored_part_id(doc, pair, id) == target_id)?
                        .clone();
                    points.push(OutlineControlPoint {
                        at: Vec2 {
                            x: -control.at.x,
                            y: control.at.y,
                        },
                        part_id: Some(source_id),
                    });
                }
            }
        }
        if sides == (true, true) {
            return None;
        }
        source_connections.push(OutlineConnection {
            id: connection.id.clone(),
            width: connection.width,
            points,
        });
    }
    // Protected gaps on the mirrored half are pulled back into the source frame as
    // world polygons; candidate matching by region intersection then protects the
    // source gap, whose fill (or cut) reflects onto the mirrored half with it.
    let mut source_settings = settings.clone();
    if let Some(repair) = source_settings.repair.as_mut() {
        for gap in &mut repair.keep_gaps {
            let mut worlds = Vec::with_capacity(gap.points.len());
            for control in &gap.points {
                worlds.push(crate::outline_controls::point(doc, control).ok()?);
            }
            let on_source = worlds
                .iter()
                .filter(|world| side_of(**world) == source_side);
            match on_source.count() {
                0 => {
                    gap.points = worlds
                        .iter()
                        .map(|world| OutlineControlPoint {
                            at: pair::inverse(pair.mapping, *world),
                            part_id: None,
                        })
                        .collect();
                }
                count if count == worlds.len() => {}
                _ => return None,
            }
        }
    }
    Some(PureMirrorPlan {
        pair,
        source_ids,
        source_connections,
        source_settings,
    })
}

/// Solves a pure same-board mirrored pair once on its source half and geometrically
/// reflects the solved shapes and bridges across the pair mapping (restoring CCW
/// winding), so the mirrored half is vertex-for-vertex identical to the source half.
/// Returns `None` when [`pure_mirror_plan`] declines. Only the source half's gaps are
/// listed, so the Layout Inspector shows one gap-ignore row per gap and protecting a
/// source gap automatically protects its reflected counterpart.
fn pure_mirror_envelope(
    doc: &ProjectDoc,
    feature_id: &str,
    part_ids: &[String],
    connections: &[OutlineConnection],
    margin: f64,
    settings: &OutlineSettings,
    axes: &[SplitAxis],
) -> Option<FeatureGeometry> {
    use boardstudio_model::mechanical::pair;
    use boardstudio_model::mirrored_half::{mirrored_entity_id, mirrored_part_id};

    let plan = pure_mirror_plan(doc, part_ids, connections, settings, axes)?;
    let pair = plan.pair;
    let half = match automatic::envelope(
        doc,
        Some(feature_id),
        &plan.source_ids,
        margin,
        &plan.source_settings,
        &plan.source_connections,
        None,
    ) {
        Ok(half) => half,
        Err(message) => return Some(Err(message)),
    };
    // Reflection reverses winding; reversing each ring restores the CCW outers.
    let mut shapes = half.shapes.clone();
    for shape in &half.shapes {
        let mut mirrored: Vec<Path> = Vec::with_capacity(shape.len());
        for ring in shape {
            let mut reflected: Path = ring
                .iter()
                .map(|p| point(pair::forward(pair.mapping, Vec2 { x: p[0], y: p[1] })))
                .collect();
            reflected.reverse();
            mirrored.push(reflected);
        }
        shapes.push(mirrored);
    }
    let mut bridges = half.bridges.clone();
    // Ordinals of already mirrored automatic bridges per mirrored part set, matching
    // the per-half solve so the same connection keeps its id across the mode switch.
    let mut mirrored_ordinals: BTreeMap<Vec<String>, usize> = BTreeMap::new();
    for bridge in &half.bridges {
        let mut points: Vec<Vec2> = bridge
            .points
            .iter()
            .map(|p| pair::forward(pair.mapping, *p))
            .collect();
        points.reverse();
        let mirrored_part_ids: Vec<String> = bridge
            .part_ids
            .iter()
            .map(|id| mirrored_part_id(doc, pair, id))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        // Authored bridges keep a pair-scoped id distinct from the source bridge in the
        // same scene (the per-half fallback does not reflect single authored
        // connections). Automatic bridges reuse the solve-time identity so the
        // untouched connections keep their ids when the fallback triggers.
        let id = if bridge.authored || mirrored_part_ids.is_empty() {
            mirrored_entity_id(pair, "bridge", &bridge.id)
        } else {
            let ordinal = mirrored_ordinals
                .get(&mirrored_part_ids)
                .copied()
                .unwrap_or(0);
            mirrored_ordinals.insert(mirrored_part_ids.clone(), ordinal + 1);
            automatic::automatic_bridge_id(feature_id, &mirrored_part_ids, ordinal)
        };
        bridges.push(crate::model::OutlineBridge {
            id,
            width: bridge.width,
            points,
            part_ids: mirrored_part_ids,
            matrix_ids: bridge
                .matrix_ids
                .iter()
                .map(|id| mirrored_entity_id(pair, "matrix", id))
                .collect(),
            authored: bridge.authored,
        });
    }
    // Mirrored bodies keep their protection on the reflected half.
    let mut protected = half.protected.clone();
    protected.extend(half.protected.iter().map(|body| {
        body.iter()
            .map(|p| point(pair::forward(pair.mapping, Vec2 { x: p[0], y: p[1] })))
            .collect::<Path>()
    }));
    Some(Ok(FeatureShape {
        shapes,
        notices: half.notices,
        bridges,
        gaps: half.gaps,
        protected,
    }))
}

/// Whether keeping a gap on `board_id` keeps it on both mirrored halves: a second-board
/// pair projects the outline and its kept gaps onto the other board, and a same-board
/// pair solves once on its source half when [`pure_mirror_plan`] accepts it. Legacy
/// layout mirror links and per-half fallbacks list (and keep) each half's gaps alone.
pub fn shares_mirrored_gaps(doc: &ProjectDoc, board_id: &str) -> bool {
    use boardstudio_model::mirrored_half::MirrorDestination;
    if doc.mirrored_pairs.is_empty() {
        return false;
    }
    let second_board = doc.mirrored_pairs.iter().any(|pair| {
        [&pair.source, &pair.destination].into_iter().any(
            |location| matches!(location, MirrorDestination::SecondBoard(id) if id == board_id),
        )
    });
    if second_board {
        return true;
    }
    let Some(board) = doc.boards.iter().find(|board| board.id == board_id) else {
        return false;
    };
    doc.outline.iter().any(|feature| {
        let OutlineFeature::PartEnvelope {
            id,
            part_ids,
            connections,
            settings,
            ..
        } = feature
        else {
            return false;
        };
        board.outline_ids.contains(id)
            && collect_split_axes(doc, part_ids, connections).is_ok_and(|axes| {
                pure_mirror_plan(doc, part_ids, connections, settings, &axes).is_some()
            })
    })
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
