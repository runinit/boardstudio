//! Keycaps vertical-slice workspace root and bounds helpers.
use crate::keycaps_scene::KeycapsView;
use boardstudio_model::model::Contour;
use boardstudio_web_ui_shared::layout_camera::key_and_contour_bounds;

use crate::{
    keycaps_fit::{self, KeycapsFitInspector},
    keycaps_navigation::{
        AcceptedNavigationSource, NavigationAdmission, RouteAction, admit_accepted_request,
        dispatch_route_with_camera_basis, focused_finding_for_admitted_route,
    },
    keycaps_scene::{KeycapsCanvas, KeycapsKeyList, project},
    keycaps_settings::{
        KeycapsBoardSettingsEditor, KeycapsEditSource, KeycapsMatrixSettingsEditor,
        KeycapsSettingsEditor, project_selected_key, use_keycaps_settings_actions,
    },
    keymap_workspace::design_stage,
    runtime::Runtime,
};
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SelectionMode, SnapshotToken};
use boardstudio_web_ui_model::{
    AppStore, ScopedOwner, Workspace,
    finding_navigation::{
        BodySelection, FindingNavigationRequest, FindingNavigationTarget, KeycapsFitSource,
        KeycapsFitState, layout_camera_basis,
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
    inspector_fields::InspectorSection,
    objects_tree::SharedObjectsTree,
    panels::{WorkspacePanelSettings, pin_inspector_on_desktop},
    stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, toggle_stage_group,
    },
    viewport_3d::assembly_viewer::AssemblyViewer3d,
    workbench_actions::{
        WorkbenchActions, design_consumer_view_mode_handler, design_key_select_handler,
        jump_to_inspector_selector, toggle_footprints,
    },
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::rc::Rc;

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
                    scene.exact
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
    let _ = store.scope.read();
    let _ = store.snapshot_meta.read();
    let _ = store.document.read();
    let _ = store.selection.read();
    let _ = store.layers.footprints.read();
    let _ = store.layers.hidden.read();
    let _ = store.instance_selection.0.read();
    let _ = store.workspace.read();
    let _ = store.panels.objects_open.read();
    let _ = store.panels.inspector_open.read();

    let adapter = use_context::<SelectionAdapter>();
    let actions = use_context::<WorkbenchActions>();
    let gesture_host = use_context::<CanvasGestureHost>();
    let panel_settings = use_context::<WorkspacePanelSettings>();
    let fallback_assembly_3d = use_signal(|| false);
    let assembly_3d = try_use_context::<Assembly3dMode>().map_or(fallback_assembly_3d, |m| m.0);
    let navigation = try_use_context::<FindingNavigator>();

    let workspace = store.workspace;
    let instance_selection = store.instance_selection;
    let model = Rc::new(runtime.model());
    let document = store.resolved_document_or(&snapshot);
    let scene = model
        .display_preview
        .clone()
        .unwrap_or_else(|| snapshot.scene.clone());

    let layout_owner = LayoutOwnerIdentity {
        scope: Some(render_scope.clone()),
        token: Some(snapshot.token),
        revision: Some(snapshot.document.revision),
        workspace: workspace(),
    };
    let current_scope = Some(render_scope.clone());
    let fit = use_clearance_assessment(&model, current_scope.as_ref());
    let focused_finding = navigation
        .as_ref()
        .and_then(|nav| nav.current_focused_finding());
    let on_finding = {
        let navigation = navigation;
        let scope = render_scope.clone();
        use_callback(move |request: FindingNavigationRequest| {
            if store.scope.peek().as_ref() != Some(&scope) {
                return;
            }
            if let Some(nav) = &navigation {
                navigate_keycaps_finding(store, nav, scope.clone(), request);
            }
        })
    };

    let keycaps_edit_source = (active_board_scope_matches(&model, &render_scope)
        && instance_selection.is_current(&model))
    .then(|| KeycapsEditSource {
        scope: render_scope.clone(),
        token: snapshot.token,
        revision: snapshot.document.revision,
    });
    let keycaps_settings_actions =
        use_keycaps_settings_actions(runtime.clone(), keycaps_edit_source, workspace);
    let projection = use_projection(
        runtime.clone(),
        Some(snapshot.token),
        current_scope,
        model.active_board_id.clone(),
    );
    let (keycaps_view, contours) = projection.map_or_else(
        || (None, Rc::from([])),
        |(view, contours)| (Some(view), contours),
    );
    let on_select_key = design_key_select_handler(
        store,
        adapter.clone(),
        render_scope.clone(),
        Workspace::Keycaps,
        false,
        move |model, scope| {
            active_board_scope_matches(model, scope) && instance_selection.is_current(model)
        },
        |model, scope, key_id| {
            model
                .accepted
                .as_ref()
                .and_then(|snapshot| project(snapshot, scope, &model.active_board_id))
                .is_some_and(|view| view.keys.iter().any(|key| key.id.as_ref() == key_id))
        },
    );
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
        workspace_bounds: keycaps_view
            .as_deref()
            .and_then(|view| keycaps_bounds(view, &contours)),
        selection_bounds: None,
    });
    let selected_part_ids = store.selection.read().part_ids.clone();
    let on_view_mode = design_consumer_view_mode_handler(
        store.runtime(),
        store.workspace,
        layout_owner,
        assembly_3d,
    );
    let on_toggle_footprints = toggle_footprints(store.layers);
    let footprints_visible =
        (store.layers.footprints)() && !(store.layers.hidden)().contains("Footprints");
    let mut open_toolbar_group = use_signal(|| None::<&'static str>);
    let active_group = if guide.active {
        None
    } else {
        open_toolbar_group()
    };
    let inspect_open = store.panels.inspector_open;
    let inspector_settings = panel_settings.inspector;
    let selection_empty = selected_part_ids.is_empty();
    let toolbar_shelf_content = match active_group {
        Some("keycap") => rsx! {
            div { class: "layout-toolbar-controls", role: "group", aria_label: "Keycaps tools",
                for (name, selector) in [
                    ("Profile", "[aria-label^='Keycap overrides for '] [data-slot='select-trigger'][aria-label^='Profile override for ']"),
                    ("Legend", "[aria-label^='Keycap overrides for '] [aria-label^='Legend for ']"),
                    ("Color", "[aria-label^='Keycap overrides for '] [aria-label^='Keycap color for ']"),
                ] {
                    button {
                        key: "{name}",
                        r#type: "button",
                        class: "layout-toolbar-control",
                        aria_label: name,
                        disabled: selection_empty,
                        onclick: move |_| {
                            jump_to_inspector_selector(store, workspace, inspect_open, inspector_settings, selector, false);
                        },
                        "{name}"
                    }
                }
            }
        },
        Some("view") => {
            let is_3d = assembly_3d();
            rsx! {
                div { class: "layout-toolbar-controls", role: "group", aria_label: "Keycaps view",
                    button {
                        r#type: "button",
                        class: "layout-toolbar-control",
                        aria_pressed: !is_3d,
                        onclick: move |_| on_view_mode.call(false),
                        "2D"
                    }
                    button {
                        r#type: "button",
                        class: "layout-toolbar-control",
                        aria_pressed: is_3d,
                        onclick: move |_| on_view_mode.call(true),
                        "3D"
                    }
                    if !is_3d {
                        span { class: "layout-toolbar-sep", "aria-hidden": "true" }
                        button {
                            r#type: "button",
                            class: "layout-toolbar-control",
                            aria_pressed: footprints_visible,
                            onclick: move |_| on_toggle_footprints.call(()),
                            "Footprints"
                        }
                    }
                }
            }
        }
        _ => rsx! {},
    };
    let on_toolbar_toggle = use_callback(move |group: &'static str| {
        let next = toggle_stage_group(*open_toolbar_group.peek(), group);
        open_toolbar_group.set(next);
    });
    let on_toolbar_close = use_callback(move |()| open_toolbar_group.set(None));
    let (toolbar, toolbar_shelf, toolbar_shelf_open) = render_stage_toolbar(StageToolbarConfig {
        group_id: None,
        shelf_id: "m1-keycaps-toolbar-shelf",
        aria_label: "Keycaps commands".to_owned(),
        groups: vec![
            StageToolbarGroup {
                id: "keycap",
                trigger_id: "m1-keycaps-edit-trigger",
                label: "Keycap",
                description: None,
            },
            StageToolbarGroup {
                id: "view",
                trigger_id: "m1-keycaps-view-trigger",
                label: "View",
                description: None,
            },
        ],
        active_group,
        on_toggle: on_toolbar_toggle,
        on_close: on_toolbar_close,
        leading: None,
        trailing: None,
        shelf_content: toolbar_shelf_content,
        visible: !guide.active,
    });
    let selected_key_id = selected_part_ids.first().cloned();
    let mechanical_layer_ids =
        current_case_layer_ids(&runtime, &render_scope, &snapshot).unwrap_or_else(|| Rc::from([]));
    let settings_editor = keycaps_view.as_deref().and_then(|view| {
        let selected = project_selected_key(&document, view, selected_key_id.as_deref())?;
        keycaps_settings_actions
            .clone()
            .map(|actions| (selected, actions))
    });

    let objects_view = rsx! {
        SharedObjectsTree {
            selected_context: adapter.selected_context,
            on_select: actions.select_tree,
            on_navigate: actions.navigate,
            on_nudge: actions.nudge_tree,
        }
        if let (Some(view), Some(actions)) = (keycaps_view.clone(), keycaps_settings_actions.clone()) {
            div { class: "max-h-[35%] flex-none overflow-auto border-t border-border px-4 py-3 max-[760px]:max-h-none",
                KeycapsBoardSettingsEditor { settings: view.board_settings.clone(), actions }
            }
        }
    };
    let inspector_view = if let Some(view) = keycaps_view.clone() {
        let selected_title = selected_key_id
            .as_deref()
            .and_then(|id| view.keys.iter().find(|k| k.id.as_ref() == id))
            .map_or_else(
                || "Select a key".to_owned(),
                |k| format!("{} · key", k.reference),
            );
        rsx! {
            section { class: "flex min-w-0 flex-col gap-3 px-6 py-4 text-foreground", role: "region", "aria-label": "Keycaps inspector",
                header { class: "flex items-baseline justify-between gap-2 pb-3",
                    h2 { class: "text-2xl! font-semibold!", role: "heading", "Keycaps" }
                    span { class: "whitespace-nowrap text-sm text-muted-foreground", "{view.assigned_count}/{view.keys.len()} assigned" }
                }
                if view.keys.is_empty() { p { role: "status", "Add switches in Layout to configure keycaps." } }
                if let Some(actions) = keycaps_settings_actions {
                    InspectorSection { title: "Matrix profiles", default_open: false,
                        section { class: "grid min-w-0 gap-2 p-3 text-foreground", "aria-label": "Matrix profiles",
                            for m in view.matrices.iter() {
                                KeycapsMatrixSettingsEditor {
                                    key: "{m.id}",
                                    matrix_id: m.id.to_string(),
                                    matrix_name: m.name.to_string(),
                                    settings: m.settings.clone(),
                                    actions: actions.clone(),
                                }
                            }
                            if view.matrices.is_empty() { p { "Standalone switches use their individual profile override." } }
                        }
                    }
                }
                InspectorSection { title: selected_title, default_open: true,
                    div { class: "grid min-w-0 gap-3 pb-5",
                        KeycapsKeyList { view: view.clone(), selected_key_id, on_select_key }
                        if let Some((selected, actions)) = settings_editor {
                            KeycapsSettingsEditor { selected, actions }
                        }
                    }
                }
                KeycapsFitInspector {
                    document: Rc::new((*document).clone()),
                    state: fit.state.clone(),
                    mechanical_layer_ids,
                    on_retry: fit.on_retry,
                    on_navigate: on_finding,
                }
            }
        }
    } else {
        rsx! { section { class: "grid min-w-0 gap-2 p-3 text-foreground", "aria-label": "Selected keycap", h2 { "Keycaps unavailable" } p { "The current board has no Keycaps projection." } } }
    };
    let canvas_view = design_stage(
        assembly_3d(),
        || {
            if let Some(view) = keycaps_view {
                rsx! {
                    section { class: "flex min-h-0 min-w-0 flex-1", "aria-label": "Keycaps workspace",
                        {svg_canvas_viewport(
                            "block h-full min-h-[250px] min-w-0 w-full flex-1 touch-none bg-canvas max-[760px]:min-h-0",
                            "Physical keycaps; select a key with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                            canvas_setup.scene_bounds.bounds,
                            canvas_setup.handlers,
                            None,
                            rsx! {
                                KeycapsCanvas {
                                    view,
                                    contours,
                                    selected_ids: selected_part_ids.iter().cloned().collect(),
                                    on_select_key,
                                }
                            },
                        )}
                    }
                }
            } else {
                rsx! { p { role: "status", "Keycaps are unavailable for the current board." } }
            }
        },
        || {
            rsx! {
                AssemblyViewer3d {
                    keycaps_fit: fit.state,
                    focused_finding,
                }
            }
        },
    );

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Keycaps,
            objects: Some(objects_view),
            inspector: Some(inspector_view),
            toolbar: Some(toolbar),
            toolbar_shelf,
            toolbar_shelf_open,
            canvas: canvas_view,
            status: Some(canvas_setup.dock_state.render(None, Some(assembly_3d()), Some(on_view_mode))),
            guide,
        }
    }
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
    let Some(admitted) = admit_accepted_request(
        &request,
        NavigationAdmission {
            current_workspace: (store.workspace)(),
            owner: &owner,
            live_scope: runtime.scope().as_ref(),
            accepted: &accepted,
            fit_state: &state,
            document: &snapshot.document,
            live_mechanical_layers: live_mechanical_layers.as_deref(),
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
    let mut objects_open = store.panels.objects_open;
    let mut inspect_open = store.panels.inspector_open;
    let inspector_settings = navigator.inspector_settings;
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
        RouteAction::SelectCaseBody { scope, body_id } => {
            case_selection.clear_layer_for_scope(&scope);
            let mut body_selection = case_selection.body;
            body_selection.set(Some(BodySelection { scope, body_id }));
        }
        RouteAction::CloseObjects => {
            objects_open.set(false);
        }
        RouteAction::OpenInspector => {
            inspect_open.set(true);
        }
        RouteAction::PinInspector => {
            pin_inspector_on_desktop(inspector_settings);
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

#[cfg(test)]
#[test]
fn keycaps_mode_switch_builds_only_the_visible_surface() {
    for assembly_3d in [false, true, false] {
        let stage = design_stage(
            assembly_3d,
            || {
                assert!(!assembly_3d, "3D must skip the Keycaps SVG");
                rsx! { svg {} }
            },
            || {
                assert!(assembly_3d, "2D must skip the assembly viewer");
                rsx! { canvas {} }
            },
        );
        assert!(stage.is_ok());
    }
}
