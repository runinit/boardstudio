//! Unified top stage toolbar trigger row and animated second-row shelf shared
//! by every editing workspace (Layout, PCB, Keymap, Keycaps, Case, Parts).
use crate::{dom, keyboard::stop_space_pan};
use dioxus::prelude::*;

/// One trigger group in the stationary 42px stage toolbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageToolbarGroup {
    pub id: &'static str,
    pub trigger_id: &'static str,
    pub label: &'static str,
    pub description: Option<String>,
}

/// The stage's trigger row, optional second-row shelf, and shelf open state.
pub type StageToolbarParts = (Element, Option<Element>, bool);

/// Toggle one toolbar group: clicking an open group closes it; clicking another
/// switches directly to the new group.
#[must_use]
pub fn toggle_stage_group(
    current: Option<&'static str>,
    clicked: &'static str,
) -> Option<&'static str> {
    if current == Some(clicked) {
        None
    } else {
        Some(clicked)
    }
}

/// Return keyboard focus to a toolbar trigger button by DOM id.
pub fn focus_stage_trigger(trigger_id: &str) {
    if let Some(trigger) = dom::get_element_by_id(trigger_id) {
        dom::focus(&trigger);
    }
}

/// Inputs for building a workspace's unified trigger row and second-row shelf.
pub struct StageToolbarConfig {
    pub group_id: Option<&'static str>,
    pub shelf_id: &'static str,
    pub aria_label: String,
    pub groups: Vec<StageToolbarGroup>,
    pub active_group: Option<&'static str>,
    pub on_toggle: EventHandler<&'static str>,
    pub on_close: EventHandler<()>,
    pub leading: Option<Element>,
    pub trailing: Option<Element>,
    pub shelf_content: Element,
    pub visible: bool,
}

/// Render the unified trigger row (`Label > | Label > ...`) and matching
/// scrollable second-row shelf (`toolbar-shelf-scroll` > `toolbar-shelf-items`).
pub fn render_stage_toolbar(cfg: StageToolbarConfig) -> StageToolbarParts {
    let StageToolbarConfig {
        group_id,
        shelf_id,
        aria_label,
        groups,
        active_group,
        on_toggle,
        on_close,
        leading,
        trailing,
        shelf_content,
        visible,
    } = cfg;
    let active_meta = active_group
        .and_then(|id| groups.iter().find(|group| group.id == id))
        .cloned();
    let shelf_open = visible && active_meta.is_some();
    let active_trigger_id = active_meta.as_ref().map(|group| group.trigger_id);
    let keydown_close_trigger = active_trigger_id;
    let shelf_close_trigger = active_trigger_id;
    let has_leading = leading.is_some();

    let triggers = if visible {
        rsx! {
            div {
                id: group_id,
                class: "layout-toolbar-triggers",
                role: "group",
                aria_label: aria_label,
                onkeydown: move |event: KeyboardEvent| {
                    if event.key() == Key::Escape && keydown_close_trigger.is_some() {
                        event.prevent_default();
                        event.stop_propagation();
                        dom::raw_stop_propagation(&event);
                        if let Some(trigger_id) = keydown_close_trigger {
                            focus_stage_trigger(trigger_id);
                        }
                        on_close.call(());
                    } else {
                        stop_space_pan(event);
                    }
                },
                if let Some(leading) = leading {
                    {leading}
                }
                for (index, group) in groups.iter().enumerate() {
                    {
                        let id = group.id;
                        let trigger_id = group.trigger_id;
                        let label = group.label;
                        let description = group.description.clone();
                        let expanded = active_group == Some(id);
                        rsx! {
                            Fragment { key: "{trigger_id}",
                                if index > 0 || has_leading {
                                    span { class: "layout-toolbar-sep", "aria-hidden": "true" }
                                }
                                button {
                                    id: trigger_id,
                                    r#type: "button",
                                    class: "layout-toolbar-trigger layout-toolbar-control",
                                    aria_label: label,
                                    "aria-description": description,
                                    aria_expanded: expanded,
                                    aria_controls: shelf_id,
                                    onclick: move |_| on_toggle.call(id),
                                    span { "{label}" }
                                    svg {
                                        class: "layout-toolbar-chevron",
                                        "aria-hidden": "true",
                                        view_box: "0 0 24 24",
                                        fill: "none",
                                        stroke: "currentColor",
                                        stroke_width: "1.7",
                                        stroke_linecap: "round",
                                        stroke_linejoin: "round",
                                        path { d: "m9 18 6-6-6-6" }
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(trailing) = trailing {
                    {trailing}
                }
            }
        }
    } else {
        rsx! {}
    };

    let shelf = visible.then(|| {
        rsx! {
            div {
                id: shelf_id,
                class: "toolbar-shelf-scroll",
                role: "group",
                aria_labelledby: active_trigger_id,
                onkeydown: move |event: KeyboardEvent| {
                    if event.key() == Key::Escape && shelf_close_trigger.is_some() {
                        event.prevent_default();
                        event.stop_propagation();
                        dom::raw_stop_propagation(&event);
                        if let Some(trigger_id) = shelf_close_trigger {
                            focus_stage_trigger(trigger_id);
                        }
                        on_close.call(());
                    } else {
                        stop_space_pan(event);
                    }
                },
                // The shelf is a sibling of the trigger row in WorkspaceChrome.
                onpointerdown: move |event: PointerEvent| event.stop_propagation(),
                div { class: "toolbar-shelf-items", {shelf_content} }
            }
        }
    });

    (triggers, shelf, shelf_open)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_stage_group_switches_and_closes() {
        assert_eq!(toggle_stage_group(None, "display"), Some("display"));
        assert_eq!(
            toggle_stage_group(Some("display"), "camera"),
            Some("camera")
        );
        assert_eq!(toggle_stage_group(Some("camera"), "camera"), None);
    }
}
