//! Export entry points, export leases and artifact generation.
use super::state::{CachedCaseBodyMesh, WorkerSlotState};
use super::*;
use crate::case_generation_lifecycle::CaseSceneFidelity;
use boardstudio_core_kernel::case::readers::body_work;
use boardstudio_model::model::BodyRole;
use boardstudio_web_host::cad_jobs::{
    CadBodyMesh, CadReplyOutcome, CadTimingReport, body_geometry_fingerprint, format_body_digest,
};
use std::{future::poll_fn, task::Poll};

const CASE_BODY_MESH_CACHE_CAPACITY: usize = 64;

type BodyMeshCache = std::collections::VecDeque<CachedCaseBodyMesh>;
type PreviewMesh = (usize, Option<[u8; 32]>, CadBodyMesh, bool);
type PreviewMiss<'a> = (usize, Option<[u8; 32]>, &'a PreparedCaseIR);
type PlannedPreviewBatch = (
    Vec<(usize, Option<[u8; 32]>)>,
    Vec<PreparedCaseIR>,
    Vec<String>,
);

/// Close a failed preview worker and surface its error as a job failure.
fn preview_worker_failed(worker: &CadWorker, error: impl std::fmt::Display) -> CadJobError {
    worker.close();
    CadJobError::Failed(error.to_string())
}

fn preview_cache_position(cache: &BodyMeshCache, scope: &Scope, fp: [u8; 32]) -> Option<usize> {
    cache
        .iter()
        .position(|entry| entry.scope.same_location(scope) && entry.fingerprint == fp)
}

/// Record one CAD preview duration under the shared `bs:cad_*` naming scheme.
fn record_preview_duration(slot: usize, segment: &str, start: f64, duration_ms: f64) {
    crate::perf::record_duration(&format!("bs:cad_{segment}:w{slot}"), start, duration_ms);
}

/// Emit per-body CAD timing segments anchored at the request round-trip start.
fn record_preview_timings(slot: usize, timings: &CadTimingReport, rtt_start: f64, rtt_end: f64) {
    if !(rtt_start >= 0.0 && rtt_end >= rtt_start) {
        return;
    }
    let mut cursor = rtt_start;
    let emit = |cursor: &mut f64, segment: &str, dur: f64| -> (f64, f64) {
        let start = *cursor;
        if dur > 0.0 {
            let end = (*cursor + dur).min(rtt_end);
            let clamped = (end - *cursor).max(0.0);
            record_preview_duration(slot, segment, *cursor, clamped);
            *cursor = end;
            (start, clamped)
        } else {
            (start, 0.0)
        }
    };
    for body in &timings.bodies {
        let body_start = cursor;
        for (segment, dur) in [
            ("pre", body.pre_ms),
            ("fast", body.fast_ms),
            ("build", body.build_ms),
        ] {
            emit(&mut cursor, segment, dur);
        }
        let (tess_start, tess_dur) = emit(&mut cursor, "tessellate", body.tessellate_ms);
        if body.tessellate_retries > 0 {
            record_preview_duration(slot, "tessellate_retry", tess_start, tess_dur);
        }
        let body_dur = (cursor - body_start).max(0.0);
        if body_dur > 0.0 {
            record_preview_duration(slot, "body_total", body_start, body_dur);
        }
    }
}

/// Bind the accepted snapshot and scope for an export entry point, or return.
macro_rules! export_scope {
    ($this:ident; $snapshot:ident, $scope:ident, $alert:expr) => {
        let Some(($snapshot, $scope)) = $this.require_accepted_scope($alert) else {
            return;
        };
    };
}

impl Runtime {
    /// Boot one CAD helper during Case idle prefetch, after the primary has
    /// finished booting and the resolved assembly has parallel work.
    #[cfg(target_arch = "wasm32")]
    pub async fn prewarm_case_preview_helper(
        &self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        still_live: impl Fn() -> bool,
    ) {
        if !still_live()
            || !web_sys::window()
                .is_some_and(|window| window.navigator().hardware_concurrency() >= 4.0)
            || !crate::captured_case::try_resolved_mechanical_cached(accepted, scope)
                .is_some_and(|(assembly, _)| assembly.case.bodies.len() > 1)
        {
            return;
        }
        let Some(primary) = self.workers.case_preview_helper_primary(scope) else {
            return;
        };
        if primary.ready().await.is_ok()
            && still_live()
            && self
                .workers
                .case_preview_helper_primary(scope)
                .is_some_and(|current| Rc::ptr_eq(&current, &primary))
        {
            let _ = self.workers.case_preview_worker(scope, 1);
        }
    }

    fn require_accepted_scope(&self, alert: Option<&str>) -> Option<(AcceptedSnapshot, Scope)> {
        let source = self.accepted_snapshot().zip(self.scope());
        if source.is_none()
            && let Some(alert) = alert
        {
            self.apply_report(RuntimeReport::alert(alert));
        }
        source
    }

    fn start_export(self: &Rc<Self>, kind: ExportKind, snapshot: &AcceptedSnapshot, scope: Scope) {
        if !matches!(
            kind,
            ExportKind::BoardOutline { .. } | ExportKind::ProjectCopy { .. }
        ) {
            self.status.borrow_mut().clear_alert();
            self.notify_dirty(DirtySlices::STATUS);
        }
        let operation_id = self.operation();
        if kind == ExportKind::Firmware {
            self.workers.latest_firmware_export.set(Some(operation_id));
        }
        self.workers.exports.borrow_mut().insert(
            operation_id,
            ExportState {
                kind,
                token: snapshot.token,
                scope: scope.clone(),
            },
        );
        self.apply_async(|session| session.start_export(operation_id, scope));
    }

    pub fn export_keycaps_stl(self: &Rc<Self>) {
        export_scope!(self; snapshot,
            scope,
            Some("Select a board before exporting keycaps.")
        );
        if let Err(error) = self.ensure_keycaps_source_current(&snapshot, &scope) {
            return self.alert(error);
        }
        self.start_export(ExportKind::KeycapsStl, &snapshot, scope);
    }

    pub fn export_mechanical(self: &Rc<Self>) {
        self.export_mechanical_package(MechanicalPackageScope::Full);
    }

    pub fn export_mechanical_package(self: &Rc<Self>, package_scope: MechanicalPackageScope) {
        export_scope!(self; snapshot,
            scope,
            Some("Select a physical board before exporting the mechanical assembly.")
        );
        if snapshot.scene.revision != snapshot.document.revision {
            return self.alert(
                "The selected board is still resolving; export the current revision again.",
            );
        }
        let instance_suffix = match scope.instance_id.as_deref() {
            Some(instance_id) => {
                let Some(instance) = snapshot.document.hardware.as_ref().and_then(|hardware| {
                    hardware
                        .instances
                        .iter()
                        .find(|item| item.id == instance_id && item.board_id == scope.board_id)
                }) else {
                    return self
                        .alert("The selected mechanical instance is no longer in this project.");
                };
                format!("-{}", mechanical_filename_component(&instance.name))
            }
            None => String::new(),
        };
        let suffix = match package_scope {
            MechanicalPackageScope::Full => "mechanical",
            MechanicalPackageScope::Jlc3dpStl => "jlc3dp-stl",
            MechanicalPackageScope::JlcCncStep => "jlccnc-step",
        };
        self.start_export(
            ExportKind::Mechanical {
                filename: format!("{}{instance_suffix}-{suffix}.zip", snapshot.document.name),
                package_scope,
            },
            &snapshot,
            scope,
        );
    }

    pub fn export_firmware(self: &Rc<Self>) {
        let Some((snapshot, scope)) = self.require_accepted_scope(None) else {
            self.report("Select a board before exporting ZMK source.");
            return;
        };
        self.start_export(ExportKind::Firmware, &snapshot, scope);
    }

    pub fn export_footprints(self: &Rc<Self>) {
        export_scope!(self; snapshot,
            scope,
            Some("Open a project before exporting its footprint library.")
        );
        if snapshot.document.definitions.is_empty() {
            return self.alert("Add a component definition before exporting footprints.");
        }
        self.start_export(ExportKind::Footprints, &snapshot, scope);
    }

    pub fn export_kicad_board(self: &Rc<Self>, draft: bool) {
        export_scope!(self; snapshot, scope, Some("Select a board before KiCad export."));
        let board_exists = snapshot
            .document
            .boards
            .iter()
            .any(|b| b.id == scope.board_id);
        let pcb_ready = snapshot
            .scene
            .board_readiness
            .iter()
            .find(|r| r.board_id == scope.board_id)
            .map_or(snapshot.scene.readiness.pcb, |r| r.pcb);
        if !board_exists || !pcb_ready {
            return self.alert("Resolve PCB findings before exporting this board.");
        }
        self.start_export(ExportKind::PcbHandoff { draft }, &snapshot, scope);
    }

    pub fn export_project_copy(self: &Rc<Self>) {
        export_scope!(self; snapshot, scope, None);
        self.start_export(
            ExportKind::ProjectCopy {
                embed_used_models: self.embed_used_models(),
            },
            &snapshot,
            scope,
        );
    }

    pub fn export_board_outline(self: &Rc<Self>, format: OutlineExportFormat) {
        export_scope!(self; snapshot,
            scope,
            Some("Select a board before outline export.")
        );
        if let Err(error) = outline_geometry(&snapshot, &scope) {
            return self.alert(error);
        }
        self.start_export(
            ExportKind::BoardOutline {
                dxf: matches!(format, OutlineExportFormat::Dxf),
            },
            &snapshot,
            scope,
        );
    }

    pub(super) fn export_current(
        &self,
        operation_id: OperationId,
        token: SnapshotToken,
        scope: &Scope,
    ) -> bool {
        self.session
            .borrow()
            .export_is_current(operation_id, token, scope)
            && self
                .workers
                .exports
                .borrow()
                .get(&operation_id)
                .is_some_and(|state| state.token == token && &state.scope == scope)
    }

    pub(super) fn snapshot_current(&self, token: SnapshotToken, scope: &Scope) -> bool {
        self.session.borrow().snapshot_is_current(token, scope)
    }
    pub(super) fn deliver_export(
        &self,
        bytes: &[u8],
        filename: &str,
        media_type: Option<&str>,
    ) -> Result<(), String> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(adapters) = self.test.in_process_adapters.borrow().as_ref() {
            adapters.deliver(bytes, filename, media_type);
            return Ok(());
        }
        self.files.download(filename, bytes, media_type)
    }
    pub(super) async fn generate(
        self: &Rc<Self>,
        job_id: JobId,
        scope: Scope,
        snapshot: AcceptedSnapshot,
    ) -> Vec<Effect> {
        let cancelled = Rc::new(Cell::new(false));
        self.workers
            .cad_jobs
            .borrow_mut()
            .insert(job_id, cancelled.clone());
        let result = self
            .generate_current(job_id, &scope, &snapshot, &cancelled)
            .await;
        self.workers.cad_jobs.borrow_mut().remove(&job_id);
        match result {
            Ok(()) => self.complete(Completion::GenerationFinished {
                job_id,
                scope,
                exact: true,
            }),
            Err(CadJobError::Cancelled) => Vec::new(),
            Err(error) => {
                let (reason, blocked) = match error {
                    CadJobError::Blocked(reason) => (reason, true),
                    CadJobError::Failed(reason) | CadJobError::Stale(reason) => (reason, false),
                    CadJobError::Cancelled => return Vec::new(),
                };
                self.complete(Completion::GenerationFailed {
                    job_id,
                    scope,
                    reason,
                    blocked,
                })
            }
        }
    }
    pub(super) async fn generate_current(
        &self,
        job_id: JobId,
        scope: &Scope,
        snapshot: &AcceptedSnapshot,
        cancelled: &Cell<bool>,
    ) -> Result<(), CadJobError> {
        let guard = || {
            let current_job = self.with_model(|model| matches!(model.generation,
            boardstudio_application::GenerationStatus::Preparing { job_id: active }
                | boardstudio_application::GenerationStatus::Running { job_id: active } if active == job_id));
            if cancelled.get() || !current_job || !self.snapshot_current(snapshot.token, scope) {
                Err(CadJobError::Cancelled)
            } else {
                Ok(())
            }
        };
        guard()?;
        crate::platform::yield_for_paint().await;
        guard()?;
        let job = format!("case-{}", job_id.0);
        #[cfg(target_arch = "wasm32")]
        let prepared = crate::captured_case::prepare_captured_case_cached(snapshot, scope)?;
        #[cfg(not(target_arch = "wasm32"))]
        let prepared = prepare_captured_case(snapshot, scope, false)?;
        guard()?;
        let contours = captured_board_contours(snapshot, scope)?
            .ok_or_else(|| CadJobError::Blocked("Case contours unavailable".into()))?;
        let physical_fingerprint =
            crate::case_generation_lifecycle::physical_case_fingerprint(snapshot, scope);
        let result = self
            .generate_preview_batches(scope, &job, &prepared.identity, &prepared.prepared, &guard)
            .await;
        guard()?;
        let result = result?;
        *self.previews.cad_scene.borrow_mut() = Some(Rc::new(CadScene {
            scope: scope.clone(),
            token: snapshot.token,
            snapshot: snapshot.clone(),
            result,
            prepared: Rc::new(prepared.prepared),
            physical_fingerprint,
            mechanical: prepared.mechanical_assembly.map(Rc::new),
            fidelity: CaseSceneFidelity::Exact,
            contours: contours.into(),
        }));
        self.notify_dirty(DirtySlices::PREVIEWS);
        Ok(())
    }

    async fn generate_preview_batches(
        &self,
        scope: &Scope,
        job: &str,
        identity: &CadSnapshotIdentity,
        prepared: &PreparedCaseAssemblyIR,
        guard: &impl Fn() -> Result<(), CadJobError>,
    ) -> Result<CadResult, CadJobError> {
        guard()?;
        if prepared.bodies.is_empty() {
            return Err(CadJobError::Failed(
                "Case assembly requires at least one body".into(),
            ));
        }
        let (mut meshes, misses) = self.preview_cache_partition(scope, prepared);
        // Materialize the planner's slot assignments into per-worker batches.
        let miss_bodies = misses.iter().map(|(_, _, body)| *body).collect::<Vec<_>>();
        let batches = plan_preview_batches(
            &miss_bodies,
            &self.workers.case_preview_slot_states(scope),
            self.workers.observed_cad_startup_ms(),
        )
        .into_iter()
        .map(|slot_indices| {
            let mut batch: PlannedPreviewBatch = (
                Vec::with_capacity(slot_indices.len()),
                Vec::with_capacity(slot_indices.len()),
                Vec::with_capacity(slot_indices.len()),
            );
            for miss_idx in slot_indices {
                if let Some(&(body_index, fingerprint, body)) = misses.get(miss_idx) {
                    let digest = fingerprint.map(format_body_digest).ok_or_else(|| {
                        CadJobError::Failed("body geometry is not fingerprintable".into())
                    })?;
                    batch.0.push((body_index, fingerprint));
                    batch.1.push(body.clone());
                    batch.2.push(digest);
                }
            }
            Ok(batch)
        })
        .collect::<Result<Vec<_>, CadJobError>>()?;
        self.dispatch_preview_batches(scope, job, identity, prepared, batches, guard, &mut meshes)
            .await?;
        meshes.sort_unstable_by_key(|(index, ..)| *index);
        let mut result = CadResult {
            revision: prepared.revision,
            bodies: Vec::with_capacity(meshes.len()),
            ..CadResult::default()
        };
        let mut cache = self.previews.case_body_mesh_cache.borrow_mut();
        for (_, fingerprint, mesh, fast_preview) in meshes {
            if let Some(fingerprint) = fingerprint {
                let existing = preview_cache_position(&cache, scope, fingerprint);
                match existing {
                    // Identical geometry can be dispatched to different workers in one turn.
                    Some(index) if fast_preview && !cache[index].fast_preview => {}
                    existing => {
                        if let Some(index) = existing {
                            cache.remove(index);
                        }
                        cache.push_back(CachedCaseBodyMesh {
                            scope: scope.clone(),
                            fingerprint,
                            mesh: mesh.clone(),
                            fast_preview,
                        });
                        if cache.len() > CASE_BODY_MESH_CACHE_CAPACITY {
                            cache.pop_front();
                        }
                    }
                }
            }
            if fast_preview {
                result.preview_body_ids.push(mesh.id.clone());
            }
            result.bodies.push(mesh);
        }
        Ok(result)
    }

    /// Partition bodies into cached meshes (MRU-refreshed) and cache misses.
    fn preview_cache_partition<'a>(
        &self,
        scope: &Scope,
        prepared: &'a PreparedCaseAssemblyIR,
    ) -> (Vec<PreviewMesh>, Vec<PreviewMiss<'a>>) {
        let mut misses = Vec::new();
        let mut meshes = Vec::with_capacity(prepared.bodies.len());
        let mut cache = self.previews.case_body_mesh_cache.borrow_mut();
        for (index, body) in prepared.bodies.iter().enumerate() {
            let fingerprint = body_geometry_fingerprint(body);
            let hit_pos = fingerprint.and_then(|fp| preview_cache_position(&cache, scope, fp));
            if let Some(pos) = hit_pos
                && let Some(entry) = cache.remove(pos)
            {
                let mut mesh = entry.mesh.clone();
                mesh.id.clone_from(&body.body.id);
                mesh.name.clone_from(&body.body.name);
                meshes.push((index, None, mesh, entry.fast_preview));
                cache.push_back(entry);
            } else {
                misses.push((index, fingerprint, body));
            }
        }
        (meshes, misses)
    }

    /// Dispatch planned batches to preview workers and drain them cooperatively.
    #[allow(clippy::too_many_arguments)]
    async fn dispatch_preview_batches(
        &self,
        scope: &Scope,
        job: &str,
        identity: &CadSnapshotIdentity,
        prepared: &PreparedCaseAssemblyIR,
        batches: Vec<PlannedPreviewBatch>,
        guard: &impl Fn() -> Result<(), CadJobError>,
        meshes: &mut Vec<PreviewMesh>,
    ) -> Result<(), CadJobError> {
        let failed = Cell::new(false);
        let mut tasks = batches
            .into_iter()
            .enumerate()
            .filter(|(_, (_, bodies, _))| !bodies.is_empty())
            .map(|(slot, (indices, bodies, body_digests))| {
                let failed = &failed;
                Some(Box::pin(async move {
                    if failed.get() {
                        return Err(CadJobError::Cancelled);
                    }
                    let worker = self
                        .workers
                        .case_preview_worker(scope, slot)
                        .map_err(CadJobError::Failed)?;
                    worker
                        .ready()
                        .await
                        .map_err(|error| preview_worker_failed(&worker, error))?;
                    if let Some((start, duration_ms)) = worker.take_ready_timing() {
                        self.workers.record_cad_startup_ms(duration_ms);
                        record_preview_duration(slot, "worker_ready", start, duration_ms);
                    }
                    guard()?;
                    if failed.get() {
                        return Err(CadJobError::Cancelled);
                    }
                    let mut request = prepared_cad_request(
                        format!("{job}-Preview-w{slot}"),
                        job.to_owned(),
                        identity,
                        CadOperation::Preview,
                        PreparedCaseAssemblyIR {
                            revision: prepared.revision,
                            bodies,
                        },
                    );
                    request.body_digests = body_digests;
                    let rtt_start = crate::perf::now();
                    let reply = worker
                        .request(&request)
                        .await
                        .map_err(|error| preview_worker_failed(&worker, error))?;
                    let rtt_end = crate::perf::now();
                    if let Some(timings) = reply.timings.as_ref() {
                        record_preview_timings(slot, timings, rtt_start, rtt_end);
                    }
                    guard()?;
                    // A correlated provider refusal leaves the worker and its cache usable.
                    let provider_refused = reply.outcome == CadReplyOutcome::Failed;
                    let result = validate_reply(&request, reply, identity);
                    if !provider_refused && matches!(&result, Err(CadJobError::Failed(_))) {
                        worker.close();
                    }
                    let result = result?;
                    Ok(indices.into_iter().zip(result.bodies).map(
                        move |((index, fingerprint), mesh)| {
                            let fast_preview = result.preview_body_ids.contains(&mesh.id);
                            (index, fingerprint, mesh, fast_preview)
                        },
                    ))
                }))
            })
            .collect::<Vec<_>>();
        let mut failure = None;
        poll_fn(|context| {
            for task in &mut tasks {
                let Some(future) = task.as_mut() else {
                    continue;
                };
                if let Poll::Ready(result) = future.as_mut().poll(context) {
                    *task = None;
                    match result {
                        Ok(batch) => meshes.extend(batch),
                        Err(error) if !failed.replace(true) => {
                            failure = Some(error);
                            // Drain already-dispatched siblings so their request deadlines stay armed.
                            if guard().is_ok() {
                                self.workers.cancel_case_job(job);
                            }
                        }
                        Err(_) => {}
                    }
                }
            }
            if tasks.iter().all(Option::is_none) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        if let Some(error) = failure {
            return Err(error);
        }
        guard()?;
        Ok(())
    }

    pub(super) fn require_export_current(
        &self,
        operation_id: OperationId,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<(), String> {
        self.export_current(operation_id, snapshot.token, scope)
            .then_some(())
            .ok_or_else(|| "Export lease is no longer current.".to_owned())
    }
}

const BASE_BODY_IPC_MS: f64 = 1.0;
// Fast preview processes thousands of switch and foam cutout segments in
// milliseconds. body_work counts each cutout as an operation too, so both
// weights must reflect the preview path to avoid paying for a cold WASM boot.
const COST_PER_SEGMENT_MS: f64 = 0.0015;
const COST_PER_OPERATION_MS: f64 = 0.006;

fn body_role_affinity(body: &PreparedCaseIR, capacity: usize) -> usize {
    // Keep the same role on the same worker even when other roles disappear on edit.
    let affinity = match body.body.effective_role() {
        BodyRole::BottomCase => 0,
        BodyRole::TopCase | BodyRole::MidLayer => 1,
        BodyRole::GasketElement => {
            2 + body
                .body
                .id
                .bytes()
                .fold(0, |parity, byte| parity ^ (byte & 1)) as usize
        }
        _ => 2,
    };
    affinity % capacity.max(1)
}

/// Estimates per-body build + IPC cost from modeled segments and operations.
pub(super) fn estimate_body_cost_ms(body: &PreparedCaseIR) -> f64 {
    let (segments, operations) = body_work(body);
    BASE_BODY_IPC_MS
        + (segments as f64) * COST_PER_SEGMENT_MS
        + (operations as f64) * COST_PER_OPERATION_MS
}

/// Readiness-aware greedy LPT batch planner for Case preview bodies.
///
/// Sorts `bodies` descending by estimated cost (deterministic affinity + index tiebreak)
/// and assigns each body to the slot with the lowest effective completion time:
/// - `Ready` slots start at `0.0` ms queued work. If none are ready, an already
///   booting slot gets the head start.
/// - While a ready slot exists, unfinished and cold slots both pay the startup
///   penalty. A background helper can still be hundreds of ms from ready.
///   Only work that exceeds the penalty spills beyond the ready slots.
/// - On equal load and readiness, role affinity breaks ties for warm-cache hits across edits.
pub(super) fn plan_preview_batches(
    bodies: &[&PreparedCaseIR],
    slot_states: &[WorkerSlotState],
    startup_ms: f64,
) -> Vec<Vec<usize>> {
    let capacity = slot_states.len().max(1);
    let mut batches = vec![Vec::new(); capacity];
    if bodies.is_empty() {
        return batches;
    }
    let startup_ms = if startup_ms.is_finite() {
        startup_ms.max(0.0)
    } else {
        0.0
    };
    let mut order = bodies
        .iter()
        .enumerate()
        .map(|(idx, body)| {
            (
                idx,
                estimate_body_cost_ms(body),
                body_role_affinity(body, capacity),
            )
        })
        .collect::<Vec<_>>();
    order.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.0.cmp(&b.0))
    });

    let slot_rank = |slot: usize| match slot_states.get(slot).copied() {
        Some(WorkerSlotState::Ready) => 0_u8,
        Some(WorkerSlotState::Warming) => 1_u8,
        Some(WorkerSlotState::Cold) | None => 2_u8,
    };
    let has_ready_slot = slot_states.contains(&WorkerSlotState::Ready);
    let cold_startup_ms = if slot_states
        .iter()
        .any(|state| matches!(state, WorkerSlotState::Ready | WorkerSlotState::Warming))
    {
        startup_ms * 2.0
    } else {
        startup_ms
    };
    let mut loads = (0..capacity)
        .map(|slot| match slot_states.get(slot).copied() {
            Some(WorkerSlotState::Ready) => 0.0,
            Some(WorkerSlotState::Warming) if !has_ready_slot => 0.0,
            _ => cold_startup_ms,
        })
        .collect::<Vec<_>>();

    const LOAD_EPSILON: f64 = 1e-9;
    for (idx, cost, affinity) in order {
        let slot_key = |slot: usize| (slot_rank(slot), usize::from(slot != affinity), slot);
        let best_slot = (0..capacity)
            .min_by(|&a, &b| {
                if (loads[a] - loads[b]).abs() > LOAD_EPSILON {
                    loads[a].total_cmp(&loads[b])
                } else {
                    slot_key(a).cmp(&slot_key(b))
                }
            })
            .unwrap_or(0);
        loads[best_slot] += cost;
        batches[best_slot].push(idx);
    }
    batches
}

pub(super) fn outline_geometry<'a>(
    snapshot: &'a AcceptedSnapshot,
    scope: &Scope,
) -> Result<(&'a Board, &'a [boardstudio_model::model::Contour]), String> {
    let board = snapshot
        .document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)
        .ok_or_else(|| "Select a resolved board before outline export.".to_owned())?;
    let contours = snapshot
        .scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == scope.board_id)
        .map(|entry| entry.contours.as_slice())
        .ok_or_else(|| "The selected board has no resolved outline.".to_owned())?;
    Ok((board, contours))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::test_support::{
        TestDoc, block_on, default_mech_config, in_process_support::opened_session,
    };
    use boardstudio_model::model::{BodyOp, ExactRing, Mount, MountKind, Vec2, Vec3};
    use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadReply};

    fn case_document(id: &str) -> ProjectDoc {
        TestDoc::new(id)
            .board("board", &[])
            .board("other", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
            .with(|doc| doc.mechanical = Some(default_mech_config("board")))
            .build()
    }

    fn recording_worker(requested: Rc<RefCell<Vec<String>>>) -> Rc<CadWorker> {
        Rc::new(CadWorker::mock(move |request| {
            assert_eq!(request.operation, CadOperation::Preview);
            let mut result = CadResult {
                revision: request.identity.revision,
                ..CadResult::default()
            };
            for ir in &request.prepared.as_ref().unwrap().bodies {
                let body = &ir.body;
                requested.borrow_mut().push(body.id.clone());
                if matches!(body.effective_role(), BodyRole::BottomCase | BodyRole::Foam) {
                    result.preview_body_ids.push(body.id.clone());
                }
                result.bodies.push(CadBodyMesh {
                    id: body.id.clone(),
                    name: body.name.clone(),
                    positions: vec![0., 0., 0., 1., 0., 0., 0., 1., body.thickness as f32].into(),
                    normals: vec![0., 0., 1., 0., 0., 1., 0., 0., 1.].into(),
                    edge_starts: None,
                    edge_ends: None,
                });
            }
            Ok(CadReply {
                request_id: request.request_id.clone(),
                job_id: request.job_id.clone(),
                identity: request.identity.clone(),
                operation: request.operation,
                outcome: CadReplyOutcome::Completed,
                result: Some(result),
                error: None,
                timings: None,
            })
        }))
    }

    #[test]
    fn case_preview_dispatches_only_changed_bodies_and_preserves_mesh_fidelity() {
        let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
        runtime.open_project(case_document("body-cache")).unwrap();
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.accepted_snapshot().unwrap();
        let mut capture = prepare_captured_case(&snapshot, &scope, false).unwrap();
        let template = capture.prepared.bodies[0].clone();
        let ids = ["case-bottom", "plate", "plate-foam", "top-case"];
        capture.prepared.bodies = ids
            .into_iter()
            .zip([
                BodyRole::BottomCase,
                BodyRole::Plate,
                BodyRole::Foam,
                BodyRole::TopCase,
            ])
            .map(|(id, role)| {
                let mut ir = template.clone();
                ir.body.id = id.into();
                ir.body.name = id.into();
                ir.body.role = Some(role);
                ir
            })
            .collect();
        let requested = Rc::new(RefCell::new(Vec::new()));
        runtime
            .workers
            .inject_case_worker(&scope, recording_worker(requested.clone()));
        let generate = |job, capture: &boardstudio_web_host::cad_jobs::PreparedCadSnapshot| {
            block_on(runtime.generate_preview_batches(
                &scope,
                job,
                &capture.identity,
                &capture.prepared,
                &|| Ok(()),
            ))
            .unwrap()
        };

        let first = generate("first", &capture);
        assert_eq!(requested.take(), ids);
        assert_eq!(first.preview_body_ids, ["case-bottom", "plate-foam"]);

        capture.identity.revision += 1;
        capture.prepared.revision += 1;
        for body in &mut capture.prepared.bodies {
            body.revision += 1;
        }
        capture.prepared.bodies[0].body.thickness += 1.;
        capture.prepared.bodies[2].body.id = "renamed-foam".into();
        capture.prepared.bodies[2].body.name = "Renamed foam".into();
        capture.prepared.bodies[2].body.material_id = Some("another-material".into());
        capture.prepared.bodies[3].body.thickness += 1.;
        let edited = generate("edited", &capture);
        assert_eq!(requested.take(), ["case-bottom", "top-case"]);
        assert_eq!(edited.revision, capture.prepared.revision);
        assert_eq!(edited.preview_body_ids, ["case-bottom", "renamed-foam"]);
        assert!(edited.bodies.iter().map(|mesh| mesh.id.as_str()).eq([
            "case-bottom",
            "plate",
            "renamed-foam",
            "top-case",
        ]));
        assert_eq!(edited.bodies[1], first.bodies[1]);
        assert_eq!(edited.bodies[2].name, "Renamed foam");
        assert_eq!(edited.bodies[2].positions, first.bodies[2].positions);
        for index in [0, 3] {
            assert_ne!(
                edited.bodies[index].positions,
                first.bodies[index].positions
            );
        }

        let cached = generate("all-hit", &capture);
        assert!(requested.take().is_empty());
        assert_eq!(cached.bodies, edited.bodies);
        assert_eq!(cached.preview_body_ids, edited.preview_body_ids);
    }

    #[test]
    fn case_body_meshes_survive_scope_switches_and_clear_on_project_boundaries() {
        let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
        runtime
            .open_project(case_document("body-cache-owner"))
            .unwrap();
        runtime.navigate("board".into(), None).unwrap();
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.accepted_snapshot().unwrap();
        let requested = Rc::new(RefCell::new(Vec::new()));
        runtime
            .workers
            .inject_case_worker(&scope, recording_worker(requested.clone()));
        let step = runtime
            .session
            .borrow_mut()
            .start_generation(runtime.operation(), scope.clone());
        let job_id = step
            .effects
            .into_iter()
            .find_map(|effect| match effect {
                Effect::RunGeneration { job_id, .. } => Some(job_id),
                _ => None,
            })
            .unwrap();
        block_on(runtime.generate_current(job_id, &scope, &snapshot, &Cell::new(false))).unwrap();
        let scene = runtime.cad_scene().unwrap();
        assert!(scene.is_fast_preview());
        assert!(!requested.take().is_empty());

        runtime.navigate("other".into(), None).unwrap();
        runtime.navigate("board".into(), None).unwrap();
        let revisited = runtime.scope().unwrap();
        assert_ne!(scope.scope_epoch, revisited.scope_epoch);
        let identity = super::super::export_bytes::snapshot_identity(&snapshot, &revisited);
        let cached = block_on(runtime.generate_preview_batches(
            &revisited,
            "revisited",
            &identity,
            &scene.prepared,
            &|| Ok(()),
        ))
        .unwrap();
        assert!(requested.take().is_empty());
        assert_eq!(cached.bodies, scene.result.bodies);
        assert_eq!(cached.preview_body_ids, scene.result.preview_body_ids);

        runtime.close();
        assert!(runtime.previews.case_body_mesh_cache.borrow().is_empty());
        runtime
            .open_project(case_document("body-cache-next"))
            .unwrap();
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.accepted_snapshot().unwrap();
        let capture = prepare_captured_case(&snapshot, &scope, false).unwrap();
        runtime
            .workers
            .inject_case_worker(&scope, recording_worker(requested.clone()));
        block_on(runtime.generate_preview_batches(
            &scope,
            "next",
            &capture.identity,
            &capture.prepared,
            &|| Ok(()),
        ))
        .unwrap();
        assert!(!requested.take().is_empty());
        runtime
            .open_project(case_document("body-cache-replacement"))
            .unwrap();
        assert!(runtime.previews.case_body_mesh_cache.borrow().is_empty());
    }

    #[test]
    fn blocked_preparation_preserves_the_preview_worker_slot() {
        let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
        let (mut session, snapshot, scope) = opened_session();
        let start = session.start_generation(OperationId(2), scope.clone());
        let job_id = start
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::RunGeneration { job_id, .. } => Some(*job_id),
                _ => None,
            })
            .unwrap();
        *runtime.session.borrow_mut() = session;
        let worker = Rc::new(CadWorker::mock(|_| panic!("blocked work must stay local")));
        runtime.workers.inject_case_worker(&scope, worker.clone());

        block_on(runtime.generate(job_id, scope.clone(), snapshot));
        assert!(matches!(
            runtime.model().generation,
            boardstudio_application::GenerationStatus::Blocked { .. }
        ));
        let reused = runtime.workers.case_preview_worker(&scope, 0).unwrap();
        assert!(Rc::ptr_eq(&worker, &reused));
    }

    fn synthetic_body(id: &str, role: BodyRole, outer_points: usize) -> PreparedCaseIR {
        use boardstudio_model::model::{CaseBody, CaseKind, PreparedCaseRegion};
        PreparedCaseIR {
            revision: 1,
            body: CaseBody {
                role: Some(role),
                explosion_group: None,
                pose: Default::default(),
                ops: Vec::new(),
                allow_multi_shell: false,
                feature_semantics: Default::default(),
                features: None,
                openings: None,
                id: id.into(),
                name: id.into(),
                board_id: "board".into(),
                kind: CaseKind::Tray,
                thickness: 2.0,
                clearance: 0.4,
                material_id: None,
                z: None,
                wall_height: None,
                wall_thickness: None,
                cavity_corner_radius: None,
                mounts: None,
                pcb_source: None,
                gasket: None,
            },
            regions: vec![PreparedCaseRegion {
                outer: vec![Vec2::default(); outer_points],
                holes: Vec::new(),
                cavities: Vec::new(),
                gaskets: Vec::new(),
                mounts: Vec::new(),
            }],
        }
    }

    #[test]
    fn body_cost_matches_lowered_tray_and_counts_additional_ops() {
        let rectangle = |min, max| {
            [(min, min), (max, min), (max, max), (min, max)]
                .map(|(x, y)| Vec2 { x, y })
                .to_vec()
        };
        let outer = rectangle(0., 30.);
        let cavity = rectangle(2., 28.);
        let at = Vec2 { x: 10., y: 10. };
        let mount = Mount {
            id: "post".into(),
            at,
            kind: MountKind::Boss,
            hole_diameter: 2.,
            boss_diameter: Some(6.),
            height: Some(2.),
        };
        let mut legacy = synthetic_body("bottom", BodyRole::BottomCase, 0);
        legacy.body.wall_height = Some(6.);
        legacy.body.mounts = Some(vec![mount.clone()]);
        legacy.regions[0].outer = outer.clone();
        legacy.regions[0].cavities.push(cavity.clone());
        legacy.regions[0].mounts.push(mount);

        let mut exact = legacy.clone();
        exact.body.mounts = None;
        exact.regions[0].mounts.clear();
        exact.regions[0].cavities.clear();
        exact.body.ops = vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: ExactRing::from_polygon(&outer),
                holes: vec![],
                z_min: 0.,
                z_max: 8.,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "cavity:0".into(),
                ring: ExactRing::from_polygon(&cavity),
                z_min: 2.,
                z_max: 8.,
                semantic: None,
            },
            BodyOp::UnionCylinder {
                id: "boss:post".into(),
                at,
                radius: 3.,
                z_min: 2.,
                z_max: 4.,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "hole:post".into(),
                at,
                radius: 1.,
                z_min: 0.,
                z_max: 8.,
                semantic: None,
            },
        ];
        let cost = estimate_body_cost_ms(&legacy);
        assert!(cost > BASE_BODY_IPC_MS);
        assert_eq!(estimate_body_cost_ms(&exact), cost);
        exact.regions.clear();
        assert_eq!(estimate_body_cost_ms(&exact), cost);
        exact.body.ops.push(BodyOp::ClipPlane {
            id: "clip".into(),
            origin: Vec3 {
                x: 0.,
                y: 0.,
                z: 7.,
            },
            normal: Vec3 {
                x: 0.,
                y: 0.,
                z: 1.,
            },
            semantic: None,
        });
        assert!(estimate_body_cost_ms(&exact) > cost);
    }

    #[test]
    fn plan_preview_batches_balances_11_body_gasket_assembly_across_ready_slots() {
        let bodies = vec![
            synthetic_body("bottom", BodyRole::BottomCase, 320),
            synthetic_body("top-case", BodyRole::TopCase, 280),
            synthetic_body("plate", BodyRole::Plate, 240),
            synthetic_body("plate-foam", BodyRole::Foam, 160),
            synthetic_body("bottom-foam", BodyRole::Foam, 120),
            synthetic_body("gasket-0", BodyRole::GasketElement, 40),
            synthetic_body("gasket-1", BodyRole::GasketElement, 40),
            synthetic_body("gasket-2", BodyRole::GasketElement, 40),
            synthetic_body("gasket-3", BodyRole::GasketElement, 40),
            synthetic_body("gasket-4", BodyRole::GasketElement, 40),
            synthetic_body("gasket-5", BodyRole::GasketElement, 40),
        ];
        let refs = bodies.iter().collect::<Vec<_>>();
        let slots = [
            WorkerSlotState::Ready,
            WorkerSlotState::Ready,
            WorkerSlotState::Ready,
        ];
        let planned = plan_preview_batches(&refs, &slots, 50.0);
        assert_eq!(planned.len(), 3);

        // Every body is assigned exactly once.
        let mut assigned = planned.iter().flatten().copied().collect::<Vec<_>>();
        assigned.sort_unstable();
        assert_eq!(assigned, (0..bodies.len()).collect::<Vec<_>>());

        // Loads are well balanced across all 3 ready slots.
        let slot_loads = planned
            .iter()
            .map(|indices| {
                indices
                    .iter()
                    .map(|&idx| estimate_body_cost_ms(&bodies[idx]))
                    .sum::<f64>()
            })
            .collect::<Vec<_>>();
        let min_load = slot_loads.iter().copied().fold(f64::INFINITY, f64::min);
        let max_load = slot_loads.iter().copied().fold(0.0_f64, f64::max);
        assert!(min_load > 0.0, "all ready slots should receive work");
        assert!(
            max_load - min_load <= 3.0,
            "expected balanced loads across 3 ready slots, got {slot_loads:?}"
        );
    }

    #[test]
    fn stress_plate_and_foam_use_warm_slots_at_200_and_625_keys() {
        for cutouts in [200, 625] {
            let mut bodies = vec![
                synthetic_body("bottom", BodyRole::BottomCase, 320),
                synthetic_body("top-case", BodyRole::TopCase, 280),
            ];
            for (id, role) in [
                ("plate", BodyRole::Plate),
                ("plate-foam", BodyRole::Foam),
                ("bottom-foam", BodyRole::Foam),
            ] {
                let mut body = synthetic_body(id, role, 40);
                body.regions[0].holes = vec![vec![Vec2::default(); 4]; cutouts];
                bodies.push(body);
            }
            bodies.extend(
                (0..7).map(|i| synthetic_body(&format!("gasket-{i}"), BodyRole::GasketElement, 40)),
            );
            let refs = bodies.iter().collect::<Vec<_>>();
            let all_indices = (0..bodies.len()).collect::<Vec<_>>();
            let startup_ms = super::super::state::DEFAULT_CAD_WORKER_STARTUP_MS;
            for warm in [WorkerSlotState::Ready, WorkerSlotState::Warming] {
                let slots = [warm, WorkerSlotState::Cold, WorkerSlotState::Cold];
                let [mut occupied, cold1, cold2]: [Vec<usize>; 3] =
                    plan_preview_batches(&refs, &slots, startup_ms)
                        .try_into()
                        .unwrap();
                occupied.sort_unstable();
                assert_eq!(occupied, all_indices, "{cutouts} keys, {warm:?}");
                assert!(cold1.is_empty() && cold2.is_empty());
            }
            let [mut primary, helper]: [Vec<usize>; 2] = plan_preview_batches(
                &refs,
                &[WorkerSlotState::Ready, WorkerSlotState::Warming],
                startup_ms,
            )
            .try_into()
            .unwrap();
            primary.sort_unstable();
            assert_eq!(primary, all_indices, "{cutouts} keys with helper booting");
            assert!(helper.is_empty());

            let ready = plan_preview_batches(&refs, &[WorkerSlotState::Ready; 3], startup_ms);
            assert!(ready.iter().all(|batch| !batch.is_empty()));
            let mut assigned = ready.into_iter().flatten().collect::<Vec<_>>();
            assigned.sort_unstable();
            assert_eq!(assigned, all_indices);
        }
    }

    #[test]
    fn split_42_sized_preview_uses_only_ready_workers() {
        let mut bodies = vec![
            synthetic_body("bottom", BodyRole::BottomCase, 320),
            synthetic_body("top", BodyRole::TopCase, 280),
            synthetic_body("plate", BodyRole::Plate, 240),
            synthetic_body("plate-foam", BodyRole::Foam, 160),
            synthetic_body("bottom-foam", BodyRole::Foam, 120),
        ];
        bodies.extend(
            (0..16).map(|i| synthetic_body(&format!("gasket-{i}"), BodyRole::GasketElement, 40)),
        );
        let refs = bodies.iter().collect::<Vec<_>>();
        let all_indices = (0..bodies.len()).collect::<Vec<_>>();
        let startup_ms = super::super::state::DEFAULT_CAD_WORKER_STARTUP_MS;
        for helper in [
            WorkerSlotState::Cold,
            WorkerSlotState::Warming,
            WorkerSlotState::Ready,
        ] {
            let batches = plan_preview_batches(
                &refs,
                &[WorkerSlotState::Ready, helper, WorkerSlotState::Cold],
                startup_ms,
            );
            let mut assigned = batches.iter().flatten().copied().collect::<Vec<_>>();
            assigned.sort_unstable();
            assert_eq!(assigned, all_indices, "{helper:?}");
            assert!(batches[2].is_empty(), "{helper:?}");
            if helper == WorkerSlotState::Ready {
                assert!(batches[..2].iter().all(|batch| !batch.is_empty()));
                assert!(batches[0].len().abs_diff(batches[1].len()) <= 2);
            } else {
                assert!(batches[1].is_empty(), "{helper:?}");
            }
        }
    }

    #[test]
    fn plan_preview_batches_spills_only_work_above_twice_measured_startup() {
        let startup_ms = 350.0;
        let slots = [
            WorkerSlotState::Ready,
            WorkerSlotState::Cold,
            WorkerSlotState::Cold,
        ];
        let body = synthetic_body("complex", BodyRole::BottomCase, 60_000);
        let medium = [&body; 7];
        let heavy = [&body; 10];
        let medium_plan = plan_preview_batches(&medium, &slots, startup_ms);
        assert_eq!(medium_plan[0].len(), medium.len());
        assert!(medium_plan[1].is_empty() && medium_plan[2].is_empty());
        let heavy_plan = plan_preview_batches(&heavy, &slots, startup_ms);
        assert!(heavy_plan.iter().all(|batch| !batch.is_empty()));
    }

    #[test]
    fn plan_preview_batches_uses_role_affinity_tiebreak_on_equal_load() {
        let bodies = [
            synthetic_body("bottom", BodyRole::BottomCase, 50),
            synthetic_body("top-case", BodyRole::TopCase, 50),
            synthetic_body("plate", BodyRole::Plate, 50),
        ];
        let refs = bodies.iter().collect::<Vec<_>>();
        let slots = [
            WorkerSlotState::Ready,
            WorkerSlotState::Ready,
            WorkerSlotState::Ready,
        ];
        let planned = plan_preview_batches(&refs, &slots, 50.0);
        assert_eq!(planned[0], vec![0]); // BottomCase -> slot 0
        assert_eq!(planned[1], vec![1]); // TopCase -> slot 1
        assert_eq!(planned[2], vec![2]); // Plate -> slot 2
    }

    #[test]
    fn case_preview_slot_states_reports_ready_warming_and_cold() {
        let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
        runtime.open_project(case_document("slot-states")).unwrap();
        let scope = runtime.scope().unwrap();
        let ready = Rc::new(CadWorker::mock(|_| unreachable!()));
        let warming = Rc::new(CadWorker::mock_unready(|_| unreachable!()));
        let closed = Rc::new(CadWorker::mock(|_| unreachable!()));
        closed.close();
        runtime
            .workers
            .inject_case_pool(&scope, vec![ready, warming, closed]);
        assert_eq!(
            runtime.workers.case_preview_slot_states(&scope),
            vec![
                WorkerSlotState::Ready,
                WorkerSlotState::Warming,
                WorkerSlotState::Cold,
            ]
        );
    }

    #[test]
    fn generate_preview_batches_populates_matching_body_digests() {
        let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
        runtime.open_project(case_document("body-digests")).unwrap();
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.accepted_snapshot().unwrap();
        let mut capture = prepare_captured_case(&snapshot, &scope, false).unwrap();
        let template = capture.prepared.bodies[0].clone();
        capture.prepared.bodies = ["case-bottom", "plate", "top-case"]
            .into_iter()
            .enumerate()
            .map(|(i, id)| {
                let mut ir = template.clone();
                ir.body.id = id.into();
                ir.body.name = id.into();
                ir.body.thickness += i as f64;
                ir
            })
            .collect();

        let observed = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
        let observed_ref = observed.clone();
        let worker = Rc::new(CadWorker::mock(move |request| {
            let prepared = request.prepared.as_ref().unwrap();
            assert_eq!(request.body_digests.len(), prepared.bodies.len());
            for (body, digest) in prepared.bodies.iter().zip(&request.body_digests) {
                assert_eq!(
                    Some(digest.as_str()),
                    boardstudio_web_host::cad_jobs::body_geometry_digest(body).as_deref()
                );
                observed_ref
                    .borrow_mut()
                    .push((body.body.id.clone(), digest.clone()));
            }
            Ok(CadReply {
                request_id: request.request_id.clone(),
                job_id: request.job_id.clone(),
                identity: request.identity.clone(),
                operation: request.operation,
                outcome: CadReplyOutcome::Completed,
                result: Some(CadResult {
                    revision: request.identity.revision,
                    bodies: prepared
                        .bodies
                        .iter()
                        .map(|body| CadBodyMesh {
                            id: body.body.id.clone(),
                            name: body.body.name.clone(),
                            positions: Rc::from([0.0_f32; 9]),
                            normals: Rc::from([0.0_f32, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]),
                            edge_starts: None,
                            edge_ends: None,
                        })
                        .collect(),
                    ..CadResult::default()
                }),
                error: None,
                timings: None,
            })
        }));
        runtime.workers.inject_case_worker(&scope, worker);

        let result = block_on(runtime.generate_preview_batches(
            &scope,
            "digests-job",
            &capture.identity,
            &capture.prepared,
            &|| Ok(()),
        ))
        .unwrap();
        assert_eq!(result.bodies.len(), 3);
        assert_eq!(observed.borrow().len(), 3);
    }
}
