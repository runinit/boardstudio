use crate::Workspace;
use crate::runtime::Runtime;
pub use crate::scope_transition::ScopeTransition;
use crate::tree::{self as objects, ScopedTreeContext, TreeContext};
use boardstudio_application::{AcceptedSnapshot, Scope, SelectionMode};
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub type Cleanup = Rc<dyn Fn()>;

#[derive(Clone)]
pub struct SelectionAdapter {
    pub selected_context: Signal<Option<ScopedTreeContext>>,
    pub anchor_scope: Signal<Option<Scope>>,
    pub cleanup: Rc<RefCell<Option<(u64, Cleanup)>>>,
    pub next_cleanup_id: Rc<Cell<u64>>,
    scope_transition: CopyValue<Option<ScopeTransition>>,
}

impl SelectionAdapter {
    pub fn new(
        selected_context: Signal<Option<ScopedTreeContext>>,
        anchor_scope: Signal<Option<Scope>>,
    ) -> Self {
        Self {
            selected_context,
            anchor_scope,
            cleanup: Rc::new(RefCell::new(None)),
            next_cleanup_id: Rc::new(Cell::new(1)),
            scope_transition: CopyValue::new(None),
        }
    }

    pub fn scope_transition(&self) -> Option<ScopeTransition> {
        self.scope_transition
            .try_read()
            .ok()
            .and_then(|transition| transition.clone())
    }

    pub fn record_scope_transition(&self, transition: ScopeTransition) {
        let mut slot = self.scope_transition;
        if let Ok(mut guard) = slot.try_write() {
            *guard = Some(transition);
        }
    }
}

pub struct ReentrancyReset(Rc<Cell<bool>>);

impl ReentrancyReset {
    pub fn enter(flag: Rc<Cell<bool>>) -> Option<Self> {
        if flag.replace(true) {
            None
        } else {
            Some(Self(flag))
        }
    }
}

impl Drop for ReentrancyReset {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

pub fn live_board_ids(model: &boardstudio_application::ReadModel) -> Vec<String> {
    let Some(snapshot) = model.accepted.as_ref() else {
        return Vec::new();
    };
    let document = boardstudio_application::resolved_document(&snapshot.document);
    let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == model.active_board_id)
    else {
        return Vec::new();
    };
    let live: std::collections::HashSet<_> =
        document.parts.iter().map(|part| part.id.as_str()).collect();
    board
        .part_ids
        .iter()
        .filter(|id| live.contains(id.as_str()))
        .cloned()
        .collect()
}

pub use crate::tree::selection_context_is_current as context_is_current;
pub fn eligible_live_ids(model: &boardstudio_application::ReadModel) -> Vec<String> {
    objects::eligible_live_ids(model)
}
pub use objects::resolve_selection as resolve_context;

/// Narrow resolved ids to the model's eligible live ids.
fn narrow_to_eligible(eligible: &[String], ids: Vec<String>) -> Vec<String> {
    ids.into_iter().filter(|id| eligible.contains(id)).collect()
}

/// After a submit, the first selected id owns the range anchor when the scope
/// still matches and that id is itself eligible.
fn anchor_to_first_selection(
    runtime: &Rc<Runtime>,
    adapter: &SelectionAdapter,
    scope: &Scope,
    ids: &[String],
) {
    if ids.is_empty() || runtime.scope().as_ref() != Some(scope) {
        return;
    }
    let current = runtime.model();
    let anchor = current.selection_anchor_id.as_ref();
    if anchor == ids.first()
        && anchor.is_some_and(|anchor| eligible_live_ids(&current).iter().any(|id| id == anchor))
    {
        let mut anchor_scope = adapter.anchor_scope;
        anchor_scope.set(Some(scope.clone()));
    }
}

/// A tree-context selection: the part of a tree select request that selection reads.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextRequest {
    pub scope: Scope,
    pub context: TreeContext,
    pub mode: SelectionMode,
}

pub fn submit_context(runtime: &Rc<Runtime>, adapter: &SelectionAdapter, request: ContextRequest) {
    if runtime.scope().as_ref() != Some(&request.scope) {
        return;
    }
    let model = runtime.model();
    if !context_is_current(&model, &request.scope, &request.context) {
        return;
    }
    let Some(ids) = objects::resolve_selection(&model, &request.context) else {
        return;
    };
    let matrix_id = match &request.context {
        TreeContext::Matrix { matrix_id }
        | TreeContext::Row { matrix_id, .. }
        | TreeContext::Column { matrix_id, .. }
        | TreeContext::Key { matrix_id, .. } => Some(matrix_id.clone()),
        _ => None,
    };
    if let Some(matrix_id) = matrix_id {
        let target_part_id = match &request.context {
            TreeContext::Key { row, column, .. } => {
                Some(format!("matrix/{matrix_id}/r{row}c{column}"))
            }
            _ => model.selection_anchor_id.clone().filter(|anchor| {
                matches!(
                    objects::context_for_part(&model, anchor),
                    Some(TreeContext::Key { matrix_id: anchor_matrix, .. }) if anchor_matrix == matrix_id
                )
            }),
        };
        if let Some(target_part_id) = target_part_id
            && let Some(hit_context) = objects::context_for_part(&model, &target_part_id)
            && submit_matrix_cell_selection(
                runtime,
                adapter,
                &request.scope,
                MatrixCellSelection {
                    matrix_id,
                    target_part_id,
                    hit_context: &hit_context,
                    context: request.context.clone(),
                    mode: request.mode,
                },
            )
            .is_some()
        {
            return;
        }
    }
    let ids = narrow_to_eligible(&eligible_live_ids(&model), ids);
    let mut selected_context = adapter.selected_context;
    selected_context.set(Some(ScopedTreeContext {
        scope: request.scope.clone(),
        context: request.context,
    }));
    let mut anchor_scope = adapter.anchor_scope;
    anchor_scope.set(None);
    let _ = runtime.select_parts(
        ids.clone(),
        Vec::new(),
        if ids.is_empty() {
            SelectionMode::Replace
        } else {
            request.mode
        },
    );
    anchor_to_first_selection(runtime, adapter, &request.scope, &ids);
}

pub fn submit_canvas_selection(
    runtime: &Rc<Runtime>,
    adapter: &SelectionAdapter,
    scope: &Scope,
    context: TreeContext,
    mode: SelectionMode,
    range_ids: Vec<String>,
) -> Option<Vec<String>> {
    if runtime.scope().as_ref() != Some(scope) {
        return None;
    }
    let model = runtime.model();
    if !context_is_current(&model, scope, &context) {
        return None;
    }
    let eligible = eligible_live_ids(&model);
    let ids = narrow_to_eligible(&eligible, objects::resolve_selection(&model, &context)?);
    let range_ids = narrow_to_eligible(&eligible, range_ids);
    let invalid_range_anchor = mode == SelectionMode::Range
        && ((adapter.anchor_scope)().as_ref() != Some(scope)
            || model
                .selection_anchor_id
                .as_ref()
                .is_none_or(|anchor| !eligible_live_ids(&model).iter().any(|id| id == anchor)));
    let effective_mode = if ids.is_empty() || invalid_range_anchor {
        SelectionMode::Replace
    } else {
        mode
    };
    let context = additive_inspector_context(&model, &context, &ids, mode, None);
    let mut selected_context = adapter.selected_context;
    selected_context.set(Some(ScopedTreeContext {
        scope: scope.clone(),
        context,
    }));
    let mut anchor_scope = adapter.anchor_scope;
    if effective_mode != SelectionMode::Range {
        anchor_scope.set(None);
    }
    let _ = runtime.select_parts(
        ids.clone(),
        if effective_mode == SelectionMode::Range {
            range_ids
        } else {
            Vec::new()
        },
        effective_mode,
    );
    anchor_to_first_selection(runtime, adapter, scope, &ids);
    Some(ids)
}

pub struct MatrixCellSelection<'a> {
    pub matrix_id: String,
    pub target_part_id: String,
    pub hit_context: &'a TreeContext,
    pub context: TreeContext,
    pub mode: SelectionMode,
}

pub fn submit_matrix_cell_selection(
    runtime: &Rc<Runtime>,
    adapter: &SelectionAdapter,
    scope: &Scope,
    request: MatrixCellSelection<'_>,
) -> Option<Vec<String>> {
    let MatrixCellSelection {
        matrix_id,
        target_part_id,
        hit_context,
        context,
        mode,
    } = request;
    if runtime.scope().as_ref() != Some(scope) {
        return None;
    }
    let TreeContext::Key {
        matrix_id: hit_matrix_id,
        row,
        column,
    } = hit_context
    else {
        return None;
    };
    if hit_matrix_id != &matrix_id
        || target_part_id != format!("matrix/{matrix_id}/r{row}c{column}")
    {
        return None;
    }
    let model = runtime.model();
    if !context_is_current(&model, scope, &context) {
        return None;
    }
    let eligible = |id: &str| objects::context_for_part(&model, id).is_some();
    if !eligible(&target_part_id) {
        return None;
    }
    let range_anchor_is_current = mode != SelectionMode::Range
        || ((adapter.anchor_scope)().as_ref() == Some(scope)
            && model.selection_anchor_id.as_ref().is_some_and(|anchor| {
                eligible(anchor)
                    && matches!(
                        objects::context_for_part(&model, anchor),
                        Some(TreeContext::Key { matrix_id: anchor_matrix, .. })
                            if anchor_matrix == matrix_id
                    )
            }));
    let (context, mode) = if mode == SelectionMode::Range && range_anchor_is_current {
        (hit_context.clone(), SelectionMode::Range)
    } else if mode == SelectionMode::Range {
        (context, SelectionMode::Replace)
    } else {
        (context, mode)
    };
    let ids = objects::resolve_selection(&model, &context)?
        .into_iter()
        .filter(|id| eligible(id))
        .collect::<Vec<_>>();
    let context = additive_inspector_context(&model, &context, &ids, mode, Some(hit_context));
    let mut selected_context = adapter.selected_context;
    selected_context.set(Some(ScopedTreeContext {
        scope: scope.clone(),
        context,
    }));
    let _ = runtime.select_matrix_cell(boardstudio_application::MatrixCellSelection {
        scope: scope.clone(),
        matrix_id,
        target_part_id,
        part_ids: ids.clone(),
        mode,
    });
    let mut anchor_scope = adapter.anchor_scope;
    anchor_scope.set(Some(scope.clone()));
    Some(ids)
}

/// An additive canvas selection is shown through the context for the resulting
/// selection. Canvas key hits use `Key` contexts in Key mode and singleton
/// `Component` contexts in Part mode, so both routes must derive Inspector
/// ownership from the resulting selection after additive changes.
fn additive_inspector_context(
    model: &boardstudio_application::ReadModel,
    requested: &TreeContext,
    incoming_ids: &[String],
    mode: SelectionMode,
    hit_context: Option<&TreeContext>,
) -> TreeContext {
    if !matches!(mode, SelectionMode::Add | SelectionMode::Toggle)
        || !matches!(
            requested,
            TreeContext::Key { .. }
                | TreeContext::Component {
                    part_id: Some(_),
                    matrix_id: None,
                    ..
                }
        )
    {
        return requested.clone();
    }
    let mut resulting_ids = model.selected_part_ids.clone();
    match mode {
        SelectionMode::Add => {
            for id in incoming_ids {
                if !resulting_ids.contains(id) {
                    resulting_ids.push(id.clone());
                }
            }
        }
        SelectionMode::Toggle => {
            for id in incoming_ids {
                if let Some(index) = resulting_ids.iter().position(|selected| selected == id) {
                    resulting_ids.remove(index);
                } else {
                    resulting_ids.push(id.clone());
                }
            }
        }
        SelectionMode::Replace | SelectionMode::Range => unreachable!(),
    }
    if resulting_ids.is_empty() {
        return requested.clone();
    }

    let contexts = resulting_ids
        .iter()
        .map(|id| objects::context_for_part(model, id))
        .collect::<Vec<_>>();
    // A key selection keeps a cell context across matrices as well as within one
    // matrix. Generated primary part IDs disappear when disabled; the cell's
    // context still resolves and can own re-enabling the selected group.
    let all_primary_keys = contexts
        .iter()
        .all(|context| matches!(context, Some(TreeContext::Key { .. })));
    if all_primary_keys {
        if let Some(hit) = hit_context
            && contexts.iter().any(|context| context.as_ref() == Some(hit))
        {
            return hit.clone();
        }
        if let Some(Some(context)) = contexts.first() {
            return context.clone();
        }
    }

    objects::component_context_for_finding_part(model, &resulting_ids[0])
        .unwrap_or_else(|| requested.clone())
}

/// Active pan or part-drag metadata needed to verify scope/generation ownership on cancel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopedDrag {
    pub pointer_id: i32,
    pub scope: Scope,
    pub gesture_generation: Option<u64>,
    pub active: bool,
    pub pan: bool,
}

/// Releases pointer capture and cancels the session gesture when the render
/// that owns `drag` is torn down or superseded.
pub fn cancel_scoped_drag(
    runtime: &Rc<Runtime>,
    svg: &Rc<RefCell<Option<boardstudio_web_host::dom::SvgElement>>>,
    expected_scope: Option<&Scope>,
    drag: &ScopedDrag,
) {
    if expected_scope.is_some_and(|scope| scope != &drag.scope) {
        return;
    }
    if let Some(element) = svg.borrow().as_ref() {
        boardstudio_web_host::dom::release_pointer(
            &boardstudio_web_host::dom::Element::from(element.clone()),
            drag.pointer_id,
        );
    }
    // Pan gestures never open a session gesture; part drags cancel only when
    // active and owned by this drag's scope and generation.
    if !drag.pan && drag.active {
        cancel_drag_if_owned(
            runtime,
            i64::from(drag.pointer_id),
            &drag.scope,
            drag.gesture_generation,
        );
    }
}

pub fn cancel_drag_if_owned(
    runtime: &Rc<Runtime>,
    pointer: i64,
    scope: &Scope,
    gesture_generation: Option<u64>,
) {
    if !owns_session_gesture(runtime, pointer, scope, gesture_generation) {
        return;
    }
    runtime.gesture_cancel(pointer);
}

pub fn owns_session_gesture(
    runtime: &Rc<Runtime>,
    pointer: i64,
    scope: &Scope,
    gesture_generation: Option<u64>,
) -> bool {
    runtime.scope().as_ref() == Some(scope)
        && runtime.model().gesture.is_some_and(|gesture| {
            gesture.pointer_id == pointer && Some(gesture.generation) == gesture_generation
        })
}

/// The accepted project, board and instance are still the ones `scope` names.
pub use crate::tree::active_board_scope_matches;

pub fn layout_owner_for_workspace(
    runtime: &Runtime,
    workspace: Workspace,
) -> crate::state::LayoutOwnerIdentity {
    runtime.with_model(|model| workspace_owner(runtime.scope(), model.accepted.as_ref(), workspace))
}

pub fn workspace_owner(
    scope: Option<Scope>,
    snapshot: Option<&AcceptedSnapshot>,
    workspace: Workspace,
) -> crate::state::LayoutOwnerIdentity {
    crate::state::LayoutOwnerIdentity {
        scope,
        token: snapshot.map(|s| s.token),
        revision: snapshot.map(|s| s.document.revision),
        workspace,
    }
}

pub fn current_layout_owner(
    runtime: &Runtime,
    workspace: Signal<Workspace>,
) -> crate::state::LayoutOwnerIdentity {
    layout_owner_for_workspace(runtime, workspace())
}

pub fn layout_owner_is_current(
    runtime: &Runtime,
    workspace: Signal<Workspace>,
    owner: &crate::state::LayoutOwnerIdentity,
) -> bool {
    workspace_owner_is_current(runtime, workspace, owner, Workspace::Layout)
}

impl From<crate::tree::TreeSelectRequest> for ContextRequest {
    fn from(request: crate::tree::TreeSelectRequest) -> Self {
        Self {
            scope: request.scope,
            context: request.context,
            mode: request.mode,
        }
    }
}

/// Clear the tree selection and submit the empty part selection. Shared by the
/// workspace surfaces that reset selection without choosing a new target.
pub fn clear_selection(runtime: &Rc<Runtime>, adapter: &SelectionAdapter) {
    let mut selected_context = adapter.selected_context;
    selected_context.set(None);
    let mut anchor_scope = adapter.anchor_scope;
    anchor_scope.set(None);
    let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
}

/// The live tree selection for a workspace scope, dropping contexts the
/// accepted revision no longer resolves.
pub fn current_tree_context(
    adapter: &SelectionAdapter,
    model: &boardstudio_application::ReadModel,
    scope: &Scope,
) -> Option<ScopedTreeContext> {
    adapter.selected_context.read().clone().filter(|selected| {
        selected.scope == *scope && context_is_current(model, &selected.scope, &selected.context)
    })
}

pub fn workspace_owner_is_current(
    runtime: &Runtime,
    workspace: Signal<Workspace>,
    owner: &crate::state::LayoutOwnerIdentity,
    expected_workspace: Workspace,
) -> bool {
    current_layout_owner(runtime, workspace) == *owner
        && owner.workspace == expected_workspace
        && owner
            .scope
            .as_ref()
            .is_some_and(|scope| active_board_scope_matches(&runtime.model(), scope))
}
