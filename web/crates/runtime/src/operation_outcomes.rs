//! Opt-in observation of asynchronous Session settlements.
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
use boardstudio_application::DOCUMENT_SESSION_CHANGED;
use boardstudio_application::{OperationId, TerminalOutcome};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::{Rc, Weak},
};

pub type OutcomeSlot = Rc<RefCell<Option<TerminalOutcome>>>;

#[derive(Default)]
pub struct OperationOutcomes {
    waiting: RefCell<BTreeMap<OperationId, Weak<RefCell<Option<TerminalOutcome>>>>>,
}

impl OperationOutcomes {
    pub fn observe(&self, operation: OperationId) -> OutcomeSlot {
        let mut waiting = self.waiting.borrow_mut();
        waiting.retain(|_, slot| slot.strong_count() != 0);
        let entry = waiting.entry(operation).or_default();
        entry.upgrade().unwrap_or_else(|| {
            let slot = Rc::new(RefCell::new(None));
            *entry = Rc::downgrade(&slot);
            slot
        })
    }

    pub fn settle(&self, operation: OperationId, outcome: TerminalOutcome) -> bool {
        let Some(slot) = self
            .waiting
            .borrow_mut()
            .remove(&operation)
            .and_then(|slot| slot.upgrade())
        else {
            return false;
        };
        *slot.borrow_mut() = Some(outcome);
        true
    }
}

/// Temporary Wave 2–3 compatibility for board setup's pending UI state.
#[derive(Clone, Debug, PartialEq)]
pub enum Settlement {
    Landed { revision: u64 },
    Failed { message: String },
    Retired,
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
#[derive(Clone)]
pub struct EditOutcome {
    runtime: Weak<crate::runtime::Runtime>,
    scope_epoch: u64,
    result: Settlement,
    retired: Rc<std::cell::Cell<bool>>,
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
impl EditOutcome {
    pub fn settlement(&self, owner_is_live: bool) -> Settlement {
        if !owner_is_live {
            self.retired.set(true);
        }
        if self.retired.get()
            || self
                .runtime
                .upgrade()
                .is_none_or(|runtime| runtime.scope_epoch() != self.scope_epoch)
        {
            Settlement::Retired
        } else {
            self.result.clone()
        }
    }
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
impl crate::runtime::Runtime {
    pub fn resolve_edit(
        self: &Rc<Self>,
        label: &str,
        feature: Option<String>,
        resolver: boardstudio_application::EditResolver,
    ) -> EditOutcome {
        let scope_epoch = self.scope_epoch();
        let result = match self.commit(label, resolver) {
            Ok(snapshot) => Settlement::Landed {
                revision: snapshot.document.revision,
            },
            Err(reason) if reason == DOCUMENT_SESSION_CHANGED => Settlement::Retired,
            Err(reason) => {
                let subject = feature.as_deref().unwrap_or("edit");
                Settlement::Failed {
                    message: format!("The {subject} change was refused: {reason}"),
                }
            }
        };
        EditOutcome {
            runtime: Rc::downgrade(self),
            scope_epoch,
            result,
            retired: Rc::new(std::cell::Cell::new(false)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{Effect, Session};
    use boardstudio_model::model::ProjectDoc;

    #[test]
    fn identical_rejections_settle_their_own_async_operations() {
        let outcomes = OperationOutcomes::default();
        let mut session = Session::new();
        let first = outcomes.observe(OperationId(1));
        let second = outcomes.observe(OperationId(2));
        let mut invalid = ProjectDoc::empty("invalid", "Invalid");
        invalid.format.clear();
        for (id, slot) in [(OperationId(2), &second), (OperationId(1), &first)] {
            let step = session.open_document(id, invalid.clone());
            let [
                Effect::Settled {
                    operation_id,
                    outcome,
                    ..
                },
            ] = step.effects.as_slice()
            else {
                panic!("invalid open must settle its own operation");
            };
            assert!(slot.borrow().is_none());
            assert_eq!(*operation_id, id);
            assert!(outcomes.settle(*operation_id, outcome.clone()));
            assert_eq!(
                *slot.borrow(),
                Some(TerminalOutcome::Rejected(
                    "Unsupported document format".into()
                ))
            );
        }
        assert!(outcomes.waiting.borrow().is_empty());
    }

    #[test]
    fn dropped_view_and_unrelated_completion_do_not_acknowledge_current_view() {
        let outcomes = OperationOutcomes::default();
        let abandoned = outcomes.observe(OperationId(1));
        drop(abandoned);
        let current = outcomes.observe(OperationId(2));
        assert!(!outcomes.settle(OperationId(1), TerminalOutcome::Completed));
        assert!(!outcomes.settle(
            OperationId(3),
            TerminalOutcome::Rejected("other job".into())
        ));
        assert!(current.borrow().is_none());
        assert!(outcomes.settle(
            OperationId(2),
            TerminalOutcome::PersistenceFailed("disk".into())
        ));
        assert_eq!(
            *current.borrow(),
            Some(TerminalOutcome::PersistenceFailed("disk".into()))
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn synchronous_edit_result_retires_with_its_view_or_scope() {
        use boardstudio_application::EditResolver;

        let runtime = crate::runtime::Runtime::new();
        runtime.open_project(ProjectDoc::empty("before", "Before"));
        let edit = runtime.resolve_edit(
            "rename",
            None,
            EditResolver::rename_project("rename", "Renamed".into()),
        );
        assert_eq!(edit.settlement(true), Settlement::Landed { revision: 1 });
        let retired_view = runtime.resolve_edit(
            "rename again",
            None,
            EditResolver::rename_project("rename again", "Renamed again".into()),
        );
        assert_eq!(retired_view.settlement(false), Settlement::Retired);
        assert_eq!(retired_view.settlement(true), Settlement::Retired);
        runtime.open_project(ProjectDoc::empty("after", "After"));
        assert_eq!(edit.settlement(true), Settlement::Retired);
    }
}
