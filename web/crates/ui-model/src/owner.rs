//! Shared accepted-owner/snapshot guard for preview, viewer, and inspector freshness checks.
//!
//! Several presenters scope an async preview or viewer signal to the accepted
//! snapshot and scope that produced it; those guards share either the raw
//! scope-plus-snapshot-token comparison (`owner_is_current`) or [`ScopedOwner`],
//! which also covers revision, optional scope generation, and optional workspace.
use crate::Workspace;
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SessionEpoch, SnapshotToken};

/// Whether `scope`/`snapshot_token` still name the accepted `owner` source.
/// Lease liveness, generations and revisions are separate identity domains and
/// are checked by the callers that own them.
pub fn owner_is_current(
    owner_scope: &Scope,
    owner_token: SnapshotToken,
    scope: &Scope,
    snapshot_token: SnapshotToken,
) -> bool {
    owner_scope == scope && owner_token == snapshot_token
}

/// Canonical owner identity for workspace panels, previews, and synchronous edits.
///
/// Captures the scope (which includes `scope_epoch`), snapshot token, and revision
/// that produced a view, plus an optional `workspace` check. Use [`Self::is_current`]
/// for snapshot-exact checks and [`Self::is_document_current`] for ADR-0005
/// document-scoped edits that rebase onto the latest accepted revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopedOwner {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub workspace: Option<Workspace>,
}

impl ScopedOwner {
    pub fn new(scope: Scope, token: SnapshotToken, revision: u64) -> Self {
        Self {
            scope,
            token,
            revision,
            workspace: None,
        }
    }

    pub fn capture(snapshot: &AcceptedSnapshot, scope: Scope) -> Self {
        Self::new(scope, snapshot.token, snapshot.document.revision)
    }

    /// Lineage/document-scoped owner without a snapshot token or revision.
    pub fn lineage(scope: Scope) -> Self {
        Self::new(scope, SnapshotToken(0), 0)
    }

    /// Document-scoped owner keyed only by session epoch and document id.
    pub fn for_document(session_epoch: SessionEpoch, document_id: impl Into<String>) -> Self {
        Self::lineage(Scope {
            session_epoch,
            scope_epoch: 0,
            document_id: document_id.into(),
            board_id: String::new(),
            instance_id: None,
        })
    }

    pub fn from_document(snapshot: &AcceptedSnapshot) -> Self {
        Self::new(
            Scope {
                session_epoch: snapshot.session_epoch,
                scope_epoch: 0,
                document_id: snapshot.document.id.clone(),
                board_id: String::new(),
                instance_id: None,
            },
            snapshot.token,
            snapshot.document.revision,
        )
    }

    pub fn with_workspace(mut self, workspace: Workspace) -> Self {
        self.workspace = Some(workspace);
        self
    }

    pub fn matches_document(&self, snapshot: &AcceptedSnapshot) -> bool {
        snapshot.session_epoch == self.scope.session_epoch
            && snapshot.document.id == self.scope.document_id
    }

    pub fn matches_snapshot(&self, snapshot: &AcceptedSnapshot) -> bool {
        self.matches_document(snapshot)
            && snapshot.token == self.token
            && snapshot.document.revision == self.revision
    }

    pub fn matches_lineage(
        &self,
        live_scope: Option<&Scope>,
        live_workspace: Option<Workspace>,
    ) -> bool {
        live_scope == Some(&self.scope)
            && self
                .workspace
                .is_none_or(|workspace| live_workspace == Some(workspace))
    }

    pub fn is_current(
        &self,
        live_scope: Option<&Scope>,
        snapshot: Option<&AcceptedSnapshot>,
        live_workspace: Option<Workspace>,
    ) -> bool {
        self.matches_lineage(live_scope, live_workspace)
            && snapshot.is_some_and(|snapshot| self.matches_snapshot(snapshot))
    }

    pub fn is_document_current(
        &self,
        live_scope: Option<&Scope>,
        snapshot: Option<&AcceptedSnapshot>,
        live_workspace: Option<Workspace>,
    ) -> bool {
        self.matches_lineage(live_scope, live_workspace)
            && snapshot.is_some_and(|snapshot| self.matches_document(snapshot))
    }

    pub fn matches_live_parts(
        &self,
        live_scope: Option<&Scope>,
        live_token: Option<SnapshotToken>,
        live_revision: Option<u64>,
        live_workspace: Option<Workspace>,
    ) -> bool {
        self.matches_lineage(live_scope, live_workspace)
            && live_token == Some(self.token)
            && live_revision == Some(self.revision)
    }

    pub fn matches_model(
        &self,
        model: &ReadModel,
        live_scope: Option<&Scope>,
        live_workspace: Option<Workspace>,
    ) -> bool {
        self.is_current(live_scope, model.accepted.as_ref(), live_workspace)
            && crate::tree::active_board_scope_matches(model, &self.scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::SessionEpoch;
    use boardstudio_model::model::{Board, ProjectDoc, SceneDelta};
    use std::sync::Arc;

    fn snapshot(epoch: u64, doc_id: &str, token: u64, revision: u64) -> AcceptedSnapshot {
        let mut doc = ProjectDoc::empty(doc_id, "Test");
        doc.revision = revision;
        doc.boards.push(Board {
            id: "board-a".into(),
            name: "Board A".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let scene: SceneDelta = serde_json::from_value(serde_json::json!({
            "revision": revision, "transactionId": "owner-test", "changedIds": [],
            "transforms": [], "matrixScenes": [], "contours": [],
            "boardContours": [], "boardReadiness": [], "findings": [],
            "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
        }))
        .expect("scene delta");
        AcceptedSnapshot {
            session_epoch: SessionEpoch(epoch),
            token: SnapshotToken(token),
            document: Arc::new(doc),
            scene: Arc::new(scene),
        }
    }

    fn scope(epoch: u64, doc_id: &str, board_id: &str) -> Scope {
        Scope {
            session_epoch: SessionEpoch(epoch),
            scope_epoch: 0,
            document_id: doc_id.into(),
            board_id: board_id.into(),
            instance_id: None,
        }
    }

    #[test]
    fn scoped_owner_is_current_only_for_its_scope_snapshot_and_workspace() {
        let snap = snapshot(1, "doc-1", 10, 3);
        let sc = scope(1, "doc-1", "board-a");
        let owner = ScopedOwner::capture(&snap, sc.clone()).with_workspace(Workspace::Parts);
        let current = |scope: &Scope, snap: &AcceptedSnapshot, workspace| {
            owner.is_current(Some(scope), Some(snap), Some(workspace))
        };

        assert!(current(&sc, &snap, Workspace::Parts));
        assert!(!owner.is_current(Some(&sc), None, Some(Workspace::Parts)));
        assert!(!current(
            &scope(1, "doc-1", "board-b"),
            &snap,
            Workspace::Parts
        ));
        assert!(!current(&sc, &snap, Workspace::Layout));
        assert!(!current(
            &sc,
            &snapshot(1, "doc-1", 11, 3),
            Workspace::Parts
        ));
        assert!(!current(
            &sc,
            &snapshot(1, "doc-1", 10, 4),
            Workspace::Parts
        ));

        let mut model = ReadModel {
            accepted: Some(snap.clone()),
            active_board_id: sc.board_id.clone(),
            ..ReadModel::default()
        };
        assert!(owner.matches_model(&model, Some(&sc), Some(Workspace::Parts)));
        model.active_board_id = "board-b".into();
        assert!(!owner.matches_model(&model, Some(&sc), Some(Workspace::Parts)));

        // The document-level owner outlives revision advances within one
        // document and session epoch, and nothing else.
        let document_owner = ScopedOwner::for_document(snap.session_epoch, &snap.document.id);
        let next = snapshot(1, "doc-1", 12, 5);
        let document_scope = scope(1, "doc-1", "");
        let document_current = |snapshot: &AcceptedSnapshot| {
            document_owner.is_document_current(Some(&document_scope), Some(snapshot), None)
        };
        assert!(document_current(&snap));
        assert!(document_current(&next));
        let exact_document_owner = ScopedOwner::from_document(&snap);
        assert!(exact_document_owner.is_current(Some(&document_scope), Some(&snap), None));
        assert!(!exact_document_owner.is_current(Some(&document_scope), Some(&next), None));
        assert!(!document_current(&snapshot(2, "doc-1", 12, 5)));
        assert!(!document_current(&snapshot(1, "doc-2", 12, 5)));

        let lineage = ScopedOwner::lineage(sc.clone()).with_workspace(Workspace::Parts);
        assert!(lineage.is_document_current(Some(&sc), Some(&next), Some(Workspace::Parts)));
        assert!(!lineage.is_document_current(Some(&sc), Some(&next), Some(Workspace::Layout)));
    }
}
