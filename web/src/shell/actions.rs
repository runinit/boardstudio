//! Project-scoped `WorkbenchActions` provider wiring tree selection, navigation,
//! keyboard nudge, parts browsing, and mounted-module selection across workspaces.
use boardstudio_application::{Scope, SelectionMode};
use boardstudio_core::model::Vec2;
use boardstudio_web_layout::{
    canvas_interaction::LayoutInteraction,
    component_inspector::layout_component_edits,
    mirror_links,
    outline::{self, OutlineAction},
    workspace::LayoutRuntimeBundle,
};
use boardstudio_web_parts::workspace::PartsWorkspaceState;
use boardstudio_web_runtime::runtime::Runtime;
use boardstudio_web_ui_model::{
    AppStore, Workspace, instance_selection,
    selection::{self, SelectionAdapter, active_board_scope_matches, current_layout_owner},
    tree::{
        self, ScopedTreeContext, TreeContext, TreeNudgeRequest, TreeSelectRequest,
        matrix_id_for_context, update_tree_cell_anchor,
    },
};
use boardstudio_web_ui_shared::{
    findings_inspector::fit_selected_bridge,
    panels::{
        WorkspacePanelSettings, browse_parts_workspace, is_compact_viewport,
        pin_inspector_on_desktop,
    },
    workbench_actions::WorkbenchActions,
};
use dioxus::prelude::*;
use std::rc::Rc;

pub(super) fn use_workbench_actions(
    store: AppStore,
    adapter: SelectionAdapter,
    panels: WorkspacePanelSettings,
    layout_bundle: &LayoutRuntimeBundle,
    parts_state: PartsWorkspaceState,
) -> WorkbenchActions {
    let runtime = store.runtime();
    let workspace = store.workspace;
    let objects_open = store.panels.objects_open;
    let inspect_open = store.panels.inspector_open;
    let instance_selection = store.instance_selection;
    let interaction = layout_bundle.input.interaction();

    let select_tree = use_select_tree_handler(store, adapter.clone(), panels, layout_bundle);
    let navigate = use_navigate_handler(
        runtime.clone(),
        adapter.clone(),
        interaction,
        instance_selection,
    );
    let nudge_tree = use_nudge_tree_handler(runtime.clone(), adapter.clone(), inspect_open);
    let browse_parts = use_callback(move |()| {
        browse_parts_workspace(
            workspace,
            objects_open,
            panels.objects,
            is_compact_viewport(),
        );
    });
    let select_module = use_select_module_handler(store, adapter, panels, parts_state);

    let actions = WorkbenchActions {
        select_tree,
        navigate,
        nudge_tree,
        browse_parts,
        select_module,
    };
    use_context_provider(|| actions);
    actions
}

fn use_select_tree_handler(
    store: AppStore,
    adapter: SelectionAdapter,
    panels: WorkspacePanelSettings,
    layout_bundle: &LayoutRuntimeBundle,
) -> EventHandler<TreeSelectRequest> {
    let runtime = store.runtime();
    let mut workspace = store.workspace;
    let mut objects_open = store.panels.objects_open;
    let mut inspect_open = store.panels.inspector_open;
    let layout_state = layout_bundle.layout_state;
    let outline_ui = layout_bundle.outline_ui;
    let layout_target = layout_bundle.layout_target;
    let tree_cell_anchor = layout_bundle.tree_cell_anchor.clone();
    use_callback(move |request: TreeSelectRequest| {
        if runtime.scope().as_ref() != Some(&request.scope) {
            return;
        }
        let model = runtime.model();
        if !selection::context_is_current(&model, &request.scope, &request.context) {
            return;
        }
        let outline_action = request.activate_outline.and_then(|activation| {
            let snapshot = model.accepted.as_ref()?;
            if snapshot.token != activation.token
                || snapshot.document.revision != activation.revision
            {
                return None;
            }
            OutlineAction::for_tree(
                snapshot,
                &request.scope,
                request.scope.scope_epoch,
                &request.context,
            )
        });
        if request.activate_outline.is_some() && outline_action.is_none() {
            return;
        }
        if outline_action.as_ref().is_some_and(|action| {
            !outline::outline_action_is_current(action, &runtime, request.scope.scope_epoch)
        }) {
            return;
        }
        let (close_objects, open_inspect) = match &request.context {
            TreeContext::Board { .. } => (false, false),
            TreeContext::LayoutGroup { .. } => (true, false),
            _ => (true, true),
        };
        let outline_route = matches!(
            &request.context,
            TreeContext::Outline { .. }
                | TreeContext::OutlineVersion { .. }
                | TreeContext::Bridge { .. }
        );
        let bridge_id = match &request.context {
            TreeContext::Bridge { bridge_id, .. } => Some(bridge_id.clone()),
            _ => None,
        };
        let scope = request.scope.clone();
        let context = request.context.clone();
        let owner = current_layout_owner(&runtime, workspace);
        layout_state.set_selection_kind_from_context(&request.context);
        update_tree_cell_anchor(&tree_cell_anchor, &owner, &model, Some(&request.context));
        selection::submit_context(&runtime, &adapter, request.into());
        if runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        publish_layout_target(&runtime, layout_target, &scope, &context);
        if let Some(action) = outline_action {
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
            pin_inspector_on_desktop(panels.inspector);
        }
        if close_objects {
            objects_open.set(false);
        }
        if open_inspect {
            inspect_open.set(true);
        }
    })
}

fn publish_layout_target(
    runtime: &Rc<Runtime>,
    mut layout_target: Signal<Option<String>>,
    scope: &Scope,
    context: &TreeContext,
) {
    if runtime.scope().as_ref() != Some(scope) {
        return;
    }
    let model = runtime.model();
    if !selection::context_is_current(&model, scope, context) {
        return;
    }
    let next = matrix_id_for_context(context).and_then(|matrix_id| {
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

fn use_navigate_handler(
    runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    interaction: LayoutInteraction,
    instance_selection: boardstudio_web_ui_model::state::InstanceSelection,
) -> EventHandler<(Scope, String, Option<String>)> {
    let mut selected_context = adapter.selected_context;
    let mut anchor_scope = adapter.anchor_scope;
    use_callback(
        move |(captured_scope, board_id, requested_instance): (Scope, String, Option<String>)| {
            if runtime.scope().as_ref() != Some(&captured_scope) {
                return;
            }
            let model = runtime.model();
            let Some(snapshot) = model.accepted.as_ref() else {
                return;
            };
            if !snapshot
                .document
                .boards
                .iter()
                .any(|board| board.id == board_id)
            {
                return;
            }
            if let Some(id) = requested_instance {
                let valid = snapshot.document.hardware.as_ref().is_some_and(|hardware| {
                    hardware
                        .instances
                        .iter()
                        .any(|instance| instance.id == id && instance.board_id == board_id)
                });
                if !valid {
                    return;
                }
                instance_selection.reconcile(
                    snapshot.session_epoch,
                    snapshot.document.id.clone(),
                    id,
                );
            }
            let instance_id = instance_selection::resolve(
                &snapshot.document,
                snapshot.session_epoch,
                &board_id,
                instance_selection.0.read().as_ref(),
            )
            .map(str::to_owned);
            if captured_scope.board_id == board_id && captured_scope.instance_id == instance_id {
                return;
            }
            interaction.cancel_scoped(&captured_scope);
            selected_context.set(None);
            anchor_scope.set(None);
            let _ = runtime.navigate(board_id, instance_id);
        },
    )
}

fn use_nudge_tree_handler(
    runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    mut inspect_open: Signal<bool>,
) -> EventHandler<TreeNudgeRequest> {
    use_callback(move |request: TreeNudgeRequest| {
        if runtime.scope().as_ref() != Some(&request.scope)
            || !((request.dx == 0 && request.dy.abs() == 1)
                || (request.dy == 0 && request.dx.abs() == 1))
        {
            return;
        }
        let model = runtime.model();
        let Some(snapshot) = model.accepted.as_ref() else {
            return;
        };
        let Some(part) = snapshot
            .document
            .parts
            .iter()
            .find(|p| p.id == request.part_id)
        else {
            return;
        };
        if part.locked == Some(true) {
            return;
        }
        let Some(board) = snapshot
            .document
            .boards
            .iter()
            .find(|b| b.id == model.active_board_id)
        else {
            return;
        };
        if !board.part_ids.contains(&part.id) {
            return;
        }
        let Some(context) = tree::context_for_part(&model, &part.id) else {
            return;
        };
        if !matches!(
            context,
            TreeContext::Key { .. }
                | TreeContext::Component {
                    matrix_id: None,
                    ..
                }
        ) {
            return;
        }
        let selected_ids = if model.selected_part_ids.contains(&part.id) {
            model.selected_part_ids.clone()
        } else {
            vec![part.id.clone()]
        };
        let eligible = selection::eligible_live_ids(&model);
        let moving: Vec<_> = selected_ids
            .iter()
            .filter(|id| eligible.iter().any(|candidate| candidate == *id))
            .filter_map(|id| {
                snapshot
                    .document
                    .parts
                    .iter()
                    .find(|candidate| candidate.id == *id && candidate.locked != Some(true))
            })
            .collect();
        if moving.is_empty() {
            return;
        }
        let step = if request.large_step { 1.0 } else { 0.1 };
        let moving_ids: Vec<_> = moving.iter().map(|part| part.id.clone()).collect();
        let mut selected_context = adapter.selected_context;
        selected_context.set(Some(ScopedTreeContext {
            scope: request.scope.clone(),
            context,
        }));
        let mut anchor_scope = adapter.anchor_scope;
        anchor_scope.set(None);
        let _ = runtime.select_parts(moving_ids.clone(), Vec::new(), SelectionMode::Replace);
        let current = runtime.model();
        if runtime.scope().as_ref() != Some(&request.scope) {
            return;
        }
        if current.selection_anchor_id.as_ref() == moving_ids.first()
            && current
                .selection_anchor_id
                .as_ref()
                .is_some_and(|anchor| selection::eligible_live_ids(&current).contains(anchor))
        {
            anchor_scope.set(Some(request.scope));
        }
        inspect_open.set(true);
        let _ = runtime.commit(
            "layout-nudge",
            layout_component_edits::nudge_resolver(
                moving_ids,
                model.active_board_id.clone(),
                Vec2 {
                    x: f64::from(request.dx) * step,
                    y: f64::from(request.dy) * step,
                },
            ),
        );
        let direction = match (request.dx, request.dy) {
            (-1, 0) => "left",
            (1, 0) => "right",
            (0, 1) => "up",
            (0, -1) => "down",
            _ => return,
        };
        runtime.report(format!(
            "{} moved {direction} {step:.1} mm. Position X {:.1}, Y {:.1} mm.",
            part.reference,
            part.pose.at.x + f64::from(request.dx) * step,
            part.pose.at.y + f64::from(request.dy) * step,
        ));
    })
}

fn use_select_module_handler(
    store: AppStore,
    mut adapter: SelectionAdapter,
    panels: WorkspacePanelSettings,
    parts_state: PartsWorkspaceState,
) -> EventHandler<String> {
    let runtime = store.runtime();
    let workspace = store.workspace;
    let objects_open = store.panels.objects_open;
    let mut inspect_open = store.panels.inspector_open;
    let instance_selection = store.instance_selection;
    use_callback(move |module_id: String| {
        if !matches!(workspace(), Workspace::Pcb | Workspace::Layout) {
            return;
        }
        let Some(scope) = runtime.scope() else {
            return;
        };
        let model = runtime.model();
        if !active_board_scope_matches(&model, &scope) || !instance_selection.is_current(&model) {
            return;
        }
        let Some(accepted) = model.accepted.as_ref() else {
            return;
        };
        let Some(module) = accepted
            .document
            .modules
            .iter()
            .find(|module| module.id == module_id && module.host_board_id == scope.board_id)
        else {
            return;
        };
        if !accepted
            .document
            .module_definitions
            .iter()
            .any(|definition| definition.id == module.definition_id)
        {
            return;
        }
        let module_definition_id = module.definition_id.clone();
        let context = TreeContext::MountedModule {
            board_id: scope.board_id.clone(),
            module_id,
        };
        if !selection::context_is_current(&model, &scope, &context) {
            return;
        }
        adapter.selected_context.set(Some(ScopedTreeContext {
            scope: scope.clone(),
            context,
        }));
        adapter.anchor_scope.set(None);
        let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
        parts_state.select_mounted_module(scope, &module_definition_id);
        browse_parts_workspace(
            workspace,
            objects_open,
            panels.objects,
            is_compact_viewport(),
        );
        inspect_open.set(true);
    })
}
