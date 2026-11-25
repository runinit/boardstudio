//! New-keyboard creation settlement & CaseGenerationState provider.
use boardstudio_application::{Durability, Lifecycle, TerminalOutcome};
use boardstudio_web_runtime::case_generation_lifecycle::AutomaticCaseGeneration;
use boardstudio_web_ui_model::{
    AppStore,
    setup_guide::{CreationSettlement, creation_settlement},
    state::{CaseGenerationState, PendingNewKeyboard, SetupGuideRequest},
};
use dioxus::prelude::*;

pub fn use_keyboard_creation(
    store: AppStore,
    mut pending_new: Signal<Option<PendingNewKeyboard>>,
    mut project_created: Signal<Option<SetupGuideRequest>>,
    mut new_error: Signal<String>,
) {
    let live_preview = use_signal(|| true);
    let automatic = use_signal(AutomaticCaseGeneration::new);
    use_context_provider(move || CaseGenerationState {
        live_preview,
        automatic,
    });
    use_effect(move || {
        let Some(pending) = pending_new() else {
            return;
        };
        let lifecycle = (store.lifecycle)();
        let durability = (store.durability)();
        let doc_meta = store
            .document
            .read()
            .as_ref()
            .map(|d| (d.id.clone(), d.revision));
        let Some(outcome) = pending.outcome.borrow().clone() else {
            return;
        };
        match outcome {
            TerminalOutcome::Completed => {
                let settled = creation_settlement(
                    &pending.project_id,
                    doc_meta.as_ref().map(|(id, _)| id.as_str()),
                    lifecycle == Lifecycle::Ready
                        && doc_meta.as_ref().is_some_and(|(_, rev)| {
                            durability == Durability::Saved { revision: *rev }
                        }),
                );
                match settled {
                    CreationSettlement::Wait => return,
                    CreationSettlement::Retire => {
                        new_error.set(
                            "The new keyboard was superseded before it could open. Try again."
                                .into(),
                        );
                        pending_new.set(None);
                        return;
                    }
                    CreationSettlement::Reveal => {}
                }
                project_created.set(Some(SetupGuideRequest {
                    project_id: pending.project_id.clone(),
                    request_id: pending.project_id,
                    start_at_project: true,
                }));
                pending_new.set(None);
                new_error.set(String::new());
            }
            TerminalOutcome::Rejected(m)
            | TerminalOutcome::PersistenceFailed(m)
            | TerminalOutcome::ExecutorFailed(m) => {
                new_error.set(m);
                pending_new.set(None);
            }
            TerminalOutcome::Superseded | TerminalOutcome::Cancelled | TerminalOutcome::Closed => {
                new_error.set("The new keyboard could not be opened. Try again.".into());
                pending_new.set(None);
            }
        }
    });
}
