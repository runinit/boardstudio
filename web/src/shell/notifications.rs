//! One shell consumer; workspace changes never remount the provider or drain a result twice.
use boardstudio_web_ui_shared::notifications::RuntimeReportBanner;
use boardstudio_web_ui_shared::ui::toast::{ToastOptions, ToastProvider, use_toast};
use dioxus::prelude::*;

#[component]
pub(crate) fn NotificationProvider(children: Element) -> Element {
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
    rsx! {
        RuntimeReportBanner {}
        OfflineUpdateBanner {}
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[component]
fn OfflineUpdateBanner() -> Element {
    rsx! {}
}

#[cfg(target_arch = "wasm32")]
#[component]
fn OfflineUpdateBanner() -> Element {
    use boardstudio_web_host::host::{AdoptionOutcome, adopt_waiting};
    use boardstudio_web_ui_shared::ui::button::{Button, ButtonSize, ButtonVariant};

    let store = boardstudio_web_ui_model::use_app_store();
    let mut waiting = use_signal(|| None::<web_sys::ServiceWorker>);
    let mut dismissed = use_signal(|| false);
    let mut updating = use_signal(|| false);
    let mut feedback = use_signal(|| None::<&'static str>);
    use_effect(move || {
        let _ = (store.notifications_tick)();
        let worker = store.runtime().waiting_offline_worker();
        if *waiting.peek() != worker {
            waiting.set(worker);
            dismissed.set(false);
            feedback.set(None);
        }
    });

    rsx! {
        if !dismissed() && let Some(worker) = waiting() {
            div { class: "flex flex-none flex-wrap items-center gap-x-2 gap-y-1 border-t border-border bg-card px-3 py-1 text-xs",
                p { class: "m-0 mr-auto text-muted-foreground", role: "status",
                    "A new version is available"
                    if let Some(message) = feedback() {
                        span { class: "ml-2", "{message}" }
                    }
                }
                Button {
                    size: ButtonSize::Sm,
                    disabled: updating(),
                    onclick: move |_| {
                        if *updating.peek() {
                            return;
                        }
                        let worker = worker.clone();
                        updating.set(true);
                        feedback.set(None);
                        spawn(async move {
                            let result = adopt_waiting(worker.clone()).await;
                            if waiting.peek().as_ref() == Some(&worker) {
                                feedback.set(match result {
                                    Ok(AdoptionOutcome::Reloading) => None,
                                    Ok(AdoptionOutcome::OtherTabsOpen) => {
                                        Some("Close other BoardStudio tabs to finish updating.")
                                    }
                                    Err(_) => Some("Could not finish updating. Try again."),
                                });
                            }
                            updating.set(false);
                        });
                    },
                    "Update now"
                }
                Button {
                    size: ButtonSize::Sm,
                    variant: ButtonVariant::Ghost,
                    disabled: updating(),
                    onclick: move |_| dismissed.set(true),
                    "Dismiss"
                }
            }
        }
    }
}
