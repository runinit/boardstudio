//! Layout toolbar composition and the shared PCB inline controls.

use boardstudio_web_layout_core::layout_toolbar_logic::SNAP_STEPS;
pub use boardstudio_web_layout_core::layout_toolbar_logic::{
    GestureSnapInputs, LayoutCanvasGridStyle, LayoutSnapIntent, context_for_selection_kind,
    gesture_snap_inputs, layout_canvas_grid_style, snap_label,
};
pub use boardstudio_web_ui_model::state::{LayoutSnapSettings, TreeCellAnchor};
use boardstudio_web_ui_shared::{
    dom,
    stage_toolbar::{StageToolbarConfig, StageToolbarGroup, render_stage_toolbar},
    ui::toggle_group::{ToggleGroup, ToggleItem},
};
use dioxus::prelude::*;
use std::collections::HashSet;

use super::layout_align::{LayoutAlignState, LayoutAlignToolbar};
use super::layout_rail_menu::{LayoutTransformActions, LayoutTransformToolbar};
pub use super::workspace_state::LayoutCommandMenu;
pub use boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind;

const SHELF_ID: &str = "m1-layout-toolbar-shelf";

impl LayoutCommandMenu {
    const fn trigger_meta(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Add => ("add", "Add", "m1-layout-add-trigger"),
            Self::Select => ("select", "Select", "m1-layout-select-trigger"),
            Self::Align => ("align", "Align", "m1-layout-align-trigger"),
            Self::Transform => ("transform", "Transform", "m1-layout-transform-trigger"),
            Self::Snap => ("snap", "Snap", "m1-layout-snap-trigger"),
            Self::View => ("view", "View", "m1-layout-view-trigger"),
        }
    }

    fn from_group_id(id: &str) -> Option<Self> {
        match id {
            "add" => Some(Self::Add),
            "select" => Some(Self::Select),
            "align" => Some(Self::Align),
            "transform" => Some(Self::Transform),
            "snap" => Some(Self::Snap),
            "view" => Some(Self::View),
            _ => None,
        }
    }
}

pub(crate) fn close_layout_command_menu(mut open_menu: Signal<Option<LayoutCommandMenu>>) {
    if let Some(menu) = *open_menu.peek()
        && let Some(trigger) = dom::get_element_by_id(menu.trigger_meta().2)
    {
        dom::focus(&trigger);
    }
    open_menu.set(None);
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
pub use boardstudio_web_ui_shared::stage_toolbar::StageToolbarParts as LayoutToolbarParts;

/// Inputs for building Layout's 42px trigger row and scrollable second shelf.
pub struct LayoutToolbarConfig {
    pub command_label: String,
    pub menu_owner_key: String,
    pub open_menu: Signal<Option<LayoutCommandMenu>>,
    pub selection_kind: LayoutSelectionKind,
    pub snap_settings: ReadSignal<LayoutSnapSettings>,
    pub transform: LayoutTransformActions,
    pub align: LayoutAlignState,
    pub show_relationships: bool,
    pub on_selection_kind: EventHandler<LayoutSelectionKind>,
    pub on_snap_intent: EventHandler<LayoutSnapIntent>,
    pub has_selection_context: bool,
    pub on_show_relationships: EventHandler<()>,
    pub add_controls: Option<Element>,
    pub view_controls: Option<Element>,
    pub visible: bool,
}

/// Build Layout's trigger row and optional shelf directly in a caller component
/// without allocating a render-prop `Callback` per render.
pub fn use_layout_toolbar_parts(cfg: LayoutToolbarConfig) -> LayoutToolbarParts {
    let LayoutToolbarConfig {
        command_label,
        menu_owner_key,
        mut open_menu,
        selection_kind,
        snap_settings,
        transform,
        align,
        show_relationships,
        on_selection_kind,
        on_snap_intent,
        has_selection_context,
        on_show_relationships,
        add_controls,
        view_controls,
        visible,
    } = cfg;
    use_effect(use_reactive((&menu_owner_key, &visible), move |_| {
        if open_menu.peek().is_some() {
            open_menu.set(None);
        }
    }));

    use LayoutCommandMenu as Menu;
    let active = if visible { open_menu() } else { None };
    let settings = snap_settings();
    let include_add = add_controls.is_some();
    let include_view = view_controls.is_some();
    let contents = match active {
        Some(Menu::Add) => add_controls.unwrap_or_else(|| rsx! {}),
        Some(Menu::Select) => scope_choices(selection_kind, on_selection_kind),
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
    let mut groups: Vec<Menu> = Vec::with_capacity(6);
    if include_add {
        groups.push(Menu::Add);
    }
    groups.extend([Menu::Select, Menu::Align, Menu::Transform, Menu::Snap]);
    if include_view {
        groups.push(Menu::View);
    }
    let toolbar_groups = groups
        .iter()
        .map(|&group| {
            let (id, label, trigger_id) = group.trigger_meta();
            let description = match group {
                Menu::Select => Some(selection_kind.label().to_owned()),
                Menu::Snap => Some(snap_label(settings.snap_fraction).to_owned()),
                _ => None,
            };
            StageToolbarGroup {
                id,
                trigger_id,
                label,
                description,
            }
        })
        .collect();
    let on_toggle = use_callback(move |group_id: &'static str| {
        if let Some(group) = Menu::from_group_id(group_id) {
            let next = Menu::toggle(*open_menu.peek(), group);
            open_menu.set(next);
        }
    });
    let on_close = use_callback(move |()| {
        open_menu.set(None);
    });
    render_stage_toolbar(StageToolbarConfig {
        group_id: Some("m1-layout-command-pill"),
        shelf_id: SHELF_ID,
        aria_label: command_label,
        groups: toolbar_groups,
        active_group: active.map(|group| group.trigger_meta().0),
        on_toggle,
        on_close,
        leading: None,
        trailing: None,
        shelf_content: contents,
        visible,
    })
}

/// Component wrapper for standalone toolbar examples.
#[component]
pub fn LayoutCommandPill(
    command_label: String,
    menu_owner_key: String,
    open_menu: Signal<Option<LayoutCommandMenu>>,
    selection_kind: LayoutSelectionKind,
    snap_settings: ReadSignal<LayoutSnapSettings>,
    transform: LayoutTransformActions,
    align: LayoutAlignState,
    show_relationships: bool,
    on_selection_kind: EventHandler<LayoutSelectionKind>,
    on_snap_intent: EventHandler<LayoutSnapIntent>,
    has_selection_context: bool,
    on_show_relationships: EventHandler<()>,
    #[props(default)] add_controls: Option<Element>,
    #[props(default)] view_controls: Option<Element>,
    #[props(default = true)] visible: bool,
) -> Element {
    let (triggers, shelf, shelf_open) = use_layout_toolbar_parts(LayoutToolbarConfig {
        command_label,
        menu_owner_key,
        open_menu,
        selection_kind,
        snap_settings,
        transform,
        align,
        show_relationships,
        on_selection_kind,
        on_snap_intent,
        has_selection_context,
        on_show_relationships,
        add_controls,
        view_controls,
        visible,
    });
    in_flow_toolbar(triggers, shelf, shelf_open)
}

pub(crate) fn scope_choices(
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
    rsx! {
        svg {
            class: "block size-[18px]! shrink-0 fill-none stroke-current stroke-[1.7] [stroke-linecap:round] [stroke-linejoin:round]",
            view_box: "0 0 24 24",
            "aria-hidden": "true",
            match kind {
                K::Matrix => rsx! {
                    rect { x: "3", y: "3", width: "7", height: "7", rx: "1" }
                    rect { x: "14", y: "3", width: "7", height: "7", rx: "1" }
                    rect { x: "3", y: "14", width: "7", height: "7", rx: "1" }
                    rect { x: "14", y: "14", width: "7", height: "7", rx: "1" }
                },
                K::Row => rsx! {
                    path { d: "M4 6h16M4 12h16M4 18h16" }
                },
                K::Column => rsx! {
                    path { d: "M6 4v16M12 4v16M18 4v16" }
                },
                K::Key => rsx! {
                    rect { x: "3", y: "5", width: "18", height: "14", rx: "2.5" }
                    path { d: "M7 10h2M11 10h2M15 10h2M8 14h8" }
                },
                K::Part => rsx! {
                    rect { x: "4", y: "4", width: "16", height: "16", rx: "2" }
                    circle { cx: "9", cy: "10", r: "1.5" }
                    path { d: "M12 15h4M8 15h1" }
                },
            }
        }
    }
}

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
    }
}
