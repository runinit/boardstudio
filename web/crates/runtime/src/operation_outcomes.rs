//! Opt-in observation of asynchronous Session settlements.
use boardstudio_application::{OperationId, TerminalOutcome};
use futures_channel::oneshot;
use std::{cell::RefCell, collections::BTreeMap};

pub type OutcomeReceiver = oneshot::Receiver<TerminalOutcome>;

#[derive(Default)]
pub struct OperationOutcomes {
    waiting: RefCell<BTreeMap<OperationId, Vec<oneshot::Sender<TerminalOutcome>>>>,
}

impl OperationOutcomes {
    pub fn observe(&self, operation: OperationId) -> OutcomeReceiver {
        let (send, receive) = oneshot::channel();
        let mut waiting = self.waiting.borrow_mut();
        waiting.retain(|_, observers| observers.iter().any(|s| !s.is_canceled()));
        waiting.entry(operation).or_default().push(send);
        receive
    }

    pub fn settle(&self, operation: OperationId, outcome: &TerminalOutcome) -> bool {
        let observers = self.waiting.borrow_mut().remove(&operation);
        let mut delivered = false;
        for send in observers.into_iter().flatten() {
            delivered |= send.send(outcome.clone()).is_ok();
        }
        delivered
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
        for (id, mut slot) in [(OperationId(2), second), (OperationId(1), first)] {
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
            assert!(slot.try_recv().unwrap().is_none());
            assert_eq!(*operation_id, id);
            assert!(outcomes.settle(*operation_id, outcome));
            assert_eq!(
                slot.try_recv().unwrap(),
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
        let mut current = outcomes.observe(OperationId(2));
        assert!(!outcomes.settle(OperationId(1), &TerminalOutcome::Completed));
        assert!(!outcomes.settle(
            OperationId(3),
            &TerminalOutcome::Rejected("other job".into())
        ));
        assert!(current.try_recv().unwrap().is_none());
        assert!(outcomes.settle(
            OperationId(2),
            &TerminalOutcome::PersistenceFailed("disk".into())
        ));
        assert_eq!(
            current.try_recv().unwrap(),
            Some(TerminalOutcome::PersistenceFailed("disk".into()))
        );
    }
}
