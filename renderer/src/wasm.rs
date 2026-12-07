mod aa;
mod edges;
mod gpu_mesh;
mod ground;
mod legend;
mod pick;
mod render;
mod scene;

#[cfg(test)]
mod live_preview_tests;

use aa::SupersamplePass;
use edges::{EdgeInstances, EdgeTemplate};
use gpu_mesh::GpuMesh;
use ground::GroundStage;
use legend::{LegendAtlasInput, LegendBatch, LegendDecalsInput};
use pick::{LocalRay, PickChunk, PickHits};
use render::{MeshBatch, build_live_proxies, shows_all_edges, validate_live_highlights};
use scene::{
    BOARD_BODY_COLOR, BoardBaseContext, BuiltScene, RawBoardMesh, board_body_mesh,
    board_selection_color, board_selection_meshes, body_base_color, build_scene, push_data,
    push_mesh, push_transformed_lines,
};

use crate::{
    ModelMesh,
    contact_shadow::{BoardShadowCaps, for_each_cpu_mesh_triangle, for_each_raw_triangle},
    decode_stl, decode_wrl, is_stale_scene_revision,
    math::{
        aabb_corners, bounds_of, camera_pan_delta, is_board_body, is_print_layer,
        live_pose_matrices, pcb_model_transform, physical_pcb_transform,
    },
};
use boardstudio_board_mesh::{
    BoardContour, MeshData, board_mesh, board_mesh_with_cap_indices, box_corners,
    feature_edges_from_triangles, stroke_mesh,
};
// Keep stack helpers private while exercising the same source in native tests.
include!("mechanical.rs");
use js_sys::{Float32Array, Object, Reflect};
use serde::Deserialize;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use three_d::{
    AmbientLight, AxisAlignedBoundingBox, Blend, BlendEquationType, BlendMultiplierType, Camera,
    ClearState, ColorTexture, CpuMaterial, CpuMesh, Cull, DepthTexture, DirectionalLight, Effect,
    EffectMaterialId, Frustum, Geometry, GeometryId, Gm, Indices, InnerSpace, Light, Mat4,
    Material, MaterialType, Matrix, Mesh, Object as ThreeDObject, PhysicalMaterial, Positions,
    Program, RenderStates, RenderTarget, SquareMatrix, Srgba, Vec2, Vec3, Vec4, VertexBuffer,
    Viewer, Viewport,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{HtmlCanvasElement, WebGl2RenderingContext};

const WORLD_LINES_GEOMETRY_ID: GeometryId = GeometryId(1);
const EDGE_INSTANCES_GEOMETRY_ID: GeometryId = GeometryId(2);
const SLIM_MESH_GEOMETRY_ID: GeometryId = GeometryId(3);
const SLIM_MESH_COLORED_GEOMETRY_ID: GeometryId = GeometryId(4);
const GROUND_MATERIAL_ID: EffectMaterialId = EffectMaterialId(0x4752);
const SUPERSAMPLE_MATERIAL_ID: EffectMaterialId = EffectMaterialId(0x4001);
/// Steps of `warmProgramsStep`; each compiles at most a couple of programs.
const WARM_PROGRAM_STEPS: u32 = 13;

#[wasm_bindgen(inline_js = r#"
export function bsRendererPerfNow() {
    const p = globalThis.performance;
    return p && typeof p.now === 'function' ? p.now() : -1;
}
export function bsRendererPerfMeasure(name, start) {
    if (!(start >= 0)) return;
    const p = globalThis.performance;
    if (!p || typeof p.measure !== 'function') return;
    try {
        p.measure(name, { start });
    } catch (_) {}
}
export function bsRendererPerfMeasureRange(name, start, end) {
    if (!(start >= 0) || !(end >= start)) return;
    const p = globalThis.performance;
    if (!p || typeof p.measure !== 'function') return;
    try {
        p.measure(name, { start, end });
    } catch (_) {}
}
export function bsRendererPackPointRing(points) {
    if (!Array.isArray(points)) return undefined;
    const packed = new Float32Array(points.length * 2);
    for (let i = 0; i < points.length; i++) {
        const point = points[i];
        if (point === null || typeof point !== "object" ||
            Object.getPrototypeOf(point) !== Object.prototype) return undefined;
        const {x, y} = point;
        if (typeof x !== "number" || typeof y !== "number") return undefined;
        packed[i * 2] = x;
        packed[i * 2 + 1] = y;
    }
    return packed;
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = bsRendererPerfNow)]
    fn perf_now() -> f64;
    #[wasm_bindgen(js_name = bsRendererPerfMeasure)]
    fn perf_measure(name: &str, start: f64);
    #[wasm_bindgen(js_name = bsRendererPerfMeasureRange)]
    fn perf_measure_range(name: &str, start: f64, end: f64);
    #[wasm_bindgen(catch, js_name = bsRendererPackPointRing)]
    fn pack_point_ring(points: &JsValue) -> Result<Option<Float32Array>, JsValue>;
}

struct PerfSpan {
    name: &'static str,
    start: f64,
}

impl PerfSpan {
    #[inline]
    fn new(name: &'static str) -> Self {
        Self {
            name,
            start: perf_now(),
        }
    }
}

impl Drop for PerfSpan {
    #[inline]
    fn drop(&mut self) {
        perf_measure(self.name, self.start);
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SceneInput {
    revision: u64,
    theme: String,
    board_style: String,
    view: String,
    selected_layer: String,
    keep_camera: bool,
    hidden: Vec<String>,
    board: Option<BoardInput>,
    mesh_templates: Vec<MeshTemplateInput>,
    models: Vec<LoadedModelInput>,
    packed_template_models: Option<PackedTemplateItemsInput>,
    bodies: Vec<BodyInput>,
    packed_template_bodies: Option<PackedTemplateItemsInput>,
    module_bodies: Vec<ModuleBodyInput>,
    mechanical_stack: Vec<StackLayerInput>,
    battery: Option<BatteryInput>,
    reference: Option<ReferenceInput>,
    legend_atlas: Option<LegendAtlasInput>,
    legend_decals: Option<LegendDecalsInput>,
    assembly_roles: std::collections::HashMap<String, String>,
    halves: Vec<SceneHalfInput>,
}

/// Companion half payload inside a multi-half `SceneInput` with an explicit
/// `half_id`, 4x4 column-major transform, and per-half scene objects.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SceneHalfInput {
    half_id: String,
    #[serde(deserialize_with = "optional_float_buffer")]
    transform: Option<Vec<f32>>,
    mirrored: bool,
    theme: String,
    board_style: String,
    view: String,
    selected_layer: String,
    keep_camera: bool,
    hidden: Vec<String>,
    board: Option<BoardInput>,
    mesh_templates: Vec<MeshTemplateInput>,
    models: Vec<LoadedModelInput>,
    packed_template_models: Option<PackedTemplateItemsInput>,
    bodies: Vec<BodyInput>,
    packed_template_bodies: Option<PackedTemplateItemsInput>,
    module_bodies: Vec<ModuleBodyInput>,
    mechanical_stack: Vec<StackLayerInput>,
    battery: Option<BatteryInput>,
    reference: Option<ReferenceInput>,
    legend_atlas: Option<LegendAtlasInput>,
    legend_decals: Option<LegendDecalsInput>,
    assembly_roles: std::collections::HashMap<String, String>,
}

impl SceneHalfInput {
    fn into_scene_input(
        self,
        fallback_revision: u64,
        fallback_theme: &str,
        fallback_style: &str,
    ) -> SceneInput {
        SceneInput {
            revision: fallback_revision,
            theme: if self.theme.is_empty() {
                fallback_theme.to_owned()
            } else {
                self.theme
            },
            board_style: if self.board_style.is_empty() {
                fallback_style.to_owned()
            } else {
                self.board_style
            },
            view: self.view,
            selected_layer: self.selected_layer,
            keep_camera: self.keep_camera,
            hidden: self.hidden,
            board: self.board,
            mesh_templates: self.mesh_templates,
            models: self.models,
            packed_template_models: self.packed_template_models,
            bodies: self.bodies,
            packed_template_bodies: self.packed_template_bodies,
            module_bodies: self.module_bodies,
            mechanical_stack: self.mechanical_stack,
            battery: self.battery,
            reference: self.reference,
            legend_atlas: self.legend_atlas,
            legend_decals: self.legend_decals,
            assembly_roles: self.assembly_roles,
            halves: Vec::new(),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MeshTemplateInput {
    id: u32,
    #[serde(deserialize_with = "float_buffer")]
    positions: Vec<f32>,
    #[serde(deserialize_with = "float_buffer")]
    normals: Vec<f32>,
    #[serde(deserialize_with = "optional_float_buffer")]
    colors: Option<Vec<f32>>,
    #[serde(deserialize_with = "optional_float_buffer")]
    lines: Option<Vec<f32>>,
    #[serde(default)]
    geometry_hash: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct BodyPatchInput {
    revision: u64,
    theme: String,
    view: String,
    selected_layer: String,
    hidden: Vec<String>,
    remove_ids: Vec<String>,
    upsert_bodies: Vec<BodyInput>,
    mechanical_stack: Vec<StackLayerInput>,
    pcb_z_shift: Option<f32>,
    legend_atlas: Option<LegendAtlasInput>,
    legend_decals: Option<LegendDecalsInput>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MeshInput {
    #[serde(default)]
    template_id: Option<u32>,
    #[serde(deserialize_with = "float_buffer")]
    positions: Vec<f32>,
    #[serde(deserialize_with = "float_buffer")]
    normals: Vec<f32>,
    #[serde(deserialize_with = "optional_float_buffer")]
    colors: Option<Vec<f32>>,
    /// Host-forwarded geometry hash (coordinator Pass XD): when present,
    /// scene upload reuses it instead of re-hashing every float.
    #[serde(default)]
    geometry_hash: Option<u64>,
}

// Typed buffers cross the JS/WASM boundary in one copy. Serde's generic sequence
// visitor otherwise calls into JavaScript separately for every mesh coordinate.
fn check_buffer_not_detached(buffer: &JsValue, kind: &str) -> Result<(), String> {
    if js_sys::Reflect::get(buffer, &JsValue::from_str("detached"))
        .ok()
        .and_then(|flag| flag.as_bool())
        == Some(true)
    {
        return Err(format!("{kind} backing buffer is detached"));
    }
    // ECMAScript `new Uint8Array(buffer, 0, 0)` always throws TypeError on any
    // detached ArrayBuffer (including engines without `ArrayBuffer.prototype.detached`
    // or shadowed/throwing getters) while accepting valid zero-length buffers.
    let ctor = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("Uint8Array"))
        .ok()
        .and_then(|value| value.dyn_into::<js_sys::Function>().ok())
        .ok_or_else(|| format!("{kind} backing buffer detachment check unavailable"))?;
    let args = js_sys::Array::of3(buffer, &JsValue::from(0_u32), &JsValue::from(0_u32));
    js_sys::Reflect::construct(&ctor, &args)
        .map(|_| ())
        .map_err(|_| format!("{kind} backing buffer is detached"))
}

fn read_float_buffer(value: JsValue) -> Result<Vec<f32>, String> {
    if value.is_instance_of::<Float32Array>() {
        let array = value.unchecked_into::<Float32Array>();
        check_buffer_not_detached(&array.buffer(), "Float32Array")?;
        Ok(array.to_vec())
    } else {
        serde_wasm_bindgen::from_value(value).map_err(|error| error.to_string())
    }
}

fn read_u32_buffer(value: JsValue) -> Result<Vec<u32>, String> {
    if value.is_instance_of::<js_sys::Uint32Array>() {
        let array = value.unchecked_into::<js_sys::Uint32Array>();
        check_buffer_not_detached(&array.buffer(), "Uint32Array")?;
        Ok(array.to_vec())
    } else {
        serde_wasm_bindgen::from_value(value).map_err(|error| error.to_string())
    }
}

fn read_u8_buffer(value: JsValue) -> Result<Vec<u8>, String> {
    if value.is_instance_of::<js_sys::Uint8Array>() {
        let array = value.unchecked_into::<js_sys::Uint8Array>();
        check_buffer_not_detached(&array.buffer(), "Uint8Array")?;
        Ok(array.to_vec())
    } else {
        serde_wasm_bindgen::from_value(value).map_err(|error| error.to_string())
    }
}

fn float_buffer<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<f32>, D::Error> {
    let value: JsValue = serde_wasm_bindgen::preserve::deserialize(de)?;
    read_float_buffer(value).map_err(serde::de::Error::custom)
}

fn u32_buffer<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<u32>, D::Error> {
    let value: JsValue = serde_wasm_bindgen::preserve::deserialize(de)?;
    read_u32_buffer(value).map_err(serde::de::Error::custom)
}

fn u8_buffer<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<u8>, D::Error> {
    let value: JsValue = serde_wasm_bindgen::preserve::deserialize(de)?;
    read_u8_buffer(value).map_err(serde::de::Error::custom)
}

fn optional_float_buffer<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<Vec<f32>>, D::Error> {
    let value: JsValue = serde_wasm_bindgen::preserve::deserialize(de)?;
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    read_float_buffer(value)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Vec2Input {
    x: f32,
    y: f32,
}

fn point_ring<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<[f32; 2]>, D::Error> {
    let value: JsValue = serde_wasm_bindgen::preserve::deserialize(de)?;
    // Already-packed Float32Array from host avoids JS-side object iteration.
    if let Some(packed) = value.dyn_ref::<Float32Array>() {
        let mut points = vec![[0.0; 2]; packed.length() as usize / 2];
        packed.copy_to(points.as_flattened_mut());
        return Ok(points);
    }
    // Packed on the JS side so an ordinary point array crosses as one buffer.
    // Keep serde's defaults and type checks for other accepted representations.
    if let Ok(Some(packed)) = pack_point_ring(&value) {
        let mut points = vec![[0.0; 2]; packed.length() as usize / 2];
        packed.copy_to(points.as_flattened_mut());
        return Ok(points);
    }
    let points: Vec<Vec2Input> =
        serde_wasm_bindgen::from_value(value).map_err(serde::de::Error::custom)?;
    Ok(points.into_iter().map(|p| [p.x, p.y]).collect())
}

fn point_rings<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<Vec<[f32; 2]>>, D::Error> {
    #[derive(Deserialize)]
    struct Ring(#[serde(deserialize_with = "point_ring")] Vec<[f32; 2]>);

    Ok(Vec::<Ring>::deserialize(de)?
        .into_iter()
        .map(|ring| ring.0)
        .collect())
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Vec3Input {
    x: f32,
    y: f32,
    z: f32,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PoseInput {
    at: Vec2Input,
    rotation: f32,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ContourInput {
    #[serde(deserialize_with = "point_ring")]
    points: Vec<[f32; 2]>,
    hole: bool,
}

impl ContourInput {
    fn as_board_contour(&self) -> BoardContour<'_> {
        BoardContour {
            points: &self.points,
            hole: self.hole,
        }
    }
}

/// One live drag frame: a rigid pose per moved render-object id (sixteen
/// column-major floats each, as a `Float32Array`) and, when the board outline
/// itself changed, its new contours. `highlights` is the frame's full tint
/// set (absent reads as no tints); `proxies`, when present, replaces the
/// transient proxy set wholesale — when absent the uploaded set is retained
/// and posed by `ids` alone, so per-move frames carry no mesh bytes.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LivePreviewInput {
    ids: Vec<String>,
    #[serde(deserialize_with = "float_buffer")]
    matrices: Vec<f32>,
    board_outline: Option<TransientBoardOutlineInput>,
    highlights: Vec<LiveHighlightInput>,
    proxies: Option<Vec<LiveProxyInput>>,
}

/// Per-object live tint override; `color` is `[r, g, b, a]` in `0.0..=1.0`,
/// resolved by the host from theme tokens and crossed as a `Float32Array`.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LiveHighlightInput {
    id: String,
    #[serde(deserialize_with = "float_buffer")]
    color: Vec<f32>,
}

/// One transient proxy mesh (same typed-buffer shape as a scene body),
/// posed thereafter through the frame's `ids`/`matrices` like any object.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LiveProxyInput {
    id: String,
    color: Option<String>,
    explosion_group: Option<String>,
    explosion_layer: Option<String>,
    mesh: MeshInput,
    #[serde(deserialize_with = "optional_float_buffer")]
    lines: Option<Vec<f32>>,
}

/// Contours for a transient board body. Thickness, placement and drills come
/// from the accepted scene (`BoardBaseContext`); `keep_holes` keeps its drills,
/// which only stay valid while no part moved.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct TransientBoardOutlineInput {
    contours: Vec<ContourInput>,
    keep_holes: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SurfaceInput {
    layer: String,
    #[serde(deserialize_with = "point_ring")]
    points: Vec<[f32; 2]>,
    width: f32,
    filled: bool,
    text: String,
    rotation: f32,
    text_size: f32,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PcbModelInput {
    id: String,
    reference: String,
    path: String,
    pose: PoseInput,
    side: String,
    offset: Vec3Input,
    rotation: Vec3Input,
    scale: Vec3Input,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PackedBoardModelsInput {
    count: u32,
    ids: String,
    references: String,
    path_table: Vec<String>,
    #[serde(deserialize_with = "u32_buffer")]
    path_indices: Vec<u32>,
    #[serde(deserialize_with = "u8_buffer")]
    sides: Vec<u8>,
    #[serde(deserialize_with = "float_buffer")]
    transforms: Vec<f32>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PackedTemplateItemsInput {
    count: u32,
    #[serde(deserialize_with = "u32_buffer")]
    slots: Vec<u32>,
    #[serde(deserialize_with = "u32_buffer")]
    template_ids: Vec<u32>,
    ids: String,
    names: String,
    color_table: Vec<String>,
    #[serde(deserialize_with = "u32_buffer")]
    color_indices: Vec<u32>,
    explosion_group_table: Vec<String>,
    #[serde(deserialize_with = "u32_buffer")]
    explosion_group_indices: Vec<u32>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct BoardInput {
    revision: u64,
    thickness: f32,
    contours: Vec<ContourInput>,
    surfaces: Vec<SurfaceInput>,
    #[serde(deserialize_with = "point_rings")]
    holes: Vec<Vec<[f32; 2]>>,
    models: Vec<PcbModelInput>,
    packed_models: Option<PackedBoardModelsInput>,
    prebuilt: Option<PrebuiltBoardInput>,
}

#[derive(Deserialize)]
struct PrebuiltBoardInput {
    key: String,
    #[serde(with = "serde_wasm_bindgen::preserve")]
    buffer: js_sys::ArrayBuffer,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LoadedModelInput {
    id: String,
    mesh: MeshInput,
    #[serde(deserialize_with = "optional_float_buffer")]
    lines: Option<Vec<f32>>,
    retain: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct BodyInput {
    color: Option<String>,
    id: String,
    name: String,
    explosion_group: Option<String>,
    mesh: MeshInput,
    #[serde(deserialize_with = "optional_float_buffer")]
    lines: Option<Vec<f32>>,
    #[serde(deserialize_with = "optional_float_buffer")]
    edge_starts: Option<Vec<f32>>,
    #[serde(deserialize_with = "optional_float_buffer")]
    edge_ends: Option<Vec<f32>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ModuleBodyInput {
    id: String,
    name: String,
    z: f32,
    thickness: f32,
    contours: Vec<ContourInput>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct BatteryInput {
    at: Vec2Input,
    size: Vec3Input,
    cable_exit: Vec2Input,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ReferenceInput {
    pose: PoseInput,
    elevation: f32,
}

#[derive(Clone)]
struct BodyPlacement {
    name: String,
    explosion_group: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
struct ModelPlacement {
    row_id: String,
    // Exact matrix bits for the board-local positions, inverse-transpose
    // normals and lines already baked into this object (the board placement
    // stays in `base_transform`).
    transform: [[u32; 4]; 4],
    color: [u8; 4],
}

/// Analytic feature-edge segments, shared across canvases and expanded to
/// quads on the GPU (`EdgeInstances`).
#[derive(Clone)]
struct BoardEdges {
    starts: Rc<[[f32; 3]]>,
    ends: Rc<[[f32; 3]]>,
    /// Explicit endpoint AABB when edges come from external `BodyInput` buffers
    /// (which may extend past the mesh vertices). `None` for board-body edges
    /// derived strictly from board contours enclosed by `item.local_aabb`.
    bounds: Option<(Vec3, Vec3)>,
}

impl BoardEdges {
    fn from_split(starts: Vec<[f32; 3]>, ends: Vec<[f32; 3]>) -> Self {
        Self {
            starts: Rc::from(starts),
            ends: Rc::from(ends),
            bounds: None,
        }
    }

    fn from_flat_with_bounds(
        starts: Vec<f32>,
        ends: Vec<f32>,
        bounds: Option<(Vec3, Vec3)>,
    ) -> Self {
        let to_points = |flat: Vec<f32>| -> Rc<[[f32; 3]]> {
            flat.as_chunks::<3>().0.iter().copied().collect()
        };
        Self {
            starts: to_points(starts),
            ends: to_points(ends),
            bounds,
        }
    }

    fn same_bits(&self, other: &Self) -> bool {
        let same_slice = |a: &Rc<[[f32; 3]]>, b: &Rc<[[f32; 3]]>| {
            Rc::ptr_eq(a, b)
                || (a.len() == b.len()
                    && a.iter().zip(b.iter()).all(|(lhs, rhs)| {
                        lhs[0].to_bits() == rhs[0].to_bits()
                            && lhs[1].to_bits() == rhs[1].to_bits()
                            && lhs[2].to_bits() == rhs[2].to_bits()
                    }))
        };
        same_slice(&self.starts, &other.starts) && same_slice(&self.ends, &other.ends)
    }
}

fn same_precomputed_edges(a: &Option<BoardEdges>, b: &Option<BoardEdges>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.same_bits(b),
        _ => false,
    }
}

/// Deduplicated local-space mesh template shared across placed instances.
pub(super) struct SceneMeshTemplate {
    pub(super) geometry_hash: u64,
    pub(super) attributes_hash: u64,
    pub(super) positions: Vec<Vec3>,
    pub(super) normals: Vec<Vec3>,
    pub(super) colors: Option<Vec<Srgba>>,
    pub(super) lines: Vec<Vec3>,
    pub(super) has_explicit_normals: bool,
    pub(super) finite_vertices: bool,
    pub(super) local_edges: std::cell::OnceCell<Vec<[[f32; 3]; 2]>>,
}

impl SceneMeshTemplate {
    pub(super) fn local_edges(&self) -> &[[[f32; 3]; 2]] {
        self.local_edges.get_or_init(|| {
            let iter = self
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|tri| tri.map(|p| [p.x, p.y, p.z]));
            feature_edges_from_triangles(iter, self.positions.len() / 3)
        })
    }
}

#[derive(Clone)]
pub(super) struct TemplateInstance {
    pub(super) template: Rc<SceneMeshTemplate>,
    pub(super) transform: Mat4,
    pub(super) transform_bits: [[u32; 4]; 4],
    pub(super) has_instance_lines: bool,
}

#[derive(Clone)]
struct SceneObject {
    id: String,
    groups: Vec<String>,
    body: Option<BodyPlacement>,
    explode: f32,
    base_transform: Mat4,
    /// Placed by the accepted board's `pcb_transform` (board, print layers,
    /// selection stroke, models, module bodies); `pcbZShift` moves these.
    pcb_placed: bool,
    mesh: Rc<CpuMesh>,
    raw_mesh: Option<Rc<RawBoardMesh>>,
    template: Option<TemplateInstance>,
    color: Srgba,
    roughness: f32,
    metallic: f32,
    lines: Vec<Vec3>,
    /// Forwarded `MeshInput.geometryHash`, skipping per-float re-hashing.
    geometry_hash: Option<u64>,
    /// Fingerprint of the immutable mesh and material in the board cache.
    cached_fingerprint: Option<MeshFingerprint>,
    model: Option<ModelPlacement>,
    retain_model: bool,
    /// Analytic feature-edge segments (e.g. extruded board body), cached
    /// across canvases so `ensure_edges` only uploads the instances without
    /// triangle-hash extraction.
    precomputed_edges: Option<BoardEdges>,
    /// Flat top/bottom cap metadata for single-pass contact shadow rasterization.
    shadow_caps: Option<BoardShadowCaps>,
}

impl SceneObject {
    fn vertex_count(&self) -> usize {
        if let Some(raw) = &self.raw_mesh {
            return raw.positions.len();
        }
        match &self.template {
            Some(tpl) => tpl.template.positions.len(),
            None => mesh_positions(&self.mesh).len(),
        }
    }

    fn line_count(&self) -> usize {
        match &self.template {
            Some(tpl) if !tpl.has_instance_lines => tpl.template.lines.len(),
            _ => self.lines.len(),
        }
    }

    fn has_vertex_colors(&self) -> bool {
        if let Some(raw) = &self.raw_mesh {
            return raw.colors.is_some();
        }
        match &self.template {
            Some(tpl) => tpl.template.colors.is_some(),
            None => self.mesh.colors.is_some(),
        }
    }
}

struct WorldLines {
    context: three_d::core::Context,
    gl: WebGl2RenderingContext,
    positions: VertexBuffer<Vec3>,
    normals: VertexBuffer<Vec3>,
    vertex_count: u32,
    aabb: AxisAlignedBoundingBox,
    transformation: Mat4,
    vertex_shader: String,
}

impl<'a> IntoIterator for &'a WorldLines {
    type Item = &'a dyn Geometry;
    type IntoIter = std::iter::Once<&'a dyn Geometry>;

    fn into_iter(self) -> Self::IntoIter {
        std::iter::once(self)
    }
}

impl Geometry for WorldLines {
    fn aabb(&self) -> AxisAlignedBoundingBox {
        self.aabb.transformed(self.transformation)
    }

    fn animate(&mut self, _time: f32) {}

    fn draw(&self, viewer: &dyn Viewer, program: &Program, render_states: RenderStates) {
        if self.vertex_count == 0 {
            return;
        }
        program.use_uniform_if_required("normalMatrix", Mat4::identity());
        program.use_uniform("viewProjection", viewer.projection() * viewer.view());
        program.use_uniform("modelMatrix", self.transformation);
        program.use_vertex_attribute("position", &self.positions);
        if program.requires_attribute("normal") {
            program.use_vertex_attribute("normal", &self.normals);
        }
        program.draw_with(render_states, viewer.viewport(), || {
            self.gl
                .draw_arrays(WebGl2RenderingContext::LINES, 0, self.vertex_count as i32);
        });
    }

    fn vertex_shader_source(&self) -> String {
        self.vertex_shader.clone()
    }

    fn id(&self) -> GeometryId {
        WORLD_LINES_GEOMETRY_ID
    }

    fn render_with_material(
        &self,
        material: &dyn Material,
        viewer: &dyn Viewer,
        lights: &[&dyn Light],
    ) {
        let _ =
            three_d::renderer::render_with_material(&self.context, viewer, &self, material, lights);
    }

    fn render_with_effect(
        &self,
        material: &dyn Effect,
        viewer: &dyn Viewer,
        lights: &[&dyn Light],
        color_texture: Option<ColorTexture>,
        depth_texture: Option<DepthTexture>,
    ) {
        let _ = three_d::renderer::render_with_effect(
            &self.context,
            viewer,
            self,
            material,
            lights,
            color_texture,
            depth_texture,
        );
    }
}

struct RenderObject {
    id: String,
    groups: Vec<String>,
    body: Option<BodyPlacement>,
    explode: f32,
    fingerprint: MeshFingerprint,
    model: Option<ModelPlacement>,
    visible: bool,
    triangles: RenderTriangles,
    /// Lazily built 64-triangle AABB chunks for objects over 500 triangles.
    pick_chunks: std::cell::OnceCell<Vec<PickChunk>>,
    shadow_footprint: std::cell::RefCell<Option<crate::contact_shadow::ShadowFootprint>>,
    shadow_caps: Option<BoardShadowCaps>,
    local_aabb: Option<(Vec3, Vec3)>,
    finite_shadow_vertices: bool,
    lines: Option<Gm<WorldLines, SectionMaterial>>,
    edges: Option<Gm<EdgeInstances, SectionMaterial>>,
    edges_pending: bool,
    precomputed_edges: Option<BoardEdges>,
    object: Gm<GpuMesh, SectionMaterial>,
    /// Accepted board/object placement kept off the vertex buffer so Z-shifts
    /// and board-local mesh caches stay invariant to placement changes.
    base_transform: Mat4,
    pcb_placed: bool,
    /// Local pose, kept separate from exploded/state transforms so retained
    /// interactive objects can move without rebuilding their mesh.
    pose: Mat4,
    handle_length: Option<f32>,
    base_color: Srgba,
    /// Accepted scene draw/pick order for deterministic equal-depth pick ties
    /// across standalone objects, batch members, and live-preview overrides.
    scene_order: usize,
}

impl RenderObject {
    /// Combined unexploded world transform: live pose over accepted base transform.
    #[inline]
    pub(super) fn world_transform(&self) -> Mat4 {
        self.pose * self.base_transform
    }

    fn raw_triangle_count(&self) -> usize {
        match &self.triangles {
            RenderTriangles::Ready(triangles) => triangles.len(),
            RenderTriangles::PickOnly(mesh, cell) => match cell.get() {
                Some(triangles) => triangles.len(),
                None => mesh.triangle_count(),
            },
        }
    }

    fn has_triangles(&self) -> bool {
        self.raw_triangle_count() > 0
    }

    fn shadow_triangle_count_hint(&self) -> usize {
        if let Some(caps) = self.shadow_caps {
            return (caps.cap_indices / 3) * 2;
        }
        self.raw_triangle_count()
    }

    fn triangles(&self) -> &[[Vec3; 3]] {
        match &self.triangles {
            RenderTriangles::Ready(triangles) => triangles,
            RenderTriangles::PickOnly(mesh, triangles) => {
                triangles.get_or_init(|| mesh.triangles())
            }
        }
    }
}

#[derive(Clone)]
enum PickMesh {
    Cpu(Rc<CpuMesh>),
    Raw(Rc<RawBoardMesh>),
}

impl PickMesh {
    fn triangle_count(&self) -> usize {
        match self {
            Self::Cpu(mesh) => mesh_triangle_count(mesh),
            Self::Raw(raw) => raw
                .indices
                .as_ref()
                .map_or(raw.positions.len() / 3, |indices| indices.len() / 3),
        }
    }

    fn triangles(&self) -> Vec<[Vec3; 3]> {
        match self {
            Self::Cpu(mesh) => mesh_triangles(mesh),
            Self::Raw(raw) => raw_mesh_triangles(raw),
        }
    }

    fn for_each_triangle(&self, visit: impl FnMut([Vec3; 3])) {
        match self {
            Self::Cpu(mesh) => for_each_cpu_mesh_triangle(mesh, visit),
            Self::Raw(raw) => for_each_raw_triangle(&raw.positions, raw.indices.as_deref(), visit),
        }
    }
}

enum RenderTriangles {
    Ready(Rc<[[Vec3; 3]]>),
    /// Print layers never cast shadows or draw feature edges. Expand their
    /// indexed triangles only if a pick ray enters their bounds.
    PickOnly(PickMesh, std::cell::OnceCell<Vec<[Vec3; 3]>>),
}

struct SectionMaterial {
    physical: PhysicalMaterial,
    section: Option<Vec4>,
    depth_only: bool,
}

// Keep the transparent canvas and the supersample target premultiplied.
const SOURCE_OVER_BLEND: Blend = Blend::Enabled {
    rgb_equation: BlendEquationType::Add,
    alpha_equation: BlendEquationType::Add,
    source_rgb_multiplier: BlendMultiplierType::SrcAlpha,
    source_alpha_multiplier: BlendMultiplierType::One,
    destination_rgb_multiplier: BlendMultiplierType::OneMinusSrcAlpha,
    destination_alpha_multiplier: BlendMultiplierType::OneMinusSrcAlpha,
};

impl Material for SectionMaterial {
    fn fragment_shader_source(&self, lights: &[&dyn three_d::Light]) -> String {
        self.physical
            .fragment_shader_source(lights)
            .replace(
                "in vec3 pos;",
                "in vec3 pos;\nuniform vec4 sectionPlane;\nuniform int sectionEnabled;",
            )
            .replace(
                "void main()\n{",
                "void main()\n{\n    if (sectionEnabled == 1 && dot(pos, sectionPlane.xyz) > sectionPlane.w) discard;",
            )
    }

    fn id(&self) -> EffectMaterialId {
        EffectMaterialId::PhysicalMaterialBase
    }

    fn use_uniforms(&self, program: &Program, viewer: &dyn Viewer, lights: &[&dyn three_d::Light]) {
        self.physical.use_uniforms(program, viewer, lights);
        program.use_uniform(
            "sectionPlane",
            self.section.unwrap_or(Vec4::new(0., 0., 0., 0.)),
        );
        program.use_uniform("sectionEnabled", i32::from(self.section.is_some()));
    }

    fn render_states(&self) -> RenderStates {
        let mut states = self.physical.render_states();
        if self.physical.material_type() == MaterialType::Transparent {
            states.blend = SOURCE_OVER_BLEND;
        }
        if self.depth_only {
            states.write_mask = three_d::WriteMask::DEPTH;
        }
        states
    }
    fn material_type(&self) -> MaterialType {
        self.physical.material_type()
    }
}

struct GpuResources {
    context: three_d::core::Context,
    gl: WebGl2RenderingContext,
    section_plane: Gm<Mesh, SectionMaterial>,
    legend_program: Option<Program>,
    supersample: Option<SupersamplePass>,
    max_texture_size: Option<u32>,
    /// Cached vertex shader for `WorldLines`, built once so uploads never allocate a dummy mesh.
    line_vertex_shader: String,
    /// Corner/index buffers shared by every instanced edge object.
    edge_template: Rc<EdgeTemplate>,
    /// Tracks whether the first `render()` call has completed (for `bs:first_draw`).
    has_rendered: bool,
}

impl GpuResources {
    fn new(canvas: HtmlCanvasElement) -> Result<(Self, GroundStage), JsValue> {
        let options = Object::new();
        Reflect::set(&options, &JsValue::from_str("alpha"), &JsValue::TRUE)?;
        Reflect::set(&options, &JsValue::from_str("antialias"), &JsValue::TRUE)?;
        Reflect::set(&options, &JsValue::from_str("depth"), &JsValue::TRUE)?;
        let gl = canvas
            .get_context_with_context_options("webgl2", options.as_ref())?
            .ok_or_else(|| JsValue::from_str("WebGL2 is unavailable"))?
            .dyn_into::<WebGl2RenderingContext>()
            .map_err(|_| JsValue::from_str("WebGL2 is unavailable"))?;
        let max_texture_size = gl
            .get_parameter(WebGl2RenderingContext::MAX_TEXTURE_SIZE)
            .ok()
            .and_then(|value| value.as_f64())
            .map(|size| size as u32);
        let low_level = three_d::context::Context::from_webgl2_context(gl.clone());
        #[expect(
            clippy::arc_with_non_send_sync,
            reason = "three-d 0.19.0 requires Arc<Context>; WebGL2 context and renderer stay on the page thread"
        )]
        let context = three_d::core::Context::from_gl_context(Arc::new(low_level))
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let ground = GroundStage::new(&context);
        let line_vertex_shader = Mesh::new(
            &context,
            &CpuMesh {
                positions: Positions::F32(Vec::new()),
                indices: Indices::U32(Vec::new()),
                normals: Some(Vec::new()),
                ..CpuMesh::default()
            },
        )
        .vertex_shader_source();
        let edge_template = Rc::new(EdgeTemplate::new(&context));
        let section_plane = {
            let mut material = PhysicalMaterial::new_transparent(
                &context,
                &CpuMaterial {
                    albedo: Srgba::new(92, 165, 235, 55),
                    roughness: 1.,
                    ..CpuMaterial::default()
                },
            );
            material.render_states.cull = Cull::None;
            material.render_states.write_mask = three_d::WriteMask::COLOR;
            Gm::new(
                Mesh::new(&context, &CpuMesh::square()),
                SectionMaterial {
                    physical: material,
                    section: None,
                    depth_only: false,
                },
            )
        };
        Ok((
            Self {
                context,
                gl,
                section_plane,
                legend_program: None,
                supersample: None,
                max_texture_size,
                line_vertex_shader,
                edge_template,
                has_rendered: false,
            },
            ground,
        ))
    }

    fn resize_supersample(&mut self, width: u32, height: u32) {
        if self
            .supersample
            .as_mut()
            .is_some_and(|ss| ss.resize(width, height))
        {
            return;
        }
        if let Some(limit) = self.max_texture_size {
            let previous_allocated = self
                .supersample
                .as_ref()
                .map_or([0, 0], SupersamplePass::allocated_size);
            // Release the undersized FBO before allocating a larger one so peak GPU memory never doubles.
            self.supersample = None;
            self.supersample = SupersamplePass::new(
                &self.context,
                &self.gl,
                width,
                height,
                previous_allocated,
                limit,
            );
        }
    }

    fn clear_supersample(&mut self) {
        self.supersample = None;
    }

    fn clear_program_cache(&mut self) {
        // Cached Programs hold cloned Contexts. Empty the cache to break that
        // ownership cycle before the renderer's final Context is dropped.
        if let Ok(mut programs) = self.context.programs.write() {
            programs.clear();
        }
    }
}

struct CameraRig {
    camera: Camera,
    width: u32,
    height: u32,
    target: Vec3,
    yaw: f32,
    pitch: f32,
    distance: f32,
    fov_y_degrees: f32,
    bounds_center: Vec3,
    bounds_radius: f32,
    /// Set once an explicit pose, preset, orbit, pan or zoom places the camera, so a
    /// `keepCamera` scene that replaces an empty one keeps that pose instead of
    /// re-fitting (the 2D<->3D morph places its pose before the first scene lands).
    camera_placed: bool,
}

impl CameraRig {
    fn new(viewport: Viewport) -> Self {
        let mut rig = Self {
            camera: Camera::new_perspective(
                viewport,
                Vec3::new(40.0, 40.0, 30.0),
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
                three_d::radians(FOV_Y_DEGREES.to_radians()),
                0.01,
                100_000.0,
            ),
            width: 1,
            height: 1,
            target: Vec3::new(0.0, 0.0, 0.0),
            yaw: 0.78,
            pitch: 0.55,
            distance: 100.0,
            fov_y_degrees: FOV_Y_DEGREES,
            bounds_center: Vec3::new(0.0, 0.0, 0.0),
            bounds_radius: 1.0,
            camera_placed: false,
        };
        rig.update();
        rig
    }

    fn update(&mut self) {
        let horizontal = self.pitch.cos();
        let direction = Vec3::new(
            self.yaw.cos() * horizontal,
            self.yaw.sin() * horizontal,
            self.pitch.sin(),
        );
        let [ux, uy, uz] = crate::math::camera_up_for_angles(self.yaw, self.pitch);
        let up = Vec3::new(ux, uy, uz);
        let radius = self.bounds_radius.max(0.1);
        let extent = radius * 1.5 + (self.target - self.bounds_center).magnitude();
        let near = (self.distance - extent).max(radius * 0.001).max(0.01);
        let far = (self.distance + extent).max(near + radius);
        self.camera = Camera::new_perspective(
            Viewport::new_at_origo(self.width, self.height),
            self.target + direction * self.distance,
            self.target,
            up,
            three_d::radians(self.fov_y_degrees.to_radians()),
            near,
            far,
        );
    }

    fn ray(&self, x: f32, y: f32) -> (Vec3, Vec3) {
        let inverse = (self.camera.projection() * self.camera.view())
            .invert()
            .unwrap_or_else(Mat4::identity);
        let point = |z| {
            let p = inverse
                * Vec4::new(
                    2. * x / self.width as f32 - 1.,
                    1. - 2. * y / self.height as f32,
                    z,
                    1.,
                );
            p.truncate() / p.w
        };
        let start = point(-1.);
        (start, (point(1.) - start).normalize())
    }

    fn set_bounds(&mut self, low: Vec3, high: Vec3) {
        if low.x.is_finite() {
            self.bounds_center = (low + high) / 2.0;
            self.bounds_radius = ((high - low).magnitude() / 2.0).max(0.1);
        }
    }

    fn fit_bounds(&mut self, low: Vec3, high: Vec3) {
        self.set_bounds(low, high);
        self.target = self.bounds_center;
        self.distance = frame_distance(self.width, self.height, self.bounds_radius, 1.16);
        self.yaw = 0.78;
        self.pitch = 0.55;
        self.fov_y_degrees = FOV_Y_DEGREES;
        self.update();
    }

    fn pose(&self) -> Vec<f32> {
        vec![
            self.target.x,
            self.target.y,
            self.target.z,
            self.yaw,
            self.pitch,
            self.distance,
            self.fov_y_degrees,
        ]
    }

    fn apply_view(&mut self, preset: &str) -> bool {
        if let Some((target, yaw, pitch, distance, fov)) =
            crate::math::parse_camera_pose_command(preset)
        {
            self.camera_placed = true;
            self.target = Vec3::new(target[0], target[1], target[2]);
            self.yaw = yaw;
            self.pitch = pitch;
            self.distance = distance;
            self.fov_y_degrees = fov;
            self.update();
            return true;
        }
        match preset {
            "top" => {
                self.yaw = -std::f32::consts::FRAC_PI_2;
                self.pitch = 1.56;
                self.target = self.bounds_center;
                self.fov_y_degrees = FOV_Y_DEGREES;
            }
            "bottom" => {
                self.yaw = std::f32::consts::FRAC_PI_2;
                self.pitch = -1.56;
                self.target = self.bounds_center;
                self.fov_y_degrees = FOV_Y_DEGREES;
            }
            "isometric" => {
                self.yaw = 0.78;
                self.pitch = 0.55;
                self.target = self.bounds_center;
                self.fov_y_degrees = FOV_Y_DEGREES;
            }
            _ => return false,
        }
        self.camera_placed = true;
        self.update();
        true
    }

    fn orbit(&mut self, delta_x: f32, delta_y: f32) {
        self.camera_placed = true;
        self.yaw -= delta_x * 0.006;
        self.pitch = (self.pitch + delta_y * 0.006).clamp(-1.55, 1.55);
        self.update();
    }

    fn pan(&mut self, delta_x: f32, delta_y: f32) {
        let delta = camera_pan_delta(
            self.yaw,
            self.pitch,
            self.distance,
            self.fov_y_degrees,
            self.height as f32,
            delta_x,
            delta_y,
        );
        if delta == [0.0; 3] {
            return;
        }
        let target = self.target + Vec3::from(delta);
        let offset = target - self.bounds_center;
        let magnitude = offset.magnitude();
        if !magnitude.is_finite() {
            return;
        }
        let limit = self.bounds_radius.max(1.0) * 50.0;
        self.target = if magnitude > limit {
            self.bounds_center + offset * (limit / magnitude)
        } else {
            target
        };
        self.camera_placed = true;
        self.update();
    }

    fn zoom(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.camera_placed = true;
            self.distance = (self.distance * factor)
                .clamp(self.bounds_radius * 0.08, self.bounds_radius * 100.0);
            self.update();
        }
    }

    fn reset_warm_bounds(&mut self) {
        self.bounds_center = Vec3::new(0.0, 0.0, 0.0);
        self.bounds_radius = 1.0;
        self.camera_placed = false;
    }
}

struct LightingAndShadows {
    light: DirectionalLight,
    fill: DirectionalLight,
    rim: DirectionalLight,
    ambient: AmbientLight,
    ground: GroundStage,
    directional_shadow_key: Option<u64>,
    /// Key the directional map should show once flushed; the 1024px depth
    /// pass itself runs lazily at the top of `render()`.
    desired_directional_shadow_key: Option<u64>,
    /// True while the GPU map lags `desired_directional_shadow_key`.
    directional_shadow_dirty: bool,
}

impl LightingAndShadows {
    fn new(context: &three_d::core::Context, ground: GroundStage) -> Self {
        Self {
            light: DirectionalLight::new(
                context,
                2.35,
                Srgba::WHITE,
                Vec3::new(-0.42, 0.48, -0.77).normalize(),
            ),
            fill: DirectionalLight::new(
                context,
                0.58,
                Srgba::new(190, 206, 255, 255),
                Vec3::new(0.62, -0.52, -0.58).normalize(),
            ),
            rim: DirectionalLight::new(
                context,
                0.45,
                Srgba::new(235, 242, 255, 255),
                Vec3::new(0.15, -0.82, 0.55).normalize(),
            ),
            ambient: AmbientLight::new(context, 0.36, Srgba::WHITE),
            ground,
            directional_shadow_key: None,
            desired_directional_shadow_key: None,
            directional_shadow_dirty: false,
        }
    }

    fn lights(&self) -> [&dyn three_d::Light; 4] {
        [&self.light, &self.fill, &self.rim, &self.ambient]
    }

    fn clear_shadows(&mut self) {
        self.light.clear_shadow_map();
        self.directional_shadow_key = None;
        self.desired_directional_shadow_key = None;
        self.directional_shadow_dirty = false;
    }
}

#[derive(Default)]
struct SceneStore {
    state: DisplayState,
    /// Set by `resetView` so a subsequent `setState({})` still forces a full
    /// refresh instead of short-circuiting on default `DisplayState` equality.
    state_dirty: bool,
    revision: u64,
    objects: Vec<RenderObject>,
    batches: Vec<MeshBatch>,
    handles: Vec<RenderObject>,
    legends: Option<LegendBatch>,
    focused_ids: Vec<String>,
    /// Accepted board context a live outline drag re-tessellates against.
    board_base: Option<BoardBaseContext>,
    mechanical_stack: Vec<StackLayerInput>,
    /// Section clip last applied by `apply_state`, reused for transient objects
    /// so a drag frame never rescans every triangle for the section plane.
    section_clip: Option<Vec4>,
    /// Monotonic accepted-scene pick order assigned to standalone objects,
    /// batch members, and incrementally upserted bodies.
    next_scene_order: usize,
    /// Optional explicit assembly role overrides keyed by render-object id.
    assembly_roles: std::collections::HashMap<String, render::AssemblyClass>,
}

#[derive(Default)]
struct LivePreviewState {
    /// Live outline-drag board body and selection stroke. While present they
    /// replace the accepted board body and its print layers (`scene_objects`).
    transient_board: Option<Vec<RenderObject>>,
    transient_board_fingerprint: Option<u64>,
    /// Transient live-drag proxy meshes, rendered with the scene but never
    /// picked, focused, or counted in scene bounds.
    proxies: Vec<RenderObject>,
    /// Live interference tint overrides by render-object id, applied over
    /// saved/selection colours at state-application time.
    live_highlights: std::collections::HashMap<String, Srgba>,
    live_preview_active: bool,
}

impl LivePreviewState {
    fn clear_transient_board(&mut self) {
        self.transient_board = None;
        self.transient_board_fingerprint = None;
    }
}

#[wasm_bindgen]
pub struct Renderer {
    gpu: GpuResources,
    camera_rig: CameraRig,
    lighting: LightingAndShadows,
    scene: SceneStore,
    live_preview: LivePreviewState,
}

#[wasm_bindgen]
impl Renderer {
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: HtmlCanvasElement) -> Result<Renderer, JsValue> {
        let _span = PerfSpan::new("bs:renderer_new");
        let (gpu, ground) = GpuResources::new(canvas)?;
        let lighting = LightingAndShadows::new(&gpu.context, ground);
        let camera_rig = CameraRig::new(Viewport::new_at_origo(1, 1));
        Ok(Renderer {
            gpu,
            camera_rig,
            lighting,
            scene: SceneStore::default(),
            live_preview: LivePreviewState::default(),
        })
    }

    #[wasm_bindgen(js_name = resize)]
    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if (self.camera_rig.width, self.camera_rig.height) == (width, height) {
            return;
        }
        self.camera_rig.width = width;
        self.camera_rig.height = height;
        self.camera_rig
            .camera
            .set_viewport(Viewport::new_at_origo(width, height));
        self.gpu.resize_supersample(width, height);
    }

    #[wasm_bindgen(js_name = setScene)]
    pub fn set_scene(&mut self, value: JsValue) -> Result<bool, JsValue> {
        self.submit_scene(value, false)
    }

    /// References to placed models are scoped to the accepted revision of
    /// this renderer. A stale base must be retried with a complete scene.
    #[wasm_bindgen(js_name = setSceneWithRetainedModels)]
    pub fn set_scene_with_retained_models(
        &mut self,
        value: JsValue,
        base_revision: f64,
    ) -> Result<bool, JsValue> {
        if base_revision != self.scene.revision as f64 {
            return Ok(false);
        }
        self.submit_scene(value, true)
    }

    fn submit_scene(&mut self, value: JsValue, retain_models: bool) -> Result<bool, JsValue> {
        let _span = PerfSpan::new("bs:set_scene");
        let input: SceneInput = {
            let _span = PerfSpan::new("bs:set_scene_deserialize");
            serde_wasm_bindgen::from_value(value)
                .map_err(|error| JsValue::from_str(&format!("Invalid 3D scene: {error}")))?
        };
        if is_stale_scene_revision(self.scene.revision, input.revision) {
            return Ok(false);
        }
        let requested = input.models.iter().filter(|model| model.retain).count();
        if !retain_models && requested != 0 {
            return Ok(false);
        }
        let (scene, assembly_roles) = {
            let _span = PerfSpan::new("bs:build_scene");
            build_scene_with_halves(input)?
        };
        if requested != 0
            && scene
                .objects
                .iter()
                .filter(|item| item.retain_model)
                .count()
                != requested
        {
            return Ok(false);
        }
        self.scene.assembly_roles = assembly_roles;
        let _span = PerfSpan::new("bs:accept_scene");
        self.accept_scene(scene)
    }

    #[wasm_bindgen(js_name = patchBodies)]
    pub fn patch_bodies(&mut self, value: JsValue) -> Result<bool, JsValue> {
        let _span = PerfSpan::new("bs:patch_bodies");
        let input: BodyPatchInput = serde_wasm_bindgen::from_value(value)
            .map_err(|error| JsValue::from_str(&format!("Invalid 3D body patch: {error}")))?;
        if is_stale_scene_revision(self.scene.revision, input.revision) {
            return Ok(false);
        }
        self.accept_body_patch(input)
    }

    #[wasm_bindgen(js_name = setState)]
    pub fn set_state(&mut self, value: JsValue) -> Result<(), JsValue> {
        let next: DisplayState =
            serde_wasm_bindgen::from_value(value).map_err(|e| JsValue::from_str(&e.to_string()))?;
        if !self.scene.state_dirty && self.scene.state == next {
            return Ok(());
        }
        // Selection/tint-only updates cannot move shadow casters unless a
        // deferred `resetView` invalidated the applied display state.
        let shadows_kept = !self.scene.state_dirty && self.scene.state.shadow_set_unchanged(&next);
        self.scene.state = next;
        if shadows_kept {
            self.apply_state_no_shadows();
        } else {
            self.apply_state();
        }
        Ok(())
    }

    /// Apply one live drag frame without rebuilding scene meshes: every scene
    /// or proxy object named in `ids` takes its rigid pose, every other object
    /// returns to its accepted (or proxy-authored) placement, `boardOutline`
    /// (if any) swaps in a transient board body, `highlights` replaces the
    /// tint set, and `proxies` (when present) replaces the transient proxy
    /// meshes, reusing unchanged GPU uploads by fingerprint. Proxies render
    /// with the scene but are pick-transparent. The whole frame is validated
    /// before any state changes, so a bad packet keeps the last good frame.
    /// `null` clears poses, tints and proxies together.
    ///
    /// This deliberately skips `apply_state` (and its whole-scene section scan):
    /// the section plane stays anchored where the accepted scene put it and
    /// moves on the next `setState`/`setScene`. Shadows are hidden during the
    /// gesture and restored when the preview clears or a scene is accepted.
    #[wasm_bindgen(js_name = setLivePreview)]
    pub fn set_live_preview(&mut self, value: JsValue) -> Result<(), JsValue> {
        if value.is_null() || value.is_undefined() {
            self.clear_live_preview();
            self.update_shadows();
            return Ok(());
        }
        let input: LivePreviewInput = serde_wasm_bindgen::from_value(value)
            .map_err(|error| JsValue::from_str(&format!("Invalid live preview: {error}")))?;
        let poses = live_pose_matrices(input.ids.len(), &input.matrices)
            .map_err(|error| JsValue::from_str(&error))?;
        let poses: std::collections::HashMap<&str, Mat4> =
            input.ids.iter().map(String::as_str).zip(poses).collect();
        if input.board_outline.as_ref().is_some_and(|outline| {
            outline
                .contours
                .iter()
                .flat_map(|contour| &contour.points)
                .any(|&[x, y]| !x.is_finite() || !y.is_finite())
        }) {
            return Err(JsValue::from_str(
                "Live preview outline coordinates must be finite",
            ));
        }
        let highlights = validate_live_highlights(&input.highlights)?;
        let proxy_objects = match input.proxies {
            Some(proxies) => Some(build_live_proxies(
                proxies,
                &self.scene.state.theme,
                &self.scene.mechanical_stack,
            )?),
            None => None,
        };
        match input.board_outline {
            Some(outline) => self.set_transient_board(outline)?,
            None => self.live_preview.clear_transient_board(),
        }
        let tints_changed = !self.live_preview.live_highlights.is_empty() || !highlights.is_empty();
        self.live_preview.live_highlights = highlights;
        if let Some(objects) = proxy_objects {
            self.replace_proxies(objects);
        }
        self.set_object_poses(|id| poses.get(id).copied());
        // Pose-only frames with no tint history (Layout drags) skip the
        // whole-scene tint pass entirely.
        if tints_changed {
            self.refresh_live_tints();
        }
        if !self.live_preview.live_preview_active {
            self.live_preview.live_preview_active = true;
            self.update_shadows();
        }
        Ok(())
    }

    /// Forget the previous mount's transient view (display state, focus, handles,
    /// and camera placement) so a warm pooled renderer reattached to a new view
    /// measures and frames its scene as a freshly constructed one would. Uploaded
    /// scene objects and their bounds are kept for warm reuse; `fit` re-measures
    /// them and the next accepted scene replaces them.
    #[wasm_bindgen(js_name = resetView)]
    pub fn reset_view(&mut self) {
        self.scene.state = DisplayState::default();
        self.scene.focused_ids.clear();
        self.scene.handles.clear();
        self.clear_live_preview();
        self.camera_rig.fov_y_degrees = FOV_Y_DEGREES;
        self.camera_rig.camera_placed = false;
        // No `apply_state()`/`update_shadows()` here: the next accepted scene
        // or state packet refreshes visibility and shadows. Dropping the
        // synchronous 2048px depth pass keeps warm mounts off the ~537 ms
        // shadow hitch; the desired key is unknown until then, so a stale GPU
        // map clears on the next flush and regenerates exactly once.
        self.lighting.desired_directional_shadow_key = None;
        self.lighting.directional_shadow_dirty = true;
        self.scene.state_dirty = true;
    }

    /// Start a new lease with the same display configuration. Handles,
    /// focus and drag overlays belong to the previous mount.
    #[wasm_bindgen(js_name = resetTransientView)]
    pub fn reset_transient_view(&mut self) {
        let refresh = !self.scene.focused_ids.is_empty() || self.live_preview.live_preview_active;
        self.scene.focused_ids.clear();
        self.scene.handles.clear();
        if self.live_preview.live_preview_active {
            self.clear_live_preview();
        }
        self.camera_rig.fov_y_degrees = FOV_Y_DEGREES;
        self.camera_rig.camera_placed = false;
        if refresh {
            self.apply_state();
        }
    }

    fn projected_bounds(&self, predicate: impl Fn(&RenderObject) -> bool) -> (Vec3, Vec3) {
        bounds_of(
            self.visible_objects()
                .filter(|object| predicate(object))
                .flat_map(|object| {
                    let offset = exploded_view_offset(
                        &self.scene.state.view,
                        object.explode,
                        self.scene.state.explode_amount,
                    );
                    let world = object.world_transform();
                    object.local_aabb.into_iter().flat_map(move |(min, max)| {
                        aabb_corners(min, max).into_iter().map(move |corner| {
                            (world * corner.extend(1.)).truncate() + Vec3::new(0., 0., offset)
                        })
                    })
                }),
        )
    }

    /// Focus the accepted geometry objects associated with a current finding.
    /// Focused objects remain visible while their saved display layer is hidden.
    #[wasm_bindgen(js_name = focusObjects)]
    pub fn focus_objects(&mut self, value: JsValue) -> Result<bool, JsValue> {
        let ids: Vec<String> = serde_wasm_bindgen::from_value(value)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let ids = ids
            .into_iter()
            .filter(|id| !id.is_empty())
            .collect::<Vec<_>>();
        if ids.is_empty() {
            self.scene.focused_ids.clear();
            self.apply_state();
            return Ok(true);
        }
        let matches = |id: &str, groups: &[String]| {
            ids.iter()
                .any(|target| id == target || groups.iter().any(|group| group == target))
        };
        let mut focused_ids = self
            .scene_objects()
            .filter(|object| matches(&object.id, &object.groups))
            .map(|object| object.id.clone())
            .collect::<Vec<_>>();
        for batch in &self.scene.batches {
            for member in &batch.members {
                if member.active && matches(&member.id, &member.groups) {
                    focused_ids.push(member.id.clone());
                }
            }
        }
        if focused_ids.is_empty() {
            return Ok(false);
        }
        let previous_focus = std::mem::replace(&mut self.scene.focused_ids, focused_ids);
        self.apply_state();
        let (low, high) = self.focused_bounds();
        if !low.x.is_finite() {
            self.scene.focused_ids = previous_focus;
            self.apply_state();
            return Ok(false);
        }
        let focus_center = (low + high) / 2.;
        let focus_radius = ((high - low).magnitude() / 2.).max(0.1);
        self.camera_rig.target = focus_center;
        self.camera_rig.distance = frame_distance(
            self.camera_rig.width,
            self.camera_rig.height,
            focus_radius,
            1.3,
        );
        self.camera_rig.fov_y_degrees = FOV_Y_DEGREES;
        self.camera_rig.update();
        Ok(true)
    }

    /// Compile and link every WebGL2 shader program on a fresh context in one
    /// call by running all [`Self::warm_programs_step`] steps back to back.
    /// Prefer stepping with a yield between calls: the single-call form is one
    /// ~80 ms main-thread task.
    #[wasm_bindgen(js_name = warmPrograms)]
    pub fn warm_programs(&mut self) -> Result<(), JsValue> {
        for step in 0..WARM_PROGRAM_STEPS {
            self.warm_programs_step(step)?;
        }
        Ok(())
    }

    /// Run one step (`0..WARM_PROGRAM_STEPS`, in order) of the program warm-up
    /// on a tiny 8×8 synthetic scene (no-shadow and shadowed solid, edge and
    /// line shaders, ground contact shadow, directional shadow map, legend
    /// decals and supersample blit), then reset the renderer to empty after
    /// the last step. Each step compiles at most a couple of programs so a
    /// caller that yields between steps never holds the main thread for the
    /// whole warm-up. Returns whether more steps remain.
    #[wasm_bindgen(js_name = warmProgramsStep)]
    pub fn warm_programs_step(&mut self, step: u32) -> Result<bool, JsValue> {
        let _span = PerfSpan::new("bs:warm_programs");
        match step {
            0 => self.warm_stage_scene()?,
            // Steps 1..=4 run before `flush_directional_shadow`, so `self.lighting.light`
            // has no shadow map and compiles the no-shadow variants used by
            // live preview, section view and wireframe.
            1 => self.warm_draw_solids(true),
            2 => self.warm_draw_solids(false),
            3 => self.warm_draw(
                self.scene
                    .objects
                    .iter()
                    .filter_map(|o| o.edges.as_ref())
                    .take(1),
            ),
            4 => self.warm_draw(self.scene.objects.iter().filter_map(|o| o.lines.as_ref())),
            5 => self.flush_directional_shadow(),
            6 => {
                let target = RenderTarget::screen(
                    &self.gpu.context,
                    self.camera_rig.width,
                    self.camera_rig.height,
                );
                let scissor = self.camera_rig.camera.viewport().into();
                target.clear_partially(scissor, ClearState::color_and_depth(0., 0., 0., 0., 1.));
                self.lighting.ground.render(
                    &target,
                    &self.camera_rig.camera,
                    self.camera_rig.fov_y_degrees,
                );
            }
            // Steps 7..=10 warm the shadowed programs after the depth map exists.
            7 => self.warm_draw_solids(true),
            8 => self.warm_draw_solids(false),
            9 => self.warm_draw(
                self.scene
                    .objects
                    .iter()
                    .filter_map(|o| o.edges.as_ref())
                    .take(1),
            ),
            10 => self.warm_draw(self.scene.objects.iter().filter_map(|o| o.lines.as_ref())),
            11 => self.prepare_legend_program()?,
            _ => self.warm_finish(),
        }
        Ok(step + 1 < WARM_PROGRAM_STEPS)
    }

    fn warm_draw_solids(&self, has_colors: bool) {
        let solids = self
            .scene
            .objects
            .iter()
            .filter(|o| o.object.geometry.has_colors() == has_colors)
            .map(|o| &o.object);
        self.warm_draw(solids);
    }

    /// Draw `objects` once into the canvas with the scene lights.
    fn warm_draw<'a>(&self, objects: impl IntoIterator<Item = impl three_d::Object + 'a>) {
        let lights = self.lighting.lights();
        let target = RenderTarget::screen(
            &self.gpu.context,
            self.camera_rig.width,
            self.camera_rig.height,
        );
        let scissor = self.camera_rig.camera.viewport().into();
        target.render_partially(scissor, &self.camera_rig.camera, objects, &lights);
    }

    fn warm_stage_scene(&mut self) -> Result<(), JsValue> {
        self.resize(8, 8);
        let tri_pos = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let tri_norm = vec![Vec3::new(0.0, 0.0, 1.0); 3];
        let tri_idx = Indices::U32(vec![0, 1, 2]);
        let make_obj = |id: &str, color: Srgba, vertex_colors: bool, with_lines: bool| {
            let mut mesh = CpuMesh {
                positions: Positions::F32(tri_pos.clone()),
                normals: Some(tri_norm.clone()),
                indices: tri_idx.clone(),
                ..CpuMesh::default()
            };
            if vertex_colors {
                mesh.colors = Some(vec![color; 3]);
            }
            SceneObject {
                id: id.to_owned(),
                groups: vec![id.to_owned()],
                body: None,
                explode: 0.0,
                base_transform: Mat4::identity(),
                pcb_placed: false,
                mesh: Rc::new(mesh),
                raw_mesh: None,
                template: None,
                color,
                roughness: 0.78,
                metallic: 0.0,
                lines: if with_lines {
                    vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)]
                } else {
                    Vec::new()
                },
                geometry_hash: None,
                cached_fingerprint: None,
                model: None,
                retain_model: false,
                precomputed_edges: None,
                shadow_caps: None,
            }
        };
        let mut synthetic = BuiltScene::empty();
        synthetic.objects.push(make_obj(
            "warm-board",
            Srgba::new(40, 110, 70, 255),
            true,
            false,
        ));
        synthetic.objects.push(make_obj(
            "warm-opaque",
            Srgba::new(180, 180, 180, 255),
            false,
            false,
        ));
        synthetic.objects.push(make_obj(
            "warm-transparent",
            Srgba::new(180, 180, 180, 128),
            false,
            false,
        ));
        synthetic.objects.push(make_obj(
            "warm-lines",
            Srgba::new(180, 180, 180, 255),
            false,
            true,
        ));
        self.scene.state = DisplayState {
            mode: "hybrid".into(),
            view: "assembled".into(),
            theme: "dark".into(),
            ..DisplayState::default()
        };
        self.accept_scene(synthetic)?;
        Ok(())
    }

    /// Compile the supersample blit, then reset back to an empty, unrendered
    /// state so the first real scene behaves like a brand-new renderer.
    fn warm_finish(&mut self) {
        if let Some(ss) = self
            .gpu
            .supersample
            .as_ref()
            .filter(|ss| ss.is_active(self.camera_rig.width, self.camera_rig.height))
        {
            let mut ss_camera = self.camera_rig.camera.clone();
            ss_camera.set_viewport(ss.viewport());
            self.render_into(ss.render_target(), &ss_camera);
            ss.blit_to_screen(&self.gpu.context);
        }
        self.reset_warm_scene();
    }

    /// Remove the synthetic scene when the page claims a partially warmed
    /// renderer. The context keeps every program compiled by earlier steps.
    #[wasm_bindgen(js_name = resetWarmScene)]
    pub fn reset_warm_scene(&mut self) {
        self.scene.objects.clear();
        self.scene.batches.clear();
        self.scene.legends = None;
        self.camera_rig.reset_warm_bounds();
        self.scene.board_base = None;
        self.live_preview.clear_transient_board();
        self.scene.focused_ids.clear();
        self.lighting.clear_shadows();
        self.lighting.ground.clear_scene();
        self.scene.state = DisplayState::default();
        self.gpu.has_rendered = false;
    }

    #[wasm_bindgen(js_name = render)]
    pub fn render(&mut self) -> Result<(), JsValue> {
        let _span = PerfSpan::new(if self.gpu.has_rendered {
            "bs:render"
        } else {
            self.gpu.has_rendered = true;
            "bs:first_draw"
        });
        // Coalesced directional shadow pass: `patchBodies`/`setState` storms
        // only mark it dirty, so at most one 1024px depth render happens here
        // right before the first visible frame that needs it.
        {
            let _span = PerfSpan::new("bs:shadow_pass");
            self.flush_directional_shadow();
        }
        {
            let _span = PerfSpan::new("bs:draw_pass");
            self.prepare_translucent_batches(self.camera_rig.camera.position());
            if let Some(ss) = self
                .gpu
                .supersample
                .as_ref()
                .filter(|ss| ss.is_active(self.camera_rig.width, self.camera_rig.height))
            {
                let mut ss_camera = self.camera_rig.camera.clone();
                ss_camera.set_viewport(ss.viewport());
                self.render_into(ss.render_target(), &ss_camera);
                ss.blit_to_screen(&self.gpu.context);
            } else {
                let target = RenderTarget::screen(
                    &self.gpu.context,
                    self.camera_rig.width,
                    self.camera_rig.height,
                );
                self.render_into(&target, &self.camera_rig.camera);
            }
        }
        Ok(())
    }

    fn prepare_translucent_batches(&mut self, camera_pos: Vec3) {
        let view = &self.scene.state.view;
        let explode_amount = self.scene.state.explode_amount;
        for batch in &mut self.scene.batches {
            batch.sort_translucent_members_for_camera(camera_pos, view, explode_amount);
        }
    }

    fn render_into(&self, target: &RenderTarget<'_>, camera: &Camera) {
        let scissor = camera.viewport().into();
        target.clear_partially(scissor, ClearState::color_and_depth(0., 0., 0., 0., 1.));
        self.lighting
            .ground
            .render(target, camera, self.camera_rig.fov_y_degrees);
        let lights = self.lighting.lights();
        // Live proxies draw with the scene (they are excluded from picks,
        // bounds and focus by living outside `visible_objects`).
        let proxies = self.live_preview.proxies.iter().filter(|o| o.visible);
        let (opaque, mut translucent): (Vec<&RenderObject>, Vec<&RenderObject>) = self
            .visible_objects()
            .chain(proxies.clone())
            .partition(|o| !o.object.material.physical.is_transparent);
        if !opaque.is_empty() {
            target.render_partially(
                scissor,
                camera,
                opaque.into_iter().map(|o| &o.object),
                &lights,
            );
        }
        if !translucent.is_empty() {
            let camera_pos = camera.position();
            let raw_dir = camera.target() - camera_pos;
            let view_dir = if raw_dir.magnitude2() > 1e-8 {
                raw_dir.normalize()
            } else {
                Vec3::new(0.0, 0.0, -1.0)
            };
            translucent.sort_by(|a, b| {
                render::cmp_translucent_order(
                    camera_pos,
                    view_dir,
                    &self.scene.state.view,
                    self.scene.state.explode_amount,
                    &self.scene.assembly_roles,
                    a,
                    b,
                )
            });
            let frustum = Frustum::new(camera.projection() * camera.view());
            let _ = target.write_partially::<std::convert::Infallible>(scissor, || {
                for item in &translucent {
                    if frustum.contains(item.object.aabb()) {
                        item.object.render(camera, &lights);
                    }
                }
                Ok(())
            });
        }
        if shows_all_edges(&self.scene.state) {
            target.render_partially(
                scissor,
                camera,
                self.visible_objects()
                    .filter(|o| !is_print_layer(&o.groups))
                    .filter(|o| render::displays_edges(o, &self.scene.state, true))
                    .chain(
                        proxies
                            .clone()
                            .filter(|o| render::displays_edges(o, &self.scene.state, false)),
                    )
                    .filter_map(|o| o.edges.as_ref()),
                &lights,
            );
        } else {
            target.render_partially(
                scissor,
                camera,
                self.visible_objects()
                    .filter(|o| {
                        !self.scene.state.selected_layer.is_empty()
                            && o.id == self.scene.state.selected_layer
                    })
                    .filter_map(|o| o.edges.as_ref()),
                &lights,
            );
        }
        target.render_partially(
            scissor,
            camera,
            self.visible_objects()
                .chain(proxies)
                .filter_map(|o| o.lines.as_ref()),
            &lights,
        );
        if let (Some(legends), Some(program)) = (&self.scene.legends, &self.gpu.legend_program) {
            legends.render(target, camera, program, self.scene.section_clip);
        }
        if self.scene.state.view == "section" && self.scene.state.show_section_plane {
            target.render_partially(scissor, camera, [&self.gpu.section_plane], &lights);
        }
        // Editing handles are an overlay: bottom-case mounts must remain
        // visible and reachable through the PCB and retained solids.
        // With no visible handles the depth clear and overlay passes are skipped.
        if self.scene.handles.iter().any(|o| o.visible) {
            target.clear_partially(scissor, ClearState::depth(1.));
            target.render_partially(
                scissor,
                camera,
                self.scene
                    .handles
                    .iter()
                    .filter(|o| o.visible)
                    .map(|o| &o.object),
                &lights,
            );
            if shows_all_edges(&self.scene.state) {
                target.render_partially(
                    scissor,
                    camera,
                    self.scene
                        .handles
                        .iter()
                        .filter(|o| o.visible)
                        .filter_map(|o| o.edges.as_ref()),
                    &lights,
                );
            }
        }
    }

    pub(super) fn fit_camera(&mut self) {
        // Hidden case bodies must not keep a small imported PCB off-centre.
        // Derive fit bounds on demand without rebuilding any geometry.
        let (low, high) = self.projected_bounds(|item| item.id != "pcb-selection");
        self.camera_rig.fit_bounds(low, high);
    }

    #[wasm_bindgen(js_name = fit)]
    pub fn fit(&mut self) {
        // Clearing focus restores the user's display projection before fitting.
        if !self.scene.focused_ids.is_empty() {
            self.scene.focused_ids.clear();
            self.apply_state();
        }
        self.fit_camera();
    }

    /// Live camera pose as `[tx, ty, tz, yaw, pitch, distance, fov_y_degrees]`, the
    /// same order `view("pose:...")` accepts, so hosts can start a morph from the
    /// renderer's real camera instead of shadow-tracking orbit/zoom/fit/presets.
    #[wasm_bindgen(js_name = cameraPose)]
    pub fn camera_pose(&self) -> Vec<f32> {
        self.camera_rig.pose()
    }

    #[wasm_bindgen(js_name = view)]
    pub fn view(&mut self, preset: &str) {
        if !self.camera_rig.apply_view(preset) {
            self.fit();
        }
    }

    #[wasm_bindgen(js_name = orbit)]
    pub fn orbit(&mut self, delta_x: f32, delta_y: f32) {
        self.camera_rig.orbit(delta_x, delta_y);
    }

    #[wasm_bindgen(js_name = pan)]
    pub fn pan(&mut self, delta_x: f32, delta_y: f32) {
        self.camera_rig.pan(delta_x, delta_y);
    }

    #[wasm_bindgen(js_name = zoom)]
    pub fn zoom(&mut self, factor: f32) {
        self.camera_rig.zoom(factor);
    }

    #[wasm_bindgen(js_name = setHandles)]
    pub fn set_handles(&mut self, value: JsValue) -> Result<u32, JsValue> {
        let handles: Vec<HandleInput> =
            serde_wasm_bindgen::from_value(value).map_err(|e| JsValue::from_str(&e.to_string()))?;
        if handles.is_empty() && self.scene.handles.is_empty() {
            return Ok(0);
        }
        let mut uploaded_count = 0;
        let mut previous = std::mem::take(&mut self.scene.handles);
        let mut next = Vec::with_capacity(handles.len());
        for handle in handles {
            if !handle.length.is_finite() || handle.length <= 0.0 {
                continue;
            }
            let existing = previous
                .iter()
                .position(|item| item.id == handle.id)
                .map(|index| previous.swap_remove(index));
            let mut item = if let Some(item) =
                existing.filter(|item| item.handle_length == Some(handle.length))
            {
                item
            } else {
                let points = [
                    [-handle.length / 2., -0.7],
                    [handle.length / 2., -0.7],
                    [handle.length / 2., 0.7],
                    [-handle.length / 2., 0.7],
                ];
                let data = board_mesh(
                    &[BoardContour {
                        points: &points,
                        hole: false,
                    }],
                    0.6,
                )
                .map_err(|error| JsValue::from_str(&error))?;
                let mut built = BuiltScene::empty();
                push_data(&mut built, &handle.id, data, [1., 0.65, 0.15, 1.], 0.6, 0.0);
                let mut object = built.objects.remove(0);
                object.groups = vec!["GasketHandles".into()];
                let fingerprint = mesh_fingerprint(&object);
                let mut uploaded = self.upload(object, fingerprint);
                uploaded_count += 1;
                uploaded.handle_length = Some(handle.length);
                uploaded
            };
            item.pose = crate::math::handle_pose(
                [handle.at.x, handle.at.y, handle.z],
                [handle.tangent.x, handle.tangent.y],
                [handle.normal.x, handle.normal.y],
            );
            item.base_color = if handle.invalid {
                Srgba::new(230, 31, 26, 255)
            } else {
                Srgba::new(255, 166, 38, 255)
            };
            next.push(item);
        }
        self.scene.handles = next;
        self.apply_handle_state();
        Ok(uploaded_count)
    }

    #[wasm_bindgen(js_name = pointOnPlane)]
    pub fn point_on_plane(&self, x: f32, y: f32, z: f32) -> Float32Array {
        let (origin, direction) = self.camera_rig.ray(x, y);
        match crate::math::intersect_horizontal_plane(
            [origin.x, origin.y, origin.z],
            [direction.x, direction.y, direction.z],
            z,
        ) {
            Some(p) => Float32Array::from(p.as_slice()),
            None => Float32Array::new_with_length(0),
        }
    }

    /// Project flat `[x0, y0, z0, ...]` world-mm points into canvas-local device pixels
    /// `[x0_px, y0_px, vis0, ...]`.
    #[wasm_bindgen(js_name = projectPoints)]
    pub fn project_points(&self, coords: &[f32]) -> Float32Array {
        let view_projection = self.camera_rig.camera.projection() * self.camera_rig.camera.view();
        let projected = crate::math::project_points_with_matrix(
            view_projection,
            self.camera_rig.width as f32,
            self.camera_rig.height as f32,
            coords,
        );
        Float32Array::from(projected.as_slice())
    }

    #[wasm_bindgen(js_name = pick)]
    pub fn pick(&self, x: f32, y: f32) -> Option<String> {
        let (origin, direction) = self.camera_rig.ray(x, y);
        let (view, amount) = (&self.scene.state.view, self.scene.state.explode_amount);
        let mut hits = PickHits::new(self.scene.section_clip);
        // Handles win outright; their tie order is the index among visible handles.
        for (order, object) in self.scene.handles.iter().filter(|o| o.visible).enumerate() {
            let offset = exploded_view_offset(view, object.explode, amount);
            let Some(ray) = LocalRay::new(origin, direction, object.world_transform(), offset)
            else {
                continue;
            };
            if ray.entry_t(object.local_aabb, hits.nearest).is_some() {
                hits.test_slice(&ray, order, object.triangles(), None, &object.id);
            }
        }
        if hits.picked.is_some() {
            return hits.picked.map(str::to_owned);
        }

        let mut candidates = self.pick_candidates(origin, direction, hits.nearest);
        candidates.sort_unstable_by(|a, b| {
            a.t_min
                .total_cmp(&b.t_min)
                .then_with(|| a.order.cmp(&b.order))
        });
        for candidate in &candidates {
            if candidate.t_min > hits.nearest {
                break;
            }
            candidate.walk(&mut hits);
        }
        hits.picked.map(str::to_owned)
    }

    #[wasm_bindgen(js_name = dispose)]
    pub fn dispose(&mut self) {
        self.scene.objects.clear();
        self.scene.batches.clear();
        self.scene.handles.clear();
        self.live_preview.proxies.clear();
        self.live_preview.live_highlights.clear();
        self.live_preview.transient_board = None;
        self.gpu.clear_supersample();
        self.lighting.clear_shadows();
        self.lighting.ground.clear_scene();
        self.gpu.clear_program_cache();
    }
}

#[wasm_bindgen(js_name = decodeStl)]
pub fn decode_stl_wasm(bytes: &[u8]) -> Result<JsValue, JsValue> {
    encode_mesh(decode_stl(bytes).map_err(|error| JsValue::from_str(&error))?)
}

#[wasm_bindgen(js_name = decodeWrl)]
pub fn decode_wrl_wasm(bytes: &[u8]) -> Result<JsValue, JsValue> {
    encode_mesh(decode_wrl(bytes).map_err(|error| JsValue::from_str(&error))?)
}

fn encode_mesh(mesh: ModelMesh) -> Result<JsValue, JsValue> {
    let output = Object::new();
    Reflect::set(
        &output,
        &JsValue::from_str("positions"),
        &Float32Array::from(mesh.positions.as_slice()),
    )?;
    Reflect::set(
        &output,
        &JsValue::from_str("normals"),
        &Float32Array::from(mesh.normals.as_slice()),
    )?;
    if let Some(colors) = mesh.colors {
        Reflect::set(
            &output,
            &JsValue::from_str("colors"),
            &Float32Array::from(colors.as_slice()),
        )?;
    }
    Ok(output.into())
}

#[derive(Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DisplayState {
    explode_amount: Option<f32>,
    section_plane: String,
    section_position: f32,
    show_section_plane: bool,
    show_hidden: bool,
    colors: std::collections::HashMap<String, String>,
    hidden: Vec<String>,
    selected_layer: String,
    /// Transient viewer selection (part / `keycap:{part}` / model ids). Kept apart
    /// from the user-saved `colors` so highlighting never leaks into `CaseDisplay`.
    selected_ids: Vec<String>,
    view: String,
    mode: String,
    theme: String,
    /// Render shell, PCB, plate, and switches translucently while keeping
    /// controllers, connectors, ports, and handles opaque and legible.
    translucent_assembly: bool,
    /// When `Some(false)`, hide companion half objects in a two-half scene.
    show_companion_half: Option<bool>,
    /// Transiently force controllers/connectors/ports visible without altering `hidden`.
    force_show_hardware: bool,
}

impl DisplayState {
    fn is_translucent_assembly(&self) -> bool {
        self.translucent_assembly || self.mode == "translucent"
    }

    fn companion_half_visible(&self) -> bool {
        self.show_companion_half.unwrap_or(true)
    }

    /// True when `next` differs only in tint/selection/theme fields that cannot
    /// move, hide or re-pose shadow casters, so shadow rasterization keeps its
    /// cached uploads while colours and edges still refresh.
    fn shadow_set_unchanged(&self, next: &Self) -> bool {
        self.view == next.view
            && self.hidden == next.hidden
            && self.show_hidden == next.show_hidden
            && self.explode_amount == next.explode_amount
            && self.mode == next.mode
            && self.section_plane == next.section_plane
            && self.section_position == next.section_position
            && self.show_section_plane == next.show_section_plane
            && self.selected_layer == next.selected_layer
            && self.translucent_assembly == next.translucent_assembly
            && self.show_companion_half == next.show_companion_half
            && self.force_show_hardware == next.force_show_hardware
    }
}

fn parse_assembly_roles(
    raw: &std::collections::HashMap<String, String>,
) -> std::collections::HashMap<String, render::AssemblyClass> {
    raw.iter()
        .filter_map(|(id, role)| {
            render::AssemblyClass::parse(role).map(|class| (id.clone(), class))
        })
        .collect()
}

fn parse_half_transform(matrix: Option<&[f32]>) -> Result<Mat4, JsValue> {
    let Some(values) = matrix.filter(|values| !values.is_empty()) else {
        return Ok(Mat4::identity());
    };
    if values.len() != 16 || values.iter().any(|v| !v.is_finite()) {
        return Err(JsValue::from_str(
            "Half transform must be 16 finite floats in column-major order",
        ));
    }
    let mat = Mat4::from_cols(
        Vec4::new(values[0], values[1], values[2], values[3]),
        Vec4::new(values[4], values[5], values[6], values[7]),
        Vec4::new(values[8], values[9], values[10], values[11]),
        Vec4::new(values[12], values[13], values[14], values[15]),
    );
    if mat.determinant().abs() < 1e-6 {
        return Err(JsValue::from_str(
            "Half transform matrix must be invertible",
        ));
    }
    Ok(mat)
}

fn flip_tri_slice<T>(slice: &mut [T]) {
    for tri in slice.as_chunks_mut::<3>().0 {
        tri.swap(1, 2);
    }
}

fn flip_cpu_mesh_winding(mesh: &mut CpuMesh) {
    match &mut mesh.indices {
        Indices::U8(indices) => flip_tri_slice(indices),
        Indices::U16(indices) => flip_tri_slice(indices),
        Indices::U32(indices) => flip_tri_slice(indices),
        Indices::None => {
            if let Positions::F32(positions) = &mut mesh.positions {
                flip_tri_slice(positions);
            }
            if let Some(normals) = &mut mesh.normals {
                flip_tri_slice(normals);
            }
            if let Some(colors) = &mut mesh.colors {
                flip_tri_slice(colors);
            }
        }
    }
}

fn flip_raw_mesh_winding(raw: &mut scene::RawBoardMesh) {
    if let Some(indices) = &mut raw.indices {
        flip_tri_slice(indices);
    } else {
        flip_tri_slice(&mut raw.positions);
        flip_tri_slice(&mut raw.normals);
        if let Some(colors) = &mut raw.colors {
            flip_tri_slice(colors);
        }
    }
}

fn build_scene_with_halves(
    mut input: SceneInput,
) -> Result<
    (
        BuiltScene,
        std::collections::HashMap<String, render::AssemblyClass>,
    ),
    JsValue,
> {
    let mut roles = parse_assembly_roles(&input.assembly_roles);
    let halves = std::mem::take(&mut input.halves);
    let revision = input.revision;
    let theme = input.theme.clone();
    let board_style = input.board_style.clone();
    let mut primary = build_scene(input)?;
    for half in halves {
        if half.half_id.trim().is_empty() {
            return Err(JsValue::from_str(
                "Companion half requires a non-empty halfId",
            ));
        }
        let half_id = half.half_id.clone();
        let half_transform = parse_half_transform(half.transform.as_deref())?;
        let flip_winding = half_transform.determinant() < 0.0;
        let half_roles = parse_assembly_roles(&half.assembly_roles);
        for (raw_id, class) in half_roles {
            roles.insert(render::half_object_id(&half_id, &raw_id), class);
        }
        let mut companion = build_scene(half.into_scene_input(revision, &theme, &board_style))?;
        let half_group = format!("half:{half_id}");
        for mut obj in companion.objects {
            let raw_id = obj.id.clone();
            let scoped_id = render::half_object_id(&half_id, &raw_id);
            for group in &mut obj.groups {
                if *group == raw_id {
                    *group = scoped_id.clone();
                }
            }
            if !obj.groups.iter().any(|g| g == &half_group) {
                obj.groups.push(half_group.clone());
            }
            if !obj.groups.iter().any(|g| g == "__companion_half__") {
                obj.groups.push("__companion_half__".to_owned());
            }
            obj.id = scoped_id;
            obj.base_transform = half_transform * obj.base_transform;
            if flip_winding {
                flip_cpu_mesh_winding(Rc::make_mut(&mut obj.mesh));
                if let Some(raw) = &mut obj.raw_mesh {
                    flip_raw_mesh_winding(Rc::make_mut(raw));
                }
                // Detach shared template reference so batching and standalone upload
                // use the flipped `obj.mesh` rather than the unmirrored template.
                obj.template = None;
            }
            primary.objects.push(obj);
        }
        if primary.legend_decals.is_none() {
            primary.legend_decals = companion.legend_decals.take();
        }
        if primary.legend_atlas.is_none() {
            primary.legend_atlas = companion.legend_atlas.take();
        }
    }
    Ok((primary, roles))
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
struct MeshFingerprint {
    geometry: u64,
    attributes: u64,
    material: [u32; 3],
}

impl MeshFingerprint {
    fn same_upload(self, other: Self) -> bool {
        self.geometry == other.geometry && self.attributes == other.attributes
    }
}

// Renderer-built meshes use F32 positions and U32 indices, or no index
// buffer for triangle soups. Keep this convention at construction.
fn mesh_positions(mesh: &CpuMesh) -> &[Vec3] {
    let Positions::F32(positions) = &mesh.positions else {
        unreachable!("scene mesh positions are F32");
    };
    positions
}

fn mesh_triangle_count(mesh: &CpuMesh) -> usize {
    match &mesh.indices {
        Indices::None => mesh_positions(mesh).len() / 3,
        Indices::U8(indices) => indices.len() / 3,
        Indices::U16(indices) => indices.len() / 3,
        Indices::U32(indices) => indices.len() / 3,
    }
}

fn mesh_triangles(mesh: &CpuMesh) -> Vec<[Vec3; 3]> {
    let mut triangles = Vec::with_capacity(mesh_triangle_count(mesh));
    for_each_cpu_mesh_triangle(mesh, |triangle| triangles.push(triangle));
    triangles
}

fn raw_mesh_triangles(raw: &RawBoardMesh) -> Vec<[Vec3; 3]> {
    let count = raw
        .indices
        .as_ref()
        .map_or(raw.positions.len() / 3, |indices| indices.len() / 3);
    let mut triangles = Vec::with_capacity(count);
    for_each_raw_triangle(&raw.positions, raw.indices.as_deref(), |triangle| {
        triangles.push(triangle)
    });
    triangles
}

/// Whether a triangle projects to exactly zero XY area because two vertices
/// share an XY position (vertical wall quads).
#[cfg(test)]
fn is_wall_triangle([a, b, c]: &[Vec3; 3]) -> bool {
    let same_xy = |p: &Vec3, q: &Vec3| p.x == q.x && p.y == q.y;
    same_xy(a, b) || same_xy(b, c) || same_xy(a, c)
}

/// `mesh_triangles` minus wall triangles.
#[cfg(test)]
fn mesh_triangles_without_walls(mesh: &CpuMesh) -> Vec<[Vec3; 3]> {
    let mut kept = Vec::new();
    for_each_cpu_mesh_triangle(mesh, |triangle| {
        if !is_wall_triangle(&triangle) {
            kept.push(triangle);
        }
    });
    kept
}

fn mesh_fingerprint(object: &SceneObject) -> MeshFingerprint {
    if let Some(fingerprint) = object.cached_fingerprint {
        return fingerprint;
    }
    if let Some(tpl) = &object.template {
        let mut geom_hash = std::collections::hash_map::DefaultHasher::new();
        tpl.template.geometry_hash.hash(&mut geom_hash);
        tpl.transform_bits.hash(&mut geom_hash);
        let mut attr_hash = std::collections::hash_map::DefaultHasher::new();
        tpl.template.attributes_hash.hash(&mut attr_hash);
        tpl.transform_bits.hash(&mut attr_hash);
        if tpl.has_instance_lines {
            true.hash(&mut attr_hash);
            hash_vectors(&mut attr_hash, &object.lines);
        } else {
            false.hash(&mut attr_hash);
        }
        let c = object.color;
        return MeshFingerprint {
            geometry: geom_hash.finish(),
            attributes: attr_hash.finish(),
            material: [
                u32::from_le_bytes([c.r, c.g, c.b, c.a]),
                object.roughness.to_bits(),
                object.metallic.to_bits(),
            ],
        };
    }
    let geometry = object.geometry_hash.unwrap_or_else(|| {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        hash_vectors(&mut hash, mesh_positions(&object.mesh));
        if let Indices::U32(indices) = &object.mesh.indices {
            indices.hash(&mut hash);
        }
        hash.finish()
    });

    let mut hash = std::collections::hash_map::DefaultHasher::new();
    hash_vectors(
        &mut hash,
        object.mesh.normals.as_deref().unwrap_or_default(),
    );
    hash_vectors(&mut hash, &object.lines);
    object.mesh.colors.is_some().hash(&mut hash);
    if let Some(colors) = &object.mesh.colors {
        for c in colors {
            hash.write(&[c.r, c.g, c.b, c.a]);
        }
    }
    let c = object.color;
    MeshFingerprint {
        geometry,
        attributes: hash.finish(),
        material: [
            u32::from_le_bytes([c.r, c.g, c.b, c.a]),
            object.roughness.to_bits(),
            object.metallic.to_bits(),
        ],
    }
}

fn hash_vectors(hash: &mut impl Hasher, points: &[Vec3]) {
    points.len().hash(hash);
    for p in points {
        // Group each XY pair into one hash write; length is recorded once.
        hash.write_u64(u64::from(p.x.to_bits()) | (u64::from(p.y.to_bits()) << 32));
        hash.write_u32(p.z.to_bits());
    }
}

fn edge_segments_from_triangles(triangles: &[[Vec3; 3]]) -> Vec<[[f32; 3]; 2]> {
    let iter = triangles.iter().map(|tri| tri.map(|p| [p.x, p.y, p.z]));
    feature_edges_from_triangles(iter, triangles.len())
}

#[derive(Deserialize)]
struct HandleInput {
    id: String,
    at: Vec2Input,
    tangent: Vec2Input,
    normal: Vec2Input,
    length: f32,
    z: f32,
    #[serde(default)]
    invalid: bool,
}

/// Full vertical field of view shared by the perspective camera and fit framing.
const FOV_Y_DEGREES: f32 = 34.0;

/// Framing distance for a bounding radius, matching the camera projection.
fn frame_distance(width: u32, height: u32, radius: f32, margin: f32) -> f32 {
    let vertical = (FOV_Y_DEGREES * 0.5).to_radians();
    let horizontal = (vertical.tan() * width as f32 / height.max(1) as f32).atan();
    radius / vertical.min(horizontal).sin() * margin
}

/// Z lift of one object in the exploded view; assembled views stay at zero.
fn exploded_view_offset(view: &str, explode: f32, amount: Option<f32>) -> f32 {
    if view == "exploded" {
        explode * amount.unwrap_or(1.)
    } else {
        0.
    }
}

fn hex_rgb(value: &str) -> Option<[u8; 3]> {
    if value.len() != 7 || !value.starts_with('#') {
        return None;
    }
    let rgb = u32::from_str_radix(&value[1..], 16).ok()?;
    Some([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8])
}

fn hex_color(value: &str) -> Option<[f32; 4]> {
    let [red, green, blue] = hex_rgb(value)?;
    Some([
        red as f32 / 255.0,
        green as f32 / 255.0,
        blue as f32 / 255.0,
        1.0,
    ])
}

#[cfg(test)]
#[wasm_bindgen_test::wasm_bindgen_test]
fn fit_refreshes_display_only_when_clearing_focus() {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    let mut renderer = Renderer::new(canvas).unwrap();
    renderer.camera_rig.bounds_center = Vec3::new(1.0, 2.0, 3.0);
    for focused in [false, true] {
        renderer.camera_rig.yaw = -1.0;
        renderer.lighting.ambient.intensity = 0.99;
        if focused {
            renderer.scene.focused_ids.push("previous-focus".into());
        }

        renderer.fit();

        assert_eq!(
            renderer.camera_rig.target,
            renderer.camera_rig.bounds_center
        );
        assert_eq!(renderer.camera_rig.yaw, 0.78);
        assert!(renderer.scene.focused_ids.is_empty());
        assert_eq!(
            renderer.lighting.ambient.intensity,
            if focused { 0.36 } else { 0.99 }
        );
    }
}

#[cfg(test)]
mod lane_d1a_tests {
    use super::*;
    use js_sys::{Array, Float32Array, Object, Reflect};
    use wasm_bindgen_test::*;

    fn test_renderer() -> Renderer {
        let canvas = web_sys::window()
            .unwrap()
            .document()
            .unwrap()
            .create_element("canvas")
            .unwrap()
            .dyn_into::<HtmlCanvasElement>()
            .unwrap();
        let mut renderer = Renderer::new(canvas).unwrap();
        renderer.resize(320, 240);
        renderer
    }

    fn obj<const N: usize>(entries: [(&str, JsValue); N]) -> Object {
        let map = Object::new();
        for (k, v) in entries {
            Reflect::set(&map, &k.into(), &v).unwrap();
        }
        map
    }

    fn arr(items: impl IntoIterator<Item = JsValue>) -> Array {
        items.into_iter().collect()
    }

    fn rect_board(thickness: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> JsValue {
        let pts = arr([(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .into_iter()
            .map(|(x, y)| obj([("x", x.into()), ("y", y.into())]).into()));
        obj([
            ("thickness", thickness.into()),
            (
                "contours",
                arr([obj([("points", pts.into())]).into()]).into(),
            ),
        ])
        .into()
    }

    fn box_body(id: &str, color: &str, min: [f32; 3], max: [f32; 3]) -> JsValue {
        let ([x0, y0, z0], [x1, y1, z1]) = (min, max);
        // Two horizontal quads (bottom -Z, top +Z) plus front/back quads enough for solid bounds/picks.
        #[rustfmt::skip]
        let pos: [f32; 36] = [
            // Top face (+Z)
            x0, y0, z1,  x1, y0, z1,  x1, y1, z1,
            x0, y0, z1,  x1, y1, z1,  x0, y1, z1,
            // Bottom face (+Z normal kept simple for ray/pick coverage)
            x0, y0, z0,  x1, y1, z0,  x1, y0, z0,
            x0, y0, z0,  x0, y1, z0,  x1, y1, z0,
        ];
        #[rustfmt::skip]
        let norm: [f32; 36] = [
            0., 0., 1.,  0., 0., 1.,  0., 0., 1.,
            0., 0., 1.,  0., 0., 1.,  0., 0., 1.,
            0., 0., -1., 0., 0., -1., 0., 0., -1.,
            0., 0., -1., 0., 0., -1., 0., 0., -1.,
        ];
        let mesh = obj([
            ("positions", Float32Array::from(pos.as_slice()).into()),
            ("normals", Float32Array::from(norm.as_slice()).into()),
        ]);
        obj([
            ("id", id.into()),
            ("name", id.into()),
            ("color", color.into()),
            ("mesh", mesh.into()),
        ])
        .into()
    }

    #[wasm_bindgen_test]
    fn two_half_scene_applies_transforms_and_toggles_companion_visibility() {
        let mut renderer = test_renderer();
        let half_transform: [f32; 16] = [
            1., 0., 0., 0., //
            0., 1., 0., 0., //
            0., 0., 1., 0., //
            120., 15., 0., 1.,
        ];
        let mirrored_transform: [f32; 16] = [
            -1., 0., 0., 0., //
            0., 1., 0., 0., //
            0., 0., 1., 0., //
            -80., 0., 0., 1.,
        ];

        let primary_body = box_body("top-shell", "#4a6572", [-20., -15., 0.], [20., 15., 6.]);
        let right_body = box_body("top-shell", "#4a6572", [-20., -15., 0.], [20., 15., 6.]);
        let flipped_body = box_body("top-shell", "#4a6572", [-10., -10., 0.], [10., 10., 4.]);

        let right_half = obj([
            ("halfId", "right".into()),
            (
                "transform",
                Float32Array::from(half_transform.as_slice()).into(),
            ),
            ("board", rect_board(1.6, -20., -15., 20., 15.)),
            ("bodies", arr([right_body]).into()),
        ]);
        let mirrored_half = obj([
            ("halfId", "mirror".into()),
            ("mirrored", JsValue::TRUE),
            (
                "transform",
                Float32Array::from(mirrored_transform.as_slice()).into(),
            ),
            ("board", rect_board(1.6, -10., -10., 10., 10.)),
            ("bodies", arr([flipped_body]).into()),
        ]);
        let scene = obj([
            ("revision", 1.into()),
            ("theme", "dark".into()),
            ("view", "assembled".into()),
            ("board", rect_board(1.6, -20., -15., 20., 15.)),
            ("bodies", arr([primary_body]).into()),
            (
                "halves",
                arr([right_half.into(), mirrored_half.into()]).into(),
            ),
        ]);
        assert!(renderer.set_scene(scene.into()).unwrap());

        let right_shell = renderer
            .scene
            .objects
            .iter()
            .find(|o| o.id == "half:right:top-shell")
            .expect("companion shell must use half-scoped identity");
        let transformed_pt =
            (right_shell.world_transform() * Vec3::new(0., 0., 0.).extend(1.)).truncate();
        assert!((transformed_pt.x - 120.0).abs() < 1e-4);
        assert!((transformed_pt.y - 15.0).abs() < 1e-4);

        // Mirrored half with negative-det transform flips winding so outward Z+ normal stays positive.
        let mirrored_shell = renderer
            .scene
            .objects
            .iter()
            .find(|o| o.id == "half:mirror:top-shell")
            .expect("mirrored half shell present");
        let tri = mirrored_shell.triangles()[0];
        let edge1 = (mirrored_shell.world_transform() * (tri[1] - tri[0]).extend(0.)).truncate();
        let edge2 = (mirrored_shell.world_transform() * (tri[2] - tri[0]).extend(0.)).truncate();
        assert!(
            edge1.cross(edge2).z > 0.0,
            "reflected winding must remain outward-CCW in world space"
        );

        // Toggling showCompanionHalf hides companion halves while preserving primary board/shell.
        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("showCompanionHalf", JsValue::FALSE),
                ])
                .into(),
            )
            .unwrap();
        assert!(
            renderer
                .scene
                .objects
                .iter()
                .find(|o| o.id == "top-shell")
                .unwrap()
                .visible
        );
        assert!(
            !renderer
                .scene
                .objects
                .iter()
                .find(|o| o.id == "half:right:top-shell")
                .unwrap()
                .visible
        );
        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("showCompanionHalf", JsValue::TRUE),
                ])
                .into(),
            )
            .unwrap();
        assert!(
            renderer
                .scene
                .objects
                .iter()
                .find(|o| o.id == "half:right:top-shell")
                .unwrap()
                .visible
        );
        renderer.render().unwrap();
    }

    #[wasm_bindgen_test]
    fn translucent_assembly_keeps_hardware_opaque_cleans_shadows_and_orders_batches() {
        let mut renderer = test_renderer();
        let mut bodies = vec![
            box_body("bottom-shell", "#556677", [-40., -20., -4.], [40., 20., 0.]),
            box_body("plate", "#778899", [-38., -18., 3.], [38., 18., 4.5]),
            // Enclosing skirt makes AABB center Z=4.0 coincide near plate center Z=3.75!
            box_body("top-shell", "#99aabb", [-42., -22., -2.], [42., 22., 10.]),
            // Opaque hardware parts: controller, connector, port insert.
            box_body("U1", "#22aa55", [-10., -5., -2.], [10., 5., 1.]),
            box_body("J1", "#ddaa22", [20., -4., -2.], [30., 4., 1.]),
            box_body("port-insert:usb", "#cc6633", [36., -4., 0.], [42., 4., 4.]),
        ];
        // Four switches share material/stack so batching merges them into ONE MeshBatch!
        for (i, (x, y)) in [(-25., 0.), (-10., 5.), (5., -5.), (22., 0.)]
            .into_iter()
            .enumerate()
        {
            bodies.push(box_body(
                &format!("SW{}", i + 1),
                "#334455",
                [x - 3., y - 3., 4.5],
                [x + 3., y + 3., 9.5],
            ));
        }

        let roles = obj([
            ("bottom-shell", "bottom-shell".into()),
            ("plate", "plate".into()),
            ("top-shell", "top-shell".into()),
            ("U1", "controller".into()),
            ("J1", "connector".into()),
            ("port-insert:usb", "port".into()),
            ("SW1", "switch".into()),
            ("SW2", "switch".into()),
            ("SW3", "switch".into()),
            ("SW4", "switch".into()),
        ]);
        let scene = obj([
            ("revision", 1.into()),
            ("theme", "dark".into()),
            ("view", "assembled".into()),
            ("board", rect_board(1.6, -38., -18., 38., 18.)),
            ("bodies", arr(bodies).into()),
            ("assemblyRoles", roles.into()),
        ]);
        assert!(renderer.set_scene(scene.into()).unwrap());
        assert_eq!(
            renderer.scene.batches.len(),
            1,
            "four matching switches must batch into one MeshBatch"
        );

        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("translucentAssembly", JsValue::TRUE),
                ])
                .into(),
            )
            .unwrap();

        fn obj_by_id<'a>(r: &'a Renderer, id: &str) -> &'a RenderObject {
            r.scene
                .objects
                .iter()
                .find(|o| o.id == id)
                .unwrap_or_else(|| panic!("missing object {id}"))
        }
        for id in ["bottom-shell", "pcb", "plate", "top-shell"] {
            let item = obj_by_id(&renderer, id);
            assert!(
                item.object.material.physical.is_transparent,
                "{id} must be translucent"
            );
            assert!(
                item.object.material.physical.albedo.a < 255,
                "{id} alpha < 255"
            );
            assert_eq!(
                item.object.material.physical.render_states.write_mask,
                three_d::WriteMask::COLOR
            );
        }
        assert!(
            renderer.scene.batches[0]
                .render_object
                .object
                .material
                .physical
                .is_transparent,
            "batched switches must render translucently"
        );
        for id in ["U1", "J1", "port-insert:usb"] {
            let item = obj_by_id(&renderer, id);
            assert!(
                !item.object.material.physical.is_transparent,
                "{id} must stay opaque"
            );
            assert_eq!(
                item.object.material.physical.albedo.a, 255,
                "{id} alpha == 255"
            );
            assert_eq!(
                item.object.material.physical.render_states.write_mask,
                three_d::WriteMask::COLOR_AND_DEPTH
            );
        }

        // Verify translucent depth ordering from top-down vs bottom-up camera views.
        let top_cam = Vec3::new(0., -40., 120.);
        let top_dir = (Vec3::new(0., 0., 0.) - top_cam).normalize();
        assert_eq!(
            render::cmp_translucent_order(
                top_cam,
                top_dir,
                "assembled",
                None,
                &renderer.scene.assembly_roles,
                obj_by_id(&renderer, "bottom-shell"),
                obj_by_id(&renderer, "top-shell"),
            ),
            std::cmp::Ordering::Less,
            "bottom-shell must draw before enclosing top-shell when viewed from above"
        );
        assert_eq!(
            render::cmp_translucent_order(
                top_cam,
                top_dir,
                "assembled",
                None,
                &renderer.scene.assembly_roles,
                obj_by_id(&renderer, "plate"),
                obj_by_id(&renderer, "top-shell"),
            ),
            std::cmp::Ordering::Less,
            "enclosed plate must draw before enclosing top-shell when viewed from above"
        );
        let bot_cam = Vec3::new(0., -40., -120.);
        let bot_dir = (Vec3::new(0., 0., 0.) - bot_cam).normalize();
        assert_eq!(
            render::cmp_translucent_order(
                bot_cam,
                bot_dir,
                "assembled",
                None,
                &renderer.scene.assembly_roles,
                obj_by_id(&renderer, "top-shell"),
                obj_by_id(&renderer, "bottom-shell"),
            ),
            std::cmp::Ordering::Less,
            "top-shell must draw before bottom-shell when viewed from below"
        );

        // Render updates batched translucent member order cleanly, and round-trips to opaque.
        renderer.render().unwrap();
        assert!(renderer.scene.batches[0].render_object.visible);

        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("translucentAssembly", JsValue::FALSE),
                ])
                .into(),
            )
            .unwrap();
        assert!(
            !obj_by_id(&renderer, "top-shell")
                .object
                .material
                .physical
                .is_transparent
        );
        assert!(
            !renderer.scene.batches[0]
                .render_object
                .object
                .material
                .physical
                .is_transparent
        );
        assert_eq!(
            obj_by_id(&renderer, "top-shell")
                .object
                .material
                .physical
                .render_states
                .write_mask,
            three_d::WriteMask::COLOR_AND_DEPTH
        );
    }

    #[wasm_bindgen_test]
    fn edit_handles_win_picking_over_translucent_and_proxy_geometry() {
        let mut renderer = test_renderer();
        // Translucent top shell sits ABOVE handle (`z = +8` vs handle `z = +1`).
        let shell = box_body("top-shell", "#667788", [-30., -20., 7.], [30., 20., 9.]);
        let scene = obj([
            ("revision", 1.into()),
            ("theme", "dark".into()),
            ("view", "assembled".into()),
            ("board", rect_board(1.6, -30., -20., 30., 20.)),
            ("bodies", arr([shell]).into()),
        ]);
        assert!(renderer.set_scene(scene.into()).unwrap());
        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("translucentAssembly", JsValue::TRUE),
                ])
                .into(),
            )
            .unwrap();
        renderer.view("top");

        // Closer proxy sitting directly in front of the handle (`z = +11..+13`).
        let proxy = box_body(
            "live-proxy:mount:m1",
            "#ffaa00",
            [-8., -8., 11.],
            [8., 8., 13.],
        );
        let live_frame = obj([
            ("ids", arr([]).into()),
            ("matrices", Float32Array::new_with_length(0).into()),
            ("proxies", arr([proxy]).into()),
        ]);
        renderer.set_live_preview(live_frame.into()).unwrap();

        let handle = obj([
            ("id", "mount:m1".into()),
            ("at", obj([("x", 0.0.into()), ("y", 0.0.into())]).into()),
            (
                "tangent",
                obj([("x", 1.0.into()), ("y", 0.0.into())]).into(),
            ),
            ("normal", obj([("x", 0.0.into()), ("y", 1.0.into())]).into()),
            ("length", 6.0.into()),
            ("z", 1.0.into()),
        ]);
        renderer.set_handles(arr([handle.into()]).into()).unwrap();
        renderer.render().unwrap();

        let projected = renderer.project_points(&[0.0, 0.0, 1.0]).to_vec();
        assert_eq!(projected[2], 1.0);
        assert_eq!(
            renderer.pick(projected[0], projected[1]).as_deref(),
            Some("mount:m1"),
            "edit handle must win picking over nearer translucent shell and proxy geometry"
        );

        // Removing the handle leaves the proxy non-pickable (hits shell instead of proxy).
        renderer.set_handles(arr([]).into()).unwrap();
        assert_eq!(
            renderer.pick(projected[0], projected[1]).as_deref(),
            Some("top-shell"),
            "proxies must never intercept picks when no handle is under the cursor"
        );
    }

    #[wasm_bindgen_test]
    fn renderer_camera_pose_snapshot_and_restore_round_trips() {
        let mut renderer = test_renderer();
        let scene = obj([
            ("revision", 1.into()),
            ("theme", "dark".into()),
            ("view", "assembled".into()),
            ("board", rect_board(1.6, -30., -20., 30., 20.)),
        ]);
        assert!(renderer.set_scene(scene.into()).unwrap());

        renderer.view("pose:14.5,-6.25,1.75,0.42,0.68,175.0,34.0");
        let snapshot = renderer.camera_pose();
        assert_eq!(snapshot.len(), 7);

        renderer.view("top");
        renderer.zoom(0.65);
        assert_ne!(renderer.camera_pose(), snapshot);

        renderer.view(&format!(
            "pose:{},{},{},{},{},{},{}",
            snapshot[0],
            snapshot[1],
            snapshot[2],
            snapshot[3],
            snapshot[4],
            snapshot[5],
            snapshot[6]
        ));
        let restored = renderer.camera_pose();
        for (idx, (&a, &b)) in snapshot.iter().zip(&restored).enumerate() {
            assert!((a - b).abs() < 1e-4, "pose component {idx}: {a} != {b}");
        }
    }
}
