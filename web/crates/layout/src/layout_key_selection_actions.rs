//! Atomic actions for a primary-key selection spanning several matrices.
use crate::objects;
use crate::runtime::Runtime;
use crate::selection::SelectionAdapter;
use boardstudio_application::{EditResolver, ReadModel, Resolution, Scope, SelectionMode};
use boardstudio_model::model::EditOperation;
use boardstudio_web_ui_model::{Workspace, state::WorkspaceState};
use boardstudio_web_ui_shared::keyboard::stop_space_pan;
use boardstudio_web_ui_shared::scoped_commit::use_scoped_commit;
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertDescription, AlertVariant};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};

use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

type Cells = BTreeMap<String, Vec<(u32, u32)>>;

#[derive(Clone, PartialEq)]
struct Owner {
    scope: Scope,
    context: objects::ScopedTreeContext,
}

#[derive(Clone)]
struct Targets {
    cells: Cells,
    shapes: BTreeMap<String, (u32, u32)>,
    ids: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Action {
    Enable,
    Disable,
    Delete,
}

/// Native-test probe: when provided, the component stashes its latest action
/// dispatcher plus the projected bulk targets, so tests drive the real
/// commit/retained path and assert on probe state without DOM clicks.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct SelectedKeysActionsProbe {
    slot: Rc<RefCell<Option<EventHandler<Action>>>>,
    projection: Rc<Cell<Option<(usize, usize)>>>,
}

#[cfg(test)]
impl SelectedKeysActionsProbe {
    pub(crate) fn act(&self, action: Action) {
        self.slot
            .borrow()
            .as_ref()
            .expect("mounted actions dispatcher")
            .call(action);
    }

    /// The projected (matrices, keys) of the latest render, if the bulk
    /// actions stand. The Enable/Disable/Delete buttons render exactly then.
    pub(crate) fn projected(&self) -> Option<(usize, usize)> {
        self.projection.get()
    }
}

#[cfg(test)]
fn stash_probe(dispatcher: Option<EventHandler<Action>>, projection: Option<(usize, usize)>) {
    if let Some(probe) = try_use_context::<SelectedKeysActionsProbe>() {
        *probe.slot.borrow_mut() = dispatcher;
        probe.projection.set(projection);
    }
}

fn owner(
    runtime: &Runtime,
    adapter: &SelectionAdapter,
    workspace: Signal<Workspace>,
) -> Option<Owner> {
    if workspace() != Workspace::Layout {
        return None;
    }
    let scope = runtime.scope()?;
    let context = (adapter.selected_context)()?;
    if context.scope != scope {
        return None;
    }
    Some(Owner { scope, context })
}

/// Only actual primary MatrixScene members participate. A companion or independent
/// part in the selection makes the entire bulk action ineligible.
fn targets(model: &ReadModel, ids: &[String]) -> Option<Targets> {
    if ids.is_empty() {
        return None;
    }
    let accepted = model.accepted.as_ref()?;
    let mut result = Targets {
        cells: BTreeMap::new(),
        shapes: BTreeMap::new(),
        ids: ids.to_vec(),
    };
    for id in ids {
        let (scene, cell) = accepted.scene.matrix_scenes.iter().find_map(|scene| {
            scene
                .cells
                .iter()
                .find(|cell| {
                    cell.member_id.as_ref() == Some(id)
                        || (!cell.enabled
                            && *id
                                == format!(
                                    "matrix/{}/r{}c{}",
                                    scene.matrix_id, cell.row, cell.column
                                ))
                })
                .map(|cell| (scene, cell))
        })?;
        let matrix = accepted.document.matrices.iter().find(|matrix| {
            matrix.id == scene.matrix_id
                && matrix.board_id.as_deref() == Some(model.active_board_id.as_str())
        })?;
        if matrix
            .cells
            .iter()
            .any(|saved| saved.row == cell.row && saved.column == cell.column && saved.deleted)
        {
            return None;
        }
        result
            .cells
            .entry(matrix.id.clone())
            .or_default()
            .push((cell.row, cell.column));
        result
            .shapes
            .insert(matrix.id.clone(), (matrix.rows, matrix.columns));
    }
    for cells in result.cells.values_mut() {
        cells.sort_unstable();
        cells.dedup();
    }
    Some(result)
}

fn topology_is_current(model: &ReadModel, captured: &Targets) -> bool {
    let Some(accepted) = model.accepted.as_ref() else {
        return false;
    };
    captured.shapes.iter().all(|(id, shape)| {
        accepted.document.matrices.iter().any(|matrix| {
            matrix.id == *id
                && (matrix.rows, matrix.columns) == *shape
                && matrix.board_id.as_deref() == Some(model.active_board_id.as_str())
        })
    }) && targets(model, &captured.ids).is_some_and(|current| current.cells == captured.cells)
}

fn retained_is_current(model: &ReadModel, captured: &Targets) -> bool {
    topology_is_current(model, captured)
        && model
            .selected_part_ids
            .iter()
            .all(|id| captured.ids.contains(id))
        && captured
            .ids
            .iter()
            .filter(|id| !model.selected_part_ids.contains(id))
            .all(|id| {
                model.accepted.as_ref().is_some_and(|accepted| {
                    accepted.scene.matrix_scenes.iter().any(|scene| {
                        scene.cells.iter().any(|cell| {
                            !cell.enabled
                                && *id
                                    == format!(
                                        "matrix/{}/r{}c{}",
                                        scene.matrix_id, cell.row, cell.column
                                    )
                        })
                    })
                })
            })
}

#[component]
pub fn SelectedKeysActions() -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let adapter = use_context::<SelectionAdapter>();
    let workspace = use_context::<WorkspaceState>().0;
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.scope.read();
        let _ = store.document.read();
        let _ = store.scene.read();
        let _ = store.selection.read();
    }
    let retained = use_hook(|| Rc::new(RefCell::new(None::<(Owner, Targets, u64)>)));
    let commit = use_scoped_commit(runtime.clone());
    // Track every explicit `selected_context.set(...)` (including same-context ghost
    // re-selection) synchronously during render so `retained` is evicted before paint
    // without depending on a post-render `use_effect` microtask.
    let context_epoch = use_hook(|| Rc::new(Cell::new(0u64)));
    let selection_write = use_memo({
        let selected_context = adapter.selected_context;
        let context_epoch = context_epoch.clone();
        move || {
            let _selection = selected_context.read();
            let next = context_epoch.get().wrapping_add(1);
            context_epoch.set(next);
            next
        }
    });
    let current_write = selection_write();
    let current_owner = owner(&runtime, &adapter, workspace);
    let model = runtime.model();
    if retained
        .borrow()
        .as_ref()
        .is_some_and(|(held_owner, captured, held_write)| {
            *held_write != current_write
                || current_owner.as_ref() != Some(held_owner)
                || !retained_is_current(&model, captured)
        })
    {
        retained.borrow_mut().take();
    }
    let projected = current_owner
        .as_ref()
        .and_then(|current| {
            let held = retained.borrow();
            if let Some((held_owner, held_targets, held_write)) = held.as_ref()
                && *held_write == current_write
                && held_owner == current
                && retained_is_current(&model, held_targets)
            {
                return Some(held_targets.clone());
            }
            targets(&model, &model.selected_part_ids)
        })
        .filter(|selection| selection.cells.len() > 1);
    let (Some(current_owner), Some(projected)) = (current_owner, projected) else {
        #[cfg(test)]
        stash_probe(None, None);
        return rsx! {};
    };
    let count = projected.cells.values().map(Vec::len).sum::<usize>();
    let matrix_count = projected.cells.len();
    #[cfg(test)]
    let projected_counts = Some((matrix_count, count));
    let on_action = EventHandler::new({
        let commit = commit.clone();
        move |action: Action| {
            if owner(&runtime, &adapter, workspace).as_ref() != Some(&current_owner) {
                return;
            }
            let captured = projected.clone();
            let model = runtime.model();
            let current_targets = retained
                .borrow()
                .as_ref()
                .filter(|(held_owner, held, held_write)| {
                    *held_write == current_write
                        && held_owner == &current_owner
                        && retained_is_current(&model, held)
                })
                .map(|(_, held, _)| held.clone())
                .or_else(|| targets(&model, &model.selected_part_ids));
            if !topology_is_current(&model, &captured)
                || current_targets.is_none_or(|current| current.cells != captured.cells)
            {
                return;
            }
            *retained.borrow_mut() = Some((current_owner.clone(), captured.clone(), current_write));
            let selected_ids = captured.ids.clone();
            let board_id = current_owner.scope.board_id.clone();
            let resolver = EditResolver::new("selected-keys-action", move |accepted| {
                let accepted_model = ReadModel {
                    accepted: Some(accepted.clone()),
                    active_board_id: board_id.clone(),
                    ..ReadModel::default()
                };
                if !topology_is_current(&accepted_model, &captured) {
                    return Resolution::Retire(
                        "The selected matrix structure changed before this edit ran.".into(),
                    );
                }
                let operation = match action {
                    Action::Enable | Action::Disable => EditOperation::SetMatrixCellsEnabled {
                        cells: captured.cells.clone(),
                        enabled: action == Action::Enable,
                    },
                    Action::Delete => EditOperation::RemoveSelectedMatrixCells {
                        cells: captured.cells.clone(),
                    },
                };
                Resolution::submit(captured.cells.keys().cloned().collect(), operation)
            });
            let Ok(accepted) = commit.commit(
                "selected-keys-action",
                Some(&current_write.to_string()),
                || resolver,
            ) else {
                return;
            };
            let ids = match action {
                Action::Delete => {
                    retained.borrow_mut().take();
                    let mut selected_context = adapter.selected_context;
                    selected_context.set(None);
                    Vec::new()
                }
                Action::Enable | Action::Disable => selected_ids
                    .into_iter()
                    .filter(|id| {
                        accepted.scene.matrix_scenes.iter().any(|scene| {
                            scene
                                .cells
                                .iter()
                                .any(|cell| cell.enabled && cell.member_id.as_ref() == Some(id))
                        })
                    })
                    .collect(),
            };
            if runtime.model().selected_part_ids != ids {
                let _ = runtime.select_parts(ids, vec![], SelectionMode::Replace);
            }
        }
    });
    #[cfg(test)]
    stash_probe(Some(on_action), projected_counts);
    rsx! {
        section {
            class: "grid content-start gap-3 min-w-0 px-4 pt-3 pb-5 text-foreground",
            aria_label: "Selected keys across matrices",
            onkeydown: stop_space_pan,
            h3 { class: "m-0", "{count} keys across {matrix_count} matrices" }
            div {
                Button {
                    variant: ButtonVariant::Secondary,
                    button_type: "button",
                    aria_label: "Enable selected keys",
                    onclick: move |_| on_action.call(Action::Enable),
                    "Enable"
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    button_type: "button",
                    aria_label: "Disable selected keys",
                    onclick: move |_| on_action.call(Action::Disable),
                    "Disable"
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    button_type: "button",
                    aria_label: "Delete selected keys",
                    onclick: move |_| on_action.call(Action::Delete),
                    "Delete keys"
                }
            }
            if let Some(message) = commit.error_for(&current_write.to_string()) {
                Alert { variant: AlertVariant::Destructive, AlertDescription { "{message}" } }
            }
        }
    }
}
