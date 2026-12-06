//! Session commands and effect execution. The same `Rc`-receiver facade and
//! effect executor run on both targets; browser-only work fans out to the
//! `platform` ports.
use super::*;
use crate::runtime_report::persist_report;
use boardstudio_application::{
    CommandOutcome, CommitOutcome, EditResolver, GestureBegin, GestureEndOutcome,
    MatrixCellSelection, Resolution, SelectionMode, SessionStep,
};
use boardstudio_model::model::{EditOperation, Position, Vec2};
use boardstudio_web_host::dom;

#[cfg(any(test, feature = "test-support"))]
pub(super) const SESSION_SLICES: DirtySlices = DirtySlices::DOCUMENT
    .union(DirtySlices::SCENE)
    .union(DirtySlices::SELECTION)
    .union(DirtySlices::CAMERA)
    .union(DirtySlices::SCOPE)
    .union(DirtySlices::DURABILITY)
    .union(DirtySlices::INTERACTION);

// Both targets use the same typed Session facade. The browser receiver owns
// the Rc needed by its asynchronous effect executor.
impl Runtime {
    /// Resolve against the current accepted snapshot and return the in-memory result.
    pub fn commit(
        self: &Rc<Self>,
        label: &str,
        resolver: EditResolver,
    ) -> Result<AcceptedSnapshot, String> {
        self.commit_with(label, |accepted| resolver.resolve(accepted))
    }

    pub fn commit_with(
        self: &Rc<Self>,
        label: &str,
        resolve: impl FnOnce(&AcceptedSnapshot) -> Resolution,
    ) -> Result<AcceptedSnapshot, String> {
        self.apply_sync(|session| session.commit_edit(label, resolve))
            .map(CommitOutcome::snapshot)
    }

    pub fn undo(self: &Rc<Self>) -> Result<AcceptedSnapshot, String> {
        self.apply_sync(Session::undo)
    }

    pub fn redo(self: &Rc<Self>) -> Result<AcceptedSnapshot, String> {
        self.apply_sync(Session::redo)
    }

    pub fn review_electrical_remap(
        self: &Rc<Self>,
        base_revision: u64,
        board_id: String,
        expected_fingerprint: String,
    ) -> Result<AcceptedSnapshot, String> {
        self.apply_sync(|session| {
            session.review_electrical_remap(base_revision, board_id, expected_fingerprint)
        })
    }

    pub fn preview_edit(
        self: &Rc<Self>,
        transaction_id: String,
        target_ids: Vec<String>,
        operation: EditOperation,
    ) -> Result<(), String> {
        self.apply_sync(|session| session.preview_edit(transaction_id, target_ids, operation))
    }

    pub fn clear_preview(
        self: &Rc<Self>,
        token: SnapshotToken,
        revision: u64,
        board_id: &str,
        transaction_id: &str,
    ) -> bool {
        self.apply_sync(|session| session.clear_preview(token, revision, board_id, transaction_id))
            .unwrap_or(false)
    }

    pub fn select_parts(
        self: &Rc<Self>,
        part_ids: Vec<String>,
        range_part_ids: Vec<String>,
        mode: SelectionMode,
    ) -> Result<(), String> {
        self.apply_sync(|session| session.select_parts(part_ids, range_part_ids, mode))
    }

    pub fn select_matrix_cell(
        self: &Rc<Self>,
        selection: MatrixCellSelection,
    ) -> Result<bool, String> {
        self.apply_sync(|session| session.select_matrix_cell(selection))
    }

    pub fn navigate(
        self: &Rc<Self>,
        board_id: String,
        instance_id: Option<String>,
    ) -> Result<(), String> {
        self.apply_sync(|session| session.navigate(board_id, instance_id))
    }

    pub fn set_camera(self: &Rc<Self>, center: Vec2, zoom: f64) -> Result<(), String> {
        self.apply_sync(|session| session.set_camera(center, zoom))
    }

    pub fn cancel_generation(self: &Rc<Self>) {
        let _ = self.apply_sync(Session::cancel_generation);
    }

    pub fn begin_gesture(self: &Rc<Self>, req: GestureBegin) -> bool {
        self.apply_sync(|session| session.begin_gesture(req))
            .unwrap_or(false)
    }

    pub fn gesture_sample(
        self: &Rc<Self>,
        pointer_id: i64,
        positions: Vec<Position>,
        pixels_per_world: Option<f64>,
        alt: bool,
    ) {
        let _ = self.apply_sync(|session| {
            session.gesture_sample(pointer_id, positions, pixels_per_world, alt)
        });
    }

    pub fn gesture_frame(self: &Rc<Self>, generation: u64) {
        let _ = self.apply_sync(|session| session.gesture_frame(generation));
    }

    pub fn gesture_end(
        self: &Rc<Self>,
        pointer_id: i64,
        final_positions: Vec<Position>,
        pixels_per_world: Option<f64>,
        alt: bool,
    ) -> Result<GestureEndOutcome, String> {
        self.apply_sync(|session| {
            session.gesture_end(pointer_id, final_positions, pixels_per_world, alt)
        })
    }

    pub fn gesture_cancel(self: &Rc<Self>, pointer_id: i64) {
        let _ = self.apply_sync(|session| session.gesture_cancel(pointer_id));
    }

    pub fn retry_save(self: &Rc<Self>) {
        let operation_id = self.operation();
        self.apply_async(|session| session.retry_save_op(operation_id));
    }

    pub fn close(self: &Rc<Self>) {
        let operation_id = self.operation();
        self.apply_async(|session| session.close_session(operation_id));
    }

    pub fn start_generation(self: &Rc<Self>, scope: Scope) -> bool {
        let operation_id = self.operation();
        let before = self.session_identity();
        let step = self
            .session
            .borrow_mut()
            .start_generation(operation_id, scope);
        let admitted = step
            .effects
            .iter()
            .any(|e| matches!(e, Effect::RunGeneration { .. }));
        self.apply_step(step, before);
        admitted
    }

    pub(super) fn apply_sync<T>(
        self: &Rc<Self>,
        command: impl FnOnce(&mut Session) -> CommandOutcome<T>,
    ) -> Result<T, String> {
        let before = self.session_identity();
        let CommandOutcome {
            result,
            dirty,
            effects,
        } = command(&mut self.session.borrow_mut());
        self.apply_step(SessionStep { dirty, effects }, before);
        result
    }

    pub(super) fn apply_async(self: &Rc<Self>, command: impl FnOnce(&mut Session) -> SessionStep) {
        let before = self.session_identity();
        let step = command(&mut self.session.borrow_mut());
        self.apply_step(step, before);
    }

    fn apply_step(self: &Rc<Self>, step: SessionStep, before: (u64, Option<SnapshotToken>)) {
        self.refresh_after_session(before, step.dirty);
        #[cfg(any(test, feature = "test-support"))]
        if self.test.in_process_adapters.borrow().is_some() {
            self.test.held_effects.borrow_mut().extend(step.effects);
            return;
        }
        self.drive_effects(step.effects);
    }

    pub(super) fn complete(self: &Rc<Self>, event: Completion) -> Vec<Effect> {
        let before = self.session_identity();
        let persist = matches!(&event, Completion::Persist { .. });
        let mut step = self.session.borrow_mut().complete(event);
        if persist
            && let Some(report) = self
                .with_model(|model| persist_report(step.dirty, &model.durability, &step.effects))
        {
            step.dirty |= self.record_report(report);
        }
        self.refresh_after_session(before, step.dirty);
        step.effects
    }

    fn refresh_after_session(
        &self,
        (previous_scope_epoch, previous_snapshot): (u64, Option<SnapshotToken>),
        mut dirty: DirtySlices,
    ) {
        if dirty.intersects(DirtySlices::SCOPE | DirtySlices::DOCUMENT) {
            let (scope_epoch, snapshot) = self.session_identity();
            let scope_changed = scope_epoch != previous_scope_epoch;
            let snapshot_changed = snapshot != previous_snapshot;
            if scope_changed || snapshot_changed {
                self.cancel_collision_checks();
            }
            #[cfg(target_arch = "wasm32")]
            self.worker_lanes
                .retire_other_project(self.with_model(|model| {
                    model
                        .accepted
                        .as_ref()
                        .filter(|_| model.lifecycle != Lifecycle::Closed)
                        .map(|accepted| accepted.session_epoch)
                }));
            if self.previews.on_session_refresh(
                scope_changed,
                snapshot_changed,
                &self.workers,
                &self.session,
                &self.collision,
            ) {
                dirty |= DirtySlices::PREVIEWS;
            }
        }
        self.notify_dirty(dirty);
    }

    fn session_identity(&self) -> (u64, Option<SnapshotToken>) {
        let session = self.session.borrow();
        let token = session.read_model().accepted.as_ref().map(|s| s.token);
        (session.scope_epoch(), token)
    }

    pub(super) fn drive_effects(self: &Rc<Self>, effects: Vec<Effect>) {
        if effects.is_empty() {
            return;
        }
        let mut effects = VecDeque::from(effects);
        #[cfg(any(test, feature = "test-support"))]
        let finished = self.test.in_process_adapters.borrow().as_ref().map(|_| {
            let (finished, receive) = futures_channel::oneshot::channel();
            self.test.in_process_drives.borrow_mut().push(receive);
            finished
        });
        let task = self.clone();
        self.scheduler.spawn(async move {
            while let Some(effect) = effects.pop_front() {
                effects.extend(task.run(effect).await);
            }
            if task.with_model(|model| model.lifecycle == Lifecycle::Closed) {
                task.cancel_frames();
                task.workers.close_all();
            }
            #[cfg(any(test, feature = "test-support"))]
            if let Some(finished) = finished {
                let _ = finished.send(());
            }
        });
    }

    pub(super) async fn run(self: &Rc<Self>, effect: Effect) -> Vec<Effect> {
        match effect {
            Effect::Persist {
                document,
                save_attempt_id,
                ..
            } => return self.run_persist_effect(document, save_attempt_id).await,
            Effect::Settled {
                operation_id,
                outcome,
                ..
            } => self.handle_settled_effect(operation_id, outcome),
            Effect::CapturePointer { pointer_id } => self.pointer_effect(true, pointer_id),
            Effect::ReleasePointer { pointer_id } => self.pointer_effect(false, pointer_id),
            Effect::RequestFrame { generation } => self.request_frame(generation),
            Effect::CancelFrame { generation } => self.cancel_frame(generation),
            Effect::RunExport {
                operation_id,
                scope,
                snapshot,
            } => return self.run_export_effect(operation_id, scope, snapshot).await,
            Effect::RunGeneration {
                job_id,
                scope,
                snapshot,
                ..
            } => return self.generate(job_id, scope, snapshot).await,
            Effect::CancelJob { job_id } => self.workers.cancel_generation_job(job_id),
            Effect::CancelExport { operation_id } => self.workers.cancel_export(operation_id),
        }
        Vec::new()
    }

    /// Persistence family: save the document and its referenced assets.
    async fn run_persist_effect(
        self: &Rc<Self>,
        document: std::sync::Arc<ProjectDoc>,
        save_attempt_id: boardstudio_application::SaveAttemptId,
    ) -> Vec<Effect> {
        let assets: BTreeMap<String, Vec<u8>> = self
            .storage
            .assets
            .borrow()
            .iter()
            .filter(|(hash, _)| document.assets.iter().any(|a| &a.sha256 == *hash))
            .map(|(h, b)| (h.clone(), b.clone()))
            .collect();
        let persistence = self.storage.persistence.borrow().clone();
        let expected = persistence.observed_token(&document.id);
        let result = match persistence
            .save_document(&document, &assets, expected.as_ref())
            .await
        {
            Ok(_) => {
                self.storage
                    .assets
                    .borrow_mut()
                    .retain(|hash, _| !assets.contains_key(hash));
                SaveResult::Committed
            }
            Err(error) => SaveResult::Aborted(error.to_string()),
        };
        self.complete(Completion::Persist {
            save_attempt_id,
            result,
        })
    }

    /// Settled family: release the export lease and report terminal outcomes.
    fn handle_settled_effect(&self, operation_id: OperationId, outcome: TerminalOutcome) {
        let observed = self
            .operation_outcomes
            .settle(operation_id, outcome.clone());
        let lease = self.workers.exports.borrow_mut().remove(&operation_id);
        let kind = lease.as_ref().map(|state| &state.kind);
        let current = lease
            .as_ref()
            .is_none_or(|lease| self.snapshot_current(lease.token, &lease.scope))
            && (!matches!(kind, Some(ExportKind::Firmware))
                || self.workers.latest_firmware_export.get() == Some(operation_id));
        if current {
            if outcome == TerminalOutcome::Superseded && observed {
                self.notify_dirty(DirtySlices::STATUS);
            }
            if let Some(report) = terminal_report(outcome, kind) {
                self.apply_report(report);
            }
        }
    }

    /// Export family: build bytes for the leased kind, verify currency, and
    /// deliver them. PCB handoff may advance the delivery token past its
    /// wiring commit.
    async fn run_export_effect(
        self: &Rc<Self>,
        operation_id: OperationId,
        scope: Scope,
        snapshot: AcceptedSnapshot,
    ) -> Vec<Effect> {
        let kind = self
            .workers
            .exports
            .borrow()
            .get(&operation_id)
            .map(|s| s.kind.clone());
        let result = async {
            let kind = kind.ok_or("Export is no longer active.")?;
            self.require_export_current(operation_id, &snapshot, &scope)?;
            self.apply_report(RuntimeReport::status("Export started.").transient());
            let name = &snapshot.document.name;
            let mut token = snapshot.token;
            let zip = |bytes, suffix: &str| {
                (
                    bytes,
                    format!("{name}-{suffix}.zip"),
                    Some("application/zip"),
                )
            };
            let (bytes, filename, media_type) = match &kind {
                ExportKind::BoardOutline { dxf } => {
                    use boardstudio_model::model::{OutlineExportFormat, OutlineExportRequest};
                    let (format, extension, media) = if *dxf {
                        (OutlineExportFormat::Dxf, "dxf", "application/dxf")
                    } else {
                        (OutlineExportFormat::Svg, "svg", "image/svg+xml")
                    };
                    let (board, contours) = super::exports::outline_geometry(&snapshot, &scope)?;
                    let filename = format!("{name}.{extension}");
                    let file =
                        boardstudio_core::artifact::outline::export_outline(OutlineExportRequest {
                            filename: filename.clone(),
                            board: board.clone(),
                            contours: contours.to_vec(),
                            format,
                        })
                        .map_err(|error| error.message)?;
                    (file.content.into_bytes(), filename, Some(media))
                }
                ExportKind::ProjectCopy { embed_used_models } => (
                    self.pack_archive(operation_id, &snapshot, &scope, *embed_used_models)
                        .await?,
                    crate::archive_export::archive_filename(name),
                    None,
                ),
                ExportKind::Mechanical {
                    filename,
                    package_scope,
                } => (
                    self.mechanical_package_bytes(operation_id, &snapshot, &scope, *package_scope)
                        .await?,
                    filename.clone(),
                    Some("application/zip"),
                ),
                ExportKind::PcbHandoff { draft } => {
                    let (bytes, accepted) = self
                        .pcb_handoff_bytes(operation_id, &snapshot, &scope, *draft)
                        .await?;
                    token = accepted;
                    zip(
                        bytes,
                        if *draft {
                            "draft-pcb-handoff"
                        } else {
                            "pcb-handoff"
                        },
                    )
                }
                ExportKind::KeycapsStl => zip(
                    self.keycaps_stl_bytes(operation_id, &snapshot, &scope)
                        .await?,
                    "keycaps",
                ),
                ExportKind::Footprints => zip(
                    self.footprint_export_bytes(operation_id, &snapshot, &scope)
                        .await?,
                    "footprints",
                ),
                ExportKind::Firmware => {
                    zip(self.firmware_bytes(operation_id, &snapshot, &scope)?, "zmk")
                }
            };
            if !self.export_current(operation_id, token, &scope) {
                return Err("Export scope changed before delivery.".into());
            }
            self.deliver_export(&bytes, &filename, media_type)?;
            if matches!(kind, ExportKind::BoardOutline { .. }) {
                self.apply_report(RuntimeReport::status(format!("Saved {filename}.")).transient());
            }
            Ok(token)
        }
        .await;
        self.complete(Completion::Export {
            operation_id,
            result: result.map(|token| (token, scope)),
        })
    }
}

impl Runtime {
    fn pointer_effect(&self, capture: bool, pointer_id: i64) {
        if let (Some(surface), Ok(pointer)) =
            (self.surface.borrow().as_ref(), i32::try_from(pointer_id))
        {
            if capture {
                if let Err(error) = dom::try_capture_pointer(surface, pointer) {
                    self.report(format!("Pointer capture failed: {error}"));
                }
            } else if dom::has_pointer_capture(surface, pointer) {
                dom::release_pointer(surface, pointer);
            }
        }
    }

    fn request_frame(self: &Rc<Self>, generation: u64) {
        if self.frames.borrow().contains_key(&generation) {
            return;
        }
        let weak = Rc::downgrade(self);
        match platform::request_frame(move |_| {
            if let Some(this) = weak.upgrade() {
                this.gesture_frame(generation);
                // Drop the executing callback after the browser returns from it.
                let runtime = this.clone();
                this.scheduler.spawn(async move {
                    runtime.frames.borrow_mut().remove(&generation);
                });
            }
        }) {
            Ok(Some(frame)) => {
                self.frames.borrow_mut().insert(generation, frame);
            }
            Ok(None) => {}
            Err(error) => self.report(error),
        }
    }

    fn cancel_frame(&self, generation: u64) {
        if let Some(frame) = self.frames.borrow_mut().remove(&generation) {
            frame.cancel();
        }
    }
}
