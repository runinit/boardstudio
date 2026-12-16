use crate::matrix_transform_operation::fields::{MatrixTransformField, MatrixTransformValue};
use crate::matrix_transform_operation::placement::{
    PlacementParameter, PlacementValue, convert_offset_operation, placement_operation,
};
use boardstudio_model::model::{
    EditOperation, Matrix, MatrixSplayAffect, MatrixSplayChange, Vec2, convert_offset_available,
};

pub(super) fn build_row_operation(
    matrix: &Matrix,
    row: u32,
    offset: Vec2,
    shift: Vec2,
    field: MatrixTransformField,
    value: MatrixTransformValue,
) -> Result<EditOperation, String> {
    use MatrixTransformField as Field;
    use MatrixTransformValue as Value;
    match (field, value) {
        (Field::DeleteSelection, Value::Bool(_)) => Ok(EditOperation::RemoveMatrixRow {
            matrix_id: matrix.id.clone(),
            row,
        }),
        (Field::RowOffsetX, Value::Number(x)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::RowOffset { row },
            PlacementValue::Offset(Vec2 { x, y: offset.y }),
        )),
        (Field::RowOffsetY, Value::Number(y)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::RowOffset { row },
            PlacementValue::Offset(Vec2 { x: offset.x, y }),
        )),
        (Field::RowOffsetReset, Value::Offset(next_offset)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::RowOffset { row },
            PlacementValue::Offset(next_offset),
        )),
        (Field::RowShiftX, Value::Number(x)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::RowShift { row },
            PlacementValue::Shift(Vec2 { x, y: shift.y }),
        )),
        (Field::RowShiftY, Value::Number(y)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::RowShift { row },
            PlacementValue::Shift(Vec2 { x: shift.x, y }),
        )),
        (Field::RowBend, Value::Number(bend)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::RowBend { row },
            PlacementValue::Bend(bend),
        )),
        (Field::RowPadding, Value::Number(padding)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::RowPadding { row },
            PlacementValue::Padding(padding),
        )),
        _ => Err("This transform field no longer matches the selected matrix context.".into()),
    }
}

pub(super) fn build_column_operation(
    matrix: &Matrix,
    column: u32,
    offset: Vec2,
    splay_origin: Vec2,
    field: MatrixTransformField,
    value: MatrixTransformValue,
    affect: MatrixSplayAffect,
) -> Result<EditOperation, String> {
    use MatrixTransformField as Field;
    use MatrixTransformValue as Value;
    match (field, value) {
        (Field::DeleteSelection, Value::Bool(_)) => Ok(EditOperation::RemoveMatrixColumn {
            matrix_id: matrix.id.clone(),
            column,
        }),
        (Field::ColumnOffsetX, Value::Number(x)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::ColumnOffset { column },
            PlacementValue::Offset(Vec2 { x, y: offset.y }),
        )),
        (Field::ColumnOffsetY, Value::Number(y)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::ColumnOffset { column },
            PlacementValue::Offset(Vec2 { x: offset.x, y }),
        )),
        (Field::ColumnOffsetReset, Value::Offset(next_offset)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::ColumnOffset { column },
            PlacementValue::Offset(next_offset),
        )),
        (Field::ColumnOffsetConvert, _) => {
            convert_offset_available(matrix, column)?;
            Ok(convert_offset_operation(&matrix.id, column))
        }
        (Field::ColumnStagger, Value::Number(stagger)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::Stagger { column },
            PlacementValue::Stagger(stagger),
        )),
        (Field::ColumnSpread, Value::Number(spread)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::ColumnSpread { column },
            PlacementValue::Spread(spread),
        )),
        (Field::ColumnSplay, Value::Number(angle)) => Ok(set_splay(
            matrix,
            column,
            MatrixSplayChange::Angle { angle, affect },
        )),
        (Field::SplayOriginMode, Value::OriginMode(custom)) => Ok(set_splay(
            matrix,
            column,
            MatrixSplayChange::Origin {
                world: custom.then_some(splay_origin),
            },
        )),
        (Field::SplayOriginX, Value::Number(x)) => Ok(set_splay(
            matrix,
            column,
            MatrixSplayChange::Origin {
                world: Some(Vec2 {
                    x,
                    y: splay_origin.y,
                }),
            },
        )),
        (Field::SplayOriginY, Value::Number(y)) => Ok(set_splay(
            matrix,
            column,
            MatrixSplayChange::Origin {
                world: Some(Vec2 {
                    x: splay_origin.x,
                    y,
                }),
            },
        )),
        (Field::SplayOriginPoint, Value::Point(point)) => Ok(set_splay(
            matrix,
            column,
            MatrixSplayChange::Origin { world: Some(point) },
        )),
        (Field::SplayOriginSwingPoint, Value::Point(point)) => Ok(set_splay(
            matrix,
            column,
            MatrixSplayChange::OriginSwing { world: Some(point) },
        )),
        _ => Err("This transform field no longer matches the selected matrix context.".into()),
    }
}

pub(crate) fn set_splay(matrix: &Matrix, column: u32, change: MatrixSplayChange) -> EditOperation {
    EditOperation::SetMatrixSplay {
        matrix_id: matrix.id.clone(),
        column,
        change,
    }
}
