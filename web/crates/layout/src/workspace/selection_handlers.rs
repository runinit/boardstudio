use crate::objects::{
    self, LayoutAlignState, LayoutSnapIntent, LayoutSnapSettings, LayoutWorkspaceState,
    use_canvas_align,
};
use crate::runtime::Runtime;
use crate::workspace::canvas::SceneSource;
use boardstudio_application::{
    AcceptedSnapshot, EditResolver, ReadModel, Resolution, SelectionMode,
};
use boardstudio_web_layout_core::layout_delete::plan_layout_delete;
use boardstudio_web_layout_core::rail_drag::nudge_session_is_ready;
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    selection::{self, SelectionAdapter},
    state::LayoutOwnerIdentity,
    tree::{
        LayoutSelectionKind, OutlineVersionActivation, OwnedTreeCellAnchor,
        TreeSelectRequest as UiTreeSelectRequest, context_for_selection_kind,
        tree_cell_anchor_for_owner, update_tree_cell_anchor,
    },
};
use boardstudio_web_ui_shared::panels::{PanelSide, select_panel};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

pub(crate) struct CommandToolbarSetup {
    pub align: LayoutAlignState,
    pub on_selection_kind: EventHandler<LayoutSelectionKind>,
    pub on_snap_intent: EventHandler<LayoutSnapIntent>,
    pub column_available: bool,
    pub row_available: bool,
    pub on_show_properties: EventHandler<()>,
}

pub(crate) fn use_selection_kind_handler(
    store: AppStore,
    adapter: &SelectionAdapter,
    layout_state: LayoutWorkspaceState,
    tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    owner: &LayoutOwnerIdentity,
    expected_workspace: Workspace,
) -> EventHandler<LayoutSelectionKind> {
    let runtime = store.runtime();
    let workspace = store.workspace;
    let adapter = adapter.clone();
    let owner = owner.clone();
    let panels = store.panels;
    let mut selection_kind = layout_state.selection_kind();
    use_callback(move |kind: LayoutSelectionKind| {
        if !selection::workspace_owner_is_current(&runtime, workspace, &owner, expected_workspace) {
            return;
        }
        selection_kind.set(kind);
        let model = runtime.model();
        let Some(scope) = owner.scope.as_ref() else {
            tree_cell_anchor.borrow_mut().take();
            return;
        };
        let Some(selected) = adapter
            .selected_context
            .read()
            .clone()
            .filter(|selected| selected.scope == *scope)
        else {
            tree_cell_anchor.borrow_mut().take();
            return;
        };
        if !selection::context_is_current(&model, scope, &selected.context) {
            tree_cell_anchor.borrow_mut().take();
            return;
        }
        let retained = tree_cell_anchor_for_owner(&tree_cell_anchor, &owner);
        let Some(projection) =
            context_for_selection_kind(&model, &selected.context, kind, retained.as_ref())
        else {
            return;
        };
        if !selection::context_is_current(&model, scope, &projection.context) {
            return;
        }
        update_tree_cell_anchor(&tree_cell_anchor, &owner, &model, Some(&projection.context));
        selection::submit_context(
            &runtime,
            &adapter,
            objects::TreeSelectRequest {
                scope: scope.clone(),
                context: projection.context,
                mode: SelectionMode::Replace,
                outline_action: None,
            }
            .into(),
        );
        if selection::workspace_owner_is_current(&runtime, workspace, &owner, expected_workspace) {
            select_panel(panels, Some(PanelSide::Inspector));
        }
    })
}

pub(crate) struct CommandToolbarInputs<'a> {
    pub store: AppStore,
    pub adapter: &'a SelectionAdapter,
    pub layout_state: LayoutWorkspaceState,
    pub tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    pub owner: &'a LayoutOwnerIdentity,
    pub accepted_source: SceneSource,
    pub snapshot: &'a AcceptedSnapshot,
    pub model: &'a ReadModel,
    pub selected_tree_context: Option<objects::ScopedTreeContext>,
    pub properties_available: bool,
    pub expected_workspace: Workspace,
}

pub(crate) fn use_command_toolbar_setup(input: CommandToolbarInputs<'_>) -> CommandToolbarSetup {
    let CommandToolbarInputs {
        store,
        adapter,
        layout_state,
        tree_cell_anchor,
        owner,
        accepted_source,
        snapshot,
        model,
        selected_tree_context,
        properties_available,
        expected_workspace,
    } = input;
    let runtime = store.runtime();
    let workspace = store.workspace;
    let align = use_canvas_align(
        runtime.clone(),
        adapter.selected_context,
        workspace,
        expected_workspace,
    );
    let on_selection_kind = use_selection_kind_handler(
        store,
        adapter,
        layout_state,
        tree_cell_anchor.clone(),
        owner,
        expected_workspace,
    );
    let on_snap_intent = {
        let runtime = runtime.clone();
        let owner = owner.clone();
        let mut snap_settings: Signal<LayoutSnapSettings> = layout_state.snap_settings();
        use_callback(move |intent: LayoutSnapIntent| {
            if !selection::workspace_owner_is_current(
                &runtime,
                workspace,
                &owner,
                expected_workspace,
            ) {
                return;
            }
            let mut settings = snap_settings.read().clone();
            match intent {
                LayoutSnapIntent::Fraction(value)
                    if [0.0, 0.125, 0.25, 0.5, 1.0, -1.0, -0.5, -0.1].contains(&value) =>
                {
                    settings.snap_fraction = value;
                }
                LayoutSnapIntent::GeometrySnap(enabled) => settings.geometry_snap = enabled,
                LayoutSnapIntent::GapSnap(enabled) => settings.gap_snap = enabled,
                LayoutSnapIntent::GapOverride(value) => settings.gap_override = value,
                LayoutSnapIntent::Fraction(_) => return,
            }
            snap_settings.set(settings);
        })
    };
    let retained_toolbar_cell = tree_cell_anchor_for_owner(&tree_cell_anchor, owner);
    let (column_available, row_available) = use_memo(use_reactive(
        (
            &accepted_source,
            &snapshot.token,
            &snapshot.session_epoch,
            &model.active_instance_id,
            &selected_tree_context,
            &retained_toolbar_cell,
        ),
        |(source, token, session_epoch, active_instance_id, selected, retained)| {
            let model = ReadModel {
                accepted: Some(AcceptedSnapshot {
                    token,
                    session_epoch,
                    document: source.document,
                    scene: source.scene,
                }),
                active_board_id: source.board_id,
                active_instance_id,
                ..ReadModel::default()
            };
            let supports = |kind| {
                selected.as_ref().is_some_and(|selected| {
                    context_for_selection_kind(&model, &selected.context, kind, retained.as_ref())
                        .is_some()
                })
            };
            (
                supports(LayoutSelectionKind::Column),
                supports(LayoutSelectionKind::Row),
            )
        },
    ))();
    let on_show_properties = {
        let owner = owner.clone();
        let panels = store.panels;
        use_callback(move |()| {
            if !selection::workspace_owner_is_current(
                &runtime,
                workspace,
                &owner,
                expected_workspace,
            ) || !properties_available
            {
                return;
            }
            select_panel(panels, Some(PanelSide::Inspector));
        })
    };
    CommandToolbarSetup {
        align,
        on_selection_kind,
        on_snap_intent,
        column_available,
        row_available,
        on_show_properties,
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct LayoutDeleteState {
    pub label: Option<&'static str>,
    pub enabled: bool,
    pub on_delete: EventHandler<()>,
}

pub(crate) fn use_layout_delete_action(
    store: AppStore,
    adapter: &SelectionAdapter,
    layout_state: LayoutWorkspaceState,
    model: &ReadModel,
    selected_tree_context: Option<&objects::ScopedTreeContext>,
    expected_workspace: Workspace,
) -> LayoutDeleteState {
    let runtime = store.runtime();
    let workspace = store.workspace;
    let selected_ctx = selected_tree_context.map(|selected| &selected.context);
    let plan = plan_layout_delete(model, selected_ctx);
    let enabled = plan.is_some() && nudge_session_is_ready(model);
    let label = plan.map(|p| p.label);
    let on_delete = {
        let adapter = adapter.clone();
        use_callback(move |()| {
            if workspace() != expected_workspace {
                return;
            }
            let current_model = runtime.model();
            if !nudge_session_is_ready(&current_model) {
                return;
            }
            let Some(scope) = runtime.scope() else {
                return;
            };
            let Some(accepted) = current_model.accepted.as_ref() else {
                return;
            };
            if accepted.session_epoch != scope.session_epoch
                || accepted.document.id != scope.document_id
                || current_model.active_board_id != scope.board_id
                || current_model.active_instance_id != scope.instance_id
            {
                return;
            }
            let current_selected = adapter
                .selected_context
                .read()
                .clone()
                .filter(|selected| selected.scope == scope);
            let expected_ids = current_model.selected_part_ids.clone();
            let expected_context = current_selected
                .as_ref()
                .map(|selected| selected.context.clone());
            if plan_layout_delete(&current_model, expected_context.as_ref()).is_none() {
                return;
            }
            let board_id = scope.board_id.clone();
            let resolver = EditResolver::new("layout-delete", move |accepted| {
                let accepted_model = ReadModel {
                    accepted: Some(accepted.clone()),
                    active_board_id: board_id.clone(),
                    selected_part_ids: expected_ids.clone(),
                    ..ReadModel::default()
                };
                match plan_layout_delete(&accepted_model, expected_context.as_ref()) {
                    Some(plan) => Resolution::submit(plan.targets, plan.operation),
                    None => Resolution::Retire(
                        "The selected item is no longer available to delete.".into(),
                    ),
                }
            });
            match runtime.commit("layout-delete", resolver) {
                Ok(_) => {
                    let mut selected_context = adapter.selected_context;
                    selected_context.set(None);
                    if !runtime.model().selected_part_ids.is_empty() {
                        let _ =
                            runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
                    }
                    let mut transform_tool = layout_state.transform_tool();
                    if transform_tool.peek().is_some() {
                        transform_tool.set(None);
                    }
                    layout_state.clear_assembly_picks();
                }
                Err(message) => runtime.report(message),
            }
        })
    };
    LayoutDeleteState {
        label,
        enabled,
        on_delete,
    }
}

pub(crate) fn layout_owner_is_current(
    runtime: &Runtime,
    workspace: Signal<Workspace>,
    owner: &LayoutOwnerIdentity,
) -> bool {
    selection::workspace_owner_is_current(runtime, workspace, owner, Workspace::Layout)
}

pub(crate) fn tree_select_to_ui(request: objects::TreeSelectRequest) -> UiTreeSelectRequest {
    UiTreeSelectRequest {
        scope: request.scope,
        context: request.context,
        mode: request.mode,
        activate_outline: request
            .outline_action
            .map(|action| OutlineVersionActivation {
                token: action.envelope.token,
                revision: action.envelope.revision,
            }),
    }
}
