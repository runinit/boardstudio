//! Contextual transform controls for the Layout shelf and the PCB inline lane.
use super::layout_rail::LayoutTransformTool;
use super::layout_toolbar::{LayoutCommandMenu, close_layout_command_menu};
use boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind;
use dioxus::prelude::*;

/// Workspace authority for Inspector access and canvas-tool activation.
#[derive(Clone, PartialEq)]
pub struct LayoutTransformActions {
    pub properties_available: bool,
    pub column_available: bool,
    pub row_available: bool,
    pub pointer_tools_visible: bool,
    pub pointer_tools_available: bool,
    pub active_tool: Option<LayoutTransformTool>,
    /// `None` when the selection is not a Matrix; otherwise whether the matrix follows rotation,
    /// which decides whether Rotate is offered enabled or disabled with an explanation.
    pub matrix_rotate_followed: Option<bool>,
    pub on_selection_kind: EventHandler<LayoutSelectionKind>,
    pub on_show_properties: EventHandler<()>,
    pub on_transform_tool: EventHandler<LayoutTransformTool>,
}

fn context_tools(
    kind: LayoutSelectionKind,
    actions: &LayoutTransformActions,
) -> Vec<(LayoutTransformTool, &'static str, bool)> {
    use LayoutSelectionKind as Kind;
    use LayoutTransformTool as Tool;
    if !(actions.pointer_tools_visible && actions.pointer_tools_available) {
        return Vec::new();
    }
    let mut tools = Vec::new();
    if kind == Kind::Matrix {
        tools.push((Tool::Move, "Activate Move for the selected matrix", true));
        let rotate = actions.matrix_rotate_followed.unwrap_or(true);
        let label = if rotate {
            "Activate Rotate for the selected matrix"
        } else {
            "Rotate matrix (unavailable: Follow rotation is off)"
        };
        tools.push((Tool::Rotate, label, rotate));
    }
    if kind == Kind::Row && actions.row_available {
        tools.push((Tool::Offset, "Activate Offset for the selected row", true));
    }
    if matches!(kind, Kind::Row | Kind::Key) {
        tools.push((Tool::Shift, "Activate Shift for the selection", true));
        tools.push((Tool::Bend, "Activate Bend for the selection", true));
    }
    if actions.column_available {
        let column = kind == Kind::Column;
        let label = |direct, retarget| if column { direct } else { retarget };
        tools.push((
            Tool::Stagger,
            label(
                "Activate Stagger for the selected column",
                "Activate Stagger column; selection changes to Column",
            ),
            true,
        ));
        if kind != Kind::Row {
            tools.push((
                Tool::Offset,
                label(
                    "Activate Offset for the selected column",
                    "Activate Offset column; selection changes to Column",
                ),
                true,
            ));
        }
        tools.push((
            Tool::Spread,
            label(
                "Activate Spread for the selected column",
                "Activate Spread column; selection changes to Column",
            ),
            true,
        ));
        if matches!(kind, Kind::Column | Kind::Matrix) {
            tools.push((Tool::Splay, "Activate Splay for the selected column", true));
        }
        tools.push((Tool::Origin, "Activate Origin for the column", true));
    }
    tools
}

pub use LayoutTransformToolbar as LayoutContextActionToolbar;

#[component]
pub fn LayoutTransformToolbar(
    actions: LayoutTransformActions,
    open_menu: Signal<Option<LayoutCommandMenu>>,
    selection_kind: LayoutSelectionKind,
) -> Element {
    let tools = context_tools(selection_kind, &actions);
    let position_available = actions.properties_available
        && (selection_kind != LayoutSelectionKind::Row || actions.row_available);
    let position_label = if selection_kind == LayoutSelectionKind::Row {
        "Row offsets"
    } else {
        "Position & rotation"
    };

    rsx! {
        div { class: "layout-toolbar-controls", role: "group", aria_label: "Actions for {selection_kind.label()}",
            button {
                r#type: "button", class: "layout-toolbar-control",
                aria_label: "Open {position_label} properties for {selection_kind.label()}",
                disabled: !position_available,
                onclick: move |_| {
                    close_layout_command_menu(open_menu);
                    actions.on_show_properties.call(());
                    if selection_kind == LayoutSelectionKind::Row {
                        actions.on_selection_kind.call(LayoutSelectionKind::Row);
                    }
                },
                "{position_label}"
            }
            for (tool, label, enabled) in tools {
                button {
                    key: "{tool.label()}",
                    r#type: "button", class: "layout-toolbar-control",
                    aria_label: label, aria_pressed: actions.active_tool == Some(tool),
                    disabled: !enabled,
                    title: if tool == LayoutTransformTool::Stagger {
                        "Alt bypasses snapping · Shift uses coarser steps · Ctrl offsets"
                    } else if enabled {
                        "Alt bypasses snapping · Shift uses coarser steps"
                    } else {
                        label
                    },
                    onclick: move |_| {
                        close_layout_command_menu(open_menu);
                        actions.on_transform_tool.call(tool);
                    },
                    "{tool.label()}"
                }
            }
        }
        if !position_available && actions.pointer_tools_visible {
            span { class: "layout-toolbar-note", "Select a matrix, row, column, key or part to edit its transform." }
        }
    }
}
