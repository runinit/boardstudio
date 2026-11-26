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
        for export in std::mem::take(&mut self.exports) {
            if Some(export.0) == retained {
                self.exports.push(export);
            } else {
                effects.push(Effect::CancelExport {
                    operation_id: export.0,
                });
                self.settle(export.0, TerminalOutcome::Cancelled, effects);
            }
        }
    }

    pub(super) fn cancel_job(&mut self, effects: &mut Vec<Effect>) {
        if let Some((job_id, operation_id, _)) = self.active_job.take() {
            effects.push(Effect::CancelJob { job_id });
            self.model.generation = GenerationStatus::Cancelled { job_id };
            self.settle(operation_id, TerminalOutcome::Cancelled, effects);
        }
    }

    pub fn cancel_generation(&mut self) -> CommandOutcome<()> {
        let before = self.dirty_probe();
        if self.model.lifecycle == Lifecycle::Closed {
            return self.finish_command(&before, Err("session is closed".into()), Vec::new());
        }
        let mut effects = Vec::new();
        self.cancel_job(&mut effects);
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

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::Board;

    fn session_with_two_boards() -> Session {
        let mut doc = ProjectDoc::empty("jobs", "Jobs");
        for id in ["b1", "b2"] {
            doc.boards.push(Board {
                id: id.into(),
                name: id.into(),
                outline_ids: vec![],
                part_ids: vec![],
                net_ids: vec![],
                thickness: 1.6,
                traces: vec![],
                vias: vec![],
            });
        }
        let mut session = Session::new();
        let step = session.open_document(OperationId(1), doc);
        let save_attempt_id = step
            .effects
            .into_iter()
            .find_map(|effect| match effect {
                Effect::Persist {
                    save_attempt_id, ..
                } => Some(save_attempt_id),
                _ => None,
            })
            .unwrap();
        session.complete(Completion::Persist {
            save_attempt_id,
            result: SaveResult::Committed,
        });
        session
    }

    #[test]
    fn stale_generation_completion_is_ignored_after_supersede_or_scope_change() {
        let mut session = session_with_two_boards();
        let scope1 = session.scope().unwrap();
        let first = session.start_generation(OperationId(10), scope1.clone());
        let first_job = first
            .effects
            .iter()
            .find_map(|e| match e {
                Effect::RunGeneration { job_id, .. } => Some(*job_id),
                _ => None,
            })
            .unwrap();

        // Starting a second generation cancels and settles the first job.
        let second = session.start_generation(OperationId(11), scope1.clone());
        let second_job = second
            .effects
            .iter()
            .find_map(|e| match e {
                Effect::RunGeneration { job_id, .. } => Some(*job_id),
                _ => None,
            })
            .unwrap();
        assert!(
            second
                .effects
                .contains(&Effect::CancelJob { job_id: first_job })
        );
        assert!(second.effects.contains(&Effect::Settled {
            operation_id: OperationId(10),
            outcome: TerminalOutcome::Cancelled,
        }));

        // Late completion for the superseded job is ignored cleanly.
        let stale = session.complete(Completion::GenerationFinished {
            job_id: first_job,
            scope: scope1.clone(),
            exact: true,
        });
        assert!(stale.effects.is_empty());
        assert_eq!(
            session.read_model().generation,
            GenerationStatus::Preparing { job_id: second_job }
        );

        // Scope change cancels second_job; its late failure must not overwrite status/last_error.
        session.navigate("b2".into(), None);
        let late_fail = session.complete(Completion::GenerationFailed {
            job_id: second_job,
            scope: scope1,
            reason: "boom".into(),
            blocked: false,
        });
        assert!(late_fail.effects.is_empty());
        assert_eq!(
            session.read_model().generation,
            GenerationStatus::Cancelled { job_id: second_job }
        );
        assert!(session.read_model().last_error.is_none());
    }

    #[test]
    fn retain_export_and_complete_export_handle_supersede_and_stale_tokens() {
        let mut session = session_with_two_boards();
        let scope1 = session.scope().unwrap();
        let token1 = session.read_model().accepted.as_ref().unwrap().token;

        // Complete with valid token & scope settles Completed; unknown op is ignored.
        let _ = session.start_export(OperationId(20), scope1.clone());
        let done = session.complete(Completion::Export {
            operation_id: OperationId(20),
            result: Ok((token1, scope1.clone())),
        });
        assert!(done.effects.contains(&Effect::Settled {
            operation_id: OperationId(20),
            outcome: TerminalOutcome::Completed,
        }));
        assert!(
            session
                .complete(Completion::Export {
                    operation_id: OperationId(999),
                    result: Ok((token1, scope1.clone())),
                })
                .effects
                .is_empty()
        );

        // retain_export(Some(retained)) cancels only non-retained exports in order.
        let _ = session.start_export(OperationId(21), scope1.clone());
        let _ = session.start_export(OperationId(22), scope1.clone());
        let mut effects = Vec::new();
        session.retain_export(Some(OperationId(22)), &mut effects);
        assert_eq!(
            effects,
            vec![
                Effect::CancelExport {
                    operation_id: OperationId(21),
                },
                Effect::Settled {
                    operation_id: OperationId(21),
                    outcome: TerminalOutcome::Cancelled,
                },
            ]
        );
        // Completing the retained export with a stale token settles Cancelled.
        let stale = session.complete(Completion::Export {
            operation_id: OperationId(22),
            result: Ok((SnapshotToken(token1.0 + 99), scope1)),
        });
        assert!(stale.effects.contains(&Effect::Settled {
            operation_id: OperationId(22),
            outcome: TerminalOutcome::Cancelled,
        }));
    }
}
