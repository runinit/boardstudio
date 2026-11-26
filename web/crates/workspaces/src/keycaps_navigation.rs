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
    pub owner: &'a ScopedOwner,
    pub live_scope: Option<&'a Scope>,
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

pub fn request_owner_is_current(
    workspace: Workspace,
    owner: &ScopedOwner,
    live_scope: Option<&Scope>,
    request_scope: &Scope,
) -> bool {
    owner.matches_lineage(live_scope, Some(workspace)) && request_scope == &owner.scope
}

pub fn route_effects(
    request: &finding_navigation::FindingNavigationRequest,
    target: &finding_navigation::FindingNavigationTarget,
    part_context: Option<TreeContext>,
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
    let effects = route_effects(request, &target, part_context_for_target(&target))?;
    let owner = owner_for_request(request, effects.destination.clone());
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
                    owner: owner_for_request(request, Destination::Layout(context)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::{Board, Finding, KeycapResolution, Scope as FindingScope};
    use boardstudio_web_ui_model::finding_navigation::{
        AcceptedFit, FindingNavigationRequest, FindingNavigationTarget as T, KeycapsFitSource,
        KeycapsFitState,
    };

    fn scope() -> Scope {
        Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
        }
    }

    fn source() -> KeycapsFitSource {
        KeycapsFitSource {
            scope: scope(),
            token: SnapshotToken(4),
            revision: 0,
            case_preview_current: false,
        }
    }

    fn request(target: T) -> FindingNavigationRequest {
        FindingNavigationRequest {
            source: source(),
            finding: Finding {
                id: "f1".into(),
                severity: boardstudio_model::model::Severity::Warning,
                scope: FindingScope::Outline,
                message: "needs attention".into(),
                target_ids: vec!["board".into()],
            },
            target,
        }
    }

    #[test]
    fn route_effects_send_each_finding_target_to_its_workspace_destination() {
        let layout = |target: T, context: Option<TreeContext>| {
            route_effects(&request(target.clone()), &target, context)
        };
        let board = || T::Board {
            board_id: "board".into(),
        };
        let outline = layout(board(), None).expect("board target");
        assert_eq!(
            outline.destination,
            Destination::Layout(TreeContext::Outline {
                board_id: "board".into()
            })
        );
        assert!(outline.fit_after_layout && !outline.focus_inspector_now);

        let part = T::Part {
            board_id: "board".into(),
            part_id: "k1".into(),
        };
        assert!(
            layout(part.clone(), None).is_none(),
            "a part finding needs a resolvable tree context"
        );
        assert!(
            layout(
                part,
                Some(TreeContext::Matrix {
                    matrix_id: "m".into()
                })
            )
            .is_some()
        );

        let body = layout(
            T::Body {
                board_id: "board".into(),
                body_id: "body".into(),
            },
            None,
        )
        .expect("body target");
        assert_eq!(body.destination, Destination::CaseBody("body".into()));
        assert!(!body.fit_after_layout && body.focus_inspector_now);

        assert!(
            route_effects(
                &request(board()),
                &T::Outline {
                    board_id: "board".into()
                },
                None
            )
            .is_none(),
            "effects for a target other than the request's are refused"
        );
    }

    #[test]
    fn admission_requires_a_current_fit_state_for_the_request_source() {
        let mut document = ProjectDoc::empty("doc", "Doc");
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
        let request = request(T::Board {
            board_id: "board".into(),
        });
        let accepted = AcceptedNavigationSource {
            scope: scope(),
            session_epoch: SessionEpoch(1),
            token: SnapshotToken(4),
            revision: 0,
            active_board_id: "board".into(),
        };
        let owner = ScopedOwner::lineage(scope()).with_workspace(Workspace::Keycaps);
        let admit = |fit_state: &KeycapsFitState| {
            admit_accepted_request(
                &request,
                NavigationAdmission {
                    current_workspace: Workspace::Keycaps,
                    owner: &owner,
                    live_scope: Some(&scope()),
                    accepted: &accepted,
                    fit_state,
                    document: &document,
                    live_mechanical_layers: None,
                },
                |_| None,
            )
        };

        let mut fit_state = KeycapsFitState::begin(source(), None);
        assert!(
            admit(&fit_state).is_none(),
            "a refreshing fit is not admitted"
        );

        fit_state.accepted = Some(AcceptedFit {
            source: source(),
            result: KeycapResolution {
                revision: 0,
                specs: vec![],
                findings: vec![request.finding.clone()],
            },
        });
        fit_state.refreshing = false;
        let admitted = admit(&fit_state).expect("a current fit that presents the finding admits");
        assert_eq!(admitted.target, request.target);

        fit_state.accepted.as_mut().unwrap().result.findings.clear();
        assert!(
            admit(&fit_state).is_none(),
            "a finding the accepted fit no longer presents is refused"
        );
    }
}
