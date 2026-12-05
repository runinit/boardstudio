//! Cohesive internal state controllers owned by `Runtime`.
use super::*;
use boardstudio_application::Session;
use boardstudio_web_host::cad_jobs::CadBodyMesh;
use std::collections::VecDeque;

pub(super) struct StorageState {
    pub(super) persistence: RefCell<Rc<dyn DocumentPersistence>>,
    /// Storage lease guard; only the restoring constructor installs one.
    pub(super) storage_session: RefCell<Option<platform::StorageSession>>,
    pub(super) storage_initializing: Cell<bool>,
    pub(super) storage_error: RefCell<Option<String>>,
    pub(super) before_unload: RefCell<Option<platform::BeforeUnload>>,
    pub(super) open_sequence: Cell<u64>,
    pub(super) project_deletion_pending: Cell<bool>,
    pub(super) assets: RefCell<BTreeMap<String, Vec<u8>>>,
}

impl StorageState {
    pub(super) fn new(store: &DocumentStore, restore_active_project: bool) -> Self {
        Self {
            persistence: RefCell::new(Rc::new(store.clone())),
            storage_session: RefCell::default(),
            storage_initializing: Cell::new(restore_active_project),
            storage_error: RefCell::new(None),
            before_unload: RefCell::default(),
            open_sequence: Cell::new(0),
            project_deletion_pending: Cell::new(false),
            assets: RefCell::new(BTreeMap::new()),
        }
    }

    pub(super) fn begin_open(&self) -> Result<u64, String> {
        if self.storage_initializing.get() {
            return Err("Storage is still initializing; try again shortly.".into());
        }
        if self.project_deletion_pending.get() {
            return Err("A saved keyboard deletion is in progress.".into());
        }
        let seq = self
            .open_sequence
            .get()
            .checked_add(1)
            .ok_or("open identity exhausted")?;
        self.open_sequence.set(seq);
        Ok(seq)
    }

    pub(super) fn detach_before_unload(&mut self) {
        platform::detach_before_unload(self.before_unload.get_mut());
    }
}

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
    pub(super) fn close_slot<K>(slot: &RefCell<Option<(K, Rc<CadWorker>)>>) {
        if let Some((_, worker)) = slot.borrow_mut().take() {
            worker.close();
        }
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

    fn cancel_model_job(&self, job_id: &str) {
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

    fn close_case_workers(&self) {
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

    fn cancel_keycaps_preview(&self) {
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

/// Bounded MRU of completed keycap CAD previews, matched by scope location
/// and specs. Retaining up to four previews keeps `generation` stable across
/// intra-project `Case ↔ Keycaps` switches instead of thrashing one slot.
pub(super) const KEYCAPS_CAD_PREVIEW_CAPACITY: usize = 4;
/// Content-fingerprint memo capacity; cleared on `project_changed`.
pub(super) const KEYCAPS_FINGERPRINT_CAPACITY: usize = 8;
/// Keycap fit memo capacity; cleared on `project_changed`.
pub(super) const KEYCAPS_RESOLUTION_CAPACITY: usize = 8;

/// Memoized `keycaps_input_fingerprint` result. The `Weak` pins the accepted
/// document allocation against ABA while an entry lives; the token and scope
/// location keep revisions apart.
pub(super) struct KeycapsFingerprintEntry {
    pub(super) document: std::sync::Weak<ProjectDoc>,
    pub(super) token: SnapshotToken,
    pub(super) scope: Scope,
    pub(super) fingerprint: Option<[u8; 32]>,
}

/// Memoized `CoreEngine::resolve_keycaps` result. The `Weak` pins the
/// prepared Case assembly allocation against ABA while an entry lives; the
/// document identity, token, revision and location keep projects apart.
pub(super) struct KeycapsResolutionEntry {
    pub(super) document: std::sync::Weak<ProjectDoc>,
    pub(super) prepared: Option<Weak<PreparedCaseAssemblyIR>>,
    pub(super) token: SnapshotToken,
    pub(super) revision: u64,
    pub(super) scope: Scope,
    pub(super) physical_case: bool,
    pub(super) resolution: boardstudio_model::model::KeycapResolution,
}

pub(super) struct CachedCaseBodyMesh {
    pub(super) scope: Scope,
    pub(super) fingerprint: [u8; 32],
    pub(super) mesh: CadBodyMesh,
    pub(super) fast_preview: bool,
}

/// Worker-built Case board meshes with their surface-free preview metadata.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(super) struct CachedPrebuiltBoard {
    pub(super) key: [u8; 32],
    pub(super) preview: PcbPreview,
    pub(super) board: Rc<boardstudio_web_host::renderer_host::BoardMeshes>,
}

#[derive(Default)]
pub(super) struct PreviewState {
    pub(super) last_session_epoch: Cell<Option<boardstudio_application::SessionEpoch>>,
    pub(super) cad_scene: RefCell<Option<Rc<CadScene>>>,
    pub(super) case_body_mesh_cache: RefCell<VecDeque<CachedCaseBodyMesh>>,
    pub(super) cached_keycaps_cad_preview: RefCell<Vec<Rc<KeycapsCadPreview>>>,
    pub(super) keycaps_fingerprint_cache: RefCell<Vec<KeycapsFingerprintEntry>>,
    pub(super) keycaps_resolution_cache: RefCell<Vec<KeycapsResolutionEntry>>,
    pub(super) last_pcb_preview: RefCell<Option<([u8; 32], PcbPreview)>>,
    /// Content-fingerprinted like `last_pcb_preview`, so an idle prefetch serves
    /// the next Case visit without a worker round-trip.
    pub(super) last_prebuilt_board: RefCell<Option<CachedPrebuiltBoard>>,
    pub(super) native_case_preview: NativePreviewState,
    pub(super) case_model_delivery: ModelDeliveryAdapter,
    pub(super) native_model_delivery: RefCell<NativeModelDeliveryState>,
    pub(super) layout_preview: LayoutPreviewState,
    pub(super) layout_model_rows: RefCell<Option<(LayoutSourceIdentity, ModelDeliveryRows)>>,
    pub(super) native_model_jobs: RefCell<BTreeSet<String>>,
}

impl PreviewState {
    pub(super) fn cancel_native_jobs(&self, workers: &CadWorkerPool, pred: impl Fn(&str) -> bool) {
        let jobs: Vec<_> = self
            .native_model_jobs
            .borrow()
            .iter()
            .filter(|job| pred(job))
            .cloned()
            .collect();
        let mut pending = self.native_model_jobs.borrow_mut();
        for job in jobs {
            pending.remove(&job);
            workers.cancel_model_job(&job);
        }
    }

    pub(super) fn cancel_native_case_preview(&self, workers: &CadWorkerPool) {
        self.native_case_preview
            .retire_generation(self.native_case_preview.generation());
        *self.native_model_delivery.borrow_mut() = NativeModelDeliveryState::default();
        self.cancel_native_jobs(workers, |_| true);
    }

    pub(super) fn on_session_refresh(
        &self,
        scope_changed: bool,
        snapshot_changed: bool,
        workers: &CadWorkerPool,
        session: &RefCell<Session>,
        collision: &CollisionState,
    ) -> bool {
        // Closed sessions retain their last accepted document for the library.
        let (closed, epoch) = {
            let session = session.borrow();
            let model = session.read_model();
            (
                model.lifecycle == Lifecycle::Closed,
                model.accepted.as_ref().map(|a| a.session_epoch),
            )
        };
        let previous_epoch = self.last_session_epoch.get();
        let project_changed =
            closed || (previous_epoch.is_some() && epoch.is_some() && previous_epoch != epoch);
        self.last_session_epoch
            .set(if closed { None } else { epoch });
        let scope_changed = scope_changed || project_changed;
        let mut previews_changed = false;
        if scope_changed || snapshot_changed {
            let native_has_published = self.native_case_preview.published().is_some();
            if project_changed {
                workers.close_export_worker();
                if self.native_case_preview.is_stale(|_| false) {
                    self.cancel_native_case_preview(workers);
                    previews_changed = true;
                }
                self.last_pcb_preview.borrow_mut().take();
                self.last_prebuilt_board.borrow_mut().take();
            } else if scope_changed {
                // Intra-project scope switch (e.g. Split 42 Layout/Keycaps <-> Case):
                // cancel any pending prepare for the previous scope, but retain a
                // completed NativePreviewSnapshot + delivered models and the
                // content-fingerprinted `last_pcb_preview` and
                // `last_prebuilt_board` so switching between
                // Layout (`instance_id: None`) and an unflipped Case half reuses
                // the cached `PcbPreview` with zero `preview_pcb` rework.
                if !native_has_published && self.native_case_preview.is_stale(|_| false) {
                    self.cancel_native_case_preview(workers);
                    previews_changed = true;
                }
            } else {
                let has_native_owner = self.native_case_preview.with_owner(|_| ()).is_some();
                let need_pcb_fingerprint = has_native_owner
                    || self.last_pcb_preview.borrow().is_some()
                    || self.last_prebuilt_board.borrow().is_some();
                let accepted = need_pcb_fingerprint.then(|| {
                    let session = session.borrow();
                    (session.scope(), session.read_model().accepted.clone())
                });
                let current_fp = accepted.as_ref().and_then(|(scope, accepted)| {
                    let scope = scope.as_ref()?;
                    let accepted = accepted.as_ref()?;
                    crate::case_preview::pcb_preview_fingerprint(accepted, scope)
                });
                if self
                    .native_case_preview
                    .is_stale(|owner| current_fp == Some(owner.content_fingerprint))
                {
                    self.cancel_native_case_preview(workers);
                    previews_changed = true;
                }
                let stale = |fingerprint: &[u8; 32]| {
                    current_fp
                        .as_ref()
                        .is_none_or(|current| fingerprint != current)
                };
                self.last_pcb_preview
                    .borrow_mut()
                    .take_if(|(fingerprint, _)| stale(fingerprint));
                self.last_prebuilt_board
                    .borrow_mut()
                    .take_if(|cached| stale(&cached.key));
            }
            if self.layout_preview.is_stale(|owner| {
                !closed
                    && session
                        .borrow()
                        .snapshot_is_current(owner.snapshot_token, &owner.scope)
            }) {
                self.layout_preview.retire();
                self.layout_model_rows.borrow_mut().take();
                previews_changed = true;
            }
        }
        if project_changed {
            self.case_model_delivery.clear();
            workers.cancel_keycaps_preview();
            self.cached_keycaps_cad_preview.borrow_mut().clear();
            self.keycaps_fingerprint_cache.borrow_mut().clear();
            self.keycaps_resolution_cache.borrow_mut().clear();
            CadWorkerPool::close_slot(&workers.keycaps_preview_worker);
            previews_changed |= self.cad_scene.borrow_mut().take().is_some();
            self.case_body_mesh_cache.borrow_mut().clear();
            workers.close_case_workers();
            // Project-scoped host caches must not leak into the next project:
            // evict the physical fingerprint, captured case inputs, effective
            // inputs, resolved mechanical assemblies and live clearance
            // snapshots (failures included) and generated collision analyses.
            collision.generated_analysis_cache.borrow_mut().clear();
            collision.generated_analysis_prepared.borrow_mut().clear();
            crate::case_generation_lifecycle::clear_physical_fingerprint_cache();
            crate::captured_case::clear_captured_case_caches();
        } else if scope_changed {
            // Cancel only an in-flight keycap preview request; retain the warm
            // keycap worker, keycap mesh cache, Case exact CadScene, and Case
            // preview worker pool across intra-project tab/half switches.
            workers.cancel_keycaps_preview();
        }
        previews_changed
    }
}

pub(super) struct ActiveGuard(Rc<Cell<bool>>);

impl Default for ActiveGuard {
    fn default() -> Self {
        Self(Rc::new(Cell::new(true)))
    }
}

#[derive(Default)]
pub(super) struct CollisionState {
    // Tight preparation must not consume the separate missing-evidence retry.
    pub(super) vendor_refinement: ModelDeliveryAdapter,
    pub(super) generated_analysis_cache: RefCell<BTreeMap<String, Rc<CadGeneratedAnalysis>>>,
    pub(super) generated_analysis_prepared: RefCell<BTreeMap<String, PreparedCaseAssemblyIR>>,
    pub(super) generated_analysis_pending: RefCell<BTreeMap<String, PendingGeneratedAnalysis>>,
    pub(super) batch: Cell<u64>,
    pub(super) alive: RefCell<ActiveGuard>,
    pub(super) generated_attempts: RefCell<BTreeSet<String>>,
}

impl CollisionState {
    pub(super) fn cancel(&self, previews: &PreviewState, workers: &CadWorkerPool) {
        self.alive.borrow().0.set(false);
        *self.alive.borrow_mut() = ActiveGuard::default();
        self.batch.set(self.batch.get().saturating_add(1));
        self.generated_attempts.borrow_mut().clear();
        previews.cancel_native_jobs(workers, |job| {
            [
                "case-model-collision-",
                "case-model-analysis-",
                "case-model-refine-step-",
                "case-model-evidence-step-",
            ]
            .iter()
            .any(|p| job.starts_with(p))
        });
    }

    pub(super) fn current_guard(&self, is_current: Rc<dyn Fn() -> bool>) -> Rc<dyn Fn() -> bool> {
        let alive = self.alive.borrow().0.clone();
        Rc::new(move || alive.get() && is_current())
    }

    pub(super) fn prepare_generated_retry(&self, key: &str) -> Result<(), String> {
        if self.generated_attempts.borrow_mut().insert(key.to_owned()) {
            self.generated_analysis_cache.borrow_mut().remove(key);
            return Ok(());
        }
        if !self.generated_analysis_cache.borrow().contains_key(key)
            && !self.generated_analysis_pending.borrow().contains_key(key)
        {
            return Err("generated evidence preparation already failed in this batch".into());
        }
        Ok(())
    }

    pub(super) fn join_or_retire_pending(
        &self,
        cache_key: &str,
    ) -> Option<futures_channel::oneshot::Receiver<GeneratedAnalysisResult>> {
        let mut pending = self.generated_analysis_pending.borrow_mut();
        if pending
            .get(cache_key)
            .is_some_and(|entry| entry.batch != self.batch.get())
            && let Some(old) = pending.remove(cache_key)
        {
            for waiter in old.waiters {
                let _ = waiter.send(Err("generated analysis batch was retired".into()));
            }
        }
        pending.get_mut(cache_key).map(|entry| {
            let (sender, receiver) = futures_channel::oneshot::channel();
            entry.waiters.push(sender);
            receiver
        })
    }

    pub(super) fn settle_pending(
        &self,
        cache_key: String,
        task_id: &str,
        result: GeneratedAnalysisResult,
    ) -> GeneratedAnalysisResult {
        let mut map = self.generated_analysis_pending.borrow_mut();
        let pending = map
            .remove(&cache_key)
            .ok_or("generated task lost settlement authority")?;
        if pending.task != task_id {
            map.insert(cache_key, pending);
            return Err("generated task was superseded before settlement".into());
        }
        for waiter in pending.waiters {
            let _ = waiter.send(result.clone());
        }
        result
    }

    pub(super) fn store_analysis(
        &self,
        cache_key: String,
        revision: u64,
        body: &PreparedCaseIR,
        analysis: Rc<CadGeneratedAnalysis>,
    ) {
        let mut cache = self.generated_analysis_cache.borrow_mut();
        let bytes = |asset: &CadGeneratedAnalysis| {
            asset.surface_positions_mm_f64.len() * 8
                + asset.triangle_face_occurrence_indices.len() * 4
        };
        if cache.len() >= 64
            || cache.values().map(|asset| bytes(asset)).sum::<usize>() + bytes(&analysis)
                > 64 * 1024 * 1024
        {
            cache.clear();
            self.generated_analysis_prepared.borrow_mut().clear();
        }
        self.generated_analysis_prepared.borrow_mut().insert(
            analysis.geometry_identity.clone(),
            PreparedCaseAssemblyIR {
                revision,
                bodies: vec![body.clone()],
            },
        );
        cache.insert(cache_key, analysis);
    }
}
