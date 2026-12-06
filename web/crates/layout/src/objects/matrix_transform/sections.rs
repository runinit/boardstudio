//! Matrix, row, column, and key inspector view sections.

use crate::matrix_transform_operation::{
    MatrixTransformField as Field, MatrixTransformFields, MatrixTransformValue as Value,
    attachment_component_choices, column_angle,
};
use crate::objects::{TreeContext, stop_space_pan};
use boardstudio_model::model::{MatrixAnchor, MatrixSplayAffect, Mirror, PartDefinition, Vec2};
use boardstudio_web_ui_shared::inspector_fields::{SelectField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, PanelAccordion, PanelSection, SubSection,
};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;

use super::MatrixTransformController;
use super::anchor::{AnchorPick, anchor_controls};
use super::controls::{SelectionDeleteControl, action, number, toggle};

#[component]
pub fn MatrixTransformInspector(
    controller: MatrixTransformController,
    on_pick_splay_origin: EventHandler<()>,
    on_pick_anchor: EventHandler<()>,
    anchor_pick_pending: bool,
    on_cancel_anchor_pick: EventHandler<()>,
    on_navigate_anchor_part: EventHandler<TreeContext>,
    #[props(default)] key_size_slot: Option<Element>,
    #[props(default)] relations_slot: Option<Element>,
) -> Element {
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.scope.read();
        let _ = store.document.read();
        let _ = store.scene.read();
    }
    let error = use_signal(|| None::<String>);
    let Some(projection) = controller.projection() else {
        return rsx! {};
    };
    let anchor_pick = AnchorPick {
        pending: anchor_pick_pending,
        on_pick: on_pick_anchor,
        on_cancel: on_cancel_anchor_pick,
        on_navigate: on_navigate_anchor_part,
    };
    use MatrixTransformFields as F;
    let content = match &projection.fields {
        F::Matrix {
            origin,
            rotation,
            mirror,
            mirror_y_locked,
            anchor,
            ..
        } => render_matrix_section(
            &controller,
            &projection.owner,
            *origin,
            *rotation,
            *mirror,
            *mirror_y_locked,
            anchor.as_ref(),
            anchor_pick,
            error,
            key_size_slot,
            relations_slot,
        ),
        F::Row {
            offset,
            shift,
            bend,
            padding,
            pitch,
            ..
        } => render_row_section(
            &controller,
            *offset,
            *shift,
            *bend,
            *padding,
            *pitch,
            error,
            key_size_slot,
            relations_slot,
        ),
        F::Column {
            offset,
            stagger,
            spread,
            pitch,
            splay_angle,
            rotation,
            splay_origin,
            custom_origin,
            convert,
            ..
        } => render_column_section(
            &controller,
            *offset,
            *stagger,
            *spread,
            *pitch,
            *splay_angle,
            *rotation,
            *splay_origin,
            *custom_origin,
            convert.is_ok(),
            on_pick_splay_origin,
            error,
            key_size_slot,
            relations_slot,
        ),
        F::Key {
            enabled,
            definition_id,
            choices,
            offset,
            rotation,
            shift,
            bend,
            half_exception,
            mirror_target,
            assemblies_local,
            assemblies,
            component_choices,
            ..
        } => render_key_section(
            &controller,
            *enabled,
            definition_id,
            choices,
            *offset,
            *rotation,
            *shift,
            *bend,
            half_exception.as_ref().map(|ex| ex.omitted),
            *mirror_target,
            *assemblies_local,
            assemblies,
            component_choices,
            error,
            key_size_slot,
            relations_slot,
        ),
    };
    rsx! {
        div { class: "grid min-w-0", aria_label: "Matrix transform properties", onkeydown: stop_space_pan,
            {content}
            if let Some(message) = error() { p { role: "alert", class: "od-hint text-destructive!", "{message}" } }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_matrix_section(
    controller: &MatrixTransformController,
    owner: &super::MatrixTransformInspectorOwner,
    origin: Vec2,
    rotation: f64,
    mirror: Option<Mirror>,
    mirror_y_locked: bool,
    anchor: Option<&MatrixAnchor>,
    anchor_pick: AnchorPick,
    mut error: Signal<Option<String>>,
    key_size_slot: Option<Element>,
    relations_slot: Option<Element>,
) -> Element {
    let mut options = vec![(None, "None".to_owned()), (Some(Mirror::X), "X".to_owned())];
    if !mirror_y_locked || mirror == Some(Mirror::Y) {
        options.push((Some(Mirror::Y), "Y".to_owned()));
    }
    let edit = controller.clone();
    rsx! {
        PanelSection { title: "Transform".to_owned(),
            div { class: "od-field-row",
                {number(controller, Field::OriginX, "Origin X", "mm", origin.x, error)}
                {number(controller, Field::OriginY, "Origin Y", "mm", origin.y, error)}
            }
            div { class: "od-field-row",
                {number(controller, Field::MatrixRotation, "Rotation", "°", rotation, error)}
                SelectField::<Option<Mirror>> { label: "Mirror", value: mirror, options, on_commit: move |n| error.set(edit.edit(Field::MatrixMirror, Value::Mirror(n)).err()) }
            }
        }
        {anchor_controls(controller, owner, anchor, error, anchor_pick)}
        {relations_slot}
        {key_size_slot}
    }
}

#[allow(clippy::too_many_arguments)]
fn render_row_section(
    controller: &MatrixTransformController,
    offset: Vec2,
    shift: Vec2,
    bend: f64,
    padding: Option<f64>,
    pitch: f64,
    error: Signal<Option<String>>,
    key_size_slot: Option<Element>,
    relations_slot: Option<Element>,
) -> Element {
    rsx! {
        PanelSection { title: "Row layout".to_owned(),
            div { class: "od-field-row",
                {number(controller, Field::RowShiftX, "Shift X", "mm", shift.x, error)}
                {number(controller, Field::RowShiftY, "Shift Y", "mm", shift.y, error)}
            }
            div { class: "od-field-row",
                {number(controller, Field::RowBend, "Bend", "°", bend, error)}
                {number(controller, Field::RowPadding, "Padding", "mm", padding.unwrap_or(pitch), error)}
            }
        }
        {key_size_slot}
        {relations_slot}
        PanelAccordion { title: "Offsets & actions".to_owned(), default_open: false,
            div { class: "od-field-row",
                {number(controller, Field::RowOffsetX, "Offset X", "mm", offset.x, error)}
                {number(controller, Field::RowOffsetY, "Offset Y", "mm", offset.y, error)}
            }
            div { class: "flex flex-wrap gap-2",
                {action(controller, Field::RowOffsetReset, "Reset offsets", Value::Offset(Vec2::default()), error)}
                SelectionDeleteControl { controller: controller.clone() }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_column_section(
    controller: &MatrixTransformController,
    offset: Vec2,
    stagger: f64,
    spread: Option<f64>,
    pitch: f64,
    splay_angle: f64,
    rotation: f64,
    splay_origin: Vec2,
    custom_origin: bool,
    can_convert_offset: bool,
    on_pick_splay_origin: EventHandler<()>,
    mut error: Signal<Option<String>>,
    key_size_slot: Option<Element>,
    relations_slot: Option<Element>,
) -> Element {
    let (mut affect, edit) = (controller.splay_affect, controller.clone());
    rsx! {
        PanelSection { title: "Stagger & spread".to_owned(),
            div { class: "od-field-row",
                {number(controller, Field::ColumnStagger, "Stagger", "mm", stagger, error)}
                {number(controller, Field::ColumnSplay, "Splay", "°", column_angle(splay_angle, rotation, &affect()), error)}
            }
            {number(controller, Field::ColumnSpread, "Spread", "mm", spread.unwrap_or(pitch), error)}
            SubSection { title: "Splay affects".to_owned(),
                ChoiceRow::<MatrixSplayAffect> {
                    aria_label: "Splay affects".to_owned(),
                    value: affect(),
                    options: vec![
                        (MatrixSplayAffect::Column, "This column".to_owned()),
                        (MatrixSplayAffect::Following, "Following".to_owned()),
                    ],
                    on_select: move |v| affect.set(v),
                }
            }
        }
        {key_size_slot}
        {relations_slot}
        PanelAccordion { title: "Offsets & splay origin".to_owned(), default_open: false,
            div { class: "od-field-row",
                {number(controller, Field::ColumnOffsetX, "Offset X", "mm", offset.x, error)}
                {number(controller, Field::ColumnOffsetY, "Offset Y", "mm", offset.y, error)}
            }
            ToggleField { label: "Custom splay origin", checked: custom_origin, on_commit: move |n| error.set(edit.edit(Field::SplayOriginMode, Value::OriginMode(n)).err()) }
            if custom_origin {
                div { class: "od-field-row",
                    {number(controller, Field::SplayOriginX, "Origin X", "mm", splay_origin.x, error)}
                    {number(controller, Field::SplayOriginY, "Origin Y", "mm", splay_origin.y, error)}
                }
                Button { variant: ButtonVariant::Secondary, class: "justify-self-start", onclick: move |_| on_pick_splay_origin.call(()), "Pick origin" }
            }
            div { class: "flex flex-wrap gap-2 pt-1",
                {action(controller, Field::ColumnOffsetReset, "Reset offsets", Value::Offset(Vec2::default()), error)}
                if can_convert_offset { {action(controller, Field::ColumnOffsetConvert, "Convert to stagger", Value::Number(0.0), error)} }
                SelectionDeleteControl { controller: controller.clone() }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_key_section(
    controller: &MatrixTransformController,
    enabled: bool,
    definition_id: &str,
    choices: &[(String, String)],
    offset: Vec2,
    rotation: f64,
    shift: Vec2,
    bend: f64,
    half_exception_omitted: Option<bool>,
    mirror_target: bool,
    assemblies_local: bool,
    assemblies: &[(String, String)],
    component_choices: &[PartDefinition],
    mut error: Signal<Option<String>>,
    key_size_slot: Option<Element>,
    relations_slot: Option<Element>,
) -> Element {
    let edit = controller.clone();
    rsx! {
        PanelSection { title: "Position & rotation".to_owned(),
            div { class: "od-field-row",
                {number(controller, Field::KeyOffsetX, "Local X", "mm", offset.x, error)}
                {number(controller, Field::KeyOffsetY, "Local Y", "mm", offset.y, error)}
            }
            {number(controller, Field::KeyRotation, "Rotation", "°", rotation, error)}
            {toggle(controller, Field::KeyEnabled, "Enabled", enabled, error)}
        }
        {key_size_slot}
        {relations_slot}
        PanelAccordion { title: "Shift, bend & assembly".to_owned(), default_open: false,
            if let Some(omitted) = half_exception_omitted { {toggle(controller, Field::KeyOmit, "Omit mirrored key", omitted, error)} }
            div { class: "od-field-row",
                {number(controller, Field::KeyShiftX, "Shift X", "mm", shift.x, error)}
                {number(controller, Field::KeyShiftY, "Shift Y", "mm", shift.y, error)}
            }
            {number(controller, Field::KeyBend, "Bend", "°", bend, error)}
            SelectField::<String> { label: "Key assembly", value: definition_id.to_owned(), options: choices.to_vec(), on_commit: move |n| error.set(edit.edit(Field::KeyAssembly, Value::Text(n)).err()) }
            if mirror_target && assemblies_local { {action(controller, Field::KeyAssembliesLocal, "Use mirrored components", Value::Bool(false), error)} }
            for (index, (id, def)) in assemblies.iter().enumerate() {
                div { key: "{id}", class: "grid gap-1.5",
                    SelectField::<String> {
                        label: format!("Replace {id}"), value: def.to_owned(),
                        options: attachment_component_choices(component_choices, def),
                        on_commit: { let (c, mut next) = (controller.clone(), assemblies.to_vec()); move |v| { next[index].1 = v; error.set(c.edit(Field::KeyAttached, Value::Attached(next.clone())).err()); } },
                    }
                    Button { variant: ButtonVariant::Secondary, class: "justify-self-start", onclick: { let (c, mut rem) = (controller.clone(), assemblies.to_vec()); rem.remove(index); move |_| error.set(c.edit(Field::KeyAttached, Value::Attached(rem.clone())).err()) }, "Remove {id}" }
                }
            }
            div { class: "flex flex-wrap gap-2 pt-1",
                {action(controller, Field::KeyTransformReset, "Reset local transform", Value::CellTransform { offset: Vec2::default(), rotation: 0.0 }, error)}
                {action(controller, Field::KeyAddAnchoredMatrix, "Add anchored matrix", Value::Text(String::new()), error)}
                SelectionDeleteControl { controller: controller.clone() }
            }
        }
    }
}
