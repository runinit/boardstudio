//! The Layout board-level Inspector and its accepted-session rename action.
use crate::runtime::Runtime;
use boardstudio_application::{
    AcceptedSnapshot, EditResolver, Lifecycle, Resolution, Scope, SnapshotToken,
};
use boardstudio_model::model::EditOperation;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::inspector_fields::TextCommitField;
use boardstudio_web_ui_shared::inspector_primitives::{KeyValueRow, SectionHeading};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use boardstudio_web_ui_shared::ui::field::FieldError;
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

use super::objects::{ScopedTreeContext, TreeContext};

#[derive(Clone, Debug, PartialEq, Eq)]
struct ContextIdentity {
    scope: Option<Scope>,
    selected: Option<ScopedTreeContext>,
    workspace: Workspace,
}

#[derive(Default)]
struct ContextGeneration {
    identity: Option<ContextIdentity>,
    value: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BoardInspectorOwner {
    scope: Scope,
    token: SnapshotToken,
    revision: u64,
    context: ContextIdentity,
    generation: u64,
    board_id: String,
    accepted_name: String,
}

#[derive(Clone, PartialEq)]
pub struct BoardInspectorProjection {
    owner: BoardInspectorOwner,
    pub board_name: String,
    pub outline_status: &'static str,
    pub placed_parts: usize,
    pub editable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardRenameAction {
    owner: BoardInspectorOwner,
    name: String,
}

#[derive(Clone, PartialEq)]
pub struct BoardInspectorState {
    pub projection: Option<BoardInspectorProjection>,
    pub on_rename: EventHandler<BoardRenameAction>,
    mounted: CopyValue<bool>,
    failure: Signal<Option<String>>,
}

/// Owns only the transient Inspector context generation. Board data always comes from the
/// current accepted Runtime snapshot, and edits use the existing ReplaceDocument history path.
pub fn use_board_inspector(
    runtime: Rc<Runtime>,
    selected_context: Signal<Option<ScopedTreeContext>>,
    workspace: Signal<Workspace>,
) -> BoardInspectorState {
    let context_generation = use_hook(|| Rc::new(RefCell::new(ContextGeneration::default())));
    let mounted = use_hook(|| CopyValue::new(false));
    let mut failure = use_signal(|| None::<String>);
    let selected = selected_context.read().clone();
    let current_workspace = workspace();
    let context = context_identity(&runtime, selected.clone(), current_workspace);
    let generation = {
        let mut tracker = context_generation.borrow_mut();
        if tracker.identity.as_ref() != Some(&context) {
            tracker.value = tracker
                .value
                .checked_add(1)
                .expect("board Inspector context generation exhausted");
            tracker.identity = Some(context.clone());
        }
        tracker.value
    };
    let projection = project_current(&runtime, selected.as_ref(), context.clone(), generation);
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.scope.read();
        let _ = store.snapshot_meta.read();
        let _ = store.document.read();
        let _ = store.scene.read();
        let _ = store.selection.read();
        let _ = store.lifecycle.read();
    }
    let on_rename = use_callback({
        let runtime = runtime.clone();
        let context_generation = context_generation.clone();
        move |action: BoardRenameAction| {
            let owner = &action.owner;
            let current_context =
                context_identity(&runtime, selected_context.read().clone(), workspace());
            if !*mounted.read()
                || workspace() != Workspace::Layout
                || context_generation.borrow().value != owner.generation
                || current_context != owner.context
                || runtime.scope().as_ref() != Some(&owner.scope)
            {
                return;
            }
            let model = runtime.model();
            let Some(snapshot) = model.accepted.as_ref() else {
                return;
            };
            if model.lifecycle != Lifecycle::Ready
                || snapshot.session_epoch != owner.scope.session_epoch
                || snapshot.document.id != owner.scope.document_id
                || model.active_board_id != owner.board_id
                || !board_context_is_current(
                    &runtime,
                    &model,
                    &owner.scope,
                    selected_context.read().as_ref(),
                )
            {
                return;
            }
            let name = action.name.trim();
            if name.is_empty() {
                return;
            }
            let board_id = owner.board_id.clone();
            let name = name.to_owned();
            let resolver_name = name.clone();
            let resolver = EditResolver::new("board-name", move |accepted: &AcceptedSnapshot| {
                let mut document = accepted.document.as_ref().clone();
                let Some(board) = document
                    .boards
                    .iter_mut()
                    .find(|board| board.id == board_id)
                else {
                    return Resolution::Retire("The board no longer exists.".into());
                };
                if board.name == resolver_name {
                    return Resolution::Unchanged;
                }
                board.name = resolver_name.clone();
                Resolution::submit(
                    vec![board_id.clone()],
                    EditOperation::ReplaceDocument {
                        document: Box::new(document),
                    },
                )
            });
            let result = runtime.commit("board-name", resolver);
            failure.set(result.err());
        }
    });

    BoardInspectorState {
        projection,
        on_rename,
        mounted,
        failure,
    }
}

fn context_identity(
    runtime: &Runtime,
    selected: Option<ScopedTreeContext>,
    workspace: Workspace,
) -> ContextIdentity {
    ContextIdentity {
        scope: runtime.scope(),
        selected,
        workspace,
    }
}

fn project_current(
    runtime: &Runtime,
    selected: Option<&ScopedTreeContext>,
    context: ContextIdentity,
    generation: u64,
) -> Option<BoardInspectorProjection> {
    if context.workspace != Workspace::Layout {
        return None;
    }
    let model = runtime.model();
    let snapshot = model.accepted.as_ref()?;
    let scope = context.scope.clone()?;
    if !board_context_is_current(runtime, &model, &scope, selected)
        || scope.board_id != model.active_board_id
        || scope.document_id != snapshot.document.id
        || scope.session_epoch != snapshot.session_epoch
    {
        return None;
    }
    let board = snapshot
        .document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)?;
    let placed_parts = board
        .part_ids
        .iter()
        .filter(|id| snapshot.document.parts.iter().any(|part| part.id == **id))
        .count();
    let outline_status = if snapshot
        .scene
        .board_readiness
        .iter()
        .find(|readiness| readiness.board_id == board.id)
        .is_some_and(|readiness| readiness.outline)
    {
        "Resolved"
    } else {
        "Not defined"
    };
    Some(BoardInspectorProjection {
        owner: BoardInspectorOwner {
            scope,
            token: snapshot.token,
            revision: snapshot.document.revision,
            context,
            generation,
            board_id: board.id.clone(),
            accepted_name: board.name.clone(),
        },
        board_name: board.name.clone(),
        outline_status,
        placed_parts,
        editable: model.lifecycle == Lifecycle::Ready,
    })
}

fn board_context_is_current(
    runtime: &Runtime,
    model: &boardstudio_application::ReadModel,
    scope: &Scope,
    selected: Option<&ScopedTreeContext>,
) -> bool {
    if runtime.scope().as_ref() != Some(scope) {
        return false;
    }
    match selected {
        None => model.selected_part_ids.is_empty(),
        Some(selected) => {
            selected.scope == *scope
                && matches!(
                    &selected.context,
                    TreeContext::Board { board_id } if board_id == &scope.board_id
                )
                && model.selected_part_ids.is_empty()
                && super::selection::context_is_current(model, scope, &selected.context)
        }
    }
}

#[component]
pub fn BoardInspector(
    state: BoardInspectorState,
    #[props(default)] on_edit_outline: Option<EventHandler<()>>,
) -> Element {
    let Some(projection) = state.projection else {
        return rsx! {};
    };
    rsx! {
        BoardInspectorBody {
            projection: projection,
            on_rename: state.on_rename,
            mounted: state.mounted,
            failure: state.failure,
            on_edit_outline: on_edit_outline,
        }
    }
}

/// Mounted only while a projection is visible, so `mounted` (which gates
/// [`use_board_inspector`] rename commits) tracks projection visibility and the
/// lifecycle hooks below never run conditionally.
#[component]
fn BoardInspectorBody(
    projection: BoardInspectorProjection,
    on_rename: EventHandler<BoardRenameAction>,
    mounted: CopyValue<bool>,
    failure: Signal<Option<String>>,
    on_edit_outline: Option<EventHandler<()>>,
) -> Element {
    let mut mounted = mounted;
    use_hook(move || mounted.set(true));
    use_drop(move || mounted.set(false));
    let owner = projection.owner.clone();
    let accepted_name = projection.owner.accepted_name.clone();
    rsx! {
        div { class: "od-panel-section", aria_label: "Board Inspector",
            SectionHeading { title: "Board outline".to_owned(), badge: projection.outline_status }
            TextCommitField {
                label: "Board name".to_owned(),
                value: accepted_name.clone(),
                id: format!(
                    "layout-input-{}-1",
                    dioxus::core::current_scope_id().0,
                ),
                aria_label: "Board name",
                disabled_reason: (!projection.editable).then(|| "Editing is unavailable".to_owned()),
                on_commit: move |name: String| {
                    on_rename.call(BoardRenameAction {
                        owner: owner.clone(),
                        name,
                    });
                },
            }
            if let Some(message) = failure() {
                FieldError { "{message}" }
            }
            div { class: "grid",
                KeyValueRow { label: "Outline".to_owned(), value: projection.outline_status.to_owned() }
                KeyValueRow { label: "Placed parts".to_owned(), value: projection.placed_parts.to_string() }
            }
            if let Some(on_edit_outline) = on_edit_outline {
                Button {
                    variant: ButtonVariant::Secondary,
                    button_type: "button",
                    class: "justify-self-start",
                    onclick: move |_| on_edit_outline.call(()),
                    "Edit outline"
                }
            }
            p { class: "od-hint",
                "Select a key, component, or matrix on the canvas or in Board to edit its properties."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn sample_projection() -> BoardInspectorProjection {
        let scope = Scope {
            session_epoch: boardstudio_application::SessionEpoch(1),
            scope_epoch: 1,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
        };
        BoardInspectorProjection {
            owner: BoardInspectorOwner {
                scope: scope.clone(),
                token: SnapshotToken(1),
                revision: 1,
                context: ContextIdentity {
                    scope: Some(scope),
                    selected: None,
                    workspace: Workspace::Layout,
                },
                generation: 1,
                board_id: "board".into(),
                accepted_name: "Board".into(),
            },
            board_name: "Board".into(),
            outline_status: "Ready",
            placed_parts: 3,
            editable: true,
        }
    }

    #[test]
    fn board_inspector_mounts_and_unmounts_cleanly_across_projection_transitions() {
        type FixtureStash =
            Rc<Cell<Option<(Signal<Option<BoardInspectorProjection>>, CopyValue<bool>)>>>;
        fn fixture(stash: FixtureStash) -> Element {
            let projection = use_signal(|| None::<BoardInspectorProjection>);
            let mounted = use_hook(|| CopyValue::new(false));
            stash.set(Some((projection, mounted)));
            let state = BoardInspectorState {
                projection: projection(),
                on_rename: EventHandler::new(|_| {}),
                mounted,
                failure: use_signal(|| None::<String>),
            };
            rsx! { BoardInspector { state } }
        }

        let stash = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new_with_props(fixture, stash.clone());
        dom.rebuild_in_place();
        let (mut projection, mounted) = stash.take().expect("fixture signals");
        assert!(!*mounted.read(), "unmounted while projection is None");
        projection.set(Some(sample_projection()));
        dom.render_immediate_to_vec();
        assert!(*mounted.read(), "mounted while projection is Some");
        projection.set(None);
        dom.render_immediate_to_vec();
        assert!(!*mounted.read(), "unmounted after projection clears");
    }
}
