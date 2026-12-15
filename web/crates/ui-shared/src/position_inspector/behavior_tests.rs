use super::*;
use boardstudio_application::{CoreEngine, SessionEpoch, SnapshotToken};
use boardstudio_web_runtime::test_support::TestDoc;
use std::sync::Arc;

fn snapshot(document: ProjectDoc) -> AcceptedSnapshot {
    let opened = CoreEngine::new().open(document).expect("fixture opens");
    AcceptedSnapshot {
        token: SnapshotToken(1),
        session_epoch: SessionEpoch(1),
        document: Arc::new(opened.document),
        scene: Arc::new(opened.scene),
    }
}

fn two_parts() -> ProjectDoc {
    TestDoc::new("doc")
        .board("board", &["a", "b"])
        .part("a", 0.0, 0.0)
        .part("b", 10.0, 5.0)
        .build()
}

fn resolve(document: ProjectDoc, ids: &[&str], board: &str, x: f64, y: f64) -> Resolution {
    move_parts_resolver(
        ids.iter().map(|id| (*id).to_owned()).collect(),
        board.into(),
        x,
        y,
        "tx".into(),
    )
    .resolve(&snapshot(document))
}

#[test]
fn axis_text_must_be_a_finite_number() {
    assert_eq!(parse_axis(" 12.5 ", "X"), Ok(12.5));
    for bad in ["", "abc", "NaN", "inf"] {
        assert!(parse_axis(bad, "X").unwrap_err().contains('X'), "{bad}");
    }
}

#[test]
fn locked_and_matrix_driven_parts_cannot_be_moved() {
    let mut document = two_parts();
    assert_eq!(part_locked_or_generated_reason(&document, "a"), None);
    assert_eq!(part_locked_or_generated_reason(&document, "missing"), None);
    document.matrices = serde_json::from_value(serde_json::json!([{
        "id": "keys", "boardId": "board", "definitionId": document.parts[1].definition_id,
        "rows": 1, "columns": 1, "pitch": {"x": 19, "y": 19}, "origin": {"x": 10, "y": 5},
        "partIds": ["b"]
    }]))
    .unwrap();
    assert!(matches!(
        resolve(document.clone(), &["a", "b"], "board", 3.0, 4.0),
        Resolution::Retire(reason) if reason.contains("matrix")
    ));
    document.parts[0].locked = Some(true);
    assert!(
        part_locked_or_generated_reason(&document, "a")
            .unwrap()
            .contains("Locked")
    );
}

#[test]
fn moving_parts_shifts_every_selected_part_by_the_anchor_delta() {
    let Resolution::Submit(command) = resolve(two_parts(), &["a", "b"], "board", 3.0, 4.0) else {
        panic!("expected a submitted move");
    };
    assert_eq!(command.transaction_id, "tx");
    let EditOperation::MoveParts { positions } = command.operation else {
        panic!("expected MoveParts");
    };
    let at: Vec<_> = positions
        .iter()
        .map(|p| (p.id.as_str(), p.at.x, p.at.y))
        .collect();
    assert_eq!(at, [("a", 3.0, 4.0), ("b", 13.0, 9.0)]);
    assert!(matches!(
        resolve(two_parts(), &["a", "b"], "board", 0.0, 0.0),
        Resolution::Unchanged
    ));
}

#[test]
fn moves_are_retired_when_their_targets_are_gone_foreign_or_locked() {
    let retired = |resolution| matches!(resolution, Resolution::Retire(_));
    assert!(retired(resolve(
        two_parts(),
        &["missing"],
        "board",
        1.0,
        1.0
    )));
    assert!(retired(resolve(
        two_parts(),
        &["a"],
        "other-board",
        1.0,
        1.0
    )));
    let mut document = two_parts();
    document.boards[0].part_ids.retain(|id| id != "b");
    assert!(retired(resolve(document, &["a", "b"], "board", 1.0, 1.0)));
    let mut locked = two_parts();
    locked.parts[1].locked = Some(true);
    assert!(retired(resolve(locked, &["a", "b"], "board", 1.0, 1.0)));
}
