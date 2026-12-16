use crate::matrix_transform_operation::fields::{
    MatrixTransformField as Field, MatrixTransformValue as Value,
};
use crate::matrix_transform_operation::placement::{
    PlacementParameter as Parameter, PlacementValue as Placement, convert_offset_operation,
    placement_operation,
};
use boardstudio_model::model::{
    EditOperation, Matrix, MatrixSplayAffect, MatrixSplayChange, Vec2, convert_offset_available,
};

pub(super) fn build_row_operation(
    matrix: &Matrix,
    row: u32,
    offset: Vec2,
    shift: Vec2,
    field: Field,
    value: Value,
) -> Result<EditOperation, String> {
    let place = |parameter, value| Ok(placement_operation(&matrix.id, parameter, value));
    let set_offset = |v| place(Parameter::RowOffset { row }, Placement::Offset(v));
    let set_shift = |v| place(Parameter::RowShift { row }, Placement::Shift(v));
    match (field, value) {
        (Field::DeleteSelection, Value::Bool(_)) => Ok(EditOperation::RemoveMatrixRow {
            matrix_id: matrix.id.clone(),
            row,
        }),
        (Field::RowOffsetX, Value::Number(x)) => set_offset(Vec2 { x, ..offset }),
        (Field::RowOffsetY, Value::Number(y)) => set_offset(Vec2 { y, ..offset }),
        (Field::RowOffsetReset, Value::Offset(next)) => set_offset(next),
        (Field::RowShiftX, Value::Number(x)) => set_shift(Vec2 { x, ..shift }),
        (Field::RowShiftY, Value::Number(y)) => set_shift(Vec2 { y, ..shift }),
        (Field::RowBend, Value::Number(bend)) => {
            place(Parameter::RowBend { row }, Placement::Bend(bend))
        }
        (Field::RowPadding, Value::Number(padding)) => {
            place(Parameter::RowPadding { row }, Placement::Padding(padding))
        }
        _ => Err(super::FIELD_MISMATCH.into()),
    }
}

pub(super) fn build_column_operation(
    matrix: &Matrix,
    column: u32,
    offset: Vec2,
    splay_origin: Vec2,
    field: Field,
    value: Value,
    affect: MatrixSplayAffect,
) -> Result<EditOperation, String> {
    let place = |parameter, value| Ok(placement_operation(&matrix.id, parameter, value));
    let set_offset = |v| place(Parameter::ColumnOffset { column }, Placement::Offset(v));
    let splay = |change| Ok(set_splay(matrix, column, change));
    let origin = |world| splay(MatrixSplayChange::Origin { world });
    match (field, value) {
        (Field::DeleteSelection, Value::Bool(_)) => Ok(EditOperation::RemoveMatrixColumn {
            matrix_id: matrix.id.clone(),
            column,
        }),
        (Field::ColumnOffsetX, Value::Number(x)) => set_offset(Vec2 { x, ..offset }),
        (Field::ColumnOffsetY, Value::Number(y)) => set_offset(Vec2 { y, ..offset }),
        (Field::ColumnOffsetReset, Value::Offset(next)) => set_offset(next),
        (Field::ColumnOffsetConvert, _) => {
            convert_offset_available(matrix, column)?;
            Ok(convert_offset_operation(&matrix.id, column))
        }
        (Field::ColumnStagger, Value::Number(stagger)) => {
            place(Parameter::Stagger { column }, Placement::Stagger(stagger))
        }
        (Field::ColumnSpread, Value::Number(spread)) => place(
            Parameter::ColumnSpread { column },
            Placement::Spread(spread),
        ),
        (Field::ColumnSplay, Value::Number(angle)) => {
            splay(MatrixSplayChange::Angle { angle, affect })
        }
        (Field::SplayOriginMode, Value::OriginMode(custom)) => {
            origin(custom.then_some(splay_origin))
        }
        (Field::SplayOriginX, Value::Number(x)) => origin(Some(Vec2 { x, ..splay_origin })),
        (Field::SplayOriginY, Value::Number(y)) => origin(Some(Vec2 { y, ..splay_origin })),
        (Field::SplayOriginPoint, Value::Point(point)) => origin(Some(point)),
        (Field::SplayOriginSwingPoint, Value::Point(point)) => {
            splay(MatrixSplayChange::OriginSwing { world: Some(point) })
        }
        _ => Err(super::FIELD_MISMATCH.into()),
    }
}

pub(crate) fn set_splay(matrix: &Matrix, column: u32, change: MatrixSplayChange) -> EditOperation {
    EditOperation::SetMatrixSplay {
        matrix_id: matrix.id.clone(),
        column,
        change,
    }
}
