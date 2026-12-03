//! Shared view-model types and helpers for the Layout workspace.

use crate::board_inspector;
use crate::inspector::{
    CompanionPlacementAction, CompanionPlacementProjection, ComponentInspectorView,
    LayoutComponentInspectorAction, LayoutComponentInspectorOwner,
};
use crate::objects::{
    self, GestureSnapInputs, LayoutAlignState, LayoutSnapIntent, LayoutTransformActions,
    LayoutWorkspaceState, MatrixInspectorHandle, MatrixPlacementSession, MatrixSetupController,
    MatrixTransformController, MirroredPairCreated, MirroredPairSession, ScopedTreeContext,
    TreeContext, TreeSelectRequest,
};
use crate::outline::{OutlineInspectorData, OutlineUiState};
use crate::part_placement::PartPlacementSession;
use crate::presentation::{anchor_badge, part_rail};
use crate::workspace::canvas::SpacingGhost;
use crate::workspace::canvas_adapter::AnchorRef;
use crate::workspace::input::LayoutInput;
use crate::workspace::selection_handlers::LayoutDeleteState;
use boardstudio_model::model::{Matrix, MatrixScene};
use boardstudio_web_ui_model::handoffs::LayoutPlacementBridge;
use dioxus::prelude::*;
use std::rc::Rc;

pub(crate) struct CanvasSelectionState {
    pub selected_tree_context: Option<ScopedTreeContext>,
    pub canvas_anchor_badge: Option<anchor_badge::AnchorBadge>,
    pub spacing_ghost_prop: Option<SpacingGhost>,
    pub layout_transform_target: Option<(Rc<Matrix>, Rc<MatrixScene>, TreeContext)>,
    pub part_rail_selection: Option<(String, part_rail::PartRailFacts)>,
    pub part_rail_snap: Option<GestureSnapInputs>,
}

#[derive(Clone)]
pub struct LayoutRuntimeBundle {
    pub input: LayoutInput,
    pub layout_state: LayoutWorkspaceState,
    pub tree_cell_anchor: AnchorRef,
    pub matrix_inspector: MatrixInspectorHandle,
    pub matrix_transform_inspector: MatrixTransformController,
    pub matrix_setup: MatrixSetupController,
    pub matrix_placement: MatrixPlacementSession,
    pub mirrored_pair: MirroredPairSession,
    pub pair_created_selection: Signal<Option<MirroredPairCreated>>,
    pub part_placement: PartPlacementSession,
    pub outline_ui: OutlineUiState,
    pub outline_inspector: Option<OutlineInspectorData>,
    pub layout_target: Signal<Option<String>>,
    pub placement_bridge: LayoutPlacementBridge,
    pub matrix_count: usize,
}

// Manual `PartialEq` because `LayoutPlacementBridge` (owned by `ui-model`)
// does not implement it; every bridge field is a `Signal`/`EventHandler`
// handle with identity equality, so field-by-field comparison is exact.
impl PartialEq for LayoutRuntimeBundle {
    fn eq(&self, other: &Self) -> bool {
        self.input == other.input
            && self.layout_state == other.layout_state
            && Rc::ptr_eq(&self.tree_cell_anchor, &other.tree_cell_anchor)
            && self.matrix_inspector == other.matrix_inspector
            && self.matrix_transform_inspector == other.matrix_transform_inspector
            && self.matrix_setup == other.matrix_setup
            && self.matrix_placement == other.matrix_placement
            && self.mirrored_pair == other.mirrored_pair
            && self.pair_created_selection == other.pair_created_selection
            && self.part_placement == other.part_placement
            && self.outline_ui == other.outline_ui
            && self.outline_inspector == other.outline_inspector
            && self.layout_target == other.layout_target
            && self.placement_bridge.busy == other.placement_bridge.busy
            && self.placement_bridge.error == other.placement_bridge.error
            && self.placement_bridge.controller_placement_enabled
                == other.placement_bridge.controller_placement_enabled
            && self.placement_bridge.controller_back == other.placement_bridge.controller_back
            && self.placement_bridge.layout_target == other.placement_bridge.layout_target
            && self.placement_bridge.on_place_component == other.placement_bridge.on_place_component
            && self.placement_bridge.on_place_controller
                == other.placement_bridge.on_place_controller
            && self.placement_bridge.on_choose_controller
                == other.placement_bridge.on_choose_controller
            && self.placement_bridge.on_place_assembly == other.placement_bridge.on_place_assembly
            && self.placement_bridge.on_board_placed == other.placement_bridge.on_board_placed
            && self.matrix_count == other.matrix_count
    }
}

impl LayoutRuntimeBundle {
    pub fn placement_error(&self) -> Option<String> {
        self.matrix_placement
            .error
            .clone()
            .or_else(|| self.part_placement.error.clone())
    }
}

pub struct LayoutView {
    pub board_inspector: board_inspector::BoardInspectorState,
    pub key_size: objects::KeySizeState,
    pub layout_align: LayoutAlignState,
    pub selection: CanvasSelectionState,
    pub component_inspector: Option<ComponentInspectorView>,
    pub companion_placement: Option<CompanionPlacementProjection>,
    pub board_inspector_projection: Option<board_inspector::BoardInspectorProjection>,
    pub show_position_inspector: bool,
    pub canvas_aria_label: &'static str,
    pub transform: LayoutTransformActions,
    pub delete: LayoutDeleteState,
    pub on_view_mode: EventHandler<bool>,
    pub on_selection_kind: EventHandler<objects::LayoutSelectionKind>,
    pub on_snap_intent: EventHandler<LayoutSnapIntent>,
    pub on_open_inspector: EventHandler<()>,
    pub on_component_inspector_action: EventHandler<LayoutComponentInspectorAction>,
    pub on_companion_placement_action: EventHandler<CompanionPlacementAction>,
}

#[component]
fn ActiveRelationEscape(escape: EventHandler<()>) -> Element {
    let mut input = use_context::<LayoutInput>();
    let latest = use_hook(|| Rc::new(std::cell::Cell::new(escape)));
    latest.set(escape);
    input.relation_escape.set(Some(escape));
    use_drop(move || {
        if *input.relation_escape.peek() == Some(latest.get()) {
            input.relation_escape.set(None);
        }
    });
    rsx! {}
}

#[component]
pub fn MatrixRelationshipEscape(
    target: Option<TreeSelectRequest>,
    component_owner: Option<LayoutComponentInspectorOwner>,
    on_escape: EventHandler<TreeSelectRequest>,
) -> Element {
    let request = target
        .as_ref()
        .filter(|target| {
            component_owner
                .as_ref()
                .is_some_and(|owner| matrix_relationship_escape_target_is_current(target, owner))
        })
        .map(|target| TreeSelectRequest {
            scope: target.scope.clone(),
            context: TreeContext::Board {
                board_id: target.scope.board_id.clone(),
            },
            mode: target.mode,
            outline_action: None,
        });
    let escape_request = request.clone();
    let escape = use_callback(move |()| {
        if let Some(request) = escape_request.clone() {
            on_escape.call(request);
        }
    });
    rsx! {
        if request.is_some() {
            ActiveRelationEscape { escape }
        }
    }
}

pub fn matrix_relationship_escape_target_is_current(
    target: &TreeSelectRequest,
    component_owner: &LayoutComponentInspectorOwner,
) -> bool {
    target.scope == component_owner.scope
        && matches!(
            &target.context,
            TreeContext::Component {
                part_id: Some(part_id),
                ..
            } if part_id == &component_owner.part_id
        )
}
