use super::automatic::{self, FeatureShape};
use crate::geometry2d::{
    FloatPath as Path, check_persisted_path_size, persisted_simple, quantize_point as point,
    rounded_rect_path as rect, simple,
};
use crate::model::{OutlineConnection, OutlineFeature, OutlineSettings, Part, ProjectDoc, Vec2};
use std::collections::BTreeMap;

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
    Ok(path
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

fn collect_split_axes(
    doc: &ProjectDoc,
    part_ids: &[String],
    connections: &[OutlineConnection],
) -> Result<Vec<f64>, String> {
    let mut axes: Vec<f64> = doc
        .layouts
        .iter()
        .filter_map(|layout| {
            let link = layout.mirror_link.as_ref()?;
            let board = doc.boards.iter().find(|board| board.id == layout.board_id);
            if board.is_some_and(|board| !part_ids.iter().any(|id| board.part_ids.contains(id))) {
                return None;
            }
            Some(link.axis_x)
        })
        .chain(doc.mirrored_pairs.iter().filter_map(|pair| {
            let boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(layout_id) =
                &pair.destination
            else {
                return None;
            };
            if pair.mapping.rotation != 0.0 {
                return None;
            }
            let layout = doc.layouts.iter().find(|layout| &layout.id == layout_id)?;
            let board = doc.boards.iter().find(|board| board.id == layout.board_id);
            if board.is_some_and(|board| !part_ids.iter().any(|id| board.part_ids.contains(id))) {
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
            let pt = crate::outline_controls::point(doc, control)?;
            minimum_x = minimum_x.min(pt.x);
            maximum_x = maximum_x.max(pt.x);
        }
        axes.retain(|axis| !(minimum_x < *axis && *axis < maximum_x));
    }
    Ok(axes)
}

fn split_envelope_across_axes(
    doc: &ProjectDoc,
    feature_id: &str,
    part_ids: &[String],
    connections: &[OutlineConnection],
    margin: f64,
    settings: &OutlineSettings,
    axes: &[f64],
) -> FeatureGeometry {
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
    let mut grouped_connections: BTreeMap<Vec<bool>, Vec<OutlineConnection>> = BTreeMap::new();
    for connection in connections {
        let mut group = None;
        for control in &connection.points {
            let pt = crate::outline_controls::point(doc, control)?;
            let key: Vec<_> = axes.iter().map(|axis| pt.x < *axis).collect();
            if axes
                .iter()
                .any(|axis| (pt.x - axis).abs() <= connection.width / 2.0)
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
    }
    Ok(FeatureShape {
        shapes,
        notices: warnings,
        bridges,
        gaps,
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
