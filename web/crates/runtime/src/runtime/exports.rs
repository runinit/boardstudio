//! Export entry points, export leases and artifact generation.
use super::*;
use boardstudio_model::model::BodyRole;
use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadReplyOutcome};
use std::{future::poll_fn, task::Poll};

impl Runtime {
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
            Err(CadJobError::Cancelled) => Vec::new(),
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
            prepared: prepared.prepared,
            physical_fingerprint,
            mechanical: prepared.mechanical_assembly,
            exact: true,
            contours,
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
        if prepared.bodies.is_empty() {
            return Err(CadJobError::Failed(
                "Case assembly requires at least one body".into(),
            ));
        }
        let capacity = self.workers.case_preview_capacity(scope);
        let mut batches = vec![(Vec::new(), Vec::new()); capacity];
        for (index, body) in prepared.bodies.iter().enumerate() {
            let (indices, bodies) = &mut batches[body_pool_slot(body, capacity)];
            indices.push(index);
            bodies.push(body.clone());
        }

        let failed = Cell::new(false);
        let mut tasks = batches
            .into_iter()
            .enumerate()
            .filter(|(_, (_, bodies))| !bodies.is_empty())
            .map(|(slot, (indices, bodies))| {
                let failed = &failed;
                Some(Box::pin(async move {
                    if failed.get() {
                        return Err(CadJobError::Cancelled);
                    }
                    let worker = self
                        .workers
                        .case_preview_worker(scope, slot)
                        .map_err(CadJobError::Failed)?;
                    worker.ready().await.map_err(|error| {
                        worker.close();
                        CadJobError::Failed(error.to_string())
                    })?;
                    guard()?;
                    if failed.get() {
                        return Err(CadJobError::Cancelled);
                    }
                    let request = prepared_cad_request(
                        format!("{job}-Preview-w{slot}"),
                        job.to_owned(),
                        identity,
                        CadOperation::Preview,
                        PreparedCaseAssemblyIR {
                            revision: prepared.revision,
                            bodies,
                        },
                    );
                    let reply = worker.request(&request).await.map_err(|error| {
                        worker.close();
                        CadJobError::Failed(error.to_string())
                    })?;
                    guard()?;
                    // A correlated provider refusal leaves the worker and its cache usable.
                    let provider_refused = reply.outcome == CadReplyOutcome::Failed;
                    let result = validate_reply(&request, reply, identity);
                    if !provider_refused && matches!(&result, Err(CadJobError::Failed(_))) {
                        worker.close();
                    }
                    Ok(indices.into_iter().zip(result?.bodies))
                }))
            })
            .collect::<Vec<_>>();
        let mut failure = None;
        let mut meshes = Vec::<(usize, CadBodyMesh)>::with_capacity(prepared.bodies.len());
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
            if tasks.iter().any(Option::is_some) {
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
        if let Some(error) = failure {
            return Err(error);
        }
        meshes.sort_unstable_by_key(|(index, _)| *index);
        Ok(CadResult {
            revision: prepared.revision,
            bodies: meshes.into_iter().map(|(_, mesh)| mesh).collect(),
            ..CadResult::default()
        })
    }
    pub(super) fn require_export_current(
        &self,
        operation_id: OperationId,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<(), String> {
        if self.export_current(operation_id, snapshot.token, scope) {
            Ok(())
        } else {
            Err("Export lease is no longer current.".into())
        }
    }
}

fn body_pool_slot(body: &PreparedCaseIR, capacity: usize) -> usize {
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
    affinity % capacity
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
    use crate::test_support::{block_on, in_process_support::opened_session};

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
}
