use lyon_tessellation::{FillTessellator, StrokeTessellator};

use crate::geometry::{
    BoardContour, MeshData, SurfaceClipper, board_mesh, board_mesh_feature_edges, polygon_area,
    stroke_mesh, stroke_mesh_with, surface_mesh_with,
};
use crate::text::text_mesh;

pub trait BoardPerfHooks {
    fn now(&self) -> f64 {
        -1.0
    }
    fn measure(&self, _name: &'static str, _start: f64) {}
    fn measure_range(&self, _name: &'static str, _start: f64, _end: f64) {}
}

pub struct NoopBoardPerfHooks;
impl BoardPerfHooks for NoopBoardPerfHooks {}

pub struct BoardContourInput<'a> {
    pub points: &'a [[f32; 2]],
    pub hole: bool,
}

pub struct BoardSurfaceInput<'a> {
    pub layer: &'a str,
    pub points: &'a [[f32; 2]],
    pub width: f32,
    pub filled: bool,
    pub text: &'a str,
    pub rotation: f32,
    pub text_size: f32,
}

pub struct BoardGeometryInput<'a> {
    pub thickness: f32,
    pub contours: &'a [BoardContourInput<'a>],
    pub surfaces: &'a [BoardSurfaceInput<'a>],
    pub holes: &'a [Vec<[f32; 2]>],
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoardBodyGeometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colors: Vec<[u8; 4]>,
    pub indices: Option<Vec<u32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoardPrintLayerGeometry {
    pub kind: String,
    pub layer: String,
    pub color: [u8; 4],
    pub roughness: f32,
    pub metallic: f32,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Option<Vec<u32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoardSelectionStrokeGeometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Option<Vec<u32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoardLocalGeometry {
    pub body: BoardBodyGeometry,
    pub print_layers: Vec<BoardPrintLayerGeometry>,
    pub selection_strokes: Vec<BoardSelectionStrokeGeometry>,
    pub feature_edges: Vec<[[f32; 3]; 2]>,
    pub holes: Vec<Vec<[f32; 2]>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdgeRibbonGeometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

#[inline]
pub fn srgba_bytes(color: [f32; 4]) -> [u8; 4] {
    color.map(|value| (value.clamp(0.0, 1.0) * 255.0) as u8)
}

pub fn board_body_colors(normals: &[[f32; 3]], board_style: &str, theme: &str) -> Vec<[u8; 4]> {
    let (face_color, edge_color) = if board_style == "layout" {
        if theme == "dark" {
            ([0.125, 0.255, 0.215], [0.19, 0.36, 0.30])
        } else {
            ([0.825, 0.922, 0.882], [0.665, 0.805, 0.745])
        }
    } else {
        ([0.14, 0.40, 0.25], [0.50, 0.41, 0.26])
    };
    let face = srgba_bytes([face_color[0], face_color[1], face_color[2], 1.0]);
    let edge = srgba_bytes([edge_color[0], edge_color[1], edge_color[2], 1.0]);
    normals
        .iter()
        .map(|normal| if normal[2].abs() > 0.5 { face } else { edge })
        .collect()
}

pub fn build_board_local_geometry(
    input: &BoardGeometryInput<'_>,
    board_style: &str,
    theme: &str,
) -> Result<BoardLocalGeometry, String> {
    build_board_local_geometry_with_hooks(input, board_style, theme, &NoopBoardPerfHooks)
}

pub fn build_board_local_geometry_with_hooks(
    input: &BoardGeometryInput<'_>,
    board_style: &str,
    theme: &str,
    hooks: &impl BoardPerfHooks,
) -> Result<BoardLocalGeometry, String> {
    let contour_refs = input
        .contours
        .iter()
        .map(|contour| BoardContour {
            points: contour.points,
            hole: contour.hole,
        })
        .chain(
            input
                .holes
                .iter()
                .map(|points| BoardContour { points, hole: true }),
        )
        .collect::<Vec<_>>();
    let board_area = input
        .contours
        .iter()
        .map(|contour| polygon_area(contour.points) * if contour.hole { -1.0 } else { 1.0 })
        .sum::<f32>()
        - input
            .holes
            .iter()
            .map(|hole| polygon_area(hole))
            .sum::<f32>();
    let board_area = board_area.max(1.0);

    let body = {
        let t0 = hooks.now();
        let mesh = board_mesh(&contour_refs, input.thickness)?;
        let colors = board_body_colors(&mesh.normals, board_style, theme);
        let indices = omit_sequential_indices(mesh.positions.len(), mesh.indices);
        hooks.measure("bs:board_body_mesh", t0);
        BoardBodyGeometry {
            positions: mesh.positions,
            normals: mesh.normals,
            colors,
            indices,
        }
    };

    let mut print_layers: Vec<(BoardPrintLayerGeometry, Vec<u32>)> = Vec::new();
    if board_style != "layout" && !input.surfaces.is_empty() {
        let clipper = SurfaceClipper::new(&contour_refs, input.holes);
        let mut fill_tessellator = FillTessellator::new();
        let mut stroke_tessellator = StrokeTessellator::new();
        let mut surfaces_ms = 0.0_f64;
        let mut clip_ms = 0.0_f64;
        let mut text_ms = 0.0_f64;
        let mut append_ms = 0.0_f64;
        let surfaces_origin = hooks.now();

        for surface in input.surfaces {
            let kind = if surface.layer.ends_with(".Cu") {
                "Copper"
            } else if surface.layer.ends_with(".Mask") {
                "Mask"
            } else if surface.layer.ends_with(".SilkS") {
                "Silkscreen"
            } else {
                continue;
            };
            let back = surface.layer.starts_with("B.");
            let points = surface.points;
            // Large filled copper polygons are normally covered by solder mask.
            // Keep them under the green board color so they do not paint a whole
            // copper zone gold over traces, pads, and silkscreen.
            let covered_copper =
                kind == "Copper" && surface.filled && polygon_area(points) >= board_area * 0.08;
            let layer_offset = match kind {
                "Copper" if covered_copper => 0.02,
                "Copper" => 0.04,
                "Mask" => 0.06,
                _ => 0.08,
            };
            let z = if back {
                -layer_offset
            } else {
                input.thickness + layer_offset
            };
            let normal = if back {
                [0.0, 0.0, -1.0]
            } else {
                [0.0, 0.0, 1.0]
            };

            let t0 = hooks.now();
            let mut fast_clipped = false;
            let mut geometry = if !surface.text.is_empty() {
                text_mesh(
                    surface.text,
                    surface.points.first().copied().unwrap_or_default(),
                    surface.text_size.max(0.1),
                    surface.rotation,
                    back,
                    z,
                )?
            } else if surface.filled {
                if let Some(mesh) = clipper.try_tessellate_filled_with_holes(
                    points,
                    z,
                    normal,
                    &mut fill_tessellator,
                )? {
                    fast_clipped = true;
                    mesh
                } else {
                    surface_mesh_with(&mut fill_tessellator, points, z, normal)?
                }
            } else {
                stroke_mesh_with(&mut stroke_tessellator, points, surface.width, z, normal)?
            };
            let t1 = hooks.now();
            if t0 >= 0.0 && t1 >= t0 {
                if !surface.text.is_empty() {
                    text_ms += t1 - t0;
                } else {
                    surfaces_ms += t1 - t0;
                }
            }

            let color = srgba_bytes(if covered_copper {
                [0.14, 0.40, 0.25, 1.0]
            } else {
                match kind {
                    "Silkscreen" => [0.93, 0.92, 0.85, 1.0],
                    "Mask" | "Copper" => [0.76, 0.58, 0.22, 1.0],
                    _ => [0.10, 0.30, 0.21, 1.0],
                }
            });

            if !fast_clipped {
                let c0 = hooks.now();
                clipper.clip_with_tessellator(&mut geometry, &mut fill_tessellator)?;
                let c1 = hooks.now();
                if c0 >= 0.0 && c1 >= c0 {
                    clip_ms += c1 - c0;
                }
            }

            let a0 = hooks.now();
            if let Some((target, target_indices)) = print_layers
                .iter_mut()
                .find(|(o, _)| o.kind == kind && o.layer == surface.layer && o.color == color)
            {
                append_mesh(
                    &mut target.positions,
                    &mut target.normals,
                    target_indices,
                    geometry,
                );
            } else {
                let (roughness, metallic) = if kind == "Copper" || kind == "Mask" {
                    (0.35, 0.65)
                } else {
                    (0.8, 0.0)
                };
                let mut positions = Vec::new();
                let mut normals = Vec::new();
                let mut indices = Vec::new();
                append_mesh(&mut positions, &mut normals, &mut indices, geometry);
                print_layers.push((
                    BoardPrintLayerGeometry {
                        kind: kind.to_owned(),
                        layer: surface.layer.to_owned(),
                        color,
                        roughness,
                        metallic,
                        positions,
                        normals,
                        indices: None,
                    },
                    indices,
                ));
            }
            let a1 = hooks.now();
            if a0 >= 0.0 && a1 >= a0 {
                append_ms += a1 - a0;
            }
        }

        if surfaces_origin >= 0.0 {
            hooks.measure_range(
                "bs:board_surfaces",
                surfaces_origin,
                surfaces_origin + surfaces_ms,
            );
            hooks.measure_range("bs:board_clip", surfaces_origin, surfaces_origin + clip_ms);
            hooks.measure_range("bs:board_text", surfaces_origin, surfaces_origin + text_ms);
            hooks.measure_range(
                "bs:board_append",
                surfaces_origin,
                surfaces_origin + append_ms,
            );
        }
    }

    let print_layers = print_layers
        .into_iter()
        .map(|(mut layer, indices)| {
            layer.indices = omit_sequential_indices(layer.positions.len(), indices);
            layer
        })
        .collect();

    let feature_edges = {
        let t0 = hooks.now();
        let edges = board_mesh_feature_edges(&contour_refs, input.thickness);
        hooks.measure("bs:board_edges", t0);
        edges
    };

    let selection_strokes = {
        let t0 = hooks.now();
        let mut strokes = Vec::new();
        for contour in input.contours.iter().filter(|contour| !contour.hole) {
            let points = contour.points;
            if points.len() < 3 {
                continue;
            }
            let mut boundary = Vec::with_capacity(points.len() + 1);
            boundary.extend_from_slice(points);
            boundary.push(points[0]);
            let outline = stroke_mesh(&boundary, 0.3, input.thickness + 0.1, [0.0, 0.0, 1.0])?;
            let indices = omit_sequential_indices(outline.positions.len(), outline.indices);
            strokes.push(BoardSelectionStrokeGeometry {
                positions: outline.positions,
                normals: outline.normals,
                indices,
            });
        }
        hooks.measure("bs:board_selection", t0);
        strokes
    };

    Ok(BoardLocalGeometry {
        body,
        print_layers,
        selection_strokes,
        feature_edges,
        holes: input.holes.to_vec(),
    })
}

pub fn build_edge_ribbon(edges: &[[[f32; 3]; 2]]) -> EdgeRibbonGeometry {
    // Every edge expands to a fixed 8-vertex / 12-index ribbon pair, so the
    // buffers below never reallocate.
    let mut positions = Vec::with_capacity(edges.len() * 8);
    let mut normals = Vec::with_capacity(edges.len() * 8);
    let mut indices = Vec::with_capacity(edges.len() * 12);
    for &[a, b] in edges {
        let direction = normalize3(sub3(b, a));
        let axis = if direction[2].abs() < 0.9 {
            [0.0, 0.0, 1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let perpendicular = scale3(normalize3(cross3(direction, axis)), 0.075);
        let other = scale3(normalize3(cross3(direction, perpendicular)), 0.075);
        for delta in [perpendicular, other] {
            let start = positions.len() as u32;
            let normal = normalize3(cross3(direction, delta));
            positions.extend([
                sub3(a, delta),
                sub3(b, delta),
                add3(b, delta),
                add3(a, delta),
            ]);
            normals.extend([normal; 4]);
            indices.extend([start, start + 1, start + 2, start, start + 2, start + 3]);
        }
    }
    EdgeRibbonGeometry {
        positions,
        normals,
        indices,
    }
}

fn omit_sequential_indices(positions_len: usize, indices: Vec<u32>) -> Option<Vec<u32>> {
    if indices.len() == positions_len
        && indices
            .iter()
            .enumerate()
            .all(|(index, &value)| value as usize == index)
    {
        None
    } else {
        Some(indices)
    }
}

fn append_mesh(
    target_positions: &mut Vec<[f32; 3]>,
    target_normals: &mut Vec<[f32; 3]>,
    target_indices: &mut Vec<u32>,
    mesh: MeshData,
) {
    let offset = target_positions.len() as u32;
    target_positions.extend(mesh.positions);
    target_normals.extend(mesh.normals);
    target_indices.extend(mesh.indices.into_iter().map(|index| offset + index));
}

#[inline]
fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn scale3(v: [f32; 3], s: f32) -> [f32; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

#[inline]
fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len == 0.0 {
        [0.0; 3]
    } else {
        let inv = 1.0 / len;
        [v[0] * inv, v[1] * inv, v[2] * inv]
    }
}

pub fn board_input_fingerprint(
    board: &BoardGeometryInput<'_>,
    board_style: &str,
    theme: &str,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    board.thickness.to_bits().hash(&mut hash);
    board_style.hash(&mut hash);
    // Case uses `"pcb"`, whose body and print-layer colours ignore theme.
    if board_style == "layout" {
        theme.hash(&mut hash);
    }
    board.contours.len().hash(&mut hash);
    for contour in board.contours {
        contour.hole.hash(&mut hash);
        contour.points.len().hash(&mut hash);
        for p in contour.points {
            p.map(f32::to_bits).hash(&mut hash);
        }
    }
    board.holes.len().hash(&mut hash);
    for hole in board.holes {
        hole.len().hash(&mut hash);
        for p in hole {
            p.map(f32::to_bits).hash(&mut hash);
        }
    }
    board.surfaces.len().hash(&mut hash);
    for surface in board.surfaces {
        surface.layer.hash(&mut hash);
        surface.width.to_bits().hash(&mut hash);
        surface.filled.hash(&mut hash);
        surface.text.hash(&mut hash);
        surface.rotation.to_bits().hash(&mut hash);
        surface.text_size.to_bits().hash(&mut hash);
        surface.points.len().hash(&mut hash);
        for p in surface.points {
            p.map(f32::to_bits).hash(&mut hash);
        }
    }
    hash.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_board_local_geometry_produces_body_edges_selection_and_layers() {
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 15.0], [0.0, 15.0]];
        let hole = [[5.0, 5.0], [7.0, 5.0], [7.0, 7.0], [5.0, 7.0]];
        let pad = [[10.0, 6.0], [14.0, 6.0], [14.0, 10.0], [10.0, 10.0]];
        let trace = [[2.0, 2.0], [18.0, 2.0]];
        let contours = [BoardContourInput {
            points: &outline,
            hole: false,
        }];
        let surfaces = [
            BoardSurfaceInput {
                layer: "F.Cu",
                points: &pad,
                width: 0.0,
                filled: true,
                text: "",
                rotation: 0.0,
                text_size: 0.0,
            },
            BoardSurfaceInput {
                layer: "F.SilkS",
                points: &trace,
                width: 0.15,
                filled: false,
                text: "",
                rotation: 0.0,
                text_size: 0.0,
            },
            BoardSurfaceInput {
                layer: "B.SilkS",
                points: &[[10.0, 12.0]],
                width: 0.0,
                filled: false,
                text: "U1",
                rotation: 0.0,
                text_size: 1.0,
            },
        ];
        let holes = [hole.to_vec()];
        let input = BoardGeometryInput {
            thickness: 1.6,
            contours: &contours,
            surfaces: &surfaces,
            holes: &holes,
        };

        let geom = build_board_local_geometry(&input, "pcb", "light").unwrap();
        assert!(!geom.body.positions.is_empty());
        assert_eq!(geom.body.positions.len(), geom.body.normals.len());
        assert_eq!(geom.body.positions.len(), geom.body.colors.len());
        assert_eq!(geom.print_layers.len(), 3);
        assert_eq!(geom.selection_strokes.len(), 1);
        assert!(!geom.feature_edges.is_empty());
        assert_eq!(geom.holes.len(), 1);

        let ribbon = build_edge_ribbon(&geom.feature_edges);
        assert_eq!(ribbon.positions.len(), geom.feature_edges.len() * 8);
        assert_eq!(ribbon.normals.len(), geom.feature_edges.len() * 8);
        assert_eq!(ribbon.indices.len(), geom.feature_edges.len() * 12);
    }
}
