//! Immutable selected-board firmware-position values projected from an accepted electrical plan.
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
use boardstudio_core_mechanical::electrical::ElectricalPlan;
use boardstudio_model::model::ProjectDoc;
use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone, Debug)]
pub struct FirmwarePlanIdentity {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
}

/// Board-level plan equality: a physical-instance switch bumps `scope_epoch`
/// and changes `instance_id` without changing the accepted board plan, so
/// those visit fields must not churn `resolve_electrical_preview` consumers.
impl PartialEq for FirmwarePlanIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.scope.board_location_eq(&other.scope)
            && self.token == other.token
            && self.revision == other.revision
    }
}

impl Eq for FirmwarePlanIdentity {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwarePositionIdentity {
    pub plan: FirmwarePlanIdentity,
    pub ui_scope: Scope,
}

/// Stable presentation target for an accepted edit. Plan tokens and revisions are deliberately
/// excluded so a successful operation remains visible while Runtime refreshes its plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwarePositionFeedbackTarget {
    pub ui_scope: Scope,
    pub key_id: String,
}

impl FirmwarePositionFeedbackTarget {
    pub fn is_visible(
        &self,
        current_scope: &Scope,
        current_projection: &FirmwarePositionProjection,
    ) -> bool {
        self.ui_scope == *current_scope
            && current_projection
                .keys
                .iter()
                .any(|key| key.id == self.key_id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwarePositionKey {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirmwarePositionState {
    Idle,
    Pending,
    Current,
    Failed(String),
}

/// Immutable board values and plan lifecycle supplied to the future F6-owned control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwarePositionProjection {
    pub identity: Option<FirmwarePositionIdentity>,
    pub state: FirmwarePositionState,
    pub keys: Rc<[FirmwarePositionKey]>,
    pub bindings: Rc<BTreeMap<String, String>>,
}

/// Snapshot and plan admission after the presentation checks the workspace and instance.
pub struct FirmwarePositionAdmission<'a> {
    pub runtime_scope: Option<&'a Scope>,
    pub accepted: &'a AcceptedSnapshot,
    pub current_plan: Option<&'a FirmwarePlanIdentity>,
    pub current_projection: &'a FirmwarePositionProjection,
}

pub fn admits_edit(
    identity: &FirmwarePositionIdentity,
    key_id: &str,
    admission: FirmwarePositionAdmission<'_>,
) -> bool {
    let normalized_scope = Scope {
        instance_id: None,
        ..identity.ui_scope.clone()
    };
    admission.runtime_scope == Some(&identity.ui_scope)
        && admission.accepted.session_epoch == identity.ui_scope.session_epoch
        && admission.accepted.document.id == identity.ui_scope.document_id
        && admission.accepted.document.revision == identity.plan.revision
        && admission.accepted.scene.revision == admission.accepted.document.revision
        && identity.plan.scope == normalized_scope
        && identity.plan.token == admission.accepted.token
        && admission.current_plan == Some(&identity.plan)
        && admission
            .accepted
            .document
            .boards
            .iter()
            .any(|board| board.id == identity.ui_scope.board_id)
        && admission.current_projection.identity.as_ref() == Some(identity)
        && admission
            .current_projection
            .keys
            .iter()
            .any(|key| key.id == key_id)
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlanLifecycle<'a> {
    Idle,
    Pending(&'a FirmwarePlanIdentity),
    Current(&'a FirmwarePlanIdentity, &'a ElectricalPlan),
    Failed(&'a FirmwarePlanIdentity, &'a str),
}

pub fn project(
    document: &ProjectDoc,
    identity: &FirmwarePlanIdentity,
    ui_scope: &Scope,
    lifecycle: PlanLifecycle<'_>,
) -> FirmwarePositionProjection {
    let bindings = board_bindings(document, &identity.scope.board_id);
    let (state, keys, current_identity) = match lifecycle {
        PlanLifecycle::Idle => (FirmwarePositionState::Idle, Vec::new(), None),
        PlanLifecycle::Pending(pending) if pending == identity => {
            (FirmwarePositionState::Pending, Vec::new(), None)
        }
        PlanLifecycle::Failed(failed, message) if failed == identity => (
            FirmwarePositionState::Failed(message.to_owned()),
            Vec::new(),
            None,
        ),
        PlanLifecycle::Current(current, plan)
            if current == identity
                && plan.board_id.as_deref() == Some(identity.scope.board_id.as_str())
                && plan.revision == identity.revision
                && plan.instance_id.is_none() =>
        {
            let keys = project_keys(document, plan);
            (
                FirmwarePositionState::Current,
                keys,
                Some(FirmwarePositionIdentity {
                    plan: identity.clone(),
                    ui_scope: ui_scope.clone(),
                }),
            )
        }
        _ => (FirmwarePositionState::Idle, Vec::new(), None),
    };
    FirmwarePositionProjection {
        identity: current_identity,
        state,
        keys: keys.into(),
        bindings: Rc::new(bindings),
    }
}

fn board_bindings(document: &ProjectDoc, board_id: &str) -> BTreeMap<String, String> {
    document
        .hardware
        .as_ref()
        .and_then(|hardware| {
            hardware
                .boards
                .iter()
                .find(|configuration| configuration.board_id == board_id)
        })
        .map(|configuration| configuration.key_bindings.clone())
        .unwrap_or_default()
}

fn project_keys(document: &ProjectDoc, plan: &ElectricalPlan) -> Vec<FirmwarePositionKey> {
    let mut keys = plan
        .assignments
        .iter()
        .map(|assignment| FirmwarePositionKey {
            id: assignment.key_id.clone(),
            label: part_reference(document, &assignment.key_id),
        })
        .collect::<Vec<_>>();
    keys.extend(plan.peripherals.iter().filter_map(|peripheral| {
        let supports_push = matches!(peripheral.kind.as_str(), "encoder" | "press")
            && peripheral
                .gpio_terminals
                .iter()
                .any(|(terminal, function)| {
                    terminal == "S1"
                        || function.ends_with("/encoder-push")
                        || function.ends_with("/input-push")
                });
        let id = peripheral.press_key_id.as_ref().filter(|_| supports_push)?;
        Some(FirmwarePositionKey {
            id: id.clone(),
            label: format!("{} push", part_reference(document, &peripheral.part_id)),
        })
    }));
    keys
}

fn part_reference(document: &ProjectDoc, part_id: &str) -> String {
    document
        .parts
        .iter()
        .find(|part| part.id == part_id)
        .map_or_else(|| part_id.to_owned(), |part| part.reference.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_core_mechanical::electrical::{ElectricalMode, ElectricalPlanRequest};
    use serde_json::json;

    fn document() -> ProjectDoc {
        let mut document: ProjectDoc = serde_json::from_str(include_str!(
            "../../../../core/tests/fixtures/synthetic-outline.json"
        ))
        .expect("synthetic outline fixture is a valid saved project");
        document.format_version = boardstudio_core_kernel::document_format::CURRENT_VERSION;
        let switch = document
            .definitions
            .iter_mut()
            .find(|definition| definition.id == "synthetic/switch")
            .unwrap();
        switch.terminals = BTreeMap::from([
            ("row".into(), vec!["1".into()]),
            ("column".into(), vec!["2".into()]),
        ]);
        switch.matrix_terminals = Some(boardstudio_model::model::MatrixTerminals {
            row: "row".into(),
            column: "column".into(),
        });
        let controller = boardstudio_core_kernel::generators::catalogue()
            .expect("bundled generator catalogue")
            .into_iter()
            .find(|definition| {
                definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == "ceoloide/mcu_nice_nano")
            })
            .expect("synthetic firmware controller definition");
        let controller_id = controller.id.clone();
        document.definitions.push(controller);
        document
            .parts
            .iter_mut()
            .find(|part| part.id == "main/U1")
            .unwrap()
            .definition_id = controller_id;
        document.matrices[0].board_id = Some("main".into());
        document.hardware = Some(
            serde_json::from_value(json!({
                "topology": "unibody",
                "transport": "none",
                "instances": [{
                    "id": "main", "name": "Synthetic", "boardId": "main",
                    "half": "unibody", "role": "standalone", "flipped": false,
                    "controllerPartId": "main/U1"
                }],
                "boards": [{
                    "boardId": "main", "controllerPartId": "main/U1", "mode": "matrix"
                }]
            }))
            .expect("synthetic firmware hardware configuration"),
        );
        document
    }

    fn identity(document: &ProjectDoc) -> FirmwarePlanIdentity {
        FirmwarePlanIdentity {
            scope: Scope {
                session_epoch: SessionEpoch(7),
                scope_epoch: 0,
                document_id: document.id.clone(),
                board_id: "main".into(),
                instance_id: None,
            },
            token: SnapshotToken(11),
            revision: document.revision,
        }
    }

    fn resolve(document: &ProjectDoc) -> ElectricalPlan {
        boardstudio_core_mechanical::electrical::resolve(ElectricalPlanRequest {
            document: document.clone(),
            instance_id: None,
            mode: ElectricalMode::Matrix,
            locks: BTreeMap::new(),
            controller_profile: None,
            board_id: Some("main".into()),
            controller_part_id: Some("main/U1".into()),
        })
    }

    #[test]
    fn current_plan_preserves_matrix_order_labels_and_selected_board_bindings() {
        let mut document = document();
        document
            .hardware
            .as_mut()
            .unwrap()
            .boards
            .iter_mut()
            .find(|board| board.board_id == "main")
            .unwrap()
            .key_bindings
            .insert("matrix/matrix/r0c0".into(), "&kp Q".into());
        let identity = identity(&document);
        let plan = resolve(&document);
        assert!(!plan.assignments.is_empty());
        let ui_scope = Scope {
            instance_id: Some("main".into()),
            ..identity.scope.clone()
        };
        let projection = project(
            &document,
            &identity,
            &ui_scope,
            PlanLifecycle::Current(&identity, &plan),
        );
        assert_eq!(projection.state, FirmwarePositionState::Current);
        assert_eq!(projection.keys.len(), plan.assignments.len());
        assert_eq!(projection.keys[0].id, plan.assignments[0].key_id);
        assert_eq!(projection.keys[0].label, "M1");
        assert_eq!(projection.bindings["matrix/matrix/r0c0"], "&kp Q");
        assert_eq!(
            projection
                .identity
                .as_ref()
                .unwrap()
                .ui_scope
                .instance_id
                .as_deref(),
            Some("main")
        );
    }

    fn plan_scope() -> Scope {
        Scope {
            session_epoch: SessionEpoch(7),
            scope_epoch: 0,
            document_id: "project".into(),
            board_id: "main".into(),
            instance_id: None,
        }
    }

    fn plan_identity(scope: Scope) -> FirmwarePlanIdentity {
        FirmwarePlanIdentity {
            scope,
            token: SnapshotToken(11),
            revision: 12,
        }
    }

    #[test]
    fn plan_identity_ignores_visit_epoch_and_instance_switches() {
        let base = plan_identity(plan_scope());
        let switched = plan_identity(Scope {
            scope_epoch: 3,
            instance_id: Some("left".into()),
            ..plan_scope()
        });
        assert_eq!(base, switched);
    }

    #[test]
    fn plan_identity_distinguishes_board_location_token_and_revision() {
        let base = plan_identity(plan_scope());
        for scope in [
            Scope {
                board_id: "right".into(),
                ..plan_scope()
            },
            Scope {
                document_id: "other".into(),
                ..plan_scope()
            },
            Scope {
                session_epoch: SessionEpoch(8),
                ..plan_scope()
            },
        ] {
            assert_ne!(base, plan_identity(scope));
        }
        assert_ne!(
            base,
            FirmwarePlanIdentity {
                token: SnapshotToken(12),
                ..base.clone()
            }
        );
        assert_ne!(
            base,
            FirmwarePlanIdentity {
                revision: 13,
                ..base.clone()
            }
        );
    }

    #[test]
    fn position_identity_still_scopes_to_the_live_ui_visit() {
        let plan = plan_identity(plan_scope());
        let base = FirmwarePositionIdentity {
            plan,
            ui_scope: Scope {
                scope_epoch: 1,
                instance_id: Some("left".into()),
                ..plan_scope()
            },
        };
        assert_ne!(
            base,
            FirmwarePositionIdentity {
                ui_scope: Scope {
                    scope_epoch: 2,
                    ..base.ui_scope.clone()
                },
                ..base.clone()
            }
        );
        assert_ne!(
            base,
            FirmwarePositionIdentity {
                ui_scope: Scope {
                    instance_id: Some("right".into()),
                    ..base.ui_scope.clone()
                },
                ..base.clone()
            }
        );
    }
}
