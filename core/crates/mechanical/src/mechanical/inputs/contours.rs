//! Board contour lookup helpers shared by inputs, pair findings, and synthesis.

use crate::model::*;

/// Recomputes one board's contours when the caller has no accepted projection for it.
pub(super) fn board_contours_for(
    document: &ProjectDoc,
    cache: &crate::geometry::OutlineCache,
    board_id: &str,
) -> Vec<Contour> {
    crate::geometry::board_contours(document, cache)
        .0
        .into_iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours)
        .unwrap_or_default()
}

/// The accepted contours of one board, or none when the projection lacks them.
pub(super) fn declared_contours(board_contours: &[BoardContours], board_id: &str) -> Vec<Contour> {
    board_contours
        .iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours.clone())
        .unwrap_or_default()
}

pub fn mirror_contours(mut contours: Vec<Contour>) -> Vec<Contour> {
    for contour in &mut contours {
        for point in &mut contour.points {
            point.x = -point.x;
        }
        contour.points.reverse();
    }
    contours
}
