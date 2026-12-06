//! Assembly geometry form sections: rotary profile, measured volumes, new-volume entry, and models.
use super::*;

/// Draft halves and feedback slot shared by every section of one editor generation.
#[derive(Clone, Copy)]
pub(super) struct ProfileForm {
    pub(super) generation: u64,
    pub(super) profile: ProfileDraft<ModuleProfileDraft>,
    pub(super) rotary: ProfileDraft<ModuleRotaryDraft>,
    pub(super) error: Signal<Option<ModuleProfileError>>,
}

impl ProfileForm {
    pub(super) fn edit_profile(self, change: impl FnOnce(&mut ModuleProfileDraft)) {
        self.profile.edit(self.generation, change);
    }

    fn edit_rotary(self, change: impl FnOnce(&mut ModuleRotaryDraft)) {
        self.rotary.edit(self.generation, change);
    }

    fn clear_error(mut self) {
        self.error.set(None);
    }
}

pub(super) fn rotary_fieldset(
    form: ProfileForm,
    submit_profile: Callback<Option<Option<RotaryProfile>>>,
) -> Element {
    let rotary = form.rotary;
    rsx! {
        fieldset { class: "grid gap-2",
            legend { "Rotary encoder profile" }
            p { "The source identifies its terminals and EC11 driver. Enter confirmed pulses and actions per rotation before expecting firmware export to qualify this module." }
            div { class: "grid gap-2",
                TextCommitField { label: "A terminal", aria_label: "Rotary A terminal", value: "{rotary.current().a}", on_commit: move |value| { form.edit_rotary(|draft| draft.a = value); } }
                TextCommitField { label: "B terminal", aria_label: "Rotary B terminal", value: "{rotary.current().b}", on_commit: move |value| { form.edit_rotary(|draft| draft.b = value); } }
                TextCommitField { label: "Common terminal", aria_label: "Rotary common terminal", value: "{rotary.current().common}", on_commit: move |value| { form.edit_rotary(|draft| draft.common = value); } }
                SelectField::<String> {
                    label: "Driver",
                    aria_label: "Rotary driver",
                    value: "{rotary.current().driver}",
                    options: vec![("".to_owned(), "Choose driver…".to_owned()), ("ec11".to_owned(), "EC11".to_owned())],
                    on_commit: move |value: String| { form.edit_rotary(|draft| draft.driver = value); },
                }
                NumericField { label: "Pulses per rotation", aria_label: "Rotary pulses per rotation", min: Some(1.0), step: Some(1.0), value: rotary.current().steps.map(f64::from).unwrap_or_default(), mixed: rotary.current().steps.is_none(), placeholder: "Enter a number", on_commit: move |number: f64| { form.edit_rotary(|draft| draft.steps = whole_u16(number)); } }
                NumericField { label: "Actions per rotation", aria_label: "Rotary actions per rotation", min: Some(1.0), step: Some(1.0), value: rotary.current().triggers_per_rotation.map(f64::from).unwrap_or_default(), mixed: rotary.current().triggers_per_rotation.is_none(), placeholder: "Enter a number", on_commit: move |number: f64| { form.edit_rotary(|draft| draft.triggers_per_rotation = whole_u16(number)); } }
            }
            Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, onclick: move |_| submit_profile.call(Some(None)), "Save rotary profile" }
        }
    }
}

/// Measured volume and functional opening rows, each removable from the draft.
pub(super) fn measured_volumes(form: ProfileForm, current: &ModuleProfileDraft) -> Element {
    rsx! {
        for (index, volume) in current.volumes.iter().enumerate() {
            div { class: "flex flex-wrap items-center justify-between gap-2", key: "volume-{volume.id}",
                span { "{volume.purpose} · {volume.geometry.height} mm · " if volume.qualified { "Reviewed" } else { "Unreviewed" } " · {volume.source}" }
                Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, aria_label: "Remove measured volume {index + 1}", onclick: move |_| {
                    form.edit_profile(|draft| if index < draft.volumes.len() { draft.volumes.remove(index); });
                    form.clear_error();
                }, "Remove" }
            }
        }
        for (index, opening) in current.openings.iter().enumerate() {
            div { class: "flex flex-wrap items-center justify-between gap-2", key: "opening-{opening.id}",
                span { "Opening · {opening.geometry.height} mm · " if opening.qualified { "Reviewed" } else { "Unreviewed" } " · {opening.source}" }
                Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, aria_label: "Remove functional opening {index + 1}", onclick: move |_| {
                    form.edit_profile(|draft| if index < draft.openings.len() { draft.openings.remove(index); });
                    form.clear_error();
                }, "Remove" }
            }
        }
    }
}

/// The new measured volume's purpose, box, evidence, and review fields.
pub(super) fn volume_fields(mut shape: Signal<ModuleVolumeDraft>) -> Element {
    rsx! {
        SelectField::<String> {
            label: "Volume purpose",
            aria_label: "Module volume purpose",
            value: "{shape().purpose}",
            options: vec![("occupied".to_owned(), "Component body".to_owned()), ("support".to_owned(), "Mounting hardware".to_owned()), ("service".to_owned(), "Cable / service space".to_owned()), ("opening".to_owned(), "Functional opening".to_owned())],
            on_commit: move |value: String| shape.with_mut(|shape| shape.purpose = value),
        }
        div { class: "grid grid-cols-2 gap-2",
            NumericField { label: "X · mm", aria_label: "Module volume X", step: Some(0.1), value: shape().x.unwrap_or_default(), mixed: shape().x.is_none(), placeholder: "Enter a number", on_commit: move |number: f64| shape.with_mut(|shape| shape.x = Some(number)) }
            NumericField { label: "Y · mm", aria_label: "Module volume Y", step: Some(0.1), value: shape().y.unwrap_or_default(), mixed: shape().y.is_none(), placeholder: "Enter a number", on_commit: move |number: f64| shape.with_mut(|shape| shape.y = Some(number)) }
            NumericField { label: "Width · mm", aria_label: "Module volume width", min: Some(0.1), step: Some(0.1), value: shape().width.unwrap_or_default(), mixed: shape().width.is_none(), placeholder: "Enter a number", on_commit: move |number: f64| shape.with_mut(|shape| shape.width = Some(number)) }
            NumericField { label: "Depth · mm", aria_label: "Module volume depth", min: Some(0.1), step: Some(0.1), value: shape().depth.unwrap_or_default(), mixed: shape().depth.is_none(), placeholder: "Enter a number", on_commit: move |number: f64| shape.with_mut(|shape| shape.depth = Some(number)) }
            NumericField { label: "Z from midplane · mm", aria_label: "Module volume Z", step: Some(0.1), value: shape().z.unwrap_or_default(), mixed: shape().z.is_none(), placeholder: "Enter a number", on_commit: move |number: f64| shape.with_mut(|shape| shape.z = Some(number)) }
            NumericField { label: "Height · mm", aria_label: "Module volume height", min: Some(0.1), step: Some(0.1), value: shape().height.unwrap_or_default(), mixed: shape().height.is_none(), placeholder: "Enter a number", on_commit: move |number: f64| shape.with_mut(|shape| shape.height = Some(number)) }
        }
        TextCommitField { label: "Dimension evidence", aria_label: "Module volume evidence", value: "{shape().source}", on_commit: move |value| shape.with_mut(|shape| shape.source = value) }
        ToggleField {
            label: "Dimensions and datum reviewed", checked: shape().qualified,
            on_commit: move |checked| shape.with_mut(|shape| shape.qualified = checked),
        }
    }
}

/// Per-model offset/rotation/scale fieldsets with a remove action.
pub(super) fn model_fieldsets(form: ProfileForm, models: &[PartModel]) -> Element {
    rsx! {
        for (model_index, model) in models.iter().enumerate() {
            fieldset { class: "grid gap-2", key: "model-{model.asset_id}-{model_index}",
                legend { "{model.asset_id}" }
                for (vector_name, field) in [("offset", ModelVector::Offset), ("rotation", ModelVector::Rotation), ("scale", ModelVector::Scale)] {
                    ModelTransformFieldset { title: vector_name.to_owned(), value: model_vector(model, field), step: Some(0.1),
                        labels: [format!("{vector_name} x"), format!("{vector_name} y"), format!("{vector_name} z")],
                        aria_labels: Some([
                            format!("Module model {} {vector_name} x", model_index + 1),
                            format!("Module model {} {vector_name} y", model_index + 1),
                            format!("Module model {} {vector_name} z", model_index + 1),
                        ]),
                        on_commit: move |(axis, value)| {
                            form.edit_profile(|draft| if let Some(model) = draft.models.get_mut(model_index) {
                                set_model_axis(model, field, axis, value);
                            });
                        },
                    }
                }
                Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, aria_label: "Remove module model {model_index + 1}", onclick: move |_| {
                    form.edit_profile(|draft| if model_index < draft.models.len() { draft.models.remove(model_index); });
                    form.clear_error();
                }, "Remove model" }
            }
        }
    }
}
