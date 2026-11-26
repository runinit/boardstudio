//! Parts workspace root, persistent Parts state, and Parts→PCB handoff handlers.
use crate::parts::{
    AttachedModuleNavigation, GeneratorDraftStore, GeneratorPreviewDraft, MatrixPresetId,
    PartsAssemblyOrientation, PartsAssemblySelection, PartsInspectorPanel, PartsLibraryPanel,
    PartsPreviewActivation, PartsPreviewWorkspace, PartsQuery, PartsSelection,
    PartsSelectionGeneration, SwitchOrientation,
};
pub use crate::workspace_logic::can_admit_mounted_module_to_pcb;
use crate::workspace_logic::open_pcb_inspector;
use boardstudio_application::{Scope, SelectionMode};
use boardstudio_web_ui_model::{
    Workspace,
    handoffs::LayoutPlacementBridge,
    selection::{SelectionAdapter, context_is_current},
    state::ActiveSelectionKind,
    tree::{LayoutSelectionKind, ScopedTreeContext, TreeContext},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    ui::button::{Button, ButtonVariant},
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;

#[derive(Clone, Copy)]
pub struct PartsWorkspaceState {
    query: PartsQuery,
    selected: PartsSelection,
    assembly_selection: Signal<Option<MatrixPresetId>>,
    assembly_orientation: Signal<SwitchOrientation>,
    selection_generation: Signal<u64>,
    preview_activation: Signal<u64>,
    generator_draft: Signal<Option<GeneratorPreviewDraft>>,
}

pub fn use_parts_workspace_state() -> PartsWorkspaceState {
    let state = PartsWorkspaceState {
        query: use_signal(String::new),
        selected: use_signal(|| None),
        assembly_selection: use_signal(|| None),
        assembly_orientation: use_signal(|| SwitchOrientation::South),
        selection_generation: use_signal(|| 0),
        preview_activation: use_signal(|| 0),
        generator_draft: use_signal(|| None),
    };
    use_context_provider(|| PartsAssemblySelection(state.assembly_selection));
    use_context_provider(|| PartsAssemblyOrientation(state.assembly_orientation));
    use_context_provider(|| PartsSelectionGeneration(state.selection_generation));
    use_context_provider(|| PartsPreviewActivation(state.preview_activation));
    use_context_provider(|| GeneratorDraftStore(state.generator_draft));
    use_context_provider(|| state);
    state
}

impl PartsWorkspaceState {
    pub fn query(self) -> PartsQuery {
        self.query
    }

    pub fn selected(self) -> PartsSelection {
        self.selected
    }

    pub fn assembly_selection(self) -> Signal<Option<MatrixPresetId>> {
        self.assembly_selection
    }

    pub fn assembly_orientation(self) -> Signal<SwitchOrientation> {
        self.assembly_orientation
    }

    pub fn selection_generation(self) -> Signal<u64> {
        self.selection_generation
    }

    pub fn select_mounted_module(mut self, scope: Scope, definition_id: &str) {
        self.selected
            .set(Some((Some(scope), format!("module:{definition_id}"))));
        self.selection_generation
            .with_mut(|g| *g = g.wrapping_add(1));
        self.preview_activation.with_mut(|a| *a = a.wrapping_add(1));
    }
}

#[component]
pub fn PartsWorkspace(#[props(default)] guide: ChromeGuideSlots) -> Element {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let state = use_context::<PartsWorkspaceState>();
    let bridge = use_context::<LayoutPlacementBridge>();
    let mut active_selection_kind = use_context::<ActiveSelectionKind>();
    let runtime = store.runtime();
    let current_scope = store.scope.read().clone();
    let snapshot = store.accepted_snapshot();

    let on_open_module_placement = {
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        let scope = current_scope.clone();
        let token = snapshot.as_ref().map(|accepted| accepted.token);
        let revision = snapshot.as_ref().map(|accepted| accepted.document.revision);
        let parts_selection = state.selected();
        use_callback(move |module_id: String| {
            let (Some(scope), Some(token), Some(revision)) = (scope.as_ref(), token, revision)
            else {
                return;
            };
            if (store.workspace)() != Workspace::Parts || runtime.scope().as_ref() != Some(scope) {
                return;
            }
            let model = runtime.model();
            let Some(current_context) =
                adapter.selected_context.read().clone().filter(|selected| {
                    selected.scope == *scope
                        && matches!(
                            &selected.context,
                            TreeContext::MountedModule { board_id, module_id: selected_id }
                                if board_id == &scope.board_id && selected_id == &module_id
                        )
                })
            else {
                return;
            };
            if !context_is_current(&model, scope, &current_context.context) {
                return;
            }
            let Some(definition_id) = parts_selection().and_then(|(selected_scope, id)| {
                (selected_scope.as_ref() == Some(scope))
                    .then(|| id.strip_prefix("module:").map(str::to_owned))
                    .flatten()
            }) else {
                return;
            };
            if can_admit_mounted_module_to_pcb(
                &store.instance_selection,
                &model,
                scope,
                &module_id,
                &definition_id,
                token,
                revision,
            ) {
                open_pcb_inspector(
                    store.workspace,
                    store.panels.objects_open,
                    store.panels.inspector_open,
                );
            }
        })
    };
    let on_module_attached = {
        let mut adapter = adapter.clone();
        let parts_selection_generation = state.selection_generation();
        let parts_selection = state.selected();
        use_callback(move |request: AttachedModuleNavigation| {
            if (store.workspace)() != Workspace::Parts
                || runtime.scope().as_ref() != Some(&request.scope)
                || parts_selection_generation() != request.selection_generation
                || parts_selection()
                    != Some((
                        Some(request.scope.clone()),
                        format!("module:{}", request.definition_id),
                    ))
            {
                return;
            }
            let model = runtime.model();
            let context = TreeContext::MountedModule {
                board_id: request.scope.board_id.clone(),
                module_id: request.module_id.clone(),
            };
            if !context_is_current(&model, &request.scope, &context)
                || !can_admit_mounted_module_to_pcb(
                    &store.instance_selection,
                    &model,
                    &request.scope,
                    &request.module_id,
                    &request.definition_id,
                    request.snapshot_token,
                    request.revision,
                )
            {
                return;
            }
            adapter.selected_context.set(Some(ScopedTreeContext {
                scope: request.scope.clone(),
                context,
            }));
            adapter.anchor_scope.set(None);
            let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
            open_pcb_inspector(
                store.workspace,
                store.panels.objects_open,
                store.panels.inspector_open,
            );
        })
    };
    let on_board_placed = use_callback(move |()| {
        active_selection_kind.0.set(LayoutSelectionKind::Part);
        bridge.on_board_placed.call(());
    });

    let (Some(scope), Some(snapshot)) = (current_scope, snapshot) else {
        return rsx! {};
    };

    let mut panels = store.panels;
    let objects = rsx! {
        PartsLibraryPanel {
            snapshot: snapshot.clone(),
            scope: Some(scope.clone()),
            workspace: store.workspace,
            query: state.query(),
            selected: state.selected(),
            on_select: move |_| {
                panels.objects_open.set(false);
                panels.inspector_open.set(true);
            },
        }
    };
    let inspector = rsx! {
        PartsInspectorPanel {
            snapshot: snapshot.clone(),
            scope: Some(scope.clone()),
            query: state.query(),
            selected: state.selected(),
            selected_context: adapter.selected_context,
            on_place_controller: bridge.on_place_controller,
            on_place_component: bridge.on_place_component,
            controller_placement_enabled: (bridge.controller_placement_enabled)(),
            placement_busy: (bridge.busy)(),
            placement_error: (bridge.error)(),
            layout_target: bridge.layout_target,
            on_place_assembly: bridge.on_place_assembly,
            on_board_placed,
            on_open_module_placement,
            on_module_attached,
        }
    };
    let assembly_selection = state.assembly_selection();
    let selected = state.selected();
    let parts_summary = assembly_selection()
        .map(assembly_preset_label)
        .map(str::to_owned)
        .or_else(|| {
            selected().and_then(|(_, id)| {
                let target = id.strip_prefix("module:").unwrap_or(&id);
                snapshot
                    .document
                    .definitions
                    .iter()
                    .find(|def| def.id == target)
                    .map(|def| def.name.clone())
            })
        });
    let controller_back = (bridge.controller_back)();
    let toolbar = rsx! {
        div { class: "flex min-w-0 flex-1 flex-nowrap items-center gap-2", "data-workspace-toolbar": "parts",
            if let Some(on_back) = controller_back {
                Button { variant: ButtonVariant::Secondary, class: "flex-none whitespace-nowrap", onclick: move |_| on_back.call(()), "Back to PCB" }
            }
            if let Some(summary) = parts_summary {
                span { class: "truncate text-xs whitespace-nowrap text-muted-foreground", "{summary}" }
            }
        }
    };
    let canvas = rsx! {
        if guide.active && let Some(on_back) = controller_back {
            div { class: "flex flex-none items-center border-b border-border bg-card px-3 py-1.5",
                Button { variant: ButtonVariant::Secondary, class: "flex-none whitespace-nowrap", onclick: move |_| on_back.call(()), "Back to PCB" }
            }
        }
        PartsPreviewWorkspace {
            snapshot,
            scope: Some(scope),
            query: state.query(),
            selected: state.selected(),
        }
    };

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Parts,
            objects,
            inspector,
            toolbar,
            canvas,
            guide,
        }
    }
}

fn assembly_preset_label(preset: MatrixPresetId) -> &'static str {
    match preset {
        MatrixPresetId::MxSolder => "MX Solder",
        MatrixPresetId::MxHotswap => "MX Hotswap",
        MatrixPresetId::ChocSolder => "Choc V1 Solder",
        MatrixPresetId::ChocHotswap => "Choc V1 Hotswap",
        MatrixPresetId::MxRgb => "MX RGB",
        MatrixPresetId::ChocRgb => "Choc V1 RGB",
        MatrixPresetId::MxHotswapRgb => "MX Hotswap RGB",
        MatrixPresetId::ChocHotswapRgb => "Choc V1 Hotswap RGB",
    }
}
