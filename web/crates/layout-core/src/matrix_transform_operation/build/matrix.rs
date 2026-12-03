use super::cells::set_matrix;
use crate::matrix_transform_operation::fields::{MatrixTransformField, MatrixTransformValue};
use boardstudio_model::model::{
    AggregateAnchor, EditOperation, Follow, Matrix, MatrixAnchor, Mirror,
};

pub(super) fn build_matrix_operation(
    matrix: &Matrix,
    mirror_y_locked: bool,
    anchor: Option<&MatrixAnchor>,
    field: MatrixTransformField,
    value: MatrixTransformValue,
) -> Result<EditOperation, String> {
    use MatrixTransformField as Field;
    use MatrixTransformValue as Value;
    match (field, value) {
        (Field::DeleteSelection, Value::Bool(_)) => Ok(EditOperation::RemoveMatrix {
            id: matrix.id.clone(),
        }),
        (Field::MatrixDetach, Value::Bool(true)) => Ok(EditOperation::DetachMatrixAnchor {
            matrix_id: matrix.id.clone(),
        }),
        (Field::MatrixDetachConfirm, Value::Text(local_matrix_id)) => {
            Ok(EditOperation::DetachMatrixAnchorConfirmed {
                matrix_id: matrix.id.clone(),
                local_matrix_id,
            })
        }
        (
            Field::MatrixAnchorPick
            | Field::MatrixAnchorMethod
            | Field::MatrixAnchorParts
            | Field::MatrixFollowX
            | Field::MatrixFollowY
            | Field::MatrixFollowRotation,
            value,
        ) => build_matrix_anchor_operation(matrix, anchor, field, value),
        (Field::OriginX, Value::Number(x)) => {
            let mut next = matrix.clone();
            next.origin.x = x;
            Ok(set_matrix(next))
        }
        (Field::OriginY, Value::Number(y)) => {
            let mut next = matrix.clone();
            next.origin.y = y;
            Ok(set_matrix(next))
        }
        (Field::MatrixRotation, Value::Number(rotation)) => {
            let mut next = matrix.clone();
            next.rotation = Some(rotation);
            Ok(set_matrix(next))
        }
        (Field::MatrixMirror, Value::Mirror(mirror)) => {
            if mirror_y_locked && mirror == Some(Mirror::Y) {
                return Err("Y-axis mirroring is unavailable for a linked layout.".into());
            }
            let mut next = matrix.clone();
            next.mirror = mirror;
            Ok(set_matrix(next))
        }
        _ => Err("This transform field no longer matches the selected matrix context.".into()),
    }
}

fn build_matrix_anchor_operation(
    matrix: &Matrix,
    anchor: Option<&MatrixAnchor>,
    field: MatrixTransformField,
    value: MatrixTransformValue,
) -> Result<EditOperation, String> {
    use MatrixTransformField as Field;
    use MatrixTransformValue as Value;
    match (anchor, field, value) {
        (
            Some(current),
            Field::MatrixAnchorPick,
            Value::AnchorKey {
                matrix_id,
                row,
                column,
            },
        ) => Ok(EditOperation::SetMatrixAnchor {
            matrix_id: matrix.id.clone(),
            anchor: MatrixAnchor {
                matrix_id,
                row,
                column,
                follow: current.follow,
                aggregate: None,
            },
        }),
        (None, Field::MatrixAnchorPick, Value::AnchorKey { .. }) => {
            Err("This matrix has no anchor to retarget. Anchor it first.".into())
        }
        (Some(current), Field::MatrixAnchorMethod, Value::AnchorMethod(method)) => {
            let Some(aggregate) = current.aggregate.as_ref() else {
                return Err("Anchor method editing needs an aggregate anchor.".into());
            };
            Ok(EditOperation::SetMatrixAnchor {
                matrix_id: matrix.id.clone(),
                anchor: MatrixAnchor {
                    aggregate: Some(AggregateAnchor {
                        method,
                        parts: aggregate.parts.clone(),
                    }),
                    ..current.clone()
                },
            })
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
            Ok(EditOperation::SetMatrixAnchor {
                matrix_id: matrix.id.clone(),
                anchor: MatrixAnchor {
                    aggregate: Some(AggregateAnchor {
                        method: aggregate.method,
                        parts,
                    }),
                    ..current.clone()
                },
            })
        }
        (_, Field::MatrixAnchorMethod | Field::MatrixAnchorParts, _) => {
            Err("Anchor method and part editing need an aggregate anchor.".into())
        }
        (Some(current), Field::MatrixFollowX, Value::Bool(x)) => Ok(set_follow(
            &matrix.id,
            current,
            Follow {
                x,
                ..current.follow
            },
        )),
        (Some(current), Field::MatrixFollowY, Value::Bool(y)) => Ok(set_follow(
            &matrix.id,
            current,
            Follow {
                y,
                ..current.follow
            },
        )),
        (Some(current), Field::MatrixFollowRotation, Value::Bool(rotation)) => Ok(set_follow(
            &matrix.id,
            current,
            Follow {
                rotation,
                ..current.follow
            },
        )),
        _ => Err("This transform field no longer matches the selected matrix context.".into()),
    }
}

fn set_follow(matrix_id: &str, current: &MatrixAnchor, follow: Follow) -> EditOperation {
    EditOperation::SetMatrixAnchor {
        matrix_id: matrix_id.to_owned(),
        anchor: MatrixAnchor {
            follow,
            ..current.clone()
        },
    }
}
