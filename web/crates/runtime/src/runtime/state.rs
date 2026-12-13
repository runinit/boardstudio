//! Cohesive internal state controllers owned by `Runtime`.
use super::worker_pool::CadWorkerPool;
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
}

/// Worker-built Case board meshes with their surface-free preview metadata.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(super) struct CachedPrebuiltBoard {
    pub(super) key: [u8; 32],
    pub(super) preview: PcbPreview,
    pub(super) board: Rc<boardstudio_web_host::renderer_host::BoardMeshes>,
}

#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
pub(crate) type ParametricPreviewTestExecutor =
    dyn Fn(
        AcceptedSnapshot,
        Scope,
        crate::runtime::MechanicalPreviewPatch,
        u64,
    ) -> crate::model_delivery::ModelFuture<crate::runtime::ParametricPreviewFrame>;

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
    #[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
    pub(super) parametric_preview_seq: Cell<u64>,
    #[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
    pub(super) test_mechanical_lane: crate::mechanical_worker::WorkerLane<
        crate::mechanical_worker::NativeTestMechanicalWorker,
        crate::mechanical_worker::ParametricPreviewJob,
    >,
    #[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
    pub(super) parametric_preview_test_executor: RefCell<Option<Rc<ParametricPreviewTestExecutor>>>,
}

impl PreviewState {
    #[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
    pub(super) fn next_parametric_preview_seq(&self) -> u64 {
        let next = self.parametric_preview_seq.get().saturating_add(1);
        self.parametric_preview_seq.set(next);
        next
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
        #[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
        self.test_mechanical_lane
            .retire_other_project((!closed).then_some(epoch).flatten());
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
            workers.close_keycaps_preview_worker();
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
