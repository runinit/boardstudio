use crate::*;

fn validate_layout_placement(
    document: &ProjectDoc,
    part_id: &str,
    board_id: Option<&str>,
    layout_id: &str,
) -> Result<(), String> {
    let mut layouts = document
        .layouts
        .iter()
        .filter(|layout| layout.id == layout_id);
    let layout = layouts
        .next()
        .ok_or_else(|| format!("Unknown layout {layout_id}"))?;
    if layouts.next().is_some() {
        return Err(format!("Layout {layout_id:?} is ambiguous"));
    }
    if Some(layout.board_id.as_str()) != board_id {
        return Err(format!(
            "Layout {layout_id:?} does not belong to selected board"
        ));
    }
    if layout.part_ids.contains(&part_id.to_owned()) {
        return Err(format!(
            "Layout {layout_id:?} already contains part {:?}",
            part_id
        ));
    }
    if layout.matrix_ids.is_empty()
        || layout.matrix_ids.iter().any(|id| {
            !document.matrices.iter().any(|matrix| {
                &matrix.id == id && matrix.board_id.as_ref() == Some(&layout.board_id)
            })
        })
    {
        return Err(format!(
            "Layout {layout_id:?} has inconsistent matrix ownership"
        ));
    }
    Ok(())
}

pub(super) fn add_part_placement(
    document: &mut ProjectDoc,
    part: &Part,
    board_id: Option<&str>,
    definition: Option<&PartDefinition>,
    layout_id: Option<&str>,
) -> Result<Vec<String>, String> {
    if document.parts.iter().any(|existing| existing.id == part.id) {
        return Err(format!("Duplicate part {}", part.id));
    }
    if let Some(definition) = definition {
        if definition.id != part.definition_id {
            return Err(format!(
                "Definition {:?} does not match part definition {:?}",
                definition.id, part.definition_id
            ));
        }
        let mut existing = document
            .definitions
            .iter()
            .filter(|item| item.id == definition.id);
        match (existing.next(), existing.next()) {
            (Some(current), None) if current == definition => {}
            (None, None) => document.definitions.push(definition.clone()),
            _ => {
                return Err(format!(
                    "Definition {:?} already exists with different or ambiguous contents",
                    definition.id
                ));
            }
        }
    }
    if !geometry::part_valid(part, document) {
        return Err(format!("Unknown definition {}", part.definition_id));
    }

    let board_id = board_id
        .map(str::to_owned)
        .or_else(|| document.boards.first().map(|board| board.id.clone()));
    let board_index = board_id
        .as_deref()
        .map(|id| {
            let mut boards = document
                .boards
                .iter()
                .enumerate()
                .filter(|(_, board)| board.id == id);
            let (index, _) = boards.next().ok_or_else(|| format!("Unknown board {id}"))?;
            if boards.next().is_some() {
                return Err(format!("Board {id:?} is ambiguous"));
            }
            Ok(index)
        })
        .transpose()?;
    let board_outline = board_index
        .and_then(|index| document.boards.get(index))
        .map(|board| board.outline_ids.clone())
        .unwrap_or_default();
    if let Some(layout_id) = layout_id {
        validate_layout_placement(document, &part.id, board_id.as_deref(), layout_id)?;
    }

    if let Some(index) = board_index {
        document.boards[index].part_ids.push(part.id.clone());
    }
    let mut attached = false;
    for feature in &mut document.outline {
        if let OutlineFeature::PartEnvelope { id, part_ids, .. } = feature
            && board_outline.contains(id)
        {
            part_ids.push(part.id.clone());
            attached = true;
        }
    }
    if !attached
        && document.boards.is_empty()
        && let Some(OutlineFeature::PartEnvelope { part_ids, .. }) = document
            .outline
            .iter_mut()
            .find(|feature| matches!(feature, OutlineFeature::PartEnvelope { .. }))
    {
        part_ids.push(part.id.clone());
    }
    if let Some(layout_id) = layout_id {
        document
            .layouts
            .iter_mut()
            .find(|layout| layout.id == layout_id)
            .ok_or_else(|| format!("Unknown layout {layout_id}"))?
            .part_ids
            .push(part.id.clone());
    }
    // Ticket 12: drops onto a stored-gap half arrive board-space; storage is
    // half-frame, so convert at insertion. Rotations are frame-free.
    let mut stored = part.clone();
    // Ticket 13: an independent drop without an anchor takes the nearest key
    // of its half, keeping the drop point upright. Members, companions and
    // driven parts stay unanchored; a preset anchor is validated on use.
    if stored.anchor.is_none()
        && let Some(layout_id) = layout_id
        && !crate::matrix::layout::is_member_or_companion(document, &part.id)
        && document
            .constraint_driving_part(&part.id)
            .ok()
            .flatten()
            .is_none()
    {
        stored.anchor = crate::matrix::part_anchors::drop_anchor(document, layout_id, part.pose);
    }
    // A preset anchor is validated like a Pick: a stale key refuses instead
    // of silently falling back to the stored pose.
    if let Some(anchor) = stored.anchor.as_ref() {
        crate::matrix::part_anchors::validate_target(document, &stored, anchor)?;
    }
    if let Some(layout_id) = layout_id
        && let Some(offset) = layout::layout_half_offset(document, layout_id)
        && !layout::is_member_or_companion(document, &part.id)
    {
        stored.pose.at.x -= offset.x;
        stored.pose.at.y -= offset.y;
    }
    document.parts.push(stored);
    Ok(vec![part.id.clone()])
}

fn apply_set_keycap_size(
    doc: &mut ProjectDoc,
    sizes: &BTreeMap<String, Vec2>,
    moves: &[Position],
    offsets: &[KeycapCellOffset],
) -> Result<Vec<String>, String> {
    // Validate every entry before writing anything: one atomic typed
    // entry or nothing.
    for (id, size) in sizes {
        doc.parts
            .iter()
            .find(|part| &part.id == id)
            .ok_or_else(|| format!("Unknown key {id}"))?;
        if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
            return Err(format!("Keycap size for {id} must be positive and finite"));
        }
    }
    for position in moves {
        doc.parts
            .iter()
            .find(|part| part.id == position.id)
            .ok_or_else(|| format!("Unknown key {}", position.id))?;
        if !position.at.x.is_finite() || !position.at.y.is_finite() {
            return Err(format!("Keycap pose for {} must be finite", position.id));
        }
    }
    for cell in offsets {
        doc.matrices
            .iter()
            .find(|matrix| matrix.id == cell.matrix_id)
            .ok_or_else(|| format!("Unknown matrix {}", cell.matrix_id))?;
        if let Some(offset) = &cell.offset
            && (!offset.x.is_finite() || !offset.y.is_finite())
        {
            return Err(format!(
                "Keycap cell offset for {} is not finite",
                cell.matrix_id
            ));
        }
    }
    let mut changed = BTreeSet::new();
    for (id, size) in sizes {
        let part = doc
            .parts
            .iter_mut()
            .find(|part| &part.id == id)
            .ok_or_else(|| format!("Key {id} is missing"))?;
        part.keycap = Some(*size);
        changed.insert(id.clone());
    }
    for position in moves {
        let part = doc
            .parts
            .iter_mut()
            .find(|part| part.id == position.id)
            .ok_or_else(|| format!("Key {} is missing", position.id))?;
        part.pose.at = position.at;
        changed.insert(position.id.clone());
    }
    for cell in offsets {
        let matrix = doc
            .matrices
            .iter_mut()
            .find(|matrix| matrix.id == cell.matrix_id)
            .ok_or_else(|| format!("Unknown matrix {}", cell.matrix_id))?;
        crate::matrix::cell_mut(matrix, cell.row, cell.column).offset = cell.offset;
        changed.insert(cell.matrix_id.clone());
    }
    Ok(changed.into_iter().collect())
}

fn validate_movable_position(id: &str, locked: Option<bool>, at: Vec2) -> Result<(), String> {
    if locked == Some(true) {
        return Err(format!("Part {id} is locked"));
    }
    if !at.x.is_finite() || !at.y.is_finite() {
        return Err("Position must be finite".into());
    }
    Ok(())
}

fn apply_move_parts(doc: &mut ProjectDoc, positions: &[Position]) -> Result<Vec<String>, String> {
    let (mut changed, handled) = layout::move_keys(doc, positions)?;
    for position in positions {
        if handled.contains(&position.id) {
            continue;
        }
        if let Some(part) = mirrored_half::local_part_mut(doc, &position.id) {
            validate_movable_position(&position.id, part.locked, position.at)?;
            part.pose.at = position.at;
            // A moved local copy is an explicit placement: its edge anchor
            // detaches (its column anchor is already inert here) so the drop
            // sticks instead of re-solving.
            if part.anchor.as_ref().is_some_and(|anchor| anchor.is_edge()) {
                part.anchor = None;
            }
            super::promote_auto_gasket_tab(part);
            changed.push(part.id.clone());
            continue;
        }
        let Some(index) = doc.parts.iter().position(|part| part.id == position.id) else {
            return Err(format!("Unknown part {}", position.id));
        };
        validate_movable_position(&position.id, doc.parts[index].locked, position.at)?;
        let at = position.at;
        // Ticket 13: an anchored part re-solves Spread/Stagger from
        // the clamped drop instead of writing the pose.
        if doc.parts[index].anchor.is_some() {
            changed.extend(crate::matrix::part_anchors::move_anchored(
                doc,
                &position.id,
                at,
            )?);
            continue;
        }
        match constraints::retune_offset(doc, &position.id, at, None)? {
            Some(constraints::Retune::Mirror) => {
                return Err(constraints::mirror_drag_refusal(&position.id));
            }
            Some(constraints::Retune::Applied) => {
                changed.push(position.id.clone());
                continue;
            }
            None => {}
        }
        // Ticket 12: the drop commits board-space; storage converts.
        let stored = layout::stored_part_pose(
            doc,
            &position.id,
            Pose2 {
                at,
                rotation: doc.parts[index].pose.rotation,
            },
        );
        let part = &mut doc.parts[index];
        part.pose.at = stored.at;
        if doc
            .matrices
            .iter()
            .any(|matrix| matrix.part_ids.contains(&part.id))
        {
            crate::matrix::mark_override(part);
        }
        changed.push(part.id.clone());
    }
    // Anchored drops re-solve above without touching the stored part: a manual
    // move still takes ownership of any auto-placed tab it moves.
    for position in positions {
        if let Some(part) = doc
            .parts
            .iter_mut()
            .find(|part| part.id == position.id)
        {
            super::promote_auto_gasket_tab(part);
        }
    }
    Ok(changed)
}

fn apply_remove_parts(doc: &mut ProjectDoc, ids: &[String]) -> Result<Vec<String>, String> {
    let mut authored = Vec::new();
    let mut omitted = Vec::new();
    for id in ids {
        if let Some(pair_id) = mirrored_half::local_pair_id(doc, id) {
            omitted.extend(mirrored_half::set_exception(
                doc,
                &pair_id,
                id,
                HalfExceptionState::Omitted,
            )?);
        } else {
            authored.push(id.clone());
        }
    }
    let affected: Vec<_> = doc
        .matrices
        .iter()
        .filter(|matrix| matrix.part_ids.iter().any(|id| authored.contains(id)))
        .map(|matrix| matrix.id.clone())
        .collect();
    let ids = crate::matrix::removed_members(doc, &authored);
    // Overrides keyed by a removed source stop resolving: prune the
    // non-linking ones (`Local` copies are user-owned and stay orphaned).
    for pair in &mut doc.mirrored_pairs {
        pair.overrides.retain(|item| {
            !ids.contains(&item.source_id)
                || matches!(item.state, mirrored_half::MirrorOverride::Local(_))
        });
    }
    doc.constraints.retain(|constraint| {
        !ids.iter()
            .any(|id| id == constraint.source() || id == constraint.target())
    });
    doc.parts.retain(|part| !ids.contains(&part.id));
    for board in &mut doc.boards {
        board.part_ids.retain(|id| !ids.contains(id));
    }
    for net in &mut doc.nets {
        net.pins.retain(|pin| !ids.contains(&pin.part_id));
    }
    for feature in &mut doc.outline {
        if let OutlineFeature::PartEnvelope { part_ids, .. } = feature {
            part_ids.retain(|id| !ids.contains(id));
        }
    }
    for matrix in &mut doc.matrices {
        matrix.part_ids.retain(|id| !ids.contains(id));
    }
    for layout in &mut doc.layouts {
        layout.part_ids.retain(|id| !ids.contains(id));
    }
    // A linked refinement drops exactly the authored choices that required a
    // removed component, inside this same accepted edit, so the cleanup and the
    // removal share one Undo step and never retarget onto another component.
    // Ticket 12: removing either copy of a mirrored part drops its Part
    // correspondence, so no dangling record survives the removal.
    let mut changed = ids;
    changed.extend(omitted);
    let cleanup = outline_versions::prune_removed_sources(doc, &changed);
    changed.extend(cleanup);
    for matrix_id in affected {
        changed.extend(layout::sync(doc, &matrix_id)?);
    }
    Ok(changed)
}

pub(super) fn try_apply(
    doc: &mut ProjectDoc,
    op: &EditOperation,
) -> Option<Result<Vec<String>, String>> {
    Some(match op {
        EditOperation::SetKeycapSize {
            sizes,
            moves,
            offsets,
        } => apply_set_keycap_size(doc, sizes, moves, offsets),
        EditOperation::MoveParts { positions } => apply_move_parts(doc, positions),
        EditOperation::AddPart {
            part,
            board_id,
            definition,
            layout_id,
        } => add_part_placement(
            doc,
            part,
            board_id.as_deref(),
            definition.as_ref(),
            layout_id.as_deref(),
        ),
        EditOperation::AddMirrorOnlyPart {
            part,
            board_id,
            definition,
            layout_id,
        } => add_part_placement(
            doc,
            part,
            Some(board_id),
            definition.as_ref(),
            layout_id.as_deref(),
        ),
        EditOperation::SetMirroredPart { .. } => {
            Err("Use a mirror exception to change derived part ownership".into())
        }
        EditOperation::SetPartRotation { part_id, rotation } => {
            if let Some(part) = mirrored_half::local_part_mut(doc, part_id) {
                if !rotation.is_finite() || part.locked == Some(true) {
                    Err("Local mirror rotation requires an unlocked part and finite angle".into())
                } else {
                    part.pose.rotation = rotation.rem_euclid(360.0);
                    if part.anchor.as_ref().is_some_and(|anchor| anchor.is_edge()) {
                        part.anchor = None;
                    }
                    super::promote_auto_gasket_tab(part);
                    Ok(vec![part_id.to_owned()])
                }
            } else {
                // Edge-anchored tabs derive rotation from their edge; an
                // explicit rotation detaches the anchor and promotes the tab.
                let has_edge = doc.parts.iter().any(|part| {
                    part.id == *part_id
                        && part.anchor.as_ref().is_some_and(|anchor| anchor.is_edge())
                });
                if has_edge
                    && let Err(message) = crate::matrix::part_anchors::detach(doc, part_id)
                {
                    return Some(Err(message));
                }
                match layout::set_detached_part_rotation(doc, part_id, *rotation) {
                    Err(message) => Err(message),
                    Ok(changed) => {
                        if let Some(part) =
                            doc.parts.iter_mut().find(|part| part.id == *part_id)
                        {
                            super::promote_auto_gasket_tab(part);
                        }
                        Ok(changed)
                    }
                }
            }
        }
        EditOperation::RemoveParts { ids } => apply_remove_parts(doc, ids),
        _ => return None,
    })
}
