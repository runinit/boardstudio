//! Shared view-model types and helpers for the Layout workspace.

use crate::board_inspector;
use crate::inspector::{
    CompanionPlacementAction, CompanionPlacementProjection, ComponentInspectorView,
    LayoutComponentInspectorAction, LayoutComponentInspectorOwner,
};
use crate::objects::{
    self, LayoutAlignState, LayoutSnapIntent, LayoutTransformActions, TreeContext,
    TreeSelectRequest,
};
use crate::workspace::input::LayoutInput;
use crate::workspace::scene::CanvasSelectionState;
use dioxus::prelude::*;
use std::rc::Rc;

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
