use boardstudio_model::model::{EditOperation, Matrix, MatrixCell, Vec2};

pub(super) fn set_matrix(matrix: Matrix) -> EditOperation {
    EditOperation::SetMatrix {
        matrix,
        definitions: None,
    }
}

fn edit_cell(
    matrix: &Matrix,
    row: u32,
    column: u32,
    create: bool,
    update: impl FnOnce(&mut MatrixCell),
) -> EditOperation {
    let mut next = matrix.clone();
    if let Some(cell) = next
        .cells
        .iter_mut()
        .find(|cell| cell.row == row && cell.column == column)
    {
        update(cell);
    } else if create {
        let mut cell = MatrixCell {
            shift: None,
            bend: None,
            deleted: false,
            row,
            column,
            enabled: true,
            definition_id: None,
            variant: None,
            offset: None,
            rotation: None,
            assemblies: Vec::new(),
            assemblies_local: None,
        };
        update(&mut cell);
        next.cells.push(cell);
    }
    set_matrix(next)
}

pub fn set_cells_enabled(matrix: &Matrix, cells: &[(u32, u32)], enabled: bool) -> EditOperation {
    let mut next = matrix.clone();
    for &(row, column) in cells {
        if let EditOperation::SetMatrix {
            matrix: updated, ..
        } = edit_cell(&next, row, column, true, |cell| cell.enabled = enabled)
        {
            next = updated;
        }
    }
    set_matrix(next)
}

pub(super) fn set_cell_enabled(
    matrix: &Matrix,
    row: u32,
    column: u32,
    enabled: bool,
) -> EditOperation {
    edit_cell(matrix, row, column, true, |cell| cell.enabled = enabled)
}

/// Only a linked mirror target keeps an assembly edit local to its key, like the reference
/// Workbench; edits on the canonical half must keep propagating to the paired half.
pub(super) fn set_cell_assembly(
    matrix: &Matrix,
    row: u32,
    column: u32,
    definition_id: String,
    mirror_target: bool,
) -> EditOperation {
    edit_cell(matrix, row, column, true, |cell| {
        let changed = cell.definition_id.as_deref() != Some(definition_id.as_str())
            || cell.variant.as_deref() != Some(definition_id.as_str());
        cell.definition_id = Some(definition_id.clone());
        cell.variant = Some(definition_id);
        if changed && mirror_target {
            cell.assemblies_local = Some(true);
        }
    })
}

pub(super) fn set_cell_attached(
    matrix: &Matrix,
    row: u32,
    column: u32,
    attached: &[(String, String)],
    mirror_target: bool,
) -> EditOperation {
    edit_cell(matrix, row, column, false, |cell| {
        let assemblies: Vec<_> = cell
            .assemblies
            .iter()
            .filter_map(|assembly| {
                attached
                    .iter()
                    .find(|(id, _)| *id == assembly.id)
                    .map(|(_, definition_id)| {
                        let mut assembly = assembly.clone();
                        assembly.definition_id = definition_id.clone();
                        assembly
                    })
            })
            .collect();
        if mirror_target && assemblies != cell.assemblies {
            cell.assemblies_local = Some(true);
        }
        cell.assemblies = assemblies;
    })
}

pub(super) fn set_cell_assemblies_local(
    matrix: &Matrix,
    row: u32,
    column: u32,
    local: bool,
) -> EditOperation {
    edit_cell(matrix, row, column, false, |cell| {
        cell.assemblies_local = Some(local);
    })
}

pub(super) fn set_cell_transform(
    matrix: &Matrix,
    row: u32,
    column: u32,
    offset: Vec2,
    rotation: Option<f64>,
) -> EditOperation {
    edit_cell(matrix, row, column, true, |cell| {
        cell.offset = Some(offset);
        if let Some(rotation) = rotation {
            cell.rotation = Some(rotation);
        }
    })
}
