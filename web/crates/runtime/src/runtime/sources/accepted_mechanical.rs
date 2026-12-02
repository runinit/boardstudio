use super::*;
use futures_channel::oneshot;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
#[cfg(target_arch = "wasm32")]
use {
    boardstudio_web_host::accepted_mechanical::{MechanicalResolution, MechanicalWorkerFrame},
    boardstudio_web_host::cad_jobs::{
        captured_case_inputs_cached, mechanical_request, publish_mechanical_resolution,
        try_resolved_mechanical_cached,
    },
    js_sys::{Array, ArrayBuffer, Uint8Array},
    std::borrow::Cow,
    wasm_bindgen::{JsCast, closure::Closure},
    web_sys::{Event, MessageEvent, Worker, WorkerOptions, WorkerType},
};

type Resolution = Result<Rc<MechanicalAssembly>, String>;
type PreviewPcbResult = Result<PcbPreview, String>;

struct MechanicalRequestJob {
    accepted: AcceptedSnapshot,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    scope: Scope,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    reply: oneshot::Sender<Resolution>,
}

use super::super::scene_preview::PreviewPcbCaller;

struct PreviewPcbJob {
    accepted: AcceptedSnapshot,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    request: PrepareExportRequest,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    cache_key: Option<[u8; 32]>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    caller: Option<PreviewPcbCaller>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    is_current: Option<Rc<dyn Fn() -> bool>>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    reply: oneshot::Sender<PreviewPcbResult>,
}

impl PreviewPcbJob {
    fn is_still_current(&self) -> bool {
        !self.reply.is_canceled() && self.is_current.as_ref().is_none_or(|check| check())
    }
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
enum WorkerJob {
    Mechanical {
        foreground: bool,
        job: MechanicalRequestJob,
    },
    PreviewPcb {
        foreground: bool,
        job: PreviewPcbJob,
    },
}

#[derive(Default)]
struct PendingJobs {
    foreground_mechanical: Option<MechanicalRequestJob>,
    // Foreground PCB preview requests can arrive from both Layout and Case
    // concurrently; keep at most one latest-wins entry per caller so rapid
    // edit bursts supersede stale jobs from the same caller without dropping
    // the other caller's request.
    foreground_preview_pcb: VecDeque<PreviewPcbJob>,
    background_mechanical: Option<MechanicalRequestJob>,
    background_preview_pcb: Option<PreviewPcbJob>,
}

impl PendingJobs {
    fn has_foreground(&self) -> bool {
        self.foreground_mechanical.is_some()
            || self
                .foreground_preview_pcb
                .iter()
                .any(PreviewPcbJob::is_still_current)
    }

    fn retire_other_project(&mut self, epoch: Option<boardstudio_application::SessionEpoch>) {
        let is_other = |accepted: &AcceptedSnapshot| Some(accepted.session_epoch) != epoch;
        self.foreground_mechanical
            .take_if(|job| is_other(&job.accepted));
        self.foreground_preview_pcb
            .retain(|job| !is_other(&job.accepted));
        self.background_mechanical
            .take_if(|job| is_other(&job.accepted));
        self.background_preview_pcb
            .take_if(|job| is_other(&job.accepted));
    }

    fn enqueue_mechanical(&mut self, foreground: bool, job: MechanicalRequestJob) -> bool {
        if foreground {
            self.background_mechanical = None;
            self.foreground_mechanical = Some(job);
            true
        } else if self.has_foreground() {
            false
        } else {
            self.background_mechanical = Some(job);
            true
        }
    }

    fn enqueue_preview_pcb(&mut self, foreground: bool, job: PreviewPcbJob) -> bool {
        if foreground {
            self.background_preview_pcb = None;
            let caller = job.caller;
            self.foreground_preview_pcb.retain(|existing| {
                existing.is_still_current() && (caller.is_none() || existing.caller != caller)
            });
            self.foreground_preview_pcb.push_back(job);
            true
        } else if self.has_foreground() {
            false
        } else {
            self.background_preview_pcb = Some(job);
            true
        }
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    fn pop_next(&mut self) -> Option<WorkerJob> {
        if let Some(job) = self.foreground_mechanical.take() {
            return Some(WorkerJob::Mechanical {
                foreground: true,
                job,
            });
        }
        if let Some(job) = self.foreground_preview_pcb.pop_front() {
            return Some(WorkerJob::PreviewPcb {
                foreground: true,
                job,
            });
        }
        if let Some(job) = self.background_mechanical.take() {
            return Some(WorkerJob::Mechanical {
                foreground: false,
                job,
            });
        }
        self.background_preview_pcb
            .take()
            .map(|job| WorkerJob::PreviewPcb {
                foreground: false,
                job,
            })
    }
}

pub(in crate::runtime) trait MechanicalWorkerPort {
    fn abort(&self);
}

struct WorkerSlot<W> {
    // Only set while a request is awaiting a reply from `worker`. An idle worker
    // (`in_flight_epoch == None`) stays warm across project switches; the worker's
    // own `PROPOSALS` cache resets when `(session_epoch, document.id)` changes.
    in_flight_epoch: Option<boardstudio_application::SessionEpoch>,
    worker: Rc<W>,
}

pub(in crate::runtime) struct WorkerLane<W> {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    running: Cell<bool>,
    in_flight_foreground: Cell<bool>,
    pending: RefCell<PendingJobs>,
    worker: RefCell<Option<WorkerSlot<W>>>,
}

#[cfg(target_arch = "wasm32")]
pub(in crate::runtime) type MechanicalWorkerLane = WorkerLane<MechanicalWorker>;

impl<W> Default for WorkerLane<W> {
    fn default() -> Self {
        Self {
            running: Cell::new(false),
            in_flight_foreground: Cell::new(false),
            pending: RefCell::new(PendingJobs::default()),
            worker: RefCell::new(None),
        }
    }
}

impl<W: MechanicalWorkerPort> WorkerLane<W> {
    pub(in crate::runtime) fn has_foreground(&self) -> bool {
        self.in_flight_foreground.get() || self.pending.borrow().has_foreground()
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    fn enqueue_mechanical(&self, foreground: bool, job: MechanicalRequestJob) -> bool {
        if !foreground && self.in_flight_foreground.get() {
            return false;
        }
        self.pending
            .borrow_mut()
            .enqueue_mechanical(foreground, job)
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    fn enqueue_preview_pcb(&self, foreground: bool, job: PreviewPcbJob) -> bool {
        if !foreground && self.in_flight_foreground.get() {
            return false;
        }
        self.pending
            .borrow_mut()
            .enqueue_preview_pcb(foreground, job)
    }

    pub(in crate::runtime) fn retire_other_project(
        &self,
        epoch: Option<boardstudio_application::SessionEpoch>,
    ) {
        self.pending.borrow_mut().retire_other_project(epoch);
        if let Some(slot) = self.worker.borrow_mut().take_if(|slot| {
            slot.in_flight_epoch
                .is_some_and(|owner| Some(owner) != epoch)
        }) {
            slot.worker.abort();
        }
    }

    fn acquire_worker(
        &self,
        epoch: boardstudio_application::SessionEpoch,
        spawn: impl FnOnce() -> Result<W, String>,
    ) -> Result<Rc<W>, String> {
        let mut slot = self.worker.borrow_mut();
        if let Some(existing) = slot.as_mut() {
            match existing.in_flight_epoch {
                None => {
                    existing.in_flight_epoch = Some(epoch);
                    return Ok(existing.worker.clone());
                }
                Some(owner) if owner == epoch => {
                    return Ok(existing.worker.clone());
                }
                Some(_) => {
                    if let Some(old) = slot.take() {
                        old.worker.abort();
                    }
                }
            }
        }
        let worker = Rc::new(spawn()?);
        *slot = Some(WorkerSlot {
            in_flight_epoch: Some(epoch),
            worker: worker.clone(),
        });
        Ok(worker)
    }

    fn finish_worker(&self, worker: &Rc<W>, healthy: bool) {
        let mut slot = self.worker.borrow_mut();
        let Some(existing) = slot.as_mut() else {
            return;
        };
        if !Rc::ptr_eq(&existing.worker, worker) {
            return;
        }
        if healthy {
            existing.in_flight_epoch = None;
        } else {
            slot.take();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Runtime {
    pub fn has_prewarmed_mechanical_worker(&self) -> bool {
        false
    }

    pub fn prewarm_mechanical_worker(&self) {}
}

#[cfg(target_arch = "wasm32")]
impl Runtime {
    pub fn has_prewarmed_mechanical_worker(&self) -> bool {
        self.mechanical_worker.worker.borrow().is_some()
    }

    /// Boot and park the mechanical worker in the background once the active
    /// workspace settles so the first Case visit avoids cold WASM startup.
    pub fn prewarm_mechanical_worker(&self) {
        if self.with_model(|model| model.lifecycle == Lifecycle::Closed) {
            return;
        }
        let mut slot = self.mechanical_worker.worker.borrow_mut();
        if slot.is_some() {
            return;
        }
        if let Ok(worker) = MechanicalWorker::new() {
            *slot = Some(WorkerSlot {
                in_flight_epoch: None,
                worker: Rc::new(worker),
            });
        }
    }

    fn ensure_worker_loop(self: &Rc<Self>) {
        let lane = &self.mechanical_worker;
        if lane.running.replace(true) {
            return;
        }
        let runtime = self.clone();
        crate::platform::spawn_detached(async move {
            let lane = &runtime.mechanical_worker;
            loop {
                let next = lane.pending.borrow_mut().pop_next();
                let Some(job) = next else {
                    break;
                };
                match job {
                    WorkerJob::Mechanical { foreground, job } => {
                        if job.reply.is_canceled() {
                            continue;
                        }
                        lane.in_flight_foreground.set(foreground);
                        let result = runtime.resolve_mechanical_in_worker(&job, foreground).await;
                        lane.in_flight_foreground.set(false);
                        let _ = job.reply.send(result);
                    }
                    WorkerJob::PreviewPcb { foreground, job } => {
                        if !job.is_still_current() {
                            continue;
                        }
                        lane.in_flight_foreground.set(foreground);
                        let result = runtime.run_pcb_preview_in_worker(&job, foreground).await;
                        lane.in_flight_foreground.set(false);
                        let _ = job.reply.send(result);
                    }
                }
            }
            lane.in_flight_foreground.set(false);
            lane.running.set(false);
        });
    }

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
        let _ = self.mechanical_worker.enqueue_mechanical(
            true,
            MechanicalRequestJob {
                accepted,
                scope,
                reply,
            },
        );
        self.ensure_worker_loop();
        receive
            .await
            .map_err(|_| "Mechanical request was superseded".to_owned())?
    }

    /// Background mechanical prefetch for the predicted Case scope while the user
    /// is idle in another workspace. Never overwrites a foreground request and
    /// never surfaces background failures/superseded jobs as alerts.
    pub async fn prefetch_accepted_mechanical_settings(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        scope: Scope,
    ) {
        if self
            .ensure_accepted_mechanical_project_current(&accepted)
            .is_err()
            || try_resolved_mechanical_cached(&accepted, &scope).is_some()
            || self.mechanical_worker.has_foreground()
        {
            return;
        }
        let (reply, receive) = oneshot::channel();
        if !self.mechanical_worker.enqueue_mechanical(
            false,
            MechanicalRequestJob {
                accepted,
                scope,
                reply,
            },
        ) {
            return;
        }
        self.ensure_worker_loop();
        let _ = receive.await;
    }

    pub(in crate::runtime) async fn resolve_pcb_preview_in_worker(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        request: PrepareExportRequest,
        cache_key: Option<[u8; 32]>,
        caller: PreviewPcbCaller,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> PreviewPcbResult {
        self.ensure_preview_pcb_project_current(&accepted)?;
        if !is_current() {
            return Err("Accepted board preview source became stale".into());
        }
        let (reply, receive) = oneshot::channel();
        let _ = self.mechanical_worker.enqueue_preview_pcb(
            true,
            PreviewPcbJob {
                accepted,
                request,
                cache_key,
                caller: Some(caller),
                is_current: Some(is_current),
                reply,
            },
        );
        self.ensure_worker_loop();
        receive
            .await
            .map_err(|_| "PCB preview request was superseded".to_owned())?
    }

    pub(in crate::runtime) async fn prefetch_pcb_preview_in_worker(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        request: PrepareExportRequest,
        cache_key: Option<[u8; 32]>,
    ) -> PreviewPcbResult {
        self.ensure_accepted_mechanical_project_current(&accepted)?;
        if self.mechanical_worker.has_foreground() {
            return Err("Foreground mechanical work is active".into());
        }
        let (reply, receive) = oneshot::channel();
        if !self.mechanical_worker.enqueue_preview_pcb(
            false,
            PreviewPcbJob {
                accepted,
                request,
                cache_key,
                caller: None,
                is_current: None,
                reply,
            },
        ) {
            return Err("Foreground mechanical work is active".into());
        }
        self.ensure_worker_loop();
        receive
            .await
            .map_err(|_| "PCB preview prefetch was superseded".to_owned())?
    }

    async fn call_worker_json<Resp: serde::de::DeserializeOwned>(
        &self,
        session_epoch: boardstudio_application::SessionEpoch,
        (encode_span, rtt_span, decode_span): (&'static str, &'static str, &'static str),
        decode_error: &'static str,
        alert_on_reply_error: Option<&'static str>,
        encode: impl FnOnce() -> Result<Vec<u8>, String>,
        ensure_current: impl Fn() -> Result<(), String>,
    ) -> Result<(Resp, f64, f64), String> {
        let bytes = {
            let _span = crate::perf::PerfSpan::new(encode_span);
            encode()?
        };
        let rtt_start = crate::perf::now();
        let (worker, reply) = {
            let _span = crate::perf::PerfSpan::new(rtt_span);
            let worker = self
                .mechanical_worker
                .acquire_worker(session_epoch, MechanicalWorker::new)?;
            let reply = worker.resolve(bytes).await;
            (worker, reply)
        };
        let rtt_end = crate::perf::now();
        self.mechanical_worker.finish_worker(&worker, reply.is_ok());
        // The worker handles one frame at a time. Reject superseded replies before
        // copying them into page WASM or decoding them. A still-current result
        // can also satisfy Export if the Case component unmounted in the meantime.
        ensure_current()?;
        let buffer = reply.inspect_err(|error| {
            if let Some(prefix) = alert_on_reply_error {
                self.alert(format!("{prefix}: {error}"));
            }
        })?;
        let response = {
            let _span = crate::perf::PerfSpan::new(decode_span);
            let bytes = Uint8Array::new(buffer.as_ref()).to_vec();
            serde_json::from_slice(&bytes).map_err(|error| {
                self.mechanical_worker.finish_worker(&worker, false);
                format!("{decode_error}: {error}")
            })?
        };
        Ok((response, rtt_start, rtt_end))
    }

    async fn resolve_mechanical_in_worker(
        &self,
        request: &MechanicalRequestJob,
        foreground: bool,
    ) -> Resolution {
        let (accepted, scope) = (&request.accepted, &request.scope);
        let ensure_current = || {
            if foreground {
                self.ensure_accepted_mechanical_source_current(accepted, scope)
            } else {
                self.ensure_accepted_mechanical_project_current(accepted)
            }
        };
        ensure_current()?;
        if let Some((assembly, _)) = try_resolved_mechanical_cached(accepted, scope) {
            return Ok(assembly);
        }
        let (resolution, rtt_start, rtt_end): (MechanicalResolution, f64, f64) = self
            .call_worker_json(
                accepted.session_epoch,
                ("bs:mech_encode", "bs:mech_rtt", "bs:mech_decode"),
                "Invalid mechanical worker output",
                foreground.then_some("Could not resolve the accepted Case"),
                || {
                    let captured = captured_case_inputs_cached(accepted, scope)
                        .map_err(|error| format!("{error:?}"))?;
                    let source = mechanical_request(accepted, scope, &captured)
                        .map_err(|error| format!("{error:?}"))?;
                    serde_json::to_vec(&MechanicalWorkerFrame::Mechanical(source))
                        .map_err(|error| error.to_string())
                },
                ensure_current,
            )
            .await?;
        if let Some(timings) = resolution.worker_timings.as_ref()
            && rtt_start >= 0.0
            && rtt_end >= rtt_start
        {
            let mut cursor = rtt_start;
            for (name, dur) in [
                ("bs:mech_worker_parse_request", timings.parse_request_ms),
                (
                    "bs:mech_worker_effective_document",
                    timings.effective_document_ms,
                ),
                (
                    "bs:mech_worker_resolve_accepted",
                    timings.resolve_accepted_ms,
                ),
                (
                    "bs:mech_worker_effective_inputs",
                    timings.effective_inputs_ms,
                ),
                (
                    "bs:mech_worker_counterpart_inputs",
                    timings.counterpart_inputs_ms,
                ),
            ] {
                if dur >= 0.0 {
                    let end = (cursor + dur).min(rtt_end);
                    let clamped = (end - cursor).max(0.0);
                    crate::perf::record_duration(name, cursor, clamped);
                    cursor = end;
                }
            }
        }
        publish_mechanical_resolution(accepted, scope, resolution)
            .map(|(assembly, _)| assembly)
            .map_err(|error| format!("{error:?}"))
    }

    async fn run_pcb_preview_in_worker(
        &self,
        job: &PreviewPcbJob,
        foreground: bool,
    ) -> PreviewPcbResult {
        let accepted = &job.accepted;
        let request = &job.request;
        let ensure_current = || {
            if foreground {
                self.ensure_preview_pcb_project_current(accepted)?;
            } else {
                self.ensure_accepted_mechanical_project_current(accepted)?;
            }
            if !job.is_still_current() {
                return Err("Accepted board preview source became stale".into());
            }
            Ok(())
        };
        ensure_current()?;
        if let Some(cache_key) = job.cache_key
            && let Some(cached) = self.cached_pcb_preview(cache_key, request.expected_revision)
        {
            return Ok(cached);
        }
        let (preview, _, _): (PcbPreview, f64, f64) = self
            .call_worker_json(
                accepted.session_epoch,
                (
                    "bs:preview_pcb_encode",
                    "bs:preview_pcb_worker_rtt",
                    "bs:preview_pcb_decode",
                ),
                "Invalid mechanical worker PCB preview output",
                None,
                || {
                    serde_json::to_vec(&MechanicalWorkerFrame::PreviewPcb(Cow::Borrowed(request)))
                        .map_err(|error| error.to_string())
                },
                ensure_current,
            )
            .await?;
        if preview.revision != request.expected_revision {
            return Err("Core returned a board preview for another revision".into());
        }
        let _ = self.cache_worker_pcb_preview(
            accepted,
            job.cache_key,
            request.expected_revision,
            &preview,
        );
        Ok(preview)
    }
}

#[cfg(target_arch = "wasm32")]
type WireReply = Rc<RefCell<Option<oneshot::Sender<Result<ArrayBuffer, String>>>>>;

#[cfg(target_arch = "wasm32")]
pub(in crate::runtime) struct MechanicalWorker {
    worker: Worker,
    reply: WireReply,
}

#[cfg(target_arch = "wasm32")]
impl MechanicalWorker {
    fn new() -> Result<Self, String> {
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let url = crate::platform::resource_url("assets/mechanical-worker/entry.js")?;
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
}

#[cfg(target_arch = "wasm32")]
impl MechanicalWorkerPort for MechanicalWorker {
    fn abort(&self) {
        self.worker.terminate();
        if let Some(send) = self.reply.borrow_mut().take() {
            let _ = send.send(Err("Mechanical project closed or replaced".into()));
        }
    }
}

#[cfg(target_arch = "wasm32")]
struct ReplyListeners<'a>(&'a Worker);

#[cfg(target_arch = "wasm32")]
impl Drop for ReplyListeners<'_> {
    fn drop(&mut self) {
        self.0.set_onmessage(None);
        self.0.set_onerror(None);
        self.0.set_onmessageerror(None);
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for MechanicalWorker {
    fn drop(&mut self) {
        self.worker.terminate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::in_process_support::opened_session;
    use boardstudio_application::SessionEpoch;

    struct FakeWorker {
        id: usize,
        aborted: Cell<bool>,
    }

    impl FakeWorker {
        fn new(id: usize) -> Self {
            Self {
                id,
                aborted: Cell::new(false),
            }
        }
    }

    impl MechanicalWorkerPort for FakeWorker {
        fn abort(&self) {
            self.aborted.set(true);
        }
    }

    #[test]
    fn idle_worker_stays_warm_across_project_switches_and_closes() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();
        let spawns = Cell::new(0);
        let spawn = || {
            let next = spawns.get() + 1;
            spawns.set(next);
            Ok(FakeWorker::new(next))
        };

        let first = lane.acquire_worker(SessionEpoch(1), spawn).unwrap();
        assert_eq!(first.id, 1);
        assert_eq!(spawns.get(), 1);
        lane.finish_worker(&first, true);

        // Stale pending requests for the old project are still discarded, while the
        // idle worker stays warm across close (`None`) and open (`Some(2)`).
        let (tx, mut rx) = oneshot::channel();
        assert!(lane.enqueue_mechanical(
            true,
            MechanicalRequestJob {
                accepted,
                scope,
                reply: tx,
            },
        ));
        lane.retire_other_project(None);
        assert!(rx.try_recv().is_err());
        assert!(lane.pending.borrow_mut().pop_next().is_none());
        assert!(!first.aborted.get());

        lane.retire_other_project(Some(SessionEpoch(2)));
        assert!(!first.aborted.get());

        let reused = lane.acquire_worker(SessionEpoch(2), spawn).unwrap();
        assert!(Rc::ptr_eq(&first, &reused));
        assert_eq!(spawns.get(), 1);
        lane.finish_worker(&reused, true);
    }

    #[test]
    fn in_flight_worker_is_terminated_only_for_a_different_project_epoch() {
        let lane = WorkerLane::<FakeWorker>::default();
        let spawns = Cell::new(0);
        let spawn = || {
            let next = spawns.get() + 1;
            spawns.set(next);
            Ok(FakeWorker::new(next))
        };

        let first = lane.acquire_worker(SessionEpoch(1), spawn).unwrap();
        // Same-project edit/refresh keeps the in-flight worker alive.
        lane.retire_other_project(Some(SessionEpoch(1)));
        assert!(!first.aborted.get());

        // Switching to another project while in flight aborts and evicts the worker.
        lane.retire_other_project(Some(SessionEpoch(2)));
        assert!(first.aborted.get());
        lane.finish_worker(&first, false);

        let second = lane.acquire_worker(SessionEpoch(2), spawn).unwrap();
        assert_eq!(second.id, 2);
        assert!(!Rc::ptr_eq(&first, &second));

        // Closing while in flight also aborts and evicts the worker.
        lane.retire_other_project(None);
        assert!(second.aborted.get());

        // Worker error/timeout evicts an unhealthy worker cleanly.
        let third = lane.acquire_worker(SessionEpoch(3), spawn).unwrap();
        lane.finish_worker(&third, false);
        let fourth = lane.acquire_worker(SessionEpoch(3), spawn).unwrap();
        assert_eq!(fourth.id, 4);
    }

    fn preview_request_for(accepted: &AcceptedSnapshot, board_id: &str) -> PrepareExportRequest {
        PrepareExportRequest {
            snapshot_token: format!("tok-{}", accepted.token.0),
            expected_revision: accepted.document.revision,
            document: (*accepted.document).clone(),
            target: boardstudio_model::model::ExportTarget::Board {
                board_id: board_id.to_owned(),
            },
            contours: vec![],
            model_paths: Default::default(),
        }
    }

    #[test]
    fn foreground_requests_preempt_background_prefetch_and_never_get_overwritten() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();

        // Background mechanical prefetch is superseded by foreground mechanical.
        let (bg_mech_tx, mut bg_mech_rx) = oneshot::channel();
        assert!(lane.enqueue_mechanical(
            false,
            MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                reply: bg_mech_tx,
            },
        ));
        let (fg_mech_tx, _fg_mech_rx) = oneshot::channel();
        assert!(lane.enqueue_mechanical(
            true,
            MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                reply: fg_mech_tx,
            },
        ));
        assert!(bg_mech_rx.try_recv().is_err());
        assert!(lane.has_foreground());

        // Background prefetches never overwrite or queue behind pending foreground work.
        let (bg_mech_tx2, _bg_mech_rx2) = oneshot::channel();
        assert!(!lane.enqueue_mechanical(
            false,
            MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                reply: bg_mech_tx2,
            },
        ));
        let (bg_pcb_tx, _bg_pcb_rx) = oneshot::channel();
        assert!(!lane.enqueue_preview_pcb(
            false,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: preview_request_for(&accepted, &scope.board_id),
                cache_key: None,
                caller: None,
                is_current: None,
                reply: bg_pcb_tx,
            },
        ));

        // Foreground PreviewPcb coexists with foreground Mechanical without clobbering it.
        let (fg_pcb_tx, _fg_pcb_rx) = oneshot::channel();
        assert!(lane.enqueue_preview_pcb(
            true,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: preview_request_for(&accepted, &scope.board_id),
                cache_key: None,
                caller: Some(PreviewPcbCaller::Case),
                is_current: None,
                reply: fg_pcb_tx,
            },
        ));
        assert!(matches!(
            lane.pending.borrow_mut().pop_next(),
            Some(WorkerJob::Mechanical {
                foreground: true,
                ..
            })
        ));
        assert!(matches!(
            lane.pending.borrow_mut().pop_next(),
            Some(WorkerJob::PreviewPcb {
                foreground: true,
                ..
            })
        ));
        assert!(lane.pending.borrow_mut().pop_next().is_none());

        // Foreground work also skips background enqueue while in_flight_foreground is true.
        lane.in_flight_foreground.set(true);
        let (bg_pcb_tx2, _bg_pcb_rx2) = oneshot::channel();
        assert!(!lane.enqueue_preview_pcb(
            false,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: preview_request_for(&accepted, &scope.board_id),
                cache_key: None,
                caller: None,
                is_current: None,
                reply: bg_pcb_tx2,
            },
        ));
        lane.in_flight_foreground.set(false);

        // Background PreviewPcb yields to a later foreground Mechanical request.
        let (bg_pcb_tx3, _bg_pcb_rx3) = oneshot::channel();
        assert!(lane.enqueue_preview_pcb(
            false,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: preview_request_for(&accepted, &scope.board_id),
                cache_key: None,
                caller: None,
                is_current: None,
                reply: bg_pcb_tx3,
            },
        ));
        let (fg_mech_tx2, _fg_mech_rx2) = oneshot::channel();
        assert!(lane.enqueue_mechanical(
            true,
            MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                reply: fg_mech_tx2,
            },
        ));
        assert!(matches!(
            lane.pending.borrow_mut().pop_next(),
            Some(WorkerJob::Mechanical {
                foreground: true,
                ..
            })
        ));
        assert!(matches!(
            lane.pending.borrow_mut().pop_next(),
            Some(WorkerJob::PreviewPcb {
                foreground: false,
                ..
            })
        ));
    }

    #[test]
    fn retire_other_project_clears_foreground_and_background_queues() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();

        // First verify background slots stay across same-epoch retire and drop on close/switch.
        let (bg_mech_tx, mut bg_mech_rx) = oneshot::channel();
        let (bg_pcb_tx, mut bg_pcb_rx) = oneshot::channel();
        assert!(lane.enqueue_mechanical(
            false,
            MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                reply: bg_mech_tx,
            },
        ));
        assert!(lane.enqueue_preview_pcb(
            false,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: preview_request_for(&accepted, &scope.board_id),
                cache_key: None,
                caller: None,
                is_current: None,
                reply: bg_pcb_tx,
            },
        ));
        lane.retire_other_project(Some(accepted.session_epoch));
        assert!(lane.pending.borrow().background_mechanical.is_some());
        assert!(lane.pending.borrow().background_preview_pcb.is_some());
        lane.retire_other_project(None);
        assert!(lane.pending.borrow_mut().pop_next().is_none());
        assert!(bg_mech_rx.try_recv().is_err());
        assert!(bg_pcb_rx.try_recv().is_err());

        // Next verify foreground slots behave identically on same-epoch vs other-epoch retire.
        let (fg_mech_tx, mut fg_mech_rx) = oneshot::channel();
        let (fg_pcb_tx, mut fg_pcb_rx) = oneshot::channel();
        assert!(lane.enqueue_mechanical(
            true,
            MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                reply: fg_mech_tx,
            },
        ));
        assert!(lane.enqueue_preview_pcb(
            true,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: preview_request_for(&accepted, &scope.board_id),
                cache_key: None,
                caller: Some(PreviewPcbCaller::Layout),
                is_current: None,
                reply: fg_pcb_tx,
            },
        ));
        lane.retire_other_project(Some(accepted.session_epoch));
        assert!(lane.has_foreground());

        lane.retire_other_project(Some(SessionEpoch(accepted.session_epoch.0 + 1)));
        assert!(!lane.has_foreground());
        assert!(lane.pending.borrow_mut().pop_next().is_none());
        assert!(fg_mech_rx.try_recv().is_err());
        assert!(fg_pcb_rx.try_recv().is_err());
    }

    #[test]
    fn cross_scope_project_liveness_allows_case_prefetch_from_layout_scope() {
        use crate::test_support::{
            in_process_support::board_document, new_native_runtime,
            project_name_test_support::open_document,
        };
        use boardstudio_model::model::{
            HardwareConfiguration, HardwareTopology, PhysicalBoardInstance,
        };

        let runtime = new_native_runtime();
        let mut doc = board_document();
        let board_id = doc.boards[0].id.clone();
        doc.hardware = Some(HardwareConfiguration {
            topology: HardwareTopology::Split,
            instances: [("left", "central", false), ("right", "peripheral", true)]
                .into_iter()
                .map(|(half, role, flipped)| PhysicalBoardInstance {
                    id: half.into(),
                    name: half.into(),
                    board_id: board_id.clone(),
                    half: half.into(),
                    role: role.into(),
                    flipped,
                    controller_part_id: None,
                    mechanical: None,
                    mechanical_disabled: false,
                    construction_ownership: Default::default(),
                    mechanical_identity_reservation: None,
                })
                .collect(),
            ..Default::default()
        });
        crate::test_support::block_on(open_document(&runtime, doc));

        let layout_scope = runtime.scope().unwrap();
        assert_eq!(layout_scope.instance_id, None);
        let accepted = runtime.accepted_snapshot().unwrap();
        let case_left_scope = Scope {
            instance_id: Some("left".into()),
            ..layout_scope.clone()
        };

        // Strict foreground check rejects `Some("left")` while runtime is on Layout (`None`),
        // whereas cross-scope project liveness allows background Case prefetch.
        assert!(
            runtime
                .ensure_accepted_mechanical_source_current(&accepted, &case_left_scope)
                .is_err()
        );
        assert!(
            runtime
                .ensure_accepted_mechanical_project_current(&accepted)
                .is_ok()
        );

        let revised = runtime
            .commit_with("Advance revision", |_| {
                boardstudio_application::Resolution::submit(
                    vec![],
                    boardstudio_model::model::EditOperation::RenameProject {
                        name: "Updated".into(),
                    },
                )
            })
            .unwrap();
        assert!(
            runtime
                .ensure_accepted_mechanical_project_current(&accepted)
                .is_err()
        );
        assert!(
            runtime
                .ensure_accepted_mechanical_project_current(&revised)
                .is_ok()
        );

        runtime.close();
        crate::test_support::block_on(crate::test_support::project_name_test_support::run_pending(
            &runtime,
        ));
        assert!(
            runtime
                .ensure_accepted_mechanical_project_current(&revised)
                .is_err()
        );
    }

    #[test]
    fn concurrent_foreground_preview_pcb_requests_dedupe_per_caller_and_prune_stale() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();
        let (layout1_tx, mut layout1_rx) = oneshot::channel();
        let (layout2_tx, mut layout2_rx) = oneshot::channel();
        let (case_tx, mut case_rx) = oneshot::channel();
        let mut layout1_request = preview_request_for(&accepted, &scope.board_id);
        layout1_request.snapshot_token = "layout-nudge-1".into();
        let mut layout2_request = preview_request_for(&accepted, &scope.board_id);
        layout2_request.snapshot_token = "layout-nudge-2".into();
        let mut case_request = preview_request_for(&accepted, &scope.board_id);
        case_request.snapshot_token = "case-preview".into();
        let case_live = Rc::new(Cell::new(true));

        assert!(lane.enqueue_preview_pcb(
            true,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: layout1_request,
                cache_key: Some([1; 32]),
                caller: Some(PreviewPcbCaller::Layout),
                is_current: Some(Rc::new(|| true)),
                reply: layout1_tx,
            },
        ));
        assert!(lane.enqueue_preview_pcb(
            true,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: case_request,
                cache_key: Some([2; 32]),
                caller: Some(PreviewPcbCaller::Case),
                is_current: Some({
                    let case_live = case_live.clone();
                    Rc::new(move || case_live.get())
                }),
                reply: case_tx,
            },
        ));
        // Distinct callers coexist without superseding each other.
        assert!(matches!(layout1_rx.try_recv(), Ok(None)));
        assert!(matches!(case_rx.try_recv(), Ok(None)));

        // A second Layout request supersedes the queued Layout nudge while
        // preserving the live Case request.
        assert!(lane.enqueue_preview_pcb(
            true,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: layout2_request,
                cache_key: Some([3; 32]),
                caller: Some(PreviewPcbCaller::Layout),
                is_current: Some(Rc::new(|| true)),
                reply: layout2_tx,
            },
        ));
        assert!(layout1_rx.try_recv().is_err());
        assert!(matches!(layout2_rx.try_recv(), Ok(None)));
        assert!(matches!(case_rx.try_recv(), Ok(None)));

        // Marking the Case lease stale makes `is_still_current()` false even
        // while `case_rx` is still held alive by the awaiting future.
        case_live.set(false);
        let first = lane.pending.borrow_mut().pop_next();
        let second = lane.pending.borrow_mut().pop_next();
        assert!(matches!(
            first,
            Some(WorkerJob::PreviewPcb {
                foreground: true,
                ref job
            }) if job.request.snapshot_token == "case-preview" && !job.is_still_current()
        ));
        assert!(matches!(
            second,
            Some(WorkerJob::PreviewPcb {
                foreground: true,
                ref job
            }) if job.request.snapshot_token == "layout-nudge-2" && job.is_still_current()
        ));
        assert!(lane.pending.borrow_mut().pop_next().is_none());
    }

    #[test]
    fn canceled_background_preview_pcb_is_observable_before_dispatch_and_retains_cache_key() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();
        let (bg_tx, bg_rx) = oneshot::channel();
        let cache_key = [7_u8; 32];
        assert!(lane.enqueue_preview_pcb(
            false,
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: preview_request_for(&accepted, &scope.board_id),
                cache_key: Some(cache_key),
                caller: None,
                is_current: None,
                reply: bg_tx,
            },
        ));
        drop(bg_rx);
        let popped = lane.pending.borrow_mut().pop_next();
        assert!(matches!(
            popped,
            Some(WorkerJob::PreviewPcb {
                foreground: false,
                ref job
            }) if !job.is_still_current() && job.cache_key == Some(cache_key)
        ));
    }
}
