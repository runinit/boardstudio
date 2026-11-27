//! Declarative Keymap navigation (layers & key picker) and tabbed inspector panel.
use super::view::KeymapView;
use crate::layer_edit::{KeymapLayerFeedback, KeymapLayerOperation};
use boardstudio_application::Scope;
use boardstudio_web_ui_shared::inspector_fields::{
    SelectField, TOUCH_CLS, TextCommitField, TextField,
};
use boardstudio_web_ui_shared::inspector_primitives::{
    KeyValueRow, SectionHeading, StatusBadgeTone,
};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonSize, ButtonVariant},
    input::InputType,
    tabs::{Tabs, TabsContent, TabsList, TabsTrigger},
};
use dioxus::prelude::*;
use std::rc::Rc;

#[component]
pub fn KeymapNavigation(
    view: Rc<KeymapView>,
    scope: Scope,
    active_layer_id: String,
    selected_key_id: Option<String>,
    layer_operations_enabled: bool,
    layer_feedback: Option<KeymapLayerFeedback>,
    on_layer_operation: EventHandler<KeymapLayerOperation>,
    on_layer: EventHandler<String>,
    on_select_key: EventHandler<String>,
) -> Element {
    let _ = scope;
    let active_idx = view
        .layers
        .iter()
        .position(|l| l.id.as_ref() == active_layer_id)
        .unwrap_or(0);
    let active = view.layers.get(active_idx);
    let mut query = use_signal(String::new);
    let q = query().to_lowercase();
    let mut key_opts = vec![(String::new(), "Select a key…".to_owned())];
    for k in view.keys.iter().filter(|k| k.search_index.contains(&q)) {
        key_opts.push((
            k.id.to_string(),
            format!("{} · {}", k.reference, k.binding_title),
        ));
    }
    let key_count = view.keys.len();
    rsx! {
        section { class: "objects-tree-pane flex flex-col gap-3 px-3.5 py-2.5 text-foreground", "aria-label": "Keymap layers",
            div { class: "flex flex-col gap-1.5",
                div { class: "flex items-center justify-between gap-2",
                    span { class: "objects-section-title", "Keymap layers" }
                    button {
                        r#type: "button",
                        class: "objects-add-btn",
                        disabled: !layer_operations_enabled || view.layers.len() >= 32,
                        onclick: move |_| on_layer_operation.call(KeymapLayerOperation::Add),
                        svg {
                            class: "size-3 shrink-0 fill-none stroke-current stroke-[1.8]",
                            view_box: "0 0 24 24",
                            "aria-hidden": "true",
                            path { d: "M12 5v14M5 12h14" }
                        }
                        span { "Add layer" }
                    }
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
            }
            if let Some(layer) = active {
                {
                    let (id_ren, id_rem) = (layer.id.to_string(), layer.id.to_string());
                    rsx! {
                        div { class: "flex flex-col gap-2 border-t border-border pt-2.5",
                            TextCommitField {
                                label: "Layer name".to_owned(), aria_label: "Layer name", value: layer.name.to_string(),
                                disabled_reason: (!layer_operations_enabled).then(|| "Layer editing unavailable.".to_owned()),
                                on_commit: move |name: String| on_layer_operation.call(KeymapLayerOperation::Rename { layer_id: id_ren.clone(), name }),
                            }
                            if active_idx > 0 {
                                Button { variant: ButtonVariant::Destructive, size: ButtonSize::Sm, class: TOUCH_CLS, disabled: !layer_operations_enabled,
                                    onclick: move |_| on_layer_operation.call(KeymapLayerOperation::Remove { layer_id: id_rem.clone() }), "Remove layer" }
                            }
                        }
                    }
                }
            }
            if let Some(KeymapLayerFeedback::Failed(msg)) = layer_feedback {
                Alert { variant: AlertVariant::Destructive, "{msg}" }
            }
            div { class: "flex flex-col gap-2 border-t border-border pt-2.5",
                SectionHeading { title: "Keys".to_owned(), badge: format!("{key_count}") }
                TextField {
                    id: format!("keymap-key-search-{}", dioxus::core::current_scope_id().0),
                    label: "Find a key".to_owned(), aria_label: "Find a key", r#type: InputType::Search,
                    value: query(), oninput: move |e: FormEvent| query.set(e.value()),
                }
                SelectField::<String> {
                    label: "Key".to_owned(), aria_label: "Selected key",
                    value: selected_key_id.unwrap_or_default(), options: key_opts,
                    on_commit: move |v: String| if !v.is_empty() { on_select_key.call(v); },
                }
            }
        }
    }
}

#[component]
pub fn KeymapPanel(
    view: Rc<KeymapView>,
    selected_key_id: Option<String>,
    on_export: EventHandler<()>,
    firmware_export_enabled: bool,
    binding_error: Option<String>,
    keys_editor: Element,
    macros_editor: Element,
    encoders_editor: Element,
) -> Element {
    let mut tab = use_signal(|| "keys".to_owned());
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
    rsx! {
        section { class: "flex flex-1 flex-col gap-3 min-w-0 min-h-0 overflow-auto px-3.5 py-2.5 text-foreground bg-card", "aria-label": "Keymap",
            SectionHeading {
                title: "Keymap bindings".to_owned(),
                badge: format!("{assigned}/{total} assigned"),
                badge_tone,
            }
            if let Some(msg) = binding_error { Alert { variant: AlertVariant::Destructive, "{msg}" } }
            div { "aria-label": "Keymap editors", class: "flex flex-col gap-2.5",
                Tabs { value: tab(), on_value_change: move |v: String| tab.set(v),
                    TabsList { class: "w-full",
                        TabsTrigger { value: "keys".to_owned(), index: 0usize, aria_label: "Keys", class: "flex-1", "Keys" }
                        TabsTrigger { value: "encoders".to_owned(), index: 1usize, aria_label: "Encoders", class: "flex-1", "Encoders" }
                        TabsTrigger { value: "macros".to_owned(), index: 2usize, aria_label: "Macros", class: "flex-1", "Macros" }
                    }
                    TabsContent { value: "keys".to_owned(), index: 0usize, class: "pt-2",
                        if selected_key_id.is_some() { {keys_editor} }
                        else { p { class: "my-1 text-xs text-muted-foreground", "Select a key on the layout to edit its binding." } }
                    }
                    TabsContent { value: "encoders".to_owned(), index: 1usize, class: "pt-2", {encoders_editor} }
                    TabsContent { value: "macros".to_owned(), index: 2usize, class: "pt-2", {macros_editor} }
                }
            }
            div { class: "flex flex-col gap-2 border-t border-border pt-2.5",
                SectionHeading { title: "Firmware".to_owned() }
                KeyValueRow { label: "Assigned keys".to_owned(), value: format!("{assigned} / {total}") }
                KeyValueRow { label: "Layers".to_owned(), value: format!("{}", view.layers.len()) }
                Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, disabled: !firmware_export_enabled, onclick: move |_| on_export.call(()), "Export firmware" }
            }
        }
    }
}
