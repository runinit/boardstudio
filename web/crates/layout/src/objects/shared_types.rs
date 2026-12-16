//! Shared selection/tree types and helpers used across `objects` and `workspace`.
use crate::runtime::Runtime;
use boardstudio_application::{Scope, SelectionMode};
use boardstudio_web_layout_core::mirror_links;
use boardstudio_web_ui_shared::dom;
use dioxus::prelude::*;

pub use boardstudio_web_ui_model::tree::{
    ScopedTreeContext, TreeContext, TreeNudgeRequest, component_context_for_finding_part,
    context_for_cell, context_for_part, context_label, matrix_id_for_context, resolve_selection,
};
/// Keep Space activation on controls from starting canvas pan: native control
/// activation must not become the canvas's Space-pan shortcut.
pub use boardstudio_web_ui_shared::keyboard::stop_space_pan;

impl From<TreeSelectRequest> for crate::selection::ContextRequest {
    fn from(request: TreeSelectRequest) -> Self {
        Self {
            scope: request.scope,
            context: request.context,
            mode: request.mode,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreeSelectRequest {
    pub scope: Scope,
    pub context: TreeContext,
    pub mode: SelectionMode,
    pub outline_action: Option<crate::outline_lifecycle::OutlineAction>,
}

pub(super) fn focus_add_object() {
    if let Some(element) = dom::get_element_by_id("m1-add-object-trigger") {
        dom::focus(&element);
    }
}

/// Publish the selected matrix's placement layout after a tree selection the
/// user just made. Guarded like the selection handler (current session scope
/// plus current context) so a stale row never publishes; runs in event
/// callbacks, never during render.
pub fn publish_layout_target(
    runtime: &Runtime,
    layout_target: Option<Signal<Option<String>>>,
    scope: &Scope,
    context: &TreeContext,
) {
    let Some(mut target) = layout_target else {
        return;
    };
    if runtime.scope().as_ref() != Some(scope) {
        return;
    }
    let model = runtime.model();
    if !crate::selection::context_is_current(&model, scope, context) {
        return;
    }
    let next = matrix_id_for_context(context).and_then(|matrix_id| {
        model.accepted.as_ref().and_then(|snapshot| {
            mirror_links::layout_for_matrix(
                &snapshot.document.layouts,
                &model.active_board_id,
                matrix_id,
            )
            .map(|layout| layout.id.clone())
        })
    });
    if *target.peek() != next {
        target.set(next);
    }
}
