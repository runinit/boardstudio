pub use crate::geometry2d::{BooleanOverlayRule, OutlineClipper, overlay, part_to_world};
pub use boardstudio_contracts::normalize_case_profile_region;

#[path = "outline.rs"]
pub(crate) mod automatic;
mod board;
mod compose;
mod features;
mod projection;
mod rings;
#[cfg(test)]
mod tests;

pub use automatic::{EnvelopeCache, fallback_case_contours};
pub use board::{
    LinkedProblem, ResolvedBoardOutline, fabrication_board_contours, pcb_feature_arcs,
    resolve_board_outline, resolve_board_outline_direct,
};
pub use compose::{
    ComposedOutline, OutlineCache, feature_source_contours, generated_source, retained_cutout,
};
pub use features::shares_mirrored_gaps;
pub use projection::{
    BoardSceneGeometry, OutlineProjection, board_contours, board_outline_scenes,
    board_scene_geometry, outlines, outlines_with_board_reuse,
};
pub(crate) use rings::signed_ring_area;
pub use rings::{
    ensure_ccw, ensure_cw, exact_ring_bounds, exact_ring_contains, exact_ring_contains_strict,
    exact_ring_overlaps_polygon, exact_ring_within_contours, miter_offset_path,
    miter_offset_shapes, overlay_fixed_scale, overlay_non_zero, part_valid,
    point_exact_ring_closest, point_exact_ring_distance, tessellate_exact_ring, valid_polygon,
};
