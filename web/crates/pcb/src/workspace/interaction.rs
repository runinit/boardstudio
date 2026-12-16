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
        LayoutSelectionKind, OwnedTreeCellAnchor, ScopedTreeContext, SelectionSource,
        tree_cell_anchor_for_owner,
    },
};
use boardstudio_web_ui_shared::canvas_surface::{CanvasGestureHost, SvgRef, camera_view_rect};
use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

impl PartInteractions {
    fn select<'a>(
        &self,
        hit: &PcbPartHit,
        model: &'a ReadModel,
        pointer_down: bool,
    ) -> Option<(&'a Board, SelectionMode)> {
        let document = &model.accepted.as_ref()?.document;
        let board = document
            .boards
            .iter()
            .find(|b| b.id == hit.scope.board_id)?;
        if !pointer_down && !document.parts.iter().any(|part| part.id == hit.part_id) {
            return None;
        }
        if !board.part_ids.contains(&hit.part_id) {
            return None;
        }
        let source = SelectionSource::for_scope(model, &hit.scope)?;
        let hit_context = source.part(&hit.part_id)?;
        source.geometry_for(&hit_context)?;
        source.update_tree_cell_anchor(&self.tree_cell_anchor, &self.owner, model, &hit_context);
        let retained = tree_cell_anchor_for_owner(&self.tree_cell_anchor, &self.owner);
        let mode = if hit.range {
            SelectionMode::Range
        } else if hit.additive {
            SelectionMode::Toggle
        } else {
            SelectionMode::Replace
        };
        let projection =
            source.project_kind(&hit_context, (self.selection_kind)(), retained.as_ref());
        let preserve = pointer_down
            && mode == SelectionMode::Replace
            && model.selected_part_ids.contains(&hit.part_id)
            && projection
                .as_ref()
                .is_none_or(|p| p.part_ids == model.selected_part_ids);
        let context = projection.map_or(hit_context, |p| p.context);
        if preserve {
            let mut selected_context = self.adapter.selected_context;
            selected_context.set(Some(ScopedTreeContext {
                scope: hit.scope.clone(),
                context,
            }));
            return Some((board, mode));
        }
        let range_ids = if mode == SelectionMode::Range {
            source
                .eligible_ids()
                .into_iter()
                .filter(|id| board.part_ids.contains(id))
                .collect()
        } else {
            Vec::new()
        };
        selection::submit_canvas_selection(
            &self.store.runtime(),
            &self.adapter,
            &hit.scope,
            context,
            mode,
            range_ids,
        );
        Some((board, mode))
    }
}

fn live_pcb_model(store: AppStore, scope: &Scope, token: SnapshotToken) -> Option<ReadModel> {
    let runtime = store.runtime();
    if (store.workspace)() != Workspace::Pcb || runtime.scope().as_ref() != Some(scope) {
        return None;
    }
    let model = runtime.model();
    if !active_board_scope_matches(&model, scope) || !store.instance_selection.is_current(&model) {
        return None;
    }
    model
        .accepted
        .as_ref()
        .filter(|s| s.token == token && s.document.boards.iter().any(|b| b.id == scope.board_id))?;
    Some(model)
}

pub(super) struct PartInteractions {
    pub store: AppStore,
    pub adapter: SelectionAdapter,
    pub scope: Scope,
    pub svg: SvgRef,
    pub owner: LayoutOwnerIdentity,
    pub accepted_token: SnapshotToken,
    pub accepted_revision: u64,
    pub tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    pub gesture_host: CanvasGestureHost,
    pub bounds: (f64, f64, f64, f64),
    pub selection_kind: Signal<LayoutSelectionKind>,
}

pub(super) fn part_handlers(
    input: PartInteractions,
) -> (EventHandler<PcbPartHit>, EventHandler<PcbPartPointerDown>) {
    let input = Rc::new(input);
    let click = input.clone();
    let on_hit = use_callback(move |hit: PcbPartHit| {
        if hit.scope != click.scope || hit.token != click.accepted_token {
            return;
        }
        let Some(model) = live_pcb_model(click.store, &hit.scope, hit.token) else {
            return;
        };
        click.select(&hit, &model, false);
    });
    let runtime = input.store.runtime();
    let workspace = input.store.workspace;
    let instance_selection = input.store.instance_selection;
    let on_down = use_callback(move |request: PcbPartPointerDown| {
        let PartInteractions {
            scope,
            svg,
            owner,
            gesture_host,
            ..
        } = input.as_ref();
        let generation = scope.scope_epoch;
        let hit = &request.hit;
        if &hit.scope != scope
            || hit.token != input.accepted_token
            || !selection::workspace_owner_is_current(&runtime, workspace, owner, Workspace::Pcb)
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
            camera_view_rect(input.bounds, &runtime.with_model(|model| model.camera));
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
                svg,
            );
            return;
        }
        let model = runtime.model();
        // Modified hits change selection only.
        let Some((board, SelectionMode::Replace)) = input.select(hit, &model, true) else {
            return;
        };
        if runtime.scope().as_ref() != Some(scope) {
            return;
        }
        let current = runtime.model();
        let Some(current_snapshot) = current.accepted.as_ref() else {
            return;
        };
        if current_snapshot.token != hit.token
            || current_snapshot.document.revision != input.accepted_revision
            || !current.selected_part_ids.contains(&hit.part_id)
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
            client,
            scope.clone(),
            generation,
            origin,
            positions,
            svg,
        );
    });
    (on_hit, on_down)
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
