use crate::interactions::SnapGuide;
use boardstudio_model::model::{
    EditCommand, EditOperation, EditPhase, Position, ProjectDoc, SceneDelta, Vec2,
};
pub use boardstudio_model::scope::{Scope, SessionEpoch};
use std::{
    ops::{BitOr, BitOrAssign},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OperationId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SaveAttemptId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SnapshotToken(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(pub u64);

#[derive(Clone, Debug)]
struct ResolvedProjection {
    source: Arc<ProjectDoc>,
    resolved: Arc<ProjectDoc>,
}

#[derive(Clone, Debug)]
pub struct AcceptedSnapshot {
    pub token: SnapshotToken,
    pub session_epoch: SessionEpoch,
    pub document: Arc<ProjectDoc>,
    pub scene: Arc<SceneDelta>,
    resolved: ResolvedProjection,
}

impl AcceptedSnapshot {
    pub fn new(
        token: SnapshotToken,
        session_epoch: SessionEpoch,
        document: Arc<ProjectDoc>,
        scene: Arc<SceneDelta>,
    ) -> Self {
        let resolved = crate::resolved_document_arc(&document);
        Self::with_resolved(token, session_epoch, document, scene, resolved)
    }

    pub fn with_resolved(
        token: SnapshotToken,
        session_epoch: SessionEpoch,
        document: Arc<ProjectDoc>,
        scene: Arc<SceneDelta>,
        resolved: Arc<ProjectDoc>,
    ) -> Self {
        Self {
            token,
            session_epoch,
            resolved: ResolvedProjection {
                source: Arc::clone(&document),
                resolved,
            },
            document,
            scene,
        }
    }

    pub fn resolved_document(&self) -> Arc<ProjectDoc> {
        if Arc::ptr_eq(&self.resolved.source, &self.document) {
            Arc::clone(&self.resolved.resolved)
        } else {
            crate::resolved_document_arc(&self.document)
        }
    }

    pub fn resolved(&self) -> std::borrow::Cow<'_, ProjectDoc> {
        if Arc::ptr_eq(&self.resolved.source, &self.document) {
            std::borrow::Cow::Borrowed(self.resolved.resolved.as_ref())
        } else {
            crate::resolved_document(&self.document)
        }
    }
}

impl PartialEq for AcceptedSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.token == other.token
            && self.session_epoch == other.session_epoch
            && (Arc::ptr_eq(&self.document, &other.document) || self.document == other.document)
            && (Arc::ptr_eq(&self.scene, &other.scene) || self.scene == other.scene)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Lifecycle {
    #[default]
    Empty,
    Ready,
    Closing,
    Closed,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Durability {
    #[default]
    NoDocument,
    Saved {
        revision: u64,
    },
    Saving {
        revision: u64,
    },
    Failed {
        revision: u64,
        reason: String,
    },
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GenerationStatus {
    #[default]
    Idle,
    Preparing {
        job_id: JobId,
    },
    Ready {
        job_id: JobId,
        exact: bool,
    },
    Blocked {
        job_id: JobId,
        reason: String,
    },
    Failed {
        job_id: JobId,
        reason: String,
    },
    Cancelled {
        job_id: JobId,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub struct GestureView {
    pub pointer_id: i64,
    pub generation: u64,
    pub target_ids: Vec<String>,
    pub changed: bool,
    pub snap: bool,
    pub alt: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraState {
    pub center: Vec2,
    pub zoom: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadModel {
    pub lifecycle: Lifecycle,
    pub durability: Durability,
    pub accepted: Option<AcceptedSnapshot>,
    pub display_preview: Option<Arc<SceneDelta>>,
    pub selected_part_ids: Vec<String>,
    pub selection_anchor_id: Option<String>,
    pub selection_mode: SelectionMode,
    pub camera: CameraState,
    pub active_board_id: String,
    pub active_instance_id: Option<String>,
    pub gesture: Option<GestureView>,
    pub snap_guide: Option<SnapGuide>,
    pub generation: GenerationStatus,
    pub last_error: Option<String>,
}
impl Default for CameraState {
    fn default() -> Self {
        Self {
            center: Vec2::default(),
            zoom: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalOutcome {
    Completed,
    Rejected(String),
    Superseded,
    Cancelled,
    PersistenceFailed(String),
    ExecutorFailed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectionMode {
    #[default]
    Replace,
    Add,
    Toggle,
    Range,
}

/// What a resolver answers when Session hands it the accepted snapshot at execution time.
#[derive(Clone, Debug, PartialEq)]
pub enum Resolution {
    /// Run this commit command. Session sets its base revision from the snapshot it
    /// resolved against, so rapid edits each apply on top of the edits accepted before
    /// them.
    Submit(EditCommand),
    /// Nothing to change: the edit settles completed, landing at the current accepted
    /// snapshot, without a Core request and without a new revision.
    Unchanged,
    /// The edit's target has gone or is ineligible: the edit settles rejected with this
    /// reason and nothing is applied.
    Retire(String),
}

impl Resolution {
    /// Submit a committed edit intent. Session fills in the accepted revision
    /// and a transaction ID when one was not supplied by the resolver.
    pub fn submit(target_ids: Vec<String>, operation: EditOperation) -> Self {
        Self::submit_with_transaction_id(target_ids, "", operation)
    }

    /// Submit a committed edit intent that belongs to a caller-managed transaction.
    pub fn submit_with_transaction_id(
        target_ids: Vec<String>,
        transaction_id: impl Into<String>,
        operation: EditOperation,
    ) -> Self {
        Self::Submit(EditCommand {
            base_revision: 0,
            transaction_id: transaction_id.into(),
            phase: EditPhase::Commit,
            target_ids,
            operation,
        })
    }

    /// Rebase a project rename onto the accepted snapshot when the edit runs.
    /// The caller admits and trims the field value before resolving.
    pub fn rename_project(accepted: &AcceptedSnapshot, name: impl Into<String>) -> Self {
        let name = name.into();
        if accepted.document.name == name {
            return Self::Unchanged;
        }
        Self::submit(
            vec![accepted.document.id.clone()],
            EditOperation::RenameProject { name },
        )
    }

    /// Clone the accepted document, apply `edit`, and submit the replacement.
    /// `edit` sees the live snapshot plus a mutable copy of its document and
    /// returns submit targets or the retire reason; `None` (or an edit that
    /// leaves the document equal to the accepted one) settles `Unchanged`
    /// without a Core request (ADR-0005).
    pub fn replace_document(
        accepted: &AcceptedSnapshot,
        edit: impl FnOnce(&AcceptedSnapshot, &mut ProjectDoc) -> Result<Option<Vec<String>>, String>,
    ) -> Self {
        let mut next = accepted.document.as_ref().clone();
        match edit(accepted, &mut next) {
            Err(reason) => Self::Retire(reason),
            Ok(None) => Self::Unchanged,
            Ok(Some(_)) if next == *accepted.document => Self::Unchanged,
            Ok(Some(target_ids)) => Self::submit(
                target_ids,
                EditOperation::ReplaceDocument {
                    document: Box::new(next),
                },
            ),
        }
    }
}

/// A boxed one-shot edit resolution for UI plumbing that must hold
/// heterogeneous resolvers behind one type. Runs once against the snapshot
/// Core applies the resolved command to (ADR-0005).
pub type BoxedResolve = Box<dyn FnOnce(&AcceptedSnapshot) -> Resolution>;

#[derive(Clone, Debug, PartialEq)]
pub enum ExportCommitRequest {
    ApplyElectrical {
        plan: boardstudio_model::electrical::ElectricalPlan,
        draft: bool,
    },
    ProtectElectricalHandoff {
        plan: boardstudio_model::electrical::ElectricalPlan,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveResult {
    Committed,
    Aborted(String),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Completion {
    Persist {
        save_attempt_id: SaveAttemptId,
        result: SaveResult,
    },
    GenerationFinished {
        job_id: JobId,
        scope: Scope,
        exact: bool,
    },
    GenerationFailed {
        job_id: JobId,
        scope: Scope,
        reason: String,
        blocked: bool,
    },
    Export {
        operation_id: OperationId,
        result: Result<(SnapshotToken, Scope), String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Persist {
        save_attempt_id: SaveAttemptId,
        document: Arc<ProjectDoc>,
    },
    Settled {
        operation_id: OperationId,
        outcome: TerminalOutcome,
    },
    CapturePointer {
        pointer_id: i64,
    },
    ReleasePointer {
        pointer_id: i64,
    },
    RequestFrame {
        generation: u64,
    },
    CancelFrame {
        generation: u64,
    },
    RunGeneration {
        job_id: JobId,
        scope: Scope,
        snapshot: AcceptedSnapshot,
    },
    CancelJob {
        job_id: JobId,
    },
    CancelExport {
        operation_id: OperationId,
    },
    RunExport {
        operation_id: OperationId,
        scope: Scope,
        snapshot: AcceptedSnapshot,
    },
}

/// Zero-dependency bitmask of `ReadModel` / Runtime state slices mutated by a transition.
/// `Session` sets document-owned slices; `PREVIEWS` and `STATUS` are Runtime-only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirtySlices(u16);

impl DirtySlices {
    pub const NONE: Self = Self(0);
    /// `accepted.document`, `lifecycle`, `last_error`.
    pub const DOCUMENT: Self = Self(1 << 0);
    /// `accepted.scene`, `display_preview`, `snap_guide`.
    pub const SCENE: Self = Self(1 << 1);
    /// `selected_part_ids`, `selection_anchor_id`, `selection_mode`.
    pub const SELECTION: Self = Self(1 << 2);
    /// `camera`.
    pub const CAMERA: Self = Self(1 << 3);
    /// `active_board_id`, `active_instance_id`, `accepted.session_epoch`, `accepted.document.id`.
    pub const SCOPE: Self = Self(1 << 4);
    /// `durability`.
    pub const DURABILITY: Self = Self(1 << 5);
    /// `gesture`, `generation`.
    pub const INTERACTION: Self = Self(1 << 6);
    /// Runtime preview caches (cad_scene, layout/native/gesture/keycaps previews).
    pub const PREVIEWS: Self = Self(1 << 7);
    /// `RuntimeReport` status banner, storage readiness, and export preferences.
    pub const STATUS: Self = Self(1 << 8);
    /// Transient `RuntimeNotification` toast queue entries.
    pub const NOTIFICATIONS: Self = Self(1 << 9);

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl BitOr for DirtySlices {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

impl BitOrAssign for DirtySlices {
    fn bitor_assign(&mut self, rhs: Self) {
        self.insert(rhs);
    }
}

/// Outcome of a genuinely async host-I/O lifecycle step. These keep
/// `Effect::Settled` inside `effects` for async lifecycle observation.
#[derive(Clone, Debug)]
pub struct SessionStep {
    pub dirty: DirtySlices,
    pub effects: Vec<Effect>,
}

impl Default for SessionStep {
    fn default() -> Self {
        Self {
            dirty: DirtySlices::NONE,
            effects: Vec::new(),
        }
    }
}

/// Outcome of a synchronous `Session` command. `effects` never contains
/// `Effect::Settled`: the result is returned inline instead.
#[derive(Clone, Debug)]
pub struct CommandOutcome<T> {
    pub result: Result<T, String>,
    pub dirty: DirtySlices,
    pub effects: Vec<Effect>,
}

/// What a synchronous commit resolved to.
#[derive(Clone, Debug, PartialEq)]
pub enum CommitOutcome {
    Committed(AcceptedSnapshot),
    Unchanged(AcceptedSnapshot),
}

impl CommitOutcome {
    pub fn snapshot(self) -> AcceptedSnapshot {
        match self {
            Self::Committed(snapshot) | Self::Unchanged(snapshot) => snapshot,
        }
    }
}

/// What an export-owned commit resolved to. `Superseded` preserves the legacy
/// `TerminalOutcome::Superseded` vs `Rejected` distinction without overloading
/// the error string.
#[derive(Clone, Debug, PartialEq)]
pub enum ExportCommitOutcome {
    Committed(AcceptedSnapshot),
    Superseded,
}

/// Gesture-begin request: `Event::GestureBegin` minus the legacy `operation_id`.
#[derive(Clone, Debug, PartialEq)]
pub struct GestureBegin {
    pub pointer_id: i64,
    pub target_ids: Vec<String>,
    pub transaction_id: String,
    pub start: Vec<Position>,
    pub pitch: Vec2,
    pub snap_fraction: f64,
    pub geometry_snap: bool,
    pub gap: Option<f64>,
    pub pixels_per_world: Option<f64>,
    pub alt: bool,
}

/// What a gesture-end resolved to.
#[derive(Clone, Debug, PartialEq)]
pub enum GestureEndOutcome {
    Committed(AcceptedSnapshot),
    Unchanged,
    Inactive,
}

/// Select a projected matrix scope from an actual primary-cell hit. Keeping the hit
/// separate from the projected IDs preserves the clicked cell as the Shift-range anchor.
#[derive(Clone, Debug, PartialEq)]
pub struct MatrixCellSelection {
    pub scope: Scope,
    pub matrix_id: String,
    pub target_part_id: String,
    pub part_ids: Vec<String>,
    pub mode: SelectionMode,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_with(
        token: u64,
        epoch: u64,
        document: Arc<ProjectDoc>,
        scene: Arc<SceneDelta>,
    ) -> AcceptedSnapshot {
        AcceptedSnapshot::new(SnapshotToken(token), SessionEpoch(epoch), document, scene)
    }

    fn empty_scene() -> SceneDelta {
        use boardstudio_model::model::Readiness;
        SceneDelta {
            module_scenes: vec![],
            revision: 1,
            transaction_id: String::new(),
            changed_ids: vec![],
            transforms: vec![],
            matrix_scenes: vec![],
            board_contours: vec![],
            board_readiness: vec![],
            board_outline_scenes: vec![],
            finding_markers: vec![],
            findings: vec![],
            readiness: Readiness {
                layout: true,
                outline: true,
                pcb: true,
                case_ready: true,
            },
        }
    }

    #[test]
    fn accepted_snapshot_eq_handles_shared_and_distinct_arcs() {
        let doc_a = Arc::new(ProjectDoc::empty("project", "Test"));
        let doc_b = Arc::new(ProjectDoc::empty("project", "Test"));
        let doc_different = Arc::new(ProjectDoc::empty("project", "Different"));
        let scene_a = Arc::new(empty_scene());
        let scene_b = Arc::new(empty_scene());

        let base = snapshot_with(1, 1, Arc::clone(&doc_a), Arc::clone(&scene_a));
        let same_arcs = snapshot_with(1, 1, Arc::clone(&doc_a), Arc::clone(&scene_a));
        let distinct_equal_arcs = snapshot_with(1, 1, doc_b, scene_b);
        let different_token = snapshot_with(2, 1, Arc::clone(&doc_a), Arc::clone(&scene_a));
        let different_epoch = snapshot_with(1, 2, Arc::clone(&doc_a), Arc::clone(&scene_a));
        let different_doc = snapshot_with(1, 1, doc_different, Arc::clone(&scene_a));

        assert_eq!(base, same_arcs);
        assert_eq!(base, distinct_equal_arcs);
        assert_ne!(base, different_token);
        assert_ne!(base, different_epoch);
        assert_ne!(base, different_doc);
    }

    #[test]
    fn accepted_snapshot_reuses_resolved_arc_invalidates_on_make_mut_and_releases_weak() {
        let canonical = Arc::new(ProjectDoc::empty("project", "Test"));
        let scene = Arc::new(empty_scene());
        let weak_doc = Arc::downgrade(&canonical);
        let unpaired = AcceptedSnapshot::new(
            SnapshotToken(1),
            SessionEpoch(1),
            Arc::clone(&canonical),
            Arc::clone(&scene),
        );
        assert!(Arc::ptr_eq(&unpaired.resolved_document(), &canonical));
        assert!(matches!(unpaired.resolved(), std::borrow::Cow::Borrowed(_)));
        drop(canonical);
        // `document`, `resolved.source`, and zero-copy `resolved.resolved` all share the `Arc`.
        assert_eq!(weak_doc.strong_count(), 3);
        drop(unpaired);
        assert_eq!(weak_doc.strong_count(), 0);

        let paired_doc = Arc::new(ProjectDoc::empty("paired", "Paired"));
        let projected = Arc::new(ProjectDoc::empty("projected", "Projected"));
        let mut snapshot = AcceptedSnapshot::with_resolved(
            SnapshotToken(2),
            SessionEpoch(1),
            Arc::clone(&paired_doc),
            Arc::clone(&scene),
            Arc::clone(&projected),
        );
        assert!(Arc::ptr_eq(&snapshot.resolved_document(), &projected));
        assert_eq!(snapshot.resolved().id, "projected");

        Arc::make_mut(&mut snapshot.document).name = "Mutated".into();
        let recomputed = snapshot.resolved_document();
        assert!(!Arc::ptr_eq(&recomputed, &projected));
        assert_eq!(recomputed.name, "Mutated");
    }
}
