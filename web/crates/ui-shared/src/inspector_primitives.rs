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
            h2 { class: "m-0 [font-size:inherit] [font-weight:inherit] [letter-spacing:inherit] [line-height:inherit] [color:inherit]", "{title}" }
            if let Some(badge) = badge {
                StatusBadge { label: badge, tone: badge_tone }
            }
        }
    }
}

/// Static open right-panel section (`<section class="od-panel-section">`) with [`SectionHeading`].
#[component]
pub fn PanelSection(
    title: String,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(into, optional)] badge: Option<String>,
    #[props(default)] badge_tone: StatusBadgeTone,
    #[props(into, optional)] tabindex: Option<String>,
    children: Element,
) -> Element {
    let label = aria_label.unwrap_or_else(|| title.clone());
    rsx! {
        section { class: "od-panel-section", "aria-label": "{label}", tabindex: tabindex,
            SectionHeading { title, badge, badge_tone }
            {children}
        }
    }
}

/// Top-level collapsible right-panel accordion (`<details class="od-panel-section od-panel-accordion">`).
///
/// Uses the uppercase 11px `.od-section-title` header as `<summary>` with an optional
/// [`StatusBadge`] and a right-aligned chevron that rotates 180deg when open, matching
/// OpenDesign Workbench v2's `.case-settings-accordion` / `.pin-overrides` methodology.
/// Set `lazy: true` to defer mounting heavy children until the accordion is first opened.
#[component]
pub fn PanelAccordion(
    title: String,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(into, optional)] badge: Option<String>,
    #[props(default)] badge_tone: StatusBadgeTone,
    #[props(default)] default_open: bool,
    #[props(default)] lazy: bool,
    #[props(into, optional)] finding_key: Option<String>,
    children: Element,
) -> Element {
    let is_open = use_signal(|| default_open);
    let ever_opened = use_signal(|| default_open);
    #[cfg(target_arch = "wasm32")]
    let listener =
        use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None::<crate::DomEventListener>)));
    let on_mount = move |event: MountedEvent| {
        #[cfg(target_arch = "wasm32")]
        {
            use boardstudio_web_host::dom;
            let Some(details) = dom::mounted_element(&event) else {
                return;
            };
            let target = details.clone();
            let mut is_open = is_open;
            let mut ever_opened = ever_opened;
            let mut sync_open = move || {
                let open = dom::has_attribute(&details, "open");
                if open && !*ever_opened.peek() {
                    ever_opened.set(true);
                }
                if *is_open.peek() != open {
                    is_open.set(open);
                }
            };
            *listener.borrow_mut() = crate::DomEventListener::listen(
                target.as_web_sys().as_ref(),
                "toggle",
                false,
                move |_| sync_open(),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = event;
    };
    let label = aria_label.unwrap_or_else(|| title.clone());
    let mount_children = !lazy || ever_opened();
    rsx! {
        details {
            class: "od-panel-section od-panel-accordion",
            "aria-label": "{label}",
            open: is_open(),
            onmounted: on_mount,
            summary { class: "od-section-title",
                h2 { class: "m-0 [font-size:inherit] [font-weight:inherit] [letter-spacing:inherit] [line-height:inherit] [color:inherit]", "{title}" }
                div { class: "od-accordion-meta",
                    if let Some(badge) = badge {
                        StatusBadge { label: badge, tone: badge_tone }
                    }
                    crate::ui::icons::ChevronDown { class: "od-accordion-chevron" }
                }
            }
            div { class: "od-accordion-reveal",
                div {
                    class: "od-accordion-content",
                    tabindex: finding_key.as_ref().map(|_| "-1"),
                    "data-case-finding": finding_key,
                    if mount_children {
                        {children}
                    }
                }
            }
        }
    }
}

/// Flat labeled sub-block (`.od-subsection`) for grouping controls inside a [`PanelAccordion`]
/// without nesting another collapsible disclosure card.
#[component]
pub fn SubSection(
    title: String,
    #[props(into, optional)] badge: Option<String>,
    #[props(default)] badge_tone: StatusBadgeTone,
    #[props(into, optional)] finding_key: Option<String>,
    children: Element,
) -> Element {
    rsx! {
        div {
            class: "od-subsection",
            tabindex: finding_key.as_ref().map(|_| "-1"),
            "data-case-finding": finding_key,
            div { class: "od-group-label",
                h3 { class: "m-0 [font-size:inherit] [font-weight:inherit] [letter-spacing:inherit] [line-height:inherit] [color:inherit]", "{title}" }
                if let Some(badge) = badge {
                    StatusBadge { label: badge, tone: badge_tone }
                }
            }
            {children}
        }
    }
}

/// Repeatable item card (`<fieldset class="od-item-card">`) for editable list items
/// (e.g. hardware, critical fits, openings, mounts, attachments, sandwich layers).
#[component]
pub fn ItemCard(
    title: String,
    #[props(into, optional)] badge: Option<String>,
    #[props(default)] badge_tone: StatusBadgeTone,
    #[props(optional)] action: Option<Element>,
    children: Element,
) -> Element {
    rsx! {
        fieldset { class: "od-item-card",
            legend { class: "sr-only", "{title}" }
            div { class: "od-item-card-head",
                span { class: "od-item-card-title", "aria-hidden": "true", "{title}" }
                if badge.is_some() || action.is_some() {
                    div { class: "od-item-card-meta",
                        if let Some(badge) = badge {
                            StatusBadge { label: badge, tone: badge_tone }
                        }
                        if let Some(action) = action {
                            {action}
                        }
                    }
                }
            }
            div { class: "od-item-card-body",
                {children}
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
    #[props(default)] wrap: bool,
    #[props(default)] disabled: bool,
    #[props(into, optional)] disabled_reason: Option<String>,
) -> Element {
    rsx! {
        div {
            class: if wrap { "od-choice-row is-wrap" } else { "od-choice-row" },
            role: "group",
            aria_label: "{aria_label}",
            for (index, (option_value, label)) in options.into_iter().enumerate() {
                {
                    let pressed = option_value == value;
                    rsx! {
                        button {
                            key: "{index}",
                            r#type: "button",
                            aria_pressed: pressed,
                            disabled,
                            title: disabled_reason.clone(),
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
            crate::ui::icons::TriangleAlert {}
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

/// Top summary card inside a semantic pane (`.od-summary-card`), with optional
/// status badge, muted subtitle, progress bar, and nested summary lines or controls.
#[component]
pub fn SummaryCard(
    title: String,
    #[props(into, optional)] badge: Option<String>,
    #[props(default)] badge_tone: StatusBadgeTone,
    #[props(into, optional)] subtitle: Option<String>,
    #[props(default)] progress_percent: Option<u8>,
    #[props(default)] class: String,
    #[props(default)] children: Element,
) -> Element {
    let card_class = if class.is_empty() {
        "od-summary-card".to_owned()
    } else {
        format!("od-summary-card {class}")
    };
    rsx! {
        div { class: "{card_class}",
            div { class: "od-summary-top",
                h3 { "{title}" }
                if let Some(badge) = badge {
                    StatusBadge { label: badge, tone: badge_tone }
                }
            }
            if let Some(subtitle) = subtitle {
                p { "{subtitle}" }
            }
            if let Some(pct) = progress_percent {
                {
                    let clamped = pct.min(100);
                    rsx! {
                        div {
                            class: "od-progress",
                            role: "progressbar",
                            "aria-valuenow": "{clamped}",
                            "aria-valuemin": "0",
                            "aria-valuemax": "100",
                            i { style: "width: {clamped}%" }
                        }
                    }
                }
            }
            {children}
        }
    }
}

/// Horizontal label/value divider line inside a [`SummaryCard`].
#[component]
pub fn SummaryLine(label: String, value: String) -> Element {
    rsx! {
        div { class: "od-summary-line",
            span { "{label}" }
            span { "{value}" }
        }
    }
}

/// One step in a [`ScopeBreadcrumb`] chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeCrumb {
    pub id: String,
    pub label: String,
    pub current: bool,
}

/// Clickable parent-scope breadcrumb strip (`.od-scope-crumbs`), e.g. `Board › Left half › Left main › Col 2 › Key R1 C2`.
#[component]
pub fn ScopeBreadcrumb(
    aria_label: String,
    crumbs: Vec<ScopeCrumb>,
    on_select: EventHandler<String>,
) -> Element {
    rsx! {
        nav { class: "od-scope-crumbs", aria_label: "{aria_label}",
            for (index, crumb) in crumbs.into_iter().enumerate() {
                {
                    let id = crumb.id;
                    let label = crumb.label;
                    let current = crumb.current;
                    rsx! {
                        Fragment {
                            key: "{id}",
                            if index > 0 {
                                span { class: "od-crumb-sep", "aria-hidden": "true", "›" }
                            }
                            button {
                                r#type: "button",
                                class: if current { "od-crumb is-current" } else { "od-crumb" },
                                "aria-current": current.then_some("location"),
                                onclick: move |_| on_select.call(id.clone()),
                                "{label}"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Muted bordered container for inline parent/mirror/anchor relation summaries.
#[component]
pub fn RelationCard(children: Element) -> Element {
    rsx! {
        div { class: "od-relation-card", {children} }
    }
}

/// Single key/value line inside a [`RelationCard`] with an optional right-aligned link action.
#[component]
pub fn RelationLine(
    label: String,
    value: String,
    #[props(into, optional)] action_label: Option<String>,
    #[props(default)] on_action: Option<EventHandler<()>>,
    #[props(default)] wrap: bool,
) -> Element {
    rsx! {
        div { class: if wrap { "od-relation-line is-wrap" } else { "od-relation-line" },
            span { "{label}" }
            strong { title: "{value}", "{value}" }
            if let (Some(action_label), Some(on_action)) = (action_label, on_action) {
                button {
                    r#type: "button",
                    class: "od-footer-link",
                    onclick: move |_| on_action.call(()),
                    "{action_label}"
                }
            }
        }
    }
}

/// Native `<details>` disclosure card (`.od-disclosure`) for secondary or advanced controls.
#[component]
pub fn DisclosureCard(
    title: String,
    #[props(into, optional)] badge: Option<String>,
    #[props(default)] badge_tone: StatusBadgeTone,
    #[props(default)] default_open: bool,
    #[props(into, optional)] finding_key: Option<String>,
    children: Element,
) -> Element {
    let is_open = use_signal(|| default_open);
    #[cfg(target_arch = "wasm32")]
    let listener =
        use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None::<crate::DomEventListener>)));
    let on_mount = move |event: MountedEvent| {
        #[cfg(target_arch = "wasm32")]
        {
            use boardstudio_web_host::dom;
            let Some(details) = dom::mounted_element(&event) else {
                return;
            };
            let target = details.clone();
            let mut is_open = is_open;
            // Native summary activation and finding navigation both toggle the
            // same details element. Read its state when `toggle` fires (`open`
            // already starts synchronized with `is_open()` on mount).
            let mut sync_open = move || {
                let open = dom::has_attribute(&details, "open");
                if *is_open.peek() != open {
                    is_open.set(open);
                }
            };
            *listener.borrow_mut() = crate::DomEventListener::listen(
                target.as_web_sys().as_ref(),
                "toggle",
                false,
                move |_| sync_open(),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = event;
    };
    rsx! {
        details { class: "od-disclosure", open: is_open(), onmounted: on_mount,
            summary {
                crate::ui::icons::ChevronRight {}
                span { class: "min-w-0 flex-1 truncate", "{title}" }
                if let Some(badge) = badge {
                    StatusBadge { label: badge, tone: badge_tone }
                }
            }
            div {
                class: "od-disc-body",
                tabindex: finding_key.as_ref().map(|_| "-1"),
                "data-case-finding": finding_key,
                if is_open() { {children} }
            }
        }
    }
}

/// Sticky bottom action footer card (`.od-catalog-footer`) for catalog placement or jump links.
#[component]
pub fn StickyActionFooter(
    title: String,
    #[props(into, default = "Placement".to_owned())] aria_label: String,
    #[props(into, optional)] badge: Option<String>,
    #[props(default)] badge_tone: StatusBadgeTone,
    #[props(into, optional)] subtitle: Option<String>,
    #[props(default)] options: Option<Element>,
    children: Element,
) -> Element {
    rsx! {
        div { class: "od-catalog-footer", role: "region", aria_label: "{aria_label}",
            div { class: "od-footer-top",
                h3 { "{title}" }
                if let Some(badge) = badge {
                    StatusBadge { label: badge, tone: badge_tone }
                }
            }
            if let Some(subtitle) = subtitle {
                p { "{subtitle}" }
            }
            if let Some(options) = options {
                div { class: "od-catalog-footer-options", {options} }
            }
            div { class: "od-footer-actions", {children} }
        }
    }
}

/// Compact inline integer stepper (`-  value  +`) for matrix dimensions or counts.
#[component]
pub fn CompactStepper(
    label: String,
    value: u32,
    min: u32,
    max: u32,
    #[props(default)] disabled: bool,
    on_change: EventHandler<u32>,
) -> Element {
    let can_dec = !disabled && value > min;
    let can_inc = !disabled && value < max;
    rsx! {
        div { class: "od-count-control",
            span { "{label}" }
            div { class: "od-stepper",
                button {
                    r#type: "button",
                    aria_label: "Decrease {label}",
                    disabled: !can_dec,
                    onclick: move |_| {
                        if value > min {
                            on_change.call(value - 1);
                        }
                    },
                    "−"
                }
                b { aria_live: "polite", "{value}" }
                button {
                    r#type: "button",
                    aria_label: "Increase {label}",
                    disabled: !can_inc,
                    onclick: move |_| {
                        if value < max {
                            on_change.call(value + 1);
                        }
                    },
                    "+"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::core::{AttributeValue, Mutation};

    #[test]
    fn optional_choice_value_supports_disabled_options() {
        fn fixture() -> Element {
            rsx! {
                ChoiceRow::<Option<u32>> {
                    aria_label: "Profile".to_owned(),
                    value: None,
                    options: vec![(None, "Default".to_owned()), (Some(1), "Custom".to_owned())],
                    disabled: true,
                    disabled_reason: "Placement is busy",
                    on_select: |_| {},
                }
            }
        }

        let edits = VirtualDom::new(fixture).rebuild_to_vec().edits;
        let disabled_count = edits
            .iter()
            .filter(|edit| {
                matches!(
                    edit,
                    Mutation::SetAttribute {
                        name: "disabled",
                        value: AttributeValue::Bool(true),
                        ..
                    }
                )
            })
            .count();
        let titled_count = edits
            .iter()
            .filter(|edit| {
                matches!(edit,
                    Mutation::SetAttribute { name: "title", value: AttributeValue::Text(value), .. }
                        if value == "Placement is busy"
                )
            })
            .count();
        assert_eq!(disabled_count, 2);
        assert_eq!(titled_count, 2);
    }

    #[test]
    fn panel_accordion_renders_details_and_respects_lazy_mounting() {
        fn fixture() -> Element {
            let eager_marker = "eager";
            let lazy_marker = "lazy";
            rsx! {
                PanelAccordion {
                    title: "Openings & hardware".to_owned(),
                    badge: "2".to_owned(),
                    default_open: false,
                    SubSection {
                        title: "Battery".to_owned(),
                        finding_key: "battery".to_owned(),
                        span { "data-marker": "{eager_marker}", "Eager body" }
                    }
                }
                PanelAccordion {
                    title: "Manufacturing overrides".to_owned(),
                    default_open: false,
                    lazy: true,
                    span { "data-marker": "{lazy_marker}", "Lazy body" }
                }
            }
        }

        let edits = VirtualDom::new(fixture).rebuild_to_vec().edits;
        let has_attr = |attr_name: &str, expected: &str| {
            edits.iter().any(|edit| {
                matches!(
                    edit,
                    Mutation::SetAttribute {
                        name,
                        value: AttributeValue::Text(value),
                        ..
                    } if *name == attr_name && value == expected
                )
            })
        };
        assert!(has_attr("data-case-finding", "battery"));
        assert!(has_attr("data-marker", "eager"));
        assert!(!has_attr("data-marker", "lazy"));
    }
}
