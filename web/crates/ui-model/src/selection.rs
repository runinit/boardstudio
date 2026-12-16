use crate::Workspace;
use crate::runtime::Runtime;
pub use crate::scope_transition::ScopeTransition;
use crate::tree::{self as objects, ScopedTreeContext, SelectionSource, TreeContext};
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

#[derive(Default)]
pub struct SelectionMembership {
    pub eligible: Vec<String>,
    pub live: Vec<String>,
}

impl SelectionMembership {
    pub fn project(model: &boardstudio_application::ReadModel) -> Self {
        let mut live = Vec::new();
        let eligible = SelectionSource::new(model)
            .map(|source| source.eligible_with_live(|id| live.push(id.to_owned())))
            .unwrap_or_default();
        Self { eligible, live }
    }
}

pub use crate::tree::selection_context_is_current as context_is_current;
pub fn eligible_live_ids(model: &boardstudio_application::ReadModel) -> Vec<String> {
    SelectionSource::new(model)
        .map(|source| source.eligible_with_live(|_| {}))
        .unwrap_or_default()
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
    if !objects::active_board_scope_matches(&model, &request.scope) {
        return;
    }
    let Some(source) = SelectionSource::new(&model) else {
        return;
    };
    let Some(ids) = source.resolve(&request.context) else {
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
            _ => model.selection_anchor_id.clone(),
        };
        if let Some(target_part_id) = target_part_id
            && let Some(hit_context) = source.part(&target_part_id)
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
    let ids = narrow_to_eligible(&source.eligible_with_live(|_| {}), ids);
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
    if !objects::active_board_scope_matches(&model, scope) {
        return None;
    }
    let source = SelectionSource::new(&model)?;
    let ids = source.resolve(&context)?;
    let eligible = source.eligible_with_live(|_| {});
    let ids = narrow_to_eligible(&eligible, ids);
    let range_ids = narrow_to_eligible(&eligible, range_ids);
    let invalid_range_anchor = mode == SelectionMode::Range
        && ((adapter.anchor_scope)().as_ref() != Some(scope)
            || model
                .selection_anchor_id
                .as_ref()
                .is_none_or(|anchor| !eligible.contains(anchor)));
    let effective_mode = if ids.is_empty() || invalid_range_anchor {
        SelectionMode::Replace
    } else {
        mode
    };
    let context = additive_inspector_context(
        &source,
        &model.selected_part_ids,
        &context,
        &ids,
        mode,
        None,
    );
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
    let source = SelectionSource::new(&model)?;
    if !objects::active_board_scope_matches(&model, scope) {
        return None;
    }
    source.part(&target_part_id)?;
    let range_anchor_is_current = mode != SelectionMode::Range
        || ((adapter.anchor_scope)().as_ref() == Some(scope)
            && model.selection_anchor_id.as_ref().is_some_and(|anchor| {
                matches!(
                    source.part(anchor),
                    Some(TreeContext::Key { matrix_id: anchor_matrix, .. })
                        if anchor_matrix == matrix_id
                )
            }));
    let (context, mode) = if mode == SelectionMode::Range && range_anchor_is_current {
        if context != *hit_context && !source.is_resolvable(&context) {
            return None;
        }
        (hit_context.clone(), SelectionMode::Range)
    } else if mode == SelectionMode::Range {
        (context, SelectionMode::Replace)
    } else {
        (context, mode)
    };
    let mut ids = source.resolve(&context)?;
    ids.retain(|id| id == &target_part_id || source.part(id).is_some());
    let context = additive_inspector_context(
        &source,
        &model.selected_part_ids,
        &context,
        &ids,
        mode,
        Some(hit_context),
    );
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
    source: &SelectionSource<'_>,
    selected_ids: &[String],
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
    let mut resulting_ids = selected_ids.to_vec();
    boardstudio_application::update_selection(&mut resulting_ids, incoming_ids.to_vec(), mode);
    let Some((first_id, rest)) = resulting_ids.split_first() else {
        return requested.clone();
    };
    let Some(first) = source.part(first_id) else {
        return requested.clone();
    };
    // Keep a cell context for all-key groups, even across matrices. It survives
    // disabling generated parts and lets the inspector re-enable the group.
    let mut selected = &first;
    if matches!(first, TreeContext::Key { .. })
        && rest.iter().all(|id| {
            let Some(key @ TreeContext::Key { .. }) = source.part(id) else {
                return false;
            };
            if let Some(hit) = hit_context.filter(|hit| **hit == key) {
                selected = hit;
            }
            true
        })
    {
        return selected.clone();
    }
    objects::component_context_for_explicit_part(first_id, &first)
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
