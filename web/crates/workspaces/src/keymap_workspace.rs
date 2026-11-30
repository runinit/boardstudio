//! Keymap vertical-slice workspace root and bounds helpers.
use crate::keymap::KeymapView;
use boardstudio_model::model::Contour;
use boardstudio_web_ui_shared::layout_camera::key_and_contour_bounds;

use crate::{
    keycaps_workspace::use_clearance_assessment,
    keymap::{
        BindingProjectionSources, EncoderEditor, KeymapCanvas, KeymapNavigation, KeymapPanel,
        LayerSource, MacroEditor, use_binding_operations, use_encoder_inputs, use_layer_operations,
        use_macro_operations,
    },
    runtime::Runtime,
};
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::KeycapsFitState,
    selection::{SelectionAdapter, active_board_scope_matches},
    state::{Assembly3dMode, LayoutOwnerIdentity},
    tree::accepted_board_contours,
    use_app_store,
    wiring::PcbWiringResolution,
};
use boardstudio_web_ui_shared::{
    canvas_surface::{
        CanvasGestureHost, WorkspaceCanvasInput, svg_canvas_viewport, use_workspace_canvas,
    },
    panels::{PanelSide, WorkspacePanelTabs},
    pcb_wiring::SharedPcbWiring,
    stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, stage_view_shelf,
        use_stage_toolbar_state,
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
    // Keep the canonical Layout preview warm across this workspace's 2D <-> 3D toggles.
    boardstudio_web_ui_shared::viewport_3d::sources::use_layout_preview_retention(store.runtime());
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
    let _ = store.layers.footprints.read();
    let _ = store.layers.hidden.read();
    let _ = store.instance_selection.0.read();
    let _ = store.workspace.read();
    let _ = store.panels.active.read();

    let adapter = use_context::<SelectionAdapter>();
    let wiring = use_context::<SharedPcbWiring>();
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
    let model = runtime.model();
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
        crate::keycaps_scene::use_board_key_selection(&snapshot, &model.active_board_id),
    );
    let on_layer = use_keymap_layer_handler(store, render_scope.clone(), layer_id);
    let on_export = use_keymap_export_handler(
        store,
        render_scope.clone(),
        snapshot.token,
        snapshot.document.revision,
    );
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
    let active_layer_id = layer_id();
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
                for (name, selector, is_layers) in [
                    ("Assign", "[aria-label='Selected binding'] :is(button, input, [data-slot='select-trigger']), [aria-label='Selected binding']", false),
                    ("Encoders", "[aria-label='Encoder bindings'] :is(button, [data-slot='select-trigger'], summary), [aria-label='Encoder bindings']", false),
                    ("Macros", "[aria-label='Macros & encoders'] [aria-label='Add macro']", true),
                ] {
                    button {
                        key: "{name}",
                        r#type: "button",
                        class: "layout-toolbar-control",
                        aria_label: name,
                        onclick: move |_| {
                            if is_layers {
                                jump_to_inspector_selector(store, workspace, PanelSide::Objects, selector, false);
                            } else {
                                jump_to_inspector_selector(store, workspace, PanelSide::Inspector, selector, false);
                            }
                        },
                        "{name}"
                    }
                }
            }
        },
        Some("view") => stage_view_shelf(
            "Keymap view",
            assembly_3d(),
            on_view_mode,
            Some((footprints_visible, on_toggle_footprints)),
        ),
        _ => rsx! {},
    };
    let (toolbar, toolbar_shelf, toolbar_shelf_open) = render_stage_toolbar(StageToolbarConfig {
        group_id: None,
        shelf_id: "m1-keymap-toolbar-shelf",
        aria_label: "Keymap commands".to_owned(),
        groups: vec![
            StageToolbarGroup::new("layer", "m1-keymap-layer-trigger", "Layer"),
            StageToolbarGroup::new("tools", "m1-keymap-tools-trigger", "Tools"),
            StageToolbarGroup::new("view", "m1-keymap-view-trigger", "View"),
        ],
        active_group,
        on_toggle: toolbar_state.on_toggle,
        on_close: toolbar_state.on_close,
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
    let macros_list = macro_actions.macros.clone();
    let encoder_projection_for_layers = binding_actions.encoder_projection.clone();
    let macros_editor = rsx! {
        MacroEditor {
            macros: macro_actions.macros,
            enabled: macro_actions.enabled,
            error: macro_actions.error,
            on_action: macro_actions.on_action,
        }
    };
    let objects_view = rsx! {
        if let Some(view) = view.clone() {
            KeymapNavigation {
                view,
                active_layer_id: layer_id(),
                layer_operations_enabled: layer_actions.enabled,
                layer_feedback: layer_actions.feedback,
                on_layer_operation: layer_actions.on_operation,
                on_layer,
                on_select_key,
                macros: macros_list,
                encoder_projection: encoder_projection_for_layers,
                macros_editor,
            }
        } else {
            p { class: "od-hint p-3.5", role: "status", "Layers are unavailable for the current board." }
        }
    };
    let layer_index = view
        .as_ref()
        .and_then(|view| {
            view.layers
                .iter()
                .position(|layer| layer.id.as_ref() == active_layer_id)
        })
        .unwrap_or(0);
    let resolution = wiring.current_resolution(&runtime, view.is_some());
    let document = boardstudio_web_ui_model::store::PtrArc(snapshot.document.clone());
    let zmk_snippet = use_memo(use_reactive(
        (
            &document,
            &snapshot.token,
            &render_scope.board_id,
            &resolution,
            &layer_index,
        ),
        |(document, token, board_id, resolution, layer_index)| match resolution {
            PcbWiringResolution::Current { identity, plan, .. }
                if identity.token == token && identity.scope.board_id == board_id =>
            {
                boardstudio_web_runtime::firmware_request_adapter::zmk_board_layer_preview(
                    &document,
                    &plan,
                    layer_index,
                )
            }
            PcbWiringResolution::Failed { message, .. } => Err(message),
            _ => Err("Waiting for the current board’s firmware matrix order.".into()),
        },
    ));
    let inspector_view = if let Some(view) = view.clone() {
        let ba = binding_actions;
        let active_layer_name = view
            .layers
            .get(layer_index)
            .map_or_else(|| "Base".to_owned(), |layer| layer.name.to_string());
        let encoder_count = ba
            .encoder_projection
            .as_ref()
            .map_or(0, |proj| proj.rows.len());
        let encoders_editor = ba.encoder_projection.as_ref().map_or_else(
            || rsx! { p { class: "od-hint", "No rotary encoders on this board." } },
            |proj| rsx! { EncoderEditor { projection: proj.clone(), enabled: ba.enabled, on_commit: ba.on_commit } },
        );
        rsx! {
            KeymapPanel {
                view,
                active_layer_name,
                document,
                layer_index,
                zmk_snippet: zmk_snippet(),
                encoder_count,
                on_export,
                firmware_export_enabled,
                binding_error: ba.error,
                binding_enabled: ba.enabled,
                on_binding_commit: ba.on_commit,
                encoders_editor,
            }
        }
    } else {
        rsx! {
            div { class: "od-panel-stack",
                p { class: "od-hint", role: "status", "Keymap is unavailable for the current board." }
            }
        }
    };
    rsx! {
        KeymapStage2d {
            render_scope, snapshot, layout_owner, assembly_3d, view, contours,
            keycaps_fit: fit.state,
            on_select_key, on_view_mode,
            objects: objects_view,
            inspector: inspector_view,
            toolbar, toolbar_shelf, toolbar_shelf_open, guide,
        }
    }
}

/// The shared canvas hook also owns the dock's guarded zoom-to-selection
/// callback, so keep both in this stage scope when the selected keys change.
#[component]
fn KeymapStage2d(
    render_scope: Scope,
    snapshot: AcceptedSnapshot,
    layout_owner: LayoutOwnerIdentity,
    assembly_3d: Signal<bool>,
    view: Option<Rc<KeymapView>>,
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
    let model = store.runtime().model();
    let document = store.resolved_document_or(&snapshot);
    let document_key = boardstudio_web_ui_model::PtrArc(document.clone());
    let target_z = use_memo(use_reactive(
        (&document_key, &render_scope.board_id),
        |(document, board_id)| board_midplane_z(&document, &board_id),
    ));
    let scene = model
        .display_preview
        .clone()
        .unwrap_or_else(|| snapshot.scene.clone());
    let selected_ids: BTreeSet<_> = store.selection.read().part_ids.iter().cloned().collect();
    let workspace_bounds = use_memo(use_reactive((&view, &contours), |(view, contours)| {
        view.as_deref()
            .and_then(|view| keymap_bounds(view, &contours))
    }));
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
        workspace_bounds: workspace_bounds(),
        selection_bounds: view
            .as_deref()
            .and_then(|view| crate::keymap::selected_bounds(view, &selected_ids)),
    });
    let is_3d = assembly_3d();
    let morph = use_stage_morph(
        is_3d,
        view.is_some(),
        store.camera,
        canvas_setup.scene_bounds.bounds,
        canvas_setup.surface_size,
        target_z(),
    );
    let render_keymap_2d = |handlers| {
        if let Some(view) = view.clone() {
            svg_canvas_viewport(
                "block h-full min-h-[250px] min-w-0 w-full flex-1 touch-none bg-canvas max-[760px]:min-h-0",
                "Keymap layout; select a key with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                canvas_setup.scene_bounds.bounds,
                handlers,
                None,
                rsx! { KeymapCanvas { view, contours: contours.clone(), selected_ids: selected_ids.clone(), on_select_key } },
            )
        } else {
            rsx! { p { class: "my-2 text-base text-muted-foreground", role: "status", "Keymap is unavailable for the current board." } }
        }
    };
    let canvas_view = render_morphed_stage(
        morph.view(),
        || render_keymap_2d(canvas_setup.handlers),
        || render_keymap_2d(Some(morph.inert_handlers)),
        || {
            rsx! {
                AssemblyViewer3d {
                    keycaps_fit,
                    morph_tween: morph.tween,
                    on_morph_settled: Some(morph.on_settled),
                    on_first_frame: Some(morph.on_first_frame),
                }
            }
        },
    );

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Keymap,
            panel_tabs: WorkspacePanelTabs::for_workspace(Workspace::Keymap),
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
    use std::rc::Rc;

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
