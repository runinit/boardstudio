//! Shared Parts workspace state tokens, generator draft store, preview mode, and label helpers.
//!
//! Lives in `ui-model` so `layout`, `parts`, and the shell share persistent Parts
//! state without a workspace-to-workspace `layout -> parts` Cargo edge.
use crate::{
    ScopedOwner,
    handoffs::{MatrixPresetId, SwitchOrientation},
};
use boardstudio_application::Scope;
use boardstudio_model::model::PartDefinition;
use boardstudio_web_catalogue::catalogue::preferred_label;
use dioxus::prelude::*;
use std::collections::BTreeSet;

/// Stage preview mode for the Parts workspace: single 2D footprint, single 3D
/// model, or side-by-side Split view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PartsViewMode {
    #[default]
    Footprint2D,
    Model3D,
    Split,
}

impl PartsViewMode {
    #[must_use]
    pub const fn shows_2d(self) -> bool {
        matches!(self, Self::Footprint2D | Self::Split)
    }

    #[must_use]
    pub const fn shows_3d(self) -> bool {
        matches!(self, Self::Model3D | Self::Split)
    }

    #[must_use]
    pub const fn data_mode(self) -> &'static str {
        match self {
            Self::Footprint2D => "2d",
            Self::Model3D => "3d",
            Self::Split => "split",
        }
    }
}

/// Data source for the existing Layout matrix-placement lifecycle. Saved
/// assembly recipes carry only their source definitions; Core still validates
/// and commits the matrix plus definition snapshots through SetMatrix.
#[derive(Clone, Copy)]
pub struct AssemblyCreateAction(pub Signal<Option<(ScopeId, EventHandler<MouseEvent>)>>);

pub fn use_assembly_action_provider() {
    let action = use_signal(|| None);
    use_context_provider(|| AssemblyCreateAction(action));
}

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
    pub owner: GeneratorEditOwner,
    pub definition: Option<PartDefinition>,
    pub changed_parameters: BTreeSet<String>,
    pub status: GeneratorPreviewStatus,
}

#[derive(Clone, Copy)]
pub struct GeneratorDraftStore(pub Signal<Option<GeneratorPreviewDraft>>);

pub fn placement_label(definition: &PartDefinition) -> &str {
    preferred_label(definition)
}

#[derive(Clone, Copy)]
pub struct PartsWorkspaceState {
    query: PartsQuery,
    selected: PartsSelection,
    assembly_selection: Signal<Option<MatrixPresetId>>,
    assembly_orientation: Signal<SwitchOrientation>,
    selection_generation: Signal<u64>,
    preview_activation: Signal<u64>,
    view_generation: Signal<u64>,
    generator_draft: Signal<Option<GeneratorPreviewDraft>>,
    view_mode: Signal<PartsViewMode>,
    last_single_view: Signal<PartsViewMode>,
}

pub fn use_parts_workspace_state() -> PartsWorkspaceState {
    let state = PartsWorkspaceState {
        query: use_signal(String::new),
        selected: use_signal(|| None),
        assembly_selection: use_signal(|| None),
        assembly_orientation: use_signal(|| SwitchOrientation::South),
        selection_generation: use_signal(|| 0),
        preview_activation: use_signal(|| 0),
        view_generation: use_signal(|| 0),
        generator_draft: use_signal(|| None),
        view_mode: use_signal(|| PartsViewMode::Footprint2D),
        last_single_view: use_signal(|| PartsViewMode::Footprint2D),
    };
    use_context_provider(|| PartsAssemblySelection(state.assembly_selection));
    use_context_provider(|| PartsAssemblyOrientation(state.assembly_orientation));
    use_context_provider(|| PartsSelectionGeneration(state.selection_generation));
    use_context_provider(|| PartsPreviewActivation(state.preview_activation));
    use_context_provider(|| GeneratorDraftStore(state.generator_draft));
    use_context_provider(|| state);
    state
}

impl PartsWorkspaceState {
    pub fn query(self) -> PartsQuery {
        self.query
    }

    pub fn selected(self) -> PartsSelection {
        self.selected
    }

    pub fn assembly_selection(self) -> Signal<Option<MatrixPresetId>> {
        self.assembly_selection
    }

    pub fn assembly_orientation(self) -> Signal<SwitchOrientation> {
        self.assembly_orientation
    }

    pub fn selection_generation(self) -> Signal<u64> {
        self.selection_generation
    }

    pub fn view_generation(self) -> Signal<u64> {
        self.view_generation
    }

    pub fn view_mode(self) -> Signal<PartsViewMode> {
        self.view_mode
    }

    pub fn last_single_view(self) -> Signal<PartsViewMode> {
        self.last_single_view
    }

    pub fn generator_draft(self) -> Signal<Option<GeneratorPreviewDraft>> {
        self.generator_draft
    }

    pub fn select_mounted_module(mut self, scope: Scope, definition_id: &str) {
        self.selected
            .set(Some((Some(scope), format!("module:{definition_id}"))));
        self.selection_generation
            .with_mut(|g| *g = g.wrapping_add(1));
        self.preview_activation.with_mut(|a| *a = a.wrapping_add(1));
    }
}
