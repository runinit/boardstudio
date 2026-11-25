//! One shell consumer; workspace changes never remount the provider or drain a result twice.
use boardstudio_web_ui_shared::ui::toast::{ToastOptions, ToastProvider, use_toast};
use dioxus::prelude::*;

#[component]
pub(super) fn NotificationProvider(children: Element) -> Element {
    rsx! { ToastProvider { max_toasts: usize::MAX, class: "workbench-notifications", {children} } }
}

#[component]
pub(super) fn RuntimeNotifications() -> Element {
    let store = boardstudio_web_ui_model::use_app_store();
    let toasts = use_toast();
    use_effect(move || {
        let _ = (store.notifications_tick)();
        for notification in store.runtime().take_notifications() {
            if notification.is_error {
                toasts.error(notification.message, ToastOptions::new());
            } else {
                toasts.success(notification.message, ToastOptions::new());
            }
        }
    });
    rsx! { RuntimeReportBanner {} }
}

#[component]
pub(crate) fn RuntimeReportBanner() -> Element {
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
