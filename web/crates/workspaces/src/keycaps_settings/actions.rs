use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, Resolution, Scope, SnapshotToken};
use boardstudio_model::model::{
    EditOperation, KeycapBoardChange, KeycapKeyChange, KeycapMatrixChange, KeycapProfile,
};
use boardstudio_web_ui_model::{ScopedOwner, Workspace};
use boardstudio_web_ui_shared::scoped_commit::{LiveOwner, ScopedCommit, use_scoped_commit};
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct KeycapsEditSource {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
}

#[derive(Clone)]
pub struct KeycapsSettingsActions {
    runtime: Rc<Runtime>,
    owner: ScopedOwner,
    workspace: Signal<Workspace>,
    pub(super) commit: ScopedCommit,
}

impl PartialEq for KeycapsSettingsActions {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.runtime, &other.runtime)
            && self.owner == other.owner
            && self.workspace == other.workspace
            && self.commit == other.commit
    }
}

impl KeycapsSettingsActions {
    pub fn set_matrix_profile(&self, matrix_id: String, value: Option<KeycapProfile>) {
        self.set_matrix(matrix_id, KeycapMatrixChange::Profile { value });
    }

    pub(super) fn set_matrix(&self, matrix_id: String, change: KeycapMatrixChange) {
        self.commit(
            matrix_id.clone(),
            EditOperation::SetMatrixKeycaps { matrix_id, change },
        );
    }

    pub fn set_board_matrices_profile(
        &self,
        matrix_ids: Vec<String>,
        value: Option<KeycapProfile>,
    ) {
        let scope = self.owner.scope.clone();
        self.commit_edit(move |accepted: &AcceptedSnapshot| {
            Resolution::replace_document(accepted, |accepted, replacement| {
                let document = &accepted.document;
                let Some(board) = document
                    .boards
                    .iter()
                    .find(|board| board.id == scope.board_id)
                else {
                    return Err("This keycap board no longer exists.".into());
                };
                let mut canonical_ids = matrix_ids
                    .iter()
                    .filter(|id| {
                        document.matrices.iter().any(|matrix| {
                            matrix.id == **id
                                && (matrix.board_id.as_deref() == Some(board.id.as_str())
                                    || matrix
                                        .part_ids
                                        .iter()
                                        .any(|part| board.part_ids.contains(part)))
                        })
                    })
                    .peekable();
                if canonical_ids.peek().is_none() {
                    return Err("A keycap matrix no longer belongs to this board.".into());
                }
                let changed = canonical_ids
                    .filter(|id| {
                        document
                            .keycaps
                            .as_ref()
                            .and_then(|keycaps| keycaps.matrices.get(*id))
                            .and_then(|settings| settings.profile)
                            != value
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                if changed.is_empty() {
                    return Ok(None);
                }
                let matrices = &mut replacement
                    .keycaps
                    .get_or_insert_with(Default::default)
                    .matrices;
                for id in &changed {
                    matrices.entry(id.clone()).or_default().profile = value;
                }
                Ok(Some(changed))
            })
        });
    }

    pub fn set_board_colorway(&self, board_id: String, color: String, legend_color: String) {
        self.commit_board(
            board_id,
            KeycapBoardChange::Colorway {
                color,
                legend_color,
            },
        );
    }

    pub(super) fn board_id(&self) -> &str {
        &self.owner.scope.board_id
    }

    pub(super) fn set_board(&self, change: KeycapBoardChange) {
        self.commit_board(self.board_id().to_owned(), change);
    }

    fn commit_board(&self, board_id: String, change: KeycapBoardChange) {
        self.commit(
            board_id.clone(),
            EditOperation::SetKeycapBoard { board_id, change },
        );
    }

    pub(super) fn set_key(&self, key_id: String, change: KeycapKeyChange) {
        self.commit(
            key_id.clone(),
            EditOperation::SetKeycapKey { key_id, change },
        );
    }

    fn commit(&self, target_id: String, op: EditOperation) {
        self.commit_edit(move |_| Resolution::submit(vec![target_id.clone()], op.clone()));
    }

    fn commit_edit(&self, resolve: impl FnOnce(&AcceptedSnapshot) -> Resolution + 'static) {
        let scope = self.owner.scope.clone();
        let resolver = move |accepted: &AcceptedSnapshot| {
            if accepted.session_epoch != scope.session_epoch
                || accepted.document.id != scope.document_id
            {
                return Resolution::Retire("This keycap settings target no longer exists.".into());
            }
            resolve(accepted)
        };
        // ADR-0005: keycap edits rebase onto the accepted document in the same
        // session/epoch and document id while still enforcing scope (`scope_epoch`)
        // and Keycaps workspace lineage.
        self.commit.commit_for(
            &self.owner,
            LiveOwner::document(self.runtime.scope().as_ref()).with_workspace((self.workspace)()),
            "keycaps",
            None,
            resolver,
        );
    }
}

pub fn use_keycaps_settings_actions(
    runtime: Rc<Runtime>,
    source: Option<KeycapsEditSource>,
    workspace: Signal<Workspace>,
) -> Option<KeycapsSettingsActions> {
    let commit = use_scoped_commit(runtime.clone());
    let current_scope = runtime.scope();
    let source = source.filter(|s| {
        *workspace.peek() == Workspace::Keycaps && current_scope.as_ref() == Some(&s.scope)
    })?;
    Some(KeycapsSettingsActions {
        runtime,
        owner: ScopedOwner::lineage(source.scope).with_workspace(Workspace::Keycaps),
        workspace,
        commit,
    })
}
