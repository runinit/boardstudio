use super::types::js_message;
use crate::cad_jobs::{
    CadBodyMesh, CadCollisionMeshPair, CadCollisionQuery, CadMesh, CadResult, CadStepAccuracy,
    CadStepLineOccurrence, CadVendorStep, MAX_COLLISION_QUERY_BYTES, validate_triangle_tag_buffers,
};
use js_sys::{Array, Float32Array, Float64Array, Object, Reflect, Uint8Array, Uint32Array};
use serde::{Deserialize, Serialize};
use wasm_bindgen::{JsCast, JsValue};

pub(super) fn js_get(value: &JsValue, field: &str) -> Result<JsValue, String> {
    Reflect::get(value, &field.into()).map_err(js_message)
}

pub(super) fn parse_u53(value: &JsValue, label: &str) -> Result<u64, String> {
    let number = value
        .as_f64()
        .ok_or_else(|| format!("{label} must be a number"))?;
    if !number.is_finite()
        || number < 0.0
        || number.fract() != 0.0
        || number > crate::cad_jobs::MAX_CAD_REVISION as f64
    {
        return Err(format!("{label} is not an exact u53"));
    }
    Ok(number as u64)
}

fn shallow_without_keys(value: &JsValue, omit: &[&str]) -> Result<JsValue, String> {
    let object = value
        .dyn_ref::<Object>()
        .ok_or("metadata object required")?;
    let copy = Object::assign(&Object::new(), object);
    for key in omit {
        Reflect::delete_property(&copy, &(*key).into()).map_err(js_message)?;
    }
    Ok(copy.into())
}

fn nullable_field<T>(
    value: &JsValue,
    field: &str,
    decode: impl FnOnce(JsValue) -> Result<T, String>,
) -> Result<Option<T>, String> {
    let field = js_get(value, field)?;
    if field.is_null() || field.is_undefined() {
        Ok(None)
    } else {
        decode(field).map(Some)
    }
}

fn decode_json<T: serde::de::DeserializeOwned>(value: &JsValue) -> Result<T, String> {
    // Both ends of the worker protocol are ours and nothing is persisted, so
    // decode typed metadata through a JSON string instead of serde_wasm_bindgen.
    // Binary channels (typed-array buffers) bypass this helper entirely.
    let text = js_sys::JSON::stringify(value)
        .map_err(js_message)?
        .as_string()
        .ok_or_else(|| "worker message is not JSON-serializable".to_string())?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

fn decode_loose<T: serde::de::DeserializeOwned>(value: JsValue) -> Result<T, String> {
    decode_json(&value)
}

pub(super) fn collision_mesh_buffers(
    meshes: &CadCollisionMeshPair,
) -> [(&'static str, JsValue, js_sys::ArrayBuffer); 4] {
    let left = Float64Array::from(meshes.left_positions_mm_f64.as_slice());
    let left_tags = Uint32Array::from(meshes.left_triangle_face_occurrence_indices.as_slice());
    let right = Float64Array::from(meshes.right_positions_mm_f64.as_slice());
    let right_tags = Uint32Array::from(meshes.right_triangle_face_occurrence_indices.as_slice());
    [
        ("leftPositions", left.clone().into(), left.buffer()),
        ("leftTags", left_tags.clone().into(), left_tags.buffer()),
        ("rightPositions", right.clone().into(), right.buffer()),
        ("rightTags", right_tags.clone().into(), right_tags.buffer()),
    ]
}

pub fn decode_result(value: JsValue) -> Result<CadResult, String> {
    if Reflect::has(&value, &"queryQualification".into()).map_err(js_message)? {
        exact_fields(&value, &["revision", "collision", "queryQualification"])?;
    }
    let revision = parse_u53(&js_get(&value, "revision")?, "CAD result revision")?;
    let step = nullable_field(&value, "step", read_u8_buffer)?.unwrap_or_default();
    let mesh = nullable_field(&value, "mesh", decode_mesh)?;
    let bodies_value = js_get(&value, "bodies")?;
    let body_values = if bodies_value.is_undefined() {
        Array::new()
    } else if Array::is_array(&bodies_value) {
        Array::from(&bodies_value)
    } else {
        return Err("CAD result bodies must be an array when present".into());
    };
    let mut bodies = Vec::with_capacity(body_values.length() as usize);
    for body in body_values.iter() {
        let id = string_field(&body, "id")?;
        let name = string_field(&body, "name")?;
        let CadMesh { positions, normals } = decode_mesh(body.clone())?;
        let (edge_starts, edge_ends) = decode_body_edges(&body)?;
        bodies.push(CadBodyMesh {
            id,
            name,
            positions: positions.into(),
            normals: normals.into(),
            edge_starts,
            edge_ends,
        });
    }
    let bounds = nullable_field(&value, "bounds", decode_loose)?;
    let vendor_step = nullable_field(&value, "vendorStep", decode_vendor_step)?;
    let collision = nullable_field(&value, "collision", decode_loose)?;
    Ok(CadResult {
        query_qualification: optional_strict_field(&value, "queryQualification")?,
        revision,
        step,
        stl: nullable_field(&value, "stl", |bytes| {
            bytes
                .dyn_ref::<Uint8Array>()
                .map(Uint8Array::to_vec)
                .ok_or_else(|| "CAD STL export requires Uint8Array".into())
        })?,
        stl_report: optional_strict_field(&value, "stlReport")?,
        mesh,
        bodies,
        preview_body_ids: optional_strict_field(&value, "previewBodyIds")?.unwrap_or_default(),
        bounds,
        vendor_step,
        collision,
        generated_analysis: nullable_field(&value, "generatedAnalysis", decode_generated_analysis)?,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GeneratedAnalysisMeta {
    body_id: String,
    revision: u64,
    geometry_identity: String,
    source_faces: Vec<crate::cad_jobs::CadGeneratedSourceFace>,
    face_occurrences: Vec<crate::cad_jobs::CadGeneratedFaceOccurrence>,
    analysis_error_bound_mm: Option<f64>,
    mesh_closed_oriented: bool,
    deflection_mm: f64,
}

pub(super) fn decode_generated_analysis(
    value: JsValue,
) -> Result<crate::cad_jobs::CadGeneratedAnalysis, String> {
    validate_generated_payload_fields(&value, true)?;
    let positions_value = js_get(&value, "surfacePositionsMmF64")?;
    let tags_value = js_get(&value, "triangleFaceOccurrenceIndices")?;
    validate_analysis_buffers(&positions_value, &tags_value)?;
    // Strip large typed buffers so strict metadata deserialization checks all metadata
    // and provenance arrays without touching array buffers.
    let meta_js = shallow_without_keys(
        &value,
        &[
            "surfacePositionsMmF64",
            "triangleFaceOccurrenceIndices",
            "analysisMesh",
            "sourceQualification",
            "analysisRef",
        ],
    )?;
    let meta: GeneratedAnalysisMeta = strict_metadata(meta_js)?;
    Ok(crate::cad_jobs::CadGeneratedAnalysis {
        analysis_mesh: optional_strict_field(&value, "analysisMesh")?,
        source_qualification: optional_strict_field(&value, "sourceQualification")?,
        analysis_ref: optional_strict_field(&value, "analysisRef")?,
        body_id: meta.body_id,
        revision: meta.revision,
        geometry_identity: meta.geometry_identity,
        surface_positions_mm_f64: positions_value.unchecked_into::<Float64Array>().to_vec(),
        triangle_face_occurrence_indices: tags_value.unchecked_into::<Uint32Array>().to_vec(),
        source_faces: meta.source_faces,
        face_occurrences: meta.face_occurrences,
        analysis_error_bound_mm: meta.analysis_error_bound_mm,
        mesh_closed_oriented: meta.mesh_closed_oriented,
        deflection_mm: meta.deflection_mm,
    })
}

pub fn validate_generated_payload_fields(
    value: &JsValue,
    has_identity: bool,
) -> Result<(), String> {
    let mut fields = vec![
        "bodyId",
        "revision",
        "surfacePositionsMmF64",
        "triangleFaceOccurrenceIndices",
        "sourceFaces",
        "faceOccurrences",
        "analysisErrorBoundMm",
        "meshClosedOriented",
        "deflectionMm",
    ];
    if has_identity {
        fields.push("geometryIdentity");
    }
    if Reflect::has(value, &"analysisMesh".into()).unwrap_or(false) {
        fields.extend(["analysisMesh", "sourceQualification"]);
        fields.push(if has_identity {
            "analysisRef"
        } else {
            "analysisHandle"
        });
    }
    exact_fields(value, &fields)
        .map_err(|_| "generated analysis has missing or unexpected fields".into())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LineOccurrenceMeta {
    line_occurrence_index: u32,
    trimmed_curve_id: String,
    source_line_id: String,
    curve_set_id: String,
    representation_id: String,
    source_unit_to_mm: f64,
    #[serde(default)]
    declared_uncertainty_mm: Option<f64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VendorStepMeta {
    source_sha256: String,
    source_faces: Vec<crate::cad_jobs::CadStepSourceFace>,
    face_occurrences: Vec<crate::cad_jobs::CadStepFaceOccurrence>,
    precision: Vec<crate::cad_jobs::CadStepPrecision>,
}

pub(super) fn decode_vendor_step(value: JsValue) -> Result<CadVendorStep, String> {
    let v2 = Reflect::has(&value, &"analysisMesh".into()).map_err(js_message)?;
    if v2 {
        exact_fields(
            &value,
            &[
                "sourceSha256",
                "importOptions",
                "sourceFaces",
                "faceOccurrences",
                "precision",
                "accuracy",
                "surfacePositionsMmF64",
                "triangleFaceOccurrenceIndices",
                "lineSegmentsMmF64",
                "lineRenderPositions",
                "lineOccurrences",
                "segmentLineOccurrenceIndices",
                "analysisMesh",
                "sourceQualification",
                "analysisRef",
            ],
        )?;
        validate_analysis_buffers(
            &js_get(&value, "surfacePositionsMmF64")?,
            &js_get(&value, "triangleFaceOccurrenceIndices")?,
        )?;
    }
    let meta_js = shallow_without_keys(
        &value,
        &[
            "importOptions",
            "accuracy",
            "surfacePositionsMmF64",
            "triangleFaceOccurrenceIndices",
            "lineSegmentsMmF64",
            "lineRenderPositions",
            "lineOccurrences",
            "segmentLineOccurrenceIndices",
            "analysisMesh",
            "sourceQualification",
            "analysisRef",
        ],
    )?;
    let meta: VendorStepMeta = if v2 {
        strict_metadata(meta_js)?
    } else {
        decode_loose(meta_js)?
    };
    let import_options = nullable_field(&value, "importOptions", |options| {
        if v2 {
            allowed_fields(&options, &["previewRepairBudgetMm", "targetDeflectionMm"])?;
        }
        decode_loose(options)
    })?
    .unwrap_or_default();
    let surface_positions_mm_f64 = read_f64_buffer(js_get(&value, "surfacePositionsMmF64")?)?;
    let triangle_face_occurrence_indices =
        read_u32_buffer(js_get(&value, "triangleFaceOccurrenceIndices")?)?;
    let line_segments_mm_f64 = read_f64_buffer(js_get(&value, "lineSegmentsMmF64")?)?;
    let line_render_positions = read_f32_buffer(js_get(&value, "lineRenderPositions")?)?;
    let line_occurrences_value = js_get(&value, "lineOccurrences")?;
    if !Array::is_array(&line_occurrences_value) {
        return Err("STEP vendorStep.lineOccurrences must be an array".into());
    }
    let line_occurrences_array = Array::from(&line_occurrences_value);
    let mut line_occurrences = Vec::with_capacity(line_occurrences_array.length() as usize);
    for item in line_occurrences_array.iter() {
        let meta_js = shallow_without_keys(&item, &["placementF64"])?;
        let meta: LineOccurrenceMeta = if v2 {
            strict_metadata(meta_js)?
        } else {
            decode_loose(meta_js)?
        };
        let placement_vec = read_f64_buffer(js_get(&item, "placementF64")?)?;
        let placement_f64: [f64; 16] = placement_vec
            .try_into()
            .map_err(|_| "STEP lineOccurrence placementF64 must have 16 values".to_string())?;
        line_occurrences.push(CadStepLineOccurrence {
            line_occurrence_index: meta.line_occurrence_index,
            trimmed_curve_id: meta.trimmed_curve_id,
            source_line_id: meta.source_line_id,
            curve_set_id: meta.curve_set_id,
            representation_id: meta.representation_id,
            source_unit_to_mm: meta.source_unit_to_mm,
            placement_f64,
            declared_uncertainty_mm: meta.declared_uncertainty_mm,
        });
    }
    let segment_line_occurrence_indices =
        read_u32_buffer(js_get(&value, "segmentLineOccurrenceIndices")?)?;
    let accuracy = js_get(&value, "accuracy")?;
    let accuracy = if v2 {
        strict_step_accuracy(accuracy)?
    } else {
        decode_loose(accuracy)?
    };
    Ok(CadVendorStep {
        analysis_ref: optional_strict_field(&value, "analysisRef")?,
        analysis_mesh: optional_strict_field(&value, "analysisMesh")?,
        source_qualification: optional_strict_field(&value, "sourceQualification")?,
        source_sha256: meta.source_sha256,
        import_options,
        surface_positions_mm_f64,
        source_faces: meta.source_faces,
        face_occurrences: meta.face_occurrences,
        triangle_face_occurrence_indices,
        line_segments_mm_f64,
        line_render_positions,
        line_occurrences,
        segment_line_occurrence_indices,
        precision: meta.precision,
        accuracy,
    })
}

pub fn strict_step_accuracy(value: JsValue) -> Result<CadStepAccuracy, String> {
    // This pre-v2 field is omitted by the producer when no repair was requested.
    // Normalize only that established omission; v2 nullable fields stay required.
    let object = value
        .dyn_ref::<Object>()
        .ok_or("accuracy object required")?;
    let normalized = Object::assign(&Object::new(), object);
    let key = JsValue::from_str("selectedRepairBudgetMm");
    if !Object::has_own(&normalized, &key) {
        Reflect::set(&normalized, &key, &JsValue::NULL).map_err(js_message)?;
    }
    strict_metadata(normalized.into())
}

pub fn strict_metadata<T: serde::de::DeserializeOwned + Serialize>(
    value: JsValue,
) -> Result<T, String> {
    let decoded: T = decode_json(&value)?;
    let expected =
        js_sys::JSON::parse(&serde_json::to_string(&decoded).map_err(|e| e.to_string())?)
            .map_err(js_message)?;
    fn keys(actual: &JsValue, expected: &JsValue) -> Result<(), String> {
        if Array::is_array(expected) {
            if !Array::is_array(actual) {
                return Err("metadata array required".into());
            }
            let a = Array::from(actual);
            let e = Array::from(expected);
            if a.length() != e.length() {
                return Err("metadata array length mismatch".into());
            }
            for i in 0..a.length() {
                keys(&a.get(i), &e.get(i))?;
            }
        } else if expected.is_object() && !expected.is_null() {
            let a = actual
                .dyn_ref::<Object>()
                .filter(|_| !Array::is_array(actual))
                .ok_or("metadata object required")?;
            let e = expected.unchecked_ref::<Object>();
            let names = Object::keys(e);
            if Object::keys(a).length() != names.length() {
                return Err("missing or unexpected metadata fields".into());
            }
            for name in names.iter() {
                if !Object::has_own(a, &name) {
                    return Err("missing own metadata field".into());
                }
                keys(
                    &Reflect::get(actual, &name).map_err(js_message)?,
                    &Reflect::get(expected, &name).map_err(js_message)?,
                )?;
            }
        } else if expected.is_null() && !actual.is_null() {
            return Err("explicit nullable metadata required".into());
        }
        Ok(())
    }
    keys(&value, &expected)?;
    Ok(decoded)
}

pub(super) fn exact_fields(value: &JsValue, fields: &[&str]) -> Result<(), String> {
    let object = value
        .dyn_ref::<Object>()
        .ok_or("metadata object required")?;
    let keys = Object::keys(object);
    if keys.length() as usize != fields.len()
        || keys.iter().any(|key| {
            key.as_string()
                .is_none_or(|key| !fields.contains(&key.as_str()))
        })
    {
        return Err("missing or unexpected metadata fields".into());
    }
    Ok(())
}

fn allowed_fields(value: &JsValue, fields: &[&str]) -> Result<(), String> {
    let object = value
        .dyn_ref::<Object>()
        .filter(|_| value.is_object() && !value.is_null() && !Array::is_array(value))
        .ok_or("metadata object required")?;
    if Object::keys(object).iter().any(|key| {
        !key.as_string()
            .is_some_and(|key| fields.contains(&key.as_str()))
    }) {
        return Err("unexpected metadata field".into());
    }
    Ok(())
}

pub(super) fn raw_query_metadata(query: &CadCollisionQuery) -> Result<JsValue, String> {
    // The retained raw export has strict v1 keys. Selectors stay in the worker;
    // dropping them here cannot confer qualification on this fallback.
    let encoded = serde_json::to_string(&query.to_raw()).map_err(|e| e.to_string())?;
    js_sys::JSON::parse(&encoded).map_err(js_message)
}

fn optional_strict_field<T: serde::de::DeserializeOwned + Serialize>(
    value: &JsValue,
    field: &str,
) -> Result<Option<T>, String> {
    let value = js_get(value, field)?;
    if value.is_undefined() {
        Ok(None)
    } else {
        strict_metadata(value).map(Some)
    }
}

pub(super) fn decode_mesh(value: JsValue) -> Result<CadMesh, String> {
    Ok(CadMesh {
        positions: read_f32_buffer(js_get(&value, "positions")?)?,
        normals: read_f32_buffer(js_get(&value, "normals")?)?,
    })
}

type OptionalBodyEdges = (Option<std::rc::Rc<[f32]>>, Option<std::rc::Rc<[f32]>>);

/// Optional precomputed `edgeStarts`/`edgeEnds` halves. Both travel together
/// (or both stay omitted, as for keycaps and vendor STEP); halves must match
/// in length, align to whole vertices, and stay finite.
fn decode_body_edges(body: &JsValue) -> Result<OptionalBodyEdges, String> {
    let optional_half = |field: &str| {
        let value = js_get(body, field)?;
        if value.is_null() || value.is_undefined() {
            Ok(None)
        } else {
            read_f32_buffer(value).map(Some)
        }
    };
    match (optional_half("edgeStarts")?, optional_half("edgeEnds")?) {
        (None, None) => Ok((None, None)),
        (Some(starts), Some(ends)) => {
            if !crate::cad_jobs::valid_edge_buffers(&starts, &ends) {
                return Err(
                    "CAD body edge halves must match in length, align to 3, and stay finite".into(),
                );
            }
            Ok((Some(starts.into()), Some(ends.into())))
        }
        _ => Err("CAD body edgeStarts and edgeEnds must be present together".into()),
    }
}

pub(super) fn string_field(value: &JsValue, name: &str) -> Result<String, String> {
    js_get(value, name)?
        .as_string()
        .ok_or_else(|| format!("CAD result omitted {name}"))
}

macro_rules! buffer_reader {
    ($read:ident, $array:ty, $element:ty) => {
        fn $read(value: JsValue) -> Result<Vec<$element>, String> {
            if let Some(array) = value.dyn_ref::<$array>() {
                if Reflect::get(&array.buffer(), &JsValue::from_str("detached"))
                    .ok()
                    .and_then(|flag| flag.as_bool())
                    == Some(true)
                {
                    return Err("CAD typed-array buffer is detached".into());
                }
                Ok(array.to_vec())
            } else {
                decode_loose(value)
            }
        }
    };
}

buffer_reader!(read_f32_buffer, Float32Array, f32);
buffer_reader!(read_f64_buffer, Float64Array, f64);
buffer_reader!(read_u32_buffer, Uint32Array, u32);
buffer_reader!(read_u8_buffer, Uint8Array, u8);

pub fn validate_analysis_buffers(positions: &JsValue, tags: &JsValue) -> Result<(), String> {
    let positions = positions
        .dyn_ref::<Float64Array>()
        .ok_or("analysis positions require Float64Array")?;
    let tags = tags
        .dyn_ref::<Uint32Array>()
        .ok_or("analysis tags require Uint32Array")?;
    if !positions.buffer().is_instance_of::<js_sys::ArrayBuffer>()
        || !tags.buffer().is_instance_of::<js_sys::ArrayBuffer>()
        || !validate_triangle_tag_buffers(positions.length() as usize, tags.length() as usize)
        || (positions.byte_length() as usize).saturating_add(tags.byte_length() as usize)
            > MAX_COLLISION_QUERY_BYTES
    {
        return Err("detached/shared/malformed or oversized analysis buffers".into());
    }
    Ok(())
}
