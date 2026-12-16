use super::edit_matrix;
use boardstudio_model::model::{EditOperation, Matrix, MatrixCell, Vec2};

fn update_cell(
    matrix: &mut Matrix,
    row: u32,
    column: u32,
    create: bool,
    update: impl FnOnce(&mut MatrixCell),
) {
    if let Some(cell) = matrix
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
        };
        update(&mut cell);
        matrix.cells.push(cell);
    }
}

pub fn set_cells_enabled(matrix: &Matrix, cells: &[(u32, u32)], enabled: bool) -> EditOperation {
    edit_matrix(matrix, |next| {
        for &(row, column) in cells {
            update_cell(next, row, column, true, |cell| cell.enabled = enabled);
        }
    })
}

fn edit_cell(
    matrix: &Matrix,
    row: u32,
    column: u32,
    create: bool,
    update: impl FnOnce(&mut MatrixCell),
) -> EditOperation {
    edit_matrix(matrix, |next| {
        update_cell(next, row, column, create, update)
    })
}

pub(super) fn set_cell_assembly(
    matrix: &Matrix,
    row: u32,
    column: u32,
    definition_id: String,
) -> EditOperation {
    edit_cell(matrix, row, column, true, |cell| {
        cell.definition_id = Some(definition_id.clone());
        cell.variant = Some(definition_id);
    })
}

pub(super) fn set_cell_attached(
    matrix: &Matrix,
    row: u32,
    column: u32,
    attached: &[(String, String)],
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
        cell.assemblies = assemblies;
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
