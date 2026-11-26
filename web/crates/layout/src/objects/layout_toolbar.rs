//! Layout toolbar composition and the shared PCB inline controls.

use boardstudio_web_layout_core::layout_toolbar_logic::SNAP_STEPS;
pub use boardstudio_web_layout_core::layout_toolbar_logic::{
    GestureSnapInputs, LayoutCanvasGridStyle, LayoutSnapIntent, context_for_selection_kind,
    gesture_snap_inputs, layout_canvas_grid_style, snap_label,
};
pub use boardstudio_web_ui_model::state::{LayoutSnapSettings, TreeCellAnchor};
use boardstudio_web_ui_shared::{
    dom,
    keyboard::stop_space_pan,
    ui::{
        icons::ChevronDown,
        toggle_group::{ToggleGroup, ToggleItem},
    },
};
use dioxus::prelude::*;
use std::collections::HashSet;

use super::layout_align::{LayoutAlignState, LayoutAlignToolbar};
use super::layout_rail_menu::{LayoutTransformActions, LayoutTransformToolbar};
pub use super::workspace_state::LayoutCommandMenu;
pub use boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind;

const SHELF_ID: &str = "m1-layout-toolbar-shelf";

impl LayoutCommandMenu {
    const fn trigger_meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Select => ("Select", "m1-layout-select-trigger"),
            Self::Align => ("Align", "m1-layout-align-trigger"),
            Self::Transform => ("Transform", "m1-layout-transform-trigger"),
            Self::Snap => ("Snap", "m1-layout-snap-trigger"),
            Self::View => ("View", "m1-layout-view-trigger"),
        }
    }
}

pub(super) fn close_layout_command_menu(mut open_menu: Signal<Option<LayoutCommandMenu>>) {
    if let Some(menu) = *open_menu.peek()
        && let Some(trigger) = dom::get_element_by_id(menu.trigger_meta().1)
    {
        dom::focus(&trigger);
    }
    open_menu.set(None);
}

fn toolbar_keydown(open_menu: Signal<Option<LayoutCommandMenu>>, event: KeyboardEvent) {
    if event.key() == Key::Escape && open_menu.peek().is_some() {
        event.prevent_default();
        event.stop_propagation();
        dom::raw_stop_propagation(&event);
        close_layout_command_menu(open_menu);
    } else {
        stop_space_pan(event);
    }
}

fn in_flow_toolbar(triggers: Element, shelf: Option<Element>, shelf_open: bool) -> Element {
    rsx! {
        div { class: "layout-toolbar", "data-workspace-toolbar": "layout",
            {triggers}
            if let Some(shelf) = shelf {
                div {
                    class: "layout-toolbar-shelf",
                    "data-open": shelf_open,
                    hidden: !shelf_open,
                    inert: (!shelf_open).then_some(""),
                    {shelf}
                }
            }
        }
    }
}

/// The stage's trigger row, optional shelf content, and open state, in that order.
pub type LayoutToolbarParts = (Element, Option<Element>, bool);

/// Layout's trigger row and shelf, or the same groups expanded inline for PCB.
///
/// The optional `render` callback receives `(triggers, shelf, shelf_open)`. The
/// shelf contains the scroll region, ready for WorkspaceChrome's grid row.
#[component]
pub fn LayoutCommandPill(
    command_label: String,
    menu_owner_key: String,
    mut open_menu: Signal<Option<LayoutCommandMenu>>,
    selection_kind: LayoutSelectionKind,
    snap_settings: ReadSignal<LayoutSnapSettings>,
    transform: LayoutTransformActions,
    align: LayoutAlignState,
    show_relationships: bool,
    on_selection_kind: EventHandler<LayoutSelectionKind>,
    on_snap_intent: EventHandler<LayoutSnapIntent>,
    has_selection_context: bool,
    on_show_relationships: EventHandler<()>,
    #[props(default)] on_open_inspector: Option<EventHandler<()>>,
    #[props(default)] selection_summary: Option<String>,
    #[props(default)] view_controls: Option<Element>,
    #[props(default)] inline: bool,
    #[props(default = true)] visible: bool,
    #[props(default)] render: Option<Callback<LayoutToolbarParts, Element>>,
) -> Element {
    use_effect(use_reactive((&menu_owner_key, &visible), move |_| {
        if open_menu.peek().is_some() {
            open_menu.set(None);
        }
    }));

    use LayoutCommandMenu as Menu;
    let active = if visible { open_menu() } else { None };
    let shelf_open = LayoutCommandMenu::shelf_open(active);
    let settings = snap_settings();
    let include_view = view_controls.is_some();
    let contents = match active {
        Some(Menu::Select) => {
            let summary = selection_summary.as_deref().unwrap_or("No selection");
            rsx! {
                {scope_choices(selection_kind, on_selection_kind)}
                button {
                    r#type: "button", class: "layout-toolbar-control",
                    disabled: on_open_inspector.is_none() && !transform.properties_available,
                    onclick: move |_| {
                        close_layout_command_menu(open_menu);
                        on_open_inspector.unwrap_or(transform.on_show_properties).call(());
                    },
                    "Open Inspector"
                }
                span { class: "layout-toolbar-note", "{summary}" }
            }
        }
        Some(Menu::Align) => rsx! {
            LayoutAlignToolbar { align, open_menu, show_relationships, has_selection_context, on_show_relationships }
        },
        Some(Menu::Transform) => rsx! {
            LayoutTransformToolbar { actions: transform, open_menu, selection_kind }
        },
        Some(Menu::Snap) => rsx! {
            LayoutSnapControls { settings: settings.clone(), on_snap_intent }
        },
        Some(Menu::View) => view_controls.unwrap_or_else(|| rsx! {}),
        None => rsx! {},
    };
    let triggers = if visible {
        rsx! {
            div {
                // The workbench's outside-pointer handler uses this id.
                id: "m1-layout-command-pill", class: "layout-toolbar-triggers",
                role: "group", aria_label: command_label,
                onkeydown: move |event| toolbar_keydown(open_menu, event),
                for group in [Menu::Select, Menu::Align, Menu::Transform, Menu::Snap, Menu::View] {
                    if group != Menu::View || include_view {
                        {
                            let (label, id) = group.trigger_meta();
                            let expanded = active == Some(group);
                            let summary = match group {
                                Menu::Select => Some(selection_kind.label()),
                                Menu::Snap => Some(snap_label(settings.snap_fraction)),
                                _ => None,
                            };
                            rsx! {
                                button {
                                    key: "{id}",
                                    id, r#type: "button", class: "layout-toolbar-trigger layout-toolbar-control",
                                    aria_label: label,
                                    "aria-description": summary,
                                    aria_expanded: expanded,
                                    aria_controls: (!inline || expanded).then_some(SHELF_ID),
                                    onclick: move |_| {
                                        let next = Menu::toggle(*open_menu.peek(), group);
                                        open_menu.set(next);
                                    },
                                    span { "{label}" }
                                    if let Some(value) = summary {
                                        small { class: "layout-toolbar-summary", "{value}" }
                                    }
                                    ChevronDown { class: "layout-toolbar-chevron" }
                                }
                                if inline && expanded {
                                    div { id: SHELF_ID, class: "pcb-toolbar-lane", role: "group", aria_labelledby: id, {contents.clone()} }
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        rsx! {}
    };
    let shelf = (visible && !inline).then(|| {
        rsx! {
            div {
                id: SHELF_ID,
                class: "toolbar-shelf-scroll",
                role: "group",
                aria_labelledby: active.map(|group| group.trigger_meta().1),
                onkeydown: move |event| toolbar_keydown(open_menu, event),
                // The shelf may be a sibling of the trigger row in WorkspaceChrome.
                onpointerdown: move |event: PointerEvent| event.stop_propagation(),
                div { class: "toolbar-shelf-items", {contents} }
            }
        }
    });
    match render {
        Some(render) => render.call((triggers, shelf, shelf_open)),
        None if inline => triggers,
        None => in_flow_toolbar(triggers, shelf, shelf_open),
    }
}

fn scope_choices(
    selected: LayoutSelectionKind,
    on_selection_kind: EventHandler<LayoutSelectionKind>,
) -> Element {
    let selected_index = LayoutSelectionKind::ALL
        .iter()
        .position(|kind| *kind == selected)
        .unwrap_or_default();
    rsx! {
        ToggleGroup {
            class: "layout-toolbar-controls", aria_label: "Selection scope", horizontal: true,
            pressed: Some(HashSet::from([selected_index])),
            on_pressed_change: move |pressed: HashSet<usize>| {
                if let Some(kind) = pressed.iter().find_map(|index| LayoutSelectionKind::ALL.get(*index)) {
                    on_selection_kind.call(*kind);
                }
            },
            for (index, kind) in LayoutSelectionKind::ALL.into_iter().enumerate() {
                ToggleItem {
                    index,
                    id: format!("m1-layout-scope-{}", kind.label()),
                    class: "layout-toolbar-control layout-scope-trigger",
                    aria_label: format!("Select {}", kind.label()),
                    {selection_icon(kind)}
                    "{kind.label()}"
                }
            }
        }
    }
}

fn selection_icon(kind: LayoutSelectionKind) -> Element {
    use LayoutSelectionKind as K;
    let p_path = "M7 2v4M13 2v4M7 14v4M13 14v4M2 7h4M2 13h4M14 7h4M14 13h4";
    let (x, y, w, h, rx, d) = match kind {
        K::Matrix => ("3", "3", "14", "14", "1", "M3 8h14M3 12h14M8 3v14M12 3v14"),
        K::Row => ("2", "7", "16", "6", "1", "M7 7v6M13 7v6"),
        K::Column => ("7", "2", "6", "16", "1", "M7 7h6M7 13h6"),
        K::Key => ("3", "3", "14", "14", "3", "M6 13h8"),
        K::Part => ("6", "6", "8", "8", "1", p_path),
    };
    rsx! {
        svg { class: "block size-[22px]! shrink-0 fill-none stroke-current stroke-[1.5] [stroke-linecap:round] [stroke-linejoin:round]", view_box: "0 0 20 20", "aria-hidden": "true",
            rect { x, y, width: w, height: h, rx } path { d }
        }
    }
}

// The objects module still exports this name until the toolbar lanes merge.
pub use LayoutSnapControls as LayoutSnapDock;

#[component]
pub fn LayoutSnapControls(
    settings: LayoutSnapSettings,
    on_snap_intent: EventHandler<LayoutSnapIntent>,
) -> Element {
    let gap = settings.gap_override.trim();
    let invalid_gap = !gap.is_empty()
        && !gap
            .parse::<f64>()
            .is_ok_and(|value| value.is_finite() && value >= 0.0);
    rsx! {
        div { class: "layout-toolbar-controls", role: "group", aria_label: "Snap increment",
            for (fraction, key, label) in SNAP_STEPS {
                button {
                    key: "{key}",
                    r#type: "button", class: "layout-toolbar-control",
                    aria_pressed: settings.snap_fraction == fraction,
                    onclick: move |_| on_snap_intent.call(LayoutSnapIntent::Fraction(fraction)),
                    "{label}"
                }
            }
        }
        div { class: "lane-custom",
            label {
                input {
                    r#type: "checkbox", checked: settings.geometry_snap,
                    onchange: move |event: FormEvent| on_snap_intent.call(LayoutSnapIntent::GeometrySnap(event.checked())),
                }
                "Geometry snap"
            }
            label { title: (!settings.geometry_snap).then_some("Enable geometry snap first"),
                input {
                    r#type: "checkbox", checked: settings.gap_snap, disabled: !settings.geometry_snap,
                    onchange: move |event: FormEvent| on_snap_intent.call(LayoutSnapIntent::GapSnap(event.checked())),
                }
                "Envelope gap"
            }
            label { r#for: "layout-snap-gap", "Gap (mm)" }
            input {
                id: "layout-snap-gap", r#type: "number", min: "0", step: "any",
                aria_label: "Snap gap", aria_invalid: invalid_gap,
                value: settings.gap_override,
                title: "Use a non-negative gap in mm. Leave blank for the selected matrix's gap.",
                oninput: move |event: FormEvent| on_snap_intent.call(LayoutSnapIntent::GapOverride(event.value())),
            }
        }
        span { class: "layout-toolbar-note", "Hold Alt to bypass snapping." }
    }
}
