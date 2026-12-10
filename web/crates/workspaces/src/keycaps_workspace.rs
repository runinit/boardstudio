//! Keycaps vertical-slice workspace root and bounds helpers.
use crate::keycaps_scene::{KeycapsCanvas, KeycapsView, project};
use boardstudio_model::keycaps::COLORWAY_PRESETS;
use boardstudio_model::model::{Contour, KeycapProfile, ProjectDoc};
use boardstudio_web_ui_shared::layout_camera::key_and_contour_bounds;

use crate::{
    keycaps_fit,
    keycaps_navigation::{
        AcceptedNavigationSource, NavigationAdmission, RouteAction, admit_accepted_request,
        dispatch_route_with_camera_basis, focused_finding_for_admitted_route,
    },
    keycaps_settings::{
        KeycapsEditSource, PROFILES, profile_label, use_colorway_palette_controller,
        use_keycaps_settings_actions,
    },
    runtime::Runtime,
};
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SelectionMode, SnapshotToken};
use boardstudio_web_ui_model::{
    AppStore, ScopedOwner, Workspace,
    finding_navigation::{
        FindingNavigationRequest, FindingNavigationTarget, KeycapsFitSource, KeycapsFitState,
    },
    selection::{SelectionAdapter, active_board_scope_matches},
    state::{Assembly3dMode, LayoutOwnerIdentity},
    tree::{TreeSelectRequest, accepted_board_contours, component_context_for_finding_part},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_surface::{
        CanvasGestureHost, WorkspaceCanvasInput, svg_canvas_viewport, use_workspace_canvas,
    },
    dom,
    findings_inspector::{FindingNavigator, current_case_layer_ids},
    layout_camera::layout_camera_basis,
    panels::{PanelSide, WorkspacePanelTabs, select_panel},
    tool_dock::{DockDivider, DockIcon, DockMenu, DockMenuItem, ToolDock},
    viewport_3d::{
        assembly_viewer::AssemblyViewer3d,
        morph::{board_midplane_z, render_morphed_stage, use_stage_morph},
    },
    workbench_actions::{
        design_consumer_view_mode_handler, design_key_select_handler, toggle_footprints,
    },
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::{collections::BTreeSet, rc::Rc};

mod panels;
use panels::{render_inspector, render_objects, uniform_profile};

/// Matrix targeted by dock profile edits: the selected key's matrix, or the
/// only matrix when the board has exactly one.
fn target_matrix_profile(
    document: &ProjectDoc,
    view: Option<&KeycapsView>,
    selected_key_id: Option<&str>,
) -> Option<(String, Rc<str>, Option<KeycapProfile>)> {
    let view = view?;
    let by_selected_key = selected_key_id.and_then(|key_id| {
        document
            .matrices
            .iter()
            .find(|m| m.part_ids.iter().any(|id| id == key_id))
            .and_then(|m| view.matrices.iter().find(|vm| vm.id.as_ref() == m.id))
    });
    let matrix =
        by_selected_key.or_else(|| view.matrices.first().filter(|_| view.matrices.len() == 1))?;
    Some((
        matrix.id.to_string(),
        matrix.name.clone(),
        matrix.settings.profile,
    ))
}

/// World-space bounding box of the projected Keycaps keys and board contours.
pub fn keycaps_bounds(view: &KeycapsView, contours: &[Contour]) -> Option<(f64, f64, f64, f64)> {
    key_and_contour_bounds(view.keys.iter().map(|key| (key.pose, key.size)), contours)
}

pub(crate) fn use_clearance_assessment(
    model: &ReadModel,
    current_scope: Option<&Scope>,
) -> keycaps_fit::KeycapsFitActions {
    let store = use_app_store();
    let runtime = store.runtime();
    let navigation = try_use_context::<FindingNavigator>();
    let fallback_fit = use_signal(|| None::<KeycapsFitState>);
    let fit_signal = navigation.as_ref().map_or(fallback_fit, |nav| nav.fit);
    let cad_scene = store.previews.cad_scene.read().clone();
    let keycaps_fit_source = current_scope
        .filter(|scope| active_board_scope_matches(model, scope))
        .and_then(|scope| {
            model.accepted.as_ref().map(|snapshot| {
                let case_preview_current = cad_scene.as_ref().is_some_and(|scene| {
                    scene.is_exact()
                        && scene.scope == *scope
                        && scene.token == snapshot.token
                        && scene.prepared.revision == snapshot.document.revision
                });
                KeycapsFitSource {
                    scope: scope.clone(),
                    token: snapshot.token,
                    revision: snapshot.document.revision,
                    case_preview_current,
                }
            })
        });
    keycaps_fit::use_keycaps_fit_with_state(runtime, keycaps_fit_source, fit_signal)
}

#[component]
pub fn KeycapsWorkspace(#[props(default)] guide: ChromeGuideSlots) -> Element {
    let store = use_app_store();
    // Keep the canonical Layout preview warm across this workspace's 2D <-> 3D toggles.
    boardstudio_web_ui_shared::viewport_3d::sources::use_layout_preview_retention(store.runtime());
    let render_scope = store.scope.read().clone();
    let snapshot = store.accepted_snapshot();
    match (render_scope, snapshot) {
        (Some(render_scope), Some(snapshot)) => rsx! {
            KeycapsWorkspaceBody { render_scope, snapshot, guide }
        },
        _ => rsx! {},
    }
}

#[component]
fn KeycapsWorkspaceBody(
    render_scope: Scope,
    snapshot: AcceptedSnapshot,
    guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    let runtime = store.runtime();
    let _ = store.selection.read();
    let _ = store.instance_selection.0.read();

    let adapter = use_context::<SelectionAdapter>();
    let fallback_assembly_3d = use_signal(|| false);
    let assembly_3d = try_use_context::<Assembly3dMode>().map_or(fallback_assembly_3d, |m| m.0);
    let navigation = try_use_context::<FindingNavigator>();
    let colorway_palettes = use_colorway_palette_controller();

    let instance_selection = store.instance_selection;
    let model = runtime.model();
    let document = store.resolved_document_or(&snapshot);
    let layout_owner = boardstudio_web_ui_model::selection::layout_owner_for_workspace(
        &runtime,
        Workspace::Keycaps,
    );
    let fit = use_clearance_assessment(&model, Some(&render_scope));
    let on_finding = use_finding_navigation(store, navigation, render_scope.clone());

    let keycaps_edit_source = (active_board_scope_matches(&model, &render_scope)
        && instance_selection.is_current(&model))
    .then(|| KeycapsEditSource {
        scope: render_scope.clone(),
        token: snapshot.token,
        revision: snapshot.document.revision,
    });
    let actions =
        use_keycaps_settings_actions(runtime.clone(), keycaps_edit_source, store.workspace);
    let projection = use_projection(
        runtime.clone(),
        Some(snapshot.token),
        Some(render_scope.clone()),
        model.active_board_id.clone(),
    );
    let (keycaps_view, contours) = projection.map_or_else(
        || (None, Rc::from([])),
        |(view, contours)| (Some(view), contours),
    );
    let on_select_key = design_key_select_handler(
        store,
        adapter,
        render_scope.clone(),
        Workspace::Keycaps,
        false,
        move |model, scope| {
            active_board_scope_matches(model, scope) && instance_selection.is_current(model)
        },
        crate::keycaps_scene::use_board_key_selection(&snapshot, &model.active_board_id),
    );
    let selected_key_id = store.selection.read().part_ids.first().cloned();
    let on_view_mode = design_consumer_view_mode_handler(
        store.runtime(),
        store.workspace,
        layout_owner.clone(),
        assembly_3d,
    );
    let view = keycaps_view.as_deref();
    let selected_key_id = selected_key_id.as_deref();
    // ToolDock flyouts mirroring the reference `TOOLBARS.keycaps` lanes
    // (Profile > | Keycap > | View >). Profile edits target the selected
    // key's matrix (or the only matrix); the Keycap menu applies a board
    // colorway with live swatch previews.
    let target_matrix = target_matrix_profile(&document, view, selected_key_id);
    let matrix_count = view.map_or(0, |v| v.matrices.len());
    let on_toggle_footprints = toggle_footprints(store.layers);
    let footprints_visible =
        (store.layers.footprints)() && !(store.layers.hidden)().contains("Footprints");
    let is_3d = assembly_3d();
    let board_colors = document
        .keycaps
        .as_ref()
        .and_then(|keycaps| keycaps.boards.get(render_scope.board_id.as_str()))
        .map(|settings| (settings.color.clone(), settings.legend_color.clone()));
    let panels = store.panels;
    let on_open_layers = use_callback(move |()| {
        select_panel(panels, Some(PanelSide::Objects));
    });
    let keycaps_dock = rsx! {
        ToolDock { aria_label: "Keycaps tools",
            DockMenu { id: "profile", label: "Profile".to_owned(), icon: DockIcon::Keycap,
                if let (Some((matrix_id, matrix_name, current)), Some(settings)) =
                    (target_matrix.clone(), actions.clone())
                {
                    for profile in PROFILES {
                        {
                            let label = profile_label(profile).to_owned();
                            let matrix_id = matrix_id.clone();
                            let settings = settings.clone();
                            rsx! {
                                DockMenuItem {
                                    key: "{label}",
                                    label: label,
                                    icon: Some(DockIcon::Keycap),
                                    checked: Some(current == Some(profile)),
                                    onclick: move |_| {
                                        settings.set_matrix_profile(matrix_id.clone(), Some(profile));
                                    },
                                }
                            }
                        }
                    }
                    span { class: "dock-note", "Matrix · {matrix_name}" }
                } else if matrix_count > 1 {
                    DockMenuItem {
                        label: "Select a key to choose which matrix profile to edit".to_owned(),
                        disabled: true,
                        onclick: move |_| {},
                    }
                } else {
                    DockMenuItem {
                        label: "Add a matrix in Layout to set a profile".to_owned(),
                        disabled: true,
                        onclick: move |_| {},
                    }
                }
            }
            DockDivider {}
            DockMenu { id: "keycap", label: "Keycap".to_owned(), icon: DockIcon::Keycap,
                for preset in COLORWAY_PRESETS.iter() {
                    {
                        let name = preset.name.to_owned();
                        let swatch = format!(
                            "background:linear-gradient(90deg,{} 0 50%,{} 50% 100%)",
                            preset.chips[0],
                            preset.chips[2],
                        );
                        let active = board_colors.as_ref().is_some_and(|(color, legend)| {
                            preset.cap.eq_ignore_ascii_case(color)
                                && preset.legend.eq_ignore_ascii_case(legend)
                        });
                        let no_actions = actions.is_none();
                        let board_id = render_scope.board_id.clone();
                        let cap = preset.cap.to_owned();
                        let legend = preset.legend.to_owned();
                        let settings = actions.clone();
                        rsx! {
                            DockMenuItem {
                                key: "{name}",
                                label: name,
                                icon: Some(DockIcon::Keycap),
                                swatch_style: Some(swatch),
                                checked: Some(active),
                                disabled: no_actions,
                                onclick: move |_| {
                                    if let Some(settings) = settings.as_ref() {
                                        settings.set_board_colorway(
                                            board_id.clone(),
                                            cap.clone(),
                                            legend.clone(),
                                        );
                                    }
                                },
                            }
                        }
                    }
                }
            }
            DockDivider {}
            DockMenu { id: "view", label: "View".to_owned(), icon: DockIcon::Eye,
                DockMenuItem {
                    label: "2D".to_owned(), icon: Some(DockIcon::Grid),
                    checked: Some(!is_3d),
                    onclick: move |_| on_view_mode.call(false),
                }
                DockMenuItem {
                    label: "3D".to_owned(), icon: Some(DockIcon::Cube),
                    checked: Some(is_3d),
                    onclick: move |_| on_view_mode.call(true),
                }
                if !is_3d {
                    DockMenuItem {
                        label: "Footprints".to_owned(), icon: Some(DockIcon::Layers),
                        checked: Some(footprints_visible),
                        keep_open: true,
                        onclick: move |_| on_toggle_footprints.call(()),
                    }
                }
                DockMenuItem {
                    label: "Layers…".to_owned(), icon: Some(DockIcon::Layers),
                    onclick: move |_| on_open_layers.call(()),
                }
            }
        }
    };
    let mechanical_layer_ids =
        current_case_layer_ids(&runtime, &render_scope, &snapshot).unwrap_or_else(|| Rc::from([]));
    let uniform_profile = view.and_then(uniform_profile);
    let objects = render_objects(
        view,
        &document,
        actions.as_ref(),
        uniform_profile,
        &fit,
        mechanical_layer_ids,
        on_finding,
    );
    let inspector = render_inspector(
        view,
        &document,
        selected_key_id,
        actions.as_ref(),
        colorway_palettes,
        uniform_profile,
    );
    rsx! {
        KeycapsStage2d {
            render_scope,
            snapshot,
            layout_owner,
            assembly_3d,
            view: keycaps_view,
            contours,
            keycaps_fit: fit.state,
            on_select_key,
            on_view_mode,
            objects,
            inspector,
            tool_dock: keycaps_dock,
            guide,
        }
    }
}

/// 2D/3D stage shell mirroring `KeymapStage2d`: owns the canvas hook, the
/// memoized bounds/target-Z projections and the morph controller, so key
/// selection, settings and toolbar edits above never re-run stage setup.
#[component]
fn KeycapsStage2d(
    render_scope: Scope,
    snapshot: AcceptedSnapshot,
    layout_owner: LayoutOwnerIdentity,
    assembly_3d: Signal<bool>,
    view: Option<Rc<KeycapsView>>,
    contours: Rc<[Contour]>,
    keycaps_fit: Option<KeycapsFitState>,
    on_select_key: EventHandler<String>,
    on_view_mode: EventHandler<bool>,
    objects: Element,
    inspector: Element,
    tool_dock: Element,
    guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    let gesture_host = use_context::<CanvasGestureHost>();
    let boardstudio_web_ui_model::store::WorkspaceFrame {
        model,
        document,
        scene,
        ..
    } = store.workspace_frame(&snapshot, Workspace::Keycaps);
    let document_key = boardstudio_web_ui_model::PtrArc(document.clone());
    let selected_ids: BTreeSet<_> = store.selection.read().part_ids.iter().cloned().collect();
    // Memoized world-space bounds and midplane: `use_workspace_canvas` and
    // the morph controller below re-run only when the view, contours or
    // keycap configuration actually change.
    let workspace_bounds = use_memo(use_reactive((&view, &contours), |(view, contours)| {
        view.as_deref()
            .and_then(|view| keycaps_bounds(view, &contours))
    }));
    let target_z = use_memo(use_reactive(
        (&document_key, &render_scope.board_id),
        |(document, board_id)| board_midplane_z(&document, &board_id),
    ));
    let canvas_setup = use_workspace_canvas(WorkspaceCanvasInput {
        store,
        model: &model,
        snapshot: &snapshot,
        document: document.clone(),
        scene,
        render_scope: &render_scope,
        layout_owner: &layout_owner,
        active_workspace: Workspace::Keycaps,
        assembly_3d,
        gesture_host: Some(&gesture_host),
        workspace_bounds: workspace_bounds(),
        selection_bounds: None,
    });
    let is_3d = assembly_3d();
    let focused_finding = try_use_context::<FindingNavigator>()
        .as_ref()
        .and_then(|nav| nav.current_focused_finding());
    let morph = use_stage_morph(
        is_3d,
        view.is_some(),
        store.camera,
        canvas_setup.scene_bounds.bounds,
        canvas_setup.surface_size,
        target_z(),
    );
    let render_keycaps_2d = |handlers| {
        if let Some(view) = view.clone() {
            let selected = selected_ids.clone();
            rsx! {
                section { class: "flex min-h-0 min-w-0 flex-1", "aria-label": "Keycaps workspace",
                    {svg_canvas_viewport(
                        "block h-full min-h-[250px] min-w-0 w-full flex-1 touch-none bg-canvas max-[760px]:min-h-0",
                        "Physical keycaps; select a key with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                        canvas_setup.scene_bounds.bounds,
                        handlers,
                        None,
                        rsx! {
                            KeycapsCanvas {
                                view,
                                contours: contours.clone(),
                                selected_ids: selected,
                                on_select_key,
                            }
                        },
                    )}
                }
            }
        } else {
            rsx! { p { role: "status", "Keycaps are unavailable for the current board." } }
        }
    };
    let canvas_view = render_morphed_stage(
        morph.view(),
        || render_keycaps_2d(canvas_setup.handlers),
        || render_keycaps_2d(Some(morph.inert_handlers)),
        || {
            rsx! {
                AssemblyViewer3d {
                    keycaps_fit,
                    focused_finding,
                    morph_tween: morph.tween,
                    on_morph_settled: Some(morph.on_settled),
                    on_first_frame: Some(morph.on_first_frame),
                }
            }
        },
    );

    let _ = &canvas_setup.dock_state;

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Keycaps,
            panel_tabs: WorkspacePanelTabs::for_workspace(Workspace::Keycaps),
            objects: Some(objects),
            inspector: Some(inspector),
            tool_dock: Some(tool_dock),
            canvas: canvas_view,
            guide,
        }
    }
}

fn use_finding_navigation(
    store: AppStore,
    navigation: Option<FindingNavigator>,
    scope: Scope,
) -> EventHandler<FindingNavigationRequest> {
    use_callback(move |request: FindingNavigationRequest| {
        if store.scope.peek().as_ref() != Some(&scope) {
            return;
        }
        if let Some(nav) = &navigation {
            navigate_keycaps_finding(store, nav, scope.clone(), request);
        }
    })
}

fn navigate_keycaps_finding(
    store: AppStore,
    navigator: &FindingNavigator,
    scope: Scope,
    request: FindingNavigationRequest,
) {
    let runtime = store.runtime();
    let model = runtime.model();
    let Some(snapshot) = model.accepted.as_ref() else {
        return;
    };
    let live_mechanical_layers = current_case_layer_ids(&runtime, &scope, snapshot);
    let fit_signal = navigator.fit;
    let Some(state) = fit_signal.peek().as_ref().cloned() else {
        return;
    };
    let Some(accepted_scope) = runtime.scope() else {
        return;
    };
    let accepted = AcceptedNavigationSource {
        scope: accepted_scope,
        session_epoch: snapshot.session_epoch,
        token: snapshot.token,
        revision: snapshot.document.revision,
        active_board_id: model.active_board_id.clone(),
    };
    let owner = ScopedOwner::lineage(scope).with_workspace(Workspace::Keycaps);
    let document = store.resolved_document_or(snapshot);
    // A Fit finding can link to its Case obstruction and to its physical key in Layout.
    let layers = if matches!(
        request.target,
        FindingNavigationTarget::MechanicalLayer { .. }
    ) {
        live_mechanical_layers.as_deref()
    } else {
        Some(&[][..])
    };
    let Some(admitted) = admit_accepted_request(
        &request,
        NavigationAdmission {
            current_workspace: (store.workspace)(),
            owner: &owner,
            live_scope: runtime.scope().as_ref(),
            accepted: &accepted,
            fit_state: &state,
            document: &document,
            live_mechanical_layers: layers,
        },
        |target| match target {
            FindingNavigationTarget::Part { part_id, .. } => {
                component_context_for_finding_part(&model, part_id)
            }
            _ => None,
        },
    ) else {
        return;
    };
    let focused = focused_finding_for_admitted_route(&request, &admitted);
    let effects = admitted.effects;
    let navigation_owner = admitted.owner;
    let source_basis = if (store.workspace)() == Workspace::Keycaps {
        navigator.svg.borrow().as_ref().and_then(|surface| {
            let (_, _, width, height) = dom::client_rect(&dom::Element::from(surface.clone()))?;
            layout_camera_basis(
                &snapshot.document,
                &snapshot.scene,
                &request.source.scope.board_id,
                (width, height),
            )
        })
    } else {
        None
    };
    let mut focused_sig = navigator.focused_finding;
    let mut pending_fit_sig = navigator.pending_layout_fit;
    focused_sig.set(focused);
    pending_fit_sig.set(None);
    let mut workspace = store.workspace;
    let select_tree = navigator.routing.select_tree;
    let case_selection = navigator.case_selection;
    let panels = navigator.panels;
    dispatch_route_with_camera_basis(effects, &request, source_basis, |effect| match effect {
        RouteAction::SetWorkspace(name) => {
            workspace.set(name);
        }
        RouteAction::SelectTree { scope, context } => {
            select_tree.call(TreeSelectRequest {
                scope,
                context,
                mode: SelectionMode::Replace,
                activate_outline: None,
            });
        }
        RouteAction::SelectCaseLayer { scope, layer_id } => {
            case_selection.select_layer(scope, layer_id);
        }
        RouteAction::CloseObjects | RouteAction::OpenInspector | RouteAction::PinInspector => {
            select_panel(panels, Some(PanelSide::Inspector));
        }
        RouteAction::QueueLayoutFit(pending) => {
            pending_fit_sig.set(Some(*pending));
        }
        RouteAction::Report(message) => {
            runtime.report(message);
        }
        RouteAction::FocusInspector => {
            navigator.focus_inspector_for_owner(navigation_owner.clone());
        }
    });
}

fn use_projection(
    runtime: Rc<Runtime>,
    accepted_token: Option<SnapshotToken>,
    current_scope: Option<Scope>,
    active_board_id: String,
) -> Option<(Rc<KeycapsView>, Rc<[Contour]>)> {
    use_memo(use_reactive(
        (&accepted_token, &current_scope, &active_board_id),
        move |(token, scope, board_id)| {
            let model = runtime.model();
            let snap = model.accepted.as_ref()?;
            if token.as_ref() != Some(&snap.token) {
                return None;
            }
            let view = project(snap, scope.as_ref()?, &board_id)?;
            Some((view, accepted_board_contours(snap, &board_id)))
        },
    ))
    .read()
    .clone()
}

#[cfg(test)]
mod behavior_tests;
