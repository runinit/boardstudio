use super::text::text_mesh;
use super::*;
use lyon_tessellation::{FillTessellator, StrokeTessellator};
use std::cell::RefCell;

const BOARD_MESH_CACHE_LIMIT: usize = 8;

#[derive(Clone)]
struct CachedPrintLayer {
    kind: &'static str,
    groups: Vec<String>,
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    indices: Vec<u32>,
    color: Srgba,
    roughness: f32,
    metallic: f32,
}

#[derive(Clone)]
struct CachedBoardMeshes {
    board_body: MeshData,
    print_layers: Vec<CachedPrintLayer>,
    selection_strokes: Vec<MeshData>,
}

thread_local! {
    static BOARD_MESH_CACHE: RefCell<Vec<(u64, CachedBoardMeshes)>> = const { RefCell::new(Vec::new()) };
}

fn board_local_fingerprint(board: &BoardInput, board_style: &str, theme: &str) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    board.thickness.to_bits().hash(&mut hash);
    board_style.hash(&mut hash);
    theme.hash(&mut hash);
    board.contours.len().hash(&mut hash);
    for contour in &board.contours {
        contour.hole.hash(&mut hash);
        contour.points.len().hash(&mut hash);
        for p in &contour.points {
            [p.x.to_bits(), p.y.to_bits()].hash(&mut hash);
        }
    }
    board.holes.len().hash(&mut hash);
    for hole in &board.holes {
        hole.len().hash(&mut hash);
        for p in hole {
            [p.x.to_bits(), p.y.to_bits()].hash(&mut hash);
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
            [p.x.to_bits(), p.y.to_bits()].hash(&mut hash);
        }
    }
    hash.finish()
}

fn cached_board_meshes_get(key: u64) -> Option<CachedBoardMeshes> {
    BOARD_MESH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let pos = cache.iter().position(|(k, _)| *k == key)?;
        let entry = cache.remove(pos);
        let value = entry.1.clone();
        cache.push(entry);
        Some(value)
    })
}

fn cached_board_meshes_insert(key: u64, value: CachedBoardMeshes) {
    BOARD_MESH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(pos) = cache.iter().position(|(k, _)| *k == key) {
            cache.remove(pos);
        } else if cache.len() >= BOARD_MESH_CACHE_LIMIT {
            cache.remove(0);
        }
        cache.push((key, value));
    });
}

fn build_board_local_meshes(
    board: &BoardInput,
    contours: &[(Vec<[f32; 2]>, bool)],
    contour_refs: &[BoardContour<'_>],
    holes: &[Vec<[f32; 2]>],
    board_area: f32,
    board_style: &str,
    theme: &str,
) -> Result<CachedBoardMeshes, JsValue> {
    let board_body = board_body_mesh(
        contour_refs,
        board.thickness,
        Mat4::identity(),
        board_style,
        theme,
    )?;
    let mut print_objects: Vec<(Option<&'static str>, SceneObject)> = Vec::new();
    if board_style != "layout" && !board.surfaces.is_empty() {
        let clipper = SurfaceClipper::new(contour_refs, holes);
        let mut fill_tessellator = FillTessellator::new();
        let mut stroke_tessellator = StrokeTessellator::new();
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
            let points = surface
                .points
                .iter()
                .map(|point| [point.x, point.y])
                .collect::<Vec<_>>();
            // Large filled copper polygons are normally covered by solder mask.
            // Keep them under the green board color so they do not paint a whole
            // copper zone gold over traces, pads, and silkscreen.
            let covered_copper =
                kind == "Copper" && surface.filled && polygon_area(&points) >= board_area * 0.08;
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
            let mut geometry = if !surface.text.is_empty() {
                text_mesh(
                    &surface.text,
                    surface
                        .points
                        .first()
                        .map_or([0.0, 0.0], |point| [point.x, point.y]),
                    surface.text_size.max(0.1),
                    surface.rotation,
                    back,
                    z,
                )
            } else if surface.filled {
                surface_mesh_with(&mut fill_tessellator, &points, z, normal)
            } else {
                stroke_mesh_with(&mut stroke_tessellator, &points, surface.width, z, normal)
            }
            .map_err(|error| JsValue::from_str(&error))?;
            let color = if covered_copper {
                [0.14, 0.40, 0.25, 1.0]
            } else {
                match kind {
                    "Silkscreen" => [0.93, 0.92, 0.85, 1.0],
                    "Mask" | "Copper" => [0.76, 0.58, 0.22, 1.0],
                    _ => [0.10, 0.30, 0.21, 1.0],
                }
            };
            clipper
                .clip_with_tessellator(&mut geometry, &mut fill_tessellator)
                .map_err(|error| JsValue::from_str(&error))?;
            let mut object = empty_object(
                "pcb",
                color,
                if kind == "Copper" || kind == "Mask" {
                    0.35
                } else {
                    0.8
                },
                if kind == "Copper" || kind == "Mask" {
                    0.65
                } else {
                    0.0
                },
            );
            object.positions = geometry.positions.into_iter().map(Vec3::from).collect();
            object.normals = geometry.normals.into_iter().map(Vec3::from).collect();
            object.colors = geometry.colors.as_deref().map(vertex_colors);
            object.indices = geometry.indices;
            object.groups = vec!["PCB".into(), kind.into(), surface.layer.clone()];
            print_objects.push((Some(kind), object));
        }
    }
    let mut batched: Vec<CachedPrintLayer> = Vec::new();
    for (kind, item) in print_objects {
        let Some(kind) = kind else { continue };
        if let Some(target) = batched
            .iter_mut()
            .find(|o| o.groups == item.groups && o.color == item.color)
        {
            let offset = target.positions.len() as u32;
            target.positions.extend(item.positions);
            target.normals.extend(item.normals);
            target
                .indices
                .extend(item.indices.iter().map(|i| i + offset));
            continue;
        }
        batched.push(CachedPrintLayer {
            kind,
            groups: item.groups,
            positions: item.positions,
            normals: item.normals,
            indices: item.indices,
            color: item.color,
            roughness: item.roughness,
            metallic: item.metallic,
        });
    }
    let selection_strokes = board_selection_meshes(contours, board.thickness, Mat4::identity())?;
    Ok(CachedBoardMeshes {
        board_body,
        print_layers: batched,
        selection_strokes,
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
    pub(super) holes: Vec<Vec<[f32; 2]>>,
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
    contours: &[(Vec<[f32; 2]>, bool)],
    thickness: f32,
    pcb_transform: Mat4,
) -> Result<Vec<MeshData>, JsValue> {
    let mut meshes = Vec::new();
    for (points, _) in contours.iter().filter(|(_, hole)| !hole) {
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
    if input.kind == "case" {
        if let Some(mesh) = input.case_mesh {
            push_mesh(
                &mut output,
                "case",
                mesh,
                Mat4::identity(),
                [0.72, 0.70, 0.65, 1.0],
                0.74,
                0.04,
            )?;
        }
        for (index, component) in input.component_previews.into_iter().enumerate() {
            let back = component.side == "back";
            let pose = Mat4::from_translation(Vec3::new(
                component.pose.at.x,
                component.pose.at.y,
                if back { 0.0 } else { input.board_thickness },
            )) * Mat4::from_angle_z(three_d::Rad(component.pose.rotation.to_radians()));
            let model = component_model_transform(
                [
                    component.model.offset.x,
                    component.model.offset.y,
                    component.model.offset.z,
                ],
                [
                    component.model.rotation.x,
                    component.model.rotation.y,
                    component.model.rotation.z,
                ],
                [
                    component.model.scale.x,
                    component.model.scale.y,
                    component.model.scale.z,
                ],
                back,
            );
            push_mesh(
                &mut output,
                if component.reference.is_empty() {
                    &component.id
                } else {
                    &component.reference
                },
                component.mesh,
                pose * model,
                if index % 2 == 0 {
                    [0.62, 0.67, 0.74, 1.0]
                } else {
                    [0.73, 0.72, 0.68, 1.0]
                },
                0.62,
                0.08,
            )?;
        }
    } else if input.kind == "bodyPatch" {
        for body in input.bodies {
            let color = body
                .color
                .as_deref()
                .and_then(hex_color)
                .unwrap_or(body_base_color(&input.theme, &body.id));
            push_mesh(
                &mut output,
                &body.id,
                body.mesh,
                Mat4::identity(),
                color,
                0.68,
                0.03,
            )?;
            if let Some(lines) = body.lines {
                let object = output
                    .objects
                    .last_mut()
                    .ok_or("Scene mesh was not built")?;
                push_transformed_lines(&mut object.lines, lines, Mat4::identity())?;
            }
        }
    } else if let Some(board) = input.board {
        let hidden = |id: &str| input.hidden.iter().any(|entry| entry == id);
        let contours = board
            .contours
            .iter()
            .map(|contour| {
                (
                    contour
                        .points
                        .iter()
                        .map(|point| [point.x, point.y])
                        .collect::<Vec<_>>(),
                    contour.hole,
                )
            })
            .collect::<Vec<_>>();
        let holes = board
            .holes
            .iter()
            .map(|hole| {
                hole.iter()
                    .map(|point| [point.x, point.y])
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let mut contour_refs = contours
            .iter()
            .map(|(points, hole)| BoardContour {
                points,
                hole: *hole,
            })
            .collect::<Vec<_>>();
        contour_refs.extend(
            holes
                .iter()
                .map(|points| BoardContour { points, hole: true }),
        );
        let board_area = contours
            .iter()
            .map(|(points, hole)| polygon_area(points) * if *hole { -1.0 } else { 1.0 })
            .sum::<f32>()
            - holes.iter().map(|hole| polygon_area(hole)).sum::<f32>();
        let board_area = board_area.max(1.0);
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
            let cache_key = board_local_fingerprint(&board, &input.board_style, &input.theme);
            let cached = if let Some(hit) = cached_board_meshes_get(cache_key) {
                hit
            } else {
                let built = build_board_local_meshes(
                    &board,
                    &contours,
                    &contour_refs,
                    &holes,
                    board_area,
                    &input.board_style,
                    &input.theme,
                )?;
                cached_board_meshes_insert(cache_key, built.clone());
                built
            };
            push_data(
                &mut output,
                "pcb",
                cached.board_body,
                BOARD_BODY_COLOR,
                0.78,
                0.0,
            );
            if let Some(obj) = output.objects.last_mut() {
                obj.base_transform = pcb_transform;
            }
            output.board_base = Some(BoardBaseContext {
                pcb_transform,
                pcb_z_shift,
                thickness: board.thickness,
                holes: holes.clone(),
                explode: explode_offset(stack_index_with_ranks(&stack_ranks, "pcb")),
                board_style: input.board_style.clone(),
            });
            for layer in cached.print_layers {
                if hidden(layer.kind) {
                    continue;
                }
                let mut object =
                    empty_object("pcb", [1.0, 1.0, 1.0, 1.0], layer.roughness, layer.metallic);
                object.color = layer.color;
                object.groups = layer.groups;
                object.positions = layer.positions;
                object.normals = layer.normals;
                object.indices = layer.indices;
                object.base_transform = pcb_transform;
                output.objects.push(object);
            }
            let selection_color = board_selection_color(&input.theme);
            for outline in cached.selection_strokes {
                push_data(
                    &mut output,
                    "pcb-selection",
                    outline,
                    selection_color,
                    0.45,
                    0.15,
                );
                if let Some(obj) = output.objects.last_mut() {
                    obj.base_transform = pcb_transform;
                }
            }
        }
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
                let row_transform = pcb_transform * model_transform;
                let mut object = if loaded.retain {
                    empty_object(&model.reference, color, 0.55, 0.12)
                } else {
                    mesh_object(
                        &model.reference,
                        loaded.mesh,
                        row_transform,
                        color,
                        0.55,
                        0.12,
                    )?
                };
                if !loaded.retain
                    && let Some(lines) = loaded.lines
                {
                    push_transformed_lines(&mut object.lines, lines, row_transform)?;
                }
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
                    let cols: [[f32; 4]; 4] = row_transform.into();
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
            let transform = pcb_transform * Mat4::from_translation(Vec3::new(0.0, 0.0, body.z));
            transform_mesh(&mut mesh, transform);
            let color = if input.selected_layer == body.id {
                board_selection_color(&input.theme)
            } else {
                [0.28, 0.49, 0.40, 1.0]
            };
            push_data(&mut output, &body.id, mesh, color, 0.72, 0.0);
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
                .map_or(battery.size.z / 2.0, |layer| {
                    layer.z + layer.thickness / 2.0
                })
                + offset;
            let mut box_geometry = box_data([battery.size.x, battery.size.y, battery.size.z]);
            translate_mesh(
                &mut box_geometry,
                Mat4::from_translation(Vec3::new(battery.at.x, battery.at.y, center_z)),
            );
            push_data(
                &mut output,
                "battery",
                box_geometry,
                [0.76, 0.43, 0.24, 1.0],
                0.7,
                0.02,
            );
            let cable = stroke_mesh(
                &[
                    [battery.at.x, battery.at.y],
                    [battery.cable_exit.x, battery.cable_exit.y],
                ],
                0.45,
                center_z,
                [0.0, 0.0, 1.0],
            )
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
    let contours = body
        .contours
        .iter()
        .map(|contour| {
            (
                contour
                    .points
                    .iter()
                    .map(|point| [point.x, point.y])
                    .collect::<Vec<_>>(),
                contour.hole,
            )
        })
        .collect::<Vec<_>>();
    let contour_refs = contours
        .iter()
        .map(|(points, hole)| BoardContour {
            points,
            hole: *hole,
        })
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
    object.positions = if identity {
        positions.collect()
    } else {
        positions
            .map(|p| (transform * p.extend(1.0)).truncate())
            .collect()
    };
    object.normals = if mesh.normals.len() != mesh.positions.len() {
        object
            .positions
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
    object.indices = (0..object.positions.len() as u32).collect();
    // The forwarded hash covers the untransformed buffers; when a transform
    // is baked into the positions above it no longer identifies them.
    object.geometry_hash = identity.then_some(mesh.geometry_hash).flatten();
    object.colors = mesh
        .colors
        .as_ref()
        .map(|colors| vertex_colors(colors.as_chunks::<3>().0));
    Ok(object)
}

fn srgba(color: [f32; 4]) -> Srgba {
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
        lines: Vec::new(),
        positions: Vec::new(),
        normals: Vec::new(),
        colors: None,
        indices: Vec::new(),
        color: srgba(color),
        roughness,
        metallic,
        geometry_hash: None,
        model: None,
        retain_model: false,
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
    let mut object = empty_object(id, color, roughness, metallic);
    object.positions = data.positions.into_iter().map(Vec3::from).collect();
    object.normals = data.normals.into_iter().map(Vec3::from).collect();
    object.colors = data.colors.as_deref().map(vertex_colors);
    object.indices = data.indices;
    output.objects.push(object);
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
fn is_pure_translation(transform: Mat4) -> bool {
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

fn transform_mesh(mesh: &mut MeshData, transform: Mat4) {
    if transform == Mat4::identity() {
        return;
    }
    if is_pure_translation(transform) {
        translate_mesh(mesh, transform);
        return;
    }
    translate_mesh(mesh, transform);
    let normal_matrix = transform
        .invert()
        .unwrap_or_else(Mat4::identity)
        .transpose();
    for normal in &mut mesh.normals {
        let transformed = normal_matrix * Vec4::new(normal[0], normal[1], normal[2], 0.0);
        let transformed = transformed.truncate().normalize();
        *normal = [transformed.x, transformed.y, transformed.z];
    }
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
