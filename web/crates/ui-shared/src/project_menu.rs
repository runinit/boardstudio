//! Project menu pieces shared by the shell's menu and the Library page.
use crate::ui::dropdown_menu::{
    DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator,
    DropdownMenuTrigger,
};
use crate::ui::icons::Check;
use boardstudio_application::Durability;
use boardstudio_web_ui_model::state::{AppearanceState, PreferenceStorageWarning, ThemeState};
use dioxus::prelude::*;

pub fn close_project_menu() {
    let Some(menu) = crate::dom::query("details[data-project-menu]") else {
        return;
    };
    crate::dom::remove_attribute(&menu, "open");
    if let Some(summary) = crate::dom::query_in(&menu, "summary") {
        crate::dom::focus(&summary);
    }
}

/// Browser preferences; the shell may open Settings from the Project menu too.
#[component]
pub fn ThemePicker(#[props(default)] open: Option<Signal<bool>>) -> Element {
    let fallback_open = use_signal(|| false);
    let mut open = open.unwrap_or(fallback_open);
    let mut appearance = use_context::<AppearanceState>().0;
    let mut theme = use_context::<ThemeState>().0;
    let preference_warning = use_context::<PreferenceStorageWarning>().0;
    rsx! {
        DropdownMenu { open: open(), on_open_change: move |next| open.set(next),
            DropdownMenuTrigger {
                class: "workspace-settings-trigger",
                aria_label: "Settings",
                title: "Settings",
                crate::ui::icons::Settings { class: "size-[17px]" }
            }
            DropdownMenuContent { class: "header-settings-menu",
                div { role: "group", aria_label: "Appearance",
                    DropdownMenuLabel { "Appearance" }
                    for (index, (value, label)) in [("system", "System"), ("light", "Light"), ("dark", "Dark")].into_iter().enumerate() {
                        DropdownMenuItem { value, index, role: "menuitemradio", aria_checked: appearance() == value,
                            on_select: move |value| {
                                crate::panels::write_appearance_preference(preference_warning, value);
                                appearance.set(value);
                            },
                            span { class: "inline-flex size-4", if appearance() == value { Check {} } }
                            "{label}"
                        }
                    }
                }
                DropdownMenuSeparator {}
                div { role: "group", aria_label: "Theme",
                    DropdownMenuLabel { "Theme" }
                    for (index, (value, label)) in [
                        ("original", "Original"),
                        ("shadcn", "shadcn"),
                        ("aubergine", "Aubergine"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        DropdownMenuItem { value, index: index + 3, role: "menuitemradio", aria_checked: theme() == value,
                            on_select: move |value| {
                                let normalized = crate::panels::normalize_workbench_theme(value);
                                crate::panels::write_workbench_theme_preference(preference_warning, normalized);
                                theme.set(normalized);
                            },
                            span { class: "inline-flex size-4 shrink-0", if theme() == value { Check {} } }
                            span { class: "flex-1", "{label}" }
                            span {
                                class: "theme-swatches",
                                "data-palette": value,
                                "aria-hidden": "true",
                                i {}
                                i {}
                                i {}
                            }
                        }
                    }
                }
            }
        }
    }
}

pub fn durability_label(durability: &Durability) -> &'static str {
    match durability {
        Durability::Saved { .. } => "Saved",
        Durability::Saving { .. } => "Saving…",
        Durability::Failed { .. } => "Save failed",
        _ => "Pending",
    }
}
