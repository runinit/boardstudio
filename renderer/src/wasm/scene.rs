use super::*;
use boardstudio_board_mesh::{
    BoardContourInput, BoardGeometryInput, BoardLocalGeometry, BoardMeshHeader, BoardMeshSections,
    BoardPerfHooks, BoardSurfaceInput, board_body_palette, board_input_fingerprint,
    board_mesh_header_bounds, board_selection_stroke, srgba_bytes,
};
use std::cell::RefCell;

#[derive(Clone)]
pub(super) struct RawBoardMesh {
    pub(super) positions: Vec<[f32; 3]>,
    pub(super) normals: Vec<[f32; 3]>,
    pub(super) flat_normal: Option<[f32; 3]>,
    pub(super) colors: Option<Vec<[u8; 4]>>,
    pub(super) indices: Option<Vec<u32>>,
    pub(super) aabb: Option<[[f32; 3]; 2]>,
}

const BOARD_MESH_CACHE_LIMIT: usize = 8;

struct CachedBoardMeshes {
    board_body: SceneObject,
    print_layers: Vec<SceneObject>,
    selection_strokes: Vec<SceneObject>,
    holes: Rc<[Vec<[f32; 2]>]>,
}

#[derive(PartialEq)]
enum BoardCacheKey<'a> {
    Input(u64),
    Prebuilt(std::borrow::Cow<'a, str>),
}

thread_local! {
    static BOARD_MESH_CACHE: RefCell<Vec<(BoardCacheKey<'static>, Rc<CachedBoardMeshes>)>> =
        const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(super) fn board_mesh_cache_len() -> usize {
    BOARD_MESH_CACHE.with(|cache| cache.borrow().len())
}

#[cfg(test)]
pub(super) fn board_local_fingerprint(board: &BoardInput, board_style: &str, theme: &str) -> u64 {
    with_board_geometry_input(board, |input| {
        board_input_fingerprint(input, board_style, theme)
    })
}

fn cached_board_meshes(
    board: &BoardInput,
    board_style: &str,
    theme: &str,
) -> Result<Rc<CachedBoardMeshes>, JsValue> {
    if board_style == "pcb"
        && let Some(prebuilt) = &board.prebuilt
    {
        let decoded = cache_board_meshes(
            BoardCacheKey::Prebuilt(std::borrow::Cow::Borrowed(&prebuilt.key)),
            || decode_prebuilt_board(prebuilt).map_err(|error| JsValue::from_str(&error)),
        );
        if decoded.is_ok() {
            return decoded;
        }
        // Contours arrive with every prebuilt packet, so an undecodable or
        // stale packet still draws the board from them instead of a blank canvas.
        perf_measure("bs:board_prebuilt_fallback", perf_now());
    }
    with_board_geometry_input(board, |input| {
        let key = board_input_fingerprint(input, board_style, theme);
        cache_board_meshes(BoardCacheKey::Input(key), || {
            let _span = PerfSpan::new("bs:build_board_meshes");
            let geometry = boardstudio_board_mesh::build_board_local_geometry_with_hooks(
                input,
                board_style,
                theme,
                &WasmBoardPerfHooks,
            )
            .map_err(|error| JsValue::from_str(&error))?;
            Ok(cached_board_meshes_from_geometry(geometry, key))
        })
    })
}

fn cache_board_meshes(
    key: BoardCacheKey<'_>,
    build: impl FnOnce() -> Result<CachedBoardMeshes, JsValue>,
) -> Result<Rc<CachedBoardMeshes>, JsValue> {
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
    let built = Rc::new(build()?);
    let key = match key {
        BoardCacheKey::Input(key) => BoardCacheKey::Input(key),
        BoardCacheKey::Prebuilt(key) => BoardCacheKey::Prebuilt(key.into_owned().into()),
    };
    BOARD_MESH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= BOARD_MESH_CACHE_LIMIT {
            cache.remove(0);
        }
        cache.push((key, built.clone()));
    });
    Ok(built)
}

struct BrowserBoardSections<'a> {
    buffer: &'a js_sys::ArrayBuffer,
    payload: usize,
}

impl BoardMeshSections for BrowserBoardSections<'_> {
    fn payload_len(&self) -> usize {
        self.buffer.byte_length() as usize - self.payload
    }

    fn f32<const N: usize>(&self, offset: usize, count: usize) -> Vec<[f32; N]> {
        let mut values = vec![[0.0; N]; count];
        Float32Array::new_with_byte_offset_and_length(
            self.buffer,
            (self.payload + offset) as u32,
            (count * N) as u32,
        )
        .copy_to(values.as_flattened_mut());
        values
    }

    fn u32(&self, offset: usize, count: usize) -> Vec<u32> {
        let mut values = vec![0; count];
        js_sys::Uint32Array::new_with_byte_offset_and_length(
            self.buffer,
            (self.payload + offset) as u32,
            count as u32,
        )
        .copy_to(&mut values);
        values
    }

    fn colors(&self, offset: usize, count: usize) -> Vec<[u8; 4]> {
        let mut values = vec![[0; 4]; count];
        js_sys::Uint8Array::new_with_byte_offset_and_length(
            self.buffer,
            (self.payload + offset) as u32,
            (count * 4) as u32,
        )
        .copy_to(values.as_flattened_mut());
        values
    }
}

fn decode_prebuilt_board(prebuilt: &PrebuiltBoardInput) -> Result<CachedBoardMeshes, String> {
    let bytes = js_sys::Uint8Array::new(prebuilt.buffer.as_ref());
    if bytes.length() < 4 {
        return Err("Missing board mesh header length".into());
    }
    let mut prefix = [0; 4];
    bytes.subarray(0, 4).copy_to(&mut prefix);
    let (end, payload) = board_mesh_header_bounds(prefix, bytes.length() as usize)?;
    let header: BoardMeshHeader = serde_json::from_slice(&bytes.subarray(4, end as u32).to_vec())
        .map_err(|error| error.to_string())?;
    if header.key.key != prebuilt.key {
        return Err("Stale prebuilt board mesh".into());
    }
    let (key, geometry) = header.decode(&BrowserBoardSections {
        buffer: &prebuilt.buffer,
        payload,
    })?;
    Ok(cached_board_meshes_from_geometry(geometry, key.fingerprint))
}

struct WasmBoardPerfHooks;

impl BoardPerfHooks for WasmBoardPerfHooks {
    #[inline]
    fn now(&self) -> f64 {
        perf_now()
    }

    #[inline]
    fn measure(&self, name: &'static str, start: f64) {
        perf_measure(name, start);
    }

    #[inline]
    fn measure_range(&self, name: &'static str, start: f64, end: f64) {
        perf_measure_range(name, start, end);
    }
}

fn srgba_from_bytes([r, g, b, a]: [u8; 4]) -> Srgba {
    Srgba::new(r, g, b, a)
}

fn raw_scene_object(
    id: &str,
    raw: RawBoardMesh,
    color: Srgba,
    roughness: f32,
    metallic: f32,
) -> SceneObject {
    let mut object = empty_object(id, [1.0; 4], roughness, metallic);
    object.color = color;
    object.raw_mesh = Some(Rc::new(raw));
    object
}

fn cached_board_meshes_from_geometry(
    geometry: BoardLocalGeometry,
    board_key: u64,
) -> CachedBoardMeshes {
    let shadow_caps = BoardShadowCaps::from_raw_parts(
        &geometry.body.positions,
        geometry.body.indices.as_deref(),
        geometry.body.cap_index_count,
    );
    let mut board_body = raw_scene_object(
        "pcb",
        RawBoardMesh {
            positions: geometry.body.positions,
            normals: geometry.body.normals,
            flat_normal: None,
            colors: Some(geometry.body.colors),
            indices: geometry.body.indices,
            aabb: geometry.body.aabb,
        },
        srgba(BOARD_BODY_COLOR),
        0.78,
        0.0,
    );
    board_body.groups.push("PCB".into());
    board_body.shadow_caps = shadow_caps;
    board_body.precomputed_edges = Some(BoardEdges::from_split(
        geometry.feature_edge_starts,
        geometry.feature_edge_ends,
    ));

    let mut selection_strokes = geometry
        .selection_strokes
        .into_iter()
        .map(|stroke| {
            // Theme selection colour is applied per-scene in `build_scene`
            // so `"pcb"` board meshes remain theme-independent in cache.
            let mut object = raw_scene_object(
                "pcb-selection",
                RawBoardMesh {
                    positions: stroke.positions,
                    normals: stroke.normals,
                    flat_normal: None,
                    colors: None,
                    indices: stroke.indices,
                    aabb: stroke.aabb,
                },
                srgba(BOARD_BODY_COLOR),
                0.45,
                0.15,
            );
            object.groups.push("PCB".into());
            object
        })
        .collect::<Vec<_>>();

    let mut print_layers = geometry
        .print_layers
        .into_iter()
        .map(|layer| {
            let mut object = raw_scene_object(
                "pcb",
                RawBoardMesh {
                    positions: layer.positions,
                    normals: layer.normals,
                    flat_normal: layer.flat_normal,
                    colors: None,
                    indices: layer.indices,
                    aabb: layer.aabb,
                },
                srgba_from_bytes(layer.color),
                layer.roughness,
                layer.metallic,
            );
            object.groups = vec!["PCB".into(), layer.kind, layer.layer];
            object
        })
        .collect::<Vec<_>>();

    // Derive geometry and attribute hashes from the already-computed `board_key`
    // so `mesh_fingerprint` skips SipHashing tens of thousands of normals/colors.
    {
        let _finalize_span = PerfSpan::new("bs:board_finalize");
        for (slot, object) in std::iter::once(&mut board_body)
            .chain(&mut selection_strokes)
            .chain(&mut print_layers)
            .enumerate()
        {
            let geom_hash = board_key
                .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                .wrapping_add(slot as u64);
            let attr_hash = geom_hash ^ 0x517c_c1b7_2722_0a95;
            let c = object.color;
            object.geometry_hash = Some(geom_hash);
            object.cached_fingerprint = Some(MeshFingerprint {
                geometry: geom_hash,
                attributes: attr_hash,
                material: [
                    u32::from_le_bytes([c.r, c.g, c.b, c.a]),
                    object.roughness.to_bits(),
                    object.metallic.to_bits(),
                ],
            });
        }
    }

    CachedBoardMeshes {
        board_body,
        print_layers,
        selection_strokes,
        holes: geometry.holes.into(),
    }
}

fn with_board_geometry_input<T>(
    board: &BoardInput,
    use_input: impl FnOnce(&BoardGeometryInput<'_>) -> T,
) -> T {
    let contours = board
        .contours
        .iter()
        .map(|contour| BoardContourInput {
            points: &contour.points,
            hole: contour.hole,
        })
        .collect::<Vec<_>>();
    let surfaces = board
        .surfaces
        .iter()
        .map(|surface| BoardSurfaceInput {
            layer: &surface.layer,
            points: &surface.points,
            width: surface.width,
            filled: surface.filled,
            text: &surface.text,
            rotation: surface.rotation,
            text_size: surface.text_size,
        })
        .collect::<Vec<_>>();
    use_input(&BoardGeometryInput {
        thickness: board.thickness,
        contours: &contours,
        surfaces: &surfaces,
        holes: &board.holes,
    })
}

pub(super) struct BuiltScene {
    pub(super) objects: Vec<SceneObject>,
    pub(super) revision: u64,
    pub(super) keep_camera: bool,
    pub(super) board_base: Option<BoardBaseContext>,
    pub(super) mechanical_stack: Vec<StackLayerInput>,
    pub(super) legend_atlas: Option<LegendAtlasInput>,
    pub(super) legend_decals: Option<LegendDecalsInput>,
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
            legend_atlas: None,
            legend_decals: None,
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

fn is_keycap_id(id: &str) -> bool {
    is_keycap_body_id(id)
}

/// The board body tessellated from `contours` in world space, coloured by
/// [`board_body_palette`], alongside its flat-cap index count.
pub(super) fn board_body_mesh(
    contours: &[BoardContour<'_>],
    thickness: f32,
    pcb_transform: Mat4,
    board_style: &str,
    theme: &str,
) -> Result<(MeshData, u32), JsValue> {
    let (mut mesh, cap_index_count) = board_mesh_with_cap_indices(contours, thickness)
        .map_err(|error| JsValue::from_str(&error))?;
    let (face_color, edge_color) = board_body_palette(board_style, theme);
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
    Ok((mesh, cap_index_count))
}

/// The workbench blue selection stroke around each outer board contour, in world space.
pub(super) fn board_selection_meshes(
    contours: &[ContourInput],
    thickness: f32,
    pcb_transform: Mat4,
) -> Result<Vec<MeshData>, JsValue> {
    let mut meshes = Vec::new();
    for contour in contours.iter().filter(|contour| !contour.hole) {
        let Some(mut outline) = board_selection_stroke(&contour.points, thickness)
            .map_err(|error| JsValue::from_str(&error))?
        else {
            continue;
        };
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

fn build_scene_templates(
    inputs: Vec<MeshTemplateInput>,
) -> Result<std::collections::HashMap<u32, Rc<SceneMeshTemplate>>, JsValue> {
    let mut map = std::collections::HashMap::with_capacity(inputs.len());
    for tpl in inputs {
        if !tpl.positions.len().is_multiple_of(9) {
            return Err(JsValue::from_str(
                "Mesh template position buffer must contain complete triangles",
            ));
        }
        if tpl
            .colors
            .as_ref()
            .is_some_and(|colors| colors.len() != tpl.positions.len())
        {
            return Err(JsValue::from_str(
                "Mesh template color buffer does not match positions",
            ));
        }
        let positions: Vec<Vec3> = tpl
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .map(Vec3::from)
            .collect();
        let has_explicit_normals = tpl.normals.len() == tpl.positions.len();
        let normals: Vec<Vec3> = if has_explicit_normals {
            tpl.normals
                .as_chunks::<3>()
                .0
                .iter()
                .copied()
                .map(Vec3::from)
                .collect()
        } else {
            positions
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|[a, b, c]| [(*b - *a).cross(*c - *a).normalize(); 3])
                .collect()
        };
        let colors = tpl
            .colors
            .as_ref()
            .map(|colors| vertex_colors(colors.as_chunks::<3>().0));
        let mut lines = Vec::new();
        if let Some(raw_lines) = tpl.lines {
            push_transformed_lines(&mut lines, raw_lines, Mat4::identity())?;
        }
        let finite_vertices = positions
            .iter()
            .chain(&lines)
            .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
        let geometry_hash = tpl.geometry_hash.unwrap_or_else(|| {
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            hash_vectors(&mut hash, &positions);
            hash.finish()
        });
        let mut attr_hash = std::collections::hash_map::DefaultHasher::new();
        has_explicit_normals.hash(&mut attr_hash);
        hash_vectors(&mut attr_hash, &normals);
        hash_vectors(&mut attr_hash, &lines);
        colors.is_some().hash(&mut attr_hash);
        if let Some(colors) = &colors {
            for c in colors {
                attr_hash.write(&[c.r, c.g, c.b, c.a]);
            }
        }
        let built = Rc::new(SceneMeshTemplate {
            geometry_hash,
            attributes_hash: attr_hash.finish(),
            positions,
            normals,
            colors,
            lines,
            has_explicit_normals,
            finite_vertices,
            local_edges: std::cell::OnceCell::new(),
            gpu_cache: TemplateGpuCache::default(),
        });
        if map.insert(tpl.id, built).is_some() {
            return Err(JsValue::from_str("Duplicate mesh template id"));
        }
    }
    Ok(map)
}

fn split_packed_strings<'a>(
    raw: &'a str,
    count: usize,
    field: &str,
) -> Result<Vec<&'a str>, JsValue> {
    if count == 0 {
        if raw.is_empty() {
            return Ok(Vec::new());
        }
        return Err(JsValue::from_str(&format!(
            "Expected 0 segments in {field}, got non-empty string"
        )));
    }
    let parts: Vec<&str> = raw.split('\0').collect();
    if parts.len() != count {
        return Err(JsValue::from_str(&format!(
            "Expected {count} segments in {field}, got {}",
            parts.len()
        )));
    }
    Ok(parts)
}

fn unpack_board_models(packed: PackedBoardModelsInput) -> Result<Vec<PcbModelInput>, JsValue> {
    let count = packed.count as usize;
    let ids = split_packed_strings(&packed.ids, count, "packedModels.ids")?;
    let references = split_packed_strings(&packed.references, count, "packedModels.references")?;
    if packed.path_indices.len() != count
        || packed.sides.len() != count
        || Some(packed.transforms.len()) != count.checked_mul(12)
    {
        return Err(JsValue::from_str(
            "packedModels typed array lengths do not match count",
        ));
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let path = packed
            .path_table
            .get(packed.path_indices[i] as usize)
            .ok_or_else(|| JsValue::from_str("packedModels pathIndex out of bounds"))?
            .clone();
        let side = match packed.sides[i] {
            0 => "front",
            1 => "back",
            _ => return Err(JsValue::from_str("packedModels side must be 0 or 1")),
        };
        let t = &packed.transforms[i * 12..(i + 1) * 12];
        out.push(PcbModelInput {
            id: ids[i].to_owned(),
            reference: references[i].to_owned(),
            path,
            pose: PoseInput {
                at: Vec2Input { x: t[0], y: t[1] },
                rotation: t[2],
            },
            side: side.to_owned(),
            offset: Vec3Input {
                x: t[3],
                y: t[4],
                z: t[5],
            },
            rotation: Vec3Input {
                x: t[6],
                y: t[7],
                z: t[8],
            },
            scale: Vec3Input {
                x: t[9],
                y: t[10],
                z: t[11],
            },
        });
    }
    Ok(out)
}

fn interleave_packed_items<T>(
    sparse: Vec<T>,
    packed: Option<PackedTemplateItemsInput>,
    label: &str,
    templates: Option<&std::collections::HashMap<u32, Rc<SceneMeshTemplate>>>,
    make: impl Fn(String, String, Option<String>, Option<String>, u32) -> T,
) -> Result<Vec<T>, JsValue> {
    let Some(packed) = packed else {
        return Ok(sparse);
    };
    let count = packed.count as usize;
    let total_len = sparse
        .len()
        .checked_add(count)
        .ok_or_else(|| JsValue::from_str(&format!("{label} count overflow")))?;
    if packed.slots.len() != count
        || packed.template_ids.len() != count
        || packed.color_indices.len() != count
        || packed.explosion_group_indices.len() != count
    {
        return Err(JsValue::from_str(&format!(
            "{label} typed array lengths do not match count"
        )));
    }
    let ids = split_packed_strings(&packed.ids, count, &format!("{label}.ids"))?;
    let names = split_packed_strings(&packed.names, count, &format!("{label}.names"))?;
    let mut prev_slot: Option<usize> = None;
    for &slot_u32 in &packed.slots {
        let slot = slot_u32 as usize;
        if slot >= total_len {
            return Err(JsValue::from_str(&format!("{label} slot out of bounds")));
        }
        if prev_slot.is_some_and(|prev| slot <= prev) {
            return Err(JsValue::from_str(&format!(
                "{label} slots must be strictly increasing"
            )));
        }
        prev_slot = Some(slot);
    }
    let mut unpacked = Vec::with_capacity(count);
    for i in 0..count {
        let template_id = packed.template_ids[i];
        if !templates.is_some_and(|map| map.contains_key(&template_id)) {
            return Err(JsValue::from_str(&format!(
                "{label} references unknown meshTemplate id {template_id}"
            )));
        }
        let color = match packed.color_indices[i] {
            u32::MAX => None,
            idx => Some(
                packed
                    .color_table
                    .get(idx as usize)
                    .ok_or_else(|| JsValue::from_str(&format!("{label} colorIndex out of bounds")))?
                    .clone(),
            ),
        };
        let explosion_group = match packed.explosion_group_indices[i] {
            u32::MAX => None,
            idx => Some(
                packed
                    .explosion_group_table
                    .get(idx as usize)
                    .ok_or_else(|| {
                        JsValue::from_str(&format!("{label} explosionGroupIndex out of bounds"))
                    })?
                    .clone(),
            ),
        };
        unpacked.push(make(
            ids[i].to_owned(),
            names[i].to_owned(),
            color,
            explosion_group,
            template_id,
        ));
    }
    let mut combined = Vec::with_capacity(total_len);
    let mut sparse_iter = sparse.into_iter();
    let mut unpacked_iter = unpacked.into_iter();
    let mut packed_idx = 0usize;
    for slot in 0..total_len {
        if packed_idx < count && packed.slots[packed_idx] as usize == slot {
            if let Some(item) = unpacked_iter.next() {
                combined.push(item);
            }
            packed_idx += 1;
        } else if let Some(item) = sparse_iter.next() {
            combined.push(item);
        }
    }
    Ok(combined)
}

impl SceneInput {
    fn hides(&self, id: &str) -> bool {
        self.hidden.iter().any(|entry| entry == id)
    }

    fn layer_color(&self, id: &str, base: [f32; 4]) -> [f32; 4] {
        if self.selected_layer == id {
            board_selection_color(&self.theme)
        } else {
            base
        }
    }
}

pub(super) fn build_scene(mut input: SceneInput) -> Result<BuiltScene, JsValue> {
    let mut output = BuiltScene::empty();
    output.revision = input.revision;
    output.keep_camera = input.keep_camera;
    let mesh_templates = std::mem::take(&mut input.mesh_templates);
    let templates = (!mesh_templates.is_empty())
        .then(|| build_scene_templates(mesh_templates))
        .transpose()?;
    let template_mesh = |template_id| MeshInput {
        template_id: Some(template_id),
        ..MeshInput::default()
    };
    let models = interleave_packed_items(
        std::mem::take(&mut input.models),
        input.packed_template_models.take(),
        "packedTemplateModels",
        templates.as_ref(),
        |id, _name, _color, _explosion_group, template_id| LoadedModelInput {
            id,
            mesh: template_mesh(template_id),
            lines: None,
            retain: false,
        },
    )?;
    let bodies = interleave_packed_items(
        std::mem::take(&mut input.bodies),
        input.packed_template_bodies.take(),
        "packedTemplateBodies",
        templates.as_ref(),
        |id, name, color, explosion_group, template_id| BodyInput {
            color,
            id,
            name,
            explosion_group,
            mesh: template_mesh(template_id),
            lines: None,
            edge_starts: None,
            edge_ends: None,
        },
    )?;
    // Stack height ranks are computed once; per-object explode lookups below
    // reuse them instead of re-sorting heights per body.
    let stack_ranks = precompute_stack_ranks(&input.mechanical_stack);
    let pcb_index = stack_index_with_ranks(&stack_ranks, "pcb");
    if let Some(mut board) = input.board.take() {
        if let Some(packed_models) = board.packed_models.take() {
            board.models.extend(unpack_board_models(packed_models)?);
        }
        let pcb_transform = append_pcb_meshes(&mut output, &input, &board, pcb_index)?;
        // Models and module bodies keep board-local vertices under the shared
        // `pcb_transform`, so a `pcbZShift` body patch moves their meshes,
        // edges, lines and pick rays in lockstep with the board.
        append_board_models(
            &mut output.objects,
            &input,
            &board,
            models,
            pcb_transform,
            templates.as_ref(),
        )?;
        for body in std::mem::take(&mut input.module_bodies) {
            if input.hides(&body.id) {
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
            let color = input.layer_color(&body.id, [0.28, 0.49, 0.40, 1.0]);
            push_data(&mut output, &body.id, mesh, color, 0.72, 0.0);
            if let Some(obj) = output.objects.last_mut() {
                obj.base_transform = pcb_transform;
                obj.pcb_placed = true;
            }
        }
        for body in bodies {
            if let Some(object) = build_body_object_with_ranks_and_templates(
                body,
                &input.theme,
                &input.view,
                &input.selected_layer,
                &input.hidden,
                &input.mechanical_stack,
                &stack_ranks,
                templates.as_ref(),
            )? {
                output.objects.push(object);
            }
        }
        if let Some(battery) = &input.battery
            && !input.hides("battery")
        {
            append_battery(&mut output, &input, battery, &stack_ranks)?;
        }
    }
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
    output.legend_atlas = input.legend_atlas;
    output.legend_decals = input.legend_decals;
    Ok(output)
}

fn append_pcb_meshes(
    output: &mut BuiltScene,
    input: &SceneInput,
    board: &BoardInput,
    pcb_index: i32,
) -> Result<Mat4, JsValue> {
    let explode_z = if input.view == "exploded" {
        explode_offset(pcb_index)
    } else {
        0.0
    };
    let has_stack = !input.mechanical_stack.is_empty();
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
            has_stack,
        );
    if input.hides("PCB") {
        return Ok(pcb_transform);
    }
    let cached = cached_board_meshes(board, &input.board_style, &input.theme)?;
    output.board_base = Some(BoardBaseContext {
        pcb_transform,
        pcb_z_shift: if has_stack { -board.thickness } else { 0.0 },
        thickness: board.thickness,
        holes: cached.holes.clone(),
        explode: explode_offset(pcb_index),
        board_style: input.board_style.clone(),
    });
    let selection_color = srgba(board_selection_color(&input.theme));
    let print_layers = cached
        .print_layers
        .iter()
        .filter(|layer| !input.hides(&layer.groups[1]));
    output.objects.extend(
        std::iter::once(&cached.board_body)
            .chain(print_layers)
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
    Ok(pcb_transform)
}

fn append_board_models(
    objects: &mut Vec<SceneObject>,
    input: &SceneInput,
    board: &BoardInput,
    models: Vec<LoadedModelInput>,
    pcb_transform: Mat4,
    templates: Option<&std::collections::HashMap<u32, Rc<SceneMeshTemplate>>>,
) -> Result<(), JsValue> {
    let board_models: std::collections::HashMap<&str, &PcbModelInput> = board
        .models
        .iter()
        .map(|model| (model.id.as_str(), model))
        .collect();
    for loaded in models {
        if input.hides("Models") || input.hides(&loaded.id) {
            continue;
        }
        let Some(&model) = board_models.get(loaded.id.as_str()) else {
            continue;
        };
        let keycap = model.path.to_ascii_lowercase().contains("keycap");
        if keycap && input.hides("Keycaps") {
            continue;
        }
        let back = model.side == "back";
        let z = if back { 0.0 } else { board.thickness };
        let model_transform = pcb_model_transform(
            [model.pose.at.x, model.pose.at.y, z],
            model.pose.rotation,
            back,
            [model.offset.x, model.offset.y, model.offset.z],
            [model.rotation.x, model.rotation.y, model.rotation.z],
            [model.scale.x, model.scale.y, model.scale.z],
        );
        let color = input.layer_color(&model.reference, [0.70, 0.73, 0.77, 1.0]);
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
                templates,
            )?
        };
        if !loaded.retain
            && let Some(lines) = loaded.lines
        {
            push_transformed_lines(&mut object.lines, lines, model_transform)?;
            if let Some(tpl) = &mut object.template {
                tpl.has_instance_lines = true;
            }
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
        objects.push(object);
    }
    Ok(())
}

/// Local-frame measurements the flat and posed battery construction share:
/// the cable exit projected into the pouch's yaw frame, the edge the cable
/// leaves from, and the seal/plug footprints chosen from that edge.
struct BatteryLayout {
    local_dx: f32,
    local_dy: f32,
    along_x: bool,
    sign: f32,
    local_edge: [f32; 2],
    seal_size: [f32; 3],
    plug_size: [f32; 3],
    inset: f32,
}

fn battery_layout(battery: &BatteryInput, cos: f32, sin: f32) -> BatteryLayout {
    let (hx, hy) = (battery.size.x / 2.0, battery.size.y / 2.0);
    let exit = [battery.cable_exit.x, battery.cable_exit.y];
    let (dx, dy) = (exit[0] - battery.at.x, exit[1] - battery.at.y);
    let local_dx = dx * cos + dy * sin;
    let local_dy = -dx * sin + dy * cos;
    let along_x = local_dx.abs() * hy >= local_dy.abs() * hx;
    let sign = if along_x {
        local_dx.signum()
    } else {
        local_dy.signum()
    };
    let seal_height = battery.size.z + 0.2;
    let (local_edge, seal_size, plug_size) = if along_x {
        (
            [sign * hx, local_dy.clamp(-hy, hy)],
            [2.0, (battery.size.y - 1.0).max(0.5), seal_height],
            [4.5, 6.0, 3.0],
        )
    } else {
        (
            [local_dx.clamp(-hx, hx), sign * hy],
            [(battery.size.x - 1.0).max(0.5), 2.0, seal_height],
            [6.0, 4.5, 3.0],
        )
    };
    BatteryLayout {
        local_dx,
        local_dy,
        along_x,
        sign,
        local_edge,
        seal_size,
        plug_size,
        inset: sign * 1.0,
    }
}

/// Transform every vertex position `(x, y, z, 1.0)` and every normal
/// `(nx, ny, nz, 0.0)` by `mat`, renormalizing normals the 3x3 linear part
/// leaves non-degenerate.
fn transform_rigid_mesh(mesh: &mut MeshData, mat: Mat4) {
    for point in &mut mesh.positions {
        let out = mat * Vec4::new(point[0], point[1], point[2], 1.0);
        *point = [out.x, out.y, out.z];
    }
    for normal in &mut mesh.normals {
        let [nx, ny, nz] = *normal;
        let out = mat * Vec4::new(nx, ny, nz, 0.0);
        let vector = Vec3::new(out.x, out.y, out.z);
        if vector.magnitude() > 1e-6 {
            let unit = vector.normalize();
            *normal = [unit.x, unit.y, unit.z];
        } else {
            *normal = [vector.x, vector.y, vector.z];
        }
    }
}

fn append_battery(
    output: &mut BuiltScene,
    input: &SceneInput,
    battery: &BatteryInput,
    stack_ranks: &std::collections::HashMap<String, i32>,
) -> Result<(), JsValue> {
    let offset = if input.view == "exploded" {
        explode_offset(stack_index_with_ranks(stack_ranks, "battery"))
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
    // A non-finite yaw is treated as the unrotated cell so a malformed packet
    // still renders instead of producing NaN vertices.
    let theta = if battery.angle_deg.is_finite() {
        battery.angle_deg.to_radians()
    } else {
        0.0
    };
    let (cos, sin) = (theta.cos(), theta.sin());
    // Sloped placements carry a rigid pose whose axes already fold in the yaw;
    // any non-rigid or non-finite pose falls through to the byte-identical horizontal path.
    if let Some(pose) = battery.pose.as_ref().filter(|pose| pose.is_valid_rigid()) {
        return append_battery_posed(output, input, battery, pose, offset, cos, sin);
    }
    let push_box =
        |output: &mut BuiltScene, size: [f32; 3], at: [f32; 2], color, roughness, metallic| {
            let [cx, cy] = at;
            let mut mesh = box_data(size);
            let transform = Mat4::from_translation(Vec3::new(cx, cy, center_z))
                * Mat4::from_angle_z(three_d::Rad(theta));
            if theta == 0.0 {
                // Exact legacy path: identity rotation moves positions only.
                translate_mesh(&mut mesh, transform);
            } else {
                rotate_mesh(&mut mesh, transform, cos, sin);
            }
            push_data(output, "battery", mesh, color, roughness, metallic);
        };
    let (x, y) = (battery.at.x, battery.at.y);
    push_box(
        output,
        [battery.size.x, battery.size.y, battery.size.z],
        [x, y],
        input.layer_color("battery", [0.76, 0.43, 0.24, 1.0]),
        0.7,
        0.02,
    );
    // The cable leaves the cell edge nearest its exit, behind a lighter
    // pouch seal strip, and ends in a JST-PH-sized connector so the cell's
    // orientation reads at a glance. `cable_exit` is already rotated with the
    // cell, so undo the yaw to place the seal/cable edge on the unrotated
    // pouch, then re-apply it to the resulting points.
    let (hx, hy) = (battery.size.x / 2.0, battery.size.y / 2.0);
    let exit = [battery.cable_exit.x, battery.cable_exit.y];
    let BatteryLayout {
        along_x,
        sign,
        local_edge,
        seal_size,
        plug_size,
        inset,
        ..
    } = battery_layout(battery, cos, sin);
    let rotate_about = |local: [f32; 2]| {
        [
            x + local[0] * cos - local[1] * sin,
            y + local[0] * sin + local[1] * cos,
        ]
    };
    // Preserve the exact unrotated arithmetic at zero yaw so the fast path
    // stays byte-identical to the pre-yaw scene.
    let seal_at = if theta == 0.0 {
        if along_x {
            [x + sign * hx - inset, y]
        } else {
            [x, y + sign * hy - inset]
        }
    } else {
        rotate_about(if along_x {
            [sign * hx - inset, 0.0]
        } else {
            [0.0, sign * hy - inset]
        })
    };
    let seal_color = [0.9, 0.74, 0.56, 1.0];
    push_box(output, seal_size, seal_at, seal_color, 0.6, 0.02);
    let edge = rotate_about(local_edge);
    if (exit[0] - edge[0]).hypot(exit[1] - edge[1]) > 1e-3 {
        let cable = stroke_mesh(&[edge, exit], 0.45, center_z, [0.0, 0.0, 1.0])
            .map_err(|error| JsValue::from_str(&error))?;
        push_data(output, "battery", cable, [0.81, 0.25, 0.22, 1.0], 0.72, 0.0);
    }
    // The plug's center is the (already rotated) cable exit; only its body
    // turns with the pouch.
    push_box(output, plug_size, exit, [0.93, 0.91, 0.86, 1.0], 0.55, 0.0);
    Ok(())
}

/// Emit the pouch, seal strip, cable and JST plug through a rigid `Pose3` frame
/// that already folds in the cell's yaw and the case underside slope. Local
/// plane coordinates match the horizontal layout, so only the final transform
/// differs.
fn append_battery_posed(
    output: &mut BuiltScene,
    input: &SceneInput,
    battery: &BatteryInput,
    pose: &Pose3Input,
    offset: f32,
    cos: f32,
    sin: f32,
) -> Result<(), JsValue> {
    // Column-major rigid frame; the explode offset rides world Z on origin.
    let pose_mat = Mat4::from_cols(
        Vec4::new(pose.x_axis.x, pose.x_axis.y, pose.x_axis.z, 0.0),
        Vec4::new(pose.y_axis.x, pose.y_axis.y, pose.y_axis.z, 0.0),
        Vec4::new(pose.z_axis.x, pose.z_axis.y, pose.z_axis.z, 0.0),
        Vec4::new(pose.origin.x, pose.origin.y, pose.origin.z + offset, 1.0),
    );
    let layout = battery_layout(battery, cos, sin);
    let mut pouch = box_data([battery.size.x, battery.size.y, battery.size.z]);
    transform_rigid_mesh(&mut pouch, pose_mat);
    push_data(
        output,
        "battery",
        pouch,
        input.layer_color("battery", [0.76, 0.43, 0.24, 1.0]),
        0.7,
        0.02,
    );
    let (hx, hy) = (battery.size.x / 2.0, battery.size.y / 2.0);
    let local_seal = if layout.along_x {
        [layout.sign * hx - layout.inset, 0.0]
    } else {
        [0.0, layout.sign * hy - layout.inset]
    };
    let mut seal = box_data(layout.seal_size);
    transform_rigid_mesh(
        &mut seal,
        pose_mat * Mat4::from_translation(Vec3::new(local_seal[0], local_seal[1], 0.0)),
    );
    push_data(output, "battery", seal, [0.9, 0.74, 0.56, 1.0], 0.6, 0.02);
    let local_exit = [layout.local_dx, layout.local_dy];
    let local_edge = layout.local_edge;
    if (local_exit[0] - local_edge[0]).hypot(local_exit[1] - local_edge[1]) > 1e-3 {
        let mut cable = stroke_mesh(&[local_edge, local_exit], 0.45, 0.0, [0.0, 0.0, 1.0])
            .map_err(|error| JsValue::from_str(&error))?;
        transform_rigid_mesh(&mut cable, pose_mat);
        push_data(output, "battery", cable, [0.81, 0.25, 0.22, 1.0], 0.72, 0.0);
    }
    let mut plug = box_data(layout.plug_size);
    transform_rigid_mesh(
        &mut plug,
        pose_mat * Mat4::from_translation(Vec3::new(local_exit[0], local_exit[1], 0.0)),
    );
    push_data(output, "battery", plug, [0.93, 0.91, 0.86, 1.0], 0.55, 0.0);
    Ok(())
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
    build_body_object_with_ranks_and_templates(
        body,
        theme,
        view,
        selected_layer,
        hidden,
        mechanical_stack,
        stack_ranks,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_body_object_with_ranks_and_templates(
    body: BodyInput,
    theme: &str,
    view: &str,
    selected_layer: &str,
    hidden: &[String],
    mechanical_stack: &[StackLayerInput],
    stack_ranks: &std::collections::HashMap<String, i32>,
    templates: Option<&std::collections::HashMap<u32, Rc<SceneMeshTemplate>>>,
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
    let mut object = mesh_object(
        &body.id, body.mesh, transform, color, roughness, 0.04, templates,
    )?;
    object.groups = groups;
    object.explode = explode;
    object.body = Some(placement);
    if let Some(lines) = body.lines {
        push_transformed_lines(&mut object.lines, lines, transform)?;
        if let Some(tpl) = &mut object.template {
            tpl.has_instance_lines = true;
        }
    }
    object.precomputed_edges = match (body.edge_starts, body.edge_ends) {
        (None, None) => None,
        (Some(_), None) | (None, Some(_)) => {
            return Err(JsValue::from_str(
                "Body edgeStarts and edgeEnds must both be provided",
            ));
        }
        (Some(mut starts), Some(mut ends)) => {
            if starts.len() != ends.len()
                || !starts.len().is_multiple_of(3)
                || starts.iter().chain(&ends).any(|value| !value.is_finite())
            {
                return Err(JsValue::from_str(
                    "Body edgeStarts and edgeEnds must contain matching finite 3D coordinates",
                ));
            }
            if transform != Mat4::identity() {
                transform_flat_points(&mut starts, transform);
                transform_flat_points(&mut ends, transform);
            }
            let bounds = if starts.is_empty() {
                None
            } else {
                let mut low = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
                let mut high = -low;
                for p in starts
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .chain(ends.as_chunks::<3>().0.iter())
                {
                    low.x = low.x.min(p[0]);
                    low.y = low.y.min(p[1]);
                    low.z = low.z.min(p[2]);
                    high.x = high.x.max(p[0]);
                    high.y = high.y.max(p[1]);
                    high.z = high.z.max(p[2]);
                }
                Some((low, high))
            };
            Some(BoardEdges::from_flat_with_bounds(starts, ends, bounds))
        }
    };
    Ok(Some(object))
}

fn transform_flat_points(coords: &mut [f32], transform: Mat4) {
    if transform == Mat4::identity() {
        return;
    }
    if is_pure_translation(transform) {
        let offset = transform.w.truncate();
        for p in coords.as_chunks_mut::<3>().0 {
            p[0] += offset.x;
            p[1] += offset.y;
            p[2] += offset.z;
        }
        return;
    }
    for p in coords.as_chunks_mut::<3>().0 {
        let v = (transform * Vec3::new(p[0], p[1], p[2]).extend(1.0)).truncate();
        *p = [v.x, v.y, v.z];
    }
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
        id, mesh, transform, color, roughness, metallic, None,
    )?);
    Ok(())
}

fn transform_bits(transform: Mat4) -> [[u32; 4]; 4] {
    let cols: [[f32; 4]; 4] = transform.into();
    cols.map(|col| col.map(f32::to_bits))
}

fn transform_points(points: &[Vec3], transform: Mat4) -> Vec<Vec3> {
    let identity = transform == Mat4::identity();
    if identity {
        points.to_vec()
    } else if is_pure_translation(transform) {
        let offset = transform.w.truncate();
        points.iter().map(|&p| p + offset).collect()
    } else {
        points
            .iter()
            .map(|&p| (transform * p.extend(1.0)).truncate())
            .collect()
    }
}

fn mesh_object(
    id: &str,
    mesh: MeshInput,
    transform: Mat4,
    color: [f32; 4],
    roughness: f32,
    metallic: f32,
    templates: Option<&std::collections::HashMap<u32, Rc<SceneMeshTemplate>>>,
) -> Result<SceneObject, JsValue> {
    if let Some(template_id) = mesh.template_id {
        let template = templates
            .and_then(|map| map.get(&template_id))
            .ok_or_else(|| JsValue::from_str("Unknown mesh template id"))?;
        let mut object = empty_object(id, color, roughness, metallic);
        object.template = Some(TemplateInstance {
            template: Rc::clone(template),
            transform,
            transform_bits: transform_bits(transform),
            has_instance_lines: false,
        });
        return Ok(object);
    }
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
    let pure_translation = !identity && is_pure_translation(transform);
    let positions: Vec<_> = if identity {
        positions.collect()
    } else if pure_translation {
        let offset = transform.w.truncate();
        positions.map(|p| p + offset).collect()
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
    } else if identity || pure_translation {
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

impl SceneObject {
    pub(super) fn materialize_template_mesh(&mut self) {
        let Some(inst) = self.template.take() else {
            return;
        };
        let tpl = &inst.template;
        let identity = inst.transform == Mat4::identity();
        let pure_translation = !identity && is_pure_translation(inst.transform);
        let positions = transform_points(&tpl.positions, inst.transform);
        let normals = if !tpl.has_explicit_normals && !(identity || pure_translation) {
            positions
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|[a, b, c]| [(*b - *a).cross(*c - *a).normalize(); 3])
                .collect()
        } else if identity || pure_translation {
            tpl.normals.clone()
        } else {
            let normal_matrix = inst
                .transform
                .invert()
                .unwrap_or_else(Mat4::identity)
                .transpose();
            tpl.normals
                .iter()
                .map(|&n| (normal_matrix * n.extend(0.0)).truncate().normalize())
                .collect()
        };
        *Rc::make_mut(&mut self.mesh) = CpuMesh {
            positions: Positions::F32(positions),
            indices: Indices::None,
            normals: Some(normals),
            colors: tpl.colors.clone(),
            ..CpuMesh::default()
        };
        if !inst.has_instance_lines && !tpl.lines.is_empty() {
            self.lines = transform_points(&tpl.lines, inst.transform);
        }
    }
}

pub(super) fn srgba(color: [f32; 4]) -> Srgba {
    srgba_from_bytes(srgba_bytes(color))
}

fn vertex_colors(colors: &[[f32; 3]]) -> Vec<Srgba> {
    colors
        .iter()
        .map(|&[r, g, b]| srgba([r, g, b, 1.0]))
        .collect()
}

pub(super) fn empty_object_for_batch_restore() -> SceneObject {
    empty_object("", [1.0; 4], 0.5, 0.0)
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
        raw_mesh: None,
        template: None,
        color: srgba(color),
        roughness,
        metallic,
        geometry_hash: None,
        cached_fingerprint: None,
        model: None,
        retain_model: false,
        precomputed_edges: None,
        shadow_caps: None,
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

fn append_raw_print_mesh(target: &mut RawBoardMesh, incoming: &RawBoardMesh) {
    let offset = target.positions.len() as u32;
    let incoming_len = incoming.positions.len();
    if target.indices.is_some() || incoming.indices.is_some() {
        let target_indices = target.indices.get_or_insert_with(|| (0..offset).collect());
        match &incoming.indices {
            Some(indices) => target_indices.extend(indices.iter().map(|&index| offset + index)),
            None => target_indices.extend((0..incoming_len as u32).map(|index| offset + index)),
        }
    }
    let same_flat = target
        .flat_normal
        .zip(incoming.flat_normal)
        .is_some_and(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits));
    if !same_flat {
        if let Some(flat) = target.flat_normal.take() {
            target.normals = vec![flat; target.positions.len()];
        }
        if let Some(flat) = incoming.flat_normal {
            target
                .normals
                .extend(std::iter::repeat_n(flat, incoming_len));
        } else {
            target.normals.extend_from_slice(&incoming.normals);
        }
    }
    target.positions.extend_from_slice(&incoming.positions);
    target.aabb = match (target.aabb, incoming.aabb) {
        (Some([tmin, tmax]), Some([imin, imax])) => Some([
            [
                tmin[0].min(imin[0]),
                tmin[1].min(imin[1]),
                tmin[2].min(imin[2]),
            ],
            [
                tmax[0].max(imax[0]),
                tmax[1].max(imax[1]),
                tmax[2].max(imax[2]),
            ],
        ]),
        _ => None,
    };
}

fn batch_surfaces(objects: &mut Vec<SceneObject>) {
    let mut result: Vec<SceneObject> = Vec::with_capacity(objects.len());
    for mut item in objects.drain(..) {
        if is_print_layer(&item.groups) {
            item.materialize_template_mesh();
            if let Some(target) = result.iter_mut().find(|o| {
                o.groups == item.groups
                    && o.base_transform == item.base_transform
                    && o.pcb_placed == item.pcb_placed
                    && o.color == item.color
                    && o.raw_mesh.is_some() == item.raw_mesh.is_some()
                    && !o.has_vertex_colors()
                    && !item.has_vertex_colors()
            }) {
                if let (Some(target_raw), Some(item_raw)) = (&mut target.raw_mesh, &item.raw_mesh) {
                    append_raw_print_mesh(Rc::make_mut(target_raw), item_raw);
                } else {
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
                }
                target.cached_fingerprint = None;
                target.geometry_hash = None;
                continue;
            }
        }
        result.push(item);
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
    let lower = id.to_ascii_lowercase();
    if lower.contains("foam") || lower.contains("gasket") {
        [0.20, 0.18, 0.24, 1.0]
    } else if lower.contains("mag-rail") || lower.contains("magnet-rail") {
        [0.24, 0.56, 0.80, 1.0]
    } else if lower.contains("mag-pocket") || lower.contains("magnet-pocket") {
        [0.20, 0.62, 0.70, 1.0]
    } else if lower.contains("plate") {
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

/// Apply a rigid Z rotation to a mesh: positions through the full transform,
/// normals through the rotation columns so lighting follows the turned body.
fn rotate_mesh(mesh: &mut MeshData, transform: Mat4, cos: f32, sin: f32) {
    for point in &mut mesh.positions {
        let output = transform * Vec4::new(point[0], point[1], point[2], 1.0);
        *point = [output.x, output.y, output.z];
    }
    for normal in &mut mesh.normals {
        let [nx, ny, nz] = *normal;
        let rotated = Vec3::new(nx * cos - ny * sin, nx * sin + ny * cos, nz).normalize();
        *normal = [rotated.x, rotated.y, rotated.z];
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

#[cfg(test)]
mod battery_rotation_tests {
    use super::*;

    const SIZE: [f32; 3] = [30.0, 12.0, 3.0];

    fn battery(cable_exit: [f32; 2], angle_deg: f32) -> BatteryInput {
        BatteryInput {
            at: Vec2Input { x: 0.0, y: 0.0 },
            size: Vec3Input {
                x: SIZE[0],
                y: SIZE[1],
                z: SIZE[2],
            },
            cable_exit: Vec2Input {
                x: cable_exit[0],
                y: cable_exit[1],
            },
            angle_deg,
            pose: None,
        }
    }

    fn build(battery: BatteryInput) -> BuiltScene {
        build_with(SceneInput::default(), battery)
    }

    fn build_with(input: SceneInput, battery: BatteryInput) -> BuiltScene {
        let ranks = precompute_stack_ranks(&input.mechanical_stack);
        let mut output = BuiltScene::empty();
        append_battery(&mut output, &input, &battery, &ranks).expect("battery geometry builds");
        output
    }

    fn object_positions(object: &SceneObject) -> &[Vec3] {
        let Positions::F32(points) = &object.mesh.positions else {
            panic!("battery meshes are F32");
        };
        points
    }

    fn object_normals(object: &SceneObject) -> &[Vec3] {
        object.mesh.normals.as_deref().unwrap_or(&[])
    }

    fn bounds3(object: &SceneObject) -> ([f32; 3], [f32; 3]) {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for point in object_positions(object) {
            low[0] = low[0].min(point.x);
            low[1] = low[1].min(point.y);
            low[2] = low[2].min(point.z);
            high[0] = high[0].max(point.x);
            high[1] = high[1].max(point.y);
            high[2] = high[2].max(point.z);
        }
        (low, high)
    }

    fn centroid3(object: &SceneObject) -> [f32; 3] {
        let (low, high) = bounds3(object);
        [
            (low[0] + high[0]) / 2.0,
            (low[1] + high[1]) / 2.0,
            (low[2] + high[2]) / 2.0,
        ]
    }

    fn position_bits(object: &SceneObject) -> Vec<[u32; 3]> {
        object_positions(object)
            .iter()
            .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
            .collect()
    }

    fn normal_bits(object: &SceneObject) -> Vec<[u32; 3]> {
        object_normals(object)
            .iter()
            .map(|n| [n.x.to_bits(), n.y.to_bits(), n.z.to_bits()])
            .collect()
    }

    /// A 90° tilt about X: local +Z becomes world +Y (`z_axis`), local +Y
    /// becomes world -Z (`y_axis`).
    fn tilt_pose(origin: [f32; 3]) -> Pose3Input {
        Pose3Input {
            origin: Vec3Input {
                x: origin[0],
                y: origin[1],
                z: origin[2],
            },
            x_axis: Vec3Input {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            y_axis: Vec3Input {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
            z_axis: Vec3Input {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
        }
    }

    fn assert_near(actual: [f32; 3], expected: [f32; 3]) {
        for (a, e) in actual.iter().zip(expected) {
            assert!(
                (a - e).abs() < 1e-3,
                "expected {expected:?}, got {actual:?}"
            );
        }
    }

    fn xy_bounds(object: &SceneObject) -> ([f32; 2], [f32; 2]) {
        let Positions::F32(points) = &object.mesh.positions else {
            panic!("battery meshes are F32");
        };
        let mut low = [f32::INFINITY; 2];
        let mut high = [f32::NEG_INFINITY; 2];
        for point in points {
            low[0] = low[0].min(point.x);
            low[1] = low[1].min(point.y);
            high[0] = high[0].max(point.x);
            high[1] = high[1].max(point.y);
        }
        (low, high)
    }

    fn center(object: &SceneObject) -> [f32; 2] {
        let (low, high) = xy_bounds(object);
        [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0]
    }

    fn assert_xy(low: [f32; 2], high: [f32; 2], expected_low: [f32; 2], expected_high: [f32; 2]) {
        for (actual, expected) in [(low, expected_low), (high, expected_high)] {
            assert!(
                (actual[0] - expected[0]).abs() < 1e-2 && (actual[1] - expected[1]).abs() < 1e-2,
                "expected bounds {expected:?}, got {actual:?}"
            );
        }
    }

    #[wasm_bindgen_test::wasm_bindgen_test]
    fn zero_yaw_preserves_axis_aligned_pouch_seal_and_plug() {
        let scene = build(battery([20.0, 0.0], 0.0));
        // pouch, seal strip, cable, JST plug
        assert_eq!(scene.objects.len(), 4);
        let (pouch_low, pouch_high) = xy_bounds(&scene.objects[0]);
        assert_xy(pouch_low, pouch_high, [-15.0, -6.0], [15.0, 6.0]);
        let (seal_low, seal_high) = xy_bounds(&scene.objects[1]);
        assert_xy(seal_low, seal_high, [13.0, -5.5], [15.0, 5.5]);
        let (plug_low, plug_high) = xy_bounds(&scene.objects[3]);
        assert_xy(plug_low, plug_high, [17.75, -3.0], [22.25, 3.0]);
    }

    #[wasm_bindgen_test::wasm_bindgen_test]
    fn ninety_degree_yaw_turns_the_pouch_and_tracks_the_rotated_exit() {
        // Exit already rotated 90° CCW from the local +X face.
        let scene = build(battery([0.0, 20.0], 90.0));
        assert_xy(
            xy_bounds(&scene.objects[0]).0,
            xy_bounds(&scene.objects[0]).1,
            [-6.0, -15.0],
            [6.0, 15.0],
        );
        assert_xy(
            xy_bounds(&scene.objects[1]).0,
            xy_bounds(&scene.objects[1]).1,
            [-5.5, 13.0],
            [5.5, 15.0],
        );
        let plug = center(&scene.objects[3]);
        assert!((plug[0] - 0.0).abs() < 1e-2 && (plug[1] - 20.0).abs() < 1e-2);
    }

    #[wasm_bindgen_test::wasm_bindgen_test]
    fn forty_five_degree_yaw_rotates_bounds_and_keeps_plug_at_exit() {
        let diag = std::f32::consts::FRAC_1_SQRT_2;
        let exit = [20.0 * diag, 20.0 * diag];
        let scene = build(battery(exit, 45.0));

        let pouch_extent = 15.0 * diag + 6.0 * diag;
        assert_xy(
            xy_bounds(&scene.objects[0]).0,
            xy_bounds(&scene.objects[0]).1,
            [-pouch_extent, -pouch_extent],
            [pouch_extent, pouch_extent],
        );

        let plug = center(&scene.objects[3]);
        assert!((plug[0] - exit[0]).abs() < 1e-2 && (plug[1] - exit[1]).abs() < 1e-2);
    }

    #[wasm_bindgen_test::wasm_bindgen_test]
    fn posed_battery_maps_parts_onto_the_tilted_plane() {
        let mut cell = battery([20.0, 0.0], 0.0);
        cell.pose = Some(tilt_pose([0.0, 0.0, 0.0]));
        let scene = build(cell);
        // pouch, seal strip, cable, JST plug
        assert_eq!(scene.objects.len(), 4);

        // The tilted pouch spans the cell's 30x12 footprint in world X/Z and
        // its 3 mm thickness in world Y.
        let (low, high) = bounds3(&scene.objects[0]);
        assert!((low[0] + 15.0).abs() < 1e-3 && (high[0] - 15.0).abs() < 1e-3);
        assert!((low[1] + 1.5).abs() < 1e-3 && (high[1] - 1.5).abs() < 1e-3);
        assert!((low[2] + 6.0).abs() < 1e-3 && (high[2] - 6.0).abs() < 1e-3);

        // Every transformed normal stays unit length and at least one follows
        // the tilted +Z axis (world +Y).
        let normals = object_normals(&scene.objects[0]);
        assert!(!normals.is_empty());
        assert!(normals.iter().all(|n| (n.magnitude() - 1.0).abs() < 1e-4));
        assert!(
            normals
                .iter()
                .any(|n| { n.x.abs() < 1e-4 && (n.y - 1.0).abs() < 1e-4 && n.z.abs() < 1e-4 })
        );

        // Seal strip sits just inside the +X edge on the tilted plane.
        assert_near(centroid3(&scene.objects[1]), [14.0, 0.0, 0.0]);
        // The cable stroke is coplanar with the pouch (local z = 0).
        assert!(
            object_positions(&scene.objects[2])
                .iter()
                .all(|p| p.y.abs() < 1e-3)
        );
        // The plug follows the cable exit on the tilted plane.
        assert_near(centroid3(&scene.objects[3]), [20.0, 0.0, 0.0]);
    }

    #[wasm_bindgen_test::wasm_bindgen_test]
    fn posed_battery_explodes_along_world_z() {
        let stack = || {
            vec![
                StackLayerInput {
                    id: "battery".into(),
                    z: -4.6,
                    thickness: 3.0,
                },
                StackLayerInput {
                    id: "pcb".into(),
                    z: 0.0,
                    thickness: 1.6,
                },
            ]
        };
        let posed = || {
            let mut cell = battery([20.0, 0.0], 0.0);
            cell.pose = Some(tilt_pose([0.0, 0.0, -3.1]));
            cell
        };
        let assembled_input = SceneInput {
            mechanical_stack: stack(),
            ..SceneInput::default()
        };
        let assembled = build_with(assembled_input, posed());

        let exploded_input = SceneInput {
            view: "exploded".into(),
            mechanical_stack: stack(),
            ..SceneInput::default()
        };
        let exploded = build_with(exploded_input, posed());

        let offset = explode_offset(stack_index_with_ranks(
            &precompute_stack_ranks(&stack()),
            "battery",
        ));
        assert!(offset < 0.0, "battery must sit above the PCB in the stack");
        let assembled_points = object_positions(&assembled.objects[0]);
        let exploded_points = object_positions(&exploded.objects[0]);
        assert_eq!(assembled_points.len(), exploded_points.len());
        for (base, shifted) in assembled_points.iter().zip(exploded_points) {
            assert!((shifted.x - base.x).abs() < 1e-4);
            assert!((shifted.y - base.y).abs() < 1e-4);
            assert!((shifted.z - (base.z + offset)).abs() < 1e-4);
        }
    }

    #[wasm_bindgen_test::wasm_bindgen_test]
    fn non_finite_or_non_rigid_pose_falls_back_to_the_legacy_horizontal_path() {
        let legacy = build(battery([20.0, 0.0], 0.0));
        let bad_poses = [
            Pose3Input {
                origin: Vec3Input {
                    x: f32::NAN,
                    ..Vec3Input::default()
                },
                ..tilt_pose([20.0, 0.0, -3.1])
            },
            Pose3Input::default(),
            Pose3Input {
                x_axis: Vec3Input {
                    x: 2.0,
                    y: 0.0,
                    z: 0.0,
                },
                ..tilt_pose([20.0, 0.0, -3.1])
            },
            Pose3Input {
                z_axis: Vec3Input {
                    x: 0.0,
                    y: 0.0,
                    z: -1.0,
                },
                y_axis: Vec3Input {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
                x_axis: Vec3Input {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
                ..tilt_pose([20.0, 0.0, -3.1])
            },
        ];
        for bad_pose in bad_poses {
            let mut fallback = battery([20.0, 0.0], 0.0);
            fallback.pose = Some(bad_pose);
            let posed = build(fallback);
            assert_eq!(legacy.objects.len(), posed.objects.len());
            for (expected, actual) in legacy.objects.iter().zip(&posed.objects) {
                assert_eq!(position_bits(expected), position_bits(actual));
                assert_eq!(normal_bits(expected), normal_bits(actual));
            }
        }
    }
}
