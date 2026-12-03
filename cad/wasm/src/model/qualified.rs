//! The only JavaScript evidence authority is a module-issued opaque owner.
use super::collision;
use super::common::{js_error, set};
use boardstudio_cad::qualification::{self as q, PreparedAnalysisMesh, PreparedAnalysisView};
use boardstudio_contracts::{
    MAX_SAFE_INTEGER, QualifiedCollisionOperand, QualifiedCollisionQuery, is_sha256_hex,
    qualification::{
        AnalysisRef, Binding, ImportOptions, QualificationContext, QueryQualification, Source,
        derivation_identity,
    },
};
use js_sys::{Array, ArrayBuffer, Float64Array, Object, Reflect, Uint32Array};
use serde::Serialize;
use wasm_bindgen::{JsCast, prelude::*};

// Separate from Source: the provider never authors the worker's generated digest.
enum Origin {
    Generated { body_id: String, revision: u64 },
    Vendor { sha: String, options: ImportOptions },
}

#[wasm_bindgen]
pub struct AnalysisHandle {
    owner: PreparedAnalysisMesh,
    origin: Origin,
}

#[wasm_bindgen]
impl AnalysisHandle {
    #[wasm_bindgen(js_name = retainedStorageBytes)]
    pub fn retained_storage_bytes(&self) -> JsValue {
        let extra = match &self.origin {
            Origin::Generated { body_id, .. } => Some(body_id.capacity()),
            Origin::Vendor { sha, .. } => Some(sha.capacity()),
        };
        self.owner
            .retained_storage_bytes()
            .and_then(|n| n.checked_add(std::mem::size_of::<Self>()))
            .and_then(|n| n.checked_add(extra?))
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n <= MAX_SAFE_INTEGER)
            .map(|n| JsValue::from_f64(n as f64))
            .unwrap_or(JsValue::NULL)
    }
}

pub(super) fn generated_handle(
    owner: PreparedAnalysisMesh,
    body_id: String,
    revision: u64,
) -> AnalysisHandle {
    AnalysisHandle {
        owner,
        origin: Origin::Generated { body_id, revision },
    }
}

pub(super) fn vendor_handle(owner: PreparedAnalysisMesh, sha: String) -> AnalysisHandle {
    let settings = &owner.analysis_mesh().settings;
    let options = ImportOptions {
        preview_repair_budget_mm: settings.preview_repair_budget_mm,
        target_deflection_mm: settings.target_deflection_mm,
    };
    AnalysisHandle {
        owner,
        origin: Origin::Vendor { sha, options },
    }
}

pub(super) fn add_reports(result: &Object, owner: &PreparedAnalysisMesh) -> Result<(), JsValue> {
    set(result, "analysisMesh", &to_js(owner.analysis_mesh())?)?;
    set(
        result,
        "sourceQualification",
        &to_js(owner.source_qualification())?,
    )
}

fn to_js(value: &impl Serialize) -> Result<JsValue, JsValue> {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(js_error)
}

fn get(value: &JsValue, key: &str) -> Result<JsValue, JsValue> {
    Reflect::get(value, &key.into())
}

fn plain_object(value: &JsValue, message: &str) -> Result<Object, JsValue> {
    value
        .dyn_ref::<Object>()
        .filter(|_| value.is_object() && !value.is_null() && !Array::is_array(value))
        .cloned()
        .ok_or_else(|| js_error(message))
}

fn exact_keys(value: &JsValue, expected: &[&str]) -> Result<(), JsValue> {
    let object = plain_object(value, "qualification expects an object")?;
    let keys = Object::keys(&object);
    if keys.length() as usize != expected.len()
        || keys.iter().any(|k| {
            !k.as_string()
                .is_some_and(|name| expected.contains(&name.as_str()))
        })
    {
        return Err(js_error("qualification object has missing or extra keys"));
    }
    Ok(())
}

fn allowed_keys(value: &JsValue, allowed: &[&str]) -> Result<Object, JsValue> {
    let object = plain_object(value, "qualification expects an object")?;
    if Object::keys(&object).iter().any(|k| {
        !k.as_string()
            .is_some_and(|name| allowed.contains(&name.as_str()))
    }) {
        return Err(js_error("qualification object has unexpected keys"));
    }
    Ok(object)
}

fn check_strict_keys(actual: &JsValue, expected: &JsValue) -> Result<(), JsValue> {
    if Array::is_array(expected) {
        if !Array::is_array(actual) {
            return Err(js_error("qualification expects an array"));
        }
        let a = Array::from(actual);
        let e = Array::from(expected);
        if a.length() != e.length() {
            return Err(js_error("qualification array length mismatch"));
        }
        for i in 0..a.length() {
            check_strict_keys(&a.get(i), &e.get(i))?;
        }
    } else if expected.is_object() && !expected.is_null() {
        let a = plain_object(actual, "qualification expects an object")?;
        let e = expected.unchecked_ref::<Object>();
        let names = Object::keys(e);
        if Object::keys(&a).length() != names.length() {
            return Err(js_error("qualification object has missing or extra keys"));
        }
        for name in names.iter() {
            if !Object::has_own(&a, &name) {
                return Err(js_error("qualification object omitted required key"));
            }
            check_strict_keys(
                &Reflect::get(actual, &name)?,
                &Reflect::get(expected, &name)?,
            )?;
        }
    } else if expected.is_null() && !actual.is_null() {
        return Err(js_error("qualification requires explicit null"));
    }
    Ok(())
}

fn strict_decode<T: serde::de::DeserializeOwned + Serialize>(value: JsValue) -> Result<T, JsValue> {
    let decoded: T = serde_wasm_bindgen::from_value(value.clone()).map_err(js_error)?;
    let expected = js_sys::JSON::parse(&serde_json::to_string(&decoded).map_err(js_error)?)?;
    check_strict_keys(&value, &expected)?;
    Ok(decoded)
}

// Serde alone treats explicit `null` as `None`; the v2 JS boundary additionally
// requires `importOptions`, `analysisRef`, `analysisMesh`, and exactly one string identity key.
// `CadStepImportOptions` omits `None` keys on serialization, so strip explicit `null`s into
// a shallow clone before strict key matching while keeping `analysisRef.source.importOptions` strict.
fn normalize_operand_js(metadata: &JsValue, side: &str) -> Result<JsValue, JsValue> {
    let op = get(metadata, side)?;
    let op_obj = plain_object(&op, "qualification expects an operand object")?;
    let has_sha = Object::has_own(&op_obj, &"sourceSha256".into());
    let has_gen = Object::has_own(&op_obj, &"generatedGeometryIdentity".into());
    if has_sha == has_gen {
        return Err(js_error(
            "operand requires an exclusive source identity key",
        ));
    }
    let id_key = if has_sha {
        "sourceSha256"
    } else {
        "generatedGeometryIdentity"
    };
    if get(&op, id_key)?.as_string().is_none() {
        return Err(js_error("operand source identity must be a string"));
    }
    for required in ["importOptions", "analysisRef", "analysisMesh"] {
        if !Object::has_own(&op_obj, &required.into()) {
            return Err(js_error("operand omitted required v2 qualification field"));
        }
    }
    let import_opts = get(&op, "importOptions")?;
    let import_obj = allowed_keys(
        &import_opts,
        &["previewRepairBudgetMm", "targetDeflectionMm"],
    )?;
    let normalized_opts = Object::new();
    for key in Object::keys(&import_obj).iter() {
        let v = Reflect::get(&import_opts, &key)?;
        if v.is_undefined() {
            return Err(js_error("operand importOptions field cannot be undefined"));
        }
        if !v.is_null() {
            Reflect::set(&normalized_opts, &key, &v)?;
        }
    }
    let normalized_op = Object::assign(&Object::new(), &op_obj);
    Reflect::set(&normalized_op, &"importOptions".into(), &normalized_opts)?;
    Ok(normalized_op.into())
}

fn normalize_metadata_js(metadata: &JsValue) -> Result<JsValue, JsValue> {
    let meta_obj = plain_object(metadata, "qualification expects a metadata object")?;
    if !Object::has_own(&meta_obj, &"left".into()) || !Object::has_own(&meta_obj, &"right".into()) {
        return Err(js_error("qualification metadata omitted operand"));
    }
    let normalized = Object::assign(&Object::new(), &meta_obj);
    Reflect::set(
        &normalized,
        &"left".into(),
        &normalize_operand_js(metadata, "left")?,
    )?;
    Reflect::set(
        &normalized,
        &"right".into(),
        &normalize_operand_js(metadata, "right")?,
    )?;
    Ok(normalized.into())
}

fn authenticate_operand(
    operand: &QualifiedCollisionOperand,
    reference: &AnalysisRef,
    mesh: &q::AnalysisMesh,
    handle: &AnalysisHandle,
    context: &QualificationContext,
) -> Result<(), String> {
    if mesh != handle.owner.analysis_mesh()
        || reference.mesh_identity != mesh.mesh_identity
        || reference.worker_generation != context.worker_generation
        || reference.derivation_identity.is_empty()
        || reference.derivation_identity != derivation_identity(&reference.source, mesh)
    {
        return Err("analysis descriptor/reference/handle mismatch".into());
    }
    match (&handle.origin, &reference.source) {
        (
            Origin::Vendor { sha, options },
            Source::VendorStep {
                source_sha256,
                import_options,
            },
        ) if sha == source_sha256
            && operand.source_sha256.as_ref() == Some(sha)
            && operand.generated_geometry_identity.is_none()
            && options == import_options
            && *options == ImportOptions::from(operand.import_options) =>
        {
            Ok(())
        }
        (
            Origin::Generated { body_id, revision },
            Source::GeneratedBody {
                body_id: expected_id,
                revision: expected_revision,
                geometry_identity,
            },
        ) if body_id == expected_id
            && revision == expected_revision
            && *revision == context.snapshot.revision
            && operand.generated_geometry_identity.as_ref() == Some(geometry_identity)
            && operand.source_sha256.is_none()
            && geometry_identity
                .strip_prefix("m1/generated-analysis-v2/")
                .is_some_and(is_sha256_hex) =>
        {
            Ok(())
        }
        _ => Err("analysis source/handle mismatch".into()),
    }
}

fn validate_buffers(
    positions: &Float64Array,
    tags: &Uint32Array,
    owner: &PreparedAnalysisMesh,
) -> Result<Vec<u32>, JsValue> {
    if positions.length() == 0
        || tags.length() == 0
        || !positions.buffer().is_instance_of::<ArrayBuffer>()
        || !tags.buffer().is_instance_of::<ArrayBuffer>()
    {
        return Err(js_error("detached, shared or empty qualification buffers"));
    }
    let positions = positions.to_vec();
    let tags = tags.to_vec();
    let matches = |expected_positions: &[f64], expected_tags: &[usize]| {
        positions.len() == expected_positions.len()
            && tags.len() == expected_tags.len()
            && positions
                .iter()
                .zip(expected_positions)
                .all(|(a, b)| a.to_bits() == b.to_bits())
            && tags
                .iter()
                .zip(expected_tags)
                .all(|(a, b)| usize::try_from(*a).ok() == Some(*b))
    };
    let valid = match owner.export_view() {
        PreparedAnalysisView::Generated(v) => matches(
            &v.emission.positions_mm_f64,
            &v.emission.triangle_face_occurrence_indices,
        ),
        PreparedAnalysisView::Vendor(v) => matches(
            v.positions_mm_f64.as_flattened(),
            v.triangle_face_occurrence_indices,
        ),
    };
    if !valid {
        return Err(js_error(
            "final arrays differ from retained analysis handle",
        ));
    }
    Ok(tags)
}

#[wasm_bindgen]
pub fn query_qualified_collision_mesh_pair(
    buffers: JsValue,
    metadata: JsValue,
    context: JsValue,
    left_handle: &AnalysisHandle,
    right_handle: &AnalysisHandle,
) -> Result<JsValue, JsValue> {
    exact_keys(
        &buffers,
        &["leftPositions", "leftTags", "rightPositions", "rightTags"],
    )?;
    let normalized_metadata = normalize_metadata_js(&metadata)?;
    let mut metadata: QualifiedCollisionQuery = strict_decode(normalized_metadata)?;
    let context: QualificationContext = strict_decode(context)?;
    context.validate().map_err(js_error)?;
    metadata.validate_base().map_err(js_error)?;
    let left_ref = metadata
        .left
        .analysis_ref
        .take()
        .ok_or_else(|| js_error("left operand omitted analysisRef"))?;
    let left_mesh = metadata
        .left
        .analysis_mesh
        .take()
        .ok_or_else(|| js_error("left operand omitted analysisMesh"))?;
    let right_ref = metadata
        .right
        .analysis_ref
        .take()
        .ok_or_else(|| js_error("right operand omitted analysisRef"))?;
    let right_mesh = metadata
        .right
        .analysis_mesh
        .take()
        .ok_or_else(|| js_error("right operand omitted analysisMesh"))?;
    authenticate_operand(&metadata.left, &left_ref, &left_mesh, left_handle, &context)
        .map_err(js_error)?;
    authenticate_operand(
        &metadata.right,
        &right_ref,
        &right_mesh,
        right_handle,
        &context,
    )
    .map_err(js_error)?;
    let left_positions = get(&buffers, "leftPositions")?
        .dyn_into::<Float64Array>()
        .map_err(|_| js_error("leftPositions must be Float64Array"))?;
    let left_tags = get(&buffers, "leftTags")?
        .dyn_into::<Uint32Array>()
        .map_err(|_| js_error("leftTags must be Uint32Array"))?;
    let right_positions = get(&buffers, "rightPositions")?
        .dyn_into::<Float64Array>()
        .map_err(|_| js_error("rightPositions must be Float64Array"))?;
    let right_tags = get(&buffers, "rightTags")?
        .dyn_into::<Uint32Array>()
        .map_err(|_| js_error("rightTags must be Uint32Array"))?;
    collision::checked_pair_buffer_bytes(
        left_positions.length() as usize,
        left_tags.length() as usize,
        right_positions.length() as usize,
        right_tags.length() as usize,
    )
    .map_err(js_error)?;
    let left_tags = validate_buffers(&left_positions, &left_tags, &left_handle.owner)?;
    let right_tags = validate_buffers(&right_positions, &right_tags, &right_handle.owner)?;
    let evidence = q::verify_analysis_pair(
        &left_handle.owner,
        &right_handle.owner,
        [
            metadata.left.row_transform_f64,
            metadata.right.row_transform_f64,
        ],
        metadata.qualification_limits,
    );
    let [left_world, right_world] = evidence.world_positions();
    let observation =
        collision::observe_qualified_world(left_world, &left_tags, right_world, &right_tags)
            .map_err(js_error)?;
    let qualifier = QueryQualification {
        version: 1,
        algorithm: "aabb-interval-exact-v1".into(),
        binding: Binding {
            snapshot_revision: context.snapshot.revision,
            snapshot: context.snapshot,
            worker_generation: context.worker_generation,
            left_model_id: metadata.left.model_id,
            right_model_id: metadata.right.model_id,
            left_mesh_identity: left_mesh.mesh_identity.clone(),
            right_mesh_identity: right_mesh.mesh_identity.clone(),
            left_analysis: left_ref,
            right_analysis: right_ref,
            left_mesh,
            right_mesh,
            left_row_transform_f64: metadata.left.row_transform_f64,
            right_row_transform_f64: metadata.right.row_transform_f64,
            clearance_threshold_mm: metadata.clearance_threshold_mm,
            requested_accuracy_mm: metadata.requested_accuracy_mm,
        },
        limits: metadata.qualification_limits,
        mesh_distance: evidence.mesh_distance,
        source_bounds: evidence.source_bounds,
        contact_region: evidence.contact_region,
        containment: evidence.containment,
    };
    let result = Object::new();
    set(&result, "observation", &to_js(&observation)?)?;
    set(&result, "queryQualification", &to_js(&qualifier)?)?;
    Ok(result.into())
}
