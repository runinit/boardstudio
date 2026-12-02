use super::super::{
    CaseSceneBase, LivePreviewBuffers, SceneMeshBuffers, SceneMeshEntry, body_patch::BodyPatch,
    parse_css_color,
};
use super::Canvas;
use crate::dom::js_error;
use boardstudio_model::model::{Contour, PcbModel, PcbSurface, Pose2, Vec2};
use js_sys::{Array, Float32Array, JSON, Object, Reflect};
use serde_json::Value;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};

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
    let mesh = Object::new();
    if let Some(hash) = geometry_hash {
        // Forwarded to the renderer's `MeshInput.geometryHash` so upload
        // skips re-hashing every float. Sent as BigInt: a full-range u64
        // does not survive JS f64 numbers.
        Reflect::set(
            &mesh,
            &"geometryHash".into(),
            &JsValue::bigint_from_str(&hash.to_string()),
        )?;
    }
    Reflect::set(&mesh, &"positions".into(), &typed_array(&entry.positions))?;
    Reflect::set(&mesh, &"normals".into(), &typed_array(&entry.normals))?;
    if let Some(colors) = &entry.colors {
        Reflect::set(&mesh, &"colors".into(), &typed_array(colors))?;
    }
    let obj = Object::new();
    Reflect::set(&obj, &"id".into(), &JsValue::from_str(&entry.id))?;
    Reflect::set(&obj, &"mesh".into(), &mesh)?;
    if let Some(name) = &entry.name {
        Reflect::set(&obj, &"name".into(), &JsValue::from_str(name))?;
    }
    if let Some(color) = &entry.color {
        Reflect::set(&obj, &"color".into(), &JsValue::from_str(color))?;
    }
    if let Some(explosion_group) = &entry.explosion_group {
        Reflect::set(
            &obj,
            &"explosionGroup".into(),
            &JsValue::from_str(explosion_group),
        )?;
    }
    if let Some(lines) = &entry.lines {
        Reflect::set(&obj, &"lines".into(), &typed_array(lines))?;
    }
    Ok(obj.into())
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
    let bodies = Array::new_with_length(meshes.bodies.len() as u32);
    for (idx, entry) in meshes.bodies.iter().enumerate() {
        let hash = meshes.body_hashes.get(idx).copied().flatten();
        bodies.set(idx as u32, mesh_entry_to_js(entry, hash, None)?);
    }
    Reflect::set(packet, &"bodies".into(), &bodies)?;
    let models = Array::new_with_length(meshes.models.len() as u32);
    // All source allocations stay alive through the borrow of meshes, so an
    // address cannot be recycled while building this packet. JS owns each copy
    // and the renderer reads it synchronously without mutating or transferring it.
    let mut model_buffers = HashMap::new();
    for (idx, entry) in meshes.models.iter().enumerate() {
        let value = if retained_models.get(idx) == Some(&true) {
            let stub = Object::new();
            Reflect::set(&stub, &"id".into(), &entry.id.as_str().into())?;
            Reflect::set(&stub, &"retain".into(), &JsValue::TRUE)?;
            stub.into()
        } else {
            mesh_entry_to_js(entry, None, Some(&mut model_buffers))?
        };
        models.set(idx as u32, value);
    }
    Reflect::set(packet, &"models".into(), &models)?;
    Ok(())
}

impl CaseSceneBase {
    fn object(&self) -> Result<Object, String> {
        if let Some(object) = self.object.get() {
            return Ok(object.clone());
        }
        #[derive(serde::Serialize)]
        struct Board<'a> {
            contours: &'a [Contour],
            holes: &'a [Vec<Vec2>],
            models: &'a [PcbModel],
            revision: u64,
            surfaces: &'a [PcbSurface],
            thickness: f64,
        }
        #[derive(serde::Serialize)]
        struct Reference {
            elevation: f64,
            pose: Pose2,
        }
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Base<'a> {
            board: Board<'a>,
            module_bodies: [(); 0],
            reference: Option<Reference>,
        }
        // Stream the typed board into one string and parse it on the JS side.
        // The cached object is released with the PCB that owns it.
        let json = serde_json::to_string(&Base {
            board: Board {
                contours: self.contours(),
                holes: &self.preview.holes,
                models: &self.preview.models,
                revision: 0,
                surfaces: &self.preview.surfaces,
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
