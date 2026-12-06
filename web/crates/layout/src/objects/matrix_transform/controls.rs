//! Shared numeric, toggle, action, and delete controls for `MatrixTransformInspector`.

use crate::matrix_relations::field_preview;
use crate::matrix_transform_operation::{
    MatrixTransformField as Field, MatrixTransformFields, MatrixTransformValue as Value,
};
use boardstudio_web_ui_model::state::{FieldPreview, FieldPreviewSourceSlot, FieldPreviewState};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, ToggleField, format_numeric};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;

use super::MatrixTransformController;

pub(super) fn number(
    controller: &MatrixTransformController,
    field: Field,
    label: &'static str,
    unit: &'static str,
    value: f64,
    error: Signal<Option<String>>,
) -> Element {
    rsx! { TransformNumber { key: "{field:?}", controller: controller.clone(), field, label, unit, value, error } }
}

#[component]
fn TransformNumber(
    controller: MatrixTransformController,
    field: Field,
    label: &'static str,
    unit: &'static str,
    value: f64,
    mut error: Signal<Option<String>>,
) -> Element {
    let preview = try_use_context::<FieldPreview>();
    let source_slot = try_use_context::<FieldPreviewSourceSlot>();
    let shown = use_signal(Vec::<String>::new);
    let show = {
        let controller = controller.clone();
        move || {
            let mut shown = shown;
            let source = source_slot
                .as_ref()
                .and_then(FieldPreviewSourceSlot::current);
            let (Some(p), Some(s), Some((_, ctx, _))) = (preview, source, controller.parts())
            else {
                return;
            };
            if let Some(f) = field_preview(
                &s.document,
                &s.scene.matrix_scenes,
                &ctx,
                field,
                (controller.splay_affect)(),
            ) {
                shown.set(f.parts.clone());
                p.show(FieldPreviewState {
                    parts: f.parts,
                    hint: f.hint,
                });
            }
        }
    };
    let release = move || {
        if let Some(p) = preview {
            p.release(&shown.peek());
        }
    };
    use_drop(release);
    let displayed = format_numeric(value, 4).parse::<f64>().unwrap_or(value);
    rsx! {
        div { "data-transform-number": "true",
            onpointerenter: { let show = show.clone(); move |_| show() }, onpointerleave: move |_| release(),
            onfocusin: move |_| show(), onfocusout: move |_| release(),
            NumericField { label, unit, value: displayed, precision: 4, on_commit: move |next| error.set(controller.edit(field, Value::Number(next)).err()) }
        }
    }
}

pub(super) fn action(
    controller: &MatrixTransformController,
    field: Field,
    label: &str,
    value: Value,
    mut error: Signal<Option<String>>,
) -> Element {
    let controller = controller.clone();
    rsx! { Button { button_type: "button", variant: ButtonVariant::Secondary, onclick: move |_| error.set(controller.edit(field, value.clone()).err()), "{label}" } }
}

pub(super) fn toggle(
    controller: &MatrixTransformController,
    field: Field,
    label: &str,
    checked: bool,
    mut error: Signal<Option<String>>,
) -> Element {
    let controller = controller.clone();
    rsx! { ToggleField { key: "{field:?}", label: label.to_owned(), checked, on_commit: move |next| error.set(controller.edit(field, Value::Bool(next)).err()) } }
}

#[component]
pub fn SelectionDeleteControl(controller: MatrixTransformController) -> Element {
    let error = use_signal(|| None::<String>);
    let Some((_, _, fields)) = controller.parts() else {
        return rsx! {};
    };
    let label = match fields {
        MatrixTransformFields::Matrix { .. } => "Delete matrix",
        MatrixTransformFields::Row { .. } => "Delete row",
        MatrixTransformFields::Column { .. } => "Delete column",
        MatrixTransformFields::Key { .. } => "Delete selected keys",
    };
    rsx! { div { onpointerdown: move |e| e.stop_propagation(), onkeydown: move |e| e.stop_propagation(), {action(&controller, Field::DeleteSelection, label, Value::Bool(true), error)} } }
}
