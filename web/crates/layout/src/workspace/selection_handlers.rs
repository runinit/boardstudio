use crate::objects;
use crate::runtime::Runtime;
use crate::workspace::canvas::SceneSource;
use boardstudio_application::{AcceptedSnapshot, ReadModel, SelectionMode};
use boardstudio_web_ui_model::{
    Workspace,
    selection::{self, SelectionAdapter},
    state::LayoutOwnerIdentity,
    tree::{
        LayoutSelectionKind, OutlineVersionActivation, OwnedTreeCellAnchor,
        TreeSelectRequest as UiTreeSelectRequest, context_for_selection_kind,
        tree_cell_anchor_for_owner, update_tree_cell_anchor,
    },
};
use boardstudio_web_ui_shared::panels::{PanelSettings, pin_inspector_on_desktop};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
pub(crate) struct SelectionKindInput {
    pub runtime: Rc<Runtime>,
    pub adapter: SelectionAdapter,
    pub owner: LayoutOwnerIdentity,
    pub tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    pub objects_open: Signal<bool>,
    pub inspect_open: Signal<bool>,
    pub selection_kind: Signal<LayoutSelectionKind>,
    pub workspace: Signal<Workspace>,
    pub inspector_panel_settings: Signal<PanelSettings>,
}

pub(crate) fn on_selection_kind_handler(
    input: SelectionKindInput,
    expected_workspace: Workspace,
) -> EventHandler<LayoutSelectionKind> {
    let SelectionKindInput {
        runtime,
        adapter,
        owner,
        tree_cell_anchor,
        objects_open,
        inspect_open,
        selection_kind,
        workspace,
        inspector_panel_settings,
    } = input;
    let mut objects_open = objects_open;
    let mut inspect_open = inspect_open;
    let mut selection_kind = selection_kind;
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
            pin_inspector_on_desktop(inspector_panel_settings);
            objects_open.set(false);
            inspect_open.set(true);
        }
    })
}

pub(crate) fn on_snap_intent_handler(
    runtime: Rc<Runtime>,
    owner: LayoutOwnerIdentity,
    snap_settings: Signal<objects::LayoutSnapSettings>,
    workspace: Signal<Workspace>,
    expected_workspace: Workspace,
) -> EventHandler<objects::LayoutSnapIntent> {
    let mut snap_settings = snap_settings;
    use_callback(move |intent: objects::LayoutSnapIntent| {
        if !selection::workspace_owner_is_current(&runtime, workspace, &owner, expected_workspace) {
            return;
        }
        let mut settings = snap_settings.read().clone();
        match intent {
            objects::LayoutSnapIntent::Fraction(value)
                if [0.0, 0.125, 0.25, 0.5, 1.0, -1.0, -0.5, -0.1].contains(&value) =>
            {
                settings.snap_fraction = value;
            }
            objects::LayoutSnapIntent::GeometrySnap(enabled) => {
                settings.geometry_snap = enabled;
            }
            objects::LayoutSnapIntent::GapSnap(enabled) => {
                settings.gap_snap = enabled;
            }
            objects::LayoutSnapIntent::GapOverride(value) => {
                settings.gap_override = value;
            }
            objects::LayoutSnapIntent::Fraction(_) => return,
        }
        snap_settings.set(settings);
    })
}

pub(crate) fn use_toolbar_selection_availability(
    tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    layout_owner: LayoutOwnerIdentity,
    accepted_canvas_source: SceneSource,
    snapshot: &AcceptedSnapshot,
    model: &ReadModel,
    selected_tree_context: Option<objects::ScopedTreeContext>,
    active_workspace: Option<Workspace>,
) -> (bool, bool) {
    let retained_toolbar_cell = tree_cell_anchor_for_owner(&tree_cell_anchor, &layout_owner);
    use_memo(use_reactive(
        (
            &accepted_canvas_source,
            &snapshot.token,
            &snapshot.session_epoch,
            &model.active_instance_id,
            &selected_tree_context,
            &retained_toolbar_cell,
            &active_workspace,
        ),
        |(source, token, session_epoch, active_instance_id, selected, retained, workspace)| {
            if !matches!(workspace, Some(Workspace::Layout | Workspace::Pcb)) {
                return (false, false);
            }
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
    ))()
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
