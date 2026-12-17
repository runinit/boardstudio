//! Ticket 03: the public Core boundary refuses over-budget constraint traversal
//! on Open and edit without changing accepted state.
use crate::support::fixture::{self, apply_command, open_json};
use boardstudio_core::CoreEngine;
use boardstudio_core::electrical::ElectricalMode;
use boardstudio_core::model::{
    Constraint, ConstraintEndpoint, ConstraintRelation, EditCommand, EditOperation, EditPhase, Vec2,
};
use serde_json::{Value, json};

/// Mirrors Core's private budget so this public-boundary test pins the documented value.
const MAX_DEPENDENCY_DEPTH: usize = 256;

/// A linear chain whose lexicographically first target depends on every later
/// part: `p00000 -> p00001 -> ...`. `BTreeMap` target iteration starts at
/// `p00000`, so memoization cannot resolve predecessors first and hide the depth.
fn chain_document(count: usize, with_board: bool) -> Value {
    let mut document = serde_json::to_value(boardstudio_core::model::ProjectDoc::empty(
        "constraint-depth",
        "Constraint depth",
    ))
    .unwrap();
    document["definitions"] = json!([{
        "id":"def","name":"Switch","kind":"switch","courtyard":[],"pads":[]
    }]);
    let parts: Vec<Value> = (0..count)
        .map(|index| {
            json!({
                "id": format!("p{index:05}"),
                "definitionId": "def",
                "reference": format!("SW{index}"),
                "pose": {"at": {"x": index as f64 * 10.0, "y": 0.0}, "rotation": 0.0},
                "side": "front"
            })
        })
        .collect();
    document["parts"] = json!(parts);
    let constraints: Vec<Value> = (0..count.saturating_sub(1))
        .map(|index| {
            json!({
                "kind": "framed",
                "id": format!("c{index:05}"),
                "source": {"kind": "part", "partId": format!("p{:05}", index + 1)},
                "target": {"kind": "part", "partId": format!("p{index:05}")},
                "relation": {"kind": "offset", "offset": {"x": 10.0, "y": 0.0}, "rotation": 0.0}
            })
        })
        .collect();
    document["constraints"] = json!(constraints);
    if with_board {
        document["boards"] = json!([{
            "id":"board","name":"Board","outlineIds":[],"partIds":[],"netIds":[],
            "thickness":1.6
        }]);
    }
    document
}

fn open(engine: &mut CoreEngine, document: &Value) -> Result<Value, String> {
    open_json(engine, document)
}

fn snapshot(engine: &mut CoreEngine) -> Value {
    fixture::snapshot_json(engine).expect("snapshot")["document"].clone()
}

fn commit(
    engine: &mut CoreEngine,
    id: &str,
    revision: u64,
    target_ids: &[&str],
    operation: EditOperation,
) -> Result<Value, String> {
    apply_command(
        engine,
        EditCommand {
            base_revision: revision,
            transaction_id: id.into(),
            phase: EditPhase::Commit,
            target_ids: target_ids.iter().map(|id| id.to_string()).collect(),
            operation,
        },
    )
}

fn set_wiring_direct() -> EditOperation {
    EditOperation::SetWiringMode {
        board_id: "board".into(),
        mode: ElectricalMode::Direct,
    }
}

#[test]
fn deeply_acyclic_open_is_refused_without_overflowing_the_native_stack() {
    let mut engine = CoreEngine::new();
    let error = open(&mut engine, &chain_document(12_000, false)).unwrap_err();
    assert!(error.contains("depth exceeds"), "{error}");
    assert_eq!(snapshot(&mut engine)["revision"], 0);
}

#[test]
fn at_budget_open_succeeds_and_an_edit_above_budget_is_refused_atomically() {
    let mut document = chain_document(MAX_DEPENDENCY_DEPTH, true);
    document["parts"].as_array_mut().unwrap().push(json!({
        "id":"extra","definitionId":"def","reference":"SW-extra",
        "pose":{"at":{"x":-10.0,"y":0.0},"rotation":0.0},"side":"front"
    }));
    let mut engine = CoreEngine::new();
    open(&mut engine, &document).expect("open");

    let committed =
        commit(&mut engine, "commit", 0, &["board"], set_wiring_direct()).expect("commit");
    assert_eq!(committed["scene"]["revision"], 1);
    let accepted = snapshot(&mut engine);

    let refused = commit(
        &mut engine,
        "deep-edit",
        1,
        &["extra"],
        EditOperation::SetConstraint {
            constraint: Constraint::Framed {
                id: "deep".into(),
                source: ConstraintEndpoint::Part {
                    part_id: "p00000".into(),
                },
                target: ConstraintEndpoint::Part {
                    part_id: "extra".into(),
                },
                relation: ConstraintRelation::Offset {
                    offset: Vec2 { x: 10.0, y: 0.0 },
                    rotation: 0.0,
                },
            },
        },
    )
    .unwrap_err();
    assert!(refused.contains("depth exceeds"), "{refused}");
    assert_eq!(snapshot(&mut engine), accepted);

    let undone = fixture::undo_json(&mut engine).expect("undo");
    assert_eq!(undone["scene"]["revision"], 2);
    assert!(undone["document"].get("hardware").is_none());
}

#[test]
fn refused_deep_open_preserves_the_accepted_document_and_history() {
    let mut engine = CoreEngine::new();
    let mut accepted_document = chain_document(MAX_DEPENDENCY_DEPTH, true);
    accepted_document["revision"] = json!(4);
    open(&mut engine, &accepted_document).expect("open");
    assert_eq!(
        commit(&mut engine, "commit", 4, &["board"], set_wiring_direct(),).expect("commit")["scene"]
            ["revision"],
        5
    );
    let accepted = snapshot(&mut engine);

    let mut deep = chain_document(MAX_DEPENDENCY_DEPTH + 1, true);
    deep["revision"] = json!(accepted["revision"]);
    let refused = open(&mut engine, &deep).unwrap_err();
    assert!(refused.contains("depth"), "{refused}");
    assert_eq!(snapshot(&mut engine), accepted);

    let undone = fixture::undo_json(&mut engine).expect("undo");
    assert_eq!(undone["scene"]["revision"], 6);
    assert!(undone["document"].get("hardware").is_none());
}

#[test]
fn cycle_detection_keeps_precedence_over_the_depth_budget() {
    let count = MAX_DEPENDENCY_DEPTH;
    let mut document = chain_document(count, false);
    let constraints = document["constraints"].as_array_mut().unwrap();
    constraints.push(json!({
        "kind":"framed","id":"cycle",
        "source":{"kind":"part","partId":format!("p{:05}", 0)},
        "target":{"kind":"part","partId":format!("p{:05}", count - 1)},
        "relation":{"kind":"offset","offset":{"x":10,"y":0},"rotation":0}
    }));
    let mut engine = CoreEngine::new();
    let error = open(&mut engine, &document).unwrap_err();
    assert!(error.contains("cycle"), "{error}");
}
