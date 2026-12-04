use boardstudio_board_mesh::{
    BoardContourInput, BoardGeometryInput, BoardMeshKey, BoardSurfaceInput,
    board_input_fingerprint, build_board_local_geometry, build_edge_ribbon,
    encode_board_local_geometry,
};
use boardstudio_model::model::{Contour, PcbPreview, Vec2};

pub(super) fn build(
    preview: &PcbPreview,
    contours: &[Contour],
    key: String,
) -> Result<Vec<u8>, String> {
    let points = |points: &[Vec2]| {
        points
            .iter()
            .map(|p| [p.x as f32, p.y as f32])
            .collect::<Vec<_>>()
    };
    let contour_points = contours
        .iter()
        .map(|contour| points(&contour.points))
        .collect::<Vec<_>>();
    let contours = contours
        .iter()
        .zip(&contour_points)
        .map(|(contour, points)| BoardContourInput {
            points,
            hole: contour.hole,
        })
        .collect::<Vec<_>>();
    let surface_points = preview
        .surfaces
        .iter()
        .map(|surface| points(&surface.points))
        .collect::<Vec<_>>();
    let surfaces = preview
        .surfaces
        .iter()
        .zip(&surface_points)
        .map(|(surface, points)| BoardSurfaceInput {
            layer: &surface.layer,
            points,
            width: surface.width as f32,
            filled: surface.filled,
            text: &surface.text,
            rotation: surface.rotation as f32,
            text_size: surface.text_size as f32,
        })
        .collect::<Vec<_>>();
    let holes = preview
        .holes
        .iter()
        .map(|hole| points(hole))
        .collect::<Vec<_>>();
    let input = BoardGeometryInput {
        thickness: preview.thickness as f32,
        contours: &contours,
        surfaces: &surfaces,
        holes: &holes,
    };
    // Case board colours are theme-independent. Layout keeps its own geometry path.
    let fingerprint = board_input_fingerprint(&input, "pcb", "");
    let geometry = build_board_local_geometry(&input, "pcb", "")?;
    let ribbon = build_edge_ribbon(&geometry.feature_edges);
    Ok(encode_board_local_geometry(
        BoardMeshKey { key, fingerprint },
        &geometry,
        &ribbon,
    ))
}
