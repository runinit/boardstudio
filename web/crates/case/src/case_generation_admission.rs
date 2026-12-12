//! Private page-action admission for Case generation.
//!
//! This is the page-level projection of the shared Core capability used again
//! by [`boardstudio_web_runtime::captured_case::prepare_captured_case`].

use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_core_mechanical::mechanical::{MechanicalTarget, effective_inputs};
use boardstudio_model::model::ProjectDoc;
use boardstudio_model::model::SceneDelta;
#[cfg(not(target_arch = "wasm32"))]
use boardstudio_web_runtime::captured_case::effective_inputs_cached;

pub fn is_ready_for_snapshot(
    snapshot: &AcceptedSnapshot,
    resolved_document: &ProjectDoc,
    scope: &Scope,
    configured: bool,
) -> bool {
    boardstudio_model::case_readiness::case_preparation_ready(
        resolved_document,
        &snapshot.scene,
        &scope.board_id,
        configured,
    ) && accepted_inputs_are_clear(snapshot, scope)
}

fn accepted_inputs_are_clear(snapshot: &AcceptedSnapshot, scope: &Scope) -> bool {
    #[cfg(target_arch = "wasm32")]
    let inputs =
        boardstudio_web_runtime::captured_case::try_effective_inputs_cached(snapshot, scope);
    #[cfg(not(target_arch = "wasm32"))]
    let inputs = effective_inputs_cached(snapshot, scope).ok();
    inputs.is_some_and(|inputs| inputs.case_findings_are_clear())
}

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
    effective_inputs(document, &scene.board_contours, &target)
        .is_ok_and(|inputs| inputs.case_findings_are_clear())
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
                    "boardId": "main-board", "method": "printed",
                    "architecture": {
                        "kind": "tray", "profile": "recessed", "rimHeightMm": null
                    },
                    "plateThickness": 1.5, "plateFoamThickness": 0.5, "pcbThickness": 1.6,
                    "bottomFoamThickness": 2.0, "bottomThickness": 3.0,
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
                "pairs": [{
                    "id": "pair-left-right",
                    "members": ["left", "right"],
                    // A mapping that carries the counterpart well outside the shared
                    // board, so the right half's linked mount cannot fit its outline.
                    "mapping": { "at": { "x": 100.0, "y": 0.0 }, "rotation": 0.0 },
                    "construction": {
                        "method": "printed",
                        "architecture": {
                            "kind": "tray", "profile": "recessed", "rimHeightMm": null
                        },
                        "plateThickness": 1.5, "plateFoamThickness": 0.5,
                        "bottomFoamThickness": 2.0, "bottomThickness": 3.0,
                        "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3
                    },
                    "constructionSource": "left",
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
        let snapshot = AcceptedSnapshot {
            token: boardstudio_application::SnapshotToken(1),
            session_epoch: boardstudio_application::SessionEpoch(1),
            document: std::sync::Arc::new(document),
            scene: std::sync::Arc::new(scene),
        };
        for (instance_id, expected) in [(Some("right"), false), (Some("left"), true), (None, false)]
        {
            let scope = Scope {
                session_epoch: snapshot.session_epoch,
                scope_epoch: 0,
                document_id: snapshot.document.id.clone(),
                board_id: "main-board".into(),
                instance_id: instance_id.map(str::to_owned),
            };
            assert_eq!(
                is_ready_for_snapshot(&snapshot, &snapshot.document, &scope, true),
                expected,
                "readiness for {instance_id:?}"
            );
        }
    }

    #[test]
    fn a_half_without_effective_inputs_is_not_ready() {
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
        assert!(!is_ready(
            &document,
            &scene,
            "main-board",
            false,
            Some("left")
        ));
        assert!(!is_ready(
            &document,
            &scene,
            "main-board",
            true,
            Some("left")
        ));
    }
}

#[cfg(test)]
mod behavior_tests;
