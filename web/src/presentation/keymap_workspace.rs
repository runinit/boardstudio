//! Keymap-owned canvas and Inspector composition.
use super::workspace_composition::CanvasEventHandlers;
use super::workspace_composition::{
    WorkspaceInteraction, WorkspaceSurfaces, design_key_select_handler, design_toolbar, use_frame,
    use_publish_surfaces,
};
use super::*;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_core::model::Contour;
use boardstudio_web_ui_model::{AppStore, editor::EditorContext, use_app_store};
use dioxus::prelude::*;
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

pub(super) fn use_projection(
    runtime: Rc<Runtime>,
    accepted_token: Option<SnapshotToken>,
    current_scope: Option<Scope>,
    active_board_id: String,
    layer_id: String,
) -> Option<(Rc<keymap::KeymapView>, Rc<[Contour]>)> {
    use_memo(use_reactive(
        (&accepted_token, &current_scope, &active_board_id, &layer_id),
        move |(token, scope, board_id, layer_id)| {
            let model = runtime.model();
            let snapshot = model.accepted.as_ref()?;
            if token.as_ref() != Some(&snapshot.token) {
                return None;
            }
            let view = keymap::project(snapshot, scope.as_ref(), &board_id, layer_id.as_ref())?;
            Some((view, super::accepted_board_contours(snapshot, &board_id)))
        },
    ))
    .read()
    .clone()
}

pub(super) struct CanvasInput {
    pub(super) view: Option<Rc<keymap::KeymapView>>,
    pub(super) contours: Rc<[Contour]>,
    pub(super) view_box: String,
    pub(super) selected_ids: BTreeSet<String>,
    pub(super) handlers: CanvasEventHandlers,
    pub(super) on_select_key: EventHandler<String>,
}

pub(super) struct InspectorInput {
    pub(super) view: Option<Rc<keymap::KeymapView>>,
    pub(super) selected_key_id: Option<String>,
    pub(super) on_export: EventHandler<()>,
    pub(super) firmware_export_enabled: bool,
    pub(super) binding_actions: keymap::BindingActions,
    pub(super) macro_actions: keymap::MacroActions,
}

pub(super) struct NavigationInput {
    pub(super) view: Option<Rc<keymap::KeymapView>>,
    pub(super) scope: Scope,
    pub(super) active_layer_id: String,
    pub(super) selected_key_id: Option<String>,
    pub(super) layer_actions: keymap::LayerActions,
    pub(super) on_layer: EventHandler<String>,
    pub(super) on_select_key: EventHandler<String>,
}

pub(super) fn objects(input: NavigationInput) -> Element {
    rsx! {
        if let Some(view) = input.view {
            keymap::KeymapNavigation {
                view, scope: input.scope, active_layer_id: input.active_layer_id,
                selected_key_id: input.selected_key_id,
                layer_operations_enabled: input.layer_actions.enabled,
                layer_feedback: input.layer_actions.feedback,
                on_layer_operation: input.layer_actions.on_operation,
                on_layer: input.on_layer, on_select_key: input.on_select_key,
            }
        } else {
            p { role: "status", "Layers are unavailable for the current board." }
        }
    }
}

pub(super) fn canvas(input: CanvasInput) -> Element {
    if let Some(view) = input.view {
        let h = input.handlers;
        rsx! {
            svg {
                class: "block w-full h-full min-h-[250px] bg-canvas touch-none max-[760px]:h-[54svh] max-[760px]:min-h-[270px]",
                view_box: "{input.view_box}", preserve_aspect_ratio: "xMidYMid meet", tabindex: "0", role: "group",
                "aria-label": "Keymap layout; select a key with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                onmounted: h.mount, onpointerdown: h.start_pan, onpointermove: h.move_pointer,
                onpointerup: h.end_pointer, onpointercancel: h.cancel_pointer, onlostpointercapture: h.lost_capture,
                onkeydown: h.keyboard, onkeyup: h.key_up, onwheel: h.wheel,
                g { transform: "scale(1,-1)",
                    keymap::KeymapCanvas { view, contours: input.contours, selected_ids: input.selected_ids, on_select_key: input.on_select_key }
                }
            }
        }
    } else {
        rsx! { p { class: "my-2 text-base text-muted-foreground", role: "status", "Keymap is unavailable for the current board." } }
    }
}

pub(super) fn inspector(input: InspectorInput) -> Element {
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
            keymap::BindingEditor {
                label: proj.key_label.clone(), active_layer_id: proj.effective_layer_id.clone(),
                target: keymap::BindingTarget::Key { key_id: key_id.clone() },
                value: proj.binding.clone(), layers: proj.layers.clone(), macros: proj.macros.clone(),
                enabled: ba.enabled, on_commit: ba.on_commit,
            }
        }
    } else {
        rsx! {}
    };
    let encoders_editor = if let Some(proj) = ba.encoder_projection.as_ref() {
        rsx! { keymap::EncoderEditor { projection: proj.clone(), enabled: ba.enabled, on_commit: ba.on_commit } }
    } else {
        rsx! {}
    };
    let macros_editor = rsx! {
        keymap::MacroEditor { macros: ma.macros, enabled: ma.enabled, error: ma.error, on_action: ma.on_action }
    };
    rsx! {
        keymap::KeymapPanel {
            view, selected_key_id: input.selected_key_id, on_export: input.on_export,
            firmware_export_enabled: input.firmware_export_enabled, binding_error: ba.error,
            keys_editor, macros_editor, encoders_editor,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ActiveLayer(pub Signal<String>);

#[component]
pub(super) fn KeymapWorkspace() -> Element {
    let editor = use_context::<EditorContext>();
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let frame = use_frame();
    let interaction = use_context::<WorkspaceInteraction>();
    let ActiveLayer(layer_id) = use_context::<ActiveLayer>();
    let runtime = store.runtime();
    let workspace = store.workspace;
    let generation = adapter.generation;
    let instance_selection = store.instance_selection;
    let current_instance = Rc::new({
        let runtime = runtime.clone();
        move || instance_selection.is_current(&runtime.model())
    });
    let model = runtime.model();
    let current_scope = frame.owner.scope.clone();
    let fit = keycaps_workspace::use_clearance_assessment(editor, &model, current_scope.as_ref());
    let layer_source =
        current_scope
            .clone()
            .zip(model.accepted.as_ref())
            .map(|(scope, snapshot)| keymap::LayerSource {
                scope,
                token: snapshot.token,
                revision: snapshot.document.revision,
            });
    let layer_actions = keymap::use_layer_operations(
        runtime.clone(),
        layer_source.clone(),
        layer_id,
        workspace,
        generation,
        current_instance.clone(),
    );
    let projection = use_projection(
        runtime.clone(),
        frame.owner.token,
        current_scope,
        model.active_board_id.clone(),
        layer_id(),
    );
    let (view, contours) = projection.map_or_else(
        || (None, Rc::from([])),
        |(view, contours)| (Some(view), contours),
    );
    let wiring = use_context::<pcb_wiring::SharedPcbWiring>();
    let encoders = keymap::use_encoder_inputs(
        runtime.clone(),
        layer_source.clone(),
        wiring.resolution_signal,
    );
    let binding_actions = keymap::use_binding_operations(
        runtime.clone(),
        keymap::BindingProjectionSources {
            source: layer_source.clone(),
            view: view.clone(),
            encoder_projection: encoders.projection,
            current_encoder_projection: encoders.current,
        },
        layer_id,
        workspace,
        generation,
        current_instance.clone(),
    );
    let macro_actions = keymap::use_macro_operations(
        runtime.clone(),
        layer_source,
        workspace,
        generation,
        current_instance,
    );
    let render_generation = frame.owner.generation;
    let scope = &frame.scope;
    let snapshot = &frame.snapshot;
    let on_select_key = design_key_select_handler(
        editor,
        adapter.clone(),
        &frame,
        Workspace::Keymap,
        true,
        active_board_scope_matches,
        move |model, scope, key_id| {
            let layer_id = layer_id();
            model
                .accepted
                .as_ref()
                .and_then(|snapshot| {
                    keymap::project(snapshot, Some(scope), &model.active_board_id, &layer_id)
                })
                .is_some_and(|view| view.keys.iter().any(|key| key.id.as_ref() == key_id))
        },
    );
    let on_layer = use_keymap_layer_handler(
        store,
        adapter.clone(),
        scope.clone(),
        render_generation,
        layer_id,
    );
    let on_export = use_keymap_export_handler(
        store,
        adapter.clone(),
        scope.clone(),
        snapshot.token,
        snapshot.document.revision,
        render_generation,
    );
    let selected_part_ids = store.selection.read().part_ids.clone();
    let selected_ids: BTreeSet<String> = selected_part_ids.iter().cloned().collect();
    let selected_key_id = selected_part_ids.first().cloned();
    let (view_box, handlers, status) = frame.use_design_canvas(
        editor,
        &adapter,
        &model,
        view.as_deref()
            .and_then(|view| keymap_bounds(view, &contours)),
        view.as_deref()
            .and_then(|view| keymap::selected_bounds(view, &selected_ids)),
    );
    let toolbar = design_toolbar(
        &frame,
        editor,
        &adapter,
        "Layers & key behaviors",
        rsx! {
            workspace_navigation::InspectorActions {
                label: "Keymap tools", workspace, inspect_open: editor.panels.inspector_open,
                inspector_settings: interaction.inspector_settings, generation: adapter.generation,
                actions: vec![("Assign", "[aria-label='Keymap editors'] [aria-label='Keys']", true), ("Macros", "[aria-label='Keymap editors'] [aria-label='Macros']", true), ("Encoders", "[aria-label='Keymap editors'] [aria-label='Encoders']", true)],
                disabled: false,
            }
        },
    );
    let firmware_export_enabled = view.as_ref().is_some_and(|view| !view.keys.is_empty())
        || binding_actions
            .encoder_projection
            .as_ref()
            .is_some_and(|projection| !projection.rows.is_empty());
    let surfaces = WorkspaceSurfaces {
        objects: objects(NavigationInput {
            view: view.clone(),
            scope: scope.clone(),
            active_layer_id: layer_id(),
            selected_key_id: selected_key_id.clone(),
            layer_actions,
            on_layer,
            on_select_key,
        }),
        inspector: inspector(InspectorInput {
            view: view.clone(),
            selected_key_id,
            on_export,
            firmware_export_enabled,
            binding_actions,
            macro_actions,
        }),
        toolbar,
        canvas: frame.design_canvas(
            fit.state,
            canvas(CanvasInput {
                view,
                contours,
                view_box,
                selected_ids,
                handlers,
                on_select_key,
            }),
        ),
        status,
        layers: rsx! {},
    };
    use_publish_surfaces(Workspace::Keymap, surfaces);
    rsx! {}
}

fn use_keymap_layer_handler(
    store: AppStore,
    adapter: SelectionAdapter,
    scope: Scope,
    generation: u64,
    mut active_layer: Signal<String>,
) -> EventHandler<String> {
    let rendered = use_hook(|| Rc::new(RefCell::new((scope.clone(), generation))));
    *rendered.borrow_mut() = (scope, generation);
    use_callback(move |layer_id: String| {
        let (scope, generation) = rendered.borrow().clone();
        let runtime = store.runtime();
        if *store.workspace.peek() != Workspace::Keymap
            || store.scope.peek().as_ref() != Some(&scope)
            || runtime.scope().as_ref() != Some(&scope)
            || *adapter.generation.peek() != generation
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
    adapter: SelectionAdapter,
    scope: Scope,
    token: SnapshotToken,
    revision: u64,
    generation: u64,
) -> EventHandler<()> {
    let rendered = use_hook(|| {
        Rc::new(RefCell::new((
            scope.clone(),
            token,
            revision,
            generation,
        )))
    });
    *rendered.borrow_mut() = (scope, token, revision, generation);
    use_callback(move |()| {
        let (scope, token, revision, generation) = rendered.borrow().clone();
        let runtime = store.runtime();
        if *store.workspace.peek() != Workspace::Keymap
            || store.scope.peek().as_ref() != Some(&scope)
            || runtime.scope().as_ref() != Some(&scope)
            || *adapter.generation.peek() != generation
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
