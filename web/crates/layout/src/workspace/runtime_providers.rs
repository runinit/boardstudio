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
}
