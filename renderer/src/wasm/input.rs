use super::*;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct SceneInput {
    pub(super) revision: u64,
    pub(super) theme: String,
    pub(super) board_style: String,
    pub(super) view: String,
    pub(super) selected_layer: String,
    pub(super) keep_camera: bool,
    pub(super) hidden: Vec<String>,
    pub(super) board: Option<BoardInput>,
    pub(super) mesh_templates: Vec<MeshTemplateInput>,
    pub(super) models: Vec<LoadedModelInput>,
    pub(super) packed_template_models: Option<PackedTemplateItemsInput>,
    pub(super) bodies: Vec<BodyInput>,
    pub(super) packed_template_bodies: Option<PackedTemplateItemsInput>,
    pub(super) module_bodies: Vec<ModuleBodyInput>,
    pub(super) mechanical_stack: Vec<StackLayerInput>,
    pub(super) battery: Option<BatteryInput>,
    pub(super) reference: Option<ReferenceInput>,
    pub(super) legend_atlas: Option<LegendAtlasInput>,
    pub(super) legend_decals: Option<LegendDecalsInput>,
    pub(super) assembly_roles: std::collections::HashMap<String, String>,
    pub(super) halves: Vec<SceneHalfInput>,
}

/// Companion half payload inside a multi-half `SceneInput` with an explicit
/// `half_id`, 4x4 column-major transform, and per-half scene objects.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct SceneHalfInput {
    pub(super) half_id: String,
    #[serde(deserialize_with = "optional_float_buffer")]
    pub(super) transform: Option<Vec<f32>>,
    pub(super) mirrored: bool,
    pub(super) theme: String,
    pub(super) board_style: String,
    pub(super) view: String,
    pub(super) selected_layer: String,
    pub(super) keep_camera: bool,
    pub(super) hidden: Vec<String>,
    pub(super) board: Option<BoardInput>,
    pub(super) mesh_templates: Vec<MeshTemplateInput>,
    pub(super) models: Vec<LoadedModelInput>,
    pub(super) packed_template_models: Option<PackedTemplateItemsInput>,
    pub(super) bodies: Vec<BodyInput>,
    pub(super) packed_template_bodies: Option<PackedTemplateItemsInput>,
    pub(super) module_bodies: Vec<ModuleBodyInput>,
    pub(super) mechanical_stack: Vec<StackLayerInput>,
    pub(super) battery: Option<BatteryInput>,
    pub(super) reference: Option<ReferenceInput>,
    pub(super) legend_atlas: Option<LegendAtlasInput>,
    pub(super) legend_decals: Option<LegendDecalsInput>,
    pub(super) assembly_roles: std::collections::HashMap<String, String>,
}

impl SceneHalfInput {
    pub(super) fn into_scene_input(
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
pub(super) struct MeshTemplateInput {
    pub(super) id: u32,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) positions: Vec<f32>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) normals: Vec<f32>,
    #[serde(deserialize_with = "optional_float_buffer")]
    pub(super) colors: Option<Vec<f32>>,
    #[serde(deserialize_with = "optional_float_buffer")]
    pub(super) lines: Option<Vec<f32>>,
    #[serde(default)]
    pub(super) geometry_hash: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct BodyPatchInput {
    pub(super) revision: u64,
    pub(super) theme: String,
    pub(super) view: String,
    pub(super) selected_layer: String,
    pub(super) hidden: Vec<String>,
    pub(super) remove_ids: Vec<String>,
    pub(super) upsert_bodies: Vec<BodyInput>,
    pub(super) mechanical_stack: Vec<StackLayerInput>,
    pub(super) pcb_z_shift: Option<f32>,
    pub(super) legend_atlas: Option<LegendAtlasInput>,
    pub(super) legend_decals: Option<LegendDecalsInput>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct MeshInput {
    #[serde(default)]
    pub(super) template_id: Option<u32>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) positions: Vec<f32>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) normals: Vec<f32>,
    #[serde(deserialize_with = "optional_float_buffer")]
    pub(super) colors: Option<Vec<f32>>,
    /// Host-forwarded geometry hash (coordinator Pass XD): when present,
    /// scene upload reuses it instead of re-hashing every float.
    #[serde(default)]
    pub(super) geometry_hash: Option<u64>,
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

pub(super) trait TypedBuffer: Sized + serde::de::DeserializeOwned {
    type Array: JsCast;
    const KIND: &'static str;
    fn buffer(array: &Self::Array) -> js_sys::ArrayBuffer;
    fn to_vec(array: &Self::Array) -> Vec<Self>;
}

macro_rules! impl_typed_buffer {
    ($ty:ty, $arr:ty, $kind:literal) => {
        impl TypedBuffer for $ty {
            type Array = $arr;
            const KIND: &'static str = $kind;
            fn buffer(array: &Self::Array) -> js_sys::ArrayBuffer {
                array.buffer()
            }
            fn to_vec(array: &Self::Array) -> Vec<Self> {
                array.to_vec()
            }
        }
    };
}

impl_typed_buffer!(f32, Float32Array, "Float32Array");
impl_typed_buffer!(u32, js_sys::Uint32Array, "Uint32Array");
impl_typed_buffer!(u8, js_sys::Uint8Array, "Uint8Array");

fn read_typed_buffer<T: TypedBuffer>(value: JsValue) -> Result<Vec<T>, String> {
    if value.is_instance_of::<T::Array>() {
        let array = value.unchecked_into::<T::Array>();
        check_buffer_not_detached(&T::buffer(&array), T::KIND)?;
        Ok(T::to_vec(&array))
    } else {
        serde_wasm_bindgen::from_value(value).map_err(|error| error.to_string())
    }
}

pub(super) fn typed_buffer<'de, T: TypedBuffer, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Vec<T>, D::Error> {
    let value: JsValue = serde_wasm_bindgen::preserve::deserialize(de)?;
    read_typed_buffer(value).map_err(serde::de::Error::custom)
}

pub(super) use typed_buffer as float_buffer;

fn optional_float_buffer<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<Vec<f32>>, D::Error> {
    let value: JsValue = serde_wasm_bindgen::preserve::deserialize(de)?;
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    read_typed_buffer::<f32>(value)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Vec2Input {
    pub(super) x: f32,
    pub(super) y: f32,
}

fn point_ring<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<[f32; 2]>, D::Error> {
    let value: JsValue = serde_wasm_bindgen::preserve::deserialize(de)?;
    // Already-packed Float32Array from host avoids JS-side object iteration;
    // otherwise pack ordinary point arrays on the JS side so they cross in one buffer,
    // keeping serde's defaults and type checks for other accepted representations.
    let packed = value
        .dyn_ref::<Float32Array>()
        .cloned()
        .or_else(|| pack_point_ring(&value).ok().flatten());
    if let Some(packed) = packed {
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

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Vec3Input {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) z: f32,
}

/// Right-handed rigid frame locating a battery cell's local plane in world
/// coordinates, mirroring the model's `Pose3` wire shape.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Pose3Input {
    pub(super) origin: Vec3Input,
    pub(super) x_axis: Vec3Input,
    pub(super) y_axis: Vec3Input,
    pub(super) z_axis: Vec3Input,
}

impl Pose3Input {
    /// A pose is only usable when it represents a finite, right-handed
    /// orthonormal basis; malformed packets fall back to horizontal placement.
    pub(super) fn is_valid_rigid(&self) -> bool {
        const TOLERANCE: f32 = 1e-3;
        if ![self.origin, self.x_axis, self.y_axis, self.z_axis]
            .iter()
            .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
        {
            return false;
        }
        let dot = |a: Vec3Input, b: Vec3Input| a.x * b.x + a.y * b.y + a.z * b.z;
        for axis in [self.x_axis, self.y_axis, self.z_axis] {
            let len = dot(axis, axis).sqrt();
            if !len.is_finite() || (len - 1.0).abs() > TOLERANCE {
                return false;
            }
        }
        if dot(self.x_axis, self.y_axis).abs() > TOLERANCE
            || dot(self.y_axis, self.z_axis).abs() > TOLERANCE
            || dot(self.z_axis, self.x_axis).abs() > TOLERANCE
        {
            return false;
        }
        let cross_xy = Vec3Input {
            x: self.x_axis.y * self.y_axis.z - self.x_axis.z * self.y_axis.y,
            y: self.x_axis.z * self.y_axis.x - self.x_axis.x * self.y_axis.z,
            z: self.x_axis.x * self.y_axis.y - self.x_axis.y * self.y_axis.x,
        };
        (dot(cross_xy, self.z_axis) - 1.0).abs() <= TOLERANCE
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct PoseInput {
    pub(super) at: Vec2Input,
    pub(super) rotation: f32,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct ContourInput {
    #[serde(deserialize_with = "point_ring")]
    pub(super) points: Vec<[f32; 2]>,
    pub(super) hole: bool,
}

impl ContourInput {
    pub(super) fn as_board_contour(&self) -> BoardContour<'_> {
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
pub(super) struct LivePreviewInput {
    pub(super) ids: Vec<String>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) matrices: Vec<f32>,
    pub(super) board_outline: Option<TransientBoardOutlineInput>,
    pub(super) highlights: Vec<LiveHighlightInput>,
    pub(super) proxies: Option<Vec<LiveProxyInput>>,
}

/// Per-object live tint override; `color` is `[r, g, b, a]` in `0.0..=1.0`,
/// resolved by the host from theme tokens and crossed as a `Float32Array`.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct LiveHighlightInput {
    pub(super) id: String,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) color: Vec<f32>,
}

/// One transient proxy mesh (same typed-buffer shape as a scene body),
/// posed thereafter through the frame's `ids`/`matrices` like any object.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct LiveProxyInput {
    pub(super) id: String,
    pub(super) color: Option<String>,
    pub(super) explosion_group: Option<String>,
    pub(super) explosion_layer: Option<String>,
    pub(super) mesh: MeshInput,
    #[serde(deserialize_with = "optional_float_buffer")]
    pub(super) lines: Option<Vec<f32>>,
}

/// Contours for a transient board body. Thickness, placement and drills come
/// from the accepted scene (`BoardBaseContext`); `keep_holes` keeps its drills,
/// which only stay valid while no part moved.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct TransientBoardOutlineInput {
    pub(super) contours: Vec<ContourInput>,
    pub(super) keep_holes: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct SurfaceInput {
    pub(super) layer: String,
    #[serde(deserialize_with = "point_ring")]
    pub(super) points: Vec<[f32; 2]>,
    pub(super) width: f32,
    pub(super) filled: bool,
    pub(super) text: String,
    pub(super) rotation: f32,
    pub(super) text_size: f32,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct PcbModelInput {
    pub(super) id: String,
    pub(super) reference: String,
    pub(super) path: String,
    pub(super) pose: PoseInput,
    pub(super) side: String,
    pub(super) offset: Vec3Input,
    pub(super) rotation: Vec3Input,
    pub(super) scale: Vec3Input,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct PackedBoardModelsInput {
    pub(super) count: u32,
    pub(super) ids: String,
    pub(super) references: String,
    pub(super) path_table: Vec<String>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) path_indices: Vec<u32>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) sides: Vec<u8>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) transforms: Vec<f32>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct PackedTemplateItemsInput {
    pub(super) count: u32,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) slots: Vec<u32>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) template_ids: Vec<u32>,
    pub(super) ids: String,
    pub(super) names: String,
    pub(super) color_table: Vec<String>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) color_indices: Vec<u32>,
    pub(super) explosion_group_table: Vec<String>,
    #[serde(deserialize_with = "typed_buffer")]
    pub(super) explosion_group_indices: Vec<u32>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct BoardInput {
    pub(super) revision: u64,
    pub(super) thickness: f32,
    pub(super) contours: Vec<ContourInput>,
    pub(super) surfaces: Vec<SurfaceInput>,
    #[serde(deserialize_with = "point_rings")]
    pub(super) holes: Vec<Vec<[f32; 2]>>,
    pub(super) models: Vec<PcbModelInput>,
    pub(super) packed_models: Option<PackedBoardModelsInput>,
    pub(super) prebuilt: Option<PrebuiltBoardInput>,
}

#[derive(Deserialize)]
pub(super) struct PrebuiltBoardInput {
    pub(super) key: String,
    #[serde(with = "serde_wasm_bindgen::preserve")]
    pub(super) buffer: js_sys::ArrayBuffer,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct LoadedModelInput {
    pub(super) id: String,
    pub(super) mesh: MeshInput,
    #[serde(deserialize_with = "optional_float_buffer")]
    pub(super) lines: Option<Vec<f32>>,
    pub(super) retain: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct BodyInput {
    pub(super) color: Option<String>,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) explosion_group: Option<String>,
    pub(super) mesh: MeshInput,
    #[serde(deserialize_with = "optional_float_buffer")]
    pub(super) lines: Option<Vec<f32>>,
    #[serde(deserialize_with = "optional_float_buffer")]
    pub(super) edge_starts: Option<Vec<f32>>,
    #[serde(deserialize_with = "optional_float_buffer")]
    pub(super) edge_ends: Option<Vec<f32>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct ModuleBodyInput {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) z: f32,
    pub(super) thickness: f32,
    pub(super) contours: Vec<ContourInput>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct BatteryInput {
    pub(super) at: Vec2Input,
    pub(super) size: Vec3Input,
    pub(super) cable_exit: Vec2Input,
    pub(super) angle_deg: f32,
    /// Runtime 3D pose for sloped placements; absent for flat cells.
    #[serde(default)]
    pub(super) pose: Option<Pose3Input>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct ReferenceInput {
    pub(super) pose: PoseInput,
    pub(super) elevation: f32,
}

#[derive(Clone)]
pub(super) struct BodyPlacement {
    pub(super) name: String,
    pub(super) explosion_group: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct ModelPlacement {
    pub(super) row_id: String,
    // Exact matrix bits for the board-local positions, inverse-transpose
    // normals and lines already baked into this object (the board placement
    // stays in `base_transform`).
    pub(super) transform: [[u32; 4]; 4],
    pub(super) color: [u8; 4],
}

#[derive(Deserialize)]
pub(super) struct HandleInput {
    pub(super) id: String,
    pub(super) at: Vec2Input,
    pub(super) tangent: Vec2Input,
    pub(super) normal: Vec2Input,
    pub(super) length: f32,
    pub(super) z: f32,
    #[serde(default)]
    pub(super) invalid: bool,
}
