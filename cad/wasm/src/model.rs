mod collision;
mod qualified;
pub use qualified::{AnalysisHandle, query_qualified_collision_mesh_pair};
mod generated;
mod keycaps;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod source_validation_tests;
mod vendor_step;

pub use collision::query_collision_mesh_pair;
pub use generated::{
    analyze_generated_body, build_assembly, build_case, export_cached_assembly, export_stl_body,
    preview_body,
};
// JSON-string entrypoints (`build_case_json`, `preview_body_json`,
// `build_assembly_json`, `export_cached_assembly_json`, `warm_exact_body_json`)
// stay exported from `generated` for the worker boundary without a crate-level
// re-export until Rust-side callers exist.
pub use keycaps::build_keycaps;
pub use vendor_step::{bake_bundled_step_model, read_baked_step_model, read_step_model};

use js_sys::{Float32Array, Object, Reflect, Uint8Array};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

#[derive(Clone)]
pub(crate) struct MeshData {
    pub(crate) positions: Vec<f32>,
    pub(crate) normals: Vec<f32>,
}

pub(crate) struct BodyMeshData {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) mesh: MeshData,
}

pub(crate) struct CaseResultData {
    pub(crate) revision: u64,
    pub(crate) step: Vec<u8>,
    pub(crate) mesh: MeshData,
    pub(crate) bodies: Option<Vec<BodyMeshData>>,
}

fn deserialize<T: for<'de> Deserialize<'de>>(input: JsValue) -> Result<T, JsValue> {
    serde_wasm_bindgen::from_value(input)
        .map_err(|error| js_error(format!("Invalid CAD input: {error}")))
}

pub(crate) fn deserialize_json<T: for<'de> Deserialize<'de>>(input: &str) -> Result<T, JsValue> {
    // Worker-side JSON-string entrypoints skip the `JSON.parse` +
    // `serde_wasm_bindgen::from_value` round trip on already-serialized inputs.
    serde_json::from_str(input).map_err(|error| js_error(format!("Invalid CAD input: {error}")))
}

fn js_error(message: impl ToString) -> JsValue {
    JsValue::from_str(&message.to_string())
}

fn set(target: &Object, key: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(target, &JsValue::from_str(key), value)?;
    Ok(())
}

fn mesh_to_js(mesh: &MeshData) -> Result<JsValue, JsValue> {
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
    Ok(value.into())
}

fn case_result_to_js(result: CaseResultData) -> Result<JsValue, JsValue> {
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
            bodies.push(&value);
        }
        set(&value, "bodies", &bodies)?;
    }

    Ok(value.into())
}
