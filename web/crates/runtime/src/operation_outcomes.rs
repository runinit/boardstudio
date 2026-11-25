//! Opt-in observation of asynchronous Session settlements.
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
}
