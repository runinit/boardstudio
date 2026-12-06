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

impl StageToolbarGroup {
    #[must_use]
    pub const fn new(id: &'static str, trigger_id: &'static str, label: &'static str) -> Self {
        Self {
            id,
            trigger_id,
            label,
            description: None,
        }
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// The stage's trigger row, optional second-row shelf, and shelf open state.
pub type StageToolbarParts = (Element, Option<Element>, bool);

/// Reusable open-group state + toggle/close callbacks for any workspace stage toolbar.
#[derive(Clone, Copy)]
pub struct StageToolbarState {
    open_group: Signal<Option<&'static str>>,
    visible: bool,
    pub on_toggle: Callback<&'static str>,
    pub on_close: Callback<()>,
}

impl StageToolbarState {
    /// The open shelf group, or `None` while the toolbar is hidden.
    #[must_use]
    pub fn active(self) -> Option<&'static str> {
        if self.visible {
            (self.open_group)()
        } else {
            None
        }
    }
}

/// Allocate open-group state and toggle/close callbacks for a workspace's stage
/// toolbar. Hiding the toolbar closes its open group (in an effect, never during
/// render), so it reopens with its shelf collapsed.
pub fn use_stage_toolbar_state(visible: bool) -> StageToolbarState {
    let mut open_group = use_signal(|| None::<&'static str>);
    let on_toggle = use_callback(move |group: &'static str| {
        let next = toggle_stage_group(*open_group.peek(), group);
        open_group.set(next);
    });
    let on_close = use_callback(move |()| open_group.set(None));
    use_effect(use_reactive((&visible,), move |(visible,)| {
        if !visible && open_group.peek().is_some() {
            open_group.set(None);
        }
    }));
    StageToolbarState {
        open_group,
        visible,
        on_toggle,
        on_close,
    }
}

/// Vertical `1px × 18px` separator between shelf groups or triggers.
pub fn stage_separator() -> Element {
    rsx! { span { class: "layout-toolbar-sep", "aria-hidden": "true" } }
}

/// Exclusive option group rendered inside a stage toolbar's second-row shelf.
pub fn stage_choice_shelf<T: Copy + PartialEq + 'static>(
    aria_label: &'static str,
    current: Option<T>,
    options: &[(&'static str, T)],
    on_select: EventHandler<T>,
) -> Element {
    rsx! {
        div { class: "layout-toolbar-controls", role: "group", aria_label: aria_label,
            for &(label, value) in options {
                button {
                    key: "{label}",
                    r#type: "button",
                    class: "layout-toolbar-control",
                    aria_label: label,
                    aria_pressed: current == Some(value),
                    onclick: move |_| on_select.call(value),
                    "{label}"
                }
            }
        }
    }
}

/// Standard `2D | 3D` (+ optional `Footprints` toggle in 2D) shelf shared by
/// PCB, Keymap, Keycaps, and Parts.
pub fn stage_view_shelf(
    aria_label: &'static str,
    is_3d: bool,
    on_view_mode: EventHandler<bool>,
    footprints: Option<(bool, EventHandler<()>)>,
) -> Element {
    rsx! {
        div { class: "layout-toolbar-controls", role: "group", aria_label: aria_label,
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                aria_label: "2D",
                aria_pressed: !is_3d,
                onclick: move |_| on_view_mode.call(false),
                "2D"
            }
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                aria_label: "3D",
                aria_pressed: is_3d,
                onclick: move |_| on_view_mode.call(true),
                "3D"
            }
            if !is_3d && let Some((footprints_visible, on_toggle_footprints)) = footprints {
                {stage_separator()}
                button {
                    r#type: "button",
                    class: "layout-toolbar-control",
                    aria_label: "Footprints",
                    aria_pressed: footprints_visible,
                    onclick: move |_| on_toggle_footprints.call(()),
                    "Footprints"
                }
            }
        }
    }
}

/// What activated a control, for Spatial motion: pointer activations animate,
/// keyboard (and synthesized) activations apply immediately.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivationSource {
    Pointer,
    #[default]
    Keyboard,
}

impl ActivationSource {
    /// Classify a click by its real `MouseEvent.detail` (`0` for keyboard or
    /// programmatic clicks, and always natively).
    #[must_use]
    pub fn of_click(event: &MouseEvent) -> Self {
        if dom::mouse_click_from_pointer(event) {
            Self::Pointer
        } else {
            Self::Keyboard
        }
    }

    /// `data-activation` attribute value.
    #[must_use]
    pub const fn attr_value(self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Keyboard => "keyboard",
        }
    }
}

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
                        dom::raw_stop_propagation_event(&event);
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
                                    // Stamp the activation source on the trigger before the
                                    // toggle re-renders, so CSS can run the Spatial handoff
                                    // for pointer clicks and stay immediate for keyboard.
                                    onclick: move |event: MouseEvent| {
                                        if let Some(trigger) = dom::get_element_by_id(trigger_id) {
                                            dom::set_attribute(
                                                &trigger,
                                                "data-activation",
                                                ActivationSource::of_click(&event).attr_value(),
                                            );
                                        }
                                        on_toggle.call(id);
                                    },
                                    span { "{label}" }
                                    crate::ui::icons::ChevronRight { class: "layout-toolbar-chevron" }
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
                        dom::raw_stop_propagation_event(&event);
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

    #[test]
    fn activation_source_attr_values() {
        assert_eq!(ActivationSource::default(), ActivationSource::Keyboard);
        assert_eq!(ActivationSource::Pointer.attr_value(), "pointer");
        assert_eq!(ActivationSource::Keyboard.attr_value(), "keyboard");
    }
}
