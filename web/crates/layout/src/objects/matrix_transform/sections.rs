//! Matrix, row, column, and key inspector view sections.

use crate::matrix_transform_operation::{
    MatrixTransformField as Field, MatrixTransformFields, MatrixTransformValue as Value,
    attachment_component_choices, column_angle,
};
use crate::objects::{TreeContext, stop_space_pan};
use boardstudio_model::model::{MatrixSplayAffect, Mirror, Vec2};
use boardstudio_web_ui_shared::inspector_fields::{SelectField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, ChoiceStyle, PanelAccordion, PanelSection, SubSection,
};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;

use super::anchor::{AnchorPick, anchor_controls};
use super::controls::{SelectionDeleteControl, action, number, toggle};
use super::{MatrixTransformController, MatrixTransformProjection};

struct SectionCtx<'a> {
    controller: &'a MatrixTransformController,
    error: Signal<Option<String>>,
    key_size_slot: Option<Element>,
    relations_slot: Option<Element>,
}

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
    let ctx = SectionCtx {
        controller: &controller,
        error,
        key_size_slot,
        relations_slot,
    };
    let anchor_pick = AnchorPick {
        pending: anchor_pick_pending,
        on_pick: on_pick_anchor,
        on_cancel: on_cancel_anchor_pick,
        on_navigate: on_navigate_anchor_part,
    };
    let content = match &projection.fields {
        MatrixTransformFields::Matrix { .. } => {
            render_matrix_section(ctx, &projection, anchor_pick)
        }
        MatrixTransformFields::Row { .. } => render_row_section(ctx, &projection.fields),
        MatrixTransformFields::Column { .. } => {
            render_column_section(ctx, &projection.fields, on_pick_splay_origin)
        }
        MatrixTransformFields::Key { .. } => render_key_section(ctx, &projection.fields),
    };
    rsx! {
        div { class: "grid min-w-0", aria_label: "Matrix transform properties", onkeydown: stop_space_pan,
            {content}
            if let Some(message) = error() { p { role: "alert", class: "od-hint text-destructive!", "{message}" } }
        }
    }
}

fn render_matrix_section(
    mut ctx: SectionCtx<'_>,
    projection: &MatrixTransformProjection,
    anchor_pick: AnchorPick,
) -> Element {
    let MatrixTransformFields::Matrix {
        origin,
        rotation,
        mirror,
        mirror_y_locked,
        anchor,
        ..
    } = &projection.fields
    else {
        return rsx! {};
    };
    let mut options = vec![(None, "None".to_owned()), (Some(Mirror::X), "X".to_owned())];
    if !*mirror_y_locked || *mirror == Some(Mirror::Y) {
        options.push((Some(Mirror::Y), "Y".to_owned()));
    }
    let edit = ctx.controller.clone();
    rsx! {
        PanelSection { title: "Transform".to_owned(),
            div { class: "od-field-row",
                {number(ctx.controller, Field::OriginX, "Origin X", "mm", origin.x, ctx.error)}
                {number(ctx.controller, Field::OriginY, "Origin Y", "mm", origin.y, ctx.error)}
            }
            div { class: "od-field-row",
                {number(ctx.controller, Field::MatrixRotation, "Rotation", "°", *rotation, ctx.error)}
                SelectField::<Option<Mirror>> { label: "Mirror", value: *mirror, options, on_commit: move |n| ctx.error.set(edit.edit(Field::MatrixMirror, Value::Mirror(n)).err()) }
            }
        }
        {anchor_controls(ctx.controller, &projection.owner, anchor.as_ref(), ctx.error, anchor_pick)}
        {ctx.relations_slot}
        {ctx.key_size_slot}
    }
}

fn render_row_section(ctx: SectionCtx<'_>, fields: &MatrixTransformFields) -> Element {
    let MatrixTransformFields::Row {
        offset,
        shift,
        bend,
        padding,
        pitch,
        ..
    } = fields
    else {
        return rsx! {};
    };
    rsx! {
        PanelSection { title: "Row layout".to_owned(),
            div { class: "od-field-row",
                {number(ctx.controller, Field::RowShiftX, "Shift X", "mm", shift.x, ctx.error)}
                {number(ctx.controller, Field::RowShiftY, "Shift Y", "mm", shift.y, ctx.error)}
            }
            div { class: "od-field-row",
                {number(ctx.controller, Field::RowBend, "Bend", "°", *bend, ctx.error)}
                {number(ctx.controller, Field::RowPadding, "Padding", "mm", padding.unwrap_or(*pitch), ctx.error)}
            }
        }
        {ctx.key_size_slot}
        {ctx.relations_slot}
        PanelAccordion { title: "Offsets & actions".to_owned(), default_open: false,
            div { class: "od-field-row",
                {number(ctx.controller, Field::RowOffsetX, "Offset X", "mm", offset.x, ctx.error)}
                {number(ctx.controller, Field::RowOffsetY, "Offset Y", "mm", offset.y, ctx.error)}
            }
            div { class: "flex flex-wrap gap-2",
                {action(ctx.controller, Field::RowOffsetReset, "Reset offsets", Value::Offset(Vec2::default()), ctx.error)}
                SelectionDeleteControl { controller: ctx.controller.clone() }
            }
        }
    }
}

fn render_column_section(
    mut ctx: SectionCtx<'_>,
    fields: &MatrixTransformFields,
    on_pick_splay_origin: EventHandler<()>,
) -> Element {
    let MatrixTransformFields::Column {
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
    } = fields
    else {
        return rsx! {};
    };
    let (mut affect, edit) = (ctx.controller.splay_affect, ctx.controller.clone());
    rsx! {
        PanelSection { title: "Stagger & spread".to_owned(),
            div { class: "od-field-row",
                {number(ctx.controller, Field::ColumnStagger, "Stagger", "mm", *stagger, ctx.error)}
                {number(ctx.controller, Field::ColumnSplay, "Splay", "°", column_angle(*splay_angle, *rotation, &affect()), ctx.error)}
            }
            {number(ctx.controller, Field::ColumnSpread, "Spread", "mm", spread.unwrap_or(*pitch), ctx.error)}
            SubSection { title: "Splay affects".to_owned(),
                ChoiceRow::<MatrixSplayAffect> {
                    aria_label: "Splay affects".to_owned(),
                    value: affect(),
                    choice_style: ChoiceStyle::Mode,
                    options: vec![
                        (MatrixSplayAffect::Column, "This column".to_owned()),
                        (MatrixSplayAffect::Following, "Following".to_owned()),
                    ],
                    on_select: move |v| affect.set(v),
                }
            }
        }
        {ctx.key_size_slot}
        {ctx.relations_slot}
        PanelAccordion { title: "Offsets & splay origin".to_owned(), default_open: false,
            div { class: "od-field-row",
                {number(ctx.controller, Field::ColumnOffsetX, "Offset X", "mm", offset.x, ctx.error)}
                {number(ctx.controller, Field::ColumnOffsetY, "Offset Y", "mm", offset.y, ctx.error)}
            }
            ToggleField { label: "Custom splay origin", checked: *custom_origin, on_commit: move |n| ctx.error.set(edit.edit(Field::SplayOriginMode, Value::OriginMode(n)).err()) }
            if *custom_origin {
                div { class: "od-field-row",
                    {number(ctx.controller, Field::SplayOriginX, "Origin X", "mm", splay_origin.x, ctx.error)}
                    {number(ctx.controller, Field::SplayOriginY, "Origin Y", "mm", splay_origin.y, ctx.error)}
                }
                Button { variant: ButtonVariant::Secondary, class: "justify-self-start", onclick: move |_| on_pick_splay_origin.call(()), "Pick origin" }
            }
            div { class: "flex flex-wrap gap-2 pt-1",
                {action(ctx.controller, Field::ColumnOffsetReset, "Reset offsets", Value::Offset(Vec2::default()), ctx.error)}
                if convert.is_ok() { {action(ctx.controller, Field::ColumnOffsetConvert, "Convert to stagger", Value::Number(0.0), ctx.error)} }
                SelectionDeleteControl { controller: ctx.controller.clone() }
            }
        }
    }
}

fn render_key_section(mut ctx: SectionCtx<'_>, fields: &MatrixTransformFields) -> Element {
    let MatrixTransformFields::Key {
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
    } = fields
    else {
        return rsx! {};
    };
    let edit = ctx.controller.clone();
    rsx! {
        PanelSection { title: "Position & rotation".to_owned(),
            div { class: "od-field-row",
                {number(ctx.controller, Field::KeyOffsetX, "Local X", "mm", offset.x, ctx.error)}
                {number(ctx.controller, Field::KeyOffsetY, "Local Y", "mm", offset.y, ctx.error)}
            }
            {number(ctx.controller, Field::KeyRotation, "Rotation", "°", *rotation, ctx.error)}
            {toggle(ctx.controller, Field::KeyEnabled, "Enabled", *enabled, ctx.error)}
        }
        {ctx.key_size_slot}
        {ctx.relations_slot}
        PanelAccordion { title: "Shift, bend & assembly".to_owned(), default_open: false,
            if let Some(ex) = half_exception { {toggle(ctx.controller, Field::KeyOmit, "Omit mirrored key", ex.omitted, ctx.error)} }
            div { class: "od-field-row",
                {number(ctx.controller, Field::KeyShiftX, "Shift X", "mm", shift.x, ctx.error)}
                {number(ctx.controller, Field::KeyShiftY, "Shift Y", "mm", shift.y, ctx.error)}
            }
            {number(ctx.controller, Field::KeyBend, "Bend", "°", *bend, ctx.error)}
            SelectField::<String> { label: "Key assembly", value: definition_id.clone(), options: choices.clone(), on_commit: move |n| ctx.error.set(edit.edit(Field::KeyAssembly, Value::Text(n)).err()) }
            if *mirror_target && *assemblies_local { {action(ctx.controller, Field::KeyAssembliesLocal, "Use mirrored components", Value::Bool(false), ctx.error)} }
            for (index, (id, def)) in assemblies.iter().enumerate() {
                div { key: "{id}", class: "grid gap-1.5",
                    SelectField::<String> {
                        label: format!("Replace {id}"), value: def.to_owned(),
                        options: attachment_component_choices(component_choices, def),
                        on_commit: { let (c, mut next) = (ctx.controller.clone(), assemblies.clone()); move |v| { next[index].1 = v; ctx.error.set(c.edit(Field::KeyAttached, Value::Attached(next.clone())).err()); } },
                    }
                    Button { variant: ButtonVariant::Secondary, class: "justify-self-start", onclick: { let (c, mut rem) = (ctx.controller.clone(), assemblies.clone()); rem.remove(index); move |_| ctx.error.set(c.edit(Field::KeyAttached, Value::Attached(rem.clone())).err()) }, "Remove {id}" }
                }
            }
            div { class: "flex flex-wrap gap-2 pt-1",
                {action(ctx.controller, Field::KeyTransformReset, "Reset local transform", Value::CellTransform { offset: Vec2::default(), rotation: 0.0 }, ctx.error)}
                {action(ctx.controller, Field::KeyAddAnchoredMatrix, "Add anchored matrix", Value::Text(String::new()), ctx.error)}
                SelectionDeleteControl { controller: ctx.controller.clone() }
            }
        }
    }
}
