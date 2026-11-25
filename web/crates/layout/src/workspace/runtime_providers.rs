//! Session-scoped Layout runtime providers and cross-workspace bridge state.

use crate::canvas_interaction::{CanvasEvent, CanvasMode, LayoutInteraction};
use crate::objects::{
    self, LayoutWorkspaceState, MatrixInspectorHandle, MatrixPlacementSession,
    MatrixPlacementSource, MatrixSetupController, MatrixTransformController, MirroredPairCreated,
    MirroredPairSession, ScopedTreeContext, TreeContext,
};
use crate::outline::{self, OutlineInspectorData, OutlineUiState};
use crate::part_placement::{
    self, ComponentPlacementAction, PartPlacementHost, PartPlacementSession, canvas_world_center,
};
use crate::workspace::canvas_adapter::{AnchorRef, make_canvas_gesture_host};
use crate::workspace::input::{LayoutInput, focus_workbench_if_body};
use boardstudio_application::{Durability, Lifecycle, ReadModel, Scope, SelectionMode};
use boardstudio_model::model::ProjectDoc;
use boardstudio_web_parts::parts::{
    self, PartsAssemblyOrientation, PartsQuery, PartsSelection, SwitchOrientation,
};
use boardstudio_web_parts::workspace::PartsWorkspaceState;
use boardstudio_web_ui_model::{
    Workspace, finding_navigation,
    handoffs::LayoutPlacementBridge,
    selection::SelectionAdapter,
    setup_guide::{SetupGuidePreferences, SetupGuidePreferencesSignal},
    state::{
        ActiveSvgSurface, FieldPreview, FieldPreviewSource, FieldPreviewState, RelationHighlight,
        TreeCellAnchorSlot,
    },
    tree::OwnedTreeCellAnchor,
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_navigation::{CanvasNavigationState, use_canvas_navigation_state},
    canvas_surface::CanvasGestureHost,
    panels::{WorkspacePanelSettings, pin_inspector_on_desktop},
};
use dioxus::prelude::*;
use std::{cell::RefCell, collections::HashSet, rc::Rc, sync::Arc};

/// Live render-time handle to [`LayoutRuntimeBundle`] provided via Dioxus context.
#[derive(Clone)]
pub struct LayoutRuntimeHandle(Rc<RefCell<LayoutRuntimeBundle>>);

impl LayoutRuntimeHandle {
    pub fn current(&self) -> LayoutRuntimeBundle {
        self.0.borrow().clone()
    }
}

#[derive(Clone)]
pub struct LayoutRuntimeBundle {
    pub input: LayoutInput,
    pub layout_state: LayoutWorkspaceState,
    pub tree_cell_anchor: AnchorRef,
    pub matrix_inspector: MatrixInspectorHandle,
    pub matrix_transform_inspector: MatrixTransformController,
    pub matrix_setup: MatrixSetupController,
    pub matrix_placement: MatrixPlacementSession,
    pub mirrored_pair: MirroredPairSession,
    pub pair_created_selection: Signal<Option<MirroredPairCreated>>,
    pub part_placement: PartPlacementSession,
    pub outline_ui: OutlineUiState,
    pub outline_inspector: Option<OutlineInspectorData>,
    pub layout_target: Signal<Option<String>>,
    pub placement_bridge: LayoutPlacementBridge,
    pub gesture_host: CanvasGestureHost,
    pub matrix_count: usize,
    pub can_choose_controller: bool,
}

impl LayoutRuntimeBundle {
    pub fn placement_error(&self) -> Option<String> {
        self.matrix_placement
            .error
            .clone()
            .or_else(|| self.part_placement.error.clone())
    }
}

pub(crate) use boardstudio_web_ui_model::tree::{board_visible_parts, visible_positions};

/// Provide all session-scoped Layout contexts (`LayoutInput`, `LayoutInteraction`,
/// `LayoutWorkspaceState`, `RelationHighlight`, `FieldPreview`, `FieldPreviewSource`,
/// `LayoutPlacementBridge`, `CanvasGestureHost`, and `LayoutRuntimeBundle`).
pub fn use_layout_runtime_providers() -> LayoutRuntimeBundle {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let panels = use_context::<WorkspacePanelSettings>();
    let runtime = store.runtime();
    let workspace = store.workspace;
    let active_workspace = workspace();
    let objects_open = store.panels.objects_open;
    let inspect_open = store.panels.inspector_open;
    let inspector_panel_settings = panels.inspector;

    let input = use_context::<LayoutInput>();
    let interaction = input.interaction();
    let layout_state =
        objects::use_layout_workspace_state(adapter.selected_context, workspace, input.menu);
    use_context_provider(|| layout_state);

    let canvas_navigation = try_use_context::<CanvasNavigationState>().unwrap_or_else(|| {
        let nav = use_canvas_navigation_state();
        use_context_provider(|| nav.clone());
        nav
    });
    let svg = try_use_context::<ActiveSvgSurface>().map(|slot| slot.0);
    let tree_cell_anchor = try_use_context::<TreeCellAnchorSlot>()
        .map(|slot| slot.0)
        .unwrap_or_else(|| use_hook(|| Rc::new(RefCell::new(None::<OwnedTreeCellAnchor>))));

    let guide_preferences = try_use_context::<SetupGuidePreferencesSignal>()
        .map(|sig| sig.0)
        .unwrap_or_else(|| {
            let sig = use_signal(|| None::<SetupGuidePreferences>);
            use_context_provider(|| SetupGuidePreferencesSignal(sig));
            sig
        });

    let parts_state = try_use_context::<PartsWorkspaceState>();
    let fallback_parts_query = use_signal(String::new);
    let fallback_parts_selection = use_signal(|| None::<(Option<Scope>, String)>);
    let fallback_parts_orientation = use_signal(SwitchOrientation::default);
    let parts_query: PartsQuery = parts_state
        .map(PartsWorkspaceState::query)
        .unwrap_or(fallback_parts_query);
    let parts_selection: PartsSelection = parts_state
        .map(PartsWorkspaceState::selected)
        .unwrap_or(fallback_parts_selection);
    let parts_assembly_orientation: Signal<SwitchOrientation> = parts_state
        .map(PartsWorkspaceState::assembly_orientation)
        .unwrap_or(fallback_parts_orientation);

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
        objects::MatrixPlacementInput {
            selected_context: adapter.selected_context,
            anchor_scope: adapter.anchor_scope,
            workspace,
            assembly_orientation: PartsAssemblyOrientation(parts_assembly_orientation),
        },
    );
    let pair_created_selection = layout_state.pair_created_selection();
    let on_mirrored_pair_created = use_callback({
        let runtime = runtime.clone();
        let mut adapter = adapter.clone();
        let mut pair_created_selection = pair_created_selection;
        let mut objects_open = objects_open;
        let mut inspect_open = inspect_open;
        move |created: objects::MirroredPairCreated| {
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
                    .any(|matrix| matrix.id == created.left_matrix_id)
                || !snapshot
                    .document
                    .matrices
                    .iter()
                    .any(|matrix| matrix.id == created.right_matrix_id)
                || !snapshot
                    .document
                    .layouts
                    .iter()
                    .any(|layout| layout.id == created.left_layout_id)
                || !snapshot
                    .document
                    .layouts
                    .iter()
                    .any(|layout| layout.id == created.right_layout_id)
            {
                return;
            }
            let context = TreeContext::Matrix {
                matrix_id: created.left_matrix_id.clone(),
            };
            let Some(part_ids) = objects::resolve_selection(&model, &context)
                .filter(|part_ids| !part_ids.is_empty())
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
            pin_inspector_on_desktop(inspector_panel_settings);
            objects_open.set(false);
            inspect_open.set(true);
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
    if interaction.current().is_some() {
        matrix_setup.can_open = false;
    }

    let outline_ui = outline::use_outline_state(&runtime, adapter.selected_context, workspace);
    let outline_inspector = outline::project_outline_inspector(
        &runtime,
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
    let (matrix_count, canvas_center) = match live_snapshot.as_ref() {
        Some(snap) => {
            let document = resolved_document.as_ref().unwrap_or(&snap.document);
            let visible = board_visible_parts(document, &model.active_board_id);
            let board_part_ids: HashSet<&str> = document
                .boards
                .iter()
                .find(|board| board.id == model.active_board_id)
                .into_iter()
                .flat_map(|board| board.part_ids.iter().map(String::as_str))
                .collect();
            let count = boardstudio_web_ui_model::tree::visible_matrices(
                document,
                &model.active_board_id,
                &board_part_ids,
            )
            .len();
            let raw_bounds = finding_navigation::layout_canvas_bounds(
                document,
                &snap.scene,
                &model.active_board_id,
            )
            .or_else(|| visible_positions(&visible))
            .unwrap_or((-50.0, 50.0, -50.0, 50.0));
            let surface = svg
                .as_ref()
                .and_then(|s| {
                    s.borrow().as_ref().map(|el| {
                        let r = el.get_bounding_client_rect();
                        (r.width(), r.height())
                    })
                })
                .unwrap_or((1.0, 1.0));
            let (min_x, max_x, min_y, max_y) =
                finding_navigation::aspect_bounds(raw_bounds, surface);
            (
                count,
                canvas_world_center(min_x, max_x, min_y, max_y, model.camera.center),
            )
        }
        None => (0, model.camera.center),
    };
    let part_placement = part_placement::use_part_placement(PartPlacementHost {
        runtime: runtime.clone(),
        load_definition: Rc::new(|document, definition_id| {
            Box::pin(
                async move { parts::load_component_definition(&document, &definition_id).await },
            )
        }),
        workspace,
        adapter: adapter.clone(),
        layout_selection_kind: layout_state.selection_kind(),
        guide_preferences,
        parts_query,
        parts_selection,
        snap_settings: layout_state.snap_settings(),
        layout_target,
        canvas_center,
        objects_open,
        inspect_open,
    });

    let gesture_host = make_canvas_gesture_host(
        store,
        adapter.clone(),
        interaction,
        input,
        canvas_navigation.clone(),
        tree_cell_anchor.clone(),
        layout_state,
    );
    use_context_provider(|| gesture_host.clone());

    use_layout_transient_highlights(
        &adapter,
        layout_state,
        &model,
        active_workspace,
        resolved_document,
    );

    let on_place_matrix_assembly = {
        let on_place = matrix_placement.on_place;
        let runtime = runtime.clone();
        let mut selected_context = adapter.selected_context;
        let mut anchor_scope = adapter.anchor_scope;
        let mut layout_assembly_3d = layout_state.assembly_3d();
        let mut objects_open = objects_open;
        let mut inspect_open = inspect_open;
        use_callback(move |source: MatrixPlacementSource| {
            if *workspace.peek() != Workspace::Parts || interaction.current().is_some() {
                return;
            }
            on_place.call(source);
            store.set_workspace(Workspace::Layout, false);
            layout_assembly_3d.set(false);
            selected_context.set(None);
            anchor_scope.set(None);
            objects_open.set(false);
            inspect_open.set(false);
            let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
        })
    };

    let part_cancel = part_placement.on_cancel;
    let matrix_cancel = matrix_placement.on_cancel;
    let matrix_owner = matrix_placement.cancel_owner.clone();
    let pair_cancel = mirrored_pair.on_cancel;
    let pair_owner = mirrored_pair
        .placement
        .as_ref()
        .map(|active| active.owner.clone())
        .or_else(|| mirrored_pair.form.as_ref().map(|form| form.owner.clone()));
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
    let mut input_signal = input;
    use_hook(move || {
        input_signal.cancel_placement.set(Some(cancel_placement));
    });
    use_drop(move || {
        if *input_signal.cancel_placement.peek() == Some(cancel_placement) {
            input_signal.cancel_placement.set(None);
        }
    });

    let token_val = live_snapshot.as_ref().map(|s| s.token);
    use_effect(use_reactive((&token_val,), move |_| {
        let _ = interaction.version();
        focus_workbench_if_body();
    }));

    let mut bridge_busy = use_signal(|| false);
    let mut bridge_error = use_signal(|| None::<String>);
    let mut controller_enabled = use_signal(|| false);
    let mut controller_back = use_signal(|| None::<EventHandler<()>>);
    let busy_val = part_placement.busy || matrix_placement.busy;
    let error_val = matrix_placement
        .error
        .clone()
        .or_else(|| part_placement.error.clone());
    let controller_enabled_val = part_placement.controller_placement_enabled;
    let controller_back_val = part_placement.controller_back;

    use_effect(use_reactive(
        (
            &busy_val,
            &error_val,
            &controller_enabled_val,
            &controller_back_val,
        ),
        move |(busy, error, ctrl_en, ctrl_back)| {
            if *bridge_busy.peek() != busy {
                bridge_busy.set(busy);
            }
            if *bridge_error.peek() != error {
                bridge_error.set(error);
            }
            if *controller_enabled.peek() != ctrl_en {
                controller_enabled.set(ctrl_en);
            }
            if *controller_back.peek() != ctrl_back {
                controller_back.set(ctrl_back);
            }
        },
    ));

    let placement_bridge = LayoutPlacementBridge {
        busy: bridge_busy,
        error: bridge_error,
        controller_placement_enabled: controller_enabled,
        controller_back,
        layout_target,
        on_place_component: use_callback(move |action: ComponentPlacementAction| {
            part_placement.on_place_component.call(action);
        }),
        on_place_controller: use_callback(move |id: String| {
            part_placement.on_place_controller.call(id);
        }),
        on_choose_controller: use_callback(move |()| {
            part_placement.on_choose_controller.call(());
        }),
        on_place_assembly: on_place_matrix_assembly,
        on_board_placed: use_callback(move |()| {
            layout_state
                .selection_kind()
                .set(boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind::Part);
        }),
    };
    use_context_provider(|| placement_bridge);

    let can_choose_controller = part_placement.controller_placement_enabled;
    let bundle = LayoutRuntimeBundle {
        input,
        layout_state,
        tree_cell_anchor,
        matrix_inspector,
        matrix_transform_inspector,
        matrix_setup,
        matrix_placement,
        mirrored_pair,
        pair_created_selection,
        part_placement,
        outline_ui,
        outline_inspector,
        layout_target,
        placement_bridge,
        gesture_host,
        matrix_count,
        can_choose_controller,
    };
    let handle =
        use_context_provider(|| LayoutRuntimeHandle(Rc::new(RefCell::new(bundle.clone()))));
    *handle.0.borrow_mut() = bundle.clone();
    bundle
}

fn use_layout_transient_highlights(
    adapter: &SelectionAdapter,
    layout_state: LayoutWorkspaceState,
    model: &ReadModel,
    active_workspace: Workspace,
    resolved_document: Option<Arc<ProjectDoc>>,
) {
    let relation_highlight = use_signal(|| None::<Vec<String>>);
    use_context_provider(|| RelationHighlight(relation_highlight));
    let field_preview = use_signal(|| None::<FieldPreviewState>);
    use_context_provider(|| FieldPreview(field_preview));
    let field_preview_source =
        model
            .accepted
            .as_ref()
            .zip(resolved_document.as_ref())
            .map(|(snapshot, document)| FieldPreviewSource {
                document: document.clone(),
                scene: snapshot.scene.clone(),
            });
    provide_context(field_preview_source);

    let interaction = use_context::<LayoutInteraction>();
    let selected_context = adapter.selected_context;
    let highlight_context = (
        selected_context.read().clone(),
        model.selected_part_ids.clone(),
        model.active_board_id.clone(),
        active_workspace,
    );
    let revision = model
        .accepted
        .as_ref()
        .map(|snapshot| snapshot.document.revision);
    let last_highlight_context = use_hook(|| Rc::new(RefCell::new(highlight_context.clone())));
    use_effect(use_reactive((&highlight_context, &revision), {
        let last_highlight_context = last_highlight_context.clone();
        move |(next_highlight, _rev)| {
            let selected = selected_context.read();
            for (mode, pending) in [
                (
                    CanvasMode::PickingSplayOrigin,
                    layout_state.pending_splay_origin_pick(),
                ),
                (
                    CanvasMode::PickingMatrixAnchor,
                    layout_state.pending_anchor_pick(),
                ),
            ] {
                let stale = pending.read().as_ref().is_none_or(|owner| {
                    selected.as_ref().is_none_or(|selected| {
                        selected.scope != owner.scope || selected.context != owner.context
                    })
                });
                if stale && interaction.current() == Some(mode) {
                    interaction.handle(CanvasEvent::ScopeChanged);
                }
            }
            drop(selected);
            let mut prev = last_highlight_context.borrow_mut();
            if *prev != next_highlight {
                *prev = next_highlight;
                RelationHighlight(relation_highlight).clear();
            }
            FieldPreview(field_preview).clear();
        }
    }));
}

pub(crate) fn add_matrix_surface(
    matrix_setup: MatrixSetupController,
    mirrored_pair: MirroredPairSession,
    guide_covering_single: bool,
) -> Element {
    rsx! {
        objects::AddMatrixSurface {
            matrix_setup,
            mirrored_pair,
            guide_covering_single,
        }
    }
}
