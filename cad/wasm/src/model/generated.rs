use super::common::{
    BodyMeshData, CaseResultData, MeshData, case_result_to_js, deserialize, deserialize_json,
    js_error, mesh_to_js, set,
};
use boardstudio_contracts::{
    ExportMeshOptions, PreparedCaseAssemblyIR, PreparedCaseIR, StlVerificationReport,
};
use js_sys::{Object, Reflect, Uint8Array};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

const MAX_REVISION: u64 = 9_007_199_254_740_991;

#[path = "generated/cache.rs"]
mod cache;

/// Returns the verified STL bytes as `stl: Uint8Array` and their `report`.
#[wasm_bindgen]
pub fn export_stl_body(input: JsValue, options: JsValue) -> Result<JsValue, JsValue> {
    let ir: PreparedCaseIR = deserialize(input)?;
    let options = if options.is_undefined() || options.is_null() {
        ExportMeshOptions::default()
    } else {
        deserialize(options)?
    };
    let (stl, report) = export_stl_body_data(&ir, options).map_err(js_error)?;
    let result = Object::new();
    set(&result, "stl", &Uint8Array::from(stl.as_slice()))?;
    set(
        &result,
        "report",
        &serde_wasm_bindgen::to_value(&report).map_err(js_error)?,
    )?;
    Ok(result.into())
}

fn export_stl_body_data(
    ir: &PreparedCaseIR,
    options: ExportMeshOptions,
) -> Result<(Vec<u8>, StlVerificationReport), String> {
    let model = cache::manufacturing_model(ir)?;
    boardstudio_cad::export_stl_with_report(&model, options)
        .map_err(|error| format!("Case body '{}': {error}", ir.body.id))
}

/// Preview one case body from an already-serialized `PreparedCaseIR` JSON string.
#[wasm_bindgen]
pub fn preview_body_json(
    input_json: &str,
    key: String,
    progress: js_sys::Function,
    allow_fast_preview: Option<bool>,
) -> Result<JsValue, JsValue> {
    let ir: PreparedCaseIR = deserialize_json(input_json)?;
    let (mesh, exact) =
        preview_body_data(&ir, &key, allow_fast_preview.unwrap_or(false), |phase| {
            progress
                .call1(&JsValue::NULL, &JsValue::from_str(phase))
                .map(|_| ())
                .map_err(|_| "Progress callback failed".to_string())
        })
        .map_err(js_error)?;
    let result = mesh_to_js(&mesh)?;
    Reflect::set(
        &result,
        &JsValue::from_str("exact"),
        &JsValue::from_bool(exact),
    )?;
    Ok(result)
}

/// Warm the exact-model cache (model AND mesh) for one body without
/// transferring the mesh. `Exact`/`ExportStep` pre-warming calls this
/// instead of `preview_body_json` so no discarded `Float32Array` is allocated,
/// while `export_cached_assembly_json` still hits fully warm entries.
#[wasm_bindgen]
pub fn warm_exact_body_json(input_json: &str, key: String) -> Result<JsValue, JsValue> {
    let ir: PreparedCaseIR = deserialize_json(input_json)?;
    cache::body(&ir, &key, true, &mut |_| Ok(())).map_err(js_error)?;
    Ok(JsValue::from_bool(true))
}

fn preview_body_data(
    ir: &PreparedCaseIR,
    key: &str,
    allow_fast_preview: bool,
    mut progress: impl FnMut(&'static str) -> Result<(), String>,
) -> Result<(std::rc::Rc<MeshData>, bool), String> {
    let entry = if allow_fast_preview {
        cache::preview_mesh_only(ir, key, &mut progress)?
    } else {
        cache::body(ir, key, true, &mut progress)?
    };
    entry
        .mesh
        .as_ref()
        .cloned()
        .map(|mesh| (mesh, entry.model.is_some()))
        .ok_or_else(|| "Case preview has no mesh".into())
}

fn assembly_entries(
    ir: &PreparedCaseAssemblyIR,
    keys: &[String],
    want_mesh: bool,
) -> Result<Vec<std::rc::Rc<cache::CachedBody>>, String> {
    if ir.bodies.is_empty() {
        return Err("Case assembly requires at least one body".into());
    }
    if ir.revision > MAX_REVISION {
        return Err("Invalid CAD revision".into());
    }
    if keys.len() != ir.bodies.len() {
        return Err("Invalid CAD cache keys".into());
    }
    if ir.bodies.iter().any(|body| body.revision != ir.revision) {
        return Err("Case assembly contains a stale body revision".into());
    }
    ir.bodies
        .iter()
        .zip(keys)
        .map(|(body, key)| cache::body(body, key, want_mesh, &mut |_| Ok(())))
        .collect()
}

fn assembly_step(
    ir: &PreparedCaseAssemblyIR,
    entries: &[std::rc::Rc<cache::CachedBody>],
) -> Result<Vec<u8>, String> {
    let bodies = ir
        .bodies
        .iter()
        .zip(entries)
        .map(|(body, entry)| {
            Ok(boardstudio_cad::StepBody {
                id: &body.body.id,
                name: &body.body.name,
                model: entry.exact_model()?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    boardstudio_cad::export_step_bodies(&bodies)
}

fn full_assembly_data(
    ir: &PreparedCaseAssemblyIR,
    keys: &[String],
) -> Result<CaseResultData, String> {
    let entries = assembly_entries(ir, keys, true)?;
    let step = assembly_step(ir, &entries)?;
    let bodies = ir
        .bodies
        .iter()
        .zip(&entries)
        .map(|(body, entry)| {
            let mesh = entry
                .mesh
                .clone()
                .ok_or("Exact assembly body has no mesh")?;
            Ok(BodyMeshData {
                id: body.body.id.clone(),
                name: body.body.name.clone(),
                mesh,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let total: usize = bodies.iter().map(|body| body.mesh.positions.len()).sum();
    let mut mesh = MeshData {
        positions: Vec::with_capacity(total),
        normals: Vec::with_capacity(total),
    };
    for body in &bodies {
        mesh.positions.extend_from_slice(&body.mesh.positions);
        mesh.normals.extend_from_slice(&body.mesh.normals);
    }
    Ok(CaseResultData {
        revision: ir.revision,
        step,
        mesh,
        bodies: Some(bodies),
    })
}

fn step_only_data(ir: &PreparedCaseAssemblyIR, keys: &[String]) -> Result<(u64, Vec<u8>), String> {
    // Cold STEP exports reuse warm exact models but never publish new entries,
    // so manufacturing exports cannot evict warm previews.
    if ir.bodies.is_empty() {
        return Err("Case assembly requires at least one body".into());
    }
    if ir.revision > MAX_REVISION {
        return Err("Invalid CAD revision".into());
    }
    if keys.len() != ir.bodies.len() {
        return Err("Invalid CAD cache keys".into());
    }
    if ir.bodies.iter().any(|body| body.revision != ir.revision) {
        return Err("Case assembly contains a stale body revision".into());
    }
    let models = ir
        .bodies
        .iter()
        .map(cache::manufacturing_model)
        .collect::<Result<Vec<_>, _>>()?;
    let bodies = ir
        .bodies
        .iter()
        .zip(&models)
        .map(|(body, model)| {
            Ok(boardstudio_cad::StepBody {
                id: &body.body.id,
                name: &body.body.name,
                model,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((ir.revision, boardstudio_cad::export_step_bodies(&bodies)?))
}

/// Export a prepared case assembly from already-serialized JSON payloads.
#[wasm_bindgen]
pub fn export_cached_assembly_json(
    input_json: &str,
    keys_json: &str,
    step_only: bool,
) -> Result<JsValue, JsValue> {
    let ir: PreparedCaseAssemblyIR = deserialize_json(input_json)?;
    let keys: Vec<String> = deserialize_json(keys_json)?;
    if !step_only {
        return case_result_to_js(full_assembly_data(&ir, &keys).map_err(js_error)?);
    }
    let (revision, step) = step_only_data(&ir, &keys).map_err(js_error)?;
    let result = Object::new();
    set(&result, "revision", &JsValue::from_f64(revision as f64))?;
    set(&result, "step", &Uint8Array::from(step.as_slice()))?;
    Ok(result.into())
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GeneratedBodyAnalysisOptions {
    target_deflection_mm: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeneratedSourceFaceDto {
    solid_index: u32,
    shell_index: u32,
    face_index: u32,
    support_kind: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeneratedFaceOccurrenceDto {
    source_face_index: u32,
    solid_occurrence_index: u32,
}

#[cfg(test)]
fn generated_body_analysis_data(
    ir: &PreparedCaseIR,
    options: GeneratedBodyAnalysisOptions,
) -> Result<boardstudio_cad::GeneratedAnalysisMesh, String> {
    if ir.revision > MAX_REVISION || ir.body.id.trim().is_empty() {
        return Err("Invalid generated analysis body identity or revision".into());
    }
    // Reuse exact geometry only; analysis is never part of ordinary preview admission.
    let entry = cache::analysis_body(ir)?;
    boardstudio_cad::mesh_profile_for_analysis(entry.exact_model()?, options.target_deflection_mm)
}

#[wasm_bindgen]
pub fn analyze_generated_body(input: JsValue, options: JsValue) -> Result<JsValue, JsValue> {
    let ir: PreparedCaseIR = deserialize(input)?;
    // serde-wasm-bindgen's struct access does not enumerate unknown JS keys.
    let object = options
        .dyn_ref::<Object>()
        .ok_or_else(|| js_error("Invalid generated analysis options: expected object"))?;
    if !options.is_object()
        || js_sys::Array::is_array(&options)
        || Object::keys(object)
            .iter()
            .any(|key| key.as_string().as_deref() != Some("targetDeflectionMm"))
    {
        return Err(js_error(
            "Invalid generated analysis options: unknown option",
        ));
    }
    let options: GeneratedBodyAnalysisOptions = serde_wasm_bindgen::from_value(options)
        .map_err(|error| js_error(format!("Invalid generated analysis options: {error}")))?;
    if ir.revision > MAX_REVISION || ir.body.id.trim().is_empty() {
        return Err(js_error(
            "Invalid generated analysis body identity or revision",
        ));
    }
    let entry = cache::analysis_body(&ir).map_err(js_error)?;
    let prepared = boardstudio_cad::qualification::prepare_generated_analysis(
        entry.exact_model().map_err(js_error)?,
        options.target_deflection_mm,
    )
    .map_err(js_error)?;
    let boardstudio_cad::qualification::PreparedAnalysisView::Generated(view) =
        prepared.export_view()
    else {
        unreachable!()
    };
    let analysis = view.emission;
    let source_faces: Vec<_> = analysis
        .source_faces
        .iter()
        .map(|face| {
            Ok(GeneratedSourceFaceDto {
                solid_index: u32::try_from(face.solid_index).map_err(js_error)?,
                shell_index: u32::try_from(face.shell_index).map_err(js_error)?,
                face_index: u32::try_from(face.face_index).map_err(js_error)?,
                support_kind: face.support_kind.clone(),
            })
        })
        .collect::<Result<Vec<_>, JsValue>>()?;
    let face_occurrences: Vec<_> = view
        .face_occurrences
        .iter()
        .map(|face| {
            Ok(GeneratedFaceOccurrenceDto {
                source_face_index: u32::try_from(face.source_face_index).map_err(js_error)?,
                solid_occurrence_index: u32::try_from(face.solid_occurrence_index)
                    .map_err(js_error)?,
            })
        })
        .collect::<Result<Vec<_>, JsValue>>()?;
    let tags = analysis
        .triangle_face_occurrence_indices
        .iter()
        .map(|index| {
            u32::try_from(*index).map_err(|_| js_error("Generated analysis face index exceeds u32"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let result = Object::new();
    set(&result, "bodyId", &JsValue::from_str(&ir.body.id))?;
    set(&result, "revision", &JsValue::from_f64(ir.revision as f64))?;
    set(
        &result,
        "surfacePositionsMmF64",
        &js_sys::Float64Array::from(analysis.positions_mm_f64.as_slice()).into(),
    )?;
    set(
        &result,
        "triangleFaceOccurrenceIndices",
        &js_sys::Uint32Array::from(tags.as_slice()).into(),
    )?;
    set(
        &result,
        "sourceFaces",
        &serde_wasm_bindgen::to_value(&source_faces).map_err(js_error)?,
    )?;
    set(
        &result,
        "faceOccurrences",
        &serde_wasm_bindgen::to_value(&face_occurrences).map_err(js_error)?,
    )?;
    set(
        &result,
        "analysisErrorBoundMm",
        &prepared
            .source_qualification()
            .total_bound_mm()
            .map(JsValue::from_f64)
            .unwrap_or(JsValue::NULL),
    )?;
    set(
        &result,
        "meshClosedOriented",
        &JsValue::from_bool(analysis.mesh_closed_oriented),
    )?;
    set(
        &result,
        "deflectionMm",
        &JsValue::from_f64(analysis.deflection_mm),
    )?;
    super::qualified::add_reports(&result, &prepared)?;
    set(
        &result,
        "analysisHandle",
        &super::qualified::generated_handle(prepared, ir.body.id, ir.revision).into(),
    )?;
    Ok(result.into())
}

#[cfg(test)]
#[path = "generated/tests.rs"]
mod tests;
