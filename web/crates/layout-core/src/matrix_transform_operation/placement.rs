//! Placement parameters and values: the one place a web intent becomes a
//! `SetMatrixPlacement`.

use boardstudio_model::model::{EditOperation, MatrixPlacementChange, Vec2};

/// The matrix parameter a placement edit names. Core owns the rules for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementParameter {
    /// Relative Y step of a column, inherited by every later column.
    Stagger { column: u32 },
    /// Independent X/Y adjustment of one column, in that column's frame.
    ColumnOffset { column: u32 },
    /// Independent X/Y adjustment of one row, in column 0's frame.
    RowOffset { row: u32 },
    /// Carried X/Y move of one row, in that row's running frame; later rows
    /// inherit it through Core's running frame.
    RowShift { row: u32 },
    /// Carried X/Y move of one key, in that key's running frame.
    KeyShift { row: u32, column: u32 },
    /// Carried turn of one row, in degrees; later rows inherit it.
    RowBend { row: u32 },
    /// Carried turn of one key, in degrees; later rows in its column inherit it.
    KeyBend { row: u32, column: u32 },
    /// Inherited X step of one column; absent means the matrix pitch.
    ColumnSpread { column: u32 },
    /// Y step of one row; absent means the matrix pitch.
    RowPadding { row: u32 },
}

/// An absolute parameter value in matrix coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlacementValue {
    Stagger(f64),
    Offset(Vec2),
    Shift(Vec2),
    Bend(f64),
    Spread(f64),
    Padding(f64),
}

/// The only place a web intent becomes a `SetMatrixPlacement`.
pub fn placement_operation(
    matrix_id: &str,
    parameter: PlacementParameter,
    value: PlacementValue,
) -> EditOperation {
    let change = match (parameter, value) {
        (PlacementParameter::Stagger { column }, PlacementValue::Stagger(value)) => {
            MatrixPlacementChange::ColumnStagger { column, value }
        }
        (PlacementParameter::ColumnOffset { column }, PlacementValue::Offset(value)) => {
            MatrixPlacementChange::ColumnOffset { column, value }
        }
        (PlacementParameter::RowOffset { row }, PlacementValue::Offset(value)) => {
            MatrixPlacementChange::RowOffset { row, value }
        }
        (PlacementParameter::RowShift { row }, PlacementValue::Shift(value)) => {
            MatrixPlacementChange::RowShift { row, value }
        }
        (PlacementParameter::KeyShift { row, column }, PlacementValue::Shift(value)) => {
            MatrixPlacementChange::KeyShift { row, column, value }
        }
        (PlacementParameter::RowBend { row }, PlacementValue::Bend(value)) => {
            MatrixPlacementChange::RowBend { row, value }
        }
        (PlacementParameter::KeyBend { row, column }, PlacementValue::Bend(value)) => {
            MatrixPlacementChange::KeyBend { row, column, value }
        }
        (PlacementParameter::ColumnSpread { column }, PlacementValue::Spread(value)) => {
            MatrixPlacementChange::ColumnSpread {
                column,
                value: Some(value),
            }
        }
        (PlacementParameter::RowPadding { row }, PlacementValue::Padding(value)) => {
            MatrixPlacementChange::RowPadding {
                row,
                value: Some(value),
            }
        }
        (parameter, value) => panic!("{value:?} is not a value of {parameter:?}"),
    };
    EditOperation::SetMatrixPlacement {
        matrix_id: matrix_id.to_owned(),
        change,
    }
}

/// The one-shot conversion of a column's offset Y into stagger. Core refuses it when the
/// geometry would move; the Inspector asks `convert_offset_available` first.
pub fn convert_offset_operation(matrix_id: &str, column: u32) -> EditOperation {
    EditOperation::SetMatrixPlacement {
        matrix_id: matrix_id.to_owned(),
        change: MatrixPlacementChange::ColumnOffsetToStagger { column },
    }
}
