//! Clearance for newly mirrored matrices.

use super::helpers::implied_gap;
use crate::{matrix, model::*};
use std::collections::BTreeSet;

/// Ticket 10: outline margin (mm) used for the adaptive minimum when the
/// pair's board carries no PartEnvelope outline feature. Matches the
/// prototype's clearance feel; recorded in ADR-0036.
pub const DEFAULT_SPACING_MARGIN_MM: f64 = 3.0;

/// Minimum proposed split gap in mm for a new unanchored pair.
pub const DEFAULT_CREATION_GAP_MM: f64 = 40.0;

/// Keep the widest of the requested gap, default and attainable minimum.
/// Anchored matrices keep their requested gap.
pub fn proposed_creation_gap(
    doc: &ProjectDoc,
    matrix: &Matrix,
    axis_x: f64,
) -> Result<f64, String> {
    let requested = implied_gap(axis_x, matrix);
    if !requested.is_finite() {
        return Err("Split gap must be finite".into());
    }
    if matrix.anchor.is_some() {
        return Ok(requested);
    }
    let board_id = matrix
        .board_id
        .clone()
        .ok_or("A new mirrored pair must be on a board")?;
    let margin = spacing_margin(doc, &board_id);
    let fallback = requested.max(DEFAULT_CREATION_GAP_MM);
    super::reflection::reflected_mirror(matrix)?;
    let mut input = matrix::evaluation::input(matrix);
    // Evaluate rotated displacements once. Apply the origins last, in the same
    // order as the kernel's world transform, to preserve persisted gap bits.
    let source_frame = axis_x - requested / 2.0;
    let origin = input.origin.x - source_frame;
    let source_x = origin + source_frame;
    let mirror_x = -origin + (axis_x + requested / 2.0);
    let left_origin = origin + axis_x;
    let right_origin = -origin + axis_x;
    if !source_x.is_finite()
        || !mirror_x.is_finite()
        || !left_origin.is_finite()
        || !right_origin.is_finite()
    {
        return Err("Split gap must be finite".into());
    }
    input.origin.x = 0.0;
    let layout = matrix::kernel::evaluate(&input, matrix::kernel::RawAnchorContext::World)?;
    let members = matrix::cell_members(matrix);
    let edge = matrix.edge_gap.unwrap_or(Vec2 {
        x: matrix::DEFAULT_EDGE_GAP_MM,
        y: matrix::DEFAULT_EDGE_GAP_MM,
    });
    let size = Vec2 {
        x: matrix.pitch.x - edge.x,
        y: matrix.pitch.y - edge.y,
    };
    let mut source_sum = 0.0;
    let mut mirror_sum = 0.0;
    let mut left_max = f64::NEG_INFINITY;
    let mut right_min = f64::INFINITY;
    for cell in layout.cells {
        if !members.contains_key(&(cell.row as u32, cell.column as u32)) {
            continue;
        }
        let x = cell.pose.at.x;
        let source_cell_x = source_x + x;
        let mirror_cell_x = mirror_x - x;
        let half_width = rotated_half_width(size, cell.pose.rotation);
        let left_edge = left_origin + x + half_width;
        let right_edge = right_origin - x - half_width;
        if !source_cell_x.is_finite()
            || !mirror_cell_x.is_finite()
            || !left_edge.is_finite()
            || !right_edge.is_finite()
        {
            return Err("Split gap must be finite".into());
        }
        source_sum += source_cell_x;
        mirror_sum += mirror_cell_x;
        left_max = left_max.max(left_edge);
        right_min = right_min.min(right_edge);
    }
    if members.is_empty() {
        return Ok(fallback);
    }
    if !source_sum.is_finite() || !mirror_sum.is_finite() {
        return Err("Split gap must be finite".into());
    }
    // Freeze sides at the requested gap. If the source starts on the right,
    // widening moves the halves towards each other and cannot restore clearance.
    let count = members.len() as f64;
    if source_sum / count > mirror_sum / count {
        return Ok(fallback);
    }
    // From gap zero, each inner edge retreats by gap/2. The separation
    // grows by the full gap, as do both doubled axis clearances.
    let minimum = (4.0 * margin - (right_min - left_max))
        .max(2.0 * (left_max + margin - axis_x))
        .max(2.0 * (axis_x + margin - right_min));
    let gap = fallback.max(minimum);
    if !gap.is_finite() {
        return Err("Split gap must be finite".into());
    }
    Ok(gap)
}

/// The clearance basis for one pair's board: the widest PartEnvelope margin on
/// that board, or the default when the board carries no envelope feature.
fn spacing_margin(doc: &ProjectDoc, board_id: &str) -> f64 {
    let owned: BTreeSet<&str> = doc
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map(|board| board.outline_ids.iter().map(String::as_str).collect())
        .unwrap_or_default();
    doc.outline
        .iter()
        .filter_map(|feature| match feature {
            OutlineFeature::PartEnvelope { id, margin, .. }
                if owned.contains(id.as_str()) && margin.is_finite() && *margin >= 0.0 =>
            {
                Some(*margin)
            }
            _ => None,
        })
        .fold(None, |widest: Option<f64>, margin| {
            Some(widest.map_or(margin, |known| known.max(margin)))
        })
        .unwrap_or(DEFAULT_SPACING_MARGIN_MM)
}

/// Axis-aligned x half-width of a centered rect after a degrees rotation.
fn rotated_half_width(size: Vec2, rotation_deg: f64) -> f64 {
    let (sin, cos) = rotation_deg.to_radians().sin_cos();
    (size.x / 2.0 * cos).abs() + (size.y / 2.0 * sin).abs()
}
