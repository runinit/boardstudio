//! Cross-workspace components exported by Layout for PCB, Export, and Setup Guide.

use crate::objects::{
    self, LayoutToolbarParts, LayoutWorkspaceState, Objects, TreeContext, TreeSelectRequest,
    layout_scope_choices,
};
use crate::workspace::runtime_providers::LayoutRuntimeHandle;
use crate::workspace::selection_handlers::tree_select_to_ui;
use boardstudio_application::{Durability, EditResolver, Lifecycle, Resolution};
use boardstudio_core_mechanical::electrical::ElectricalMode;
use boardstudio_model::model::EditOperation;
use boardstudio_web_parts::parts::{ControllerSetupPicker, PartsQuery};
use boardstudio_web_parts::workspace::PartsWorkspaceState;
use boardstudio_web_ui_model::{
    Workspace,
    selection::{SelectionAdapter, submit_context},
    state::{Assembly3dMode, LayoutOwnerIdentity},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    pcb_wiring::SharedPcbWiring,
    stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, toggle_stage_group,
    },
    workbench_actions::{WorkbenchActions, design_consumer_view_mode_handler},
};
use dioxus::prelude::*;
use std::rc::Rc;

struct DockObjectsInputs {
    query: PartsQuery,
    browse: Option<EventHandler<()>>,
    on_select: EventHandler<TreeSelectRequest>,
    on_navigate: EventHandler<(boardstudio_application::Scope, String, Option<String>)>,
    on_nudge: EventHandler<boardstudio_web_ui_model::tree::TreeNudgeRequest>,
}

fn use_dock_objects_inputs(
    parts_query: Option<PartsQuery>,
    on_browse_parts: Option<EventHandler<()>>,
) -> DockObjectsInputs {
    let actions = try_use_context::<WorkbenchActions>();
    let parts_state = try_use_context::<PartsWorkspaceState>();
    let fallback_query = use_signal(String::new);
    let query = parts_query
        .or_else(|| parts_state.map(PartsWorkspaceState::query))
        .unwrap_or(fallback_query);
    let browse = on_browse_parts.or_else(|| actions.map(|a| a.browse_parts));
    let on_select = use_callback(move |req: TreeSelectRequest| {
        if let Some(a) = actions {
            a.select_tree.call(tree_select_to_ui(req));
        }
    });
    DockObjectsInputs {
        query,
        browse,
        on_select,
        on_navigate: actions.map(|a| a.navigate).unwrap_or_default(),
        on_nudge: actions.map(|a| a.nudge_tree).unwrap_or_default(),
    }
}

/// Objects tree mounted in the Layout and Export workspace docks.
#[component]
pub fn ExportObjects(
    #[props(default)] parts_query: Option<PartsQuery>,
    #[props(default)] on_browse_parts: Option<EventHandler<()>>,
) -> Element {
    let adapter = use_context::<SelectionAdapter>();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let dock = use_dock_objects_inputs(parts_query, on_browse_parts);
    rsx! {
        div { class: "block h-auto overflow-visible",
            Objects {
                selected_context: adapter.selected_context,
                on_select: dock.on_select,
                on_navigate: dock.on_navigate,
                on_nudge: dock.on_nudge,
                matrix_setup: Some(bundle.matrix_setup.clone()),
                matrix_inspector: Some(bundle.matrix_inspector.clone()),
                pair_created: Some(bundle.pair_created_selection),
                on_place_component: Some(bundle.part_placement.on_place_component),
                layout_target: Some(bundle.layout_target),
                parts_query: Some(dock.query),
                on_browse_parts: dock.browse,
                placement_error: bundle.placement_error(),
                add_object_menu_open: Some(layout_state.add_object_menu_open()),
            }
        }
    }
}

/// Unified trigger-row + second-row shelf toolbar for the PCB workspace
/// (`Select > | Wiring > | Layers > | View >`).
pub fn use_pcb_toolbar_parts(visible: bool) -> LayoutToolbarParts {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let wiring = try_use_context::<SharedPcbWiring>();
    let assembly_3d = use_context::<Assembly3dMode>().0;
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let layout_state = bundle.layout_state;
    let mut open_group = use_signal(|| None::<&'static str>);
    let on_toggle = use_callback(move |group: &'static str| {
        let next = toggle_stage_group(*open_group.peek(), group);
        open_group.set(next);
    });
    let on_close = use_callback(move |()| open_group.set(None));

    let snapshot = store.accepted_snapshot();
    let scope = store.scope.read().clone();
    let model = store.runtime().model();
    let layout_owner = LayoutOwnerIdentity {
        scope: scope.clone(),
        token: model.accepted.as_ref().map(|s| s.token),
        revision: model.accepted.as_ref().map(|s| s.document.revision),
        workspace: Workspace::Pcb,
    };
    let on_view_mode = design_consumer_view_mode_handler(
        store.runtime(),
        store.workspace,
        layout_owner.clone(),
        assembly_3d,
    );
    let mut selection_kind_signal = layout_state.selection_kind();
    let on_selection_kind = use_callback({
        let runtime = store.runtime();
        let adapter = adapter.clone();
        let tree_cell_anchor = bundle.tree_cell_anchor.clone();
        let owner = layout_owner.clone();
        move |kind: crate::objects::LayoutSelectionKind| {
            selection_kind_signal.set(kind);
            let Some(scope) = owner.scope.as_ref() else {
                tree_cell_anchor.borrow_mut().take();
                return;
            };
            let model = runtime.model();
            let Some(selected) = adapter
                .selected_context
                .read()
                .clone()
                .filter(|selected| selected.scope == *scope)
            else {
                tree_cell_anchor.borrow_mut().take();
                return;
            };
            if !boardstudio_web_ui_model::selection::context_is_current(
                &model,
                scope,
                &selected.context,
            ) {
                tree_cell_anchor.borrow_mut().take();
                return;
            }
            let retained = boardstudio_web_ui_model::tree::tree_cell_anchor_for_owner(
                &tree_cell_anchor,
                &owner,
            );
            let Some(projection) = crate::objects::context_for_selection_kind(
                &model,
                &selected.context,
                kind,
                retained.as_ref(),
            ) else {
                return;
            };
            if !boardstudio_web_ui_model::selection::context_is_current(
                &model,
                scope,
                &projection.context,
            ) {
                return;
            }
            boardstudio_web_ui_model::tree::update_tree_cell_anchor(
                &tree_cell_anchor,
                &owner,
                &model,
                Some(&projection.context),
            );
            submit_context(
                &runtime,
                &adapter,
                objects::TreeSelectRequest {
                    scope: scope.clone(),
                    context: projection.context,
                    mode: boardstudio_application::SelectionMode::Replace,
                    outline_action: None,
                }
                .into(),
            );
        }
    });
    let on_set_wiring_mode = use_callback({
        let runtime = store.runtime();
        let board_id = scope.as_ref().map(|s| s.board_id.clone());
        move |mode: ElectricalMode| {
            let Some(board_id) = board_id.clone() else {
                return;
            };
            let _ = runtime.commit(
                "pcb-wiring-mode",
                EditResolver::new("pcb-wiring-mode", move |accepted| {
                    if !accepted.document.boards.iter().any(|b| b.id == board_id) {
                        return Resolution::Retire("The board was deleted.".into());
                    }
                    let current = accepted
                        .document
                        .hardware
                        .as_ref()
                        .and_then(|hw| hw.boards.iter().find(|b| b.board_id == board_id))
                        .map_or(ElectricalMode::Matrix, |b| b.mode);
                    if current == mode {
                        return Resolution::Unchanged;
                    }
                    Resolution::submit(
                        vec![board_id.clone()],
                        EditOperation::SetWiringMode {
                            board_id: board_id.clone(),
                            mode,
                        },
                    )
                }),
            );
        }
    });

    let (Some(snapshot), Some(scope)) = (snapshot, scope) else {
        return (rsx! {}, None, false);
    };
    let document = store.resolved_document_or(&snapshot);
    let current_mode = document
        .hardware
        .as_ref()
        .and_then(|hw| hw.boards.iter().find(|b| b.board_id == scope.board_id))
        .map_or(ElectricalMode::Matrix, |b| b.mode);
    let selection_kind = selection_kind_signal();
    let is_3d = assembly_3d();
    let hidden_layers = (store.layers.hidden)();
    let active_group = if visible { open_group() } else { None };
    let shelf_content = match active_group {
        Some("select") => layout_scope_choices(selection_kind, on_selection_kind),
        Some("wiring") => rsx! {
            if let Some(wiring) = wiring {
                button {
                    r#type: "button",
                    class: "layout-toolbar-control",
                    aria_label: "Auto-resolve wiring",
                    onclick: move |_| wiring.on_resolve.call(()),
                    svg {
                        class: "size-3.5 shrink-0 fill-none stroke-current stroke-[1.6] [stroke-linecap:round] [stroke-linejoin:round]",
                        view_box: "0 0 24 24",
                        "aria-hidden": "true",
                        path { d: "M3 12a9 9 0 0 1 15-6.7L21 8" }
                        path { d: "M21 3v5h-5" }
                        path { d: "M21 12a9 9 0 0 1-15 6.7L3 16" }
                        path { d: "M3 21v-5h5" }
                    }
                    span { "Auto-resolve" }
                }
                span { class: "layout-toolbar-sep", "aria-hidden": "true" }
            }
            div { class: "layout-toolbar-controls", role: "group", aria_label: "Wiring mode",
                for (mode, label) in [
                    (ElectricalMode::Matrix, "Matrix"),
                    (ElectricalMode::Direct, "Direct"),
                ] {
                    button {
                        key: "{label}",
                        r#type: "button",
                        class: "layout-toolbar-control",
                        aria_label: label,
                        aria_pressed: current_mode == mode,
                        onclick: move |_| on_set_wiring_mode.call(mode),
                        "{label}"
                    }
                }
            }
        },
        Some("layers") => {
            let mut hidden_signal = store.layers.hidden;
            rsx! {
                div { class: "layout-toolbar-controls", role: "group", aria_label: "PCB layer visibility",
                    for (id, label) in [
                        ("F.Cu", "F.Cu"),
                        ("B.Cu", "B.Cu"),
                        ("Edge.Cuts", "Edge.Cuts"),
                        ("Pads", "Pads"),
                        ("Holes", "Drills"),
                        ("Courtyards", "Courtyard"),
                        ("References", "SilkS"),
                    ] {
                        {
                            let shown = !hidden_layers.contains(id);
                            rsx! {
                                button {
                                    key: "{id}",
                                    r#type: "button",
                                    class: "layout-toolbar-control",
                                    aria_label: "Toggle {label} layer",
                                    aria_pressed: shown,
                                    onclick: move |_| {
                                        let mut next = hidden_signal.peek().clone();
                                        if !next.insert(id.to_owned()) {
                                            next.remove(id);
                                        }
                                        hidden_signal.set(next);
                                    },
                                    "{label}"
                                }
                            }
                        }
                    }
                }
            }
        }
        Some("view") => rsx! {
            div { class: "layout-toolbar-controls", role: "group", aria_label: "PCB view mode",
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
            }
        },
        _ => rsx! {},
    };
    render_stage_toolbar(StageToolbarConfig {
        group_id: Some("m1-pcb-command-pill"),
        shelf_id: "m1-pcb-toolbar-shelf",
        aria_label: "PCB commands".to_owned(),
        groups: vec![
            StageToolbarGroup {
                id: "select",
                trigger_id: "m1-pcb-select-trigger",
                label: "Select",
                description: Some(selection_kind.label().to_owned()),
            },
            StageToolbarGroup {
                id: "wiring",
                trigger_id: "m1-pcb-wiring-trigger",
                label: "Wiring",
                description: None,
            },
            StageToolbarGroup {
                id: "layers",
                trigger_id: "m1-pcb-layers-toolbar-trigger",
                label: "Layers",
                description: None,
            },
            StageToolbarGroup {
                id: "view",
                trigger_id: "m1-pcb-view-trigger",
                label: "View",
                description: None,
            },
        ],
        active_group,
        on_toggle,
        on_close,
        leading: None,
        trailing: None,
        shelf_content,
        visible,
    })
}

/// Add-object & matrix-entry strip mounted in the PCB Objects dock.
#[component]
pub fn PcbAddObjectControl(
    #[props(default)] parts_query: Option<PartsQuery>,
    #[props(default)] on_browse_parts: Option<EventHandler<()>>,
) -> Element {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let layout_state = bundle.layout_state;
    let interaction = bundle.input.interaction();
    let dock = use_dock_objects_inputs(parts_query, on_browse_parts);

    let runtime = store.runtime();
    let workspace = store.workspace;
    let Some(snapshot) = store.accepted_snapshot() else {
        return rsx! {};
    };
    let Some(scope) = store.scope.read().clone() else {
        return rsx! {};
    };
    let add_owner = LayoutOwnerIdentity {
        scope: Some(scope),
        token: Some(snapshot.token),
        revision: Some(snapshot.document.revision),
        workspace: Workspace::Pcb,
    };
    let add_is_current = pcb_add_layout_owner_is_current(&runtime, workspace, &add_owner);
    let assembly_3d = layout_state.assembly_3d();
    let on_select = pcb_add_outline_select_handler(
        runtime.clone(),
        workspace,
        add_owner.clone(),
        assembly_3d,
        dock.on_select,
    );
    let mut matrix_setup = bundle.matrix_setup.clone();
    matrix_setup.can_open =
        add_is_current && matrix_setup.projection.is_none() && interaction.current().is_none();
    matrix_setup.on_open = pcb_add_layout_open_handler(
        runtime,
        workspace,
        add_owner,
        assembly_3d,
        matrix_setup.on_open,
    );

    rsx! {
        div {
            Objects {
                selected_context: adapter.selected_context,
                on_select,
                on_navigate: dock.on_navigate,
                on_nudge: dock.on_nudge,
                matrix_setup: Some(matrix_setup),
                pair_created: None,
                on_place_component: Some(bundle.part_placement.on_place_component),
                layout_target: Some(bundle.layout_target),
                parts_query: Some(dock.query),
                on_browse_parts: dock.browse,
                placement_error: bundle.placement_error(),
                matrix_inspector: None,
                add_object_menu_open: None,
            }
        }
    }
}

fn pcb_add_layout_owner_is_current(
    runtime: &crate::runtime::Runtime,
    workspace: Signal<Workspace>,
    owner: &LayoutOwnerIdentity,
) -> bool {
    let Some(scoped) = owner.scoped_owner() else {
        return false;
    };
    if !scoped.matches_model(
        &runtime.model(),
        runtime.scope().as_ref(),
        Some(workspace()),
    ) {
        return false;
    }
    let m = runtime.model();
    let rev = scoped.revision;
    m.lifecycle == Lifecycle::Ready
        && matches!(
            m.durability,
            Durability::Saved { revision } | Durability::Saving { revision } if revision == rev
        )
        && m.display_preview.is_none()
        && m.gesture.is_none()
        && m.accepted.as_ref().is_some_and(|s| {
            s.document
                .boards
                .iter()
                .any(|b| b.id == scoped.scope.board_id)
        })
}

fn pcb_add_layout_open_handler(
    runtime: Rc<crate::runtime::Runtime>,
    mut workspace: Signal<Workspace>,
    owner: LayoutOwnerIdentity,
    mut assembly_3d: Signal<bool>,
    on_open: EventHandler<()>,
) -> EventHandler<()> {
    use_callback(move |()| {
        if pcb_add_layout_owner_is_current(&runtime, workspace, &owner) {
            workspace.set(Workspace::Layout);
            assembly_3d.set(false);
            on_open.call(());
        }
    })
}

fn pcb_add_outline_select_handler(
    runtime: Rc<crate::runtime::Runtime>,
    mut workspace: Signal<Workspace>,
    owner: LayoutOwnerIdentity,
    mut assembly_3d: Signal<bool>,
    on_select: EventHandler<TreeSelectRequest>,
) -> EventHandler<TreeSelectRequest> {
    use_callback(move |req: TreeSelectRequest| {
        let TreeContext::Outline { board_id } = &req.context else {
            on_select.call(req);
            return;
        };
        if owner
            .scope
            .as_ref()
            .is_some_and(|s| board_id == &s.board_id && req.scope == *s)
            && pcb_add_layout_owner_is_current(&runtime, workspace, &owner)
        {
            workspace.set(Workspace::Layout);
            assembly_3d.set(false);
            on_select.call(req);
        }
    })
}

/// Inline matrix setup panel mounted inside the Setup Guide Layout step.
#[component]
pub fn GuideMatrixSetupPanel() -> Element {
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let matrix_setup = bundle.matrix_setup;
    let Some(mut projection) = matrix_setup.projection.clone() else {
        return rsx! {};
    };
    projection.can_cancel &= bundle.matrix_count > 0;
    rsx! {
        objects::MatrixSetup {
            projection,
            on_cancel: matrix_setup.on_cancel,
            on_create: matrix_setup.on_create,
        }
    }
}

/// Inline controller picker panel mounted inside the Setup Guide Wiring step.
#[component]
pub fn GuideControllerPickerPanel(#[props(default)] error: Option<String>) -> Element {
    let store = use_app_store();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let parts_state = try_use_context::<PartsWorkspaceState>();
    let fallback_selected = use_signal(|| None);
    let selected = parts_state
        .map(PartsWorkspaceState::selected)
        .unwrap_or(fallback_selected);
    let Some(snapshot) = store.accepted_snapshot() else {
        return rsx! {};
    };
    let current_scope = store.scope.read().clone();
    let wiring_error = try_use_context::<boardstudio_web_ui_model::setup_guide::SetupWiringError>()
        .and_then(|slot| (slot.0)());
    rsx! {
        div {
            ControllerSetupPicker {
                snapshot,
                scope: current_scope,
                selected,
                on_place: bundle.part_placement.on_place_controller,
                enabled: bundle.part_placement.controller_placement_enabled,
                busy: (bundle.placement_bridge.busy)(),
                error: error.or(wiring_error).or_else(|| bundle.placement_error()),
            }
        }
    }
}
