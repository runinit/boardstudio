//! Definition-level module profile draft and accepted edit path.
use super::model_transform::{
    ModelTransformFieldset, ModelVector, model_transform_is_valid, model_vector, new_model,
    set_model_axis,
};
use super::state::{PartsSelection, PartsSelectionGeneration};
use crate::parts_custom_definition::{CapturedPartsOwner, replacement_commit};
use crate::{presentation::WorkspaceState, runtime::Runtime};
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution, Scope};
use boardstudio_model::model::{
    CaseOpening, EditOperation, EncoderDriver, HardwareOutput, ModuleDefinition, ModuleVolume,
    PartModel, RotaryProfile, Vec2,
};
use boardstudio_web_ui_model::{ScopedOwner, Workspace};
use boardstudio_web_ui_shared::inspector_fields::{
    NumericField, SelectField, TOUCH_CLS, TextCommitField, ToggleField,
};
use boardstudio_web_ui_shared::inspector_primitives::PanelAccordion;
use boardstudio_web_ui_shared::scoped_commit::{LiveOwner, ScopedCommit, use_scoped_commit};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
};
use boardstudio_web_ui_shared::use_owner_generation;
use dioxus::prelude::*;
use std::rc::Rc;

#[path = "module_profile_editor/draft.rs"]
mod draft;
#[path = "module_profile_editor/resolver.rs"]
mod resolver;
#[path = "module_profile_editor/sections.rs"]
mod sections;
use draft::{
    ModuleProfileDraft, ModuleProfileError, ModuleRotaryDraft, ModuleVolumeDraft, ProfileDraft,
    rotary_profile_from_draft, use_profile_draft, whole_u16,
};
use resolver::{module_profile_owner_is_current, module_profile_resolver};
use sections::{ProfileForm, measured_volumes, model_fieldsets, rotary_fieldset, volume_fields};

#[component]
pub fn ModuleProfileEditor(
    snapshot: AcceptedSnapshot,
    definition: ModuleDefinition,
    project_owned: bool,
    scope: Option<Scope>,
    selected: PartsSelection,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let selection_generation = use_context::<PartsSelectionGeneration>().0;
    let workspace = use_context::<WorkspaceState>().0;
    if let Some(app) = boardstudio_web_ui_model::store::try_use_app_store() {
        let _ = app.document.read();
        let _ = app.scope.read();
    }
    let baseline = ModuleProfileDraft::from_definition(&definition);
    let baseline_rotary =
        ModuleRotaryDraft::from_profile(definition.electrical.rotary_profile.as_ref());
    let captured = CapturedPartsOwner::capture(
        &snapshot,
        scope.clone(),
        Some((scope.clone(), format!("module:{}", definition.id))),
        Some(selection_generation()),
    );
    let owner = captured.owner.clone();
    let generation = use_owner_generation(&captured);
    let profile = use_profile_draft(generation, &baseline);
    let rotary = use_profile_draft(generation, &baseline_rotary);
    let mut shape = use_signal(ModuleVolumeDraft::default);
    let mut review_choice = use_signal(|| None);
    let commit: ScopedCommit = use_scoped_commit(runtime.clone());
    let mut error = use_signal(|| None::<ModuleProfileError>);
    let form = ProfileForm {
        generation,
        profile,
        rotary,
        error,
    };
    let mut changes = use_hook(|| CopyValue::new(0_u64));
    let edit_generation = use_memo(move || {
        let _ = profile.edit.read();
        let _ = rotary.edit.read();
        let next = changes.read().wrapping_add(1);
        changes.set(next);
        next
    });
    let review_generation = use_owner_generation(&(
        generation,
        baseline.clone(),
        baseline_rotary.clone(),
        edit_generation(),
    ));
    let reviewed = move || review_choice() == Some(review_generation);
    let current_owner = module_profile_owner_is_current(
        &runtime,
        &captured,
        &selected,
        selection_generation(),
        &workspace,
    );
    let visible_error = error()
        .filter(|feedback| feedback.generation == generation && current_owner.is_some())
        .map(|feedback| feedback.message)
        .or_else(|| {
            current_owner
                .as_ref()
                .and_then(|_| commit.error_for(&generation.to_string()))
        });
    let runtime_for_add = runtime.clone();
    let add_volume = {
        let add_captured = captured.clone();
        move |_| {
            if module_profile_owner_is_current(
                &runtime_for_add,
                &add_captured,
                &selected,
                selection_generation(),
                &workspace,
            )
            .is_none()
            {
                return;
            }
            let shape_value = shape();
            let measured = match shape_value.measured() {
                Ok(measured) => measured,
                Err(message) => {
                    error.set(Some(ModuleProfileError {
                        generation,
                        message,
                    }));
                    return;
                }
            };
            let id = loop {
                let candidate = format!("volume/parts-{}", runtime_for_add.operation().0);
                let current = profile.current();
                if current
                    .volumes
                    .iter()
                    .chain(&current.openings)
                    .all(|volume| volume.id != candidate)
                {
                    break candidate;
                }
            };
            let volume = shape_value.into_volume(id, measured);

            form.edit_profile(|draft| {
                if volume.purpose == "opening" {
                    draft.openings.push(volume);
                } else {
                    draft.volumes.push(volume);
                }
            });
            shape.set(ModuleVolumeDraft::default());
            error.set(None);
        }
    };

    let submit_profile = use_callback({
        let runtime = runtime.clone();
        let owner = owner.clone();
        let submit_captured = captured.clone();
        let original = definition.clone();
        let baseline = baseline.clone();
        let commit = commit.clone();
        move |rotary_override: Option<Option<RotaryProfile>>| {
            if module_profile_owner_is_current(
                &runtime,
                &submit_captured,
                &selected,
                selection_generation(),
                &workspace,
            )
            .is_none()
            {
                return;
            }
            let rotary_override = match rotary_override {
                Some(_) => match rotary_profile_from_draft(&rotary.current()) {
                    Ok(profile) => Some(Some(profile)),
                    Err(message) => {
                        error.set(Some(ModuleProfileError {
                            generation,
                            message,
                        }));
                        return;
                    }
                },
                None => None,
            };
            let (profile_draft, reviewed) = if rotary_override.is_some() {
                (baseline.clone(), false)
            } else {
                (profile.current(), reviewed())
            };
            let rotary_save = rotary_override.is_some();
            let resolver = module_profile_resolver(
                owner.clone(),
                project_owned,
                original.clone(),
                profile_draft,
                rotary_override,
                reviewed,
            );
            // ADR-0005 document-scoped commit: the profile save resolves against
            // whatever document is accepted when it runs, surviving revision advances.
            let scoped = owner.clone().with_workspace(Workspace::Parts);
            commit.commit_for(
                &scoped,
                LiveOwner::document(runtime.scope().as_ref()).with_workspace(workspace()),
                "parts-module-profile",
                Some(&generation.to_string()),
                || resolver,
            );
            if rotary_save {
                rotary.clear();
            } else {
                profile.clear();
            }
            error.set(None);
        }
    });

    let candidate_models = definition.candidate_models.clone();
    let attach_candidate = use_callback({
        let candidates = candidate_models.clone();
        move |asset_id: String| {
            if candidates
                .iter()
                .any(|candidate| candidate.asset_id == asset_id)
            {
                form.edit_profile(|draft| {
                    if !draft.models.iter().any(|model| model.asset_id == asset_id) {
                        draft.models.push(new_model(asset_id));
                    }
                });
            }
        }
    });
    let current_draft = profile.current();
    let rotary_profile_exists = definition.electrical.rotary_profile.is_some();
    rsx! {
        PanelAccordion {
            title: "Assembly geometry",
            badge: format!("{} volumes · {} openings", current_draft.volumes.len(), current_draft.openings.len()),
            default_open: false,
            p { "Coordinates use the module PCB midplane. Positive Z faces the module front. Unknown dimensions remain unqualified." }
            if rotary_profile_exists {
                {rotary_fieldset(form, submit_profile)}
            }
            {measured_volumes(form, &current_draft)}
            {volume_fields(shape)}
            Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, onclick: add_volume, "Add measured volume" }
            SelectField::<String> {
                label: "Attach candidate model", aria_label: "Module candidate model", value: String::new(),
                placeholder: "Select source model…",
                disabled: candidate_models.iter().all(|candidate| current_draft.models.iter().any(|model| model.asset_id == candidate.asset_id)),
                options: candidate_models.iter().filter(|candidate| !current_draft.models.iter().any(|model| model.asset_id == candidate.asset_id))
                    .map(|candidate| (candidate.asset_id.clone(), candidate.name.clone())).collect(),
                on_commit: attach_candidate,
            }
            {model_fieldsets(form, &current_draft.models)}
            ToggleField {
                label: "Complete assembly, mounts, functional openings and cable clearance reviewed", checked: reviewed(),
                on_commit: move |checked: bool| review_choice.set(checked.then_some(review_generation)),
            }
            p { "Saving a candidate model retains its alignment review. Electrical repairs, driver support and other missing evidence keep their own blockers." }
            Button { variant: ButtonVariant::Default, class: TOUCH_CLS, disabled: current_owner.is_none(), onclick: move |_| submit_profile.call(None), "Save project module profile" }
            if let Some(message) = visible_error { Alert { variant: AlertVariant::Destructive, "{message}" } }
        }
    }
}
