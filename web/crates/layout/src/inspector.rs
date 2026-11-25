use crate::component_inspector::layout_component_edits::commit_position_resolver;
use crate::runtime::Runtime;
use boardstudio_web_ui_shared::inspector_fields::TextField;
use boardstudio_web_ui_shared::scoped_commit::use_scoped_commit;
use boardstudio_web_ui_shared::ui::{
    button::{Button, ButtonVariant},
    callout::{Callout, CalloutVariant},
    field::FieldError,
    input::InputType,
};
use dioxus::prelude::*;
use std::rc::Rc;

mod companion_placement;
mod layout_component_inspector;
pub use companion_placement::{
    CompanionPlacementAction, CompanionPlacementInspector, CompanionPlacementOwner,
    CompanionPlacementProjection,
};
pub use layout_component_inspector::{
    ComponentHeader, ComponentInspectorView, ComponentLayoutBinding, ComponentPosition,
    ComponentPositionAxis, ComponentRelations, LayoutComponentInspector,
    LayoutComponentInspectorAction, LayoutComponentInspectorLifetime,
    LayoutComponentInspectorOwner, LayoutComponentInspectorOwnerKey,
};

fn parse_axis(raw: &str, label: &str) -> Result<f64, String> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("Enter a valid number for {label}."))
}

fn selected_part(
    model: &boardstudio_application::ReadModel,
) -> Option<&boardstudio_model::model::Part> {
    let id = model.selected_part_ids.first()?;
    model
        .accepted
        .as_ref()?
        .document
        .parts
        .iter()
        .find(|part| &part.id == id)
}

fn position_key(part: &boardstudio_model::model::Part) -> (String, u64, u64) {
    (
        part.id.clone(),
        part.pose.at.x.to_bits(),
        part.pose.at.y.to_bits(),
    )
}

#[component]
pub fn Inspector() -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.document.read();
        let _ = store.selection.read();
    }
    let commit = use_scoped_commit(runtime.clone());
    let model = runtime.model();
    let selected = selected_part(&model);
    let current_key = selected.map(position_key);
    let generation = crate::use_owner_generation(&current_key);
    let mut x_edit = use_signal(|| None::<(u64, String)>);
    let mut y_edit = use_signal(|| None::<(u64, String)>);
    let field = move |edit: Signal<Option<(u64, String)>>, bits: u64| {
        edit()
            .filter(|(g, _)| *g == generation)
            .map_or_else(|| f64::from_bits(bits).to_string(), |(_, value)| value)
    };
    let (_, x_bits, y_bits) = current_key.clone().unwrap_or_default();
    let x_text = move || field(x_edit, x_bits);
    let y_text = move || field(y_edit, y_bits);
    let apply_position = {
        let rt = runtime.clone();
        let commit = commit.clone();
        move || {
            let m = rt.model();
            if selected_part(&m).map(position_key) != current_key {
                return;
            }
            let field_id = generation.to_string();
            let x = match parse_axis(&x_text(), "X (mm)") {
                Ok(v) => v,
                Err(msg) => {
                    commit.set_error(Some(&field_id), msg);
                    return;
                }
            };
            let y = match parse_axis(&y_text(), "Y (mm)") {
                Ok(v) => v,
                Err(msg) => {
                    commit.set_error(Some(&field_id), msg);
                    return;
                }
            };
            let _ = commit.commit("layout-old-position", Some(&field_id), || {
                commit_position_resolver(
                    m.selected_part_ids,
                    m.active_board_id,
                    Some(x),
                    Some(y),
                    format!("position-{}", rt.operation().0),
                )
            });
        }
    };
    let submit_click = apply_position.clone();
    let submit_key = apply_position;
    let on_axis_key = move |event: KeyboardEvent| {
        if event.key() == Key::Enter {
            event.prevent_default();
            submit_key();
        }
    };
    rsx! {
        aside { class: "flex flex-col min-w-0 min-h-0 overflow-auto bg-transparent max-[760px]:overflow-visible", "aria-label": "Inspect",
            header { class: "hidden", h2 { "Inspect" } }
            h2 { class: "hidden", "Position" }
            if let Some(part) = selected {
                p { class: "mx-4 text-muted-foreground", "{part.reference}" }
                div { class: "flex flex-col gap-2 px-4", onkeydown: on_axis_key,
                    TextField { id: "m1-position-x".to_owned(), label: "X (mm)".to_owned(), r#type: InputType::Number, value: x_text(), oninput: move |e: FormEvent| x_edit.set(Some((generation, e.value()))) }
                    TextField { id: "m1-position-y".to_owned(), label: "Y (mm)".to_owned(), r#type: InputType::Number, value: y_text(), oninput: move |e: FormEvent| y_edit.set(Some((generation, e.value()))) }
                    Button { variant: ButtonVariant::Secondary, button_type: "button", class: "mt-1", onclick: move |_| submit_click(), "Apply position" }
                }
                if let Some(msg) = commit.error_for(&generation.to_string()) { FieldError { "{msg}" } }
            } else {
                Callout { variant: CalloutVariant::Info, "Select a component to edit its position." }
            }
        }
    }
}
