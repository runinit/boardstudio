//! Export entry points, export leases and artifact generation.
use super::state::CachedCaseBodyMesh;
use super::worker_pool::WorkerSlotState;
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
        let Some((snapshot, scope)) =
            self.require_accepted_scope(Some("Select a board before exporting keycaps."))
        else {
            return;
        };
        if let Err(error) = self.ensure_keycaps_source_current(&snapshot, &scope) {
            return self.alert(error);
        }
        self.start_export(ExportKind::KeycapsStl, &snapshot, scope);
    }

    pub fn export_mechanical(self: &Rc<Self>) {
        self.export_mechanical_package(MechanicalPackageScope::Full);
    }

    pub fn export_mechanical_package(self: &Rc<Self>, package_scope: MechanicalPackageScope) {
        let Some((snapshot, scope)) = self.require_accepted_scope(Some(
            "Select a physical board before exporting the mechanical assembly.",
        )) else {
            return;
        };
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
        let Some((snapshot, scope)) = self.require_accepted_scope(Some(
            "Open a project before exporting its footprint library.",
        )) else {
            return;
        };
        if snapshot.document.definitions.is_empty() {
            return self.alert("Add a component definition before exporting footprints.");
        }
        self.start_export(ExportKind::Footprints, &snapshot, scope);
    }

    pub fn export_kicad_board(self: &Rc<Self>, draft: bool) {
        let Some((snapshot, scope)) =
            self.require_accepted_scope(Some("Select a board before KiCad export."))
        else {
            return;
        };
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
        let Some((snapshot, scope)) = self.require_accepted_scope(None) else {
            return;
        };
        self.start_export(
            ExportKind::ProjectCopy {
                embed_used_models: self.embed_used_models(),
            },
            &snapshot,
            scope,
        );
    }

    pub fn export_board_outline(self: &Rc<Self>, format: OutlineExportFormat) {
        let Some((snapshot, scope)) =
            self.require_accepted_scope(Some("Select a board before outline export."))
        else {
            return;
        };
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
            Err(CadJobError::Blocked(reason)) => self.complete(Completion::GenerationFailed {
                job_id,
                scope,
                reason,
                blocked: true,
            }),
            Err(CadJobError::Failed(reason) | CadJobError::Stale(reason)) => {
                self.complete(Completion::GenerationFailed {
                    job_id,
                    scope,
                    reason,
                    blocked: false,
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
#[path = "exports_tests.rs"]
mod tests;
