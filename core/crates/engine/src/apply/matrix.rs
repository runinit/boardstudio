use super::apply_unscripted;
use crate::*;

fn carry_moved(
    doc: &mut ProjectDoc,
    f: impl FnOnce(&mut ProjectDoc) -> Result<Vec<String>, String>,
) -> Result<Vec<String>, String> {
    crate::matrix::placement::carrying_authored_companions(
        doc,
        crate::matrix::placement::Reported::Moved,
        f,
    )
}

/// Decision 2: anchor edits (pick, follow, values, detach) are manual edits:
/// on success they promote the auto-placed tab they touch.
fn promote_after_anchor_edit(
    doc: &mut ProjectDoc,
    part_id: &str,
    result: Result<Vec<String>, String>,
) -> Result<Vec<String>, String> {
    let changed = result?;
    if let Some(part) = doc.parts.iter_mut().find(|part| part.id == part_id) {
        super::promote_auto_gasket_tab(part);
    }
    Ok(changed)
}

fn apply_remove_matrix(doc: &mut ProjectDoc, id: &str) -> Result<Vec<String>, String> {
    let ids = doc
        .matrices
        .iter()
        .find(|matrix| matrix.id == id)
        .ok_or("Matrix does not exist")?
        .part_ids
        .clone();
    // Dependants keep their current world frame instead of dangling.
    let mut detached = crate::matrix::anchors::detach_dependants(doc, id)?;
    // Ticket 21: linked partners follow the deletion or survive it
    // complete; only defunct pair records retire.
    let follow = layout::plan_linked_matrix_removal(doc, id, &mut detached)?;
    for gone in std::iter::once(id.to_owned())
        .chain(follow.matrices.clone())
        .chain(follow.retired.clone())
    {
        layout::remove_matrix(doc, &gone);
    }
    let mut ids = ids;
    ids.extend(follow.part_ids);
    let mut changed = apply_unscripted(doc, &EditOperation::RemoveParts { ids })?;
    changed.append(&mut detached);
    doc.matrices.retain(|matrix| {
        matrix.id != id
            && !follow.matrices.contains(&matrix.id)
            && !follow.retired.contains(&matrix.id)
    });
    let mut empty_owned: std::collections::BTreeSet<_> = std::collections::BTreeSet::new();
    for gone in std::iter::once(id.to_owned()).chain(follow.matrices.clone()) {
        let prefix = format!("matrix/{gone}/net/");
        empty_owned.extend(
            doc.nets
                .iter()
                .filter(|net| net.id.starts_with(&prefix) && net.pins.is_empty())
                .map(|net| net.id.clone()),
        );
    }
    doc.nets.retain(|net| !empty_owned.contains(&net.id));
    for board in &mut doc.boards {
        board.net_ids.retain(|id| !empty_owned.contains(id));
    }
    changed.push(id.to_owned());
    changed.extend(follow.matrices);
    changed.extend(follow.retired);
    Ok(changed)
}

fn apply_set_matrix(
    doc: &mut ProjectDoc,
    matrix: &Matrix,
    definitions: Option<&[PartDefinition]>,
) -> Result<Vec<String>, String> {
    crate::matrix::placement::carrying_authored_companions(
        doc,
        crate::matrix::placement::Reported::PreserveEditReport,
        |doc| {
            let mut changed = vec![];
            let mut provided = BTreeSet::new();
            for definition in definitions.into_iter().flatten() {
                if definition.id.trim().is_empty() || !provided.insert(&definition.id) {
                    return Err("Matrix definition ID is invalid or duplicated".into());
                }
                if let Some(existing) = doc.definitions.iter().find(|item| item.id == definition.id)
                {
                    if existing != definition {
                        return Err(format!("Conflicting definition {}", definition.id));
                    }
                    continue;
                }
                doc.definitions.push(definition.clone());
                changed.push(definition.id.clone());
            }
            // Ticket 21: an absent matrix has no independent storage
            // state; refuse before any detach side effect.
            layout::refuse_omitted_storage_edit(doc, &matrix.id, &[])?;
            if let Some(previous) = doc
                .matrices
                .iter()
                .find(|item| item.id == matrix.id)
                .cloned()
            {
                // Shrinking never retargets an anchor onto a new key at an old
                // coordinate: dependants of removed slots detach with their frame.
                changed.extend(crate::matrix::anchors::detach_out_of_range(
                    doc,
                    &matrix.id,
                    matrix.rows,
                    matrix.columns,
                )?);
                crate::matrix::anchors::check_anchored_frame_change(doc, &previous, matrix)?;
            }
            changed.extend(crate::matrix::set_matrix(doc, matrix)?);
            changed.extend(layout::sync(doc, &matrix.id)?);
            layout::sync_member_pairs(doc, &matrix.id)?;
            Ok(changed)
        },
    )
}

fn apply_matrix_transform(
    doc: &mut ProjectDoc,
    matrix_id: &str,
    reported: crate::matrix::placement::Reported,
    update: impl FnOnce(&Matrix, &ProjectDoc) -> Result<Matrix, String>,
) -> Result<Vec<String>, String> {
    // Ticket 21: an absent matrix has no independent storage state.
    layout::refuse_omitted_storage_edit(doc, matrix_id, &[])?;
    let current = doc
        .matrices
        .iter()
        .find(|matrix| matrix.id == matrix_id)
        .ok_or("Matrix not found")?;
    let matrix = update(current, doc)?;
    if matrix == *current {
        return Ok(Vec::new());
    }
    crate::matrix::placement::carrying_authored_companions(doc, reported, |doc| {
        let mut changed = crate::matrix::set_matrix(doc, &matrix)?;
        changed.extend(layout::sync(doc, matrix_id)?);
        Ok(changed)
    })
}

pub(super) fn try_apply(
    doc: &mut ProjectDoc,
    op: &EditOperation,
) -> Option<Result<Vec<String>, String>> {
    use crate::matrix::{anchors, deletion, part_anchors, placement, splay};
    Some(match op {
        EditOperation::SetPartAnchor { part_id, anchor } => {
            let result = part_anchors::set_anchor(doc, part_id, anchor);
            promote_after_anchor_edit(doc, part_id, result)
        }
        EditOperation::SetPartAnchorFollow { part_id, follow } => {
            let result = part_anchors::set_follow(doc, part_id, follow);
            promote_after_anchor_edit(doc, part_id, result)
        }
        EditOperation::DetachPartAnchor { part_id } => {
            let result = part_anchors::detach(doc, part_id);
            promote_after_anchor_edit(doc, part_id, result)
        }
        EditOperation::SetPartAnchorValues { part_id, change } => {
            let result = part_anchors::set_value(doc, part_id, change);
            promote_after_anchor_edit(doc, part_id, result)
        }
        EditOperation::RemoveMatrix { id } => apply_remove_matrix(doc, id),
        EditOperation::SetMatrixCellsEnabled { cells, enabled } => {
            deletion::edit_selected_cells(doc, cells, Some(*enabled))
        }
        EditOperation::RemoveSelectedMatrixCells { cells } => {
            deletion::edit_selected_cells(doc, cells, None)
        }
        EditOperation::RemoveMatrixCells { matrix_id, cells } => {
            deletion::remove_cells(doc, matrix_id, cells)
        }
        EditOperation::RemoveMatrixRow { matrix_id, row } => {
            deletion::remove_axis(doc, matrix_id, *row, true, apply_unscripted)
        }
        EditOperation::RemoveMatrixColumn { matrix_id, column } => {
            deletion::remove_axis(doc, matrix_id, *column, false, apply_unscripted)
        }
        EditOperation::SetMatrix {
            matrix,
            definitions,
        } => apply_set_matrix(doc, matrix, definitions.as_deref()),
        EditOperation::SetMatrixSplay {
            matrix_id,
            column,
            change,
        } => apply_matrix_transform(doc, matrix_id, placement::Reported::Touched, |c, d| {
            splay::update(c, *column, change, d)
        }),
        EditOperation::SetMatrixPlacement { matrix_id, change } => {
            apply_matrix_transform(doc, matrix_id, placement::Reported::Moved, |c, d| {
                placement::update(c, change, d)
            })
        }
        EditOperation::AddAnchoredMatrix { id, anchor } => {
            carry_moved(doc, |d| anchors::add(d, id, anchor))
        }
        EditOperation::SetMatrixAnchor { matrix_id, anchor } => {
            carry_moved(doc, |d| anchors::set_anchor(d, matrix_id, anchor))
        }
        EditOperation::DetachMatrixAnchor { matrix_id } => {
            carry_moved(doc, |d| anchors::detach(d, matrix_id))
        }
        EditOperation::DetachMatrixAnchorConfirmed {
            matrix_id,
            local_matrix_id,
        } => carry_moved(doc, |d| {
            anchors::detach_confirmed(d, matrix_id, local_matrix_id)
        }),
        _ => return None,
    })
}
