//! Session commands and effect execution. The same `Rc`-receiver facade and
//! effect executor run on both targets; browser-only work fans out to the
//! `platform` ports or the small `cfg` helpers below.
use super::*;
use crate::runtime_report::persist_report;
use boardstudio_application::{
    CommandOutcome, CommitOutcome, EditResolver, GestureBegin, GestureEndOutcome,
    MatrixCellSelection, Resolution, SelectionMode, SessionStep,
};
use boardstudio_model::model::{EditOperation, Position, Vec2};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::{JsCast, closure::Closure};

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
macro_rules! typed_commands {
    ($this:ident, $($receiver:tt)+) => {
        /// Resolve against the current accepted snapshot and return the in-memory result.
        pub fn commit(
            $($receiver)+,
            label: &str,
            resolver: EditResolver,
        ) -> Result<AcceptedSnapshot, String> {
            $this.commit_with(label, |accepted| resolver.resolve(accepted))
        }

        pub fn commit_with(
            $($receiver)+,
            label: &str,
            resolve: impl FnOnce(&AcceptedSnapshot) -> Resolution,
        ) -> Result<AcceptedSnapshot, String> {
            $this.apply_sync(|session| session.commit_edit(label, resolve))
                .map(CommitOutcome::snapshot)
        }

        pub fn undo($($receiver)+) -> Result<AcceptedSnapshot, String> {
            $this.apply_sync(Session::undo)
        }

        pub fn redo($($receiver)+) -> Result<AcceptedSnapshot, String> {
            $this.apply_sync(Session::redo)
        }

        pub fn review_electrical_remap(
            $($receiver)+,
            base_revision: u64,
            board_id: String,
            expected_fingerprint: String,
        ) -> Result<AcceptedSnapshot, String> {
            $this.apply_sync(|session| {
                session.review_electrical_remap(base_revision, board_id, expected_fingerprint)
            })
        }

        pub fn preview_edit(
            $($receiver)+,
            transaction_id: String,
            target_ids: Vec<String>,
            operation: EditOperation,
        ) -> Result<(), String> {
            $this.apply_sync(|session| session.preview_edit(transaction_id, target_ids, operation))
        }

        pub fn clear_preview(
            $($receiver)+,
            token: SnapshotToken,
            revision: u64,
            board_id: &str,
            transaction_id: &str,
        ) -> bool {
            $this.apply_sync(|session| session.clear_preview(token, revision, board_id, transaction_id))
                .unwrap_or(false)
        }

        pub fn select_parts(
            $($receiver)+,
            part_ids: Vec<String>,
            range_part_ids: Vec<String>,
            mode: SelectionMode,
        ) -> Result<(), String> {
            $this.apply_sync(|session| session.select_parts(part_ids, range_part_ids, mode))
        }

        pub fn select_matrix_cell(
            $($receiver)+,
            selection: MatrixCellSelection,
        ) -> Result<bool, String> {
            $this.apply_sync(|session| session.select_matrix_cell(selection))
        }

        pub fn navigate(
            $($receiver)+,
            board_id: String,
            instance_id: Option<String>,
        ) -> Result<(), String> {
            $this.apply_sync(|session| session.navigate(board_id, instance_id))
        }

        pub fn set_camera($($receiver)+, center: Vec2, zoom: f64) -> Result<(), String> {
            $this.apply_sync(|session| session.set_camera(center, zoom))
        }

        pub fn cancel_generation($($receiver)+) {
            let _ = $this.apply_sync(Session::cancel_generation);
        }

        pub fn begin_gesture($($receiver)+, req: GestureBegin) -> bool {
            $this.apply_sync(|session| session.begin_gesture(req)).unwrap_or(false)
        }

        pub fn gesture_sample(
            $($receiver)+,
            pointer_id: i64,
            positions: Vec<Position>,
            pixels_per_world: Option<f64>,
            alt: bool,
        ) {
            let _ = $this.apply_sync(|session| {
                session.gesture_sample(pointer_id, positions, pixels_per_world, alt)
            });
        }

        pub fn gesture_frame($($receiver)+, generation: u64) {
            let _ = $this.apply_sync(|session| session.gesture_frame(generation));
        }

        pub fn gesture_end(
            $($receiver)+,
            pointer_id: i64,
            final_positions: Vec<Position>,
            pixels_per_world: Option<f64>,
            alt: bool,
        ) -> Result<GestureEndOutcome, String> {
            $this.apply_sync(|session| {
                session.gesture_end(pointer_id, final_positions, pixels_per_world, alt)
            })
        }

        pub fn gesture_cancel($($receiver)+, pointer_id: i64) {
            let _ = $this.apply_sync(|session| session.gesture_cancel(pointer_id));
        }

        pub fn retry_save($($receiver)+) {
            let operation_id = $this.operation();
            $this.apply_async(|session| session.retry_save_op(operation_id));
        }

        pub fn close($($receiver)+) {
            let operation_id = $this.operation();
            $this.apply_async(|session| session.close_session(operation_id));
        }
    };
}

impl Runtime {
    typed_commands!(self, self: &Rc<Self>);

    pub fn start_generation(self: &Rc<Self>, scope: Scope) {
        if !self.allow_generation() {
            return;
        }
        let operation_id = self.operation();
        self.apply_async(|session| session.start_generation(operation_id, scope));
    }

    fn allow_generation(&self) -> bool {
        if self.mechanical_mount_initialization_pending() {
            self.report(
                "Finish preparing mounting locations before generating the mechanical assembly.",
            );
            return false;
        }
        true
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
            if self.previews.on_session_refresh(
                scope_changed,
                snapshot_changed,
                &self.workers,
                &self.session,
            ) {
                dirty |= DirtySlices::PREVIEWS;
            }
        }
        self.notify_dirty(dirty);
    }

    fn session_identity(&self) -> (u64, Option<SnapshotToken>) {
        let session = self.session.borrow();
        let token = session
            .read_model()
            .accepted
            .as_ref()
            .map(|snapshot| snapshot.token);
        (session.scope_epoch(), token)
    }

    pub(super) fn drive_effects(self: &Rc<Self>, effects: Vec<Effect>) {
        if effects.is_empty() {
            return;
        }
        let this = self.clone();
        let mut effects = VecDeque::from(effects);
        #[cfg(any(test, feature = "test-support"))]
        let finished = self.test.in_process_adapters.borrow().as_ref().map(|_| {
            let (finished, receive) = futures_channel::oneshot::channel();
            self.test.in_process_drives.borrow_mut().push(receive);
            finished
        });
        let task = this.clone();
        this.scheduler.spawn(async move {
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
            } => {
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
                return self.complete(Completion::Persist {
                    save_attempt_id,
                    result,
                });
            }
            Effect::Settled {
                operation_id,
                outcome,
                ..
            } => {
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
            Effect::CapturePointer { pointer_id } => {
                self.pointer_effect(true, pointer_id);
            }
            Effect::ReleasePointer { pointer_id } => {
                self.pointer_effect(false, pointer_id);
            }
            Effect::RequestFrame { generation } => {
                self.request_frame(generation);
            }
            Effect::CancelFrame { generation } => {
                self.cancel_frame(generation);
            }
            Effect::RunExport {
                operation_id,
                scope,
                snapshot,
            } => {
                let kind = self
                    .workers
                    .exports
                    .borrow()
                    .get(&operation_id)
                    .map(|state| state.kind.clone());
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
                            use boardstudio_model::model::{
                                OutlineExportFormat, OutlineExportRequest,
                            };
                            let (format, extension, media) = if *dxf {
                                (OutlineExportFormat::Dxf, "dxf", "application/dxf")
                            } else {
                                (OutlineExportFormat::Svg, "svg", "image/svg+xml")
                            };
                            let (board, contours) =
                                super::exports::outline_geometry(&snapshot, &scope)?;
                            let filename = format!("{name}.{extension}");
                            let file = boardstudio_core::artifact::outline::export_outline(
                                OutlineExportRequest {
                                    filename: filename.clone(),
                                    board: board.clone(),
                                    contours: contours.to_vec(),
                                    format,
                                },
                            )
                            .map_err(|error| error.message)?;
                            (file.content.into_bytes(), filename, Some(media))
                        }
                        ExportKind::ProjectCopy { embed_used_models } => (
                            self.pack_archive(operation_id, &snapshot, &scope, *embed_used_models)
                                .await?,
                            crate::archive_export::archive_filename(name),
                            None,
                        ),
                        ExportKind::Step => (
                            self.step_bytes(operation_id, &snapshot, &scope).await?,
                            authored_case_filename(&snapshot.document, &scope),
                            Some("model/step"),
                        ),
                        ExportKind::Mechanical { filename } => (
                            self.mechanical_package_bytes(operation_id, &snapshot, &scope)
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
                        self.apply_report(
                            RuntimeReport::status(format!("Saved {filename}.")).transient(),
                        );
                    }
                    Ok(token)
                }
                .await;
                return self.complete(Completion::Export {
                    operation_id,
                    result: result.map(|token| (token, scope)),
                });
            }
            Effect::RunGeneration {
                job_id,
                scope,
                snapshot,
                ..
            } => return self.generate(job_id, scope, snapshot).await,
            Effect::CancelJob { job_id } => {
                self.workers.cancel_generation_job(job_id);
            }
            Effect::CancelExport { operation_id } => {
                self.workers.cancel_export(operation_id);
            }
        }
        Vec::new()
    }
}

impl Runtime {
    #[cfg(target_arch = "wasm32")]
    fn pointer_effect(&self, capture: bool, pointer_id: i64) {
        if let (Some(surface), Ok(pointer)) =
            (self.surface.borrow().as_ref(), i32::try_from(pointer_id))
        {
            let svg = surface.as_web_sys();
            if capture {
                if let Err(error) = svg.set_pointer_capture(pointer) {
                    self.report(format!("Pointer capture failed: {error:?}"));
                }
            } else if svg.has_pointer_capture(pointer) {
                let _ = svg.release_pointer_capture(pointer);
            }
        }
    }

    /// No pointer capture natively; the old stub ignored these effects too.
    #[cfg(not(target_arch = "wasm32"))]
    fn pointer_effect(&self, _capture: bool, _pointer_id: i64) {}

    #[cfg(target_arch = "wasm32")]
    fn request_frame(self: &Rc<Self>, generation: u64) {
        if !self.frames.borrow().contains_key(&generation) {
            let weak = Rc::downgrade(self);
            let callback = Closure::<dyn FnMut(f64)>::new(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.gesture_frame(generation);
                    // Drop the executing callback after the browser returns from it.
                    let runtime = this.clone();
                    this.scheduler.spawn(async move {
                        runtime.frames.borrow_mut().remove(&generation);
                    });
                }
            });
            match web_sys::window()
                .ok_or_else(|| "window unavailable".to_owned())
                .and_then(|window| {
                    window
                        .request_animation_frame(callback.as_ref().unchecked_ref())
                        .map_err(|e| format!("{e:?}"))
                }) {
                Ok(handle) => {
                    self.frames
                        .borrow_mut()
                        .insert(generation, platform::Frame { handle, callback });
                }
                Err(error) => self.report(error),
            }
        }
    }

    /// No animation frames natively; tests drive `gesture_frame` explicitly.
    #[cfg(not(target_arch = "wasm32"))]
    fn request_frame(self: &Rc<Self>, _generation: u64) {}

    #[cfg(target_arch = "wasm32")]
    fn cancel_frame(&self, generation: u64) {
        if let Some(frame) = self.frames.borrow_mut().remove(&generation) {
            frame.cancel();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn cancel_frame(&self, _generation: u64) {}
}
