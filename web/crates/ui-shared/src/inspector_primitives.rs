//! Reusable OpenDesign-aligned inspector layout primitives shared across workspaces.
//!
//! Styled by `.od-*` rules in `web/assets/docks.css` so every workspace panel
//! (Layout, PCB, Keymap, Keycaps, Case, Parts) composes the same section headers,
//! segmented choices, key-value summaries, status badges, and finding cards.
use dioxus::prelude::*;

/// Semantic tone for [`StatusBadge`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusBadgeTone {
    #[default]
    Neutral,
    Ready,
    Warn,
    Blocked,
}

impl StatusBadgeTone {
    const fn class_name(self) -> &'static str {
        match self {
            Self::Neutral => "od-badge",
            Self::Ready => "od-badge is-ready",
            Self::Warn => "od-badge is-warn",
            Self::Blocked => "od-badge is-blocked",
        }
    }
}

/// Compact 18px semantic pill badge (e.g. `matrix`, `ready`, `2`).
#[component]
pub fn StatusBadge(label: String, #[props(default)] tone: StatusBadgeTone) -> Element {
    rsx! {
        span { class: tone.class_name(), "{label}" }
    }
}

/// Uppercase 11px inspector section heading (`<h2>`) with optional right-aligned [`StatusBadge`].
#[component]
pub fn SectionHeading(
    title: String,
    #[props(into, optional)] badge: Option<String>,
    #[props(default)] badge_tone: StatusBadgeTone,
) -> Element {
    rsx! {
        div { class: "od-section-title",
            h2 { class: "m-0 text-[inherit] font-[inherit] tracking-[inherit] leading-[inherit]", "{title}" }
            if let Some(badge) = badge {
                StatusBadge { label: badge, tone: badge_tone }
            }
        }
    }
}

/// Dashed-bottom key/value summary row with tabular numerals (`wrap: true` allows long values to wrap cleanly).
#[component]
pub fn KeyValueRow(
    label: String,
    value: String,
    #[props(into, optional)] title: Option<String>,
    #[props(default)] wrap: bool,
) -> Element {
    let tooltip = title.unwrap_or_else(|| value.clone());
    rsx! {
        div { class: if wrap { "od-kv is-wrap" } else { "od-kv" },
            span { "{label}" }
            span { title: "{tooltip}", "{value}" }
        }
    }
}

/// Recessed segmented pill choice row (`.od-choice-row`) for filters and modes.
#[component]
pub fn ChoiceRow<T: Clone + PartialEq + 'static>(
    aria_label: String,
    value: T,
    options: Vec<(T, String)>,
    on_select: EventHandler<T>,
) -> Element {
    rsx! {
        div { class: "od-choice-row", role: "group", aria_label: "{aria_label}",
            for (index, (option_value, label)) in options.into_iter().enumerate() {
                {
                    let pressed = option_value == value;
                    rsx! {
                        button {
                            key: "{index}",
                            r#type: "button",
                            aria_pressed: pressed,
                            onclick: move |_| on_select.call(option_value.clone()),
                            "{label}"
                        }
                    }
                }
            }
        }
    }
}

/// Bordered finding / diagnostic card with warning or error icon.
#[component]
pub fn FindingCard(title: String, message: String, #[props(default)] is_error: bool) -> Element {
    rsx! {
        div {
            class: if is_error { "od-finding-row is-error" } else { "od-finding-row" },
            svg {
                view_box: "0 0 24 24",
                fill: "none",
                stroke: "currentColor",
                stroke_width: "1.7",
                stroke_linecap: "round",
                stroke_linejoin: "round",
                "aria-hidden": "true",
                path { d: "M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0Z" }
                path { d: "M12 9v4" }
                path { d: "M12 17h.01" }
            }
            div { class: "min-w-0",
                strong { "{title}" }
                p { "{message}" }
            }
        }
    }
}

/// Compact 26px inspector list item (`label` left, tabular `meta` right).
#[component]
pub fn CompactListRow(
    label: String,
    meta: String,
    #[props(into, optional)] title: Option<String>,
) -> Element {
    let tooltip = title.unwrap_or_else(|| label.clone());
    rsx! {
        li { class: "od-net-row",
            strong { title: "{tooltip}", "{label}" }
            span { "{meta}" }
        }
    }
}
