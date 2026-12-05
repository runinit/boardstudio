//! Shared Parts workspace state tokens, generator draft store, and label helpers.
use boardstudio_application::Scope;
use boardstudio_model::model::PartDefinition;
use boardstudio_web_catalogue::catalogue::preferred_label;
use boardstudio_web_ui_model::{
    ScopedOwner,
    handoffs::{MatrixPresetId, SwitchOrientation},
};
use dioxus::prelude::*;
use std::collections::BTreeSet;

/// Data source for the existing Layout matrix-placement lifecycle. Saved
/// assembly recipes carry only their source definitions; Core still validates
/// and commits the matrix plus definition snapshots through SetMatrix.
#[derive(Clone, Copy)]
pub(super) struct AssemblyCreateAction(
    pub(super) Signal<Option<(ScopeId, EventHandler<MouseEvent>)>>,
);

/// Parent-owned interaction state keeps the reference library query and choice
/// alive while the editor switches between workspaces.
pub type PartsQuery = Signal<String>;
pub type PartsSelection = Signal<Option<(Option<Scope>, String)>>;

#[derive(Clone, Copy)]
pub struct PartsAssemblySelection(pub Signal<Option<MatrixPresetId>>);

#[derive(Clone, Copy)]
pub struct PartsAssemblyOrientation(pub Signal<SwitchOrientation>);

#[derive(Clone, Copy)]
pub struct PartsSelectionGeneration(pub Signal<u64>);

/// Explicit catalogue activation resets the local preview mode. Search/filter
/// changes use `PartsSelectionGeneration` for stale-work admission, but do not
/// count as a user selecting a catalogue item.
#[derive(Clone, Copy)]
pub struct PartsPreviewActivation(pub Signal<u64>);

#[derive(Clone, Debug)]
pub struct GeneratorEditOwner {
    pub owner: ScopedOwner,
    pub captured_scope: Option<Scope>,
    pub captured_selection: Option<(Option<Scope>, String)>,
    pub selection_generation: Option<u64>,
    pub definition_id: String,
    pub base_definition: PartDefinition,
    pub source: String,
    pub generator_version: String,
    pub project_owned_at_start: bool,
}

impl PartialEq for GeneratorEditOwner {
    fn eq(&self, other: &Self) -> bool {
        self.owner == other.owner
            && self.definition_id == other.definition_id
            && self.source == other.source
            && self.generator_version == other.generator_version
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum GeneratorPreviewStatus {
    Pending,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct GeneratorPreviewDraft {
    pub(crate) owner: GeneratorEditOwner,
    pub(crate) definition: Option<PartDefinition>,
    pub(crate) changed_parameters: BTreeSet<String>,
    pub(crate) status: GeneratorPreviewStatus,
}

#[derive(Clone, Copy)]
pub struct GeneratorDraftStore(pub Signal<Option<GeneratorPreviewDraft>>);

pub fn placement_label(definition: &PartDefinition) -> &str {
    preferred_label(definition)
}
