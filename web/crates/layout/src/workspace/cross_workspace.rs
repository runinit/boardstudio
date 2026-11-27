//! Cross-workspace components exported by Layout for PCB, Export, and Setup Guide.

use crate::objects::{
    self, LayoutToolbarConfig, LayoutToolbarParts, LayoutTransformActions, LayoutTransformTool,
    LayoutWorkspaceState, Objects, TreeContext, TreeSelectRequest, use_layout_toolbar_parts,
};
use crate::workspace::canvas::SceneSource;
use crate::workspace::runtime_providers::LayoutRuntimeHandle;
use crate::workspace::selection_handlers::{tree_select_to_ui, use_command_toolbar_setup};
use boardstudio_application::{Durability, Lifecycle};
use boardstudio_web_parts::parts::{ControllerSetupPicker, PartsQuery};
use boardstudio_web_parts::workspace::PartsWorkspaceState;
use boardstudio_web_ui_model::{
    Workspace,
    selection::{SelectionAdapter, current_tree_context},
    state::LayoutOwnerIdentity,
    tree::selection_is_single_component,
    use_app_store,
};
use boardstudio_web_ui_shared::{
    panels::WorkspacePanelSettings, workbench_actions::WorkbenchActions,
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

/// Unified trigger-row + second-row shelf toolbar for the PCB workspace.
pub fn use_pcb_toolbar_parts(visible: bool) -> LayoutToolbarParts {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let panels = use_context::<WorkspacePanelSettings>();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let layout_state = bundle.layout_state;
    let Some(snapshot) = store.accepted_snapshot() else {
        return (rsx! {}, None, false);
    };
    let Some(scope) = store.scope.read().clone() else {
        return (rsx! {}, None, false);
    };
    let model = store.runtime().model();
    let layout_owner = LayoutOwnerIdentity {
        scope: Some(scope.clone()),
        token: model.accepted.as_ref().map(|s| s.token),
        revision: model.accepted.as_ref().map(|s| s.document.revision),
        workspace: Workspace::Pcb,
    };
    let selected_tree_context = current_tree_context(&adapter, &model, &scope);
    let accepted_source = SceneSource {
        document: store.resolved_document_or(&snapshot),
        scene: snapshot.scene.clone(),
        board_id: scope.board_id.clone(),
    };
    let show_position_inspector = selected_tree_context
        .as_ref()
        .is_none_or(|selected| selection_is_single_component(&model, &selected.context));
    let properties_available = selected_tree_context.as_ref().is_some_and(|selected| {
        matches!(
            &selected.context,
            TreeContext::Matrix { .. }
                | TreeContext::Row { .. }
                | TreeContext::Column { .. }
                | TreeContext::Key { .. }
                | TreeContext::Component {
                    part_id: Some(_),
                    ..
                }
        )
    }) && show_position_inspector;
    let toolbar = use_command_toolbar_setup(
        store,
        &adapter,
        &panels,
        layout_state,
        bundle.tree_cell_anchor.clone(),
        &layout_owner,
        accepted_source,
        &snapshot,
        &model,
        selected_tree_context,
        properties_available,
        Workspace::Pcb,
    );
    let transform = LayoutTransformActions {
        properties_available,
        column_available: toolbar.column_available,
        row_available: toolbar.row_available,
        pointer_tools_visible: false,
        pointer_tools_available: false,
        active_tool: None,
        matrix_rotate_followed: None,
        on_selection_kind: toolbar.on_selection_kind,
        on_show_properties: toolbar.on_show_properties,
        on_transform_tool: use_callback(|_: LayoutTransformTool| {}),
    };
    use_layout_toolbar_parts(LayoutToolbarConfig {
        command_label: "PCB commands".to_owned(),
        menu_owner_key: format!("{layout_owner:?}"),
        open_menu: layout_state.command_menu(),
        transform,
        align: toolbar.align,
        selection_kind: layout_state.selection_kind()(),
        snap_settings: layout_state.snap_settings().into(),
        on_selection_kind: toolbar.on_selection_kind,
        on_snap_intent: toolbar.on_snap_intent,
        has_selection_context: false,
        show_relationships: false,
        on_show_relationships: use_callback(|()| {}),
        view_controls: None,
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
