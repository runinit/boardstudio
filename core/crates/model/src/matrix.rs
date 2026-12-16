pub mod kernel;
pub mod splay;
pub const OVERRIDE_PROPERTY: &str = "layoutOverride";
pub const LAYOUT_OVERRIDE: &str = "layoutOverride";

pub fn mark_layout_override(part: &mut crate::model::Part) {
    part.properties
        .get_or_insert_with(Default::default)
        .insert(LAYOUT_OVERRIDE.into(), serde_json::json!(1));
}

pub fn member_id(matrix: &str, row: u32, column: u32) -> String {
    format!("matrix/{matrix}/r{row}c{column}")
}

/// The generated part ID of one assembly on a matrix key.
pub fn companion_id(key_id: &str, assembly_id: &str) -> String {
    format!("{key_id}/{assembly_id}")
}

/// Parse a generated matrix key id (`matrix/<matrix_id>/r<row>c<col>`).
pub fn parse_matrix_key_id(part_id: &str) -> Option<(&str, u32, u32)> {
    let rest = part_id.strip_prefix("matrix/")?;
    let (matrix_id, cell) = rest.rsplit_once("/r")?;
    let (row_s, col_s) = cell.split_once('c')?;
    Some((matrix_id, row_s.parse().ok()?, col_s.parse().ok()?))
}

/// Whether a cell variant tag marks an inverted (180°) switch orientation applied by a preset.
pub fn is_north_preset_variant(variant: &str) -> bool {
    variant.starts_with("preset/") && variant.ends_with("/north")
}

fn matrix_is_mirrored(matrix: &crate::model::Matrix) -> bool {
    matches!(
        matrix.mirror,
        Some(crate::model::Mirror::X | crate::model::Mirror::Y)
    )
}

/// Switch-orientation offset (±180°) applied by a North-facing assembly preset.
/// Subtracting this from a resolved cell/key pose recovers the layout orientation
/// that anchors and keycaps should follow while leaving switch/diode/LED footprints rotated.
pub fn cell_orientation_offset(matrix: &crate::model::Matrix, row: u32, column: u32) -> f64 {
    let Some(cell) = matrix
        .cells
        .iter()
        .find(|c| c.row == row && c.column == column)
    else {
        return 0.0;
    };
    let north =
        cell.variant.as_deref().is_some_and(is_north_preset_variant) && cell.rotation.is_some();
    if !north {
        return 0.0;
    }
    if matrix_is_mirrored(matrix) {
        -180.0
    } else {
        180.0
    }
}

/// Switch-orientation offset (±180°) for a matrix member part id in `doc` (`doc.matrices` or
/// derived mirrored matrices).
pub fn doc_part_orientation_offset(doc: &crate::model::ProjectDoc, part_id: &str) -> f64 {
    let Some((matrix_id, row, column)) = parse_matrix_key_id(part_id) else {
        return 0.0;
    };
    if let Some(matrix) = doc.matrices.iter().find(|m| m.id == matrix_id) {
        return cell_orientation_offset(matrix, row, column);
    }
    if let Some((_, source_id, _)) = crate::mirrored_half::derived_matrix(doc, matrix_id)
        && let Some(source) = doc.matrices.iter().find(|m| m.id == source_id)
    {
        return -cell_orientation_offset(source, row, column);
    }
    0.0
}
