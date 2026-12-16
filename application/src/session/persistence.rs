use super::*;
use boardstudio_model::model::SceneDelta;

pub(super) struct PendingSave {
    save_attempt_id: SaveAttemptId,
    revision: u64,
    operation: Option<OperationId>,
}

pub(super) struct PendingOpen {
    operation_id: OperationId,
    pub(super) save_attempt_id: SaveAttemptId,
    document: Arc<ProjectDoc>,
    scene: Arc<SceneDelta>,
    core: CoreEngine,
}

impl Session {
    pub fn next_open_epoch(&self) -> SessionEpoch {
        SessionEpoch(self.epoch().0 + 1)
    }

    pub fn has_pending_open(&self) -> bool {
        self.pending_open.is_some()
    }

    pub fn open_document(
        &mut self,
        operation_id: OperationId,
        document: ProjectDoc,
    ) -> SessionStep {
        let before = self.model.clone();
        let mut effects = Vec::new();
        self.open(operation_id, document, &mut effects);
        self.finish_step(&before, effects, DirtySlices::NONE)
    }

    pub fn retry_save_op(&mut self, operation_id: OperationId) -> SessionStep {
        let before = self.model.clone();
        let mut effects = Vec::new();
        self.retry_save(operation_id, &mut effects);
        self.finish_step(&before, effects, DirtySlices::NONE)
    }

    pub fn close_session(&mut self, operation_id: OperationId) -> SessionStep {
        let before = self.model.clone();
        let mut effects = Vec::new();
        self.close(operation_id, &mut effects);
        self.finish_step(&before, effects, DirtySlices::NONE)
    }

    pub(super) fn close(&mut self, operation_id: OperationId, effects: &mut Vec<Effect>) {
        self.invalidate_gesture(effects);
        self.cancel_job(effects);
        self.retain_export(None, effects);
        if let Some(pending) = self.pending_open.take() {
            self.settle(pending.operation_id, TerminalOutcome::Cancelled, effects);
        }
        if matches!(self.model.durability, Durability::Failed { .. }) {
            self.reject(operation_id, "save the project before closing", effects);
            return;
        }
        if self.pending_save.is_some() {
            if let Some(prior) = self.close_operation.replace(operation_id) {
                self.settle(prior, TerminalOutcome::Superseded, effects);
            }
            self.model.lifecycle = Lifecycle::Closing;
        } else {
            self.finish_close(operation_id, effects);
        }
    }
    pub(super) fn finish_close(&mut self, operation_id: OperationId, effects: &mut Vec<Effect>) {
        self.model.lifecycle = Lifecycle::Closed;
        self.model.display_preview = None;
        self.display_preview_transaction_id = None;
        self.active_job = None;
        self.settle(operation_id, TerminalOutcome::Completed, effects);
    }
    pub(super) fn open(
        &mut self,
        operation_id: OperationId,
        document: ProjectDoc,
        effects: &mut Vec<Effect>,
    ) {
        if self.pending_save.is_some() {
            self.reject(
                operation_id,
                "save the current project before opening another",
                effects,
            );
            return;
        }
        // Validate once and commit the prepared document: `open` would
        // otherwise repeat the full `prepare_open` (clone, layout and
        // constraint resolution, generator and keymap checks, projection).
        let prepared = match CoreEngine::prepare_open(&document) {
            Ok(prepared) => prepared,
            Err(reason) => {
                self.settle(operation_id, TerminalOutcome::Rejected(reason), effects);
                return;
            }
        };
        let mut next_core = CoreEngine::new();
        let CommittedScene { scene, document } = match next_core.open_prepared(prepared) {
            Ok(committed) => committed,
            Err(message) => {
                self.model.last_error = Some(message.clone());
                self.settle(operation_id, TerminalOutcome::Rejected(message), effects);
                return;
            }
        };
        if let Some(prior) = self.pending_open.take() {
            self.settle(prior.operation_id, TerminalOutcome::Superseded, effects);
        }
        let document = Arc::new(document);
        let save_attempt_id = SaveAttemptId(self.next_save);
        self.next_save += 1;
        self.pending_open = Some(PendingOpen {
            operation_id,
            save_attempt_id,
            document: document.clone(),
            scene: Arc::new(scene),
            core: next_core,
        });
        effects.push(Effect::Persist {
            save_attempt_id,
            document,
        });
    }

    pub(super) fn start_save(&mut self, operation: Option<OperationId>, effects: &mut Vec<Effect>) {
        if self.pending_save.is_some() {
            return;
        }
        let Some(accepted) = self.model.accepted.as_ref() else {
            return;
        };
        let document = accepted.document.clone();
        let save_attempt_id = SaveAttemptId(self.next_save);
        self.next_save += 1;
        self.pending_save = Some(PendingSave {
            save_attempt_id,
            revision: document.revision,
            operation,
        });
        self.model.durability = Durability::Saving {
            revision: document.revision,
        };
        effects.push(Effect::Persist {
            save_attempt_id,
            document,
        });
    }

    pub(super) fn persist_completed(
        &mut self,
        save_attempt_id: SaveAttemptId,
        result: SaveResult,
        effects: &mut Vec<Effect>,
    ) {
        if let Some(pending) = self
            .pending_open
            .take_if(|pending| pending.save_attempt_id == save_attempt_id)
        {
            match result {
                SaveResult::Committed => {
                    self.invalidate_gesture(effects);
                    self.cancel_job(effects);
                    self.model.generation = GenerationStatus::Idle;
                    self.retain_export(None, effects);
                    self.core = pending.core;
                    if let Some(operation) =
                        self.pending_save.take().and_then(|save| save.operation)
                    {
                        self.settle(operation, TerminalOutcome::Superseded, effects);
                    }
                    let revision = pending.document.revision;
                    let epoch = self.next_open_epoch();
                    let token = SnapshotToken(self.next_token);
                    self.next_token += 1;
                    self.model.accepted = Some(AcceptedSnapshot {
                        token,
                        session_epoch: epoch,
                        document: pending.document,
                        scene: pending.scene,
                    });
                    self.model.display_preview = None;
                    self.display_preview_transaction_id = None;
                    self.model.selected_part_ids.clear();
                    self.model.active_instance_id = None;
                    self.model.last_error = None;
                    self.reconcile_selection_and_board();
                    self.model.durability = Durability::Saved { revision };
                    self.model.lifecycle = Lifecycle::Ready;
                    self.settle(pending.operation_id, TerminalOutcome::Completed, effects);
                }
                SaveResult::Aborted(reason) => {
                    self.model.last_error = Some(reason.clone());
                    self.settle(
                        pending.operation_id,
                        TerminalOutcome::PersistenceFailed(reason),
                        effects,
                    );
                }
            }
            return;
        }
        let Some(pending) = self
            .pending_save
            .take_if(|pending| pending.save_attempt_id == save_attempt_id)
        else {
            return;
        };
        // A save only starts for an accepted project, and `accepted` is only ever
        // replaced, never cleared, so this arm is defensive. Its result has no
        // document to report against; a pending close still settles in
        // `Session::complete` once `pending_save` is empty.
        let Some(accepted) = self.model.accepted.as_ref() else {
            if let Some(operation) = pending.operation {
                self.settle(operation, TerminalOutcome::Superseded, effects);
            }
            return;
        };
        let revision = accepted.document.revision;
        let outcome = match result {
            SaveResult::Committed if pending.revision != revision => {
                self.start_save(pending.operation, effects);
                return;
            }
            SaveResult::Committed => {
                self.model.durability = Durability::Saved { revision };
                TerminalOutcome::Completed
            }
            SaveResult::Aborted(reason) => {
                self.model.durability = Durability::Failed {
                    revision,
                    reason: reason.clone(),
                };
                TerminalOutcome::PersistenceFailed(reason)
            }
        };
        let failed = matches!(outcome, TerminalOutcome::PersistenceFailed(_));
        if let Some(operation) = pending.operation {
            self.settle(operation, outcome, effects);
        }
        if failed && let Some(operation) = self.close_operation.take() {
            self.model.lifecycle = Lifecycle::Ready;
            self.settle(
                operation,
                TerminalOutcome::PersistenceFailed("save failed before close".into()),
                effects,
            );
        }
    }

    pub(super) fn retry_save(&mut self, operation_id: OperationId, effects: &mut Vec<Effect>) {
        if matches!(self.model.durability, Durability::Failed { .. }) {
            self.start_save(Some(operation_id), effects);
        } else {
            self.reject(operation_id, "there is no failed save to retry", effects);
        }
    }
}
