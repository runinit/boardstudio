use super::*;
use boardstudio_web_host::accepted_mechanical::MechanicalResolution;
use boardstudio_web_host::cad_jobs::{
    captured_case_inputs_cached, mechanical_request, publish_mechanical_resolution,
    try_resolved_mechanical_cached,
};
use futures_channel::oneshot;
use js_sys::{Array, ArrayBuffer, Uint8Array};
use std::cell::{Cell, RefCell};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{Event, MessageEvent, Worker, WorkerOptions, WorkerType};

type Resolution = Result<Rc<MechanicalAssembly>, String>;

struct Request {
    accepted: AcceptedSnapshot,
    scope: Scope,
    reply: oneshot::Sender<Resolution>,
}

#[derive(Default)]
pub(in crate::runtime) struct MechanicalWorkerLane {
    running: Cell<bool>,
    pending: RefCell<Option<Request>>,
    worker: RefCell<Option<(boardstudio_application::SessionEpoch, Rc<MechanicalWorker>)>>,
}

impl MechanicalWorkerLane {
    pub(in crate::runtime) fn retire_other_project(
        &self,
        epoch: Option<boardstudio_application::SessionEpoch>,
    ) {
        self.pending
            .borrow_mut()
            .take_if(|request| Some(request.accepted.session_epoch) != epoch);
        if let Some((_, worker)) = self
            .worker
            .borrow_mut()
            .take_if(|(owner, _)| Some(*owner) != epoch)
        {
            worker.abort();
        }
    }
}

impl Runtime {
    /// Resolve the current accepted Case settings without running the resolver on the page.
    pub async fn request_accepted_mechanical_settings(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        scope: Scope,
    ) -> Resolution {
        self.ensure_accepted_mechanical_source_current(&accepted, &scope)?;
        if let Some((assembly, _)) = try_resolved_mechanical_cached(&accepted, &scope) {
            return Ok(assembly);
        }

        let (reply, receive) = oneshot::channel();
        let lane = &self.mechanical_worker;
        *lane.pending.borrow_mut() = Some(Request {
            accepted,
            scope,
            reply,
        });
        if !lane.running.replace(true) {
            let runtime = self.clone();
            crate::platform::spawn_detached(async move {
                let lane = &runtime.mechanical_worker;
                loop {
                    let next = lane.pending.borrow_mut().take();
                    let Some(request) = next else {
                        break;
                    };
                    if !request.reply.is_canceled() {
                        let result = runtime.resolve_mechanical_in_worker(&request).await;
                        let _ = request.reply.send(result);
                    }
                }
                lane.running.set(false);
            });
        }
        receive
            .await
            .map_err(|_| "Mechanical request was superseded".to_owned())?
    }

    fn check_mechanical_request(&self, request: &Request) -> Result<(), String> {
        if request.reply.is_canceled() {
            return Err("Mechanical request was superseded".into());
        }
        self.ensure_accepted_mechanical_source_current(&request.accepted, &request.scope)
    }

    async fn resolve_mechanical_in_worker(&self, request: &Request) -> Resolution {
        self.check_mechanical_request(request)?;
        let (accepted, scope) = (&request.accepted, &request.scope);
        if let Some((assembly, _)) = try_resolved_mechanical_cached(accepted, scope) {
            return Ok(assembly);
        }
        let bytes = {
            let captured = captured_case_inputs_cached(accepted, scope)
                .map_err(|error| format!("{error:?}"))?;
            let source = mechanical_request(accepted, scope, &captured)
                .map_err(|error| format!("{error:?}"))?;
            serde_json::to_vec(&source).map_err(|error| error.to_string())?
        };
        let worker = {
            let mut slot = self.mechanical_worker.worker.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|(epoch, _)| *epoch != accepted.session_epoch)
            {
                slot.take();
            }
            if slot.is_none() {
                *slot = Some((accepted.session_epoch, Rc::new(MechanicalWorker::new()?)));
            }
            slot.as_ref()
                .map(|(_, worker)| worker.clone())
                .ok_or("Mechanical worker is unavailable")?
        };
        let reply = worker.resolve(bytes).await;
        if reply.is_err() {
            self.mechanical_worker.worker.borrow_mut().take();
        }
        // The worker handles one frame at a time. Reject superseded replies before
        // copying them into page WASM or decoding them.
        self.check_mechanical_request(request)?;
        let buffer = reply.inspect_err(|error| {
            self.alert(format!("Could not resolve the accepted Case: {error}"));
        })?;
        let bytes = Uint8Array::new(buffer.as_ref()).to_vec();
        let resolution: MechanicalResolution = serde_json::from_slice(&bytes).map_err(|error| {
            self.mechanical_worker.worker.borrow_mut().take();
            format!("Invalid mechanical worker output: {error}")
        })?;
        publish_mechanical_resolution(accepted, scope, resolution)
            .map(|(assembly, _)| assembly)
            .map_err(|error| format!("{error:?}"))
    }
}

type WireReply = Rc<RefCell<Option<oneshot::Sender<Result<ArrayBuffer, String>>>>>;

struct MechanicalWorker {
    worker: Worker,
    reply: WireReply,
}

impl MechanicalWorker {
    fn new() -> Result<Self, String> {
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let url = crate::platform::resource_url("assets/cad-worker/mechanical.js")?;
        Worker::new_with_options(&url, &options)
            .map(|worker| Self {
                worker,
                reply: Rc::default(),
            })
            .map_err(|error| format!("{error:?}"))
    }

    async fn resolve(&self, bytes: Vec<u8>) -> Result<ArrayBuffer, String> {
        let (send, mut receive) = oneshot::channel();
        *self.reply.borrow_mut() = Some(send);
        let message = Closure::<dyn FnMut(MessageEvent)>::new({
            let reply = self.reply.clone();
            move |event: MessageEvent| {
                if let Some(send) = reply.borrow_mut().take() {
                    let data = event.data();
                    let _ = send.send(data.dyn_into::<ArrayBuffer>().map_err(|data| {
                        data.as_string()
                            .unwrap_or_else(|| "Invalid mechanical worker reply".into())
                    }));
                }
            }
        });
        let reply = self.reply.clone();
        let failed = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
            if let Some(send) = reply.borrow_mut().take() {
                let detail = event
                    .dyn_ref::<web_sys::ErrorEvent>()
                    .map_or_else(|| event.type_(), web_sys::ErrorEvent::message);
                let _ = send.send(Err(format!("Mechanical worker failed ({detail})")));
            }
        });
        self.worker
            .set_onmessage(Some(message.as_ref().unchecked_ref()));
        self.worker
            .set_onerror(Some(failed.as_ref().unchecked_ref()));
        self.worker
            .set_onmessageerror(Some(failed.as_ref().unchecked_ref()));
        let detach = ReplyListeners(&self.worker);
        let buffer = Uint8Array::from(bytes.as_slice()).buffer();
        drop(bytes);
        self.worker
            .post_message_with_transfer(&buffer, &Array::of1(&buffer))
            .map_err(|error| format!("{error:?}"))?;
        let mut timeout = Box::pin(gloo_timers::future::TimeoutFuture::new(30_000));
        use std::{
            future::{Future, poll_fn},
            pin::Pin,
            task::Poll,
        };
        let result = poll_fn(|cx| {
            if let Poll::Ready(result) = Pin::new(&mut receive).poll(cx) {
                return Poll::Ready(
                    result.unwrap_or_else(|_| Err("Mechanical worker abandoned reply".into())),
                );
            }
            if timeout.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Err("Mechanical worker timed out".into()));
            }
            Poll::Pending
        })
        .await;
        drop(detach);
        self.reply.borrow_mut().take();
        result
    }

    fn abort(&self) {
        self.worker.terminate();
        if let Some(send) = self.reply.borrow_mut().take() {
            let _ = send.send(Err("Mechanical project closed or replaced".into()));
        }
    }
}

struct ReplyListeners<'a>(&'a Worker);

impl Drop for ReplyListeners<'_> {
    fn drop(&mut self) {
        self.0.set_onmessage(None);
        self.0.set_onerror(None);
        self.0.set_onmessageerror(None);
    }
}

impl Drop for MechanicalWorker {
    fn drop(&mut self) {
        self.worker.terminate();
    }
}
