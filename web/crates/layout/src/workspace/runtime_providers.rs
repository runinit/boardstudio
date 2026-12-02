//! Session-scoped Layout runtime providers and cross-workspace bridge state.

use crate::canvas_interaction::{CanvasEvent, CanvasMode, LayoutInteraction};
use crate::objects::{
    self, LayoutWorkspaceState, MatrixInspectorHandle, MatrixPlacementSession,
    MatrixPlacementSource, MatrixSetupController, MatrixTransformController, MirroredPairCreated,
    MirroredPairSession, ScopedTreeContext, TreeContext,
};
use crate::outline::{self, OutlineInspectorData, OutlineUiState};
use crate::part_placement::{self, PartPlacementHost, PartPlacementSession, canvas_world_center};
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
        ActiveSvgSurface, FieldPreview, FieldPreviewSource, FieldPreviewSourceSlot,
        FieldPreviewState, ReactiveSlot, RelationHighlight, TreeCellAnchorSlot,
        use_reactive_slot_eq,
    },
    tree::OwnedTreeCellAnchor,
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_navigation::{CanvasNavigationState, use_canvas_navigation_state},
    dom,
    panels::{PanelSide, select_panel},
};
use dioxus::prelude::*;
use std::{cell::RefCell, collections::HashSet, rc::Rc, sync::Arc};

/// Reactive render-time handle to [`LayoutRuntimeBundle`] provided via Dioxus context.
#[derive(Clone)]
pub struct LayoutRuntimeHandle(ReactiveSlot<LayoutRuntimeBundle>);

impl LayoutRuntimeHandle {
    pub fn current(&self) -> LayoutRuntimeBundle {
        self.0.current()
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
    pub matrix_count: usize,
}

// Manual `PartialEq` because `LayoutPlacementBridge` (owned by `ui-model`)
// does not implement it; every bridge field is a `Signal`/`EventHandler`
// handle with identity equality, so field-by-field comparison is exact.
impl PartialEq for LayoutRuntimeBundle {
    fn eq(&self, other: &Self) -> bool {
        self.input == other.input
            && self.layout_state == other.layout_state
            && Rc::ptr_eq(&self.tree_cell_anchor, &other.tree_cell_anchor)
            && self.matrix_inspector == other.matrix_inspector
            && self.matrix_transform_inspector == other.matrix_transform_inspector
            && self.matrix_setup == other.matrix_setup
            && self.matrix_placement == other.matrix_placement
            && self.mirrored_pair == other.mirrored_pair
            && self.pair_created_selection == other.pair_created_selection
            && self.part_placement == other.part_placement
            && self.outline_ui == other.outline_ui
            && self.outline_inspector == other.outline_inspector
            && self.layout_target == other.layout_target
            && self.placement_bridge.busy == other.placement_bridge.busy
            && self.placement_bridge.error == other.placement_bridge.error
            && self.placement_bridge.controller_placement_enabled
                == other.placement_bridge.controller_placement_enabled
            && self.placement_bridge.controller_back == other.placement_bridge.controller_back
            && self.placement_bridge.layout_target == other.placement_bridge.layout_target
            && self.placement_bridge.on_place_component == other.placement_bridge.on_place_component
            && self.placement_bridge.on_place_controller
                == other.placement_bridge.on_place_controller
            && self.placement_bridge.on_choose_controller
                == other.placement_bridge.on_choose_controller
            && self.placement_bridge.on_place_assembly == other.placement_bridge.on_place_assembly
            && self.placement_bridge.on_board_placed == other.placement_bridge.on_board_placed
            && self.matrix_count == other.matrix_count
    }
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
    let runtime = store.runtime();
    let workspace = store.workspace;
    let active_workspace = workspace();
    let panels = store.panels;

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
            select_panel(panels, Some(PanelSide::Inspector));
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
    let matrix_count = if active_workspace == Workspace::Layout {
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
            let raw_bounds = finding_navigation::layout_canvas_bounds(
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
                finding_navigation::aspect_bounds(raw_bounds, surface);
            canvas_world_center(min_x, max_x, min_y, max_y, center)
        }
    });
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
        panels,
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
    let mut input_slot = input;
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
    let busy_val = part_placement.busy || matrix_placement.busy;
    let error_val = matrix_placement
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
        matrix_count,
    };
    // Equality-gated slot: an unchanged bundle (e.g. a parent re-render from
    // an unrelated store publication during `Library → Demo` open) must not
    // bump the slot version and force a redundant `LayoutWorkspace` re-render.
    let slot = use_reactive_slot_eq(bundle.clone());
    use_context_provider(|| LayoutRuntimeHandle(slot));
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
    let preview_slot = use_context_provider(|| FieldPreviewSourceSlot(Rc::new(RefCell::new(None))));
    *preview_slot.0.borrow_mut() = field_preview_source;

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

#[cfg(test)]
mod bundle_slot_tests {
    //! W2-C: the `LayoutRuntimeBundle` slot must not notify subscribers when
    //! a parent re-render rebuilds an identical bundle (the redundant third
    //! `bs:layout_mount` during `Library → Demo` open).
    use super::*;
    use crate::ported_suite::open_runtime;
    use crate::workspace::input::use_layout_input;
    use crate::workspace::test_support::switch_document;
    use boardstudio_web_ui_model::store::use_app_store_test_provider;
    use std::cell::Cell;

    #[derive(Clone)]
    struct SlotProbe {
        scope: Rc<Cell<Option<ScopeId>>>,
        previous: Rc<RefCell<Option<LayoutRuntimeBundle>>>,
        consumer_renders: Rc<Cell<usize>>,
    }

    #[component]
    fn SlotConsumer() -> Element {
        let probe = use_context::<SlotProbe>();
        let _bundle = use_context::<LayoutRuntimeHandle>().current();
        probe.consumer_renders.set(probe.consumer_renders.get() + 1);
        rsx! {}
    }

    fn slot_host() -> Element {
        use boardstudio_web_ui_shared::ui::toast::ToastProvider;
        rsx! { ToastProvider { SlotFixture {} } }
    }

    #[component]
    fn SlotFixture() -> Element {
        let probe = use_context::<SlotProbe>();
        probe.scope.set(Some(dioxus::core::current_scope_id()));
        let runtime = use_context::<Rc<crate::runtime::Runtime>>();
        let store = use_app_store_test_provider(runtime.clone());
        use_context_provider(|| store.panels);
        use_context_provider(|| store.layers);
        use_context_provider(|| boardstudio_web_ui_model::state::WorkspaceState(store.workspace));
        boardstudio_web_ui_shared::layer_dock::use_layer_dock_provider();
        boardstudio_web_parts::parts::use_assembly_action_provider();
        use_layout_input();
        let context = use_signal(|| {
            runtime.scope().map(|scope| objects::ScopedTreeContext {
                scope,
                context: TreeContext::Board {
                    board_id: "board".into(),
                },
            })
        });
        let anchor = use_signal(|| None::<Scope>);
        use_context_provider(|| SelectionAdapter::new(context, anchor));
        let bundle = use_layout_runtime_providers();
        // Identical provider renders must produce equal bundles, or the
        // equality-gated slot cannot suppress the redundant notification.
        if let Some(previous) = probe.previous.borrow().clone() {
            assert!(
                previous == bundle,
                "identical provider renders must produce equal bundles"
            );
        } else {
            *probe.previous.borrow_mut() = Some(bundle);
        }
        rsx! { SlotConsumer {} }
    }

    #[test]
    fn unchanged_bundle_does_not_rerender_slot_consumers() {
        let runtime = open_runtime(switch_document("slot", "Slot", &["part"]));
        let probe = SlotProbe {
            scope: Rc::new(Cell::new(None)),
            previous: Rc::new(RefCell::new(None)),
            consumer_renders: Rc::new(Cell::new(0)),
        };
        let mut dom = VirtualDom::new(slot_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context(probe.clone());
        dom.rebuild_in_place();
        assert_eq!(probe.consumer_renders.get(), 1, "initial mount");
        let scope = probe.scope.get().expect("fixture scope");
        dom.mark_dirty(scope);
        // Two flushes: the first re-renders the fixture and queues the slot
        // effect, the second applies any version bump the effect emits.
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        assert_eq!(
            probe.consumer_renders.get(),
            1,
            "consumer must not re-render when the rebuilt bundle is unchanged"
        );
    }
}
