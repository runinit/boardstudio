//! Synchronous runtime.commit controllers for Keymap layers, bindings, encoders, and macros.
use super::view::KeymapView;
use crate::binding::{BindingLayerChoice, BindingMacroChoice, BindingTarget};
use crate::encoder::{
    EncoderBindingRow, EncoderEditorProjection, EncoderInputProjection, encoder_choices,
};
use crate::layer_edit::{KeymapLayerFeedback, KeymapLayerOperation, layer_resolver};
use crate::macro_edit::{MacroEditAction, macro_resolver};
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, Resolution, Scope, SnapshotToken};
use boardstudio_model::model::{EditCommand, EditOperation, KeyBinding, KeymapChange, KeymapMacro};
use boardstudio_web_ui_model::{Workspace, wiring::PcbWiringResolution};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
pub struct LayerSource {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
}

pub struct LayerActions {
    pub enabled: bool,
    pub feedback: Option<KeymapLayerFeedback>,
    pub on_operation: EventHandler<KeymapLayerOperation>,
}

pub fn use_layer_operations(
    runtime: Rc<Runtime>,
    source: Option<LayerSource>,
    mut active_layer: Signal<String>,
    workspace: Signal<Workspace>,
    admission_current: Rc<dyn Fn() -> bool>,
) -> LayerActions {
    let mut feedback = use_signal(|| None::<KeymapLayerFeedback>);
    let latest_scope = use_hook(|| Rc::new(RefCell::new(None::<Scope>)));
    *latest_scope.borrow_mut() = source.as_ref().map(|s| s.scope.clone());
    let enabled = *workspace.peek() == Workspace::Keymap && admission_current() && source.is_some();
    let on_operation = use_callback(move |op: KeymapLayerOperation| {
        if *workspace.peek() != Workspace::Keymap || !admission_current() {
            return;
        }
        let Some(scope) = latest_scope.borrow().clone() else {
            return;
        };
        if runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        if runtime.model().accepted.is_none() {
            return;
        };
        let seed = runtime.operation().0;
        let resolve = layer_resolver(scope, op, seed);
        let next_active: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let next_slot = next_active.clone();
        // The layer edit resolves exactly once, against the snapshot Core applies it to
        // (ADR-0005); the follow-on selection peeks at that same resolution.
        match runtime.commit("keymap-layer", |accepted: &AcceptedSnapshot| {
            let resolution = resolve(accepted);
            *next_slot.borrow_mut() = match &resolution {
                Resolution::Submit(EditCommand {
                    operation:
                        EditOperation::EditKeymap {
                            change: KeymapChange::AddLayer { id, .. },
                        },
                    ..
                }) => Some(id.clone()),
                Resolution::Submit(EditCommand {
                    operation:
                        EditOperation::EditKeymap {
                            change: KeymapChange::ReplaceLayer { id, replacement_id },
                        },
                    ..
                }) if *active_layer.peek() == *id => Some(replacement_id.clone()),
                Resolution::Submit(EditCommand {
                    operation:
                        EditOperation::EditKeymap {
                            change: KeymapChange::RemoveLayer { id },
                        },
                    ..
                }) if *active_layer.peek() == *id => accepted
                    .document
                    .keymap
                    .as_ref()
                    .and_then(|map| map.layers.first())
                    .map(|layer| layer.id.clone()),
                _ => None,
            };
            resolution
        }) {
            Ok(_) => {
                if let Some(id) = next_active.borrow_mut().take() {
                    active_layer.set(id);
                }
                feedback.set(None);
            }
            Err(msg) => feedback.set(Some(KeymapLayerFeedback::Failed(msg))),
        }
    });
    LayerActions {
        enabled,
        feedback: feedback(),
        on_operation,
    }
}

pub struct EncoderInputActions {
    pub projection: Memo<Option<EncoderInputProjection>>,
    pub current: Rc<dyn Fn() -> Option<EncoderInputProjection>>,
}

pub fn use_encoder_inputs(
    runtime: Rc<Runtime>,
    source: Option<LayerSource>,
    resolution: Signal<PcbWiringResolution>,
) -> EncoderInputActions {
    let current = use_hook(move || {
        Rc::new(move || {
            let scope = runtime.scope()?;
            let snap = runtime.with_model(|model| model.accepted.clone())?;
            let res_guard = resolution.read();
            let (plan, settled) = match &*res_guard {
                PcbWiringResolution::Current { identity, plan }
                    if identity.scope == scope
                        && identity.token == snap.token
                        && identity.revision == snap.document.revision =>
                {
                    (Some(plan.as_ref()), true)
                }
                PcbWiringResolution::Failed { identity, .. }
                    if identity.scope == scope
                        && identity.token == snap.token
                        && identity.revision == snap.document.revision =>
                {
                    (None, true)
                }
                _ => (None, false),
            };
            Some(EncoderInputProjection {
                encoders: Rc::from(encoder_choices(
                    &boardstudio_application::resolved_document(&snap.document),
                    &scope.board_id,
                    plan,
                )),
                electrical_plan_settled: settled,
            })
        }) as Rc<dyn Fn() -> Option<EncoderInputProjection>>
    });
    let key = source
        .as_ref()
        .map(|s| (s.scope.clone(), s.token, s.revision));
    let res_val = resolution.read().clone();
    let projection = use_memo(use_reactive((&key, &res_val), {
        let current = current.clone();
        move |_| current()
    }));
    EncoderInputActions {
        projection,
        current,
    }
}

pub struct BindingProjectionSources {
    pub source: Option<LayerSource>,
    pub view: Option<Rc<KeymapView>>,
    pub encoder_projection: Memo<Option<EncoderInputProjection>>,
    pub current_encoder_projection: Rc<dyn Fn() -> Option<EncoderInputProjection>>,
}

pub struct BindingActions {
    pub enabled: bool,
    pub encoder_projection: Option<Rc<EncoderEditorProjection>>,
    pub error: Option<String>,
    pub on_commit: EventHandler<(String, BindingTarget, KeyBinding)>,
}

pub fn use_binding_operations(
    runtime: Rc<Runtime>,
    snap: &AcceptedSnapshot,
    sources: BindingProjectionSources,
    active_layer: Signal<String>,
    workspace: Signal<Workspace>,
    admission_current: Rc<dyn Fn() -> bool>,
) -> BindingActions {
    let mut error = use_signal(|| None::<String>);
    let enabled =
        *workspace.peek() == Workspace::Keymap && admission_current() && sources.source.is_some();
    let encoder_projection = if sources.source.is_some() && sources.view.is_some() {
        let map = snap
            .document
            .keymap
            .as_ref()
            .filter(|m| !m.layers.is_empty());
        let saved_layers = map.map_or(&[][..], |m| m.layers.as_slice());
        let layer_idx = saved_layers
            .iter()
            .position(|l| l.id == active_layer())
            .unwrap_or(0);
        let eff_layer = saved_layers
            .get(layer_idx)
            .map_or_else(|| "base".to_owned(), |l| l.id.clone());
        let layers: Rc<[BindingLayerChoice]> = if saved_layers.is_empty() {
            Rc::from([BindingLayerChoice {
                id: "base".into(),
                name: "Base".into(),
            }])
        } else {
            Rc::from(
                saved_layers
                    .iter()
                    .map(|l| BindingLayerChoice {
                        id: l.id.clone(),
                        name: l.name.clone(),
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let macros: Rc<[BindingMacroChoice]> = Rc::from(
            map.map_or(&[][..], |m| m.macros.as_slice())
                .iter()
                .map(|m| BindingMacroChoice {
                    id: m.id.clone(),
                    name: m.name.clone(),
                })
                .collect::<Vec<_>>(),
        );
        let read_key = |key_id: &str| {
            saved_layers
                .get(layer_idx)
                .and_then(|l| l.bindings.get(key_id))
                .cloned()
                .unwrap_or(if layer_idx > 0 {
                    KeyBinding::Transparent
                } else {
                    KeyBinding::None
                })
        };
        sources.encoder_projection.read().as_ref().map(|ep| {
            let rows: Vec<_> = ep
                .encoders
                .iter()
                .map(|e| {
                    let sensor = saved_layers
                        .get(layer_idx)
                        .and_then(|l| l.sensors.get(e.id.as_ref()));
                    let fallback = || {
                        if layer_idx > 0 {
                            KeyBinding::Transparent
                        } else {
                            KeyBinding::None
                        }
                    };
                    EncoderBindingRow {
                        id: e.id.clone(),
                        label: e.label.clone(),
                        clockwise: sensor.map_or_else(fallback, |s| s.clockwise.clone()),
                        counterclockwise: sensor
                            .map_or_else(fallback, |s| s.counterclockwise.clone()),
                        push_key_id: e.push_key_id.clone(),
                        push_binding: e.push_key_id.as_deref().map(read_key),
                    }
                })
                .collect();
            Rc::new(EncoderEditorProjection {
                effective_layer_id: eff_layer,
                rows: Rc::from(rows),
                layers,
                macros,
            })
        })
    } else {
        None
    };
    let latest_board_id = use_hook(|| Rc::new(RefCell::new(None::<String>)));
    *latest_board_id.borrow_mut() = sources.source.as_ref().map(|s| s.scope.board_id.clone());
    let on_commit = use_callback(
        move |(layer_id, target, binding): (String, BindingTarget, KeyBinding)| {
            let Some(board_id) = latest_board_id.borrow().clone() else {
                return;
            };
            let change = match target {
                BindingTarget::Key { key_id } | BindingTarget::EncoderPush { key_id, .. } => {
                    KeymapChange::Binding {
                        layer_id,
                        key_id,
                        binding,
                    }
                }
                BindingTarget::EncoderRotation {
                    encoder_id,
                    direction,
                } => KeymapChange::Encoder {
                    layer_id,
                    encoder_id,
                    direction,
                    binding,
                },
            };
            let resolver = move |accepted: &AcceptedSnapshot| {
                if !accepted.document.boards.iter().any(|b| b.id == board_id) {
                    return Resolution::Retire("This board no longer exists.".into());
                }
                Resolution::submit(
                    vec![board_id.clone()],
                    EditOperation::EditKeymap {
                        change: change.clone(),
                    },
                )
            };
            error.set(runtime.commit("keymap-binding", resolver).err());
        },
    );
    BindingActions {
        enabled,
        encoder_projection,
        error: error(),
        on_commit,
    }
}

pub struct MacroActions {
    pub enabled: bool,
    pub macros: Rc<[KeymapMacro]>,
    pub error: Option<String>,
    pub on_action: EventHandler<MacroEditAction>,
}

pub fn use_macro_operations(
    runtime: Rc<Runtime>,
    snapshot: &AcceptedSnapshot,
    source: Option<LayerSource>,
    workspace: Signal<Workspace>,
    admission_current: Rc<dyn Fn() -> bool>,
) -> MacroActions {
    let mut error = use_signal(|| None::<String>);
    let enabled = *workspace.peek() == Workspace::Keymap && admission_current() && source.is_some();
    let macros: Rc<[KeymapMacro]> = snapshot
        .document
        .keymap
        .as_ref()
        .map_or_else(|| Rc::from([]), |m| Rc::from(m.macros.clone()));
    let latest_scope = use_hook(|| Rc::new(RefCell::new(None::<Scope>)));
    *latest_scope.borrow_mut() = source.as_ref().map(|s| s.scope.clone());
    let on_action = use_callback(move |action: MacroEditAction| {
        let Some(scope) = latest_scope.borrow().clone() else {
            return;
        };
        let seed = runtime.operation().0;
        error.set(
            runtime
                .commit("keymap-macro", macro_resolver(scope, action, seed))
                .err(),
        );
    });
    MacroActions {
        enabled,
        macros,
        error: error(),
        on_action,
    }
}
