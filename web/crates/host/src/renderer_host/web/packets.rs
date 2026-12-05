#[path = "packets/legend_atlas.rs"]
mod legend_atlas;

pub(super) use legend_atlas::font_ready as legend_font_ready;

use super::super::{
    CaseBoardSource, CaseSceneBase, LivePreviewBuffers, SceneMeshBuffers, SceneMeshEntry, Status,
    body_patch::BodyPatch, parse_css_color,
};
use crate::dom::js_error;
use boardstudio_application::Scope;
use boardstudio_model::model::{PcbModel, Pose2, Vec2};
use js_sys::{Array, Float32Array, Function, JSON, Object, Reflect};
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

fn set_entry_metadata(
    keys: &MeshJsKeys,
    obj: &Object,
    entry: &SceneMeshEntry,
    include_lines: bool,
    typed_array: &mut impl FnMut(&Rc<[f32]>) -> Float32Array,
) -> Result<(), JsValue> {
    if let Some(name) = &entry.name {
        Reflect::set(obj, &keys.name, &JsValue::from_str(name))?;
    }
    if let Some(color) = &entry.color {
        Reflect::set(obj, &keys.color, &JsValue::from_str(color))?;
    }
    if let Some(explosion_group) = &entry.explosion_group {
        Reflect::set(
            obj,
            &keys.explosion_group,
            &JsValue::from_str(explosion_group),
        )?;
    }
    if include_lines && let Some(lines) = &entry.lines {
        Reflect::set(obj, &keys.lines, &typed_array(lines))?;
    }
    // Precomputed edges ride beside `mesh` like `lines`, on both full and
    // template-instance bodies: template dedup never drops them, since each
    // instance carries its own halves (case bodies never share templates).
    if let (Some(starts), Some(ends)) = (&entry.edge_starts, &entry.edge_ends) {
        Reflect::set(obj, &keys.edge_starts, &typed_array(starts))?;
        Reflect::set(obj, &keys.edge_ends, &typed_array(ends))?;
    }
    Ok(())
}

fn template_instance_to_js(
    entry: &SceneMeshEntry,
    template_id: u32,
    include_lines: bool,
    mut shared_buffers: Option<&mut HashMap<*const [f32], Float32Array>>,
) -> Result<JsValue, JsValue> {
    let mut typed_array = |source: &Rc<[f32]>| match shared_buffers.as_deref_mut() {
        Some(buffers) => buffers
            .entry(Rc::as_ptr(source))
            .or_insert_with(|| Float32Array::from(source.as_ref()))
            .clone(),
        None => Float32Array::from(source.as_ref()),
    };
    MESH_JS_KEYS.with(|keys| {
        let mesh = Object::new();
        Reflect::set(&mesh, &keys.template_id, &JsValue::from(template_id))?;
        let obj = Object::new();
        Reflect::set(&obj, &keys.id, &JsValue::from_str(&entry.id))?;
        Reflect::set(&obj, &keys.mesh, &mesh)?;
        set_entry_metadata(keys, &obj, entry, include_lines, &mut typed_array)?;
        Ok(obj.into())
    })
}

pub(super) fn mesh_entry_to_js(
    entry: &SceneMeshEntry,
    geometry_hash: Option<u64>,
    mut model_buffers: Option<&mut HashMap<*const [f32], Float32Array>>,
) -> Result<JsValue, JsValue> {
    let mut typed_array = |source: &Rc<[f32]>| match model_buffers.as_deref_mut() {
        Some(buffers) => buffers
            .entry(Rc::as_ptr(source))
            .or_insert_with(|| Float32Array::from(source.as_ref()))
            .clone(),
        None => Float32Array::from(source.as_ref()),
    };
    MESH_JS_KEYS.with(|keys| {
        let mesh = Object::new();
        if let Some(hash) = geometry_hash {
            // Forwarded to the renderer's `MeshInput.geometryHash` so upload
            // skips re-hashing every float. Sent as BigInt: a full-range u64
            // does not survive JS f64 numbers.
            Reflect::set(&mesh, &keys.geometry_hash, &JsValue::from(hash))?;
        }
        Reflect::set(&mesh, &keys.positions, &typed_array(&entry.positions))?;
        Reflect::set(&mesh, &keys.normals, &typed_array(&entry.normals))?;
        if let Some(colors) = &entry.colors {
            Reflect::set(&mesh, &keys.colors, &typed_array(colors))?;
        }
        let obj = Object::new();
        Reflect::set(&obj, &keys.id, &JsValue::from_str(&entry.id))?;
        Reflect::set(&obj, &keys.mesh, &mesh)?;
        set_entry_metadata(keys, &obj, entry, true, &mut typed_array)?;
        Ok(obj.into())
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

pub(super) fn scene_packet(
    input: &Value,
    meshes: Option<&SceneMeshBuffers>,
    revision: u64,
    retained_models: &[bool],
) -> Result<JsValue, String> {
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
    Ok(packet.into())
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
    let mut scan_order: Vec<TemplateBufferKey> = Vec::new();
    let mut scans: HashMap<TemplateBufferKey, TemplateScan<'_>> = HashMap::new();
    fn record_entry<'a>(
        entry: &'a SceneMeshEntry,
        hash: Option<u64>,
        scan_order: &mut Vec<TemplateBufferKey>,
        scans: &mut HashMap<TemplateBufferKey, TemplateScan<'a>>,
    ) {
        if entry.positions.is_empty() {
            return;
        }
        let key = TemplateBufferKey::of(entry);
        match scans.get_mut(&key) {
            Some(scan) => {
                scan.count += 1;
                scan.geometry_hash = scan.geometry_hash.or(hash);
                if scan.all_share_lines {
                    scan.all_share_lines =
                        same_opt_f32_slice(scan.first.lines.as_ref(), entry.lines.as_ref());
                }
            }
            None => {
                scan_order.push(key);
                scans.insert(
                    key,
                    TemplateScan {
                        count: 1,
                        first: entry,
                        geometry_hash: hash,
                        all_share_lines: true,
                    },
                );
            }
        }
    }
    for (idx, entry) in meshes.bodies.iter().enumerate() {
        let hash = meshes.body_hashes.get(idx).copied().flatten();
        record_entry(entry, hash, &mut scan_order, &mut scans);
    }
    for (idx, entry) in meshes.models.iter().enumerate() {
        if retained_models.get(idx) != Some(&true) {
            record_entry(entry, None, &mut scan_order, &mut scans);
        }
    }

    let mut templates_by_key: HashMap<TemplateBufferKey, (u32, bool)> = HashMap::new();
    let templates_js = Array::new();
    MESH_JS_KEYS.with(|keys| -> Result<(), JsValue> {
        let mut next_id = 0_u32;
        for key in scan_order {
            let Some(scan) = scans.get(&key) else {
                continue;
            };
            if scan.count < 2 {
                continue;
            }
            let template_id = next_id;
            next_id += 1;
            let entry = scan.first;
            let hash = scan
                .geometry_hash
                .unwrap_or_else(|| hash_f32_slice(&entry.positions));
            let template_obj = Object::new();
            Reflect::set(&template_obj, &keys.id, &JsValue::from(template_id))?;
            Reflect::set(&template_obj, &keys.geometry_hash, &JsValue::from(hash))?;
            let pos_arr = shared_buffers
                .entry(Rc::as_ptr(&entry.positions))
                .or_insert_with(|| Float32Array::from(entry.positions.as_ref()))
                .clone();
            let norm_arr = shared_buffers
                .entry(Rc::as_ptr(&entry.normals))
                .or_insert_with(|| Float32Array::from(entry.normals.as_ref()))
                .clone();
            Reflect::set(&template_obj, &keys.positions, &pos_arr)?;
            Reflect::set(&template_obj, &keys.normals, &norm_arr)?;
            if let Some(colors) = &entry.colors {
                let col_arr = shared_buffers
                    .entry(Rc::as_ptr(colors))
                    .or_insert_with(|| Float32Array::from(colors.as_ref()))
                    .clone();
                Reflect::set(&template_obj, &keys.colors, &col_arr)?;
            }
            let template_owns_lines = scan.all_share_lines && entry.lines.is_some();
            if template_owns_lines && let Some(lines) = &entry.lines {
                let line_arr = Float32Array::from(lines.as_ref());
                Reflect::set(&template_obj, &keys.lines, &line_arr)?;
            }
            templates_js.push(&template_obj);
            templates_by_key.insert(key, (template_id, template_owns_lines));
        }
        if templates_js.length() > 0 {
            Reflect::set(packet, &keys.mesh_templates, &templates_js)?;
        }
        Ok(())
    })?;

    let bodies = Array::new_with_length(meshes.bodies.len() as u32);
    for (idx, entry) in meshes.bodies.iter().enumerate() {
        let key = TemplateBufferKey::of(entry);
        let value = if let Some(&(template_id, template_owns_lines)) = templates_by_key.get(&key) {
            template_instance_to_js(
                entry,
                template_id,
                !template_owns_lines,
                Some(&mut shared_buffers),
            )?
        } else {
            let hash = meshes.body_hashes.get(idx).copied().flatten();
            mesh_entry_to_js(entry, hash, Some(&mut shared_buffers))?
        };
        bodies.set(idx as u32, value);
    }
    Reflect::set(packet, &"bodies".into(), &bodies)?;
    let models = Array::new_with_length(meshes.models.len() as u32);
    MESH_JS_KEYS.with(|keys| -> Result<(), JsValue> {
        for (idx, entry) in meshes.models.iter().enumerate() {
            let value = if retained_models.get(idx) == Some(&true) {
                let stub = Object::new();
                Reflect::set(&stub, &keys.id, &JsValue::from_str(&entry.id))?;
                Reflect::set(&stub, &keys.retain, &JsValue::TRUE)?;
                stub.into()
            } else {
                let key = TemplateBufferKey::of(entry);
                if let Some(&(template_id, template_owns_lines)) = templates_by_key.get(&key) {
                    template_instance_to_js(
                        entry,
                        template_id,
                        !template_owns_lines,
                        Some(&mut shared_buffers),
                    )?
                } else {
                    mesh_entry_to_js(entry, None, Some(&mut shared_buffers))?
                }
            };
            models.set(idx as u32, value);
        }
        Ok(())
    })?;
    Reflect::set(packet, &"models".into(), &models)?;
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
        // Pack 2D point rings directly into Float32Arrays instead of
        // JSON-serializing tens of thousands of `{x, y}` objects.
        let pack_ring = |points: &[Vec2]| -> Float32Array {
            let mut flat = Vec::with_capacity(points.len() * 2);
            for p in points {
                flat.push(p.x as f32);
                flat.push(p.y as f32);
            }
            Float32Array::from(flat.as_slice())
        };
        let json = serde_json::to_string(&BaseMeta {
            board: BoardMeta {
                models: &self.preview.models,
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

        let contours = self.contours();
        let js_contours = Array::new_with_length(contours.len() as u32);
        for (i, contour) in contours.iter().enumerate() {
            let entry = Object::new();
            Reflect::set(&entry, &"hole".into(), &contour.hole.into()).map_err(js_error)?;
            Reflect::set(&entry, &"points".into(), &pack_ring(&contour.points))
                .map_err(js_error)?;
            js_contours.set(i as u32, entry.into());
        }
        Reflect::set(&board, &"contours".into(), &js_contours).map_err(js_error)?;

        match self.board_source()? {
            CaseBoardSource::Prebuilt(meshes) => {
                let prebuilt = Object::new();
                Reflect::set(&prebuilt, &"key".into(), &meshes.key.as_str().into())
                    .map_err(js_error)?;
                Reflect::set(&prebuilt, &"buffer".into(), &meshes.buffer).map_err(js_error)?;
                Reflect::set(&board, &"prebuilt".into(), &prebuilt).map_err(js_error)?;
            }
            CaseBoardSource::Surfaces(preview) => {
                let js_holes = Array::new_with_length(preview.holes.len() as u32);
                for (i, hole) in preview.holes.iter().enumerate() {
                    js_holes.set(i as u32, pack_ring(hole).into());
                }
                Reflect::set(&board, &"holes".into(), &js_holes).map_err(js_error)?;

                let js_surfaces = Array::new_with_length(preview.surfaces.len() as u32);
                for (i, surface) in preview.surfaces.iter().enumerate() {
                    let entry = Object::new();
                    Reflect::set(&entry, &"layer".into(), &surface.layer.as_str().into())
                        .map_err(js_error)?;
                    Reflect::set(&entry, &"width".into(), &surface.width.into())
                        .map_err(js_error)?;
                    Reflect::set(&entry, &"filled".into(), &surface.filled.into())
                        .map_err(js_error)?;
                    if !surface.text.is_empty() {
                        Reflect::set(&entry, &"text".into(), &surface.text.as_str().into())
                            .map_err(js_error)?;
                    }
                    if surface.rotation != 0.0 {
                        Reflect::set(&entry, &"rotation".into(), &surface.rotation.into())
                            .map_err(js_error)?;
                    }
                    if surface.text_size != 0.0 {
                        Reflect::set(&entry, &"textSize".into(), &surface.text_size.into())
                            .map_err(js_error)?;
                    }
                    Reflect::set(&entry, &"points".into(), &pack_ring(&surface.points))
                        .map_err(js_error)?;
                    js_surfaces.set(i as u32, entry.into());
                }
                Reflect::set(&board, &"surfaces".into(), &js_surfaces).map_err(js_error)?;
            }
        }

        Ok(self.object.get_or_init(|| object).clone())
    }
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

        let models = Reflect::get(&packet, &"models".into())
            .unwrap()
            .dyn_into::<Array>()
            .unwrap();
        assert_eq!(models.length(), 3);
        let sw0_mesh = Reflect::get(&models.get(0), &"mesh".into()).unwrap();
        assert_eq!(
            Reflect::get(&sw0_mesh, &"templateId".into())
                .unwrap()
                .as_f64(),
            Some(0.0)
        );
        assert!(
            Reflect::get(&sw0_mesh, &"positions".into())
                .unwrap()
                .is_undefined()
        );
        assert!(
            Reflect::get(&models.get(0), &"lines".into())
                .unwrap()
                .is_undefined()
        );

        let usb_mesh = Reflect::get(&models.get(2), &"mesh".into()).unwrap();
        assert!(
            Reflect::get(&usb_mesh, &"templateId".into())
                .unwrap()
                .is_undefined()
        );
        assert!(
            Reflect::get(&usb_mesh, &"geometryHash".into())
                .unwrap()
                .is_bigint()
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
}
