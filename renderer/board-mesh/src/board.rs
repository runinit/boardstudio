use lyon_tessellation::{FillTessellator, StrokeTessellator, VertexBuffers};

use crate::geometry::{
    BoardContour, FxBuildHasher, MeshData, SurfaceClipper, board_mesh_feature_edges_split,
    board_mesh_with_cap_indices, polygon_area, stroke_mesh, stroke_mesh_into, surface_mesh_into,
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
    pub cap_index_count: u32,
    pub aabb: Option<[[f32; 3]; 2]>,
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
    pub flat_normal: Option<[f32; 3]>,
    pub indices: Option<Vec<u32>>,
    pub aabb: Option<[[f32; 3]; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoardSelectionStrokeGeometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Option<Vec<u32>>,
    pub aabb: Option<[[f32; 3]; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoardLocalGeometry {
    pub body: BoardBodyGeometry,
    pub print_layers: Vec<BoardPrintLayerGeometry>,
    pub selection_strokes: Vec<BoardSelectionStrokeGeometry>,
    pub feature_edge_starts: Vec<[f32; 3]>,
    pub feature_edge_ends: Vec<[f32; 3]>,
    pub holes: Vec<Vec<[f32; 2]>>,
}

#[inline]
pub fn srgba_bytes(color: [f32; 4]) -> [u8; 4] {
    color.map(|value| (value.clamp(0.0, 1.0) * 255.0) as u8)
}

pub(crate) fn positions_aabb(positions: &[[f32; 3]]) -> Option<[[f32; 3]; 2]> {
    if positions.is_empty() {
        return None;
    }
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in positions {
        for axis in 0..3 {
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    (min.iter().all(|v| v.is_finite()) && max.iter().all(|v| v.is_finite())).then_some([min, max])
}

pub fn flat_normal_bits(normals: &[[f32; 3]]) -> Option<[f32; 3]> {
    let &first = normals.first()?;
    if !first.iter().all(|v| v.is_finite()) {
        return None;
    }
    let bits = |v: [f32; 3]| [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()];
    let first_bits = bits(first);
    normals
        .iter()
        .all(|&n| bits(n) == first_bits)
        .then_some(first)
}

/// The board body's (face, edge) colours. Layout 3D mode uses OpenDesign's
/// soft mint-sage surface; PCB/Case modes keep solder-mask green.
pub fn board_body_palette(board_style: &str, theme: &str) -> ([f32; 3], [f32; 3]) {
    if board_style == "layout" {
        if theme == "dark" {
            ([0.125, 0.255, 0.215], [0.19, 0.36, 0.30])
        } else {
            ([0.825, 0.922, 0.882], [0.665, 0.805, 0.745])
        }
    } else {
        ([0.14, 0.40, 0.25], [0.50, 0.41, 0.26])
    }
}

/// The selection stroke around one outer board contour, or `None` for a
/// degenerate contour.
pub fn board_selection_stroke(
    points: &[[f32; 2]],
    thickness: f32,
) -> Result<Option<MeshData>, String> {
    if points.len() < 3 {
        return Ok(None);
    }
    let mut boundary = Vec::with_capacity(points.len() + 1);
    boundary.extend_from_slice(points);
    boundary.push(points[0]);
    stroke_mesh(&boundary, 0.3, thickness + 0.1, [0.0, 0.0, 1.0]).map(Some)
}

pub fn board_body_colors(normals: &[[f32; 3]], board_style: &str, theme: &str) -> Vec<[u8; 4]> {
    let (face_color, edge_color) = board_body_palette(board_style, theme);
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
        let (mesh, cap_index_count) = board_mesh_with_cap_indices(&contour_refs, input.thickness)?;
        let colors = board_body_colors(&mesh.normals, board_style, theme);
        let indices = omit_sequential_indices(mesh.positions.len(), mesh.indices);
        let aabb = positions_aabb(&mesh.positions);
        hooks.measure("bs:board_body_mesh", t0);
        BoardBodyGeometry {
            positions: mesh.positions,
            normals: mesh.normals,
            colors,
            indices,
            cap_index_count,
            aabb,
        }
    };

    let mut print_layers: Vec<(BoardPrintLayerGeometry, Vec<u32>)> = Vec::new();
    if board_style != "layout" && !input.surfaces.is_empty() {
        let clipper = SurfaceClipper::new(&contour_refs, input.holes);
        let mut fill_tessellator = FillTessellator::new();
        let mut stroke_tessellator = StrokeTessellator::new();
        // One scratch lyon buffer for every surface tessellation and clip.
        let mut fill_buffers = VertexBuffers::new();
        // Tessellated+clipped x/y by exact ring bits. F.Cu/F.Mask (and backs)
        // share identical pad rings, so each unique ring pays lyon + clip
        // once; z/normal/color apply per layer at reuse. Texts stay out:
        // refdes strings are unique per part and never hit.
        let mut ring_cache: std::collections::HashMap<RingCacheKey, RingCacheEntry, FxBuildHasher> =
            std::collections::HashMap::with_hasher(FxBuildHasher);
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
            let has_text = !surface.text.is_empty();
            // Raw bit key: identical bits are identical lyon input, hence
            // identical x/y output. The clip-state token keeps pre/post
            // index-promotion results apart on large outlines.
            let cache_key = (!has_text).then(|| RingCacheKey {
                points: points
                    .iter()
                    .map(|point| [point[0].to_bits(), point[1].to_bits()])
                    .collect(),
                filled: surface.filled,
                width_bits: surface.width.to_bits(),
                back,
                indexed: clipper.clip_state_token(),
            });
            let cached = cache_key.as_ref().and_then(|key| ring_cache.get(key));
            let hit = cached.is_some();
            let mut fast_clipped = hit;
            let mut geometry = if let Some(entry) = cached {
                MeshData {
                    positions: entry
                        .xy
                        .iter()
                        .map(|point| [point[0], point[1], z])
                        .collect(),
                    normals: vec![normal; entry.xy.len()],
                    indices: entry.indices.clone(),
                    colors: None,
                }
            } else if has_text {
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
                    &mut fill_buffers,
                )? {
                    fast_clipped = true;
                    mesh
                } else {
                    surface_mesh_into(&mut fill_tessellator, &mut fill_buffers, points, z, normal)?
                }
            } else {
                stroke_mesh_into(
                    &mut stroke_tessellator,
                    &mut fill_buffers,
                    points,
                    surface.width,
                    z,
                    normal,
                )?
            };
            let t1 = hooks.now();
            if t0 >= 0.0 && t1 >= t0 {
                if has_text {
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
                clipper.clip_with_tessellator(
                    &mut geometry,
                    &mut fill_tessellator,
                    &mut fill_buffers,
                )?;
                let c1 = hooks.now();
                if c0 >= 0.0 && c1 >= c0 {
                    clip_ms += c1 - c0;
                }
            }
            if !hit && let Some(key) = cache_key {
                ring_cache.insert(
                    key,
                    RingCacheEntry {
                        xy: geometry
                            .positions
                            .iter()
                            .map(|point| [point[0], point[1]])
                            .collect(),
                        indices: geometry.indices.clone(),
                    },
                );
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
                        flat_normal: None,
                        indices: None,
                        aabb: None,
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
            layer.aabb = positions_aabb(&layer.positions);
            layer.flat_normal = flat_normal_bits(&layer.normals);
            if layer.flat_normal.is_some() {
                layer.normals.clear();
                layer.normals.shrink_to_fit();
            }
            layer
        })
        .collect();

    let (feature_edge_starts, feature_edge_ends) = {
        let t0 = hooks.now();
        let edges = board_mesh_feature_edges_split(&contour_refs, input.thickness);
        hooks.measure("bs:board_edges", t0);
        edges
    };

    let selection_strokes = {
        let t0 = hooks.now();
        let mut strokes = Vec::new();
        for contour in input.contours.iter().filter(|contour| !contour.hole) {
            let Some(outline) = board_selection_stroke(contour.points, input.thickness)? else {
                continue;
            };
            let indices = omit_sequential_indices(outline.positions.len(), outline.indices);
            let aabb = positions_aabb(&outline.positions);
            strokes.push(BoardSelectionStrokeGeometry {
                positions: outline.positions,
                normals: outline.normals,
                indices,
                aabb,
            });
        }
        hooks.measure("bs:board_selection", t0);
        strokes
    };

    Ok(BoardLocalGeometry {
        body,
        print_layers,
        selection_strokes,
        feature_edge_starts,
        feature_edge_ends,
        holes: input.holes.to_vec(),
    })
}

/// Tessellated+clipped x/y for one exact input ring on one board side.
/// Triangle winding depends on the side normal (`+Z` vs `-Z`), so `back` is
/// part of the key; z and color still apply per layer on the same side.
#[derive(PartialEq, Eq, Hash)]
struct RingCacheKey {
    points: Vec<[u32; 2]>,
    filled: bool,
    width_bits: u32,
    back: bool,
    indexed: bool,
}

struct RingCacheEntry {
    xy: Vec<[f32; 2]>,
    indices: Vec<u32>,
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
        assert!(!geom.feature_edge_starts.is_empty());
        assert_eq!(geom.feature_edge_starts.len(), geom.feature_edge_ends.len());
        assert!(geom.body.cap_index_count > 0);
        assert!(geom.body.cap_index_count.is_multiple_of(3));
        assert_eq!(geom.holes.len(), 1);
    }

    #[test]
    fn identical_pad_rings_share_xy_across_layers() {
        // The ring cache reuses tessellated+clipped x/y for identical input
        // rings; z, normal and color still apply per layer.
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 15.0], [0.0, 15.0]];
        let pad = [[10.0, 6.0], [14.0, 6.0], [14.0, 10.0], [10.0, 10.0]];
        let contours = [BoardContourInput {
            points: &outline,
            hole: false,
        }];
        let surfaces = ["F.Cu", "F.Mask"].map(|layer| BoardSurfaceInput {
            layer,
            points: &pad,
            width: 0.0,
            filled: true,
            text: "",
            rotation: 0.0,
            text_size: 0.0,
        });
        let holes: [Vec<[f32; 2]>; 0] = [];
        let input = BoardGeometryInput {
            thickness: 1.6,
            contours: &contours,
            surfaces: &surfaces,
            holes: &holes,
        };
        let geom = build_board_local_geometry(&input, "pcb", "light").unwrap();
        assert_eq!(geom.print_layers.len(), 2);
        let (cu, mask) = (&geom.print_layers[0], &geom.print_layers[1]);
        assert_eq!(cu.layer, "F.Cu");
        assert_eq!(mask.layer, "F.Mask");
        assert_eq!(cu.indices, mask.indices);
        assert_eq!(cu.positions.len(), mask.positions.len());
        assert_eq!(cu.normals, mask.normals);
        assert_eq!(cu.flat_normal, Some([0.0, 0.0, 1.0]));
        assert_eq!(cu.flat_normal, mask.flat_normal);
        assert!(cu.aabb.is_some());
        assert!(mask.aabb.is_some());
        for (a, b) in cu.positions.iter().zip(&mask.positions) {
            assert_eq!([a[0], a[1]], [b[0], b[1]]);
            assert_ne!(a[2], b[2]);
        }
    }

    #[test]
    fn ring_cache_preserves_opposite_winding_between_front_and_back_layers() {
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 15.0], [0.0, 15.0]];
        let pad = [[10.0, 6.0], [14.0, 6.0], [14.0, 10.0], [10.0, 10.0]];
        let contours = [BoardContourInput {
            points: &outline,
            hole: false,
        }];
        let holes: [Vec<[f32; 2]>; 0] = [];
        let make_surface = |layer| BoardSurfaceInput {
            layer,
            points: &pad,
            width: 0.0,
            filled: true,
            text: "",
            rotation: 0.0,
            text_size: 0.0,
        };
        let build = |layers: &[&'static str]| {
            let surfaces: Vec<_> = layers.iter().map(|&l| make_surface(l)).collect();
            build_board_local_geometry(
                &BoardGeometryInput {
                    thickness: 1.6,
                    contours: &contours,
                    surfaces: &surfaces,
                    holes: &holes,
                },
                "pcb",
                "light",
            )
            .unwrap()
        };

        let fresh_front = build(&["F.Cu"]).print_layers.pop().unwrap();
        let fresh_back = build(&["B.Cu"]).print_layers.pop().unwrap();
        assert_ne!(
            fresh_front.indices, fresh_back.indices,
            "front and back pads must wind oppositely for back-face culling"
        );

        for order in [["F.Cu", "B.Cu"], ["B.Cu", "F.Cu"]] {
            let geom = build(&order);
            let front = geom
                .print_layers
                .iter()
                .find(|layer| layer.layer == "F.Cu")
                .unwrap();
            let back = geom
                .print_layers
                .iter()
                .find(|layer| layer.layer == "B.Cu")
                .unwrap();
            assert_eq!(front, &fresh_front, "front mismatch for order {order:?}");
            assert_eq!(back, &fresh_back, "back mismatch for order {order:?}");
        }
    }

    #[test]
    fn ring_cache_reuse_is_surface_order_independent() {
        // Reuse must be exact in both directions: whichever layer computes
        // first, the other layer's mesh is bit-identical to a fresh build.
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 15.0], [0.0, 15.0]];
        let pad = [[10.0, 6.0], [14.0, 6.0], [14.0, 10.0], [10.0, 10.0]];
        let hole = [[11.0, 7.0], [13.0, 7.0], [13.0, 9.0], [11.0, 9.0]];
        let contours = [BoardContourInput {
            points: &outline,
            hole: false,
        }];
        let holes = [hole.to_vec()];
        let build = |layers: &[&'static str]| {
            let surfaces: Vec<BoardSurfaceInput<'_>> = layers
                .iter()
                .map(|layer| BoardSurfaceInput {
                    layer,
                    points: &pad,
                    width: 0.0,
                    filled: true,
                    text: "",
                    rotation: 0.0,
                    text_size: 0.0,
                })
                .collect();
            build_board_local_geometry(
                &BoardGeometryInput {
                    thickness: 1.6,
                    contours: &contours,
                    surfaces: &surfaces,
                    holes: &holes,
                },
                "pcb",
                "",
            )
            .unwrap()
        };
        let forward = build(&["F.Cu", "F.Mask"]);
        let backward = build(&["F.Mask", "F.Cu"]);
        for layer in ["F.Cu", "F.Mask"] {
            let find = |geom: &BoardLocalGeometry| {
                geom.print_layers
                    .iter()
                    .position(|candidate| candidate.layer == layer)
                    .unwrap()
            };
            assert_eq!(
                forward.print_layers[find(&forward)],
                backward.print_layers[find(&backward)]
            );
        }
    }

    /// Manual Stress-625-scale benchmark. Run with
    /// `cargo test --release -p boardstudio-board-mesh stress_board_geometry_bench -- --ignored --nocapture`.
    /// The synthetic input mirrors the measured Stress 625 worker packet
    /// (one rect outline, 3149 drill holes, 2500 duplicate-padded SMD quads,
    /// 96 annular controller rings, 625 silk outlines, 625 refdes texts) for
    /// phase-level regression tracking; it is a workload model, not a byte
    /// replica.
    #[test]
    #[ignore = "manual board-mesh stress benchmark"]
    fn stress_board_geometry_bench() {
        use std::cell::RefCell;
        use std::collections::BTreeMap;

        struct RecHooks {
            origin: std::time::Instant,
            measures: RefCell<BTreeMap<&'static str, f64>>,
        }
        impl BoardPerfHooks for RecHooks {
            fn now(&self) -> f64 {
                self.origin.elapsed().as_secs_f64() * 1000.0
            }
            fn measure(&self, name: &'static str, start: f64) {
                *self.measures.borrow_mut().entry(name).or_default() += self.now() - start;
            }
            fn measure_range(&self, name: &'static str, start: f64, end: f64) {
                *self.measures.borrow_mut().entry(name).or_default() += end - start;
            }
        }

        fn circle(center: [f32; 2], radius: f32, points: usize) -> Vec<[f32; 2]> {
            ellipse(center, radius, radius, points)
        }

        fn ellipse(center: [f32; 2], rx: f32, ry: f32, points: usize) -> Vec<[f32; 2]> {
            (0..points)
                .map(|i| {
                    let angle = 2.0 * std::f32::consts::PI * i as f32 / points as f32;
                    [center[0] + rx * angle.cos(), center[1] + ry * angle.sin()]
                })
                .collect()
        }

        const ROWS: usize = 25;
        const COLS: usize = 25;
        const PITCH: f32 = 19.05;
        let outline = [
            [-12.0, -12.0],
            [497.2, -12.0],
            [497.2, 469.2],
            [-12.0, 469.2],
        ];
        let mut hole_rings: Vec<Vec<[f32; 2]>> = Vec::new();
        let mut surface_points: Vec<Vec<[f32; 2]>> = Vec::new();
        // (surface index, layer, filled, text, rotation, text_size, width)
        let mut surface_meta: Vec<(usize, &'static str, bool, String, f32, f32, f32)> = Vec::new();
        // Rect pads arrive as 68-point rings with 4 distinct corners and
        // runs of duplicate points; replicate the shape lyon actually sees.
        let padded_quad = |center: [f32; 2], half: f32| {
            let corners = [
                [center[0] - half, center[1] - half],
                [center[0] + half, center[1] - half],
                [center[0] + half, center[1] + half],
                [center[0] - half, center[1] + half],
            ];
            corners
                .iter()
                .flat_map(|corner| std::iter::repeat_n(*corner, 17))
                .collect::<Vec<_>>()
        };
        for row in 0..ROWS {
            for col in 0..COLS {
                let cx = col as f32 * PITCH;
                let cy = row as f32 * PITCH;
                // Five drill holes per key: two switch pins, two diode pads,
                // one mount hole.
                for (dx, dy, radius) in [
                    (-5.08, 0.0, 0.6),
                    (5.08, 0.0, 0.6),
                    (-2.5, -4.0, 0.4),
                    (2.5, -4.0, 0.4),
                    (0.0, 5.0, 0.75),
                ] {
                    hole_rings.push(circle([cx + dx, cy + dy], radius, 68));
                }
                // Hole-free SMD diode quads (copper + mask).
                for (dx, dy, layer) in [
                    (-2.5, 2.5, "F.Cu"),
                    (2.5, 2.5, "F.Cu"),
                    (-2.5, 2.5, "F.Mask"),
                    (2.5, 2.5, "F.Mask"),
                ] {
                    surface_points.push(padded_quad([cx + dx, cy + dy], 0.85));
                    surface_meta.push((
                        surface_points.len() - 1,
                        layer,
                        true,
                        String::new(),
                        0.0,
                        0.0,
                        0.0,
                    ));
                }
                // One hole-free silk outline per key.
                surface_points.push(ellipse([cx, cy - 1.0], 3.5, 2.0, 40));
                surface_meta.push((
                    surface_points.len() - 1,
                    "F.SilkS",
                    true,
                    String::new(),
                    0.0,
                    0.0,
                    0.0,
                ));
                // One silkscreen refdes per key.
                surface_points.push(vec![[cx, cy + 8.0]]);
                surface_meta.push((
                    surface_points.len() - 1,
                    "F.SilkS",
                    true,
                    format!("D{}", row * COLS + col),
                    0.0,
                    1.0,
                    0.0,
                ));
            }
        }
        // Controller thru-hole pins: annular front/back rings with drills.
        for i in 0..24 {
            let x = 480.0 + (i % 6) as f32 * 2.0;
            let y = 440.0 + (i / 6) as f32 * 2.0;
            hole_rings.push(circle([x, y], 0.5, 68));
            for layer in ["F.Cu", "B.Cu", "F.Mask", "B.Mask"] {
                surface_points.push(circle([x, y], 0.85, 68));
                surface_meta.push((
                    surface_points.len() - 1,
                    layer,
                    true,
                    String::new(),
                    0.0,
                    0.0,
                    0.0,
                ));
            }
        }
        let contours = [BoardContourInput {
            points: &outline,
            hole: false,
        }];
        let surfaces: Vec<BoardSurfaceInput<'_>> = surface_meta
            .iter()
            .map(
                |(index, layer, filled, text, rotation, text_size, width)| BoardSurfaceInput {
                    layer,
                    points: &surface_points[*index],
                    width: *width,
                    filled: *filled,
                    text,
                    rotation: *rotation,
                    text_size: *text_size,
                },
            )
            .collect();
        let input = BoardGeometryInput {
            thickness: 1.6,
            contours: &contours,
            surfaces: &surfaces,
            holes: &hole_rings,
        };
        println!(
            "synthetic stress input: holes={} surfaces={}",
            hole_rings.len(),
            surfaces.len()
        );
        for iteration in 0..3 {
            let hooks = RecHooks {
                origin: std::time::Instant::now(),
                measures: RefCell::new(BTreeMap::new()),
            };
            let start = std::time::Instant::now();
            let geometry =
                build_board_local_geometry_with_hooks(&input, "pcb", "", &hooks).unwrap();
            let total_ms = start.elapsed().as_secs_f64() * 1000.0;
            assert!(!geometry.body.positions.is_empty());
            assert!(!geometry.print_layers.is_empty());
            assert!(!geometry.feature_edge_starts.is_empty());
            assert_eq!(
                geometry.feature_edge_starts.len(),
                geometry.feature_edge_ends.len()
            );
            let body_tris = geometry
                .body
                .indices
                .as_ref()
                .map_or(geometry.body.positions.len() / 3, |indices| {
                    indices.len() / 3
                });
            let print_tris: usize = geometry
                .print_layers
                .iter()
                .map(|layer| {
                    layer
                        .indices
                        .as_ref()
                        .map_or(layer.positions.len() / 3, |indices| indices.len() / 3)
                })
                .sum();
            // Tessellation is deterministic: pin exact counts so any
            // triangulation, clipping or cache change shows up here.
            assert_eq!(body_tris, 869136);
            assert_eq!(print_tris, 115946);
            assert_eq!(geometry.print_layers.len(), 5);
            assert_eq!(geometry.feature_edge_starts.len(), 428276);
            println!(
                "iter={iteration} total={total_ms:.2}ms body_tris={body_tris} print_tris={print_tris} layers={} edges={}",
                geometry.print_layers.len(),
                geometry.feature_edge_starts.len(),
            );
            for (name, ms) in hooks.measures.borrow().iter() {
                println!("    {name}: {ms:.2}ms");
            }
            // Packet encode + input fingerprint ride on every worker reply.
            let start = std::time::Instant::now();
            let fingerprint = board_input_fingerprint(&input, "pcb", "");
            let fingerprint_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = std::time::Instant::now();
            let packet = crate::encode_board_local_geometry(
                crate::BoardMeshKey {
                    key: "bench".into(),
                    fingerprint,
                },
                &geometry,
            )
            .unwrap();
            println!(
                "    bs:board_fingerprint: {fingerprint_ms:.2}ms bs:board_encode: {:.2}ms packet_bytes={}",
                start.elapsed().as_secs_f64() * 1000.0,
                packet.len(),
            );
        }
    }
}
