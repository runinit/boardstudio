use crate::objects::{
    self, LayoutAlignState, LayoutSnapIntent, LayoutSnapSettings, LayoutWorkspaceState,
    use_canvas_align,
};
use crate::runtime::Runtime;
use crate::workspace::canvas::SceneSource;
use boardstudio_application::{AcceptedSnapshot, ReadModel, SelectionMode};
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
use boardstudio_web_ui_shared::panels::{WorkspacePanelSettings, pin_inspector_on_desktop};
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn use_selection_kind_handler(
    store: AppStore,
    adapter: &SelectionAdapter,
    panels: &WorkspacePanelSettings,
    layout_state: LayoutWorkspaceState,
    tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    owner: &LayoutOwnerIdentity,
    expected_workspace: Workspace,
) -> EventHandler<LayoutSelectionKind> {
    let runtime = store.runtime();
    let workspace = store.workspace;
    let adapter = adapter.clone();
    let owner = owner.clone();
    let mut objects_open = store.panels.objects_open;
    let mut inspect_open = store.panels.inspector_open;
    let mut selection_kind = layout_state.selection_kind();
    let inspector_settings = panels.inspector;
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
            pin_inspector_on_desktop(inspector_settings);
            objects_open.set(false);
            inspect_open.set(true);
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn use_command_toolbar_setup(
    store: AppStore,
    adapter: &SelectionAdapter,
    panels: &WorkspacePanelSettings,
    layout_state: LayoutWorkspaceState,
    tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    owner: &LayoutOwnerIdentity,
    accepted_source: SceneSource,
    snapshot: &AcceptedSnapshot,
    model: &ReadModel,
    selected_tree_context: Option<objects::ScopedTreeContext>,
    properties_available: bool,
    expected_workspace: Workspace,
) -> CommandToolbarSetup {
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
        panels,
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
        let mut objects_open = store.panels.objects_open;
        let mut inspect_open = store.panels.inspector_open;
        let inspector_settings = panels.inspector;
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
            pin_inspector_on_desktop(inspector_settings);
            objects_open.set(false);
            inspect_open.set(true);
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
