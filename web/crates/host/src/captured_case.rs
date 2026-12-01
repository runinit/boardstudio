//! Case geometry and CAD preparation from the page's accepted snapshot.

mod cache;
mod inputs;
mod prepare;

pub use cache::clear_captured_case_caches;
pub use inputs::{
    CapturedPcbSource, captured_case_document, captured_case_inputs_cached, captured_case_scene,
    captured_pcb_source, effective_inputs_cached, try_effective_inputs_cached,
};
pub use prepare::{
    prepare_captured_case, prepare_captured_case_cached, prepared_case_bodies_cached,
};

use boardstudio_application::{AcceptedSnapshot, Scope};
#[cfg(test)]
use boardstudio_application::{CoreEngine, SessionEpoch, SnapshotToken};
use boardstudio_core_mechanical::mechanical::{ClosureProposalCache, LiveClearanceSnapshot};
use boardstudio_model::model::*;
use boardstudio_web_worker_host::accepted_mechanical::{MechanicalRequest, MechanicalResolution};
use boardstudio_web_worker_host::cad_jobs::CadJobError;
use cache::{
    CLOSURE_PROPOSALS, CacheIdentity, CasePreparation, LIVE_CLEARANCE_CACHE,
    ProjectClosureProposals, RESOLVED_MECHANICAL_CACHE, ResolvedMechanicalCacheEntry,
};
#[cfg(test)]
use inputs::captured_case_inputs;
use inputs::{check_scope_current, mechanical_target};
#[cfg(test)]
use prepare::{error_messages, preparation_inputs};
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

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

#[cfg(test)]
mod behavior_tests;
#[cfg(test)]
mod outline_projection_tests;
#[cfg(test)]
mod tests;
