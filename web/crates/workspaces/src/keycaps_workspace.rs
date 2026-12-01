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
        KeycapsBoardSettingsEditor, KeycapsClearanceField, KeycapsEditSource,
        KeycapsMatrixSettingsEditor, KeycapsSettingsEditor, PROFILES, profile_label,
        project_selected_key, use_keycaps_settings_actions,
    },
    runtime::Runtime,
};
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SelectionMode, SnapshotToken};
use boardstudio_web_ui_model::{
    AppStore, ScopedOwner, Workspace,
    finding_navigation::{
        FindingNavigationRequest, FindingNavigationTarget, KeycapsFitSource, KeycapsFitState,
        layout_camera_basis,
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
    inspector_primitives::{DisclosureCard, KeyValueRow, SectionHeading},
    panels::{PanelSide, WorkspacePanelTabs, select_panel},
    stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, stage_choice_shelf,
        stage_view_shelf, use_stage_toolbar_state,
    },
    viewport_3d::{
        assembly_viewer::AssemblyViewer3d,
        morph::{board_midplane_z, render_morphed_stage, use_stage_morph},
    },
    workbench_actions::{
        design_consumer_view_mode_handler, design_key_select_handler, jump_to_inspector_selector,
        toggle_footprints,
    },
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::{collections::BTreeSet, rc::Rc};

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
    let _ = store.scope.read();
    let _ = store.snapshot_meta.read();
    let _ = store.document.read();
    let _ = store.selection.read();
    let _ = store.layers.footprints.read();
    let _ = store.layers.hidden.read();
    let _ = store.instance_selection.0.read();
    let _ = store.workspace.read();

    let adapter = use_context::<SelectionAdapter>();
    let fallback_assembly_3d = use_signal(|| false);
    let assembly_3d = try_use_context::<Assembly3dMode>().map_or(fallback_assembly_3d, |m| m.0);
    let navigation = try_use_context::<FindingNavigator>();

    let workspace = store.workspace;
    let instance_selection = store.instance_selection;
    let model = Rc::new(runtime.model());
    let document = store.resolved_document_or(&snapshot);

    let layout_owner = LayoutOwnerIdentity {
        scope: Some(render_scope.clone()),
        token: Some(snapshot.token),
        revision: Some(snapshot.document.revision),
        workspace: workspace(),
    };
    let current_scope = Some(render_scope.clone());
    let fit = use_clearance_assessment(&model, current_scope.as_ref());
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
        crate::keycaps_scene::use_board_key_selection(&snapshot, &model.active_board_id),
    );
    let selected_part_ids = store.selection.read().part_ids.clone();
    let on_view_mode = design_consumer_view_mode_handler(
        store.runtime(),
        store.workspace,
        layout_owner.clone(),
        assembly_3d,
    );
    let on_toggle_footprints = toggle_footprints(store.layers);
    let footprints_visible =
        (store.layers.footprints)() && !(store.layers.hidden)().contains("Footprints");
    let toolbar_state = use_stage_toolbar_state(!guide.active);
    let active_group = toolbar_state.active();
    let selection_empty = selected_part_ids.is_empty();
    let selected_key_id = selected_part_ids.first().cloned();
    let matrix_count = keycaps_view.as_deref().map_or(0, |v| v.matrices.len());
    let target_matrix = keycaps_view.as_deref().and_then(|view| {
        let by_selected_key = selected_key_id.as_deref().and_then(|key_id| {
            document
                .matrices
                .iter()
                .find(|m| m.part_ids.iter().any(|id| id == key_id))
                .and_then(|m| view.matrices.iter().find(|vm| vm.id.as_ref() == m.id))
        });
        let matrix = by_selected_key.or_else(|| {
            (view.matrices.len() == 1)
                .then(|| view.matrices.first())
                .flatten()
        })?;
        Some((matrix.id.to_string(), matrix.settings.profile))
    });
    let on_matrix_profile = {
        let target_matrix_id = target_matrix.as_ref().map(|(id, _)| id.clone());
        let actions = keycaps_settings_actions.clone();
        use_callback(move |profile: boardstudio_model::model::KeycapProfile| {
            if let (Some(matrix_id), Some(actions)) = (target_matrix_id.clone(), actions.clone()) {
                actions.set_matrix_profile(matrix_id, Some(profile));
            }
        })
    };
    let toolbar_shelf_content = match active_group {
        Some("profile") => {
            if let (Some((_, current_profile)), Some(_)) =
                (target_matrix.as_ref(), keycaps_settings_actions.as_ref())
            {
                stage_choice_shelf(
                    "Matrix keycap profile",
                    *current_profile,
                    &PROFILES.map(|profile| (profile_label(profile), profile)),
                    on_matrix_profile,
                )
            } else if matrix_count > 1 {
                rsx! { span { class: "layout-toolbar-note", "Select a key to choose which matrix profile to edit." } }
            } else {
                rsx! { span { class: "layout-toolbar-note", "Add a matrix in Layout to set a profile." } }
            }
        }
        Some("keycap") => rsx! {
            div { class: "layout-toolbar-controls", role: "group", aria_label: "Keycaps tools",
                for (name, selector) in [
                    ("Profile override", "[aria-label^='Keycap overrides for '] [data-slot='select-trigger'][aria-label^='Profile override for ']"),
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
                            jump_to_inspector_selector(store, workspace, PanelSide::Inspector, selector, false);
                        },
                        "{name}"
                    }
                }
            }
        },
        Some("view") => stage_view_shelf(
            "Keycaps view",
            assembly_3d(),
            on_view_mode,
            Some((footprints_visible, on_toggle_footprints)),
        ),
        _ => rsx! {},
    };
    let (toolbar, toolbar_shelf, toolbar_shelf_open) = render_stage_toolbar(StageToolbarConfig {
        group_id: None,
        shelf_id: "m1-keycaps-toolbar-shelf",
        aria_label: "Keycaps commands".to_owned(),
        groups: vec![
            StageToolbarGroup::new("profile", "m1-keycaps-profile-trigger", "Profile"),
            StageToolbarGroup::new("keycap", "m1-keycaps-edit-trigger", "Keycap"),
            StageToolbarGroup::new("view", "m1-keycaps-view-trigger", "View"),
        ],
        active_group,
        on_toggle: toolbar_state.on_toggle,
        on_close: toolbar_state.on_close,
        leading: None,
        trailing: None,
        shelf_content: toolbar_shelf_content,
        visible: !guide.active,
    });
    let mechanical_layer_ids =
        current_case_layer_ids(&runtime, &render_scope, &snapshot).unwrap_or_else(|| Rc::from([]));
    let settings_editor = keycaps_view.as_deref().and_then(|view| {
        let selected = project_selected_key(&document, view, selected_key_id.as_deref())?;
        keycaps_settings_actions
            .clone()
            .map(|actions| (selected, actions))
    });

    let uniform_profile = keycaps_view.as_deref().and_then(|view| {
        let profile = view.matrices.first()?.settings.profile?;
        view.matrices
            .iter()
            .all(|m| m.settings.profile == Some(profile))
            .then_some(profile)
    });
    let objects_view = if let Some(view) = keycaps_view.clone() {
        let matrix_profiles_summary = uniform_profile.map_or_else(
            || {
                if view.matrices.iter().any(|m| m.settings.profile.is_some()) {
                    "Mixed"
                } else {
                    "Unassigned"
                }
            },
            profile_label,
        );
        rsx! {
            div { class: "od-panel-stack",
                KeycapsFitInspector {
                    document: document.clone(),
                    state: fit.state.clone(),
                    mechanical_layer_ids,
                    on_retry: fit.on_retry,
                    on_navigate: on_finding,
                    key_count: view.keys.len(),
                    clearance_mm: Some(view.board_settings.clearance),
                }

                section { class: "od-panel-section", "aria-label": "Key groups",
                    SectionHeading {
                        title: "Key groups".to_owned(),
                        badge: format!("{} keys", view.keys.len()),
                    }
                    div { class: "grid gap-0.5",
                        for m in view.matrices.iter() {
                            {
                                let count = document
                                    .matrices
                                    .iter()
                                    .find(|dm| dm.id == m.id.as_ref())
                                    .map_or(0, |dm| dm.part_ids.len());
                                let prof = m.settings.profile.map_or("Unassigned", profile_label);
                                rsx! {
                                    KeyValueRow { key: "{m.id}", label: m.name.to_string(), value: format!("{count} keys · {prof}") }
                                }
                            }
                        }
                        if view.matrices.is_empty() {
                            p { class: "od-hint", "No key matrices on this board." }
                        }
                    }
                }

                section { class: "od-panel-section", "aria-label": "Board clearances",
                    SectionHeading { title: "Board clearances".to_owned() }
                    if let Some(actions) = keycaps_settings_actions.clone() {
                        KeycapsClearanceField {
                            clearance: view.board_settings.clearance,
                            actions,
                        }
                    }
                    div { class: "flex flex-col",
                        KeyValueRow { label: "Keys".to_owned(), value: format!("{}", view.keys.len()) }
                        KeyValueRow { label: "Matrices".to_owned(), value: format!("{}", view.matrices.len()) }
                        KeyValueRow { label: "Assigned legends".to_owned(), value: format!("{}/{}", view.assigned_count, view.keys.len()) }
                        KeyValueRow { label: "Profile".to_owned(), value: matrix_profiles_summary.to_owned() }
                    }
                }
            }
        }
    } else {
        rsx! {
            div { class: "od-panel-stack",
                p { class: "od-hint", role: "status", "Keycaps fit data is unavailable for the current board." }
            }
        }
    };

    let inspector_view = if let Some(view) = keycaps_view.clone() {
        let selected_ref = selected_key_id
            .as_deref()
            .and_then(|id| view.keys.iter().find(|k| k.id.as_ref() == id))
            .map(|k| k.reference.to_string());
        let matrix_ids: Vec<String> = view.matrices.iter().map(|m| m.id.to_string()).collect();

        rsx! {
            div { class: "od-panel-stack",
                if view.keys.is_empty() {
                    section { class: "od-panel-section",
                        SectionHeading { title: "Board colorway".to_owned() }
                        p { class: "od-hint", role: "status", "Add switches in Layout to style keycaps." }
                    }
                } else if let Some(actions) = keycaps_settings_actions.clone() {
                    KeycapsBoardSettingsEditor {
                        settings: view.board_settings.clone(),
                        actions: actions.clone(),
                        uniform_profile,
                        matrix_ids,
                    }
                    if !view.matrices.is_empty() {
                        DisclosureCard {
                            title: format!("Per-matrix profiles ({})", view.matrices.len()),
                            default_open: false,
                            div { class: "grid min-w-0 gap-3", "aria-label": "Matrix profiles",
                                for m in view.matrices.iter() {
                                    KeycapsMatrixSettingsEditor {
                                        key: "{m.id}",
                                        matrix_id: m.id.to_string(),
                                        matrix_name: m.name.to_string(),
                                        settings: m.settings.clone(),
                                        actions: actions.clone(),
                                    }
                                }
                            }
                        }
                    }
                }

                section { class: "od-panel-section", "aria-label": "Selected-key overrides",
                    SectionHeading {
                        title: "Selected-key overrides".to_owned(),
                        badge: selected_ref,
                    }
                    if let Some((selected, actions)) = settings_editor {
                        KeycapsSettingsEditor { selected, actions }
                    } else {
                        p { class: "od-hint", "Click a key on the canvas to override its color, legend, or size." }
                    }
                    DisclosureCard {
                        title: format!("Pick a key ({})", view.keys.len()),
                        default_open: false,
                        KeycapsKeyList { view: view.clone(), selected_key_id, on_select_key }
                    }
                }
            }
        }
    } else {
        rsx! {
            div { class: "od-panel-stack",
                SectionHeading { title: "Keycaps unavailable".to_owned() }
                p { class: "od-hint", "The current board has no Keycaps projection." }
            }
        }
    };
    rsx! {
        KeycapsStage2d {
            render_scope: render_scope.clone(),
            snapshot,
            layout_owner,
            assembly_3d,
            view: keycaps_view,
            contours,
            keycaps_fit: fit.state,
            on_select_key,
            on_view_mode,
            objects: objects_view,
            inspector: inspector_view,
            toolbar,
            toolbar_shelf,
            toolbar_shelf_open,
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
    toolbar: Element,
    toolbar_shelf: Option<Element>,
    toolbar_shelf_open: bool,
    guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    let gesture_host = use_context::<CanvasGestureHost>();
    let runtime = store.runtime();
    let model = runtime.model();
    let document = store.resolved_document_or(&snapshot);
    let document_key = boardstudio_web_ui_model::PtrArc(document.clone());
    let scene = model
        .display_preview
        .clone()
        .unwrap_or_else(|| snapshot.scene.clone());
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

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Keycaps,
            panel_tabs: WorkspacePanelTabs::for_workspace(Workspace::Keycaps),
            objects: Some(objects),
            inspector: Some(inspector),
            toolbar: Some(toolbar),
            toolbar_shelf,
            toolbar_shelf_open,
            canvas: canvas_view,
            status: Some(canvas_setup.dock_state.render(None, Some(is_3d), Some(on_view_mode))),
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
