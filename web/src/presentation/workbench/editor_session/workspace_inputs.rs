use super::super::*;
use boardstudio_web_ui_model::{Workspace, use_app_store};

pub(in crate::presentation) struct WsWiring {
    pub layout_snap_intent: EventHandler<objects::LayoutSnapIntent>,
    pub on_browse_parts: EventHandler<()>,
    pub on_empty_board_matrix: Callback<()>,
    pub shared_objects: workspace_composition::SharedObjectsInput,
    pub on_open_module_placement: EventHandler<String>,
    pub on_module_attached: EventHandler<parts::AttachedModuleNavigation>,
}

pub(super) fn use_workspace_wiring(
    state: &super::session_state::EditorHooks,
    matrix_setup: &objects::MatrixSetupMount,
    actions: WorkbenchActions,
    sel: super::selection_handlers::SelHandlers,
) -> WsWiring {
    let snapshot = state.snapshot;
    let render_scope = state.render_scope;
    let super::selection_handlers::SelHandlers {
        on_layout_snap_intent,
        on_mounted_module_select: _,
        nudge_tree: _,
        on_open_module_placement,
        on_module_attached,
    } = sel;
    let store = use_app_store();
    let runtime = &store.runtime();
    let adapter = &state.adapter;
    let workspace = store.workspace;
    let layout_assembly_3d = state.layout_state.assembly_3d();
    let active_workspace = state.active_workspace;
    let shared_objects = workspace_composition::SharedObjectsInput {
        selected_context: adapter.selected_context,
        on_select: actions.select_tree,
        on_navigate: actions.navigate,
        on_nudge: actions.nudge_tree,
        board_setup: objects::use_board_setup(runtime.clone(), workspace, actions.navigate),
    };
    let on_browse_parts = actions.browse_parts;
    let empty_board_ctx = use_latest((
        runtime.clone(),
        active_workspace,
        render_scope.clone(),
        snapshot.token,
        snapshot.document.revision,
        matrix_setup.on_open,
    ));
    let on_empty_board_matrix = use_callback(move |_| {
        let Some((
            runtime,
            active_workspace,
            owner_scope,
            owner_token,
            owner_revision,
            on_open,
        )) = empty_board_ctx.read().clone()
        else {
            return;
        };
        let mut workspace = workspace;
        let model = runtime.model();
        if workspace() != active_workspace
            || runtime.scope().as_ref() != Some(&owner_scope)
            || model.lifecycle != Lifecycle::Ready
            || !matches!(model.durability, Durability::Saved { revision } | Durability::Saving { revision } if revision == owner_revision)
            || model.gesture.is_some()
            || model.display_preview.is_some()
            || !model.accepted.as_ref().is_some_and(|accepted| {
                accepted.token == owner_token && accepted.document.revision == owner_revision
            })
        {
            return;
        }
        workspace.set(Workspace::Layout);
        let mut layout_assembly_3d = layout_assembly_3d;
        layout_assembly_3d.set(false);
        on_open.call(());
    });
    WsWiring {
        layout_snap_intent: on_layout_snap_intent,
        on_browse_parts,
        on_empty_board_matrix,
        shared_objects,
        on_open_module_placement,
        on_module_attached,
    }
}
