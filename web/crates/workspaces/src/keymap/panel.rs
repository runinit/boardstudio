//! Dedicated `Keymap > Bindings` and `Keymap > Layers` panels.
use super::editors::BindingEditor;
use super::view::KeymapView;
use crate::binding::{BindingLayerChoice, BindingMacroChoice, BindingTarget};
use crate::encoder::EncoderEditorProjection;
use crate::layer_edit::{KeymapLayerFeedback, KeymapLayerOperation};
use boardstudio_model::model::{KeyBinding, KeymapMacro, ProjectDoc};
use boardstudio_web_ui_model::ZMK_TARGET_VERSION;
use boardstudio_web_ui_model::{store::PtrArc, use_app_store};
use boardstudio_web_ui_shared::inspector_fields::{
    SelectField, TOUCH_CLS, TextCommitField, TextField,
};
use boardstudio_web_ui_shared::inspector_primitives::{
    DisclosureCard, KeyValueRow, SectionHeading, StatusBadgeTone,
};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonSize, ButtonVariant},
    input::InputType,
};
use dioxus::prelude::*;
use std::rc::Rc;

/// Dedicated `Keymap > Layers` panel: layers list, layer actions, macros & encoders, and key finder.
#[component]
pub fn KeymapNavigation(
    view: Rc<KeymapView>,
    active_layer_id: String,
    layer_operations_enabled: bool,
    layer_feedback: Option<KeymapLayerFeedback>,
    on_layer_operation: EventHandler<KeymapLayerOperation>,
    on_layer: EventHandler<String>,
    on_select_key: EventHandler<String>,
    macros: Rc<[KeymapMacro]>,
    encoder_projection: Option<Rc<EncoderEditorProjection>>,
    macros_editor: Element,
) -> Element {
    let active_idx = view
        .layers
        .iter()
        .position(|l| l.id.as_ref() == active_layer_id)
        .unwrap_or(0);
    let active = view.layers.get(active_idx);
    let key_count = view.keys.len();
    let encoder_rows = encoder_projection
        .as_deref()
        .map_or(&[][..], |p| p.rows.as_ref());

    rsx! {
        div { class: "od-panel-stack",
            section { class: "od-panel-section", "aria-label": "Keymap layers list",
                SectionHeading {
                    title: "Keymap layers".to_owned(),
                    badge: format!("{}", view.layers.len()),
                }
                div { class: "grid gap-0.5", role: "group", aria_label: "Layer list",
                    for (index, layer) in view.layers.iter().enumerate() {
                        {
                            let id = layer.id.to_string();
                            let is_active = active.is_some_and(|a| a.id == layer.id);
                            rsx! {
                                button {
                                    key: "{id}",
                                    r#type: "button",
                                    class: if is_active { "objects-tree-item is-selected w-full" } else { "objects-tree-item w-full" },
                                    aria_pressed: is_active,
                                    onclick: move |_| on_layer.call(id.clone()),
                                    span { class: "objects-tree-glyph",
                                        svg {
                                            view_box: "0 0 24 24",
                                            fill: "none",
                                            stroke: "currentColor",
                                            stroke_width: "1.6",
                                            stroke_linecap: "round",
                                            stroke_linejoin: "round",
                                            "aria-hidden": "true",
                                            path { d: "m12 2 10 5-10 5L2 7l10-5Z" }
                                            path { d: "m2 12 10 5 10-5" }
                                            path { d: "m2 17 10 5 10-5" }
                                        }
                                    }
                                    span { class: "objects-tree-label", "{index}: {layer.name}" }
                                    span { class: "objects-tree-meta", "{key_count} keys" }
                                }
                            }
                        }
                    }
                }
                div { class: "flex flex-wrap gap-1.5 pt-1",
                    Button {
                        variant: ButtonVariant::Secondary,
                        size: ButtonSize::Sm,
                        class: TOUCH_CLS,
                        disabled: !layer_operations_enabled || view.layers.len() >= 32,
                        onclick: move |_| on_layer_operation.call(KeymapLayerOperation::Add),
                        svg { class: "size-4 fill-none stroke-current", view_box: "0 0 24 24", stroke_width: "2", "aria-hidden": "true",
                            path { d: "M12 5v14M5 12h14" }
                        }
                        "Add layer"
                    }
                    if let Some(layer) = active.filter(|_| active_idx > 0) {
                        {
                            let id_rem = layer.id.to_string();
                            rsx! {
                                Button {
                                    variant: ButtonVariant::Destructive,
                                    size: ButtonSize::Sm,
                                    class: TOUCH_CLS,
                                    disabled: !layer_operations_enabled,
                                    onclick: move |_| on_layer_operation.call(KeymapLayerOperation::Remove { layer_id: id_rem.clone() }),
                                    {format!("Remove {}", layer.name)}
                                }
                            }
                        }
                    }
                }
                if let Some(layer) = active {
                    {
                        let id_ren = layer.id.to_string();
                        rsx! {
                            TextCommitField {
                                label: "Active layer name".to_owned(),
                                aria_label: "Layer name",
                                value: layer.name.to_string(),
                                disabled_reason: (!layer_operations_enabled).then(|| "Layer editing unavailable.".to_owned()),
                                on_commit: move |name: String| on_layer_operation.call(KeymapLayerOperation::Rename { layer_id: id_ren.clone(), name }),
                            }
                        }
                    }
                }
                if let Some(KeymapLayerFeedback::Failed(msg)) = layer_feedback {
                    Alert { variant: AlertVariant::Destructive, "{msg}" }
                }
            }

            section { class: "od-panel-section", "aria-label": "Macros & encoders", tabindex: "-1",
                SectionHeading {
                    title: "Macros & encoders".to_owned(),
                    badge: (!macros.is_empty() || !encoder_rows.is_empty()).then(|| format!("{}", macros.len() + encoder_rows.len())),
                }
                if !macros.is_empty() || !encoder_rows.is_empty() {
                    div { class: "grid gap-0.5",
                        for item in macros.iter() {
                            KeyValueRow { key: "m-{item.id}", label: item.name.clone(), value: format!("{} steps", item.steps.len()) }
                        }
                        for row in encoder_rows.iter() {
                            KeyValueRow { key: "e-{row.id}", label: format!("{} CW / CCW", row.label), value: "Encoder".to_owned() }
                        }
                    }
                } else {
                    p { class: "od-hint", "No macros or rotary encoders configured yet." }
                }
                DisclosureCard {
                    title: format!("Manage macros ({})", macros.len()),
                    default_open: false,
                    {macros_editor}
                }
            }

            section { class: "od-panel-section", "aria-label": "Key finder",
                DisclosureCard {
                    title: format!("Find a key ({key_count})"),
                    default_open: false,
                    KeymapKeyFinder {
                        view,
                        search_id: format!("keymap-key-search-{}", dioxus::core::current_scope_id().0),
                        on_select_key,
                    }
                }
            }
        }
    }
}

#[component]
fn KeymapKeyFinder(
    view: Rc<KeymapView>,
    search_id: String,
    on_select_key: EventHandler<String>,
) -> Element {
    let store = use_app_store();
    let selected_key_id = store.selection.read().part_ids.first().cloned();
    let mut query = use_signal(String::new);
    let key_options = use_memo(use_reactive((&view,), move |(view,)| {
        let query = query().to_lowercase();
        std::iter::once((String::new(), "Select a key…".to_owned()))
            .chain(
                view.keys
                    .iter()
                    .filter(|key| key.search_index.contains(&query))
                    .map(|key| {
                        (
                            key.id.to_string(),
                            format!("{} · {}", key.reference, key.binding_title),
                        )
                    }),
            )
            .collect::<Vec<_>>()
    }));
    rsx! {
        TextField {
            id: search_id,
            label: "Find a key".to_owned(), aria_label: "Find a key", r#type: InputType::Search,
            value: query(), oninput: move |e: FormEvent| query.set(e.value()),
        }
        SelectField::<String> {
            label: "Key".to_owned(), aria_label: "Selected key",
            value: selected_key_id.unwrap_or_default(), options: key_options(),
            on_commit: move |v: String| if !v.is_empty() { on_select_key.call(v); },
        }
    }
}

/// Dedicated `Keymap > Bindings` panel: selected binding editor, encoder bindings, and live ZMK preview.
#[component]
pub fn KeymapPanel(
    view: Rc<KeymapView>,
    active_layer_name: String,
    document: PtrArc<ProjectDoc>,
    layer_index: usize,
    zmk_snippet: Result<String, String>,
    encoder_count: usize,
    on_export: EventHandler<()>,
    firmware_export_enabled: bool,
    binding_error: Option<String>,
    binding_enabled: bool,
    on_binding_commit: EventHandler<(String, BindingTarget, KeyBinding)>,
    encoders_editor: Element,
) -> Element {
    let assigned = view
        .keys
        .iter()
        .filter(|k| k.binding_title.as_ref() != "Unassigned")
        .count();
    let total = view.keys.len();
    let badge_tone = if total > 0 && assigned == total {
        StatusBadgeTone::Ready
    } else {
        StatusBadgeTone::Neutral
    };
    let zmk_title = format!("Live {ZMK_TARGET_VERSION}");
    rsx! {
        div { class: "od-panel-stack",
            KeymapSelectedBindingSection {
                view: view.clone(),
                active_layer_name: active_layer_name.clone(),
                document,
                layer_index,
                binding_error,
                enabled: binding_enabled,
                on_commit: on_binding_commit,
            }

            section { class: "od-panel-section", "aria-label": "Encoder bindings", tabindex: "-1",
                SectionHeading {
                    title: "Encoder bindings".to_owned(),
                    badge: (encoder_count > 0).then(|| encoder_count.to_string()),
                }
                {encoders_editor}
            }

            section { class: "od-panel-section", "aria-label": "{zmk_title}",
                SectionHeading {
                    title: zmk_title.clone(),
                    badge: format!("{assigned}/{total} assigned"),
                    badge_tone,
                }
                match zmk_snippet {
                    Ok(snippet) => rsx! { pre { class: "od-code-block", "{snippet}" } },
                    Err(message) => rsx! { p { class: "od-hint", "{message}" } },
                }
                div { class: "flex flex-col",
                    KeyValueRow { label: "Active layer".to_owned(), value: active_layer_name }
                    KeyValueRow { label: "Layers".to_owned(), value: format!("{}", view.layers.len()) }
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    class: "justify-self-start {TOUCH_CLS}",
                    disabled: !firmware_export_enabled,
                    onclick: move |_| on_export.call(()),
                    "Export firmware"
                }
            }
        }
    }
}

#[component]
fn KeymapSelectedBindingSection(
    view: Rc<KeymapView>,
    active_layer_name: String,
    document: PtrArc<ProjectDoc>,
    layer_index: usize,
    binding_error: Option<String>,
    enabled: bool,
    on_commit: EventHandler<(String, BindingTarget, KeyBinding)>,
) -> Element {
    let store = use_app_store();
    let selection = store.selection.read();
    let selected_key_id = selection.part_ids.first();
    let key = selected_key_id.and_then(|id| view.keys.iter().find(|key| key.id.as_ref() == id));
    let (layers, macros) = use_memo(use_reactive((&view, &document), |(view, document)| {
        let layers = view
            .layers
            .iter()
            .map(|layer| BindingLayerChoice {
                id: layer.id.to_string(),
                name: layer.name.to_string(),
            })
            .collect::<Rc<[_]>>();
        let macros = document
            .keymap
            .as_ref()
            .filter(|map| !map.layers.is_empty())
            .into_iter()
            .flat_map(|map| &map.macros)
            .map(|item| BindingMacroChoice {
                id: item.id.clone(),
                name: item.name.clone(),
            })
            .collect::<Rc<[_]>>();
        (layers, macros)
    }))();
    let layer = document
        .keymap
        .as_ref()
        .and_then(|map| map.layers.get(layer_index));

    rsx! {
        section { class: "od-panel-section", "aria-label": "Selected binding", tabindex: "-1",
            SectionHeading { title: "Selected binding".to_owned() }
            if let Some(msg) = binding_error {
                Alert { variant: AlertVariant::Destructive, "{msg}" }
            }
            if let Some(key) = key {
                KeyValueRow {
                    label: "Key".to_owned(),
                    value: format!("{} · {active_layer_name}", key.reference),
                }
                BindingEditor {
                    label: key.reference.to_string(),
                    active_layer_id: layer.map_or_else(|| "base".to_owned(), |layer| layer.id.clone()),
                    target: BindingTarget::Key { key_id: key.id.to_string() },
                    value: layer.and_then(|layer| layer.bindings.get(key.id.as_ref())).cloned()
                        .unwrap_or(if layer_index > 0 { KeyBinding::Transparent } else { KeyBinding::None }),
                    layers, macros, enabled, on_commit,
                }
            } else if selected_key_id.is_none() {
                p { class: "od-hint", "Select a key on the layout to edit its tap, hold, or layer binding." }
            }
        }
    }
}
