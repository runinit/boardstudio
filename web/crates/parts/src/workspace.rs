//! Parts workspace root, persistent Parts state, and Parts→PCB handoff handlers.
use crate::parts::pan_zoom::PartsStagePanZoom;
use crate::parts::{
    AttachedModuleNavigation, GeneratorPreviewDraft, GeneratorPreviewStatus, PartsInspectorPanel,
    PartsLibraryPanel, PartsPreviewWorkspace, PartsSelection, generator_settings,
};
use crate::preview_logic::{
    PartsDockViewMode, PartsStageViewLayers, PartsViewMode, StageLayersSnapshot, Visibility,
    parts_stage_offers_view_switch, toggle_layer_in, visible_hidden,
};
pub use crate::workspace_logic::can_admit_mounted_module_to_pcb;
use crate::workspace_logic::open_pcb_inspector;
use boardstudio_application::SelectionMode;
pub use boardstudio_web_ui_model::parts_state::{PartsWorkspaceState, use_parts_workspace_state};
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
    tool_dock::{DockButton, DockDivider, DockIcon, DockMenu, DockMenuItem, ToolDock},
    ui::button::{Button, ButtonVariant},
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;

/// Stage-scoped dock view-mode, layer-visibility, and pan/zoom ownership:
/// provided ONLY around the main-stage preview so `PartsWorkspace` owns the
/// `View` shelf + `CanvasBottomDock` controls. Never wraps `PartsInspectorPanel`,
/// whose embedded inline preview keeps its own local controls.
#[component]
fn PartsDockViewScope(
    view_mode: Signal<PartsViewMode>,
    stage_layers: PartsStageViewLayers,
    stage_pan_zoom: PartsStagePanZoom,
    children: Element,
) -> Element {
    use_context_provider(|| PartsDockViewMode(view_mode));
    use_context_provider(|| stage_layers);
    use_context_provider(|| stage_pan_zoom);
    children
}

/// Dedicated leaf for the Parts dock's Layers menu: footprint preview layer
/// visibility for the staged definition. Reads the stage layer signals in
/// its own scope so unrelated workspace renders never re-run the menu.
#[component]
fn PartsLayersMenu(mode: PartsViewMode, stage_layers: PartsStageViewLayers) -> Element {
    let snapshot = (stage_layers.layers)();
    let visibility = (stage_layers.visibility)();
    let hidden = visible_hidden(&snapshot.definition_id, &visibility);
    rsx! {
        DockMenu { id: "layers", label: "Layers".to_owned(), icon: DockIcon::Layers,
            if mode.shows_2d() && !snapshot.layers.is_empty() {
                for layer in &snapshot.layers {
                    {
                        let layer_id = layer.id.clone();
                        let label = layer.label.clone();
                        let definition_id = snapshot.definition_id.clone();
                        let shown = !hidden.contains(&layer_id);
                        rsx! {
                            DockMenuItem {
                                key: "{layer_id}",
                                label: label,
                                checked: Some(shown),
                                keep_open: true,
                                onclick: move |_| {
                                    toggle_layer_in(
                                        stage_layers.visibility,
                                        &definition_id,
                                        &layer_id,
                                    );
                                },
                            }
                        }
                    }
                }
            } else {
                DockMenuItem {
                    label: "Switch to 2D to view layers.".to_owned(),
                    disabled: true,
                    onclick: move |_| {},
                }
            }
        }
    }
}

#[component]
fn PartsGeneratorPill(
    selected: PartsSelection,
    selection_generation: Signal<u64>,
    workspace: Signal<Workspace>,
    mut generator_draft: Signal<Option<GeneratorPreviewDraft>>,
) -> Element {
    let runtime = use_app_store().runtime();
    let active_draft = generator_draft().filter(|draft| {
        generator_settings::owner_is_current(
            &draft.owner,
            &runtime,
            selected,
            selection_generation(),
            workspace(),
        )
    });
    let Some(draft) = active_draft else {
        return rsx! {};
    };
    let (state_attr, label, ready_payload) = match &draft.status {
        GeneratorPreviewStatus::Pending => ("pending", "Generating preview…", None),
        GeneratorPreviewStatus::Ready => (
            "unapplied",
            "Preview not applied",
            draft
                .definition
                .clone()
                .map(|def| (draft.owner.clone(), def, draft.changed_parameters.clone())),
        ),
        GeneratorPreviewStatus::Failed(_) => ("failed", "Preview failed", None),
    };
    rsx! {
        div { class: "parts-generator", "data-state": "{state_attr}",
            span { class: "parts-generator-status", role: "status",
                if state_attr == "pending" {
                    boardstudio_web_ui_shared::ui::icons::LoaderCircle { class: "animate-spin" }
                } else {
                    boardstudio_web_ui_shared::ui::icons::CircleDot {}
                }
                span { "{label}" }
            }
            if let Some((owner, candidate, changed)) = ready_payload {
                button {
                    r#type: "button",
                    class: "dock-ctrl parts-generator-apply",
                    aria_label: "Apply generator preview",
                    onclick: move |_| {
                        let resolver = generator_settings::generator_apply_resolver(
                            owner.clone(),
                            candidate.clone(),
                            changed.clone(),
                        );
                        match runtime.commit("parts-generator-settings", resolver) {
                            Ok(_) => generator_draft.set(None),
                            Err(err) => runtime.report(err.to_string()),
                        }
                    },
                    "Apply"
                }
            }
        }
        span { class: "ctrl-sep", aria_hidden: "true" }
    }
}

#[component]
fn PartsBottomDock(
    errors: usize,
    warnings: usize,
    detail: String,
    parts_view_mode: Option<PartsViewMode>,
    on_view_mode: Option<EventHandler<bool>>,
    on_split_view: Option<EventHandler<()>>,
    leading_pill: Option<Element>,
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
    let view_mode = parts_view_mode.map(|mode| mode == PartsViewMode::Model3D);
    let split_view = parts_view_mode.map(|mode| mode == PartsViewMode::Split);
    let active_2d = parts_view_mode
        .is_none_or(PartsViewMode::shows_2d)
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
                leading_pill,
                view_mode,
                on_view_mode,
                split_view,
                on_split_view,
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
                leading_pill,
                view_mode,
                on_view_mode,
                split_view,
                on_split_view,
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
        let runtime = runtime.clone();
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
    let mut view_mode_sig = state.view_mode();
    let mut last_single_view = state.last_single_view();
    let assembly_selection = state.assembly_selection();
    let selected = state.selected();
    let selection_key = (current_scope.clone(), selected(), assembly_selection());
    let view_mode_handler = use_callback(move |show_3d: bool| {
        let next = if show_3d {
            PartsViewMode::Model3D
        } else {
            PartsViewMode::Footprint2D
        };
        last_single_view.set(next);
        view_mode_sig.set(next);
    });
    let split_view_handler = use_callback(move |()| {
        if *view_mode_sig.peek() == PartsViewMode::Split {
            view_mode_sig.set(*last_single_view.peek());
        } else {
            last_single_view.set(*view_mode_sig.peek());
            view_mode_sig.set(PartsViewMode::Split);
        }
    });
    let stage_layers = PartsStageViewLayers {
        layers: use_signal(StageLayersSnapshot::default),
        visibility: use_signal(Visibility::default),
    };
    let stage_pan_zoom = PartsStagePanZoom::new();

    let panels = store.panels;
    let on_open_customize = use_callback(move |()| {
        select_panel(panels, Some(PanelSide::Inspector));
    });
    let on_open_catalog = use_callback(move |()| {
        select_panel(panels, Some(PanelSide::Objects));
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
            on_open_catalog: Some(on_open_catalog),
        }
    };
    let controller_back = (bridge.controller_back)();
    // The dock owns the 2D | 3D | Split switch for footprint/assembly previews;
    // a selected module source preview has no view toggle. Reset to 2D whenever
    // the selected item or assembly preset changes (including across module
    // previews that unmount `PartsPreviewPanel`).
    use_effect(use_reactive((&selection_key,), move |_| {
        if *view_mode_sig.peek() != PartsViewMode::Footprint2D {
            view_mode_sig.set(PartsViewMode::Footprint2D);
        }
        if *last_single_view.peek() != PartsViewMode::Footprint2D {
            last_single_view.set(PartsViewMode::Footprint2D);
        }
    }));
    let offers_view_switch = parts_stage_offers_view_switch(selected(), &scope);
    let parts_view_mode = offers_view_switch.then_some(view_mode_sig());
    let on_view_mode = offers_view_switch.then_some(view_mode_handler);
    let on_split_view = offers_view_switch.then_some(split_view_handler);
    let leading_pill = offers_view_switch.then(|| {
        rsx! {
            PartsGeneratorPill {
                selected,
                selection_generation: state.selection_generation(),
                workspace: store.workspace,
                generator_draft: state.generator_draft(),
            }
        }
    });
    let presented = presented_findings(&snapshot.scene.findings, &snapshot.document);
    let footer = StatusFooter::from_findings(&presented);
    let status = rsx! {
        PartsBottomDock {
            errors: footer.errors,
            warnings: footer.warnings,
            detail: footer.detail,
            parts_view_mode,
            on_view_mode,
            on_split_view,
            leading_pill,
            stage_pan_zoom: stage_pan_zoom.clone(),
        }
    };
    let canvas = rsx! {
        if guide.active && let Some(on_back) = controller_back {
            div { class: "flex flex-none items-center border-b border-border bg-card px-3 py-1.5",
                Button { variant: ButtonVariant::Secondary, class: "flex-none whitespace-nowrap", onclick: move |_| on_back.call(()), "Back to PCB" }
            }
        }
        PartsDockViewScope { view_mode: view_mode_sig, stage_layers, stage_pan_zoom,
            PartsPreviewWorkspace {
                snapshot,
                scope: Some(scope),
                query: state.query(),
                selected: state.selected(),
            }
        }
    };

    let _ = status;
    // ToolDock flyouts mirroring the reference `TOOLBARS.parts` lane
    // (optional Back to PCB > View > | Layers >). Renders nothing when the
    // workspace offers neither instead of a grip with no menus.
    let mode = view_mode_sig();
    let parts_dock = (controller_back.is_some() || offers_view_switch).then(|| {
        rsx! {
            ToolDock { aria_label: "Parts tools",
                if let Some(on_back) = controller_back {
                    DockButton {
                        label: "Back to PCB".to_owned(), icon: DockIcon::ArrowLeft,
                        onclick: move |_| on_back.call(()),
                    }
                    DockDivider {}
                }
                if offers_view_switch {
                    DockMenu { id: "view", label: "View".to_owned(), icon: DockIcon::Eye,
                        DockMenuItem {
                            label: "2D".to_owned(), icon: Some(DockIcon::Grid),
                            checked: Some(mode == PartsViewMode::Footprint2D),
                            onclick: move |_| {
                                if let Some(cb) = on_view_mode {
                                    cb.call(false);
                                }
                            },
                        }
                        DockMenuItem {
                            label: "3D".to_owned(), icon: Some(DockIcon::Cube),
                            checked: Some(mode == PartsViewMode::Model3D),
                            onclick: move |_| {
                                if let Some(cb) = on_view_mode {
                                    cb.call(true);
                                }
                            },
                        }
                        DockMenuItem {
                            label: "Split".to_owned(), icon: Some(DockIcon::Panel),
                            checked: Some(mode == PartsViewMode::Split),
                            onclick: move |_| {
                                if let Some(cb) = on_split_view {
                                    cb.call(());
                                }
                            },
                        }
                    }
                    DockDivider {}
                    PartsLayersMenu { mode, stage_layers }
                }
            }
        }
    });

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Parts,
            panel_tabs: WorkspacePanelTabs::for_workspace(Workspace::Parts),
            objects,
            inspector,
            tool_dock: parts_dock,
            canvas,
            guide,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview_logic::{PreviewLayer, test_fixtures::collect_dom_attrs};
    use dioxus::core::VirtualDom;

    #[test]
    fn parts_layers_menu_exposes_preview_layers_in_2d_and_split() {
        use boardstudio_web_ui_shared::tool_dock::{DockEdge, ToolDockContext};

        fn host() -> Element {
            let layers = use_signal(|| StageLayersSnapshot {
                definition_id: "mx".to_owned(),
                layers: vec![PreviewLayer {
                    id: "copper:F.Cu".to_owned(),
                    label: "F.Cu".to_owned(),
                    group: "Footprint",
                }],
            });
            let visibility = use_signal(Visibility::default);
            let open_menu = use_signal(|| Some("layers"));
            let edge = use_signal(|| DockEdge::Bottom);
            use_context_provider(|| ToolDockContext { open_menu, edge });
            rsx! {
                PartsLayersMenu {
                    mode: PartsViewMode::Split,
                    stage_layers: PartsStageViewLayers { layers, visibility },
                }
            }
        }
        let mut dom = VirtualDom::new(host);
        dom.rebuild_to_vec();
        for _ in 0..4 {
            dom.render_immediate_to_vec();
            let mut work = std::pin::pin!(dom.wait_for_work());
            let _ = std::future::Future::poll(
                work.as_mut(),
                &mut std::task::Context::from_waker(std::task::Waker::noop()),
            );
        }
        dom.render_immediate_to_vec();
        let mut labels = Vec::new();
        let mut roles = Vec::new();
        let mut checked = Vec::new();
        let root = dom.base_scope().root_node();
        collect_dom_attrs(&dom, root, root.template.roots, "aria-label", &mut labels);
        collect_dom_attrs(&dom, root, root.template.roots, "role", &mut roles);
        collect_dom_attrs(
            &dom,
            root,
            root.template.roots,
            "aria-checked",
            &mut checked,
        );
        assert!(labels.iter().any(|label| label == "Layers"));
        assert!(roles.iter().any(|role| role == "menuitemcheckbox"));
        assert!(checked.iter().any(|state| state == "true"));
    }

    #[test]
    fn parts_bottom_dock_connects_2d_zoom_split_and_fit_controls() {
        fn host() -> Element {
            let stage_pan_zoom = PartsStagePanZoom::new();
            let owner = dioxus::dioxus_core::current_scope_id();
            let mut active = stage_pan_zoom.active_view_box;
            active.set(Some((owner, "-10 -10 20 20".to_owned())));
            let on_view_mode = use_callback(|_: bool| {});
            let on_split_view = use_callback(|()| {});
            rsx! {
                PartsBottomDock {
                    errors: 0,
                    warnings: 0,
                    detail: String::new(),
                    parts_view_mode: Some(PartsViewMode::Split),
                    on_view_mode: Some(on_view_mode),
                    on_split_view: Some(on_split_view),
                    leading_pill: None,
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
