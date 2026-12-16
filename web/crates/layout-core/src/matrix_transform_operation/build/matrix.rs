use super::edit_matrix;
use crate::matrix_transform_operation::fields::{
    MatrixTransformField as Field, MatrixTransformValue as Value,
};
use boardstudio_model::model::{AggregateAnchor, EditOperation, Matrix, MatrixAnchor, Mirror};

pub(super) fn build_matrix_operation(
    matrix: &Matrix,
    mirror_y_locked: bool,
    anchor: Option<&MatrixAnchor>,
    field: Field,
    value: Value,
) -> Result<EditOperation, String> {
    let anchor = match (anchor, field, value) {
        (_, Field::DeleteSelection, Value::Bool(_)) => {
            return Ok(EditOperation::RemoveMatrix {
                id: matrix.id.clone(),
            });
        }
        (_, Field::MatrixDetach, Value::Bool(true)) => {
            return Ok(EditOperation::DetachMatrixAnchor {
                matrix_id: matrix.id.clone(),
            });
        }
        (_, Field::OriginX, Value::Number(x)) => {
            return Ok(edit_matrix(matrix, |next| next.origin.x = x));
        }
        (_, Field::OriginY, Value::Number(y)) => {
            return Ok(edit_matrix(matrix, |next| next.origin.y = y));
        }
        (_, Field::MatrixRotation, Value::Number(rotation)) => {
            return Ok(edit_matrix(matrix, |next| next.rotation = Some(rotation)));
        }
        (_, Field::MatrixMirror, Value::Mirror(mirror)) => {
            if mirror_y_locked && mirror == Some(Mirror::Y) {
                return Err("Y-axis mirroring is unavailable for a linked layout.".into());
            }
            return Ok(edit_matrix(matrix, |next| next.mirror = mirror));
        }
        (
            Some(current),
            Field::MatrixAnchorPick,
            Value::AnchorKey {
                matrix_id,
                row,
                column,
            },
        ) => MatrixAnchor {
            matrix_id,
            row,
            column,
            follow: current.follow,
            aggregate: None,
        },
        (None, Field::MatrixAnchorPick, Value::AnchorKey { .. }) => {
            return Err("This matrix has no anchor to retarget. Anchor it first.".into());
        }
        (Some(current), Field::MatrixAnchorMethod, Value::AnchorMethod(method)) => {
            let Some(aggregate) = current.aggregate.as_ref() else {
                return Err("Anchor method editing needs an aggregate anchor.".into());
            };
            MatrixAnchor {
                matrix_id: current.matrix_id.clone(),
                row: current.row,
                column: current.column,
                follow: current.follow,
                aggregate: Some(AggregateAnchor {
                    method,
                    parts: aggregate.parts.clone(),
                }),
            }
        }
        (Some(current), Field::MatrixAnchorParts, Value::AnchorParts(parts)) => {
            let Some(aggregate) = current.aggregate.as_ref() else {
                return Err("Anchor part editing needs an aggregate anchor.".into());
            };
            if parts.is_empty() {
                return Err(format!(
                    "Matrix {} aggregate anchor needs at least one part",
                    matrix.id
                ));
            }
            MatrixAnchor {
                matrix_id: current.matrix_id.clone(),
                row: current.row,
                column: current.column,
                follow: current.follow,
                aggregate: Some(AggregateAnchor {
                    method: aggregate.method,
                    parts,
                }),
            }
        }
        (_, Field::MatrixAnchorMethod | Field::MatrixAnchorParts, _) => {
            return Err("Anchor method and part editing need an aggregate anchor.".into());
        }
        (Some(current), Field::MatrixFollowX, Value::Bool(x)) => {
            let mut next = current.clone();
            next.follow.x = x;
            next
        }
        (Some(current), Field::MatrixFollowY, Value::Bool(y)) => {
            let mut next = current.clone();
            next.follow.y = y;
            next
        }
        (Some(current), Field::MatrixFollowRotation, Value::Bool(rotation)) => {
            let mut next = current.clone();
            next.follow.rotation = rotation;
            next
        }
        _ => return Err(super::FIELD_MISMATCH.into()),
    };
    Ok(EditOperation::SetMatrixAnchor {
        matrix_id: matrix.id.clone(),
        anchor,
    })
}
