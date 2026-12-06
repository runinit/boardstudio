//! Typed cross-workspace handoff values and project-scoped bridge handles.
//!
//! Feature crates read and dispatch these typed intents without introducing
//! workspace-to-workspace Cargo edges.
use crate::Workspace;
use crate::state::ComponentPlacementAction;
use crate::tree::{ScopedTreeContext, TreeContext};
use boardstudio_application::Scope;
use boardstudio_model::model::{AssemblyDefinition, PartDefinition};

pub use boardstudio_web_catalogue::matrix_setup_operation::MatrixSetupPreset as MatrixPresetId;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitchOrientation {
    #[default]
    South,
    North,
}

impl SwitchOrientation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::South => "south",
            Self::North => "north",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MatrixPlacementSource {
    Preset(MatrixPresetId),
    Assembly {
        assembly: AssemblyDefinition,
        definitions: Vec<PartDefinition>,
    },
}

/// Project-scoped bridge exposing Layout placement actions to Parts and PCB
/// without `parts -> layout` or `pcb -> layout`.
#[derive(Clone, Copy)]
pub struct LayoutPlacementBridge {
    pub busy: dioxus::prelude::Signal<bool>,
    pub error: dioxus::prelude::Signal<Option<String>>,
    pub controller_placement_enabled: dioxus::prelude::Signal<bool>,
    pub controller_back: dioxus::prelude::Signal<Option<dioxus::prelude::EventHandler<()>>>,
    pub layout_target: dioxus::prelude::Signal<Option<String>>,
    pub on_place_component: dioxus::prelude::EventHandler<ComponentPlacementAction>,
    pub on_place_controller: dioxus::prelude::EventHandler<String>,
    pub on_choose_controller: dioxus::prelude::EventHandler<()>,
    pub on_place_assembly: dioxus::prelude::EventHandler<MatrixPlacementSource>,
    pub on_board_placed: dioxus::prelude::EventHandler<()>,
}

/// Matrix a Layout tree selection belongs to, if any.
fn context_matrix_id(context: &TreeContext) -> Option<&str> {
    match context {
        TreeContext::Matrix { matrix_id }
        | TreeContext::Row { matrix_id, .. }
        | TreeContext::Column { matrix_id, .. }
        | TreeContext::Key { matrix_id, .. } => Some(matrix_id),
        TreeContext::Component { matrix_id, .. } => matrix_id.as_deref(),
        _ => None,
    }
}

/// Explicit "Place in" choice that overrides the source matrix's layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlacementDestination {
    /// Board / ungrouped, even when a source matrix has a layout.
    Board,
    /// One named layout on the destination board.
    Layout(String),
}

/// Parts placement handoff: which board/half the catalog places onto, the
/// source matrix the user came from in Layout, an explicit destination
/// override, and the Layout selection to return to.
///
/// Folding observations through [`PartsPlacementHandoff::observe`] keeps the
/// destination stable while the user browses the catalog: only a new matrix
/// selection on the same board/half re-sources it, and only a different
/// board/half (or session) starts a fresh handoff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartsPlacementHandoff {
    pub scope: Scope,
    pub source_matrix_id: Option<String>,
    /// Layout Layout published for the source matrix when it was selected.
    pub source_layout_id: Option<String>,
    pub destination_override: Option<PlacementDestination>,
    /// Exact Layout selection the return action restores.
    pub return_to: Option<ScopedTreeContext>,
}

impl PartsPlacementHandoff {
    #[must_use]
    pub fn for_scope(scope: Scope) -> Self {
        Self {
            scope,
            source_matrix_id: None,
            source_layout_id: None,
            destination_override: None,
            return_to: None,
        }
    }

    #[must_use]
    pub fn board_id(&self) -> &str {
        &self.scope.board_id
    }

    #[must_use]
    pub fn instance_id(&self) -> Option<&str> {
        self.scope.instance_id.as_deref()
    }

    /// Fold one render's live scope, Layout selection and published layout
    /// target into the previous handoff. Idempotent for unchanged inputs.
    #[must_use]
    pub fn observe(
        previous: Option<&Self>,
        scope: &Scope,
        selected: Option<&ScopedTreeContext>,
        published_layout: Option<&str>,
    ) -> Self {
        let mut next = previous
            .filter(|previous| previous.scope.same_location(scope))
            .cloned()
            .unwrap_or_else(|| Self::for_scope(scope.clone()));
        next.scope = scope.clone();
        let source = selected
            .filter(|selected| selected.scope.same_location(scope))
            .and_then(|selected| Some((selected, context_matrix_id(&selected.context)?)));
        if let Some((selected, matrix_id)) = source {
            if next.source_matrix_id.as_deref() != Some(matrix_id) {
                // A different source matrix is a new intent: drop the override.
                next.destination_override = None;
                next.source_matrix_id = Some(matrix_id.to_owned());
                next.source_layout_id = published_layout.map(str::to_owned);
            } else if next.source_layout_id.is_none() {
                next.source_layout_id = published_layout.map(str::to_owned);
            }
            next.return_to = Some(selected.clone());
        }
        next
    }

    /// Record the user's explicit "Place in" choice (`None` = board / ungrouped).
    pub fn override_destination(&mut self, layout_id: Option<String>) {
        self.destination_override = Some(layout_id.map_or(PlacementDestination::Board, |id| {
            PlacementDestination::Layout(id)
        }));
    }

    /// Layout id placement should use: the explicit override, else the
    /// source matrix's layout.
    #[must_use]
    pub fn layout_target(&self) -> Option<&str> {
        match &self.destination_override {
            Some(PlacementDestination::Board) => None,
            Some(PlacementDestination::Layout(id)) => Some(id),
            None => self.source_layout_id.as_deref(),
        }
    }

    /// Layout selection to restore on "Back to Layout", while it is on this
    /// handoff's board/half.
    #[must_use]
    pub fn return_target(&self) -> Option<&ScopedTreeContext> {
        self.return_to
            .as_ref()
            .filter(|target| target.scope.same_location(&self.scope))
    }
}

/// Workspace that owns an Export blocker's fix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportBlockerOwner {
    Case,
    Pcb,
}

impl ExportBlockerOwner {
    #[must_use]
    pub const fn workspace(self) -> Workspace {
        match self {
            Self::Case => Workspace::Case,
            Self::Pcb => Workspace::Pcb,
        }
    }
}

/// Typed Export return-row contract: an Export blocker shortcut records the
/// exact row it left from, and the Case/PCB Apply returns there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportReturnRow {
    pub scope: Scope,
    /// Stable Export row key (deliverable payload id), not its display label.
    pub row_id: String,
    pub owner: ExportBlockerOwner,
    /// Finding key the shortcut focuses in the owning workspace.
    pub blocker_key: String,
}

impl ExportReturnRow {
    /// Where the shortcut opens.
    #[must_use]
    pub const fn target_workspace(&self) -> Workspace {
        self.owner.workspace()
    }

    /// Export row to focus after an Apply in `applied_in`: only for the
    /// owning workspace, on the same board location, while the row still
    /// exists in Export. Anything else falls back to Export's default focus.
    #[must_use]
    pub fn return_after_apply<'a>(
        &self,
        applied_in: Workspace,
        live_scope: &Scope,
        rows: impl IntoIterator<Item = &'a str>,
    ) -> Option<&str> {
        (applied_in == self.target_workspace()
            && self.scope.same_location(live_scope)
            && rows.into_iter().any(|row| row == self.row_id))
        .then_some(self.row_id.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::SessionEpoch;

    fn scope(instance: Option<&str>) -> Scope {
        Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 1,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: instance.map(str::to_owned),
        }
    }

    fn key(scope: &Scope, matrix_id: &str) -> ScopedTreeContext {
        ScopedTreeContext {
            scope: scope.clone(),
            context: TreeContext::Key {
                matrix_id: matrix_id.into(),
                row: 0,
                column: 1,
            },
        }
    }

    #[test]
    fn handoff_keeps_source_matrix_while_catalog_browsing() {
        let left = scope(Some("left"));
        let first =
            PartsPlacementHandoff::observe(None, &left, Some(&key(&left, "m1")), Some("layout-a"));
        assert_eq!(first.board_id(), "board");
        assert_eq!(first.instance_id(), Some("left"));
        assert_eq!(first.source_matrix_id.as_deref(), Some("m1"));
        assert_eq!(first.layout_target(), Some("layout-a"));
        assert_eq!(first.return_target(), Some(&key(&left, "m1")));

        // Browsing clears the Layout selection and the published target.
        let browsed = PartsPlacementHandoff::observe(Some(&first), &left, None, None);
        assert_eq!(browsed, first);
        // Idempotent on repeated renders.
        assert_eq!(
            PartsPlacementHandoff::observe(Some(&browsed), &left, None, None),
            first
        );
        // A part selection on the same half is not a new source.
        let part = ScopedTreeContext {
            scope: left.clone(),
            context: TreeContext::Board {
                board_id: "board".into(),
            },
        };
        assert_eq!(
            PartsPlacementHandoff::observe(Some(&first), &left, Some(&part), None),
            first
        );
    }

    #[test]
    fn explicit_override_wins_until_a_new_source_matrix() {
        let left = scope(Some("left"));
        let mut handoff =
            PartsPlacementHandoff::observe(None, &left, Some(&key(&left, "m1")), Some("layout-a"));
        handoff.override_destination(None);
        assert_eq!(handoff.layout_target(), None);
        handoff.override_destination(Some("layout-b".into()));
        assert_eq!(handoff.layout_target(), Some("layout-b"));
        let same = PartsPlacementHandoff::observe(
            Some(&handoff),
            &left,
            Some(&key(&left, "m1")),
            Some("layout-a"),
        );
        assert_eq!(same.layout_target(), Some("layout-b"));
        let resourced = PartsPlacementHandoff::observe(
            Some(&handoff),
            &left,
            Some(&key(&left, "m2")),
            Some("layout-c"),
        );
        assert_eq!(resourced.destination_override, None);
        assert_eq!(resourced.layout_target(), Some("layout-c"));
        assert_eq!(resourced.return_target(), Some(&key(&left, "m2")));
    }

    #[test]
    fn another_half_starts_a_fresh_handoff() {
        let left = scope(Some("left"));
        let right = scope(Some("right"));
        let handoff =
            PartsPlacementHandoff::observe(None, &left, Some(&key(&left, "m1")), Some("layout-a"));
        // A stale selection from the other half never sources this one.
        let fresh =
            PartsPlacementHandoff::observe(Some(&handoff), &right, Some(&key(&left, "m1")), None);
        assert_eq!(fresh, PartsPlacementHandoff::for_scope(right));
        // A revisit of the same half (new scope epoch) keeps the handoff.
        let mut revisit = left.clone();
        revisit.scope_epoch = 2;
        let kept = PartsPlacementHandoff::observe(Some(&handoff), &revisit, None, None);
        assert_eq!(kept.source_matrix_id.as_deref(), Some("m1"));
        assert_eq!(kept.scope, revisit);
        assert_eq!(kept.return_target(), Some(&key(&left, "m1")));
    }

    #[test]
    fn export_return_row_resolves_only_for_its_owner_location_and_live_row() {
        let board = scope(None);
        let row = ExportReturnRow {
            scope: board.clone(),
            row_id: "case-stl".into(),
            owner: ExportBlockerOwner::Case,
            blocker_key: "case:frame-outline".into(),
        };
        assert_eq!(row.target_workspace(), Workspace::Case);
        assert_eq!(ExportBlockerOwner::Pcb.workspace(), Workspace::Pcb);
        let rows = ["pcb-gerbers", "case-stl"];
        assert_eq!(
            row.return_after_apply(Workspace::Case, &board, rows),
            Some("case-stl")
        );
        assert_eq!(row.return_after_apply(Workspace::Pcb, &board, rows), None);
        assert_eq!(
            row.return_after_apply(Workspace::Case, &scope(Some("left")), rows),
            None
        );
        assert_eq!(
            row.return_after_apply(Workspace::Case, &board, ["pcb-gerbers"]),
            None
        );
    }
}
