//! Layout toolbar composition and the shared PCB inline controls.

use boardstudio_web_layout_core::layout_toolbar_logic::SNAP_STEPS;
pub use boardstudio_web_layout_core::layout_toolbar_logic::{
    GestureSnapInputs, LayoutCanvasGridStyle, LayoutSnapIntent, context_for_selection_kind,
    gesture_snap_inputs, layout_canvas_grid_style, snap_label,
};
pub use boardstudio_web_ui_model::state::{LayoutSnapSettings, TreeCellAnchor};
use dioxus::prelude::*;

use super::layout_align::LayoutAlignState;
use super::layout_rail_menu::LayoutTransformActions;
pub use super::workspace_state::LayoutCommandMenu;
pub(crate) use super::workspace_state::close_layout_command_menu;
pub use boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind;

/// Delete button state exposed directly in the Layout tool dock.
#[derive(Clone, PartialEq)]
pub struct LayoutToolbarDelete {
    pub label: &'static str,
    pub enabled: bool,
    pub on_delete: EventHandler<()>,
}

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
    pub delete: Option<LayoutToolbarDelete>,
    pub visible: bool,
}

/// Render Layout's unified floating edge-docked `ToolDock` (replacing both the
/// top stage toolbar and the inline canvas handle rail).
pub fn render_layout_tool_dock(cfg: LayoutToolbarConfig) -> Element {
    use boardstudio_web_ui_shared::tool_dock::{
        DockButton, DockDivider, DockIcon, DockMenu, DockMenuItem, ToolDock,
    };
    let LayoutToolbarConfig {
        selection_kind,
        snap_settings,
        transform,
        align,
        on_selection_kind,
        on_snap_intent,
        add_controls,
        view_controls,
        delete,
        ..
    } = cfg;
    let snap = snap_settings();
    let align_on = align.on_align;
    let align_enabled = align.enabled;
    let transform_on = transform.on_transform_tool;
    let active_tool = transform.active_tool;

    use super::layout_align::AlignCommand;
    use super::layout_rail::LayoutTransformTool as Tool;

    let inline_tools: &[(Tool, &'static str, DockIcon)] =
        if selection_kind == LayoutSelectionKind::Part {
            &[
                (Tool::Move, "Move", DockIcon::Offset),
                (Tool::Rotate, "Rotate", DockIcon::Origin),
                (Tool::Anchor, "Anchor", DockIcon::Anchor),
            ]
        } else {
            &[
                (Tool::Offset, "Offset", DockIcon::Offset),
                (Tool::Stagger, "Stagger", DockIcon::Stagger),
                (Tool::Shift, "Shift", DockIcon::Shift),
                (Tool::Bend, "Bend", DockIcon::Bend),
                (Tool::Splay, "Splay", DockIcon::Splay),
                (Tool::Anchor, "Anchor", DockIcon::Anchor),
            ]
        };

    let active = inline_tools
        .iter()
        .find(|(tool, _, _)| active_tool == Some(*tool));
    let ordered_tools = active
        .into_iter()
        .chain(inline_tools.iter().filter(|entry| Some(*entry) != active));

    rsx! {
        ToolDock { aria_label: "Layout tools", compact_labels: true,
            if let Some(add) = add_controls {
                DockMenu { id: "add", label: "Add".to_owned(), icon: DockIcon::Plus,
                    {add}
                }
            }
            DockMenu {
                id: "select",
                label: selection_kind.label().to_owned(),
                icon: selection_mode_icon(selection_kind),
                icon_only: true,
                aria_label: Some(format!("Selection mode: {}", selection_kind.label())),
                for kind in LayoutSelectionKind::ALL {
                    DockMenuItem {
                        key: "{kind.label()}",
                        label: kind.label().to_owned(),
                        icon: Some(selection_mode_icon(kind)),
                        checked: Some(selection_kind == kind),
                        onclick: move |_| on_selection_kind.call(kind),
                    }
                }
            }
            DockDivider {}
            if transform.pointer_tools_visible && transform.pointer_tools_available {
                for &(tool, label, icon) in ordered_tools {
                    DockButton {
                        key: "{label}",
                        label: label.to_owned(),
                        icon,
                        class: Some("dock-transform".to_owned()),
                        pressed: Some(active_tool == Some(tool)),
                        onclick: move |_| transform_on.call(tool),
                    }
                }
                DockDivider {}
            }
            if align_enabled {
                DockMenu { id: "align", label: "Align".to_owned(), icon: DockIcon::AlignLeft,
                    for (cmd, icon) in [
                        (AlignCommand::Left, DockIcon::AlignLeft),
                        (AlignCommand::CenterX, DockIcon::AlignCenter),
                        (AlignCommand::Right, DockIcon::AlignRight),
                        (AlignCommand::Top, DockIcon::AlignTop),
                        (AlignCommand::CenterY, DockIcon::AlignMiddle),
                        (AlignCommand::Bottom, DockIcon::AlignBottom),
                    ] {
                        DockMenuItem {
                            key: "{cmd.label()}",
                            label: cmd.label().to_owned(),
                            icon: Some(icon),
                            onclick: move |_| align_on.call(cmd),
                        }
                    }
                }
            }
            DockMenu { id: "snap", label: "Snap".to_owned(), icon: DockIcon::Crosshair,
                for (fraction, label, _) in SNAP_STEPS {
                    DockMenuItem {
                        key: "{label}",
                        label: (*label).to_owned(),
                        icon: Some(DockIcon::Crosshair),
                        checked: Some((snap.snap_fraction - fraction).abs() < 1e-6),
                        onclick: move |_| on_snap_intent.call(LayoutSnapIntent::Fraction(fraction)),
                    }
                }
                DockMenuItem {
                    label: "Geometry snap".to_owned(), icon: Some(DockIcon::Ruler),
                    checked: Some(snap.geometry_snap),
                    keep_open: true,
                    onclick: move |_| on_snap_intent.call(LayoutSnapIntent::GeometrySnap(!snap.geometry_snap)),
                }
                DockMenuItem {
                    label: "Envelope".to_owned(), icon: Some(DockIcon::Board),
                    checked: Some(snap.gap_snap),
                    keep_open: true,
                    onclick: move |_| on_snap_intent.call(LayoutSnapIntent::GapSnap(!snap.gap_snap)),
                }
            }
            if let Some(view) = view_controls {
                DockMenu { id: "view", label: "View".to_owned(), icon: DockIcon::Eye,
                    {view}
                }
            }
            if let Some(del) = delete {
                DockDivider {}
                DockButton {
                    label: "Delete".to_owned(),
                    title: Some(del.label.to_owned()),
                    icon: DockIcon::Trash,
                    destructive: true,
                    disabled: !del.enabled,
                    onclick: move |_| del.on_delete.call(()),
                }
            }
        }
    }
}

fn selection_mode_icon(
    kind: LayoutSelectionKind,
) -> boardstudio_web_ui_shared::tool_dock::DockIcon {
    use boardstudio_web_ui_shared::tool_dock::DockIcon;
    match kind {
        LayoutSelectionKind::Matrix => DockIcon::Grid,
        LayoutSelectionKind::Row => DockIcon::Row,
        LayoutSelectionKind::Column => DockIcon::Column,
        LayoutSelectionKind::Key => DockIcon::Key,
        LayoutSelectionKind::Part => DockIcon::Part,
    }
}
