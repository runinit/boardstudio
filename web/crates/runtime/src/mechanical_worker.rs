//! Independent worker lanes for accepted mechanical and PCB-preview jobs.

#![cfg(any(target_arch = "wasm32", test, feature = "test-support"))]

#[cfg(any(target_arch = "wasm32", test))]
use crate::types::PreviewPcbCaller;
#[cfg(any(target_arch = "wasm32", test))]
use boardstudio_application::SnapshotToken;
use boardstudio_application::{AcceptedSnapshot, Scope, SessionEpoch};
#[cfg(any(target_arch = "wasm32", test))]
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

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) type Resolution = Result<Rc<MechanicalAssembly>, String>;
pub(crate) type ParametricPreviewResult = Result<crate::runtime::ParametricPreviewFrame, String>;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) type PreviewPcbResult = Result<PcbPreview, String>;

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) type EarlyPreview = (
    PcbPreview,
    boardstudio_web_host::renderer_host::PendingBoardMeshes,
);

/// Case callers waiting for a prebuilt job's first message. A caller that joins
/// after the message arrived receives it at once.
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Default)]
pub(crate) struct EarlyPreviewWaiters(Rc<RefCell<EarlyPreviewState>>);

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Default)]
struct EarlyPreviewState {
    waiters: Vec<oneshot::Sender<EarlyPreview>>,
    sent: Option<EarlyPreview>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl EarlyPreviewWaiters {
    pub(crate) fn add(&self, waiter: oneshot::Sender<EarlyPreview>) {
        let mut state = self.0.borrow_mut();
        match &state.sent {
            Some(early) => {
                let _ = waiter.send(early.clone());
            }
            None => state.waiters.push(waiter),
        }
    }

    pub(crate) fn send(&self, early: EarlyPreview) {
        let mut state = self.0.borrow_mut();
        for waiter in state.waiters.drain(..) {
            let _ = waiter.send(early.clone());
        }
        state.sent = Some(early);
    }
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) struct MechanicalRequestJob {
    pub(crate) accepted: AcceptedSnapshot,
    pub(crate) scope: Scope,
    /// The split board's other half, wanted for its Tier 1 meshes only. It is
    /// not the runtime's current scope, and it queues beside the current one.
    pub(crate) companion: bool,
    pub(crate) reply: oneshot::Sender<Resolution>,
}

pub(crate) struct ParametricPreviewJob {
    pub(crate) accepted: AcceptedSnapshot,
    pub(crate) scope: Scope,
    pub(crate) patch: crate::runtime::MechanicalPreviewPatch,
    pub(crate) seq: u64,
    pub(crate) reply: oneshot::Sender<ParametricPreviewResult>,
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(PartialEq)]
pub(crate) enum MechanicalLaneKey {
    Mechanical(SnapshotToken, Scope),
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone)]
pub(crate) enum MechanicalLaneReply {
    Mechanical(Resolution),
    ParametricPreview(ParametricPreviewResult),
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) enum MechanicalLaneJob {
    Mechanical(MechanicalRequestJob),
    ParametricPreview(ParametricPreviewJob),
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) struct PreviewPcbJob {
    pub(crate) accepted: AcceptedSnapshot,
    pub(crate) request: PrepareExportRequest,
    pub(crate) cache_key: Option<[u8; 32]>,
    #[cfg(target_arch = "wasm32")]
    pub(crate) share_surface_cache: bool,
    pub(crate) caller: Option<PreviewPcbCaller>,
    pub(crate) is_current: Option<Rc<dyn Fn() -> bool>>,
    pub(crate) reply: oneshot::Sender<PreviewPcbResult>,
    /// Ask the worker for metadata plus prebuilt board meshes instead of surfaces.
    /// The reply carries no surfaces, and the meshes land in the page-side cache.
    pub(crate) prebuilt: bool,
    /// Case callers of a prebuilt request, including any that joined it in flight.
    pub(crate) early: EarlyPreviewWaiters,
}

pub(crate) trait WorkerJob {
    type Key: PartialEq;
    type Reply: Clone;
    /// What a matching job shares with the in-flight one besides its final reply.
    type Joint;
    type Waiter;

    fn epoch(&self) -> SessionEpoch;
    fn key(&self) -> Option<Self::Key>;
    fn is_still_current(&self) -> bool;
    fn supersedes(&self, queued: &Self) -> bool;
    fn joint(&self) -> Self::Joint;
    /// Hand this job's waiter to the matching in-flight job.
    fn join(self, joint: &Self::Joint) -> Option<Self::Waiter>;
    fn notify_waiter(waiter: Self::Waiter, reply: &Self::Reply);
    fn send_reply(self, reply: Self::Reply);

    #[cfg(any(target_arch = "wasm32", test))]
    fn blocks_background(&self) -> bool {
        self.is_still_current()
    }

    /// Whether later matching jobs may join this job while it is in flight.
    fn can_be_joined(&self) -> bool {
        true
    }
}

impl WorkerJob for ParametricPreviewJob {
    type Key = ();
    type Reply = ParametricPreviewResult;
    type Joint = ();
    type Waiter = ();

    fn epoch(&self) -> SessionEpoch {
        self.accepted.session_epoch
    }

    fn key(&self) -> Option<Self::Key> {
        None
    }

    fn can_be_joined(&self) -> bool {
        false
    }

    fn is_still_current(&self) -> bool {
        !self.reply.is_canceled()
    }

    fn supersedes(&self, _queued: &Self) -> bool {
        true
    }

    fn joint(&self) -> Self::Joint {}

    fn join(self, _joint: &Self::Joint) -> Option<Self::Waiter> {
        None
    }

    fn notify_waiter(_waiter: Self::Waiter, _reply: &Self::Reply) {}

    fn send_reply(self, reply: Self::Reply) {
        let _ = self.reply.send(reply);
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl WorkerJob for MechanicalRequestJob {
    type Key = (SnapshotToken, Scope);
    type Reply = Resolution;
    type Joint = ();
    type Waiter = oneshot::Sender<Resolution>;

    fn epoch(&self) -> SessionEpoch {
        self.accepted.session_epoch
    }

    fn key(&self) -> Option<Self::Key> {
        Some((self.accepted.token, self.scope.clone()))
    }

    fn is_still_current(&self) -> bool {
        !self.reply.is_canceled()
    }

    fn supersedes(&self, queued: &Self) -> bool {
        self.companion == queued.companion
    }

    fn blocks_background(&self) -> bool {
        true
    }

    fn joint(&self) -> Self::Joint {}

    fn join(self, _joint: &Self::Joint) -> Option<Self::Waiter> {
        Some(self.reply)
    }

    fn notify_waiter(waiter: Self::Waiter, reply: &Self::Reply) {
        let _ = waiter.send(reply.clone());
    }

    fn send_reply(self, reply: Self::Reply) {
        let _ = self.reply.send(reply);
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl WorkerJob for MechanicalLaneJob {
    type Key = MechanicalLaneKey;
    type Reply = MechanicalLaneReply;
    type Joint = ();
    type Waiter = oneshot::Sender<Resolution>;

    fn epoch(&self) -> SessionEpoch {
        match self {
            Self::Mechanical(job) => job.epoch(),
            Self::ParametricPreview(job) => job.accepted.session_epoch,
        }
    }

    fn key(&self) -> Option<Self::Key> {
        match self {
            Self::Mechanical(job) => Some(MechanicalLaneKey::Mechanical(
                job.accepted.token,
                job.scope.clone(),
            )),
            Self::ParametricPreview(_) => None,
        }
    }

    fn can_be_joined(&self) -> bool {
        matches!(self, Self::Mechanical(_))
    }

    fn is_still_current(&self) -> bool {
        match self {
            Self::Mechanical(job) => job.is_still_current(),
            Self::ParametricPreview(job) => !job.reply.is_canceled(),
        }
    }

    fn supersedes(&self, queued: &Self) -> bool {
        match (self, queued) {
            (Self::Mechanical(next), Self::Mechanical(old)) => next.supersedes(old),
            (Self::ParametricPreview(_), Self::ParametricPreview(_)) => true,
            _ => false,
        }
    }

    fn blocks_background(&self) -> bool {
        match self {
            Self::Mechanical(job) => job.blocks_background(),
            Self::ParametricPreview(job) => !job.reply.is_canceled(),
        }
    }

    fn joint(&self) -> Self::Joint {}

    fn join(self, _joint: &Self::Joint) -> Option<Self::Waiter> {
        match self {
            Self::Mechanical(job) => Some(job.reply),
            Self::ParametricPreview(_) => None,
        }
    }

    fn notify_waiter(waiter: Self::Waiter, reply: &Self::Reply) {
        if let MechanicalLaneReply::Mechanical(resolution) = reply {
            let _ = waiter.send(resolution.clone());
        }
    }

    fn send_reply(self, reply: Self::Reply) {
        match (self, reply) {
            (Self::Mechanical(job), MechanicalLaneReply::Mechanical(res)) => {
                let _ = job.reply.send(res);
            }
            (Self::ParametricPreview(job), MechanicalLaneReply::ParametricPreview(res)) => {
                let _ = job.reply.send(res);
            }
            _ => {}
        }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl WorkerJob for PreviewPcbJob {
    /// The cache key and whether the job builds prebuilt meshes.
    type Key = ([u8; 32], bool);
    type Reply = PreviewPcbResult;
    type Joint = EarlyPreviewWaiters;
    type Waiter = oneshot::Sender<PreviewPcbResult>;

    fn epoch(&self) -> SessionEpoch {
        self.accepted.session_epoch
    }

    fn key(&self) -> Option<Self::Key> {
        // A metadata-only prebuilt reply cannot satisfy a surfaces waiter, so
        // only jobs of the same kind join each other.
        self.cache_key.map(|key| (key, self.prebuilt))
    }

    fn can_be_joined(&self) -> bool {
        // Only prefetches (which have no per-caller staleness check) may be
        // joined, so a current foreground Case never inherits a stale job's
        // liveness check.
        self.is_current.is_none()
    }

    fn is_still_current(&self) -> bool {
        if self.prebuilt {
            // The Case reply receiver leaves when the Case gets its first message.
            // A prefetch stays useful after its waiter leaves: its meshes fill the
            // page-side cache that the next Case visit reads.
            return self.is_current.as_ref().is_none_or(|check| check());
        }
        !self.reply.is_canceled() && self.is_current.as_ref().is_none_or(|check| check())
    }

    fn supersedes(&self, queued: &Self) -> bool {
        // Layout and Case foreground requests can coexist. Keep the latest per caller.
        !queued.is_still_current() || (self.caller.is_some() && self.caller == queued.caller)
    }

    fn joint(&self) -> Self::Joint {
        self.early.clone()
    }

    fn join(self, joint: &Self::Joint) -> Option<Self::Waiter> {
        for waiter in self.early.0.borrow_mut().waiters.drain(..) {
            joint.add(waiter);
        }
        Some(self.reply)
    }

    fn notify_waiter(waiter: Self::Waiter, reply: &Self::Reply) {
        let _ = waiter.send(reply.clone());
    }

    fn send_reply(self, reply: Self::Reply) {
        let _ = self.reply.send(reply);
    }
}

struct PendingJobs<J> {
    foreground: VecDeque<J>,
    background: Option<J>,
}

impl<J: WorkerJob> PendingJobs<J> {
    #[cfg(any(target_arch = "wasm32", test))]
    fn has_foreground(&self) -> bool {
        self.foreground.iter().any(J::blocks_background)
    }

    fn pop_next(&mut self) -> Option<(bool, J)> {
        self.foreground
            .pop_front()
            .map(|job| (true, job))
            .or_else(|| self.background.take().map(|job| (false, job)))
    }

    fn retire_other_project(&mut self, epoch: Option<SessionEpoch>) {
        self.foreground.retain(|job| Some(job.epoch()) == epoch);
        self.background.take_if(|job| Some(job.epoch()) != epoch);
    }
}

/// Abort handle implemented by mechanical worker instances.
pub(crate) trait MechanicalWorkerPort {
    fn abort(&self);
}

#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
#[derive(Default)]
pub(crate) struct NativeTestMechanicalWorker;

#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
impl MechanicalWorkerPort for NativeTestMechanicalWorker {
    fn abort(&self) {}
}

struct WorkerSlot<W> {
    // Idle workers stay warm across project switches. The worker's own
    // PROPOSALS cache resets when (session_epoch, document.id) changes.
    in_flight_epoch: Option<SessionEpoch>,
    worker: Rc<W>,
}

struct InFlight<J: WorkerJob> {
    epoch: SessionEpoch,
    key: Option<J::Key>,
    foreground: bool,
    joint: J::Joint,
    joined: Vec<J::Waiter>,
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) struct WorkerLanes<W> {
    pub(crate) mechanical: WorkerLane<W, MechanicalLaneJob>,
    pub(crate) preview: WorkerLane<W, PreviewPcbJob>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl<W> Default for WorkerLanes<W> {
    fn default() -> Self {
        Self {
            mechanical: WorkerLane::default(),
            preview: WorkerLane::default(),
        }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl<W: MechanicalWorkerPort> WorkerLanes<W> {
    pub(crate) fn retire_other_project(&self, epoch: Option<SessionEpoch>) {
        self.mechanical.retire_other_project(epoch);
        self.preview.retire_other_project(epoch);
    }
}

/// Queues one kind of job onto a warm worker.
pub(crate) struct WorkerLane<W, J: WorkerJob> {
    pub(crate) running: Cell<bool>,
    in_flight: RefCell<Option<InFlight<J>>>,
    pending: RefCell<PendingJobs<J>>,
    worker: RefCell<Option<WorkerSlot<W>>>,
}

impl<W, J: WorkerJob> Default for WorkerLane<W, J> {
    fn default() -> Self {
        Self {
            running: Cell::new(false),
            in_flight: RefCell::new(None),
            pending: RefCell::new(PendingJobs {
                foreground: VecDeque::new(),
                background: None,
            }),
            worker: RefCell::new(None),
        }
    }
}

impl<W: MechanicalWorkerPort, J: WorkerJob> WorkerLane<W, J> {
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn in_flight_foreground(&self) -> bool {
        self.in_flight
            .borrow()
            .as_ref()
            .is_some_and(|active| active.foreground)
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn has_foreground(&self) -> bool {
        self.in_flight_foreground() || self.pending.borrow().has_foreground()
    }

    #[cfg(any(target_arch = "wasm32", test))]
    fn foreground_pending_or_active(
        &self,
        active: &Option<InFlight<J>>,
        pending: &PendingJobs<J>,
    ) -> bool {
        active.as_ref().is_some_and(|active| active.foreground) || pending.has_foreground()
    }

    #[cfg(not(any(target_arch = "wasm32", test)))]
    fn foreground_pending_or_active(
        &self,
        active: &Option<InFlight<J>>,
        pending: &PendingJobs<J>,
    ) -> bool {
        active.as_ref().is_some_and(|active| active.foreground) || !pending.foreground.is_empty()
    }

    pub(crate) fn submit(&self, foreground: bool, job: J) -> bool {
        let mut active = self.in_flight.borrow_mut();
        let mut pending = self.pending.borrow_mut();
        if let Some(active) = active.as_mut()
            && active.epoch == job.epoch()
            && active.key.is_some()
            && active.key == job.key()
        {
            if let Some(waiter) = job.join(&active.joint) {
                active.joined.push(waiter);
            }
            if foreground {
                active.foreground = true;
                pending.background = None;
            }
            return true;
        }

        if foreground {
            pending.background = None;
            pending.foreground.retain(|queued| !job.supersedes(queued));
            pending.foreground.push_back(job);
        } else {
            if self.foreground_pending_or_active(&active, &pending) {
                return false;
            }
            pending.background = Some(job);
        }
        true
    }

    pub(crate) async fn drain(&self, mut resolve: impl AsyncFnMut(&J, bool) -> J::Reply) {
        loop {
            let next = self.pending.borrow_mut().pop_next();
            let Some((foreground, job)) = next else {
                return;
            };
            if !job.is_still_current() {
                continue;
            }
            *self.in_flight.borrow_mut() = Some(InFlight {
                epoch: job.epoch(),
                key: job.can_be_joined().then(|| job.key()).flatten(),
                foreground,
                joint: job.joint(),
                joined: Vec::new(),
            });
            let result = resolve(&job, foreground).await;
            let active = self.in_flight.borrow_mut().take();
            if let Some(active) = active {
                for waiter in active.joined {
                    J::notify_waiter(waiter, &result);
                }
            }
            job.send_reply(result);
        }
    }

    pub(crate) fn retire_other_project(&self, epoch: Option<SessionEpoch>) {
        self.pending.borrow_mut().retire_other_project(epoch);
        self.in_flight
            .borrow_mut()
            .take_if(|active| Some(active.epoch) != epoch);
        if let Some(slot) = self.worker.borrow_mut().take_if(|slot| {
            slot.in_flight_epoch
                .is_some_and(|owner| Some(owner) != epoch)
        }) {
            slot.worker.abort();
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn has_worker(&self) -> bool {
        self.worker.borrow().is_some()
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn prewarm_worker(&self, spawn: impl FnOnce() -> Result<W, String>) {
        let mut slot = self.worker.borrow_mut();
        if slot.is_none()
            && let Ok(worker) = spawn()
        {
            *slot = Some(WorkerSlot {
                in_flight_epoch: None,
                worker: Rc::new(worker),
            });
        }
    }

    #[cfg(any(target_arch = "wasm32", test))]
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

    #[cfg(any(target_arch = "wasm32", test))]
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

    pub(crate) async fn resolve(
        &self,
        bytes: Vec<u8>,
        mut first: Option<Box<dyn FnOnce(ArrayBuffer)>>,
    ) -> Result<ArrayBuffer, String> {
        let (send, mut receive) = oneshot::channel();
        *self.reply.borrow_mut() = Some(send);
        let message = Closure::<dyn FnMut(MessageEvent)>::new({
            let reply = self.reply.clone();
            move |event: MessageEvent| {
                let response = event.data().dyn_into::<ArrayBuffer>().map_err(|data| {
                    data.as_string()
                        .unwrap_or_else(|| "Invalid mechanical worker reply".into())
                });
                let response = match (first.take(), response) {
                    (Some(first), Ok(buffer)) => {
                        first(buffer);
                        return;
                    }
                    (_, response) => response,
                };
                if let Some(send) = reply.borrow_mut().take() {
                    let _ = send.send(response);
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
