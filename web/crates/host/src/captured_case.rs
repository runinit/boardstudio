//! Case geometry and CAD preparation from the page's accepted snapshot.

use boardstudio_application::CoreEngine;
use boardstudio_application::{AcceptedSnapshot, Scope, SessionEpoch, SnapshotToken};
use boardstudio_core_mechanical::mechanical::{
    ClosureProposalCache, LiveClearanceSnapshot, MechanicalInputs,
};
use boardstudio_model::model::*;
use boardstudio_web_worker_host::accepted_mechanical::{MechanicalRequest, MechanicalResolution};
use boardstudio_web_worker_host::cad_jobs::CadJobError;
use boardstudio_web_worker_host::cad_jobs::PreparedCadSnapshot;
use boardstudio_web_worker_host::cad_jobs::{
    CadSnapshotIdentity, revision_supported_by_cad_boundary,
};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Weak};

struct CacheIdentity {
    doc_weak: Weak<ProjectDoc>,
    scene_weak: Weak<SceneDelta>,
    token: SnapshotToken,
    session_epoch: SessionEpoch,
    doc_revision: u64,
    scene_revision: u64,
    scope: Scope,
}

impl CacheIdentity {
    fn new(snapshot: &AcceptedSnapshot, scope: &Scope) -> Self {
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

    fn matches(&self, snapshot: &AcceptedSnapshot, scope: &Scope) -> bool {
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
            && self.scene_weak.upgrade().is_some_and(|scene| Arc::ptr_eq(&scene, &snapshot.scene))
    }

    fn is_alive(&self) -> bool {
        self.doc_weak.strong_count() > 0 && self.scene_weak.strong_count() > 0
    }
}

struct CaseCache<T>(VecDeque<(CacheIdentity, Rc<T>)>);

impl<T> CaseCache<T> {
    const fn new() -> Self {
        Self(VecDeque::new())
    }

    fn clear(&mut self) {
        self.0.clear();
    }

    fn get(&self, snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<Rc<T>> {
        self.0
            .iter()
            .find(|(identity, _)| identity.matches(snapshot, scope))
            .map(|(_, value)| value.clone())
    }

    fn insert(&mut self, snapshot: &AcceptedSnapshot, scope: &Scope, value: Rc<T>) {
        self.0.retain(|(identity, _)| identity.is_alive());
        if self.0.len() >= 4 {
            self.0.pop_front();
        }
        self.0
            .push_back((CacheIdentity::new(snapshot, scope), value));
    }
}

struct ResolvedMechanicalCacheEntry {
    identity: CacheIdentity,
    assembly: Rc<MechanicalAssembly>,
    configuration: MechanicalConfiguration,
    preparation: CasePreparation,
    inputs: Option<Rc<MechanicalInputs>>,
    counterpart_inputs: Option<(Scope, Rc<MechanicalInputs>)>,
}

enum CasePreparation {
    // Finalization may supply CAD early. Subset exports see a cache miss
    // until a full request has passed the host's admission checks.
    AwaitingFullRequest(Option<Result<Rc<PreparedCaseAssemblyIR>, String>>),
    Requested(Result<Rc<PreparedCaseAssemblyIR>, String>),
}

struct ProjectClosureProposals {
    session_epoch: SessionEpoch,
    document_id: String,
    proposals: ClosureProposalCache,
}

thread_local! {
    static CLOSURE_PROPOSALS: RefCell<Option<ProjectClosureProposals>> =
        const { RefCell::new(None) };
    static CAPTURED_CASE_CACHE: RefCell<CaseCache<(ProjectDoc, Arc<SceneDelta>)>> =
        const { RefCell::new(CaseCache::new()) };
    static EFFECTIVE_INPUTS_CACHE: RefCell<CaseCache<MechanicalInputs>> =
        const { RefCell::new(CaseCache::new()) };
    static RESOLVED_MECHANICAL_CACHE: RefCell<VecDeque<ResolvedMechanicalCacheEntry>> =
        const { RefCell::new(VecDeque::new()) };
    static LIVE_CLEARANCE_CACHE: RefCell<CaseCache<Result<Rc<LiveClearanceSnapshot>, CadJobError>>> =
        const { RefCell::new(CaseCache::new()) };
}

/// Release every project-scoped host cache (captured case inputs, effective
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

/// Read a resolved assembly for this accepted identity without resolving on a miss.
pub fn try_resolved_mechanical_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Option<(Rc<MechanicalAssembly>, MechanicalConfiguration)> {
    RESOLVED_MECHANICAL_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|entry| entry.identity.matches(snapshot, scope))
            .map(|entry| (entry.assembly.clone(), entry.configuration.clone()))
    })
}

/// Resolve and cache the accepted snapshot's mechanical assembly for `scope`, sharing one
/// mechanical resolution across the Case inspector, CAD generation,
/// and repeated workspace visits.
pub fn resolved_mechanical_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<(Rc<MechanicalAssembly>, MechanicalConfiguration), CadJobError> {
    check_scope_current(
        snapshot,
        scope,
        "case scene scope or accepted revision changed",
    )?;
    if let Some(hit) = try_resolved_mechanical_cached(snapshot, scope) {
        return Ok(hit);
    }
    let captured = captured_case_inputs_cached(snapshot, scope)?;
    let (request, accepted_outline) = mechanical_source(snapshot, scope, &captured)?;
    let resolved = CLOSURE_PROPOSALS.with_borrow_mut(|cache| {
        if cache.as_ref().is_some_and(|entry| {
            entry.session_epoch != snapshot.session_epoch || entry.document_id != scope.document_id
        }) {
            *cache = None;
        }
        let entry = cache.get_or_insert_with(|| ProjectClosureProposals {
            session_epoch: snapshot.session_epoch,
            document_id: scope.document_id.clone(),
            proposals: ClosureProposalCache::default(),
        });
        request.resolve(&captured.0, accepted_outline, &mut entry.proposals)
    });
    publish_mechanical_resolution(snapshot, scope, resolved)
}

pub fn mechanical_request<'a>(
    snapshot: &'a AcceptedSnapshot,
    scope: &Scope,
    captured: &'a (ProjectDoc, Arc<SceneDelta>),
) -> Result<MechanicalRequest<'a>, CadJobError> {
    let (mut request, outline) = mechanical_source(snapshot, scope, captured)?;
    request.outline = outline.map(Into::into);
    Ok(request)
}

fn mechanical_source<'a>(
    snapshot: &'a AcceptedSnapshot,
    scope: &Scope,
    captured: &'a (ProjectDoc, Arc<SceneDelta>),
) -> Result<(MechanicalRequest<'a>, Option<&'a CaseOutlineProjection>), CadJobError> {
    let (effective_document, effective_scene) = (&captured.0, &captured.1);
    let _configuration = effective_document
        .mechanical
        .as_ref()
        .filter(|configuration| configuration.board_id == scope.board_id)
        .ok_or_else(|| {
            CadJobError::Blocked(
                "The selected board has no effective mechanical configuration to resolve.".into(),
            )
        })?;
    if effective_document.physical_instance_id != scope.instance_id {
        return Err(CadJobError::Stale(
            "The effective mechanical document resolved another physical instance.".into(),
        ));
    }
    let mut board_contours = effective_scene
        .board_contours
        .iter()
        .filter(|entry| entry.board_id == scope.board_id);
    let contours = board_contours.next().map(|entry| entry.contours.as_slice());
    // A flip or a fallback perimeter changes the scene backing the effective input.
    // Only borrow the composition paired with the unmodified accepted perimeter.
    let accepted_outline = if Arc::ptr_eq(effective_scene, &snapshot.scene)
        && contours.is_some()
        && board_contours.next().is_none()
    {
        let mut outlines = effective_scene
            .board_outline_scenes
            .iter()
            .filter(|outline| outline.board_id == scope.board_id);
        match (outlines.next(), outlines.next()) {
            (Some(outline), None) => outline.case_outline.as_ref(),
            _ => None,
        }
    } else {
        None
    };
    Ok((
        MechanicalRequest {
            session_epoch: snapshot.session_epoch.0,
            document: Cow::Borrowed(&snapshot.document),
            target: mechanical_target(scope),
            board_contours: Cow::Borrowed(&snapshot.scene.board_contours),
            physical_contours: (!Arc::ptr_eq(effective_scene, &snapshot.scene))
                .then(|| Cow::Borrowed(contours.unwrap_or_default())),
            outline: None,
        },
        accepted_outline,
    ))
}

/// Publish only after the caller has verified its live Session scope and accepted snapshot.
pub fn publish_mechanical_resolution(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    resolution: MechanicalResolution,
) -> Result<(Rc<MechanicalAssembly>, MechanicalConfiguration), CadJobError> {
    let revision = snapshot.document.revision;
    if resolution.assembly.revision != revision
        || resolution.assembly.case.revision != revision
        || resolution
            .prepared
            .as_ref()
            .and_then(|prepared| prepared.as_ref().ok())
            .is_some_and(|prepared| {
                prepared.revision != revision
                    || prepared.bodies.iter().any(|body| body.revision != revision)
            })
    {
        return Err(CadJobError::Stale(
            "worker resolved another mechanical revision".into(),
        ));
    }
    if let Some(hit) = try_resolved_mechanical_cached(snapshot, scope) {
        return Ok(hit);
    }
    let captured = captured_case_inputs_cached(snapshot, scope)?;
    let configuration = captured
        .0
        .mechanical
        .clone()
        .filter(|configuration| configuration.board_id == scope.board_id)
        .ok_or_else(|| CadJobError::Blocked("No effective mechanical configuration".into()))?;
    let inputs = resolution
        .inputs
        .filter(|inputs| inputs.board_id == scope.board_id)
        .map(Rc::new);
    let counterpart_inputs = resolution.counterpart_inputs.map(|(peer, inputs)| {
        let peer_scope = Scope {
            instance_id: Some(peer),
            board_id: inputs.board_id.clone(),
            ..scope.clone()
        };
        (peer_scope, Rc::new(inputs))
    });
    let assembly = Rc::new(resolution.assembly);
    let carried = resolution.prepared.map(|prepared| prepared.map(Rc::new));
    RESOLVED_MECHANICAL_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|entry| entry.identity.is_alive());
        if cache.len() >= 4 {
            cache.pop_front();
        }
        cache.push_back(ResolvedMechanicalCacheEntry {
            identity: CacheIdentity::new(snapshot, scope),
            assembly: assembly.clone(),
            configuration: configuration.clone(),
            preparation: CasePreparation::AwaitingFullRequest(carried),
            inputs,
            counterpart_inputs,
        });
    });
    Ok((assembly, configuration))
}

/// Build and cache the live interference clearance snapshot for `scope`, sharing
/// one `build_live_snapshot` computation across every frame of a drag gesture.
/// Keyed exactly like [`resolved_mechanical_cached`] (`Weak<ProjectDoc>`
/// identity plus token, session epoch, doc/scene revision and scope, bounded
/// to four entries), so a stale snapshot is structurally impossible. Callers
/// capture the returned `Rc` at gesture start; the Move path never resolves.
/// Failures cache alongside successes so a board whose snapshot cannot build
/// never re-resolves on every drag Move; a new accepted identity naturally
/// misses and retries.
pub fn live_clearance_snapshot_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<Rc<LiveClearanceSnapshot>, CadJobError> {
    check_scope_current(
        snapshot,
        scope,
        "case scene scope or accepted revision changed",
    )?;
    if let Some(hit) = LIVE_CLEARANCE_CACHE.with(|cache| cache.borrow().get(snapshot, scope)) {
        return (*hit).clone();
    }
    let computed = (|| {
        let (assembly, _) = resolved_mechanical_cached(snapshot, scope)?;
        let captured = captured_case_inputs_cached(snapshot, scope)?;
        // Same effective-inputs read the compiler resolves against (already
        // mirrored for the active scope), so live hits cannot drift from commit.
        let inputs = effective_inputs_cached(snapshot, scope)?;
        Ok(Rc::new(
            boardstudio_core_mechanical::mechanical::build_live_snapshot(
                &captured.0,
                &inputs,
                &assembly,
            ),
        ))
    })();
    LIVE_CLEARANCE_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .insert(snapshot, scope, Rc::new(computed.clone()))
    });
    computed
}

/// Return cached consumer-owned effective document and scene for the selected physical board
/// instance. Safe against proposal/ABA collisions via `Weak<ProjectDoc>` pointer identity.
pub fn captured_case_inputs_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<Rc<(ProjectDoc, Arc<SceneDelta>)>, CadJobError> {
    check_scope_current(
        snapshot,
        scope,
        "case scene scope or accepted revision changed",
    )?;
    if let Some(hit) = CAPTURED_CASE_CACHE.with(|cache| cache.borrow().get(snapshot, scope)) {
        return Ok(hit);
    }
    // `effective_document` resolves `mirrored_pairs` internally; pass the canonical
    // snapshot document directly to avoid redundant projection work.
    let computed = Rc::new(effective_case_inputs(
        &snapshot.document,
        &snapshot.scene,
        scope,
    )?);
    CAPTURED_CASE_CACHE.with(|cache| cache.borrow_mut().insert(snapshot, scope, computed.clone()));
    Ok(computed)
}

/// Return consumer-owned geometry for the selected physical board instance.
/// The accepted snapshot remains immutable; callers use this scene alongside
/// the corresponding `PreparedCadSnapshot` for preview rendering.
pub fn captured_case_scene(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<SceneDelta, CadJobError> {
    captured_case_inputs_cached(snapshot, scope).map(|entry| (*entry.1).clone())
}

/// The snapshot still matches `scope`; anything else is stale, never partial.
fn check_scope_current(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    message: &str,
) -> Result<(), CadJobError> {
    (scope.session_epoch == snapshot.session_epoch
        && scope.document_id == snapshot.document.id
        && snapshot.scene.revision == snapshot.document.revision)
        .then_some(())
        .ok_or_else(|| CadJobError::Stale(message.into()))
}

/// The single item a capture expects: missing or ambiguous reads are `Blocked`.
fn single<T>(mut items: impl Iterator<Item = T>, message: &str) -> Result<T, CadJobError> {
    match (items.next(), items.next()) {
        (Some(item), None) => Ok(item),
        _ => Err(CadJobError::Blocked(message.into())),
    }
}

/// Return the consumer-owned document projection for a selected physical
/// board instance, including effective shared mechanical defaults and flip
/// transforms. The accepted snapshot is never mutated.
pub fn captured_case_document(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<ProjectDoc, CadJobError> {
    captured_case_inputs_cached(snapshot, scope).map(|entry| entry.0.clone())
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapturedPcbSource {
    pub reference: BoardReference,
    pub asset: Asset,
    pub placement: Pose2,
    pub flipped: bool,
}

/// Capture raw PCB ownership before the Case display projection disables mirrored references.
pub fn captured_pcb_source(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<Option<CapturedPcbSource>, CadJobError> {
    let document = snapshot.document.as_ref();
    check_scope_current(snapshot, scope, "PCB source scope changed")?;
    let boards = document
        .boards
        .iter()
        .filter(|board| board.id == scope.board_id);
    single(boards, "PCB source board is missing or ambiguous")?;
    let flipped = if let Some(id) = &scope.instance_id {
        let hardware = document
            .hardware
            .as_ref()
            .into_iter()
            .flat_map(|hardware| &hardware.instances);
        single(
            hardware.filter(|instance| instance.id == *id && instance.board_id == scope.board_id),
            "PCB source physical instance is missing or ambiguous",
        )?
        .flipped
    } else {
        false
    };
    let mut references = document
        .board_references
        .iter()
        .filter(|reference| reference.board_id == scope.board_id && reference.enabled);
    let reference = match (references.next(), references.next()) {
        (Some(reference), None) => reference,
        (None, None) => return Ok(None),
        _ => {
            return Err(CadJobError::Blocked(
                "PCB source reference is ambiguous".into(),
            ));
        }
    };
    if !reference.elevation.is_finite()
        || !reference.pose.at.x.is_finite()
        || !reference.pose.at.y.is_finite()
        || !reference.pose.rotation.is_finite()
    {
        return Err(CadJobError::Blocked(
            "PCB source placement must be finite".into(),
        ));
    }
    let assets = document
        .assets
        .iter()
        .filter(|asset| asset.id == reference.asset_id);
    let asset = single(assets, "PCB source asset is missing or ambiguous")?;
    if asset.sha256.is_empty() {
        return Err(CadJobError::Blocked(
            "PCB source asset is missing or ambiguous".into(),
        ));
    }
    let mut placement = reference.pose;
    if flipped {
        // World-X reflection after placement equals reflected local X at (-tx, ty, -angle).
        placement.at.x = -placement.at.x;
        placement.rotation = -placement.rotation;
    }
    Ok(Some(CapturedPcbSource {
        reference: reference.clone(),
        asset: asset.clone(),
        placement,
        flipped,
    }))
}

#[cfg(test)]
fn captured_case_inputs(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<(ProjectDoc, SceneDelta), CadJobError> {
    captured_case_inputs_cached(snapshot, scope).map(|entry| (entry.0.clone(), (*entry.1).clone()))
}

fn prepared_case_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    assembly: &MechanicalAssembly,
) -> Result<Rc<PreparedCaseAssemblyIR>, CadJobError> {
    let missing = || Err("Accepted mechanical CAD preparation is unavailable".to_owned());
    RESOLVED_MECHANICAL_CACHE
        .with(|cache| {
            let mut cache = cache.borrow_mut();
            let Some(entry) = cache.iter_mut().find(|entry| {
                entry.identity.matches(snapshot, scope)
                    && std::ptr::eq(entry.assembly.as_ref(), assembly)
            }) else {
                return CoreEngine::prepare_case(&assembly.case).map(Rc::new);
            };
            match &mut entry.preparation {
                CasePreparation::Requested(prepared) => prepared.clone(),
                CasePreparation::AwaitingFullRequest(carried) => {
                    let prepared = carried.take().unwrap_or_else(missing);
                    entry.preparation = CasePreparation::Requested(prepared.clone());
                    prepared
                }
            }
        })
        .map_err(CadJobError::Blocked)
}

/// Reuse the cached full-assembly prepared CAD for single-process JLC exports,
/// filtered to `keep` body ids. Reads only the host cache (populated by Case
/// preview/generation or a Full export) without resolving on a miss, so callers
/// fall back to a direct `CoreEngine::prepare_case` of their subset. Returns
/// `None` when there is no cached preparation or none of its bodies is kept.
pub fn prepared_case_bodies_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    keep: &BTreeSet<&str>,
) -> Option<PreparedCaseAssemblyIR> {
    let cached = RESOLVED_MECHANICAL_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|entry| entry.identity.matches(snapshot, scope))
            .and_then(|entry| match &entry.preparation {
                CasePreparation::Requested(Ok(prepared)) => Some(prepared.clone()),
                _ => None,
            })
    })?;
    let mut prepared = (*cached).clone();
    prepared
        .bodies
        .retain(|body| keep.contains(body.body.id.as_str()));
    (!prepared.bodies.is_empty()).then_some(prepared)
}

/// Prepare CAD from the selected accepted snapshot. STEP includes the nominal PCB body.
/// Pure Core preparation shared by the browser Runtime and native tests; the
/// CAD worker that consumes it stays browser-only.
pub fn prepare_captured_case(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    include_pcb_reference: bool,
) -> Result<PreparedCadSnapshot, CadJobError> {
    prepare_captured_case_with(snapshot, scope, include_pcb_reference, || {
        resolved_mechanical_cached(snapshot, scope)
    })
}

/// Browser generation requires the current worker result before admitting CAD.
pub fn prepare_captured_case_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<PreparedCadSnapshot, CadJobError> {
    prepare_captured_case_with(snapshot, scope, false, || {
        try_resolved_mechanical_cached(snapshot, scope).ok_or_else(|| {
            CadJobError::Blocked("Accepted mechanical resolution is unavailable".into())
        })
    })
}

fn prepare_captured_case_with(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    include_pcb_reference: bool,
    resolve: impl FnOnce() -> Result<(Rc<MechanicalAssembly>, MechanicalConfiguration), CadJobError>,
) -> Result<PreparedCadSnapshot, CadJobError> {
    let (identity, captured, configured) = preparation_inputs(snapshot, scope)?;
    if !configured {
        return Err(CadJobError::Blocked(
            "mechanical case generation is disabled for this board".into(),
        ));
    }

    let (assembly, _) = resolve()?;
    if assembly.revision != identity.revision || assembly.case.revision != identity.revision {
        return Err(CadJobError::Stale(
            "core resolved another case revision".into(),
        ));
    }
    let errors = error_messages(&assembly.diagnostics);
    if !errors.is_empty() {
        return Err(CadJobError::Blocked(errors));
    }
    if assembly.generation_blocked {
        return Err(CadJobError::Blocked(
            "mechanical findings block case generation".into(),
        ));
    }
    let mut prepared = (*prepared_case_cached(snapshot, scope, &assembly)?).clone();
    if include_pcb_reference {
        let (document, effective_scene) = (&captured.0, &captured.1);
        let configuration = document.mechanical.as_ref().ok_or_else(|| {
            CadJobError::Blocked("mechanical export has no selected configuration".into())
        })?;
        let reference = assembly.pcb_reference.clone().unwrap_or_else(|| {
            let contours = effective_scene
                .board_contours
                .iter()
                .find(|entry| entry.board_id == scope.board_id)
                .map(|entry| entry.contours.clone())
                .unwrap_or_default();
            CaseIR {
                revision: identity.revision,
                contours,
                body: CaseBody {
                    id: "pcb-reference".into(),
                    name: "PCB reference — unpopulated".into(),
                    board_id: configuration.board_id.clone(),
                    kind: CaseKind::Plate,
                    thickness: configuration.pcb_thickness,
                    clearance: 0.0,
                    material_id: None,
                    z: Some(-configuration.pcb_thickness),
                    wall_height: None,
                    wall_thickness: None,
                    mounts: None,
                    cavity_corner_radius: None,
                    pcb_source: None,
                    gasket: None,
                    openings: None,
                    features: None,
                    ..CaseBody::default()
                },
            }
        });
        let pcb = CoreEngine::prepare_case(&CaseAssemblyIR {
            revision: identity.revision,
            bodies: vec![reference],
        })
        .map_err(CadJobError::Blocked)?;
        if pcb.revision != identity.revision {
            return Err(CadJobError::Stale(
                "PCB reference has another revision".into(),
            ));
        }
        prepared.bodies.extend(pcb.bodies);
    }
    validate_prepared(identity, prepared, Some((*assembly).clone()))
}

fn error_messages<'a>(findings: impl IntoIterator<Item = &'a Finding>) -> String {
    findings
        .into_iter()
        .filter(|finding| finding.severity == Severity::Error)
        .map(|finding| finding.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn validate_prepared(
    identity: CadSnapshotIdentity,
    prepared: PreparedCaseAssemblyIR,
    mechanical_assembly: Option<MechanicalAssembly>,
) -> Result<PreparedCadSnapshot, CadJobError> {
    if prepared.revision != identity.revision
        || prepared
            .bodies
            .iter()
            .any(|body| body.revision != identity.revision)
    {
        return Err(CadJobError::Stale(
            "prepared case does not match its captured revision".into(),
        ));
    }
    if prepared.bodies.is_empty() {
        return Err(CadJobError::Blocked(
            "the selected board has no case bodies".into(),
        ));
    }
    Ok(PreparedCadSnapshot {
        identity,
        prepared,
        mechanical_assembly,
    })
}

fn effective_case_inputs(
    document: &ProjectDoc,
    scene: &Arc<SceneDelta>,
    scope: &Scope,
) -> Result<(ProjectDoc, Arc<SceneDelta>), CadJobError> {
    let board = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)
        .ok_or_else(|| {
            CadJobError::Blocked("selected board is not in the captured document".into())
        })?;
    let selected_instance = match &scope.instance_id {
        None => None,
        Some(instance_id) => {
            let hardware = document
                .hardware
                .as_ref()
                .into_iter()
                .flat_map(|hardware| &hardware.instances);
            let instance = single(
                hardware.filter(|instance| instance.id == *instance_id),
                "selected physical board instance is missing or ambiguous",
            )?;
            if instance.board_id != scope.board_id {
                return Err(CadJobError::Stale(
                    "selected instance belongs to another board".into(),
                ));
            }
            Some(instance)
        }
    };

    let flipped = selected_instance.is_some_and(|instance| instance.flipped);

    // Core owns the effective-document projection: the fully defaulted configuration,
    // the physical-instance identity, flipped-instance part/reference mirroring and the
    // target board's mirrored contours. The host keeps only the scene transform and
    // target-contour mirroring that are not part of the document projection.
    let target = mechanical_target(scope);
    let (effective, target_contours) =
        boardstudio_core_mechanical::mechanical::inputs::effective_document_with_contours(
            document,
            &target,
            &scene.board_contours,
        )
        .map_err(CadJobError::Blocked)?;

    let mut effective_scene = Arc::clone(scene);
    if flipped {
        // The scene transform and contour mirroring are not part of the document
        // projection, so the host keeps them and mirrors the accepted scene's own
        // target-board contours in place. Core's `effective_document` returns the
        // same contours for its own resolver and clearance projection.
        // `Arc::make_mut` clones the accepted scene only when it is shared
        // (the common case); an already-unique scene mutates in place.
        let scene = Arc::make_mut(&mut effective_scene);
        let selected_parts = effective
            .boards
            .iter()
            .find(|b| b.id == scope.board_id)
            .unwrap_or(board)
            .part_ids
            .iter()
            .collect::<std::collections::HashSet<_>>();
        for transform in &mut scene.transforms {
            if selected_parts.contains(&transform.id) {
                transform.pose.at.x = -transform.pose.at.x;
                transform.pose.rotation = -transform.pose.rotation;
            }
        }
        for board_contours in &mut scene.board_contours {
            if board_contours.board_id == scope.board_id {
                for contour in &mut board_contours.contours {
                    for point in &mut contour.points {
                        point.x = -point.x;
                    }
                    contour.points.reverse();
                }
            }
        }
    }
    if effective.mechanical.is_some() && target_contours.iter().any(|contour| !contour.hole) {
        // Decide on the shared scene first: the common case (entry already
        // has outer contours) replaces nothing and must not pay the
        // `Arc::make_mut` clone of the accepted scene.
        let replace = match effective_scene
            .board_contours
            .iter()
            .find(|entry| entry.board_id == scope.board_id)
        {
            Some(entry) => !entry.contours.iter().any(|contour| !contour.hole),
            None => true,
        };
        if replace {
            let scene = Arc::make_mut(&mut effective_scene);
            match scene
                .board_contours
                .iter_mut()
                .find(|entry| entry.board_id == scope.board_id)
            {
                Some(entry) => entry.contours = target_contours,
                None => scene.board_contours.push(BoardContours {
                    board_id: scope.board_id.clone(),
                    contours: target_contours,
                }),
            }
        }
    }
    Ok((effective, effective_scene))
}

fn mechanical_target(scope: &Scope) -> boardstudio_core_mechanical::mechanical::MechanicalTarget {
    use boardstudio_core_mechanical::mechanical::MechanicalTarget;
    match &scope.instance_id {
        Some(instance_id) => MechanicalTarget::Instance {
            instance_id: instance_id.clone(),
        },
        None => MechanicalTarget::Board {
            board_id: scope.board_id.clone(),
        },
    }
}

/// Share effective settings and findings resolved against the accepted board contours.
pub fn effective_inputs_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<Rc<MechanicalInputs>, CadJobError> {
    check_scope_current(
        snapshot,
        scope,
        "case scene scope or accepted revision changed",
    )?;
    if let Some(hit) = try_effective_inputs_cached(snapshot, scope) {
        return Ok(hit);
    }
    // The target read performs its own physical-instance reflection.
    let value = Rc::new(
        boardstudio_core_mechanical::mechanical::effective_inputs(
            &snapshot.document,
            &snapshot.scene.board_contours,
            &mechanical_target(scope),
        )
        .map_err(CadJobError::Blocked)?,
    );
    if value.board_id != scope.board_id {
        return Err(CadJobError::Stale(
            "mechanical inputs resolved another board".into(),
        ));
    }
    store_effective_inputs(snapshot, scope, value.clone());
    Ok(value)
}

pub fn try_effective_inputs_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Option<Rc<MechanicalInputs>> {
    EFFECTIVE_INPUTS_CACHE
        .with(|cache| cache.borrow().get(snapshot, scope))
        .or_else(|| {
            RESOLVED_MECHANICAL_CACHE.with_borrow(|cache| {
                cache.iter().find_map(|entry| {
                    if entry.identity.matches(snapshot, scope) {
                        return entry.inputs.clone();
                    }
                    let (peer, inputs) = entry.counterpart_inputs.as_ref()?;
                    (peer.same_location(scope)
                        && entry.identity.matches(snapshot, &entry.identity.scope))
                    .then(|| inputs.clone())
                })
            })
        })
}

fn store_effective_inputs(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    inputs: Rc<MechanicalInputs>,
) {
    EFFECTIVE_INPUTS_CACHE.with_borrow_mut(|cache| {
        if cache.get(snapshot, scope).is_none() {
            cache.insert(snapshot, scope, inputs);
        }
    });
}

type PreparationInputs = (CadSnapshotIdentity, Rc<(ProjectDoc, Arc<SceneDelta>)>, bool);

fn preparation_inputs(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<PreparationInputs, CadJobError> {
    let document = &snapshot.document;
    if !revision_supported_by_cad_boundary(document.revision) {
        return Err(CadJobError::Blocked(
            "case revision exceeds the exact integer range of the existing CAD JavaScript boundary"
                .into(),
        ));
    }
    let captured = captured_case_inputs_cached(snapshot, scope)?;
    let (effective_document, effective_scene) = (&captured.0, &captured.1);
    // Core leaves the stack unset for a legacy board with saved authored bodies.
    let configured = effective_document
        .mechanical
        .as_ref()
        .is_some_and(|case| case.board_id == scope.board_id);
    if !boardstudio_model::case_readiness::case_preparation_ready(
        effective_document,
        effective_scene,
        &scope.board_id,
        configured,
    ) {
        return Err(CadJobError::Blocked(
            "selected board is not ready for case generation".into(),
        ));
    }
    Ok((
        CadSnapshotIdentity {
            token: snapshot.token.0,
            session_epoch: snapshot.session_epoch.0,
            document_id: effective_document.id.clone(),
            board_id: scope.board_id.clone(),
            instance_id: scope.instance_id.clone(),
            revision: document.revision,
        },
        captured,
        configured,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_model::model::{Board, SceneDelta};

    #[test]
    fn pcb_source_capture_keeps_original_reference_and_composes_physical_reflection_once() {
        let mut document = ProjectDoc::empty("source-doc", "PCB source");
        document.boards.push(
            serde_json::from_value(serde_json::json!({
                "id":"board", "name":"Board", "outlineIds":[],"partIds":[],"netIds":[],
                "thickness":1.6,"traces":[],"vias":[]
            }))
            .unwrap(),
        );
        document.assets.push(
            serde_json::from_value(serde_json::json!({
                "id":"raw", "name":"routed.kicad_pcb", "mediaType":"application/vnd.kicad.pcb",
                "sha256":"0".repeat(64)
            }))
            .unwrap(),
        );
        document.board_references.push(BoardReference {
            id: "reference".into(),
            board_id: "board".into(),
            asset_id: "raw".into(),
            enabled: true,
            pose: Pose2 {
                at: Vec2 { x: 100., y: 200. },
                rotation: 90.,
            },
            elevation: 3.,
            model_assets: Default::default(),
        });
        document.hardware = Some(
            serde_json::from_value(serde_json::json!({
                "topology":"unibody","transport":"none","boards":[],"instances":[{
                    "id":"right","name":"Right","boardId":"board","half":"right","role":"central",
                    "flipped":true,"controllerPartId":null,"mechanical":null
                }]
            }))
            .unwrap(),
        );
        let opened = CoreEngine::new()
            .open(document)
            .expect("source fixture must open");
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(1),
            document: std::sync::Arc::new(opened.document),
            scene: std::sync::Arc::new(opened.scene),
        };
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "source-doc".into(),
            board_id: "board".into(),
            instance_id: Some("right".into()),
        };
        let before = snapshot.document.clone();
        let captured = captured_pcb_source(&snapshot, &scope).unwrap().unwrap();
        assert!(captured.flipped);
        assert_eq!(
            captured.placement,
            Pose2 {
                at: Vec2 { x: -100., y: 200. },
                rotation: -90.
            }
        );
        assert_eq!(captured.reference.pose.at.x, 100.);
        assert_eq!(captured.reference.elevation, 3.);
        assert_eq!(captured.asset.id, "raw");
        assert_eq!(
            snapshot.document, before,
            "capture must not disable or mutate the source"
        );

        let mut invalid = snapshot.clone();
        std::sync::Arc::make_mut(&mut invalid.document)
            .board_references
            .push(BoardReference {
                id: "second-reference".into(),
                ..captured.reference.clone()
            });
        assert!(matches!(
            captured_pcb_source(&invalid, &scope),
            Err(CadJobError::Blocked(_))
        ));
        let mut invalid = snapshot.clone();
        std::sync::Arc::make_mut(&mut invalid.document)
            .assets
            .clear();
        assert!(matches!(
            captured_pcb_source(&invalid, &scope),
            Err(CadJobError::Blocked(_))
        ));
        let mut invalid = snapshot.clone();
        std::sync::Arc::make_mut(&mut invalid.scene).revision += 1;
        assert!(matches!(
            captured_pcb_source(&invalid, &scope),
            Err(CadJobError::Stale(_))
        ));
        let mut authored = snapshot;
        std::sync::Arc::make_mut(&mut authored.document)
            .board_references
            .clear();
        assert!(captured_pcb_source(&authored, &scope).unwrap().is_none());
    }

    #[test]
    fn scope_or_scene_revision_mismatch_is_rejected_before_core_work() {
        let mut document = ProjectDoc::empty("doc", "Fixture");
        document.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(2),
            document: std::sync::Arc::new(document),
            scene: std::sync::Arc::new(SceneDelta {
                revision: 1,
                transaction_id: String::new(),
                changed_ids: vec![],
                transforms: vec![],
                matrix_scenes: vec![],
                contours: vec![],
                board_contours: vec![],
                board_readiness: vec![],
                board_outline_scenes: vec![],
                module_scenes: vec![],
                finding_markers: vec![],
                findings: vec![],
                readiness: Readiness {
                    layout: false,
                    outline: false,
                    pcb: false,
                    case_ready: false,
                },
            }),
        };
        let scope = Scope {
            session_epoch: SessionEpoch(2),
            scope_epoch: 0,
            document_id: "other".into(),
            board_id: "board".into(),
            instance_id: None,
        };
        assert!(matches!(
            preparation_inputs(&snapshot, &scope),
            Err(CadJobError::Stale(_))
        ));
    }

    fn cache_fixture() -> (AcceptedSnapshot, Scope) {
        let mut document = ProjectDoc::empty("doc", "Fixture");
        document.boards.push(
            serde_json::from_value(serde_json::json!({
                "id": "board", "name": "Board", "outlineIds": [], "partIds": ["switch"],
                "netIds": [], "thickness": 1.6, "traces": [], "vias": []
            }))
            .unwrap(),
        );
        document.definitions.push(
            serde_json::from_value(serde_json::json!({
                "id": "switch-def", "name": "Switch", "kind": "switch", "pads": [],
                "courtyard": [
                    {"x": -8., "y": -8.}, {"x": 8., "y": -8.},
                    {"x": 8., "y": 8.}, {"x": -8., "y": 8.}
                ],
            }))
            .unwrap(),
        );
        document.parts.push(
            serde_json::from_value(serde_json::json!({
                "id": "switch", "definitionId": "switch-def", "reference": "SW1",
                "side": "front", "pose": {"at": {"x": 25., "y": 30.}, "rotation": 0.},
            }))
            .unwrap(),
        );
        let opened = CoreEngine::new()
            .open(document)
            .expect("live fixture must open");
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(1),
            document: std::sync::Arc::new(opened.document),
            scene: std::sync::Arc::new(opened.scene),
        };
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
        };
        (snapshot, scope)
    }

    #[test]
    fn live_clearance_snapshot_hits_only_the_exact_accepted_identity() {
        let (snapshot, scope) = cache_fixture();
        let first = live_clearance_snapshot_cached(&snapshot, &scope).unwrap();
        let again = live_clearance_snapshot_cached(&snapshot, &scope).unwrap();
        assert!(Rc::ptr_eq(&first, &again), "same identity reuses the build");

        let mut other_token = snapshot.clone();
        other_token.token = SnapshotToken(2);
        assert!(!Rc::ptr_eq(
            &first,
            &live_clearance_snapshot_cached(&other_token, &scope).unwrap()
        ));

        let mut other_revision = snapshot.clone();
        std::sync::Arc::make_mut(&mut other_revision.document).revision += 1;
        std::sync::Arc::make_mut(&mut other_revision.scene).revision += 1;
        assert!(!Rc::ptr_eq(
            &first,
            &live_clearance_snapshot_cached(&other_revision, &scope).unwrap()
        ));

        let mut same_location = scope.clone();
        same_location.scope_epoch = 1;
        assert!(
            Rc::ptr_eq(
                &first,
                &live_clearance_snapshot_cached(&snapshot, &same_location).unwrap()
            ),
            "same-location tab switch retains the warm build"
        );

        let mut new_epoch = scope.clone();
        new_epoch.session_epoch = SessionEpoch(2);
        assert!(
            matches!(
                live_clearance_snapshot_cached(&snapshot, &new_epoch),
                Err(CadJobError::Stale(_))
            ),
            "project change evicts the warm build"
        );

        let mut other_doc = snapshot.clone();
        other_doc.document = std::sync::Arc::new((*snapshot.document).clone());
        assert!(!Rc::ptr_eq(
            &first,
            &live_clearance_snapshot_cached(&other_doc, &scope).unwrap()
        ));

        let mut stale = scope.clone();
        stale.document_id = "other".into();
        assert!(matches!(
            live_clearance_snapshot_cached(&snapshot, &stale),
            Err(CadJobError::Stale(_))
        ));
    }

    #[test]
    fn effective_inputs_and_resolved_peek_follow_the_accepted_identity() {
        let (snapshot, scope) = cache_fixture();
        assert!(try_resolved_mechanical_cached(&snapshot, &scope).is_none());
        let inputs = effective_inputs_cached(&snapshot, &scope).unwrap();
        assert!(Rc::ptr_eq(
            &inputs,
            &effective_inputs_cached(&snapshot, &scope).unwrap()
        ));
        assert!(try_resolved_mechanical_cached(&snapshot, &scope).is_none());

        let (assembly, configuration) = resolved_mechanical_cached(&snapshot, &scope).unwrap();
        let (peeked, peeked_configuration) =
            try_resolved_mechanical_cached(&snapshot, &scope).unwrap();
        assert!(Rc::ptr_eq(&assembly, &peeked));
        assert_eq!(configuration, peeked_configuration);

        let mut new_token = snapshot.clone();
        new_token.token = SnapshotToken(2);
        let mut new_revision = snapshot.clone();
        Arc::make_mut(&mut new_revision.document).revision += 1;
        Arc::make_mut(&mut new_revision.scene).revision += 1;
        let mut new_document = snapshot.clone();
        new_document.document = Arc::new((*snapshot.document).clone());
        let new_scope = Scope {
            scope_epoch: 1,
            ..scope.clone()
        };
        for (snapshot, scope) in [
            (&new_token, &scope),
            (&new_revision, &scope),
            (&new_document, &scope),
        ] {
            assert!(try_resolved_mechanical_cached(snapshot, scope).is_none());
            assert!(!Rc::ptr_eq(
                &inputs,
                &effective_inputs_cached(snapshot, scope).unwrap()
            ));
        }
        // Same-location scope bumps retain the warm resolution; only a new
        // project (session epoch) evicts.
        let (retained, _) = try_resolved_mechanical_cached(&snapshot, &new_scope)
            .expect("same-location tab switch retains the warm resolution");
        assert!(Rc::ptr_eq(&assembly, &retained));
        assert!(Rc::ptr_eq(
            &inputs,
            &effective_inputs_cached(&snapshot, &new_scope).unwrap()
        ));
        let mut new_epoch = scope.clone();
        new_epoch.session_epoch = SessionEpoch(2);
        assert!(try_resolved_mechanical_cached(&snapshot, &new_epoch).is_none());
        let mut stale = snapshot.clone();
        Arc::make_mut(&mut stale.scene).revision += 1;
        assert!(matches!(
            effective_inputs_cached(&stale, &scope),
            Err(CadJobError::Stale(_))
        ));
        assert!(try_resolved_mechanical_cached(&stale, &scope).is_none());
    }

    #[test]
    fn prepared_case_cache_reuses_exact_identity_and_isolates_pcb_reference() {
        let (snapshot, scope) = cache_fixture();
        let (assembly, _) = resolved_mechanical_cached(&snapshot, &scope).unwrap();
        let carried = carried_preparation(&snapshot, &scope).upgrade().unwrap();
        let keep = BTreeSet::from(["plate"]);
        assert!(prepared_case_bodies_cached(&snapshot, &scope, &keep).is_none());

        // The same revision and snapshot key cannot admit a different assembly.
        let mut foreign = (*assembly).clone();
        foreign.case.bodies[0].body.id = "foreign-body".into();
        let uncached = prepared_case_cached(&snapshot, &scope, &foreign).unwrap();
        assert_eq!(uncached.bodies[0].body.id, "foreign-body");
        assert!(prepared_case_bodies_cached(&snapshot, &scope, &keep).is_none());

        let mut stale = snapshot.clone();
        Arc::make_mut(&mut stale.scene).revision += 1;
        assert!(matches!(
            prepare_captured_case(&stale, &scope, false),
            Err(CadJobError::Stale(_))
        ));

        let capture = prepare_captured_case(&snapshot, &scope, false).unwrap();
        let first = prepared_case_cached(&snapshot, &scope, &assembly).unwrap();
        assert!(Rc::ptr_eq(&first, &carried));
        assert_eq!(
            prepared_case_cached(&snapshot, &scope, &foreign)
                .unwrap()
                .bodies[0]
                .body
                .id,
            "foreign-body"
        );
        let reference = CoreEngine::prepare_case(&assembly.case).unwrap();
        assert_eq!(wire(&capture.prepared), wire(&reference));
        let (effective, scene) = captured_case_inputs(&snapshot, &scope).unwrap();
        let before = CoreEngine::resolve_mechanical(&effective, &scene.board_contours[0].contours);
        assert_eq!(wire(&capture.mechanical_assembly.unwrap()), wire(&before));

        let mut subset = assembly.case.clone();
        subset
            .bodies
            .retain(|entry| keep.contains(entry.body.id.as_str()));
        assert_eq!(
            wire(&prepared_case_bodies_cached(&snapshot, &scope, &keep).unwrap()),
            wire(&CoreEngine::prepare_case(&subset).unwrap()),
        );

        let with_pcb = prepare_captured_case(&snapshot, &scope, true).unwrap();
        assert_eq!(with_pcb.prepared.bodies.len(), first.bodies.len() + 1);
        assert_eq!(
            with_pcb.prepared.bodies.last().unwrap().body.id,
            "pcb-reference"
        );
        assert_eq!(
            wire(&with_pcb.prepared.bodies[..first.bodies.len()]),
            wire(&first.bodies)
        );
        let reference_only = CoreEngine::prepare_case(&CaseAssemblyIR {
            revision: snapshot.document.revision,
            bodies: vec![assembly.pcb_reference.clone().unwrap()],
        })
        .unwrap();
        assert_eq!(
            wire(&with_pcb.prepared.bodies[first.bodies.len()..]),
            wire(&reference_only.bodies)
        );
        assert!(Rc::ptr_eq(
            &first,
            &prepared_case_cached(&snapshot, &scope, &assembly).unwrap()
        ));

        let mut other_token = snapshot.clone();
        other_token.token = SnapshotToken(2);
        assert!(prepared_case_bodies_cached(&other_token, &scope, &keep).is_none());
        assert!(!Rc::ptr_eq(
            &first,
            &prepared_case_cached(&other_token, &scope, &assembly).unwrap()
        ));
        let (other_assembly, _) = resolved_mechanical_cached(&other_token, &scope).unwrap();
        assert!(!Rc::ptr_eq(
            &first,
            &prepared_case_cached(&other_token, &scope, &other_assembly).unwrap()
        ));

        let mut other_doc = snapshot.clone();
        other_doc.document = std::sync::Arc::new((*snapshot.document).clone());
        let (doc_assembly, _) = resolved_mechanical_cached(&other_doc, &scope).unwrap();
        assert!(!Rc::ptr_eq(
            &first,
            &prepared_case_cached(&other_doc, &scope, &doc_assembly).unwrap()
        ));
    }

    #[test]
    fn closure_proposals_follow_accepted_project_lifetime() {
        clear_captured_case_caches();
        let (mut snapshot, mut scope) = cache_fixture();
        let resolve = |snapshot: &AcceptedSnapshot, scope: &Scope| {
            let (assembly, _) = resolved_mechanical_cached(snapshot, scope).unwrap();
            CLOSURE_PROPOSALS.with(|cache| {
                let cache = cache.borrow();
                let owner = cache.as_ref().unwrap();
                assert_eq!(owner.document_id, scope.document_id);
                assert_eq!(owner.session_epoch, scope.session_epoch);
            });
            assembly
        };
        let before = resolve(&snapshot, &scope);
        snapshot.session_epoch.0 += 1;
        scope.session_epoch = snapshot.session_epoch;
        let reopened = resolve(&snapshot, &scope);
        assert_eq!(wire(&*before), wire(&*reopened));

        Arc::make_mut(&mut snapshot.document).id = "other-project".into();
        scope.document_id = snapshot.document.id.clone();
        let other = resolve(&snapshot, &scope);
        assert_eq!(wire(&*reopened), wire(&*other));

        clear_captured_case_caches();
        CLOSURE_PROPOSALS.with(|cache| assert!(cache.borrow().is_none()));
    }

    #[test]
    fn carried_preparation_follows_physical_scope_and_cache_eviction() {
        let (mut snapshot, board_scope) = cache_fixture();
        Arc::make_mut(&mut snapshot.document).hardware = Some(serde_json::from_value(serde_json::json!({
            "instances": [{"id":"right", "name":"Right", "boardId":"board", "half":"right", "role":"central", "flipped":true}]
        })).unwrap());
        let instance_scope = Scope {
            instance_id: Some("right".into()),
            scope_epoch: 1,
            ..board_scope.clone()
        };
        let (board, _) = resolved_mechanical_cached(&snapshot, &board_scope).unwrap();
        let board_carried = carried_preparation(&snapshot, &board_scope);
        let (instance, _) = resolved_mechanical_cached(&snapshot, &instance_scope).unwrap();
        let instance_carried = carried_preparation(&snapshot, &instance_scope);
        assert!(!Rc::ptr_eq(&board, &instance));
        assert!(!std::rc::Weak::ptr_eq(&board_carried, &instance_carried));
        let flipped = prepare_captured_case(&snapshot, &instance_scope, false).unwrap();
        assert_eq!(flipped.identity.instance_id.as_deref(), Some("right"));
        assert_eq!(
            wire(&flipped.prepared),
            wire(&CoreEngine::prepare_case(&instance.case).unwrap())
        );
        assert_ne!(
            wire(&flipped.prepared),
            wire(&CoreEngine::prepare_case(&board.case).unwrap())
        );

        let return_scope = Scope {
            scope_epoch: 2,
            ..board_scope.clone()
        };
        let board_again = carried_preparation(&snapshot, &return_scope);
        assert!(std::rc::Weak::ptr_eq(&board_carried, &board_again));
        assert!(
            prepared_case_bodies_cached(&snapshot, &return_scope, &BTreeSet::from(["plate"]))
                .is_none()
        );

        // Keep the accepted document and both assemblies alive. The oldest
        // cached preparation must still be released when the entry is evicted.
        for token in 2..=4 {
            let mut another = snapshot.clone();
            another.token = SnapshotToken(token);
            resolved_mechanical_cached(&another, &board_scope).unwrap();
        }
        assert!(board_carried.upgrade().is_none());
        assert!(instance_carried.upgrade().is_some());
        clear_captured_case_caches();
        assert!(instance_carried.upgrade().is_none());
    }

    fn carried_preparation(
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
    ) -> std::rc::Weak<PreparedCaseAssemblyIR> {
        RESOLVED_MECHANICAL_CACHE.with(|cache| {
            let cache = cache.borrow();
            let entry = cache
                .iter()
                .find(|entry| entry.identity.matches(snapshot, scope))
                .unwrap();
            let CasePreparation::AwaitingFullRequest(Some(Ok(carried))) = &entry.preparation else {
                panic!("expected unclaimed preparation");
            };
            Rc::downgrade(carried)
        })
    }

    fn wire(value: &(impl serde::Serialize + ?Sized)) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }
}

#[cfg(test)]
mod behavior_tests;
#[cfg(test)]
mod outline_projection_tests;
