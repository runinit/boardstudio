use super::protocol::{collision_mesh_buffers, decode_result};
use super::types::{
    CadWorkerError, KeycapsInput, MAX_KEYCAPS_PER_REQUEST, MAX_STEP_BYTES, READY_TIMEOUT_MS,
    REQUEST_TIMEOUT_MS, WireReply, WireRequest, js_error, js_message_or,
};
use crate::cad_jobs::{
    CadCollisionMeshPair, CadOperation, CadReply, CadReplyError, CadReplyOutcome, CadRequest,
    CadResult, CadSnapshotIdentity, MAX_CAD_REVISION, is_sha256_hex, valid_body_meshes,
    validate_body_digests, validate_collision_mesh_pair, validate_collision_query,
    validate_completed_reply, validate_generated_analysis_request,
};
use boardstudio_model::model::{KeycapSpec, PreparedCaseAssemblyIR};
use futures_channel::oneshot;
use js_sys::{Array, Object, Reflect, Uint8Array};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{ErrorEvent, Event, MessageEvent, Worker, WorkerOptions, WorkerType};

struct Pending {
    sender: oneshot::Sender<Result<CadReply, CadWorkerError>>,
    deadline: Option<WorkerDeadline>,
}

struct ClientState {
    worker: Worker,
    ready: bool,
    closed: bool,
    created_at_ms: f64,
    ready_timing: Option<(f64, f64)>,
    ready_waiters: Vec<oneshot::Sender<Result<(), CadWorkerError>>>,
    pending: BTreeMap<String, Pending>,
}

/// Page-side client. Each request is correlated and every worker failure settles all callers.
pub struct CadWorker {
    worker: Worker,
    state: Rc<RefCell<ClientState>>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _error: Closure<dyn FnMut(Event)>,
    _message_error: Closure<dyn FnMut(Event)>,
}

impl CadWorker {
    pub fn new(url: &str) -> Result<Self, CadWorkerError> {
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options(url, &options).map_err(js_error)?;
        Ok(Self::from_worker(worker))
    }

    pub(super) fn from_worker(worker: Worker) -> Self {
        let state = Rc::new(RefCell::new(ClientState {
            worker: worker.clone(),
            ready: false,
            closed: false,
            created_at_ms: crate::perf::now(),
            ready_timing: None,
            ready_waiters: vec![],
            pending: BTreeMap::new(),
        }));
        let receiving = state.clone();
        let message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            receive(&receiving, event.data())
        });
        let failed = state.clone();
        let error = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
            let reason = event
                .dyn_ref::<ErrorEvent>()
                .map(|event| js_message_or(event.error(), &event.message()))
                .filter(|message| !message.is_empty())
                .unwrap_or_else(|| "CAD worker failed".into());
            fail_all(&failed, CadWorkerError(reason));
        });
        let failed = state.clone();
        let message_error = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
            fail_all(
                &failed,
                CadWorkerError("CAD worker message could not be decoded".into()),
            );
        });
        worker.set_onmessage(Some(message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(error.as_ref().unchecked_ref()));
        worker.set_onmessageerror(Some(message_error.as_ref().unchecked_ref()));
        Self {
            worker,
            state,
            _message: message,
            _error: error,
            _message_error: message_error,
        }
    }

    /// Whether this worker has failed or been closed and cannot serve requests.
    pub fn is_closed(&self) -> bool {
        self.state.borrow().closed
    }

    /// Whether this worker has completed its `ready` handshake and is not closed.
    pub fn is_ready(&self) -> bool {
        let state = self.state.borrow();
        state.ready && !state.closed
    }

    /// Returns `(created_at_ms, ready_duration_ms)` once after the worker's first `ready` frame.
    pub fn take_ready_timing(&self) -> Option<(f64, f64)> {
        self.state.borrow_mut().ready_timing.take()
    }

    pub async fn ready(&self) -> Result<(), CadWorkerError> {
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = self.state.borrow_mut();
            if state.closed {
                return Err(CadWorkerError("CAD worker is closed".into()));
            }
            if state.ready {
                return Ok(());
            }
            state.ready_waiters.push(sender);
        }
        let _deadline = arm_deadline(
            &self.state,
            READY_TIMEOUT_MS,
            "CAD worker initialization timed out",
        )?;
        receiver
            .await
            .map_err(|_| CadWorkerError("CAD worker readiness was abandoned".into()))?
    }

    pub async fn request(
        &self,
        request: impl std::borrow::Borrow<CadRequest>,
    ) -> Result<CadReply, CadWorkerError> {
        self.request_with_step_origin(std::borrow::Borrow::borrow(&request), false)
            .await
    }

    pub async fn request_packaged_step(
        &self,
        request: CadRequest,
    ) -> Result<CadReply, CadWorkerError> {
        self.request_with_step_origin(&request, true).await
    }

    async fn request_with_step_origin(
        &self,
        request: &CadRequest,
        packaged_step: bool,
    ) -> Result<CadReply, CadWorkerError> {
        validate_request(request)?;
        self.ready().await?;
        let wire = WireRequest {
            request_id: request.request_id.clone(),
            job_id: request.job_id.clone(),
            identity: request.identity.clone(),
            operation: request.operation,
            prepared: request.prepared.as_ref(),
            body_digests: request.body_digests.clone(),
            source_sha256: request.source_sha256.clone(),
            step_import_options: request.step_import_options,
            stl_options: request.stl_options,
            collision_query: request.collision_query.clone(),
            generated_analysis_request: request.generated_analysis_request.clone(),
            keycaps: None,
            collision_meshes: None,
            input_bytes: Vec::new(),
            packaged_step,
        };
        let frame =
            serde_json::to_string(&wire).map_err(|error| CadWorkerError(error.to_string()))?;
        let reply = self
            .request_frame_with_payloads(
                &wire.request_id,
                &frame,
                &request.input_bytes,
                request.collision_meshes.as_ref(),
            )
            .await;
        if reply.is_err() {
            let _ = self.cancel(&wire.job_id);
        }
        reply
    }

    /// Build preview meshes from Core-resolved KeycapSpecs in this worker.
    /// This remains a feature-specific wire adapter; public case CAD requests stay unchanged.
    pub async fn request_keycaps_preview(
        &self,
        request_id: String,
        job_id: String,
        identity: CadSnapshotIdentity,
        specs: Vec<KeycapSpec>,
    ) -> Result<CadResult, CadWorkerError> {
        self.request_keycaps(request_id, job_id, identity, specs, CadOperation::Preview)
            .await
    }

    async fn request_keycaps(
        &self,
        request_id: String,
        job_id: String,
        identity: CadSnapshotIdentity,
        specs: Vec<KeycapSpec>,
        operation: CadOperation,
    ) -> Result<CadResult, CadWorkerError> {
        let printable = operation == CadOperation::PrintKeycaps;
        let kind = if printable { "print" } else { "preview" };
        if request_id.is_empty()
            || job_id.is_empty()
            || identity.revision > MAX_CAD_REVISION
            || specs.is_empty()
            || specs.len() > MAX_KEYCAPS_PER_REQUEST
            || (printable
                && (specs.iter().any(|spec| spec.id.trim().is_empty())
                    || specs
                        .iter()
                        .map(|spec| &spec.id)
                        .collect::<BTreeSet<_>>()
                        .len()
                        != specs.len()))
        {
            return Err(CadWorkerError(format!(
                "Keycap {kind} input does not match its accepted snapshot"
            )));
        }
        self.ready().await?;
        let expected = specs
            .iter()
            .flat_map(|spec| {
                let mut ids = vec![format!("keycap:{}", spec.id)];
                if !printable && !spec.legend.trim().is_empty() {
                    ids.push(format!("keycap-legend:{}", spec.id));
                }
                ids
            })
            .collect::<Vec<_>>();
        let revision = identity.revision;
        let frame = serde_json::to_string(&WireRequest::<PreparedCaseAssemblyIR> {
            request_id: request_id.clone(),
            job_id: job_id.clone(),
            identity: identity.clone(),
            operation,
            prepared: None,
            body_digests: Vec::new(),
            source_sha256: None,
            step_import_options: None,
            stl_options: None,
            collision_query: None,
            generated_analysis_request: None,
            keycaps: Some(KeycapsInput { revision, specs }),
            collision_meshes: None,
            input_bytes: Vec::new(),
            packaged_step: false,
        })
        .map_err(|error| CadWorkerError(error.to_string()))?;
        let reply = self
            .request_frame_with_payloads(&request_id, &frame, &[], None)
            .await?;
        let malformed = || format!("Keycap CAD {kind} meshes are missing, malformed, or stale");
        let result = validate_completed_reply(reply, &request_id, &job_id, &identity, operation)
            .map_err(|error| {
                CadWorkerError(match error {
                    CadReplyError::WrongEnvelope => {
                        format!("CAD {kind} result belongs to another keycap request")
                    }
                    CadReplyError::WrongRevision => malformed(),
                    CadReplyError::Cancelled => format!("Keycap CAD {kind} was cancelled"),
                    CadReplyError::Failed(reason) => {
                        reason.unwrap_or_else(|| format!("Keycap CAD {kind} failed"))
                    }
                    CadReplyError::MissingResult => "CAD worker returned no keycap meshes".into(),
                })
            })?;
        if (printable && !result.step.is_empty())
            || !valid_body_meshes(
                &result.bodies,
                expected.iter().map(String::as_str),
                if printable { 9 } else { 3 },
            )
            || result.bodies.iter().any(|body| body.name.is_empty())
        {
            return Err(CadWorkerError(malformed()));
        }
        Ok(result)
    }

    pub async fn request_keycaps_print(
        &self,
        request_id: String,
        job_id: String,
        identity: CadSnapshotIdentity,
        specs: Vec<KeycapSpec>,
    ) -> Result<CadResult, CadWorkerError> {
        self.request_keycaps(
            request_id,
            job_id,
            identity,
            specs,
            CadOperation::PrintKeycaps,
        )
        .await
    }

    async fn request_frame_with_payloads(
        &self,
        request_id: &str,
        frame: &str,
        input_bytes: &[u8],
        collision_meshes: Option<&CadCollisionMeshPair>,
    ) -> Result<CadReply, CadWorkerError> {
        if self.state.borrow().closed {
            return Err(CadWorkerError("CAD worker is closed".into()));
        }
        let object = Object::new();
        Reflect::set(&object, &"kind".into(), &"request".into()).map_err(js_error)?;
        Reflect::set(&object, &"frame".into(), &JsValue::from_str(frame)).map_err(js_error)?;
        let transfers = Array::new();
        if !input_bytes.is_empty() {
            let bytes = Uint8Array::from(input_bytes);
            let buffer = bytes.buffer();
            Reflect::set(&object, &"inputBytes".into(), &buffer).map_err(js_error)?;
            transfers.push(&buffer);
        }
        if let Some(meshes) = collision_meshes {
            for (field, _, buffer) in collision_mesh_buffers(meshes) {
                Reflect::set(&object, &field.into(), &buffer).map_err(js_error)?;
                transfers.push(&buffer);
            }
        }
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = self.state.borrow_mut();
            if state.closed {
                return Err(CadWorkerError("CAD worker is closed".into()));
            }
            if state.pending.contains_key(request_id) {
                return Err(CadWorkerError("duplicate in-flight CAD request id".into()));
            }
            state.pending.insert(
                request_id.to_owned(),
                Pending {
                    sender,
                    deadline: None,
                },
            );
        }
        let posted = if transfers.length() == 0 {
            self.worker.post_message(&object)
        } else {
            self.worker.post_message_with_transfer(&object, &transfers)
        };
        if let Err(error) = posted {
            let error = js_error(error);
            fail_all(&self.state, error.clone());
            return Err(error);
        }
        receiver
            .await
            .map_err(|_| CadWorkerError("CAD worker reply caller was abandoned".into()))?
    }

    pub fn cancel(&self, job_id: &str) -> Result<(), CadWorkerError> {
        if self.state.borrow().closed {
            return Ok(());
        }
        let object = Object::new();
        Reflect::set(&object, &"kind".into(), &"cancel".into()).map_err(js_error)?;
        Reflect::set(&object, &"jobId".into(), &JsValue::from_str(job_id)).map_err(js_error)?;
        self.worker.post_message(&object).map_err(|error| {
            let error = js_error(error);
            fail_all(&self.state, error.clone());
            error
        })
    }

    pub fn close(&self) {
        fail_all(
            &self.state,
            CadWorkerError("CAD worker closed; pending jobs were cancelled".into()),
        );
    }
}

impl Drop for CadWorker {
    fn drop(&mut self) {
        fail_all(
            &self.state,
            CadWorkerError("CAD worker client dropped".into()),
        );
        self.worker.set_onmessage(None);
        self.worker.set_onerror(None);
        self.worker.set_onmessageerror(None);
    }
}

struct WorkerDeadline {
    window: web_sys::Window,
    handle: i32,
    _callback: Closure<dyn FnMut()>,
}

impl Drop for WorkerDeadline {
    fn drop(&mut self) {
        self.window.clear_timeout_with_handle(self.handle);
    }
}

fn validate_request(request: &CadRequest) -> Result<(), CadWorkerError> {
    if request.stl_options.is_some() && request.operation != CadOperation::ExportStl {
        return Err(CadWorkerError("unexpected STL export options".into()));
    }
    if request.operation == CadOperation::AnalyzeGeneratedBody {
        if !request.input_bytes.is_empty()
            || request.source_sha256.is_some()
            || request.step_import_options.is_some()
            || request.collision_query.is_some()
            || request.collision_meshes.is_some()
        {
            return Err(CadWorkerError(
                "generated analysis cannot include STEP or collision payloads".into(),
            ));
        }
        let metadata = request
            .generated_analysis_request
            .as_ref()
            .ok_or_else(|| CadWorkerError("generated analysis omitted request metadata".into()))?;
        validate_generated_analysis_request(
            request.prepared.as_ref(),
            request.identity.revision,
            metadata,
        )
        .map_err(CadWorkerError)?;
    } else if request.generated_analysis_request.is_some() {
        return Err(CadWorkerError(
            "unexpected generated analysis metadata".into(),
        ));
    }
    if request.request_id.is_empty() || request.job_id.is_empty() {
        return Err(CadWorkerError(
            "CAD request and job identities must not be empty".into(),
        ));
    }
    if request.identity.revision > MAX_CAD_REVISION {
        return Err(CadWorkerError(
            "CAD revision is outside the exact JavaScript integer range".into(),
        ));
    }
    match request.operation {
        CadOperation::PrintKeycaps => Err(CadWorkerError(
            "Printable keycaps require the keycap request adapter".into(),
        )),
        CadOperation::ReadStep
            if request.prepared.is_some()
                || request.collision_query.is_some()
                || request.collision_meshes.is_some()
                || request.input_bytes.is_empty()
                || request.input_bytes.len() > MAX_STEP_BYTES =>
        {
            Err(CadWorkerError(
                "STEP import requires a non-empty file no larger than 32 MiB".into(),
            ))
        }
        CadOperation::ReadStep if !request.source_sha256.as_deref().is_some_and(is_sha256_hex) => {
            Err(CadWorkerError(
                "STEP import requires a canonical source SHA-256".into(),
            ))
        }
        CadOperation::ReadStep => request
            .step_import_options
            .unwrap_or_default()
            .validate()
            .map(|_| ())
            .map_err(CadWorkerError),
        CadOperation::CollisionQuery => {
            if request.prepared.is_some()
                || !request.input_bytes.is_empty()
                || request.source_sha256.is_some()
                || request.step_import_options.is_some()
            {
                return Err(CadWorkerError(
                    "collision query cannot include case or STEP byte payloads".into(),
                ));
            }
            let query = request
                .collision_query
                .as_ref()
                .ok_or_else(|| CadWorkerError("collision query omitted metadata".into()))?;
            validate_collision_query(query).map_err(CadWorkerError)?;
            let meshes = request
                .collision_meshes
                .as_ref()
                .ok_or_else(|| CadWorkerError("collision query omitted mesh buffers".into()))?;
            validate_collision_mesh_pair(meshes).map_err(CadWorkerError)
        }
        _ if request.prepared.as_ref().is_none_or(|prepared| {
            prepared.revision != request.identity.revision
                || prepared
                    .bodies
                    .iter()
                    .any(|body| body.revision != request.identity.revision)
        }) =>
        {
            Err(CadWorkerError(
                "prepared CAD input does not match captured revision".into(),
            ))
        }
        _ if !request.input_bytes.is_empty() => Err(CadWorkerError(
            "unexpected byte payload for case CAD request".into(),
        )),
        _ => Ok(()),
    }?;
    validate_body_digests(
        request.operation,
        false,
        request
            .prepared
            .as_ref()
            .map_or(0, |prepared| prepared.bodies.len()),
        &request.body_digests,
    )
    .map_err(CadWorkerError)
}

fn receive(state: &Rc<RefCell<ClientState>>, data: JsValue) {
    let kind = Reflect::get(&data, &"kind".into())
        .ok()
        .and_then(|value| value.as_string());
    match kind.as_deref() {
        Some("ready") => {
            let mut state = state.borrow_mut();
            if state.closed {
                return;
            }
            if !state.ready {
                let now = crate::perf::now();
                if state.created_at_ms >= 0.0 && now >= state.created_at_ms {
                    state.ready_timing = Some((state.created_at_ms, now - state.created_at_ms));
                }
            }
            state.ready = true;
            for waiter in state.ready_waiters.drain(..) {
                let _ = waiter.send(Ok(()));
            }
        }
        Some(kind @ ("started" | "progress")) => {
            let Some(request_id) = Reflect::get(&data, &"frame".into())
                .ok()
                .and_then(|value| value.as_string())
            else {
                return;
            };
            if !state
                .borrow()
                .pending
                .get(&request_id)
                .is_some_and(|pending| kind == "started" || pending.deadline.is_some())
            {
                return;
            }
            if let Ok(deadline) =
                arm_deadline(state, REQUEST_TIMEOUT_MS, "CAD worker request timed out")
                && let Some(pending) = state.borrow_mut().pending.get_mut(&request_id)
            {
                pending.deadline = Some(deadline);
            }
        }
        Some("init-failed" | "fatal") => {
            let reason = Reflect::get(&data, &"frame".into())
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_else(|| "CAD worker initialization failed".into());
            fail_all(state, CadWorkerError(reason));
        }
        Some("reply") => {
            let Some(encoded) = Reflect::get(&data, &"frame".into())
                .ok()
                .and_then(|value| value.as_string())
            else {
                fail_all(state, CadWorkerError("CAD reply omitted metadata".into()));
                return;
            };
            let wire = match serde_json::from_str::<WireReply>(&encoded) {
                Ok(wire) => wire,
                Err(error) => {
                    fail_all(
                        state,
                        CadWorkerError(format!("invalid CAD reply metadata: {error}")),
                    );
                    return;
                }
            };
            let sender = state
                .borrow_mut()
                .pending
                .remove(&wire.header.request_id)
                .map(|pending| pending.sender);
            if let Some(sender) = sender {
                let result = if wire.outcome == CadReplyOutcome::Completed {
                    decode_result(
                        Reflect::get(&data, &"result".into()).unwrap_or(JsValue::UNDEFINED),
                    )
                    .map(Some)
                    .map_err(|error| CadWorkerError(format!("invalid CAD result: {error}")))
                } else {
                    Ok(None)
                };
                let reply = result.map(|result| CadReply {
                    request_id: wire.header.request_id,
                    job_id: wire.header.job_id,
                    identity: wire.header.identity,
                    operation: wire.header.operation,
                    outcome: wire.outcome,
                    result,
                    error: wire.error,
                    timings: wire.timings,
                });
                if let Err(error) = &reply {
                    fail_all(state, error.clone());
                }
                let _ = sender.send(reply);
            }
        }
        _ => fail_all(
            state,
            CadWorkerError("CAD worker sent an unknown frame kind".into()),
        ),
    }
}

fn arm_deadline(
    state: &Rc<RefCell<ClientState>>,
    ms: i32,
    reason: &'static str,
) -> Result<WorkerDeadline, CadWorkerError> {
    let weak = Rc::downgrade(state);
    let callback = Closure::<dyn FnMut()>::new(move || {
        if let Some(state) = weak.upgrade() {
            fail_all(&state, CadWorkerError(reason.into()));
        }
    });
    let result: Result<_, CadWorkerError> = (|| {
        let window = web_sys::window()
            .ok_or_else(|| CadWorkerError("CAD worker client requires a browser window".into()))?;
        let handle = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                ms,
            )
            .map_err(js_error)?;
        Ok(WorkerDeadline {
            window,
            handle,
            _callback: callback,
        })
    })();
    if let Err(error) = &result {
        fail_all(state, error.clone());
    }
    result
}

fn fail_all(state: &Rc<RefCell<ClientState>>, error: CadWorkerError) {
    let mut state = state.borrow_mut();
    if state.closed {
        return;
    }
    state.closed = true;
    state.worker.terminate();
    for waiter in state.ready_waiters.drain(..) {
        let _ = waiter.send(Err(error.clone()));
    }
    for (_, pending) in std::mem::take(&mut state.pending) {
        let _ = pending.sender.send(Err(error.clone()));
    }
}
