use boardstudio_application::{
    CommandOutcome, CommitOutcome, Completion, DirtySlices, Durability, EditResolver, Effect,
    Event, ExportCommitOutcome, ExportCommitRequest, GenerationStatus, MatrixCellSelection,
    OperationId, Resolution, SaveAttemptId, SaveResult, SelectionMode, Session, SessionStep,
    SnapshotToken, TerminalOutcome,
};
use boardstudio_core::model::{Position, ProjectDoc, Vec2};
use boardstudio_model::electrical::{ElectricalMode, ElectricalPlan};
use boardstudio_model::model::EditOperation;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};

fn assert_no_settled<T>(outcome: &CommandOutcome<T>) {
    assert!(
        outcome
            .effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Settled { .. })),
        "sync commands must not emit Settled, got {:?}",
        outcome.effects
    );
}

fn persist_ids(effects: &[Effect]) -> Vec<SaveAttemptId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist {
                save_attempt_id, ..
            } => Some(*save_attempt_id),
            _ => None,
        })
        .collect()
}

fn open(session: &mut Session, id: u64, document: ProjectDoc) -> SessionStep {
    let opening = session.open_document(OperationId(id), document);
    assert!(
        opening.dirty.is_empty(),
        "scheduling an open touches no ReadModel slice, got {:?}",
        opening.dirty
    );
    let saves = persist_ids(&opening.effects);
    assert_eq!(saves.len(), 1, "opening schedules one persistence write");
    let opened = session.complete_step(Completion::Persist {
        save_attempt_id: saves[0],
        result: SaveResult::Committed,
    });
    assert!(opened.effects.contains(&Effect::Settled {
        operation_id: OperationId(id),
        outcome: TerminalOutcome::Completed,
        landing: None,
    }));
    opened
}

fn document(session: &Session) -> &ProjectDoc {
    &session.read_model().accepted.as_ref().unwrap().document
}

fn rename(session: &mut Session, name: &str) -> CommandOutcome<CommitOutcome> {
    let resolver = EditResolver::rename_project("rename", name.to_string());
    session.commit_edit("rename", |accepted| resolver.resolve(accepted))
}

fn drain_saves(session: &mut Session, effects: Vec<Effect>, save: SaveResult) -> Vec<SessionStep> {
    let mut pending = VecDeque::from(effects);
    let mut steps = Vec::new();
    while let Some(effect) = pending.pop_front() {
        if let Effect::Persist {
            save_attempt_id, ..
        } = effect
        {
            let step = session.complete_step(Completion::Persist {
                save_attempt_id,
                result: save.clone(),
            });
            pending.extend(step.effects.clone());
            steps.push(step);
        }
    }
    steps
}

fn scheduled_save(effects: &[Effect]) -> (SaveAttemptId, &ProjectDoc) {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Persist {
                save_attempt_id,
                document,
            } => Some((*save_attempt_id, document.as_ref())),
            _ => None,
        })
        .expect("a write should be scheduled")
}

fn committed(save_attempt_id: SaveAttemptId) -> Completion {
    Completion::Persist {
        save_attempt_id,
        result: SaveResult::Committed,
    }
}

/// A document with two boards and two parts for selection/navigation tests.
fn board_doc() -> ProjectDoc {
    let mut document = ProjectDoc::empty("boards", "Boards");
    document.definitions.push(
        serde_json::from_value(json!({
            "id": "switch", "name": "Switch", "kind": "switch", "courtyard": [], "pads": [],
            "keycap": {"x": 18.0, "y": 18.0}
        }))
        .unwrap(),
    );
    for (id, x) in [("a", 0.0), ("b", 30.0)] {
        document.parts.push(
            serde_json::from_value(json!({
                "id": id, "definitionId": "switch", "reference": id,
                "pose": {"at": {"x": x, "y": 0.0}, "rotation": 0.0}, "side": "front"
            }))
            .unwrap(),
        );
    }
    for id in ["main", "alt"] {
        let part_ids: Vec<&str> = if id == "main" { vec!["a", "b"] } else { vec![] };
        document.boards.push(
            serde_json::from_value(json!({
                "id": id, "name": id, "partIds": part_ids,
                "outlineIds": [], "netIds": [], "thickness": 1.6
            }))
            .unwrap(),
        );
    }
    document
}

fn dummy_plan() -> ElectricalPlan {
    ElectricalPlan {
        instance_id: None,
        jumpers: Vec::new(),
        module_aliases: BTreeMap::new(),
        mode: ElectricalMode::Matrix,
        assignments: Vec::new(),
        row_pins: Vec::new(),
        column_pins: Vec::new(),
        diagnostics: Vec::new(),
        fingerprint: String::new(),
        board_id: None,
        controller_part_id: None,
        revision: 0,
        controller_profile: None,
        free_pins: Vec::new(),
        nets: Vec::new(),
        diode_direction: String::new(),
        peripherals: Vec::new(),
        peripheral_pins: BTreeMap::new(),
        peripheral_terminals: BTreeMap::new(),
    }
}

const COMMIT_DIRTY: DirtySlices = DirtySlices::DOCUMENT
    .union(DirtySlices::SCENE)
    .union(DirtySlices::DURABILITY);
const OPEN_DIRTY: DirtySlices = DirtySlices::DOCUMENT
    .union(DirtySlices::SCENE)
    .union(DirtySlices::SELECTION)
    .union(DirtySlices::SCOPE)
    .union(DirtySlices::DURABILITY)
    .union(DirtySlices::INTERACTION);

#[test]
fn rename_refusal_save_retry_and_history() {
    let mut session = Session::new();
    open(&mut session, 1, ProjectDoc::empty("project", "Original"));
    assert_eq!(session.scope_epoch(), 1);

    let refusal = session.commit_edit("invalid rename", |_| {
        Resolution::submit(
            vec!["absent-project".into()],
            EditOperation::RenameProject {
                name: String::new(),
            },
        )
    });
    assert_no_settled(&refusal);
    assert!(refusal.result.is_err());
    assert_eq!(refusal.dirty, DirtySlices::DOCUMENT);
    assert_eq!(document(&session).revision, 0);

    let edited = rename(&mut session, "Edited");
    assert_no_settled(&edited);
    assert!(matches!(edited.result, Ok(CommitOutcome::Committed(_))));
    assert_eq!(edited.dirty, COMMIT_DIRTY);
    let steps = drain_saves(
        &mut session,
        edited.effects,
        SaveResult::Aborted("storage full".into()),
    );
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].dirty, DirtySlices::DURABILITY);
    assert_eq!(document(&session).name, "Edited");
    assert!(matches!(
        session.read_model().durability,
        Durability::Failed { revision: 1, .. }
    ));

    let retry = session.retry_save_op(OperationId(4));
    assert_eq!(retry.dirty, DirtySlices::DURABILITY);
    let steps = drain_saves(&mut session, retry.effects, SaveResult::Committed);
    assert!(
        steps
            .iter()
            .flat_map(|step| &step.effects)
            .any(|effect| matches!(
                effect,
                Effect::Settled {
                    operation_id: OperationId(4),
                    outcome: TerminalOutcome::Completed,
                    ..
                }
            )),
        "async retry keeps its Settled observation"
    );
    assert!(matches!(
        session.read_model().durability,
        Durability::Saved { revision: 1 }
    ));

    let undone = session.undo();
    assert_no_settled(&undone);
    assert!(undone.result.is_ok());
    assert_eq!(undone.dirty, COMMIT_DIRTY);
    drain_saves(&mut session, undone.effects, SaveResult::Committed);
    assert_eq!(document(&session).name, "Original");

    let redone = session.redo();
    assert_no_settled(&redone);
    assert!(redone.result.is_ok());
    assert_eq!(redone.dirty, COMMIT_DIRTY);
    drain_saves(&mut session, redone.effects, SaveResult::Committed);
    assert_eq!(document(&session).name, "Edited");
    assert_eq!(session.scope_epoch(), 1);
}

#[test]
fn commits_publish_while_saving_and_only_save_the_latest_waiting_revision() {
    let mut session = Session::new();
    open(&mut session, 1, ProjectDoc::empty("project", "Original"));

    let first = rename(&mut session, "First");
    assert_no_settled(&first);
    let (first_save, written) = scheduled_save(&first.effects);
    assert_eq!(written.name, "First");

    for name in ["Second", "Latest"] {
        let outcome = rename(&mut session, name);
        assert_no_settled(&outcome);
        assert!(
            outcome
                .effects
                .iter()
                .all(|effect| !matches!(effect, Effect::Persist { .. }))
        );
        assert_eq!(document(&session).name, name);
    }

    let latest = session.complete_step(committed(first_save));
    assert_eq!(
        latest.effects.len(),
        1,
        "only the newest revision should be written"
    );
    let (latest_save, written) = scheduled_save(&latest.effects);
    assert_eq!(written.name, "Latest");
    assert_eq!(written.revision, 3);
    let done = session.complete_step(committed(latest_save));
    assert!(done.effects.is_empty());
    assert_eq!(done.dirty, DirtySlices::DURABILITY);
    assert_eq!(
        session.read_model().durability,
        Durability::Saved { revision: 3 }
    );
}

#[test]
fn open_after_save_failure_stale_resolver_refusal_and_generation_cancel() {
    let mut session = Session::new();
    open(&mut session, 1, ProjectDoc::empty("project", "First"));
    assert_eq!(session.scope_epoch(), 1);

    let unsaved = rename(&mut session, "Unsaved");
    assert!(matches!(unsaved.result, Ok(CommitOutcome::Committed(_))));
    drain_saves(
        &mut session,
        unsaved.effects,
        SaveResult::Aborted("conflict".into()),
    );
    assert_eq!(
        session.read_model().durability,
        Durability::Failed {
            revision: 1,
            reason: "conflict".into(),
        }
    );

    open(&mut session, 3, ProjectDoc::empty("other", "Replacement"));
    assert_eq!(session.scope_epoch(), 2);
    assert_eq!(document(&session).id, "other");

    let rev1 = rename(&mut session, "Rev1");
    assert!(matches!(rev1.result, Ok(CommitOutcome::Committed(_))));
    drain_saves(&mut session, rev1.effects, SaveResult::Committed);

    let stale = session.commit_edit("stale resolver", |_| {
        Resolution::Retire("stale revision".into())
    });
    assert_no_settled(&stale);
    assert_eq!(stale.result, Err("stale revision".into()));
    assert!(stale.dirty.is_empty());

    let started = session.start_generation(OperationId(7), session.scope().unwrap());
    assert_eq!(started.dirty, DirtySlices::INTERACTION);
    let job_id = started
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::RunGeneration { job_id, .. } => Some(*job_id),
            _ => None,
        })
        .expect("generation starts");

    let cancelled = rename(&mut session, "CancelledGen");
    assert_no_settled(&cancelled);
    assert!(cancelled.effects.contains(&Effect::CancelJob { job_id }));
    assert_eq!(
        cancelled.dirty,
        COMMIT_DIRTY.union(DirtySlices::INTERACTION)
    );
    assert_eq!(
        session.read_model().generation,
        GenerationStatus::Cancelled { job_id }
    );
}

#[test]
fn open_commit_supersedes_pending_retry_save_operation() {
    let mut session = Session::new();
    open(&mut session, 1, ProjectDoc::empty("project-1", "First"));

    let opening = session.open_document(
        OperationId(11),
        ProjectDoc::empty("project-2", "Replacement"),
    );
    let (open_save, _) = scheduled_save(&opening.effects);

    let unsaved = rename(&mut session, "Unsaved");
    assert!(matches!(unsaved.result, Ok(CommitOutcome::Committed(_))));
    drain_saves(
        &mut session,
        unsaved.effects,
        SaveResult::Aborted("storage full".into()),
    );
    let retry = session.retry_save_op(OperationId(10));
    scheduled_save(&retry.effects);

    let done = session.complete_step(committed(open_save));
    assert!(done.effects.contains(&Effect::Settled {
        operation_id: OperationId(10),
        outcome: TerminalOutcome::Superseded,
        landing: None,
    }));
    assert!(done.effects.contains(&Effect::Settled {
        operation_id: OperationId(11),
        outcome: TerminalOutcome::Completed,
        landing: None,
    }));
    assert_eq!(done.dirty, OPEN_DIRTY);
}

#[test]
fn sync_commands_report_exact_dirty_slices() {
    let mut session = Session::new();
    let opened = open(&mut session, 1, board_doc());
    assert_eq!(opened.dirty, OPEN_DIRTY);
    assert_eq!(session.scope_epoch(), 1);
    assert_eq!(session.read_model().active_board_id, "main");

    let unchanged = rename(&mut session, "Boards");
    assert_no_settled(&unchanged);
    assert!(matches!(unchanged.result, Ok(CommitOutcome::Unchanged(_))));
    assert!(unchanged.dirty.is_empty());
    assert!(unchanged.effects.is_empty());

    let selected = session.select_parts(vec!["a".into()], vec![], SelectionMode::Replace);
    assert_no_settled(&selected);
    assert_eq!(selected.result, Ok(()));
    assert_eq!(selected.dirty, DirtySlices::SELECTION);

    let reselected = session.select_parts(vec!["a".into()], vec![], SelectionMode::Replace);
    assert_eq!(reselected.result, Ok(()));
    assert!(
        reselected.dirty.is_empty(),
        "re-selecting identical state is a no-op"
    );

    let camera = session.set_camera(Vec2 { x: 10.0, y: 20.0 }, 2.0);
    assert_no_settled(&camera);
    assert_eq!(camera.result, Ok(()));
    assert_eq!(camera.dirty, DirtySlices::CAMERA);

    let bad_camera = session.set_camera(
        Vec2 {
            x: f64::NAN,
            y: 0.0,
        },
        1.0,
    );
    assert!(bad_camera.result.is_err());
    assert!(bad_camera.dirty.is_empty());

    let token = session.read_model().accepted.as_ref().unwrap().token;
    let preview = session.preview_edit(
        "preview-1".into(),
        vec!["a".into()],
        EditOperation::MoveParts {
            positions: vec![Position {
                id: "a".into(),
                at: Vec2 { x: 5.0, y: 0.0 },
            }],
        },
    );
    assert_no_settled(&preview);
    assert_eq!(preview.result, Ok(()));
    assert_eq!(preview.dirty, DirtySlices::SCENE);

    let cleared = session.clear_preview(token, 0, "main", "preview-1");
    assert_no_settled(&cleared);
    assert_eq!(cleared.result, Ok(true));
    assert_eq!(cleared.dirty, DirtySlices::SCENE);

    let stale_clear = session.clear_preview(SnapshotToken(999), 0, "main", "preview-1");
    assert_eq!(stale_clear.result, Ok(false));
    assert!(stale_clear.dirty.is_empty());

    let navigated = session.navigate("alt".into(), None);
    assert_no_settled(&navigated);
    assert_eq!(navigated.result, Ok(()));
    assert_eq!(navigated.dirty, DirtySlices::SCOPE);
    assert_eq!(session.scope_epoch(), 2);

    let same = session.navigate("alt".into(), None);
    assert_eq!(same.result, Ok(()));
    assert!(same.dirty.is_empty());
    assert_eq!(session.scope_epoch(), 2);

    let missing = session.navigate("missing".into(), None);
    assert!(missing.result.is_err());
    assert!(missing.dirty.is_empty());

    let mut stale_scope = session.scope().unwrap();
    stale_scope.board_id = "missing".into();
    let matrix = session.select_matrix_cell(MatrixCellSelection {
        scope: stale_scope,
        matrix_id: "matrix".into(),
        target_part_id: "a".into(),
        part_ids: vec!["a".into()],
        mode: SelectionMode::Replace,
    });
    assert_no_settled(&matrix);
    assert_eq!(matrix.result, Ok(false));
    assert!(matrix.dirty.is_empty());

    let cancelled = session.cancel_generation();
    assert_no_settled(&cancelled);
    assert_eq!(cancelled.result, Ok(()));
    assert!(cancelled.dirty.is_empty());

    let remap = session.review_electrical_remap(999, "main".into(), String::new());
    assert_no_settled(&remap);
    assert_eq!(remap.result, Err("captured edit revision is stale".into()));
    assert!(remap.dirty.is_empty());

    let export_commit = session.export_commit(
        OperationId(50),
        SnapshotToken(1),
        session.scope().unwrap(),
        ExportCommitRequest::ApplyElectrical {
            plan: dummy_plan(),
            draft: false,
        },
    );
    assert_no_settled(&export_commit);
    assert_eq!(export_commit.result, Ok(ExportCommitOutcome::Superseded));
    assert!(export_commit.dirty.is_empty());

    let commit = rename(&mut session, "Durable");
    let saves = persist_ids(&commit.effects);
    assert_eq!(saves.len(), 1);
    let saved = session.complete_step(committed(saves[0]));
    assert_eq!(saved.dirty, DirtySlices::DURABILITY);
    assert!(
        !saved
            .dirty
            .intersects(DirtySlices::DOCUMENT | DirtySlices::SCENE),
        "persisting an already-published edit never redirties document or scene"
    );
}

#[test]
fn submit_shim_preserves_legacy_settlements() {
    let mut session = Session::new();
    let effects = session.submit(Event::Open {
        operation_id: OperationId(1),
        document: ProjectDoc::empty("project", "Original"),
    });
    let (save, _) = scheduled_save(&effects);
    let done = session.complete(committed(save));
    assert!(done.contains(&Effect::Settled {
        operation_id: OperationId(1),
        outcome: TerminalOutcome::Completed,
        landing: None,
    }));
    assert_eq!(session.scope_epoch(), 1);

    let effects = session.submit(Event::ResolveEdit {
        operation_id: OperationId(2),
        label: "rename".into(),
        resolver: EditResolver::rename_project("rename", "Shimmed".into()),
    });
    let (outcome, landing) = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Settled {
                operation_id: OperationId(2),
                outcome,
                landing,
            } => Some((outcome, landing)),
            _ => None,
        })
        .expect("sync commands settle through the shim");
    assert_eq!(*outcome, TerminalOutcome::Completed);
    assert_eq!(landing.expect("commits land").revision, 1);
    assert!(
        matches!(effects.last(), Some(Effect::Persist { .. })),
        "shimmed commits settle before scheduling the save, got {effects:?}"
    );
    let (save, _) = scheduled_save(&effects);
    assert!(session.complete(committed(save)).is_empty());

    let effects = session.submit(Event::ResolveEdit {
        operation_id: OperationId(3),
        label: "stale".into(),
        resolver: EditResolver::new("stale", |_| Resolution::Retire("stale revision".into())),
    });
    assert!(effects.contains(&Effect::Settled {
        operation_id: OperationId(3),
        outcome: TerminalOutcome::Rejected("stale revision".into()),
        landing: None,
    }));

    let effects = session.submit(Event::ClearPreview {
        operation_id: OperationId(4),
        token: SnapshotToken(999),
        revision: 1,
        board_id: "main".into(),
        transaction_id: "nope".into(),
    });
    assert!(effects.contains(&Effect::Settled {
        operation_id: OperationId(4),
        outcome: TerminalOutcome::Superseded,
        landing: None,
    }));

    for (id, event) in [
        (
            5,
            Event::SelectParts {
                operation_id: OperationId(5),
                part_ids: Vec::new(),
                range_part_ids: Vec::new(),
                mode: SelectionMode::Replace,
            },
        ),
        (
            6,
            Event::SetCamera {
                operation_id: OperationId(6),
                center: Vec2::default(),
                zoom: 1.0,
            },
        ),
        (
            7,
            Event::CancelGeneration {
                operation_id: OperationId(7),
            },
        ),
    ] {
        let effects = session.submit(event);
        assert!(
            effects.contains(&Effect::Settled {
                operation_id: OperationId(id),
                outcome: TerminalOutcome::Completed,
                landing: None,
            }),
            "shimmed op {id} settles Completed"
        );
    }

    let closed = session.submit(Event::Close {
        operation_id: OperationId(8),
    });
    assert!(closed.contains(&Effect::Settled {
        operation_id: OperationId(8),
        outcome: TerminalOutcome::Completed,
        landing: None,
    }));
    let effects = session.submit(Event::SelectParts {
        operation_id: OperationId(9),
        part_ids: Vec::new(),
        range_part_ids: Vec::new(),
        mode: SelectionMode::Replace,
    });
    assert!(effects.contains(&Effect::Settled {
        operation_id: OperationId(9),
        outcome: TerminalOutcome::Closed,
        landing: None,
    }));
}
