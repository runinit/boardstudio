use boardstudio_model::mechanical::pair;

use crate::MirroredPair;
use crate::model::{Matrix, Mirror, OutlineControlPoint, Pose2};
use boardstudio_model::mirrored_half::mirrored_entity_id;

/// Reflects one outline control point onto the mirrored half. Points anchored to a
/// part live in that part's local frame, and the mirrored part shares its source's
/// side with a reflected pose, so the local map collapses to an X reflection
/// (mirroring `matrix` assembly offsets and anchored polygon points); only unanchored
/// world points travel through the pair map.
///
/// Returns `false` when the anchor part has no mirrored counterpart: its part-local
/// coordinates cannot become a world point without the source pose, so the caller
/// drops the whole gap or connection instead of keeping a point near the origin.
fn reflect_control_point(
    mapping: Pose2,
    point: &mut OutlineControlPoint,
    parts: &std::collections::BTreeMap<&str, String>,
) -> bool {
    match &point.part_id {
        Some(id) => {
            let Some(mirrored) = parts.get(id.as_str()) else {
                return false;
            };
            point.part_id = Some(mirrored.clone());
            point.at.x = -point.at.x;
        }
        None => point.at = pair::forward(mapping, point.at),
    }
    true
}

/// Reflects every point of one control polygon, or `false` if any anchor is orphaned.
fn reflect_control_points(
    mapping: Pose2,
    points: &mut [OutlineControlPoint],
    parts: &std::collections::BTreeMap<&str, String>,
) -> bool {
    points
        .iter_mut()
        .all(|point| reflect_control_point(mapping, point, parts))
}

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
            connections.retain_mut(|connection| {
                connection.id = mirrored_entity_id(mirror, "connection", &connection.id);
                reflect_control_points(mirror.mapping, &mut connection.points, parts)
            });
            if let Some(repair) = &mut settings.repair {
                repair.keep_gaps.retain_mut(|gap| {
                    gap.id = mirrored_entity_id(mirror, "gap", &gap.id);
                    reflect_control_points(mirror.mapping, &mut gap.points, parts)
                });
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
    target.protected_gaps.retain_mut(|gap| {
        gap.id = mirrored_entity_id(mirror, "gap", &gap.id);
        reflect_control_points(mirror.mapping, &mut gap.points, parts)
    });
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
    for mount in target.mounts.iter_mut().chain(
        target
            .closure_mounts
            .iter_mut()
            .flatten()
            .map(|closure| &mut closure.mount),
    ) {
        mount.at = pair::forward(mirror.mapping, mount.at);
    }
    if let Some(battery) = &mut target.battery {
        battery.at = pair::forward(mirror.mapping, battery.at);
        battery.cable_exit = pair::forward(mirror.mapping, battery.cable_exit);
        battery.angle_deg = boardstudio_model::model::normalize_battery_angle_deg(
            pair::forward_angle(mirror.mapping, battery.angle_deg),
        );
    }
    let t = target.exterior_profile.tenting_angle_deg;
    let flips_x = mirror.mapping.rotation.to_radians().cos() >= -0.999;
    target.exterior_profile.tenting_angle_deg = if t == 0.0 {
        0.0
    } else if flips_x {
        -t
    } else {
        t
    };
    target
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Vec2;
    use std::collections::BTreeMap;

    #[test]
    fn control_points_reflect_part_local_or_world_by_anchoring() {
        let mapping = Pose2 {
            at: Vec2 { x: 200.0, y: 0.0 },
            rotation: 0.0,
        };
        let parts: BTreeMap<&str, String> = BTreeMap::from([("p1", "p1m".to_owned())]);
        // Part-anchored points live in the part's local frame: a local X reflection
        // plus anchor relinking, never the world-space pair map.
        let mut local = OutlineControlPoint {
            at: Vec2 { x: 3.0, y: 4.0 },
            part_id: Some("p1".into()),
        };
        assert!(reflect_control_point(mapping, &mut local, &parts));
        assert_eq!(local.at.x, -3.0);
        assert_eq!(local.at.y, 4.0);
        assert_eq!(local.part_id.as_deref(), Some("p1m"));
        // An anchor without a mirrored part cannot reflect: its local coordinates must
        // never be reinterpreted as a world point, so the caller drops the polygon.
        let mut orphan = OutlineControlPoint {
            at: Vec2 { x: 3.0, y: 4.0 },
            part_id: Some("ghost".into()),
        };
        assert!(!reflect_control_point(mapping, &mut orphan, &parts));
        let anchored = OutlineControlPoint {
            at: Vec2 { x: 3.0, y: 4.0 },
            part_id: Some("p1".into()),
        };
        let mut polygon = vec![anchored, orphan];
        assert!(!reflect_control_points(mapping, &mut polygon, &parts));
        // Unanchored world points travel through the pair map.
        let mut world = OutlineControlPoint {
            at: Vec2 { x: 3.0, y: 4.0 },
            part_id: None,
        };
        assert!(reflect_control_point(mapping, &mut world, &parts));
        let expected = pair::forward(mapping, Vec2 { x: 3.0, y: 4.0 });
        assert_eq!(world.at.x, expected.x);
        assert_eq!(world.at.y, expected.y);
        assert_eq!(world.part_id, None);
    }

    fn battery_config(
        angle_deg: f64,
        recess_in_wedge: bool,
        recess_in_floor: bool,
    ) -> crate::model::MechanicalConfiguration {
        let mut config: crate::model::MechanicalConfiguration =
            serde_json::from_value(serde_json::json!({
                "boardId": "source", "method": "printed", "architecture": { "kind": "tray", "profile": "recessed" },
                "plateThickness": 1.5, "plateFoamThickness": 0.0, "pcbThickness": 1.6,
                "bottomFoamThickness": 0.0, "bottomThickness": 3.0,
                "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
                "mounts": [], "profiles": []
            }))
            .expect("base configuration parses");
        config.battery = Some(
            serde_json::from_value(serde_json::json!({
                "size": { "x": 30.0, "y": 20.0, "z": 6.0 },
                "at": { "x": 10.0, "y": 5.0 },
                "cableExit": { "x": 18.0, "y": 5.0 },
                "angleDeg": angle_deg,
                "recessInWedge": recess_in_wedge,
                "recessInFloor": recess_in_floor,
            }))
            .expect("battery parses"),
        );
        config
    }

    fn x_axis_mirror() -> MirroredPair {
        MirroredPair {
            id: "pair".into(),
            source: crate::MirrorDestination::SameBoardLayout("left".into()),
            destination: crate::MirrorDestination::SameBoardLayout("right".into()),
            mapping: Pose2 {
                at: Vec2 { x: 200.0, y: 0.0 },
                rotation: 0.0,
            },
            overrides: Vec::new(),
        }
    }

    #[test]
    fn mechanical_mirroring_reflects_battery_yaw_and_keeps_wedge_recess() {
        let mirror = x_axis_mirror();
        for (source, expected) in [(0.0, 0.0), (30.0, -30.0), (90.0, -90.0), (180.0, 180.0)] {
            let config = battery_config(source, false, false);
            let projected = mechanical(&mirror, &config, "destination");
            let battery = projected.battery.expect("battery projects");
            assert_eq!(battery.angle_deg, expected, "yaw {source} mirrors");
            assert!(
                !battery.recess_in_wedge,
                "the wedge recess flag is carried unchanged"
            );
            assert!(
                !battery.recess_in_floor,
                "the floor recess flag is carried unchanged"
            );
        }
        let recessed = battery_config(30.0, true, true);
        let projected = mechanical(&mirror, &recessed, "destination");
        let projected_battery = projected.battery.expect("battery projects");
        assert!(
            projected_battery.recess_in_wedge,
            "a recessed battery stays recessed through mirroring"
        );
        assert!(
            projected_battery.recess_in_floor,
            "a flat-floor recessed battery stays recessed through mirroring"
        );
    }

    fn profile_config(tenting_angle_deg: f64) -> crate::model::MechanicalConfiguration {
        let mut config: crate::model::MechanicalConfiguration =
            serde_json::from_value(serde_json::json!({
                "boardId": "source", "method": "printed", "architecture": { "kind": "tray", "profile": "recessed" },
                "plateThickness": 1.5, "plateFoamThickness": 0.0, "pcbThickness": 1.6,
                "bottomFoamThickness": 0.0, "bottomThickness": 3.0,
                "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
                "mounts": [], "profiles": []
            }))
            .expect("base configuration parses");
        config.exterior_profile.tenting_angle_deg = tenting_angle_deg;
        config
    }

    #[test]
    fn mechanical_mirroring_negates_tenting_angle_and_keeps_follow_underside() {
        let mirror = x_axis_mirror();
        for (source, expected) in [(10.0, -10.0), (-7.5, 7.5)] {
            let projected = mechanical(&mirror, &profile_config(source), "destination");
            assert_eq!(
                projected.exterior_profile.tenting_angle_deg, expected,
                "tenting angle {source} mirrors"
            );
        }
        let projected = mechanical(&mirror, &profile_config(0.0), "destination");
        assert_eq!(
            projected.exterior_profile.tenting_angle_deg.to_bits(),
            0.0_f64.to_bits(),
            "a zero tenting angle keeps its sign bit"
        );
        let mut config = battery_config(0.0, false, false);
        config.battery.as_mut().expect("battery").follow_underside = true;
        let projected = mechanical(&mirror, &config, "destination");
        assert!(
            projected
                .battery
                .expect("battery projects")
                .follow_underside,
            "the underside-following flag is carried unchanged"
        );

        // A 180-degree Y-reflection keeps X direction intact, so tenting preserves its sign.
        let y_mirror = MirroredPair {
            mapping: Pose2 {
                at: Vec2 { x: 0.0, y: 200.0 },
                rotation: 180.0,
            },
            ..mirror
        };
        let y_projected = mechanical(&y_mirror, &profile_config(10.0), "destination");
        assert_eq!(y_projected.exterior_profile.tenting_angle_deg, 10.0);
    }
}
