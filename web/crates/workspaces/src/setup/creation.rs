//! Shell-owned creation survives dismissal of either Library entry point.
use boardstudio_web_runtime::case_generation_lifecycle::AutomaticCaseGeneration;
use boardstudio_web_ui_model::{
    AppStore,
    state::{CaseGenerationState, SetupGuideRequest},
};
use dioxus::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct KeyboardCreation {
    pub pending: Signal<bool>,
    pub error: Signal<String>,
    pub start: Callback<()>,
}

pub fn use_keyboard_creation(
    store: AppStore,
    mut project_created: Signal<Option<SetupGuideRequest>>,
) -> Signal<String> {
    let mut new_error = use_signal(String::new);
    let automatic = use_signal(AutomaticCaseGeneration::new);
    use_context_provider(move || CaseGenerationState { automatic });
    let mut pending = use_signal(|| false);
    let start = use_callback(move |()| {
        if pending() {
            return;
        }
        new_error.set(String::new());
        let open = match store.runtime().create_new_keyboard() {
            Ok(open) => open,
            Err(error) => return new_error.set(error),
        };
        pending.set(true);
        spawn(async move {
            match open.await {
                Ok(None) => {}
                Ok(Some(saved)) => project_created.set(Some(SetupGuideRequest {
                    project_id: saved.document.id.clone(),
                    request_id: saved.document.id.clone(),
                    start_at_project: true,
                })),
                Err(error) => new_error.set(error),
            }
            pending.set(false);
        });
    });
    use_context_provider(|| KeyboardCreation {
        pending,
        error: new_error,
        start,
    });
    new_error
}
