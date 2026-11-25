use super::*;

impl Session {
    pub(super) fn complete_export(
        &mut self,
        operation_id: OperationId,
        result: Result<(SnapshotToken, Scope), String>,
        effects: &mut Vec<Effect>,
    ) {
        let Some(index) = self
            .exports
            .iter()
            .position(|(op, _, _)| *op == operation_id)
        else {
            return;
        };
        let outcome = match result {
            Ok((token, scope)) if self.export_is_current(operation_id, token, &scope) => {
                TerminalOutcome::Completed
            }
            Ok(_) => TerminalOutcome::Cancelled,
            Err(reason) => TerminalOutcome::ExecutorFailed(reason),
        };
        self.exports.swap_remove(index);
        self.settle(operation_id, outcome, effects);
    }

    pub(super) fn retain_export(
        &mut self,
        retained: Option<OperationId>,
        effects: &mut Vec<Effect>,
    ) {
        for operation_id in self.retain_export_silent(retained, effects) {
            self.settle(operation_id, TerminalOutcome::Cancelled, effects);
        }
    }

    /// Retire every export except `retained`, returning the cancelled owners
    /// without settling them. Sync commands use this; the Wave 1–3 `submit`
    /// shim re-emits the legacy `Cancelled` settlements.
    pub(super) fn retain_export_silent(
        &mut self,
        retained: Option<OperationId>,
        effects: &mut Vec<Effect>,
    ) -> Vec<OperationId> {
        let mut cancelled = Vec::new();
        for export in std::mem::take(&mut self.exports) {
            if Some(export.0) == retained {
                self.exports.push(export);
            } else {
                effects.push(Effect::CancelExport {
                    operation_id: export.0,
                });
                cancelled.push(export.0);
            }
        }
        cancelled
    }
    pub(super) fn cancel_job(&mut self, effects: &mut Vec<Effect>) {
        if let Some(operation_id) = self.cancel_job_silent(effects) {
            self.settle(operation_id, TerminalOutcome::Cancelled, effects);
        }
    }

    /// Cancel the active generation job without settling its owner.
    pub(super) fn cancel_job_silent(&mut self, effects: &mut Vec<Effect>) -> Option<OperationId> {
        let (job_id, operation_id, _) = self.active_job.take()?;
        effects.push(Effect::CancelJob { job_id });
        self.model.generation = GenerationStatus::Cancelled { job_id };
        Some(operation_id)
    }

    pub fn cancel_generation(&mut self) -> CommandOutcome<()> {
        let before = self.dirty_probe();
        if self.model.lifecycle == Lifecycle::Closed {
            return self.finish_command(&before, Err("session is closed".into()), Vec::new());
        }
        let mut effects = Vec::new();
        self.cancel_job_silent(&mut effects);
        self.finish_command(&before, Ok(()), effects)
    }

    pub fn start_generation(&mut self, operation_id: OperationId, scope: Scope) -> SessionStep {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        self.start_generation_now(operation_id, scope, &mut effects);
        self.finish_step(&before, effects, DirtySlices::NONE)
    }

    pub fn start_export(&mut self, operation_id: OperationId, scope: Scope) -> SessionStep {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        self.start_export_now(operation_id, scope, &mut effects);
        self.finish_step(&before, effects, DirtySlices::NONE)
    }
    pub(super) fn start_generation_now(
        &mut self,
        operation_id: OperationId,
        scope: Scope,
        effects: &mut Vec<Effect>,
    ) {
        let Some(snapshot) = self.model.accepted.clone().filter(|snapshot| {
            self.model.lifecycle == Lifecycle::Ready
                && self.model.durability
                    == Durability::Saved {
                        revision: snapshot.document.revision,
                    }
        }) else {
            self.reject(
                operation_id,
                "generation requires an accepted saved snapshot",
                effects,
            );
            return;
        };
        if !self.scope_is_current(&scope) {
            self.reject(operation_id, "generation scope is stale", effects);
            return;
        }
        self.cancel_job(effects);
        let job_id = JobId(self.next_job);
        self.next_job += 1;
        self.active_job = Some((job_id, operation_id, scope.clone()));
        self.model.generation = GenerationStatus::Preparing { job_id };
        effects.push(Effect::RunGeneration {
            job_id,
            scope,
            snapshot,
        });
    }
    pub(super) fn start_export_now(
        &mut self,
        operation_id: OperationId,
        scope: Scope,
        effects: &mut Vec<Effect>,
    ) {
        let Some(snapshot) = self
            .model
            .accepted
            .clone()
            .filter(|_| self.model.lifecycle == Lifecycle::Ready)
        else {
            self.reject(
                operation_id,
                "export requires a ready accepted snapshot",
                effects,
            );
            return;
        };
        if snapshot.scene.revision != snapshot.document.revision || !self.scope_is_current(&scope) {
            self.reject(
                operation_id,
                "export snapshot or scope is not current",
                effects,
            );
            return;
        }
        self.exports
            .push((operation_id, scope.clone(), snapshot.token));
        effects.push(Effect::RunExport {
            operation_id,
            scope,
            snapshot,
        });
    }
    pub(super) fn finish_generation(
        &mut self,
        job_id: JobId,
        scope: &Scope,
        status: GenerationStatus,
        outcome: TerminalOutcome,
        effects: &mut Vec<Effect>,
    ) {
        if let Some((active, operation, captured)) = self.active_job.as_ref()
            && *active == job_id
            && captured == scope
            && self.scope_is_current(scope)
        {
            let operation = *operation;
            self.active_job = None;
            if let TerminalOutcome::ExecutorFailed(reason) | TerminalOutcome::Rejected(reason) =
                &outcome
            {
                self.model.last_error = Some(reason.clone());
            }
            self.model.generation = status;
            self.settle(operation, outcome, effects);
        }
    }
}
