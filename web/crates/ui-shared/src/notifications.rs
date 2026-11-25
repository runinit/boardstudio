//! Shared runtime status banner rendered in the page shell and Export workspace.
use dioxus::prelude::*;

#[component]
pub fn RuntimeReportBanner() -> Element {
    let Some(store) = boardstudio_web_ui_model::try_use_app_store() else {
        return rsx! {};
    };
    let status = store.status.read();
    let alert = status.is_alert;
    let transient = status.is_transient;
    let message = status.message.as_str();
    rsx! {
        if !transient && (alert || message != "Saved locally.") {
            p {
                role: if alert { "alert" } else { "status" },
                "aria-live": if alert { "assertive" } else { "polite" },
                class: "m-0 flex-none truncate border-t border-border bg-card px-3 py-[5px] text-xs text-muted-foreground",
                "{message}"
            }
        }
    }
}
