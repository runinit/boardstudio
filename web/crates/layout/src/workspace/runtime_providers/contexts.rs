//! Host context resolution and transient relation/preview highlight management for Layout.

use crate::canvas_interaction::{CanvasEvent, CanvasMode, LayoutInteraction};
use crate::objects::{self, LayoutWorkspaceState};
use crate::workspace::canvas_adapter::AnchorRef;
use crate::workspace::input::LayoutInput;
use boardstudio_application::{ReadModel, Scope};
use boardstudio_model::model::ProjectDoc;
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    handoffs::SwitchOrientation,
    parts_state::{PartsQuery, PartsSelection, PartsWorkspaceState},
    selection::SelectionAdapter,
    setup_guide::{SetupGuidePreferences, SetupGuidePreferencesSignal},
    state::{
        ActiveSvgSurface, FieldPreview, FieldPreviewSource, FieldPreviewSourceSlot,
        FieldPreviewState, RelationHighlight, TreeCellAnchorSlot,
    },
    tree::OwnedTreeCellAnchor,
    use_app_store,
};
use boardstudio_web_ui_shared::canvas_navigation::{
    CanvasNavigationState, use_canvas_navigation_state,
};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};

pub(super) struct HostContexts {
    pub store: AppStore,
    pub adapter: SelectionAdapter,
    pub runtime: Rc<crate::runtime::Runtime>,
    pub active_workspace: Workspace,
    pub input: LayoutInput,
    pub interaction: LayoutInteraction,
    pub layout_state: LayoutWorkspaceState,
    pub canvas_navigation: CanvasNavigationState,
    pub svg: Option<ActiveSvgSurface>,
    pub tree_cell_anchor: AnchorRef,
    pub guide_preferences: Signal<Option<SetupGuidePreferences>>,
    pub parts_query: PartsQuery,
    pub parts_selection: PartsSelection,
    pub parts_assembly_orientation: Signal<SwitchOrientation>,
}

pub(super) fn use_layout_host_contexts() -> HostContexts {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let runtime = store.runtime();
    let workspace = store.workspace;
    let active_workspace = workspace();

    let input = use_context::<LayoutInput>();
    let interaction = input.interaction();
    let layout_state =
        objects::use_layout_workspace_state(adapter.selected_context, workspace, input.menu);
    use_context_provider(|| layout_state);

    let fallback_nav = use_canvas_navigation_state();
    let canvas_navigation = try_use_context::<CanvasNavigationState>().unwrap_or(fallback_nav);
    use_context_provider(|| canvas_navigation.clone());
    let svg = try_use_context::<ActiveSvgSurface>();
    let fallback_anchor = use_hook(|| Rc::new(RefCell::new(None::<OwnedTreeCellAnchor>)));
    let tree_cell_anchor = try_use_context::<TreeCellAnchorSlot>()
        .map(|slot| slot.0)
        .unwrap_or(fallback_anchor);

    let fallback_guide = use_signal(|| None::<SetupGuidePreferences>);
    let guide_preferences = try_use_context::<SetupGuidePreferencesSignal>()
        .map(|sig| sig.0)
        .unwrap_or(fallback_guide);
    use_context_provider(|| SetupGuidePreferencesSignal(guide_preferences));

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

    HostContexts {
        store,
        adapter,
        runtime,
        active_workspace,
        input,
        interaction,
        layout_state,
        canvas_navigation,
        svg,
        tree_cell_anchor,
        guide_preferences,
        parts_query,
        parts_selection,
        parts_assembly_orientation,
    }
}

pub(super) fn use_layout_transient_highlights(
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
