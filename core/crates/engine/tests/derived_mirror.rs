use boardstudio_core_engine::model::{
    EditCommand, EditOperation, EditPhase, Position, ProjectDoc, Vec2,
};
use boardstudio_core_engine::{CommittedScene, CoreEngine};
use serde_json::json;

fn document() -> ProjectDoc {
    let mut value = serde_json::to_value(ProjectDoc::empty("mirror", "Mirror")).unwrap();
    value["boards"] = json!([
        {"id":"source","name":"Source","partIds":["switch"],"outlineIds":[],"netIds":[],"thickness":1.6},
        {"id":"destination","name":"Destination","partIds":[],"outlineIds":[],"netIds":[],"thickness":1.6}
    ]);
    value["definitions"] = json!([
        {"id":"switch","name":"Switch","kind":"switch","courtyard":[],"pads":[]}
    ]);
    value["parts"] = json!([
        {"id":"switch","definitionId":"switch","reference":"SW1","pose":{"at":{"x":2.0,"y":3.0},"rotation":15.0},"side":"front"}
    ]);
    value["mirroredPairs"] = json!([{
        "id":"pair",
        "source":{"kind":"secondBoard","id":"source"},
        "destination":{"kind":"secondBoard","id":"destination"},
        "mapping":{"at":{"x":10.0,"y":0.0},"rotation":0.0},
        "overrides":[]
    }]);
    serde_json::from_value(value).unwrap()
}

fn accepted(result: Result<CommittedScene, String>) -> (ProjectDoc, Vec2) {
    let Ok(committed) = result else {
        panic!("Expected accepted scene");
    };
    let (scene, document) = (committed.scene, committed.document);
    let target = scene
        .transforms
        .iter()
        .find(|part| part.id == "4/pair/part/switch")
        .unwrap();
    assert_eq!(document.parts.len(), 1);
    (document, target.pose.at)
}

fn move_part(
    engine: &mut CoreEngine,
    revision: u64,
    part: &str,
    x: f64,
) -> Result<CommittedScene, String> {
    engine.commit_edit(EditCommand {
        base_revision: revision,
        transaction_id: "move".into(),
        phase: EditPhase::Commit,
        target_ids: vec![part.into()],
        operation: EditOperation::MoveParts {
            positions: vec![Position {
                id: part.into(),
                at: Vec2 { x, y: 3.0 },
            }],
        },
    })
}

#[test]
fn linked_edit_refusal_and_seeded_undo_redo_keep_canonical_geometry_exact() {
    for seed in 0..32 {
        exercise_history(seed);
    }
}

fn exercise_history(seed: u32) {
    let mut engine = CoreEngine::new();
    let (mut canonical, initial) = accepted(engine.open(document()));
    assert_eq!(initial, Vec2 { x: 8.0, y: 3.0 });
    let refusal = move_part(&mut engine, canonical.revision, "4/pair/part/switch", 3.0);
    assert!(matches!(refusal, Err(message) if message.contains("is linked")));
    assert!(engine.undo().is_err());

    let mut seed = 0x84ba_318a_u32 ^ seed;
    let mut previous = initial;
    for _ in 0..40 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let x = f64::from(seed) / 65536.0;
        let before = canonical.clone();
        let (edited, geometry) = accepted(move_part(&mut engine, canonical.revision, "switch", x));
        assert_eq!(
            geometry,
            Vec2 {
                x: 10.0 - x,
                y: 3.0
            }
        );

        let (mut undone, geometry) = accepted(engine.undo());
        assert_eq!(geometry, previous);
        undone.revision = before.revision;
        assert_eq!(undone, before);

        let (redone, geometry) = accepted(engine.redo());
        let mut expected = edited;
        expected.revision = redone.revision;
        assert_eq!(redone, expected);
        previous = geometry;
        canonical = redone;
    }

    let saved = serde_json::to_vec(&canonical).unwrap();
    let (reopened, geometry) = accepted(engine.open(serde_json::from_slice(&saved).unwrap()));
    assert_eq!(serde_json::to_vec(&reopened).unwrap(), saved);
    assert_eq!(geometry, previous);
}

#[test]
fn version_and_linked_target_errors_preserve_the_accepted_snapshot() {
    use boardstudio_core_mirrored_half::{MirrorEditRefused, admit_edit};

    let mut engine = CoreEngine::new();
    let (accepted_doc, accepted_pose) = accepted(engine.open(document()));
    for version in [0, 7, 8, 9, 11, u32::MAX] {
        let mut rejected = accepted_doc.clone();
        rejected.format_version = version;
        assert!(matches!(
            engine.open(rejected),
            Err(message) if message
                == format!(
                    "Unsupported formatVersion: expected {}",
                    boardstudio_core_engine::document_format::CURRENT_VERSION
                )
        ));
    }
    let target_id = "4/pair/part/switch".to_owned();
    assert_eq!(
        admit_edit(
            &accepted_doc,
            &EditOperation::RemoveParts {
                ids: vec![target_id.clone()]
            }
        ),
        Err(MirrorEditRefused::LinkedTarget {
            target_id,
            source_id: "switch".into(),
            pair_id: "pair".into(),
        })
    );
    assert_eq!(accepted(engine.snapshot()), (accepted_doc, accepted_pose));
    assert!(engine.undo().is_err());
}

#[test]
fn projected_matrix_keeps_cell_offset_and_reflects_companions_once() {
    let mut doc = document();
    doc.matrices.push(
        serde_json::from_value(json!({
            "id":"keys","rows":1,"columns":1,"pitch":{"x":19,"y":19},
            "origin":{"x":3,"y":4},"definitionId":"switch","partIds":[],"boardId":"source",
            "cells":[{"row":0,"column":0,"enabled":true,"offset":{"x":3,"y":0},
                "assemblies":[{"id":"diode","definitionId":"diode",
                    "offset":{"x":2,"y":5},"rotation":15}]}]
        }))
        .unwrap(),
    );
    let projected = boardstudio_core_mirrored_half::project_document(&doc);
    let cell = &projected.geometry().matrices[1].cells[0];
    assert_eq!(cell.offset, Some(Vec2 { x: 3.0, y: 0.0 }));
    assert_eq!(cell.assemblies[0].offset, Vec2 { x: -2.0, y: 5.0 });
    assert_eq!(cell.assemblies[0].rotation, Some(-15.0));
}

#[test]
fn projection_reflects_matrix_geometry_outline_and_keycap_settings() {
    use boardstudio_core_mirrored_half::project_document;

    let mut value = serde_json::to_value(document()).unwrap();
    value["matrices"] = json!([{
        "id":"keys","rows":2,"columns":3,"pitch":{"x":19,"y":20},
        "origin":{"x":3,"y":4},"rotation":20,"definitionId":"switch",
        "partIds":[],"boardId":"source",
        "cells":[{"row":1,"column":2,"enabled":false}]
    }]);
    value["boards"][0]["outlineIds"] = json!(["perimeter"]);
    value["outline"] = json!([{"kind":"polygon","id":"perimeter","operation":"add",
        "points":[{"x":0,"y":0},{"x":3,"y":0},{"x":0,"y":4}]}]);
    value["keycaps"] = json!({"keys":{"switch":{"legend":"A"}}});
    let canonical: ProjectDoc = serde_json::from_value(value).unwrap();
    let projection = project_document(&canonical);
    assert_eq!(projection, project_document(&canonical));
    let geometry = projection.geometry();
    let reflected = &geometry.matrices[1];
    assert_eq!((reflected.rows, reflected.columns), (2, 3));
    assert_eq!(reflected.origin, Vec2 { x: 7.0, y: 4.0 });
    assert_eq!(reflected.rotation, Some(-20.0));
    assert_eq!(reflected.cells, canonical.matrices[0].cells);
    let outline = &geometry.outline[1];
    assert_eq!(geometry.boards[1].outline_ids, [outline.id()]);
    assert!(
        matches!(outline, boardstudio_core_engine::model::OutlineFeature::Polygon {points, ..}
        if points == &[Vec2 {x:10.0,y:4.0}, Vec2 {x:7.0,y:0.0}, Vec2{x:10.0,y:0.0}])
    );
    assert_eq!(
        geometry.keycaps.as_ref().unwrap().keys["4/pair/part/switch"]
            .legend
            .as_deref(),
        Some("A")
    );
}

#[test]
fn routed_copper_and_constraints_block_omission_and_pose_overrides_are_sparse() {
    use boardstudio_core_engine::model::{HalfExceptionState, Pose2};
    use boardstudio_core_mirrored_half::{project_document, set_companion_pose, set_exception};

    let mut value = serde_json::to_value(document()).unwrap();
    let target = "4/pair/part/switch";
    value["nets"] =
        json!([{"id":"route","name":"Route","pins":[{"partId":"switch","padId":"pad"}]}]);
    value["boards"][1]["traces"] = json!([{"id":"trace-on-target","layer":"front","netId":"4/pair/net/route","width":0.2,
        "start":{"x":0,"y":0},"end":{"x":1,"y":1}}]);
    let mut doc: ProjectDoc = serde_json::from_value(value).unwrap();
    let original = doc.clone();
    let error = set_exception(&mut doc, "pair", target, HalfExceptionState::Omitted).unwrap_err();
    assert!(error.contains("trace-on-target"));
    assert_eq!(doc, original);

    doc.boards[1].traces.clear();
    doc.constraints = serde_json::from_value(json!([{
        "kind":"framed","id":"held-target",
        "source":{"kind":"part","partId":"switch"},"target":{"kind":"part","partId":target},
        "relation":{"kind":"offset","offset":{"x":0,"y":0},"rotation":0}
    }]))
    .unwrap();
    let error = set_exception(&mut doc, "pair", target, HalfExceptionState::Omitted).unwrap_err();
    assert!(error.contains("held-target"));
    doc.constraints.clear();

    let pose = Pose2 {
        at: Vec2 { x: 7.0, y: 8.0 },
        rotation: 22.0,
    };
    set_companion_pose(&mut doc, "pair", target, pose).unwrap();
    assert_eq!(project_document(&doc).geometry().parts[1].pose, pose);
    assert_eq!(doc.parts, original.parts);
    set_exception(&mut doc, "pair", target, HalfExceptionState::Linked).unwrap();
    assert_eq!(
        project_document(&doc).geometry().parts[1].pose.at,
        Vec2 { x: 8.0, y: 3.0 }
    );
}

#[test]
fn projection_reflects_hosted_modules_and_physical_mechanical_features() {
    use boardstudio_core_mirrored_half::project_document;

    let mut value = serde_json::to_value(document()).unwrap();
    value["modules"] = json!([{
        "id":"daughter","definitionId":"daughter","hostBoardId":"source",
        "hostFace":"front","facingFace":"back","at":{"x":3,"y":4},"rotation":20,
        "gap":1,"attachment":"board"
    }]);
    value["hardware"] = json!({"instances":[
        {"id":"left","name":"Left","boardId":"source","half":"left","role":"controller",
         "flipped":false,"mechanical":{
            "boardId":"source","method":"printed",
            "architecture":{"kind":"rigid","integratedPlateFrame":false,"bottomStyle":"shell","middleFrame":false},"plateThickness":1.5,
            "plateFoamThickness":0.5,"pcbThickness":1.6,"bottomFoamThickness":0.4,
            "bottomThickness":3,"plateToPcb":3.5,"wallThickness":2,
            "clearance":0.3,"profiles":[],
            "mounts":[{"id":"mount","at":{"x":3,"y":4},"kind":"hole","holeDiameter":2.2}]
         }},
        {"id":"right","name":"Right","boardId":"destination","half":"right","role":"peripheral","flipped":false}
    ]});
    let doc: ProjectDoc = serde_json::from_value(value).unwrap();
    let projected = project_document(&doc);
    let geometry = projected.geometry();
    let module = &geometry.modules[1];
    assert_eq!(module.host_board_id, "destination");
    assert_eq!(module.at, Vec2 { x: 7.0, y: 4.0 });
    assert_eq!(module.rotation, -20.0);
    let mechanical = geometry.hardware.as_ref().unwrap().instances[1]
        .mechanical
        .as_ref()
        .unwrap();
    assert_eq!(mechanical.board_id, "destination");
    assert_eq!(mechanical.mounts[0].at, Vec2 { x: 7.0, y: 4.0 });
    assert_eq!(projected, project_document(&doc));
}

#[test]
fn local_part_rotation_source_deletion_and_removal_round_trip() {
    use boardstudio_core_engine::model::HalfExceptionState;

    let mut engine = CoreEngine::new();
    let target = "4/pair/part/switch";
    let mut reply = engine.open(document());
    for operation in [
        EditOperation::SetHalfException {
            pair_id: "pair".into(),
            mirror_id: target.into(),
            state: HalfExceptionState::Local,
        },
        EditOperation::SetPartRotation {
            part_id: target.into(),
            rotation: 37.0,
        },
        EditOperation::RemoveParts {
            ids: vec!["switch".into()],
        },
    ] {
        let Ok(CommittedScene { document, .. }) = reply else {
            panic!("{reply:?}")
        };
        reply = engine.commit_edit(EditCommand {
            base_revision: document.revision,
            transaction_id: "edit".into(),
            phase: EditPhase::Commit,
            target_ids: vec![],
            operation,
        });
    }
    let Ok(CommittedScene { scene, document }) = reply else {
        panic!("{reply:?}")
    };
    assert!(document.parts.is_empty());
    assert_eq!(scene.transforms.len(), 1);
    assert_eq!(scene.transforms[0].id, target);
    assert_eq!(scene.transforms[0].pose.rotation, 37.0);
    let result = engine.commit_edit(EditCommand {
        base_revision: document.revision,
        transaction_id: "remove-local".into(),
        phase: EditPhase::Commit,
        target_ids: vec![target.into()],
        operation: EditOperation::RemoveParts {
            ids: vec![target.into()],
        },
    });
    assert!(matches!(result, Ok(CommittedScene { scene, .. }) if scene.transforms.is_empty()));
}

#[test]
fn derived_board_geometry_edits_refuse_without_publishing() {
    let mut engine = CoreEngine::new();
    let opened = engine.open(document());
    let (original, _) = accepted(opened);
    let candidate = json!({"kind":"edit","id":"outline","command":{
        "baseRevision":original.revision,"transactionId":"outline","phase":"commit","targetIds":[],
        "operation":{"kind":"apply-outline-edit","edit":{
            "target":{"kind":"board","boardId":"destination"},"change":{"set-margin":{"margin":4}},
            "seed":1
        }}
    }});
    let refusal: serde_json::Value =
        serde_json::from_str(&engine.request(&candidate.to_string())).unwrap();
    assert_eq!(refusal["kind"], "error");
    assert!(refusal["message"].as_str().unwrap().contains("edit source"));
    let (snapshot, _) = accepted(engine.snapshot());
    assert_eq!(snapshot, original);
}

#[test]
fn mixed_lifecycle_history_and_two_board_unlink_preserve_geometry() {
    use boardstudio_core_engine::model::{
        CompanionPlacementTarget, HalfExceptionState, MirroredCompanionMode, MirroredCompanionTweak,
    };

    let target = "4/pair/part/switch";
    let exception = |state| EditOperation::SetHalfException {
        pair_id: "pair".into(),
        mirror_id: target.into(),
        state,
    };
    for seed in 0..8_u32 {
        let mut engine = CoreEngine::new();
        let mut current = accepted(engine.open(document()));
        let mut random = seed + 1;
        let mut local = false;
        for _ in 0..40 {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = f64::from(random >> 8) / 1024.0;
            let operation = match (random >> 28) % 3 {
                0 => EditOperation::MoveParts {
                    positions: vec![Position {
                        id: "switch".into(),
                        at: Vec2 { x, y: 3.0 },
                    }],
                },
                1 => {
                    local = !local;
                    exception(if local {
                        HalfExceptionState::Local
                    } else {
                        HalfExceptionState::Linked
                    })
                }
                _ if local => {
                    local = false;
                    exception(HalfExceptionState::Linked)
                }
                _ => EditOperation::SetCompanionPlacement {
                    pair_id: "pair".into(),
                    targets: vec![CompanionPlacementTarget::Item {
                        mirror_id: target.into(),
                    }],
                    mode: MirroredCompanionMode::LiteralMirrorWithTweak,
                    tweak: Some(MirroredCompanionTweak {
                        x,
                        y: 3.0,
                        rotation: 20.0,
                    }),
                },
            };
            let next = accepted(engine.commit_edit(EditCommand {
                base_revision: current.0.revision,
                transaction_id: "edit".into(),
                phase: EditPhase::Commit,
                target_ids: vec![],
                operation,
            }));
            let mut undo = accepted(engine.undo());
            undo.0.revision = current.0.revision;
            assert_eq!(undo, current);
            let redo = accepted(engine.redo());
            let mut expected = next;
            expected.0.revision = redo.0.revision;
            assert_eq!(redo, expected);
            current = redo;
        }
        let unlinked = engine.commit_edit(EditCommand {
            base_revision: current.0.revision,
            transaction_id: "unlink".into(),
            phase: EditPhase::Commit,
            target_ids: vec![],
            operation: EditOperation::UnlinkHalves {
                pair_id: "pair".into(),
            },
        });
        let Ok(CommittedScene { scene, document }) = unlinked else {
            panic!("{unlinked:?}")
        };
        assert!(document.mirrored_pairs.is_empty());
        assert_eq!(document.parts.len(), 2);
        assert_eq!(
            scene
                .transforms
                .iter()
                .find(|part| part.id == target)
                .unwrap()
                .pose
                .at,
            current.1
        );
    }
}

#[test]
fn keymap_and_keycap_edits_address_linked_mirror_keys_without_unlocking_geometry() {
    use boardstudio_core_engine::model::{KeyBinding, KeycapKeyChange, KeymapChange};

    let mut doc = document();
    doc.keymap = Some(Default::default());
    let mut engine = CoreEngine::new();
    let (canonical, _) = accepted(engine.open(doc));
    let target = "4/pair/part/switch";
    let edit = |engine: &mut CoreEngine, revision, operation| {
        engine.commit_edit(EditCommand {
            base_revision: revision,
            transaction_id: "edit".into(),
            phase: EditPhase::Commit,
            target_ids: vec![target.into()],
            operation,
        })
    };

    let (canonical, _) = accepted(edit(
        &mut engine,
        canonical.revision,
        EditOperation::EditKeymap {
            change: KeymapChange::Binding {
                layer_id: "base".into(),
                key_id: target.into(),
                binding: KeyBinding::KeyPress {
                    keycode: "Y".into(),
                },
            },
        },
    ));
    assert!(
        canonical.keymap.as_ref().unwrap().layers[0]
            .bindings
            .contains_key(target)
    );
    let (canonical, _) = accepted(edit(
        &mut engine,
        canonical.revision,
        EditOperation::EditKeymap {
            change: KeymapChange::Binding {
                layer_id: "base".into(),
                key_id: target.into(),
                binding: KeyBinding::KeyPress {
                    keycode: "U".into(),
                },
            },
        },
    ));
    assert_eq!(
        canonical.keymap.as_ref().unwrap().layers[0].bindings[target],
        KeyBinding::KeyPress {
            keycode: "U".into()
        }
    );
    let (canonical, _) = accepted(edit(
        &mut engine,
        canonical.revision,
        EditOperation::SetKeycapKey {
            key_id: target.into(),
            change: KeycapKeyChange::Legend {
                value: Some("Y".into()),
            },
        },
    ));
    assert_eq!(canonical.parts.len(), 1, "mirror stays derived");
    assert!(
        canonical
            .keycaps
            .as_ref()
            .unwrap()
            .keys
            .contains_key(target)
    );

    let refusal = move_part(&mut engine, canonical.revision, target, 3.0);
    assert!(matches!(refusal, Err(message) if message.contains("is linked")));
    let unknown = edit(
        &mut engine,
        canonical.revision,
        EditOperation::SetKeycapKey {
            key_id: "4/pair/part/missing".into(),
            change: KeycapKeyChange::Legend { value: None },
        },
    );
    assert!(matches!(unknown, Err(message) if message.contains("Unknown key")));
}

#[test]
fn unlink_preserves_local_matrix_key_pose_across_settlement_undo_and_redo() {
    use boardstudio_core_engine::model::{Layout, Matrix, MatrixCell, Pose2};
    use boardstudio_core_mirrored_half::{MirrorDestination, MirroredPair};

    let mut doc = ProjectDoc::empty("mirror-matrix", "Mirror Matrix");
    let mut v = serde_json::to_value(doc).unwrap();
    v["boards"] = json!([{
        "id": "board", "name": "Board", "partIds": [], "outlineIds": [], "netIds": [], "thickness": 1.6
    }]);
    v["definitions"] = json!([
        {"id":"switch","name":"Switch","kind":"switch","courtyard":[],"pads":[]}
    ]);
    doc = serde_json::from_value(v).unwrap();
    let mut engine = CoreEngine::new();
    engine.open(doc).expect("open empty doc");
    let created = engine
        .commit_edit(EditCommand {
            base_revision: 0,
            transaction_id: "create-matrix".into(),
            phase: EditPhase::Commit,
            target_ids: vec!["m-left".into()],
            operation: EditOperation::SetMatrix {
                matrix: Matrix {
                    id: "m-left".into(),
                    name: None,
                    rows: 1,
                    columns: 1,
                    pitch: Vec2 { x: 19.0, y: 19.0 },
                    origin: Vec2 { x: -40.0, y: 0.0 },
                    definition_id: "switch".into(),
                    part_ids: vec![],
                    board_id: Some("board".into()),
                    mirror: None,
                    rotation: None,
                    edge_gap: None,
                    diode_direction: None,
                    column_layout: vec![],
                    row_layout: vec![],
                    anchor: None,
                    cells: vec![MatrixCell {
                        shift: None,
                        bend: None,
                        deleted: false,
                        row: 0,
                        column: 0,
                        enabled: true,
                        definition_id: None,
                        variant: None,
                        offset: None,
                        rotation: None,
                        assemblies: vec![],
                    }],
                },
                definitions: None,
            },
        })
        .expect("create matrix");
    let mut paired = created.document;
    paired.layouts = vec![
        Layout {
            id: "left".into(),
            name: "Left".into(),
            board_id: "board".into(),
            matrix_ids: vec!["m-left".into()],
            part_ids: vec![],
        },
        Layout {
            id: "right".into(),
            name: "Right".into(),
            board_id: "board".into(),
            matrix_ids: vec![],
            part_ids: vec![],
        },
    ];
    paired.mirrored_pairs.push(MirroredPair {
        id: "pair-1".into(),
        source: MirrorDestination::SameBoardLayout("left".into()),
        destination: MirrorDestination::SameBoardLayout("right".into()),
        mapping: Pose2 {
            at: Vec2 { x: 100.0, y: 0.0 },
            rotation: 0.0,
        },
        overrides: vec![],
    });
    let reopened = engine.open(paired).expect("reopen paired matrix");
    let source_key = reopened.document.matrices[0].part_ids[0].clone();
    let local_key = reopened
        .scene
        .transforms
        .iter()
        .find(|p| p.id != source_key)
        .expect("mirrored matrix key transform")
        .id
        .clone();
    let rev = engine
        .commit_edit(EditCommand {
            base_revision: reopened.document.revision,
            transaction_id: "make-local".into(),
            phase: EditPhase::Commit,
            target_ids: vec![local_key.clone()],
            operation: EditOperation::SetHalfException {
                pair_id: "pair-1".into(),
                mirror_id: local_key.clone(),
                state: boardstudio_core_engine::model::HalfExceptionState::Local,
            },
        })
        .expect("make mirror key local")
        .document
        .revision;
    let rev = engine
        .commit_edit(EditCommand {
            base_revision: rev,
            transaction_id: "move-local".into(),
            phase: EditPhase::Commit,
            target_ids: vec![local_key.clone()],
            operation: EditOperation::MoveParts {
                positions: vec![Position {
                    id: local_key.clone(),
                    at: Vec2 { x: 155.5, y: 23.25 },
                }],
            },
        })
        .expect("move local key")
        .document
        .revision;
    let moved_rotated = engine
        .commit_edit(EditCommand {
            base_revision: rev,
            transaction_id: "rotate-local".into(),
            phase: EditPhase::Commit,
            target_ids: vec![local_key.clone()],
            operation: EditOperation::SetPartRotation {
                part_id: local_key.clone(),
                rotation: 37.5,
            },
        })
        .expect("rotate local key");
    let expected_pose = Pose2 {
        at: Vec2 { x: 155.5, y: 23.25 },
        rotation: 37.5,
    };

    let unlinked = engine
        .commit_edit(EditCommand {
            base_revision: moved_rotated.document.revision,
            transaction_id: "unlink".into(),
            phase: EditPhase::Commit,
            target_ids: vec!["pair-1".into()],
            operation: EditOperation::UnlinkHalves {
                pair_id: "pair-1".into(),
            },
        })
        .expect("unlink halves with local key");
    assert!(unlinked.document.mirrored_pairs.is_empty());
    assert_eq!(
        unlinked
            .document
            .parts
            .iter()
            .find(|p| p.id == local_key)
            .unwrap()
            .pose,
        expected_pose
    );
    assert_eq!(
        unlinked
            .scene
            .transforms
            .iter()
            .find(|p| p.id == local_key)
            .unwrap()
            .pose,
        expected_pose
    );

    let undone = engine.undo().expect("undo unlink");
    assert_eq!(undone.document.mirrored_pairs.len(), 1);
    assert_eq!(
        undone
            .scene
            .transforms
            .iter()
            .find(|p| p.id == local_key)
            .unwrap()
            .pose,
        expected_pose
    );

    let redone = engine.redo().expect("redo unlink");
    assert!(redone.document.mirrored_pairs.is_empty());
    assert_eq!(
        redone
            .document
            .parts
            .iter()
            .find(|p| p.id == local_key)
            .unwrap()
            .pose,
        expected_pose
    );
    assert_eq!(
        redone
            .scene
            .transforms
            .iter()
            .find(|p| p.id == local_key)
            .unwrap()
            .pose,
        expected_pose
    );
}
