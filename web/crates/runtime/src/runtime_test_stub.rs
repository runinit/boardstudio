//! Native test Runtime: Session and Core are real; browser effects use in-memory ports.
use crate::gate_driver::{GateDriver, OneShotBehavior};
pub use boardstudio_application::DirtySlices;
use boardstudio_application::{
    AcceptedSnapshot, CommandOutcome, CommitOutcome, Completion, EditResolver, Effect, Event,
    GestureBegin, GestureEndOutcome, MatrixCellSelection, OperationId, ReadModel, Resolution,
    SaveResult, Scope, SelectionMode, Session, SessionStep, SnapshotToken,
};
use boardstudio_model::model::{EditOperation, Position, ProjectDoc, Vec2};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};

#[path = "runtime/effects.rs"]
mod effects;

pub type DirtyNotifier = Rc<dyn Fn(DirtySlices)>;

/// A synchronous adapter for the browser Runtime's session-driven edit behavior.
///
/// The public surface deliberately matches what native-mounted workspace tests need.
/// A submitted event runs through Session, CoreEngine and memory saves until it settles or
/// reaches a one-shot test gate.
pub struct Runtime {
    session: RefCell<Session>,
    pub(crate) operation_outcomes: crate::operation_outcomes::OperationOutcomes,
    next_operation: Cell<u64>,
    dirty_notifier: RefCell<Option<DirtyNotifier>>,
    saves: RefCell<BTreeMap<String, ProjectDoc>>,
    gates: GateDriver,
    save_entered: Cell<bool>,
    parked_save: RefCell<Option<(boardstudio_application::SaveAttemptId, ProjectDoc)>>,
    /// Events submitted through this Runtime, retained for read-only test assertions.
    pub events: EventLog,
}

/// A read-only view of submitted events. Mutation stays inside the Runtime driver.
pub struct EventLog(RefCell<Vec<Event>>);

impl EventLog {
    fn new() -> Self {
        Self(RefCell::new(Vec::new()))
    }

    pub fn borrow(&self) -> std::cell::Ref<'_, Vec<Event>> {
        self.0.borrow()
    }

    fn push(&self, event: Event) {
        self.0.borrow_mut().push(event);
    }
}

impl Runtime {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            session: RefCell::new(Session::new()),
            operation_outcomes: Default::default(),
            next_operation: Cell::new(1),
            dirty_notifier: RefCell::default(),
            saves: RefCell::new(BTreeMap::new()),
            gates: GateDriver::default(),
            save_entered: Cell::new(false),
            parked_save: RefCell::new(None),
            events: EventLog::new(),
        })
    }

    pub fn model(&self) -> ReadModel {
        self.with_model(Clone::clone)
    }

    pub fn with_model<R>(&self, f: impl FnOnce(&ReadModel) -> R) -> R {
        f(self.session.borrow().read_model())
    }

    pub fn scope(&self) -> Option<Scope> {
        self.session.borrow().scope()
    }

    pub fn operation(&self) -> OperationId {
        let operation = OperationId(self.next_operation.get());
        self.next_operation.set(
            self.next_operation
                .get()
                .checked_add(1)
                .expect("operation identity exhausted"),
        );
        operation
    }

    pub fn observe_operation(
        &self,
        operation: OperationId,
    ) -> crate::operation_outcomes::OutcomeSlot {
        self.operation_outcomes.observe(operation)
    }

    effects::typed_commands!(self, &self);

    pub fn start_generation(&self, scope: Scope) {
        let operation_id = self.operation();
        self.apply_async(|session| session.start_generation(operation_id, scope));
    }

    pub fn open_project(
        &self,
        document: ProjectDoc,
    ) -> Option<crate::operation_outcomes::OutcomeSlot> {
        let operation_id = self.operation();
        let slot = self.observe_operation(operation_id);
        self.apply_async(|session| session.open_document(operation_id, document));
        Some(slot)
    }

    pub fn scope_epoch(&self) -> u64 {
        self.session.borrow().scope_epoch()
    }

    pub fn subscribe_dirty(&self, notify: DirtyNotifier) {
        *self.dirty_notifier.borrow_mut() = Some(notify);
    }

    pub fn unsubscribe_dirty(&self) {
        self.dirty_notifier.borrow_mut().take();
    }

    fn notify_dirty(&self, dirty: DirtySlices) {
        if dirty.is_empty() {
            return;
        }
        let notify = self.dirty_notifier.borrow().clone();
        if let Some(notify) = notify {
            notify(dirty);
        }
    }

    /// Temporary Wave 2–3 adapter for UI callers still using Session events.
    pub fn submit(&self, event: Event) {
        self.events.push(event.clone());
        self.apply_async(|session| SessionStep {
            dirty: effects::SESSION_SLICES,
            effects: session.submit(event),
        });
    }

    fn apply_sync<T>(
        &self,
        command: impl FnOnce(&mut Session) -> CommandOutcome<T>,
    ) -> Result<T, String> {
        let CommandOutcome {
            result,
            dirty,
            effects,
        } = command(&mut self.session.borrow_mut());
        self.apply_step(SessionStep { dirty, effects });
        result
    }

    fn apply_async(&self, command: impl FnOnce(&mut Session) -> SessionStep) {
        let step = command(&mut self.session.borrow_mut());
        self.apply_step(step);
    }

    fn apply_step(&self, step: SessionStep) {
        self.notify_dirty(step.dirty);
        self.drive(step.effects.into());
    }

    pub fn hold_next_save(&self) {
        self.save_entered.set(false);
        self.gates.hold_next_save();
    }

    pub fn fail_next_save(&self, reason: impl Into<String>) {
        self.gates.fail_next_save(reason);
    }

    /// Whether the held save has reached the in-memory adapter.
    pub fn save_entered(&self) -> bool {
        self.save_entered.get()
    }

    pub fn release_save(&self) {
        let Some((save_attempt_id, document)) = self.parked_save.borrow_mut().take() else {
            panic!("no parked save");
        };
        self.save_entered.set(false);
        self.saves
            .borrow_mut()
            .insert(document.id.clone(), document);
        self.finish_save(save_attempt_id);
    }

    pub fn saved_document(&self, project_id: &str) -> Option<ProjectDoc> {
        self.saves.borrow().get(project_id).cloned()
    }

    fn finish_save(&self, save_attempt_id: boardstudio_application::SaveAttemptId) {
        let effects = self.complete(Completion::Persist {
            save_attempt_id,
            result: SaveResult::Committed,
        });
        self.drive(effects.into());
    }

    fn complete(&self, event: Completion) -> Vec<Effect> {
        let step = self.session.borrow_mut().complete_step(event);
        self.notify_dirty(step.dirty);
        step.effects
    }

    fn drive(&self, mut effects: VecDeque<Effect>) {
        while let Some(effect) = effects.pop_front() {
            match effect {
                Effect::Persist {
                    save_attempt_id,
                    document,
                    ..
                } => effects.extend(self.run_save(save_attempt_id, document)),
                Effect::Settled {
                    operation_id,
                    outcome,
                    ..
                } => {
                    self.operation_outcomes.settle(operation_id, outcome);
                }
                _ => {}
            }
        }
    }
}

impl Runtime {
    fn run_save(
        &self,
        save_attempt_id: boardstudio_application::SaveAttemptId,
        document: std::sync::Arc<ProjectDoc>,
    ) -> VecDeque<Effect> {
        match self.gates.take_save() {
            Some(OneShotBehavior::Fail(reason)) => self
                .complete(Completion::Persist {
                    save_attempt_id,
                    result: SaveResult::Aborted(reason),
                })
                .into(),
            Some(OneShotBehavior::Hold) => {
                self.save_entered.set(true);
                *self.parked_save.borrow_mut() = Some((save_attempt_id, (*document).clone()));
                VecDeque::new()
            }
            None => self.commit_save(save_attempt_id, &document),
        }
    }

    fn commit_save(
        &self,
        save_attempt_id: boardstudio_application::SaveAttemptId,
        document: &ProjectDoc,
    ) -> VecDeque<Effect> {
        self.saves
            .borrow_mut()
            .insert(document.id.clone(), document.clone());
        self.complete(Completion::Persist {
            save_attempt_id,
            result: SaveResult::Committed,
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_subscriber_can_reenter_the_session_and_no_op_commands_are_quiet() {
        let runtime = Runtime::new();
        let observed = Rc::new(RefCell::new(Vec::new()));
        runtime.subscribe_dirty(Rc::new({
            let runtime = Rc::downgrade(&runtime);
            let observed = observed.clone();
            move |dirty| {
                observed.borrow_mut().push(dirty);
                let runtime = runtime.upgrade().unwrap();
                let camera = runtime.with_model(|model| model.camera);
                runtime.set_camera(camera.center, camera.zoom).unwrap();
            }
        }));

        runtime.set_camera(Vec2::default(), 2.0).unwrap();
        assert_eq!(*observed.borrow(), [DirtySlices::CAMERA]);
        assert_eq!(runtime.operation(), OperationId(1));
        assert!(runtime.events.borrow().is_empty());

        runtime.unsubscribe_dirty();
        runtime.set_camera(Vec2::default(), 3.0).unwrap();
        assert_eq!(*observed.borrow(), [DirtySlices::CAMERA]);
    }
}
