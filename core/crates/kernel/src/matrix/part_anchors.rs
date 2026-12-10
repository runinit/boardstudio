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
use crate::geometry2d::{add, inside_outline, point_segment_distance, sub};
use crate::model::{
    Contour, EdgeAnchor, Follow, MirroredItemKind, Part, PartAnchor, PartAnchorValueChange, Pose2,
    ProjectDoc, Vec2,
};
use std::cell::Cell;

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
///
/// Slice 2 edge anchors resolve first: the pose derives from the named board
/// edge, falling back to the stored pose (via this `None`) when the edge is
/// gone or the root would leave its PCB body.
pub fn evaluate(doc: &ProjectDoc, part: &Part) -> Option<Pose2> {
    let anchor = part.anchor.as_ref()?;
    if anchor.is_edge() {
        return evaluate_edge(doc, part, anchor);
    }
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
        edge: anchor.edge.clone(),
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
    if anchor.is_edge() {
        return validate_edge_target(doc, part, anchor);
    }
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
        edge: values.edge.clone(),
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
    // Edge anchors mirror through mirrored pairs (the projector reflects the
    // edge fingerprint), never through legacy layout correspondences.
    if anchor.is_edge() {
        return None;
    }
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
    if existing.is_edge() {
        return Err(format!(
            "Part {part_id} follows a board edge; Follow is column vocabulary and does not apply to edge anchors"
        ));
    }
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
    if existing.is_edge() {
        return Err(format!(
            "Part {part_id} is edge-anchored; drag it to re-anchor along its edge or detach it first"
        ));
    }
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
    if authority_anchor.is_edge() {
        return Err(format!(
            "Part {part_id} follows a board edge, which legacy layout links cannot mirror; use a mirrored pair"
        ));
    }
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
    if anchor.is_edge() {
        return move_edge_anchored(doc, part_id, board_at);
    }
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
                    edge: None,
                };
                best = Some((solve_for_pose(&anchor, pose, board), distance));
            }
        }
    }
    best.map(|(anchor, _)| anchor)
}

// --- Slice 2 edge anchors ---------------------------------------------------
//
// An edge-anchored gasket tab derives its pose from a board-edge segment of
// the resolved base outline (pre-tab, so the tab's own solid never feeds its
// edge): the owning ring/region, the edge segment matching the placement-time
// (`reference`, `outward`, `edge_length`) fingerprint, and `fraction` along
// it, with rotation derived from the edge's own outward normal. Outline
// edits, split-gap changes and `PartEnvelope` margin changes move the tab
// with its edge; a missing edge (or a root leaving its PCB body) falls back
// to the stored pose and the outline/tab validators report the existing
// clear diagnostic instead of silently relocating the tab.
//
// The outline resolution inside evaluation is guarded: outline composition
// itself evaluates tab poses, so a nested edge evaluation holds the stored
// pose instead of resolving again.

/// The outward of a candidate edge must agree with the anchor fingerprint at
/// least this well (dot product against a unit outward), so a tab never jumps
/// to a perpendicular or opposite edge.
const EDGE_OUTWARD_MIN_DOT: f64 = 0.5;
/// The anchored edge may move this far from its placement reference (margin
/// and vertex edits) before the anchor no longer matches it.
const EDGE_MATCH_RADIUS_MM: f64 = 5.0;
/// Collinear-run merge budget: `cross <= budget * (len_a + len_b)`. Merges
/// grid-snap kinks on composed outlines while keeping real corners.
const EDGE_MERGE_CROSS_PER_MM: f64 = 0.05;
/// Root probe depth inside the edge, mirroring the canonical tab root overlap.
const EDGE_ROOT_OVERLAP_MM: f64 = 1.0;

thread_local! {
    static EDGE_OUTLINE_GUARD: Cell<bool> = const { Cell::new(false) };
}

struct EdgeOutlineGuard;

impl EdgeOutlineGuard {
    fn enter() -> Option<Self> {
        EDGE_OUTLINE_GUARD.with(|flag| {
            if flag.get() {
                None
            } else {
                flag.set(true);
                Some(Self)
            }
        })
    }
}

impl Drop for EdgeOutlineGuard {
    fn drop(&mut self) {
        EDGE_OUTLINE_GUARD.with(|flag| flag.set(false));
    }
}

/// One merged, counter-clockwise-normalized outer-ring edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RingEdge {
    pub a: Vec2,
    pub b: Vec2,
    pub tangent: Vec2,
    pub outward: Vec2,
    pub length: f64,
}

fn collinear(a: Vec2, b: Vec2, c: Vec2) -> bool {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let bcx = c.x - b.x;
    let bcy = c.y - b.y;
    if abx * bcx + aby * bcy <= 0.0 {
        return false;
    }
    let cross = (abx * bcy - aby * bcx).abs();
    cross <= EDGE_MERGE_CROSS_PER_MM * (abx.hypot(aby) + bcx.hypot(bcy))
}

/// Merged outer-ring edges: counter-clockwise-normalized (matching the shared
/// canonical tab frames, whose outward is `(tangent.y, -tangent.x)`) with
/// collinear runs folded, so a vertex inserted on the tab's edge does not
/// change its identity.
pub fn merged_ring_edges(points: &[Vec2]) -> Vec<RingEdge> {
    let mut pts: Vec<Vec2> = points.to_vec();
    if pts.len() >= 2 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 3 {
        return Vec::new();
    }
    if boardstudio_contracts::polygon_signed_area(&pts) < 0.0 {
        pts.reverse();
    }
    let n = pts.len();
    // Rotate to a true corner so collinear runs never wrap around index 0.
    let Some(start) = (0..n).find(|&i| !collinear(pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]))
    else {
        return Vec::new();
    };
    if start != 0 {
        pts.rotate_left(start);
    }
    let mut edges = Vec::new();
    let mut run = 0usize;
    for i in 1..n {
        let next = if i + 1 < n { pts[i + 1] } else { pts[0] };
        if collinear(pts[run], pts[i], next) {
            continue;
        }
        push_ring_edge(&mut edges, pts[run], pts[i]);
        run = i;
    }
    push_ring_edge(&mut edges, pts[run], pts[0]);
    edges
}

fn push_ring_edge(edges: &mut Vec<RingEdge>, a: Vec2, b: Vec2) {
    let length = (b.x - a.x).hypot(b.y - a.y);
    if length <= 1e-9 {
        return;
    }
    let tangent = Vec2 {
        x: (b.x - a.x) / length,
        y: (b.y - a.y) / length,
    };
    edges.push(RingEdge {
        a,
        b,
        tangent,
        outward: Vec2 {
            x: tangent.y,
            y: -tangent.x,
        },
        length,
    });
}

/// Footprint-local +Y (tab outward) must map to the edge outward:
/// `part_to_world` sends (0, 1) to (-sin θ, cos θ).
fn edge_outward_rotation(outward: Vec2) -> f64 {
    (-outward.x)
        .atan2(outward.y)
        .to_degrees()
        .rem_euclid(360.0)
}

fn edge_values_valid(edge: &EdgeAnchor) -> bool {
    edge.fraction.is_finite()
        && (0.0..=1.0).contains(&edge.fraction)
        && edge.reference.is_finite()
        && edge.outward.is_finite()
        && edge.outward.x.hypot(edge.outward.y) > 1e-9
        && edge.edge_length.is_finite()
        && edge.edge_length > 1e-9
}

/// Index of the `region` ring: `outline-{i}` parses to the ring index, a
/// layout id resolves to the first ring containing one of its parts (mirroring
/// the shared `region_id` attribution).
fn region_ring_index(
    doc: &ProjectDoc,
    board_id: &str,
    rings: &[&Contour],
    region: &str,
) -> Option<usize> {
    if let Some(rest) = region.strip_prefix("outline-") {
        return rest
            .parse::<usize>()
            .ok()
            .filter(|index| *index < rings.len());
    }
    let layout = doc
        .layouts
        .iter()
        .find(|layout| layout.id == region && layout.board_id == board_id)?;
    let poses = layout::EvaluatedPartIndex::build(doc);
    rings.iter().position(|ring| {
        doc.parts.iter().any(|part| {
            (layout.part_ids.contains(&part.id)
                || layout
                    .matrix_ids
                    .iter()
                    .any(|id| part.id.starts_with(&format!("matrix/{id}/"))))
                && inside_outline(
                    poses.evaluated_part_pose(part).at,
                    std::slice::from_ref(*ring),
                )
        })
    })
}

/// Rings with the `region` ring first: the anchor prefers its owning ring and
/// falls back to the remaining rings geometrically (a mirrored copy whose
/// region predates projection still matches its own ring).
fn order_rings_for_region<'r>(
    doc: &ProjectDoc,
    board_id: &str,
    rings: &[&'r Contour],
    region: &str,
) -> Vec<&'r Contour> {
    let mut ordered: Vec<&Contour> = rings.to_vec();
    if let Some(index) = region_ring_index(doc, board_id, rings, region) {
        ordered.swap(0, index);
    }
    ordered
}

/// The pose of `edge` on `contours` (base outline, pre-tab), or `None` when no
/// ring carries a matching edge or the root would not overlap exactly one PCB
/// body. Pure over the given contours: no outline resolution of its own.
fn edge_pose_on_contours(
    doc: &ProjectDoc,
    board_id: &str,
    edge: &EdgeAnchor,
    contours: &[Contour],
) -> Option<Pose2> {
    let rings: Vec<&Contour> = contours
        .iter()
        .filter(|contour| !contour.hole && contour.points.len() >= 3)
        .collect();
    if rings.is_empty() {
        return None;
    }
    let norm = edge.outward.x.hypot(edge.outward.y);
    let mut best: Option<(f64, Vec2, Vec2)> = None;
    // Region-first order with a strict nearest comparison keeps the owning
    // ring on ties while still matching mirrored copies geometrically.
    for ring in order_rings_for_region(doc, board_id, &rings, &edge.region) {
        for candidate in merged_ring_edges(&ring.points) {
            // Length fingerprint: the same edge keeps its length across
            // margin/vertex edits while a removed edge's neighbors differ.
            if (candidate.length - edge.edge_length).abs() > 1.0 + 0.5 * edge.edge_length {
                continue;
            }
            let dot = (candidate.outward.x * edge.outward.x
                + candidate.outward.y * edge.outward.y)
                / norm;
            if dot <= EDGE_OUTWARD_MIN_DOT {
                continue;
            }
            let dist = point_segment_distance(edge.reference, candidate.a, candidate.b);
            if dist > EDGE_MATCH_RADIUS_MM {
                continue;
            }
            if best.as_ref().is_none_or(|(best_dist, _, _)| dist < *best_dist) {
                let at = Vec2 {
                    x: candidate.a.x + candidate.tangent.x * edge.fraction * candidate.length,
                    y: candidate.a.y + candidate.tangent.y * edge.fraction * candidate.length,
                };
                best = Some((dist, at, candidate.outward));
            }
        }
    }
    let (_, at, outward) = best?;
    let root = Vec2 {
        x: at.x - outward.x * EDGE_ROOT_OVERLAP_MM,
        y: at.y - outward.y * EDGE_ROOT_OVERLAP_MM,
    };
    let bodies = rings
        .iter()
        .filter(|ring| inside_outline(root, std::slice::from_ref(*ring)))
        .count();
    if bodies != 1 || !inside_outline(root, contours) {
        return None;
    }
    Some(Pose2 {
        at,
        rotation: edge_outward_rotation(outward),
    })
}

fn evaluate_edge(doc: &ProjectDoc, part: &Part, anchor: &PartAnchor) -> Option<Pose2> {
    let edge = anchor.edge.as_ref()?;
    if layout::is_member_or_companion(doc, &part.id) {
        return None;
    }
    // A separately driven part keeps its solver-owned pose: constraints win
    // over the anchor, like they win over a column anchor.
    if !doc.constraints.is_empty()
        && doc
            .constraint_driving_part(&part.id)
            .ok()
            .flatten()
            .is_some()
    {
        return None;
    }
    if !edge_values_valid(edge) {
        return None;
    }
    // Base contours only: the tab's own solid must never feed its edge, and
    // the guard holds nested tab evaluations on their stored poses.
    let _guard = EdgeOutlineGuard::enter()?;
    let resolved = crate::geometry::resolve_board_outline_direct(doc, &edge.board_id).ok()?;
    edge_pose_on_contours(doc, &edge.board_id, edge, &resolved.base_board_contours)
}

/// Resolve an [`EdgeAnchor`] for `at` on `rings`: the nearest merged edge to
/// `at` (gated on `outward_hint` agreement when one is given), with `fraction`
/// projected from `at`. Placement passes its site outward; drag re-anchoring
/// passes none so a drop can switch edges; evaluation replays the fingerprint
/// instead.
pub fn edge_anchor_on_rings(
    board_id: &str,
    region: &str,
    rings: &[Contour],
    at: Vec2,
    outward_hint: Option<Vec2>,
) -> Option<EdgeAnchor> {
    let mut best: Option<(f64, RingEdge)> = None;
    for ring in rings.iter().filter(|contour| !contour.hole) {
        for candidate in merged_ring_edges(&ring.points) {
            if let Some(hint) = outward_hint {
                let norm = hint.x.hypot(hint.y);
                if norm <= 1e-9 {
                    return None;
                }
                let dot =
                    (candidate.outward.x * hint.x + candidate.outward.y * hint.y) / norm;
                if dot <= EDGE_OUTWARD_MIN_DOT {
                    continue;
                }
            }
            let dist = point_segment_distance(at, candidate.a, candidate.b);
            if best.as_ref().is_none_or(|(best_dist, _)| dist < *best_dist) {
                best = Some((dist, candidate));
            }
        }
    }
    let (_, edge) = best?;
    let along = ((at.x - edge.a.x) * edge.tangent.x + (at.y - edge.a.y) * edge.tangent.y)
        / edge.length;
    Some(EdgeAnchor {
        board_id: board_id.to_owned(),
        region: region.to_owned(),
        fraction: along.clamp(0.0, 1.0),
        reference: at,
        outward: edge.outward,
        edge_length: edge.length,
    })
}

fn validate_edge_target(
    doc: &ProjectDoc,
    part: &Part,
    anchor: &PartAnchor,
) -> Result<(String, Pose2), String> {
    let part_id = part.id.as_str();
    let Some(edge) = anchor.edge.as_ref() else {
        return Err(format!("Part {part_id} has no edge anchor"));
    };
    ensure_anchorable(doc, part)?;
    if !doc.boards.iter().any(|board| board.id == edge.board_id) {
        return Err(format!(
            "Part {part_id} edge anchor board {} is missing",
            edge.board_id
        ));
    }
    let outline_index = edge
        .region
        .strip_prefix("outline-")
        .filter(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|rest| rest.parse::<usize>().ok());
    if outline_index.is_none()
        && !doc
            .layouts
            .iter()
            .any(|layout| layout.id == edge.region && layout.board_id == edge.board_id)
    {
        return Err(format!(
            "Part {part_id} edge anchor region {} is missing",
            edge.region
        ));
    }
    if !edge_values_valid(edge) {
        return Err(format!(
            "Part {part_id} edge anchor needs a finite fraction, reference, nonzero outward and positive edge length"
        ));
    }
    // Edge anchors name no key and need no homed layout (board-only tabs
    // anchor to `outline-{i}` regions), so the layout slot reports the homed
    // layout when one exists and the region otherwise; callers ignore it.
    let owner = part_layout_id(doc, part_id).unwrap_or_else(|| edge.region.clone());
    Ok((owner, part.pose))
}

/// Drag an edge-anchored tab: re-anchor to the nearest edge/fraction of the
/// drop point (Decision 3a) instead of re-solving column values. A drop whose
/// root would leave its single owning body refuses with the same guidance the
/// tab validators report.
fn move_edge_anchored(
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
    let Some(edge) = anchor.edge.clone() else {
        return Err(format!("Part {part_id} has no edge anchor"));
    };
    let guard = EdgeOutlineGuard::enter().ok_or_else(|| {
        format!("Part {part_id} cannot re-anchor while the outline is resolving")
    })?;
    let resolved = crate::geometry::resolve_board_outline_direct(doc, &edge.board_id)
        .map_err(|message| format!("Part {part_id} cannot re-anchor: {message}"))?;
    let next = edge_anchor_on_rings(
        &edge.board_id,
        &edge.region,
        &resolved.base_board_contours,
        board_at,
        None,
    )
    .ok_or_else(|| format!("Part {part_id} needs a nondegenerate PCB edge near its drop"))?;
    if edge_pose_on_contours(doc, &edge.board_id, &next, &resolved.base_board_contours).is_none() {
        return Err(format!(
            "Gasket tab {part_id} must overlap exactly one PCB body; move it so its root overlaps the board edge."
        ));
    }
    let mut updated = anchor;
    updated.edge = Some(next);
    let changed = write_anchor(doc, part_id, &updated)?;
    // The write refreshed the stored pose while nested evaluation was
    // guarded; refresh again unguarded so storage tracks the new edge.
    drop(guard);
    refresh_stored_pose(doc, part_id);
    Ok(changed)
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
            edge: None,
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
            edge: None,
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

    fn polygon(id: &str, points: Vec<Vec2>) -> OutlineFeature {
        OutlineFeature::Polygon {
            anchor_part_id: None,
            id: id.into(),
            points,
            operation: Operation::Add,
        }
    }

    fn rect_points(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Vec2> {
        vec![
            Vec2 { x: x0, y: y0 },
            Vec2 { x: x1, y: y0 },
            Vec2 { x: x1, y: y1 },
            Vec2 { x: x0, y: y1 },
        ]
    }

    fn edge_anchor(fraction: f64, reference: Vec2, outward: Vec2, edge_length: f64) -> PartAnchor {
        PartAnchor {
            edge: Some(EdgeAnchor {
                board_id: "board".into(),
                region: "outline-0".into(),
                fraction,
                reference,
                outward,
                edge_length,
            }),
            ..Default::default()
        }
    }

    /// One board with a 60 × 40 rectangular outline and an edge-anchored tab
    /// mid-way along its bottom edge.
    fn edge_doc() -> ProjectDoc {
        let mut doc = ProjectDoc::empty("edge", "Edge");
        let mut board = board("board", vec!["tab"]);
        board.outline_ids = vec!["outline".into()];
        doc.boards.push(board);
        doc.outline
            .push(polygon("outline", rect_points(0.0, 0.0, 60.0, 40.0)));
        let mut tab = part("tab", "tabdef", 30.0, 0.0);
        tab.pose.rotation = 180.0;
        tab.anchor = Some(edge_anchor(
            0.5,
            Vec2 { x: 30.0, y: 0.0 },
            Vec2 { x: 0.0, y: -1.0 },
            60.0,
        ));
        doc.parts = vec![tab];
        doc
    }

    #[test]
    fn edge_anchor_derives_pose_from_current_edge() {
        let doc = edge_doc();
        let pose = layout::evaluated_part_pose(&doc, &doc.parts[0]);
        assert!((pose.at.x - 30.0).abs() < 1e-9, "{pose:?}");
        assert!((pose.at.y - 0.0).abs() < 1e-9, "{pose:?}");
        assert!((pose.rotation - 180.0).abs() < 1e-9, "{pose:?}");
        // The indexed path agrees with the free function.
        let index = layout::EvaluatedPartIndex::build(&doc);
        assert_eq!(index.evaluated_part_pose(&doc.parts[0]), pose);
    }

    #[test]
    fn edge_anchor_follows_outline_vertex_edits() {
        let mut doc = edge_doc();
        let OutlineFeature::Polygon { points, .. } = &mut doc.outline[0] else {
            panic!("expected a polygon outline");
        };
        points[1] = Vec2 { x: 80.0, y: 0.0 };
        let pose = layout::evaluated_part_pose(&doc, &doc.parts[0]);
        // The bottom edge grew 60 → 80; the tab stays mid-edge.
        assert!((pose.at.x - 40.0).abs() < 1e-9, "{pose:?}");
        assert!((pose.at.y - 0.0).abs() < 1e-9, "{pose:?}");
        assert!((pose.rotation - 180.0).abs() < 1e-9, "{pose:?}");
    }

    #[test]
    fn edge_anchor_falls_back_to_stored_pose_when_edge_disappears() {
        let mut doc = edge_doc();
        // The bottom edge moves 20 mm up: outside the match radius, and the
        // remaining edges fail the outward check.
        doc.outline[0] = polygon("outline", rect_points(0.0, 20.0, 60.0, 40.0));
        assert!(evaluate(&doc, &doc.parts[0].clone()).is_none());
        let pose = layout::evaluated_part_pose(&doc, &doc.parts[0]);
        assert_eq!(pose.at, Vec2 { x: 30.0, y: 0.0 });
    }

    #[test]
    fn edge_anchor_resolves_slanted_edges() {
        let mut doc = edge_doc();
        doc.outline[0] = polygon(
            "outline",
            vec![
                Vec2 { x: 0.0, y: 10.0 },
                Vec2 { x: 60.0, y: 0.0 },
                Vec2 { x: 60.0, y: 40.0 },
                Vec2 { x: 0.0, y: 40.0 },
            ],
        );
        // Bottom edge (0,10) → (60,0): length √(60² + 10²), outward tilted.
        let length = 60.0f64.hypot(10.0);
        let outward = Vec2 {
            x: -10.0 / length,
            y: -60.0 / length,
        };
        doc.parts[0].anchor = Some(edge_anchor(0.5, Vec2 { x: 30.0, y: 5.0 }, outward, length));
        doc.parts[0].pose = Pose2 {
            at: Vec2 { x: 30.0, y: 5.0 },
            rotation: 0.0,
        };
        let pose = layout::evaluated_part_pose(&doc, &doc.parts[0]);
        assert!((pose.at.x - 30.0).abs() < 1e-9, "{pose:?}");
        assert!((pose.at.y - 5.0).abs() < 1e-9, "{pose:?}");
        let expected = (-outward.x).atan2(outward.y).to_degrees().rem_euclid(360.0);
        assert!((pose.rotation - expected).abs() < 1e-9, "{pose:?}");
    }

    #[test]
    fn merged_ring_edges_folds_collinear_runs_and_normalizes_winding() {
        // Clockwise rect with a collinear split on the bottom edge.
        let points = vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 0.0, y: 40.0 },
            Vec2 { x: 60.0, y: 40.0 },
            Vec2 { x: 60.0, y: 0.0 },
            Vec2 { x: 30.0, y: 0.0 },
        ];
        let edges = merged_ring_edges(&points);
        assert_eq!(edges.len(), 4);
        let bottom = edges
            .iter()
            .find(|edge| edge.outward.y < -0.9)
            .unwrap();
        assert!((bottom.length - 60.0).abs() < 1e-9);
        assert!((bottom.a.x - 0.0).abs() < 1e-9);
        assert!((bottom.b.x - 60.0).abs() < 1e-9);
    }

    #[test]
    fn move_edge_anchored_reanchors_to_nearest_edge() {
        let mut doc = edge_doc();
        // Drop on the right edge: the tab re-anchors there, re-oriented.
        let changed = move_anchored(&mut doc, "tab", Vec2 { x: 60.0, y: 20.0 }).unwrap();
        assert_eq!(changed, vec!["tab"]);
        let edge = doc.parts[0].anchor.as_ref().unwrap().edge.clone().unwrap();
        assert!((edge.fraction - 0.5).abs() < 1e-9);
        assert!((edge.outward.x - 1.0).abs() < 1e-9);
        assert!((edge.outward.y - 0.0).abs() < 1e-9);
        let pose = layout::evaluated_part_pose(&doc, &doc.parts[0]);
        assert!((pose.at.x - 60.0).abs() < 1e-9, "{pose:?}");
        assert!((pose.at.y - 20.0).abs() < 1e-9, "{pose:?}");
        assert!((pose.rotation - 270.0).abs() < 1e-9, "{pose:?}");
        // Storage tracks the new edge (no stale pose after the drag).
        assert!((doc.parts[0].pose.at.x - 60.0).abs() < 1e-9);
    }

    #[test]
    fn move_edge_anchored_refuses_a_root_leaving_its_body() {
        let mut doc = edge_doc();
        // A cutout just inside the bottom edge: a tab dropped above it would
        // root in the void instead of PCB material.
        doc.outline.push(OutlineFeature::Polygon {
            anchor_part_id: None,
            id: "cut".into(),
            points: rect_points(20.0, 0.5, 40.0, 5.0),
            operation: Operation::Subtract,
        });
        doc.boards[0].outline_ids.push("cut".into());
        let err = move_anchored(&mut doc, "tab", Vec2 { x: 30.0, y: 0.0 }).unwrap_err();
        assert!(
            err.contains("must overlap exactly one PCB body"),
            "unexpected refusal: {err}"
        );
    }

    #[test]
    fn edge_anchor_column_value_edits_refuse_and_detach_works() {
        let mut doc = edge_doc();
        let follow_err = set_follow(
            &mut doc,
            "tab",
            &Follow {
                x: false,
                y: true,
                rotation: true,
            },
        )
        .unwrap_err();
        assert!(follow_err.contains("Follow"), "{follow_err}");
        let value_err = set_value(&mut doc, "tab", &PartAnchorValueChange::Spread(3.0)).unwrap_err();
        assert!(value_err.contains("edge-anchored"), "{value_err}");
        detach(&mut doc, "tab").unwrap();
        assert!(doc.parts[0].anchor.is_none());
        assert!((doc.parts[0].pose.at.x - 30.0).abs() < 1e-9);
    }

    #[test]
    fn validate_edge_target_checks_board_region_and_values() {
        let doc = edge_doc();
        let anchor = doc.parts[0].anchor.clone().unwrap();
        validate_target(&doc, &doc.parts[0], &anchor).unwrap();
        let mut bad_board = anchor.clone();
        bad_board.edge.as_mut().unwrap().board_id = "missing".into();
        assert!(validate_target(&doc, &doc.parts[0], &bad_board).is_err());
        let mut bad_region = anchor.clone();
        bad_region.edge.as_mut().unwrap().region = "outline-9".into();
        // `outline-9` parses, so admission passes; evaluation finds no ring.
        validate_target(&doc, &doc.parts[0], &bad_region).unwrap();
        bad_region.edge.as_mut().unwrap().region = "nope".into();
        assert!(validate_target(&doc, &doc.parts[0], &bad_region).is_err());
        let mut bad_values = anchor.clone();
        bad_values.edge.as_mut().unwrap().fraction = f64::NAN;
        assert!(validate_target(&doc, &doc.parts[0], &bad_values).is_err());
    }

    #[test]
    fn outline_resolution_with_edge_tabs_terminates_on_stored_poses() {
        // The tab is an envelope member, so outline resolution evaluates its
        // pose; the guard holds it on the stored pose instead of recursing.
        let mut doc = ProjectDoc::empty("envelope", "Envelope");
        let mut board = board("board", vec!["tab"]);
        board.outline_ids = vec!["envelope".into()];
        doc.boards.push(board);
        doc.outline.push(OutlineFeature::PartEnvelope {
            connections: vec![],
            settings: OutlineSettings::default(),
            id: "envelope".into(),
            part_ids: vec!["tab".into()],
            margin: 2.0,
            operation: Operation::Add,
        });
        let definition: PartDefinition = serde_json::from_value(serde_json::json!({
            "id": "tabdef", "name": "Tab", "kind": "custom",
            "courtyard": [
                {"x": -7.0, "y": -2.5}, {"x": 7.0, "y": -2.5},
                {"x": 7.0, "y": 2.5}, {"x": -7.0, "y": 2.5}
            ],
            "pads": []
        }))
        .unwrap();
        doc.definitions.push(definition);
        let mut tab = part("tab", "tabdef", 30.0, 0.0);
        tab.anchor = Some(edge_anchor(
            0.5,
            Vec2 { x: 30.0, y: -4.5 },
            Vec2 { x: 0.0, y: -1.0 },
            18.0,
        ));
        doc.parts = vec![tab];
        let resolved = crate::geometry::resolve_board_outline_direct(&doc, "board").unwrap();
        assert!(!resolved.base_board_contours.is_empty());
        // The tab evaluates on the envelope edge, then follows a margin edit.
        let before = layout::evaluated_part_pose(&doc, &doc.parts[0]);
        let OutlineFeature::PartEnvelope { margin, .. } = &mut doc.outline[0] else {
            panic!("expected an envelope outline");
        };
        *margin = 4.0;
        let after = layout::evaluated_part_pose(&doc, &doc.parts[0]);
        assert!((before.at.x - after.at.x).abs() < 1e-6, "{before:?} {after:?}");
        assert!(
            (after.at.y - before.at.y + 2.0).abs() < 1e-6,
            "{before:?} {after:?}"
        );
    }
}
