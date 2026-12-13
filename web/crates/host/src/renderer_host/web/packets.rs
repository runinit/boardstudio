#[path = "packets/legend_atlas.rs"]
mod legend_atlas;

pub(super) use legend_atlas::font_ready as legend_font_ready;

use super::super::{
    CaseBoardSource, CaseSceneBase, LivePreviewBuffers, SceneMeshBuffers, SceneMeshEntry, Status,
    body_patch::BodyPatch, parse_css_color,
};
use crate::dom::js_error;
use boardstudio_model::model::{PcbModel, Pose2, Side, Vec2};
use boardstudio_model::scope::Scope;
use js_sys::{Array, Float32Array, Function, JSON, Object, Reflect, Uint8Array, Uint32Array};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Event, EventTarget, HtmlCanvasElement, ResizeObserver, Window};

pub(super) type Callback = Closure<dyn FnMut(Event)>;
pub(super) type Observer = (ResizeObserver, Closure<dyn FnMut()>);
pub(super) type Frame = Closure<dyn FnMut()>;
pub(super) type SavedScene = (Value, SceneMeshBuffers, u64);

pub(super) const PACKETS: [&str; 4] = ["setScene", "setState", "setHandles", "setLivePreview"];

pub(super) struct Listener(
    pub(super) EventTarget,
    pub(super) &'static str,
    pub(super) Callback,
);

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self
            .0
            .remove_event_listener_with_callback(self.1, self.2.as_ref().unchecked_ref());
    }
}

pub(super) struct Canvas {
    pub(super) element: HtmlCanvasElement,
    pub(super) window: Window,
    pub(super) constructor: Function,
    pub(super) renderer: RefCell<JsValue>,
    pub(super) status: RefCell<Status>,
    // Rebuild typed scene packets from Rust on context restoration. Slot zero
    // keeps legacy meshless submissions, followed by state, handles and preview.
    pub(super) saved_scene_source: RefCell<Option<SavedScene>>,
    pub(super) packets: RefCell<[Option<JsValue>; 4]>,
    pub(super) scene_base_valid: Cell<bool>,
    // Last live-preview `proxies` array sent this gesture, re-attached to the
    // saved replay packet when pose-only wire frames omit it (renderer retains
    // the upload), so context restoration still replays a self-contained frame.
    pub(super) live_proxies: RefCell<Option<JsValue>>,
    // Pointer identity of the last uploaded proxy buffers (positions/normals
    // data pointers plus ids). Move frames whose proxies are pointer-identical
    // omit `"proxies"` from the wire packet so GPU buffers are reused with
    // zero TypedArray copies. Cleared wherever `live_proxies` is.
    pub(super) live_proxy_ptrs: RefCell<Vec<LiveProxyIdentity>>,
    // Bumped on every (re-)acquire; only the `RendererPageHost` holding the
    // current lease may drive, park or dispose this canvas.
    pub(super) lease: Cell<u64>,
    // Per-mount caller sequence guard (resets on warm reattach).
    pub(super) sequence: Cell<u64>,
    // Strictly monotonic revision stamped for the underlying WASM `Renderer` across warm reattaches.
    pub(super) renderer_sequence: Cell<u64>,
    // Identity of the last accepted scene uploaded to this `Renderer`.
    pub(super) scene_key: RefCell<Option<String>>,
    // Physical owner of the Case scene currently on this canvas, plus whether
    // its PCB was complete when uploaded (so draft/incomplete Case mounts still
    // reuse the parked WebGL2 context + compiled shaders on the next mount
    // without falsely deferring PCB updates or locking an incomplete camera).
    pub(super) case_scope: RefCell<Option<Scope>>,
    pub(super) case_pcb_ready: Cell<bool>,
    pub(super) disposed: Cell<bool>,
    pub(super) parked: Cell<bool>,
    pub(super) lost: Cell<bool>,
    pub(super) submissions: Cell<u32>,
    // Accepted full scenes and patches under the current lease.
    pub(super) scene_submissions: Cell<u32>,
    pub(super) body_patches: Cell<u32>,
    pub(super) frame: Cell<Option<i32>>,
    pub(super) frame_callback: RefCell<Option<Frame>>,
    pub(super) observer: RefCell<Option<Observer>>,
    pub(super) listeners: RefCell<Vec<Listener>>,
    pub(super) dpr: RefCell<Option<Listener>>,
    pub(super) last_css_size: Cell<(f64, f64)>,
    /// Last interactive-camera state sent to the renderer. The renderer drops
    /// 2x2 SSAA while a camera gesture is active, so redundant toggles are
    /// skipped and only the settle frame of `true -> false` schedules a redraw.
    pub(super) interactive: Cell<bool>,
    /// Last coarse-pointer state synced via `setSupersampleEnabled` (`None`
    /// until the renderer method has been called for this renderer object).
    pub(super) coarse_pointer_synced: Cell<Option<bool>>,
    /// Last display state accepted by the pooled renderer. A warm reattach
    /// whose incoming display state matches skips `resetView`'s state wipe
    /// and the redundant `setState`, so warm mounts cost zero state uploads.
    pub(super) last_display_state: RefCell<Option<Value>>,
}

type HighlightColorCache = (String, String, ([f32; 4], [f32; 4]));

thread_local! {
    /// Resolved highlight RGBA keyed on the document element's theme
    /// signature (class + inline style), so `getComputedStyle` runs once
    /// per theme change instead of on every live frame.
    static HIGHLIGHT_COLORS: RefCell<Option<HighlightColorCache>> =
        const { RefCell::new(None) };
}

/// Resolve the live-highlight `--destructive` (red) and `--warning` (amber)
/// theme tokens to RGBA for the current theme, so tint colours always come
/// from `web/tailwind.css` and never from a literal in Rust.
pub(super) fn highlight_colors() -> Result<([f32; 4], [f32; 4]), String> {
    let window = web_sys::window().ok_or("Live highlight theme is unavailable: no window")?;
    let element = window
        .document()
        .and_then(|document| document.document_element())
        .ok_or("Live highlight theme is unavailable: no document element")?;
    // Compare class and inline style separately so the steady-state hit path
    // allocates nothing (no `format!` signature string on every Move frame).
    let class_name = element.class_name();
    let style_attr = element.get_attribute("style").unwrap_or_default();
    if let Some(colors) = HIGHLIGHT_COLORS.with(|cache| {
        cache.borrow().as_ref().and_then(|(class, style, colors)| {
            (*class == class_name && *style == style_attr).then_some(*colors)
        })
    }) {
        return Ok(colors);
    }
    let style = window
        .get_computed_style(&element)
        .map_err(js_error)?
        .ok_or("Live highlight theme is unavailable: no computed style")?;
    let token = |name: &str| -> Result<[f32; 4], String> {
        let value = style.get_property_value(name).map_err(js_error)?;
        parse_css_color(&value).ok_or_else(|| {
            format!("Live highlight theme token {name} has no usable colour (got {value:?})")
        })
    };
    let colors = (token("--destructive")?, token("--warning")?);
    HIGHLIGHT_COLORS.with(|cache| {
        *cache.borrow_mut() = Some((class_name, style_attr, colors));
    });
    Ok(colors)
}

struct MeshJsKeys {
    id: JsValue,
    mesh: JsValue,
    positions: JsValue,
    normals: JsValue,
    colors: JsValue,
    lines: JsValue,
    edge_starts: JsValue,
    edge_ends: JsValue,
    name: JsValue,
    color: JsValue,
    explosion_group: JsValue,
    geometry_hash: JsValue,
    retain: JsValue,
    mesh_templates: JsValue,
    template_id: JsValue,
    bodies: JsValue,
    models: JsValue,
    packed_template_bodies: JsValue,
    packed_template_models: JsValue,
    packed_models: JsValue,
    count: JsValue,
    slots: JsValue,
    template_ids: JsValue,
    ids: JsValue,
    names: JsValue,
    references: JsValue,
    color_table: JsValue,
    color_indices: JsValue,
    explosion_group_table: JsValue,
    explosion_group_indices: JsValue,
    path_table: JsValue,
    path_indices: JsValue,
    sides: JsValue,
    transforms: JsValue,
}

thread_local! {
    static MESH_JS_KEYS: MeshJsKeys = MeshJsKeys {
        id: JsValue::from_str("id"),
        mesh: JsValue::from_str("mesh"),
        positions: JsValue::from_str("positions"),
        normals: JsValue::from_str("normals"),
        colors: JsValue::from_str("colors"),
        lines: JsValue::from_str("lines"),
        edge_starts: JsValue::from_str("edgeStarts"),
        edge_ends: JsValue::from_str("edgeEnds"),
        name: JsValue::from_str("name"),
        color: JsValue::from_str("color"),
        explosion_group: JsValue::from_str("explosionGroup"),
        geometry_hash: JsValue::from_str("geometryHash"),
        retain: JsValue::from_str("retain"),
        mesh_templates: JsValue::from_str("meshTemplates"),
        template_id: JsValue::from_str("templateId"),
        bodies: JsValue::from_str("bodies"),
        models: JsValue::from_str("models"),
        packed_template_bodies: JsValue::from_str("packedTemplateBodies"),
        packed_template_models: JsValue::from_str("packedTemplateModels"),
        packed_models: JsValue::from_str("packedModels"),
        count: JsValue::from_str("count"),
        slots: JsValue::from_str("slots"),
        template_ids: JsValue::from_str("templateIds"),
        ids: JsValue::from_str("ids"),
        names: JsValue::from_str("names"),
        references: JsValue::from_str("references"),
        color_table: JsValue::from_str("colorTable"),
        color_indices: JsValue::from_str("colorIndices"),
        explosion_group_table: JsValue::from_str("explosionGroupTable"),
        explosion_group_indices: JsValue::from_str("explosionGroupIndices"),
        path_table: JsValue::from_str("pathTable"),
        path_indices: JsValue::from_str("pathIndices"),
        sides: JsValue::from_str("sides"),
        transforms: JsValue::from_str("transforms"),
    };
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TemplateBufferKey {
    positions: usize,
    normals: usize,
    colors: Option<usize>,
}

impl TemplateBufferKey {
    fn of(entry: &SceneMeshEntry) -> Self {
        Self {
            positions: Rc::as_ptr(&entry.positions) as *const () as usize,
            normals: Rc::as_ptr(&entry.normals) as *const () as usize,
            colors: entry
                .colors
                .as_ref()
                .map(|colors| Rc::as_ptr(colors) as *const () as usize),
        }
    }
}

struct TemplateScan<'a> {
    key: TemplateBufferKey,
    count: usize,
    first: &'a SceneMeshEntry,
    geometry_hash: Option<u64>,
    all_share_lines: bool,
}

fn same_opt_f32_slice(a: Option<&Rc<[f32]>>, b: Option<&Rc<[f32]>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            Rc::ptr_eq(a, b)
                || (a.len() == b.len()
                    && a.iter()
                        .zip(b.iter())
                        .all(|(lhs, rhs)| lhs.to_bits() == rhs.to_bits()))
        }
        _ => false,
    }
}

fn hash_f32_slice(values: &[f32]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    values.len().hash(&mut hash);
    for chunk in values.chunks(64) {
        let mut bytes = [[0_u8; 4]; 64];
        for (dst, value) in bytes.iter_mut().zip(chunk) {
            *dst = value.to_le_bytes();
        }
        hash.write(bytes[..chunk.len()].as_flattened());
    }
    hash.finish()
}

type MeshBufferCache = HashMap<*const [f32], Float32Array>;
type MeshTemplates = HashMap<TemplateBufferKey, (u32, bool)>;

fn mesh_array(source: &Rc<[f32]>, buffers: Option<&mut MeshBufferCache>) -> Float32Array {
    match buffers {
        Some(buffers) => buffers
            .entry(Rc::as_ptr(source))
            .or_insert_with(|| Float32Array::from(source.as_ref()))
            .clone(),
        None => Float32Array::from(source.as_ref()),
    }
}

fn set_mesh_geometry(
    keys: &MeshJsKeys,
    mesh: &Object,
    entry: &SceneMeshEntry,
    mut typed_array: impl FnMut(&Rc<[f32]>) -> Float32Array,
) -> Result<(), JsValue> {
    Reflect::set(mesh, &keys.positions, &typed_array(&entry.positions))?;
    Reflect::set(mesh, &keys.normals, &typed_array(&entry.normals))?;
    if let Some(colors) = &entry.colors {
        Reflect::set(mesh, &keys.colors, &typed_array(colors))?;
    }
    Ok(())
}

fn mesh_object(
    keys: &MeshJsKeys,
    mesh: &Object,
    entry: &SceneMeshEntry,
    include_lines: bool,
    mut typed_array: impl FnMut(&Rc<[f32]>) -> Float32Array,
) -> Result<JsValue, JsValue> {
    let obj = Object::new();
    Reflect::set(&obj, &keys.id, &JsValue::from_str(&entry.id))?;
    Reflect::set(&obj, &keys.mesh, mesh)?;
    for (key, value) in [
        (&keys.name, &entry.name),
        (&keys.color, &entry.color),
        (&keys.explosion_group, &entry.explosion_group),
    ] {
        if let Some(value) = value {
            Reflect::set(&obj, key, &JsValue::from_str(value))?;
        }
    }
    if include_lines && let Some(lines) = &entry.lines {
        Reflect::set(&obj, &keys.lines, &typed_array(lines))?;
    }
    // Precomputed edges ride beside `mesh` like `lines`, on both full and
    // template-instance bodies: template dedup never drops them, since each
    // instance carries its own halves (case bodies never share templates).
    if let (Some(starts), Some(ends)) = (&entry.edge_starts, &entry.edge_ends) {
        Reflect::set(&obj, &keys.edge_starts, &typed_array(starts))?;
        Reflect::set(&obj, &keys.edge_ends, &typed_array(ends))?;
    }
    Ok(obj.into())
}

fn template_instance_to_js(
    entry: &SceneMeshEntry,
    template_id: u32,
    include_lines: bool,
    mut shared_buffers: Option<&mut HashMap<*const [f32], Float32Array>>,
) -> Result<JsValue, JsValue> {
    MESH_JS_KEYS.with(|keys| {
        let mesh = Object::new();
        Reflect::set(&mesh, &keys.template_id, &JsValue::from(template_id))?;
        mesh_object(keys, &mesh, entry, include_lines, |source| {
            mesh_array(source, shared_buffers.as_deref_mut())
        })
    })
}

pub(super) fn mesh_entry_to_js(
    entry: &SceneMeshEntry,
    geometry_hash: Option<u64>,
    mut model_buffers: Option<&mut HashMap<*const [f32], Float32Array>>,
) -> Result<JsValue, JsValue> {
    let mut typed_array = |source: &Rc<[f32]>| mesh_array(source, model_buffers.as_deref_mut());
    MESH_JS_KEYS.with(|keys| {
        let mesh = Object::new();
        if let Some(hash) = geometry_hash {
            // Forwarded to the renderer's `MeshInput.geometryHash` so upload
            // skips re-hashing every float. Sent as BigInt: a full-range u64
            // does not survive JS f64 numbers.
            Reflect::set(&mesh, &keys.geometry_hash, &JsValue::from(hash))?;
        }
        set_mesh_geometry(keys, &mesh, entry, &mut typed_array)?;
        mesh_object(keys, &mesh, entry, true, typed_array)
    })
}

/// A template instance eligible for packed wire transport: its original index
/// (`slot`) in `bodies`/`models`, its `meshTemplates` id, and the entry.
/// Packed entries carry no per-instance `lines` or precomputed edges; the
/// renderer recovers the exact combined `scene_order` by interleaving `slots`
/// with the sparse `bodies`/`models` array (`total = count + sparse.length`).
struct PackableTemplate<'a> {
    slot: u32,
    template_id: u32,
    entry: &'a SceneMeshEntry,
}

/// Pure `packedTemplateBodies` / `packedTemplateModels` payload (see the locked
/// Wave 6 wire contract in `docs/plans/perf-scale-and-legends/plan.md`).
struct PackedTemplates {
    count: u32,
    slots: Vec<u32>,
    template_ids: Vec<u32>,
    ids: String,
    names: String,
    color_table: Vec<String>,
    color_indices: Vec<u32>,
    explosion_group_table: Vec<String>,
    explosion_group_indices: Vec<u32>,
}

/// The `meshTemplates` id for `entry` when it is eligible for packed wire
/// transport: it matched a template, carries no per-instance `lines` (either
/// it has none or the template owns them), has no precomputed edges, and has
/// no NUL byte in the `\0`-joined `id`/`name` strings.
fn packable_template_id(entry: &SceneMeshEntry, templates_by_key: &MeshTemplates) -> Option<u32> {
    let (template_id, template_owns_lines) = templates_by_key.get(&TemplateBufferKey::of(entry))?;
    if entry.lines.is_some() && !template_owns_lines {
        return None;
    }
    if entry.edge_starts.is_some() || entry.edge_ends.is_some() {
        return None;
    }
    if entry.id.contains('\0')
        || entry
            .name
            .as_deref()
            .is_some_and(|name| name.contains('\0'))
    {
        return None;
    }
    Some(*template_id)
}

fn collect_packable<'a>(
    entries: &'a [SceneMeshEntry],
    retained: &[bool],
    templates: &MeshTemplates,
) -> Vec<PackableTemplate<'a>> {
    let mut packed: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|(index, _)| retained.get(*index) != Some(&true))
        .filter_map(|(index, entry)| {
            Some(PackableTemplate {
                slot: index as u32,
                template_id: packable_template_id(entry, templates)?,
                entry,
            })
        })
        .collect();
    if packed.len() < 2 {
        packed.clear();
    }
    packed
}

fn intern_table_string<'a>(
    table: &mut Vec<String>,
    index: &mut HashMap<&'a str, u32>,
    value: &'a str,
) -> u32 {
    match index.get(value) {
        Some(found) => *found,
        None => {
            let next = table.len() as u32;
            table.push(value.to_owned());
            index.insert(value, next);
            next
        }
    }
}

fn pack_templates(packed: &[PackableTemplate<'_>]) -> PackedTemplates {
    let mut color_table = Vec::new();
    let mut color_index = HashMap::new();
    let mut explosion_group_table = Vec::new();
    let mut explosion_group_index = HashMap::new();
    let mut color_indices = Vec::with_capacity(packed.len());
    let mut explosion_group_indices = Vec::with_capacity(packed.len());
    for item in packed {
        color_indices.push(item.entry.color.as_deref().map_or(u32::MAX, |color| {
            intern_table_string(&mut color_table, &mut color_index, color)
        }));
        explosion_group_indices.push(item.entry.explosion_group.as_deref().map_or(
            u32::MAX,
            |group| {
                intern_table_string(
                    &mut explosion_group_table,
                    &mut explosion_group_index,
                    group,
                )
            },
        ));
    }
    PackedTemplates {
        count: packed.len() as u32,
        slots: packed.iter().map(|item| item.slot).collect(),
        template_ids: packed.iter().map(|item| item.template_id).collect(),
        ids: packed
            .iter()
            .map(|item| item.entry.id.as_str())
            .collect::<Vec<_>>()
            .join("\0"),
        names: packed
            .iter()
            .map(|item| item.entry.name.as_deref().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\0"),
        color_table,
        color_indices,
        explosion_group_table,
        explosion_group_indices,
    }
}

fn packed_templates_to_js(keys: &MeshJsKeys, packed: &PackedTemplates) -> Result<JsValue, JsValue> {
    let object = Object::new();
    Reflect::set(&object, &keys.count, &JsValue::from(packed.count))?;
    Reflect::set(
        &object,
        &keys.slots,
        &Uint32Array::from(packed.slots.as_slice()),
    )?;
    Reflect::set(
        &object,
        &keys.template_ids,
        &Uint32Array::from(packed.template_ids.as_slice()),
    )?;
    Reflect::set(&object, &keys.ids, &JsValue::from_str(&packed.ids))?;
    Reflect::set(&object, &keys.names, &JsValue::from_str(&packed.names))?;
    Reflect::set(
        &object,
        &keys.color_table,
        &string_table_to_js(&packed.color_table),
    )?;
    Reflect::set(
        &object,
        &keys.color_indices,
        &Uint32Array::from(packed.color_indices.as_slice()),
    )?;
    Reflect::set(
        &object,
        &keys.explosion_group_table,
        &string_table_to_js(&packed.explosion_group_table),
    )?;
    Reflect::set(
        &object,
        &keys.explosion_group_indices,
        &Uint32Array::from(packed.explosion_group_indices.as_slice()),
    )?;
    Ok(object.into())
}

/// Pure `board.packedModels` payload: one row per `PcbModel` with deduplicated
/// paths and 12 transform floats per model (see the locked Wave 6 wire
/// contract in `docs/plans/perf-scale-and-legends/plan.md`).
struct PackedBoardModels {
    count: u32,
    ids: String,
    references: String,
    path_table: Vec<String>,
    path_indices: Vec<u32>,
    sides: Vec<u8>,
    transforms: Vec<f32>,
}

/// Build the packed board-model payload, or `None` when the host must fall back
/// to the standard `board.models` JSON array (no models, or a NUL byte in an
/// `id`/`reference` that would corrupt the `\0`-joined strings).
fn pack_board_models(models: &[PcbModel]) -> Option<PackedBoardModels> {
    if models.is_empty()
        || models
            .iter()
            .any(|model| model.id.contains('\0') || model.reference.contains('\0'))
    {
        return None;
    }
    let mut path_table = Vec::new();
    let mut path_index: HashMap<&str, u32> = HashMap::with_capacity(models.len());
    let mut path_indices = Vec::with_capacity(models.len());
    let mut sides = Vec::with_capacity(models.len());
    let mut transforms = Vec::with_capacity(models.len() * 12);
    for model in models {
        path_indices.push(intern_table_string(
            &mut path_table,
            &mut path_index,
            &model.path,
        ));
        // Exhaustive on purpose: a future `Side` variant fails closed at
        // compile time instead of being silently coerced to front/back.
        sides.push(match model.side {
            Side::Front => 0,
            Side::Back => 1,
        });
        transforms.extend_from_slice(&[
            model.pose.at.x as f32,
            model.pose.at.y as f32,
            model.pose.rotation as f32,
            model.offset.x as f32,
            model.offset.y as f32,
            model.offset.z as f32,
            model.rotation.x as f32,
            model.rotation.y as f32,
            model.rotation.z as f32,
            model.scale.x as f32,
            model.scale.y as f32,
            model.scale.z as f32,
        ]);
    }
    Some(PackedBoardModels {
        count: models.len() as u32,
        ids: models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>()
            .join("\0"),
        references: models
            .iter()
            .map(|model| model.reference.as_str())
            .collect::<Vec<_>>()
            .join("\0"),
        path_table,
        path_indices,
        sides,
        transforms,
    })
}

fn string_table_to_js(table: &[String]) -> Array {
    let array = Array::new_with_length(table.len() as u32);
    for (index, value) in table.iter().enumerate() {
        array.set(index as u32, JsValue::from_str(value));
    }
    array
}

fn attach_packed_board_models(board: &Object, packed: &PackedBoardModels) -> Result<(), JsValue> {
    MESH_JS_KEYS.with(|keys| {
        let object = Object::new();
        Reflect::set(&object, &keys.count, &JsValue::from(packed.count))?;
        Reflect::set(&object, &keys.ids, &JsValue::from_str(&packed.ids))?;
        Reflect::set(
            &object,
            &keys.references,
            &JsValue::from_str(&packed.references),
        )?;
        Reflect::set(
            &object,
            &keys.path_table,
            &string_table_to_js(&packed.path_table),
        )?;
        Reflect::set(
            &object,
            &keys.path_indices,
            &Uint32Array::from(packed.path_indices.as_slice()),
        )?;
        Reflect::set(
            &object,
            &keys.sides,
            &Uint8Array::from(packed.sides.as_slice()),
        )?;
        Reflect::set(
            &object,
            &keys.transforms,
            &Float32Array::from(packed.transforms.as_slice()),
        )?;
        Reflect::set(board, &keys.packed_models, &JsValue::from(object))?;
        Ok(())
    })
}

/// Pointer identity of one uploaded live proxy: the render id plus the
/// data pointers of its mesh buffers. Move frames whose proxies are all
/// pointer-identical reuse the GPU upload with zero TypedArray copies.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct LiveProxyIdentity {
    id: String,
    positions: usize,
    normals: usize,
}

pub(super) fn proxy_upload_identity(preview: &LivePreviewBuffers) -> Vec<LiveProxyIdentity> {
    preview
        .proxies
        .iter()
        .map(|proxy| LiveProxyIdentity {
            id: proxy.id.clone(),
            positions: Rc::as_ptr(&proxy.mesh.positions) as *const () as usize,
            normals: Rc::as_ptr(&proxy.mesh.normals) as *const () as usize,
        })
        .collect()
}

pub(super) fn clear_live_proxies(canvas: &Canvas) {
    canvas.live_proxies.borrow_mut().take();
    canvas.live_proxy_ptrs.borrow_mut().clear();
}

pub(super) fn body_patch_packet(
    input: &Value,
    delta: BodyPatch<'_>,
    revision: u64,
) -> Result<JsValue, String> {
    let upserts = Array::new();
    for (entry, hash) in delta.upserts {
        upserts.push(&mesh_entry_to_js(entry, hash, None).map_err(js_error)?);
    }
    let removals: Array = delta.removals.into_iter().map(JsValue::from_str).collect();
    let packet = Object::new();
    for (key, value) in [
        ("revision", JsValue::from_f64(revision as f64)),
        ("upsertBodies", upserts.into()),
        ("removeIds", removals.into()),
    ] {
        Reflect::set(&packet, &key.into(), &value).map_err(js_error)?;
    }
    Reflect::set(
        &packet,
        &"mechanicalStack".into(),
        &json_to_js(&input["mechanicalStack"])?,
    )
    .map_err(js_error)?;
    if let Some(pcb_z_shift) = delta.pcb_z_shift {
        Reflect::set(
            &packet,
            &"pcbZShift".into(),
            &JsValue::from_f64(pcb_z_shift as f64),
        )
        .map_err(js_error)?;
    }
    for key in ["theme", "view", "selectedLayer"] {
        if let Some(value) = input[key].as_str() {
            Reflect::set(&packet, &key.into(), &value.into()).map_err(js_error)?;
        }
    }
    if let Some(hidden) = input.get("hidden").filter(|value| value.is_array()) {
        Reflect::set(&packet, &"hidden".into(), &json_to_js(hidden)?).map_err(js_error)?;
    }
    if let Some(legends) = delta.legends
        && let Err(error) = legend_atlas::attach(&packet, legends)
    {
        web_sys::console::warn_2(
            &JsValue::from_str("Skipping keycap legends after patch atlas error:"),
            &error,
        );
    }
    Ok(packet.into())
}

fn build_single_scene_packet(
    input: &Value,
    meshes: Option<&SceneMeshBuffers>,
    revision: u64,
    retained_models: &[bool],
) -> Result<Object, String> {
    let js = json_to_js(input)?;
    let packet = if let Some(base) = meshes.and_then(|meshes| meshes.base_scene.as_ref()) {
        let base = base.object()?;
        let input = js
            .dyn_ref::<Object>()
            .ok_or("Renderer scene packet must be an object")?;
        // Merge into a scratch object: the cached base stays pristine so
        // repeat scenes sharing the base allocation skip re-conversion.
        let scratch = Object::assign(&Object::new(), &base);
        let combined = Object::assign(&scratch, input);
        stamp_scene(&combined, revision).map_err(js_error)?
    } else {
        stamp_scene(&js, revision).map_err(js_error)?
    };
    if let Some(meshes) = meshes {
        attach_mesh_buffers(&packet, meshes, retained_models).map_err(js_error)?;
    }
    Ok(packet)
}

pub(super) fn scene_packet(
    input: &Value,
    meshes: Option<&SceneMeshBuffers>,
    revision: u64,
    retained_models: &[bool],
) -> Result<JsValue, String> {
    let packet = build_single_scene_packet(input, meshes, revision, retained_models)?;
    if let Some(meshes) = meshes
        && !meshes.halves.is_empty()
    {
        let input_halves = input
            .get("halves")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let halves_js = Array::new();
        for (idx, half) in meshes.halves.iter().enumerate() {
            let empty_obj = Value::Object(serde_json::Map::new());
            let half_input = input_halves.get(idx).unwrap_or(&empty_obj);
            let half_packet =
                build_single_scene_packet(half_input, Some(&half.meshes), revision, &[])?;
            Reflect::set(
                &half_packet,
                &"halfId".into(),
                &JsValue::from_str(&half.half_id),
            )
            .map_err(js_error)?;
            Reflect::set(
                &half_packet,
                &"transform".into(),
                &Float32Array::from(half.transform.as_slice()),
            )
            .map_err(js_error)?;
            Reflect::set(
                &half_packet,
                &"mirrored".into(),
                &JsValue::from_bool(half.mirrored),
            )
            .map_err(js_error)?;
            halves_js.push(&half_packet);
        }
        Reflect::set(&packet, &"halves".into(), &halves_js).map_err(js_error)?;
    }
    Ok(packet.into())
}

fn scan_mesh_templates<'a>(
    meshes: &'a SceneMeshBuffers,
    retained_models: &[bool],
) -> Vec<TemplateScan<'a>> {
    let bodies = meshes
        .bodies
        .iter()
        .enumerate()
        .map(|(idx, entry)| (entry, meshes.body_hashes.get(idx).copied().flatten()));
    let models = meshes.models.iter().enumerate().filter_map(|(idx, entry)| {
        (retained_models.get(idx) != Some(&true)).then_some((entry, None))
    });
    let mut scans: Vec<TemplateScan<'_>> = Vec::new();
    let mut indices = HashMap::new();
    for (entry, hash) in bodies.chain(models) {
        if entry.positions.is_empty() {
            continue;
        }
        let key = TemplateBufferKey::of(entry);
        let index = *indices.entry(key).or_insert(scans.len());
        if let Some(scan) = scans.get_mut(index) {
            scan.count += 1;
            scan.geometry_hash = scan.geometry_hash.or(hash);
            scan.all_share_lines = scan.all_share_lines
                && same_opt_f32_slice(scan.first.lines.as_ref(), entry.lines.as_ref());
        } else {
            scans.push(TemplateScan {
                key,
                count: 1,
                first: entry,
                geometry_hash: hash,
                all_share_lines: true,
            });
        }
    }
    scans
}

fn attach_mesh_templates(
    packet: &Object,
    keys: &MeshJsKeys,
    scans: Vec<TemplateScan<'_>>,
    shared_buffers: &mut MeshBufferCache,
) -> Result<MeshTemplates, JsValue> {
    let mut templates = MeshTemplates::new();
    let templates_js = Array::new();
    for scan in scans.into_iter().filter(|scan| scan.count >= 2) {
        let template_id = templates.len() as u32;
        let entry = scan.first;
        let hash = scan
            .geometry_hash
            .unwrap_or_else(|| hash_f32_slice(&entry.positions));
        let template = Object::new();
        Reflect::set(&template, &keys.id, &JsValue::from(template_id))?;
        Reflect::set(&template, &keys.geometry_hash, &JsValue::from(hash))?;
        set_mesh_geometry(keys, &template, entry, |source| {
            mesh_array(source, Some(shared_buffers))
        })?;
        let lines = entry.lines.as_ref().filter(|_| scan.all_share_lines);
        if let Some(lines) = lines {
            Reflect::set(&template, &keys.lines, &Float32Array::from(lines.as_ref()))?;
        }
        templates_js.push(&template);
        templates.insert(scan.key, (template_id, lines.is_some()));
    }
    if !templates.is_empty() {
        Reflect::set(packet, &keys.mesh_templates, &templates_js)?;
    }
    Ok(templates)
}

fn attach_mesh_buffers(
    packet: &Object,
    meshes: &SceneMeshBuffers,
    retained_models: &[bool],
) -> Result<(), JsValue> {
    // All source allocations stay alive through the borrow of meshes, so an
    // address cannot be recycled while building this packet. JS owns each copy
    // and the renderer reads it synchronously without mutating or transferring it.
    let mut shared_buffers = HashMap::new();
    let scans = scan_mesh_templates(meshes, retained_models);
    MESH_JS_KEYS.with(|keys| -> Result<(), JsValue> {
        let templates = attach_mesh_templates(packet, keys, scans, &mut shared_buffers)?;
        // Pack pure template instances (2+ per array) into `packedTemplateBodies`
        // / `packedTemplateModels`; the sparse `bodies`/`models` arrays keep only
        // the remaining items in their original relative order, and strictly
        // increasing `slots` recover the exact combined `scene_order`.
        // `collect_packable` inherits index order, so `slots` is strictly increasing.
        let packed_bodies = collect_packable(&meshes.bodies, &[], &templates);
        let packed_models = collect_packable(&meshes.models, retained_models, &templates);
        for (key, packed) in [
            (&keys.packed_template_bodies, &packed_bodies),
            (&keys.packed_template_models, &packed_models),
        ] {
            if !packed.is_empty() {
                let payload = packed_templates_to_js(keys, &pack_templates(packed))?;
                Reflect::set(packet, key, &payload)?;
            }
        }
        let mut instance = |entry: &SceneMeshEntry, hash| {
            if let Some(&(template_id, owns_lines)) = templates.get(&TemplateBufferKey::of(entry)) {
                template_instance_to_js(entry, template_id, !owns_lines, Some(&mut shared_buffers))
            } else {
                mesh_entry_to_js(entry, hash, Some(&mut shared_buffers))
            }
        };
        let bodies = Array::new();
        let mut packed_bodies = packed_bodies.into_iter().peekable();
        for (idx, entry) in meshes.bodies.iter().enumerate() {
            if packed_bodies
                .next_if(|item| item.slot as usize == idx)
                .is_none()
            {
                let hash = meshes.body_hashes.get(idx).copied().flatten();
                bodies.push(&instance(entry, hash)?);
            }
        }
        Reflect::set(packet, &keys.bodies, &bodies)?;
        let models = Array::new();
        let mut packed_models = packed_models.into_iter().peekable();
        for (idx, entry) in meshes.models.iter().enumerate() {
            if retained_models.get(idx) == Some(&true) {
                let stub = Object::new();
                Reflect::set(&stub, &keys.id, &JsValue::from_str(&entry.id))?;
                Reflect::set(&stub, &keys.retain, &JsValue::TRUE)?;
                models.push(&stub);
            } else if packed_models
                .next_if(|item| item.slot as usize == idx)
                .is_none()
            {
                models.push(&instance(entry, None)?);
            }
        }
        Reflect::set(packet, &keys.models, &models)?;
        Ok(())
    })?;
    if !meshes.legends.is_empty()
        && let Err(error) = legend_atlas::attach(packet, &meshes.legends)
    {
        web_sys::console::warn_2(
            &JsValue::from_str("Skipping keycap legends after scene atlas error:"),
            &error,
        );
    }
    Ok(())
}

impl CaseSceneBase {
    fn object(&self) -> Result<Object, String> {
        if let Some(object) = self.object.get() {
            return Ok(object.clone());
        }
        // Pack 625-model boards into `board.packedModels` (typed arrays + joined
        // strings) instead of JSON-serializing every `PcbModel`; `None` keeps
        // the standard `board.models` array (empty or NUL-containing rows).
        let packed_models = pack_board_models(&self.preview.models);
        let models = if packed_models.is_some() {
            &[][..]
        } else {
            &self.preview.models
        };
        let (object, board) = self.board_metadata(models)?;
        if let Some(packed) = &packed_models {
            attach_packed_board_models(&board, packed).map_err(js_error)?;
        }
        self.attach_board_contours(&board).map_err(js_error)?;
        attach_board_source(&board, self.board_source()?).map_err(js_error)?;
        Ok(self.object.get_or_init(|| object).clone())
    }

    fn board_metadata(&self, models: &[PcbModel]) -> Result<(Object, Object), String> {
        #[derive(serde::Serialize)]
        struct BoardMeta<'a> {
            models: &'a [PcbModel],
            revision: u64,
            thickness: f64,
        }
        #[derive(serde::Serialize)]
        struct Reference {
            elevation: f64,
            pose: Pose2,
        }
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct BaseMeta<'a> {
            board: BoardMeta<'a>,
            module_bodies: [(); 0],
            reference: Option<Reference>,
        }
        let json = serde_json::to_string(&BaseMeta {
            board: BoardMeta {
                models,
                revision: 0,
                thickness: self.preview.thickness,
            },
            module_bodies: [],
            reference: self.reference().map(|reference| Reference {
                elevation: reference.elevation,
                pose: reference.pose,
            }),
        })
        .map_err(|error| error.to_string())?;
        let object = JSON::parse(&json)
            .map_err(js_error)?
            .dyn_into::<Object>()
            .map_err(|_| "Renderer base scene packet must be an object")?;
        let board = Reflect::get(&object, &"board".into())
            .map_err(js_error)?
            .dyn_into::<Object>()
            .map_err(|_| "Renderer base scene board must be an object")?;
        Ok((object, board))
    }

    fn attach_board_contours(&self, board: &Object) -> Result<(), JsValue> {
        let contours = self.contours();
        let js_contours = Array::new_with_length(contours.len() as u32);
        for (i, contour) in contours.iter().enumerate() {
            let entry = Object::new();
            Reflect::set(&entry, &"hole".into(), &contour.hole.into())?;
            Reflect::set(&entry, &"points".into(), &pack_ring(&contour.points))?;
            js_contours.set(i as u32, entry.into());
        }
        Reflect::set(board, &"contours".into(), &js_contours)?;
        Ok(())
    }
}

// Pack 2D point rings directly into Float32Arrays instead of
// JSON-serializing tens of thousands of `{x, y}` objects.
fn pack_ring(points: &[Vec2]) -> Float32Array {
    let mut flat = Vec::with_capacity(points.len() * 2);
    for p in points {
        flat.push(p.x as f32);
        flat.push(p.y as f32);
    }
    Float32Array::from(flat.as_slice())
}

fn attach_board_source(board: &Object, source: CaseBoardSource<'_>) -> Result<(), JsValue> {
    match source {
        CaseBoardSource::Prebuilt(meshes) => {
            let prebuilt = Object::new();
            Reflect::set(&prebuilt, &"key".into(), &meshes.key.as_str().into())?;
            Reflect::set(&prebuilt, &"buffer".into(), &meshes.buffer)?;
            Reflect::set(board, &"prebuilt".into(), &prebuilt)?;
        }
        CaseBoardSource::Surfaces(preview) => {
            let js_holes = Array::new_with_length(preview.holes.len() as u32);
            for (i, hole) in preview.holes.iter().enumerate() {
                js_holes.set(i as u32, pack_ring(hole).into());
            }
            Reflect::set(board, &"holes".into(), &js_holes)?;

            let js_surfaces = Array::new_with_length(preview.surfaces.len() as u32);
            for (i, surface) in preview.surfaces.iter().enumerate() {
                let entry = Object::new();
                Reflect::set(&entry, &"layer".into(), &surface.layer.as_str().into())?;
                Reflect::set(&entry, &"width".into(), &surface.width.into())?;
                Reflect::set(&entry, &"filled".into(), &surface.filled.into())?;
                if !surface.text.is_empty() {
                    Reflect::set(&entry, &"text".into(), &surface.text.as_str().into())?;
                }
                if surface.rotation != 0.0 {
                    Reflect::set(&entry, &"rotation".into(), &surface.rotation.into())?;
                }
                if surface.text_size != 0.0 {
                    Reflect::set(&entry, &"textSize".into(), &surface.text_size.into())?;
                }
                Reflect::set(&entry, &"points".into(), &pack_ring(&surface.points))?;
                js_surfaces.set(i as u32, entry.into());
            }
            Reflect::set(board, &"surfaces".into(), &js_surfaces)?;
        }
    }
    Ok(())
}

/// Convert a JSON packet into plain JS objects (not ES `Map`s) so `Object.assign`
/// in `stamp_scene` and property lookups in the 3D renderer receive every field.
pub(super) fn json_to_js(value: &serde_json::Value) -> Result<JsValue, String> {
    use serde::Serialize;
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|error| error.to_string())
}

fn stamp_scene(input: &JsValue, sequence: u64) -> Result<Object, JsValue> {
    let object = input
        .dyn_ref::<Object>()
        .ok_or("Renderer scene packet must be an object")?;
    let copy = Object::assign(&Object::new(), object);
    Reflect::set(&copy, &"revision".into(), &(sequence as f64).into())?;
    let board = Reflect::get(&copy, &"board".into())?;
    if !board.is_null() && !board.is_undefined() {
        let board = Object::assign(&Object::new(), board.unchecked_ref());
        Reflect::set(&board, &"revision".into(), &(sequence as f64).into())?;
        Reflect::set(&copy, &"board".into(), &board)?;
    }
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::PcbPreview;
    use wasm_bindgen_test::*;

    #[wasm_bindgen_test]
    fn scene_packet_deduplicates_shared_models_into_mesh_templates() {
        let shared_pos: Rc<[f32]> = Rc::from([0., 0., 0., 1., 0., 0., 0., 1., 0.]);
        let shared_norm: Rc<[f32]> = Rc::from([0., 0., 1., 0., 0., 1., 0., 0., 1.]);
        let shared_lines: Rc<[f32]> = Rc::from([0., 0., 0., 1., 0., 0.]);
        let unique_pos: Rc<[f32]> = Rc::from([0., 0., 1., 2., 0., 1., 0., 2., 1.]);
        let unique_norm: Rc<[f32]> = Rc::from([0., 0., 1., 0., 0., 1., 0., 0., 1.]);
        let model =
            |id: &str, pos: &Rc<[f32]>, norm: &Rc<[f32]>, lines: Option<&[f32]>| SceneMeshEntry {
                id: id.into(),
                name: None,
                color: None,
                explosion_group: None,
                positions: Rc::clone(pos),
                normals: Rc::clone(norm),
                colors: None,
                lines: lines.map(Rc::from),
                edge_starts: None,
                edge_ends: None,
            };
        let buffers = SceneMeshBuffers {
            models: vec![
                model("sw:0", &shared_pos, &shared_norm, Some(&shared_lines)),
                model("sw:1", &shared_pos, &shared_norm, Some(&shared_lines)),
                model("usb:0", &unique_pos, &unique_norm, None),
            ],
            ..SceneMeshBuffers::default()
        };
        let packet = scene_packet(&serde_json::json!({}), Some(&buffers), 7, &[]).unwrap();
        let templates = Reflect::get(&packet, &"meshTemplates".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(templates.length(), 1);
        let tpl = templates.get(0);
        assert!(
            Reflect::get(&tpl, &"geometryHash".into())
                .unwrap()
                .is_bigint()
        );
        assert!(
            Reflect::get(&tpl, &"lines".into())
                .unwrap()
                .is_instance_of::<Float32Array>()
        );

        // The two template-owned instances pack; only the unique model stays sparse.
        let packed = Reflect::get(&packet, &"packedTemplateModels".into()).unwrap();
        assert_eq!(
            Reflect::get(&packed, &"count".into()).unwrap().as_f64(),
            Some(2.0)
        );
        assert_eq!(
            Reflect::get(&packed, &"slots".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [0, 1]
        );
        assert_eq!(
            Reflect::get(&packed, &"templateIds".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [0, 0]
        );
        assert_eq!(
            Reflect::get(&packed, &"ids".into()).unwrap().as_string(),
            Some("sw:0\0sw:1".into())
        );
        assert_eq!(
            Reflect::get(&packed, &"names".into())
                .unwrap()
                .as_string()
                .as_deref(),
            Some("\0")
        );
        assert_eq!(
            Reflect::get(&packed, &"colorTable".into())
                .unwrap()
                .dyn_into::<Array>()
                .unwrap()
                .length(),
            0
        );
        assert_eq!(
            Reflect::get(&packed, &"colorIndices".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [u32::MAX, u32::MAX]
        );
        assert_eq!(
            Reflect::get(&packed, &"explosionGroupIndices".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [u32::MAX, u32::MAX]
        );
        assert!(
            Reflect::get(&packet, &"packedTemplateBodies".into())
                .unwrap()
                .is_undefined()
        );

        let models = Reflect::get(&packet, &"models".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(models.length(), 1);
        let usb_mesh = Reflect::get(&models.get(0), &"mesh".into()).unwrap();
        assert!(
            Reflect::get(&usb_mesh, &"templateId".into())
                .unwrap()
                .is_undefined()
        );
        assert!(
            Reflect::get(&usb_mesh, &"geometryHash".into())
                .unwrap()
                .is_undefined()
        );
        assert!(
            Reflect::get(&usb_mesh, &"positions".into())
                .unwrap()
                .is_instance_of::<Float32Array>()
        );
    }

    #[wasm_bindgen_test]
    fn mesh_packets_carry_precomputed_edges_only_when_both_halves_are_present() {
        let entry = |edges: Option<([f32; 3], [f32; 3])>| SceneMeshEntry {
            id: "tray".into(),
            name: None,
            color: None,
            explosion_group: None,
            positions: Rc::from([0., 0., 0.]),
            normals: Rc::from([0., 0., 1.]),
            colors: None,
            lines: None,
            edge_starts: edges.map(|(a, _)| Rc::from(a)),
            edge_ends: edges.map(|(_, b)| Rc::from(b)),
        };
        let halves = |body: &JsValue| {
            (
                Reflect::get(body, &"edgeStarts".into()).unwrap(),
                Reflect::get(body, &"edgeEnds".into()).unwrap(),
            )
        };
        let body =
            mesh_entry_to_js(&entry(Some(([0., 0., 0.], [1., 0., 0.]))), None, None).unwrap();
        let (starts, ends) = halves(&body);
        assert!(starts.is_instance_of::<Float32Array>());
        assert!(ends.is_instance_of::<Float32Array>());
        assert_eq!(
            starts.unchecked_into::<Float32Array>().to_vec(),
            [0., 0., 0.]
        );
        assert_eq!(ends.unchecked_into::<Float32Array>().to_vec(), [1., 0., 0.]);

        let bare = mesh_entry_to_js(&entry(None), None, None).unwrap();
        let (starts, ends) = halves(&bare);
        assert!(starts.is_undefined());
        assert!(ends.is_undefined());

        // A lone half never ships: both halves travel together or not at all.
        let mut lopsided = entry(Some(([0., 0., 0.], [1., 0., 0.])));
        lopsided.edge_ends = None;
        let body = mesh_entry_to_js(&lopsided, None, None).unwrap();
        let (starts, ends) = halves(&body);
        assert!(starts.is_undefined());
        assert!(ends.is_undefined());
    }

    #[wasm_bindgen_test]
    fn template_instances_keep_their_own_precomputed_edges() {
        let shared_pos: Rc<[f32]> = Rc::from([0., 0., 0., 1., 0., 0., 0., 1., 0.]);
        let shared_norm: Rc<[f32]> = Rc::from([0., 0., 1., 0., 0., 1., 0., 0., 1.]);
        let entry = |id: &str, edges: Option<([f32; 3], [f32; 3])>| SceneMeshEntry {
            id: id.into(),
            name: None,
            color: None,
            explosion_group: None,
            positions: Rc::clone(&shared_pos),
            normals: Rc::clone(&shared_norm),
            colors: None,
            lines: None,
            edge_starts: edges.map(|(a, _)| Rc::from(a)),
            edge_ends: edges.map(|(_, b)| Rc::from(b)),
        };
        let buffers = SceneMeshBuffers {
            bodies: vec![
                entry("a", Some(([0., 0., 0.], [1., 0., 0.]))),
                entry("b", Some(([0., 0., 0.], [0., 1., 0.]))),
            ],
            ..SceneMeshBuffers::default()
        };
        let packet = scene_packet(&serde_json::json!({}), Some(&buffers), 7, &[]).unwrap();
        // Edge-carrying instances never pack, even as a pair.
        assert!(
            Reflect::get(&packet, &"packedTemplateBodies".into())
                .unwrap()
                .is_undefined()
        );
        let bodies = Reflect::get(&packet, &"bodies".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(bodies.length(), 2);
        for (index, expected) in [([1., 0., 0.]), ([0., 1., 0.])].into_iter().enumerate() {
            let body = bodies.get(index as u32);
            // Templated instances still carry per-instance edge halves.
            assert_eq!(
                Reflect::get(
                    &Reflect::get(&body, &"mesh".into()).unwrap(),
                    &"templateId".into()
                )
                .unwrap()
                .as_f64(),
                Some(0.0)
            );
            let ends = Reflect::get(&body, &"edgeEnds".into())
                .unwrap()
                .dyn_into::<Float32Array>()
                .unwrap();
            assert_eq!(ends.to_vec(), expected);
        }
    }

    fn body_entry(
        id: &str,
        name: Option<&str>,
        color: Option<&str>,
        explosion_group: Option<&str>,
        positions: &Rc<[f32]>,
        normals: &Rc<[f32]>,
    ) -> SceneMeshEntry {
        SceneMeshEntry {
            id: id.into(),
            name: name.map(str::to_owned),
            color: color.map(str::to_owned),
            explosion_group: explosion_group.map(str::to_owned),
            positions: Rc::clone(positions),
            normals: Rc::clone(normals),
            colors: None,
            lines: None,
            edge_starts: None,
            edge_ends: None,
        }
    }

    #[wasm_bindgen_test]
    fn scene_packet_packs_bodies_with_tables_and_slots() {
        let shared_pos: Rc<[f32]> = Rc::from([0., 0., 0., 1., 0., 0., 0., 1., 0.]);
        let shared_norm: Rc<[f32]> = Rc::from([0., 0., 1., 0., 0., 1., 0., 0., 1.]);
        let unique_pos: Rc<[f32]> = Rc::from([0., 0., 1., 2., 0., 1., 0., 2., 1.]);
        let unique_norm: Rc<[f32]> = Rc::from([0., 0., 1., 0., 0., 1., 0., 0., 1.]);
        let buffers = SceneMeshBuffers {
            bodies: vec![
                body_entry(
                    "a",
                    Some("Alpha"),
                    Some("#ff0000"),
                    Some("g1"),
                    &shared_pos,
                    &shared_norm,
                ),
                body_entry("u", Some("Unique"), None, None, &unique_pos, &unique_norm),
                body_entry("b", None, None, None, &shared_pos, &shared_norm),
                body_entry(
                    "c",
                    Some("Charlie"),
                    Some("#ff0000"),
                    Some("g2"),
                    &shared_pos,
                    &shared_norm,
                ),
            ],
            ..SceneMeshBuffers::default()
        };
        let packet = scene_packet(&serde_json::json!({}), Some(&buffers), 7, &[]).unwrap();
        let packed = Reflect::get(&packet, &"packedTemplateBodies".into()).unwrap();
        assert_eq!(
            Reflect::get(&packed, &"count".into()).unwrap().as_f64(),
            Some(3.0)
        );
        assert_eq!(
            Reflect::get(&packed, &"slots".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [0, 2, 3]
        );
        assert_eq!(
            Reflect::get(&packed, &"templateIds".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [0, 0, 0]
        );
        assert_eq!(
            Reflect::get(&packed, &"ids".into()).unwrap().as_string(),
            Some("a\0b\0c".into())
        );
        assert_eq!(
            Reflect::get(&packed, &"names".into())
                .unwrap()
                .as_string()
                .as_deref(),
            Some("Alpha\0\0Charlie")
        );
        let color_table = Reflect::get(&packed, &"colorTable".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(color_table.length(), 1);
        assert_eq!(color_table.get(0).as_string().as_deref(), Some("#ff0000"));
        assert_eq!(
            Reflect::get(&packed, &"colorIndices".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [0, u32::MAX, 0]
        );
        let groups = Reflect::get(&packed, &"explosionGroupTable".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(groups.length(), 2);
        assert_eq!(groups.get(0).as_string().as_deref(), Some("g1"));
        assert_eq!(groups.get(1).as_string().as_deref(), Some("g2"));
        assert_eq!(
            Reflect::get(&packed, &"explosionGroupIndices".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [0, u32::MAX, 1]
        );
        // Only the unique body stays sparse, in its original relative order.
        let bodies = Reflect::get(&packet, &"bodies".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(bodies.length(), 1);
        assert_eq!(
            Reflect::get(&bodies.get(0), &"id".into())
                .unwrap()
                .as_string()
                .as_deref(),
            Some("u")
        );
        assert!(
            Reflect::get(&packet, &"packedTemplateModels".into())
                .unwrap()
                .is_undefined()
        );
    }

    #[wasm_bindgen_test]
    fn scene_packet_skips_packing_for_lines_edges_nul_and_singletons() {
        let shared_pos: Rc<[f32]> = Rc::from([0., 0., 0., 1., 0., 0., 0., 1., 0.]);
        let shared_norm: Rc<[f32]> = Rc::from([0., 0., 1., 0., 0., 1., 0., 0., 1.]);
        // Per-instance lines (the template does not own them) stay unpacked.
        let lined = |id: &str, lines: Rc<[f32]>| {
            let mut entry = body_entry(id, None, None, None, &shared_pos, &shared_norm);
            entry.lines = Some(lines);
            entry
        };
        let buffers = SceneMeshBuffers {
            bodies: vec![
                lined("l0", Rc::from([0., 0., 0., 1., 0., 0.])),
                lined("l1", Rc::from([0., 0., 0., 0., 1., 0.])),
            ],
            ..SceneMeshBuffers::default()
        };
        let packet = scene_packet(&serde_json::json!({}), Some(&buffers), 7, &[]).unwrap();
        assert!(
            Reflect::get(&packet, &"packedTemplateBodies".into())
                .unwrap()
                .is_undefined()
        );
        let bodies = Reflect::get(&packet, &"bodies".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(bodies.length(), 2);
        for index in 0..2 {
            let body = bodies.get(index);
            assert_eq!(
                Reflect::get(
                    &Reflect::get(&body, &"mesh".into()).unwrap(),
                    &"templateId".into()
                )
                .unwrap()
                .as_f64(),
                Some(0.0)
            );
            assert!(
                Reflect::get(&body, &"lines".into())
                    .unwrap()
                    .is_instance_of::<Float32Array>()
            );
        }

        // A NUL id stays sparse while its two packable siblings still pack.
        let buffers = SceneMeshBuffers {
            bodies: vec![
                body_entry("ok:0", None, None, None, &shared_pos, &shared_norm),
                body_entry("ok:1", None, None, None, &shared_pos, &shared_norm),
                body_entry("bad\0id", None, None, None, &shared_pos, &shared_norm),
            ],
            ..SceneMeshBuffers::default()
        };
        let packet = scene_packet(&serde_json::json!({}), Some(&buffers), 7, &[]).unwrap();
        let packed = Reflect::get(&packet, &"packedTemplateBodies".into()).unwrap();
        assert_eq!(
            Reflect::get(&packed, &"count".into()).unwrap().as_f64(),
            Some(2.0)
        );
        assert_eq!(
            Reflect::get(&packed, &"slots".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [0, 1]
        );
        let bodies = Reflect::get(&packet, &"bodies".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(bodies.length(), 1);
        assert_eq!(
            Reflect::get(&bodies.get(0), &"id".into())
                .unwrap()
                .as_string()
                .as_deref(),
            Some("bad\0id")
        );

        // A NUL name also vetoes its own row: one eligible row is not packed.
        let buffers = SceneMeshBuffers {
            bodies: vec![
                body_entry("m0", Some("fine"), None, None, &shared_pos, &shared_norm),
                body_entry(
                    "m1",
                    Some("has\0nul"),
                    None,
                    None,
                    &shared_pos,
                    &shared_norm,
                ),
            ],
            ..SceneMeshBuffers::default()
        };
        let packet = scene_packet(&serde_json::json!({}), Some(&buffers), 7, &[]).unwrap();
        assert!(
            Reflect::get(&packet, &"packedTemplateBodies".into())
                .unwrap()
                .is_undefined()
        );
        assert_eq!(
            Reflect::get(&packet, &"bodies".into())
                .unwrap()
                .dyn_into::<Array>()
                .unwrap()
                .length(),
            2
        );

        // One eligible row next to an edge-carrying sibling is not packed either.
        let mut edged = body_entry("e0", None, None, None, &shared_pos, &shared_norm);
        edged.edge_starts = Some(Rc::from([0., 0., 0.]));
        edged.edge_ends = Some(Rc::from([1., 0., 0.]));
        let buffers = SceneMeshBuffers {
            bodies: vec![
                edged,
                body_entry("p1", None, None, None, &shared_pos, &shared_norm),
            ],
            ..SceneMeshBuffers::default()
        };
        let packet = scene_packet(&serde_json::json!({}), Some(&buffers), 7, &[]).unwrap();
        assert!(
            Reflect::get(&packet, &"packedTemplateBodies".into())
                .unwrap()
                .is_undefined()
        );
        assert_eq!(
            Reflect::get(&packet, &"bodies".into())
                .unwrap()
                .dyn_into::<Array>()
                .unwrap()
                .length(),
            2
        );
    }

    #[wasm_bindgen_test]
    fn scene_packet_skips_packing_for_retained_models() {
        let shared_pos: Rc<[f32]> = Rc::from([0., 0., 0., 1., 0., 0., 0., 1., 0.]);
        let shared_norm: Rc<[f32]> = Rc::from([0., 0., 1., 0., 0., 1., 0., 0., 1.]);
        let buffers = SceneMeshBuffers {
            models: vec![
                body_entry("r", None, None, None, &shared_pos, &shared_norm),
                body_entry("p1", None, None, None, &shared_pos, &shared_norm),
                body_entry("p2", None, None, None, &shared_pos, &shared_norm),
            ],
            ..SceneMeshBuffers::default()
        };
        let packet = scene_packet(
            &serde_json::json!({}),
            Some(&buffers),
            7,
            &[true, false, false],
        )
        .unwrap();
        let packed = Reflect::get(&packet, &"packedTemplateModels".into()).unwrap();
        assert_eq!(
            Reflect::get(&packed, &"slots".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [1, 2]
        );
        assert_eq!(
            Reflect::get(&packed, &"ids".into()).unwrap().as_string(),
            Some("p1\0p2".into())
        );
        let models = Reflect::get(&packet, &"models".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(models.length(), 1);
        assert_eq!(
            Reflect::get(&models.get(0), &"retain".into())
                .unwrap()
                .as_bool(),
            Some(true)
        );
        assert_eq!(
            Reflect::get(&models.get(0), &"id".into())
                .unwrap()
                .as_string()
                .as_deref(),
            Some("r")
        );
    }

    fn pcb_model(
        id: &str,
        reference: &str,
        path: &str,
        side: Side,
        transform: [f64; 12],
    ) -> PcbModel {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "reference": reference,
            "path": path,
            "pose": {"at": {"x": transform[0], "y": transform[1]}, "rotation": transform[2]},
            "side": side,
            "offset": {"x": transform[3], "y": transform[4], "z": transform[5]},
            "rotation": {"x": transform[6], "y": transform[7], "z": transform[8]},
            "scale": {"x": transform[9], "y": transform[10], "z": transform[11]},
        }))
        .unwrap()
    }

    fn case_base(models: Vec<PcbModel>) -> CaseSceneBase {
        CaseSceneBase::new(
            PcbPreview {
                revision: 0,
                thickness: 1.6,
                contours: Vec::new(),
                surfaces: Vec::new(),
                holes: Vec::new(),
                models,
                diagnostics: Vec::new(),
            },
            Vec::new(),
            None,
        )
    }

    #[wasm_bindgen_test]
    fn case_scene_base_emits_packed_board_models() {
        let base = case_base(vec![
            pcb_model(
                "sw:0",
                "SW1",
                "models/sw.step",
                Side::Front,
                [1.0, 2.0, 30.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            ),
            pcb_model(
                "sw:1",
                "SW2",
                "models/sw.step",
                Side::Back,
                [
                    3.0, 4.0, 90.0, 0.5, 0.0, 0.0, 0.0, 0.0, 180.0, 1.0, 1.0, 1.0,
                ],
            ),
            pcb_model(
                "u:0",
                "U1",
                "models/mcu.step",
                Side::Front,
                [5.0, 6.0, 0.0, 0.0, 0.0, 1.6, 0.0, 90.0, 0.0, 2.0, 2.0, 2.0],
            ),
        ]);
        let board = Reflect::get(&base.object().unwrap(), &"board".into()).unwrap();
        assert_eq!(
            Reflect::get(&board, &"models".into())
                .unwrap()
                .dyn_into::<Array>()
                .unwrap()
                .length(),
            0
        );
        let packed = Reflect::get(&board, &"packedModels".into()).unwrap();
        assert_eq!(
            Reflect::get(&packed, &"count".into()).unwrap().as_f64(),
            Some(3.0)
        );
        assert_eq!(
            Reflect::get(&packed, &"ids".into()).unwrap().as_string(),
            Some("sw:0\0sw:1\0u:0".into())
        );
        assert_eq!(
            Reflect::get(&packed, &"references".into())
                .unwrap()
                .as_string(),
            Some("SW1\0SW2\0U1".into())
        );
        let path_table = Reflect::get(&packed, &"pathTable".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(path_table.length(), 2);
        assert_eq!(
            path_table.get(0).as_string().as_deref(),
            Some("models/sw.step")
        );
        assert_eq!(
            path_table.get(1).as_string().as_deref(),
            Some("models/mcu.step")
        );
        assert_eq!(
            Reflect::get(&packed, &"pathIndices".into())
                .unwrap()
                .dyn_into::<Uint32Array>()
                .unwrap()
                .to_vec(),
            [0, 0, 1]
        );
        assert_eq!(
            Reflect::get(&packed, &"sides".into())
                .unwrap()
                .dyn_into::<Uint8Array>()
                .unwrap()
                .to_vec(),
            [0, 1, 0]
        );
        assert_eq!(
            Reflect::get(&packed, &"transforms".into())
                .unwrap()
                .dyn_into::<Float32Array>()
                .unwrap()
                .to_vec(),
            [
                1., 2., 30., 0., 0., 0., 0., 0., 0., 1., 1., 1., //
                3., 4., 90., 0.5, 0., 0., 0., 0., 180., 1., 1., 1., //
                5., 6., 0., 0., 0., 1.6, 0., 90., 0., 2., 2., 2.,
            ]
        );
    }

    #[wasm_bindgen_test]
    fn case_scene_base_falls_back_for_nul_and_empty_models() {
        // A NUL id keeps the standard `board.models` array and omits packing.
        let base = case_base(vec![
            pcb_model(
                "sw:0",
                "SW1",
                "models/sw.step",
                Side::Front,
                [1.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            ),
            pcb_model(
                "bad\0id",
                "SW2",
                "models/sw.step",
                Side::Front,
                [3.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            ),
        ]);
        let board = Reflect::get(&base.object().unwrap(), &"board".into()).unwrap();
        let models = Reflect::get(&board, &"models".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(models.length(), 2);
        assert_eq!(
            Reflect::get(&models.get(1), &"id".into())
                .unwrap()
                .as_string()
                .as_deref(),
            Some("bad\0id")
        );
        assert!(
            Reflect::get(&board, &"packedModels".into())
                .unwrap()
                .is_undefined()
        );

        // Empty models stay an empty array with no packing attached.
        let board =
            Reflect::get(&case_base(Vec::new()).object().unwrap(), &"board".into()).unwrap();
        assert_eq!(
            Reflect::get(&board, &"models".into())
                .unwrap()
                .dyn_into::<Array>()
                .unwrap()
                .length(),
            0
        );
        assert!(
            Reflect::get(&board, &"packedModels".into())
                .unwrap()
                .is_undefined()
        );
    }

    #[wasm_bindgen_test]
    fn body_patch_packet_forwards_hidden_when_present() {
        let delta = BodyPatch {
            upserts: Vec::new(),
            removals: Vec::new(),
            pcb_z_shift: None,
            legends: None,
        };
        let with_hidden = serde_json::json!({
            "theme": "dark",
            "view": "exploded",
            "selectedLayer": "",
            "hidden": ["Models", "battery"],
            "mechanicalStack": [],
        });
        let packet = body_patch_packet(&with_hidden, delta, 9).unwrap();
        let hidden = Reflect::get(&packet, &"hidden".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(hidden.length(), 2);
        assert_eq!(hidden.get(0).as_string().as_deref(), Some("Models"));
        assert_eq!(hidden.get(1).as_string().as_deref(), Some("battery"));

        let delta = BodyPatch {
            upserts: Vec::new(),
            removals: Vec::new(),
            pcb_z_shift: None,
            legends: None,
        };
        let without_hidden = serde_json::json!({
            "theme": "dark",
            "view": "assembled",
            "selectedLayer": "",
            "mechanicalStack": [],
        });
        let packet = body_patch_packet(&without_hidden, delta, 10).unwrap();
        assert!(
            Reflect::get(&packet, &"hidden".into())
                .unwrap()
                .is_undefined()
        );
    }
}
