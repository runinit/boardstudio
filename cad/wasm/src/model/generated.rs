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

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct AssemblyTiming {
    bodies: Vec<cache::BodyTiming>,
    export_ms: f64,
}

fn with_timing(result: JsValue, timing: &impl Serialize) -> Result<JsValue, JsValue> {
    Reflect::set(
        &result,
        &JsValue::from_str("timing"),
        &serde_wasm_bindgen::to_value(timing).map_err(js_error)?,
    )?;
    Ok(result)
}

/// Returns the verified STL bytes as `stl: Uint8Array` and their `report`.
#[wasm_bindgen]
pub fn export_stl_body(input: JsValue, options: JsValue) -> Result<JsValue, JsValue> {
    let pre_start = cache::now_ms();
    let ir: PreparedCaseIR = deserialize(input)?;
    let options = if options.is_undefined() || options.is_null() {
        ExportMeshOptions::default()
    } else {
        deserialize(options)?
    };
    let parse_ms = (cache::now_ms() - pre_start).max(0.0);
    let (stl, report, mut timing) = export_stl_body_data_timed(&ir, options).map_err(js_error)?;
    timing.pre_ms += parse_ms;
    let result = Object::new();
    set(&result, "stl", &Uint8Array::from(stl.as_slice()))?;
    set(
        &result,
        "report",
        &serde_wasm_bindgen::to_value(&report).map_err(js_error)?,
    )?;
    with_timing(result.into(), &timing)
}

#[cfg(test)]
fn export_stl_body_data(
    ir: &PreparedCaseIR,
    options: ExportMeshOptions,
) -> Result<(Vec<u8>, StlVerificationReport), String> {
    export_stl_body_data_timed(ir, options).map(|(stl, report, _)| (stl, report))
}

fn export_stl_body_data_timed(
    ir: &PreparedCaseIR,
    options: ExportMeshOptions,
) -> Result<(Vec<u8>, StlVerificationReport, cache::BodyTiming), String> {
    let (model, mut timing) = cache::manufacturing_model_timed(ir)?;
    let export_start = cache::now_ms();
    let (stl, report) = boardstudio_cad::export_stl_with_report(&model, options)
        .map_err(|error| format!("Case body '{}': {error}", ir.body.id))?;
    timing.export_ms = (cache::now_ms() - export_start).max(0.0);
    Ok((stl, report, timing))
}

/// Preview one case body from an already-serialized `PreparedCaseIR` JSON string.
#[wasm_bindgen]
pub fn preview_body_json(
    input_json: &str,
    key: String,
    progress: js_sys::Function,
) -> Result<JsValue, JsValue> {
    let pre_start = cache::now_ms();
    let ir: PreparedCaseIR = deserialize_json(input_json)?;
    let parse_ms = (cache::now_ms() - pre_start).max(0.0);
    let (mesh, mut timing) = preview_body_data(&ir, &key, |phase| {
        progress
            .call1(&JsValue::NULL, &JsValue::from_str(phase))
            .map(|_| ())
            .map_err(|_| "Progress callback failed".to_string())
    })
    .map_err(js_error)?;
    timing.pre_ms += parse_ms;
    let result = mesh_to_js(&mesh)?;
    // Every CAD preview is tessellated from the cached body's exact B-rep.
    Reflect::set(&result, &JsValue::from_str("exact"), &JsValue::TRUE)?;
    with_timing(result, &timing)
}

/// Warm the exact-model cache (model AND mesh) for one body without
/// transferring the mesh. The worker's `Exact` pre-warming calls this
/// instead of `preview_body_json` so no discarded `Float32Array` is allocated,
/// while `export_cached_assembly_json` still hits fully warm entries.
#[wasm_bindgen]
pub fn warm_exact_body_json(input_json: &str, key: String) -> Result<JsValue, JsValue> {
    let pre_start = cache::now_ms();
    let ir: PreparedCaseIR = deserialize_json(input_json)?;
    let parse_ms = (cache::now_ms() - pre_start).max(0.0);
    let (_, mut timing) = cache::body_timed(&ir, &key, true, &mut |_| Ok(())).map_err(js_error)?;
    timing.pre_ms += parse_ms;
    let result = Object::new();
    set(&result, "warmed", &JsValue::from_bool(true))?;
    with_timing(result.into(), &timing)
}

fn preview_body_data(
    ir: &PreparedCaseIR,
    key: &str,
    mut progress: impl FnMut(&'static str) -> Result<(), String>,
) -> Result<(std::rc::Rc<MeshData>, cache::BodyTiming), String> {
    let (entry, timing) = cache::body_timed(ir, key, true, &mut progress)?;
    entry
        .mesh
        .clone()
        .map(|mesh| (mesh, timing))
        .ok_or_else(|| "Case preview has no mesh".into())
}

fn assembly_data_timed(
    ir: &PreparedCaseAssemblyIR,
    keys: &[String],
    step_only: bool,
) -> Result<(CaseResultData, AssemblyTiming), String> {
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
    // Keep every exact model alive through export, even across LRU evictions.
    let mut models = Vec::with_capacity(ir.bodies.len());
    let mut timings = Vec::with_capacity(ir.bodies.len());
    let mut bodies = (!step_only).then(|| Vec::with_capacity(ir.bodies.len()));
    for (body, key) in ir.bodies.iter().zip(keys) {
        let (model, timing) = if let Some(bodies) = &mut bodies {
            let (entry, timing) = cache::body_timed(body, key, true, &mut |_| Ok(()))?;
            bodies.push(BodyMeshData {
                id: body.body.id.clone(),
                name: body.body.name.clone(),
                mesh: entry
                    .mesh
                    .clone()
                    .ok_or("Exact assembly body has no mesh")?,
            });
            (entry.model.clone(), timing)
        } else {
            // Cold STEP exports publish only to the export cache, preserving warm previews.
            cache::manufacturing_model_timed(body)?
        };
        models.push(model);
        timings.push(timing);
    }
    // Full-export timing includes STEP body projection, STEP-only measures serialization.
    let export_start = (!step_only).then(cache::now_ms);
    let step_bodies = ir
        .bodies
        .iter()
        .zip(&models)
        .map(|(body, model)| boardstudio_cad::StepBody {
            id: &body.body.id,
            name: &body.body.name,
            model,
        })
        .collect::<Vec<_>>();
    let export_start = export_start.unwrap_or_else(cache::now_ms);
    let step = boardstudio_cad::export_step_bodies(&step_bodies)?;
    let export_ms = (cache::now_ms() - export_start).max(0.0);

    // The concatenated legacy mesh carries no edges; per-body entries do.
    let mut mesh = MeshData::default();
    if let Some(bodies) = &bodies {
        let total = bodies.iter().map(|body| body.mesh.positions.len()).sum();
        mesh.positions.reserve_exact(total);
        mesh.normals.reserve_exact(total);
        for body in bodies {
            mesh.positions.extend_from_slice(&body.mesh.positions);
            mesh.normals.extend_from_slice(&body.mesh.normals);
        }
    }
    Ok((
        CaseResultData {
            revision: ir.revision,
            step,
            mesh,
            bodies,
        },
        AssemblyTiming {
            bodies: timings,
            export_ms,
        },
    ))
}

/// Export a prepared case assembly from already-serialized JSON payloads.
#[wasm_bindgen]
pub fn export_cached_assembly_json(
    input_json: &str,
    keys_json: &str,
    step_only: bool,
) -> Result<JsValue, JsValue> {
    let pre_start = cache::now_ms();
    let ir: PreparedCaseAssemblyIR = deserialize_json(input_json)?;
    let keys: Vec<String> = deserialize_json(keys_json)?;
    let parse_ms = (cache::now_ms() - pre_start).max(0.0);
    let (data, mut timing) = assembly_data_timed(&ir, &keys, step_only).map_err(js_error)?;
    if let Some(first) = timing.bodies.first_mut() {
        first.pre_ms += parse_ms;
    }
    with_timing(case_result_to_js(data)?, &timing)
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
    boardstudio_cad::mesh_profile_for_analysis(&entry.model, options.target_deflection_mm)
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
        &entry.model,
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
