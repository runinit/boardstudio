//! Outline state, session types, projection, and synchronous commit helpers.

use boardstudio_web_layout_core::outline::{
    EditablePerimeter, OutlineAction, OutlineActionEnvelope, OutlineActionKind, OutlineDrawTool,
    OutlineFeedback, OutlineVersionChoice, OutlineVersionOwnership, active_outline,
    blocked_export_labels, editable_perimeter, evaluate_outline_edit, gap_focus_camera,
    outline_action_matches_saved_owner, outline_version, target_ids, version_geometry,
};

use crate::{
    outline_settings::{OutlineEdit, envelope_margin, generated_feature, generated_settings},
    runtime::Runtime,
};
use boardstudio_application::{
    AcceptedSnapshot, Durability, EditResolver, Lifecycle, Resolution, Scope,
};
use boardstudio_model::mirrored_half::MirrorDestination;
use boardstudio_model::model::{
    Contour, EditOperation, OutlineConnection, OutlineFeature, OutlineGap, OutlineRepairSettings,
    OutlineSettings, Part, ProjectDoc, Vec2,
};
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::dom;
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone)]
pub struct OutlineRuntimeHandle(pub Rc<Runtime>);

impl OutlineRuntimeHandle {
    pub fn new(runtime: Rc<Runtime>) -> Self {
        Self(runtime)
    }
}

impl PartialEq for OutlineRuntimeHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct OutlineVersionUi {
    pub feedback: Option<OutlineFeedback>,
    pub version_name_draft: String,
    pub version_name_failure: Option<String>,
}

#[derive(Clone, Default, PartialEq)]
pub struct OutlineCanvasUi {
    pub selected_point: usize,
    pub drawing_points: Vec<Vec2>,
    pub selected_feature_id: Option<String>,
    pub selected_connection_id: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub struct OutlineUiState {
    pub editing_points: Signal<bool>,
    pub drawing_operation: Signal<Option<OutlineDrawTool>>,
    pub version_ui: Signal<OutlineVersionUi>,
    pub canvas_ui: Signal<OutlineCanvasUi>,
}

#[derive(Clone, PartialEq)]
pub struct OutlineSession {
    pub runtime: OutlineRuntimeHandle,
    pub ui: OutlineUiState,
    pub selected_context: Signal<Option<crate::objects::ScopedTreeContext>>,
    pub workspace: Signal<Workspace>,
    pub board_id: String,
    pub board_name: String,
    pub enabled: bool,
    pub feedback: Option<OutlineFeedback>,
    pub selection_context: crate::objects::TreeContext,
    pub scope: Scope,
    pub(super) token: boardstudio_application::SnapshotToken,
    pub(super) revision: u64,
    pub(super) generation: u64,
}

#[derive(Clone, PartialEq)]
pub struct OutlineVersionsView {
    pub version_name: String,
    pub active_version_id: Option<String>,
    pub has_generated: bool,
    pub versions: Vec<OutlineVersionChoice>,
}

impl OutlineVersionsView {
    pub fn has_linked_active_version(&self) -> bool {
        self.active_version_id.as_ref().is_some_and(|vid| {
            self.versions
                .iter()
                .any(|c| &c.id == vid && c.ownership == OutlineVersionOwnership::Linked)
        })
    }
}

#[derive(Clone, PartialEq)]
pub struct OutlineGeometryData {
    pub contours: Vec<Contour>,
    pub(super) perimeter: Option<EditablePerimeter>,
    pub snap_paths: Vec<Vec<Vec2>>,
    pub geometry_features: Vec<OutlineFeature>,
    pub connections: Vec<OutlineConnection>,
    pub(super) connection_feature: Option<OutlineFeature>,
    pub(super) outline_parts: Vec<Part>,
}

#[derive(Clone, PartialEq)]
pub struct OutlineSettingsData {
    pub settings: OutlineSettings,
    pub repair: OutlineRepairSettings,
    /// The margin the envelope-tied controls edit: Generated's, or a linked refinement's own.
    pub envelope_margin: Option<f64>,
    pub gaps: Vec<OutlineGap>,
    /// Whether the board has mirrored halves, so keeping one source-half gap
    /// applies to both halves.
    pub board_is_mirrored: bool,
}

/// Whether `board_id` has mirrored halves: a layout-level stored-gap mirror
/// link or a mirrored pair touching the board (either destination form).
pub(crate) fn board_is_mirrored(document: &ProjectDoc, board_id: &str) -> bool {
    if document.layouts.iter().any(|layout| {
        layout.board_id == board_id
            && (layout.mirror_link.is_some()
                || document.layouts.iter().any(|other| {
                    other
                        .mirror_link
                        .as_ref()
                        .is_some_and(|link| link.source_id == layout.id)
                }))
    }) {
        return true;
    }
    document.mirrored_pairs.iter().any(|pair| {
        pair_destination_touches_board(document, &pair.source, board_id)
            || pair_destination_touches_board(document, &pair.destination, board_id)
    })
}

fn pair_destination_touches_board(
    document: &ProjectDoc,
    destination: &MirrorDestination,
    board_id: &str,
) -> bool {
    match destination {
        MirrorDestination::SecondBoard(id) => id == board_id,
        MirrorDestination::SameBoardLayout(layout_id) => document
            .layouts
            .iter()
            .any(|layout| layout.id == *layout_id && layout.board_id == board_id),
    }
}

#[derive(Clone, PartialEq)]
pub struct OutlineInspectorData {
    pub session: OutlineSession,
    pub versions: OutlineVersionsView,
    pub geometry: OutlineGeometryData,
    pub settings: OutlineSettingsData,
}

impl OutlineSession {
    pub fn canvas_edit_key(&self, active_version_id: Option<&str>) -> String {
        format!(
            "{:?}-{}-{active_version_id:?}-{}-{}-{}",
            self.scope, self.board_id, self.token.0, self.revision, self.generation
        )
    }

    pub fn action_envelope(&self) -> OutlineActionEnvelope {
        OutlineActionEnvelope {
            scope: self.scope.clone(),
            token: self.token,
            revision: self.revision,
            generation: self.generation,
            board_id: self.board_id.clone(),
        }
    }

    pub fn dispatch(&self, kind: OutlineActionKind) {
        commit_outline_action(
            &self.runtime.0,
            self.ui,
            self.selected_context,
            self.workspace,
            OutlineAction {
                envelope: self.action_envelope(),
                kind,
            },
        );
    }

    pub fn update(&self, edit: OutlineEdit) {
        self.dispatch(OutlineActionKind::Update { edit });
    }
}

pub fn outline_action_is_current(
    action: &OutlineAction,
    runtime: &Runtime,
    generation: u64,
) -> bool {
    outline_action_matches_saved_owner(
        action,
        &runtime.model(),
        runtime.scope().as_ref(),
        generation,
    )
}

fn board_id_for_context(context: &crate::objects::TreeContext) -> Option<&str> {
    match context {
        crate::objects::TreeContext::Outline { board_id }
        | crate::objects::TreeContext::OutlineVersion { board_id, .. } => Some(board_id.as_str()),
        _ => None,
    }
}

pub fn use_outline_state(
    runtime: &Rc<Runtime>,
    selected_context: Signal<Option<crate::objects::ScopedTreeContext>>,
    workspace: Signal<Workspace>,
) -> OutlineUiState {
    let store = boardstudio_web_ui_model::use_app_store();
    let meta = (store.snapshot_meta)();
    let _ = store.document.read();
    let _ = store.scope.read();
    let (editing_points, drawing_operation) =
        (use_signal(|| false), use_signal(|| None::<OutlineDrawTool>));
    let (version_ui, canvas_ui) = (
        use_signal(OutlineVersionUi::default),
        use_signal(OutlineCanvasUi::default),
    );
    let (draft_owner, draft_ws, draft_scope) = (
        selected_context.read().clone(),
        workspace(),
        runtime.scope(),
    );
    let owner_board = draft_owner
        .as_ref()
        .and_then(|o| board_id_for_context(&o.context))
        .map(str::to_owned);
    let (draft_active, draft_name) = runtime
        .model()
        .accepted
        .as_ref()
        .zip(owner_board.as_deref())
        .map_or((None, String::new()), |(snap, bid)| {
            let (s, a) = active_outline(snap, bid);
            (
                s.and_then(|s| s.active_version_id.clone()),
                a.map(|v| v.name.clone()).unwrap_or_default(),
            )
        });
    let drawing = crate::use_owner_generation(&(meta, draft_owner.clone(), draft_ws));
    let selection =
        crate::use_owner_generation(&(draft_owner, draft_ws, draft_active, draft_scope.clone()));
    let outline_owner = crate::use_owner_generation(&(owner_board, draft_ws, draft_scope));
    let mut previous = use_hook(|| CopyValue::new(None));
    use_effect(use_reactive(
        (&drawing, &selection, &outline_owner),
        move |(drawing, selection, outline_owner)| {
            let last = *previous.read();
            if last.is_none_or(|(old, _, _)| old != drawing) {
                let mut drawing_op = drawing_operation;
                drawing_op.set(None);
                let mut canvas = canvas_ui;
                canvas.write().drawing_points.clear();
            }
            if last.is_none_or(|(_, _, old)| old != outline_owner) {
                let mut editing = editing_points;
                if *editing.peek() {
                    editing.set(false);
                }
            }
            if last.is_none_or(|(_, old, _)| old != selection) {
                let mut canvas = canvas_ui;
                let mut c = canvas.write();
                c.selected_feature_id = None;
                c.selected_connection_id = None;
                let mut ver = version_ui;
                let mut v = ver.write();
                v.version_name_draft = draft_name.clone();
                v.version_name_failure = None;
            }
            previous.set(Some((drawing, selection, outline_owner)));
        },
    ));
    OutlineUiState {
        editing_points,
        drawing_operation,
        version_ui,
        canvas_ui,
    }
}

pub fn project_outline_inspector(
    runtime: &Rc<Runtime>,
    ui: OutlineUiState,
    selected_context: Signal<Option<crate::objects::ScopedTreeContext>>,
    workspace: Signal<Workspace>,
) -> Option<OutlineInspectorData> {
    if workspace() != Workspace::Layout {
        return None;
    }
    let (model, scope) = (runtime.model(), runtime.scope()?);
    let captured_generation = scope.scope_epoch;
    let snapshot = model.accepted.as_ref()?;
    let selected = selected_context.read().clone()?;
    if selected.scope != scope
        || !crate::selection::context_is_current(&model, &scope, &selected.context)
    {
        return None;
    }
    let board_id = board_id_for_context(&selected.context)?.to_owned();
    if board_id != scope.board_id {
        return None;
    }
    let board = snapshot.document.boards.iter().find(|b| b.id == board_id)?;
    let (outline, active) = active_outline(snapshot, &board_id);
    let active_version_id = active.map(|v| v.id.clone());
    let blocked_exports = blocked_export_labels(snapshot, &board_id);
    let versions = outline
        .into_iter()
        .flat_map(|s| s.versions.iter())
        .map(|v| {
            let fid = format!("board:{board_id}:outline:linked:{}", v.id);
            let problem = snapshot.scene.findings.iter().find(|f| f.id == fid);
            OutlineVersionChoice {
                id: v.id.clone(),
                name: v.name.clone(),
                // A version written before ownership existed is Fixed, so it reads as Edited, never Linked.
                ownership: if v.ownership.is_fixed() {
                    OutlineVersionOwnership::Edited
                } else {
                    OutlineVersionOwnership::Linked
                },
                problem_finding_id: problem.map(|_| fid.clone()),
                problem_message: problem.map(|f| f.message.clone()),
                problem_selectable: snapshot
                    .scene
                    .finding_markers
                    .iter()
                    .any(|m| m.finding_id == fid && m.board_id == board_id),
                blocked_exports: if problem.is_some() {
                    blocked_exports.clone()
                } else {
                    Vec::new()
                },
            }
        })
        .collect();
    let generated = generated_feature(&snapshot.document, board);
    let envelope_margin = match active_version_id.as_deref() {
        None => generated.and_then(envelope_margin),
        Some(id) => outline_version(outline, id)
            .filter(|v| !v.ownership.is_fixed())
            .and_then(|v| v.geometry.features.iter().find_map(envelope_margin)),
    };
    let settings = active_version_id
        .as_deref()
        .and_then(|id| outline_version(outline, id))
        .map(|v| v.geometry.settings.clone())
        .or_else(|| generated.and_then(generated_settings))
        .unwrap_or_default();
    let repair = settings.repair.clone().unwrap_or_default();
    let scene = snapshot
        .scene
        .board_outline_scenes
        .iter()
        .find(|s| s.board_id == board_id);
    let (geometry_features, connections, connection_feature) = version_geometry(
        outline,
        active_version_id.as_deref(),
        board,
        &snapshot.document,
        generated,
    );
    let outline_parts = board
        .part_ids
        .iter()
        .filter_map(|id| snapshot.document.parts.iter().find(|p| &p.id == id))
        .cloned()
        .collect();
    let perimeter = editable_perimeter(
        snapshot,
        &board_id,
        active_version_id.as_deref(),
        ui.canvas_ui.read().selected_feature_id.as_deref(),
    );
    // Outline edits commit synchronously against the accepted snapshot, keeping the panel editable while saving.
    let enabled = matches!(
        model.durability,
        Durability::Saved { .. } | Durability::Saving { .. }
    ) && model.lifecycle == Lifecycle::Ready
        && model.display_preview.is_none()
        && model.gesture.is_none();
    let feedback = ui
        .version_ui
        .read()
        .feedback
        .as_ref()
        .filter(|f| {
            f.board_id == board_id && f.scope == scope && f.generation == captured_generation
        })
        .cloned();
    Some(OutlineInspectorData {
        session: OutlineSession {
            runtime: OutlineRuntimeHandle::new(runtime.clone()),
            ui,
            selected_context,
            workspace,
            board_id: board_id.clone(),
            board_name: board.name.clone(),
            enabled,
            feedback,
            selection_context: selected.context,
            scope,
            token: snapshot.token,
            revision: snapshot.document.revision,
            generation: captured_generation,
        },
        versions: OutlineVersionsView {
            version_name: active
                .map(|v| v.name.clone())
                .unwrap_or_else(|| "Generated".to_owned()),
            active_version_id,
            has_generated: generated.is_some(),
            versions,
        },
        geometry: OutlineGeometryData {
            contours: snapshot
                .scene
                .board_contours
                .iter()
                .find(|b| b.board_id == board_id)
                .map_or_else(Vec::new, |b| b.contours.clone()),
            perimeter,
            snap_paths: scene
                .map(|s| s.source_contours.iter().map(|c| c.points.clone()).collect())
                .unwrap_or_default(),
            geometry_features,
            connections,
            connection_feature,
            outline_parts,
        },
        settings: OutlineSettingsData {
            settings,
            repair,
            envelope_margin,
            gaps: scene.map_or_else(Vec::new, |s| s.gaps.clone()),
            board_is_mirrored: board_is_mirrored(&snapshot.document, &board_id),
        },
    })
}

pub fn focus_outline_gap(
    runtime: &Rc<Runtime>,
    snapshot: &AcceptedSnapshot,
    board_id: &str,
    gap_id: &str,
) {
    let Some(bounds) = boardstudio_web_ui_shared::layout_camera::layout_canvas_bounds(
        &snapshot.document,
        &snapshot.scene,
        board_id,
    ) else {
        return;
    };
    let size = dom::query("[role='group'][aria-label^='Keyboard layout;'], [role='group'][aria-label^='Matrix placement canvas.']")
        .and_then(|s| dom::client_rect(&s))
        .map(|(_, _, w, h)| (w.max(1.0), h.max(1.0)))
        .unwrap_or((800.0, 600.0));
    if let Some((center, zoom)) = gap_focus_camera(snapshot, board_id, gap_id, size, bounds) {
        let _ = runtime.set_camera(center, zoom);
    }
}

fn record_outline_error(
    ui: OutlineUiState,
    action: &OutlineAction,
    is_version_name: bool,
    message: Option<String>,
) {
    let mut version_ui = ui.version_ui;
    let mut ver = version_ui.write();
    if is_version_name {
        ver.version_name_failure = message;
    } else {
        ver.feedback = message.map(|msg| OutlineFeedback {
            scope: action.envelope.scope.clone(),
            generation: action.envelope.generation,
            board_id: action.envelope.board_id.clone(),
            message: Some(msg),
        });
    }
}

pub fn preview_outline_perimeter(
    runtime: &Rc<Runtime>,
    ui: OutlineUiState,
    action: &OutlineAction,
    transaction_id: &str,
) -> Option<EditOperation> {
    if !outline_action_is_current(action, runtime, action.envelope.generation) {
        return None;
    }
    let snapshot = runtime.model().accepted?;
    let edit = match evaluate_outline_edit(&snapshot, action, runtime.operation().0) {
        Ok(Some(edit)) => edit,
        Ok(None) => return None,
        Err(msg) => {
            record_outline_error(ui, action, false, Some(msg));
            return None;
        }
    };
    let operation = EditOperation::ApplyOutlineEdit {
        edit: Box::new(edit),
    };
    let _ = runtime.preview_edit(
        transaction_id.to_owned(),
        target_ids(action),
        operation.clone(),
    );
    Some(operation)
}

pub fn commit_outline_action(
    runtime: &Rc<Runtime>,
    ui: OutlineUiState,
    mut selected_context: Signal<Option<crate::objects::ScopedTreeContext>>,
    workspace: Signal<Workspace>,
    action: OutlineAction,
) {
    if workspace() != Workspace::Layout
        || !outline_action_is_current(&action, runtime, runtime.scope_epoch())
    {
        return;
    }
    let model = runtime.model();
    let Some(snapshot) = model.accepted.as_ref() else {
        return;
    };
    let env = &action.envelope;
    let sel_current = selected_context.read().as_ref().is_some_and(|sel| {
        sel.scope == env.scope
            && board_id_for_context(&sel.context) == Some(env.board_id.as_str())
            && crate::selection::context_is_current(&model, &env.scope, &sel.context)
    });
    if !sel_current {
        return;
    }
    if let OutlineActionKind::FocusGap { gap_id } = &action.kind {
        // Focusing a gap only moves the camera and never creates document history.
        focus_outline_gap(runtime, snapshot, &env.board_id, gap_id);
        return;
    }
    let is_version_name = matches!(
        &action.kind,
        OutlineActionKind::Update {
            edit: OutlineEdit::RenameVersion { .. }
        }
    );
    let edit = match evaluate_outline_edit(snapshot, &action, runtime.operation().0) {
        Ok(Some(edit)) => edit,
        Ok(None) => return,
        Err(msg) => {
            record_outline_error(ui, &action, is_version_name, Some(msg));
            return;
        }
    };
    if let OutlineActionKind::Delete { .. } = &action.kind {
        selected_context.set(Some(crate::objects::ScopedTreeContext {
            scope: env.scope.clone(),
            context: crate::objects::TreeContext::Outline {
                board_id: env.board_id.clone(),
            },
        }));
    }
    let tx_id = match &action.kind {
        OutlineActionKind::EditPerimeter { transaction_id, .. } => transaction_id.clone(),
        _ => String::new(),
    };
    let ids = target_ids(&action);
    let result = runtime.commit(
        "layout-outline",
        EditResolver::new("layout-outline", move |_| {
            Resolution::submit_with_transaction_id(
                ids.clone(),
                tx_id.clone(),
                EditOperation::ApplyOutlineEdit {
                    edit: Box::new(edit.clone()),
                },
            )
        }),
    );
    if is_version_name {
        let mut version_ui = ui.version_ui;
        let name = runtime
            .model()
            .accepted
            .as_ref()
            .and_then(|s| active_outline(s, &env.board_id).1)
            .map(|v| v.name.clone());
        let mut ver = version_ui.write();
        if let Some(name) = name {
            ver.version_name_draft = name;
        }
        ver.version_name_failure = result.err();
    } else {
        record_outline_error(ui, &action, false, result.err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::mirrored_half::MirroredPair;
    use boardstudio_model::model::{Board, Layout, LayoutMirrorLink, Pose2};

    fn board(id: &str) -> Board {
        Board {
            id: id.into(),
            name: id.into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        }
    }

    fn layout(id: &str, board_id: &str, mirror_link: Option<LayoutMirrorLink>) -> Layout {
        Layout {
            id: id.into(),
            name: id.into(),
            board_id: board_id.into(),
            matrix_ids: vec![],
            part_ids: vec![],
            mirror_link,
        }
    }

    fn mirror_link(source_id: &str) -> LayoutMirrorLink {
        LayoutMirrorLink {
            source_id: source_id.into(),
            axis_x: 0.0,
            split_gap: None,
            spacing: None,
            correspondences: vec![],
            exceptions: vec![],
        }
    }

    fn pair(source: MirrorDestination, destination: MirrorDestination) -> MirroredPair {
        MirroredPair {
            id: "pair".into(),
            source,
            destination,
            mapping: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            overrides: vec![],
        }
    }

    fn plain_document() -> ProjectDoc {
        let mut document = ProjectDoc::empty("doc", "Doc");
        document.boards.push(board("board"));
        document.layouts.push(layout("layout", "board", None));
        document
    }

    #[test]
    fn board_is_mirrored_covers_layout_links_and_pair_destinations() {
        let mut link = plain_document();
        link.layouts[0].mirror_link = Some(mirror_link("layout"));
        let mut linked_source = plain_document();
        linked_source
            .layouts
            .push(layout("mirror", "board", Some(mirror_link("layout"))));
        let mut same_board = plain_document();
        same_board.layouts.push(layout("mirror", "board", None));
        same_board.mirrored_pairs.push(pair(
            MirrorDestination::SameBoardLayout("layout".into()),
            MirrorDestination::SameBoardLayout("mirror".into()),
        ));
        let mut second_board = plain_document();
        second_board.boards.push(board("mirror-board"));
        second_board.mirrored_pairs.push(pair(
            MirrorDestination::SecondBoard("board".into()),
            MirrorDestination::SecondBoard("mirror-board".into()),
        ));
        let mut elsewhere = plain_document();
        elsewhere.boards.push(board("other"));
        elsewhere
            .layouts
            .push(layout("other-layout", "other", None));
        elsewhere.mirrored_pairs.push(pair(
            MirrorDestination::SecondBoard("other".into()),
            MirrorDestination::SecondBoard("mirror-board".into()),
        ));
        let mut foreign_link = plain_document();
        foreign_link.boards.push(board("other"));
        foreign_link.layouts.push(layout(
            "other-layout",
            "other",
            Some(mirror_link("other-layout")),
        ));

        let cases = [
            ("plain", plain_document(), false),
            ("layout link", link, true),
            ("link source side", linked_source, true),
            ("same-board pair", same_board, true),
            ("second-board pair", second_board, true),
            ("pair elsewhere", elsewhere, false),
            ("link elsewhere", foreign_link, false),
        ];
        for (name, document, expected) in cases {
            assert_eq!(
                board_is_mirrored(&document, "board"),
                expected,
                "case: {name}"
            );
        }
    }
}
