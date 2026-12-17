//! The accepted wiring source and plan resolution that the PCB wiring owner projects and the
//! keymap and firmware export read.
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
use boardstudio_model::{electrical::ElectricalPlan, model::ProjectDoc};
use std::{rc::Rc, sync::Arc};

#[derive(Clone, Debug)]
pub struct WiringPlanIdentity {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
}

/// Board-level plan equality: a physical-instance switch bumps `scope_epoch`
/// and changes `instance_id` without changing the accepted board plan, so
/// those visit fields must not churn `resolve_electrical_preview` consumers.
impl PartialEq for WiringPlanIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.scope.board_location_eq(&other.scope)
            && self.token == other.token
            && self.revision == other.revision
    }
}

impl Eq for WiringPlanIdentity {}

/// A cheap view of the accepted source. Arc identity avoids deep document comparisons in the
/// Dioxus props diff; the leaf never receives writable Session access.
#[derive(Clone)]
pub struct PcbWiringSource {
    pub identity: WiringPlanIdentity,
    pub ui_scope: Scope,
    pub document: Arc<ProjectDoc>,
    pub active_part_id: Option<String>,
}

impl PcbWiringSource {
    pub fn new(
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        ui_scope: &Scope,
        active_part_id: Option<&str>,
    ) -> Option<Self> {
        if scope.instance_id.is_some()
            || (Scope {
                instance_id: None,
                ..ui_scope.clone()
            }) != *scope
            || scope.session_epoch != accepted.session_epoch
            || scope.document_id != accepted.document.id
            || accepted.scene.revision != accepted.document.revision
            || !accepted
                .document
                .boards
                .iter()
                .any(|board| board.id == scope.board_id)
        {
            return None;
        }
        Some(Self {
            identity: WiringPlanIdentity {
                scope: scope.clone(),
                token: accepted.token,
                revision: accepted.document.revision,
            },
            ui_scope: ui_scope.clone(),
            document: accepted.document.clone(),
            active_part_id: active_part_id.map(str::to_owned),
        })
    }

    /// Derive the board wiring source for the active board when the scope and
    /// explicit instance preference are current. Shared by PCB and Export.
    pub fn for_current_board(
        model: &boardstudio_application::ReadModel,
        current_scope: Option<&Scope>,
        snapshot: &AcceptedSnapshot,
        instance_selection: crate::state::InstanceSelection,
    ) -> Option<Self> {
        current_scope
            .filter(|scope| {
                crate::tree::active_board_scope_matches(model, scope)
                    && instance_selection.is_current(model)
            })
            .and_then(|scope| {
                let board_scope = scope.with_board_only();
                Self::new(
                    snapshot,
                    &board_scope,
                    scope,
                    model.selected_part_ids.first().map(String::as_str),
                )
            })
    }
}

impl PartialEq for PcbWiringSource {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
            && Arc::ptr_eq(&self.document, &other.document)
            && self.active_part_id == other.active_part_id
            && self.ui_scope == other.ui_scope
    }
}

#[derive(Clone, Debug)]
pub enum PcbWiringResolution {
    Idle,
    Pending {
        identity: WiringPlanIdentity,
    },
    Current {
        identity: WiringPlanIdentity,
        plan: Rc<ElectricalPlan>,
    },
    Failed {
        identity: WiringPlanIdentity,
        message: String,
    },
}

impl PartialEq for PcbWiringResolution {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Idle, Self::Idle) => true,
            (Self::Pending { identity: a }, Self::Pending { identity: b }) => a == b,
            (
                Self::Current {
                    identity: a_identity,
                    plan: a_plan,
                },
                Self::Current {
                    identity: b_identity,
                    plan: b_plan,
                },
            ) => a_identity == b_identity && Rc::ptr_eq(a_plan, b_plan),
            (
                Self::Failed {
                    identity: a_identity,
                    message: a_message,
                },
                Self::Failed {
                    identity: b_identity,
                    message: b_message,
                },
            ) => a_identity == b_identity && a_message == b_message,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::SessionEpoch;

    #[test]
    fn plan_identity_is_board_scoped_while_position_identity_tracks_visit() {
        let scope = Scope {
            session_epoch: SessionEpoch(7),
            scope_epoch: 0,
            document_id: "project".into(),
            board_id: "main".into(),
            instance_id: None,
        };
        let mk = |s: Scope| WiringPlanIdentity {
            scope: s,
            token: SnapshotToken(11),
            revision: 12,
        };
        let base = mk(scope.clone());
        assert_eq!(
            base,
            mk(Scope {
                scope_epoch: 3,
                instance_id: Some("left".into()),
                ..scope.clone()
            })
        );
        for other in [
            mk(Scope {
                board_id: "right".into(),
                ..scope.clone()
            }),
            mk(Scope {
                document_id: "other".into(),
                ..scope.clone()
            }),
            mk(Scope {
                session_epoch: SessionEpoch(8),
                ..scope.clone()
            }),
            WiringPlanIdentity {
                token: SnapshotToken(12),
                ..base.clone()
            },
            WiringPlanIdentity {
                revision: 13,
                ..base.clone()
            },
        ] {
            assert_ne!(base, other);
        }
    }
}
