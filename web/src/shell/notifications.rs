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
        OfflineUpdateNotice {}
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[component]
fn OfflineUpdateNotice() -> Element {
    rsx! {}
}

#[cfg(target_arch = "wasm32")]
#[component]
fn OfflineUpdateNotice() -> Element {
    use boardstudio_web_host::host::{AdoptionOutcome, adopt_waiting};
    use boardstudio_web_ui_shared::{
        dom,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            icons::Download,
            popover::{Popover, PopoverContent, PopoverTitle, PopoverTrigger},
        },
    };

    let store = boardstudio_web_ui_model::use_app_store();
    let mut waiting = use_signal(|| None::<web_sys::ServiceWorker>);
    let mut dismissed = use_signal(|| false);
    let mut open = use_signal(|| false);
    let mut updating = use_signal(|| false);
    let mut feedback = use_signal(|| None::<&'static str>);
    use_effect(move || {
        let _ = (store.notifications_tick)();
        let worker = store.runtime().waiting_offline_worker();
        if *waiting.peek() != worker {
            waiting.set(worker);
            dismissed.set(false);
            open.set(false);
            feedback.set(None);
        }
    });

    let available = waiting().filter(|_| !dismissed());
    rsx! {
        p { class: "sr-only", role: "status",
            if available.is_some() {
                "A new version of BoardStudio is available."
            }
        }
        if let Some(worker) = available {
            Popover {
                is_modal: false, class: "workbench-update", open: open(),
                on_open_change: move |next| open.set(next),
                PopoverTrigger { class: "workbench-update-trigger",
                    Download { class: "size-4" }
                    "Update available"
                }
                PopoverContent { id: "offline-update-details", aria_label: "BoardStudio update",
                    PopoverTitle { "A new version is available" }
                    p { class: "m-0 text-sm text-muted-foreground", role: "status",
                        if let Some(message) = feedback() {
                            "{message}"
                        } else {
                            "BoardStudio will reload to apply the update."
                        }
                    }
                    div { class: "mt-3 flex flex-wrap gap-2",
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
                            if updating() { "Updating…" } else { "Update now" }
                        }
                        Button {
                            size: ButtonSize::Sm,
                            variant: ButtonVariant::Ghost,
                            disabled: updating(),
                            onclick: move |_| {
                                dismissed.set(true);
                                open.set(false);
                                if let Some(workbench) = dom::get_element_by_id("m1-workbench") {
                                    dom::focus_prevent_scroll(&workbench);
                                }
                            },
                            "Dismiss"
                        }
                    }
                }
            }
        }
    }
}
