//! Local assembly draft state: opening, customizing, and synchronously saving drafts.
use super::*;

/// Catalogue definitions as owned values, in catalogue order.
pub(super) fn catalogue_definitions(
    entries: &Option<Rc<Vec<CatalogEntry>>>,
) -> impl Iterator<Item = PartDefinition> + '_ {
    entries
        .as_ref()
        .into_iter()
        .flat_map(|entries| entries.iter())
        .map(|entry| (*entry.definition).clone())
}

pub(super) fn new_draft(
    snapshot: &AcceptedSnapshot,
    scope: &Option<Scope>,
) -> Result<AssemblyDraft, String> {
    next_id(&snapshot.document).map(|id| {
        AssemblyDraft::open(
            None,
            AssemblyDefinition {
                id,
                name: "New assembly".into(),
                members: Vec::new(),
            },
            snapshot,
            scope.clone(),
        )
    })
}

pub(super) fn duplicate_draft(
    assembly: &AssemblyDefinition,
    snapshot: &AcceptedSnapshot,
    scope: &Option<Scope>,
) -> Result<AssemblyDraft, String> {
    next_id(&snapshot.document).map(|id| {
        let value = AssemblyDefinition {
            id,
            name: format!("{} copy", assembly.name),
            members: assembly.members.clone(),
        };
        AssemblyDraft::open(None, value, snapshot, scope.clone())
    })
}

/// A new draft seeded from the selected key assembly preset's recipe.
pub(super) fn customized_preset_draft(
    runtime: &crate::runtime::Runtime,
    scope: &Option<Scope>,
    preset: Option<MatrixPresetId>,
    orientation: SwitchOrientation,
    catalogue_entries: &Option<Rc<Vec<CatalogEntry>>>,
) -> Result<AssemblyDraft, String> {
    let Some(preset) = preset else {
        return Err("Select a key assembly before customizing it.".into());
    };
    // Customizing only opens a local draft from the live accepted
    // project; the save resolver revalidates it on commit.
    let current_model = runtime.model();
    let Some(current) = current_model.accepted.as_ref() else {
        return Err("The accepted project is unavailable.".into());
    };
    if current_model.lifecycle != Lifecycle::Ready
        || current_model.durability
            != (Durability::Saved {
                revision: current.document.revision,
            })
        || runtime.scope() != *scope
    {
        return Err(
            "The project or Parts scope changed. Reopen the preset before customizing it.".into(),
        );
    }
    let id = next_id(&current.document)?;
    let preset_definitions: Vec<_> = catalogue_definitions(catalogue_entries).collect();
    let recipe = customization_recipe(preset, &preset_definitions, orientation)?;
    let value =
        crate::parts_assembly_preset_draft::from_recipe(id, name(preset).to_uppercase(), recipe);
    Ok(AssemblyDraft::open(None, value, current, scope.clone()))
}

/// The open draft, its view generation, and the panel's feedback line.
#[derive(Clone, Copy)]
pub(super) struct EditorState {
    pub(super) editing: Signal<Option<AssemblyDraft>>,
    pub(super) generation: Signal<u64>,
    pub(super) feedback: Signal<Option<String>>,
}

impl EditorState {
    pub(super) fn open(mut self, draft: Result<AssemblyDraft, String>) {
        match draft {
            Ok(draft) => {
                self.feedback.set(None);
                self.generation += 1;
                self.editing.set(Some(draft));
            }
            Err(error) => self.feedback.set(Some(error)),
        }
    }

    pub(super) fn close(mut self) {
        self.generation += 1;
        self.editing.set(None);
        self.feedback.set(None);
    }

    pub(super) fn save(
        mut self,
        runtime: &Rc<crate::runtime::Runtime>,
        scope: &Option<Scope>,
        definitions: impl FnOnce() -> Vec<PartDefinition>,
    ) {
        let Some(draft) = self.editing.read().clone() else {
            return;
        };
        let current_scope = runtime.scope();
        let Some(current) = runtime.model().accepted else {
            self.feedback
                .set(Some("The accepted project is unavailable.".into()));
            return;
        };
        if *scope != current_scope
            || draft.scope != current_scope
            || draft.document_id != current.document.id
            || draft.session_epoch != current.session_epoch
        {
            self.feedback.set(Some("The project or Parts scope changed while this assembly draft was open. Reopen it before saving.".into()));
            return;
        }
        // The commit is synchronous: a newly created assembly is the one
        // whose id was not present in the accepted document beforehand
        // (its resolver may suffix a colliding id).
        let known_ids: std::collections::BTreeSet<&str> = current
            .document
            .assemblies
            .iter()
            .map(|assembly| assembly.id.as_str())
            .collect();
        match runtime.commit(
            "parts-assembly-editor",
            assembly_save_resolver(draft.clone(), definitions()),
        ) {
            Ok(accepted) => {
                let id = &draft.value.id;
                let saved = if draft.base.is_some() {
                    accepted
                        .document
                        .assemblies
                        .iter()
                        .find(|assembly| &assembly.id == id)
                } else {
                    accepted
                        .document
                        .assemblies
                        .iter()
                        .find(|assembly| !known_ids.contains(assembly.id.as_str()))
                };
                if let Some(saved) = saved {
                    self.editing.with_mut(|current| {
                        if let Some(current) =
                            current.as_mut().filter(|current| &current.value.id == id)
                        {
                            current.base = Some(saved.clone());
                            current.value.id = saved.id.clone();
                            current
                                .assets
                                .retain(|asset| !accepted.document.assets.contains(asset));
                        }
                    });
                }
                self.feedback.set(None);
            }
            Err(message) => self.feedback.set(Some(message)),
        }
    }
}
