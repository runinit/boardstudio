//! Private owner for Keycaps finding navigation effects.
use boardstudio_application::{Scope, SessionEpoch, SnapshotToken};
use boardstudio_model::model::ProjectDoc;
use boardstudio_web_ui_model::finding_navigation;
pub use boardstudio_web_ui_model::finding_navigation::{
    CameraFit, Destination, DestinationFitGeometry, FitAction, LiveNavigationOwner,
    NavigationOwner, PendingLayoutFit, active_case_destination, destination_camera_fit,
    finish_destination_fit, navigation_owner_is_current, owner_for_request, queue_owner_focus,
    use_navigation_lifetime, use_pending_layout_fit,
};
use boardstudio_web_ui_model::{ScopedOwner, Workspace, tree::TreeContext};

#[derive(Clone, Debug, PartialEq)]
pub struct RouteEffects {
    pub destination: Destination,
    pub scope: Scope,
    pub generation: u64,
    pub finding_message: String,
    pub close_objects: bool,
    pub open_inspector: bool,
    pub pin_inspector: bool,
    pub fit_after_layout: bool,
    pub focus_inspector_now: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcceptedNavigationSource {
    pub scope: Scope,
    pub session_epoch: SessionEpoch,
    pub token: SnapshotToken,
    pub revision: u64,
    pub active_board_id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AdmittedNavigation {
    pub target: finding_navigation::FindingNavigationTarget,
    pub effects: RouteEffects,
    pub owner: NavigationOwner,
}

pub fn focused_finding_for_admitted_route(
    request: &finding_navigation::FindingNavigationRequest,
    admitted: &AdmittedNavigation,
) -> Option<super::keycaps_finding_marker::FocusedFinding> {
    matches!(&admitted.owner.destination, Destination::Layout(_)).then(|| {
        super::keycaps_finding_marker::FocusedFinding {
            scope: request.source.scope.clone(),
            token: request.source.token,
            revision: request.source.revision,
            finding_id: request.finding.id.clone(),
            navigation_id: 0,
        }
    })
}

pub struct NavigationAdmission<'a> {
    pub current_workspace: Workspace,
    pub owner: OwnerIdentity<'a>,
    pub live_scope: Option<&'a Scope>,
    pub live_generation: u64,
    pub accepted: &'a AcceptedNavigationSource,
    pub fit_state: &'a finding_navigation::KeycapsFitState,
    pub document: &'a ProjectDoc,
    pub live_mechanical_layers: Option<&'a [String]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RouteAction {
    SetWorkspace(Workspace),
    SelectTree { scope: Scope, context: TreeContext },
    SelectCaseLayer { scope: Scope, layer_id: String },
    SelectCaseBody { scope: Scope, body_id: String },
    CloseObjects,
    OpenInspector,
    PinInspector,
    QueueLayoutFit(Box<PendingLayoutFit>),
    Report(String),
    FocusInspector,
}

#[derive(Clone, Copy)]
pub struct OwnerIdentity<'a> {
    pub scope: &'a Scope,
    pub generation: u64,
}

pub fn request_owner_is_current(
    workspace: Workspace,
    owner: OwnerIdentity<'_>,
    live_scope: Option<&Scope>,
    live_generation: u64,
    request_scope: &Scope,
) -> bool {
    ScopedOwner::new(owner.scope.clone(), SnapshotToken(0), 0)
        .with_scope_generation(owner.generation)
        .with_workspace(Workspace::Keycaps)
        .matches_lineage(live_scope, Some(live_generation), Some(workspace))
        && request_scope == owner.scope
}

pub fn route_effects(
    request: &finding_navigation::FindingNavigationRequest,
    target: &finding_navigation::FindingNavigationTarget,
    part_context: Option<TreeContext>,
    generation: u64,
) -> Option<RouteEffects> {
    if request.target != *target {
        return None;
    }
    use finding_navigation::FindingNavigationTarget as T;
    let (destination, fit_after_layout, pin_inspector) = match target {
        T::MechanicalLayer { layer_id, .. } => {
            (Destination::CaseLayer(layer_id.clone()), false, false)
        }
        T::Body { body_id, .. } => (Destination::CaseBody(body_id.clone()), false, true),
        T::Part { .. } => (Destination::Layout(part_context?), true, true),
        T::Matrix { matrix_id, .. } => (
            Destination::Layout(TreeContext::Matrix {
                matrix_id: matrix_id.clone(),
            }),
            true,
            true,
        ),
        T::Outline { board_id } | T::Board { board_id } => (
            Destination::Layout(TreeContext::Outline {
                board_id: board_id.clone(),
            }),
            true,
            true,
        ),
    };
    Some(RouteEffects {
        destination,
        scope: request.source.scope.clone(),
        generation,
        finding_message: request.finding.message.clone(),
        close_objects: true,
        open_inspector: true,
        pin_inspector,
        fit_after_layout,
        focus_inspector_now: !fit_after_layout,
    })
}

pub fn admit_accepted_request(
    request: &finding_navigation::FindingNavigationRequest,
    a: NavigationAdmission<'_>,
    part_context_for_target: impl FnOnce(
        &finding_navigation::FindingNavigationTarget,
    ) -> Option<TreeContext>,
) -> Option<AdmittedNavigation> {
    if !request_owner_is_current(
        a.current_workspace,
        a.owner,
        a.live_scope,
        a.live_generation,
        &request.source.scope,
    ) || !ScopedOwner::new(
        request.source.scope.clone(),
        request.source.token,
        request.source.revision,
    )
    .matches_live_parts(
        Some(&a.accepted.scope),
        Some(a.accepted.token),
        Some(a.accepted.revision),
        None,
        None,
    ) || request.source.scope.session_epoch != a.accepted.session_epoch
        || request.source.scope.document_id != a.document.id
        || request.source.scope.board_id != a.accepted.active_board_id
    {
        return None;
    }
    let layers = if a.live_mechanical_layers.is_none() && request.source.case_preview_current {
        return None;
    } else {
        a.live_mechanical_layers.unwrap_or(&[])
    };
    let target =
        finding_navigation::accepted_navigation_target(a.fit_state, request, a.document, layers)?;
    if matches!(
        &request.target,
        finding_navigation::FindingNavigationTarget::MechanicalLayer { .. }
    ) && target != request.target
    {
        return None;
    }
    if finding_navigation::target_board_id(&target) != request.source.scope.board_id
        || !target_exists(a.document, &target, layers)
    {
        return None;
    }
    let effects = route_effects(
        request,
        &target,
        part_context_for_target(&target),
        a.live_generation,
    )?;
    let owner = owner_for_request(request, effects.destination.clone(), a.live_generation);
    Some(AdmittedNavigation {
        target,
        effects,
        owner,
    })
}

fn target_exists(
    doc: &ProjectDoc,
    target: &finding_navigation::FindingNavigationTarget,
    layers: &[String],
) -> bool {
    use finding_navigation::FindingNavigationTarget as T;
    match target {
        T::MechanicalLayer { layer_id, .. } => layers.contains(layer_id),
        T::Body { board_id, body_id } => doc
            .case_bodies
            .iter()
            .any(|b| b.id == *body_id && b.board_id == *board_id),
        T::Part { board_id, part_id } => {
            doc.boards
                .iter()
                .any(|b| b.id == *board_id && b.part_ids.contains(part_id))
                && doc.parts.iter().any(|p| p.id == *part_id)
        }
        T::Matrix {
            board_id,
            matrix_id,
        } => doc.matrices.iter().any(|m| {
            m.id == *matrix_id
                && m.part_ids.iter().all(|id| {
                    doc.boards
                        .iter()
                        .any(|b| b.id == *board_id && b.part_ids.contains(id))
                })
        }),
        T::Outline { board_id } | T::Board { board_id } => {
            doc.boards.iter().any(|b| b.id == *board_id)
        }
    }
}

pub fn dispatch_route_with_camera_basis(
    effects: RouteEffects,
    request: &finding_navigation::FindingNavigationRequest,
    source_basis: Option<finding_navigation::CameraBasis>,
    mut perform: impl FnMut(RouteAction),
) {
    let generation = effects.generation;
    match effects.destination {
        Destination::Layout(context) => {
            perform(RouteAction::SetWorkspace(Workspace::Layout));
            perform(RouteAction::SelectTree {
                scope: effects.scope.clone(),
                context: context.clone(),
            });
            if effects.fit_after_layout {
                perform(RouteAction::QueueLayoutFit(Box::new(PendingLayoutFit {
                    request: request.clone(),
                    owner: owner_for_request(request, Destination::Layout(context), generation),
                    source_basis,
                })));
            }
        }
        Destination::CaseLayer(layer_id) => {
            perform(RouteAction::SetWorkspace(Workspace::Case));
            perform(RouteAction::SelectCaseLayer {
                scope: effects.scope.clone(),
                layer_id,
            });
        }
        Destination::CaseBody(body_id) => {
            perform(RouteAction::SetWorkspace(Workspace::Case));
            perform(RouteAction::SelectCaseBody {
                scope: effects.scope.clone(),
                body_id,
            });
        }
    }
    if effects.close_objects {
        perform(RouteAction::CloseObjects);
    }
    if effects.open_inspector {
        perform(RouteAction::OpenInspector);
    }
    if effects.pin_inspector {
        perform(RouteAction::PinInspector);
    }
    perform(RouteAction::Report(effects.finding_message));
    if effects.focus_inspector_now {
        perform(RouteAction::FocusInspector);
    }
}
