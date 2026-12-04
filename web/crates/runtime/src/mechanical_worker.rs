//! Worker lane queue and wasm32 worker transport for accepted mechanical and
//! PCB-preview jobs. Extracted from `runtime::sources::accepted_mechanical` so
//! `runtime.rs` can own `MechanicalWorkerLane` without importing `sources`.

use crate::types::PreviewPcbCaller;
use boardstudio_application::{AcceptedSnapshot, Scope, SessionEpoch, SnapshotToken};
use boardstudio_model::model::{MechanicalAssembly, PcbPreview, PrepareExportRequest};
use futures_channel::oneshot;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
use {
    js_sys::{Array, ArrayBuffer, Uint8Array},
    wasm_bindgen::{JsCast, closure::Closure},
    web_sys::{Event, MessageEvent, Worker, WorkerOptions, WorkerType},
};

pub(crate) type Resolution = Result<Rc<MechanicalAssembly>, String>;
pub(crate) type PreviewPcbResult = Result<PcbPreview, String>;

pub(crate) struct MechanicalRequestJob {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) accepted: AcceptedSnapshot,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) scope: Scope,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) reply: oneshot::Sender<Resolution>,
}

pub(crate) struct PreviewPcbJob {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) accepted: AcceptedSnapshot,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) request: PrepareExportRequest,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) cache_key: Option<[u8; 32]>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) caller: Option<PreviewPcbCaller>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) is_current: Option<Rc<dyn Fn() -> bool>>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) reply: oneshot::Sender<PreviewPcbResult>,
}

impl PreviewPcbJob {
    pub(crate) fn is_still_current(&self) -> bool {
        !self.reply.is_canceled() && self.is_current.as_ref().is_none_or(|check| check())
    }
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) enum WorkerJob {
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
pub(crate) struct PendingJobs {
    pub(crate) foreground_mechanical: Option<MechanicalRequestJob>,
    // Foreground PCB preview requests can arrive from both Layout and Case
    // concurrently; keep at most one latest-wins entry per caller so rapid
    // edit bursts supersede stale jobs from the same caller without dropping
    // the other caller's request.
    pub(crate) foreground_preview_pcb: VecDeque<PreviewPcbJob>,
    pub(crate) background_mechanical: Option<MechanicalRequestJob>,
    pub(crate) background_preview_pcb: Option<PreviewPcbJob>,
}

impl PendingJobs {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn has_foreground(&self) -> bool {
        self.foreground_mechanical.is_some()
            || self
                .foreground_preview_pcb
                .iter()
                .any(PreviewPcbJob::is_still_current)
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn retire_other_project(&mut self, epoch: Option<SessionEpoch>) {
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

    pub(crate) fn enqueue_mechanical(
        &mut self,
        foreground: bool,
        job: MechanicalRequestJob,
    ) -> bool {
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

    pub(crate) fn enqueue_preview_pcb(&mut self, foreground: bool, job: PreviewPcbJob) -> bool {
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
    pub(crate) fn pop_next(&mut self) -> Option<WorkerJob> {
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

/// Abort handle implemented by mechanical worker instances.
pub(crate) trait MechanicalWorkerPort {
    fn abort(&self);
}

pub(crate) struct WorkerSlot<W> {
    // Only set while a request is awaiting a reply from `worker`. An idle worker
    // (`in_flight_epoch == None`) stays warm across project switches; the worker's
    // own `PROPOSALS` cache resets when `(session_epoch, document.id)` changes.
    pub(crate) in_flight_epoch: Option<SessionEpoch>,
    pub(crate) worker: Rc<W>,
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) struct InFlightMechanical {
    pub(crate) token: SnapshotToken,
    pub(crate) session_epoch: SessionEpoch,
    pub(crate) scope: Scope,
    pub(crate) joined: Vec<oneshot::Sender<Resolution>>,
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) struct InFlightPreviewPcb {
    pub(crate) session_epoch: SessionEpoch,
    pub(crate) cache_key: [u8; 32],
    pub(crate) joined: Vec<oneshot::Sender<PreviewPcbResult>>,
}

/// Queues foreground/background mechanical and PCB-preview jobs onto a single warm worker.
pub(crate) struct WorkerLane<W> {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) running: Cell<bool>,
    pub(crate) in_flight_foreground: Cell<bool>,
    pub(crate) in_flight_mechanical: RefCell<Option<InFlightMechanical>>,
    pub(crate) in_flight_preview_pcb: RefCell<Option<InFlightPreviewPcb>>,
    pub(crate) pending: RefCell<PendingJobs>,
    pub(crate) worker: RefCell<Option<WorkerSlot<W>>>,
}

#[cfg(target_arch = "wasm32")]
pub(crate) type MechanicalWorkerLane = WorkerLane<MechanicalWorker>;

impl<W> Default for WorkerLane<W> {
    fn default() -> Self {
        Self {
            running: Cell::new(false),
            in_flight_foreground: Cell::new(false),
            in_flight_mechanical: RefCell::new(None),
            in_flight_preview_pcb: RefCell::new(None),
            pending: RefCell::new(PendingJobs::default()),
            worker: RefCell::new(None),
        }
    }
}

impl<W: MechanicalWorkerPort> WorkerLane<W> {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn has_foreground(&self) -> bool {
        self.in_flight_foreground.get() || self.pending.borrow().has_foreground()
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn enqueue_mechanical(&self, foreground: bool, job: MechanicalRequestJob) -> bool {
        if !foreground && self.in_flight_foreground.get() {
            return false;
        }
        self.pending
            .borrow_mut()
            .enqueue_mechanical(foreground, job)
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn enqueue_preview_pcb(&self, foreground: bool, job: PreviewPcbJob) -> bool {
        if !foreground && self.in_flight_foreground.get() {
            return false;
        }
        self.pending
            .borrow_mut()
            .enqueue_preview_pcb(foreground, job)
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn begin_in_flight_mechanical(
        &self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        foreground: bool,
    ) {
        self.in_flight_foreground.set(foreground);
        *self.in_flight_mechanical.borrow_mut() = Some(InFlightMechanical {
            token: accepted.token,
            session_epoch: accepted.session_epoch,
            scope: scope.clone(),
            joined: Vec::new(),
        });
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn try_join_in_flight_mechanical(
        &self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        foreground: bool,
        reply: oneshot::Sender<Resolution>,
    ) -> Result<(), oneshot::Sender<Resolution>> {
        let mut active = self.in_flight_mechanical.borrow_mut();
        if let Some(in_flight) = active.as_mut()
            && in_flight.token == accepted.token
            && in_flight.session_epoch == accepted.session_epoch
            && in_flight.scope == *scope
        {
            in_flight.joined.push(reply);
            if foreground {
                self.in_flight_foreground.set(true);
                self.pending.borrow_mut().background_mechanical = None;
            }
            return Ok(());
        }
        Err(reply)
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn finish_in_flight_mechanical(&self) -> (bool, Vec<oneshot::Sender<Resolution>>) {
        let was_foreground = self.in_flight_foreground.replace(false);
        let joined = self
            .in_flight_mechanical
            .borrow_mut()
            .take()
            .map_or_else(Vec::new, |active| active.joined);
        (was_foreground, joined)
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn begin_in_flight_preview_pcb(
        &self,
        session_epoch: SessionEpoch,
        cache_key: Option<[u8; 32]>,
        foreground: bool,
    ) {
        self.in_flight_foreground.set(foreground);
        *self.in_flight_preview_pcb.borrow_mut() = cache_key.map(|cache_key| InFlightPreviewPcb {
            session_epoch,
            cache_key,
            joined: Vec::new(),
        });
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn try_join_in_flight_preview_pcb(
        &self,
        session_epoch: SessionEpoch,
        cache_key: [u8; 32],
        foreground: bool,
        reply: oneshot::Sender<PreviewPcbResult>,
    ) -> Result<(), oneshot::Sender<PreviewPcbResult>> {
        let mut active = self.in_flight_preview_pcb.borrow_mut();
        if let Some(in_flight) = active.as_mut()
            && in_flight.session_epoch == session_epoch
            && in_flight.cache_key == cache_key
        {
            in_flight.joined.push(reply);
            if foreground {
                self.in_flight_foreground.set(true);
                self.pending.borrow_mut().background_preview_pcb = None;
            }
            return Ok(());
        }
        Err(reply)
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn finish_in_flight_preview_pcb(
        &self,
    ) -> (bool, Vec<oneshot::Sender<PreviewPcbResult>>) {
        let was_foreground = self.in_flight_foreground.replace(false);
        let joined = self
            .in_flight_preview_pcb
            .borrow_mut()
            .take()
            .map_or_else(Vec::new, |active| active.joined);
        (was_foreground, joined)
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn retire_other_project(&self, epoch: Option<SessionEpoch>) {
        self.pending.borrow_mut().retire_other_project(epoch);
        if self
            .in_flight_mechanical
            .borrow_mut()
            .take_if(|active| Some(active.session_epoch) != epoch)
            .is_some()
            || self
                .in_flight_preview_pcb
                .borrow_mut()
                .take_if(|active| Some(active.session_epoch) != epoch)
                .is_some()
        {
            self.in_flight_foreground.set(false);
        }
        if let Some(slot) = self.worker.borrow_mut().take_if(|slot| {
            slot.in_flight_epoch
                .is_some_and(|owner| Some(owner) != epoch)
        }) {
            slot.worker.abort();
        }
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn acquire_worker(
        &self,
        epoch: SessionEpoch,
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

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn finish_worker(&self, worker: &Rc<W>, healthy: bool) {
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

#[cfg(target_arch = "wasm32")]
type WireReply = Rc<RefCell<Option<oneshot::Sender<Result<ArrayBuffer, String>>>>>;

#[cfg(target_arch = "wasm32")]
pub(crate) struct MechanicalWorker {
    worker: Worker,
    reply: WireReply,
}

#[cfg(target_arch = "wasm32")]
impl MechanicalWorker {
    pub(crate) fn new() -> Result<Self, String> {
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

    pub(crate) async fn resolve(&self, bytes: Vec<u8>) -> Result<ArrayBuffer, String> {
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
