use crate::runtime::Runtime;
use boardstudio_application::{ReadModel, Scope, SelectionMode};
use boardstudio_web_layout_core::mirror_links;
use boardstudio_web_ui_shared::dom;
use dioxus::prelude::*;

mod add_matrix_surface;
mod existing_half;
mod keycap_size;
mod layout_align;
mod layout_anchor_pick;
mod layout_rail;
mod layout_rail_chrome;
mod layout_rail_menu;
mod workspace_state;
pub use workspace_state::{
    ComponentInspectorDraftEntry, ComponentInspectorDraftOwner, ComponentInspectorDrafts,
    LayoutWorkspaceState, use_layout_workspace_state,
};
mod layout_toolbar;
pub(crate) use layout_toolbar::close_layout_command_menu;
mod matrix_inspector;
mod matrix_preparation;
mod matrix_preset;
mod matrix_setup;
mod matrix_setup_controller;
mod matrix_setup_fields;
mod matrix_transform;
mod mirrored_pair;
pub use add_matrix_surface::{AddMatrixMode, AddMatrixSurface};
pub use boardstudio_web_layout_core::layout_rail_tool::transform_tools;
pub use boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind;
use boardstudio_web_ui_model::tree;
pub use existing_half::{ExistingHalfController, ExistingHalfSetup, use_existing_half};
pub use keycap_size::{KeySizeControls, KeySizeState, use_key_size};
pub use layout_align::{AlignCommand, AlignReference, LayoutAlignState, use_canvas_align};
pub use layout_anchor_pick::{AnchorPickOwner, LayoutAnchorPickOverlay};
pub use layout_rail::{
    LayoutRailOverlay, LayoutTransformRuntime, LayoutTransformTool, RailTarget, ToolActivation,
    activate_transform_tool, part_world_top_offset,
};
pub use layout_rail_menu::{LayoutTransformActions, LayoutTransformToolbar};
pub(crate) use layout_toolbar::scope_choices as layout_scope_choices;
pub use layout_toolbar::{
    GestureSnapInputs, LayoutCanvasGridStyle, LayoutCommandMenu, LayoutCommandPill,
    LayoutSnapIntent, LayoutSnapSettings, LayoutToolbarConfig, LayoutToolbarParts, TreeCellAnchor,
    context_for_selection_kind, gesture_snap_inputs, layout_canvas_grid_style,
    snap_label as layout_snap_label, use_layout_toolbar_parts,
};
pub use matrix_inspector::{MatrixInspector, MatrixInspectorHandle, use_matrix_inspector};
pub use matrix_preset::{
    MatrixPreset, SwitchOrientation as MatrixSwitchOrientation, matrix_with_preset,
};
pub use matrix_setup::{
    MatrixPlacementInput, MatrixPlacementMove, MatrixPlacementSession, MatrixPlacementSource,
    MatrixSetup, MatrixSetupController, MatrixSetupCreateRequest, MatrixSetupOwner,
    MatrixSetupProjection, use_matrix_placement,
};
pub use matrix_setup_controller::use_matrix_setup;
pub use matrix_transform::{
    DepartureControl, MatrixTransformController, MatrixTransformInspector,
    MatrixTransformInspectorOwner, MatrixTransformProjection, SelectionDeleteControl,
    use_workspace_matrix_transform,
};
pub use mirrored_pair::{
    MirroredPairCanvasOverlay, MirroredPairCreated, MirroredPairMove, MirroredPairSession,
    use_mirrored_pair,
};
pub use tree::{ScopedTreeContext, TreeContext};

#[cfg(test)]
mod test_fixtures {
    use crate::runtime::Runtime;
    use boardstudio_core::model::{Board, ProjectDoc};
    pub use boardstudio_web_catalogue::matrix_setup_operation::test_catalogue::catalogue;
    use std::rc::Rc;

    /// An empty saved document with one board, optionally carrying the
    /// single configured physical instance the setup owners admit.
    pub fn board_document(id: &str, revision: u64, with_instance: bool) -> ProjectDoc {
        let mut document = ProjectDoc::empty(id, id);
        document.revision = revision;
        document.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        if with_instance {
            document.hardware = Some(
                serde_json::from_value(serde_json::json!({"instances":[{
                    "id":"primary", "name":"Primary", "boardId":"board", "half":"single", "role":"standalone", "flipped":false, "constructionLinked":false
                }]})).unwrap(),
            );
        }
        document
    }

    /// Open `board_document` on the headless test Runtime.
    pub fn open_board_document(
        runtime: &Rc<Runtime>,
        id: &str,
        revision: u64,
        with_instance: bool,
    ) {
        let _ = runtime.open_project(board_document(id, revision, with_instance));
    }
}

impl From<TreeSelectRequest> for super::selection::ContextRequest {
    fn from(request: TreeSelectRequest) -> Self {
        Self {
            scope: request.scope,
            context: request.context,
            mode: request.mode,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreeSelectRequest {
    pub scope: Scope,
    pub context: TreeContext,
    pub mode: SelectionMode,
    pub outline_action: Option<super::outline_lifecycle::OutlineAction>,
}

pub use boardstudio_web_ui_model::tree::TreeNudgeRequest;

pub fn resolve_selection(model: &ReadModel, context: &TreeContext) -> Option<Vec<String>> {
    tree::resolve_selection(model, context)
}

pub fn context_for_part(model: &ReadModel, part_id: &str) -> Option<TreeContext> {
    tree::context_for_part(model, part_id)
}

pub fn component_context_for_finding_part(model: &ReadModel, part_id: &str) -> Option<TreeContext> {
    tree::component_context_for_finding_part(model, part_id)
}

pub fn context_for_cell(
    model: &ReadModel,
    matrix_id: &str,
    row: u32,
    column: u32,
) -> Option<TreeContext> {
    tree::context_for_cell(model, matrix_id, row, column)
}

/// The matrix a tree selection belongs to, when it names one. Matrix, row,
/// column, key and component selections all carry their matrix identity.
pub fn matrix_id_for_context(context: &TreeContext) -> Option<&str> {
    match context {
        TreeContext::Matrix { matrix_id }
        | TreeContext::Row { matrix_id, .. }
        | TreeContext::Column { matrix_id, .. }
        | TreeContext::Key { matrix_id, .. } => Some(matrix_id),
        TreeContext::Component {
            matrix_id: Some(matrix_id),
            ..
        } => Some(matrix_id),
        _ => None,
    }
}

pub use boardstudio_web_ui_model::tree::matrix_visible_on_board;

pub fn context_label(model: &ReadModel, context: &TreeContext) -> Option<String> {
    tree::context_label(model, context)
}

/// Keep Space activation on controls from starting canvas pan: native control
/// activation must not become the canvas's Space-pan shortcut.
pub use boardstudio_web_ui_shared::keyboard::stop_space_pan;

fn focus_add_object() {
    if let Some(element) = dom::get_element_by_id("m1-add-object-trigger") {
        dom::focus(&element);
    }
}

/// Publish the selected matrix's placement layout after a tree selection the
/// user just made. Guarded like the selection handler (current session scope
/// plus current context) so a stale row never publishes; runs in event
/// callbacks, never during render.
pub fn publish_layout_target(
    runtime: &Runtime,
    layout_target: Option<Signal<Option<String>>>,
    scope: &Scope,
    context: &TreeContext,
) {
    let Some(mut target) = layout_target else {
        return;
    };
    if runtime.scope().as_ref() != Some(scope) {
        return;
    }
    let model = runtime.model();
    if !super::selection::context_is_current(&model, scope, context) {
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
    if *target.peek() != next {
        target.set(next);
    }
}
