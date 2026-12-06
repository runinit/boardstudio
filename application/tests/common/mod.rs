#![allow(dead_code)]

use boardstudio_application::{
    CommandOutcome, CommitOutcome, Completion, DirtySlices, Effect, OperationId, SaveAttemptId,
    SaveResult, Session, SessionStep, TerminalOutcome,
};
use boardstudio_model::model::ProjectDoc;
use serde_json::json;
use std::collections::VecDeque;

pub const COMMIT_DIRTY: DirtySlices = DirtySlices::DOCUMENT
    .union(DirtySlices::SCENE)
    .union(DirtySlices::DURABILITY);
pub const OPEN_DIRTY: DirtySlices = DirtySlices::DOCUMENT
    .union(DirtySlices::SCENE)
    .union(DirtySlices::SELECTION)
    .union(DirtySlices::SCOPE)
    .union(DirtySlices::DURABILITY)
    .union(DirtySlices::INTERACTION);

pub fn assert_no_settled<T>(outcome: &CommandOutcome<T>) {
    assert!(
        outcome
            .effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Settled { .. })),
        "sync commands must not emit Settled, got {:?}",
        outcome.effects
    );
}

pub fn persist_ids(effects: &[Effect]) -> Vec<SaveAttemptId> {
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

pub fn open(session: &mut Session, id: u64, document: ProjectDoc) -> SessionStep {
    let opening = session.open_document(OperationId(id), document);
    assert!(
        opening.dirty.is_empty(),
        "scheduling an open touches no ReadModel slice, got {:?}",
        opening.dirty
    );
    let saves = persist_ids(&opening.effects);
    assert_eq!(saves.len(), 1, "opening schedules one persistence write");
    let opened = session.complete(Completion::Persist {
        save_attempt_id: saves[0],
        result: SaveResult::Committed,
    });
    assert!(opened.effects.contains(&Effect::Settled {
        operation_id: OperationId(id),
        outcome: TerminalOutcome::Completed,
    }));
    opened
}

pub fn document(session: &Session) -> &ProjectDoc {
    &session.read_model().accepted.as_ref().unwrap().document
}

pub fn rename(session: &mut Session, name: &str) -> CommandOutcome<CommitOutcome> {
    let resolver =
        boardstudio_application::EditResolver::rename_project("rename", name.to_string());
    session.commit_edit("rename", |accepted| resolver.resolve(accepted))
}

pub fn drain_saves(
    session: &mut Session,
    effects: Vec<Effect>,
    save: SaveResult,
) -> Vec<SessionStep> {
    let mut pending = VecDeque::from(effects);
    let mut steps = Vec::new();
    while let Some(effect) = pending.pop_front() {
        if let Effect::Persist {
            save_attempt_id, ..
        } = effect
        {
            let step = session.complete(Completion::Persist {
                save_attempt_id,
                result: save.clone(),
            });
            pending.extend(step.effects.clone());
            steps.push(step);
        }
    }
    steps
}

pub fn scheduled_save(effects: &[Effect]) -> (SaveAttemptId, &ProjectDoc) {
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

pub fn committed(save_attempt_id: SaveAttemptId) -> Completion {
    Completion::Persist {
        save_attempt_id,
        result: SaveResult::Committed,
    }
}

pub fn switch_board_doc(
    id: &str,
    name: &str,
    parts: &[(&str, f64)],
    boards: &[(&str, &[&str])],
) -> ProjectDoc {
    let mut document = ProjectDoc::empty(id, name);
    document.definitions.push(
        serde_json::from_value(json!({
            "id": "switch", "name": "Switch", "kind": "switch", "courtyard": [], "pads": [],
            "keycap": {"x": 18.0, "y": 18.0}
        }))
        .unwrap(),
    );
    for (part_id, x) in parts {
        document.parts.push(
            serde_json::from_value(json!({
                "id": part_id, "definitionId": "switch", "reference": part_id,
                "pose": {"at": {"x": x, "y": 0.0}, "rotation": 0.0}, "side": "front"
            }))
            .unwrap(),
        );
    }
    for (board_id, part_ids) in boards {
        document.boards.push(
            serde_json::from_value(json!({
                "id": board_id, "name": board_id, "partIds": part_ids,
                "outlineIds": [], "netIds": [], "thickness": 1.6
            }))
            .unwrap(),
        );
    }
    document
}
