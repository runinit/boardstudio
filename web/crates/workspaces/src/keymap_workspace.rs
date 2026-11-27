//! Keymap vertical-slice workspace root and bounds helpers.
use crate::keymap::KeymapView;
use boardstudio_model::model::Contour;
use boardstudio_web_ui_shared::layout_camera::key_and_contour_bounds;

use crate::{
    keycaps_workspace::use_clearance_assessment,
    keymap::{
        BindingEditor, BindingProjectionSources, BindingTarget, EncoderEditor, KeymapCanvas,
        KeymapNavigation, KeymapPanel, LayerSource, MacroEditor, use_binding_operations,
        use_encoder_inputs, use_layer_operations, use_macro_operations,
    },
    runtime::Runtime,
};
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    selection::{SelectionAdapter, active_board_scope_matches},
    state::{Assembly3dMode, LayoutOwnerIdentity},
    tree::accepted_board_contours,
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_surface::{
        CanvasGestureHost, WorkspaceCanvasInput, svg_canvas_viewport, use_workspace_canvas,
    },
    panels::WorkspacePanelSettings,
    pcb_wiring::SharedPcbWiring,
    stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, toggle_stage_group,
    },
    viewport_3d::assembly_viewer::AssemblyViewer3d,
    workbench_actions::{
        design_consumer_view_mode_handler, design_key_select_handler, jump_to_inspector_selector,
        toggle_footprints,
    },
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::{collections::BTreeSet, rc::Rc};

/// World-space bounding box of the projected Keymap keys and board contours.
pub fn keymap_bounds(view: &KeymapView, contours: &[Contour]) -> Option<(f64, f64, f64, f64)> {
    key_and_contour_bounds(view.keys.iter().map(|key| (key.pose, key.size)), contours)
}

#[derive(Clone, Copy)]
pub struct ActiveLayer(pub Signal<String>);

pub fn use_active_layer_provider() -> ActiveLayer {
    let active = ActiveLayer(use_signal(|| "base".to_owned()));
    use_context_provider(|| active);
    active
}

#[component]
pub fn KeymapWorkspace(#[props(default)] guide: ChromeGuideSlots) -> Element {
    let store = use_app_store();
    let render_scope = store.scope.read().clone();
    let snapshot = store.accepted_snapshot();
    match (render_scope, snapshot) {
        (Some(render_scope), Some(snapshot)) => rsx! {
            KeymapWorkspaceBody { render_scope, snapshot, guide }
        },
        _ => rsx! {},
    }
}

#[component]
fn KeymapWorkspaceBody(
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
    let gesture_host = use_context::<CanvasGestureHost>();
    let wiring = use_context::<SharedPcbWiring>();
    let panel_settings = use_context::<WorkspacePanelSettings>();
    let fallback_layer = use_signal(|| "base".to_owned());
    let ActiveLayer(layer_id) =
        try_use_context::<ActiveLayer>().unwrap_or(ActiveLayer(fallback_layer));
    let fallback_assembly_3d = use_signal(|| false);
    let assembly_3d = try_use_context::<Assembly3dMode>().map_or(fallback_assembly_3d, |m| m.0);

    let workspace = store.workspace;
    let instance_selection = store.instance_selection;
    let current_instance = Rc::new({
        let runtime = runtime.clone();
        move || instance_selection.is_current(&runtime.model())
    });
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
    let layer_source = Some(LayerSource {
        scope: render_scope.clone(),
        token: snapshot.token,
        revision: snapshot.document.revision,
    });
    let layer_actions = use_layer_operations(
        runtime.clone(),
        layer_source.clone(),
        layer_id,
        workspace,
        current_instance.clone(),
    );
    let projection = use_projection(
        runtime.clone(),
        Some(snapshot.token),
        current_scope,
        model.active_board_id.clone(),
        layer_id(),
    );
    let (view, contours) = projection.map_or_else(
        || (None, Rc::from([])),
        |(view, contours)| (Some(view), contours),
    );
    let encoders = use_encoder_inputs(
        runtime.clone(),
        layer_source.clone(),
        wiring.resolution_signal,
    );
    let binding_actions = use_binding_operations(
        runtime.clone(),
        BindingProjectionSources {
            source: layer_source.clone(),
            view: view.clone(),
            encoder_projection: encoders.projection,
            current_encoder_projection: encoders.current,
        },
        layer_id,
        workspace,
        current_instance.clone(),
    );
    let macro_actions =
        use_macro_operations(runtime.clone(), layer_source, workspace, current_instance);
    let on_select_key = design_key_select_handler(
        store,
        adapter,
        render_scope.clone(),
        Workspace::Keymap,
        true,
        active_board_scope_matches,
        move |model, scope, key_id| {
            let layer_id = layer_id();
            model
                .accepted
                .as_ref()
                .and_then(|snapshot| {
                    crate::keymap::project(snapshot, Some(scope), &model.active_board_id, &layer_id)
                })
                .is_some_and(|view| view.keys.iter().any(|key| key.id.as_ref() == key_id))
        },
    );
    let on_layer = use_keymap_layer_handler(store, render_scope.clone(), layer_id);
    let on_export = use_keymap_export_handler(
        store,
        render_scope.clone(),
        snapshot.token,
        snapshot.document.revision,
    );
    let selected_part_ids = store.selection.read().part_ids.clone();
    let selected_ids: BTreeSet<String> = selected_part_ids.iter().cloned().collect();
    let selected_key_id = selected_part_ids.first().cloned();
    let canvas_setup = use_workspace_canvas(WorkspaceCanvasInput {
        store,
        model: &model,
        snapshot: &snapshot,
        document,
        scene,
        render_scope: &render_scope,
        layout_owner: &layout_owner,
        active_workspace: Workspace::Keymap,
        assembly_3d,
        gesture_host: Some(&gesture_host),
        workspace_bounds: view
            .as_deref()
            .and_then(|view| keymap_bounds(view, &contours)),
        selection_bounds: view
            .as_deref()
            .and_then(|view| crate::keymap::selected_bounds(view, &selected_ids)),
    });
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
    let active_layer_id = layer_id();
    let inspect_open = store.panels.inspector_open;
    let inspector_settings = panel_settings.inspector;
    let toolbar_shelf_content = match active_group {
        Some("layer") => {
            if let Some(view) = view.as_ref() {
                rsx! {
                    div { class: "layout-toolbar-controls", role: "group", aria_label: "Keymap layers",
                        for (index, layer) in view.layers.iter().enumerate() {
                            {
                                let id = layer.id.to_string();
                                let label = format!("{index}: {}", layer.name);
                                let pressed = id == active_layer_id;
                                rsx! {
                                    button {
                                        key: "{id}",
                                        r#type: "button",
                                        class: "layout-toolbar-control",
                                        aria_pressed: pressed,
                                        onclick: move |_| on_layer.call(id.clone()),
                                        "{label}"
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                rsx! { span { class: "layout-toolbar-note", "No layers available" } }
            }
        }
        Some("tools") => rsx! {
            div { class: "layout-toolbar-controls", role: "group", aria_label: "Keymap tools",
                for (name, selector) in [
                    ("Assign", "[aria-label='Keymap editors'] [aria-label='Keys']"),
                    ("Macros", "[aria-label='Keymap editors'] [aria-label='Macros']"),
                    ("Encoders", "[aria-label='Keymap editors'] [aria-label='Encoders']"),
                ] {
                    button {
                        key: "{name}",
                        r#type: "button",
                        class: "layout-toolbar-control",
                        aria_label: name,
                        onclick: move |_| {
                            jump_to_inspector_selector(store, workspace, inspect_open, inspector_settings, selector, true);
                        },
                        "{name}"
                    }
                }
            }
        },
        Some("view") => {
            let is_3d = assembly_3d();
            rsx! {
                div { class: "layout-toolbar-controls", role: "group", aria_label: "Keymap view",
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
        shelf_id: "m1-keymap-toolbar-shelf",
        aria_label: "Keymap commands".to_owned(),
        groups: vec![
            StageToolbarGroup {
                id: "layer",
                trigger_id: "m1-keymap-layer-trigger",
                label: "Layer",
                description: None,
            },
            StageToolbarGroup {
                id: "tools",
                trigger_id: "m1-keymap-tools-trigger",
                label: "Tools",
                description: None,
            },
            StageToolbarGroup {
                id: "view",
                trigger_id: "m1-keymap-view-trigger",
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
    let firmware_export_enabled = view.as_ref().is_some_and(|view| !view.keys.is_empty())
        || binding_actions
            .encoder_projection
            .as_ref()
            .is_some_and(|projection| !projection.rows.is_empty());
    let objects_view = rsx! {
        if let Some(view) = view.clone() {
            KeymapNavigation {
                view,
                scope: render_scope,
                active_layer_id: layer_id(),
                selected_key_id: selected_key_id.clone(),
                layer_operations_enabled: layer_actions.enabled,
                layer_feedback: layer_actions.feedback,
                on_layer_operation: layer_actions.on_operation,
                on_layer,
                on_select_key,
            }
        } else {
            p { role: "status", "Layers are unavailable for the current board." }
        }
    };
    let inspector_view = if let Some(view) = view.clone() {
        let ba = binding_actions;
        let ma = macro_actions;
        let keys_editor = if let (Some(proj), Some(key_id)) =
            (ba.projection.as_ref(), selected_key_id.as_ref())
        {
            rsx! {
                BindingEditor {
                    label: proj.key_label.clone(),
                    active_layer_id: proj.effective_layer_id.clone(),
                    target: BindingTarget::Key { key_id: key_id.clone() },
                    value: proj.binding.clone(),
                    layers: proj.layers.clone(),
                    macros: proj.macros.clone(),
                    enabled: ba.enabled,
                    on_commit: ba.on_commit,
                }
            }
        } else {
            rsx! {}
        };
        let encoders_editor = ba.encoder_projection.as_ref().map_or_else(
            || rsx! {},
            |proj| rsx! { EncoderEditor { projection: proj.clone(), enabled: ba.enabled, on_commit: ba.on_commit } },
        );
        let macros_editor = rsx! {
            MacroEditor { macros: ma.macros, enabled: ma.enabled, error: ma.error, on_action: ma.on_action }
        };
        rsx! {
            KeymapPanel {
                view,
                selected_key_id,
                on_export,
                firmware_export_enabled,
                binding_error: ba.error,
                keys_editor,
                macros_editor,
                encoders_editor,
            }
        }
    } else {
        rsx! {
            section { class: "flex flex-1 flex-col min-w-0 min-h-0 overflow-auto px-6 py-2 text-foreground bg-card", "aria-label": "Keymap",
                p { class: "my-2 text-base text-muted-foreground", role: "status", "Keymap is unavailable for the current board." }
            }
        }
    };
    let canvas_view = design_stage(
        assembly_3d(),
        || {
            if let Some(view) = view {
                svg_canvas_viewport(
                    "block h-full min-h-[250px] min-w-0 w-full flex-1 touch-none bg-canvas max-[760px]:min-h-0",
                    "Keymap layout; select a key with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                    canvas_setup.scene_bounds.bounds,
                    canvas_setup.handlers,
                    None,
                    rsx! { KeymapCanvas { view, contours, selected_ids, on_select_key } },
                )
            } else {
                rsx! { p { class: "my-2 text-base text-muted-foreground", role: "status", "Keymap is unavailable for the current board." } }
            }
        },
        || rsx! { AssemblyViewer3d { keycaps_fit: fit.state } },
    );

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Keymap,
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

pub(crate) fn design_stage(
    assembly_3d: bool,
    render_2d: impl FnOnce() -> Element,
    render_3d: impl FnOnce() -> Element,
) -> Element {
    if assembly_3d {
        rsx! {
            div {
                id: "stage-3d",
                class: "stage-layer stage-layer-3d",
                "data-stage-mode": "3d",
                {render_3d()}
            }
        }
    } else {
        rsx! {
            div {
                id: "stage-2d",
                class: "stage-layer stage-layer-2d",
                "data-stage-mode": "2d",
                {render_2d()}
            }
        }
    }
}

fn use_projection(
    runtime: Rc<Runtime>,
    accepted_token: Option<SnapshotToken>,
    current_scope: Option<Scope>,
    active_board_id: String,
    layer_id: String,
) -> Option<(Rc<KeymapView>, Rc<[Contour]>)> {
    use_memo(use_reactive(
        (&accepted_token, &current_scope, &active_board_id, &layer_id),
        move |(token, scope, board_id, layer_id)| {
            let model = runtime.model();
            let snapshot = model.accepted.as_ref()?;
            if token.as_ref() != Some(&snapshot.token) {
                return None;
            }
            let view =
                crate::keymap::project(snapshot, scope.as_ref(), &board_id, layer_id.as_ref())?;
            Some((view, accepted_board_contours(snapshot, &board_id)))
        },
    ))
    .read()
    .clone()
}

fn use_keymap_layer_handler(
    store: AppStore,
    scope: Scope,
    mut active_layer: Signal<String>,
) -> EventHandler<String> {
    use_callback(move |layer_id: String| {
        let runtime = store.runtime();
        if *store.workspace.peek() != Workspace::Keymap
            || store.scope.peek().as_ref() != Some(&scope)
            || runtime.scope().as_ref() != Some(&scope)
        {
            return;
        }
        let model = runtime.model();
        if !active_board_scope_matches(&model, &scope) {
            return;
        }
        let Some(snapshot) = model.accepted.as_ref() else {
            return;
        };
        let exists = snapshot
            .document
            .keymap
            .as_ref()
            .filter(|map| !map.layers.is_empty())
            .map_or(layer_id == "base", |map| {
                map.layers.iter().any(|layer| layer.id == layer_id)
            });
        if exists {
            active_layer.set(layer_id);
        }
    })
}

fn use_keymap_export_handler(
    store: AppStore,
    scope: Scope,
    token: SnapshotToken,
    revision: u64,
) -> EventHandler<()> {
    use_callback(move |()| {
        let runtime = store.runtime();
        if *store.workspace.peek() != Workspace::Keymap
            || store.scope.peek().as_ref() != Some(&scope)
            || runtime.scope().as_ref() != Some(&scope)
        {
            return;
        }
        if store
            .snapshot_meta
            .peek()
            .is_none_or(|meta| meta.token != token || meta.revision != revision)
        {
            return;
        }
        let model = runtime.model();
        if !active_board_scope_matches(&model, &scope)
            || !store.instance_selection.is_current(&model)
        {
            return;
        }
        if model.accepted.as_ref().is_none_or(|accepted| {
            accepted.token != token
                || accepted.document.revision != revision
                || accepted.scene.revision != revision
        }) {
            return;
        }
        runtime.export_firmware();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{KeymapKey, KeymapView};
    use boardstudio_model::model::{Contour, Pose2, Vec2};
    use dioxus::dioxus_core::{TemplateAttribute, TemplateNode};
    use std::rc::Rc;

    #[test]
    fn keymap_uses_the_stage_id_and_mode_for_the_selected_surface() {
        for (assembly_3d, id, mode) in [
            (false, "stage-2d", "2d"),
            (true, "stage-3d", "3d"),
            (false, "stage-2d", "2d"),
        ] {
            let stage = design_stage(assembly_3d, || rsx! { svg {} }, || rsx! { canvas {} })
                .expect("stage");
            let [TemplateNode::Element { attrs, .. }] = stage.template.roots else {
                panic!("expected one stage container");
            };
            for (name, value) in [("id", id), ("data-stage-mode", mode)] {
                assert!(attrs.iter().any(|attr| matches!(
                    attr,
                    TemplateAttribute::Static { name: n, value: v, .. } if *n == name && *v == value
                )));
            }
        }
    }

    #[test]
    fn keymap_bounds_includes_rotated_keys_and_contours() {
        let empty = KeymapView {
            layers: vec![],
            keys: vec![],
        };
        assert_eq!(keymap_bounds(&empty, &[]), None);

        let view = KeymapView {
            layers: vec![],
            keys: vec![KeymapKey {
                id: Rc::from("k1"),
                reference: Rc::from("K1"),
                pose: Pose2 {
                    at: Vec2 { x: 10.0, y: 20.0 },
                    rotation: 90.0,
                },
                binding_title: Rc::from("A"),
                color: Rc::from("#ffffff"),
                size: Vec2 { x: 20.0, y: 10.0 },
                search_index: "k1 a".into(),
            }],
        };
        let contour = Contour {
            points: vec![Vec2 { x: -5.0, y: -15.0 }],
            hole: false,
        };
        let bounds = keymap_bounds(&view, &[contour]).expect("bounds");
        assert!((bounds.0 - -5.0).abs() < 1e-9);
        assert!((bounds.1 - 15.0).abs() < 1e-9);
        assert!((bounds.2 - -15.0).abs() < 1e-9);
        assert!((bounds.3 - 30.0).abs() < 1e-9);
    }
}
