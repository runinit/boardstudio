use crate::cad_jobs::{
    CadCollisionMeshPair, CadCollisionQuery, CadOperation, CadSnapshotIdentity,
    CadStepImportOptions, ExportMeshOptions, MAX_COLLISION_QUERY_BYTES,
};
use crate::cad_qualification::{AnalysisMesh, AnalysisRef, SourceQualification};
use boardstudio_model::model::{KeycapSpec, PreparedCaseAssemblyIR};
use js_sys::{Function, Object, Reflect};
use serde::{Deserialize, Serialize};
use std::fmt;
use wasm_bindgen::{JsCast, JsValue};

pub(super) const READY_TIMEOUT_MS: i32 = 60_000;
pub(super) const REQUEST_TIMEOUT_MS: i32 = 120_000;
pub(super) const MAX_STEP_BYTES: usize = 32 * 1024 * 1024;
pub(super) const KEYCAPS_PREVIEW_BATCH_SIZE: usize = 8;
// Keep batching within cad/wasm's whole-request keycap limit.
pub(super) const MAX_KEYCAPS_PER_REQUEST: usize = 4096;
pub const KEYCAP_STEP_UNSUPPORTED: &str =
    "Keycap STEP export is unsupported; build_keycaps returns preview meshes only";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CadWorkerError(pub String);
impl fmt::Display for CadWorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CadWorkerError {}

// Wire envelope types stay `pub` so `boardstudio-web`'s page suite can drive them via
// `test_hooks`, while worker production code routes through private `dispatch`/`protocol` helpers.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CadEnvelope {
    pub request_id: String,
    pub job_id: String,
    pub identity: CadSnapshotIdentity,
    pub operation: CadOperation,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireReply {
    #[serde(flatten)]
    pub header: CadEnvelope,
    pub outcome: crate::cad_jobs::CadReplyOutcome,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<crate::cad_jobs::CadTimingReport>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "P: Deserialize<'de>")
)]
pub struct WireRequest<P = PreparedCaseAssemblyIR> {
    pub request_id: String,
    pub job_id: String,
    pub identity: CadSnapshotIdentity,
    pub operation: CadOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared: Option<P>,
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
    pub generated_analysis_request: Option<crate::cad_jobs::CadGeneratedAnalysisRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keycaps: Option<KeycapsInput>,
    #[serde(skip)]
    pub collision_meshes: Option<CadCollisionMeshPair>,
    #[serde(skip)]
    pub input_bytes: Vec<u8>,
    #[serde(default)]
    pub packaged_step: bool,
}

impl<P> WireRequest<P> {
    pub fn header(&self) -> CadEnvelope {
        CadEnvelope {
            request_id: self.request_id.clone(),
            job_id: self.job_id.clone(),
            identity: self.identity.clone(),
            operation: self.operation,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeycapsInput {
    pub(super) revision: u64,
    pub(super) specs: Vec<KeycapSpec>,
}

pub(super) struct ProviderHandle(pub(super) JsValue);
impl Drop for ProviderHandle {
    fn drop(&mut self) {
        if let Ok(free) = Reflect::get(&self.0, &"free".into())
            && let Some(free) = free.dyn_ref::<Function>()
        {
            let _ = free.call0(&self.0);
        }
    }
}

pub struct OwnedAnalysis {
    pub(super) handle: ProviderHandle,
    pub reference: AnalysisRef,
    pub(super) descriptor: AnalysisMesh,
    pub(super) source: SourceQualification,
    pub(super) scope: CadSnapshotIdentity,
    pub(super) task: String,
    pub(super) job: String,
    pub(super) retained_bytes: Option<usize>,
    // Transport comparison only. Proof remains exclusively in the opaque owner.
    pub(super) positions: Vec<f64>,
    pub(super) tags: Vec<u32>,
}

pub(super) const MAX_COLLISION_BYTES: usize = MAX_COLLISION_QUERY_BYTES;

pub(super) fn same_scope(a: &CadSnapshotIdentity, b: &CadSnapshotIdentity) -> bool {
    a.session_epoch == b.session_epoch
        && a.document_id == b.document_id
        && a.board_id == b.board_id
        && a.instance_id == b.instance_id
}

pub fn keycap_operation_error(operation: &CadOperation, has_keycaps: bool) -> Option<&'static str> {
    if !has_keycaps {
        return (operation == &CadOperation::PrintKeycaps)
            .then_some("Printable keycaps require keycap input");
    }
    match operation {
        CadOperation::Preview | CadOperation::PrintKeycaps => None,
        CadOperation::ExportStep => Some(KEYCAP_STEP_UNSUPPORTED),
        CadOperation::Exact
        | CadOperation::ExportStl
        | CadOperation::ReadStep
        | CadOperation::CollisionQuery
        | CadOperation::AnalyzeGeneratedBody => Some("Keycap CAD input is only valid for preview"),
    }
}

pub fn worker_message(kind: &str, message: &str) -> JsValue {
    let value = Object::new();
    let _ = Reflect::set(&value, &"kind".into(), &JsValue::from_str(kind));
    let _ = Reflect::set(&value, &"frame".into(), &JsValue::from_str(message));
    value.into()
}

pub fn js_message(value: JsValue) -> String {
    js_message_or(value, "JavaScript CAD provider failed")
}

pub(super) fn js_message_or(value: JsValue, fallback: &str) -> String {
    if let Some(text) = value.as_string() {
        return text;
    }
    let field = |name: &str| {
        Reflect::get(&value, &name.into())
            .ok()
            .and_then(|field| field.as_string())
    };
    crate::cad_diagnostics::error_message(
        field("name").as_deref(),
        field("message").as_deref(),
        fallback,
    )
}

pub(super) fn js_error(error: JsValue) -> CadWorkerError {
    CadWorkerError(js_message_or(error, "JavaScript CAD worker failure"))
}

pub(super) fn perf_now() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        wasm_perf::perf_now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        -1.0
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_perf {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(inline_js = r#"
export function bsCadWorkerPerfNow() {
    const p = globalThis.performance;
    return p && typeof p.now === 'function' ? p.now() : -1;
}
"#)]
    extern "C" {
        #[wasm_bindgen(js_name = bsCadWorkerPerfNow)]
        pub(super) fn perf_now() -> f64;
    }
}
