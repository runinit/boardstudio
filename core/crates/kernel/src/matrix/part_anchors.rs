//! Ticket 13: independent parts placed with the column vocabulary.
//!
//! A part carries an optional [`PartAnchor`]: an anchor key with a Follow
//! subset, Spread/Stagger/Splay carried from that anchor, and Offset/Rotation
//! for the part alone. While anchored, the evaluated pose derives from the
//! anchor key's board-space pose, so editing the anchor column or key moves
//! the part without rewriting its stored values:
//!
//! ```text
//! base = A + rot({spread, stagger}, A.r)
//! pose = step({base.x, base.y, A.r + splay}, offset, rotation)
//! ```
//!
//! where `A` is the anchor key pose filtered by Follow (or the half origin
//! for a detached part, which keeps the stored pose instead). Detached parts
//! keep ticket-12 behavior exactly: the stored half-frame pose plus the half
//! offset.
//!
//! Mirror copies share the anchor through a mapped target: the partner
//! anchors to the counterpart key in its own layout with mirrored values
//! (spread, splay, offset.x and rotation negate; stagger and offset.y stay —
//! the matrix relative-negate rule), so each half derives its mirrored pose
//! from its own anchor. A part whose anchor matrix has no counterpart in the
//! partner layout cannot mirror; naming that key for a mirrored part refuses
//! instead of silently retargeting, and the drop/mirror fallback leaves the
//! partner detached at the reflected pose.
//!
//! Readers must keep using [`evaluated`](super::layout::evaluated_part_pose):
//! the stored pose of an anchored part is only refreshed by part ops, so it
//! goes stale when an anchor column or key moves the part.

use super::splay::rotate;
use super::{evaluation, layout, member_id};
use crate::geometry2d::{add, sub};
use crate::model::{
    Follow, MirroredItemKind, Part, PartAnchor, PartAnchorValueChange, Pose2, ProjectDoc, Vec2,
};

fn zero() -> Vec2 {
    Vec2::default()
}

fn transform(pose: Pose2, v: Vec2) -> Vec2 {
    add(pose.at, rotate(v, pose.rotation, zero()))
}

/// The layout homing an independent part, if any.
fn part_layout_id(doc: &ProjectDoc, part_id: &str) -> Option<String> {
    doc.layouts
        .iter()
        .find(|layout| layout.part_ids.iter().any(|id| id == part_id))
        .map(|layout| layout.id.clone())
}

/// The board-space pose of an anchor key. A Local (or explicitly overridden)
/// member holds its final pose while carried fields stay shared, so the part
/// follows that frozen member — it never moves with the gap, which also keeps
/// the spacing search rigid. Otherwise the part follows the evaluated cell,
/// which rides its half through spacing: member stored poses go stale inside
/// the adaptive minimum search, where only the temporary gap moves.
fn anchor_key_pose(doc: &ProjectDoc, anchor: &PartAnchor, layout_id: &str) -> Option<Pose2> {
    let target = doc
        .matrices
        .iter()
        .find(|matrix| matrix.id == anchor.matrix_id)?;
    let layout = doc.layouts.iter().find(|layout| layout.id == layout_id)?;
    if !layout.matrix_ids.contains(&target.id) {
        return None;
    }
    if target.board_id.as_deref() != Some(layout.board_id.as_str()) {
        return None;
    }
    if anchor.row >= target.rows || anchor.column >= target.columns {
        return None;
    }
    let evaluated = evaluation::evaluate(target, doc).ok()?;
    let cell = evaluated
        .cells
        .iter()
        .find(|cell| cell.row == anchor.row as usize && cell.column == anchor.column as usize)?;
    let key_id = member_id(&target.id, anchor.row, anchor.column);
    let frozen = doc
        .parts
        .iter()
        .find(|part| part.id == key_id)
        .filter(|member| {
            layout::exception_state(doc, MirroredItemKind::Part, &member.id)
                == Some(crate::model::MirroredExceptionState::Local)
                || member.properties.as_ref().is_some_and(|properties| {
                    properties.get(super::OVERRIDE) == Some(&serde_json::json!(1))
                })
        });
    let mut pose = match frozen {
        Some(member) => layout::evaluated_part_pose(doc, member),
        None => cell.pose,
    };
    pose.rotation -= evaluation::cell_orientation_offset(target, anchor.row, anchor.column);
    Some(pose)
}

fn filtered(anchor: &PartAnchor, key: Pose2) -> Pose2 {
    Pose2 {
        at: Vec2 {
            x: if anchor.follow.x { key.at.x } else { 0.0 },
            y: if anchor.follow.y { key.at.y } else { 0.0 },
        },
        rotation: if anchor.follow.rotation {
            key.rotation
        } else {
            0.0
        },
    }
}

/// The derived board-space pose of an anchored part, or `None` when detached
/// (or unresolvable). Members and companions never derive: their poses belong
/// to the matrix refresh.
pub fn evaluate(doc: &ProjectDoc, part: &Part) -> Option<Pose2> {
    let anchor = part.anchor.as_ref()?;
    if layout::is_member_or_companion(doc, &part.id) {
        return None;
    }
    // A separately driven part keeps its solver-owned pose: constraints win
    // over the anchor, like they win over a companion's attachment.
    if !doc.constraints.is_empty()
        && doc
            .constraint_driving_part(&part.id)
            .ok()
            .flatten()
            .is_some()
    {
        return None;
    }
    let layout_id = part_layout_id(doc, &part.id)?;
    let key = anchor_key_pose(doc, anchor, &layout_id)?;
    let base_pose = filtered(anchor, key);
    let base = add(
        base_pose.at,
        rotate(
            Vec2 {
                x: anchor.spread,
                y: anchor.stagger,
            },
            base_pose.rotation,
            zero(),
        ),
    );
    let frame = Pose2 {
        at: base,
        rotation: base_pose.rotation + anchor.splay,
    };
    Some(Pose2 {
        at: transform(frame, anchor.offset),
        rotation: frame.rotation + anchor.rotation,
    })
}

/// Solve the carried and local values that realize `board` from `anchor`:
/// the anchor-frame offset becomes Spread/Stagger, Splay and Offset reset,
/// and Rotation absorbs the heading difference. The pose-preserving answer
/// for Follow changes and the drop anchor (Pick keeps the stored values and
/// moves instead).
fn solve_for_pose(anchor: &PartAnchor, key: Pose2, board: Pose2) -> PartAnchor {
    let base = filtered(anchor, key);
    let local = rotate(sub(board.at, base.at), -base.rotation, zero());
    PartAnchor {
        matrix_id: anchor.matrix_id.clone(),
        row: anchor.row,
        column: anchor.column,
        follow: anchor.follow,
        spread: local.x,
        stagger: local.y,
        splay: 0.0,
        offset: zero(),
        rotation: board.rotation - base.rotation,
    }
}

fn finite_anchor(anchor: &PartAnchor) -> bool {
    anchor.spread.is_finite()
        && anchor.stagger.is_finite()
        && anchor.splay.is_finite()
        && anchor.offset.is_finite()
        && anchor.rotation.is_finite()
}

fn ensure_unlocked_independent(doc: &ProjectDoc, part: &Part) -> Result<(), String> {
    let part_id = part.id.as_str();
    if layout::is_member_or_companion(doc, part_id) {
        return Err(format!(
            "Part {part_id} follows its matrix and cannot anchor"
        ));
    }
    if part.locked == Some(true) {
        return Err(format!("Part {part_id} is locked"));
    }
    Ok(())
}

fn ensure_anchorable(doc: &ProjectDoc, part: &Part) -> Result<(), String> {
    ensure_unlocked_independent(doc, part)?;
    if doc.constraint_driving_part(&part.id)?.is_some() {
        return Err(format!(
            "Part {} is driven by a constraint and cannot anchor",
            part.id
        ));
    }
    Ok(())
}

/// Validate an anchor target for an unlocked, undriven independent part homed
/// on a layout, naming a live key in its own layout that no constraint
/// drives. The part need not be in the document yet, so drops validate their
/// preset anchor before insertion. Returns the part's layout id and the
/// anchor key's board-space pose.
pub fn validate_target(
    doc: &ProjectDoc,
    part: &Part,
    anchor: &PartAnchor,
) -> Result<(String, Pose2), String> {
    let part_id = part.id.as_str();
    ensure_anchorable(doc, part)?;
    let layout_id = part_layout_id(doc, part_id)
        .ok_or_else(|| format!("Part {part_id} is not on a layout and cannot anchor"))?;
    let target = doc
        .matrices
        .iter()
        .find(|matrix| matrix.id == anchor.matrix_id)
        .ok_or_else(|| {
            format!(
                "Part {part_id} anchor target {} is missing",
                anchor.matrix_id
            )
        })?;
    let layout = doc
        .layouts
        .iter()
        .find(|layout| layout.id == layout_id)
        .ok_or_else(|| format!("Part {part_id} anchor layout {layout_id} is missing"))?;
    let same_board = target
        .board_id
        .as_deref()
        .is_none_or(|board| board == layout.board_id);
    if !layout.matrix_ids.contains(&target.id) || !same_board {
        return Err(format!(
            "Part {part_id} anchor must stay on the same board and Layout"
        ));
    }
    if anchor.row >= target.rows || anchor.column >= target.columns {
        return Err(format!(
            "Part {part_id} anchor key {} is missing",
            member_id(&target.id, anchor.row, anchor.column)
        ));
    }
    let key_id = member_id(&target.id, anchor.row, anchor.column);
    if doc.constraint_driving_part(&key_id)?.is_some() {
        return Err(format!(
            "Part {part_id} anchor key {key_id} is constraint-driven"
        ));
    }
    let key = anchor_key_pose(doc, anchor, &layout_id)
        .ok_or_else(|| format!("Part {part_id} anchor key {key_id} has no pose"))?;
    Ok((layout_id, key))
}

/// Refresh the stored pose from the evaluated board pose so storage-level
/// readers (clamp sides, mirror reflection, legacy sync) keep working while
/// the anchor owns the placement.
pub fn refresh_stored_pose(doc: &mut ProjectDoc, part_id: &str) {
    let Some(index) = doc.parts.iter().position(|part| part.id == part_id) else {
        return;
    };
    let evaluated = layout::evaluated_part_pose(doc, &doc.parts[index].clone());
    let stored = layout::stored_part_pose(doc, part_id, evaluated);
    doc.parts[index].pose = stored;
}

/// Mirror-map carried and local values across the split axis. Spread, Splay,
/// Offset.x and Rotation negate while Stagger and Offset.y stay (the matrix
/// relative-negate rule); non-controllers gain the shared mirrored-part half
/// turn so anchored copies agree with ticket-12 reflection. An involution.
fn mirror_values(values: &PartAnchor, is_controller: bool) -> PartAnchor {
    PartAnchor {
        matrix_id: values.matrix_id.clone(),
        row: values.row,
        column: values.column,
        follow: values.follow,
        spread: -values.spread,
        stagger: values.stagger,
        splay: -values.splay,
        offset: Vec2 {
            x: -values.offset.x,
            y: values.offset.y,
        },
        rotation: -values.rotation + if is_controller { 0.0 } else { 180.0 },
    }
}

pub fn is_controller_for(doc: &ProjectDoc, part: &Part) -> bool {
    doc.definitions.iter().any(|definition| {
        definition.id == part.definition_id && definition.kind == crate::model::PartKind::Controller
    })
}

/// The counterpart of `matrix_id` in `target_layout_id` through the pair's
/// Matrix correspondences: the mirror record when the target is the mirror
/// side, the source record when it is the source side.
pub fn counterpart_matrix_id(
    doc: &ProjectDoc,
    matrix_id: &str,
    target_layout_id: &str,
) -> Option<String> {
    for layout in &doc.layouts {
        let Some(link) = layout.mirror_link.as_ref() else {
            continue;
        };
        for record in &link.correspondences {
            if record.kind != MirroredItemKind::Matrix {
                continue;
            }
            if layout.id == target_layout_id && record.source_id == matrix_id {
                return Some(record.mirror_id.clone());
            }
            if link.source_id == target_layout_id && record.mirror_id == matrix_id {
                return Some(record.source_id.clone());
            }
        }
    }
    None
}

/// Map an authority (source-layout) anchor onto the partner layout: the
/// target becomes the counterpart matrix and the values mirror. `None` when
/// the anchor matrix has no counterpart there.
pub fn map_anchor_for_mirror(
    doc: &ProjectDoc,
    anchor: &PartAnchor,
    partner_layout_id: &str,
    is_controller: bool,
) -> Option<PartAnchor> {
    let matrix_id = counterpart_matrix_id(doc, &anchor.matrix_id, partner_layout_id)?;
    let mut mapped = mirror_values(anchor, is_controller);
    mapped.matrix_id = matrix_id;
    Some(mapped)
}

/// Write an anchor for the edited copy and fan it out to its mirror partner:
/// the source-layout copy is the authority, so an edit naming the mirror
/// copy converts through the mirror map first and the partner re-derives from
/// the authority. Refuses when the mapped target is missing instead of
/// silently retargeting.
fn write_anchor(
    doc: &mut ProjectDoc,
    part_id: &str,
    anchor: &PartAnchor,
) -> Result<Vec<String>, String> {
    let Some((_, record)) = layout::part_correspondence(doc, part_id) else {
        let Some(part) = doc.parts.iter_mut().find(|part| part.id == part_id) else {
            return Err(format!("Unknown part {part_id}"));
        };
        part.anchor = Some(anchor.clone());
        refresh_stored_pose(doc, part_id);
        return Ok(vec![part_id.to_string()]);
    };
    let source_id = record.source_id.clone();
    // The authority anchor always lives in the source layout: an edit naming
    // the mirror copy converts its target and values back first.
    let authority_anchor = if part_id == source_id {
        anchor.clone()
    } else {
        let source_layout = part_layout_id(doc, &source_id)
            .ok_or_else(|| format!("Mirrored part {source_id} is not on a layout"))?;
        let target =
            counterpart_matrix_id(doc, &anchor.matrix_id, &source_layout).ok_or_else(|| {
                format!(
                    "Part {part_id} anchor needs the counterpart of {} in layout {source_layout}; name the missing counterpart instead of silently retargeting",
                    anchor.matrix_id
                )
            })?;
        let mut converted =
            mirror_values(anchor, is_controller_for(doc, &anchor_owner(doc, part_id)?));
        converted.matrix_id = target;
        converted
    };
    write_anchor_source(doc, part_id, &authority_anchor)
}

fn anchor_owner(doc: &ProjectDoc, part_id: &str) -> Result<Part, String> {
    doc.parts
        .iter()
        .find(|part| part.id == part_id)
        .cloned()
        .ok_or_else(|| format!("Unknown part {part_id}"))
}

/// Pick: retarget the anchor key (and Follow subset), keeping the stored
/// carried and local values so the part moves to the fresh placement from
/// the new anchor. A part with no anchor yet stores the incoming values as
/// given. One Undo entry.
pub fn set_anchor(
    doc: &mut ProjectDoc,
    part_id: &str,
    anchor: &PartAnchor,
) -> Result<Vec<String>, String> {
    // Only the target and Follow subset move here; the stored carried/local
    // values ride along, so the evaluated pose is placed freshly from the
    // new anchor key.
    let part = anchor_owner(doc, part_id)?;
    validate_target(doc, &part, anchor)?;
    let mut next = anchor.clone();
    if let Some(existing) = part.anchor.as_ref() {
        next.spread = existing.spread;
        next.stagger = existing.stagger;
        next.splay = existing.splay;
        next.offset = existing.offset;
        next.rotation = existing.rotation;
    }
    write_anchor(doc, part_id, &next)
}

/// Change the Follow subset, re-solving the carried and local values so the
/// evaluated pose is unchanged. One Undo entry.
pub fn set_follow(
    doc: &mut ProjectDoc,
    part_id: &str,
    follow: &Follow,
) -> Result<Vec<String>, String> {
    let part = anchor_owner(doc, part_id)?;
    let existing = part
        .anchor
        .as_ref()
        .ok_or_else(|| format!("Part {part_id} has no anchor"))?
        .clone();
    ensure_anchorable(doc, &part)?;
    let layout_id = part_layout_id(doc, part_id)
        .ok_or_else(|| format!("Part {part_id} is not on a layout and cannot anchor"))?;
    let key = anchor_key_pose(doc, &existing, &layout_id).ok_or_else(|| {
        format!(
            "Part {part_id} anchor key {} is missing",
            member_id(&existing.matrix_id, existing.row, existing.column)
        )
    })?;
    let mut anchor = existing;
    anchor.follow = *follow;
    let current = layout::evaluated_part_pose(doc, &part);
    let solved = solve_for_pose(&anchor, key, current);
    write_anchor(doc, part_id, &solved)
}

/// Detach: clear the anchor, keeping the evaluated pose from the half origin.
/// One Undo entry.
pub fn detach(doc: &mut ProjectDoc, part_id: &str) -> Result<Vec<String>, String> {
    let part = anchor_owner(doc, part_id)?;
    if part.anchor.is_none() {
        return Err(format!("Part {part_id} has no anchor"));
    }
    if part.locked == Some(true) {
        return Err(format!("Part {part_id} is locked"));
    }
    let evaluated = layout::evaluated_part_pose(doc, &part);
    let stored = layout::stored_part_pose(doc, part_id, evaluated);
    let Some(live) = doc.parts.iter_mut().find(|part| part.id == part_id) else {
        return Err(format!("Unknown part {part_id}"));
    };
    live.anchor = None;
    live.pose = stored;
    Ok(vec![part_id.to_string()])
}

/// Edit one carried or local value. Spread/Stagger moves come from drags and
/// the Inspector alike; Splay turns about the carried base, Offset/ Rotation
/// apply for the part alone. One Undo entry.
pub fn set_value(
    doc: &mut ProjectDoc,
    part_id: &str,
    change: &PartAnchorValueChange,
) -> Result<Vec<String>, String> {
    let part = anchor_owner(doc, part_id)?;
    let existing = part
        .anchor
        .as_ref()
        .ok_or_else(|| format!("Part {part_id} has no anchor"))?
        .clone();
    ensure_unlocked_independent(doc, &part)?;
    let mut anchor = existing;
    match change {
        PartAnchorValueChange::Spread(value) => anchor.spread = *value,
        PartAnchorValueChange::Stagger(value) => anchor.stagger = *value,
        PartAnchorValueChange::Splay(value) => anchor.splay = *value,
        PartAnchorValueChange::Offset(value) => anchor.offset = *value,
        PartAnchorValueChange::Rotation(value) => anchor.rotation = *value,
    }
    if !finite_anchor(&anchor) {
        return Err("Part anchor values must be finite".into());
    }
    if doc.constraint_driving_part(part_id)?.is_some() {
        return Err(format!(
            "Part {part_id} is driven by a constraint and cannot anchor"
        ));
    }
    // The change names values in the edited copy's frame; write_anchor
    // converts a mirror-side edit onto the authority copy.
    write_anchor(doc, part_id, &anchor)
}

/// Write an authority-framed anchor through the mirror fan-out. `part_id`
/// names either copy; the authority values win on both.
fn write_anchor_source(
    doc: &mut ProjectDoc,
    part_id: &str,
    authority_anchor: &PartAnchor,
) -> Result<Vec<String>, String> {
    let Some((_, record)) = layout::part_correspondence(doc, part_id) else {
        let Some(part) = doc.parts.iter_mut().find(|part| part.id == part_id) else {
            return Err(format!("Unknown part {part_id}"));
        };
        part.anchor = Some(authority_anchor.clone());
        refresh_stored_pose(doc, part_id);
        return Ok(vec![part_id.to_string()]);
    };
    let source_id = record.source_id.clone();
    let mirror_id = record.mirror_id.clone();
    let mirror_layout = part_layout_id(doc, &mirror_id)
        .ok_or_else(|| format!("Mirrored part {mirror_id} is not on a layout"))?;
    let authority = anchor_owner(doc, &source_id)?;
    let partner_anchor = map_anchor_for_mirror(
        doc,
        authority_anchor,
        &mirror_layout,
        is_controller_for(doc, &authority),
    )
    .ok_or_else(|| {
        format!(
            "Part {part_id} anchor needs the counterpart of {} in layout {mirror_layout}; name the missing counterpart instead of silently retargeting",
            authority_anchor.matrix_id
        )
    })?;
    for (id, next) in [
        (&source_id, authority_anchor),
        (&mirror_id, &partner_anchor),
    ] {
        let Some(part) = doc.parts.iter_mut().find(|part| &part.id == id) else {
            return Err(format!("Mirrored part {id} is missing"));
        };
        part.anchor = Some(next.clone());
    }
    refresh_stored_pose(doc, &source_id);
    refresh_stored_pose(doc, &mirror_id);
    let mut changed = vec![source_id, mirror_id];
    changed.sort();
    changed.dedup();
    Ok(changed)
}

/// The split axis reflecting `part_id`'s drags: the carrier link's axis for
/// a recorded mirror pair, the target layout link's axis for a legacy
/// property-linked copy.
fn mirror_axis_for(doc: &ProjectDoc, part_id: &str) -> Option<f64> {
    if let Some((carrier_id, _)) = layout::part_correspondence(doc, part_id) {
        return doc
            .layouts
            .iter()
            .find(|layout| layout.id == carrier_id)?
            .mirror_link
            .as_ref()
            .map(|link| link.axis_x);
    }
    let source_id = doc
        .parts
        .iter()
        .find(|part| part.id == part_id)?
        .properties
        .as_ref()?
        .get("boardstudio.mirroredComponentSource")?
        .as_str()?;
    let source_layout = doc
        .layouts
        .iter()
        .find(|layout| layout.part_ids.iter().any(|id| id == source_id))?;
    doc.layouts.iter().find_map(|layout| {
        layout
            .mirror_link
            .as_ref()
            .filter(|link| link.source_id == source_layout.id)
            .map(|link| link.axis_x)
    })
}

/// Drag an anchored part: the clamped board delta re-solves Spread/Stagger in
/// the dragged copy's anchor frame (rotation is untouched by drags), then the
/// mirror fan-out keeps both copies on the same values. A legacy
/// property-linked partner follows through the component sync.
pub fn move_anchored(
    doc: &mut ProjectDoc,
    part_id: &str,
    board_at: Vec2,
) -> Result<Vec<String>, String> {
    let part = anchor_owner(doc, part_id)?;
    let anchor = part
        .anchor
        .as_ref()
        .ok_or_else(|| format!("Part {part_id} has no anchor"))?
        .clone();
    let layout_id = part_layout_id(doc, part_id)
        .ok_or_else(|| format!("Part {part_id} is not on a layout and cannot anchor"))?;
    let key = anchor_key_pose(doc, &anchor, &layout_id).ok_or_else(|| {
        format!(
            "Part {part_id} anchor key {} is missing",
            member_id(&anchor.matrix_id, anchor.row, anchor.column)
        )
    })?;
    let clamped = board_at;
    // Retune a correspondence partner before writing, mirroring the
    // unanchored move arm: the partner's board pose is the split-axis
    // reflection of the clamped drag and its rotation never changes here.
    if let Some((_, record)) = layout::part_correspondence(doc, part_id) {
        let partner_id = if record.source_id == part_id {
            record.mirror_id.clone()
        } else {
            record.source_id.clone()
        };
        let partner_rotation = doc
            .parts
            .iter()
            .find(|part| part.id == partner_id)
            .map(|partner| layout::evaluated_part_pose(doc, partner).rotation)
            .unwrap_or(0.0);
        if let Some(axis_x) = mirror_axis_for(doc, part_id) {
            layout::retune_driven_constraint(
                doc,
                &partner_id,
                Pose2 {
                    at: Vec2 {
                        x: 2.0 * axis_x - clamped.x,
                        y: clamped.y,
                    },
                    rotation: partner_rotation,
                },
                Some(0.0),
            )?;
        }
    }
    let base = filtered(&anchor, key);
    let delta = rotate(sub(clamped, base.at), -base.rotation, zero());
    let mut edited = anchor;
    edited.spread = delta.x;
    edited.stagger = delta.y;
    write_anchor(doc, part_id, &edited)
}

/// Anchor a drop to the nearest live key of the drop half's layout, keeping
/// the drop point upright: the drop pose becomes Spread/Stagger in the anchor
/// frame with zero Splay, Offset and a counter-rotation. `None` when the
/// layout names no live key. Members, companions and driven parts never
/// auto-anchor; callers check.
pub fn drop_anchor(doc: &ProjectDoc, layout_id: &str, board: Pose2) -> Option<PartAnchor> {
    let layout = doc.layouts.iter().find(|layout| layout.id == layout_id)?;
    let mut best: Option<(PartAnchor, f64)> = None;
    for matrix_id in &layout.matrix_ids {
        let Some(matrix) = doc.matrices.iter().find(|matrix| matrix.id == *matrix_id) else {
            continue;
        };
        if matrix.board_id.as_deref() != Some(layout.board_id.as_str()) {
            continue;
        }
        let Ok(evaluated) = evaluation::evaluate(matrix, doc) else {
            continue;
        };
        for cell in &evaluated.cells {
            let row = cell.row as u32;
            let column = cell.column as u32;
            if matrix
                .cells
                .iter()
                .any(|entry| entry.row == row && entry.column == column && entry.deleted)
            {
                continue;
            }
            let key_id = member_id(&matrix.id, row, column);
            let pose = doc
                .parts
                .iter()
                .find(|part| part.id == key_id)
                .map(|member| layout::evaluated_part_pose(doc, member))
                .unwrap_or(cell.pose);
            let distance = sub(board.at, pose.at);
            let distance = distance.x.hypot(distance.y);
            if best.as_ref().is_none_or(|(_, known)| distance < *known) {
                let anchor = PartAnchor {
                    matrix_id: matrix.id.clone(),
                    row,
                    column,
                    follow: Follow {
                        x: true,
                        y: true,
                        rotation: true,
                    },
                    spread: 0.0,
                    stagger: 0.0,
                    splay: 0.0,
                    offset: zero(),
                    rotation: 0.0,
                };
                best = Some((solve_for_pose(&anchor, pose, board), distance));
            }
        }
    }
    best.map(|(anchor, _)| anchor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn board(id: &str, part_ids: Vec<&str>) -> Board {
        Board {
            id: id.into(),
            name: id.into(),
            outline_ids: vec![],
            part_ids: part_ids.into_iter().map(str::to_owned).collect(),
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        }
    }

    fn part(id: &str, def_id: &str, x: f64, y: f64) -> Part {
        Part {
            id: id.into(),
            definition_id: def_id.into(),
            reference: id.into(),
            pose: Pose2 {
                at: Vec2 { x, y },
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: None,
            keycap: None,
            outline: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        }
    }

    fn anchor_doc() -> ProjectDoc {
        let mut doc = ProjectDoc::empty("pa", "PartAnchors");
        doc.definitions = vec![
            PartDefinition {
                id: "switch".into(),
                name: "Switch".into(),
                kind: PartKind::Switch,
                hardware_profile: None,
                input_profile: None,
                mechanical_profile: None,
                port_interfaces: vec![],
                mounting_tabs: vec![],
                top_interfaces: vec![],
                keycap: None,
                envelope_source: None,
                kicad_source: None,
                terminals: Default::default(),
                matrix_terminals: None,
                envelope_notice: None,
                courtyard: vec![],
                pads: vec![],
                models: None,
                generator: None,
            },
            PartDefinition {
                id: "mcu".into(),
                name: "MCU".into(),
                kind: PartKind::Controller,
                hardware_profile: None,
                input_profile: None,
                mechanical_profile: None,
                port_interfaces: vec![],
                mounting_tabs: vec![],
                top_interfaces: vec![],
                keycap: None,
                envelope_source: None,
                kicad_source: None,
                terminals: Default::default(),
                matrix_terminals: None,
                envelope_notice: None,
                courtyard: vec![],
                pads: vec![],
                models: None,
                generator: None,
            },
        ];
        doc.boards.push(board(
            "board",
            vec![
                "matrix/left_m/r0c0",
                "matrix/right_m/r0c0",
                "u_left",
                "u_right",
            ],
        ));
        let mut left_m = Matrix {
            id: "left_m".into(),
            name: None,
            rows: 1,
            columns: 1,
            pitch: Vec2 { x: 19.0, y: 19.0 },
            origin: Vec2 { x: 10.0, y: 20.0 },
            definition_id: "switch".into(),
            part_ids: vec!["matrix/left_m/r0c0".into()],
            board_id: Some("board".into()),
            mirror: None,
            rotation: Some(30.0),
            edge_gap: None,
            diode_direction: None,
            row_layout: vec![],
            column_layout: vec![],
            anchor: None,
            cells: vec![],
        };
        let mut right_m = left_m.clone();
        right_m.id = "right_m".into();
        right_m.origin = Vec2 { x: 90.0, y: 20.0 };
        right_m.rotation = Some(-30.0);
        right_m.mirror = Some(Mirror::X);
        right_m.part_ids = vec!["matrix/right_m/r0c0".into()];
        left_m.cells = vec![];
        doc.matrices = vec![left_m, right_m];
        doc.parts = vec![
            {
                let mut p = part("matrix/left_m/r0c0", "switch", 10.0, 20.0);
                p.pose.rotation = 30.0;
                p
            },
            {
                let mut p = part("matrix/right_m/r0c0", "switch", 90.0, 20.0);
                p.pose.rotation = -30.0;
                p
            },
            part("u_left", "mcu", 10.0, 20.0),
            part("u_right", "mcu", 90.0, 20.0),
        ];
        doc.layouts = vec![
            Layout {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                matrix_ids: vec!["left_m".into()],
                part_ids: vec!["u_left".into()],
                mirror_link: None,
            },
            Layout {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board".into(),
                matrix_ids: vec!["right_m".into()],
                part_ids: vec!["u_right".into()],
                mirror_link: Some(LayoutMirrorLink {
                    source_id: "left".into(),
                    axis_x: 50.0,
                    split_gap: None,
                    spacing: None,
                    correspondences: vec![
                        LayoutLinkPair {
                            kind: MirroredItemKind::Matrix,
                            source_id: "left_m".into(),
                            mirror_id: "right_m".into(),
                        },
                        LayoutLinkPair {
                            kind: MirroredItemKind::Part,
                            source_id: "u_left".into(),
                            mirror_id: "u_right".into(),
                        },
                    ],
                    exceptions: vec![],
                }),
            },
        ];
        doc
    }

    #[test]
    fn map_anchor_for_mirror_negates_relative_axes_and_handles_controller_heading() {
        let doc = anchor_doc();
        let anchor = PartAnchor {
            matrix_id: "left_m".into(),
            row: 0,
            column: 0,
            follow: Follow::default(),
            spread: 5.0,
            stagger: 3.0,
            splay: 10.0,
            offset: Vec2 { x: 2.0, y: -4.0 },
            rotation: 12.0,
        };
        let controller_mapped = map_anchor_for_mirror(&doc, &anchor, "right", true).unwrap();
        assert_eq!(controller_mapped.matrix_id, "right_m");
        assert_eq!(controller_mapped.spread, -5.0);
        assert_eq!(controller_mapped.stagger, 3.0);
        assert_eq!(controller_mapped.splay, -10.0);
        assert_eq!(controller_mapped.offset, Vec2 { x: -2.0, y: -4.0 });
        assert_eq!(controller_mapped.rotation, -12.0);

        let switch_mapped = map_anchor_for_mirror(&doc, &anchor, "right", false).unwrap();
        assert_eq!(switch_mapped.rotation, 168.0);
        assert!(map_anchor_for_mirror(&doc, &anchor, "unknown_layout", true).is_none());
    }

    #[test]
    fn set_follow_preserves_evaluated_pose_and_fans_out_to_mirror_pair() {
        let mut doc = anchor_doc();
        let initial = PartAnchor {
            matrix_id: "left_m".into(),
            row: 0,
            column: 0,
            follow: Follow {
                x: true,
                y: true,
                rotation: true,
            },
            spread: 4.0,
            stagger: -2.0,
            splay: 0.0,
            offset: Vec2::default(),
            rotation: 15.0,
        };
        set_anchor(&mut doc, "u_left", &initial).unwrap();
        let before_left = layout::evaluated_part_pose(&doc, &doc.parts[2]);

        let changed = set_follow(
            &mut doc,
            "u_left",
            &Follow {
                x: false,
                y: true,
                rotation: false,
            },
        )
        .unwrap();
        assert_eq!(changed, vec!["u_left", "u_right"]);
        let after_left = layout::evaluated_part_pose(&doc, &doc.parts[2]);
        assert!((after_left.at.x - before_left.at.x).abs() < 1e-9);
        assert!((after_left.at.y - before_left.at.y).abs() < 1e-9);
        assert!((after_left.rotation - before_left.rotation).abs() < 1e-9);
        assert_eq!(doc.parts[3].anchor.as_ref().unwrap().matrix_id, "right_m");
    }

    #[test]
    fn drop_anchor_move_anchored_and_detach_preserve_evaluated_poses() {
        let mut doc = anchor_doc();
        let dropped = drop_anchor(
            &doc,
            "left",
            Pose2 {
                at: Vec2 { x: 14.0, y: 25.0 },
                rotation: 0.0,
            },
        )
        .unwrap();
        assert_eq!(dropped.matrix_id, "left_m");
        set_anchor(&mut doc, "u_left", &dropped).unwrap();
        let pose = layout::evaluated_part_pose(&doc, &doc.parts[2]);
        assert!((pose.at.x - 14.0).abs() < 1e-9);
        assert!((pose.at.y - 25.0).abs() < 1e-9);

        move_anchored(&mut doc, "u_left", Vec2 { x: 18.0, y: 30.0 }).unwrap();
        let moved_left = layout::evaluated_part_pose(&doc, &doc.parts[2]);
        let moved_right = layout::evaluated_part_pose(&doc, &doc.parts[3]);
        assert!((moved_left.at.x - 18.0).abs() < 1e-9);
        assert!((moved_right.at.x - 82.0).abs() < 1e-9);
        assert!((moved_right.at.y - 30.0).abs() < 1e-9);

        detach(&mut doc, "u_left").unwrap();
        assert!(doc.parts[2].anchor.is_none());
        assert!((doc.parts[2].pose.at.x - 18.0).abs() < 1e-9);
        assert!((doc.parts[2].pose.at.y - 30.0).abs() < 1e-9);
    }
}
