//! Private page-action admission for Case generation.
//!
//! This is the page-level projection of the shared Core capability used again
//! by `cad_jobs::preparation_request`. Keep the presentation path allocation-
//! free because it evaluates during ordinary renders.

use boardstudio_core_mechanical::mechanical::{MechanicalTarget, effective_inputs};
use boardstudio_model::model::{ProjectDoc, SceneDelta};

/// Whether the selected target may generate Case output.
///
/// The shared prerequisites come from Core's board-level capability. On top of them the
/// selected target's own accepted findings decide: a Case-scope error that names the
/// selected half blocks only that half, while a finding naming only a sibling half of the
/// same board leaves this half ready. That is the same scoping the host's preparation
/// gate uses, and it is why two halves sharing one PCB keep independent readiness.
pub fn is_ready(
    document: &ProjectDoc,
    scene: &SceneDelta,
    board_id: &str,
    configured: bool,
    instance_id: Option<&str>,
) -> bool {
    if !boardstudio_model::case_readiness::case_preparation_ready(
        document, scene, board_id, configured,
    ) {
        return false;
    }
    let target = match instance_id {
        Some(instance_id) => MechanicalTarget::Instance {
            instance_id: instance_id.to_owned(),
        },
        None => MechanicalTarget::Board {
            board_id: board_id.to_owned(),
        },
    };
    // Authored bodies can pass the preparation gate without an effective mechanical stack.
    match effective_inputs(document, &scene.board_contours, &target) {
        Ok(inputs) => inputs.case_findings_are_clear(),
        Err(_) => !configured,
    }
}

/// Material id a new Case body may reference: only an existing PLA material,
/// never an id absent from the document.
pub fn default_case_material(document: &ProjectDoc) -> Option<String> {
    document
        .materials
        .iter()
        .find(|material| {
            material.id.eq_ignore_ascii_case("pla") || material.name.eq_ignore_ascii_case("pla")
        })
        .map(|material| material.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::{
        Board, BoardContours, BoardReadiness, Contour, Readiness, Vec2,
    };

    /// A pair whose linked mount lands outside one half's own outline.
    ///
    /// The finding names that half, so it must block only that half's Case output;
    /// each half keeps its own readiness even when both share one PCB.
    fn conflicted_pair_scene() -> (ProjectDoc, SceneDelta) {
        let mut document = ProjectDoc::empty("fixture", "Fixture");
        document.revision = 3;
        document.boards.push(Board {
            id: "main-board".into(),
            name: "Main board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let configuration = || {
            serde_json::from_value::<boardstudio_model::model::MechanicalConfiguration>(
                serde_json::json!({
                    "boardId": "main-board", "method": "printed", "mount": "tray",
                    "plateThickness": 1.5, "plateFoamThickness": 0.5, "pcbThickness": 1.6,
                    "bottomFoamThickness": 2.0, "batteryHeight": 0.0, "bottomThickness": 3.0,
                    "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
                    "mounts": [], "closureMounts": [], "profiles": []
                }),
            )
            .expect("the mechanical configuration parses")
        };
        document.hardware = Some(
            serde_json::from_value(serde_json::json!({
                "topology": "split", "transport": "none",
                "instances": [
                    {
                        "id": "left", "name": "Left", "boardId": "main-board", "half": "left",
                        "role": "central", "flipped": false,
                        "mechanical": configuration(),
                        "constructionOwnership": "pair"
                    },
                    {
                        "id": "right", "name": "Right", "boardId": "main-board", "half": "right",
                        "role": "peripheral", "flipped": false,
                        "mechanical": configuration(),
                        "constructionOwnership": "pair"
                    }
                ],
                "boards": [],
                "sharedConstruction": configuration(),
                "pairs": [{
                    "id": "pair-left-right",
                    "members": ["left", "right"],
                    // A mapping that carries the counterpart well outside the shared
                    // board, so the right half's linked mount cannot fit its outline.
                    "mapping": { "at": { "x": 100.0, "y": 0.0 }, "rotation": 0.0 },
                    "construction": {
                        "method": "printed", "mount": "tray", "integratedPlateFrame": false,
                        "bottomStyle": "shell", "middleFrame": false,
                        "plateThickness": 1.5, "plateFoamThickness": 0.5,
                        "bottomFoamThickness": 2.0, "bottomThickness": 3.0,
                        "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3
                    },
                    "features": [{
                        "id": "mount-shared",
                        "kind": "mount",
                        "author": "left",
                        "value": {
                            "kind": "mount",
                            "mount": {
                                "id": "mount-shared", "at": { "x": 2.0, "y": 3.0 },
                                "kind": "hole", "holeDiameter": 2.2
                            }
                        },
                        "members": [
                            { "instanceId": "left", "featureId": "mount-left", "state": "linked" },
                            { "instanceId": "right", "featureId": "mount-right", "state": "linked" }
                        ]
                    }]
                }]
            }))
            .expect("the paired fixture parses"),
        );
        let scene = SceneDelta {
            revision: document.revision,
            transaction_id: String::new(),
            changed_ids: vec![],
            transforms: vec![],
            matrix_scenes: vec![],
            contours: vec![],
            board_contours: vec![BoardContours {
                board_id: "main-board".into(),
                contours: vec![Contour {
                    points: vec![
                        Vec2 { x: 0.0, y: 0.0 },
                        Vec2 { x: 20.0, y: 0.0 },
                        Vec2 { x: 20.0, y: 15.0 },
                        Vec2 { x: 0.0, y: 15.0 },
                    ],
                    hole: false,
                }],
            }],
            board_readiness: vec![BoardReadiness {
                board_id: "main-board".into(),
                outline: true,
                pcb: true,
                case_ready: false,
            }],
            board_outline_scenes: vec![],
            module_scenes: vec![],
            finding_markers: vec![],
            findings: vec![],
            readiness: Readiness {
                layout: true,
                outline: true,
                pcb: true,
                case_ready: false,
            },
        };
        (document, scene)
    }

    #[test]
    fn a_case_conflict_naming_one_half_blocks_only_that_half() {
        let (document, scene) = conflicted_pair_scene();
        // The conflicted half is not admitted...
        assert!(
            !is_ready(&document, &scene, "main-board", true, Some("right")),
            "the half whose linked feature cannot fit its outline is not admitted"
        );
        // ...while the half the finding does not name keeps its own readiness.
        assert!(
            is_ready(&document, &scene, "main-board", true, Some("left")),
            "a conflict naming only the sibling half cannot block this half"
        );
        // A board-level reading covers every half of that board.
        assert!(
            !is_ready(&document, &scene, "main-board", true, None),
            "the board-level admission covers the conflicted half"
        );
    }

    #[test]
    fn authored_body_admits_a_physical_half_without_a_mechanical_stack() {
        use boardstudio_application::{AcceptedSnapshot, Scope, SessionEpoch, SnapshotToken};
        use boardstudio_web_host::cad_jobs::{CadJobError, prepare_captured_case};
        use std::sync::Arc;

        let (mut document, scene) = conflicted_pair_scene();
        let hardware = document.hardware.as_mut().unwrap();
        hardware.pairs.clear();
        let left = &mut hardware.instances[0];
        left.mechanical = None;
        left.mechanical_disabled = true;
        left.construction_ownership =
            boardstudio_model::model::MechanicalConstructionOwnership::Local;
        assert!(
            effective_inputs(
                &document,
                &scene.board_contours,
                &MechanicalTarget::Instance {
                    instance_id: "left".into()
                },
            )
            .is_err()
        );
        let body = crate::case_body_edit::new_case_body(1, &document, "main-board").unwrap();
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: document.id.clone(),
            board_id: "main-board".into(),
            instance_id: Some("left".into()),
        };
        let scene = Arc::new(scene);
        let mut snapshot = AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: scope.session_epoch,
            document: Arc::new(document),
            scene,
        };
        let admitted = |snapshot: &AcceptedSnapshot, configured| {
            is_ready(
                &snapshot.document,
                &snapshot.scene,
                &scope.board_id,
                configured,
                scope.instance_id.as_deref(),
            )
        };
        assert!(!admitted(&snapshot, false));
        assert!(matches!(
            prepare_captured_case(&snapshot, &scope, false),
            Err(CadJobError::Blocked(_))
        ));

        Arc::make_mut(&mut snapshot.document)
            .case_bodies
            .push(body.clone());
        assert!(admitted(&snapshot, false));
        assert!(!admitted(&snapshot, true));
        let prepared = prepare_captured_case(&snapshot, &scope, false).unwrap();
        assert_eq!(prepared.identity.instance_id.as_deref(), Some("left"));
        assert!(prepared.mechanical_assembly.is_none());
        let [prepared_body] = prepared.prepared.bodies.as_slice() else {
            panic!("expected one authored body")
        };
        assert_eq!(prepared_body.body.id, body.id);
        assert!(!prepared_body.regions.is_empty());
    }

    #[test]
    fn default_case_body_does_not_reference_an_absent_material() {
        let mut document = ProjectDoc::empty("fixture", "Fixture");
        assert_eq!(default_case_material(&document), None);

        document.materials.push(boardstudio_model::model::Material {
            id: "pla-grade-a".into(),
            name: "PLA".into(),
            thickness: 1.75,
        });
        assert_eq!(
            default_case_material(&document).as_deref(),
            Some("pla-grade-a")
        );
    }
}

#[cfg(test)]
mod behavior_tests;
