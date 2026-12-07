//! Session-scoped Layout runtime providers and cross-workspace bridge state.

mod contexts;
mod matrix_controllers;
mod placement_bridge;

pub use crate::workspace::types::LayoutRuntimeBundle;
use boardstudio_web_ui_model::state::{ReactiveSlot, use_reactive_slot_eq};
use dioxus::prelude::*;

/// Reactive render-time handle to [`LayoutRuntimeBundle`] provided via Dioxus context.
#[derive(Clone)]
pub struct LayoutRuntimeHandle(ReactiveSlot<LayoutRuntimeBundle>);

impl LayoutRuntimeHandle {
    pub fn current(&self) -> LayoutRuntimeBundle {
        self.0.current()
    }
}

pub(crate) use boardstudio_web_ui_model::tree::{board_visible_parts, visible_positions};

/// Provide all session-scoped Layout contexts (`LayoutInput`, `LayoutInteraction`,
/// `LayoutWorkspaceState`, `RelationHighlight`, `FieldPreview`, `FieldPreviewSource`,
/// `LayoutPlacementBridge`, `CanvasGestureHost`, and `LayoutRuntimeBundle`).
pub fn use_layout_runtime_providers() -> LayoutRuntimeBundle {
    let host = contexts::use_layout_host_contexts();
    let matrices = matrix_controllers::use_matrix_controllers(&host);
    let placement = placement_bridge::use_placement_and_bridge(&host, &matrices);

    let bundle = LayoutRuntimeBundle {
        input: host.input,
        layout_state: host.layout_state,
        tree_cell_anchor: host.tree_cell_anchor,
        matrix_inspector: matrices.matrix_inspector,
        matrix_transform_inspector: matrices.matrix_transform_inspector,
        matrix_setup: matrices.matrix_setup,
        matrix_placement: matrices.matrix_placement,
        mirrored_pair: matrices.mirrored_pair,
        pair_created_selection: matrices.pair_created_selection,
        part_placement: placement.part_placement,
        outline_ui: placement.outline_ui,
        outline_inspector: placement.outline_inspector,
        layout_target: placement.layout_target,
        placement_bridge: placement.placement_bridge,
        matrix_count: placement.matrix_count,
    };
    // Equality-gated slot: an unchanged bundle (e.g. a parent re-render from
    // an unrelated store publication during `Library → Demo` open) must not
    // bump the slot version and force a redundant `LayoutWorkspace` re-render.
    let slot = use_reactive_slot_eq(bundle.clone());
    use_context_provider(|| LayoutRuntimeHandle(slot));
    bundle
}

#[cfg(test)]
mod bundle_slot_tests {
    //! W2-C: the `LayoutRuntimeBundle` slot must not notify subscribers when
    //! a parent re-render rebuilds an identical bundle (the redundant third
    //! `bs:layout_mount` during `Library → Demo` open).
    use super::*;
    use crate::objects::{ScopedTreeContext, TreeContext};
    use crate::ported_suite::open_runtime;
    use crate::workspace::input::use_layout_input;
    use crate::workspace::test_support::switch_document;
    use boardstudio_application::Scope;
    use boardstudio_web_ui_model::selection::SelectionAdapter;
    use boardstudio_web_ui_model::store::use_app_store_test_provider;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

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
        boardstudio_web_ui_model::parts_state::use_assembly_action_provider();
        use_layout_input();
        let context = use_signal(|| {
            runtime.scope().map(|scope| ScopedTreeContext {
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

    #[test]
    fn parts_to_layout_handoff_publishes_target_and_restores_matrix_selection_on_return() {
        use boardstudio_application::SelectionMode;
        use boardstudio_model::model::{Board, Layout, Matrix, Part, ProjectDoc};
        use boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind;
        use boardstudio_web_ui_model::Workspace;
        use boardstudio_web_ui_model::handoffs::PartsPlacementHandoff;
        use boardstudio_web_ui_model::store::AppStore;

        let mut doc = ProjectDoc::empty("handoff-doc", "Split handoff");
        doc.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: Vec::new(),
            part_ids: vec![
                "matrix/left-matrix/r0c0".into(),
                "matrix/right-matrix/r0c0".into(),
            ],
            net_ids: Vec::new(),
            thickness: 1.6,
            traces: Vec::new(),
            vias: Vec::new(),
        });
        doc.definitions.push(
            serde_json::from_value(serde_json::json!({
                "id": "switch", "name": "Switch", "kind": "switch",
                "courtyard": [], "pads": []
            }))
            .expect("switch def"),
        );
        for (id, ref_name) in [
            ("matrix/left-matrix/r0c0", "SW1"),
            ("matrix/right-matrix/r0c0", "SW2"),
        ] {
            let part: Part = serde_json::from_value(serde_json::json!({
                "id": id, "definitionId": "switch", "reference": ref_name,
                "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0}, "side": "front"
            }))
            .expect("part");
            doc.parts.push(part);
        }
        for (id, part_id) in [
            ("left-matrix", "matrix/left-matrix/r0c0"),
            ("right-matrix", "matrix/right-matrix/r0c0"),
        ] {
            let matrix: Matrix = serde_json::from_value(serde_json::json!({
                "id": id, "rows": 1, "columns": 1,
                "pitch": {"x": 19.05, "y": 19.05}, "origin": {"x": 0.0, "y": 0.0},
                "definitionId": "switch",
                "partIds": [part_id],
                "boardId": "board",
                "cells": []
            }))
            .expect("matrix");
            doc.matrices.push(matrix);
        }
        doc.layouts.push(Layout {
            id: "left".into(),
            board_id: "board".into(),
            name: "Left".into(),
            matrix_ids: vec!["left-matrix".into()],
            part_ids: Vec::new(),
            mirror_link: None,
        });
        doc.layouts.push(Layout {
            id: "right".into(),
            board_id: "board".into(),
            name: "Right".into(),
            matrix_ids: vec!["right-matrix".into()],
            part_ids: Vec::new(),
            mirror_link: None,
        });
        let runtime = open_runtime(doc);

        #[derive(Clone, Default)]
        struct HandoffHandles(
            Rc<RefCell<Option<(AppStore, SelectionAdapter, LayoutRuntimeBundle)>>>,
        );

        fn handoff_host() -> Element {
            use boardstudio_web_ui_shared::ui::toast::ToastProvider;
            rsx! { ToastProvider { HandoffFixture {} } }
        }

        #[component]
        fn HandoffFixture() -> Element {
            let runtime = use_context::<Rc<crate::runtime::Runtime>>();
            let handles = use_context::<HandoffHandles>();
            let store = use_app_store_test_provider(runtime.clone());
            use_context_provider(|| store.panels);
            use_context_provider(|| store.layers);
            use_context_provider(|| {
                boardstudio_web_ui_model::state::WorkspaceState(store.workspace)
            });
            boardstudio_web_ui_shared::layer_dock::use_layer_dock_provider();
            boardstudio_web_ui_model::parts_state::use_assembly_action_provider();
            use_layout_input();
            let context = use_signal(|| None::<ScopedTreeContext>);
            let anchor = use_signal(|| None::<Scope>);
            let adapter = SelectionAdapter::new(context, anchor);
            use_context_provider(|| adapter.clone());
            let bundle = use_layout_runtime_providers();
            *handles.0.borrow_mut() = Some((store, adapter, bundle));
            rsx! {}
        }

        let handles = HandoffHandles::default();
        let mut dom = VirtualDom::new(handoff_host);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context(handles.clone());
        dom.rebuild_in_place();
        crate::ported_suite::flush(&mut dom);

        let (mut store, mut adapter, bundle) = handles.0.borrow().clone().expect("handoff handles");
        let scope = runtime.scope().expect("scope");

        // 1. Select a key in right-matrix while in Layout -> layout_target publishes "right".
        let right_key = ScopedTreeContext {
            scope: scope.clone(),
            context: TreeContext::Key {
                matrix_id: "right-matrix".into(),
                row: 0,
                column: 0,
            },
        };
        dom.in_runtime(|| {
            adapter.selected_context.set(Some(right_key.clone()));
        });
        crate::ported_suite::flush(&mut dom);
        assert_eq!((bundle.layout_target)().as_deref(), Some("right"));

        // 2. Fold into PartsPlacementHandoff and enter Parts, simulating browsing + override + part selection loss.
        let handoff = PartsPlacementHandoff::observe(
            None,
            &scope,
            Some(&right_key),
            (bundle.layout_target)().as_deref(),
        );
        dom.in_runtime(|| {
            store.workspace.set(Workspace::Parts);
            adapter.selected_context.set(None);
            let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
            bundle
                .layout_state
                .selection_kind()
                .set(LayoutSelectionKind::Part);
            let mut target = bundle.layout_target;
            target.set(Some("left".into()));
        });
        crate::ported_suite::flush(&mut dom);

        // 3. Return via PartsPlacementHandoff::return_target() -> Layout restores parts, scope kind, and target.
        let returned = handoff.return_target().cloned().expect("return target");
        dom.in_runtime(|| {
            adapter.selected_context.set(Some(returned));
            store.workspace.set(Workspace::Layout);
        });
        crate::ported_suite::flush(&mut dom);

        assert_eq!(
            runtime.model().selected_part_ids,
            vec!["matrix/right-matrix/r0c0".to_owned()]
        );
        assert_eq!(
            (bundle.layout_state.selection_kind())(),
            LayoutSelectionKind::Key
        );
        assert_eq!((bundle.layout_target)().as_deref(), Some("right"));

        // 4. Repeat for TreeContext::Matrix returning to "left-matrix".
        let left_matrix = ScopedTreeContext {
            scope: scope.clone(),
            context: TreeContext::Matrix {
                matrix_id: "left-matrix".into(),
            },
        };
        dom.in_runtime(|| {
            adapter.selected_context.set(Some(left_matrix.clone()));
        });
        crate::ported_suite::flush(&mut dom);
        assert_eq!((bundle.layout_target)().as_deref(), Some("left"));

        let matrix_handoff = PartsPlacementHandoff::observe(
            None,
            &scope,
            Some(&left_matrix),
            (bundle.layout_target)().as_deref(),
        );
        dom.in_runtime(|| {
            store.workspace.set(Workspace::Parts);
            let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
            bundle
                .layout_state
                .selection_kind()
                .set(LayoutSelectionKind::Part);
        });
        crate::ported_suite::flush(&mut dom);
        dom.in_runtime(|| {
            adapter
                .selected_context
                .set(matrix_handoff.return_target().cloned());
            store.workspace.set(Workspace::Layout);
        });
        crate::ported_suite::flush(&mut dom);

        assert_eq!(
            runtime.model().selected_part_ids,
            vec!["matrix/left-matrix/r0c0".to_owned()]
        );
        assert_eq!(
            (bundle.layout_state.selection_kind())(),
            LayoutSelectionKind::Matrix
        );
        assert_eq!((bundle.layout_target)().as_deref(), Some("left"));
    }
}
