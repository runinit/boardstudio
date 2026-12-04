use super::dispatch::run_request;
use super::queue::WorkerQueue;
use super::transfers::{decode_query_buffers, result_transfers};
use super::types::{
    CadEnvelope, MAX_KEYCAPS_PER_REQUEST, WireReply, WireRequest, js_message,
    keycap_operation_error, same_scope, worker_message,
};
use crate::cad_jobs::{CadOperation, CadReplyOutcome, MAX_CAD_REVISION};
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{DedicatedWorkerGlobalScope, MessageEvent};

#[wasm_bindgen]
pub fn start_cad_worker(
    cad_module_url: String,
    load_baked_step: Option<Function>,
) -> Result<(), JsValue> {
    let scope: DedicatedWorkerGlobalScope = js_sys::global().dyn_into()?;
    let target = scope.clone();
    spawn_local(async move {
        let module = match initialize_cad_module(&cad_module_url).await {
            Ok(module) => Rc::new(module),
            Err(error) => {
                let _ = target.post_message(&worker_message("init-failed", &error));
                return;
            }
        };
        let queue = Rc::new(RefCell::new(WorkerQueue {
            worker_scope: Some(target.clone()),
            load_baked_step,
            ..Default::default()
        }));
        let receiving = queue.clone();
        let worker_scope = target.clone();
        let worker_module = module.clone();
        let callback = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            if let Err(error) =
                receive_worker_message(&receiving, &worker_scope, &worker_module, event.data())
            {
                wasm_bindgen::throw_val(error);
            }
        });
        target.set_onmessage(Some(callback.as_ref().unchecked_ref()));
        // Registered once for the lifetime of this DedicatedWorkerGlobalScope; the worker
        // runs until terminated by the host page.
        callback.forget();
        let _ = target.post_message(&worker_message("ready", ""));
    });
    Ok(())
}

async fn initialize_cad_module(url: &str) -> Result<JsValue, String> {
    let importer = Function::new_with_args("url", "return import(url)");
    let imported = importer
        .call1(&JsValue::NULL, &JsValue::from_str(url))
        .map_err(js_message)?;
    let module = JsFuture::from(imported.dyn_into::<Promise>().map_err(js_message)?)
        .await
        .map_err(js_message)?;
    let init = Reflect::get(&module, &"default".into())
        .map_err(js_message)?
        .dyn_into::<Function>()
        .map_err(js_message)?;
    let initialized = init.call0(&JsValue::NULL).map_err(js_message)?;
    JsFuture::from(initialized.dyn_into::<Promise>().map_err(js_message)?)
        .await
        .map_err(js_message)?;
    Ok(module)
}

pub fn receive_worker_message(
    queue: &Rc<RefCell<WorkerQueue>>,
    scope: &DedicatedWorkerGlobalScope,
    module: &Rc<JsValue>,
    data: JsValue,
) -> Result<(), JsValue> {
    let kind = Reflect::get(&data, &"kind".into())?
        .as_string()
        .unwrap_or_default();
    if kind == "cancel" {
        if let Some(job_id) = Reflect::get(&data, &"jobId".into())?.as_string() {
            queue.borrow_mut().cancel_job(&job_id);
        }
        return Ok(());
    }
    if kind != "request" {
        return Err(JsValue::from_str("unknown CAD worker message kind"));
    }
    let frame = Reflect::get(&data, &"frame".into())?
        .as_string()
        .ok_or_else(|| JsValue::from_str("CAD request omitted frame"))?;
    let mut request: WireRequest = match serde_json::from_str(&frame) {
        Ok(request) => request,
        Err(error) => {
            let header: CadEnvelope =
                serde_json::from_str(&frame).map_err(|e| JsValue::from_str(&e.to_string()))?;
            return post_reply(
                scope,
                WireReply {
                    header,
                    outcome: CadReplyOutcome::Failed,
                    error: Some(error.to_string()),
                    timings: None,
                },
                None,
                Array::new(),
            );
        }
    };
    if let Some(message) = keycap_operation_error(&request.operation, request.keycaps.is_some()) {
        return post_reply(
            scope,
            WireReply {
                header: request.header(),
                outcome: CadReplyOutcome::Failed,
                error: Some(message.into()),
                timings: None,
            },
            None,
            Array::new(),
        );
    }
    if let Some(keycaps) = request.keycaps.as_ref()
        && (request.prepared.is_some()
            || keycaps.revision != request.identity.revision
            || keycaps.specs.is_empty()
            || keycaps.specs.len() > MAX_KEYCAPS_PER_REQUEST)
    {
        return Err(JsValue::from_str(
            "Keycap CAD input does not match its captured revision",
        ));
    }
    if request.identity.revision > MAX_CAD_REVISION {
        return post_reply(
            scope,
            WireReply {
                header: request.header(),
                outcome: CadReplyOutcome::Failed,
                error: Some("CAD revision is outside the exact JavaScript integer range".into()),
                timings: None,
            },
            None,
            Array::new(),
        );
    }
    if let Some(buffer) = Reflect::get(&data, &"inputBytes".into())
        .ok()
        .filter(|value| !value.is_undefined())
    {
        request.input_bytes = Uint8Array::new(&buffer).to_vec();
    }
    if request.operation == CadOperation::CollisionQuery {
        match decode_query_buffers(&data) {
            Ok(meshes) => request.collision_meshes = Some(meshes),
            Err(error) => {
                return post_reply(
                    scope,
                    WireReply {
                        header: request.header(),
                        outcome: CadReplyOutcome::Failed,
                        error: Some(error),
                        timings: None,
                    },
                    None,
                    Array::new(),
                );
            }
        }
    }
    let input_bytes = std::mem::take(&mut request.input_bytes);
    {
        let mut queue = queue.borrow_mut();
        if queue
            .pending
            .iter()
            .any(|(item, _)| item.request_id == request.request_id)
            || queue.active_request.as_ref() == Some(&request.request_id)
        {
            return Err(JsValue::from_str("duplicate in-flight CAD request id"));
        }
        if queue
            .latest_snapshot
            .as_ref()
            .is_some_and(|old| !same_scope(old, &request.identity))
        {
            queue.evidence.clear();
            queue.evidence_recency.clear();
            queue.retained_bytes = 0;
        }
        queue.latest_snapshot = Some(request.identity.clone());
        queue.pending.push_back((request, input_bytes));
    }
    pump_worker(queue.clone(), scope.clone(), module.clone());
    Ok(())
}

fn pump_worker(
    queue: Rc<RefCell<WorkerQueue>>,
    scope: DedicatedWorkerGlobalScope,
    module: Rc<JsValue>,
) {
    let request = {
        let mut queue = queue.borrow_mut();
        if queue.active {
            return;
        }
        match queue.pending.pop_front() {
            Some(request) => {
                queue.active = true;
                queue.active_job = Some(request.0.job_id.clone());
                queue.active_request = Some(request.0.request_id.clone());
                request
            }
            None => return,
        }
    };
    let next_queue = queue.clone();
    let next_scope = scope.clone();
    let next_module = module.clone();
    spawn_local(async move {
        let (request, bytes) = request;
        let completed_job_id = request.job_id.clone();
        let completed_request_id = request.request_id.clone();
        let _ = scope.post_message(&worker_message("started", &completed_request_id));
        let reply = run_request(&queue, &module, request, bytes).await;
        let fatal = {
            let mut queue = queue.borrow_mut();
            queue.active = false;
            queue.active_job = None;
            queue.active_request = None;
            queue.cancelled.remove(&completed_job_id);
            queue.fatal.take()
        };
        if let Some(reason) = fatal {
            stop_worker(&scope, &reason);
            return;
        }
        let posted = match reply {
            Ok((wire, result)) => post_owned_result(&queue, &scope, wire, result),
            Err((header, reason, cancelled)) => {
                queue
                    .borrow_mut()
                    .remove_task_evidence(&completed_request_id);
                let metadata = WireReply {
                    header,
                    outcome: if cancelled {
                        CadReplyOutcome::Cancelled
                    } else {
                        CadReplyOutcome::Failed
                    },
                    error: Some(reason),
                    timings: None,
                };
                post_reply(&scope, metadata, None, Array::new())
            }
        };
        if let Err(error) = posted {
            stop_worker(&scope, &js_message(error));
        } else {
            pump_worker(next_queue, next_scope, next_module);
        }
    });
}

fn stop_worker(scope: &DedicatedWorkerGlobalScope, reason: &str) {
    let _ = scope.post_message(&worker_message("fatal", reason));
    scope.close();
}

fn post_result(
    scope: &DedicatedWorkerGlobalScope,
    wire: WireReply,
    result: JsValue,
) -> Result<(), JsValue> {
    let transfers = result_transfers(&wire.header.operation, &result)?;
    post_reply(scope, wire, Some(result), transfers)
}

pub fn post_owned_result(
    queue: &Rc<RefCell<WorkerQueue>>,
    scope: &DedicatedWorkerGlobalScope,
    wire: WireReply,
    result: JsValue,
) -> Result<(), JsValue> {
    let request_id = wire.header.request_id.clone();
    post_result(scope, wire, result).inspect_err(|_| {
        queue.borrow_mut().remove_task_evidence(&request_id);
    })
}

fn post_reply(
    scope: &DedicatedWorkerGlobalScope,
    wire: WireReply,
    result: Option<JsValue>,
    transfers: Array,
) -> Result<(), JsValue> {
    let metadata =
        serde_json::to_string(&wire).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let message = Object::new();
    Reflect::set(&message, &"kind".into(), &"reply".into())?;
    Reflect::set(&message, &"frame".into(), &JsValue::from_str(&metadata))?;
    if let Some(result) = result {
        Reflect::set(&message, &"result".into(), &result)?;
    }
    if transfers.length() == 0 {
        scope.post_message(&message)
    } else {
        scope.post_message_with_transfer(&message, &transfers)
    }
}
