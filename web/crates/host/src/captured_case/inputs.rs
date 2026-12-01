use super::cache::{CAPTURED_CASE_CACHE, EFFECTIVE_INPUTS_CACHE, RESOLVED_MECHANICAL_CACHE};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_core_mechanical::mechanical::MechanicalInputs;
use boardstudio_model::model::*;
use boardstudio_web_worker_host::cad_jobs::CadJobError;
use std::rc::Rc;
use std::sync::Arc;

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
pub(super) fn check_scope_current(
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
pub(super) fn captured_case_inputs(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<(ProjectDoc, SceneDelta), CadJobError> {
    captured_case_inputs_cached(snapshot, scope).map(|entry| (entry.0.clone(), (*entry.1).clone()))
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

pub(super) fn mechanical_target(
    scope: &Scope,
) -> boardstudio_core_mechanical::mechanical::MechanicalTarget {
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
