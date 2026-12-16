//! `build_operation`: one accepted Inspector field edit becomes one existing edit operation.

mod cells;
mod key;
mod matrix;
mod row_column;

use super::{MatrixTransformField, MatrixTransformFields, MatrixTransformValue};
use boardstudio_model::model::{EditOperation, Matrix, MatrixSplayAffect};
pub use cells::set_cells_enabled;
pub(crate) use row_column::set_splay;

const FIELD_MISMATCH: &str = "This transform field no longer matches the selected matrix context.";

fn edit_matrix(matrix: &Matrix, update: impl FnOnce(&mut Matrix)) -> EditOperation {
    let mut next = matrix.clone();
    update(&mut next);
    EditOperation::SetMatrix {
        matrix: next,
        definitions: None,
    }
}

pub fn build_operation(
    matrix: &Matrix,
    fields: &MatrixTransformFields,
    field: MatrixTransformField,
    value: MatrixTransformValue,
    affect: MatrixSplayAffect,
) -> Result<EditOperation, String> {
    match fields {
        MatrixTransformFields::Matrix {
            mirror_y_locked,
            anchor,
            ..
        } => {
            matrix::build_matrix_operation(matrix, *mirror_y_locked, anchor.as_ref(), field, value)
        }
        MatrixTransformFields::Row {
            row, offset, shift, ..
        } => row_column::build_row_operation(matrix, *row, *offset, *shift, field, value),
        MatrixTransformFields::Column {
            column,
            offset,
            splay_origin,
            ..
        } => row_column::build_column_operation(
            matrix,
            *column,
            *offset,
            *splay_origin,
            field,
            value,
            affect,
        ),
        MatrixTransformFields::Key {
            row,
            column,
            offset,
            shift,
            mirror_target,
            half_exception,
            ..
        } => key::build_key_operation(
            matrix,
            key::KeyContext {
                row: *row,
                column: *column,
                offset: *offset,
                shift: *shift,
                mirror_target: *mirror_target,
                half_exception: half_exception.as_ref(),
            },
            field,
            value,
        ),
    }
}
