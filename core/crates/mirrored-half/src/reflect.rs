use boardstudio_model::mechanical::pair;

use crate::MirroredPair;
use crate::model::{Matrix, Mirror, Pose2};
use boardstudio_model::mirrored_half::mirrored_entity_id;

pub(crate) fn matrix(mirror: &MirroredPair, source: &Matrix, board_id: &str) -> Matrix {
    let mut target = source.clone();
    target.id = mirrored_entity_id(mirror, "matrix", &source.id);
    target.board_id = Some(board_id.into());
    target.mirror = Some(match source.mirror {
        Some(Mirror::X | Mirror::Y) => Mirror::None,
        _ => Mirror::X,
    });
    if let Some(anchor) = &mut target.anchor {
        anchor.matrix_id = mirrored_entity_id(mirror, "matrix", &anchor.matrix_id);
        target.origin.x = -target.origin.x;
        target.rotation = source.rotation.map(|angle| -angle);
    } else {
        target.origin = pair::forward(mirror.mapping, source.origin);
        target.rotation = Some(pair::forward_angle(
            mirror.mapping,
            source.rotation.unwrap_or_default(),
        ));
    }
    if source.mirror == Some(Mirror::Y) {
        target.rotation = Some((target.rotation.unwrap_or_default() + 180.0).rem_euclid(360.0));
    }
    for cell in &mut target.cells {
        for assembly in &mut cell.assemblies {
            assembly.offset.x = -assembly.offset.x;
            assembly.rotation = assembly.rotation.map(|angle| -angle);
        }
    }
    target
}

pub(crate) fn pose(mapping: Pose2, pose: Pose2) -> Pose2 {
    Pose2 {
        at: pair::forward(mapping, pose.at),
        rotation: pair::forward_angle(mapping, pose.rotation),
    }
}

pub(crate) fn outline(
    mirror: &MirroredPair,
    feature: &crate::model::OutlineFeature,
    parts: &std::collections::BTreeMap<&str, String>,
) -> Option<crate::model::OutlineFeature> {
    use crate::model::OutlineFeature;

    let mut projected = feature.clone();
    match &mut projected {
        OutlineFeature::Polygon {
            id,
            anchor_part_id,
            points,
            ..
        } => {
            *id = mirrored_entity_id(mirror, "outline", id);
            if let Some(anchor) = anchor_part_id {
                *anchor = parts.get(anchor.as_str())?.clone();
                for point in points.iter_mut() {
                    point.x = -point.x;
                }
            } else {
                for point in points.iter_mut() {
                    *point = pair::forward(mirror.mapping, *point);
                }
            }
            points.reverse();
        }
        OutlineFeature::Rect {
            id,
            anchor_part_id,
            center,
            rotation,
            ..
        } => {
            *id = mirrored_entity_id(mirror, "outline", id);
            if let Some(anchor) = anchor_part_id {
                *anchor = parts.get(anchor.as_str())?.clone();
                center.x = -center.x;
                *rotation = rotation.map(|angle| -angle);
            } else {
                *center = pair::forward(mirror.mapping, *center);
                *rotation = Some(pair::forward_angle(
                    mirror.mapping,
                    rotation.unwrap_or_default(),
                ));
            }
        }
        OutlineFeature::PartEnvelope {
            id,
            part_ids,
            connections,
            settings,
            ..
        } => {
            *id = mirrored_entity_id(mirror, "outline", id);
            *part_ids = part_ids
                .iter()
                .filter_map(|id| parts.get(id.as_str()).cloned())
                .collect();
            for connection in connections {
                connection.id = mirrored_entity_id(mirror, "connection", &connection.id);
                for point in &mut connection.points {
                    point.at = pair::forward(mirror.mapping, point.at);
                    point.part_id = point
                        .part_id
                        .as_ref()
                        .and_then(|id| parts.get(id.as_str()).cloned());
                }
            }
            if let Some(repair) = &mut settings.repair {
                for gap in &mut repair.keep_gaps {
                    gap.id = mirrored_entity_id(mirror, "gap", &gap.id);
                    for point in &mut gap.points {
                        point.at = pair::forward(mirror.mapping, point.at);
                        point.part_id = point
                            .part_id
                            .as_ref()
                            .and_then(|id| parts.get(id.as_str()).cloned());
                    }
                }
            }
        }
    }
    Some(projected)
}

fn reflect_snapshot(
    mirror: &MirroredPair,
    source: &crate::model::OutlineSnapshot,
    parts: &std::collections::BTreeMap<&str, String>,
) -> crate::model::OutlineSnapshot {
    let mut target = source.clone();
    target.features = source
        .features
        .iter()
        .filter_map(|feature| outline(mirror, feature, parts))
        .collect();
    for bridge in &mut target.bridges {
        bridge.id = mirrored_entity_id(mirror, "bridge", &bridge.id);
        for pt in &mut bridge.points {
            *pt = pair::forward(mirror.mapping, *pt);
        }
        bridge.points.reverse();
        bridge.part_ids = bridge
            .part_ids
            .iter()
            .filter_map(|id| parts.get(id.as_str()).cloned())
            .collect();
        bridge.matrix_ids = bridge
            .matrix_ids
            .iter()
            .map(|id| mirrored_entity_id(mirror, "matrix", id))
            .collect();
    }
    for gap in &mut target.protected_gaps {
        gap.id = mirrored_entity_id(mirror, "gap", &gap.id);
        for point in &mut gap.points {
            point.at = pair::forward(mirror.mapping, point.at);
            point.part_id = point
                .part_id
                .as_ref()
                .and_then(|id| parts.get(id.as_str()).cloned());
        }
    }
    target
}

pub(crate) fn board_outline(
    mirror: &MirroredPair,
    source: &crate::model::BoardOutline,
    board_id: &str,
    parts: &std::collections::BTreeMap<&str, String>,
) -> crate::model::BoardOutline {
    crate::model::BoardOutline {
        board_id: board_id.to_owned(),
        active_version_id: source
            .active_version_id
            .as_ref()
            .map(|id| mirrored_entity_id(mirror, "outline-version", id)),
        versions: source
            .versions
            .iter()
            .map(|version| crate::model::OutlineVersion {
                id: mirrored_entity_id(mirror, "outline-version", &version.id),
                name: version.name.clone(),
                source: crate::model::OutlineProvenance {
                    revision: version.source.revision,
                    version_id: version
                        .source
                        .version_id
                        .as_ref()
                        .map(|id| mirrored_entity_id(mirror, "outline-version", id)),
                },
                geometry: reflect_snapshot(mirror, &version.geometry, parts),
                ownership: version.ownership,
            })
            .collect(),
        generated_last_valid: source
            .generated_last_valid
            .as_ref()
            .map(|snap| reflect_snapshot(mirror, snap, parts)),
        retired_version_ids: source
            .retired_version_ids
            .iter()
            .map(|id| mirrored_entity_id(mirror, "outline-version", id))
            .collect(),
    }
}

/// Reflects a source half's mechanical configuration onto the destination board.
///
/// Point-placed features (openings, mounts, closure mounts, battery) map through
/// the pair transform. Perimeter-anchored features - gasket support anchors and
/// magnetic rail anchors - are carried verbatim: their `region_id`,
/// `outline_key` and `anchor` fraction address the destination's own
/// (reflected) outline, where the planner re-associates them, and their
/// `length`, `placement` and `unlinked` state are half-independent.
pub(crate) fn mechanical(
    mirror: &MirroredPair,
    source: &crate::model::MechanicalConfiguration,
    board_id: &str,
) -> crate::model::MechanicalConfiguration {
    let mut target = source.clone();
    board_id.clone_into(&mut target.board_id);
    if let Some(openings) = &mut target.openings {
        for opening in openings {
            *opening = pair::reflect_opening(mirror.mapping, opening);
        }
    }
    for mount in target
        .mounts
        .iter_mut()
        .chain(target.closure_mounts.iter_mut().flatten())
    {
        mount.at = pair::forward(mirror.mapping, mount.at);
    }
    if let Some(battery) = &mut target.battery {
        battery.at = pair::forward(mirror.mapping, battery.at);
        battery.cable_exit = pair::forward(mirror.mapping, battery.cable_exit);
    }
    target
}
