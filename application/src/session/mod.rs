//! Main-thread document session and host-owned effects.
//!
//! This crate deliberately contains no browser handles. A host runs each emitted effect and
//! returns its completion through [`Session::complete`].

mod gesture;
mod jobs;
mod persistence;
mod selection;
mod types;

use crate::interactions::SnapGuide;
use boardstudio_core_engine::{CommittedScene, CoreEngine, EditOutcome};
use boardstudio_model::model::{
    EditCommand, EditOperation, EditPhase, Matrix, MatrixScene, Position, ProjectDoc, Vec2,
};
use gesture::Gesture;
use persistence::{PendingOpen, PendingSave};
use std::sync::Arc;
pub use types::*;

pub struct Session {
    model: ReadModel,
    core: CoreEngine,
    display_preview_transaction_id: Option<String>,
    pending_save: Option<PendingSave>,
    pending_open: Option<PendingOpen>,
    next_save: u64,
    next_token: u64,
    next_gesture: u64,
    next_job: u64,
    next_tx: u64,
    scope_epoch: u64,
    active_job: Option<(JobId, OperationId, Scope)>,
    exports: Vec<(OperationId, Scope, SnapshotToken)>,
    close_operation: Option<OperationId>,
    gesture: Option<Gesture>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub fn new() -> Self {
        Self {
            model: ReadModel::default(),
            core: CoreEngine::new(),
            display_preview_transaction_id: None,
            pending_save: None,
            pending_open: None,
            next_save: 1,
            next_token: 1,
            next_gesture: 1,
            next_job: 1,
            next_tx: 1,
            scope_epoch: 0,
            active_job: None,
            exports: vec![],
            close_operation: None,
            gesture: None,
        }
    }
    pub fn read_model(&self) -> &ReadModel {
        &self.model
    }

    /// Monotonic scope epoch: advanced once per command that changes the scope
    /// tuple (`active_board_id`, `active_instance_id`, accepted session epoch or
    /// document id), so `Scope` equality catches A→B→A board round-trips.
    pub fn scope_epoch(&self) -> u64 {
        self.scope_epoch
    }

    pub fn project_matrices(
        &self,
        base_revision: u64,
        matrices: Vec<Matrix>,
    ) -> Result<Vec<MatrixScene>, String> {
        self.core
            .project_matrices(base_revision, matrices)
            .map(|(_, scenes)| scenes)
    }

    pub fn scope(&self) -> Option<Scope> {
        let accepted = self.model.accepted.as_ref()?;
        Some(Scope {
            session_epoch: accepted.session_epoch,
            scope_epoch: self.scope_epoch,
            document_id: accepted.document.id.clone(),
            board_id: self.model.active_board_id.clone(),
            instance_id: self.model.active_instance_id.clone(),
        })
    }
    /// Whether an asynchronous export is still owned by this session and its
    /// captured document, board, instance, and snapshot remain current.
    /// Checking membership also closes the cancellation window before a host
    /// has processed the corresponding `CancelExport` effect.
    pub fn export_is_current(
        &self,
        operation_id: OperationId,
        token: SnapshotToken,
        scope: &Scope,
    ) -> bool {
        self.exports
            .iter()
            .any(|(operation, captured_scope, captured_token)| {
                *operation == operation_id && captured_scope == scope && *captured_token == token
            })
            && self.snapshot_is_current(token, scope)
    }

    fn scope_is_current(&self, scope: &Scope) -> bool {
        self.scope_epoch == scope.scope_epoch
            && self.model.accepted.as_ref().is_some_and(|snapshot| {
                snapshot.session_epoch == scope.session_epoch
                    && snapshot.document.id == scope.document_id
            })
            && self.model.active_board_id == scope.board_id
            && self.model.active_instance_id == scope.instance_id
    }
    pub fn snapshot_is_current(&self, token: SnapshotToken, scope: &Scope) -> bool {
        self.model
            .accepted
            .as_ref()
            .is_some_and(|s| s.token == token)
            && self.scope_is_current(scope)
    }
}

/// Internal result of a Core mutation: the typed value sync commands return
/// inline instead of an `Effect::Settled`.
enum MutateResult {
    Committed(AcceptedSnapshot),
    Preview,
    Rejected(String),
}

/// Lightweight pre/post fingerprint of every `DirtySlices` slice. Documents and
/// scenes compare by `Arc` identity plus revision (commits always install a new
/// `Arc`); small owned fields compare by value.
struct DirtyProbe {
    doc: Option<(Arc<ProjectDoc>, u64)>,
    lifecycle: Lifecycle,
    last_error: Option<String>,
    scene: Option<Arc<boardstudio_model::model::SceneDelta>>,
    preview: Option<Arc<boardstudio_model::model::SceneDelta>>,
    snap_guide: Option<SnapGuide>,
    selection: Vec<String>,
    anchor: Option<String>,
    selection_mode: SelectionMode,
    camera: CameraState,
    board: String,
    instance: Option<String>,
    scope_doc: Option<(SessionEpoch, String)>,
    durability: Durability,
    gesture_view: Option<GestureView>,
    generation: GenerationStatus,
}

fn opt_arc_eq<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

impl DirtyProbe {
    fn scope_changed(&self, before: &DirtyProbe) -> bool {
        self.board != before.board
            || self.instance != before.instance
            || self.scope_doc != before.scope_doc
    }
}

impl Session {
    fn dirty_probe(&self) -> DirtyProbe {
        DirtyProbe {
            doc: self
                .model
                .accepted
                .as_ref()
                .map(|snapshot| (snapshot.document.clone(), snapshot.document.revision)),
            lifecycle: self.model.lifecycle.clone(),
            last_error: self.model.last_error.clone(),
            scene: self
                .model
                .accepted
                .as_ref()
                .map(|snapshot| snapshot.scene.clone()),
            preview: self.model.display_preview.clone(),
            snap_guide: self.model.snap_guide.clone(),
            selection: self.model.selected_part_ids.clone(),
            anchor: self.model.selection_anchor_id.clone(),
            selection_mode: self.model.selection_mode,
            camera: self.model.camera,
            board: self.model.active_board_id.clone(),
            instance: self.model.active_instance_id.clone(),
            scope_doc: self
                .model
                .accepted
                .as_ref()
                .map(|snapshot| (snapshot.session_epoch, snapshot.document.id.clone())),
            durability: self.model.durability.clone(),
            gesture_view: self.model.gesture.clone(),
            generation: self.model.generation.clone(),
        }
    }

    fn dirty_diff(before: &DirtyProbe, after: &DirtyProbe) -> DirtySlices {
        let mut dirty = DirtySlices::NONE;
        let doc_same = match (&before.doc, &after.doc) {
            (Some((a, rev_a)), Some((b, rev_b))) => Arc::ptr_eq(a, b) && rev_a == rev_b,
            (None, None) => true,
            _ => false,
        };
        if !doc_same || after.lifecycle != before.lifecycle || after.last_error != before.last_error
        {
            dirty.insert(DirtySlices::DOCUMENT);
        }
        if !opt_arc_eq(&before.scene, &after.scene)
            || !opt_arc_eq(&before.preview, &after.preview)
            || after.snap_guide != before.snap_guide
        {
            dirty.insert(DirtySlices::SCENE);
        }
        if after.selection != before.selection
            || after.anchor != before.anchor
            || after.selection_mode != before.selection_mode
        {
            dirty.insert(DirtySlices::SELECTION);
        }
        if after.camera != before.camera {
            dirty.insert(DirtySlices::CAMERA);
        }
        if after.scope_changed(before) {
            dirty.insert(DirtySlices::SCOPE);
        }
        if after.durability != before.durability {
            dirty.insert(DirtySlices::DURABILITY);
        }
        if after.gesture_view != before.gesture_view || after.generation != before.generation {
            dirty.insert(DirtySlices::INTERACTION);
        }
        dirty
    }

    fn finish_command<T>(
        &mut self,
        before: &DirtyProbe,
        result: Result<T, String>,
        effects: Vec<Effect>,
    ) -> CommandOutcome<T> {
        let after = self.dirty_probe();
        if after.scope_changed(before) {
            self.scope_epoch += 1;
        }
        CommandOutcome {
            result,
            dirty: Self::dirty_diff(before, &after),
            effects,
        }
    }

    fn finish_step(
        &mut self,
        before: &DirtyProbe,
        effects: Vec<Effect>,
        explicit: DirtySlices,
    ) -> SessionStep {
        let after = self.dirty_probe();
        if after.scope_changed(before) {
            self.scope_epoch += 1;
        }
        SessionStep {
            dirty: Self::dirty_diff(before, &after).union(explicit),
            effects,
        }
    }
}

impl Session {
    /// Resolve `resolve` against the live accepted snapshot and commit the
    /// resulting edit synchronously. Returns the outcome inline; `effects`
    /// never contains `Effect::Settled`.
    pub fn commit_edit(
        &mut self,
        label: &str,
        resolve: impl FnOnce(&AcceptedSnapshot) -> Resolution,
    ) -> CommandOutcome<CommitOutcome> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        let result = self.commit_edit_inner(label, resolve, &mut effects);
        self.finish_command(&before, result, effects)
    }

    fn commit_edit_inner(
        &mut self,
        label: &str,
        resolve: impl FnOnce(&AcceptedSnapshot) -> Resolution,
        effects: &mut Vec<Effect>,
    ) -> Result<CommitOutcome, String> {
        if self.model.lifecycle == Lifecycle::Closed {
            return Err("session is closed".into());
        }
        if self.model.lifecycle == Lifecycle::Closing {
            return Err("no editable project is open".into());
        }
        let Some(accepted) = self.model.accepted.as_ref() else {
            return Err("open a project before editing".into());
        };
        let command = match resolve(accepted) {
            Resolution::Submit(mut command) if command.phase == EditPhase::Commit => {
                command.base_revision = accepted.document.revision;
                if command.transaction_id.is_empty() {
                    let tx = self.next_tx;
                    self.next_tx += 1;
                    command.transaction_id = format!("m1-{label}-{tx}");
                }
                command
            }
            Resolution::Unchanged => {
                return Ok(CommitOutcome::Unchanged(accepted.clone()));
            }
            Resolution::Retire(reason) => return Err(reason),
            _ => return Err("a resolved edit must be a commit".into()),
        };
        match self.apply_edit_inner(command, false, effects) {
            MutateResult::Committed(snapshot) => Ok(CommitOutcome::Committed(snapshot)),
            MutateResult::Rejected(reason) => Err(reason),
            MutateResult::Preview => match self.model.accepted.clone() {
                // Commit-phase commands never produce previews.
                Some(snapshot) => Ok(CommitOutcome::Unchanged(snapshot)),
                None => Err("no editable project is open".into()),
            },
        }
    }

    pub fn undo(&mut self) -> CommandOutcome<AcceptedSnapshot> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        let result = Self::committed_or(self.mutate_inner(
            None,
            false,
            None,
            |core| core.undo().map(EditOutcome::Committed),
            &mut effects,
        ));
        self.finish_command(&before, result, effects)
    }

    pub fn redo(&mut self) -> CommandOutcome<AcceptedSnapshot> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        let result = Self::committed_or(self.mutate_inner(
            None,
            false,
            None,
            |core| core.redo().map(EditOutcome::Committed),
            &mut effects,
        ));
        self.finish_command(&before, result, effects)
    }

    pub fn review_electrical_remap(
        &mut self,
        base_revision: u64,
        board_id: String,
        expected_fingerprint: String,
    ) -> CommandOutcome<AcceptedSnapshot> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        let result = Self::committed_or(self.mutate_inner(
            Some(base_revision),
            false,
            None,
            |core| {
                core.review_electrical_remap(base_revision, board_id, expected_fingerprint)
                    .map(EditOutcome::Committed)
            },
            &mut effects,
        ));
        self.finish_command(&before, result, effects)
    }

    /// A document mutation owned by an active export. Only the matching export
    /// owner may advance its captured snapshot token; anything else reports
    /// `ExportCommitOutcome::Superseded`.
    pub fn export_commit(
        &mut self,
        export_operation_id: OperationId,
        token: SnapshotToken,
        scope: Scope,
        commit: ExportCommitRequest,
    ) -> CommandOutcome<ExportCommitOutcome> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        let result =
            self.export_commit_inner(export_operation_id, token, &scope, commit, &mut effects);
        self.finish_command(&before, result, effects)
    }

    fn export_commit_inner(
        &mut self,
        export_operation_id: OperationId,
        token: SnapshotToken,
        scope: &Scope,
        commit: ExportCommitRequest,
        effects: &mut Vec<Effect>,
    ) -> Result<ExportCommitOutcome, String> {
        if !self.export_is_current(export_operation_id, token, scope) {
            return Ok(ExportCommitOutcome::Superseded);
        }
        let revision = match &commit {
            ExportCommitRequest::ApplyElectrical { plan, .. }
            | ExportCommitRequest::ProtectElectricalHandoff { plan } => plan.revision,
        };
        let board_id = scope.board_id.clone();
        match self.mutate_inner(
            Some(revision),
            false,
            Some(export_operation_id),
            |core| {
                match commit {
                    ExportCommitRequest::ApplyElectrical { plan, draft } => {
                        core.apply_electrical(revision, plan, draft)
                    }
                    ExportCommitRequest::ProtectElectricalHandoff { plan } => {
                        core.protect_electrical_handoff(revision, board_id, plan)
                    }
                }
                .map(EditOutcome::Committed)
            },
            effects,
        ) {
            MutateResult::Committed(snapshot) => Ok(ExportCommitOutcome::Committed(snapshot)),
            MutateResult::Rejected(reason) => Err(reason),
            MutateResult::Preview => Err("export commit produced a preview".into()),
        }
    }

    /// Display a transient edit preview. Commits go through [`Session::commit_edit`].
    pub fn preview_edit(
        &mut self,
        transaction_id: String,
        target_ids: Vec<String>,
        operation: EditOperation,
    ) -> CommandOutcome<()> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        let base_revision = self
            .model
            .accepted
            .as_ref()
            .map_or(0, |snapshot| snapshot.document.revision);
        let result = match self.apply_edit_inner(
            EditCommand {
                base_revision,
                transaction_id,
                phase: EditPhase::Preview,
                target_ids,
                operation,
            },
            false,
            &mut effects,
        ) {
            MutateResult::Preview | MutateResult::Committed(_) => Ok(()),
            MutateResult::Rejected(reason) => Err(reason),
        };
        self.finish_command(&before, result, effects)
    }

    /// Retire a transient Core preview only while its captured accepted source
    /// is current. Returns `true` when the preview was current (and cleared).
    pub fn clear_preview(
        &mut self,
        token: SnapshotToken,
        revision: u64,
        board_id: &str,
        transaction_id: &str,
    ) -> CommandOutcome<bool> {
        let before = self.dirty_probe();
        let current = self.model.accepted.as_ref().is_some_and(|accepted| {
            accepted.token == token
                && accepted.document.revision == revision
                && self.model.active_board_id == board_id
        });
        if current && self.display_preview_transaction_id.as_deref() == Some(transaction_id) {
            self.model.display_preview = None;
            self.model.snap_guide = None;
            self.display_preview_transaction_id = None;
        }
        self.finish_command(&before, Ok(current), Vec::new())
    }

    pub fn navigate(
        &mut self,
        board_id: String,
        instance_id: Option<String>,
    ) -> CommandOutcome<()> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        let result = self.navigate_inner(board_id, instance_id, &mut effects);
        self.finish_command(&before, result, effects)
    }

    fn navigate_inner(
        &mut self,
        board_id: String,
        instance_id: Option<String>,
        effects: &mut Vec<Effect>,
    ) -> Result<(), String> {
        if self.model.lifecycle == Lifecycle::Closed {
            return Err("session is closed".into());
        }
        if let Some(snapshot) = &self.model.accepted {
            let (board_ok, instance_ok) = {
                let document = crate::resolved_document(&snapshot.document);
                let board_ok = document.boards.iter().any(|board| board.id == board_id);
                let instance_ok = instance_id.as_ref().is_none_or(|id| {
                    document.hardware.as_ref().is_some_and(|h| {
                        h.instances
                            .iter()
                            .any(|i| &i.id == id && i.board_id == board_id)
                    })
                });
                (board_ok, instance_ok)
            };
            if board_ok && instance_ok {
                if self.model.active_board_id == board_id
                    && self.model.active_instance_id == instance_id
                {
                    return Ok(());
                }
                self.model.active_board_id = board_id;
                self.model.active_instance_id = instance_id;
                self.invalidate_gesture(effects);
                self.cancel_job(effects);
                self.model.generation = GenerationStatus::Idle;
                self.retain_export(None, effects);
                Ok(())
            } else {
                Err("board or instance is not in the accepted document".into())
            }
        } else {
            Err("no accepted document is open".into())
        }
    }

    pub fn set_camera(&mut self, center: Vec2, zoom: f64) -> CommandOutcome<()> {
        let before = self.dirty_probe();
        let result = if self.model.lifecycle == Lifecycle::Closed {
            Err("session is closed".into())
        } else if center.x.is_finite() && center.y.is_finite() && zoom.is_finite() && zoom > 0.0 {
            self.model.camera = CameraState { center, zoom };
            Ok(())
        } else {
            Err("camera values must be finite and zoom positive".into())
        };
        self.finish_command(&before, result, Vec::new())
    }

    /// Project a history-style mutation (undo/redo/remap) onto its snapshot.
    /// These paths map `CommittedScene` directly, so `Preview` is unreachable.
    fn committed_or(result: MutateResult) -> Result<AcceptedSnapshot, String> {
        match result {
            MutateResult::Committed(snapshot) => Ok(snapshot),
            MutateResult::Rejected(reason) => Err(reason),
            MutateResult::Preview => Err("history command produced a preview".into()),
        }
    }

    fn apply_edit_inner(
        &mut self,
        command: EditCommand,
        gesture: bool,
        effects: &mut Vec<Effect>,
    ) -> MutateResult {
        self.mutate_inner(
            Some(command.base_revision),
            gesture,
            None,
            |core| core.apply_edit(command),
            effects,
        )
    }

    fn mutate_inner(
        &mut self,
        revision: Option<u64>,
        gesture: bool,
        export_owner: Option<OperationId>,
        apply: impl FnOnce(&mut CoreEngine) -> Result<EditOutcome, String>,
        effects: &mut Vec<Effect>,
    ) -> MutateResult {
        if matches!(self.model.lifecycle, Lifecycle::Closing | Lifecycle::Closed)
            || self.model.accepted.is_none()
        {
            return MutateResult::Rejected("no editable project is open".into());
        }
        if revision.is_some_and(|revision| {
            self.model
                .accepted
                .as_ref()
                .is_none_or(|s| s.document.revision != revision)
        }) {
            if gesture {
                self.clear_gesture(effects);
            }
            return MutateResult::Rejected("captured edit revision is stale".into());
        }
        match apply(&mut self.core) {
            Ok(EditOutcome::Preview(scene)) => {
                self.display_preview_transaction_id = Some(scene.transaction_id.clone());
                self.model.display_preview = Some(Arc::new(scene));
                MutateResult::Preview
            }
            Ok(EditOutcome::Committed(CommittedScene { scene, document })) => {
                let epoch = self.epoch();
                self.cancel_job(effects);
                self.model.generation = GenerationStatus::Idle;
                self.retain_export(export_owner, effects);
                let token = SnapshotToken(self.next_token);
                self.next_token += 1;
                let snapshot = AcceptedSnapshot {
                    token,
                    session_epoch: epoch,
                    document: Arc::new(document),
                    scene: Arc::new(scene),
                };
                let revision = snapshot.document.revision;
                self.model.accepted = Some(snapshot.clone());
                if export_owner.is_some()
                    && let Some(retained) = self.exports.first_mut()
                {
                    retained.2 = token;
                }
                self.model.display_preview = None;
                self.display_preview_transaction_id = None;
                self.model.durability = Durability::Saving { revision };
                self.model.last_error = None;
                self.reconcile_selection_and_board();
                self.model.lifecycle = Lifecycle::Ready;
                if gesture {
                    self.clear_gesture(effects);
                } else {
                    self.invalidate_gesture(effects);
                }
                self.start_save(None, effects);
                MutateResult::Committed(snapshot)
            }
            Err(message) => {
                self.model.last_error = Some(message.clone());
                if gesture {
                    self.clear_gesture(effects);
                }
                MutateResult::Rejected(message)
            }
        }
    }

    /// Apply an async host-I/O completion. Keeps `Effect::Settled` inside
    /// `effects` for async lifecycle observation.
    pub fn complete(&mut self, completion: Completion) -> SessionStep {
        let before = self.dirty_probe();
        let completes_open = matches!(
            &completion,
            Completion::Persist {
                save_attempt_id,
                result: SaveResult::Committed,
            } if self
                .pending_open
                .as_ref()
                .is_some_and(|pending| pending.save_attempt_id == *save_attempt_id)
        );
        let mut effects = Vec::new();
        match completion {
            Completion::Persist {
                save_attempt_id,
                result,
            } => self.persist_completed(save_attempt_id, result, &mut effects),
            Completion::GenerationFinished {
                job_id,
                scope,
                exact,
            } => {
                self.finish_generation(
                    job_id,
                    &scope,
                    GenerationStatus::Ready { job_id, exact },
                    TerminalOutcome::Completed,
                    &mut effects,
                );
            }
            Completion::GenerationFailed {
                job_id,
                scope,
                reason,
                blocked,
            } => {
                let (status, outcome) = if blocked {
                    (
                        GenerationStatus::Blocked {
                            job_id,
                            reason: reason.clone(),
                        },
                        TerminalOutcome::Rejected(reason),
                    )
                } else {
                    (
                        GenerationStatus::Failed {
                            job_id,
                            reason: reason.clone(),
                        },
                        TerminalOutcome::ExecutorFailed(reason),
                    )
                };
                self.finish_generation(job_id, &scope, status, outcome, &mut effects);
            }
            Completion::Export {
                operation_id,
                result,
            } => self.complete_export(operation_id, result, &mut effects),
        }
        if self.pending_save.is_none()
            && let Some(operation_id) = self.close_operation.take()
        {
            self.finish_close(operation_id, &mut effects);
        }
        // Publishing a pending open resets every document-owned slice, even
        // when a slice (e.g. an already-empty selection) compares equal.
        let explicit = if completes_open {
            DirtySlices::DOCUMENT
                | DirtySlices::SCENE
                | DirtySlices::SELECTION
                | DirtySlices::SCOPE
                | DirtySlices::DURABILITY
                | DirtySlices::INTERACTION
        } else {
            DirtySlices::NONE
        };
        self.finish_step(&before, effects, explicit)
    }

    fn reject(&mut self, operation: OperationId, reason: &str, effects: &mut Vec<Effect>) {
        self.settle(operation, TerminalOutcome::Rejected(reason.into()), effects);
    }

    fn settle(
        &mut self,
        operation_id: OperationId,
        outcome: TerminalOutcome,
        effects: &mut Vec<Effect>,
    ) {
        effects.push(Effect::Settled {
            operation_id,
            outcome,
        });
    }

    fn epoch(&self) -> SessionEpoch {
        self.model
            .accepted
            .as_ref()
            .map_or(SessionEpoch(0), |s| s.session_epoch)
    }
}
