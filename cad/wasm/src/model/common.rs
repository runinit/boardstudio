use js_sys::{Float32Array, Object, Reflect, Uint8Array};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

#[derive(Clone)]
pub(crate) struct MeshData {
    pub(crate) positions: Vec<f32>,
    pub(crate) normals: Vec<f32>,
    /// Precomputed split feature edges (`3 * N` floats each), matching
    /// `BodyInput.edgeStarts`/`edgeEnds`. `Some` only for generated case
    /// bodies; keycaps and vendor STEP keep `None`.
    pub(crate) edge_starts: Option<Vec<f32>>,
    pub(crate) edge_ends: Option<Vec<f32>>,
}

pub(crate) struct BodyMeshData {
    pub(crate) id: String,
    pub(crate) name: String,
    /// Shared with the exact-model cache entry; never deep-clone float buffers.
    pub(crate) mesh: std::rc::Rc<MeshData>,
}

pub(crate) struct CaseResultData {
    pub(crate) revision: u64,
    pub(crate) step: Vec<u8>,
    pub(crate) mesh: MeshData,
    pub(crate) bodies: Option<Vec<BodyMeshData>>,
}

pub(crate) fn deserialize<T: for<'de> Deserialize<'de>>(input: JsValue) -> Result<T, JsValue> {
    serde_wasm_bindgen::from_value(input)
        .map_err(|error| js_error(format!("Invalid CAD input: {error}")))
}

pub(crate) fn deserialize_json<T: for<'de> Deserialize<'de>>(input: &str) -> Result<T, JsValue> {
    // Worker-side JSON-string entrypoints skip the `JSON.parse` +
    // `serde_wasm_bindgen::from_value` round trip on already-serialized inputs.
    serde_json::from_str(input).map_err(|error| js_error(format!("Invalid CAD input: {error}")))
}

pub(crate) fn js_error(message: impl ToString) -> JsValue {
    JsValue::from_str(&message.to_string())
}

pub(crate) fn set(target: &Object, key: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(target, &JsValue::from_str(key), value)?;
    Ok(())
}

fn set_edge_arrays(value: &Object, mesh: &MeshData) -> Result<(), JsValue> {
    // Both halves travel together (or both stay omitted); an empty pair is a
    // valid "precomputed: 0 feature edges" signal.
    if let (Some(starts), Some(ends)) = (mesh.edge_starts.as_ref(), mesh.edge_ends.as_ref()) {
        set(value, "edgeStarts", &Float32Array::from(starts.as_slice()))?;
        set(value, "edgeEnds", &Float32Array::from(ends.as_slice()))?;
    }
    Ok(())
}

pub(crate) fn mesh_to_js(mesh: &MeshData) -> Result<JsValue, JsValue> {
    let value = Object::new();
    set(
        &value,
        "positions",
        &Float32Array::from(mesh.positions.as_slice()),
    )?;
    set(
        &value,
        "normals",
        &Float32Array::from(mesh.normals.as_slice()),
    )?;
    set_edge_arrays(&value, mesh)?;
    Ok(value.into())
}

pub(crate) fn case_result_to_js(result: CaseResultData) -> Result<JsValue, JsValue> {
    let value = Object::new();
    set(
        &value,
        "revision",
        &JsValue::from_f64(result.revision as f64),
    )?;
    set(&value, "step", &Uint8Array::from(result.step.as_slice()))?;
    set(&value, "mesh", &mesh_to_js(&result.mesh)?)?;

    if let Some(body_data) = result.bodies {
        let bodies = js_sys::Array::new();
        for body in body_data {
            let value = Object::new();
            set(&value, "id", &JsValue::from_str(&body.id))?;
            set(&value, "name", &JsValue::from_str(&body.name))?;
            set(
                &value,
                "positions",
                &Float32Array::from(body.mesh.positions.as_slice()),
            )?;
            set(
                &value,
                "normals",
                &Float32Array::from(body.mesh.normals.as_slice()),
            )?;
            set_edge_arrays(&value, &body.mesh)?;
            bodies.push(&value);
        }
        set(&value, "bodies", &bodies)?;
    }

    Ok(value.into())
}
