//! Cohesive internal state controllers owned by `Runtime`.
use super::*;
use boardstudio_application::Session;

pub(super) struct StorageState {
    pub(super) persistence: RefCell<Rc<dyn DocumentPersistence>>,
    pub(super) storage_session: RefCell<Option<StorageSession>>,
    pub(super) storage_initializing: Cell<bool>,
    pub(super) storage_error: RefCell<Option<String>>,
    pub(super) before_unload: RefCell<Option<BeforeUnloadClosure>>,
    pub(super) open_sequence: Cell<u64>,
    pub(super) project_deletion_pending: Cell<bool>,
    pub(super) project_deletion_open: Cell<Option<OperationId>>,
    pub(super) assets: RefCell<BTreeMap<String, Vec<u8>>>,
}

impl StorageState {
    pub(super) fn new(store: &BrowserStore, restore_active_project: bool) -> Self {
        Self {
            persistence: RefCell::new(Rc::new(store.clone())),
            storage_session: RefCell::default(),
            storage_initializing: Cell::new(restore_active_project),
            storage_error: RefCell::new(None),
            before_unload: RefCell::default(),
            open_sequence: Cell::new(0),
            project_deletion_pending: Cell::new(false),
            project_deletion_open: Cell::new(None),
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

    pub(super) fn allow_open_event(&self, event: &Event) -> bool {
        let Event::Open { operation_id, .. } = event else {
            return true;
        };
        if !self.project_deletion_pending.get() {
            return true;
        }
        let allowed = self.project_deletion_open.get() == Some(*operation_id);
        if allowed {
            self.project_deletion_open.set(None);
        }
        allowed
    }

    pub(super) fn detach_before_unload(&mut self) {
        if let Some(listener) = self.before_unload.get_mut().take()
            && let Some(window) = web_sys::window()
        {
            let _ = window.remove_event_listener_with_callback(
                "beforeunload",
                listener.as_ref().unchecked_ref(),
            );
        }
    }
}

#[derive(Default)]
pub(super) struct CadWorkerPool {
    pub(super) cad_worker: RefCell<Option<(Scope, Rc<CadWorker>)>>,
    pub(super) cad_jobs: RefCell<BTreeMap<JobId, Rc<Cell<bool>>>>,
    pub(super) keycaps_preview_generation: Cell<u64>,
    pub(super) keycaps_preview_worker: RefCell<Option<(u64, Rc<CadWorker>)>>,
    pub(super) export_workers: RefCell<BTreeMap<OperationId, Rc<CadWorker>>>,
    pub(super) latest_firmware_export: Cell<Option<OperationId>>,
    pub(super) exports: RefCell<BTreeMap<OperationId, ExportState>>,
}

impl CadWorkerPool {
    pub(super) fn close_slot<K>(slot: &RefCell<Option<(K, Rc<CadWorker>)>>) {
        if let Some((_, worker)) = slot.borrow_mut().take() {
            worker.close();
        }
    }

    pub(super) fn case_worker(
        &self,
        scope: &Scope,
        close_replaced: bool,
    ) -> Result<Rc<CadWorker>, String> {
        crate::model_delivery::reuse_worker_slot(
            &self.cad_worker,
            scope,
            |worker| !worker.is_closed(),
            || {
                // A replaced gesture worker must cancel its in-flight requests immediately.
                if close_replaced {
                    Self::close_slot(&self.cad_worker);
                }
                new_cad_worker()
            },
        )
    }

    pub(super) fn cancel_case_job(&self, job_id: &str) {
        if let Some((_, worker)) = self.cad_worker.borrow().as_ref() {
            let _ = worker.cancel(job_id);
        }
    }

    pub(super) fn cancel_generation_job(&self, job_id: JobId) {
        if let Some(cancelled) = self.cad_jobs.borrow_mut().remove(&job_id) {
            cancelled.set(true);
        }
        // Retain valid same-scope cache updates; the worker yields between bodies.
        // Scope replacement and close still terminate the departing worker.
        self.cancel_case_job(&format!("case-{}", job_id.0));
    }

    pub(super) fn cancel_keycaps_preview(&self) {
        let next = self.keycaps_preview_generation.get().saturating_add(1);
        self.keycaps_preview_generation.set(next);
        Self::close_slot(&self.keycaps_preview_worker);
    }

    pub(super) fn cancel_export(&self, operation_id: OperationId) {
        self.exports.borrow_mut().remove(&operation_id);
        if let Some(worker) = self.export_workers.borrow_mut().remove(&operation_id) {
            worker.close();
        }
    }

    pub(super) fn close_all(&self) {
        Self::close_slot(&self.keycaps_preview_worker);
        Self::close_slot(&self.cad_worker);
        for (_, worker) in std::mem::take(&mut *self.export_workers.borrow_mut()) {
            worker.close();
        }
    }
}

#[derive(Default)]
pub(super) struct PreviewState {
    pub(super) cad_scene: RefCell<Option<Rc<CadScene>>>,
    pub(super) case_gesture_preview: RefCell<CaseGesturePreviewState>,
    pub(super) case_gesture_preview_job: RefCell<Option<(CaseGesturePreviewOwner, String)>>,
    pub(super) native_case_preview: NativePreviewState,
    pub(super) case_model_delivery: ModelDeliveryAdapter,
    pub(super) native_model_delivery: RefCell<NativeModelDeliveryState>,
    pub(super) layout_preview: LayoutPreviewState,
    pub(super) layout_model_rows: RefCell<Option<(LayoutSourceIdentity, ModelDeliveryRows)>>,
    pub(super) native_model_jobs: RefCell<BTreeSet<String>>,
}

impl PreviewState {
    pub(super) fn cancel_gesture(
        &self,
        owner: &CaseGesturePreviewOwner,
        workers: &CadWorkerPool,
    ) -> bool {
        let cancelled = self.case_gesture_preview.borrow_mut().cancel(owner);
        if cancelled
            && let Some((_, job)) = self
                .case_gesture_preview_job
                .borrow_mut()
                .take_if(|(current, _)| current == owner)
        {
            workers.cancel_case_job(&job);
        }
        cancelled
    }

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
            workers.cancel_case_job(&job);
        }
    }

    pub(super) fn cancel_native_case_preview(&self, workers: &CadWorkerPool) {
        self.native_case_preview
            .retire_generation(self.native_case_preview.generation());
        self.cancel_native_jobs(workers, |_| true);
    }

    pub(super) fn on_session_refresh(
        &self,
        scope_changed: bool,
        snapshot_changed: bool,
        workers: &CadWorkerPool,
        session: &RefCell<Session>,
    ) {
        if self.native_case_preview.is_stale(|owner| {
            session
                .borrow()
                .snapshot_is_current(owner.snapshot_token, &owner.scope)
                && self.native_case_preview.generation() == owner.projection_generation
        }) {
            self.cancel_native_case_preview(workers);
        }
        if scope_changed || snapshot_changed {
            if let Some(owner) = self.case_gesture_preview.borrow().active_owner() {
                let _ = self.cancel_gesture(&owner, workers);
            }
            workers.cancel_keycaps_preview();
        }
        if scope_changed {
            self.cad_scene.borrow_mut().take();
            CadWorkerPool::close_slot(&workers.cad_worker);
        }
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
