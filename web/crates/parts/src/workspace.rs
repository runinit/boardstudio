//! Parts workspace root, persistent Parts state, and Parts→PCB handoff handlers.
use crate::parts::{
    AttachedModuleNavigation, GeneratorDraftStore, GeneratorPreviewDraft, MatrixPresetId,
    PartsAssemblyOrientation, PartsAssemblySelection, PartsInspectorPanel, PartsLibraryPanel,
    PartsPreviewActivation, PartsPreviewWorkspace, PartsQuery, PartsSelection,
    PartsSelectionGeneration, SwitchOrientation,
};
use crate::preview_logic::{PartsDockViewMode, parts_stage_offers_view_switch};
pub use crate::workspace_logic::can_admit_mounted_module_to_pcb;
use crate::workspace_logic::open_pcb_inspector;
use boardstudio_application::{Scope, SelectionMode};
use boardstudio_web_ui_model::{
    Workspace,
    finding_navigation::presented_findings,
    handoffs::LayoutPlacementBridge,
    selection::{SelectionAdapter, context_is_current},
    state::ActiveSelectionKind,
    tree::{LayoutSelectionKind, ScopedTreeContext, TreeContext},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_status_footer::StatusFooter,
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
    preview_3d: Signal<bool>,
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
        preview_3d: use_signal(|| false),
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

    pub fn preview_3d(self) -> Signal<bool> {
        self.preview_3d
    }

    pub fn select_mounted_module(mut self, scope: Scope, definition_id: &str) {
        self.selected
            .set(Some((Some(scope), format!("module:{definition_id}"))));
        self.selection_generation
            .with_mut(|g| *g = g.wrapping_add(1));
        self.preview_activation.with_mut(|a| *a = a.wrapping_add(1));
    }
}

/// Stage-scoped dock view-mode ownership: provides [`PartsDockViewMode`] ONLY
/// around the main-stage preview so `PartsPreviewPanel` knows the dock owns
/// the `2D | 3D` switch. Never wraps `PartsInspectorPanel`, whose embedded
/// inline preview keeps its own local toggle.
#[component]
fn PartsDockViewScope(preview_3d: Signal<bool>, children: Element) -> Element {
    use_context_provider(|| PartsDockViewMode(preview_3d));
    children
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
    // The dock owns the 2D | 3D switch for footprint/assembly previews; a
    // selected module source preview has no 2D/3D toggle. Reset to 2D whenever
    // the selected item or assembly preset changes (including across module
    // previews that unmount `PartsPreviewPanel`).
    let mut preview_3d = state.preview_3d();
    let selection_key = (scope.clone(), selected(), assembly_selection());
    let last_selection_key = use_hook(|| std::cell::RefCell::new(selection_key.clone()));
    if *last_selection_key.borrow() != selection_key {
        *last_selection_key.borrow_mut() = selection_key;
        if *preview_3d.peek() {
            preview_3d.set(false);
        }
    }
    let mut preview_3d_for_handler = preview_3d;
    let view_mode_handler = use_callback(move |show_3d: bool| preview_3d_for_handler.set(show_3d));
    let offers_view_switch = parts_stage_offers_view_switch(selected(), &scope);
    let view_mode = offers_view_switch.then_some(preview_3d());
    let on_view_mode = offers_view_switch.then_some(view_mode_handler);
    let mut open_toolbar_group = use_signal(|| None::<&'static str>);
    let active_group = if guide.active || !offers_view_switch {
        None
    } else {
        open_toolbar_group()
    };
    let leading = controller_back.map(|on_back| {
        rsx! {
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                onclick: move |_| on_back.call(()),
                "Back to PCB"
            }
        }
    });
    let trailing = parts_summary.map(|summary| {
        rsx! {
            if offers_view_switch || controller_back.is_some() {
                span { class: "layout-toolbar-sep", "aria-hidden": "true" }
            }
            span { class: "layout-toolbar-note px-1.5", "{summary}" }
        }
    });
    let shelf_content = if active_group == Some("view") && offers_view_switch {
        let is_3d = preview_3d();
        rsx! {
            div { class: "layout-toolbar-controls", role: "group", aria_label: "Part preview mode",
                button {
                    r#type: "button",
                    class: "layout-toolbar-control",
                    aria_pressed: !is_3d,
                    onclick: move |_| view_mode_handler.call(false),
                    "2D"
                }
                button {
                    r#type: "button",
                    class: "layout-toolbar-control",
                    aria_pressed: is_3d,
                    onclick: move |_| view_mode_handler.call(true),
                    "3D"
                }
            }
        }
    } else {
        rsx! {}
    };
    let groups = if offers_view_switch {
        vec![
            boardstudio_web_ui_shared::stage_toolbar::StageToolbarGroup {
                id: "view",
                trigger_id: "m1-parts-view-trigger",
                label: "View",
                description: None,
            },
        ]
    } else {
        Vec::new()
    };
    let on_toolbar_toggle = use_callback(move |group: &'static str| {
        let next = boardstudio_web_ui_shared::stage_toolbar::toggle_stage_group(
            *open_toolbar_group.peek(),
            group,
        );
        open_toolbar_group.set(next);
    });
    let on_toolbar_close = use_callback(move |()| open_toolbar_group.set(None));
    let (toolbar, toolbar_shelf, toolbar_shelf_open) =
        boardstudio_web_ui_shared::stage_toolbar::render_stage_toolbar(
            boardstudio_web_ui_shared::stage_toolbar::StageToolbarConfig {
                group_id: None,
                shelf_id: "m1-parts-toolbar-shelf",
                aria_label: "Parts commands".to_owned(),
                groups,
                active_group,
                on_toggle: on_toolbar_toggle,
                on_close: on_toolbar_close,
                leading,
                trailing,
                shelf_content,
                visible: !guide.active,
            },
        );
    let presented = presented_findings(&snapshot.scene.findings, &snapshot.document);
    let status = StatusFooter::from_findings(&presented).summary(100.0, view_mode, on_view_mode);
    let canvas = rsx! {
        if guide.active && let Some(on_back) = controller_back {
            div { class: "flex flex-none items-center border-b border-border bg-card px-3 py-1.5",
                Button { variant: ButtonVariant::Secondary, class: "flex-none whitespace-nowrap", onclick: move |_| on_back.call(()), "Back to PCB" }
            }
        }
        PartsDockViewScope { preview_3d,
            PartsPreviewWorkspace {
                snapshot,
                scope: Some(scope),
                query: state.query(),
                selected: state.selected(),
            }
        }
    };

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Parts,
            objects,
            inspector,
            toolbar: Some(toolbar),
            toolbar_shelf,
            toolbar_shelf_open,
            canvas,
            status,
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
