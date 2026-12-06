//! Matrix inspector, transform, setup, placement, and mirrored-pair controller setup.

use crate::objects::{
    self, MatrixInspectorHandle, MatrixPlacementInput, MatrixPlacementSession,
    MatrixSetupController, MatrixTransformController, MirroredPairCreated, MirroredPairSession,
    ScopedTreeContext, TreeContext,
};
use boardstudio_application::{Durability, Lifecycle, SelectionMode};
use boardstudio_web_ui_model::{
    Workspace, parts_state::PartsAssemblyOrientation, selection::SelectionAdapter,
};
use boardstudio_web_ui_shared::panels::{PanelSide, select_panel};
use dioxus::prelude::*;
use std::rc::Rc;

use super::contexts::HostContexts;

pub(super) struct MatrixControllers {
    pub matrix_inspector: MatrixInspectorHandle,
    pub matrix_transform_inspector: MatrixTransformController,
    pub matrix_setup: MatrixSetupController,
    pub matrix_placement: MatrixPlacementSession,
    pub mirrored_pair: MirroredPairSession,
    pub pair_created_selection: Signal<Option<MirroredPairCreated>>,
}

pub(super) fn use_matrix_controllers(host: &HostContexts) -> MatrixControllers {
    let runtime = &host.runtime;
    let adapter = &host.adapter;
    let workspace = host.store.workspace;
    let panels = host.store.panels;
    let layout_state = host.layout_state;

    let matrix_inspector = objects::use_matrix_inspector(runtime.clone(), adapter.selected_context);
    let matrix_transform_inspector = objects::use_workspace_matrix_transform(
        runtime.clone(),
        adapter.selected_context,
        layout_state.splay_affect(),
    );
    let mut matrix_setup = objects::use_matrix_setup(
        runtime.clone(),
        adapter.selected_context,
        adapter.anchor_scope,
        workspace,
    );

    let matrix_placement = objects::use_matrix_placement(
        runtime.clone(),
        MatrixPlacementInput {
            selected_context: adapter.selected_context,
            anchor_scope: adapter.anchor_scope,
            workspace,
            assembly_orientation: PartsAssemblyOrientation(host.parts_assembly_orientation),
        },
    );
    let pair_created_selection = layout_state.pair_created_selection();
    let on_mirrored_pair_created = use_callback({
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        move |created: MirroredPairCreated| {
            try_select_mirrored_pair(
                &runtime,
                workspace,
                panels,
                adapter.clone(),
                pair_created_selection,
                created,
            );
        }
    });
    let mut mirrored_pair =
        objects::use_mirrored_pair(runtime.clone(), workspace, on_mirrored_pair_created);
    if mirrored_pair.owns_canvas {
        matrix_setup.can_open = false;
    }
    if matrix_setup.projection.is_some() {
        mirrored_pair.can_open = false;
    }
    if host.interaction.current().is_some() {
        matrix_setup.can_open = false;
    }

    MatrixControllers {
        matrix_inspector,
        matrix_transform_inspector,
        matrix_setup,
        matrix_placement,
        mirrored_pair,
        pair_created_selection,
    }
}

fn try_select_mirrored_pair(
    runtime: &Rc<crate::runtime::Runtime>,
    workspace: Signal<Workspace>,
    panels: boardstudio_web_ui_model::state::CompactPanelState,
    mut adapter: SelectionAdapter,
    mut pair_created_selection: Signal<Option<MirroredPairCreated>>,
    created: MirroredPairCreated,
) {
    let current_scope = runtime.scope();
    if workspace() != Workspace::Layout
        || current_scope.as_ref() != Some(&created.owner.scope)
        || created.scope != created.owner.scope
    {
        return;
    }
    let model = runtime.model();
    let Some(snapshot) = model.accepted.as_ref() else {
        return;
    };
    if snapshot.token != created.result_token
        || snapshot.document.revision != created.result_revision
        || snapshot.token == created.owner.snapshot_token
        || snapshot.document.revision <= created.owner.revision
        || snapshot.document.id != created.owner.scope.document_id
        || snapshot.session_epoch != created.owner.scope.session_epoch
        || model.active_board_id != created.owner.board_id
        || model.active_instance_id != created.owner.scope.instance_id
        || model.lifecycle != Lifecycle::Ready
        || !matches!(
            model.durability,
            Durability::Saved { revision } | Durability::Saving { revision }
                if revision == created.result_revision
        )
        || !snapshot
            .document
            .matrices
            .iter()
            .any(|m| m.id == created.left_matrix_id)
        || !snapshot
            .document
            .matrices
            .iter()
            .any(|m| m.id == created.right_matrix_id)
        || !snapshot
            .document
            .layouts
            .iter()
            .any(|l| l.id == created.left_layout_id)
        || !snapshot
            .document
            .layouts
            .iter()
            .any(|l| l.id == created.right_layout_id)
    {
        return;
    }
    let context = TreeContext::Matrix {
        matrix_id: created.left_matrix_id.clone(),
    };
    let Some(part_ids) =
        objects::resolve_selection(&model, &context).filter(|part_ids| !part_ids.is_empty())
    else {
        return;
    };
    adapter.selected_context.set(Some(ScopedTreeContext {
        scope: created.scope.clone(),
        context,
    }));
    adapter.anchor_scope.set(None);
    let _ = runtime.select_parts(part_ids, Vec::new(), SelectionMode::Replace);
    pair_created_selection.set(Some(created));
    select_panel(panels, Some(PanelSide::Inspector));
}
