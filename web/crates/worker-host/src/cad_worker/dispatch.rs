use super::analysis_storage::stage_analysis;
use super::protocol::{
    collision_mesh_buffers, exact_fields, js_get, raw_query_metadata, strict_metadata, string_field,
};
use super::queue::WorkerQueue;
use super::types::{
    CadEnvelope, KEYCAPS_PREVIEW_BATCH_SIZE, MAX_STEP_BYTES, OwnedAnalysis, WireReply, WireRequest,
    js_message,
};
use crate::cad_jobs::{
    CadBodyTiming, CadOperation, CadReplyOutcome, CadSnapshotIdentity, CadStepImportOptions,
    CadTimingReport, validate_body_digests, validate_collision_query,
};
use crate::cad_qualification::{self as qualification, Source};
use boardstudio_core_kernel::hash::sha256_hex;
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use serde::Serialize;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;

type OperationError = (String, bool);

fn failed(reason: impl Into<String>) -> OperationError {
    (reason.into(), false)
}

#[allow(clippy::result_large_err)]
pub async fn run_request(
    queue: &Rc<RefCell<WorkerQueue>>,
    module: &JsValue,
    request: WireRequest,
    bytes: Vec<u8>,
) -> Result<(WireReply, JsValue), (CadEnvelope, String, bool)> {
    let mut staged = None;
    let mut pinned = Vec::new();
    let mut timings = None;
    let result = async {
        let result = execute_operation(
            queue,
            module,
            &request,
            &bytes,
            &mut staged,
            &mut pinned,
            &mut timings,
        )
        .await?;
        // Let queued cancel messages run after synchronous CAD calls before publishing.
        yield_to_worker().await;
        if queue.borrow().cancelled.contains(&request.job_id) {
            return Err((
                "CAD job cancelled after the synchronous kernel call".into(),
                true,
            ));
        }
        if queue
            .borrow()
            .latest_snapshot
            .as_ref()
            .is_some_and(|latest| latest != &request.identity)
        {
            return Err(failed("CAD result became stale after kernel yield"));
        }
        if let Some(entry) = staged {
            queue.borrow_mut().retain_analysis(entry).map_err(failed)?;
        }
        drop(pinned);
        let fields: &[(&str, &str)] = match request.operation {
            CadOperation::ReadStep => &[
                ("mesh", "mesh"),
                ("bounds", "bounds"),
                ("vendorStep", "vendorStep"),
            ],
            CadOperation::ExportStl => &[("stl", "stl"), ("stlReport", "report")],
            CadOperation::CollisionQuery => &[
                ("collision", "observation"),
                ("queryQualification", "queryQualification"),
            ],
            _ => return Ok(result),
        };
        let reply = revision_object(request.identity.revision)?;
        for &(field, source) in fields {
            js_set(&reply, field, &js_get(&result, source).map_err(failed)?)?;
        }
        Ok(reply.into())
    }
    .await
    .map_err(|(reason, cancelled)| (request.header(), reason, cancelled))?;
    Ok((
        WireReply {
            header: request.header(),
            outcome: CadReplyOutcome::Completed,
            error: None,
            timings,
        },
        result,
    ))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
struct JsAssemblyTiming {
    bodies: Vec<CadBodyTiming>,
    export_ms: f64,
}

fn decode_timing_field<T: serde::de::DeserializeOwned>(value: &JsValue) -> Option<T> {
    let field = Reflect::get(value, &JsValue::from_str("timing")).ok()?;
    if field.is_undefined() || field.is_null() {
        return None;
    }
    let text = js_sys::JSON::stringify(&field).ok()?.as_string()?;
    serde_json::from_str(&text).ok()
}

async fn execute_operation(
    queue: &Rc<RefCell<WorkerQueue>>,
    module: &JsValue,
    request: &WireRequest,
    bytes: &[u8],
    staged: &mut Option<Rc<OwnedAnalysis>>,
    pinned: &mut Vec<Rc<OwnedAnalysis>>,
    timings: &mut Option<CadTimingReport>,
) -> Result<JsValue, OperationError> {
    let identity = &request.identity;
    let check_cancelled = || {
        if queue.borrow().cancelled.contains(&request.job_id) {
            Err(("CAD job cancelled".into(), true))
        } else {
            Ok(())
        }
    };
    check_cancelled()?;
    if !matches!(
        request.operation,
        CadOperation::Preview | CadOperation::Exact
    ) || request.keycaps.is_some()
    {
        validate_body_digests(
            request.operation,
            request.keycaps.is_some(),
            0,
            &request.body_digests,
        )
        .map_err(failed)?;
    }
    let get = |value: &JsValue, field: &str| js_get(value, field).map_err(failed);
    let invoke = |name: &str, args: &[JsValue]| {
        if let Some(reason) = &queue.borrow().fatal {
            return Err(failed(reason.clone()));
        }
        get(module, name)?
            .dyn_into::<Function>()
            .and_then(|function| function.apply(&JsValue::NULL, &Array::from_iter(args.iter())))
            .map_err(|error| {
                let trapped = error.is_instance_of::<js_sys::WebAssembly::RuntimeError>();
                let reason = js_message(error);
                if trapped {
                    queue.borrow_mut().fatal = Some(reason.clone());
                }
                failed(reason)
            })
    };
    let prepare = || {
        request
            .prepared
            .as_ref()
            .ok_or_else(|| failed("CAD request omitted prepared case"))
    };
    Ok(match request.operation {
        CadOperation::AnalyzeGeneratedBody => {
            let metadata = request
                .generated_analysis_request
                .as_ref()
                .ok_or_else(|| failed("generated analysis omitted metadata"))?;
            let body = crate::cad_jobs::validate_generated_analysis_request(
                request.prepared.as_ref(),
                identity.revision,
                metadata,
            )
            .map_err(failed)?;
            let options = Object::new();
            if let Some(target) = metadata.target_deflection_mm {
                js_set(&options, "targetDeflectionMm", &target.into())?;
            }
            let analysis = invoke(
                "analyze_generated_body",
                &[json_to_js(body)?, options.into()],
            )?;
            *staged = Some(
                stage_analysis(
                    queue,
                    module,
                    request,
                    &analysis,
                    Source::GeneratedBody {
                        body_id: metadata.body_id.clone(),
                        revision: identity.revision,
                        geometry_identity: metadata.geometry_identity.clone(),
                    },
                )
                .map_err(failed)?,
            );
            if string_field(&analysis, "bodyId").ok().as_deref() != Some(metadata.body_id.as_str())
                || get(&analysis, "revision").ok().and_then(|v| v.as_f64())
                    != Some(identity.revision as f64)
            {
                return Err(failed(
                    "generated provider returned another body or revision",
                ));
            }
            js_set(
                &analysis,
                "geometryIdentity",
                &JsValue::from_str(&metadata.geometry_identity),
            )?;
            // Single validation lives on the main thread (`validate_completed_reply`):
            // the worker only checks body/revision identity above before staging.
            let result = revision_object(identity.revision)?;
            js_set(&result, "generatedAnalysis", &analysis)?;
            result.into()
        }
        CadOperation::Preview | CadOperation::PrintKeycaps => {
            let bodies = Array::new();
            let preview_body_ids = Array::new();
            let revision = if let Some(keycaps) = request.keycaps.as_ref() {
                // Yield between batches so the worker can receive cancellation before more CAD.
                let printable = request.operation == CadOperation::PrintKeycaps;
                let batch_size = if printable {
                    1
                } else {
                    KEYCAPS_PREVIEW_BATCH_SIZE
                };
                for specs in keycaps.specs.chunks(batch_size) {
                    check_cancelled()?;
                    let input = json_to_js(&serde_json::json!({
                        "revision": keycaps.revision,
                        "specs": specs,
                        "printable": printable,
                    }))?;
                    let batch = invoke("build_keycaps", &[input])?;
                    if get(&batch, "revision")?.as_f64() != Some(identity.revision as f64) {
                        return Err(failed("Keycap preview provider returned another revision"));
                    }
                    for body in Array::from(&get(&batch, "bodies")?).iter() {
                        bodies.push(&body);
                    }
                    yield_to_worker().await;
                    queue.borrow().notify_progress(&request.request_id);
                }
                check_cancelled()?;
                identity.revision
            } else {
                let prepared = prepare()?;
                if prepared.bodies.is_empty() {
                    return Err(failed("Case assembly requires at least one body"));
                }
                if prepared.revision != identity.revision
                    || prepared
                        .bodies
                        .iter()
                        .any(|body| body.revision != identity.revision)
                {
                    return Err(failed("prepared case does not match captured revision"));
                }
                validate_body_digests(
                    request.operation,
                    false,
                    prepared.bodies.len(),
                    &request.body_digests,
                )
                .map_err(failed)?;
                let mut body_timings = Vec::with_capacity(prepared.bodies.len());
                let mut last_yield_ms = crate::perf::now();
                for (body, digest) in prepared.bodies.iter().zip(&request.body_digests) {
                    check_cancelled()?;
                    let key = prepared_body_cache_key(identity, digest);
                    let progress = Closure::<dyn FnMut(JsValue, JsValue)>::new(|_, _| {});
                    // JSON-string entrypoint: the CAD side deserializes with
                    // `serde_json` directly, skipping the `JSON.parse` +
                    // `serde_wasm_bindgen` round trip.
                    let json =
                        serde_json::to_string(body).map_err(|error| failed(error.to_string()))?;
                    let output = invoke(
                        "preview_body_json",
                        &[
                            JsValue::from_str(&json),
                            JsValue::from_str(&key),
                            progress.as_ref().clone(),
                            JsValue::from_bool(request.operation == CadOperation::Preview),
                        ],
                    )?;
                    if let Some(timing) = decode_timing_field::<CadBodyTiming>(&output) {
                        body_timings.push(timing);
                    }
                    let exact = get(&output, "exact")
                        .ok()
                        .and_then(|value| value.as_bool())
                        .unwrap_or(true);
                    if !exact {
                        preview_body_ids.push(&JsValue::from_str(&body.body.id));
                    }
                    let object = Object::new();
                    js_set(&object, "id", &JsValue::from_str(&body.body.id))?;
                    js_set(&object, "name", &JsValue::from_str(&body.body.name))?;
                    for field in ["positions", "normals"] {
                        js_set(&object, field, &get(&output, field)?)?;
                    }
                    // Forward precomputed edges when the provider emitted
                    // them; keycap batches omit them.
                    for field in ["edgeStarts", "edgeEnds"] {
                        let value = get(&output, field)?;
                        if !value.is_undefined() && !value.is_null() {
                            js_set(&object, field, &value)?;
                        }
                    }
                    bodies.push(&object);
                    yield_to_worker_if_due(&mut last_yield_ms).await;
                    queue.borrow().notify_progress(&request.request_id);
                }
                if !body_timings.is_empty() {
                    *timings = Some(CadTimingReport {
                        bodies: body_timings,
                        ..CadTimingReport::default()
                    });
                }
                check_cancelled()?;
                prepared.revision
            };
            let result = revision_object(revision)?;
            js_set(&result, "bodies", &bodies)?;
            if preview_body_ids.length() != 0 {
                js_set(&result, "previewBodyIds", &preview_body_ids)?;
            }
            result.into()
        }
        CadOperation::ExportStl => {
            let prepared = prepare()?;
            let [body] = prepared.bodies.as_slice() else {
                return Err(failed("STL export requires one prepared case body"));
            };
            if prepared.revision != identity.revision || body.revision != identity.revision {
                return Err(failed("prepared STL body does not match captured revision"));
            }
            let output = invoke(
                "export_stl_body",
                &[
                    json_to_js(body)?,
                    json_to_js(&request.stl_options.unwrap_or_default())?,
                ],
            )?;
            if let Some(timing) = decode_timing_field::<CadBodyTiming>(&output) {
                *timings = Some(CadTimingReport {
                    export_ms: timing.export_ms,
                    bodies: vec![timing],
                    ..CadTimingReport::default()
                });
            }
            output
        }
        CadOperation::Exact | CadOperation::ExportStep => {
            let prepared = prepare()?;
            let step_only = request.operation == CadOperation::ExportStep;
            let mut keys: Vec<String> = Vec::new();
            let mut body_timings: Vec<CadBodyTiming> = Vec::new();
            if !step_only {
                validate_body_digests(
                    request.operation,
                    false,
                    prepared.bodies.len(),
                    &request.body_digests,
                )
                .map_err(failed)?;
                // Warm each body through the same per-body cache keys `Preview` uses,
                // yielding between bodies (time-boxed) so queued cancels land before more CAD runs.
                // `export_cached_assembly` then hits the warm cache and validates STEP.
                let mut last_yield_ms = crate::perf::now();
                for (body, digest) in prepared.bodies.iter().zip(&request.body_digests) {
                    check_cancelled()?;
                    let key = prepared_body_cache_key(identity, digest);
                    let key_js = JsValue::from_str(&key);
                    keys.push(key);
                    // Pass the body as a JSON string: the CAD side deserializes
                    // with `serde_json` directly (no `JSON.parse` +
                    // `serde_wasm_bindgen` round trip) and `warm_exact_body_json`
                    // publishes no mesh, so no discarded `Float32Array` transfer
                    // is built for this warm-up call.
                    let json =
                        serde_json::to_string(body).map_err(|error| failed(error.to_string()))?;
                    let warmed =
                        invoke("warm_exact_body_json", &[JsValue::from_str(&json), key_js])?;
                    if let Some(timing) = decode_timing_field::<CadBodyTiming>(&warmed) {
                        body_timings.push(timing);
                    }
                    yield_to_worker_if_due(&mut last_yield_ms).await;
                    queue.borrow().notify_progress(&request.request_id);
                }
                check_cancelled()?;
            } else {
                // ADR-0016: STEP-only export runs in the isolated export worker and
                // uses its export-local manufacturing cache (never displacing preview entries).
                for body in &prepared.bodies {
                    keys.push(body.body.id.clone());
                }
            }
            // JSON-string entrypoint with `step_only` as a direct parameter:
            // neither side pays a `serde_json::Value` DOM round trip.
            let input_json =
                serde_json::to_string(prepared).map_err(|error| failed(error.to_string()))?;
            let keys_json =
                serde_json::to_string(&keys).map_err(|error| failed(error.to_string()))?;
            let output = invoke(
                "export_cached_assembly_json",
                &[
                    JsValue::from_str(&input_json),
                    JsValue::from_str(&keys_json),
                    JsValue::from_bool(step_only),
                ],
            )?;
            let mut export_ms = 0.0;
            if let Some(asm_timing) = decode_timing_field::<JsAssemblyTiming>(&output) {
                export_ms = asm_timing.export_ms;
                if body_timings.is_empty() {
                    body_timings = asm_timing.bodies;
                }
            }
            if !body_timings.is_empty() || export_ms > 0.0 {
                *timings = Some(CadTimingReport {
                    bodies: body_timings,
                    export_ms,
                    ..CadTimingReport::default()
                });
            }
            output
        }
        CadOperation::ReadStep => {
            let op_start = crate::perf::now();
            if bytes.is_empty() || bytes.len() > MAX_STEP_BYTES {
                return Err(failed("STEP import failed: invalid file size"));
            }
            let expected = request.source_sha256.as_deref().unwrap_or_default();
            if !crate::cad_jobs::is_sha256_hex(expected) || sha256_hex(bytes) != expected {
                return Err(failed("STEP source failed SHA-256 verification"));
            }
            let step_options = request
                .step_import_options
                .unwrap_or_default()
                .validate()
                .map_err(failed)?;
            let options = Object::new();
            js_set(&options, "sourceSha256", &expected.into())?;
            if let Some(budget) = step_options.preview_repair_budget_mm {
                js_set(&options, "previewRepairBudgetMm", &budget.into())?;
            }
            if let Some(target) = step_options.target_deflection_mm {
                js_set(&options, "targetDeflectionMm", &target.into())?;
            }
            let loader = queue.borrow().load_baked_step.clone();
            let baked = if request.packaged_step && step_options == CadStepImportOptions::default()
            {
                match loader {
                    Some(loader) => load_baked_step(&loader, expected).await,
                    None => None,
                }
            } else {
                None
            };
            check_cancelled()?;
            let baked = baked
                .and_then(|data| invoke("read_baked_step_model", &[data, expected.into()]).ok());
            let result = match baked {
                Some(result) => result,
                None => invoke(
                    "read_step_model",
                    &[Uint8Array::from(bytes).into(), options.into()],
                )?,
            };
            let vendor = get(&result, "vendorStep")?;
            *staged = Some(
                stage_analysis(
                    queue,
                    module,
                    request,
                    &vendor,
                    Source::VendorStep {
                        source_sha256: expected.into(),
                        import_options: step_options.into(),
                    },
                )
                .map_err(failed)?,
            );
            exact_fields(&result, &["mesh", "bounds", "vendorStep"]).map_err(failed)?;
            if op_start >= 0.0 {
                let elapsed = (crate::perf::now() - op_start).max(0.0);
                *timings = Some(CadTimingReport {
                    operation_ms: elapsed,
                    ..CadTimingReport::default()
                });
            }
            // Single validation lives on the main thread (`validate_completed_reply`);
            // the worker only checks the reply shape here before forwarding.
            result
        }
        CadOperation::CollisionQuery => {
            let op_start = crate::perf::now();
            let query = request
                .collision_query
                .as_ref()
                .ok_or_else(|| failed("collision query omitted metadata"))?;
            validate_collision_query(query).map_err(failed)?;
            let meshes = request
                .collision_meshes
                .as_ref()
                .ok_or_else(|| failed("collision query omitted mesh buffers"))?;
            let left = queue
                .borrow_mut()
                .lookup(
                    &query.left,
                    identity,
                    &meshes.left_positions_mm_f64,
                    &meshes.left_triangle_face_occurrence_indices,
                )
                .map_err(failed)?;
            let right = queue
                .borrow_mut()
                .lookup(
                    &query.right,
                    identity,
                    &meshes.right_positions_mm_f64,
                    &meshes.right_triangle_face_occurrence_indices,
                )
                .map_err(failed)?;
            let generation = queue.borrow().generation.clone();
            let expected =
                qualification::expected_binding(query, identity, &generation).map_err(failed)?;
            let buffers = collision_mesh_buffers(meshes);
            let result = if let (Some(left), Some(right)) = (left, right) {
                let object = Object::new();
                for (field, array, _) in buffers {
                    js_set(&object, field, &array)?;
                }
                let context = json_to_js(&serde_json::json!({
                    "snapshot": qualification::Snapshot::from(identity),
                    "workerGeneration": generation,
                }))?;
                let result = invoke(
                    "query_qualified_collision_mesh_pair",
                    &[
                        object.into(),
                        json_to_js(query)?,
                        context,
                        left.handle.0.clone(),
                        right.handle.0.clone(),
                    ],
                )?;
                let report =
                    strict_metadata(get(&result, "queryQualification")?).map_err(failed)?;
                qualification::validate_query_qualification_for_checked_meshes(
                    report,
                    &expected,
                    &query.qualification_limits,
                    meshes,
                    Some([&left.source, &right.source]),
                )
                .map_err(failed)?;
                pinned.extend([left, right]);
                result
            } else {
                let [left_pos, left_tags, right_pos, right_tags] =
                    buffers.map(|(_, array, _)| array);
                let raw = invoke(
                    "query_collision_mesh_pair",
                    &[
                        left_pos,
                        left_tags,
                        right_pos,
                        right_tags,
                        raw_query_metadata(query).map_err(failed)?,
                    ],
                )?;
                let result = Object::new();
                js_set(&result, "observation", &raw)?;
                let report = qualification::unavailable(expected, query.qualification_limits);
                js_set(&result, "queryQualification", &json_to_js(&report)?)?;
                result.into()
            };
            exact_fields(&result, &["observation", "queryQualification"]).map_err(failed)?;
            if op_start >= 0.0 {
                let elapsed = (crate::perf::now() - op_start).max(0.0);
                *timings = Some(CadTimingReport {
                    operation_ms: elapsed,
                    ..CadTimingReport::default()
                });
            }
            result
        }
    })
}

fn prepared_body_cache_key(identity: &CadSnapshotIdentity, digest: &str) -> String {
    format!(
        "m1/{}/{}/{}/{}/{digest}",
        identity.session_epoch,
        identity.document_id,
        identity.board_id,
        identity.instance_id.as_deref().unwrap_or("board"),
    )
}

fn js_set(target: &JsValue, field: &str, value: &JsValue) -> Result<(), OperationError> {
    Reflect::set(target, &field.into(), value)
        .map(|_| ())
        .map_err(|error| failed(js_message(error)))
}

fn json_to_js(value: &impl Serialize) -> Result<JsValue, OperationError> {
    let text = serde_json::to_string(value).map_err(|error| failed(error.to_string()))?;
    js_sys::JSON::parse(&text).map_err(|error| failed(js_message(error)))
}

fn revision_object(revision: u64) -> Result<Object, OperationError> {
    let object = Object::new();
    js_set(&object, "revision", &JsValue::from_f64(revision as f64))?;
    Ok(object)
}

const BODY_YIELD_BUDGET_MS: f64 = 8.0;

/// Yields to the worker event loop using `MessageChannel` (avoiding `setTimeout(0)`
/// timer clamping), falling back to `setTimeout(0)` only if `MessageChannel` is unavailable.
pub async fn yield_to_worker() {
    thread_local! {
        static YIELD_FN: Function = Function::new_no_args(
            "return new Promise(resolve => { \
                if (typeof MessageChannel === 'function') { \
                    const ch = new MessageChannel(); \
                    ch.port1.onmessage = () => resolve(); \
                    ch.port2.postMessage(null); \
                } else { \
                    setTimeout(resolve, 0); \
                } \
            })",
        );
    }
    let promise = YIELD_FN.with(|f| {
        f.call0(&JsValue::NULL)
            .ok()
            .and_then(|value| value.dyn_into::<Promise>().ok())
    });
    if let Some(promise) = promise {
        let _ = JsFuture::from(promise).await;
    }
}

/// Time-boxed per-body yield: yields via [`yield_to_worker`] only once at least
/// `BODY_YIELD_BUDGET_MS` (8 ms) has elapsed since `last_yield_ms`.
///
/// Cancel latency bound is **8 ms + one synchronous body**, because cancel messages
/// from the main thread only land when the worker yields to its event loop.
async fn yield_to_worker_if_due(last_yield_ms: &mut f64) {
    let now = crate::perf::now();
    if now < 0.0 || (now - *last_yield_ms) >= BODY_YIELD_BUDGET_MS {
        yield_to_worker().await;
        *last_yield_ms = crate::perf::now();
    }
}

async fn load_baked_step(loader: &Function, sha256: &str) -> Option<JsValue> {
    let pending = loader.call1(&JsValue::NULL, &sha256.into()).ok()?;
    let bytes = JsFuture::from(pending.dyn_into::<Promise>().ok()?)
        .await
        .ok()?;
    bytes.dyn_into::<Uint8Array>().ok().map(Into::into)
}
