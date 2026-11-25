use super::super::*;
use crate::presentation::editor::selection_handlers::on_snap_intent_handler;
use boardstudio_web_ui_model::Workspace;

#[derive(Clone)]
pub(super) struct SelectTreeInput {
    pub runtime: Rc<Runtime>,
    pub adapter: SelectionAdapter,
    pub owner: LayoutOwnerIdentity,
    pub tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    pub workspace: Signal<Workspace>,
    pub inspector_settings: Signal<PanelSettings>,
    pub objects_open: Signal<bool>,
    pub inspect_open: Signal<bool>,
    pub layout_state: layout_workspace::LayoutWorkspaceState,
    pub outline_ui: outline::OutlineUiState,
    pub layout_target: Signal<Option<String>>,
}

pub(super) fn use_select_tree_handler(
    input: SelectTreeInput,
) -> EventHandler<objects::TreeSelectRequest> {
    let SelectTreeInput {
        runtime,
        adapter,
        owner,
        tree_cell_anchor,
        workspace,
        inspector_settings,
        objects_open,
        inspect_open,
        layout_state,
        outline_ui,
        layout_target,
    } = input;
    let mut workspace = workspace;
    let mut objects_open = objects_open;
    let mut inspect_open = inspect_open;
    use_callback(move |request: objects::TreeSelectRequest| {
        if request.outline_action.as_ref().is_some_and(|action| {
            !outline::outline_action_is_current(action, &runtime, request.scope.scope_epoch)
        }) || runtime.scope().as_ref() != Some(&request.scope)
            || !selection::context_is_current(&runtime.model(), &request.scope, &request.context)
        {
            return;
        }
        let (close_objects, open_inspect) = match &request.context {
            objects::TreeContext::Board { .. } => (false, false),
            objects::TreeContext::MountedModule { .. }
            | objects::TreeContext::Outline { .. }
            | objects::TreeContext::OutlineVersion { .. }
            | objects::TreeContext::Bridge { .. } => (true, true),
            objects::TreeContext::LayoutGroup { .. } => (true, false),
            objects::TreeContext::Matrix { .. }
            | objects::TreeContext::Row { .. }
            | objects::TreeContext::Column { .. }
            | objects::TreeContext::Key { .. }
            | objects::TreeContext::Component { .. } => (true, true),
        };
        let outline_route = matches!(
            &request.context,
            objects::TreeContext::Outline { .. }
                | objects::TreeContext::OutlineVersion { .. }
                | objects::TreeContext::Bridge { .. }
        );
        let bridge_id = match &request.context {
            objects::TreeContext::Bridge { bridge_id, .. } => Some(bridge_id.clone()),
            _ => None,
        };
        let activation = request.outline_action.clone();
        let scope = request.scope.clone();
        let context = request.context.clone();
        layout_state.set_selection_kind_from_context(&request.context);
        update_tree_cell_anchor(
            &tree_cell_anchor,
            &owner,
            &runtime.model(),
            Some(&request.context),
        );
        selection::submit_context(&runtime, &adapter, request.into());
        if runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        // Keep `layout_target` in sync for relation-escape and
        // findings-initiated tree selections too, mirroring layout's own
        // tree-click publishing.
        publish_layout_target(&runtime, layout_target, &scope, &context);
        if let Some(action) = activation {
            workspace.set(Workspace::Layout);
            outline::commit_outline_action(
                &runtime,
                outline_ui,
                adapter.selected_context,
                workspace,
                action,
            );
        }
        if outline_route {
            workspace.set(Workspace::Layout);
            fit_selected_bridge(&runtime, bridge_id.as_deref());
            pin_inspector_on_desktop(inspector_settings);
        }
        if close_objects {
            objects_open.set(false);
        }
        if open_inspect {
            inspect_open.set(true);
        }
    })
}

/// Publish the selected matrix's placement layout after a tree selection the
/// session just made. Guarded like the selection handler (current session
/// scope plus current context) so a stale request never publishes; runs in
/// the event callback, never during render.
fn publish_layout_target(
    runtime: &Rc<Runtime>,
    mut layout_target: Signal<Option<String>>,
    scope: &Scope,
    context: &objects::TreeContext,
) {
    if runtime.scope().as_ref() != Some(scope) {
        return;
    }
    let model = runtime.model();
    if !selection::context_is_current(&model, scope, context) {
        return;
    }
    let next = objects::matrix_id_for_context(context).and_then(|matrix_id| {
        model.accepted.as_ref().and_then(|snapshot| {
            mirror_links::layout_for_matrix(
                &snapshot.document.layouts,
                &model.active_board_id,
                matrix_id,
            )
            .map(|layout| layout.id.clone())
        })
    });
    if *layout_target.peek() != next {
        layout_target.set(next);
    }
}

pub(super) struct SelHandlers {
    pub on_layout_snap_intent: EventHandler<objects::LayoutSnapIntent>,
    pub on_mounted_module_select: EventHandler<String>,
    pub nudge_tree: EventHandler<objects::TreeNudgeRequest>,
    pub on_open_module_placement: EventHandler<String>,
    pub on_module_attached: EventHandler<parts::AttachedModuleNavigation>,
}

pub(super) fn build_selection_handlers(
    state: &super::session_state::EditorHooks,
    snapshot: &AcceptedSnapshot,
    render_scope: &Scope,
) -> (SelHandlers, EventHandler<objects::TreeSelectRequest>) {
    let store = boardstudio_web_ui_model::use_app_store();
    let runtime = &store.runtime();
    let adapter = &state.adapter;
    let workspace = store.workspace;
    let inspect_open = store.panels.inspector_open;
    let tree_cell_anchor = &state.tree_cell_anchor;
    let objects_open = store.panels.objects_open;
    let instance_selection = store.instance_selection;
    let layout_owner = &state.layout_owner;
    let inspector_panel_settings = state.inspector_panel_settings;
    let parts_selection = state.parts_selection;
    let layout_state = state.layout_state;
    let outline_ui = state.outline_ui;
    let layout_snap_settings = state.layout_state.snap_settings();
    let objects_panel_settings = state.objects_panel_settings;
    let parts_selection_generation = state.parts_selection_generation;
    let parts_state = state.parts_state;
    let select_tree = use_select_tree_handler(SelectTreeInput {
        runtime: runtime.clone(),
        adapter: adapter.clone(),
        owner: layout_owner.clone(),
        tree_cell_anchor: tree_cell_anchor.clone(),
        workspace,
        inspector_settings: inspector_panel_settings,
        objects_open,
        inspect_open,
        layout_state,
        outline_ui,
        layout_target: state.layout_target,
    });
    let on_layout_snap_intent = on_snap_intent_handler(
        runtime.clone(),
        layout_owner.clone(),
        layout_snap_settings,
        workspace,
        Workspace::Layout,
    );
    let on_mounted_module_select = super::action_handlers::on_mounted_module_select_handler(
        super::action_handlers::OnMountedModuleSelectInput {
            runtime: runtime.clone(),
            adapter: adapter.clone(),
            scope: render_scope.clone(),
            token: snapshot.token,
            revision: snapshot.document.revision,
            inspect_open,
            workspace,
            instance_selection,
            parts_state,
            objects_open,
            objects_panel_settings,
        },
    );
    let on_open_module_placement =
        crate::presentation::parts_workspace::on_open_module_placement_handler(
            crate::presentation::parts_workspace::OnOpenModulePlacementInput {
                runtime: runtime.clone(),
                adapter: adapter.clone(),
                scope: render_scope.clone(),
                token: snapshot.token,
                revision: snapshot.document.revision,
                workspace,
                objects_open,
                inspect_open,
                instance_selection,
                parts_selection,
            },
        );
    let on_module_attached = crate::presentation::parts_workspace::on_module_attached_handler(
        crate::presentation::parts_workspace::OnModuleAttachedInput {
            runtime: runtime.clone(),
            adapter: adapter.clone(),
            workspace,
            objects_open,
            inspect_open,
            parts_selection_generation,
            parts_selection,
            instance_selection,
        },
    );
    let nudge_tree =
        super::action_handlers::nudge_tree_handler(runtime.clone(), adapter.clone(), inspect_open);
    (
        SelHandlers {
            on_layout_snap_intent,
            on_mounted_module_select,
            nudge_tree,
            on_open_module_placement,
            on_module_attached,
        },
        select_tree,
    )
}
