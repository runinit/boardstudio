//! Pure geometry helpers and the presentation outline action vocabulary.
//!
//! Every action here is turned into one typed Core outline edit by the layout
//! crate's outline adapter; no planning or replacement document happens in this module. The
//! unique-id helpers below feed the adapter for the version and connection ids it still
//! chooses itself; Core validates them.

use crate::outline_settings::OutlineEdit;
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::{
    EditPhase, Operation, OutlineControlPoint, OutlineFeature, Part, Side, Vec2,
};
use boardstudio_web_ui_model::tree::TreeContext;

pub fn unique_outline_entity_id(
    prefix: &str,
    operation_id: u64,
    existing_ids: impl IntoIterator<Item = String>,
) -> String {
    let existing_ids = existing_ids
        .into_iter()
        .collect::<std::collections::HashSet<_>>();
    let base = format!("{prefix}-{operation_id}");
    if !existing_ids.contains(&base) {
        return base;
    }

    for suffix in 2usize.. {
        let candidate = format!("{base}-{suffix}");
        if !existing_ids.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!("a finite saved ID set cannot exhaust the suffix sequence")
}

pub fn unique_outline_version_id(
    operation_id: u64,
    existing_ids: impl IntoIterator<Item = String>,
) -> String {
    unique_outline_entity_id("outline-version", operation_id, existing_ids)
}

/// The (scope, token, revision, generation, board id) envelope carried by every
/// presentation outline action. `OutlineActionKind` holds only the payload that
/// differs per action, so the envelope is written once instead of twelve times.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineActionEnvelope {
    pub scope: Scope,
    pub token: boardstudio_application::SnapshotToken,
    pub revision: u64,
    pub generation: u64,
    pub board_id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OutlineActionKind {
    Activate {
        version_id: Option<String>,
    },
    Copy,
    Delete {
        version_id: String,
    },
    Update {
        edit: OutlineEdit,
    },
    Refine,
    Freeze {
        version_id: String,
    },
    EditPerimeter {
        target: OutlinePointTarget,
        points: Vec<Vec2>,
        phase: EditPhase,
        transaction_id: String,
    },
    AddFeature {
        context: TreeContext,
        feature: OutlineFeature,
    },
    AddConnection {
        points: Vec<Vec2>,
    },
    SetFeature {
        version_id: Option<String>,
        before: OutlineFeature,
        after: OutlineFeature,
    },
    RemoveFeature {
        version_id: String,
        feature_id: String,
    },
    FocusGap {
        gap_id: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct OutlineAction {
    pub envelope: OutlineActionEnvelope,
    pub kind: OutlineActionKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OutlinePointTarget {
    Generated {
        contour: u32,
    },
    Fixed {
        version_id: String,
        feature_id: String,
        anchor_part_id: Option<String>,
        operation: Operation,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditablePerimeter {
    pub target: OutlinePointTarget,
    pub points: Vec<Vec2>,
    pub canvas_points: Vec<Vec2>,
    pub anchor: Option<PerimeterAnchor>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerimeterAnchor {
    pub at: Vec2,
    pub rotation: f64,
    pub back: bool,
}

impl PerimeterAnchor {
    pub fn world(self, point: Vec2) -> Vec2 {
        let x = point.x * if self.back { -1.0 } else { 1.0 };
        let (sin, cos) = self.rotation.to_radians().sin_cos();
        Vec2 {
            x: self.at.x + x * cos - point.y * sin,
            y: self.at.y + x * sin + point.y * cos,
        }
    }

    pub fn local(self, point: Vec2) -> Vec2 {
        let (sin, cos) = (-self.rotation).to_radians().sin_cos();
        let x = point.x - self.at.x;
        let y = point.y - self.at.y;
        Vec2 {
            x: (x * cos - y * sin) * if self.back { -1.0 } else { 1.0 },
            y: x * sin + y * cos,
        }
    }
}

pub fn outline_connection_control(at: Vec2, eligible: &[&Part]) -> OutlineControlPoint {
    let nearest = eligible.iter().copied().min_by(|left, right| {
        let distance = |part: &Part| (part.pose.at.x - at.x).hypot(part.pose.at.y - at.y);
        distance(left).total_cmp(&distance(right))
    });
    if let Some(part) =
        nearest.filter(|part| (part.pose.at.x - at.x).hypot(part.pose.at.y - at.y) <= 10.0)
    {
        let anchor = PerimeterAnchor {
            at: part.pose.at,
            rotation: part.pose.rotation,
            back: part.side == Side::Back,
        };
        OutlineControlPoint {
            at: anchor.local(at),
            part_id: Some(part.id.clone()),
        }
    } else {
        OutlineControlPoint { at, part_id: None }
    }
}

pub fn connection_point_world(point: &OutlineControlPoint, parts: &[Part]) -> Vec2 {
    point
        .part_id
        .as_deref()
        .and_then(|id| parts.iter().find(|part| part.id == id))
        .map(|part| {
            PerimeterAnchor {
                at: part.pose.at,
                rotation: part.pose.rotation,
                back: part.side == Side::Back,
            }
            .world(point.at)
        })
        .unwrap_or(point.at)
}

pub fn move_connection_point(
    feature: &OutlineFeature,
    connection_id: &str,
    point_index: usize,
    world: Vec2,
    parts: &[Part],
) -> OutlineFeature {
    let mut next = feature.clone();
    if let OutlineFeature::PartEnvelope { connections, .. } = &mut next
        && let Some(point) = connections
            .iter_mut()
            .find(|connection| connection.id == connection_id)
            .and_then(|connection| connection.points.get_mut(point_index))
    {
        point.at = point
            .part_id
            .as_deref()
            .and_then(|id| parts.iter().find(|part| part.id == id))
            .map(|part| {
                PerimeterAnchor {
                    at: part.pose.at,
                    rotation: part.pose.rotation,
                    back: part.side == Side::Back,
                }
                .local(world)
            })
            .unwrap_or(world);
    }
    next
}

pub fn feature_anchor(part_id: Option<&str>, parts: &[Part]) -> Option<PerimeterAnchor> {
    part_id
        .and_then(|id| parts.iter().find(|part| part.id == id))
        .map(|part| PerimeterAnchor {
            at: part.pose.at,
            rotation: part.pose.rotation,
            back: part.side == Side::Back,
        })
}

pub fn attach_connection_point(
    feature: &OutlineFeature,
    connection_id: &str,
    point_index: usize,
    next_part_id: Option<&str>,
    parts: &[Part],
) -> OutlineFeature {
    let mut next = feature.clone();
    if let OutlineFeature::PartEnvelope { connections, .. } = &mut next
        && let Some(point) = connections
            .iter_mut()
            .find(|connection| connection.id == connection_id)
            .and_then(|connection| connection.points.get_mut(point_index))
    {
        let world = connection_point_world(point, parts);
        point.at = feature_anchor(next_part_id, parts).map_or(world, |anchor| anchor.local(world));
        point.part_id = next_part_id.map(str::to_owned);
    }
    next
}

impl OutlineAction {
    pub fn envelope(
        &self,
    ) -> (
        &Scope,
        &boardstudio_application::SnapshotToken,
        u64,
        u64,
        &String,
    ) {
        let envelope = &self.envelope;
        (
            &envelope.scope,
            &envelope.token,
            envelope.revision,
            envelope.generation,
            &envelope.board_id,
        )
    }

    pub fn for_tree(
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        generation: u64,
        context: &TreeContext,
    ) -> Option<Self> {
        let TreeContext::OutlineVersion {
            board_id,
            version_id,
        } = context
        else {
            return None;
        };
        Some(Self {
            envelope: OutlineActionEnvelope {
                scope: scope.clone(),
                token: snapshot.token,
                revision: snapshot.document.revision,
                generation,
                board_id: board_id.clone(),
            },
            kind: OutlineActionKind::Activate {
                version_id: version_id.clone(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::OutlineConnection;
    use serde_json::json;

    fn at(x: f64, y: f64) -> Vec2 {
        Vec2 { x, y }
    }

    fn close(left: Vec2, right: Vec2) -> bool {
        (left.x - right.x).abs() < 1e-9 && (left.y - right.y).abs() < 1e-9
    }

    fn part(id: &str, x: f64, y: f64, rotation: f64, side: &str) -> Part {
        serde_json::from_value(json!({
            "id": id, "definitionId": "switch", "reference": id.to_uppercase(),
            "pose": { "at": { "x": x, "y": y }, "rotation": rotation }, "side": side,
        }))
        .expect("part fixture")
    }

    fn envelope(points: Vec<OutlineControlPoint>) -> OutlineFeature {
        OutlineFeature::PartEnvelope {
            connections: vec![OutlineConnection {
                id: "link".into(),
                width: 1.0,
                points,
            }],
            settings: Default::default(),
            id: "envelope".into(),
            part_ids: vec![],
            margin: 1.0,
            operation: Operation::Add,
        }
    }

    fn first_point(feature: &OutlineFeature) -> &OutlineControlPoint {
        let OutlineFeature::PartEnvelope { connections, .. } = feature else {
            panic!("fixture is a part envelope")
        };
        &connections[0].points[0]
    }

    #[test]
    fn anchors_map_local_to_world_and_back_for_front_and_back_sides() {
        let local = at(3.0, 2.0);
        for (back, expected_world) in [
            (false, at(10.0 - 2.0, 20.0 + 3.0)),
            (true, at(10.0 - 2.0, 20.0 - 3.0)),
        ] {
            let anchor = PerimeterAnchor {
                at: at(10.0, 20.0),
                rotation: 90.0,
                back,
            };
            let world = anchor.world(local);
            assert!(close(world, expected_world), "back={back}: {world:?}");
            assert!(close(anchor.local(world), local), "back={back} round-trips");
        }
    }

    #[test]
    fn unique_ids_suffix_only_on_collision() {
        let taken = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert_eq!(unique_outline_entity_id("pt", 7, taken(&[])), "pt-7");
        assert_eq!(unique_outline_entity_id("pt", 7, taken(&["pt-8"])), "pt-7");
        assert_eq!(
            unique_outline_entity_id("pt", 7, taken(&["pt-7"])),
            "pt-7-2"
        );
        assert_eq!(
            unique_outline_entity_id("pt", 7, taken(&["pt-7", "pt-7-2", "pt-7-3"])),
            "pt-7-4"
        );
        assert_eq!(
            unique_outline_version_id(3, taken(&["outline-version-3"])),
            "outline-version-3-2"
        );
    }

    #[test]
    fn connection_control_attaches_to_the_nearest_part_within_reach_or_stays_free() {
        let near = part("near", 0.0, 0.0, 0.0, "front");
        let far = part("far", 50.0, 0.0, 0.0, "front");
        let eligible = [&far, &near];
        let attached = outline_connection_control(at(4.0, 3.0), &eligible);
        assert_eq!(attached.part_id.as_deref(), Some("near"));
        assert!(
            close(attached.at, at(4.0, 3.0)),
            "an unrotated part keeps local == world offset"
        );

        let free = outline_connection_control(at(25.0, 25.0), &eligible);
        assert_eq!((free.part_id, free.at), (None, at(25.0, 25.0)));

        let back = part("back", 0.0, 0.0, 0.0, "back");
        let mirrored = outline_connection_control(at(4.0, 3.0), &[&back]);
        assert!(
            close(mirrored.at, at(-4.0, 3.0)),
            "back-side parts mirror local x"
        );
    }

    #[test]
    fn connection_points_resolve_to_world_through_their_part_and_ignore_missing_parts() {
        let parts = [part("p", 10.0, 0.0, 90.0, "front")];
        let anchored = OutlineControlPoint {
            at: at(2.0, 0.0),
            part_id: Some("p".into()),
        };
        assert!(close(
            connection_point_world(&anchored, &parts),
            at(10.0, 2.0)
        ));
        let missing = OutlineControlPoint {
            at: at(2.0, 0.0),
            part_id: Some("gone".into()),
        };
        assert_eq!(connection_point_world(&missing, &parts), at(2.0, 0.0));
        assert!(feature_anchor(Some("gone"), &parts).is_none());
        assert!(feature_anchor(None, &parts).is_none());
        assert_eq!(
            feature_anchor(Some("p"), &parts).map(|anchor| anchor.rotation),
            Some(90.0)
        );
    }

    #[test]
    fn moving_and_reattaching_a_connection_point_preserves_its_world_position() {
        let parts = [
            part("a", 10.0, 0.0, 90.0, "front"),
            part("b", 0.0, 10.0, 0.0, "back"),
        ];
        let feature = envelope(vec![OutlineControlPoint {
            at: at(2.0, 0.0),
            part_id: Some("a".into()),
        }]);
        let before = connection_point_world(first_point(&feature), &parts);

        // Reattaching to another part keeps the world point, re-expressed locally.
        let reattached = attach_connection_point(&feature, "link", 0, Some("b"), &parts);
        assert_eq!(first_point(&reattached).part_id.as_deref(), Some("b"));
        assert!(close(
            connection_point_world(first_point(&reattached), &parts),
            before
        ));
        let detached = attach_connection_point(&reattached, "link", 0, None, &parts);
        assert_eq!(first_point(&detached).part_id, None);
        assert!(close(first_point(&detached).at, before));

        // Moving to a world point stores it in the owning part's frame.
        let target = at(10.0, 5.0);
        let moved = move_connection_point(&feature, "link", 0, target, &parts);
        assert!(close(
            connection_point_world(first_point(&moved), &parts),
            target
        ));
        // Unknown ids and indexes leave the feature untouched.
        assert_eq!(
            move_connection_point(&feature, "nope", 0, target, &parts),
            feature
        );
        assert_eq!(
            attach_connection_point(&feature, "link", 9, None, &parts),
            feature
        );
    }
}
