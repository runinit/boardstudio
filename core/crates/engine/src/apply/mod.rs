mod document;
mod layout;
mod matrix;
mod parts;

use super::*;

pub(super) fn validate_project_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Project name cannot be empty".into());
    }
    Ok(())
}

/// Decision 2: a manual edit takes ownership of an auto-placed gasket tab.
/// Clearing the auto mark promotes the tab to a hand tab, so automatic
/// removal on leaving PCB gasket never deletes user-edited tabs.
pub(super) fn promote_auto_gasket_tab(part: &mut Part) {
    use crate::mechanical::gasket::shared::{
        AUTO_PLACED_GASKET_TAB_PROP, is_auto_placed_gasket_tab,
    };
    if !is_auto_placed_gasket_tab(part) {
        return;
    }
    if let Some(properties) = part.properties.as_mut() {
        properties.remove(AUTO_PLACED_GASKET_TAB_PROP);
        if properties.is_empty() {
            part.properties = None;
        }
    }
}

pub(crate) fn require_board<'a>(doc: &'a ProjectDoc, board_id: &str) -> Result<&'a Board, String> {
    doc.boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or_else(|| format!("Unknown board {board_id}"))
}

pub(crate) fn affects_outline(op: &EditOperation) -> bool {
    if let EditOperation::ApplyMechanicalEdit { edit } = op {
        return crate::mechanical::edit::affects_outline(&edit.change);
    }
    if let EditOperation::ApplyMechanicalEdits { edits } = op {
        return edits
            .iter()
            .any(|edit| crate::mechanical::edit::affects_outline(&edit.change));
    }
    if let EditOperation::ApplyOutlineEdit { edit } = op {
        return crate::outline_edit::affects_outline(&edit.change);
    }
    matches!(
        op,
        EditOperation::SetMountedModule {
            host_connector_definition: Some(_),
            ..
        } | EditOperation::MoveParts { .. }
            | EditOperation::SetKeycapSize { .. }
            | EditOperation::AddPart { .. }
            | EditOperation::PlaceAssembly { .. }
            | EditOperation::AddMirrorOnlyPart { .. }
            | EditOperation::RemoveParts { .. }
            | EditOperation::RemoveMatrix { .. }
            | EditOperation::SetMatrixCellsEnabled { .. }
            | EditOperation::RemoveSelectedMatrixCells { .. }
            | EditOperation::RemoveMatrixCells { .. }
            | EditOperation::RemoveMatrixRow { .. }
            | EditOperation::RemoveMatrixColumn { .. }
            | EditOperation::SetMatrix { .. }
            | EditOperation::SetMatrixSplay { .. }
            | EditOperation::SetMatrixPlacement { .. }
            | EditOperation::CreateMirroredPair { .. }
            | EditOperation::CreateMirroredHalf { .. }
            | EditOperation::SetLayout { .. }
            | EditOperation::SetSplitGap { .. }
            | EditOperation::SetMirroredPart { .. }
            | EditOperation::SetPartAnchor { .. }
            | EditOperation::SetPartAnchorFollow { .. }
            | EditOperation::DetachPartAnchor { .. }
            | EditOperation::SetPartAnchorValues { .. }
            | EditOperation::SetPartRotation { .. }
            | EditOperation::SetConstraint { .. }
            | EditOperation::RemoveConstraint { .. }
            | EditOperation::ReplaceDocument { .. }
    )
}

#[cfg(test)]
pub(crate) fn apply(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    op: &EditOperation,
) -> Result<Vec<String>, String> {
    apply_with_ledger(
        doc,
        board_contours,
        op,
        &mechanical::edit::MechanicalIdentityLedger::default(),
    )
}

// Recursive and staged edits dispatch known operations and cannot replace the document.
pub(super) fn apply_unscripted(
    doc: &mut ProjectDoc,
    op: &EditOperation,
) -> Result<Vec<String>, String> {
    apply_with_ledger(
        doc,
        &[],
        op,
        &mechanical::edit::MechanicalIdentityLedger::default(),
    )
}

pub(crate) fn apply_with_ledger(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    op: &EditOperation,
    identities: &mechanical::edit::MechanicalIdentityLedger,
) -> Result<Vec<String>, String> {
    if let Some(result) = matrix::try_apply(doc, op)
        .or_else(|| parts::try_apply(doc, op))
        .or_else(|| layout::try_apply(doc, board_contours, op, identities))
        .or_else(|| document::try_apply(doc, op))
    {
        return result;
    }
    match op {
        EditOperation::SetModuleDefinition { definition } => {
            modules::set_definition(doc, definition)
        }
        EditOperation::SetMountedModule {
            instance,
            definition,
            host_connector_definition,
        } => modules::set(
            doc,
            instance,
            definition.as_deref(),
            host_connector_definition.as_deref(),
        ),
        EditOperation::RemoveMountedModule { id } => modules::remove(doc, id),
        EditOperation::EmbedModuleCircuit {
            id,
            definition,
            host_board_id,
            pose,
            side,
            joins,
        } => modules::embed(
            doc,
            id,
            definition,
            host_board_id,
            *pose,
            side.clone(),
            joins,
        ),
        EditOperation::RemoveEmbeddedCircuit { id } => modules::remove_circuit(doc, id),
        EditOperation::SetInputScanMode { part_id, mode } => {
            inputs::set_scan_mode(doc, part_id, *mode)
        }
        EditOperation::EditKeymap { change } => {
            let resolved = mirrored_half::project_document(doc);
            keymap::apply_edit_resolved(doc, resolved.geometry(), change)
        }
        EditOperation::SetKeyBinding { .. } | EditOperation::SetKeycapKey { .. } => {
            let resolved = mirrored_half::project_document(doc);
            keycaps::apply_key_edit(doc, resolved.geometry(), op)
        }
        EditOperation::SetKeycapBoard { .. } | EditOperation::SetMatrixKeycaps { .. } => {
            keycaps::apply_edit(doc, op)
        }
        EditOperation::ConvertOffsetConstraint { constraint_id, to } => {
            constraints::convert_offset(doc, constraint_id, *to)
        }
        EditOperation::ApplyMechanicalEdit { edit } => {
            crate::mechanical::edit::apply_with_ledger(doc, board_contours, edit, identities)
        }
        EditOperation::ApplyMechanicalEdits { edits } => {
            crate::mechanical::edit::apply_batch_with_ledger(doc, board_contours, edits, identities)
        }
        EditOperation::ApplyOutlineEdit { edit } => crate::outline_edit::apply(doc, edit),
        _ => unreachable!("handled by submodule dispatch"),
    }
}
