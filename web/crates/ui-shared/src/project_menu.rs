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
                svg {
                    class: "size-[17px] fill-none stroke-current",
                    "aria-hidden": "true",
                    view_box: "0 0 24 24",
                    stroke_width: "1.7",
                    stroke_linecap: "round",
                    stroke_linejoin: "round",
                    circle { cx: "12", cy: "12", r: "3" }
                    path { d: "M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1-2.8 2.8-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.5V21h-4v-.1A1.7 1.7 0 0 0 9 19.4a1.7 1.7 0 0 0-1.9.3l-.1.1-2.8-2.8.1-.1a1.7 1.7 0 0 0 .3-1.9 1.7 1.7 0 0 0-1.5-1H3v-4h.1A1.7 1.7 0 0 0 4.6 9a1.7 1.7 0 0 0-.3-1.9l-.1-.1 2.8-2.8.1.1A1.7 1.7 0 0 0 9 4.6a1.7 1.7 0 0 0 1-1.5V3h4v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.9-.3l.1-.1 2.8 2.8-.1.1a1.7 1.7 0 0 0-.3 1.9 1.7 1.7 0 0 0 1.5 1H21v4h-.1a1.7 1.7 0 0 0-1.5 1Z" }
                }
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
                    for (index, (value, label)) in [("original", "Original"), ("shadcn", "shadcn")].into_iter().enumerate() {
                        DropdownMenuItem { value, index: index + 3, role: "menuitemradio", aria_checked: theme() == value,
                            on_select: move |value| {
                                crate::panels::write_workbench_theme_preference(preference_warning, value);
                                theme.set(value);
                            },
                            span { class: "inline-flex size-4", if theme() == value { Check {} } }
                            "{label}"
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
