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
use boardstudio_core::{CommittedScene, CoreEngine, EditOutcome};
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
        self.model.accepted.as_ref().is_some_and(|snapshot| {
            snapshot.session_epoch == scope.session_epoch
                && snapshot.document.id == scope.document_id
        }) && self.model.active_board_id == scope.board_id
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
    doc: Option<(usize, u64)>,
    lifecycle: Lifecycle,
    last_error: Option<String>,
    scene: Option<usize>,
    preview: Option<usize>,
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
            doc: self.model.accepted.as_ref().map(|snapshot| {
                (
                    Arc::as_ptr(&snapshot.document) as usize,
                    snapshot.document.revision,
                )
            }),
            lifecycle: self.model.lifecycle.clone(),
            last_error: self.model.last_error.clone(),
            scene: self
                .model
                .accepted
                .as_ref()
                .map(|snapshot| Arc::as_ptr(&snapshot.scene) as usize),
            preview: self
                .model
                .display_preview
                .as_ref()
                .map(|preview| Arc::as_ptr(preview) as usize),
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
        if after.doc != before.doc
            || after.lifecycle != before.lifecycle
            || after.last_error != before.last_error
        {
            dirty.insert(DirtySlices::DOCUMENT);
        }
        if after.scene != before.scene
            || after.preview != before.preview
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

/// Async owners retired by a sync command, captured before it runs so the
/// Wave 1–3 `submit` shim can re-emit their legacy `Cancelled` settlements.
struct LegacyProbe {
    job_op: Option<OperationId>,
    export_ops: Vec<OperationId>,
    gesture_op: Option<OperationId>,
}

fn landing_of(snapshot: &AcceptedSnapshot) -> Landing {
    Landing {
        revision: snapshot.document.revision,
        token: snapshot.token,
    }
}

impl Session {
    fn legacy_probe(&self) -> LegacyProbe {
        LegacyProbe {
            job_op: self.active_job.as_ref().map(|(_, op, _)| *op),
            export_ops: self.exports.iter().map(|(op, _, _)| *op).collect(),
            gesture_op: self.gesture.as_ref().and_then(|gesture| gesture.op()),
        }
    }

    fn push_legacy_cancellations(&mut self, before: &LegacyProbe, legacy: &mut Vec<Effect>) {
        if let Some(op) = before.job_op
            && !self
                .active_job
                .as_ref()
                .is_some_and(|(_, active, _)| *active == op)
        {
            self.settle(op, TerminalOutcome::Cancelled, legacy);
        }
        for op in &before.export_ops {
            if !self.exports.iter().any(|(active, _, _)| active == op) {
                self.settle(*op, TerminalOutcome::Cancelled, legacy);
            }
        }
    }

    /// Translate a sync `CommandOutcome` back to legacy effects: cascading
    /// `Cancelled` settlements for retired async owners, then the primary
    /// settlement. Temporary Wave 1–3 shim; deleted with `Event` in Wave 4.
    fn legacy_sync<T>(
        &mut self,
        operation_id: OperationId,
        before: LegacyProbe,
        outcome: CommandOutcome<T>,
        map: impl FnOnce(Result<T, String>) -> (TerminalOutcome, Option<Landing>),
    ) -> Vec<Effect> {
        let CommandOutcome {
            result,
            effects: non_settled,
            ..
        } = outcome;
        let (terminal, landing) = map(result);
        self.legacy_effects(
            &before,
            non_settled,
            true,
            Some((operation_id, terminal, landing)),
        )
    }

    /// Assemble legacy shim effects in legacy order: host effects, cascading
    /// `Cancelled` settlements, the primary settlement, and any trailing
    /// `Persist` last (legacy settles before scheduling the background save).
    fn legacy_effects(
        &mut self,
        before: &LegacyProbe,
        non_settled: Vec<Effect>,
        settle_retired_gesture: bool,
        primary: Option<(OperationId, TerminalOutcome, Option<Landing>)>,
    ) -> Vec<Effect> {
        let mut legacy = non_settled;
        let saves = split_trailing_saves(&mut legacy);
        self.push_legacy_cancellations(before, &mut legacy);
        if settle_retired_gesture
            && let Some(op) = before.gesture_op
            && !self
                .gesture
                .as_ref()
                .is_some_and(|gesture| gesture.op() == Some(op))
        {
            self.settle(op, TerminalOutcome::Cancelled, &mut legacy);
        }
        if let Some((operation_id, outcome, landing)) = primary {
            legacy.push(Effect::Settled {
                operation_id,
                outcome,
                landing,
            });
        }
        for save in saves.into_iter().rev() {
            legacy.push(save);
        }
        legacy
    }
}

fn split_trailing_saves(legacy: &mut Vec<Effect>) -> Vec<Effect> {
    let mut saves = Vec::new();
    while matches!(legacy.last(), Some(Effect::Persist { .. })) {
        match legacy.pop() {
            Some(save) => saves.push(save),
            None => break,
        }
    }
    saves
}

pub fn event_operation(event: &Event) -> Option<OperationId> {
    match event {
        Event::Open { operation_id, .. }
        | Event::GestureBegin { operation_id, .. }
        | Event::PreviewEdit { operation_id, .. }
        | Event::ClearPreview { operation_id, .. }
        | Event::ReviewElectricalRemap { operation_id, .. }
        | Event::Undo { operation_id }
        | Event::Redo { operation_id }
        | Event::RetrySave { operation_id }
        | Event::ResolveEdit { operation_id, .. }
        | Event::SelectParts { operation_id, .. }
        | Event::SelectMatrixCell { operation_id, .. }
        | Event::Navigate { operation_id, .. }
        | Event::SetCamera { operation_id, .. }
        | Event::StartGeneration { operation_id, .. }
        | Event::CancelGeneration { operation_id }
        | Event::StartExport { operation_id, .. }
        | Event::ExportCommit { operation_id, .. }
        | Event::Close { operation_id } => Some(*operation_id),
        _ => None,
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
                self.model.active_board_id = board_id;
                self.model.active_instance_id = instance_id;
                self.invalidate_gesture_silent(effects);
                self.cancel_job_silent(effects);
                self.retain_export_silent(None, effects);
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
                self.cancel_job_silent(effects);
                self.retain_export_silent(export_owner, effects);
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
                    self.invalidate_gesture_silent(effects);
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

    /// Temporary Wave 1–3 compatibility shim: forwards every `Event` to the
    /// typed command API and translates sync outcomes back to `Effect::Settled`
    /// so downstream crates keep compiling and passing untouched.
    /// Deleted with `Event` in Wave 4.
    pub fn submit(&mut self, event: Event) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.model.lifecycle == Lifecycle::Closed {
            if let Some(operation_id) = event_operation(&event) {
                self.settle(operation_id, TerminalOutcome::Closed, &mut effects);
            }
            return effects;
        }
        match event {
            Event::Open {
                operation_id,
                document,
            } => self.open_document(operation_id, document).effects,
            Event::PreviewEdit {
                operation_id,
                transaction_id,
                target_ids,
                operation,
            } => {
                let before = self.legacy_probe();
                let outcome = self.preview_edit(transaction_id, target_ids, operation);
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(()) => (TerminalOutcome::Completed, None),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::ResolveEdit {
                operation_id,
                label,
                resolver,
            } => {
                let before = self.legacy_probe();
                let outcome = self.commit_edit(&label, move |accepted| resolver.resolve(accepted));
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(CommitOutcome::Committed(snapshot) | CommitOutcome::Unchanged(snapshot)) => {
                        (TerminalOutcome::Completed, Some(landing_of(&snapshot)))
                    }
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::ClearPreview {
                operation_id,
                token,
                revision,
                board_id,
                transaction_id,
            } => {
                let before = self.legacy_probe();
                let outcome = self.clear_preview(token, revision, &board_id, &transaction_id);
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(true) => (TerminalOutcome::Completed, None),
                    Ok(false) => (TerminalOutcome::Superseded, None),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::ReviewElectricalRemap {
                operation_id,
                base_revision,
                board_id,
                expected_fingerprint,
            } => {
                let before = self.legacy_probe();
                let outcome =
                    self.review_electrical_remap(base_revision, board_id, expected_fingerprint);
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(snapshot) => (TerminalOutcome::Completed, Some(landing_of(&snapshot))),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::Undo { operation_id } => {
                let before = self.legacy_probe();
                let outcome = self.undo();
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(snapshot) => (TerminalOutcome::Completed, Some(landing_of(&snapshot))),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::Redo { operation_id } => {
                let before = self.legacy_probe();
                let outcome = self.redo();
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(snapshot) => (TerminalOutcome::Completed, Some(landing_of(&snapshot))),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::RetrySave { operation_id } => self.retry_save_op(operation_id).effects,
            Event::SelectParts {
                operation_id,
                part_ids,
                range_part_ids,
                mode,
            } => {
                let before = self.legacy_probe();
                let outcome = self.select_parts(part_ids, range_part_ids, mode);
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(()) => (TerminalOutcome::Completed, None),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::SelectMatrixCell {
                operation_id,
                scope,
                matrix_id,
                target_part_id,
                part_ids,
                mode,
            } => {
                let before = self.legacy_probe();
                let outcome = self.select_matrix_cell(MatrixCellSelection {
                    scope,
                    matrix_id,
                    target_part_id,
                    part_ids,
                    mode,
                });
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(true) => (TerminalOutcome::Completed, None),
                    Ok(false) => (TerminalOutcome::Superseded, None),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::Navigate {
                operation_id,
                board_id,
                instance_id,
            } => {
                let before = self.legacy_probe();
                let outcome = self.navigate(board_id, instance_id);
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(()) => (TerminalOutcome::Completed, None),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::SetCamera {
                operation_id,
                center,
                zoom,
            } => {
                let before = self.legacy_probe();
                let outcome = self.set_camera(center, zoom);
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(()) => (TerminalOutcome::Completed, None),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::GestureBegin {
                operation_id,
                pointer_id,
                target_ids,
                transaction_id,
                start,
                pitch,
                snap_fraction,
                geometry_snap,
                gap,
                pixels_per_world,
                alt,
            } => {
                let outcome = self.begin_gesture(GestureBegin {
                    pointer_id,
                    target_ids,
                    transaction_id,
                    start,
                    pitch,
                    snap_fraction,
                    geometry_snap,
                    gap,
                    pixels_per_world,
                    alt,
                });
                if outcome.result == Ok(true)
                    && let Some(gesture) = self.gesture.as_mut()
                {
                    // Preserve the legacy owner id so later settlements name
                    // this begin. Temporary Wave 1–3 shim state.
                    gesture.set_legacy_op(operation_id);
                }
                outcome.effects
            }
            Event::GestureSample {
                pointer_id,
                positions,
                pixels_per_world,
                alt,
            } => {
                self.gesture_sample(pointer_id, positions, pixels_per_world, alt)
                    .effects
            }
            Event::GestureFrame { generation } => self.gesture_frame(generation).effects,
            Event::GestureEnd {
                pointer_id,
                final_positions,
                pixels_per_world,
                alt,
            } => {
                let before = self.legacy_probe();
                let outcome = self.gesture_end(pointer_id, final_positions, pixels_per_world, alt);
                let CommandOutcome {
                    result,
                    effects: non_settled,
                    ..
                } = outcome;
                let primary = match result {
                    Ok(GestureEndOutcome::Committed(snapshot)) => before
                        .gesture_op
                        .map(|op| (op, TerminalOutcome::Completed, Some(landing_of(&snapshot)))),
                    Ok(GestureEndOutcome::Unchanged) => before
                        .gesture_op
                        .map(|op| (op, TerminalOutcome::Cancelled, None)),
                    Ok(GestureEndOutcome::Inactive) => None,
                    Err(reason) => before
                        .gesture_op
                        .map(|op| (op, TerminalOutcome::Rejected(reason), None)),
                };
                self.legacy_effects(&before, non_settled, false, primary)
            }
            Event::GestureCancel { pointer_id } => {
                let before_op = self
                    .gesture
                    .as_ref()
                    .filter(|gesture| gesture.pointer_id == pointer_id)
                    .and_then(|gesture| gesture.op());
                let mut legacy = self.gesture_cancel(pointer_id).effects;
                if let Some(op) = before_op
                    && self.gesture.is_none()
                {
                    self.settle(op, TerminalOutcome::Cancelled, &mut legacy);
                }
                legacy
            }
            Event::StartGeneration {
                operation_id,
                scope,
            } => self.start_generation(operation_id, scope).effects,
            Event::CancelGeneration { operation_id } => {
                let before = self.legacy_probe();
                let outcome = self.cancel_generation();
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(()) => (TerminalOutcome::Completed, None),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::StartExport {
                operation_id,
                scope,
            } => self.start_export(operation_id, scope).effects,
            Event::ExportCommit {
                operation_id,
                export_operation_id,
                token,
                scope,
                commit,
            } => {
                let before = self.legacy_probe();
                let outcome = self.export_commit(export_operation_id, token, scope, commit);
                self.legacy_sync(operation_id, before, outcome, |result| match result {
                    Ok(ExportCommitOutcome::Committed(snapshot)) => {
                        (TerminalOutcome::Completed, Some(landing_of(&snapshot)))
                    }
                    Ok(ExportCommitOutcome::Superseded) => (TerminalOutcome::Superseded, None),
                    Err(reason) => (TerminalOutcome::Rejected(reason), None),
                })
            }
            Event::Close { operation_id } => self.close_session(operation_id).effects,
        }
    }

    /// Apply an async host-I/O completion. Keeps `Effect::Settled` inside
    /// `effects` for async lifecycle observation.
    pub fn complete_step(&mut self, completion: Completion) -> SessionStep {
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

    /// Temporary Wave 1–3 compatibility shim delegating to [`Session::complete_step`].
    /// Deleted with `Event` in Wave 4.
    pub fn complete(&mut self, completion: Completion) -> Vec<Effect> {
        self.complete_step(completion).effects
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
            landing: None,
        });
    }

    fn epoch(&self) -> SessionEpoch {
        self.model
            .accepted
            .as_ref()
            .map_or(SessionEpoch(0), |s| s.session_epoch)
    }
}
