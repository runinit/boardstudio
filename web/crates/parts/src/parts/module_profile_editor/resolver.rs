//! Owner admission and the ADR-0005 document-scoped module profile resolver.
use super::*;

pub(super) fn module_profile_owner_is_current(
    runtime: &Runtime,
    captured: &CapturedPartsOwner,
    selected: &PartsSelection,
    selection_generation: u64,
    workspace: &Signal<Workspace>,
) -> Option<AcceptedSnapshot> {
    let live = runtime.model().accepted?;
    // ADR-0005: session + document + scope lineage via ScopedOwner, never the
    // snapshot token or revision, so queued profile saves resolve against
    // whatever document is accepted when they run.
    captured
        .is_current(
            runtime.scope().as_ref(),
            &live,
            selected(),
            selection_generation,
            Some(workspace()),
        )
        .then_some(live)
}

pub(super) fn module_profile_resolver(
    owner: ScopedOwner,
    project_owned_at_start: bool,
    original: ModuleDefinition,
    draft: ModuleProfileDraft,
    rotary: Option<Option<RotaryProfile>>,
    reviewed: bool,
) -> EditResolver {
    EditResolver::new(
        "parts-module-profile",
        move |snapshot: &AcceptedSnapshot| {
            if !owner.matches_document(snapshot) {
                return Resolution::Retire("The selected module's project changed.".into());
            }
            let resolve = || -> Result<ModuleDefinition, String> {
                let latest_project = snapshot
                    .document
                    .module_definitions
                    .iter()
                    .find(|definition| definition.id == original.id);
                if project_owned_at_start && latest_project.is_none() {
                    return Err(
            "This project-owned module definition was removed. Re-select it before saving.".into(),
        );
                }
                let mut latest = latest_project.cloned().unwrap_or_else(|| original.clone());
                if latest.source != original.source
                    || latest.circuit != original.circuit
                    || latest.interfaces != original.interfaces
                {
                    return Err("The module source, circuit, or connector mapping changed. Re-select it before editing its profile.".into());
                }
                if let Some(rotary) = &rotary {
                    latest.electrical.rotary_profile = rotary.clone();
                } else {
                    latest.volumes = draft.volumes.clone();
                    latest.openings = draft.openings.clone();
                    latest.models = draft.models.clone();
                }
                if reviewed
                    && !latest.volumes.is_empty()
                    && latest
                        .volumes
                        .iter()
                        .chain(&latest.openings)
                        .all(|volume| volume.qualified)
                {
                    latest.gates.retain(|gate| {
                        !(gate.output == HardwareOutput::Mechanical
                            && gate.code == "assembled-envelope")
                    });
                }
                if latest
                    .models
                    .iter()
                    .any(|model| !model_transform_is_valid(model))
                {
                    return Err(
                        "Model transforms need finite coordinates and positive scale.".into(),
                    );
                }
                Ok(latest)
            };
            match resolve() {
                Ok(latest)
                    if snapshot
                        .document
                        .module_definitions
                        .iter()
                        .any(|definition| definition == &latest) =>
                {
                    Resolution::Unchanged
                }
                Ok(latest) => replacement_commit(
                    EditOperation::SetModuleDefinition { definition: latest },
                    vec![original.id.clone()],
                ),
                Err(reason) => Resolution::Retire(reason),
            }
        },
    )
}
