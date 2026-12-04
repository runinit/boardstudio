use super::text::text_mesh;
use super::*;
use lyon_tessellation::{FillTessellator, StrokeTessellator};
use std::cell::RefCell;

const BOARD_MESH_CACHE_LIMIT: usize = 8;

struct CachedBoardMeshes {
    board_body: SceneObject,
    print_layers: Vec<SceneObject>,
    selection_strokes: Vec<SceneObject>,
    holes: Rc<[Vec<[f32; 2]>]>,
}

thread_local! {
    static BOARD_MESH_CACHE: RefCell<Vec<(u64, Rc<CachedBoardMeshes>)>> = const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(super) fn board_mesh_cache_len() -> usize {
    BOARD_MESH_CACHE.with(|cache| cache.borrow().len())
}

pub(super) fn board_local_fingerprint(board: &BoardInput, board_style: &str, theme: &str) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    board.thickness.to_bits().hash(&mut hash);
    board_style.hash(&mut hash);
    // Case uses `"pcb"`, whose body and print-layer colours ignore theme.
    if board_style == "layout" {
        theme.hash(&mut hash);
    }
    board.contours.len().hash(&mut hash);
    for contour in &board.contours {
        contour.hole.hash(&mut hash);
        contour.points.len().hash(&mut hash);
        for p in &contour.points {
            p.map(f32::to_bits).hash(&mut hash);
        }
    }
    board.holes.len().hash(&mut hash);
    for hole in &board.holes {
        hole.len().hash(&mut hash);
        for p in hole {
            p.map(f32::to_bits).hash(&mut hash);
        }
    }
    board.surfaces.len().hash(&mut hash);
    for surface in &board.surfaces {
        surface.layer.hash(&mut hash);
        surface.width.to_bits().hash(&mut hash);
        surface.filled.hash(&mut hash);
        surface.text.hash(&mut hash);
        surface.rotation.to_bits().hash(&mut hash);
        surface.text_size.to_bits().hash(&mut hash);
        surface.points.len().hash(&mut hash);
        for p in &surface.points {
            p.map(f32::to_bits).hash(&mut hash);
        }
    }
    hash.finish()
}

fn cached_board_meshes(
    board: &BoardInput,
    board_style: &str,
    theme: &str,
) -> Result<Rc<CachedBoardMeshes>, JsValue> {
    let key = board_local_fingerprint(board, board_style, theme);
    if let Some(hit) = BOARD_MESH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let pos = cache.iter().position(|(k, _)| *k == key)?;
        let entry = cache.remove(pos);
        let value = entry.1.clone();
        cache.push(entry);
        Some(value)
    }) {
        return Ok(hit);
    }
    let built = Rc::new(build_board_local_meshes(board, board_style, theme, key)?);
    BOARD_MESH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= BOARD_MESH_CACHE_LIMIT {
            cache.remove(0);
        }
        cache.push((key, built.clone()));
    });
    Ok(built)
}

fn build_board_local_meshes(
    board: &BoardInput,
    board_style: &str,
    theme: &str,
    board_key: u64,
) -> Result<CachedBoardMeshes, JsValue> {
    let _span = PerfSpan::new("bs:build_board_meshes");
    let contour_refs = board
        .contours
        .iter()
        .map(ContourInput::as_board_contour)
        .chain(
            board
                .holes
                .iter()
                .map(|points| BoardContour { points, hole: true }),
        )
        .collect::<Vec<_>>();
    let board_area = board
        .contours
        .iter()
        .map(|contour| polygon_area(&contour.points) * if contour.hole { -1.0 } else { 1.0 })
        .sum::<f32>()
        - board
            .holes
            .iter()
            .map(|hole| polygon_area(hole))
            .sum::<f32>();
    let board_area = board_area.max(1.0);
    let board_body = {
        let _body_span = PerfSpan::new("bs:board_body_mesh");
        board_body_mesh(
            &contour_refs,
            board.thickness,
            Mat4::identity(),
            board_style,
            theme,
        )?
    };
    let mut batched: Vec<SceneObject> = Vec::new();
    if board_style != "layout" && !board.surfaces.is_empty() {
        let clipper = SurfaceClipper::new(&contour_refs, &board.holes);
        let mut fill_tessellator = FillTessellator::new();
        let mut stroke_tessellator = StrokeTessellator::new();
        let mut surfaces_ms = 0.0_f64;
        let mut clip_ms = 0.0_f64;
        let mut text_ms = 0.0_f64;
        let mut append_ms = 0.0_f64;
        let surfaces_origin = perf_now();
        for surface in &board.surfaces {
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
            let points = &surface.points;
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
                board.thickness + layer_offset
            };
            let normal = if back {
                [0.0, 0.0, -1.0]
            } else {
                [0.0, 0.0, 1.0]
            };
            let t0 = perf_now();
            let mut fast_clipped = false;
            let mut geometry = if !surface.text.is_empty() {
                text_mesh(
                    &surface.text,
                    surface.points.first().copied().unwrap_or_default(),
                    surface.text_size.max(0.1),
                    surface.rotation,
                    back,
                    z,
                )
            } else if surface.filled {
                if let Some(mesh) = clipper
                    .try_tessellate_filled_with_holes(points, z, normal, &mut fill_tessellator)
                    .map_err(|error| JsValue::from_str(&error))?
                {
                    fast_clipped = true;
                    Ok(mesh)
                } else {
                    surface_mesh_with(&mut fill_tessellator, points, z, normal)
                }
            } else {
                stroke_mesh_with(&mut stroke_tessellator, points, surface.width, z, normal)
            }
            .map_err(|error| JsValue::from_str(&error))?;
            let t1 = perf_now();
            if t0 >= 0.0 && t1 >= t0 {
                if !surface.text.is_empty() {
                    text_ms += t1 - t0;
                } else {
                    surfaces_ms += t1 - t0;
                }
            }
            let color = if covered_copper {
                [0.14, 0.40, 0.25, 1.0]
            } else {
                match kind {
                    "Silkscreen" => [0.93, 0.92, 0.85, 1.0],
                    "Mask" | "Copper" => [0.76, 0.58, 0.22, 1.0],
                    _ => [0.10, 0.30, 0.21, 1.0],
                }
            };
            if !fast_clipped {
                let c0 = perf_now();
                clipper
                    .clip_with_tessellator(&mut geometry, &mut fill_tessellator)
                    .map_err(|error| JsValue::from_str(&error))?;
                let c1 = perf_now();
                if c0 >= 0.0 && c1 >= c0 {
                    clip_ms += c1 - c0;
                }
            }
            let color = srgba(color);
            let a0 = perf_now();
            if let Some(target) = batched
                .iter_mut()
                .find(|o| o.groups[1] == kind && o.groups[2] == surface.layer && o.color == color)
            {
                append_print_mesh(
                    Rc::make_mut(&mut target.mesh),
                    geometry.positions.into_iter().map(Vec3::from),
                    geometry.normals.into_iter().map(Vec3::from),
                    geometry.indices,
                );
            } else {
                let (roughness, metallic) = if kind == "Copper" || kind == "Mask" {
                    (0.35, 0.65)
                } else {
                    (0.8, 0.0)
                };
                let mut layer = empty_object("pcb", [1.0; 4], roughness, metallic);
                layer.groups = vec!["PCB".into(), kind.into(), surface.layer.clone()];
                layer.color = color;
                let mesh = Rc::make_mut(&mut layer.mesh);
                mesh.indices = Indices::U32(Vec::new());
                append_print_mesh(
                    mesh,
                    geometry.positions.into_iter().map(Vec3::from),
                    geometry.normals.into_iter().map(Vec3::from),
                    geometry.indices,
                );
                batched.push(layer);
            }
            let a1 = perf_now();
            if a0 >= 0.0 && a1 >= a0 {
                append_ms += a1 - a0;
            }
        }
        if surfaces_origin >= 0.0 {
            perf_measure_range(
                "bs:board_surfaces",
                surfaces_origin,
                surfaces_origin + surfaces_ms,
            );
            perf_measure_range("bs:board_clip", surfaces_origin, surfaces_origin + clip_ms);
            perf_measure_range("bs:board_text", surfaces_origin, surfaces_origin + text_ms);
            perf_measure_range(
                "bs:board_append",
                surfaces_origin,
                surfaces_origin + append_ms,
            );
        }
    }
    let mut board_body = data_object("pcb", board_body, BOARD_BODY_COLOR, 0.78, 0.0);
    board_body.groups.push("PCB".into());
    board_body.precomputed_edge_segments = Some(Rc::new({
        let _edges_span = PerfSpan::new("bs:board_edges");
        crate::geometry::board_mesh_feature_edges(&contour_refs, board.thickness)
    }));
    let mut selection_strokes = {
        let _selection_span = PerfSpan::new("bs:board_selection");
        board_selection_meshes(&board.contours, board.thickness, Mat4::identity())?
            .into_iter()
            .map(|outline| {
                // Theme selection colour is applied per-scene in `build_scene`
                // so `"pcb"` board meshes remain theme-independent in cache.
                let mut object =
                    data_object("pcb-selection", outline, BOARD_BODY_COLOR, 0.45, 0.15);
                object.groups.push("PCB".into());
                object
            })
            .collect::<Vec<_>>()
    };
    // Derive geometry hashes from the already-computed `board_key` so
    // `mesh_fingerprint` skips SipHashing tens of thousands of vertex floats.
    {
        let _finalize_span = PerfSpan::new("bs:board_finalize");
        for (slot, object) in std::iter::once(&mut board_body)
            .chain(&mut selection_strokes)
            .chain(&mut batched)
            .enumerate()
        {
            omit_sequential_indices(Rc::make_mut(&mut object.mesh));
            object.geometry_hash = Some(
                board_key
                    .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    .wrapping_add(slot as u64),
            );
            object.cached_fingerprint = Some(mesh_fingerprint(object));
        }
    }
    Ok(CachedBoardMeshes {
        board_body,
        print_layers: batched,
        selection_strokes,
        holes: board.holes.clone().into(),
    })
}

pub(super) struct BuiltScene {
    pub(super) objects: Vec<SceneObject>,
    pub(super) revision: u64,
    pub(super) keep_camera: bool,
    pub(super) board_base: Option<BoardBaseContext>,
    pub(super) mechanical_stack: Vec<StackLayerInput>,
}

impl BuiltScene {
    /// Empty scene packet shared by the transient body/proxy/handle builders so
    /// the three dummy constructors cannot drift apart.
    pub(super) fn empty() -> Self {
        Self {
            objects: Vec::new(),
            revision: 0,
            keep_camera: true,
            board_base: None,
            mechanical_stack: Vec::new(),
        }
    }
}

/// What a transient live board outline needs from the accepted board scene, so
/// `setLivePreview` carries only contours: the board-local -> world transform,
/// thickness, drill holes and the board body's explode offset.
pub(super) struct BoardBaseContext {
    pub(super) pcb_transform: Mat4,
    pub(super) pcb_z_shift: f32,
    pub(super) thickness: f32,
    pub(super) holes: Rc<[Vec<[f32; 2]>]>,
    pub(super) explode: f32,
    pub(super) board_style: String,
}

pub(super) fn is_keycap_body_id(id: &str) -> bool {
    id.starts_with("keycap:") || id.starts_with("keycap-prism:")
}

pub(super) fn is_procedural_legend_id(id: &str) -> bool {
    id.starts_with("keycap-prism-legend:")
}

pub(super) fn is_keycap_legend_id(id: &str) -> bool {
    id.starts_with("keycap-legend:") || is_procedural_legend_id(id)
}

fn is_keycap_id(id: &str) -> bool {
    is_keycap_body_id(id) || is_keycap_legend_id(id)
}

/// The board body tessellated from `contours` in world space. Layout 3D mode
/// uses OpenDesign's soft mint-sage surface; PCB/Case modes keep solder-mask green.
pub(super) fn board_body_mesh(
    contours: &[BoardContour<'_>],
    thickness: f32,
    pcb_transform: Mat4,
    board_style: &str,
    theme: &str,
) -> Result<MeshData, JsValue> {
    let mut mesh = board_mesh(contours, thickness).map_err(|error| JsValue::from_str(&error))?;
    let (face_color, edge_color) = if board_style == "layout" {
        if theme == "dark" {
            ([0.125, 0.255, 0.215], [0.19, 0.36, 0.30])
        } else {
            ([0.825, 0.922, 0.882], [0.665, 0.805, 0.745])
        }
    } else {
        ([0.14, 0.40, 0.25], [0.50, 0.41, 0.26])
    };
    mesh.colors = Some(
        mesh.normals
            .iter()
            .map(|normal| {
                if normal[2].abs() > 0.5 {
                    face_color
                } else {
                    edge_color
                }
            })
            .collect(),
    );
    translate_mesh(&mut mesh, pcb_transform);
    Ok(mesh)
}

/// The workbench blue selection stroke around each outer board contour, in world space.
pub(super) fn board_selection_meshes(
    contours: &[ContourInput],
    thickness: f32,
    pcb_transform: Mat4,
) -> Result<Vec<MeshData>, JsValue> {
    let mut meshes = Vec::new();
    for contour in contours.iter().filter(|contour| !contour.hole) {
        let points = &contour.points;
        if points.len() < 3 {
            continue;
        }
        let mut boundary = points.clone();
        boundary.push(points[0]);
        let mut outline = stroke_mesh(&boundary, 0.3, thickness + 0.1, [0.0, 0.0, 1.0])
            .map_err(|error| JsValue::from_str(&error))?;
        translate_mesh(&mut outline, pcb_transform);
        meshes.push(outline);
    }
    Ok(meshes)
}

pub(super) const BOARD_BODY_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

pub(super) fn board_selection_color(theme: &str) -> [f32; 4] {
    if theme == "dark" {
        [0.604, 0.678, 1.0, 1.0]
    } else {
        [0.220, 0.345, 0.839, 1.0]
    }
}

pub(super) fn build_scene(input: SceneInput) -> Result<BuiltScene, JsValue> {
    let mut output = BuiltScene::empty();
    output.revision = input.revision;
    output.keep_camera = input.keep_camera;
    // Stack height ranks are computed once; per-object explode lookups below
    // reuse them instead of re-sorting heights per body.
    let stack_ranks = precompute_stack_ranks(&input.mechanical_stack);
    if let Some(board) = input.board {
        let hidden = |id: &str| input.hidden.iter().any(|entry| entry == id);
        let explode_z = if input.view == "exploded" {
            explode_offset(stack_index_with_ranks(&stack_ranks, "pcb"))
        } else {
            0.0
        };
        let pcb_z_shift = if input.mechanical_stack.is_empty() {
            0.0
        } else {
            -board.thickness
        };
        let pcb_transform = Mat4::from_translation(Vec3::new(0.0, 0.0, explode_z))
            * physical_pcb_transform(
                input.reference.as_ref().map(|reference| {
                    (
                        [reference.pose.at.x, reference.pose.at.y],
                        reference.pose.rotation,
                        reference.elevation,
                    )
                }),
                board.thickness,
                !input.mechanical_stack.is_empty(),
            );
        if !hidden("PCB") {
            let cached = cached_board_meshes(&board, &input.board_style, &input.theme)?;
            output.board_base = Some(BoardBaseContext {
                pcb_transform,
                pcb_z_shift,
                thickness: board.thickness,
                holes: cached.holes.clone(),
                explode: explode_offset(stack_index_with_ranks(&stack_ranks, "pcb")),
                board_style: input.board_style.clone(),
            });
            let selection_color = srgba(board_selection_color(&input.theme));
            output.objects.extend(
                std::iter::once(&cached.board_body)
                    .chain(
                        cached
                            .print_layers
                            .iter()
                            .filter(|layer| !hidden(&layer.groups[1])),
                    )
                    .cloned()
                    .chain(cached.selection_strokes.iter().cloned().map(|mut object| {
                        object.color = selection_color;
                        if let Some(fp) = &mut object.cached_fingerprint {
                            fp.material[0] = u32::from_le_bytes([
                                selection_color.r,
                                selection_color.g,
                                selection_color.b,
                                selection_color.a,
                            ]);
                        }
                        object
                    }))
                    .map(|mut object| {
                        object.base_transform = pcb_transform;
                        object.pcb_placed = true;
                        object
                    }),
            );
        }
        // Models and module bodies keep board-local vertices under the shared
        // `pcb_transform`, so a `pcbZShift` body patch moves their meshes,
        // edges, lines and pick rays in lockstep with the board.
        for loaded in input.models {
            if hidden("Models") || hidden(&loaded.id) {
                continue;
            }
            if let Some(model) = board.models.iter().find(|model| model.id == loaded.id) {
                let keycap = model.path.to_ascii_lowercase().contains("keycap");
                if keycap && hidden("Keycaps") {
                    continue;
                }
                let back = model.side == "back";
                let model_transform = pcb_model_transform(
                    [
                        model.pose.at.x,
                        model.pose.at.y,
                        if back { 0.0 } else { board.thickness },
                    ],
                    model.pose.rotation,
                    back,
                    [model.offset.x, model.offset.y, model.offset.z],
                    [model.rotation.x, model.rotation.y, model.rotation.z],
                    [model.scale.x, model.scale.y, model.scale.z],
                );
                let color = if input.selected_layer == model.reference {
                    board_selection_color(&input.theme)
                } else {
                    [0.70, 0.73, 0.77, 1.0]
                };
                let mut object = if loaded.retain {
                    empty_object(&model.reference, color, 0.55, 0.12)
                } else {
                    mesh_object(
                        &model.reference,
                        loaded.mesh,
                        model_transform,
                        color,
                        0.55,
                        0.12,
                    )?
                };
                if !loaded.retain
                    && let Some(lines) = loaded.lines
                {
                    push_transformed_lines(&mut object.lines, lines, model_transform)?;
                }
                object.base_transform = pcb_transform;
                object.pcb_placed = true;
                object.groups = vec!["Models".into(), loaded.id.clone()];
                if keycap {
                    object.groups.push("Keycaps".into());
                }
                // Print objects may be merged by batch_surfaces below.
                if is_print_layer(&object.groups) {
                    if loaded.retain {
                        return Err("Cannot retain a batched model".into());
                    }
                } else {
                    let cols: [[f32; 4]; 4] = model_transform.into();
                    let c = object.color;
                    object.model = Some(ModelPlacement {
                        row_id: loaded.id,
                        transform: cols.map(|col| col.map(f32::to_bits)),
                        color: [c.r, c.g, c.b, c.a],
                    });
                    object.retain_model = loaded.retain;
                }
                output.objects.push(object);
            }
        }
        for body in input.module_bodies {
            if hidden(&body.id) {
                continue;
            }
            let mut mesh = module_body_mesh(&body).map_err(|error| JsValue::from_str(&error))?;
            if mesh.positions.is_empty() {
                continue;
            }
            translate_mesh(
                &mut mesh,
                Mat4::from_translation(Vec3::new(0.0, 0.0, body.z)),
            );
            let color = if input.selected_layer == body.id {
                board_selection_color(&input.theme)
            } else {
                [0.28, 0.49, 0.40, 1.0]
            };
            push_data(&mut output, &body.id, mesh, color, 0.72, 0.0);
            if let Some(obj) = output.objects.last_mut() {
                obj.base_transform = pcb_transform;
                obj.pcb_placed = true;
            }
        }
        for body in input.bodies {
            if let Some(object) = build_body_object_with_ranks(
                body,
                &input.theme,
                &input.view,
                &input.selected_layer,
                &input.hidden,
                &input.mechanical_stack,
                &stack_ranks,
            )? {
                output.objects.push(object);
            }
        }
        if let Some(battery) = input.battery
            && !hidden("battery")
        {
            let offset = if input.view == "exploded" {
                explode_offset(stack_index_with_ranks(&stack_ranks, "battery"))
            } else {
                0.0
            };
            let center_z = input
                .mechanical_stack
                .iter()
                .find(|layer| layer.id == "battery")
                .map_or(-battery.size.z / 2.0, |layer| {
                    layer.z + layer.thickness / 2.0
                })
                + offset;
            let mut box_geometry = box_data([battery.size.x, battery.size.y, battery.size.z]);
            translate_mesh(
                &mut box_geometry,
                Mat4::from_translation(Vec3::new(battery.at.x, battery.at.y, center_z)),
            );
            let pouch_color = if input.selected_layer == "battery" {
                board_selection_color(&input.theme)
            } else {
                [0.76, 0.43, 0.24, 1.0]
            };
            push_data(&mut output, "battery", box_geometry, pouch_color, 0.7, 0.02);
            // The cable leaves the cell edge nearest its exit, behind a lighter
            // pouch seal strip, and ends in a JST-PH-sized connector so the cell's
            // orientation reads at a glance.
            let (hx, hy) = (battery.size.x / 2.0, battery.size.y / 2.0);
            let (dx, dy) = (
                battery.cable_exit.x - battery.at.x,
                battery.cable_exit.y - battery.at.y,
            );
            let along_x = dx.abs() * hy >= dy.abs() * hx;
            let (sign, edge, seal_size, plug_size) = if along_x {
                (
                    dx.signum(),
                    [
                        battery.at.x + dx.signum() * hx,
                        battery.at.y + dy.clamp(-hy, hy),
                    ],
                    [2.0, (battery.size.y - 1.0).max(0.5), battery.size.z + 0.2],
                    [4.5, 6.0, 3.0],
                )
            } else {
                (
                    dy.signum(),
                    [
                        battery.at.x + dx.clamp(-hx, hx),
                        battery.at.y + dy.signum() * hy,
                    ],
                    [(battery.size.x - 1.0).max(0.5), 2.0, battery.size.z + 0.2],
                    [6.0, 4.5, 3.0],
                )
            };
            let mut seal = box_data(seal_size);
            let inset = sign * 1.0;
            translate_mesh(
                &mut seal,
                Mat4::from_translation(if along_x {
                    Vec3::new(battery.at.x + sign * hx - inset, battery.at.y, center_z)
                } else {
                    Vec3::new(battery.at.x, battery.at.y + sign * hy - inset, center_z)
                }),
            );
            push_data(
                &mut output,
                "battery",
                seal,
                [0.9, 0.74, 0.56, 1.0],
                0.6,
                0.02,
            );
            let exit = [battery.cable_exit.x, battery.cable_exit.y];
            if (exit[0] - edge[0]).hypot(exit[1] - edge[1]) > 1e-3 {
                let cable = stroke_mesh(&[edge, exit], 0.45, center_z, [0.0, 0.0, 1.0])
                    .map_err(|error| JsValue::from_str(&error))?;
                push_data(
                    &mut output,
                    "battery",
                    cable,
                    [0.81, 0.25, 0.22, 1.0],
                    0.72,
                    0.0,
                );
            }
            let mut plug = box_data(plug_size);
            translate_mesh(
                &mut plug,
                Mat4::from_translation(Vec3::new(exit[0], exit[1], center_z)),
            );
            push_data(
                &mut output,
                "battery",
                plug,
                [0.93, 0.91, 0.86, 1.0],
                0.55,
                0.0,
            );
        }
    }
    let pcb_index = stack_index_with_ranks(&stack_ranks, "pcb");
    for object in output
        .objects
        .iter_mut()
        .filter(|object| object.body.is_none())
    {
        if is_keycap_id(&object.id) {
            object.groups.extend(["Keycaps".into(), "Models".into()]);
        }
        if (object.id == "pcb" || object.id == "pcb-selection")
            && !object.groups.iter().any(|g| g == "PCB")
        {
            object.groups.push("PCB".into());
        }
        object.explode = object_explode_with_ranks(
            &stack_ranks,
            &object.id,
            &object.groups,
            None,
            (pcb_index >= 0).then(|| explode_offset(pcb_index)),
        );
    }
    batch_surfaces(&mut output.objects);
    output.mechanical_stack = input.mechanical_stack;
    Ok(output)
}

fn module_body_mesh(body: &ModuleBodyInput) -> Result<MeshData, String> {
    if body.id.is_empty()
        || !body.z.is_finite()
        || !body.thickness.is_finite()
        || body.thickness <= 0.0
    {
        return Err("Module body identity and thickness must be valid".into());
    }
    let contour_refs = body
        .contours
        .iter()
        .map(ContourInput::as_board_contour)
        .collect::<Vec<_>>();
    board_mesh(&contour_refs, body.thickness)
}

fn is_component_body(id: &str, body: &BodyPlacement, stack: &[StackLayerInput]) -> bool {
    !stack.is_empty()
        && !is_keycap_id(id)
        && body.explosion_group.is_none()
        && !id.starts_with("gasket:")
        && !stack.iter().any(|layer| layer.id == id)
}

fn body_groups(id: &str, body: &BodyPlacement, stack: &[StackLayerInput]) -> Vec<String> {
    let mut groups = vec![id.to_owned()];
    if is_keycap_id(id) {
        groups.extend(["Keycaps".into(), "Models".into()]);
    } else if is_component_body(id, body, stack) {
        groups.push("Models".into());
        if !body.name.is_empty() && !groups.contains(&body.name) {
            groups.push(body.name.clone());
        }
    }
    if matches!(id, "pcb" | "pcb-selection") && !groups.iter().any(|group| group == "PCB") {
        groups.push("PCB".into());
    }
    groups
}

pub(super) fn refresh_body_groups(
    id: &str,
    body: &BodyPlacement,
    groups: &mut Vec<String>,
    stack: &[StackLayerInput],
) {
    let was_component = groups.get(1).is_some_and(|group| group == "Models");
    if was_component != is_component_body(id, body, stack) {
        *groups = body_groups(id, body, stack);
    }
}

pub(super) fn object_explode_with_ranks(
    ranks: &std::collections::HashMap<String, i32>,
    id: &str,
    groups: &[String],
    body: Option<&BodyPlacement>,
    pcb_explode: Option<f32>,
) -> f32 {
    if is_keycap_id(id) {
        return if ranks.is_empty() { 0.0 } else { 12.0 };
    }
    let layer = if id.starts_with("pcb") || groups.iter().any(|group| group == "Models") {
        if let Some(explode) = pcb_explode {
            return explode;
        }
        "pcb"
    } else {
        id
    };
    body_explode_offset_with_ranks(
        ranks,
        layer,
        body.and_then(|body| body.explosion_group.as_deref()),
    )
}

/// Test-only single-shot body build; production paths precompute ranks once
/// per scene build/patch and use `build_body_object_with_ranks` instead.
#[cfg(test)]
pub(super) fn build_body_object(
    body: BodyInput,
    theme: &str,
    view: &str,
    selected_layer: &str,
    hidden: &[String],
    mechanical_stack: &[StackLayerInput],
) -> Result<Option<SceneObject>, JsValue> {
    build_body_object_with_ranks(
        body,
        theme,
        view,
        selected_layer,
        hidden,
        mechanical_stack,
        &precompute_stack_ranks(mechanical_stack),
    )
}

pub(super) fn build_body_object_with_ranks(
    body: BodyInput,
    theme: &str,
    view: &str,
    selected_layer: &str,
    hidden: &[String],
    mechanical_stack: &[StackLayerInput],
    stack_ranks: &std::collections::HashMap<String, i32>,
) -> Result<Option<SceneObject>, JsValue> {
    let hidden = |id: &str| hidden.iter().any(|entry| entry == id);
    let placement = BodyPlacement {
        name: body.name,
        explosion_group: body.explosion_group,
    };
    let keycap = is_keycap_id(&body.id);
    let is_component = is_component_body(&body.id, &placement, mechanical_stack);
    if hidden(&body.id)
        || (!placement.name.is_empty() && hidden(&placement.name))
        || (keycap && (hidden("Keycaps") || hidden("Models")))
        || (is_component && hidden("Models"))
    {
        return Ok(None);
    }

    let groups = body_groups(&body.id, &placement, mechanical_stack);
    let explode = object_explode_with_ranks(stack_ranks, &body.id, &groups, Some(&placement), None);
    let transform = if view == "exploded" {
        // Preserve the authored view of standalone scene packets.
        let offset = if is_component || (keycap && !mechanical_stack.is_empty()) {
            explode
        } else {
            body_explode_offset_with_ranks(
                stack_ranks,
                &body.id,
                placement.explosion_group.as_deref(),
            )
        };
        Mat4::from_translation(Vec3::new(0.0, 0.0, offset))
    } else {
        Mat4::identity()
    };
    let color = body
        .color
        .as_deref()
        .and_then(hex_color)
        .unwrap_or_else(|| {
            if selected_layer == body.id {
                board_selection_color(theme)
            } else {
                body_base_color(theme, &body.id)
            }
        });
    let roughness = if keycap { 0.46 } else { 0.64 };
    let mut object = mesh_object(&body.id, body.mesh, transform, color, roughness, 0.04)?;
    object.groups = groups;
    object.explode = explode;
    object.body = Some(placement);
    if let Some(lines) = body.lines {
        push_transformed_lines(&mut object.lines, lines, transform)?;
    }
    Ok(Some(object))
}

pub(super) fn push_mesh(
    output: &mut BuiltScene,
    id: &str,
    mesh: MeshInput,
    transform: Mat4,
    color: [f32; 4],
    roughness: f32,
    metallic: f32,
) -> Result<(), JsValue> {
    output.objects.push(mesh_object(
        id, mesh, transform, color, roughness, metallic,
    )?);
    Ok(())
}

fn mesh_object(
    id: &str,
    mesh: MeshInput,
    transform: Mat4,
    color: [f32; 4],
    roughness: f32,
    metallic: f32,
) -> Result<SceneObject, JsValue> {
    if !mesh.positions.len().is_multiple_of(9) {
        return Err(JsValue::from_str(
            "Mesh position buffer must contain complete triangles",
        ));
    }
    if mesh
        .colors
        .as_ref()
        .is_some_and(|colors| colors.len() != mesh.positions.len())
    {
        return Err(JsValue::from_str(
            "Mesh color buffer does not match positions",
        ));
    }
    let mut object = empty_object(id, color, roughness, metallic);
    let positions = mesh
        .positions
        .as_chunks::<3>()
        .0
        .iter()
        .copied()
        .map(Vec3::from);
    let normals = mesh
        .normals
        .as_chunks::<3>()
        .0
        .iter()
        .copied()
        .map(Vec3::from);
    let identity = transform == Mat4::identity();
    let positions: Vec<_> = if identity {
        positions.collect()
    } else {
        positions
            .map(|p| (transform * p.extend(1.0)).truncate())
            .collect()
    };
    let normals = if mesh.normals.len() != mesh.positions.len() {
        positions
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|[a, b, c]| [(*b - *a).cross(*c - *a).normalize(); 3])
            .collect()
    } else if identity {
        normals.collect()
    } else {
        let normal_matrix = transform
            .invert()
            .unwrap_or_else(Mat4::identity)
            .transpose();
        normals
            .map(|n| (normal_matrix * n.extend(0.0)).truncate().normalize())
            .collect()
    };
    // The forwarded hash covers the untransformed buffers; when a transform
    // is baked into the positions above it no longer identifies them.
    object.geometry_hash = identity.then_some(mesh.geometry_hash).flatten();
    *Rc::make_mut(&mut object.mesh) = CpuMesh {
        positions: Positions::F32(positions),
        indices: Indices::None,
        normals: Some(normals),
        colors: mesh
            .colors
            .as_ref()
            .map(|colors| vertex_colors(colors.as_chunks::<3>().0)),
        ..CpuMesh::default()
    };
    Ok(object)
}

pub(super) fn srgba(color: [f32; 4]) -> Srgba {
    let [r, g, b, a] = color.map(|value| (value.clamp(0.0, 1.0) * 255.0) as u8);
    Srgba::new(r, g, b, a)
}

fn vertex_colors(colors: &[[f32; 3]]) -> Vec<Srgba> {
    colors
        .iter()
        .map(|&[r, g, b]| srgba([r, g, b, 1.0]))
        .collect()
}

fn empty_object(id: &str, color: [f32; 4], roughness: f32, metallic: f32) -> SceneObject {
    SceneObject {
        id: id.to_owned(),
        groups: vec![id.to_owned()],
        body: None,
        explode: 0.0,
        base_transform: Mat4::identity(),
        pcb_placed: false,
        lines: Vec::new(),
        mesh: Rc::new(CpuMesh {
            positions: Positions::F32(Vec::new()),
            normals: Some(Vec::new()),
            ..CpuMesh::default()
        }),
        color: srgba(color),
        roughness,
        metallic,
        geometry_hash: None,
        cached_fingerprint: None,
        model: None,
        retain_model: false,
        precomputed_edge_segments: None,
    }
}

pub(super) fn push_data(
    output: &mut BuiltScene,
    id: &str,
    data: MeshData,
    color: [f32; 4],
    roughness: f32,
    metallic: f32,
) {
    output
        .objects
        .push(data_object(id, data, color, roughness, metallic));
}

fn data_object(
    id: &str,
    data: MeshData,
    color: [f32; 4],
    roughness: f32,
    metallic: f32,
) -> SceneObject {
    let mut object = empty_object(id, color, roughness, metallic);
    let mesh = Rc::make_mut(&mut object.mesh);
    *mesh = CpuMesh {
        positions: Positions::F32(data.positions.into_iter().map(Vec3::from).collect()),
        normals: Some(data.normals.into_iter().map(Vec3::from).collect()),
        colors: data.colors.as_deref().map(vertex_colors),
        indices: Indices::U32(data.indices),
        ..CpuMesh::default()
    };
    omit_sequential_indices(mesh);
    object
}

fn omit_sequential_indices(mesh: &mut CpuMesh) {
    if let Indices::U32(indices) = &mesh.indices
        && indices.len() == mesh_positions(mesh).len()
        && indices
            .iter()
            .enumerate()
            .all(|(index, &value)| value as usize == index)
    {
        mesh.indices = Indices::None;
    }
}

fn append_print_mesh(
    target: &mut CpuMesh,
    positions: impl IntoIterator<Item = Vec3>,
    normals: impl IntoIterator<Item = Vec3>,
    indices: impl IntoIterator<Item = u32>,
) {
    let Positions::F32(target_positions) = &mut target.positions else {
        unreachable!("scene mesh positions are F32");
    };
    let offset = target_positions.len() as u32;
    if matches!(target.indices, Indices::None) {
        target.indices = Indices::U32((0..offset).collect());
    }
    let Indices::U32(target_indices) = &mut target.indices else {
        unreachable!("scene mesh indices are U32");
    };
    target_positions.extend(positions);
    target.normals.get_or_insert_default().extend(normals);
    target_indices.extend(indices.into_iter().map(|index| offset + index));
}

fn batch_surfaces(objects: &mut Vec<SceneObject>) {
    let mut result: Vec<SceneObject> = Vec::with_capacity(objects.len());
    for item in objects.drain(..) {
        if is_print_layer(&item.groups)
            && let Some(target) = result.iter_mut().find(|o| {
                o.groups == item.groups
                    && o.base_transform == item.base_transform
                    && o.pcb_placed == item.pcb_placed
                    && o.color == item.color
                    && o.mesh.colors.is_none()
                    && item.mesh.colors.is_none()
            })
        {
            let positions = mesh_positions(&item.mesh);
            let normals = item.mesh.normals.as_deref().unwrap_or_default();
            let mesh = Rc::make_mut(&mut target.mesh);
            let (indices, implicit): (&[u32], u32) = match &item.mesh.indices {
                Indices::None => (&[], positions.len() as u32),
                Indices::U32(indices) => (indices, 0),
                _ => unreachable!("scene mesh indices are U32"),
            };
            append_print_mesh(
                mesh,
                positions.iter().copied(),
                normals.iter().copied(),
                indices.iter().copied().chain(0..implicit),
            );
            target.cached_fingerprint = None;
            target.geometry_hash = None;
        } else {
            result.push(item);
        }
    }
    *objects = result;
}

pub(super) fn push_transformed_lines(
    target: &mut Vec<Vec3>,
    lines: Vec<f32>,
    transform: Mat4,
) -> Result<(), JsValue> {
    if !lines.len().is_multiple_of(6) || lines.iter().any(|value| !value.is_finite()) {
        return Err(JsValue::from_str(
            "Source line buffer must contain finite 3D endpoint pairs",
        ));
    }
    let points = lines.as_chunks::<3>().0.iter().copied().map(Vec3::from);
    if transform == Mat4::identity() {
        target.extend(points);
    } else {
        target.extend(points.map(|point| (transform * point.extend(1.0)).truncate()));
    }
    Ok(())
}

/// Default body color shared by the body-patch and case-body render paths.
pub(super) fn body_base_color(theme: &str, id: &str) -> [f32; 4] {
    if id.to_ascii_lowercase().contains("foam") || id.to_ascii_lowercase().contains("gasket") {
        [0.20, 0.18, 0.24, 1.0]
    } else if id.to_ascii_lowercase().contains("plate") {
        [0.34, 0.57, 0.44, 1.0]
    } else if theme == "dark" {
        [0.62, 0.66, 0.72, 1.0]
    } else {
        [0.68, 0.71, 0.75, 1.0]
    }
}

fn translate_mesh(mesh: &mut MeshData, transform: Mat4) {
    if transform == Mat4::identity() {
        return;
    }
    // Pure translations (the common PCB/explode placement) move positions only.
    if is_pure_translation(transform) {
        let cols: [[f32; 4]; 4] = transform.into();
        let offset = [cols[3][0], cols[3][1], cols[3][2]];
        for point in &mut mesh.positions {
            point[0] += offset[0];
            point[1] += offset[1];
            point[2] += offset[2];
        }
        return;
    }
    for point in &mut mesh.positions {
        let output = transform * Vec4::new(point[0], point[1], point[2], 1.0);
        *point = [output.x, output.y, output.z];
    }
}

/// Upper 3x3 is identity: no rotation, scale or shear.
pub(super) fn is_pure_translation(transform: Mat4) -> bool {
    let cols: [[f32; 4]; 4] = transform.into();
    cols[0][0] == 1.0
        && cols[0][1] == 0.0
        && cols[0][2] == 0.0
        && cols[1][0] == 0.0
        && cols[1][1] == 1.0
        && cols[1][2] == 0.0
        && cols[2][0] == 0.0
        && cols[2][1] == 0.0
        && cols[2][2] == 1.0
}

fn box_data(size: [f32; 3]) -> MeshData {
    let vertices = box_corners(size);
    let faces = [
        [0, 1, 2, 3],
        [4, 7, 6, 5],
        [0, 4, 5, 1],
        [1, 5, 6, 2],
        [2, 6, 7, 3],
        [4, 0, 3, 7],
    ];
    let mut data = MeshData::default();
    for face in faces {
        for triangle in [[face[0], face[1], face[2]], [face[0], face[2], face[3]]] {
            let start = data.positions.len() as u32;
            for index in triangle {
                data.positions.push(vertices[index]);
            }
            let a = Vec3::new(
                data.positions[start as usize][0],
                data.positions[start as usize][1],
                data.positions[start as usize][2],
            );
            let b = Vec3::new(
                data.positions[start as usize + 1][0],
                data.positions[start as usize + 1][1],
                data.positions[start as usize + 1][2],
            );
            let c = Vec3::new(
                data.positions[start as usize + 2][0],
                data.positions[start as usize + 2][1],
                data.positions[start as usize + 2][2],
            );
            let n = (b - a).cross(c - a).normalize();
            data.normals.extend_from_slice(&[[n.x, n.y, n.z]; 3]);
            data.indices
                .extend_from_slice(&[start, start + 1, start + 2]);
        }
    }
    data
}
