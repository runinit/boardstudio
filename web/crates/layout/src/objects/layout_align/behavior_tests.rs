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
