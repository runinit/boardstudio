//! Layout Inspector controls and synchronous commit path for accepted keycap size.
use super::ScopedTreeContext;
use crate::runtime::Runtime;
use boardstudio_application::{Durability, Lifecycle};
use boardstudio_model::model::Vec2;
use boardstudio_web_layout_core::keycap_resize::ResizeAxis;
use boardstudio_web_layout_core::keycap_size_logic::{
    overlap_references, placements, quarter, resize_resolver_for, selected_keycap_ids,
};
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::inspector_fields::NumericField;
use boardstudio_web_ui_shared::inspector_primitives::{ChoiceRow, SectionHeading};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use boardstudio_web_ui_shared::ui::callout::{Callout, CalloutVariant};
use boardstudio_web_ui_shared::ui::field::FieldError;
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct KeySizeItem {
    pub id: String,
    pub size: Vec2,
    pub pitch: Vec2,
    pub gap: Vec2,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeySizeProjection {
    pub board_id: String,
    pub selected_ids: Vec<String>,
    pub items: Vec<KeySizeItem>,
    pub units: Vec2,
    pub mixed: bool,
    pub mixed_x: bool,
    pub mixed_y: bool,
    pub overlap_references: Vec<String>,
}

#[derive(Clone, PartialEq)]
pub struct KeySizeState {
    pub projection: Option<KeySizeProjection>,
    pub editable: bool,
    pub error: Option<String>,
    pub on_resize: EventHandler<(Vec2, Option<ResizeAxis>)>,
}

pub fn use_key_size(
    runtime: Rc<Runtime>,
    selected_context: Signal<Option<ScopedTreeContext>>,
    workspace: Signal<Workspace>,
) -> KeySizeState {
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.scope.read();
        let _ = store.snapshot_meta.read();
        let _ = store.document.read();
        let _ = store.lifecycle.read();
        let _ = store.durability.read();
        let _ = (store.has_gesture)();
        let _ = (store.is_previewing)();
        let _ = store.scene.read();
        let _ = store.selection.read();
    }
    let mut error = use_signal(|| None::<(u64, String)>);
    let selected = selected_context.read().clone();
    let current_workspace = workspace();
    let (projection, editable) = project(&runtime, selected.as_ref(), current_workspace)
        .map_or((None, false), |(p, e)| (Some(p), e));
    let error_scope = (
        current_workspace,
        selected.map(|s| (s.scope, s.context)),
        projection.as_ref().map(|p| p.selected_ids.clone()),
    );
    let error_owner = crate::use_owner_generation(&error_scope);
    let visible_error = error()
        .filter(|(owner, _)| *owner == error_owner)
        .map(|(_, msg)| msg);

    let on_resize = use_callback({
        let runtime = runtime.clone();
        move |(units, axis): (Vec2, Option<ResizeAxis>)| {
            if workspace() != Workspace::Layout {
                return;
            }
            let selected = selected_context.peek().clone();
            let Some((current, editable)) = project(&runtime, selected.as_ref(), Workspace::Layout)
            else {
                return;
            };
            if !should_send(&current, units, axis) {
                return;
            }
            if !editable {
                error.set(Some((
                    error_owner,
                    "The accepted layout is not ready to edit. Wait for it to save, then retry."
                        .into(),
                )));
                return;
            }
            let model = runtime.model();
            let Some(accepted) = model.accepted.as_ref() else {
                return;
            };
            let result = runtime.commit(
                "layout-key-size",
                resize_resolver_for(
                    &accepted.document,
                    current.board_id,
                    current.selected_ids,
                    units,
                    axis,
                ),
            );
            error.set(result.err().map(|msg| (error_owner, msg)));
        }
    });

    KeySizeState {
        projection,
        editable,
        error: visible_error,
        on_resize,
    }
}

fn should_send(projection: &KeySizeProjection, units: Vec2, axis: Option<ResizeAxis>) -> bool {
    match axis {
        Some(ResizeAxis::X) => {
            projection.mixed_x
                || projection
                    .items
                    .iter()
                    .any(|item| quarter((item.size.x + item.gap.x) / item.pitch.x) != units.x)
        }
        Some(ResizeAxis::Y) => {
            projection.mixed_y
                || projection
                    .items
                    .iter()
                    .any(|item| quarter((item.size.y + item.gap.y) / item.pitch.y) != units.y)
        }
        None => projection.mixed || units != projection.units,
    }
}

fn project(
    runtime: &Runtime,
    selected: Option<&ScopedTreeContext>,
    workspace: Workspace,
) -> Option<(KeySizeProjection, bool)> {
    if workspace != Workspace::Layout {
        return None;
    }
    let model = runtime.model();
    let scope = runtime.scope()?;
    let snapshot = model.accepted.as_ref()?;
    if snapshot.session_epoch != scope.session_epoch
        || snapshot.document.id != scope.document_id
        || model.active_board_id != scope.board_id
        || model.active_instance_id != scope.instance_id
    {
        return None;
    }
    if selected.is_some_and(|selected| {
        scope != selected.scope
            || !crate::selection::context_is_current(&model, &scope, &selected.context)
    }) {
        return None;
    }
    let placement_list = placements(
        &snapshot.document,
        &snapshot.scene.matrix_scenes,
        &scope.board_id,
    );
    // The tree context identifies the current Inspector section, but Ctrl/Shift canvas
    // selection can contain parts that are not members of the last hit context. Use the
    // accepted selected IDs as the authority, matching React's selectedKeycaps projection.
    let selected_set = selected_keycap_ids(&model.selected_part_ids, &placement_list);
    let overlap_references =
        overlap_references(&snapshot.document.parts, &placement_list, &selected_set);
    let items: Vec<_> = placement_list
        .iter()
        .filter(|placement| selected_set.contains(&placement.id))
        .filter_map(|placement| {
            let matrix = snapshot
                .document
                .matrices
                .iter()
                .find(|matrix| matrix.id == placement.matrix_id)?;
            Some(KeySizeItem {
                id: placement.id.clone(),
                size: placement.size,
                pitch: matrix.pitch,
                gap: matrix.edge_gap.unwrap_or(Vec2 { x: 1.0, y: 1.0 }),
            })
        })
        .collect();
    if items.is_empty() {
        return None;
    }
    let to_units = |item: &KeySizeItem| Vec2 {
        x: quarter((item.size.x + item.gap.x) / item.pitch.x),
        y: quarter((item.size.y + item.gap.y) / item.pitch.y),
    };
    let units = to_units(&items[0]);
    let unit_items: Vec<_> = items.iter().map(to_units).collect();
    let mixed_x = unit_items.iter().skip(1).any(|c| c.x != units.x);
    let mixed_y = unit_items.iter().skip(1).any(|c| c.y != units.y);
    let mixed = mixed_x || mixed_y;
    // Key-size edits commit synchronously against the accepted snapshot while an earlier save is
    // in flight, so only an unrecoverable, preview/gesture, or unopened session disables controls.
    let editable = model.lifecycle == Lifecycle::Ready
        && matches!(
            model.durability,
            Durability::Saved { .. } | Durability::Saving { .. }
        )
        && model.display_preview.is_none()
        && model.gesture.is_none();
    Some((
        KeySizeProjection {
            board_id: scope.board_id,
            selected_ids: items.iter().map(|item| item.id.clone()).collect(),
            items,
            units,
            mixed,
            mixed_x,
            mixed_y,
            overlap_references,
        },
        editable,
    ))
}

#[component]
pub fn KeySizeControls(state: KeySizeState) -> Element {
    let on_preset_select = {
        let projection = state.projection.clone();
        let on_resize = state.on_resize;
        use_callback(move |size: f64| {
            let Some(projection) = projection.as_ref() else {
                return;
            };
            let next = if projection.units.y > projection.units.x {
                Vec2 { x: 1.0, y: size }
            } else {
                Vec2 { x: size, y: 1.0 }
            };
            on_resize.call((next, None));
        })
    };
    let on_width_commit = {
        let projection = state.projection.clone();
        let on_resize = state.on_resize;
        use_callback(move |next_x: f64| {
            let Some(projection) = projection.as_ref() else {
                return;
            };
            let clamped = quarter(next_x).clamp(0.5, 10.0);
            on_resize.call((
                Vec2 {
                    x: clamped,
                    y: projection.units.y,
                },
                Some(ResizeAxis::X),
            ));
        })
    };
    let on_height_commit = {
        let projection = state.projection.clone();
        let on_resize = state.on_resize;
        use_callback(move |next_y: f64| {
            let Some(projection) = projection.as_ref() else {
                return;
            };
            let clamped = quarter(next_y).clamp(0.5, 10.0);
            on_resize.call((
                Vec2 {
                    x: projection.units.x,
                    y: clamped,
                },
                Some(ResizeAxis::Y),
            ));
        })
    };
    let on_swap_wh = {
        let projection = state.projection.clone();
        let on_resize = state.on_resize;
        use_callback(move |()| {
            let Some(projection) = projection.as_ref() else {
                return;
            };
            let next = Vec2 {
                x: projection.units.y,
                y: projection.units.x,
            };
            on_resize.call((next, None));
        })
    };

    let Some(projection) = state.projection.as_ref() else {
        return rsx! {};
    };
    let units = projection.units;
    let mixed = projection.mixed;
    let overlap_references = &projection.overlap_references;
    let editable = state.editable;
    let overlap_warning = (!overlap_references.is_empty()).then(|| {
        let shown = overlap_references.len().min(8);
        let references = overlap_references[..shown].join(", ");
        let remaining = overlap_references.len().saturating_sub(8);
        if remaining > 0 {
            format!(
                "Keycaps overlap: {references} and {remaining} more. Adjust their rows or columns to clear the overlap."
            )
        } else {
            format!(
                "Keycaps overlap: {references}. Adjust their rows or columns to clear the overlap."
            )
        }
    });
    let value_badge = if mixed {
        "Mixed".to_owned()
    } else {
        format!("{}u × {}u", units.x, units.y)
    };
    let active_preset = if !mixed && units.x.min(units.y) == 1.0 {
        units.x.max(units.y)
    } else {
        0.0
    };
    let preset_options: Vec<(f64, String)> = vec![
        (1.0, "1u".to_owned()),
        (1.25, "1.25u".to_owned()),
        (1.5, "1.5u".to_owned()),
        (1.75, "1.75u".to_owned()),
        (2.0, "2u".to_owned()),
        (2.25, "2.25u".to_owned()),
        (2.75, "2.75u".to_owned()),
        (6.25, "6.25u".to_owned()),
        (7.0, "7u".to_owned()),
    ];

    rsx! {
        section { class: "od-panel-section", aria_label: "Key size",
            onkeydown: super::stop_space_pan,
            SectionHeading { title: "Key size".to_owned(), badge: value_badge }
            ChoiceRow::<f64> {
                aria_label: "Size preset".to_owned(),
                value: active_preset,
                options: preset_options,
                disabled: !editable,
                on_select: on_preset_select,
            }
            div { class: "od-field-row",
                NumericField {
                    label: "Width",
                    unit: "u",
                    aria_label: "Key width",
                    value: units.x,
                    mixed,
                    step: Some(0.25),
                    precision: 2,
                    disabled_reason: (!editable).then(|| "Placement is unavailable".to_owned()),
                    on_commit: on_width_commit,
                }
                NumericField {
                    label: "Height",
                    unit: "u",
                    aria_label: "Key height",
                    value: units.y,
                    mixed,
                    step: Some(0.25),
                    precision: 2,
                    disabled_reason: (!editable).then(|| "Placement is unavailable".to_owned()),
                    on_commit: on_height_commit,
                }
            }
            Button {
                variant: ButtonVariant::Secondary,
                button_type: "button",
                class: "justify-self-start",
                disabled: !editable || mixed || (units.x - units.y).abs() < f64::EPSILON,
                onclick: move |_| on_swap_wh.call(()),
                svg {
                    class: "size-[13px] fill-none stroke-current stroke-[1.7] [stroke-linecap:round] [stroke-linejoin:round]",
                    view_box: "0 0 24 24",
                    "aria-hidden": "true",
                    path { d: "m16 3 4 4-4 4" }
                    path { d: "M20 7H4" }
                    path { d: "m8 21-4-4 4-4" }
                    path { d: "M4 17h16" }
                }
                "Swap W / H"
            }
            if let Some(error) = state.error.as_deref() {
                FieldError { "{error}" }
            }
            if let Some(warning) = overlap_warning {
                div { role: "status",
                    Callout { variant: CalloutVariant::Warning, "{warning}" }
                }
            }
        }
    }
}
