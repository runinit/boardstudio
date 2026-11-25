//! PCB canvas pointer/hit interactions and mounted-module selection handoff.
use crate::pcb_scene::{PcbPartHit, PcbPartPointerDown};
use crate::runtime::Runtime;
use boardstudio_application::{Scope, SelectionMode, SnapshotToken};
use boardstudio_model::model::Position;
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    selection::{self, SelectionAdapter, active_board_scope_matches},
    state::{InstanceSelection, LayoutOwnerIdentity},
    svg_coordinates::coordinates_at,
    tree::{
        LayoutSelectionKind, OwnedTreeCellAnchor, ScopedTreeContext, TreeContext, context_for_part,
        context_for_selection_kind, tree_cell_anchor_for_owner, update_tree_cell_anchor,
    },
};
use boardstudio_web_ui_shared::{
    canvas_surface::{CanvasGestureHost, SceneBounds, SvgRef},
    panels::{PanelSettings, browse_parts_workspace, is_compact_viewport},
};
use dioxus::prelude::*;
use dioxus_web::WebEventExt;
use std::{cell::RefCell, rc::Rc};

pub(super) struct PartHitInput {
    pub store: AppStore,
    pub adapter: SelectionAdapter,
    pub scope: Scope,
    pub token: SnapshotToken,
    pub owner: LayoutOwnerIdentity,
    pub tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    pub selection_kind: Signal<LayoutSelectionKind>,
}

pub(super) fn part_hit(input: PartHitInput) -> EventHandler<PcbPartHit> {
    let PartHitInput {
        store,
        adapter,
        scope,
        token,
        owner,
        tree_cell_anchor,
        selection_kind,
    } = input;
    let runtime = store.runtime();
    let workspace = store.workspace;
    let instance_selection = store.instance_selection;
    use_callback(move |request: PcbPartHit| {
        if workspace() != Workspace::Pcb
            || request.scope != scope
            || request.token != token
            || request.generation != scope.scope_epoch
            || runtime.scope().as_ref() != Some(&scope)
        {
            return;
        }
        let model = runtime.model();
        if !active_board_scope_matches(&model, &scope) || !instance_selection.is_current(&model) {
            return;
        }
        let Some(snapshot) = model
            .accepted
            .as_ref()
            .filter(|snapshot| snapshot.token == request.token)
        else {
            return;
        };
        let Some(board) = snapshot
            .document
            .boards
            .iter()
            .find(|board| board.id == scope.board_id)
        else {
            return;
        };
        if !board.part_ids.contains(&request.part_id)
            || !snapshot
                .document
                .parts
                .iter()
                .any(|part| part.id == request.part_id)
        {
            return;
        }
        let Some(hit_context) = context_for_part(&model, &request.part_id) else {
            return;
        };
        if !selection::context_is_current(&model, &scope, &hit_context) {
            return;
        }
        update_tree_cell_anchor(&tree_cell_anchor, &owner, &model, Some(&hit_context));
        let retained = tree_cell_anchor_for_owner(&tree_cell_anchor, &owner);
        let context =
            context_for_selection_kind(&model, &hit_context, selection_kind(), retained.as_ref())
                .map(|projection| projection.context)
                .unwrap_or(hit_context);
        let mode = if request.range {
            SelectionMode::Range
        } else if request.additive {
            SelectionMode::Toggle
        } else {
            SelectionMode::Replace
        };
        let range_ids = if mode == SelectionMode::Range {
            selection::eligible_live_ids(&model)
                .into_iter()
                .filter(|id| board.part_ids.contains(id))
                .collect()
        } else {
            Vec::new()
        };
        selection::submit_canvas_selection(&runtime, &adapter, &scope, context, mode, range_ids);
    })
}

pub(super) struct PartPointerDownInput<'a> {
    pub store: AppStore,
    pub adapter: SelectionAdapter,
    pub scope: Scope,
    pub svg: SvgRef,
    pub owner: LayoutOwnerIdentity,
    pub accepted_token: SnapshotToken,
    pub accepted_revision: u64,
    pub tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    pub gesture_host: CanvasGestureHost,
    pub bounds: &'a SceneBounds,
    pub selection_kind: Signal<LayoutSelectionKind>,
}

pub(super) fn part_pointer_down(
    input: PartPointerDownInput<'_>,
) -> EventHandler<PcbPartPointerDown> {
    let PartPointerDownInput {
        store,
        adapter,
        scope,
        svg,
        owner,
        accepted_token,
        accepted_revision,
        tree_cell_anchor,
        gesture_host,
        bounds,
        selection_kind,
    } = input;
    let runtime = store.runtime();
    let workspace = store.workspace;
    let instance_selection = store.instance_selection;
    let generation = scope.scope_epoch;
    let (view_x, view_y, width, height) =
        (bounds.view_x, bounds.view_y, bounds.width, bounds.height);
    use_callback(move |request: PcbPartPointerDown| {
        if request.scope != scope
            || request.token != accepted_token
            || request.generation != generation
            || !selection::workspace_owner_is_current(&runtime, workspace, &owner, Workspace::Pcb)
            || !instance_selection.is_current(&runtime.model())
            || (gesture_host.is_busy)()
            || runtime.model().gesture.is_some()
        {
            return;
        }
        let Some(origin) = coordinates_at(
            &svg,
            request.client_x,
            request.client_y,
            view_x,
            view_y,
            width,
            height,
        ) else {
            return;
        };
        let client = (f64::from(request.client_x), f64::from(request.client_y));
        if (gesture_host.space_down)() {
            (gesture_host.begin_pan)(
                request.pointer_id as i32,
                client,
                scope.clone(),
                generation,
                runtime.with_model(|model| model.camera.center),
                &svg,
            );
            return;
        }
        let model = runtime.model();
        let Some(board) = model.accepted.as_ref().and_then(|snapshot| {
            snapshot
                .document
                .boards
                .iter()
                .find(|board| board.id == scope.board_id)
        }) else {
            return;
        };
        if !board.part_ids.contains(&request.part_id) {
            return;
        }
        let Some(hit_context) = context_for_part(&model, &request.part_id) else {
            return;
        };
        if !selection::context_is_current(&model, &scope, &hit_context) {
            return;
        }
        update_tree_cell_anchor(&tree_cell_anchor, &owner, &model, Some(&hit_context));
        let retained = tree_cell_anchor_for_owner(&tree_cell_anchor, &owner);
        let projection =
            context_for_selection_kind(&model, &hit_context, selection_kind(), retained.as_ref());
        let context = projection
            .as_ref()
            .map(|projection| projection.context.clone())
            .unwrap_or(hit_context);
        let mode = if request.range {
            SelectionMode::Range
        } else if request.additive {
            SelectionMode::Toggle
        } else {
            SelectionMode::Replace
        };
        let range_ids = if mode == SelectionMode::Range {
            selection::eligible_live_ids(&model)
                .into_iter()
                .filter(|id| board.part_ids.contains(id))
                .collect()
        } else {
            Vec::new()
        };
        if !model.selected_part_ids.contains(&request.part_id)
            || mode != SelectionMode::Replace
            || projection
                .as_ref()
                .is_some_and(|projection| projection.part_ids != model.selected_part_ids)
        {
            selection::submit_canvas_selection(
                &runtime,
                &adapter,
                &scope,
                context.clone(),
                mode,
                range_ids,
            );
        } else {
            let mut selected_context = adapter.selected_context;
            selected_context.set(Some(ScopedTreeContext {
                scope: scope.clone(),
                context: context.clone(),
            }));
        }
        // Modified hits change selection only, matching the reference.
        if mode != SelectionMode::Replace {
            return;
        }
        if runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        let current = runtime.model();
        let Some(current_snapshot) = current.accepted.as_ref() else {
            return;
        };
        if current_snapshot.token != request.token
            || current_snapshot.document.revision != accepted_revision
            || !current.selected_part_ids.contains(&request.part_id)
        {
            return;
        }
        let positions: Vec<_> = current_snapshot
            .document
            .parts
            .iter()
            .filter(|part| {
                current.selected_part_ids.contains(&part.id)
                    && board.part_ids.contains(&part.id)
                    && part.locked != Some(true)
            })
            .map(|part| Position {
                id: part.id.clone(),
                at: part.pose.at,
            })
            .collect();
        if positions.is_empty()
            || positions.len() != current.selected_part_ids.len()
            || current.lifecycle != boardstudio_application::Lifecycle::Ready
            || !matches!(
                current.durability,
                boardstudio_application::Durability::Saved { revision }
                    | boardstudio_application::Durability::Saving { revision }
                    if revision == current_snapshot.document.revision
            )
            || current.display_preview.is_some()
            || current.gesture.is_some()
        {
            return;
        }
        (gesture_host.begin_part_drag)(
            request.pointer_id as i32,
            (f64::from(request.client_x), f64::from(request.client_y)),
            scope.clone(),
            generation,
            origin,
            positions,
            &svg,
        );
    })
}

pub(super) fn empty_hit(
    store: AppStore,
    adapter: SelectionAdapter,
    scope: Scope,
    token: SnapshotToken,
    gesture_host: CanvasGestureHost,
) -> EventHandler<PointerEvent> {
    let runtime = store.runtime();
    let workspace = store.workspace;
    let instance_selection = store.instance_selection;
    use_callback(move |event: PointerEvent| {
        let Some(pointer) = event.data().try_as_web_event() else {
            return;
        };
        if pointer.button() != 0
            || (gesture_host.is_busy)()
            || (gesture_host.space_down)()
            || workspace() != Workspace::Pcb
            || runtime.scope().as_ref() != Some(&scope)
        {
            return;
        }
        let model = runtime.model();
        if !active_board_scope_matches(&model, &scope) || !instance_selection.is_current(&model) {
            return;
        }
        let Some(snapshot) = model
            .accepted
            .as_ref()
            .filter(|snapshot| snapshot.token == token)
        else {
            return;
        };
        if !snapshot
            .document
            .boards
            .iter()
            .any(|board| board.id == scope.board_id)
        {
            return;
        }
        selection::clear_selection(&runtime, &adapter);
    })
}

pub(super) struct MountedModuleSelectInput {
    pub runtime: Rc<Runtime>,
    pub adapter: SelectionAdapter,
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub inspect_open: Signal<bool>,
    pub workspace: Signal<Workspace>,
    pub instance_selection: InstanceSelection,
    pub objects_open: Signal<bool>,
    pub objects_panel_settings: Signal<PanelSettings>,
    pub on_open_module_in_parts: Option<EventHandler<(Scope, String)>>,
    pub fallback_select_module: EventHandler<String>,
}

pub(super) fn mounted_module_select_handler(
    input: MountedModuleSelectInput,
) -> EventHandler<String> {
    let MountedModuleSelectInput {
        runtime,
        adapter,
        scope,
        token,
        revision,
        inspect_open,
        workspace,
        instance_selection,
        objects_open,
        objects_panel_settings,
        on_open_module_in_parts,
        fallback_select_module,
    } = input;
    let mut adapter = adapter;
    let mut inspect_open = inspect_open;
    use_callback(move |module_id: String| {
        let Some(open_in_parts) = on_open_module_in_parts else {
            fallback_select_module.call(module_id);
            return;
        };
        if !matches!(workspace(), Workspace::Pcb | Workspace::Layout)
            || runtime.scope().as_ref() != Some(&scope)
        {
            return;
        }
        let model = runtime.model();
        if !active_board_scope_matches(&model, &scope) || !instance_selection.is_current(&model) {
            return;
        }
        let Some(accepted) = model
            .accepted
            .as_ref()
            .filter(|snapshot| snapshot.token == token && snapshot.document.revision == revision)
        else {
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
        open_in_parts.call((scope.clone(), module_definition_id));
        browse_parts_workspace(
            workspace,
            objects_open,
            objects_panel_settings,
            is_compact_viewport(),
        );
        inspect_open.set(true);
    })
}
