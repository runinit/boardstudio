//! Request dispatch: commit handling and landed/failed feedback.
use super::*;
use crate::mechanical_pair::reviewed_fingerprint;
use boardstudio_core_mechanical::mechanical::change::PairChange;

/// The panel's request handler, reporting each outcome as feedback while the
/// request's scope is still live.
pub(super) fn use_settings_request(
    runtime: &Rc<Runtime>,
    hole: Signal<Option<Rc<PartDefinition>>>,
    mut feedback: Signal<Rc<[MechanicalSettingsFeedback]>>,
) -> EventHandler<MechanicalSettingsRequest> {
    let commit: ScopedCommit = use_scoped_commit(runtime.clone());
    // Stable across renders: `commit`, `hole` and `feedback` are hook-owned
    // handles, and the body re-reads live runtime state per request.
    use_callback({
        let runtime = runtime.clone();
        move |request: MechanicalSettingsRequest| {
            let (state, message) = match dispatch_request(&runtime, &commit, hole, &request) {
                Ok(_) => (MechanicalSettingsFeedbackState::Landed, None),
                Err(message) => (MechanicalSettingsFeedbackState::Failed, Some(message)),
            };
            if runtime.scope().as_ref() == Some(&request.identity.scope) {
                feedback.set(Rc::from([MechanicalSettingsFeedback {
                    request_id: request.request_id,
                    field_id: request.field_id,
                    state,
                    message,
                }]));
            }
        }
    })
}

/// Run one request against the live accepted snapshot: closure initialization
/// syncs PCB mount requirements; every other patch commits its planned resolver.
fn dispatch_request(
    runtime: &Rc<Runtime>,
    commit: &ScopedCommit,
    hole: Signal<Option<Rc<PartDefinition>>>,
    request: &MechanicalSettingsRequest,
) -> Result<(), String> {
    if let MechanicalSettingsEdit::Sequence(patches) = &request.edit
        && patches.is_empty()
    {
        return Ok(());
    }
    dispatch_single_request(runtime, commit, hole, request)
}

fn dispatch_single_request(
    runtime: &Rc<Runtime>,
    commit: &ScopedCommit,
    hole: Signal<Option<Rc<PartDefinition>>>,
    request: &MechanicalSettingsRequest,
) -> Result<(), String> {
    let field = Some(request.field_id.as_str());
    // Read-only projection: clone only the accepted snapshot,
    // not the whole `ReadModel`.
    let accepted = runtime
        .with_model(|model| model.accepted.clone())
        .ok_or("No accepted keyboard.")?;
    if matches!(
        request.edit,
        MechanicalSettingsEdit::Change(MechanicalSettingsPatch::InitializeClosures)
    ) {
        if !request.identity.matches_snapshot(&accepted) {
            return Err("The keyboard changed; review the settings and try again.".into());
        }
        let hole_def = hole
            .peek()
            .clone()
            .ok_or("Mounting-hole catalogue definition is not loaded yet.")?;
        runtime
            .sync_pcb_mount_requirements(
                request.identity.scope.clone(),
                accepted.token,
                accepted.document.revision,
                (*hole_def).clone(),
            )
            .map(|_| ())?;
        return Ok(());
    }
    let resolver = plan_patch(request, hole.peek().clone(), &accepted)?;
    let scoped = request.identity.clone();
    let scope = request.identity.scope.clone();
    let (live, stale) = if is_reviewed_link(&request.edit) {
        // Reviewed link/mirror actions stay admitted across unrelated
        // edits: document-scoped commit, fingerprint already checked.
        (
            LiveOwner::document(Some(&scope)),
            "The Case scope changed since this pair action was submitted; review it again.",
        )
    } else {
        (
            LiveOwner::snapshot(Some(&scope)),
            "The keyboard changed; review the settings and try again.",
        )
    };
    commit
        .commit_or_report(&scoped, live, stale, "mechanical-settings", field, || {
            resolver
        })
        .map(|_| ())
}

/// Whether `edit` is a reviewed link/mirror pair action: admitted by its
/// reviewed fingerprint across unrelated edits instead of the snapshot.
fn is_reviewed_link(edit: &MechanicalSettingsEdit) -> bool {
    let change = match edit {
        MechanicalSettingsEdit::Change(change) => change,
        MechanicalSettingsEdit::Sequence(_) => return false,
        MechanicalSettingsEdit::Reviewed { change, .. } => change,
    };
    matches!(
        change,
        MechanicalSettingsPatch::Pair(
            PairChange::RejoinFeatureMember { .. } | PairChange::Link { .. }
        )
    )
}

/// Validate the request against the accepted snapshot and plan its resolver.
/// Reviewed link/mirror pair actions admit their reviewed fingerprint across
/// unrelated edits; every other patch requires the exact snapshot the panel was
/// projected from, checked via [`ScopedOwner::matches_snapshot`].
pub(in crate::mechanical_settings) fn plan_patch(
    request: &MechanicalSettingsRequest,
    hole: Option<Rc<PartDefinition>>,
    accepted: &AcceptedSnapshot,
) -> Result<EditResolver, String> {
    let identity = &request.identity;
    if let MechanicalSettingsEdit::Sequence(patches) = &request.edit {
        if !identity.matches_snapshot(accepted) {
            return Err("The keyboard changed; review the settings and try again.".into());
        }
        let (target, owner) = match &identity.scope.instance_id {
            Some(id) => (
                MechanicalTarget::Instance {
                    instance_id: id.clone(),
                },
                id.clone(),
            ),
            None => (
                MechanicalTarget::Board {
                    board_id: identity.scope.board_id.clone(),
                },
                identity.scope.board_id.clone(),
            ),
        };
        let edits: Vec<MechanicalEdit> = patches
            .iter()
            .map(|change| MechanicalEdit {
                target: target.clone(),
                change: change.clone(),
                mounting_hole: requires_projection(change)
                    .then(|| hole.clone())
                    .flatten()
                    .map(|definition| Box::new((*definition).clone())),
            })
            .collect();
        let expected_revision = identity.revision;
        let resolver =
            EditResolver::new("mechanical-settings", move |accepted: &AcceptedSnapshot| {
                match boardstudio_core_mechanical::mechanical::edit::preview_edits(
                    &accepted.document,
                    &accepted.scene.board_contours,
                    expected_revision,
                    &edits,
                ) {
                    Ok(preview) if preview.disposition == MechanicalEditDisposition::Unchanged => {
                        return Resolution::Unchanged;
                    }
                    Ok(preview) if preview.disposition == MechanicalEditDisposition::Retire => {
                        return Resolution::Retire(
                            "The mechanical target is no longer available.".into(),
                        );
                    }
                    Ok(_) | Err(_) => {}
                }
                Resolution::submit(
                    vec![owner.clone()],
                    EditOperation::ApplyMechanicalEdits {
                        edits: edits.clone(),
                    },
                )
            });
        return Ok(resolver);
    }
    let (change, review) = match &request.edit {
        MechanicalSettingsEdit::Change(change) => (change, None),
        MechanicalSettingsEdit::Sequence(_) => unreachable!("handled above"),
        MechanicalSettingsEdit::Reviewed {
            change,
            fingerprint,
        } => (change, Some(fingerprint)),
    };
    if is_reviewed_link(&request.edit) {
        let current =
            reviewed_fingerprint(&accepted.document, &accepted.scene.board_contours, change)?;
        if review != Some(&current) {
            return Err(
                "The reviewed inputs changed since this pair action was submitted; review it again."
                    .into(),
            );
        }
    } else if !identity.matches_snapshot(accepted) {
        return Err("The keyboard changed; review the settings and try again.".into());
    }
    let (target, owner) = match &identity.scope.instance_id {
        Some(id) => (
            MechanicalTarget::Instance {
                instance_id: id.clone(),
            },
            id.clone(),
        ),
        None => (
            MechanicalTarget::Board {
                board_id: identity.scope.board_id.clone(),
            },
            identity.scope.board_id.clone(),
        ),
    };
    // The mounting-hole template travels only with edits Core projects into
    // generated PCB holes. Ordinary settings edits carry `None` so they can
    // never adopt holes as a side effect; adoption runs through closure
    // actions and `Runtime::sync_pcb_mount_requirements`.
    let mounting_hole = requires_projection(change)
        .then_some(hole)
        .flatten()
        .map(|definition| Box::new((*definition).clone()));
    let edit = MechanicalEdit {
        target,
        change: change.clone(),
        mounting_hole,
    };
    let resolver = EditResolver::new("mechanical-settings", move |accepted: &AcceptedSnapshot| {
        match evaluate_edit(&accepted.document, &accepted.scene.board_contours, &edit) {
            Ok(MechanicalEditDisposition::Unchanged) => return Resolution::Unchanged,
            Ok(MechanicalEditDisposition::Retire) => {
                return Resolution::Retire("The mechanical target is no longer available.".into());
            }
            // A malformed value stays a Core edit error: submitting lets Core report it.
            Ok(MechanicalEditDisposition::Changed) | Err(_) => {}
        }
        Resolution::submit(
            vec![owner.clone()],
            EditOperation::ApplyMechanicalEdit {
                edit: Box::new(edit.clone()),
            },
        )
    });
    Ok(resolver)
}
