use super::cache::{CasePreparation, RESOLVED_MECHANICAL_CACHE};
use super::inputs::captured_case_inputs_cached;
use super::{resolved_mechanical_cached, try_resolved_mechanical_cached};
use boardstudio_application::{AcceptedSnapshot, CoreEngine, Scope};
use boardstudio_model::model::*;
use boardstudio_web_worker_host::cad_jobs::{
    CadJobError, CadSnapshotIdentity, PreparedCadSnapshot, revision_supported_by_cad_boundary,
};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

pub(super) fn prepared_case_cached(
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
