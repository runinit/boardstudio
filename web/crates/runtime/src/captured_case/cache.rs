use boardstudio_application::{AcceptedSnapshot, Scope, SessionEpoch, SnapshotToken};
use boardstudio_core_mechanical::mechanical::{
    ClosureProposalCache, LiveClearanceSnapshot, MechanicalInputs,
};
use boardstudio_model::model::*;
use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadJobError};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Weak};

pub(crate) struct SnapshotCacheKey {
    doc_weak: Weak<ProjectDoc>,
    scene_weak: Weak<SceneDelta>,
    token: SnapshotToken,
    session_epoch: SessionEpoch,
    doc_revision: u64,
    scene_revision: u64,
    pub(crate) scope: Scope,
}

impl SnapshotCacheKey {
    pub(crate) fn new(snapshot: &AcceptedSnapshot, scope: &Scope) -> Self {
        Self {
            doc_weak: Arc::downgrade(&snapshot.document),
            scene_weak: Arc::downgrade(&snapshot.scene),
            token: snapshot.token,
            session_epoch: snapshot.session_epoch,
            doc_revision: snapshot.document.revision,
            scene_revision: snapshot.scene.revision,
            scope: scope.clone(),
        }
    }

    pub(crate) fn matches(&self, snapshot: &AcceptedSnapshot, scope: &Scope) -> bool {
        self.token == snapshot.token
            && self.session_epoch == snapshot.session_epoch
            && self.doc_revision == snapshot.document.revision
            && self.scene_revision == snapshot.scene.revision
            // Warm retention is keyed on location, not the visit epoch: tab/half
            // switches bump `scope_epoch` without changing the accepted project.
            // `session_epoch` above still evicts everything on project change/close.
            && self.scope.same_location(scope)
            && self
                .doc_weak
                .upgrade()
                .is_some_and(|arc| Arc::ptr_eq(&arc, &snapshot.document))
            && self
                .scene_weak
                .upgrade()
                .is_some_and(|scene| Arc::ptr_eq(&scene, &snapshot.scene))
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.doc_weak.strong_count() > 0 && self.scene_weak.strong_count() > 0
    }
}

pub(super) struct CaseCache<T>(VecDeque<(SnapshotCacheKey, Rc<T>)>);

impl<T> CaseCache<T> {
    const fn new() -> Self {
        Self(VecDeque::new())
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn get(&self, snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<Rc<T>> {
        self.0
            .iter()
            .find(|(identity, _)| identity.matches(snapshot, scope))
            .map(|(_, value)| value.clone())
    }

    pub(super) fn insert(&mut self, snapshot: &AcceptedSnapshot, scope: &Scope, value: Rc<T>) {
        self.0.retain(|(identity, _)| identity.is_alive());
        if self.0.len() >= 4 {
            self.0.pop_front();
        }
        self.0
            .push_back((SnapshotCacheKey::new(snapshot, scope), value));
    }
}

pub(super) struct ResolvedMechanicalCacheEntry {
    pub(super) identity: SnapshotCacheKey,
    pub(super) assembly: Rc<MechanicalAssembly>,
    pub(super) configuration: MechanicalConfiguration,
    pub(super) preparation: CasePreparation,
    pub(super) inputs: Option<Rc<MechanicalInputs>>,
    pub(super) counterpart_inputs: Option<(Scope, Rc<MechanicalInputs>)>,
    /// The mechanical worker's Tier 1 meshes of `assembly`. Render only.
    pub(super) preview_bodies: Option<Rc<[CadBodyMesh]>>,
}

pub(super) enum CasePreparation {
    // Subset exports see a cache miss until a full request has passed the
    // runtime admission checks and prepared CAD on demand.
    AwaitingFullRequest,
    // The resolver already prepared this assembly's case; a full request
    // admits it without preparing again. Subset exports still miss.
    Resolved(Rc<PreparedCaseAssemblyIR>),
    Requested(Result<Rc<PreparedCaseAssemblyIR>, String>),
}

pub(super) struct ProjectClosureProposals {
    pub(super) session_epoch: SessionEpoch,
    pub(super) document_id: String,
    pub(super) proposals: ClosureProposalCache,
}

thread_local! {
    pub(super) static CLOSURE_PROPOSALS: RefCell<Option<ProjectClosureProposals>> =
        const { RefCell::new(None) };
    pub(super) static CAPTURED_CASE_CACHE: RefCell<CaseCache<(ProjectDoc, Arc<SceneDelta>)>> =
        const { RefCell::new(CaseCache::new()) };
    pub(super) static EFFECTIVE_INPUTS_CACHE: RefCell<CaseCache<MechanicalInputs>> =
        const { RefCell::new(CaseCache::new()) };
    pub(super) static RESOLVED_MECHANICAL_CACHE: RefCell<VecDeque<ResolvedMechanicalCacheEntry>> =
        const { RefCell::new(VecDeque::new()) };
    pub(super) static LIVE_CLEARANCE_CACHE: RefCell<CaseCache<Result<Rc<LiveClearanceSnapshot>, CadJobError>>> =
        const { RefCell::new(CaseCache::new()) };
}

/// Release every project-scoped case cache (captured case inputs, effective
/// inputs, resolved mechanical assemblies and live clearance snapshots).
/// Called when the accepted project changes so a new document can never read
/// the previous project's cached projections.
pub fn clear_captured_case_caches() {
    CLOSURE_PROPOSALS.with(|cache| *cache.borrow_mut() = None);
    CAPTURED_CASE_CACHE.with(|cache| cache.borrow_mut().clear());
    EFFECTIVE_INPUTS_CACHE.with(|cache| cache.borrow_mut().clear());
    RESOLVED_MECHANICAL_CACHE.with(|cache| cache.borrow_mut().clear());
    LIVE_CLEARANCE_CACHE.with(|cache| cache.borrow_mut().clear());
}
