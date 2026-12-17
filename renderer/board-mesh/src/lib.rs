#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod board;
pub mod geometry;
pub mod text;
mod wire;

#[cfg(any(test, feature = "test-support"))]
pub use wire::decode_board_local_geometry;
pub use wire::{
    BoardMeshHeader, BoardMeshKey, BoardMeshSections, board_mesh_header_bounds,
    encode_board_local_geometry,
};

pub use board::{
    BoardBodyGeometry, BoardContourInput, BoardGeometryInput, BoardLocalGeometry, BoardPerfHooks,
    BoardPrintLayerGeometry, BoardSelectionStrokeGeometry, BoardSurfaceInput, NoopBoardPerfHooks,
    board_body_colors, board_body_palette, board_input_fingerprint, board_selection_stroke,
    build_board_local_geometry, build_board_local_geometry_with_hooks, flat_normal_bits,
    srgba_bytes,
};
pub use geometry::{
    BoardContour, MeshData, SurfaceClipper, append_retained_drills, board_mesh,
    board_mesh_feature_edges, board_mesh_feature_edges_split, board_mesh_with_cap_indices,
    box_corners, feature_edges_from_triangles, polygon_area, stroke_mesh, stroke_mesh_with,
    surface_mesh, surface_mesh_with,
};
pub use text::text_mesh;
