//! Accepted mechanical pair findings for a board or physical half.

use super::contours::{declared_contours, mirror_contours};
use crate::geometry2d::{distance, inside_outline, overlaps, point_segment_distance};
use crate::model::*;
use boardstudio_model::mechanical::change::MechanicalTarget;

/// The accepted mechanical pair findings that concern one board.
/// The accepted pair findings that concern one target.
///
/// A reading for one physical half sees a finding that names that half, or a finding
/// that names no half of the board at all (a board- or body-level problem). A finding
/// that names a *different* half of the same board is not this half's problem: two
/// halves sharing one PCB keep independent readiness, so a Case conflict on one half
/// cannot block the other's output.
pub fn scoped_pair_findings(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Vec<Finding> {
    let (board_id, selected_instance) = match target {
        MechanicalTarget::Board { board_id } => (board_id.clone(), None),
        MechanicalTarget::Instance { instance_id } => {
            let Some(instance) = document.hardware.as_ref().and_then(|hardware| {
                hardware
                    .instances
                    .iter()
                    .find(|instance| instance.id == *instance_id)
            }) else {
                return Vec::new();
            };
            (instance.board_id.clone(), Some(instance_id.clone()))
        }
    };
    let siblings: Vec<&str> = document
        .hardware
        .as_ref()
        .into_iter()
        .flat_map(|hardware| hardware.instances.iter())
        .filter(|instance| instance.board_id == board_id)
        .map(|instance| instance.id.as_str())
        .collect();
    pair_findings(document, board_contours)
        .into_iter()
        .filter(|finding| {
            if !finding.target_ids.contains(&board_id) {
                return false;
            }
            match &selected_instance {
                None => true,
                Some(instance_id) => {
                    finding.target_ids.iter().any(|id| id == instance_id)
                        || !finding
                            .target_ids
                            .iter()
                            .any(|id| siblings.iter().any(|sibling| sibling == id))
                }
            }
        })
        .collect()
}

/// Fit findings recomputed from the accepted pair state.
///
/// For every `Linked` feature the visible geometry each half shows is checked against
/// that half's accepted outline and against the features that half owns locally. A
/// feature whose reflected placement leaves the destination board, or lands on a
/// local feature, is retained exactly as placed - never relocated, snapped or
/// unlinked - and reported with the pair, instance, feature and board identities so
/// the user can find it. A linked closure mount outside its board is a fabricated-drill
/// violation (`Pcb`), so it also blocks that board's manufacturing export; a
/// Case-only clash leaves every board's PCB export alone.
pub fn pair_findings(document: &ProjectDoc, board_contours: &[BoardContours]) -> Vec<Finding> {
    let Some(hardware) = document.hardware.as_ref() else {
        return Vec::new();
    };
    let mut findings = Vec::new();
    for pair in &hardware.pairs {
        for feature in &pair.features {
            for member in &feature.members {
                if member.state != MechanicalFeatureState::Linked {
                    continue;
                }
                let Some(instance) = hardware
                    .instances
                    .iter()
                    .find(|instance| instance.id == member.instance_id)
                else {
                    continue;
                };
                let Some(value) = visible_linked_value(pair, feature, &member.instance_id) else {
                    continue;
                };
                let contours = destination_contours(board_contours, instance);
                // A gasket anchor is resolved on the author's contours first, so its
                // placement finding is stated by that resolution, not from the raw
                // fraction here. Linked case openings (e.g. USB/TRRS ports) intentionally
                // cross the board outline to cut the case wall.
                let Some(point) = value_point(&value) else {
                    continue;
                };
                let outside = !contours.is_empty()
                    && match &value {
                        MechanicalFeatureValue::Mount { mount } => {
                            let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0;
                            !disk_within_contours(point, radius, &contours)
                        }
                        MechanicalFeatureValue::ClosureMount { closure } => {
                            !disk_within_contours(
                                point,
                                closure.mount.hole_diameter / 2.0,
                                &contours,
                            )
                        }
                        MechanicalFeatureValue::Opening { opening } => {
                            let wall_margin =
                                instance.mechanical.as_ref().map_or(5.0, |c| {
                                    c.wall_thickness.max(0.0) + c.clearance.max(0.0)
                                }) + 1.0;
                            let pts = opening.points();
                            !contours.iter().filter(|c| !c.hole).any(|outer| {
                                overlaps(&pts, &outer.points)
                                    || crate::geometry2d::ring_distance(&pts, &outer.points)
                                        <= wall_margin
                            })
                        }
                        MechanicalFeatureValue::GasketSupport { .. }
                        | MechanicalFeatureValue::MagneticRail { .. } => false,
                    };
                let conflicts = local_conflict(&value, instance, pair, None);
                let subject = match feature.kind {
                    MechanicalFeatureKind::Mount => "mount",
                    MechanicalFeatureKind::ClosureMount => "closure mount",
                    MechanicalFeatureKind::Opening => "opening",
                    MechanicalFeatureKind::GasketSupport => "gasket support",
                    MechanicalFeatureKind::MagneticRail => "magnetic rail",
                };
                if outside {
                    let scope = if feature.kind == MechanicalFeatureKind::ClosureMount {
                        Scope::Pcb
                    } else {
                        Scope::Case
                    };
                    // The refusal says the feature is linked and which half authored it, so the
                    // user knows where to reflect the hardware or make an exception.
                    let author = hardware
                        .instances
                        .iter()
                        .find(|entry| entry.id == feature.author)
                        .map_or(feature.author.as_str(), |entry| entry.name.as_str());
                    findings.push(pair_finding(
                        pair,
                        instance,
                        feature,
                        &member.instance_id,
                        scope,
                        format!(
                            "The linked {subject} at ({:.2}, {:.2}), authored by \"{author}\", lies outside this half's board outline.",
                            point.x, point.y
                        ),
                    ));
                } else if let Some(other) = conflicts {
                    findings.push(pair_finding(
                        pair,
                        instance,
                        feature,
                        &member.instance_id,
                        Scope::Case,
                        format!(
                            "The linked {subject} at ({:.2}, {:.2}) overlaps this half's local feature {other}.",
                            point.x, point.y
                        ),
                    ));
                }
            }
        }
    }
    findings
}

pub fn pair_finding(
    pair: &MechanicalMirrorPair,
    instance: &PhysicalBoardInstance,
    feature: &MechanicalFeature,
    instance_id: &str,
    scope: Scope,
    message: String,
) -> Finding {
    Finding {
        id: format!(
            "mechanical:pair:{}:{}:{}:fit",
            pair.id, instance_id, feature.id
        ),
        severity: Severity::Error,
        scope,
        message,
        target_ids: vec![
            instance.board_id.clone(),
            instance_id.to_string(),
            feature.id.clone(),
        ],
    }
}

/// The destination half's accepted contours, mirrored for a flipped instance.
pub fn destination_contours(
    board_contours: &[BoardContours],
    instance: &PhysicalBoardInstance,
) -> Vec<Contour> {
    let declared = declared_contours(board_contours, &instance.board_id);
    if instance.flipped {
        mirror_contours(declared)
    } else {
        declared
    }
}

/// One half's visible geometry for a linked feature, or `None` when it is not linked.
pub fn visible_linked_value(
    pair: &MechanicalMirrorPair,
    feature: &MechanicalFeature,
    instance_id: &str,
) -> Option<MechanicalFeatureValue> {
    if feature.author == instance_id {
        return Some(feature.value.clone());
    }
    super::super::features::counterpart(pair, feature, &feature.author)
        .ok()
        .flatten()
        .map(|derived| derived.value)
}

/// A linked feature's representative point in its destination frame.
///
/// `None` for a gasket support, whose placement only exists once its anchor has been
/// resolved on the author's contours.
pub fn value_point(value: &MechanicalFeatureValue) -> Option<Vec2> {
    match value {
        MechanicalFeatureValue::Mount { mount } => Some(mount.at),
        MechanicalFeatureValue::ClosureMount { closure } => Some(closure.mount.at),
        MechanicalFeatureValue::Opening { opening } => {
            let count = opening.vertices.len().max(1) as f64;
            Some(
                opening
                    .vertices
                    .iter()
                    .fold(Vec2 { x: 0.0, y: 0.0 }, |sum, vertex| Vec2 {
                        x: sum.x + vertex.point.x / count,
                        y: sum.y + vertex.point.y / count,
                    }),
            )
        }
        MechanicalFeatureValue::GasketSupport { .. }
        | MechanicalFeatureValue::MagneticRail { .. } => None,
    }
}

/// A linked mount/closure mount's radius, or zero for other feature kinds.
pub fn value_radius(value: &MechanicalFeatureValue) -> f64 {
    match value {
        MechanicalFeatureValue::Mount { mount }
        | MechanicalFeatureValue::ClosureMount {
            closure: ClosureMount { mount, .. },
        } => mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0,
        _ => 0.0,
    }
}

fn disk_within_contours(at: Vec2, radius: f64, contours: &[Contour]) -> bool {
    inside_outline(at, contours)
        && contours.iter().all(|ring| {
            ring.points
                .iter()
                .zip(ring.points.iter().cycle().skip(1))
                .all(|(&a, &b)| point_segment_distance(at, a, b) >= radius)
        })
}

fn disk_overlaps_polygon(at: Vec2, radius: f64, points: &[Vec2]) -> bool {
    boardstudio_contracts::polygon_contains(points, at)
        || points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .any(|(&a, &b)| point_segment_distance(at, a, b) < radius)
}

enum Footprint<'a> {
    Disk(Vec2, f64),
    Polygon(&'a [Vec2]),
}

impl Footprint<'_> {
    fn overlaps(&self, other: &Footprint<'_>) -> bool {
        match (self, other) {
            (Footprint::Disk(a, ar), Footprint::Disk(b, br)) => distance(*a, *b) < ar + br,
            (Footprint::Disk(at, radius), Footprint::Polygon(points))
            | (Footprint::Polygon(points), Footprint::Disk(at, radius)) => {
                disk_overlaps_polygon(*at, *radius, points)
            }
            (Footprint::Polygon(a), Footprint::Polygon(b)) => overlaps(a, b),
        }
    }
}

/// The local feature a linked feature overlaps on its destination half.
pub fn local_conflict(
    value: &MechanicalFeatureValue,
    instance: &PhysicalBoardInstance,
    pair: &MechanicalMirrorPair,
    resolved_pad: Option<&[Vec2]>,
) -> Option<String> {
    let opening_points;
    let footprint = match value {
        MechanicalFeatureValue::Mount { mount }
        | MechanicalFeatureValue::ClosureMount {
            closure: ClosureMount { mount, .. },
        } => Footprint::Disk(mount.at, value_radius(value)),
        MechanicalFeatureValue::Opening { opening } => {
            opening_points = opening.points();
            Footprint::Polygon(&opening_points)
        }
        MechanicalFeatureValue::GasketSupport { .. }
        | MechanicalFeatureValue::MagneticRail { .. } => Footprint::Polygon(resolved_pad?),
    };
    let configuration = instance.mechanical.as_ref()?;
    let local = |id: &str| {
        !pair
            .features
            .iter()
            .flat_map(|feature| &feature.members)
            .any(|member| {
                member.instance_id == instance.id
                    && member.feature_id == id
                    && member.state != MechanicalFeatureState::Local
            })
    };
    for other in configuration
        .mounts
        .iter()
        .chain(configuration.active_closure_mounts().map(|closure| &closure.mount))
    {
        let radius = other.boss_diameter.unwrap_or(other.hole_diameter) / 2.0;
        if local(&other.id) && footprint.overlaps(&Footprint::Disk(other.at, radius)) {
            return Some(other.id.clone());
        }
    }
    if matches!(value, MechanicalFeatureValue::Opening { .. }) {
        return None;
    }
    configuration
        .openings
        .iter()
        .flatten()
        .find(|opening| {
            local(&opening.id) && footprint.overlaps(&Footprint::Polygon(&opening.points()))
        })
        .map(|opening| opening.id.clone())
}
