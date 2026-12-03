//! Layout selection, command and view state shared by the workspace's surfaces.
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_model::model::MatrixSplayAffect;
use boardstudio_web_layout_core::{
    layout_rail_tool::LayoutTransformTool, layout_selection_kind::LayoutSelectionKind,
};
use boardstudio_web_ui_model::{
    Workspace,
    split_focus::SplitHalf,
    state::{ActiveSelectionKind, Assembly3dMode, LayoutSnapSettings},
    tree::{ScopedTreeContext, TreeContext},
};
use dioxus::prelude::*;
#[cfg(test)]
use std::rc::Rc;

pub type TransformToolOwner = (Option<Scope>, u64, Option<String>, Workspace, bool);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutCommandMenu {
    Add,
    Select,
    Align,
    Transform,
    Snap,
    View,
}

impl LayoutCommandMenu {
    pub fn toggle(current: Option<Self>, clicked: Self) -> Option<Self> {
        (current != Some(clicked)).then_some(clicked)
    }

    pub const fn shelf_open(current: Option<Self>) -> bool {
        current.is_some()
    }
}

#[cfg(test)]
mod command_menu_tests {
    use super::LayoutCommandMenu::{self, *};

    #[test]
    fn clicking_a_group_replaces_the_previous_group_or_closes_it() {
        let mut open = None;
        for group in [Add, Select, Align, Transform, Snap, View] {
            open = LayoutCommandMenu::toggle(open, group);
            assert_eq!(open, Some(group));
            assert_eq!(LayoutCommandMenu::toggle(open, group), None);
        }
    }

    #[test]
    fn shelf_follows_the_open_group() {
        let mut open = None;
        assert!(!LayoutCommandMenu::shelf_open(open));
        open = LayoutCommandMenu::toggle(open, Snap);
        assert!(LayoutCommandMenu::shelf_open(open));
        open = LayoutCommandMenu::toggle(open, View);
        assert!(LayoutCommandMenu::shelf_open(open));
        open = LayoutCommandMenu::toggle(open, View);
        assert!(!LayoutCommandMenu::shelf_open(open));
    }
}

impl LayoutCommandMenu {
    pub(crate) const fn trigger_meta(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Add => ("add", "Add", "m1-layout-add-trigger"),
            Self::Select => ("select", "Select", "m1-layout-select-trigger"),
            Self::Align => ("align", "Align", "m1-layout-align-trigger"),
            Self::Transform => ("transform", "Transform", "m1-layout-transform-trigger"),
            Self::Snap => ("snap", "Snap", "m1-layout-snap-trigger"),
            Self::View => ("view", "View", "m1-layout-view-trigger"),
        }
    }

    pub(crate) fn from_group_id(id: &str) -> Option<Self> {
        match id {
            "add" => Some(Self::Add),
            "select" => Some(Self::Select),
            "align" => Some(Self::Align),
            "transform" => Some(Self::Transform),
            "snap" => Some(Self::Snap),
            "view" => Some(Self::View),
            _ => None,
        }
    }
}

pub(crate) fn close_layout_command_menu(mut open_menu: Signal<Option<LayoutCommandMenu>>) {
    if let Some(menu) = *open_menu.peek()
        && let Some(trigger) =
            boardstudio_web_ui_shared::dom::get_element_by_id(menu.trigger_meta().2)
    {
        boardstudio_web_ui_shared::dom::focus(&trigger);
    }
    open_menu.set(None);
}

/// The selection a transform edit or armed canvas pick belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixTransformInspectorOwner {
    pub scope: Scope,
    pub matrix_id: String,
    pub context: TreeContext,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirroredPairOwner {
    pub scope: Scope,
    pub board_id: String,
    pub snapshot_token: SnapshotToken,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirroredPairCreated {
    pub owner: MirroredPairOwner,
    pub result_token: SnapshotToken,
    pub result_revision: u64,
    pub scope: Scope,
    pub left_layout_id: String,
    pub right_layout_id: String,
    pub left_matrix_id: String,
    pub right_matrix_id: String,
}

/// Stable identity of one Component Inspector editing session: the scope, the
/// selection-lifetime generation, the edited part, and the full selection.
pub type ComponentInspectorDraftOwner = (Scope, u64, String, Vec<String>);

/// Owner-tagged draft text for one Component Inspector field. The inspector
/// derives the displayed string purely during render
/// (`DraftField::display_value`): entries tagged with a stale owner fall back
/// to the accepted value without any render-time signal write.
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentInspectorDraftEntry {
    pub owner: ComponentInspectorDraftOwner,
    pub baseline: String,
    pub text: String,
}

/// Draft text and field-level validation failures for the Component Inspector.
#[derive(Clone, Copy, PartialEq)]
pub struct ComponentInspectorDrafts {
    pub x: Signal<Option<ComponentInspectorDraftEntry>>,
    pub y: Signal<Option<ComponentInspectorDraftEntry>>,
    pub margin: Signal<Option<ComponentInspectorDraftEntry>>,
    pub error: Signal<Option<String>>,
    pub x_failure: Signal<Option<String>>,
    pub y_failure: Signal<Option<String>>,
    pub margin_failure: Signal<Option<String>>,
}

/// Active canvas transform tool, its owning context, handle visibility, and splay affect.
#[derive(Clone, Copy, PartialEq)]
struct TransformToolState {
    tool: Signal<Option<LayoutTransformTool>>,
    owner: CopyValue<Option<TransformToolOwner>>,
    handles: Signal<bool>,
    splay_affect: Signal<MatrixSplayAffect>,
}

/// Armed canvas pick requests for splay origin and anchor selection.
#[derive(Clone, Copy, PartialEq)]
struct AnchorPickState {
    splay_origin: Signal<Option<MatrixTransformInspectorOwner>>,
    anchor: Signal<Option<MatrixTransformInspectorOwner>>,
}

/// Layout's selection, command, transform, and view state. Editor retains the
/// cross-workspace owner and supplies the current selected tree context.
#[derive(Clone, Copy, PartialEq)]
pub struct LayoutWorkspaceState {
    selection_kind: Signal<LayoutSelectionKind>,
    snap_settings: Signal<LayoutSnapSettings>,
    command_menu: Signal<Option<LayoutCommandMenu>>,
    transform_state: TransformToolState,
    /// Split editing focus starts on the source half and survives workspace
    /// switches and spacing changes without editing the document.
    split_focus: Signal<SplitHalf>,
    assembly_3d: Signal<bool>,
    anchor_picks: AnchorPickState,
    pair_created_selection: Signal<Option<MirroredPairCreated>>,
    component_inspector: ComponentInspectorDrafts,
    companion_placement_error: Signal<Option<String>>,
    /// The Align toolbar's reference part. Owned here at session lifetime so
    /// `use_canvas_align` can run inside `LayoutWorkspace` (which unmounts on
    /// workspace switches) without losing the choice.
    selected_reference: Signal<Option<String>>,
}

pub fn use_layout_workspace_state(
    _selected_context: Signal<Option<ScopedTreeContext>>,
    _workspace: Signal<Workspace>,
    command_menu: Signal<Option<LayoutCommandMenu>>,
) -> LayoutWorkspaceState {
    let fallback_selection_kind = use_signal(LayoutSelectionKind::default);
    let fallback_assembly_3d = use_signal(|| false);
    let selection_kind =
        try_use_context::<ActiveSelectionKind>().map_or(fallback_selection_kind, |shared| shared.0);
    let assembly_3d =
        try_use_context::<Assembly3dMode>().map_or(fallback_assembly_3d, |shared| shared.0);
    LayoutWorkspaceState {
        selection_kind,
        snap_settings: use_signal(LayoutSnapSettings::default),
        command_menu,
        transform_state: TransformToolState {
            tool: use_signal(|| None),
            owner: use_hook(|| CopyValue::new(None)),
            handles: use_signal(|| true),
            splay_affect: use_signal(|| MatrixSplayAffect::Following),
        },
        split_focus: use_signal(SplitHalf::default),
        assembly_3d,
        anchor_picks: AnchorPickState {
            splay_origin: use_signal(|| None),
            anchor: use_signal(|| None),
        },
        pair_created_selection: use_signal(|| None),
        component_inspector: ComponentInspectorDrafts {
            x: use_signal(|| None),
            y: use_signal(|| None),
            margin: use_signal(|| None),
            error: use_signal(|| None),
            x_failure: use_signal(|| None),
            y_failure: use_signal(|| None),
            margin_failure: use_signal(|| None),
        },
        companion_placement_error: use_signal(|| None),
        selected_reference: use_signal(|| None),
    }
}

impl LayoutWorkspaceState {
    pub fn component_inspector(self) -> ComponentInspectorDrafts {
        self.component_inspector
    }
    pub fn selected_reference(self) -> Signal<Option<String>> {
        self.selected_reference
    }
    pub fn selection_kind(self) -> Signal<LayoutSelectionKind> {
        self.selection_kind
    }
    pub fn snap_settings(self) -> Signal<LayoutSnapSettings> {
        self.snap_settings
    }
    pub fn command_menu(self) -> Signal<Option<LayoutCommandMenu>> {
        self.command_menu
    }
    pub fn transform_tool(self) -> Signal<Option<LayoutTransformTool>> {
        self.transform_state.tool
    }
    pub fn transform_handles(self) -> Signal<bool> {
        self.transform_state.handles
    }
    pub fn split_focus(self) -> Signal<SplitHalf> {
        self.split_focus
    }
    pub fn assembly_3d(self) -> Signal<bool> {
        self.assembly_3d
    }
    pub fn splay_affect(self) -> Signal<MatrixSplayAffect> {
        self.transform_state.splay_affect
    }
    pub fn pending_splay_origin_pick(self) -> Signal<Option<MatrixTransformInspectorOwner>> {
        self.anchor_picks.splay_origin
    }
    pub fn pending_anchor_pick(self) -> Signal<Option<MatrixTransformInspectorOwner>> {
        self.anchor_picks.anchor
    }
    pub fn pair_created_selection(self) -> Signal<Option<MirroredPairCreated>> {
        self.pair_created_selection
    }
    pub fn companion_placement_error(self) -> Signal<Option<String>> {
        self.companion_placement_error
    }

    /// Runs in the tree-select event handler to keep the selection kind in sync.
    pub fn set_selection_kind_from_context(mut self, context: &TreeContext) {
        if let Some(kind) = selection_kind_for_tree_context(context) {
            self.selection_kind.set(kind);
        }
    }

    /// Abandon Layout-canvas interactions when leaving the Layout workspace:
    /// armed canvas picks and the active transform tool belong to the Layout
    /// canvas. Call from the workspace-switch handler (event context), never
    /// during render.
    pub fn on_leave_layout(mut self) {
        self.clear_assembly_picks();
        if self.transform_state.tool.peek().is_some() {
            self.transform_state.tool.set(None);
        }
    }

    pub fn set_assembly_3d(mut self, assembly_3d: bool) {
        self.assembly_3d.set(assembly_3d);
        if assembly_3d {
            self.clear_assembly_picks();
        }
    }

    pub(crate) fn clear_assembly_picks(self) {
        for mut pick in [self.anchor_picks.splay_origin, self.anchor_picks.anchor] {
            if pick.peek().is_some() {
                pick.set(None);
            }
        }
    }

    pub fn observe_transform_tool_owner(mut self, owner: TransformToolOwner) {
        let mut previous = self.transform_state.owner.write();
        if previous.as_ref() == Some(&owner) {
            return;
        }
        if previous.replace(owner).is_some() && self.transform_state.tool.peek().is_some() {
            self.transform_state.tool.set(None);
        }
    }
}

fn selection_kind_for_tree_context(context: &TreeContext) -> Option<LayoutSelectionKind> {
    match context {
        TreeContext::Matrix { .. } => Some(LayoutSelectionKind::Matrix),
        TreeContext::Row { .. } => Some(LayoutSelectionKind::Row),
        TreeContext::Column { .. } => Some(LayoutSelectionKind::Column),
        TreeContext::Key { .. } => Some(LayoutSelectionKind::Key),
        TreeContext::Component { .. } => Some(LayoutSelectionKind::Part),
        TreeContext::Outline { .. }
        | TreeContext::OutlineVersion { .. }
        | TreeContext::Bridge { .. }
        | TreeContext::MountedModule { .. }
        | TreeContext::Board { .. }
        | TreeContext::LayoutGroup { .. } => None,
    }
}

#[cfg(test)]
mod tests;
