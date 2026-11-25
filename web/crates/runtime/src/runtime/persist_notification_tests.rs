//! Native checks for the dirty slices and reports delivered on persist completion.
use super::{RuntimeReport, legacy_durability_only, persist_report, publish, take_notifications};
use boardstudio_application::{
    Completion, DirtySlices, EditResolver, Effect, OperationId, SaveAttemptId, SaveResult, Session,
};
use boardstudio_model::model::ProjectDoc;
use std::cell::RefCell;

#[test]
fn persist_completion_reports_dirty_slices_for_open_success_failure_and_stale_reply() {
    let mut session = Session::new();
    let status = RefCell::new(RuntimeReport::default());
    let notifications = RefCell::new(Vec::new());
    let open = session.open_document(OperationId(1), ProjectDoc::empty("project", "Original"));

    let complete = |session: &mut Session, save_attempt_id, result| {
        let step = session.complete_step(Completion::Persist {
            save_attempt_id,
            result,
        });
        let mut dirty = step.dirty;
        if let Some(report) = persist_report(dirty, &session.read_model().durability, &step.effects)
        {
            publish(&status, &notifications, report, || {});
            dirty |= DirtySlices::STATUS;
        }
        (dirty, legacy_durability_only(dirty, &status.borrow()))
    };

    let (dirty, durability_only) = complete(
        &mut session,
        save_attempt(&open.effects),
        SaveResult::Committed,
    );
    assert!(dirty.contains(DirtySlices::DOCUMENT | DirtySlices::SCOPE | DirtySlices::STATUS));
    assert!(!durability_only);
    assert_eq!(take_notifications(&notifications).len(), 1);

    for (name, error) in [("Edited", None), ("Unsaved", Some("disk full"))] {
        let resolver = EditResolver::rename_project("rename", name.into());
        let command = session.commit_edit("rename", |accepted| resolver.resolve(accepted));
        assert!(command.result.is_ok());
        let save = save_attempt(&command.effects);
        let result = error.map_or(SaveResult::Committed, |error| {
            SaveResult::Aborted(error.into())
        });
        assert_eq!(
            complete(&mut session, save, result),
            (
                DirtySlices::DURABILITY | DirtySlices::STATUS,
                error.is_none()
            )
        );
        assert_eq!(status.borrow().message, error.unwrap_or("Saved locally."));
        assert_eq!(
            complete(&mut session, save, SaveResult::Committed),
            (DirtySlices::NONE, false),
            "a stale reply produces no report or dirty slice"
        );
    }
    assert_eq!(take_notifications(&notifications).len(), 1);
}

fn save_attempt(effects: &[Effect]) -> SaveAttemptId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Persist {
                save_attempt_id, ..
            } => Some(*save_attempt_id),
            _ => None,
        })
        .expect("step requests a save")
}
