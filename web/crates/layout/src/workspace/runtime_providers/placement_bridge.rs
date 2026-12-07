//! Outline state, part placement, gesture host, cancel wiring, and cross-workspace bridge.

use crate::canvas_interaction::CanvasMode;
use crate::objects::MatrixPlacementSource;
use crate::outline::{self, OutlineInspectorData, OutlineUiState};
use crate::part_placement::{self, PartPlacementHost, PartPlacementSession, canvas_world_center};
use crate::workspace::canvas_adapter::{CanvasGestureHostInput, make_canvas_gesture_host};
use crate::workspace::input::focus_workbench_if_body;
use boardstudio_application::SelectionMode;
use boardstudio_web_catalogue::bundled as catalogue_bundled;
use boardstudio_web_ui_model::{Workspace, handoffs::LayoutPlacementBridge};
use boardstudio_web_ui_shared::{dom, panels::select_panel};
use dioxus::prelude::*;
use std::{collections::HashSet, rc::Rc};

use super::contexts::{HostContexts, use_layout_transient_highlights};
use super::matrix_controllers::MatrixControllers;
use super::{board_visible_parts, visible_positions};

pub(super) struct PlacementAndOutline {
    pub outline_ui: OutlineUiState,
    pub outline_inspector: Option<OutlineInspectorData>,
    pub layout_target: Signal<Option<String>>,
    pub part_placement: PartPlacementSession,
    pub placement_bridge: LayoutPlacementBridge,
    pub matrix_count: usize,
}

pub(super) fn use_placement_and_bridge(
    host: &HostContexts,
    matrices: &MatrixControllers,
) -> PlacementAndOutline {
    let store = host.store;
    let runtime = &host.runtime;
    let adapter = &host.adapter;
    let workspace = store.workspace;
    let panels = store.panels;
    let layout_state = host.layout_state;
    let interaction = host.interaction;

    let outline_ui = outline::use_outline_state(runtime, adapter.selected_context, workspace);
    let outline_inspector = outline::project_outline_inspector(
        runtime,
        outline_ui,
        adapter.selected_context,
        workspace,
    );
    let layout_target: Signal<Option<String>> = use_signal(|| None);

    let model = Rc::new(runtime.model());
    let resolved_document = store
        .resolved_document
        .read()
        .as_ref()
        .map(|doc| doc.0.clone());
    let live_snapshot = store.accepted_snapshot();
    let matrix_count = if host.active_workspace == Workspace::Layout {
        live_snapshot.as_ref().map_or(0, |snap| {
            let document = resolved_document.as_ref().unwrap_or(&snap.document);
            let board_part_ids: HashSet<&str> = document
                .boards
                .iter()
                .find(|board| board.id == model.active_board_id)
                .into_iter()
                .flat_map(|board| board.part_ids.iter().map(String::as_str))
                .collect();
            boardstudio_web_ui_model::tree::visible_matrices(
                document,
                &model.active_board_id,
                &board_part_ids,
            )
            .len()
        })
    } else {
        0
    };
    let canvas_center = Rc::new({
        let runtime = runtime.clone();
        let svg = host.svg.as_ref().map(|slot| slot.0.clone());
        move || {
            let model = runtime.model();
            let center = model.camera.center;
            let Some(snap) = model
                .accepted
                .as_ref()
                .filter(|_| *workspace.peek() == Workspace::Layout)
            else {
                return center;
            };
            let resolved = store.resolved_document.peek();
            let document = resolved.as_ref().map_or(&snap.document, |doc| &doc.0);
            let raw_bounds = boardstudio_web_ui_shared::layout_camera::layout_canvas_bounds(
                document,
                &snap.scene,
                &model.active_board_id,
            )
            .or_else(|| visible_positions(&board_visible_parts(document, &model.active_board_id)))
            .unwrap_or((-50.0, 50.0, -50.0, 50.0));
            let surface = svg
                .as_ref()
                .and_then(|s| {
                    s.borrow().as_ref().and_then(|el| {
                        dom::client_rect(&dom::Element::from(el.clone())).map(|(_, _, w, h)| (w, h))
                    })
                })
                .unwrap_or((1.0, 1.0));
            let (min_x, max_x, min_y, max_y) =
                boardstudio_web_ui_shared::layout_camera::aspect_bounds(raw_bounds, surface);
            canvas_world_center(min_x, max_x, min_y, max_y, center)
        }
    });
    let part_placement = part_placement::use_part_placement(PartPlacementHost {
        runtime: runtime.clone(),
        load_definition: Rc::new(|document, definition_id| {
            Box::pin(async move {
                catalogue_bundled::load_component_definition(&document, &definition_id).await
            })
        }),
        workspace,
        adapter: adapter.clone(),
        layout_selection_kind: layout_state.selection_kind(),
        guide_preferences: host.guide_preferences,
        parts_query: host.parts_query,
        parts_selection: host.parts_selection,
        snap_settings: layout_state.snap_settings(),
        layout_target,
        canvas_center,
        panels,
    });

    let gesture_host = make_canvas_gesture_host(CanvasGestureHostInput {
        store,
        adapter: adapter.clone(),
        interaction,
        input: host.input,
        navigation: host.canvas_navigation.clone(),
        tree_cell_anchor: host.tree_cell_anchor.clone(),
        layout_state,
        layout_target: Some(layout_target),
    });
    use_context_provider(|| gesture_host.clone());

    let prev_workspace = use_hook(|| Rc::new(std::cell::Cell::new(host.active_workspace)));
    use_effect({
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        let tree_cell_anchor = host.tree_cell_anchor.clone();
        let prev_workspace = prev_workspace.clone();
        move || {
            let ws = workspace();
            let selected = (adapter.selected_context)();
            let _ = (store.snapshot_meta)();
            let prev = prev_workspace.replace(ws);
            if ws != Workspace::Layout {
                return;
            }
            if prev == Workspace::Parts
                && interaction.current().is_none()
                && let Some(selected_ctx) = selected.as_ref()
                && runtime.scope().as_ref() == Some(&selected_ctx.scope)
            {
                let model = runtime.model();
                if boardstudio_web_ui_model::selection::context_is_current(
                    &model,
                    &selected_ctx.scope,
                    &selected_ctx.context,
                ) {
                    layout_state.set_selection_kind_from_context(&selected_ctx.context);
                    let owner = boardstudio_web_ui_model::selection::layout_owner_for_workspace(
                        &runtime,
                        Workspace::Layout,
                    );
                    boardstudio_web_ui_model::tree::update_tree_cell_anchor(
                        &tree_cell_anchor,
                        &owner,
                        &model,
                        Some(&selected_ctx.context),
                    );
                    let expected_ids = boardstudio_web_ui_model::selection::resolve_context(
                        &model,
                        &selected_ctx.context,
                    );
                    if expected_ids.as_ref() != Some(&model.selected_part_ids) {
                        boardstudio_web_ui_model::selection::submit_context(
                            &runtime,
                            &adapter,
                            boardstudio_web_ui_model::selection::ContextRequest {
                                scope: selected_ctx.scope.clone(),
                                context: selected_ctx.context.clone(),
                                mode: SelectionMode::Replace,
                            },
                        );
                    }
                }
            }
            let mut target = layout_target;
            if let Some(selected_ctx) = selected.as_ref() {
                crate::objects::publish_layout_target(
                    &runtime,
                    Some(target),
                    &selected_ctx.scope,
                    &selected_ctx.context,
                );
            } else if target.peek().is_some() {
                target.set(None);
            }
        }
    });

    use_layout_transient_highlights(
        adapter,
        layout_state,
        &model,
        host.active_workspace,
        resolved_document,
    );

    let on_place_matrix_assembly = {
        let on_place = matrices.matrix_placement.on_place;
        let runtime = runtime.clone();
        let mut selected_context = adapter.selected_context;
        let mut anchor_scope = adapter.anchor_scope;
        let mut layout_assembly_3d = layout_state.assembly_3d();
        use_callback(move |source: MatrixPlacementSource| {
            if *workspace.peek() != Workspace::Parts || interaction.current().is_some() {
                return;
            }
            on_place.call(source);
            store.set_workspace(Workspace::Layout, false);
            layout_assembly_3d.set(false);
            selected_context.set(None);
            anchor_scope.set(None);
            if boardstudio_web_ui_shared::panels::should_close_panels_on_matrix_place(
                boardstudio_web_ui_shared::panels::is_compact_viewport(),
            ) {
                select_panel(panels, None);
            }
            let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
        })
    };

    let part_cancel = part_placement.on_cancel;
    let matrix_cancel = matrices.matrix_placement.on_cancel;
    let matrix_owner = matrices.matrix_placement.cancel_owner.clone();
    let pair_cancel = matrices.mirrored_pair.on_cancel;
    let pair_owner = matrices
        .mirrored_pair
        .placement
        .as_ref()
        .map(|active| active.owner.clone())
        .or_else(|| {
            matrices
                .mirrored_pair
                .form
                .as_ref()
                .map(|form| form.owner.clone())
        });
    let cancel_placement = use_callback(move |mode| match mode {
        CanvasMode::PlacingPart => part_cancel.call(()),
        CanvasMode::PlacingMatrix => {
            if let Some(owner) = matrix_owner.clone() {
                matrix_cancel.call(owner);
            }
        }
        CanvasMode::PlacingMirroredPair => {
            if let Some(owner) = pair_owner.clone() {
                pair_cancel.call(owner);
            }
        }
        _ => {}
    });
    let mut input_slot = host.input;
    input_slot.cancel_placement.set(Some(cancel_placement));
    use_drop(move || {
        if *input_slot.cancel_placement.peek() == Some(cancel_placement) {
            input_slot.cancel_placement.set(None);
        }
    });

    let token_val = live_snapshot.as_ref().map(|s| s.token);
    use_effect(use_reactive((&token_val,), move |_| {
        let _ = interaction.version();
        focus_workbench_if_body();
    }));

    let bridge_busy = use_signal(|| false);
    let bridge_error = use_signal(|| None::<String>);
    let controller_enabled = use_signal(|| false);
    let controller_back = use_signal(|| None::<EventHandler<()>>);
    let busy_val = part_placement.busy || matrices.matrix_placement.busy;
    let error_val = matrices
        .matrix_placement
        .error
        .clone()
        .or_else(|| part_placement.error.clone());
    let controller_enabled_val = part_placement.controller_placement_enabled;
    let controller_back_val = part_placement.controller_back;

    fn sync_sig<T: PartialEq + 'static>(mut sig: Signal<T>, next: T) {
        if *sig.peek() != next {
            sig.set(next);
        }
    }
    use_effect(use_reactive(
        (
            &busy_val,
            &error_val,
            &controller_enabled_val,
            &controller_back_val,
        ),
        move |(busy, error, ctrl_en, ctrl_back)| {
            sync_sig(bridge_busy, busy);
            sync_sig(bridge_error, error);
            sync_sig(controller_enabled, ctrl_en);
            sync_sig(controller_back, ctrl_back);
        },
    ));

    let placement_bridge = LayoutPlacementBridge {
        busy: bridge_busy,
        error: bridge_error,
        controller_placement_enabled: controller_enabled,
        controller_back,
        layout_target,
        on_place_component: part_placement.on_place_component,
        on_place_controller: part_placement.on_place_controller,
        on_choose_controller: part_placement.on_choose_controller,
        on_place_assembly: on_place_matrix_assembly,
        on_board_placed: use_callback(move |()| {
            layout_state
                .selection_kind()
                .set(boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind::Part);
        }),
    };
    use_context_provider(|| placement_bridge);

    PlacementAndOutline {
        outline_ui,
        outline_inspector,
        layout_target,
        part_placement,
        placement_bridge,
        matrix_count,
    }
}
