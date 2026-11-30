//! Export entry points, export leases and artifact generation.
use super::*;
use boardstudio_web_host::cad_jobs::CadReplyOutcome;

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
        let worker = self
            .workers
            .case_worker(scope, false)
            .map_err(CadJobError::Failed)?;
        worker
            .ready()
            .await
            .map_err(|error| CadJobError::Failed(error.to_string()))?;
        guard()?;
        let physical_fingerprint =
            crate::case_generation_lifecycle::physical_case_fingerprint(snapshot, scope);
        // Run `CadOperation::Preview`: the worker builds each exact body through
        // `preview_body` (warming the per-body B-rep + mesh cache), yields
        // cooperatively between bodies so cancellation lands promptly, and returns
        // per-body meshes without generating or transferring discarded STEP bytes.
        // Manufacturing exports run `ExportStep`/`ExportStl` on their own worker.
        let operation = CadOperation::Preview;
        let request = prepared_cad_request(
            format!("{job}-{operation:?}"),
            job.clone(),
            &prepared.identity,
            operation,
            prepared.prepared.clone(),
        );
        let reply = worker.request(request.clone()).await.map_err(|error| {
            worker.close();
            CadJobError::Failed(error.to_string())
        })?;
        guard()?;
        // A correlated provider refusal is safe to report without discarding the worker.
        // Worker transport failures arrive as request errors; malformed success is fatal too.
        let provider_refused = reply.outcome == CadReplyOutcome::Failed;
        let result = validate_reply(&request, reply, &prepared.identity);
        if !provider_refused && matches!(&result, Err(CadJobError::Failed(_))) {
            worker.close();
        }
        let mut result = result?;
        result.step = Vec::new();
        *self.previews.cad_scene.borrow_mut() = Some(Rc::new(CadScene {
            scope: scope.clone(),
            token: snapshot.token,
            snapshot: snapshot.clone(),
            result,
            prepared: prepared.prepared.clone(),
            physical_fingerprint,
            mechanical: prepared.mechanical_assembly.clone(),
            exact: true,
            contours,
        }));
        self.notify_dirty(DirtySlices::PREVIEWS);
        Ok(())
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
    fn blocked_preparation_preserves_the_shared_worker_slot() {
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
        *runtime.workers.cad_worker.borrow_mut() = Some((scope.clone(), worker.clone()));

        block_on(runtime.generate(job_id, scope.clone(), snapshot));
        assert!(matches!(
            runtime.model().generation,
            boardstudio_application::GenerationStatus::Blocked { .. }
        ));
        let reused = runtime.workers.case_worker(&scope, false).unwrap();
        assert!(Rc::ptr_eq(&worker, &reused));
    }

    #[test]
    fn generate_current_requests_preview_meshes_without_step_and_marks_scene_exact() {
        use crate::test_support::TestDoc;
        use boardstudio_model::model::Vec2;
        use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadReply, CadResult};

        let document = TestDoc::new("preview-case")
            .board("board", &[])
            .rect_outline(
                "board",
                Vec2 { x: 27.0, y: 22.0 },
                Vec2 { x: 32.0, y: 21.0 },
            )
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).expect("fixture opens");
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.accepted_snapshot().unwrap();
        let start = runtime
            .session
            .borrow_mut()
            .start_generation(OperationId(7), scope.clone());
        let job_id = start
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::RunGeneration { job_id, .. } => Some(*job_id),
                _ => None,
            })
            .expect("saved fixture starts generation");
        let worker = Rc::new(CadWorker::mock(|request| {
            assert_eq!(request.operation, CadOperation::Preview);
            let bodies = request
                .prepared
                .as_ref()
                .expect("preview request includes prepared case")
                .bodies
                .iter()
                .map(|body| CadBodyMesh {
                    id: body.body.id.clone(),
                    name: body.body.name.clone(),
                    positions: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                    normals: vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0],
                })
                .collect();
            Ok(CadReply {
                request_id: request.request_id.clone(),
                job_id: request.job_id.clone(),
                identity: request.identity.clone(),
                operation: request.operation,
                outcome: CadReplyOutcome::Completed,
                result: Some(CadResult {
                    revision: request.identity.revision,
                    step: Vec::new(),
                    mesh: None,
                    bodies,
                    ..CadResult::default()
                }),
                error: None,
            })
        }));
        *runtime.workers.cad_worker.borrow_mut() = Some((scope.clone(), worker));

        block_on(runtime.generate_current(job_id, &scope, &snapshot, &Cell::new(false)))
            .expect("mesh-only preview generation succeeds");
        let scene = runtime.cad_scene().expect("cad scene is published");
        assert!(scene.exact);
        assert!(scene.result.step.is_empty());
        assert!(scene.result.mesh.is_none());
        assert!(!scene.result.bodies.is_empty());
    }
}
