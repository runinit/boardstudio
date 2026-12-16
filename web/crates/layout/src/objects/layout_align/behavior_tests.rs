use super::*;
use boardstudio_application::{CoreEngine, SessionEpoch, SnapshotToken};
use boardstudio_model::model::EditOperation;
use boardstudio_web_runtime::test_support::TestDoc;
use std::sync::Arc;

fn document(b_x: f64) -> ProjectDoc {
    let mut doc = TestDoc::new("doc")
        .board("board", &["a", "b"])
        .part("a", 0.0, 0.0)
        .part("b", b_x, 10.0)
        .build();
    for part in &mut doc.parts {
        part.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    }
    doc
}

fn snapshot(doc: ProjectDoc) -> AcceptedSnapshot {
    let opened = CoreEngine::new().open(doc).expect("fixture opens");
    AcceptedSnapshot {
        token: SnapshotToken(1),
        session_epoch: SessionEpoch(1),
        document: Arc::new(opened.document),
        scene: Arc::new(opened.scene),
    }
}

fn component(part: &str) -> TreeContext {
    TreeContext::Component {
        part_id: Some(part.into()),
        matrix_id: None,
        row: None,
        column: None,
        assembly_id: None,
    }
}

fn align(doc: ProjectDoc, moving: &[&str], reference: &str, command: AlignCommand) -> Resolution {
    align_resolver(
        component(moving[0]),
        moving.iter().map(|id| (*id).to_owned()).collect(),
        reference.into(),
        command,
    )
    .resolve(&snapshot(doc))
}

#[test]
fn aligning_moves_the_selection_by_the_envelope_delta_and_noops_when_already_aligned() {
    match align(document(30.0), &["b"], "a", AlignCommand::Left) {
        Resolution::Submit(command) => match command.operation {
            EditOperation::MoveParts { positions } => {
                assert_eq!(positions.len(), 1);
                assert_eq!(
                    (positions[0].id.as_str(), positions[0].at),
                    ("b", Vec2 { x: 0.0, y: 10.0 })
                );
            }
            other => panic!("unexpected operation {other:?}"),
        },
        other => panic!("expected a submitted move, got {other:?}"),
    }
    assert!(matches!(
        align(document(0.0), &["b"], "a", AlignCommand::Left),
        Resolution::Unchanged
    ));
    assert!(matches!(
        align(document(0.0), &["b"], "a", AlignCommand::CenterX),
        Resolution::Unchanged
    ));
}

#[test]
fn alignment_is_retired_when_a_participant_is_gone_locked_or_unmeasurable() {
    let retired = |resolution| matches!(resolution, Resolution::Retire(_));
    assert!(retired(align(
        document(30.0),
        &["b"],
        "gone",
        AlignCommand::Top
    )));
    assert!(retired(align(
        document(30.0),
        &["gone"],
        "a",
        AlignCommand::Top
    )));
    let mut locked = document(30.0);
    locked.parts[1].locked = Some(true);
    assert!(retired(align(locked, &["b"], "a", AlignCommand::Top)));
    let mut unmeasurable = document(30.0);
    unmeasurable.parts[0].keycap = Some(Vec2 { x: 0.0, y: 0.0 });
    assert!(retired(align(unmeasurable, &["b"], "a", AlignCommand::Top)));
}

#[test]
fn envelope_validation_names_the_unsupported_participant() {
    let doc = document(30.0);
    let moving: Vec<&Part> = vec![&doc.parts[1]];
    assert!(matches!(validate_envelopes(&doc, &moving, None), Ok(None)));
    assert!(matches!(
        validate_envelopes(&doc, &moving, Some("a")),
        Ok(Some(_))
    ));
    assert!(
        validate_envelopes(&doc, &moving, Some("gone"))
            .unwrap_err()
            .contains("reference")
    );
    let mut bare = doc.clone();
    bare.parts[1].keycap = Some(Vec2 { x: 0.0, y: 0.0 });
    let moving: Vec<&Part> = vec![&bare.parts[1]];
    assert!(
        validate_envelopes(&bare, &moving, None)
            .unwrap_err()
            .contains(&bare.parts[1].reference)
    );
}

#[test]
fn locked_parts_block_alignment_and_a_selection_needs_members_to_link() {
    let mut doc = document(30.0);
    assert!(!is_locked_or_driven(
        &doc,
        &doc.parts.iter().collect::<Vec<_>>()
    ));
    doc.parts[0].locked = Some(true);
    assert!(is_locked_or_driven(
        &doc,
        &doc.parts.iter().collect::<Vec<_>>()
    ));
    let outline = TreeContext::Board {
        board_id: "board".into(),
    };
    assert!(linked_selection(
        &outline,
        &["a".into()],
        &doc,
        &[],
        "board"
    ));
    assert!(!linked_selection(&outline, &[], &doc, &[], "board"));
    // A component outside any matrix has no linked partner selection.
    assert!(!linked_selection(
        &component("a"),
        &["a".into()],
        &doc,
        &[],
        "board"
    ));
}

#[test]
fn linked_partner_parts_excludes_mirrored_pair_counterparts_and_keeps_unpaired() {
    use boardstudio_model::mirrored_half::{
        MirrorDestination, MirroredPair, mirrored_matrix_id, mirrored_part_id,
    };
    use boardstudio_model::model::{Layout, Matrix, MatrixCell, Pose2};

    let mut doc = TestDoc::new("paired-align")
        .board("board", &["free-key"])
        .part("free-key", 120.0, 0.0)
        .build();
    doc.definitions.push(
        serde_json::from_value(serde_json::json!({
            "id": "switch", "name": "Switch", "kind": "switch",
            "courtyard": [{"x": -3.0, "y": -3.0}, {"x": 3.0, "y": -3.0}, {"x": 3.0, "y": 3.0}],
            "pads": []
        }))
        .unwrap(),
    );
    let mut engine = CoreEngine::new();
    engine.open(doc).expect("open doc");
    let created = engine
        .commit_edit(boardstudio_model::model::EditCommand {
            base_revision: 0,
            transaction_id: "add-matrix".into(),
            phase: boardstudio_model::model::EditPhase::Commit,
            target_ids: vec!["m-left".into()],
            operation: EditOperation::SetMatrix {
                matrix: Matrix {
                    id: "m-left".into(),
                    name: None,
                    rows: 1,
                    columns: 1,
                    pitch: Vec2 { x: 19.0, y: 19.0 },
                    origin: Vec2::default(),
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
                        assemblies_local: None,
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
            mirror_link: None,
        },
        Layout {
            id: "right".into(),
            name: "Right".into(),
            board_id: "board".into(),
            matrix_ids: vec![],
            part_ids: vec![],
            mirror_link: None,
        },
    ];
    paired.mirrored_pairs.push(MirroredPair {
        id: "pair-1".into(),
        source: MirrorDestination::SameBoardLayout("left".into()),
        destination: MirrorDestination::SameBoardLayout("right".into()),
        mapping: Pose2 {
            at: Vec2 { x: 200.0, y: 0.0 },
            rotation: 0.0,
        },
        overrides: vec![],
    });
    let opened = engine.open(paired).expect("reopen paired");
    let resolved = boardstudio_application::resolved_document(&opened.document);
    let source_part = opened
        .document
        .matrices
        .iter()
        .find(|m| m.id == "m-left")
        .unwrap()
        .part_ids[0]
        .clone();
    let partner_matrix = mirrored_matrix_id("pair-1", "m-left");
    let partner_part = mirrored_part_id(
        &opened.document,
        &opened.document.mirrored_pairs[0],
        &source_part,
    );
    let scope = Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: opened.document.id.clone(),
        board_id: "board".into(),
        instance_id: None,
    };

    assert_eq!(
        linked_partner_parts(
            &resolved,
            &opened.scene.matrix_scenes,
            &scope,
            &TreeContext::Matrix {
                matrix_id: "m-left".into(),
            },
            std::slice::from_ref(&source_part),
        ),
        BTreeSet::from([partner_part.clone()])
    );
    assert_eq!(
        linked_partner_parts(
            &resolved,
            &opened.scene.matrix_scenes,
            &scope,
            &TreeContext::Matrix {
                matrix_id: partner_matrix,
            },
            std::slice::from_ref(&partner_part),
        ),
        BTreeSet::from([source_part])
    );
    assert!(
        linked_partner_parts(
            &resolved,
            &opened.scene.matrix_scenes,
            &scope,
            &TreeContext::Component {
                part_id: Some("free-key".into()),
                matrix_id: None,
                row: None,
                column: None,
                assembly_id: None,
            },
            &["free-key".into()],
        )
        .is_empty()
    );
}
