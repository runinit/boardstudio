//! PCB canvas pointer/hit interactions.
use crate::pcb_scene::{PcbPartHit, PcbPartPointerDown};
use boardstudio_application::{ReadModel, Scope, SelectionMode, SnapshotToken};
use boardstudio_model::model::{Board, Position};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    selection::{self, SelectionAdapter, active_board_scope_matches},
    state::LayoutOwnerIdentity,
    svg_coordinates::coordinates_at,
    tree::{
        LayoutSelectionKind, LayoutSelectionProjection, OwnedTreeCellAnchor, ScopedTreeContext,
        TreeContext, context_for_part, context_for_selection_kind, tree_cell_anchor_for_owner,
        update_tree_cell_anchor,
    },
};
use boardstudio_web_ui_shared::canvas_surface::{
    CanvasGestureHost, SceneBounds, SvgRef, camera_view_rect,
};
use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

struct ResolvedPcbSelection {
    context: TreeContext,
    projection: Option<LayoutSelectionProjection>,
    mode: SelectionMode,
    range_ids: Vec<String>,
}

struct PcbSelectionContext<'a> {
    model: &'a ReadModel,
    board: &'a Board,
    scope: &'a Scope,
    owner: &'a LayoutOwnerIdentity,
    tree_cell_anchor: &'a Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    selection_kind: LayoutSelectionKind,
}

fn resolve_pcb_part_selection(
    ctx: &PcbSelectionContext<'_>,
    part_id: &str,
    range: bool,
    additive: bool,
) -> Option<ResolvedPcbSelection> {
    let PcbSelectionContext {
        model,
        board,
        scope,
        owner,
        tree_cell_anchor,
        selection_kind,
    } = *ctx;
    if !board.part_ids.contains(&part_id.to_owned()) {
        return None;
    }
    let hit_context = context_for_part(model, part_id)?;
    if !selection::context_is_current(model, scope, &hit_context) {
        return None;
    }
    update_tree_cell_anchor(tree_cell_anchor, owner, model, Some(&hit_context));
    let retained = tree_cell_anchor_for_owner(tree_cell_anchor, owner);
    let projection =
        context_for_selection_kind(model, &hit_context, selection_kind, retained.as_ref());
    let context = projection
        .as_ref()
        .map(|p| p.context.clone())
        .unwrap_or(hit_context);
    let mode = if range {
        SelectionMode::Range
    } else if additive {
        SelectionMode::Toggle
    } else {
        SelectionMode::Replace
    };
    let range_ids = if mode == SelectionMode::Range {
        selection::eligible_live_ids(model)
            .into_iter()
            .filter(|id| board.part_ids.contains(id))
            .collect()
    } else {
        Vec::new()
    };
    Some(ResolvedPcbSelection {
        context,
        projection,
        mode,
        range_ids,
    })
}

fn live_pcb_model(
    store: AppStore,
    scope: &Scope,
    token: SnapshotToken,
) -> Option<(ReadModel, boardstudio_application::AcceptedSnapshot)> {
    let runtime = store.runtime();
    if (store.workspace)() != Workspace::Pcb || runtime.scope().as_ref() != Some(scope) {
        return None;
    }
    let model = runtime.model();
    if !active_board_scope_matches(&model, scope) || !store.instance_selection.is_current(&model) {
        return None;
    }
    let snapshot = model
        .accepted
        .clone()
        .filter(|s| s.token == token && s.document.boards.iter().any(|b| b.id == scope.board_id))?;
    Some((model, snapshot))
}

pub(super) fn part_hit(
    store: AppStore,
    adapter: SelectionAdapter,
    scope: Scope,
    token: SnapshotToken,
    owner: LayoutOwnerIdentity,
    tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    selection_kind: Signal<LayoutSelectionKind>,
) -> EventHandler<PcbPartHit> {
    let runtime = store.runtime();
    use_callback(move |request: PcbPartHit| {
        if request.scope != scope
            || request.token != token
            || request.generation != scope.scope_epoch
        {
            return;
        }
        let Some((model, snapshot)) = live_pcb_model(store, &scope, request.token) else {
            return;
        };
        let Some(board) = snapshot
            .document
            .boards
            .iter()
            .find(|b| b.id == scope.board_id)
        else {
            return;
        };
        if !snapshot
            .document
            .parts
            .iter()
            .any(|part| part.id == request.part_id)
        {
            return;
        }
        let Some(resolved) = resolve_pcb_part_selection(
            &PcbSelectionContext {
                model: &model,
                board,
                scope: &scope,
                owner: &owner,
                tree_cell_anchor: &tree_cell_anchor,
                selection_kind: selection_kind(),
            },
            &request.part_id,
            request.range,
            request.additive,
        ) else {
            return;
        };
        selection::submit_canvas_selection(
            &runtime,
            &adapter,
            &scope,
            resolved.context,
            resolved.mode,
            resolved.range_ids,
        );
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
    let world_bounds = bounds.bounds;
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
        let borrowed = svg.borrow();
        let element = borrowed
            .as_ref()
            .map(|surface| boardstudio_web_host::dom::Element::from(surface.clone()));
        let (view_x, view_y, width, height) =
            camera_view_rect(world_bounds, &runtime.with_model(|model| model.camera));
        let Some(origin) = coordinates_at(
            element.as_ref(),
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
        if (gesture_host.pan_armed)() {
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
        let Some(resolved) = resolve_pcb_part_selection(
            &PcbSelectionContext {
                model: &model,
                board,
                scope: &scope,
                owner: &owner,
                tree_cell_anchor: &tree_cell_anchor,
                selection_kind: selection_kind(),
            },
            &request.part_id,
            request.range,
            request.additive,
        ) else {
            return;
        };
        if !model.selected_part_ids.contains(&request.part_id)
            || resolved.mode != SelectionMode::Replace
            || resolved
                .projection
                .as_ref()
                .is_some_and(|projection| projection.part_ids != model.selected_part_ids)
        {
            selection::submit_canvas_selection(
                &runtime,
                &adapter,
                &scope,
                resolved.context,
                resolved.mode,
                resolved.range_ids,
            );
        } else {
            let mut selected_context = adapter.selected_context;
            selected_context.set(Some(ScopedTreeContext {
                scope: scope.clone(),
                context: resolved.context,
            }));
        }
        // Modified hits change selection only, matching the reference.
        if resolved.mode != SelectionMode::Replace {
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
    use_callback(move |event: PointerEvent| {
        if event.trigger_button() != Some(MouseButton::Primary)
            || (gesture_host.is_busy)()
            || (gesture_host.pan_armed)()
        {
            return;
        }
        if live_pcb_model(store, &scope, token).is_some() {
            selection::clear_selection(&runtime, &adapter);
        }
    })
}
