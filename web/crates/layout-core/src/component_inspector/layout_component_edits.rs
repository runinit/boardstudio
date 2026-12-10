//! Resolver builders and logical keys for the Layout Component Inspector.
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution};
use boardstudio_model::model::{
    CompanionPlacementTarget, Constraint, ConstraintEndpoint, ConstraintRelation, EditOperation,
    Follow, MirroredCompanionMode, MirroredCompanionTweak, OffsetAxes, Part, PartAnchorValueChange,
    PartOutline, Position, ProjectDoc, Vec2,
};

use crate::component_offset::LayoutConstraintValues;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentPositionAxis {
    X,
    Y,
}

fn commit(command: EditOperation, target_ids: Vec<String>) -> Resolution {
    Resolution::submit(target_ids, command)
}

/// The constraint driving `part_id`, or the shared verification failure.
fn driving_constraint<'a>(
    document: &'a ProjectDoc,
    part_id: &str,
) -> Result<Option<&'a Constraint>, &'static str> {
    document
        .constraint_driving_part(part_id)
        .map_err(|_| "The saved placement relationship could not be verified.")
}

/// `Some(Retire)` when a saved constraint drives the part: the typed value would be
/// overwritten, so every guarded edit shares this refusal.
fn driven_retire(document: &ProjectDoc, part_id: &str) -> Option<Resolution> {
    match driving_constraint(document, part_id) {
        Ok(Some(_)) => Some(Resolution::Retire(
            "This part is driven by a relationship.".into(),
        )),
        Ok(None) => None,
        Err(message) => Some(Resolution::Retire(message.into())),
    }
}

fn part_of<'a>(document: &'a ProjectDoc, part_id: &str) -> Option<&'a Part> {
    document.parts.iter().find(|part| part.id == part_id)
}

fn board_of<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> Option<&'a boardstudio_model::model::Board> {
    document.boards.iter().find(|board| board.id == board_id)
}

/// A part is ineligible for direct positioning when it is locked or a saved constraint
/// on its board drives it (the relationship would overwrite any typed value).
fn position_ineligible_reason(
    document: &ProjectDoc,
    board_id: &str,
    part_id: &str,
) -> Option<&'static str> {
    let part = part_of(document, part_id)?;
    if part.locked == Some(true) {
        return Some("This part is locked.");
    }
    if board_of(document, board_id).is_none() {
        return Some("The board is unavailable.");
    }
    match driving_constraint(document, part_id) {
        Ok(Some(_)) => Some("This part is driven by a relationship."),
        Ok(None) => None,
        Err(message) => Some(message),
    }
}

/// Resolve a position edit: set one axis of the anchor part and translate the rest of
/// the selection by the same delta, from the accepted positions at execution time.
pub fn position_resolver(
    part_id: String,
    selected_part_ids: Vec<String>,
    board_id: String,
    axis: ComponentPositionAxis,
    value: f64,
) -> EditResolver {
    EditResolver::new(
        "layout-inspector-position",
        move |accepted: &AcceptedSnapshot| {
            let document = &accepted.document;
            let Some(part) = part_of(document, &part_id) else {
                return Resolution::Retire("The selected part no longer exists.".into());
            };
            if let Some(reason) = position_ineligible_reason(document, &board_id, &part_id) {
                return Resolution::Retire(reason.into());
            }
            if selected_part_ids.first() != Some(&part_id) {
                return Resolution::Retire(
                    "The selection changed before this edit ran; the position was not changed."
                        .into(),
                );
            }
            let Some(board) = board_of(document, &board_id) else {
                return Resolution::Retire("The board no longer exists.".into());
            };
            let Some(selected_parts) = selected_part_ids
                .iter()
                .filter(|selected_id| board.part_ids.contains(selected_id))
                .map(|selected_id| part_of(document, selected_id))
                .collect::<Option<Vec<_>>>()
                .filter(|parts| parts.len() == selected_part_ids.len())
            else {
                return Resolution::Retire(
                    "A selected part no longer exists; the position was not changed.".into(),
                );
            };
            // Ticket 13: typed positions are board-space, so an anchored part
            // edits from its evaluated pose while a detached part edits from
            // its stored half-frame pose.
            let base = if part.anchor.is_some() {
                boardstudio_core_kernel::matrix::layout::evaluated_part_pose(document, part).at
            } else {
                part.pose.at
            };
            let mut at = base;
            match axis {
                ComponentPositionAxis::X => at.x = value,
                ComponentPositionAxis::Y => at.y = value,
            }
            if at == base {
                return Resolution::Unchanged;
            }
            let delta = Vec2 {
                x: at.x - base.x,
                y: at.y - base.y,
            };
            let positions = selected_parts
                .into_iter()
                .map(|selected| {
                    let board_at = boardstudio_core_kernel::matrix::layout::evaluated_part_pose(
                        document, selected,
                    )
                    .at;
                    Position {
                        id: selected.id.clone(),
                        at: Vec2 {
                            x: board_at.x + delta.x,
                            y: board_at.y + delta.y,
                        },
                    }
                })
                .collect();
            commit(
                EditOperation::MoveParts { positions },
                selected_part_ids.clone(),
            )
        },
    )
}

/// Resolve an assign-layout edit against the accepted document at execution time. The
/// replacement document is cloned from the snapshot the resolver receives, so a queued
/// assign never reverts edits accepted after it was committed.
pub fn assign_layout_resolver(
    part_id: String,
    board_id: String,
    layout_id: Option<String>,
) -> EditResolver {
    EditResolver::new(
        "layout-inspector-layout",
        move |accepted: &AcceptedSnapshot| {
            let document = &accepted.document;
            let Some(_) = part_of(document, &part_id) else {
                return Resolution::Retire("The selected part no longer exists.".into());
            };
            let Some(board) = board_of(document, &board_id) else {
                return Resolution::Retire("The board no longer exists.".into());
            };
            if let Some(layout_id) = layout_id.as_ref()
                && !document
                    .layouts
                    .iter()
                    .any(|layout| layout.id == *layout_id && layout.board_id == board.id)
            {
                return Resolution::Retire("The layout no longer exists.".into());
            }
            let current_layout = document
                .layouts
                .iter()
                .find(|layout| layout.board_id == board.id && layout.part_ids.contains(&part_id));
            if current_layout.map(|layout| layout.id.as_str()) == layout_id.as_deref() {
                return Resolution::Unchanged;
            }
            let mut replacement = document.as_ref().clone();
            for layout in &mut replacement.layouts {
                if layout.board_id == board.id {
                    layout.part_ids.retain(|member_id| member_id != &part_id);
                }
            }
            if let Some(layout_id) = layout_id.as_ref()
                && let Some(layout) = replacement
                    .layouts
                    .iter_mut()
                    .find(|layout| layout.id == *layout_id && layout.board_id == board.id)
            {
                layout.part_ids.push(part_id.clone());
            }
            let mut target_ids = vec![part_id.clone()];
            if let Some(layout_id) = layout_id.clone() {
                target_ids.push(layout_id);
            }
            commit(
                EditOperation::ReplaceDocument {
                    document: Box::new(replacement),
                },
                target_ids,
            )
        },
    )
}

/// Resolve an outline edit against the accepted document at execution time.
pub fn outline_resolver(part_id: String, outline: PartOutline) -> EditResolver {
    EditResolver::new(
        "layout-inspector-outline",
        move |accepted: &AcceptedSnapshot| {
            let document = &accepted.document;
            if part_of(document, &part_id).is_none() {
                return Resolution::Retire("The selected part no longer exists.".into());
            }
            if part_of(document, &part_id).and_then(|part| part.outline.as_ref()) == Some(&outline)
            {
                return Resolution::Unchanged;
            }
            let mut replacement = document.as_ref().clone();
            let Some(part) = replacement.parts.iter_mut().find(|part| part.id == part_id) else {
                return Resolution::Retire("The selected part no longer exists.".into());
            };
            part.outline = Some(outline.clone());
            commit(
                EditOperation::ReplaceDocument {
                    document: Box::new(replacement),
                },
                vec![part_id.clone()],
            )
        },
    )
}

/// Resolve a constraint edit: reuse the existing constraint's id when one already
/// drives the part on this board, otherwise seed a fresh id.
pub fn constraint_resolver(
    part_id: String,
    board_id: String,
    source_part_id: String,
    values: LayoutConstraintValues,
    id_seed: u64,
) -> EditResolver {
    EditResolver::new(
        "layout-inspector-constraint",
        move |accepted: &AcceptedSnapshot| {
            let document = &accepted.document;
            let Some(_) = part_of(document, &part_id) else {
                return Resolution::Retire("The selected part no longer exists.".into());
            };
            let Some(board) = board_of(document, &board_id) else {
                return Resolution::Retire("The board no longer exists.".into());
            };
            let existing = match driving_constraint(document, &part_id) {
                Ok(existing) => existing,
                Err(message) => return Resolution::Retire(message.into()),
            };
            let source_is_existing_endpoint = existing.is_some_and(|constraint| match constraint {
                Constraint::Framed { source, .. } => match source {
                    ConstraintEndpoint::Part { part_id } => part_id == &source_part_id,
                    ConstraintEndpoint::LinkedMirror { mirror_part_id, .. } => {
                        mirror_part_id == &source_part_id
                    }
                },
                _ => false,
            });
            if source_part_id == part_id
                || (!source_is_existing_endpoint
                    && !board.part_ids.iter().any(|id| id == &source_part_id))
                || part_of(document, &source_part_id).is_none()
            {
                return Resolution::Retire(
                    "The constraint source is no longer available on this board.".into(),
                );
            }
            let constraint_id = existing
                .map(|constraint| constraint.id().to_owned())
                .unwrap_or_else(|| format!("layout-component-constraint-{id_seed}"));
            let framed_endpoints = existing.and_then(|constraint| match constraint {
                Constraint::Framed { source, target, .. } => Some((source.clone(), target.clone())),
                _ => None,
            });
            let typed_relation = match &values {
                LayoutConstraintValues::Framed { relation } => relation.clone(),
                LayoutConstraintValues::Offset { offset, rotation } => ConstraintRelation::Offset {
                    offset: *offset,
                    rotation: *rotation,
                },
                LayoutConstraintValues::PartOffset { offset, rotation } => {
                    ConstraintRelation::PartOffset {
                        offset: *offset,
                        rotation: *rotation,
                    }
                }
                LayoutConstraintValues::Mirror { axis, coordinate } => match axis {
                    boardstudio_model::model::MirrorAxis::Vertical => {
                        ConstraintRelation::MirrorLine {
                            at: Vec2 {
                                x: *coordinate,
                                y: 0.0,
                            },
                            angle: 90.0,
                        }
                    }
                    boardstudio_model::model::MirrorAxis::Horizontal => {
                        ConstraintRelation::MirrorLine {
                            at: Vec2 {
                                x: 0.0,
                                y: *coordinate,
                            },
                            angle: 0.0,
                        }
                    }
                },
            };
            let constraint = if matches!(&values, LayoutConstraintValues::Framed { .. })
                || framed_endpoints.is_some()
            {
                let (source, target) = framed_endpoints
                    .map(|(source, target)| {
                        let source_visible_id = match &source {
                            ConstraintEndpoint::Part { part_id } => part_id.as_str(),
                            ConstraintEndpoint::LinkedMirror { mirror_part_id, .. } => {
                                mirror_part_id.as_str()
                            }
                        };
                        let source = if source_visible_id == source_part_id {
                            source
                        } else {
                            ConstraintEndpoint::Part {
                                part_id: source_part_id.clone(),
                            }
                        };
                        (source, target)
                    })
                    .unwrap_or_else(|| {
                        (
                            ConstraintEndpoint::Part {
                                part_id: source_part_id.clone(),
                            },
                            ConstraintEndpoint::Part {
                                part_id: part_id.clone(),
                            },
                        )
                    });
                Constraint::Framed {
                    id: constraint_id,
                    source,
                    target,
                    relation: typed_relation,
                }
            } else {
                match &values {
                    LayoutConstraintValues::Offset { offset, rotation } => Constraint::offset(
                        OffsetAxes::Board,
                        constraint_id,
                        source_part_id.clone(),
                        part_id.clone(),
                        *offset,
                        *rotation,
                    ),
                    LayoutConstraintValues::PartOffset { offset, rotation } => Constraint::offset(
                        OffsetAxes::Part,
                        constraint_id,
                        source_part_id.clone(),
                        part_id.clone(),
                        *offset,
                        *rotation,
                    ),
                    LayoutConstraintValues::Mirror { axis, coordinate } => Constraint::Mirror {
                        id: constraint_id,
                        source_part_id: source_part_id.clone(),
                        target_part_id: part_id.clone(),
                        axis: axis.clone(),
                        coordinate: *coordinate,
                    },
                    LayoutConstraintValues::Framed { .. } => {
                        return Resolution::Retire(
                            "The typed relationship could not be created.".into(),
                        );
                    }
                }
            };
            if document.constraints.contains(&constraint) {
                return Resolution::Unchanged;
            }
            let mut target_ids = vec![constraint.id().to_owned(), part_id.clone()];
            if !target_ids.iter().any(|id| id == constraint.source()) {
                target_ids.push(constraint.source().to_owned());
            }
            commit(EditOperation::SetConstraint { constraint }, target_ids)
        },
    )
}

/// Resolve a change of axes on a saved offset constraint: the constraint must still drive the
/// part, and a mirror has no axes to change. Core moves no part.
pub fn offset_axes_resolver(
    part_id: String,
    constraint_id: String,
    to: OffsetAxes,
) -> EditResolver {
    EditResolver::new(
        "layout-inspector-offset-axes",
        move |accepted: &AcceptedSnapshot| {
            let document = &accepted.document;
            let constraint = match driving_constraint(document, &part_id) {
                Ok(Some(constraint)) if constraint.id() == constraint_id => constraint,
                Ok(_) => {
                    return Resolution::Retire("The constraint no longer drives this part.".into());
                }
                Err(message) => return Resolution::Retire(message.into()),
            };
            if let Constraint::Framed {
                id,
                source,
                target,
                relation,
            } = constraint
            {
                let (offset, rotation) = match relation {
                    ConstraintRelation::Offset { offset, rotation }
                    | ConstraintRelation::PartOffset { offset, rotation } => (*offset, *rotation),
                    ConstraintRelation::MirrorLine { .. } => {
                        return Resolution::Retire("A mirror line has no offset axes.".into());
                    }
                };
                let relation = match to {
                    OffsetAxes::Board => ConstraintRelation::Offset { offset, rotation },
                    OffsetAxes::Part => ConstraintRelation::PartOffset { offset, rotation },
                };
                let replacement = Constraint::Framed {
                    id: id.clone(),
                    source: source.clone(),
                    target: target.clone(),
                    relation,
                };
                if replacement == *constraint {
                    return Resolution::Unchanged;
                }
                return commit(
                    EditOperation::SetConstraint {
                        constraint: replacement,
                    },
                    vec![constraint_id.clone(), part_id.clone()],
                );
            }
            match constraint.offset_axes() {
                Some(axes) if axes == to => return Resolution::Unchanged,
                Some(_) => {}
                None => {
                    return Resolution::Retire("A mirror constraint has no offset axes.".into());
                }
            }
            commit(
                EditOperation::ConvertOffsetConstraint {
                    constraint_id: constraint_id.clone(),
                    to,
                },
                vec![constraint_id.clone(), part_id.clone()],
            )
        },
    )
}

/// Resolve a constraint removal: the constraint must still drive the part.
pub fn remove_constraint_resolver(part_id: String, constraint_id: String) -> EditResolver {
    EditResolver::new(
        "layout-inspector-remove-constraint",
        move |accepted: &AcceptedSnapshot| {
            let document = &accepted.document;
            if part_of(document, &part_id).is_none() {
                return Resolution::Retire("The selected part no longer exists.".into());
            }
            match driving_constraint(document, &part_id) {
                Ok(Some(constraint)) if constraint.id() == constraint_id => {}
                Ok(_) => return Resolution::Retire("The relationship no longer exists.".into()),
                Err(message) => return Resolution::Retire(message.into()),
            }
            commit(
                EditOperation::RemoveConstraint {
                    id: constraint_id.clone(),
                },
                vec![constraint_id.clone(), part_id.clone()],
            )
        },
    )
}

pub use super::mirrored_half_state_resolver;

/// Resolve an independent part's "Mirror on both halves" toggle against the
/// accepted Part correspondence: one Undo entry per flip via SetMirroredPart.
pub fn part_mirror_resolver(part_id: String, mirrored: bool) -> EditResolver {
    EditResolver::new("layout-part-mirror", move |accepted: &AcceptedSnapshot| {
        if part_of(&accepted.document, &part_id).is_none() {
            return Resolution::Retire("The part no longer exists.".into());
        }
        Resolution::submit(
            vec![part_id.clone()],
            EditOperation::SetMirroredPart {
                part_id: part_id.clone(),
                mirrored,
            },
        )
    })
}

/// Ticket 13: the shared guard for part anchor edits: the part still exists
/// and still carries an anchor (Pick also anchors a detached part, so it
/// skips the anchor check).
fn anchor_guard(
    accepted: &AcceptedSnapshot,
    part_id: &str,
    needs_anchor: bool,
) -> Option<Resolution> {
    let document = &accepted.document;
    let Some(part) = part_of(document, part_id) else {
        return Some(Resolution::Retire("The part no longer exists.".into()));
    };
    if part.locked == Some(true) {
        return Some(Resolution::Retire("This part is locked.".into()));
    }
    if needs_anchor && part.anchor.is_none() {
        return Some(Resolution::Retire("The part is no longer anchored.".into()));
    }
    driven_retire(document, part_id)
}

/// Ticket 13: edit one carried or local anchor value in one Undo entry via
/// SetPartAnchorValues.
pub fn part_anchor_value_resolver(part_id: String, change: PartAnchorValueChange) -> EditResolver {
    EditResolver::new(
        "layout-part-anchor-value",
        move |accepted: &AcceptedSnapshot| {
            if let Some(resolution) = anchor_guard(accepted, &part_id, true) {
                return resolution;
            }
            commit(
                EditOperation::SetPartAnchorValues {
                    part_id: part_id.clone(),
                    change: change.clone(),
                },
                vec![part_id.clone()],
            )
        },
    )
}

/// Ticket 13: change the Follow subset in one Undo entry via
/// SetPartAnchorFollow, keeping the pose.
pub fn part_anchor_follow_resolver(part_id: String, follow: Follow) -> EditResolver {
    EditResolver::new(
        "layout-part-anchor-follow",
        move |accepted: &AcceptedSnapshot| {
            if let Some(resolution) = anchor_guard(accepted, &part_id, true) {
                return resolution;
            }
            commit(
                EditOperation::SetPartAnchorFollow {
                    part_id: part_id.clone(),
                    follow,
                },
                vec![part_id.clone()],
            )
        },
    )
}

/// Ticket 13, retarget rule 04: retarget the anchor key (or anchor a
/// detached part) in one Undo entry via SetPartAnchor. The stored values
/// ride along, so the part moves to the fresh placement from the new key.
pub fn part_anchor_pick_resolver(
    part_id: String,
    matrix_id: String,
    row: u32,
    column: u32,
    follow: Follow,
) -> EditResolver {
    EditResolver::new(
        "layout-part-anchor-pick",
        move |accepted: &AcceptedSnapshot| {
            if let Some(resolution) = anchor_guard(accepted, &part_id, false) {
                return resolution;
            }
            commit(
                EditOperation::SetPartAnchor {
                    part_id: part_id.clone(),
                    anchor: boardstudio_model::model::PartAnchor {
                        matrix_id: matrix_id.clone(),
                        row,
                        column,
                        follow,
                        spread: 0.0,
                        stagger: 0.0,
                        splay: 0.0,
                        offset: Vec2::default(),
                        rotation: 0.0,
                        edge: None,
                    },
                },
                vec![part_id.clone()],
            )
        },
    )
}

/// Ticket 13: detach the anchor in one Undo entry via DetachPartAnchor,
/// keeping the pose.
pub fn part_anchor_detach_resolver(part_id: String) -> EditResolver {
    EditResolver::new(
        "layout-part-anchor-detach",
        move |accepted: &AcceptedSnapshot| {
            if let Some(resolution) = anchor_guard(accepted, &part_id, true) {
                return resolution;
            }
            commit(
                EditOperation::DetachPartAnchor {
                    part_id: part_id.clone(),
                },
                vec![part_id.clone()],
            )
        },
    )
}

pub fn companion_placement_resolver(
    pair_id: String,
    targets: Vec<CompanionPlacementTarget>,
    mode: MirroredCompanionMode,
    tweak: Option<MirroredCompanionTweak>,
) -> EditResolver {
    EditResolver::new(
        "layout-companion-placement",
        move |accepted: &AcceptedSnapshot| {
            let pairs: Vec<_> = accepted
                .document
                .mirrored_pairs
                .iter()
                .filter(|pair| pair.id == pair_id)
                .collect();
            if pairs.len() != 1 {
                return Resolution::Retire("The mirrored pair is unavailable or ambiguous.".into());
            }
            if targets.is_empty() {
                return Resolution::Retire(
                    "No companion placement targets remain selected.".into(),
                );
            }
            let mut target_ids = vec![pair_id.clone()];
            for target in &targets {
                let id = match target {
                    CompanionPlacementTarget::Pair => None,
                    CompanionPlacementTarget::Item { mirror_id, .. } => Some(mirror_id),
                    CompanionPlacementTarget::Row { matrix_id, .. }
                    | CompanionPlacementTarget::Column { matrix_id, .. }
                    | CompanionPlacementTarget::Matrix { matrix_id } => Some(matrix_id),
                };
                if let Some(id) = id
                    && !target_ids.contains(id)
                {
                    target_ids.push(id.clone());
                }
            }
            Resolution::submit(
                target_ids,
                EditOperation::SetCompanionPlacement {
                    pair_id: pair_id.clone(),
                    targets: targets.clone(),
                    mode,
                    tweak,
                },
            )
        },
    )
}

/// Resolve a keyboard nudge: a delta intent. Each part's accepted position moves by the
/// step when the edit runs, so repeated presses queued behind each other compose. A part
/// that is gone, locked or relationship-driven by then retires the nudge.
pub fn nudge_resolver(part_ids: Vec<String>, board_id: String, delta: Vec2) -> EditResolver {
    EditResolver::new("layout-nudge", move |accepted: &AcceptedSnapshot| {
        let document = &accepted.document;
        let mut positions = Vec::with_capacity(part_ids.len());
        for part_id in &part_ids {
            let Some(part) = part_of(document, part_id) else {
                return Resolution::Retire("The selected part no longer exists.".into());
            };
            if let Some(reason) = position_ineligible_reason(document, &board_id, part_id) {
                return Resolution::Retire(reason.into());
            }
            positions.push(Position {
                id: part.id.clone(),
                at: Vec2 {
                    x: part.pose.at.x + delta.x,
                    y: part.pose.at.y + delta.y,
                },
            });
        }
        commit(EditOperation::MoveParts { positions }, part_ids.clone())
    })
}

/// Resolve only the coordinates edited in the old Inspector, translating the selection
/// from its first part. Keep the preview transaction when replacing the preview.
pub fn commit_position_resolver(
    part_ids: Vec<String>,
    board_id: String,
    x: Option<f64>,
    y: Option<f64>,
    transaction_id: String,
) -> EditResolver {
    EditResolver::new("layout-old-position", move |accepted: &AcceptedSnapshot| {
        let document = &accepted.document;
        let Some(anchor) = part_ids.first().and_then(|id| part_of(document, id)) else {
            return Resolution::Retire("The selected part no longer exists.".into());
        };
        let Some(board) = board_of(document, &board_id) else {
            return Resolution::Retire("The board no longer exists.".into());
        };
        let delta = Vec2 {
            x: x.map_or(0.0, |value| value - anchor.pose.at.x),
            y: y.map_or(0.0, |value| value - anchor.pose.at.y),
        };
        let mut positions = Vec::with_capacity(part_ids.len());
        for id in &part_ids {
            let Some(part) = part_of(document, id).filter(|_| board.part_ids.contains(id)) else {
                return Resolution::Retire(
                    "A selected part no longer belongs to this board.".into(),
                );
            };
            if let Some(reason) = position_ineligible_reason(document, &board_id, id) {
                return Resolution::Retire(reason.into());
            }
            positions.push(Position {
                id: id.clone(),
                at: Vec2 {
                    x: part.pose.at.x + delta.x,
                    y: part.pose.at.y + delta.y,
                },
            });
        }
        if delta == Vec2::default() {
            return Resolution::Unchanged;
        }
        Resolution::submit_with_transaction_id(
            part_ids.clone(),
            transaction_id.clone(),
            EditOperation::MoveParts { positions },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};
    use std::sync::Arc;

    fn snapshot(document: ProjectDoc) -> AcceptedSnapshot {
        AcceptedSnapshot {
            session_epoch: SessionEpoch(1),
            token: SnapshotToken(1),
            scene: empty_scene(document.revision),
            document: Arc::new(document),
        }
    }

    fn two_parts() -> ProjectDoc {
        TestDoc::new("edits")
            .board("board", &["a", "b"])
            .part("a", 0.0, 0.0)
            .part("b", 40.0, 0.0)
            .build()
    }

    fn moved(resolution: Resolution) -> Vec<(String, Vec2)> {
        let Resolution::Submit(command) = resolution else {
            panic!("expected a submitted edit, got {resolution:?}")
        };
        let EditOperation::MoveParts { positions } = command.operation else {
            panic!("expected MoveParts")
        };
        positions.into_iter().map(|p| (p.id, p.at)).collect()
    }

    fn retired(resolution: Resolution) -> bool {
        matches!(resolution, Resolution::Retire(_))
    }

    #[test]
    fn position_edits_set_one_axis_and_translate_the_whole_selection_by_the_same_delta() {
        let snapshot = snapshot(two_parts());
        let edit = |axis, value, selection: &[&str]| {
            position_resolver(
                "a".into(),
                selection.iter().map(|id| (*id).to_owned()).collect(),
                "board".into(),
                axis,
                value,
            )
            .resolve(&snapshot)
        };
        assert_eq!(
            moved(edit(ComponentPositionAxis::X, 5.0, &["a", "b"])),
            [
                ("a".to_owned(), Vec2 { x: 5.0, y: 0.0 }),
                ("b".to_owned(), Vec2 { x: 45.0, y: 0.0 })
            ]
        );
        assert_eq!(
            moved(edit(ComponentPositionAxis::Y, -2.0, &["a"])),
            [("a".to_owned(), Vec2 { x: 0.0, y: -2.0 })]
        );
        assert_eq!(
            edit(ComponentPositionAxis::X, 0.0, &["a"]),
            Resolution::Unchanged
        );
        // The edited part must still lead the selection the user made the edit from.
        assert!(retired(edit(ComponentPositionAxis::X, 5.0, &["b", "a"])));
    }

    #[test]
    fn locked_driven_or_departed_parts_retire_position_nudge_and_commit_edits() {
        let mut locked = two_parts();
        locked.parts[1].locked = Some(true);
        let mut driven = two_parts();
        driven.constraints.push(Constraint::Offset {
            id: "tie".into(),
            source_part_id: "a".into(),
            target_part_id: "b".into(),
            offset: Vec2 { x: 40.0, y: 0.0 },
            rotation: 0.0,
        });
        let mut off_board = two_parts();
        off_board.boards[0].part_ids.retain(|id| id != "b");
        let step = Vec2 { x: 1.0, y: 0.0 };
        for (label, document) in [("locked", locked), ("driven", driven)] {
            let snapshot = snapshot(document);
            let part_ids = || vec!["a".to_owned(), "b".to_owned()];
            assert!(
                retired(nudge_resolver(part_ids(), "board".into(), step).resolve(&snapshot)),
                "{label} part blocks the nudge"
            );
            assert!(
                retired(
                    position_resolver(
                        "b".into(),
                        vec!["b".into()],
                        "board".into(),
                        ComponentPositionAxis::X,
                        1.0
                    )
                    .resolve(&snapshot)
                ),
                "{label} part blocks the typed position"
            );
        }
        let snapshot = snapshot(off_board);
        assert!(retired(
            commit_position_resolver(
                vec!["a".into(), "b".into()],
                "board".into(),
                Some(3.0),
                None,
                "t".into()
            )
            .resolve(&snapshot)
        ));
        assert!(retired(
            nudge_resolver(vec!["gone".into()], "board".into(), step).resolve(&snapshot)
        ));
    }

    #[test]
    fn nudges_and_old_inspector_commits_move_from_the_accepted_positions() {
        let snapshot = snapshot(two_parts());
        let nudged = nudge_resolver(
            vec!["a".into(), "b".into()],
            "board".into(),
            Vec2 { x: 0.5, y: -1.0 },
        )
        .resolve(&snapshot);
        assert_eq!(
            moved(nudged),
            [
                ("a".to_owned(), Vec2 { x: 0.5, y: -1.0 }),
                ("b".to_owned(), Vec2 { x: 40.5, y: -1.0 })
            ]
        );

        let committed = commit_position_resolver(
            vec!["a".into(), "b".into()],
            "board".into(),
            Some(10.0),
            None,
            "preview-1".into(),
        )
        .resolve(&snapshot);
        let Resolution::Submit(command) = &committed else {
            panic!("expected a submitted edit, got {committed:?}")
        };
        assert_eq!(
            command.transaction_id, "preview-1",
            "the preview transaction is kept"
        );
        assert_eq!(
            moved(committed),
            [
                ("a".to_owned(), Vec2 { x: 10.0, y: 0.0 }),
                ("b".to_owned(), Vec2 { x: 50.0, y: 0.0 })
            ]
        );
        assert_eq!(
            commit_position_resolver(
                vec!["a".into()],
                "board".into(),
                Some(0.0),
                Some(0.0),
                "t".into()
            )
            .resolve(&snapshot),
            Resolution::Unchanged
        );
    }

    #[test]
    fn mirror_sync_layout_assignment_and_constraint_removal_check_the_accepted_document() {
        let mut document = two_parts();
        document.layouts = serde_json::from_value(serde_json::json!([
            { "id": "left", "name": "Left", "boardId": "board", "matrixIds": [], "partIds": ["a"] },
            { "id": "right", "name": "Right", "boardId": "board", "matrixIds": [], "partIds": [] }
        ]))
        .expect("layout fixtures");
        document.constraints.push(Constraint::Offset {
            id: "tie".into(),
            source_part_id: "a".into(),
            target_part_id: "b".into(),
            offset: Vec2 { x: 40.0, y: 0.0 },
            rotation: 0.0,
        });
        let snapshot = snapshot(document);

        // The mirror toggle submits one typed flip per call and retires for a vanished part.
        let Resolution::Submit(flip) = part_mirror_resolver("a".into(), true).resolve(&snapshot)
        else {
            panic!("a mirror toggle submits")
        };
        assert_eq!(
            flip.operation,
            EditOperation::SetMirroredPart {
                part_id: "a".into(),
                mirrored: true
            }
        );
        assert!(retired(
            part_mirror_resolver("gone".into(), true).resolve(&snapshot)
        ));

        // Assigning to the layout a part already belongs to changes nothing; another layout rewrites it.
        let assign = |layout: Option<&str>| {
            assign_layout_resolver("a".into(), "board".into(), layout.map(str::to_owned))
                .resolve(&snapshot)
        };
        assert_eq!(assign(Some("left")), Resolution::Unchanged);
        assert!(retired(assign(Some("elsewhere"))));
        let Resolution::Submit(command) = assign(Some("right")) else {
            panic!("moving layouts submits")
        };
        let EditOperation::ReplaceDocument { document } = command.operation else {
            panic!("expected ReplaceDocument")
        };
        assert_eq!(document.layouts[0].part_ids, Vec::<String>::new());
        assert_eq!(document.layouts[1].part_ids, ["a"]);

        // Removing a relationship requires it to still drive the part.
        let Resolution::Submit(removal) =
            remove_constraint_resolver("b".into(), "tie".into()).resolve(&snapshot)
        else {
            panic!("the driving relationship can be removed")
        };
        assert_eq!(
            removal.operation,
            EditOperation::RemoveConstraint { id: "tie".into() }
        );
        assert!(retired(
            remove_constraint_resolver("b".into(), "other".into()).resolve(&snapshot)
        ));
        assert!(retired(
            remove_constraint_resolver("a".into(), "tie".into()).resolve(&snapshot)
        ));
    }
}
