//! The Layout board-level Inspector and its accepted-session rename action.
use crate::runtime::Runtime;
use boardstudio_application::{
    AcceptedSnapshot, EditResolver, Lifecycle, Resolution, Scope, SnapshotToken,
};
use boardstudio_model::model::{Contour, CornerStyle, EditOperation, Operation, OutlineFeature};
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::inspector_fields::TextCommitField;
use boardstudio_web_ui_shared::inspector_primitives::{
    KeyValueRow, PanelSection, StatusBadgeTone, SubSection,
};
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
    pub outline_ready: bool,
    pub outline_mode: String,
    pub outline_padding: String,
    pub outline_corners: String,
    pub contours: Vec<Contour>,
    pub cutouts: Vec<(String, String)>,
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
            tracker.value = tracker.value.wrapping_add(1);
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
    let outline_ready = snapshot
        .scene
        .board_readiness
        .iter()
        .find(|readiness| readiness.board_id == board.id)
        .is_some_and(|readiness| readiness.outline);
    let outline_status = if outline_ready {
        "Resolved"
    } else {
        "Not defined"
    };
    let board_outline = snapshot
        .document
        .board_outlines
        .iter()
        .find(|entry| entry.board_id == board.id);
    let active_version = board_outline.and_then(|entry| {
        entry
            .active_version_id
            .as_ref()
            .and_then(|id| entry.versions.iter().find(|v| v.id == *id))
    });
    let outline_mode = match active_version {
        Some(version) => format!("Custom · {}", version.name),
        None if outline_ready => "Auto-fit".to_owned(),
        None => "Not defined".to_owned(),
    };
    let active_features: Vec<&OutlineFeature> = if let Some(version) = active_version {
        version.geometry.features.iter().collect()
    } else {
        board
            .outline_ids
            .iter()
            .filter_map(|id| {
                snapshot
                    .document
                    .outline
                    .iter()
                    .find(|f| f.id() == id.as_str())
            })
            .collect()
    };
    let outline_padding = active_features
        .iter()
        .find_map(|feature| match feature {
            OutlineFeature::PartEnvelope { margin, .. } => Some(format!("{margin:.1} mm")),
            _ => None,
        })
        .unwrap_or_else(|| "—".to_owned());
    let outline_corners = active_version
        .map(|v| &v.geometry.settings)
        .or_else(|| {
            board_outline
                .and_then(|entry| entry.generated_last_valid.as_ref())
                .map(|snap| &snap.settings)
        })
        .map_or_else(
            || "—".to_owned(),
            |settings| match settings.corners {
                CornerStyle::Sharp => "Sharp".to_owned(),
                CornerStyle::Fillet => format!("Fillet · {:.1} mm", settings.size),
                CornerStyle::Progressive => {
                    let tiers: Vec<String> = settings
                        .progressive_tiers_sorted()
                        .into_iter()
                        .map(|r| format!("{r:.1}"))
                        .collect();
                    format!("Progressive · {} mm", tiers.join(" / "))
                }
                CornerStyle::Chamfer => format!("Chamfer · {:.1} mm", settings.size),
            },
        );
    let cutouts = active_features
        .iter()
        .enumerate()
        .filter_map(|(index, feature)| match feature {
            OutlineFeature::Rect {
                size, operation, ..
            } => Some((
                match operation {
                    Operation::Add => format!("Addition {}", index + 1),
                    Operation::Subtract => format!("Cutout {}", index + 1),
                },
                format!("{:.1} × {:.1} mm", size.x, size.y),
            )),
            OutlineFeature::Polygon {
                points, operation, ..
            } => Some((
                match operation {
                    Operation::Add => format!("Polygon addition {}", index + 1),
                    Operation::Subtract => format!("Cutout {}", index + 1),
                },
                format!("{} pts", points.len()),
            )),
            OutlineFeature::PartEnvelope { .. } => None,
        })
        .collect();
    let contours = snapshot
        .scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == board.id)
        .map_or_else(Vec::new, |entry| entry.contours.clone());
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
        outline_ready,
        outline_mode,
        outline_padding,
        outline_corners,
        contours,
        cutouts,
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
        PanelSection {
            title: "Board".to_owned(),
            aria_label: "Board Inspector",
            badge: format!("{} parts", projection.placed_parts),
            badge_tone: StatusBadgeTone::Neutral,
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
            p { class: "od-hint",
                "Select a key, component, or matrix on the canvas or in Board to edit its properties."
            }
        }
        PanelSection {
            title: "Board outline".to_owned(),
            aria_label: "Board outline",
            badge: projection.outline_status,
            badge_tone: if projection.outline_ready { StatusBadgeTone::Ready } else { StatusBadgeTone::Warn },
            crate::outline::OutlineContourPreview { contours: projection.contours.clone() }
            div { class: "grid",
                KeyValueRow { label: "Outline".to_owned(), value: projection.outline_mode.clone() }
                KeyValueRow { label: "Padding".to_owned(), value: projection.outline_padding.clone() }
                KeyValueRow { label: "Corners".to_owned(), value: projection.outline_corners.clone() }
            }
            if !projection.cutouts.is_empty() {
                SubSection { title: format!("Cutouts ({})", projection.cutouts.len()),
                    div { class: "grid",
                        for (index, (label, meta)) in projection.cutouts.iter().enumerate() {
                            KeyValueRow { key: "cutout-{index}", label: label.clone(), value: meta.clone() }
                        }
                    }
                }
            }
            if let Some(on_edit_outline) = on_edit_outline {
                Button {
                    variant: ButtonVariant::Secondary,
                    class: "justify-self-start",
                    aria_label: "Edit outline",
                    onclick: move |_| on_edit_outline.call(()),
                    boardstudio_web_ui_shared::ui::icons::SlidersHorizontal { class: "size-[13px]" }
                    "Edit outline"
                }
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
            outline_ready: true,
            outline_mode: "Auto-fit".into(),
            outline_padding: "2.0 mm".into(),
            outline_corners: "Fillet · 2.0 mm".into(),
            contours: Vec::new(),
            cutouts: Vec::new(),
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

    #[test]
    fn board_inspector_unifies_board_section_and_outline_launch_card_with_preview() {
        fn fixture() -> Element {
            let mut projection = sample_projection();
            projection.contours = vec![Contour {
                points: vec![
                    boardstudio_model::model::Vec2 { x: 0.0, y: 0.0 },
                    boardstudio_model::model::Vec2 { x: 20.0, y: 0.0 },
                    boardstudio_model::model::Vec2 { x: 20.0, y: 10.0 },
                    boardstudio_model::model::Vec2 { x: 0.0, y: 10.0 },
                ],
                hole: false,
            }];
            projection.cutouts = vec![("Cutout 1".into(), "4.0 × 4.0 mm".into())];
            let state = BoardInspectorState {
                projection: Some(projection),
                on_rename: EventHandler::new(|_| {}),
                mounted: use_hook(|| CopyValue::new(false)),
                failure: use_signal(|| None::<String>),
            };
            rsx! {
                BoardInspector {
                    state,
                    on_edit_outline: Some(EventHandler::new(|()| {})),
                }
            }
        }

        let mut dom = VirtualDom::new(fixture);
        let rendered = format!("{:?}", dom.rebuild_to_vec());
        for expected in [
            "Board Inspector",
            "Board outline",
            "viewBox",
            "0,0 20,0 20,10 0,10",
            "Cutouts (1)",
            "Cutout 1",
            "Edit outline",
            "3 parts",
        ] {
            assert!(rendered.contains(expected), "missing {expected}");
        }
    }
}
