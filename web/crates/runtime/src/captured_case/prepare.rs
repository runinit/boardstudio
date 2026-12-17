use super::cache::{
    CLOSURE_PROPOSALS, CasePreparation, ProjectClosureProposals, RESOLVED_MECHANICAL_CACHE,
    ResolvedMechanicalCacheEntry, SnapshotCacheKey,
};
use super::inputs::{captured_case_inputs_cached, check_scope_current, mechanical_target};
use boardstudio_application::{AcceptedSnapshot, CoreEngine, Scope};
use boardstudio_core_kernel::case::grouped_extrude_ops;
use boardstudio_core_mechanical::mechanical::ClosureProposalCache;
use boardstudio_model::model::*;
use boardstudio_web_host::accepted_mechanical::{
    MechanicalRequest, MechanicalResolution, preview_packet,
};
use boardstudio_web_host::cad_jobs::{
    CadBodyMesh, CadJobError, CadSnapshotIdentity, PreparedCadSnapshot,
    revision_supported_by_cad_boundary,
};
use std::borrow::Cow;
use std::collections::BTreeSet;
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

/// Tier 1 meshes the mechanical worker delivered for this accepted identity.
pub fn try_preview_bodies_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Option<Rc<[CadBodyMesh]>> {
    RESOLVED_MECHANICAL_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|entry| entry.identity.matches(snapshot, scope))
            .and_then(|entry| entry.preview_bodies.clone())
    })
}

/// Keep the worker's Tier 1 preview packet with the resolution it was meshed
/// from. An empty packet means the worker could not mesh the case.
pub fn publish_preview_packet(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    packet: &[u8],
) -> Result<(), String> {
    if packet.is_empty() {
        return Ok(());
    }
    let bodies: Rc<[CadBodyMesh]> = preview_packet::decode(packet)?.into();
    RESOLVED_MECHANICAL_CACHE.with(|cache| {
        if let Some(entry) = cache
            .borrow_mut()
            .iter_mut()
            .find(|entry| entry.identity.matches(snapshot, scope))
        {
            entry.preview_bodies = Some(bodies);
        }
    });
    Ok(())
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
    if resolution.assembly.revision != revision || resolution.assembly.case.revision != revision {
        return Err(CadJobError::Stale(
            "worker resolved another mechanical revision".into(),
        ));
    }
    if let Some(error) = &resolution.preview_error {
        crate::platform::warn(&format!("Case preview unavailable: {error}"));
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
    RESOLVED_MECHANICAL_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|entry| entry.identity.is_alive());
        if cache.len() >= 4 {
            cache.pop_front();
        }
        cache.push_back(ResolvedMechanicalCacheEntry {
            identity: SnapshotCacheKey::new(snapshot, scope),
            assembly: assembly.clone(),
            configuration: configuration.clone(),
            preparation: resolution
                .prepared
                .map_or(CasePreparation::AwaitingFullRequest, |prepared| {
                    CasePreparation::Resolved(Rc::new(prepared))
                }),
            inputs,
            counterpart_inputs,
            preview_bodies: None,
        });
    });
    Ok((assembly, configuration))
}

pub(super) fn prepared_case_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    assembly: &MechanicalAssembly,
) -> Result<Rc<PreparedCaseAssemblyIR>, CadJobError> {
    RESOLVED_MECHANICAL_CACHE
        .with(|cache| {
            let mut cache = cache.borrow_mut();
            let Some(entry) = cache.iter_mut().find(|entry| {
                entry.identity.matches(snapshot, scope)
                    && std::ptr::eq(entry.assembly.as_ref(), assembly)
            }) else {
                return CoreEngine::prepare_case(&assembly.case).map(Rc::new);
            };
            let prepared = match &entry.preparation {
                CasePreparation::Requested(prepared) => return prepared.clone(),
                CasePreparation::Resolved(prepared) => Ok(prepared.clone()),
                CasePreparation::AwaitingFullRequest => {
                    CoreEngine::prepare_case(&assembly.case).map(Rc::new)
                }
            };
            entry.preparation = CasePreparation::Requested(prepared.clone());
            prepared
        })
        .map_err(CadJobError::Blocked)
}

/// Reuse the cached full-assembly prepared CAD for single-process JLC exports,
/// filtered to `keep` body ids. Reads only the runtime cache (populated by Case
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
        let reference = match assembly.pcb_reference.clone() {
            Some(reference) => reference,
            None => nominal_pcb_reference(
                identity.revision,
                configuration,
                effective_scene
                    .board_contours
                    .iter()
                    .find(|entry| entry.board_id == scope.board_id)
                    .map(|entry| entry.contours.clone())
                    .unwrap_or_default(),
            )
            .map_err(CadJobError::Blocked)?,
        };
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

/// The unpopulated PCB as a flat plate, for boards whose assembly resolves
/// without a reference body.
fn nominal_pcb_reference(
    revision: u64,
    configuration: &MechanicalConfiguration,
    contours: Vec<Contour>,
) -> Result<CaseIR, String> {
    let thickness = configuration.pcb_thickness;
    let ops: Vec<BodyOp> =
        grouped_extrude_ops(&contours, "pcb-reference", "plate", -thickness, 0.0)?;
    Ok(CaseIR {
        revision,
        contours,
        body: CaseBody {
            id: "pcb-reference".into(),
            name: "PCB reference — unpopulated".into(),
            board_id: configuration.board_id.clone(),
            role: BodyRole::Plate,
            allow_multi_shell: ops.len() > 1,
            ops,
            thickness,
            z: Some(-thickness),
            ..CaseBody::default()
        },
    })
}

pub(super) fn error_messages<'a>(findings: impl IntoIterator<Item = &'a Finding>) -> String {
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

type PreparationInputs = (CadSnapshotIdentity, Rc<(ProjectDoc, Arc<SceneDelta>)>, bool);

pub(super) fn preparation_inputs(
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
    // Core leaves the stack unset for a legacy board with saved authored bodies,
    // so readiness checks whether `mechanical` is configured for this board.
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

    #[test]
    fn nominal_pcb_reference_extrudes_each_board_island_with_its_cutouts() {
        let square = |x: f64, size: f64, hole| Contour {
            points: [(x, 0.0), (x + size, 0.0), (x + size, size), (x, size)]
                .map(|(x, y)| Vec2 { x, y })
                .to_vec(),
            hole,
        };
        let mut cutout = square(2.0, 2.0, true);
        for point in &mut cutout.points {
            point.y += 2.0;
        }
        let configuration = crate::test_support::default_mech_config("board");
        let reference = nominal_pcb_reference(
            3,
            &configuration,
            vec![square(0.0, 10.0, false), square(20.0, 10.0, false), cutout],
        )
        .unwrap();
        assert!(reference.body.allow_multi_shell);
        let holes: Vec<_> = reference
            .body
            .ops
            .iter()
            .map(|op| match op {
                BodyOp::Extrude {
                    holes,
                    z_min,
                    z_max,
                    ..
                } => {
                    assert_eq!((*z_min, *z_max), (-configuration.pcb_thickness, 0.0));
                    holes.len()
                }
                other => panic!("unexpected op {other:?}"),
            })
            .collect();
        assert_eq!(holes, [1, 0]);
        let prepared = CoreEngine::prepare_case(&CaseAssemblyIR {
            revision: 3,
            bodies: vec![reference],
        })
        .unwrap();
        assert!(prepared.bodies[0].regions.is_empty());
    }
}
