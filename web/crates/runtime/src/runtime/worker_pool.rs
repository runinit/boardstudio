//! CAD worker reuse, scheduling and job guards owned by the runtime.
use super::{ExportState, new_cad_worker};
use crate::platform::{self, CadWorker};
use boardstudio_application::{JobId, OperationId, Scope};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    future::Future,
    rc::Rc,
};

type CasePreviewSlots = Vec<Option<Rc<CadWorker>>>;

/// Calibrated default CAD worker startup cost (ms) from Phase 1/2 release measurements,
/// updated from `CadWorker::take_ready_timing()` once observed.
pub(super) const DEFAULT_CAD_WORKER_STARTUP_MS: f64 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorkerSlotState {
    Ready,
    Warming,
    Cold,
}

const EXPORT_WORKER_IDLE_TIMEOUT_MS: u32 = 60_000;
const MAX_EXPORT_WORKERS: usize = 3;
const EXPORT_CANCELLED_RETRY_MESSAGE: &str = "Export cancelled; please retry.";

enum ExportWaitOutcome {
    Acquired,
    Cancelled(&'static str),
}

struct ExportWaiter {
    operation_id: OperationId,
    tx: futures_channel::oneshot::Sender<ExportWaitOutcome>,
}

const HELPER_BACKOFF_WARNING: &str = "Parallel CAD export helper worker failed to start; falling back to remaining workers for this project.";

#[derive(Default)]
struct ExportWorkerSlot {
    worker: Option<Rc<CadWorker>>,
    helpers: Vec<Option<Rc<CadWorker>>>,
    helpers_backoff: bool,
    active: Option<OperationId>,
    active_cancel_reason: Option<&'static str>,
    waiters: VecDeque<ExportWaiter>,
    idle_generation: u64,
    idle_timer: Option<platform::IdleTimer>,
    visibility_guard: Option<platform::VisibilityListener>,
}

impl ExportWorkerSlot {
    fn set_helpers_backoff(&mut self) {
        if !self.helpers_backoff {
            self.helpers_backoff = true;
            platform::warn(HELPER_BACKOFF_WARNING);
        }
    }

    fn has_any_worker(&self) -> bool {
        self.worker.is_some() || self.helpers.iter().any(Option::is_some)
    }

    fn any_worker_closed(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| w.is_closed())
            || self
                .helpers
                .iter()
                .flatten()
                .any(|helper| helper.is_closed())
    }

    fn close_idle_workers(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.close();
        }
        for helper in self.helpers.drain(..).flatten() {
            helper.close();
        }
        self.idle_timer = None;
        self.visibility_guard = None;
        self.idle_generation = self.idle_generation.wrapping_add(1);
    }

    fn close_if_idle(&mut self) {
        if self.active.is_none() && self.waiters.is_empty() {
            self.close_idle_workers();
        }
    }

    fn close_if_idle_generation(&mut self, generation: u64) {
        if self.idle_generation == generation {
            self.close_if_idle();
        }
    }

    fn close_and_fail_waiters(&mut self, reason: &'static str) {
        if self.active.is_some() {
            self.active_cancel_reason = Some(reason);
        }
        self.close_idle_workers();
        while let Some(waiter) = self.waiters.pop_front() {
            let _ = waiter.tx.send(ExportWaitOutcome::Cancelled(reason));
        }
    }
}

#[derive(Default)]
pub(super) struct CadWorkerPool {
    case_preview_pool: RefCell<Option<(Scope, CasePreviewSlots)>>,
    observed_cad_startup_ms: Cell<Option<f64>>,
    model_worker: RefCell<Option<(Scope, Rc<CadWorker>)>>,
    pub(super) cad_jobs: RefCell<BTreeMap<JobId, Rc<Cell<bool>>>>,
    keycaps_preview_generation: Cell<u64>,
    active_keycaps_preview: Cell<Option<u64>>,
    dispatched_keycaps_preview: Cell<Option<u64>>,
    keycaps_preview_worker: RefCell<Option<(Scope, Rc<CadWorker>)>>,
    export_slot: Rc<RefCell<ExportWorkerSlot>>,
    pub(super) latest_firmware_export: Cell<Option<OperationId>>,
    pub(super) exports: RefCell<BTreeMap<OperationId, ExportState>>,
}

impl CadWorkerPool {
    fn close_slot<K>(slot: &RefCell<Option<(K, Rc<CadWorker>)>>) {
        if let Some((_, worker)) = slot.borrow_mut().take() {
            worker.close();
        }
    }

    pub(super) fn close_keycaps_preview_worker(&self) {
        Self::close_slot(&self.keycaps_preview_worker);
    }

    pub(super) fn case_preview_slot_states(&self, scope: &Scope) -> Vec<WorkerSlotState> {
        let pool = self.case_preview_pool.borrow();
        match pool
            .as_ref()
            .filter(|(current, _)| current.same_location(scope))
        {
            Some((_, slots)) => slots
                .iter()
                .map(|slot| match slot.as_ref().filter(|w| !w.is_closed()) {
                    Some(worker) if worker.is_ready() => WorkerSlotState::Ready,
                    Some(_) => WorkerSlotState::Warming,
                    None => WorkerSlotState::Cold,
                })
                .collect(),
            None => vec![WorkerSlotState::Cold; platform::cad_pool_size()],
        }
    }

    pub(super) fn observed_cad_startup_ms(&self) -> f64 {
        self.observed_cad_startup_ms
            .get()
            .unwrap_or(DEFAULT_CAD_WORKER_STARTUP_MS)
    }

    pub(super) fn record_cad_startup_ms(&self, duration_ms: f64) {
        if duration_ms.is_finite() && duration_ms > 0.0 {
            let clamped = duration_ms.clamp(5.0, 500.0);
            let next = match self.observed_cad_startup_ms.get() {
                Some(prev) => prev * 0.5 + clamped * 0.5,
                None => clamped,
            };
            self.observed_cad_startup_ms.set(Some(next));
        }
    }

    #[cfg(any(target_arch = "wasm32", all(test, not(target_arch = "wasm32"))))]
    pub(super) fn has_prewarmed_case_preview_worker(&self, scope: &Scope) -> bool {
        self.case_preview_pool
            .borrow()
            .as_ref()
            .filter(|(current, _)| current.same_location(scope))
            .and_then(|(_, slots)| slots.first())
            .and_then(Option::as_ref)
            .is_some_and(|worker| !worker.is_closed())
    }

    #[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
    pub(super) fn prewarm_case_preview_worker(&self, scope: &Scope) {
        if self
            .case_preview_pool
            .borrow()
            .as_ref()
            .is_some_and(|(current, _)| !current.same_location(scope))
        {
            return;
        }
        let _ = self.case_preview_worker(scope, 0);
    }

    /// Return the primary only while there is a vacant helper slot at this
    /// location. An idle prewarm must never replace a different scope's pool.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn case_preview_helper_primary(&self, scope: &Scope) -> Option<Rc<CadWorker>> {
        let pool = self.case_preview_pool.borrow();
        let (current, slots) = pool.as_ref()?;
        if !current.same_location(scope)
            || slots
                .get(1)?
                .as_ref()
                .is_some_and(|worker| !worker.is_closed())
        {
            return None;
        }
        slots
            .first()?
            .as_ref()
            .filter(|worker| !worker.is_closed())
            .cloned()
    }

    pub(super) fn case_preview_worker(
        &self,
        scope: &Scope,
        index: usize,
    ) -> Result<Rc<CadWorker>, String> {
        if self
            .case_preview_pool
            .borrow()
            .as_ref()
            .is_some_and(|(current, _)| !current.same_location(scope))
        {
            self.close_case_preview_pool();
        }
        let mut pool = self.case_preview_pool.borrow_mut();
        let (stored, slots) =
            pool.get_or_insert_with(|| (scope.clone(), vec![None; platform::cad_pool_size()]));
        // Rebind the visit epoch so the next capacity check sees the current
        // tab/half; the workers themselves stay warm across `scope_epoch` bumps.
        stored.scope_epoch = scope.scope_epoch;
        let slot = slots
            .get_mut(index)
            .ok_or("invalid Case preview worker slot")?;
        if let Some(worker) = slot.as_ref().filter(|worker| !worker.is_closed()) {
            return Ok(worker.clone());
        }
        let worker = new_cad_worker()?;
        *slot = Some(worker.clone());
        Ok(worker)
    }

    pub(super) fn model_worker(&self, scope: &Scope) -> Result<Rc<CadWorker>, String> {
        Self::warm_worker(&self.model_worker, scope)
    }

    pub(super) fn keycaps_preview_worker(&self, scope: &Scope) -> Result<Rc<CadWorker>, String> {
        Self::warm_worker(&self.keycaps_preview_worker, scope)
    }

    fn warm_worker(
        slot: &RefCell<Option<(Scope, Rc<CadWorker>)>>,
        scope: &Scope,
    ) -> Result<Rc<CadWorker>, String> {
        crate::model_delivery::reuse_scope_worker_slot(
            slot,
            scope,
            |worker| !worker.is_closed(),
            || {
                Self::close_slot(slot);
                new_cad_worker()
            },
        )
    }

    pub(super) fn cancel_case_job(&self, job_id: &str) {
        if let Some((_, slots)) = self.case_preview_pool.borrow().as_ref() {
            for worker in slots.iter().flatten().filter(|worker| !worker.is_closed()) {
                let _ = worker.cancel(job_id);
            }
        }
    }

    pub(super) fn cancel_model_job(&self, job_id: &str) {
        if let Some((_, worker)) = self.model_worker.borrow().as_ref() {
            let _ = worker.cancel(job_id);
        }
    }

    fn close_case_preview_pool(&self) {
        if let Some((_, slots)) = self.case_preview_pool.borrow_mut().take() {
            for worker in slots.into_iter().flatten() {
                worker.close();
            }
        }
    }

    pub(super) fn close_case_workers(&self) {
        self.close_case_preview_pool();
        Self::close_slot(&self.model_worker);
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn inject_case_worker(&self, scope: &Scope, worker: Rc<CadWorker>) {
        self.inject_case_pool(scope, vec![worker]);
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn inject_case_pool(&self, scope: &Scope, workers: Vec<Rc<CadWorker>>) {
        assert!((1..=3).contains(&workers.len()));
        self.close_case_preview_pool();
        *self.case_preview_pool.borrow_mut() =
            Some((scope.clone(), workers.into_iter().map(Some).collect()));
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn inject_model_worker(&self, scope: &Scope, worker: Rc<CadWorker>) {
        Self::close_slot(&self.model_worker);
        *self.model_worker.borrow_mut() = Some((scope.clone(), worker));
    }

    pub(super) fn cancel_generation_job(&self, job_id: JobId) {
        if let Some(cancelled) = self.cad_jobs.borrow_mut().remove(&job_id) {
            cancelled.set(true);
        }
        // Retain valid same-scope cache updates; the worker yields between bodies.
        // Scope replacement and close still terminate the departing worker.
        self.cancel_case_job(&format!("case-{}", job_id.0));
    }

    pub(super) fn begin_keycaps_preview(&self) -> Result<KeycapsPreviewJob<'_>, String> {
        let generation = self
            .keycaps_preview_generation
            .get()
            .checked_add(1)
            .ok_or("Keycap CAD preview identity exhausted")?;
        self.cancel_keycaps_preview();
        self.keycaps_preview_generation.set(generation);
        self.active_keycaps_preview.set(Some(generation));
        Ok(KeycapsPreviewJob {
            pool: self,
            generation,
        })
    }

    pub(super) fn cancel_keycaps_preview(&self) {
        self.cancel_keycaps_preview_with(CadWorker::cancel);
    }

    pub(super) fn cancel_keycaps_preview_with<E>(
        &self,
        cancel: impl FnOnce(&CadWorker, &str) -> Result<(), E>,
    ) {
        let active = self.active_keycaps_preview.take();
        let dispatched = self.dispatched_keycaps_preview.take();
        if let Some(generation) = active.filter(|_| active == dispatched) {
            let worker = self
                .keycaps_preview_worker
                .borrow()
                .as_ref()
                .map(|(_, worker)| worker.clone());
            if let Some(worker) = worker {
                if !worker.is_closed() && cancel(&worker, &keycaps_job_id(generation)).is_err() {
                    worker.close();
                }
                self.retire_failed_keycaps_worker(&worker);
            }
        }
    }

    pub(super) fn retire_failed_keycaps_worker(&self, failed: &Rc<CadWorker>) {
        if failed.is_closed() {
            self.keycaps_preview_worker
                .borrow_mut()
                .take_if(|(_, worker)| Rc::ptr_eq(worker, failed));
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn inject_keycaps_preview_worker(&self, scope: Scope, worker: Rc<CadWorker>) {
        *self.keycaps_preview_worker.borrow_mut() = Some((scope, worker));
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn keycaps_preview_worker_retired_for_test(&self) -> bool {
        self.keycaps_preview_worker.borrow().is_none()
    }

    pub(super) async fn acquire_export_slot(
        &self,
        operation_id: OperationId,
    ) -> Result<ExportSlotGuard<'_>, String> {
        let rx = {
            let mut slot = self.export_slot.borrow_mut();
            if slot.active.is_none() {
                slot.active = Some(operation_id);
                slot.active_cancel_reason = None;
                slot.idle_timer = None;
                slot.idle_generation = slot.idle_generation.wrapping_add(1);
                return Ok(ExportSlotGuard::new(self, operation_id));
            }
            let (tx, rx) = futures_channel::oneshot::channel();
            slot.waiters.push_back(ExportWaiter { operation_id, tx });
            rx
        };
        let guard = ExportSlotGuard::new(self, operation_id);
        match rx.await {
            Ok(ExportWaitOutcome::Acquired) => Ok(guard),
            Ok(ExportWaitOutcome::Cancelled(reason)) => Err(reason.to_owned()),
            Err(_) => Err(EXPORT_CANCELLED_RETRY_MESSAGE.to_owned()),
        }
    }

    pub(super) fn get_or_create_export_workers(
        &self,
        desired_count: usize,
        mut create: impl FnMut() -> Result<Rc<CadWorker>, String>,
    ) -> Result<Vec<Rc<CadWorker>>, String> {
        let desired_count = desired_count.clamp(1, MAX_EXPORT_WORKERS);
        let mut slot = self.export_slot.borrow_mut();
        let mut workers = Vec::with_capacity(desired_count);

        let primary = match slot.worker.as_ref().filter(|worker| !worker.is_closed()) {
            Some(worker) => worker.clone(),
            None => {
                slot.worker = None;
                match create() {
                    Ok(worker) => {
                        slot.worker = Some(worker.clone());
                        worker
                    }
                    Err(error) => {
                        slot.close_idle_workers();
                        return Err(error);
                    }
                }
            }
        };
        workers.push(primary);

        let helper_slots = desired_count - 1;
        if slot.helpers.len() < helper_slots {
            slot.helpers.resize_with(helper_slots, || None);
        }
        let mut any_helper_create_failed = false;
        for index in 0..helper_slots {
            if let Some(worker) = slot.helpers[index]
                .as_ref()
                .filter(|worker| !worker.is_closed())
            {
                workers.push(worker.clone());
                continue;
            }
            slot.helpers[index] = None;
            if slot.helpers_backoff {
                continue;
            }
            if let Ok(worker) = create() {
                slot.helpers[index] = Some(worker.clone());
                workers.push(worker);
            } else {
                any_helper_create_failed = true;
            }
        }
        if any_helper_create_failed {
            slot.set_helpers_backoff();
        }

        if slot.visibility_guard.is_none() {
            let weak = Rc::downgrade(&self.export_slot);
            slot.visibility_guard = platform::attach_visibility_hidden_listener(move || {
                if let Some(slot_rc) = weak.upgrade() {
                    slot_rc.borrow_mut().close_if_idle();
                }
            });
        }
        Ok(workers)
    }

    pub(super) fn release_export_slot(
        &self,
        operation_id: OperationId,
        evict_workers: bool,
    ) -> Option<&'static str> {
        let mut slot = self.export_slot.borrow_mut();
        if slot.active != Some(operation_id) {
            return None;
        }
        let cancel_reason = slot.active_cancel_reason.take();
        if evict_workers || slot.any_worker_closed() {
            slot.close_idle_workers();
        }
        slot.active = None;
        while let Some(waiter) = slot.waiters.pop_front() {
            if waiter.tx.send(ExportWaitOutcome::Acquired).is_ok() {
                slot.active = Some(waiter.operation_id);
                return cancel_reason;
            }
        }
        if platform::is_document_hidden() {
            slot.close_idle_workers();
        } else if slot.has_any_worker() {
            // Retained primary and idle helper workers remain warm until the 60 s idle timer.
            slot.idle_generation = slot.idle_generation.wrapping_add(1);
            let generation = slot.idle_generation;
            let weak = Rc::downgrade(&self.export_slot);
            slot.idle_timer =
                platform::start_idle_timer(EXPORT_WORKER_IDLE_TIMEOUT_MS, move || {
                    if let Some(slot_rc) = weak.upgrade() {
                        slot_rc.borrow_mut().close_if_idle_generation(generation);
                    }
                });
        }
        cancel_reason
    }

    pub(super) fn close_failed_export_helpers(
        &self,
        failed: &[Rc<CadWorker>],
        unready: &[Rc<CadWorker>],
    ) {
        if failed.is_empty() && unready.is_empty() {
            return;
        }
        let mut slot = self.export_slot.borrow_mut();
        for helper in failed.iter().chain(unready) {
            helper.close();
            for entry in &mut slot.helpers {
                if entry
                    .as_ref()
                    .is_some_and(|existing| Rc::ptr_eq(existing, helper))
                {
                    *entry = None;
                }
            }
        }
        slot.set_helpers_backoff();
    }

    pub(super) fn close_export_worker(&self) {
        let mut slot = self.export_slot.borrow_mut();
        slot.helpers_backoff = false;
        slot.close_and_fail_waiters(EXPORT_CANCELLED_RETRY_MESSAGE);
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn retained_export_worker(&self) -> Option<Rc<CadWorker>> {
        self.export_slot.borrow().worker.clone()
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn retained_export_helpers(&self) -> Vec<Rc<CadWorker>> {
        self.export_slot
            .borrow()
            .helpers
            .iter()
            .flatten()
            .cloned()
            .collect()
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn retained_export_helper_count(&self) -> usize {
        self.export_slot
            .borrow()
            .helpers
            .iter()
            .flatten()
            .filter(|worker| !worker.is_closed())
            .count()
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn export_idle_generation_for_test(&self) -> u64 {
        self.export_slot.borrow().idle_generation
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn trigger_export_idle_timer_for_test(&self, generation: u64) {
        self.export_slot
            .borrow_mut()
            .close_if_idle_generation(generation);
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn trigger_export_visibility_hidden_for_test(&self) {
        self.export_slot.borrow_mut().close_if_idle();
    }

    pub(super) fn cancel_export(&self, operation_id: OperationId) {
        self.exports.borrow_mut().remove(&operation_id);
        let mut slot = self.export_slot.borrow_mut();
        if slot.active == Some(operation_id) {
            slot.close_and_fail_waiters(EXPORT_CANCELLED_RETRY_MESSAGE);
        } else if let Some(pos) = slot
            .waiters
            .iter()
            .position(|waiter| waiter.operation_id == operation_id)
            && let Some(waiter) = slot.waiters.remove(pos)
        {
            let _ = waiter
                .tx
                .send(ExportWaitOutcome::Cancelled(EXPORT_CANCELLED_RETRY_MESSAGE));
        }
    }

    pub(super) fn close_all(&self) {
        self.cancel_keycaps_preview();
        Self::close_slot(&self.keycaps_preview_worker);
        self.close_case_workers();
        self.close_export_worker();
    }
}

pub(super) struct ExportSlotGuard<'a> {
    workers: &'a CadWorkerPool,
    operation: OperationId,
    pub(super) has_workers: bool,
    pub(super) evict_worker: bool,
    released: bool,
}

impl<'a> ExportSlotGuard<'a> {
    fn new(workers: &'a CadWorkerPool, operation: OperationId) -> Self {
        Self {
            workers,
            operation,
            has_workers: false,
            evict_worker: false,
            released: false,
        }
    }

    pub(super) fn release(mut self) -> Option<&'static str> {
        self.released = true;
        self.workers
            .release_export_slot(self.operation, self.evict_worker)
    }
}

impl Drop for ExportSlotGuard<'_> {
    fn drop(&mut self) {
        if !self.released {
            let evict = self.evict_worker || self.has_workers;
            let _ = self.workers.release_export_slot(self.operation, evict);
        }
    }
}

fn keycaps_job_id(generation: u64) -> String {
    format!("keycaps-preview-job-{generation}")
}

/// Dropping the caller's future cancels only the job it still owns.
pub(super) struct KeycapsPreviewJob<'a> {
    pool: &'a CadWorkerPool,
    pub(super) generation: u64,
}

impl KeycapsPreviewJob<'_> {
    pub(super) fn id(&self) -> String {
        keycaps_job_id(self.generation)
    }

    pub(super) fn is_current(&self) -> bool {
        self.pool.active_keycaps_preview.get() == Some(self.generation)
    }

    pub(super) async fn dispatch_when_ready<E: ToString>(
        &self,
        ready: impl Future<Output = Result<(), E>>,
    ) -> Result<(), String> {
        ready.await.map_err(|error| error.to_string())?;
        if !self.is_current() {
            return Err("Keycap CAD preview was cancelled or superseded.".into());
        }
        self.pool
            .dispatched_keycaps_preview
            .set(Some(self.generation));
        Ok(())
    }

    pub(super) fn finish(self) -> Result<(), String> {
        if !self.is_current() {
            return Err("Keycap CAD preview was cancelled or superseded.".into());
        }
        self.pool.active_keycaps_preview.set(None);
        self.pool.dispatched_keycaps_preview.set(None);
        Ok(())
    }
}

impl Drop for KeycapsPreviewJob<'_> {
    fn drop(&mut self) {
        if self.is_current() {
            self.pool.cancel_keycaps_preview();
        }
    }
}
