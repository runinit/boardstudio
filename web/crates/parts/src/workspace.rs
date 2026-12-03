//! Parts workspace root, persistent Parts state, and Parts→PCB handoff handlers.
use crate::parts::pan_zoom::PartsStagePanZoom;
use crate::parts::{
    AttachedModuleNavigation, GeneratorDraftStore, GeneratorPreviewDraft, MatrixPresetId,
    PartsAssemblyOrientation, PartsAssemblySelection, PartsInspectorPanel, PartsLibraryPanel,
    PartsPreviewActivation, PartsPreviewWorkspace, PartsQuery, PartsSelection,
    PartsSelectionGeneration, SwitchOrientation,
};
use crate::preview_logic::{
    PartsDockViewMode, PartsStageViewLayers, StageLayersSnapshot, Visibility,
    parts_stage_offers_view_switch, toggle_layer_in, visible_hidden,
};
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
    canvas_status_footer::{CanvasBottomDock, StatusFooter},
    panels::{PanelSide, WorkspacePanelTabs, select_panel},
    stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, stage_separator,
        stage_view_shelf, use_stage_toolbar_state,
    },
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
    view_generation: Signal<u64>,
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
        view_generation: use_signal(|| 0),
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

    pub fn view_generation(self) -> Signal<u64> {
        self.view_generation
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

/// Stage-scoped dock view-mode, layer-visibility, and pan/zoom ownership:
/// provided ONLY around the main-stage preview so `PartsWorkspace` owns the
/// `View` shelf + `CanvasBottomDock` controls. Never wraps `PartsInspectorPanel`,
/// whose embedded inline preview keeps its own local controls.
#[component]
fn PartsDockViewScope(
    preview_3d: Signal<bool>,
    stage_layers: PartsStageViewLayers,
    stage_pan_zoom: PartsStagePanZoom,
    children: Element,
) -> Element {
    use_context_provider(|| PartsDockViewMode(preview_3d));
    use_context_provider(|| stage_layers);
    use_context_provider(|| stage_pan_zoom);
    children
}

#[component]
fn PartsViewShelf(
    preview_3d: bool,
    on_view_mode: EventHandler<bool>,
    stage_layers: PartsStageViewLayers,
) -> Element {
    let snapshot = (stage_layers.layers)();
    let visibility = (stage_layers.visibility)();
    let hidden = visible_hidden(&snapshot.definition_id, &visibility);
    let def_id = snapshot.definition_id;
    rsx! {
        {stage_view_shelf("Part preview mode", preview_3d, on_view_mode, None)}
        if !preview_3d && !snapshot.layers.is_empty() {
            {stage_separator()}
            div {
                id: "m1-parts-preview-layers-list",
                class: "layout-toolbar-controls",
                role: "group",
                aria_label: "Preview layers",
                for layer in snapshot.layers {
                    {
                        let layer_id = layer.id.clone();
                        let layer_def = def_id.clone();
                        let visible = !hidden.contains(&layer_id);
                        let action = if visible { "Hide" } else { "Show" };
                        rsx! {
                            button {
                                key: "{layer.id}",
                                r#type: "button",
                                class: "layout-toolbar-control",
                                aria_label: format!("{action} {}", layer.label),
                                aria_pressed: visible,
                                onclick: move |_| toggle_layer_in(stage_layers.visibility, &layer_def, &layer_id),
                                "{layer.label}"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PartsBottomDock(
    errors: usize,
    warnings: usize,
    detail: String,
    view_mode: Option<bool>,
    on_view_mode: Option<EventHandler<bool>>,
    stage_pan_zoom: PartsStagePanZoom,
) -> Element {
    let on_zoom_out = use_callback({
        let pan_zoom = stage_pan_zoom.clone();
        move |()| pan_zoom.step_zoom(-1.0)
    });
    let on_zoom_in = use_callback({
        let pan_zoom = stage_pan_zoom.clone();
        move |()| pan_zoom.step_zoom(1.0)
    });
    let on_zoom_reset = use_callback({
        let pan_zoom = stage_pan_zoom.clone();
        move |()| pan_zoom.reset()
    });
    let active_2d = (view_mode != Some(true))
        .then(|| stage_pan_zoom.active_camera())
        .flatten();
    if let Some((_, cam)) = active_2d {
        let zoom_percent = cam.zoom * 100.0;
        let app_zoom = boardstudio_web_ui_model::try_use_app_store()
            .map_or(1.0, |store| store.camera.read().zoom);
        let zoom_scale_ratio = if app_zoom > 0.0 && app_zoom.is_finite() {
            cam.zoom / app_zoom
        } else {
            1.0
        };
        rsx! {
            CanvasBottomDock {
                findings_errors: errors,
                findings_warnings: warnings,
                findings_detail: detail,
                view_mode,
                on_view_mode,
                zoom_percent,
                zoom_scale_ratio,
                on_zoom_out: Some(on_zoom_out),
                on_zoom_in: Some(on_zoom_in),
                on_zoom_reset: Some(on_zoom_reset),
                on_fit_board: Some(on_zoom_reset),
            }
        }
    } else {
        rsx! {
            CanvasBottomDock {
                findings_errors: errors,
                findings_warnings: warnings,
                findings_detail: detail,
                view_mode,
                on_view_mode,
                zoom_percent: 100.0,
            }
        }
    }
}

#[component]
pub fn PartsWorkspace(#[props(default)] guide: ChromeGuideSlots) -> Element {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:parts_mount");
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
                open_pcb_inspector(store.workspace, store.panels);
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
            open_pcb_inspector(store.workspace, store.panels);
        })
    };
    let on_board_placed = use_callback(move |()| {
        active_selection_kind.0.set(LayoutSelectionKind::Part);
        bridge.on_board_placed.call(());
    });
    let mut preview_3d = state.preview_3d();
    let assembly_selection = state.assembly_selection();
    let selected = state.selected();
    let selection_key = (current_scope.clone(), selected(), assembly_selection());
    let mut preview_3d_for_handler = preview_3d;
    let view_mode_handler = use_callback(move |show_3d: bool| preview_3d_for_handler.set(show_3d));
    let toolbar_visible = !guide.active
        && current_scope
            .as_ref()
            .is_some_and(|scope| parts_stage_offers_view_switch(selected(), scope));
    let toolbar_state = use_stage_toolbar_state(toolbar_visible);
    let stage_layers = PartsStageViewLayers {
        layers: use_signal(StageLayersSnapshot::default),
        visibility: use_signal(Visibility::default),
    };
    let stage_pan_zoom = PartsStagePanZoom::new();

    let panels = store.panels;
    let on_open_customize = use_callback(move |()| {
        select_panel(panels, Some(PanelSide::Inspector));
    });

    let (Some(scope), Some(snapshot)) = (current_scope, snapshot) else {
        return rsx! {};
    };
    let objects = rsx! {
        PartsLibraryPanel {
            snapshot: snapshot.clone(),
            scope: Some(scope.clone()),
            workspace: store.workspace,
            query: state.query(),
            selected: state.selected(),
            view_generation: state.view_generation(),
            selected_context: adapter.selected_context,
            on_place_controller: bridge.on_place_controller,
            on_place_component: bridge.on_place_component,
            controller_placement_enabled: (bridge.controller_placement_enabled)(),
            placement_busy: (bridge.busy)(),
            placement_error: (bridge.error)(),
            layout_target: bridge.layout_target,
            on_place_assembly: bridge.on_place_assembly,
            on_open_customize,
        }
    };
    let inspector = rsx! {
        PartsInspectorPanel {
            snapshot: snapshot.clone(),
            scope: Some(scope.clone()),
            query: state.query(),
            selected: state.selected(),
            selected_context: adapter.selected_context,
            on_place_assembly: bridge.on_place_assembly,
            on_board_placed,
            on_open_module_placement,
            on_module_attached,
            workspace: Some(store.workspace),
            view_generation: Some(state.view_generation()),
            on_created: Some(on_open_customize),
        }
    };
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
    use_effect(use_reactive((&selection_key,), move |_| {
        if *preview_3d.peek() {
            preview_3d.set(false);
        }
    }));
    let offers_view_switch = parts_stage_offers_view_switch(selected(), &scope);
    let view_mode = offers_view_switch.then_some(preview_3d());
    let on_view_mode = offers_view_switch.then_some(view_mode_handler);
    let active_group = toolbar_state.active();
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
                {stage_separator()}
            }
            span { class: "layout-toolbar-note px-1.5", "{summary}" }
        }
    });
    let shelf_content = if active_group == Some("view") && offers_view_switch {
        rsx! {
            PartsViewShelf {
                preview_3d: preview_3d(),
                on_view_mode: view_mode_handler,
                stage_layers,
            }
        }
    } else {
        rsx! {}
    };
    let groups = if offers_view_switch {
        vec![StageToolbarGroup::new(
            "view",
            "m1-parts-view-trigger",
            "View",
        )]
    } else {
        Vec::new()
    };
    let (toolbar, toolbar_shelf, toolbar_shelf_open) = render_stage_toolbar(StageToolbarConfig {
        group_id: None,
        shelf_id: "m1-parts-toolbar-shelf",
        aria_label: "Parts commands".to_owned(),
        groups,
        active_group,
        on_toggle: toolbar_state.on_toggle,
        on_close: toolbar_state.on_close,
        leading,
        trailing,
        shelf_content,
        visible: !guide.active,
    });
    let presented = presented_findings(&snapshot.scene.findings, &snapshot.document);
    let footer = StatusFooter::from_findings(&presented);
    let status = rsx! {
        PartsBottomDock {
            errors: footer.errors,
            warnings: footer.warnings,
            detail: footer.detail,
            view_mode,
            on_view_mode,
            stage_pan_zoom: stage_pan_zoom.clone(),
        }
    };
    let canvas = rsx! {
        if guide.active && let Some(on_back) = controller_back {
            div { class: "flex flex-none items-center border-b border-border bg-card px-3 py-1.5",
                Button { variant: ButtonVariant::Secondary, class: "flex-none whitespace-nowrap", onclick: move |_| on_back.call(()), "Back to PCB" }
            }
        }
        PartsDockViewScope { preview_3d, stage_layers, stage_pan_zoom,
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
            panel_tabs: WorkspacePanelTabs::for_workspace(Workspace::Parts),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview_logic::{PreviewLayer, test_fixtures::collect_dom_attrs};
    use dioxus::core::VirtualDom;

    #[test]
    fn parts_view_shelf_exposes_preview_layers_in_2d_only() {
        fn host_2d() -> Element {
            let layers = use_signal(|| StageLayersSnapshot {
                definition_id: "mx".to_owned(),
                layers: vec![PreviewLayer {
                    id: "copper:F.Cu".to_owned(),
                    label: "F.Cu".to_owned(),
                    group: "Footprint",
                }],
            });
            let visibility = use_signal(Visibility::default);
            let on_view_mode = use_callback(|_: bool| {});
            rsx! {
                PartsViewShelf {
                    preview_3d: false,
                    on_view_mode,
                    stage_layers: PartsStageViewLayers { layers, visibility },
                }
            }
        }
        let mut dom = VirtualDom::new(host_2d);
        dom.rebuild_to_vec();
        let mut labels = Vec::new();
        let mut ids = Vec::new();
        let root = dom.base_scope().root_node();
        collect_dom_attrs(&dom, root, root.template.roots, "aria-label", &mut labels);
        collect_dom_attrs(&dom, root, root.template.roots, "id", &mut ids);
        assert!(ids.iter().any(|id| id == "m1-parts-preview-layers-list"));
        assert!(labels.iter().any(|label| label == "Preview layers"));
        assert!(labels.iter().any(|label| label == "Hide F.Cu"));
    }

    #[test]
    fn parts_bottom_dock_connects_2d_zoom_and_fit_controls() {
        fn host() -> Element {
            let stage_pan_zoom = PartsStagePanZoom::new();
            let owner = dioxus::dioxus_core::current_scope_id();
            let mut active = stage_pan_zoom.active_view_box;
            active.set(Some((owner, "-10 -10 20 20".to_owned())));
            let on_view_mode = use_callback(|_: bool| {});
            rsx! {
                PartsBottomDock {
                    errors: 0,
                    warnings: 0,
                    detail: String::new(),
                    view_mode: Some(false),
                    on_view_mode: Some(on_view_mode),
                    stage_pan_zoom,
                }
            }
        }
        let mut dom = VirtualDom::new(host);
        dom.rebuild_to_vec();
        let mut labels = Vec::new();
        let root = dom.base_scope().root_node();
        collect_dom_attrs(&dom, root, root.template.roots, "aria-label", &mut labels);
        for expected in [
            "Canvas view controls",
            "Zoom out",
            "Reset zoom",
            "Zoom in",
            "Fit board",
        ] {
            assert!(
                labels.iter().any(|label| label == expected),
                "missing {expected:?}"
            );
        }
    }
}
