//! Keymap vertical-slice workspace root and bounds helpers.
use crate::keymap::KeymapView;
use boardstudio_model::model::Contour;
use boardstudio_web_ui_shared::layout_camera::key_and_contour_bounds;

#[cfg(target_arch = "wasm32")]
use crate::{
    design_toolbar::{
        DesignCanvasInput, accepted_board_contours, design_toolbar, use_design_canvas,
    },
    keycaps_viewer::KeycapsAssemblyViewer,
    keycaps_workspace::use_clearance_assessment,
    keymap::{
        BindingEditor, BindingProjectionSources, BindingTarget, EncoderEditor, KeymapCanvas,
        KeymapNavigation, KeymapPanel, LayerActions, LayerSource, MacroEditor,
        use_binding_operations, use_encoder_inputs, use_layer_operations, use_macro_operations,
    },
    runtime::Runtime,
};
#[cfg(target_arch = "wasm32")]
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    selection::{SelectionAdapter, active_board_scope_matches},
    state::{Assembly3dMode, LayoutOwnerIdentity},
    use_app_store,
};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::{
    canvas_surface::{CanvasEventHandlers, CanvasGestureHost},
    findings_inspector::FindingNavigator,
    panels::WorkspacePanelSettings,
    pcb_wiring::SharedPcbWiring,
    workbench_actions::{InspectorActions, design_key_select_handler},
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use std::{collections::BTreeSet, rc::Rc};

/// World-space bounding box of the projected Keymap keys and board contours.
pub fn keymap_bounds(view: &KeymapView, contours: &[Contour]) -> Option<(f64, f64, f64, f64)> {
    key_and_contour_bounds(view.keys.iter().map(|key| (key.pose, key.size)), contours)
}

/// Measured pixel height of the Keymap toolbar for camera fit padding.
#[cfg(target_arch = "wasm32")]
pub fn keymap_toolbar_height() -> f64 {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            document
                .query_selector("[role='group'][aria-label='Keymap commands']")
                .ok()
                .flatten()
        })
        .map(|toolbar| toolbar.get_bounding_client_rect().height())
        .filter(|height| height.is_finite() && *height > 0.0)
        .unwrap_or(42.0)
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub struct ActiveLayer(pub Signal<String>);

#[cfg(target_arch = "wasm32")]
pub fn use_active_layer_provider() -> ActiveLayer {
    let active = ActiveLayer(use_signal(|| "base".to_owned()));
    use_context_provider(|| active);
    active
}

#[cfg(target_arch = "wasm32")]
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

#[cfg(target_arch = "wasm32")]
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
    let _ = store.camera.read();
    let _ = store.layers.footprints.read();
    let _ = store.layers.hidden.read();
    let _ = store.instance_selection.0.read();
    let _ = store.workspace.read();
    let _ = store.panels.objects_open.read();
    let _ = store.panels.inspector_open.read();

    let adapter = use_context::<SelectionAdapter>();
    let _actions = use_context::<WorkbenchActionsFallback>();
    let gesture_host = use_context::<CanvasGestureHost>();
    let wiring = use_context::<SharedPcbWiring>();
    let panel_settings = use_context::<WorkspacePanelSettings>();
    let fallback_layer = use_signal(|| "base".to_owned());
    let ActiveLayer(layer_id) =
        try_use_context::<ActiveLayer>().unwrap_or(ActiveLayer(fallback_layer));
    let fallback_assembly_3d = use_signal(|| false);
    let assembly_3d = try_use_context::<Assembly3dMode>().map_or(fallback_assembly_3d, |m| m.0);
    let _finding_navigator = try_use_context::<FindingNavigator>();

    let workspace = store.workspace;
    let instance_selection = store.instance_selection;
    let current_instance = Rc::new({
        let runtime = runtime.clone();
        move || instance_selection.is_current(&runtime.model())
    });
    let model = Rc::new(runtime.model());
    let document = store
        .resolved_document
        .read()
        .as_ref()
        .map(|doc| doc.0.clone())
        .unwrap_or_else(|| snapshot.document.clone());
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
    let canvas_setup = use_design_canvas(DesignCanvasInput {
        store,
        model: &model,
        snapshot: &snapshot,
        document,
        scene,
        render_scope: &render_scope,
        layout_owner: &layout_owner,
        active_workspace: Workspace::Keymap,
        assembly_3d,
        gesture_host: &gesture_host,
        workspace_bounds: view
            .as_deref()
            .and_then(|view| keymap_bounds(view, &contours)),
        selection_bounds: view
            .as_deref()
            .and_then(|view| crate::keymap::selected_bounds(view, &selected_ids)),
        toolbar_height: keymap_toolbar_height,
    });
    let toolbar = design_toolbar(
        store,
        layout_owner,
        assembly_3d,
        "Layers & key behaviors",
        rsx! {
            InspectorActions {
                label: "Keymap tools",
                workspace,
                inspect_open: store.panels.inspector_open,
                inspector_settings: panel_settings.inspector,
                actions: vec![
                    ("Assign", "[aria-label='Keymap editors'] [aria-label='Keys']", true),
                    ("Macros", "[aria-label='Keymap editors'] [aria-label='Macros']", true),
                    ("Encoders", "[aria-label='Keymap editors'] [aria-label='Encoders']", true),
                ],
                disabled: false,
            }
        },
    );
    let firmware_export_enabled = view.as_ref().is_some_and(|view| !view.keys.is_empty())
        || binding_actions
            .encoder_projection
            .as_ref()
            .is_some_and(|projection| !projection.rows.is_empty());
    let objects_view = objects_panel(NavigationInput {
        view: view.clone(),
        scope: render_scope,
        active_layer_id: layer_id(),
        selected_key_id: selected_key_id.clone(),
        layer_actions,
        on_layer,
        on_select_key,
    });
    let inspector_view = inspector_panel(InspectorInput {
        view: view.clone(),
        selected_key_id,
        on_export,
        firmware_export_enabled,
        binding_actions,
        macro_actions,
    });
    let canvas_view = if assembly_3d() {
        rsx! { KeycapsAssemblyViewer { keycaps_fit: fit.state } }
    } else {
        canvas_svg(CanvasInput {
            view,
            contours,
            view_box: canvas_setup.view_box,
            selected_ids,
            handlers: canvas_setup.handlers,
            on_select_key,
        })
    };

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Keymap,
            objects: Some(objects_view),
            inspector: Some(inspector_view),
            toolbar: Some(toolbar),
            canvas: canvas_view,
            status: Some(canvas_setup.status),
            guide,
        }
    }
}

#[cfg(target_arch = "wasm32")]
type WorkbenchActionsFallback = boardstudio_web_ui_shared::workbench_actions::WorkbenchActions;

#[cfg(target_arch = "wasm32")]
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

#[cfg(target_arch = "wasm32")]
struct CanvasInput {
    view: Option<Rc<KeymapView>>,
    contours: Rc<[Contour]>,
    view_box: String,
    selected_ids: BTreeSet<String>,
    handlers: CanvasEventHandlers,
    on_select_key: EventHandler<String>,
}

#[cfg(target_arch = "wasm32")]
struct InspectorInput {
    view: Option<Rc<KeymapView>>,
    selected_key_id: Option<String>,
    on_export: EventHandler<()>,
    firmware_export_enabled: bool,
    binding_actions: crate::keymap::BindingActions,
    macro_actions: crate::keymap::MacroActions,
}

#[cfg(target_arch = "wasm32")]
struct NavigationInput {
    view: Option<Rc<KeymapView>>,
    scope: Scope,
    active_layer_id: String,
    selected_key_id: Option<String>,
    layer_actions: LayerActions,
    on_layer: EventHandler<String>,
    on_select_key: EventHandler<String>,
}

#[cfg(target_arch = "wasm32")]
fn objects_panel(input: NavigationInput) -> Element {
    rsx! {
        if let Some(view) = input.view {
            KeymapNavigation {
                view,
                scope: input.scope,
                active_layer_id: input.active_layer_id,
                selected_key_id: input.selected_key_id,
                layer_operations_enabled: input.layer_actions.enabled,
                layer_feedback: input.layer_actions.feedback,
                on_layer_operation: input.layer_actions.on_operation,
                on_layer: input.on_layer,
                on_select_key: input.on_select_key,
            }
        } else {
            p { role: "status", "Layers are unavailable for the current board." }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn canvas_svg(input: CanvasInput) -> Element {
    if let Some(view) = input.view {
        let h = input.handlers;
        rsx! {
            svg {
                class: "block w-full h-full min-h-[250px] bg-canvas touch-none max-[760px]:h-[54svh] max-[760px]:min-h-[270px]",
                view_box: "{input.view_box}",
                preserve_aspect_ratio: "xMidYMid meet",
                tabindex: "0",
                role: "group",
                "aria-label": "Keymap layout; select a key with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                onmounted: h.mount,
                onpointerdown: h.start_pan,
                onpointermove: h.move_pointer,
                onpointerup: h.end_pointer,
                onpointercancel: h.cancel_pointer,
                onlostpointercapture: h.lost_capture,
                onkeydown: h.keyboard,
                onkeyup: h.key_up,
                onwheel: h.wheel,
                g { transform: "scale(1,-1)",
                    KeymapCanvas {
                        view,
                        contours: input.contours,
                        selected_ids: input.selected_ids,
                        on_select_key: input.on_select_key,
                    }
                }
            }
        }
    } else {
        rsx! { p { class: "my-2 text-base text-muted-foreground", role: "status", "Keymap is unavailable for the current board." } }
    }
}

#[cfg(target_arch = "wasm32")]
fn inspector_panel(input: InspectorInput) -> Element {
    let Some(view) = input.view else {
        return rsx! {
            section { class: "flex flex-1 flex-col min-w-0 min-h-0 overflow-auto px-6 py-2 text-foreground bg-card", "aria-label": "Keymap",
                p { class: "my-2 text-base text-muted-foreground", role: "status", "Keymap is unavailable for the current board." }
            }
        };
    };
    let ba = input.binding_actions;
    let ma = input.macro_actions;
    let keys_editor = if let (Some(proj), Some(key_id)) =
        (ba.projection.as_ref(), input.selected_key_id.as_ref())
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
    let encoders_editor = if let Some(proj) = ba.encoder_projection.as_ref() {
        rsx! { EncoderEditor { projection: proj.clone(), enabled: ba.enabled, on_commit: ba.on_commit } }
    } else {
        rsx! {}
    };
    let macros_editor = rsx! {
        MacroEditor { macros: ma.macros, enabled: ma.enabled, error: ma.error, on_action: ma.on_action }
    };
    rsx! {
        KeymapPanel {
            view,
            selected_key_id: input.selected_key_id,
            on_export: input.on_export,
            firmware_export_enabled: input.firmware_export_enabled,
            binding_error: ba.error,
            keys_editor,
            macros_editor,
            encoders_editor,
        }
    }
}

#[cfg(target_arch = "wasm32")]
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

#[cfg(target_arch = "wasm32")]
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::keymap_bounds;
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
