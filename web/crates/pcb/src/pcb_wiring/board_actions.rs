use boardstudio_core_mechanical_base::electrical::ElectricalPlan;
use boardstudio_model::model::ElectricalHandoffBaseline;
use boardstudio_web_ui_model::AppStore;
use boardstudio_web_ui_shared::inspector_fields::TOUCH_CLS;
use boardstudio_web_ui_shared::inspector_primitives::{DisclosureCard, FindingCard, ItemCard};
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertVariant};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;

use super::{PcbWiringSource, current_snapshot, guard_current};

type RemapResult = (String, Result<(), String>);

pub(super) fn diagnostics(plan: &ElectricalPlan) -> Element {
    let visible_count = plan.diagnostics.len().min(3);
    let overflow_count = plan.diagnostics.len() - visible_count;
    let cards = |skip, count, prefix: &str| {
        rsx! {
            div { class: "grid gap-1.5",
                for (index, diagnostic) in plan.diagnostics.iter().skip(skip).take(count).enumerate() {
                    FindingCard {
                        key: "{prefix}{index}",
                        title: diagnostic_title(&diagnostic.severity, &diagnostic.message).to_owned(),
                        message: diagnostic.message.clone(),
                        is_error: diagnostic.severity == "error",
                    }
                }
            }
        }
    };
    rsx! {
        {cards(0, visible_count, "")}
        if overflow_count > 0 {
            DisclosureCard {
                title: if overflow_count == 1 {
                    "Show 1 more diagnostic".to_owned()
                } else {
                    format!("Show {overflow_count} more diagnostics")
                },
                default_open: false,
                {cards(visible_count, overflow_count, "more-")}
            }
        }
    }
}

fn diagnostic_title(severity: &str, message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    if lower.contains("controller") {
        "Controller required"
    } else if lower.contains("diode") {
        "Missing diode"
    } else if lower.contains("terminal") {
        "Switch terminals"
    } else if lower.contains("gpio") || lower.contains("pin") {
        "Pin budget"
    } else if lower.contains("ratline") {
        "Unrouted ratlines"
    } else if severity == "error" {
        "Wiring error"
    } else {
        "Wiring warning"
    }
}

pub(super) fn protected_handoff(
    store: AppStore,
    source: PcbWiringSource,
    handoff: Option<&ElectricalHandoffBaseline>,
    remap: Option<RemapResult>,
    mut remap_feedback: Signal<Option<RemapResult>>,
) -> Element {
    rsx! {
        div { aria_label: "Protected handoff",
            ItemCard {
                title: "Protected handoff",
            if let Some(handoff) = handoff {
                p { class: "od-hint", "Pins protected by PCB handoff at revision {handoff.revision}." }
                DisclosureCard { default_open: false, title: "Review PCB remap",
                    p { class: "od-hint", "Changing a protected assignment creates a new hardware revision." }
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: TOUCH_CLS,
                        onclick: {
                                let fingerprint = handoff.fingerprint.clone();
                            let board_id = source.identity.scope.board_id.clone();
                            move |_| {
                                let runtime = store.runtime();
                                let Some(snapshot) = current_snapshot(&runtime, &source)
                                    .filter(|_| guard_current(store, &runtime))
                                else {
                                    return;
                                };
                                let result = runtime
                                    .review_electrical_remap(
                                        snapshot.document.revision,
                                        board_id.clone(),
                                        fingerprint.clone(),
                                    )
                                    .map(|_| ());
                                remap_feedback.set(Some((board_id.clone(), result)));
                            }
                        },
                        "Start a new PCB revision"
                    }
                }
            }
            if let Some((_, result)) = remap {
                match result {
                    Ok(()) => rsx! { p { class: "od-hint", role: "status", "New PCB revision started. Regenerate PCB and firmware before export." } },
                    Err(message) => rsx! { Alert { variant: AlertVariant::Destructive, "{message}" } },
                }
            }
            }
        }
    }
}
