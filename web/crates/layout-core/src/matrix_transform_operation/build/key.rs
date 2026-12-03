use super::cells::{
    set_cell_assemblies_local, set_cell_assembly, set_cell_attached, set_cell_enabled,
    set_cell_transform,
};
use crate::matrix_transform_operation::fields::{
    KeyHalfException, MatrixTransformField, MatrixTransformValue,
};
use crate::matrix_transform_operation::placement::{
    PlacementParameter, PlacementValue, placement_operation,
};
use boardstudio_model::model::{
    EditOperation, Follow, HalfExceptionState, Matrix, MatrixAnchor, MirroredItemKind, Vec2,
};

/// The selected key's current state, as captured in its transform fields.
pub(super) struct KeyContext<'a> {
    pub(super) row: u32,
    pub(super) column: u32,
    pub(super) offset: Vec2,
    pub(super) shift: Vec2,
    pub(super) mirror_target: bool,
    pub(super) half_exception: Option<&'a KeyHalfException>,
}

pub(super) fn build_key_operation(
    matrix: &Matrix,
    key: KeyContext<'_>,
    field: MatrixTransformField,
    value: MatrixTransformValue,
) -> Result<EditOperation, String> {
    let KeyContext {
        row,
        column,
        offset,
        shift,
        mirror_target,
        half_exception,
    } = key;
    use MatrixTransformField as Field;
    use MatrixTransformValue as Value;
    match (field, value) {
        (Field::DeleteSelection, Value::Bool(_)) => Ok(EditOperation::RemoveMatrixCells {
            matrix_id: matrix.id.clone(),
            cells: vec![(row, column)],
        }),
        (Field::KeyOffsetX, Value::Number(x)) => Ok(set_cell_transform(
            matrix,
            row,
            column,
            Vec2 { x, y: offset.y },
            None,
        )),
        (Field::KeyOffsetY, Value::Number(y)) => Ok(set_cell_transform(
            matrix,
            row,
            column,
            Vec2 { x: offset.x, y },
            None,
        )),
        (Field::KeyShiftX, Value::Number(x)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::KeyShift { row, column },
            PlacementValue::Shift(Vec2 { x, y: shift.y }),
        )),
        (Field::KeyShiftY, Value::Number(y)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::KeyShift { row, column },
            PlacementValue::Shift(Vec2 { x: shift.x, y }),
        )),
        (Field::KeyBend, Value::Number(bend)) => Ok(placement_operation(
            &matrix.id,
            PlacementParameter::KeyBend { row, column },
            PlacementValue::Bend(bend),
        )),
        (Field::KeyRotation, Value::Number(rotation)) => Ok(set_cell_transform(
            matrix,
            row,
            column,
            offset,
            Some(rotation),
        )),
        (Field::KeyAttached, Value::Attached(next_list)) => Ok(set_cell_attached(
            matrix,
            row,
            column,
            &next_list,
            mirror_target,
        )),
        (Field::KeyAssembly, Value::Text(definition_id)) => Ok(set_cell_assembly(
            matrix,
            row,
            column,
            definition_id,
            mirror_target,
        )),
        (Field::KeyAssembliesLocal, Value::Bool(local)) => {
            Ok(set_cell_assemblies_local(matrix, row, column, local))
        }
        (Field::KeyEnabled, Value::Bool(enabled)) => {
            Ok(set_cell_enabled(matrix, row, column, enabled))
        }
        (Field::KeyOmit, Value::Bool(omit)) => {
            let Some(exception) = half_exception else {
                return Err("The key is not a mirrored key with a linked counterpart.".into());
            };
            Ok(EditOperation::SetHalfException {
                pair_id: exception.pair_id.clone(),
                kind: MirroredItemKind::Part,
                mirror_id: exception.mirror_id.clone(),
                state: if omit {
                    HalfExceptionState::Omitted
                } else {
                    HalfExceptionState::Linked
                },
            })
        }
        (Field::KeyAddAnchoredMatrix, Value::Text(id)) => {
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
            {
                return Err("Matrix ID must use letters, digits, _ or -".into());
            }
            if row >= matrix.rows || column >= matrix.columns {
                return Err("The selected key no longer exists.".into());
            }
            Ok(EditOperation::AddAnchoredMatrix {
                id,
                anchor: MatrixAnchor {
                    matrix_id: matrix.id.clone(),
                    row,
                    column,
                    follow: Follow::default(),
                    aggregate: None,
                },
            })
        }
        (Field::KeyTransformReset, Value::CellTransform { offset, rotation }) => Ok(
            set_cell_transform(matrix, row, column, offset, Some(rotation)),
        ),
        _ => Err("This transform field no longer matches the selected matrix context.".into()),
    }
}
