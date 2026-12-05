//! CAD job protocol and identity guards.
use crate::cad_qualification::{
    self, AnalysisMesh, AnalysisRef, SourceQualification, ValidatedQueryQualification,
};
pub use crate::cad_qualification::{CadCollisionMeshPair, CadSnapshotIdentity};
pub use boardstudio_contracts::{
    CadStepImportOptions, ClosestPointsWitness as CadClosestPointsWitness,
    ContactWitness as CadContactWitness, ExportMeshOptions, ExportMeshQuality,
    MAX_PAIR_BUFFER_BYTES as MAX_COLLISION_QUERY_BYTES, MAX_SAFE_INTEGER,
    MAX_SAFE_INTEGER as MAX_CAD_REVISION, MeshObservation as CadCollisionObservation,
    QualifiedCollisionOperand as CadCollisionOperand, QualifiedCollisionQuery as CadCollisionQuery,
    RawCollisionQuery, StlVerificationReport, TrianglePairProvenance as CadTrianglePairProvenance,
    TriangleProvenance as CadTriangleProvenance, checked_pair_buffer_bytes, is_sha256_hex,
    triangle_tag_buffer_bytes, validate_affine_row_transform, validate_triangle_tag_buffers,
};
use boardstudio_core_kernel::hash::sha256_hex;
use boardstudio_model::model::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum CadOperation {
    Preview,
    PrintKeycaps,
    Exact,
    ExportStep,
    ExportStl,
    ReadStep,
    AnalyzeGeneratedBody,
    CollisionQuery,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadVendorStep {
    pub analysis_ref: Option<crate::cad_qualification::AnalysisRef>,
    pub analysis_mesh: Option<crate::cad_qualification::AnalysisMesh>,
    pub source_qualification: Option<crate::cad_qualification::SourceQualification>,
    pub source_sha256: String,
    #[serde(default)]
    pub import_options: CadStepImportOptions,
    pub surface_positions_mm_f64: Vec<f64>,
    pub source_faces: Vec<CadStepSourceFace>,
    pub face_occurrences: Vec<CadStepFaceOccurrence>,
    pub triangle_face_occurrence_indices: Vec<u32>,
    pub line_segments_mm_f64: Vec<f64>,
    pub line_render_positions: Vec<f32>,
    pub line_occurrences: Vec<CadStepLineOccurrence>,
    pub segment_line_occurrence_indices: Vec<u32>,
    pub precision: Vec<CadStepPrecision>,
    pub accuracy: CadStepAccuracy,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepSourceFace {
    pub solid_id: String,
    pub shell_index: u32,
    pub face_id: String,
    pub support_id: String,
    pub support_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 4]>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepFaceOccurrence {
    pub source_face_index: u32,
    pub solid_occurrence_index: u32,
    pub representation_id: String,
    pub source_uncertainty_mm: Option<f64>,
    pub repair_displacement_mm: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepLineOccurrence {
    pub line_occurrence_index: u32,
    pub trimmed_curve_id: String,
    pub source_line_id: String,
    pub curve_set_id: String,
    pub representation_id: String,
    pub source_unit_to_mm: f64,
    pub placement_f64: [f64; 16],
    pub declared_uncertainty_mm: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepPrecision {
    pub representation_id: String,
    pub context_id: String,
    pub geometric_dimension: Option<u32>,
    pub declarations: Vec<CadStepUncertainty>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepUncertainty {
    pub entity_id: String,
    pub length_unit_id: String,
    pub millimetres: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepAccuracy {
    pub preview_deflection_mm: f64,
    pub preview_angular_rad: f64,
    pub analysis_error_bound_mm: Option<f64>,
    pub selected_repair_budget_mm: Option<f64>,
    pub max_repair_displacement_mm: Option<f64>,
    pub bounds_from_source_geometry: bool,
    pub mesh_closed_oriented: bool,
    pub preview_floor_mm: f64,
    pub preview_declared_multiplier: f64,
    pub relaxed_beyond_declared_precision: bool,
    pub sampled_support_checks: u32,
    pub max_sampled_support_residual_mm: Option<f64>,
    pub fallback_meshed_faces: u32,
    pub discarded_display_triangles: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadRequest {
    pub request_id: String,
    pub job_id: String,
    pub identity: CadSnapshotIdentity,
    pub operation: CadOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared: Option<PreparedCaseAssemblyIR>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body_digests: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_import_options: Option<CadStepImportOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stl_options: Option<ExportMeshOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision_query: Option<CadCollisionQuery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_analysis_request: Option<CadGeneratedAnalysisRequest>,
    #[serde(skip)]
    pub collision_meshes: Option<CadCollisionMeshPair>,
    #[serde(skip)]
    pub input_bytes: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadMesh {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
}

/// Serialize an `Rc<[f32]>` mesh buffer as a plain number array (serde's
/// `rc` feature stays off so the web feature graph is unchanged).
fn serialize_rc_f32s<S: serde::Serializer>(
    values: &std::rc::Rc<[f32]>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut seq = serializer.serialize_seq(Some(values.len()))?;
    for value in values.iter() {
        seq.serialize_element(value)?;
    }
    seq.end()
}

fn deserialize_rc_f32s<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<std::rc::Rc<[f32]>, D::Error> {
    Vec::<f32>::deserialize(deserializer).map(std::rc::Rc::from)
}

fn serialize_opt_rc_f32s<S: serde::Serializer>(
    values: &Option<std::rc::Rc<[f32]>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    match values {
        Some(values) => {
            let mut seq = serializer.serialize_seq(Some(values.len()))?;
            for value in values.iter() {
                seq.serialize_element(value)?;
            }
            seq.end()
        }
        None => serializer.serialize_none(),
    }
}

fn deserialize_opt_rc_f32s<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<std::rc::Rc<[f32]>>, D::Error> {
    Option::<Vec<f32>>::deserialize(deserializer).map(|values| values.map(std::rc::Rc::from))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadBodyMesh {
    pub id: String,
    pub name: String,
    /// Shared immutable buffers: clones are O(1) and pass straight into
    /// `SceneMeshBuffers`/`Float32Array` without copying floats.
    #[serde(
        serialize_with = "serialize_rc_f32s",
        deserialize_with = "deserialize_rc_f32s"
    )]
    pub positions: std::rc::Rc<[f32]>,
    #[serde(
        serialize_with = "serialize_rc_f32s",
        deserialize_with = "deserialize_rc_f32s"
    )]
    pub normals: std::rc::Rc<[f32]>,
    /// Precomputed split feature edges (`3 * N` floats each), matching
    /// `BodyInput.edgeStarts`/`edgeEnds`. Both present together or both
    /// omitted; an empty pair means "precomputed: 0 feature edges".
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_opt_rc_f32s",
        deserialize_with = "deserialize_opt_rc_f32s"
    )]
    pub edge_starts: Option<std::rc::Rc<[f32]>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_opt_rc_f32s",
        deserialize_with = "deserialize_opt_rc_f32s"
    )]
    pub edge_ends: Option<std::rc::Rc<[f32]>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadBounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadResult {
    pub query_qualification: Option<crate::cad_qualification::QueryQualification>,
    pub revision: u64,
    pub step: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stl: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stl_report: Option<StlVerificationReport>,
    pub mesh: Option<CadMesh>,
    pub bodies: Vec<CadBodyMesh>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview_body_ids: Vec<String>,
    pub bounds: Option<CadBounds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_step: Option<CadVendorStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision: Option<CadCollisionObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_analysis: Option<CadGeneratedAnalysis>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadGeneratedAnalysisRequest {
    pub body_id: String,
    pub geometry_identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_deflection_mm: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadGeneratedAnalysis {
    #[serde(default)]
    pub analysis_ref: Option<crate::cad_qualification::AnalysisRef>,
    #[serde(default)]
    pub analysis_mesh: Option<crate::cad_qualification::AnalysisMesh>,
    #[serde(default)]
    pub source_qualification: Option<crate::cad_qualification::SourceQualification>,
    pub body_id: String,
    pub revision: u64,
    pub geometry_identity: String,
    pub surface_positions_mm_f64: Vec<f64>,
    pub triangle_face_occurrence_indices: Vec<u32>,
    pub source_faces: Vec<CadGeneratedSourceFace>,
    pub face_occurrences: Vec<CadGeneratedFaceOccurrence>,
    pub analysis_error_bound_mm: Option<f64>,
    pub mesh_closed_oriented: bool,
    pub deflection_mm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadGeneratedSourceFace {
    pub solid_index: u32,
    pub shell_index: u32,
    pub face_index: u32,
    pub support_kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadGeneratedFaceOccurrence {
    pub source_face_index: u32,
    pub solid_occurrence_index: u32,
}

fn is_zero_f64(value: &f64) -> bool {
    *value == 0.0
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadBodyTiming {
    pub body_id: String,
    pub pre_ms: f64,
    pub fast_ms: f64,
    pub build_ms: f64,
    pub tessellate_ms: f64,
    pub export_ms: f64,
    pub tessellate_retries: u32,
    pub cache_hit: bool,
    pub fast_preview: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadTimingReport {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<CadBodyTiming>,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub export_ms: f64,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub operation_ms: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadReply {
    pub request_id: String,
    pub job_id: String,
    pub identity: CadSnapshotIdentity,
    pub operation: CadOperation,
    pub outcome: CadReplyOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<CadResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<CadTimingReport>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum CadReplyOutcome {
    Completed,
    Cancelled,
    Failed,
}

pub fn validate_reply(
    request: &CadRequest,
    reply: CadReply,
    current: &CadSnapshotIdentity,
) -> Result<CadResult, CadJobError> {
    if request.operation == CadOperation::CollisionQuery {
        return validate_collision_reply(request, reply, current, None).map(|(result, _)| result);
    }
    let result = completed_reply(request, reply, current)?;
    validate_result_payload(request, &result)?;
    Ok(result)
}

pub fn validate_collision_reply(
    request: &CadRequest,
    reply: CadReply,
    current: &CadSnapshotIdentity,
    sources: Option<[&SourceQualification; 2]>,
) -> Result<(CadResult, ValidatedQueryQualification), CadJobError> {
    let result = completed_reply(request, reply, current)?;
    let bad = invalid_result;
    if request.operation != CadOperation::CollisionQuery {
        return Err(bad("expected collision query"));
    }
    let query = request
        .collision_query
        .as_ref()
        .ok_or_else(|| bad("collision query omitted metadata"))?;
    validate_collision_query(query).map_err(|reason| bad(&reason))?;
    let meshes = request
        .collision_meshes
        .as_ref()
        .ok_or_else(|| bad("missing query buffers"))?;
    let collision = result
        .collision
        .as_ref()
        .ok_or_else(|| bad("collision query omitted observation"))?;
    validate_collision_observation(Some(meshes), collision).map_err(|reason| bad(&reason))?;
    let report = result
        .query_qualification
        .clone()
        .ok_or_else(|| bad("missing query qualification"))?;
    let expected = cad_qualification::expected_binding(
        query,
        &request.identity,
        &report.binding.worker_generation,
    )
    .map_err(|reason| bad(&reason))?;
    let validated = cad_qualification::validate_query_qualification(
        report,
        &expected,
        &query.qualification_limits,
        meshes,
        sources,
    )
    .map_err(|reason| bad(&reason))?;
    Ok((result, validated))
}

fn completed_reply(
    request: &CadRequest,
    reply: CadReply,
    current: &CadSnapshotIdentity,
) -> Result<CadResult, CadJobError> {
    use CadReplyError::*;
    let stale =
        || CadJobError::Stale("CAD result belongs to another job or accepted snapshot".into());
    if request.identity != *current {
        return Err(stale());
    }
    validate_completed_reply(
        reply,
        &request.request_id,
        &request.job_id,
        current,
        request.operation,
    )
    .map_err(|error| match error {
        WrongEnvelope => stale(),
        WrongRevision => CadJobError::Stale("CAD result has another document revision".into()),
        Cancelled => CadJobError::Cancelled,
        Failed(reason) => CadJobError::Failed(reason.unwrap_or_else(|| "CAD job failed".into())),
        MissingResult => CadJobError::Failed("CAD worker returned no result".into()),
    })
}

pub enum CadReplyError {
    WrongEnvelope,
    WrongRevision,
    Cancelled,
    Failed(Option<String>),
    MissingResult,
}

pub fn validate_completed_reply(
    reply: CadReply,
    request_id: &str,
    job_id: &str,
    identity: &CadSnapshotIdentity,
    operation: CadOperation,
) -> Result<CadResult, CadReplyError> {
    use CadReplyError::*;
    if reply.request_id != request_id
        || reply.job_id != job_id
        || reply.operation != operation
        || reply.identity != *identity
    {
        return Err(WrongEnvelope);
    }
    match reply.outcome {
        CadReplyOutcome::Cancelled => Err(Cancelled),
        CadReplyOutcome::Failed => Err(Failed(reply.error)),
        CadReplyOutcome::Completed => {
            let result = reply.result.ok_or(MissingResult)?;
            if result.revision != identity.revision {
                return Err(WrongRevision);
            }
            Ok(result)
        }
    }
}

fn invalid_result(reason: &str) -> CadJobError {
    CadJobError::Failed(format!("invalid CAD result: {reason}"))
}

/// Split feature-edge halves must match in length, align to whole
/// vertices, and stay finite. An empty pair is valid (zero edges).
pub fn valid_edge_buffers(starts: &[f32], ends: &[f32]) -> bool {
    starts.len() == ends.len()
        && starts.len().is_multiple_of(3)
        && starts.iter().chain(ends).all(|value| value.is_finite())
}

pub(crate) fn valid_mesh_parts(positions: &[f32], normals: &[f32], stride: usize) -> bool {
    !positions.is_empty()
        && positions.len().is_multiple_of(stride)
        && positions.len() == normals.len()
        && positions
            .iter()
            .chain(normals)
            .all(|value| value.is_finite())
}

pub fn valid_body_meshes<'a>(
    bodies: &[CadBodyMesh],
    expected_ids: impl ExactSizeIterator<Item = &'a str>,
    stride: usize,
) -> bool {
    bodies.len() == expected_ids.len()
        && bodies.iter().zip(expected_ids).all(|(body, id)| {
            body.id == id && valid_mesh_parts(&body.positions, &body.normals, stride)
        })
}

fn validate_result_payload(request: &CadRequest, result: &CadResult) -> Result<(), CadJobError> {
    let bad = invalid_result;
    let valid_mesh = |mesh: &CadMesh| valid_mesh_parts(&mesh.positions, &mesh.normals, 3);
    let valid_bounds = |bounds: &CadBounds| {
        bounds
            .min
            .iter()
            .chain(&bounds.max)
            .all(|value| value.is_finite())
            && (0..3).all(|axis| bounds.min[axis] <= bounds.max[axis])
    };
    match request.operation {
        CadOperation::AnalyzeGeneratedBody => {
            let metadata = request
                .generated_analysis_request
                .as_ref()
                .ok_or_else(|| bad("generated analysis omitted request metadata"))?;
            validate_generated_analysis_request(
                request.prepared.as_ref(),
                request.identity.revision,
                metadata,
            )
            .map_err(|reason| bad(&reason))?;
            let analysis = result
                .generated_analysis
                .as_ref()
                .ok_or_else(|| bad("generated analysis omitted payload"))?;
            validate_generated_analysis(metadata, request.identity.revision, analysis)
                .map_err(|reason| bad(&reason))?;
        }
        CadOperation::PrintKeycaps => {
            return Err(bad("printable keycaps require the keycap request adapter"));
        }
        CadOperation::Preview => {
            let prepared = request
                .prepared
                .as_ref()
                .ok_or_else(|| bad("preview has no prepared bodies"))?;
            let expected_ids = prepared.bodies.iter().map(|body| body.body.id.as_str());
            if !valid_body_meshes(&result.bodies, expected_ids, 3) {
                return Err(bad(
                    "preview body meshes are missing, malformed, or out of order",
                ));
            }
            if result
                .preview_body_ids
                .iter()
                .any(|id| !result.bodies.iter().any(|body| &body.id == id))
            {
                return Err(bad("preview metadata names an unknown body"));
            }
        }
        CadOperation::Exact => {
            if !result.step.starts_with(b"ISO-10303-21;") || result.step.len() > 32 * 1024 * 1024 {
                return Err(bad("exact assembly omitted valid STEP data"));
            }
            if !result.mesh.as_ref().is_some_and(valid_mesh)
                || result
                    .bounds
                    .as_ref()
                    .is_some_and(|bounds| !valid_bounds(bounds))
            {
                return Err(bad(
                    "exact assembly mesh, bodies, or supplied bounds are invalid",
                ));
            }
            if let Some(prepared) = request.prepared.as_ref() {
                let expected_ids = prepared.bodies.iter().map(|body| body.body.id.as_str());
                if !valid_body_meshes(&result.bodies, expected_ids, 3) {
                    return Err(bad(
                        "exact assembly body meshes are missing, malformed, or out of order",
                    ));
                }
            } else if result.bodies.is_empty()
                || result.bodies.iter().any(|body| {
                    body.id.is_empty() || !valid_mesh_parts(&body.positions, &body.normals, 3)
                })
            {
                return Err(bad(
                    "exact assembly mesh, bodies, or supplied bounds are invalid",
                ));
            }
        }
        CadOperation::ExportStep => {
            if !result.step.starts_with(b"ISO-10303-21;") || result.step.len() > 32 * 1024 * 1024 {
                return Err(bad("STEP export omitted valid STEP data"));
            }
        }
        CadOperation::ExportStl => {
            let bytes = result
                .stl
                .as_deref()
                .ok_or_else(|| bad("STL export omitted bytes"))?;
            let report = result
                .stl_report
                .as_ref()
                .ok_or_else(|| bad("STL export omitted its verification report"))?;
            let triangle_count = bytes
                .get(80..84)
                .and_then(|count| count.try_into().ok())
                .map(u32::from_le_bytes);
            if triangle_count != Some(report.triangles)
                || 84 + 50 * u64::from(report.triangles) != bytes.len() as u64
                || report.triangles == 0
                || !report.watertight_f32
                || !report.manifold_f32
                || !report.volume_cm3.is_finite()
                || report.volume_cm3 <= 0.0
                || report.deflection_mm != request.stl_options.unwrap_or_default().deflection_mm
                || !valid_bounds(&CadBounds {
                    min: report.bounds_mm[0],
                    max: report.bounds_mm[1],
                })
            {
                return Err(bad("binary STL does not match a valid verification report"));
            }
        }
        CadOperation::ReadStep => {
            let Some(expected_sha) = request
                .source_sha256
                .as_deref()
                .filter(|sha| is_sha256_hex(sha))
            else {
                return Err(bad("STEP import requires a canonical source SHA-256"));
            };
            let expected_options = request
                .step_import_options
                .unwrap_or_default()
                .validate()
                .map_err(|reason| bad(&reason))?;
            let (Some(mesh), Some(bounds)) = (
                result.mesh.as_ref().filter(|mesh| valid_mesh(mesh)),
                result.bounds.as_ref().filter(|bounds| valid_bounds(bounds)),
            ) else {
                return Err(bad("STEP import mesh or bounds are invalid"));
            };
            let Some(vendor_step) = result.vendor_step.as_ref() else {
                return Err(bad("STEP import omitted vendor STEP source metadata"));
            };
            validate_vendor_step(expected_sha, expected_options, mesh, bounds, vendor_step)
                .map_err(|reason| bad(&reason))?;
        }
        CadOperation::CollisionQuery => {
            return Err(bad("collision query requires validate_collision_reply"));
        }
    }
    Ok(())
}

/// Geometry identity shared by the main-thread mesh cache and the worker-side
/// per-body cache keys, so metadata edits reuse warm meshes on both sides.
/// Strips `revision`, `id`, `name`, `board_id` and `material_id` identically:
/// only physical geometry (ops, regions, thickness, clearance, mounts, …)
/// participates in the digest.
pub fn body_geometry_fingerprint(body: &PreparedCaseIR) -> Option<[u8; 32]> {
    let mut geometry = body.clone();
    geometry.revision = 0;
    geometry.body.id.clear();
    geometry.body.name.clear();
    geometry.body.board_id.clear();
    geometry.body.material_id = None;
    let bytes = serde_json::to_vec(&geometry).ok()?;
    let hex = sha256_hex(&bytes);
    let mut digest = [0; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(digest)
}

/// Formats a 32-byte SHA-256 fingerprint as a canonical 64-character lowercase hex digest.
pub fn format_body_digest(fingerprint: [u8; 32]) -> String {
    let mut digest = String::with_capacity(64);
    for byte in fingerprint {
        use std::fmt::Write as _;
        let _ = write!(digest, "{byte:02x}");
    }
    digest
}

/// Convenience helper returning the canonical lowercase hex digest for a prepared case body.
pub fn body_geometry_digest(body: &PreparedCaseIR) -> Option<String> {
    body_geometry_fingerprint(body).map(format_body_digest)
}

/// Validates pass-through `body_digests` against the operation and prepared body count.
///
/// `Preview` (non-keycap) and `Exact` require one canonical SHA-256 hex digest per
/// prepared body; all other operations (and keycap previews) reject non-empty digests.
pub fn validate_body_digests(
    operation: CadOperation,
    has_keycaps: bool,
    body_count: usize,
    body_digests: &[String],
) -> Result<(), String> {
    if matches!(operation, CadOperation::Preview | CadOperation::Exact) && !has_keycaps {
        if body_digests.len() != body_count {
            return Err("CAD request body digests must match prepared body count".into());
        }
        if !body_digests.iter().all(|digest| is_sha256_hex(digest)) {
            return Err("CAD request body digest must be a canonical SHA-256".into());
        }
        Ok(())
    } else if !body_digests.is_empty() {
        Err("unexpected body digests for CAD operation".into())
    } else {
        Ok(())
    }
}

/// Shares the production generated geometry cache's m1 revision. Include the
/// complete prepared body, rather than presentation meshes or a STEP source hash.
pub fn generated_geometry_identity(body: &PreparedCaseIR) -> Result<String, String> {
    let bytes = serde_json::to_vec(body).map_err(|error| error.to_string())?;
    let digest = sha256_hex(&bytes);
    Ok(format!("m1/generated-analysis-v2/{digest}"))
}

pub fn validate_generated_analysis_request<'a>(
    prepared: Option<&'a PreparedCaseAssemblyIR>,
    revision: u64,
    metadata: &CadGeneratedAnalysisRequest,
) -> Result<&'a PreparedCaseIR, String> {
    let assembly = prepared
        .filter(|assembly| assembly.revision == revision)
        .ok_or("generated analysis requires the captured prepared assembly")?;
    let bodies = assembly
        .bodies
        .iter()
        .filter(|body| body.body.id == metadata.body_id)
        .collect::<Vec<_>>();
    if bodies.len() != 1 || bodies[0].revision != revision {
        return Err("generated analysis requires exactly one body at the captured revision".into());
    }
    if metadata
        .target_deflection_mm
        .is_some_and(|value| !value.is_finite() || value <= 0.0)
    {
        return Err("generated targetDeflectionMm must be finite and positive".into());
    }
    if generated_geometry_identity(bodies[0])? != metadata.geometry_identity {
        return Err("generated geometry identity does not match prepared body".into());
    }
    Ok(bodies[0])
}

fn validate_surface_qualification(
    reference: &AnalysisRef,
    mesh: &AnalysisMesh,
    source: &SourceQualification,
    error_bound_mm: Option<f64>,
    tags: &[u32],
) -> Result<(), String> {
    cad_qualification::validate_analysis(reference, mesh, source, error_bound_mm)?;
    cad_qualification::validate_source_triangle_cap(mesh, source, tags.len())
}

fn valid_triangle_face_indices(positions: &[f64], tags: &[u32], occurrences: usize) -> bool {
    tags.len() == positions.len() / 9 && tags.iter().all(|&index| (index as usize) < occurrences)
}

pub fn validate_generated_analysis(
    metadata: &CadGeneratedAnalysisRequest,
    revision: u64,
    analysis: &CadGeneratedAnalysis,
) -> Result<(), String> {
    match (
        &analysis.analysis_ref,
        &analysis.analysis_mesh,
        &analysis.source_qualification,
    ) {
        (Some(reference), Some(mesh), Some(source)) => {
            validate_surface_qualification(
                reference,
                mesh,
                source,
                analysis.analysis_error_bound_mm,
                &analysis.triangle_face_occurrence_indices,
            )?;
            if reference.source
                != (crate::cad_qualification::Source::GeneratedBody {
                    body_id: analysis.body_id.clone(),
                    revision,
                    geometry_identity: metadata.geometry_identity.clone(),
                })
                || mesh.settings.target_deflection_mm.map(f64::to_bits)
                    != metadata.target_deflection_mm.map(f64::to_bits)
                || mesh.settings.selected_deflection_mm.to_bits()
                    != analysis.deflection_mm.to_bits()
            {
                return Err("generated source descriptor does not match preparation".into());
            }
        }
        (None, None, None) if analysis.analysis_error_bound_mm.is_none() => {}
        _ => return Err("incomplete generated qualification metadata".into()),
    }
    if analysis.body_id != metadata.body_id
        || analysis.revision != revision
        || analysis.geometry_identity != metadata.geometry_identity
    {
        return Err("generated analysis belongs to another body, geometry or revision".into());
    }
    let selected_deflection_mm = metadata.target_deflection_mm.unwrap_or(0.1).min(0.1);
    if metadata
        .target_deflection_mm
        .is_some_and(|target| !target.is_finite() || target <= 0.0)
        || !analysis.deflection_mm.is_finite()
        || analysis.deflection_mm <= 0.0
        || analysis.deflection_mm != selected_deflection_mm
        || analysis
            .analysis_error_bound_mm
            .is_some_and(|bound| !bound.is_finite() || bound < 0.0)
    {
        return Err("generated analysis has invalid or insufficient accuracy settings".into());
    }
    let positions = &analysis.surface_positions_mm_f64;
    let tags = &analysis.triangle_face_occurrence_indices;
    if !validate_triangle_tag_buffers(positions.len(), tags.len())
        || triangle_tag_buffer_bytes(positions.len(), tags.len())
            .is_none_or(|bytes| bytes > MAX_COLLISION_QUERY_BYTES)
        || positions.iter().any(|value| !value.is_finite())
        || !valid_triangle_face_indices(positions, tags, analysis.face_occurrences.len())
        || analysis
            .face_occurrences
            .iter()
            .any(|occurrence| occurrence.source_face_index as usize >= analysis.source_faces.len())
        || analysis
            .source_faces
            .iter()
            .any(|face| face.support_kind.trim().is_empty())
    {
        return Err("generated analysis mesh or retained face occurrences are invalid".into());
    }
    Ok(())
}

pub fn valid_step_entity_id(value: &str) -> bool {
    !value.is_empty() && (value == "0" || !value.starts_with('0')) && value.parse::<u64>().is_ok()
}

pub fn validate_vendor_step(
    expected_sha: &str,
    expected_options: CadStepImportOptions,
    mesh: &CadMesh,
    bounds: &CadBounds,
    vendor_step: &CadVendorStep,
) -> Result<(), String> {
    match (
        &vendor_step.analysis_ref,
        &vendor_step.analysis_mesh,
        &vendor_step.source_qualification,
    ) {
        (Some(reference), Some(descriptor), Some(source)) => {
            validate_surface_qualification(
                reference,
                descriptor,
                source,
                vendor_step.accuracy.analysis_error_bound_mm,
                &vendor_step.triangle_face_occurrence_indices,
            )?;
            if let crate::cad_qualification::SourceQualification::Bounded {
                source_precision_mm,
                ..
            } = source
            {
                let declared = vendor_step
                    .precision
                    .iter()
                    .flat_map(|p| &p.declarations)
                    .map(|d| d.millimetres)
                    .chain(
                        vendor_step
                            .face_occurrences
                            .iter()
                            .filter_map(|f| f.source_uncertainty_mm),
                    )
                    .fold(0_f64, f64::max);
                if *source_precision_mm < declared {
                    return Err("source qualification omits declared STEP precision".into());
                }
            }
            if reference.source
                != (crate::cad_qualification::Source::VendorStep {
                    source_sha256: expected_sha.to_owned(),
                    import_options: expected_options.into(),
                })
                || descriptor.settings.selected_deflection_mm.to_bits()
                    != vendor_step.accuracy.preview_deflection_mm.to_bits()
                || descriptor.settings.angular_rad.to_bits()
                    != vendor_step.accuracy.preview_angular_rad.to_bits()
            {
                return Err("vendor source descriptor does not match authenticated import".into());
            }
        }
        (None, None, None) if vendor_step.accuracy.analysis_error_bound_mm.is_none() => {}
        _ => return Err("incomplete vendor qualification metadata".into()),
    }
    if !is_sha256_hex(expected_sha)
        || !is_sha256_hex(&vendor_step.source_sha256)
        || vendor_step.source_sha256 != expected_sha
    {
        return Err("STEP import returned a mismatched or non-canonical sourceSha256".into());
    }
    let expected_options = expected_options.validate()?;
    vendor_step.import_options.validate()?;
    if !vendor_step.import_options.same_identity(expected_options) {
        return Err("STEP import returned mismatched import options".into());
    }
    if !valid_mesh_parts(&mesh.positions, &mesh.normals, 9)
        || vendor_step.surface_positions_mm_f64.len() != mesh.positions.len()
        || vendor_step
            .surface_positions_mm_f64
            .iter()
            .any(|value| !value.is_finite())
        || vendor_step
            .surface_positions_mm_f64
            .iter()
            .zip(&mesh.positions)
            .any(|(source, render)| (*source as f32) != *render)
    {
        return Err("STEP import surface buffers are missing or inconsistent".into());
    }
    if vendor_step.source_faces.is_empty()
        || vendor_step.source_faces.iter().any(|face| {
            !valid_step_entity_id(&face.solid_id)
                || !valid_step_entity_id(&face.face_id)
                || !valid_step_entity_id(&face.support_id)
                || face.support_kind.trim().is_empty()
        })
    {
        return Err("STEP import source face provenance is missing or invalid".into());
    }
    if vendor_step.face_occurrences.is_empty()
        || vendor_step.face_occurrences.iter().any(|face| {
            (face.source_face_index as usize) >= vendor_step.source_faces.len()
                || !valid_step_entity_id(&face.representation_id)
                || face
                    .source_uncertainty_mm
                    .is_some_and(|value| !value.is_finite() || value <= 0.0)
                || face
                    .repair_displacement_mm
                    .is_some_and(|value| !value.is_finite() || value < 0.0)
        })
    {
        return Err("STEP import face occurrence provenance is missing or invalid".into());
    }
    if !valid_triangle_face_indices(
        &vendor_step.surface_positions_mm_f64,
        &vendor_step.triangle_face_occurrence_indices,
        vendor_step.face_occurrences.len(),
    ) {
        return Err("STEP import triangle face occurrence indices are invalid".into());
    }
    if !vendor_step.line_segments_mm_f64.len().is_multiple_of(6)
        || vendor_step.line_render_positions.len() != vendor_step.line_segments_mm_f64.len()
        || vendor_step.segment_line_occurrence_indices.len()
            != vendor_step.line_segments_mm_f64.len() / 6
        || vendor_step
            .line_segments_mm_f64
            .iter()
            .any(|value| !value.is_finite())
        || vendor_step
            .line_render_positions
            .iter()
            .any(|value| !value.is_finite())
        || vendor_step
            .line_segments_mm_f64
            .iter()
            .zip(&vendor_step.line_render_positions)
            .any(|(source, render)| (*source as f32) != *render)
        || vendor_step
            .line_occurrences
            .iter()
            .enumerate()
            .any(|(index, line)| {
                line.line_occurrence_index as usize != index
                    || !valid_step_entity_id(&line.trimmed_curve_id)
                    || !valid_step_entity_id(&line.source_line_id)
                    || !valid_step_entity_id(&line.curve_set_id)
                    || !valid_step_entity_id(&line.representation_id)
                    || !line.source_unit_to_mm.is_finite()
                    || line.source_unit_to_mm <= 0.0
                    || line.placement_f64.iter().any(|value| !value.is_finite())
                    || line
                        .declared_uncertainty_mm
                        .is_some_and(|value| !value.is_finite() || value <= 0.0)
            })
        || vendor_step
            .segment_line_occurrence_indices
            .iter()
            .any(|index| (*index as usize) >= vendor_step.line_occurrences.len())
    {
        return Err("STEP import source line buffers or metadata are invalid".into());
    }
    if vendor_step.precision.iter().any(|precision| {
        !valid_step_entity_id(&precision.representation_id)
            || !valid_step_entity_id(&precision.context_id)
            || precision.declarations.iter().any(|declaration| {
                !valid_step_entity_id(&declaration.entity_id)
                    || !valid_step_entity_id(&declaration.length_unit_id)
                    || !declaration.millimetres.is_finite()
                    || declaration.millimetres <= 0.0
            })
    }) {
        return Err("STEP import precision declarations are invalid".into());
    }
    let accuracy = &vendor_step.accuracy;
    if !accuracy.preview_deflection_mm.is_finite()
        || accuracy.preview_deflection_mm <= 0.0
        || !accuracy.preview_angular_rad.is_finite()
        || accuracy.preview_angular_rad <= 0.0
        || accuracy
            .analysis_error_bound_mm
            .is_some_and(|value| !value.is_finite() || value < 0.0)
        || accuracy
            .selected_repair_budget_mm
            .is_some_and(|value| !value.is_finite() || value <= 0.0)
        || accuracy
            .max_repair_displacement_mm
            .is_some_and(|value| !value.is_finite() || value < 0.0)
        || expected_options
            .target_deflection_mm
            .is_some_and(|target| accuracy.preview_deflection_mm > target)
        || !accuracy.preview_floor_mm.is_finite()
        || accuracy.preview_floor_mm < 0.0
        || !accuracy.preview_declared_multiplier.is_finite()
        || accuracy.preview_declared_multiplier < 0.0
        || accuracy
            .max_sampled_support_residual_mm
            .is_some_and(|value| !value.is_finite() || value < 0.0)
    {
        return Err("STEP import accuracy metadata is invalid".into());
    }
    let bounds_tolerance = if accuracy.bounds_from_source_geometry {
        0.03
    } else {
        0.0
    };
    let contains = |positions: &[f64]| {
        positions.len().is_multiple_of(3)
            && positions.as_chunks::<3>().0.iter().all(|point| {
                (0..3).all(|axis| {
                    bounds.min[axis] - bounds_tolerance <= point[axis]
                        && point[axis] <= bounds.max[axis] + bounds_tolerance
                })
            })
    };
    if !contains(&vendor_step.surface_positions_mm_f64)
        || !contains(&vendor_step.line_segments_mm_f64)
    {
        return Err("STEP import bounds omit returned surface or line coordinates".into());
    }
    Ok(())
}

pub fn validate_collision_query(query: &CadCollisionQuery) -> Result<(), String> {
    query.validate_base()?;
    crate::cad_qualification::validate_operand(&query.left)?;
    crate::cad_qualification::validate_operand(&query.right)
}

pub fn validate_collision_mesh_pair(meshes: &CadCollisionMeshPair) -> Result<(), String> {
    validate_collision_mesh_pair_buffers([
        (
            &meshes.left_positions_mm_f64,
            &meshes.left_triangle_face_occurrence_indices,
        ),
        (
            &meshes.right_positions_mm_f64,
            &meshes.right_triangle_face_occurrence_indices,
        ),
    ])
}

/// Validate both sides before callers copy or transfer the buffers.
pub fn validate_collision_mesh_pair_buffers(pair: [(&[f64], &[u32]); 2]) -> Result<(), String> {
    checked_pair_buffer_bytes(
        pair[0].0.len(),
        pair[0].1.len(),
        pair[1].0.len(),
        pair[1].1.len(),
    )?;
    for (positions, tags) in pair {
        if !validate_triangle_tag_buffers(positions.len(), tags.len())
            || positions.len() / 3 > u32::MAX as usize
            || positions.iter().any(|value| !value.is_finite())
        {
            return Err("collision mesh buffers or triangle tags are invalid".into());
        }
    }
    Ok(())
}

pub fn validate_collision_observation(
    meshes: Option<&CadCollisionMeshPair>,
    observation: &CadCollisionObservation,
) -> Result<(), String> {
    let valid_pair = |pair: &CadTrianglePairProvenance| -> bool {
        let Some(meshes) = meshes else {
            return true;
        };
        let left_tris = meshes.left_triangle_face_occurrence_indices.len();
        let right_tris = meshes.right_triangle_face_occurrence_indices.len();
        (pair.left.triangle_index as usize) < left_tris
            && meshes.left_triangle_face_occurrence_indices[pair.left.triangle_index as usize]
                == pair.left.face_occurrence_index
            && (pair.right.triangle_index as usize) < right_tris
            && meshes.right_triangle_face_occurrence_indices[pair.right.triangle_index as usize]
                == pair.right.face_occurrence_index
    };
    match observation {
        CadCollisionObservation::SurfaceIntersecting {
            intersection_triangles,
            contact_witness,
        } => {
            if !valid_pair(intersection_triangles) {
                return Err("collision intersection triangle provenance is invalid".into());
            }
            if let Some(witness) = contact_witness
                && (!valid_pair(&witness.triangles)
                    || witness
                        .point1_mm
                        .iter()
                        .chain(&witness.point2_mm)
                        .chain(&witness.normal1)
                        .chain(&witness.normal2)
                        .any(|value| !value.is_finite())
                    || !witness.triangle_pair_contact_dist_mm.is_finite())
            {
                return Err("collision contact witness is invalid".into());
            }
        }
        CadCollisionObservation::SurfaceSeparated {
            surface_distance_mm,
            closest_points,
        } => {
            if !surface_distance_mm.is_finite()
                || *surface_distance_mm < 0.0
                || !valid_pair(&closest_points.triangles)
                || closest_points
                    .point1_mm
                    .iter()
                    .chain(&closest_points.point2_mm)
                    .any(|value| !value.is_finite())
            {
                return Err("collision separated surface observation is invalid".into());
            }
        }
        CadCollisionObservation::Uncertain { reason, .. } => {
            if reason.trim().is_empty() {
                return Err("collision uncertain observation omitted reason".into());
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CadJobError {
    Stale(String),
    Blocked(String),
    Failed(String),
    Cancelled,
}

impl std::fmt::Display for CadJobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale(reason) | Self::Blocked(reason) | Self::Failed(reason) => {
                f.write_str(reason)
            }
            Self::Cancelled => f.write_str("CAD job was cancelled"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedCadSnapshot {
    pub identity: CadSnapshotIdentity,
    pub prepared: PreparedCaseAssemblyIR,
    pub mechanical_assembly: Option<MechanicalAssembly>,
}

pub fn revision_supported_by_cad_boundary(revision: u64) -> bool {
    revision <= MAX_CAD_REVISION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_mesh_edges_survive_a_serde_round_trip_and_stay_optional() {
        let with_edges = CadBodyMesh {
            id: "tray".into(),
            name: "Tray".into(),
            positions: vec![0., 0., 0.].into(),
            normals: vec![0., 0., 1.].into(),
            edge_starts: Some(vec![0., 0., 0.].into()),
            edge_ends: Some(vec![1., 0., 0.].into()),
        };
        let encoded = serde_json::to_string(&with_edges).unwrap();
        assert!(encoded.contains("\"edgeStarts\":[0.0,0.0,0.0]"));
        assert!(encoded.contains("\"edgeEnds\":[1.0,0.0,0.0]"));
        assert_eq!(
            serde_json::from_str::<CadBodyMesh>(&encoded).unwrap(),
            with_edges
        );
        // Serialized payloads from before edges existed still deserialize.
        let legacy = serde_json::from_str::<CadBodyMesh>(
            r#"{"id":"tray","name":"Tray","positions":[0.0,0.0,0.0],"normals":[0.0,0.0,1.0]}"#,
        )
        .unwrap();
        assert_eq!(legacy.edge_starts, None);
        assert_eq!(legacy.edge_ends, None);
        assert!(
            !serde_json::to_string(&legacy)
                .unwrap()
                .contains("edgeStarts")
        );
    }

    #[test]
    fn edge_buffers_must_match_align_and_stay_finite() {
        assert!(valid_edge_buffers(&[], &[]));
        assert!(valid_edge_buffers(&[0., 0., 0.], &[1., 0., 0.]));
        assert!(!valid_edge_buffers(&[0., 0., 0.], &[1., 0.]));
        assert!(!valid_edge_buffers(&[0., 0.], &[1., 0.]));
        assert!(!valid_edge_buffers(&[0., 0., f32::NAN], &[1., 0., 0.]));
        assert!(!valid_edge_buffers(&[0., 0., 0.], &[1., 0., f32::INFINITY]));
    }

    #[test]
    fn cad_revision_boundary_rejects_values_that_would_lose_integer_identity() {
        assert!(revision_supported_by_cad_boundary(MAX_CAD_REVISION));
        assert!(!revision_supported_by_cad_boundary(MAX_CAD_REVISION + 1));
        assert!(!revision_supported_by_cad_boundary(u64::MAX));
    }

    #[test]
    fn completed_cad_reply_requires_current_operation_and_valid_payload() {
        let identity = CadSnapshotIdentity {
            token: 3,
            session_epoch: 2,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
            revision: 7,
        };
        let request = CadRequest {
            request_id: "req".into(),
            job_id: "job".into(),
            identity: identity.clone(),
            operation: CadOperation::ExportStep,
            prepared: None,
            body_digests: vec![],
            source_sha256: None,
            step_import_options: None,
            stl_options: None,
            collision_query: None,
            generated_analysis_request: None,
            collision_meshes: None,
            input_bytes: vec![],
        };
        let mut reply = CadReply {
            request_id: "req".into(),
            job_id: "job".into(),
            identity: identity.clone(),
            operation: CadOperation::ExportStep,
            outcome: CadReplyOutcome::Completed,
            result: Some(CadResult {
                revision: 7,
                step: b"ISO-10303-21;\nEND-ISO-10303-21;".to_vec(),
                ..CadResult::default()
            }),
            error: None,
            timings: None,
        };
        assert!(validate_reply(&request, reply.clone(), &identity).is_ok());

        reply.operation = CadOperation::Exact;
        assert!(matches!(
            validate_reply(&request, reply.clone(), &identity),
            Err(CadJobError::Stale(_))
        ));
        reply.operation = CadOperation::ExportStep;
        reply.result.as_mut().unwrap().step = b"not STEP".to_vec();
        assert!(matches!(
            validate_reply(&request, reply, &identity),
            Err(CadJobError::Failed(_))
        ));
    }

    #[test]
    fn stl_reply_preserves_binary_bytes_and_requires_matching_verification() {
        let identity = CadSnapshotIdentity {
            token: 3,
            session_epoch: 2,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
            revision: 7,
        };
        let request = CadRequest {
            request_id: "stl-request".into(),
            job_id: "stl-job".into(),
            identity: identity.clone(),
            operation: CadOperation::ExportStl,
            prepared: None,
            body_digests: vec![],
            source_sha256: None,
            step_import_options: None,
            stl_options: Some(ExportMeshQuality::Fine.options()),
            collision_query: None,
            generated_analysis_request: None,
            collision_meshes: None,
            input_bytes: vec![],
        };
        let frame = serde_json::to_value(&request).unwrap();
        assert_eq!(frame["operation"], "export-stl");
        assert_eq!(frame["stlOptions"]["angular_rad"], 0.044);
        let mut bytes = vec![0; 84 + 50 * 4];
        bytes[80..84].copy_from_slice(&4_u32.to_le_bytes());
        bytes[100] = 0xff;
        let reply = CadReply {
            request_id: request.request_id.clone(),
            job_id: request.job_id.clone(),
            identity: identity.clone(),
            operation: request.operation,
            outcome: CadReplyOutcome::Completed,
            result: Some(CadResult {
                revision: identity.revision,
                stl: Some(bytes.clone()),
                stl_report: Some(StlVerificationReport {
                    triangles: 4,
                    bounds_mm: [[0.; 3], [1.; 3]],
                    volume_cm3: 0.001,
                    watertight_f32: true,
                    manifold_f32: true,
                    deflection_mm: 0.005,
                }),
                ..CadResult::default()
            }),
            error: None,
            timings: None,
        };
        let decoded: CadReply =
            serde_json::from_value(serde_json::to_value(reply).unwrap()).unwrap();
        let result = validate_reply(&request, decoded.clone(), &identity).unwrap();
        assert_eq!(result.stl.unwrap(), bytes);
        assert!(result.mesh.is_none());
        for corrupt in ["missing report", "truncated bytes", "wrong tolerance"] {
            let mut bad = decoded.clone();
            let result = bad.result.as_mut().unwrap();
            match corrupt {
                "missing report" => result.stl_report = None,
                "truncated bytes" => {
                    result.stl.as_mut().unwrap().pop();
                }
                _ => result.stl_report.as_mut().unwrap().deflection_mm = 0.1,
            }
            assert!(
                matches!(
                    validate_reply(&request, bad, &identity),
                    Err(CadJobError::Failed(_))
                ),
                "{corrupt}"
            );
        }
    }

    fn sample_vendor_step(sha256: &str) -> CadVendorStep {
        CadVendorStep {
            analysis_ref: None,
            analysis_mesh: None,
            source_qualification: None,
            source_sha256: sha256.into(),
            import_options: CadStepImportOptions::default(),
            surface_positions_mm_f64: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.],
            source_faces: vec![CadStepSourceFace {
                solid_id: "10".into(),
                shell_index: 0,
                face_id: "20".into(),
                support_id: "30".into(),
                support_kind: "PLANE".into(),
                color: None,
            }],
            face_occurrences: vec![CadStepFaceOccurrence {
                source_face_index: 0,
                solid_occurrence_index: 0,
                representation_id: "40".into(),
                source_uncertainty_mm: Some(0.01),
                repair_displacement_mm: None,
            }],
            triangle_face_occurrence_indices: vec![0],
            line_segments_mm_f64: vec![],
            line_render_positions: vec![],
            line_occurrences: vec![],
            segment_line_occurrence_indices: vec![],
            precision: vec![CadStepPrecision {
                representation_id: "40".into(),
                context_id: "50".into(),
                geometric_dimension: Some(3),
                declarations: vec![CadStepUncertainty {
                    entity_id: "60".into(),
                    length_unit_id: "70".into(),
                    millimetres: 0.01,
                }],
            }],
            accuracy: CadStepAccuracy {
                preview_deflection_mm: 0.1,
                preview_angular_rad: 0.5,
                analysis_error_bound_mm: None,
                bounds_from_source_geometry: true,
                mesh_closed_oriented: false,
                preview_floor_mm: 0.02,
                preview_declared_multiplier: 2.0,
                relaxed_beyond_declared_precision: false,
                sampled_support_checks: 0,
                max_sampled_support_residual_mm: None,
                fallback_meshed_faces: 0,
                discarded_display_triangles: 0,
                selected_repair_budget_mm: None,
                max_repair_displacement_mm: None,
            },
        }
    }

    #[test]
    fn read_step_reply_requires_canonical_source_identity() {
        let sha = "4bf5122f344554c53bde2ebb8cd2b7e3d1600ad631c385a5d7cce23c7785459a";
        let mut request_json = serde_json::json!({
            "requestId": "step-source", "jobId": "step-source",
            "identity": {"token": 1, "sessionEpoch": 1, "documentId": "doc",
                "boardId": "board", "instanceId": null, "revision": 7},
            "operation": "read-step", "prepared": null,
            "sourceSha256": sha
        });
        let request: CadRequest = serde_json::from_value(request_json.clone()).unwrap();
        let reply = CadReply {
            request_id: request.request_id.clone(),
            job_id: request.job_id.clone(),
            identity: request.identity.clone(),
            operation: CadOperation::ReadStep,
            outcome: CadReplyOutcome::Completed,
            result: Some(CadResult {
                revision: 7,
                mesh: Some(CadMesh {
                    positions: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.],
                    normals: vec![0., 0., 1., 0., 0., 1., 0., 0., 1.],
                }),
                bounds: Some(CadBounds {
                    min: [0., 0., 0.],
                    max: [1., 1., 0.],
                }),
                vendor_step: Some(sample_vendor_step(sha)),
                ..CadResult::default()
            }),
            error: None,
            timings: None,
        };
        assert!(validate_reply(&request, reply.clone(), &request.identity).is_ok());
        let mut missing_vendor_step = reply.clone();
        missing_vendor_step.result.as_mut().unwrap().vendor_step = None;
        assert!(matches!(
            validate_reply(&request, missing_vendor_step, &request.identity),
            Err(CadJobError::Failed(_))
        ));
        let mut mismatched_sha = reply.clone();
        mismatched_sha
            .result
            .as_mut()
            .unwrap()
            .vendor_step
            .as_mut()
            .unwrap()
            .source_sha256 = "0".repeat(64);
        assert!(matches!(
            validate_reply(&request, mismatched_sha, &request.identity),
            Err(CadJobError::Failed(_))
        ));
        for invalid in [
            serde_json::Value::Null,
            serde_json::json!(""),
            serde_json::json!("00"),
            serde_json::json!("4BF5122F344554C53BDE2EBB8CD2B7E3D1600AD631C385A5D7CCE23C7785459A"),
            serde_json::json!("gbf5122f344554c53bde2ebb8cd2b7e3d1600ad631c385a5d7cce23c7785459a"),
        ] {
            request_json["sourceSha256"] = invalid;
            let request: CadRequest = serde_json::from_value(request_json.clone()).unwrap();
            assert!(
                matches!(
                    validate_reply(&request, reply.clone(), &request.identity),
                    Err(CadJobError::Failed(_))
                ),
                "source identity must be canonical: {}",
                request_json["sourceSha256"]
            );
        }
    }

    #[test]
    fn read_step_reply_requires_the_captured_result_revision() {
        let sha = "4bf5122f344554c53bde2ebb8cd2b7e3d1600ad631c385a5d7cce23c7785459a";
        let identity = CadSnapshotIdentity {
            token: 3,
            session_epoch: 2,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
            revision: 7,
        };
        let request = CadRequest {
            request_id: "read-step-request".into(),
            job_id: "read-step-job".into(),
            identity: identity.clone(),
            operation: CadOperation::ReadStep,
            prepared: None,
            body_digests: vec![],
            source_sha256: Some(sha.into()),
            step_import_options: None,
            stl_options: None,
            collision_query: None,
            generated_analysis_request: None,
            collision_meshes: None,
            input_bytes: vec![],
        };
        let mut reply = CadReply {
            request_id: request.request_id.clone(),
            job_id: request.job_id.clone(),
            identity: identity.clone(),
            operation: CadOperation::ReadStep,
            outcome: CadReplyOutcome::Completed,
            result: Some(CadResult {
                revision: 7,
                mesh: Some(CadMesh {
                    positions: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.],
                    normals: vec![0., 0., 1., 0., 0., 1., 0., 0., 1.],
                }),
                bounds: Some(CadBounds {
                    min: [0., 0., 0.],
                    max: [1., 1., 0.],
                }),
                vendor_step: Some(sample_vendor_step(sha)),
                ..CadResult::default()
            }),
            error: None,
            timings: None,
        };
        assert!(validate_reply(&request, reply.clone(), &identity).is_ok());
        for other_revision in [0, 6, 8] {
            reply.result.as_mut().unwrap().revision = other_revision;
            assert!(matches!(
                validate_reply(&request, reply.clone(), &identity),
                Err(CadJobError::Stale(_))
            ));
        }
    }

    #[test]
    fn exact_accepts_public_case_payload_without_optional_bounds() {
        let identity = CadSnapshotIdentity {
            token: 9,
            session_epoch: 4,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
            revision: 7,
        };
        let request = CadRequest {
            request_id: "exact-request".into(),
            job_id: "exact-job".into(),
            identity: identity.clone(),
            operation: CadOperation::Exact,
            prepared: None,
            body_digests: vec![],
            source_sha256: None,
            step_import_options: None,
            stl_options: None,
            collision_query: None,
            generated_analysis_request: None,
            collision_meshes: None,
            input_bytes: vec![],
        };
        // The public provider's case-result payload contains revision, STEP,
        // mesh, and bodies; unlike its STEP import payload, it omits bounds.
        let reply = CadReply {
            request_id: request.request_id.clone(),
            job_id: request.job_id.clone(),
            identity: identity.clone(),
            operation: CadOperation::Exact,
            outcome: CadReplyOutcome::Completed,
            result: Some(CadResult {
                revision: 7,
                step: b"ISO-10303-21;\nEND-ISO-10303-21;".to_vec(),
                mesh: Some(CadMesh {
                    positions: vec![0.0, 0.0, 0.0],
                    normals: vec![0.0, 0.0, 1.0],
                }),
                bodies: vec![CadBodyMesh {
                    id: "case-body".into(),
                    name: "Case body".into(),
                    positions: vec![0.0, 0.0, 0.0].into(),
                    normals: vec![0.0, 0.0, 1.0].into(),
                    edge_starts: None,
                    edge_ends: None,
                }],
                bounds: None,
                ..CadResult::default()
            }),
            error: None,
            timings: None,
        };

        assert!(validate_reply(&request, reply.clone(), &identity).is_ok());

        let mut malformed_bounds = reply.clone();
        malformed_bounds.result.as_mut().unwrap().bounds = Some(CadBounds {
            min: [2.0, 0.0, 0.0],
            max: [1.0, 0.0, 0.0],
        });
        assert!(matches!(
            validate_reply(&request, malformed_bounds, &identity),
            Err(CadJobError::Failed(_))
        ));

        let mut read_request = request;
        read_request.operation = CadOperation::ReadStep;
        read_request.source_sha256 =
            Some("4bf5122f344554c53bde2ebb8cd2b7e3d1600ad631c385a5d7cce23c7785459a".into());
        let mut read_reply = reply;
        read_reply.operation = CadOperation::ReadStep;
        assert!(matches!(
            validate_reply(&read_request, read_reply, &identity),
            Err(CadJobError::Failed(_))
        ));
    }
}

#[cfg(test)]
mod generated_collision_identity_tests {
    use super::*;

    #[test]
    fn generated_analysis_checks_body_geometry_revision_accuracy_and_retained_tags() {
        let body: PreparedCaseIR = serde_json::from_value(serde_json::json!({
            "revision": 7, "body": {"id":"plate","name":"Plate","boardId":"board","kind":"plate","thickness":2.0,"clearance":0.0},
            "regions": [{"outer":[{"x":0,"y":0},{"x":1,"y":0},{"x":0,"y":1}],"holes":[],"cavities":[],"gaskets":[],"mounts":[]}]
        })).unwrap();
        let prepared = PreparedCaseAssemblyIR {
            revision: 7,
            bodies: vec![body.clone()],
        };
        let metadata = CadGeneratedAnalysisRequest {
            body_id: "plate".into(),
            geometry_identity: generated_geometry_identity(&body).unwrap(),
            target_deflection_mm: Some(0.01),
        };
        assert!(validate_generated_analysis_request(Some(&prepared), 7, &metadata).is_ok());
        let mut changed = prepared.clone();
        changed.bodies[0].body.thickness += 0.1;
        assert!(validate_generated_analysis_request(Some(&changed), 7, &metadata).is_err());
        assert!(validate_generated_analysis_request(Some(&prepared), 8, &metadata).is_err());
        let mut duplicate = prepared.clone();
        duplicate.bodies.push(body);
        assert!(validate_generated_analysis_request(Some(&duplicate), 7, &metadata).is_err());
        let analysis = CadGeneratedAnalysis {
            analysis_ref: None,
            analysis_mesh: None,
            source_qualification: None,
            body_id: "plate".into(),
            revision: 7,
            geometry_identity: metadata.geometry_identity.clone(),
            surface_positions_mm_f64: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.],
            triangle_face_occurrence_indices: vec![0],
            source_faces: vec![CadGeneratedSourceFace {
                solid_index: 0,
                shell_index: 0,
                face_index: 4,
                support_kind: "plane".into(),
            }],
            face_occurrences: vec![CadGeneratedFaceOccurrence {
                source_face_index: 0,
                solid_occurrence_index: 0,
            }],
            analysis_error_bound_mm: None,
            mesh_closed_oriented: true,
            deflection_mm: 0.01,
        };
        assert!(validate_generated_analysis(&metadata, 7, &analysis).is_ok());
        let mut bad = analysis.clone();
        bad.deflection_mm = 0.1;
        assert!(
            validate_generated_analysis(&metadata, 7, &bad).is_err(),
            "coarse mesh cannot satisfy a tighter request"
        );
        let mut bad = analysis.clone();
        bad.triangle_face_occurrence_indices[0] = 1;
        assert!(validate_generated_analysis(&metadata, 7, &bad).is_err());
        let mut bad = analysis.clone();
        bad.geometry_identity.push('x');
        assert!(validate_generated_analysis(&metadata, 7, &bad).is_err());
        let mut bad = analysis;
        bad.analysis_error_bound_mm = Some(f64::NAN);
        assert!(validate_generated_analysis(&metadata, 7, &bad).is_err());
    }

    #[test]
    fn collision_operand_accepts_generated_identity_without_a_step_hash_and_rejects_ambiguity() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../cad/wasm/tests/fixtures/generated-analysis-contract.json"
        ))
        .unwrap();
        let mut operand =
            fixture["qualificationV2"]["activation"]["generatedQueryMetadata"]["left"].clone();
        let query = |operand: serde_json::Value| -> Result<(), String> {
            let query: CadCollisionQuery = serde_json::from_value(serde_json::json!({
                "left": operand, "right": operand, "clearanceThresholdMm": 0.0,
                "requestedAccuracyMm": null, "qualificationLimits": crate::cad_qualification::Limits::default()
            }))
            .map_err(|error| error.to_string())?;
            validate_collision_query(&query)
        };
        assert!(
            query(operand.clone()).is_ok(),
            "generated identity must not require a fake STEP SHA"
        );
        operand["sourceSha256"] = "a".repeat(64).into();
        assert!(
            query(operand.clone()).is_err(),
            "two identities are ambiguous"
        );
        operand.as_object_mut().unwrap().remove("sourceSha256");
        operand["importOptions"] = serde_json::json!({"previewRepairBudgetMm": 0.1});
        assert!(
            query(operand).is_err(),
            "generated geometry cannot carry STEP repair settings"
        );
    }

    #[test]
    fn body_digests_validation_checks_length_hex_and_operation() {
        let digest = format_body_digest([0xab; 32]);
        assert!(is_sha256_hex(&digest));
        assert_eq!(digest, "ab".repeat(32));

        for op in [CadOperation::Preview, CadOperation::Exact] {
            assert!(validate_body_digests(op, false, 2, &[digest.clone(), digest.clone()]).is_ok());
            assert!(
                validate_body_digests(op, false, 2, std::slice::from_ref(&digest)).is_err(),
                "mismatched digest count must be rejected"
            );
            assert!(
                validate_body_digests(op, false, 1, &[digest.clone(), digest.clone()]).is_err(),
                "extra digest must be rejected"
            );
            assert!(
                validate_body_digests(op, false, 1, &["not-a-sha256".into()]).is_err(),
                "non-hex digest must be rejected"
            );
            assert!(
                validate_body_digests(op, false, 1, &["AB".repeat(32)]).is_err(),
                "uppercase hex digest must be rejected"
            );
        }

        // Keycap preview and non-Preview/Exact operations must reject non-empty digests.
        assert!(validate_body_digests(CadOperation::Preview, true, 0, &[]).is_ok());
        assert!(
            validate_body_digests(
                CadOperation::Preview,
                true,
                0,
                std::slice::from_ref(&digest)
            )
            .is_err()
        );
        for op in [
            CadOperation::ExportStep,
            CadOperation::ExportStl,
            CadOperation::ReadStep,
            CadOperation::CollisionQuery,
            CadOperation::AnalyzeGeneratedBody,
            CadOperation::PrintKeycaps,
        ] {
            assert!(validate_body_digests(op, false, 1, &[]).is_ok());
            assert!(
                validate_body_digests(op, false, 1, std::slice::from_ref(&digest)).is_err(),
                "unexpected body_digests on {op:?} must be rejected"
            );
        }
    }
}

#[cfg(test)]
mod behavior_tests;
