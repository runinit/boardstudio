//! Ticket 01: document admission rejects ambiguous identities and revision
//! exhaustion before any accepted state or history changes.
use crate::support::fixture::{self, open_json};
use crate::support::query::{arr, empty_project};
use crate::support::session::{
    builders::{layout_record, unconstrained},
    commit_to, snapshot_doc,
};
use boardstudio_core::CoreEngine;
use boardstudio_core::electrical::ElectricalMode;
use boardstudio_core::model::{
    EditOperation, HalfExceptionState, Matrix, MatrixPlacementChange, Part, Vec2,
};
use serde_json::{Value, json};

fn baseline() -> Value {
    let mut document = empty_project("document-integrity", "Document integrity");
    document["definitions"] = json!([{
        "id": "def", "name": "Switch", "kind": "switch",
        "courtyard": [], "pads": []
    }]);
    document["parts"] = json!([
        {"id":"a","definitionId":"def","reference":"SW1","pose":{"at":{"x":0,"y":0},"rotation":0},"side":"front"},
        {"id":"b","definitionId":"def","reference":"SW2","pose":{"at":{"x":19,"y":0},"rotation":0},"side":"front"}
    ]);
    document["boards"] = json!([{
        "id":"board","name":"Board","outlineIds":[],"partIds":["a","b"],"netIds":[],
        "thickness":1.6
    }]);
    document["matrices"] = json!([{
        "id":"matrix","rows":1,"columns":2,"pitch":{"x":19,"y":19},"origin":{"x":0,"y":0},
        "definitionId":"def","partIds":["a","b"],"boardId":"board"
    }]);
    document["nets"] = json!([{"id":"net","name":"Net","pins":[]}]);
    document["constraints"] = json!([{
        "kind":"framed","id":"constraint",
        "source":{"kind":"part","partId":"a"},
        "target":{"kind":"part","partId":"b"},
        "relation":{"kind":"offset","offset":{"x":19,"y":0},"rotation":0}
    }]);
    document
}

fn set_wiring(
    engine: &mut CoreEngine,
    id: &str,
    revision: u64,
    mode: &str,
) -> Result<Value, String> {
    commit_to(
        engine,
        id,
        revision,
        &["board"],
        EditOperation::SetWiringMode {
            board_id: "board".into(),
            mode: if mode == "direct" {
                ElectricalMode::Direct
            } else {
                ElectricalMode::Matrix
            },
        },
    )
}

fn duplicate(document: &mut Value, collection: &str) {
    let entries = document[collection].as_array_mut().unwrap();
    let first = entries[0].clone();
    entries.push(first);
}

fn assert_error(reply: &Result<Value, String>) {
    assert!(reply.is_err(), "expected an error, got {reply:?}");
}

/// A refusal for the stated reason, not merely any refusal.
fn assert_refused(reply: &Result<Value, String>, reason: &str) {
    assert_error(reply);
    let message = reply.as_ref().unwrap_err();
    assert!(
        message.contains(reason),
        "expected a refusal containing {reason:?}, got {message:?}"
    );
}

#[test]
fn grouped_v7_records_and_layout_membership_round_trip_through_core() {
    let mut document = baseline();
    document["formatVersion"] = json!(10);
    document["constraints"] = json!([]);
    document["matrices"][0]["columnLayout"] = json!([
        {"rotation": 90.0}, {"spread": 30.0, "stagger": 4.0, "offset": {"x": 2.0, "y": 0.0}}
    ]);
    document["matrices"][0]["rowLayout"] = json!([
        {"shift": {"x": 3.0, "y": 0.0}, "bend": 90.0, "offset": {"x": 1.0, "y": 0.0}}
    ]);
    document["layouts"] = json!([layout_record(&["matrix"])]);
    let mut engine = CoreEngine::new();
    let reply = open_json(&mut engine, &document).expect("grouped");
    let saved = snapshot_doc(&mut engine);
    assert_eq!(saved["formatVersion"], 10);
    assert_eq!(
        saved["matrices"][0]["columnLayout"],
        document["matrices"][0]["columnLayout"]
    );
    assert_eq!(
        saved["matrices"][0]["rowLayout"],
        document["matrices"][0]["rowLayout"]
    );
    assert_eq!(saved["layouts"][0]["matrixIds"], json!(["matrix"]));
    let projected = &reply["scene"]["matrixScenes"][0]["cells"];
    let near = |value: &Value, x: f64, y: f64| {
        assert!((value["pose"]["at"]["x"].as_f64().unwrap() - x).abs() < 1e-9);
        assert!((value["pose"]["at"]["y"].as_f64().unwrap() - y).abs() < 1e-9);
    };
    near(&projected[0], -1.0, 3.0);
    near(&projected[1], 33.0, 7.0);
    open_json(&mut CoreEngine::new(), &saved).expect("round-trip");
    let mut old = document;
    old["formatVersion"] = json!(6);
    assert_error(&open_json(&mut engine, &old));
    assert_eq!(snapshot_doc(&mut engine), saved);
}

#[test]
fn grouped_layout_validation_refuses_bad_lists_and_unresolved_anchors_atomically() {
    let mut document = unconstrained(baseline());
    document["layouts"] = json!([layout_record(&["matrix"])]);
    let mut engine = CoreEngine::new();
    open_json(&mut engine, &document).expect("valid");
    let accepted = snapshot_doc(&mut engine);
    for (field, value, reason) in [
        (
            "columnLayout",
            json!([{}, {}, {}]),
            "layout list exceeds axis count",
        ),
        (
            "rowLayout",
            json!([{}, {}]),
            "layout list exceeds axis count",
        ),
        (
            "columnLayout",
            json!([{"spread": 0.0}]),
            "no Spread or Padding at axis zero",
        ),
        (
            "rowLayout",
            json!([{"padding": -2.0}]),
            "no Spread or Padding at axis zero",
        ),
        (
            "anchor",
            json!({"matrixId": "missing", "row": 0, "column": 0}),
            "anchor target missing is missing",
        ),
        (
            "anchor",
            json!({"matrixId": "matrix", "row": 0, "column": 0}),
            "Matrix anchor cycle at matrix",
        ),
    ] {
        let mut invalid = document.clone();
        invalid["matrices"][0][field] = value;
        assert_refused(&open_json(&mut engine, &invalid), reason);
        assert_eq!(snapshot_doc(&mut engine), accepted);
    }
    let mut empty = document;
    empty["layouts"][0]["matrixIds"] = json!([]);
    assert_refused(
        &open_json(&mut engine, &empty),
        "Layout matrix membership must be nonempty",
    );
    assert_eq!(snapshot_doc(&mut engine), accepted);
}

#[test]
fn rigid_column_translation_uses_steps_under_bend_and_preserves_other_columns() {
    let document = unconstrained(baseline());
    let mut engine = CoreEngine::new();
    open_json(&mut engine, &document).expect("start");
    let mut matrix = document["matrices"][0].clone();
    matrix["rows"] = json!(2);
    matrix["columns"] = json!(3);
    matrix["columnLayout"] = json!([{"splay": 12.0}, {"rotation": 18.0}]);
    matrix["rowLayout"] = json!([{"bend": 30.0}]);
    let mut accepted = fixture::commit_op(
        &mut engine,
        "setup",
        0,
        &[],
        EditOperation::SetMatrix {
            matrix: serde_json::from_value::<Matrix>(matrix).expect("matrix fixture"),
            definitions: None,
        },
    )
    .expect("setup");
    for column in 0..3 {
        let edited = fixture::commit_op(
            &mut engine,
            "align",
            accepted["document"]["revision"].as_u64().unwrap(),
            &[],
            EditOperation::SetMatrixPlacement {
                matrix_id: "matrix".into(),
                change: MatrixPlacementChange::ColumnTranslation {
                    column,
                    delta: Vec2 { x: 3.0, y: 4.0 },
                },
            },
        )
        .expect("align");
        for row in 0..2 {
            for other in 0..3 {
                let id = format!("matrix/matrix/r{row}c{other}");
                let pose = |reply: &Value| {
                    arr(&reply["document"]["parts"])
                        .iter()
                        .find(|part| part["id"] == id)
                        .unwrap()["pose"]
                        .clone()
                };
                let before = pose(&accepted);
                let after = pose(&edited);
                for (axis, amount) in [("x", 3.0), ("y", 4.0)] {
                    let expected = before["at"][axis].as_f64().unwrap()
                        + if other == column { amount } else { 0.0 };
                    assert!((after["at"][axis].as_f64().unwrap() - expected).abs() < 1e-9);
                }
                assert_eq!(after["rotation"], before["rotation"]);
            }
        }
        accepted = edited;
    }
}

#[test]
fn explicit_steps_survive_pitch_edits_and_compaction_drops_only_removed_records() {
    let mut document = unconstrained(baseline());
    document["parameters"]["unrelated"] = json!({"keep": [1, 2, 3]});
    let mut engine = CoreEngine::new();
    open_json(&mut engine, &document).expect("steps");
    let mut matrix = document["matrices"][0].clone();
    matrix["rows"] = json!(4);
    matrix["columns"] = json!(4);
    matrix["columnLayout"] = json!([{}, {"spread": -5.0, "stagger": 2.0}, {"spread": 30.0}]);
    matrix["rowLayout"] = json!([{}, {"padding": 0.0}, {"padding": -4.0}]);
    let set = |engine: &mut CoreEngine, revision: u64, matrix: Value| {
        fixture::commit_op(
            engine,
            "steps",
            revision,
            &[],
            EditOperation::SetMatrix {
                matrix: serde_json::from_value::<Matrix>(matrix).expect("matrix fixture"),
                definitions: None,
            },
        )
        .expect("steps")
    };
    let initial = set(&mut engine, 0, matrix);
    let mut matrix = initial["document"]["matrices"][0].clone();
    matrix["pitch"] = json!({"x":40.0,"y":50.0});
    let pitched = set(&mut engine, 1, matrix);
    let key = |reply: &Value, row: u32, column: u32| {
        arr(&reply["scene"]["matrixScenes"][0]["cells"])
            .iter()
            .find(|cell| cell["row"] == row && cell["column"] == column)
            .unwrap()["pose"]["at"]
            .clone()
    };
    assert_eq!(key(&pitched, 2, 2), json!({"x":25.0,"y":-2.0}));
    assert_eq!(key(&pitched, 3, 3), json!({"x":65.0,"y":48.0}));
    let mut matrix = pitched["document"]["matrices"][0].clone();
    matrix["rows"] = json!(2);
    matrix["columns"] = json!(2);
    let shrunk = set(&mut engine, 2, matrix);
    assert_eq!(
        arr(&shrunk["document"]["matrices"][0]["columnLayout"]).len(),
        2
    );
    assert_eq!(
        arr(&shrunk["document"]["matrices"][0]["rowLayout"]).len(),
        2
    );
    let mut matrix = shrunk["document"]["matrices"][0].clone();
    matrix["rows"] = json!(4);
    matrix["columns"] = json!(4);
    let grown = set(&mut engine, 3, matrix);
    assert_eq!(key(&grown, 2, 2), json!({"x":35.0,"y":52.0}));
    let compacted = fixture::commit_op(
        &mut engine,
        "remove-first-column",
        4,
        &[],
        EditOperation::RemoveMatrixColumn {
            matrix_id: "matrix".into(),
            column: 0,
        },
    )
    .expect("remove-first-column");
    assert!(
        compacted["document"]["matrices"][0]["columnLayout"][0]
            .get("spread")
            .is_none()
    );
    assert_eq!(key(&compacted, 0, 0), json!({"x":0.0,"y":2.0}));
    assert_eq!(
        compacted["document"]["parameters"]["unrelated"],
        document["parameters"]["unrelated"]
    );
}

#[test]
fn incompatible_and_malformed_format_inputs_refuse_and_preserve_history() {
    use boardstudio_core::document_format::CURRENT_VERSION;

    for route in ["open", "replace"] {
        let mut engine = CoreEngine::new();
        open_json(&mut engine, &baseline()).expect("open");
        let committed = fixture::commit_op(
            &mut engine,
            "wiring",
            0,
            &[],
            EditOperation::SetWiringMode {
                board_id: "board".into(),
                mode: ElectricalMode::Direct,
            },
        )
        .expect("wiring");
        assert_eq!(committed["scene"]["revision"], 1);
        let accepted = snapshot_doc(&mut engine);

        let mut cases: Vec<(Value, &str)> = vec![
            json!(CURRENT_VERSION - 1),
            json!(CURRENT_VERSION + 1),
            json!(0),
            json!("7"),
            json!(null),
            json!(7.5),
            json!(-1),
            json!(true),
            json!([7]),
        ]
        .into_iter()
        .map(|version| {
            let mut candidate = baseline();
            candidate["formatVersion"] = version;
            (candidate, "formatVersion")
        })
        .collect();

        let mut missing = baseline();
        missing.as_object_mut().unwrap().remove("formatVersion");
        cases.push((missing, "formatVersion"));

        let mut foreign = baseline();
        foreign["format"] = json!("boardstudio/v1");
        foreign["formatVersion"] = json!(6);
        cases.push((foreign, "Unsupported"));
        cases.push((json!([]), "formatVersion"));

        for (candidate, explanation) in cases {
            let reply = if route == "open" {
                open_json(&mut engine, &candidate)
            } else {
                fixture::replace_json(
                    &mut engine,
                    "refused",
                    accepted["revision"].as_u64().unwrap(),
                    &[],
                    &candidate,
                )
            };
            assert_refused(&reply, explanation);
            assert_eq!(snapshot_doc(&mut engine), accepted, "{route} changed state");
        }
        fixture::undo_json(&mut engine)
            .unwrap_or_else(|message| panic!("{route} cleared Undo: {message}"));
        let redone = fixture::redo_json(&mut engine)
            .unwrap_or_else(|message| panic!("{route} cleared Redo: {message}"));
        let mut restored = redone["document"].clone();
        restored["revision"] = accepted["revision"].clone();
        assert_eq!(restored, accepted, "{route} changed history contents");
    }
}

#[test]
fn malformed_json_text_is_refused_without_changing_accepted_state() {
    let mut engine = CoreEngine::new();
    open_json(&mut engine, &baseline()).expect("open");
    let accepted = snapshot_doc(&mut engine);
    for text in ["{not json", "{\"kind\":\"open\",\"document\":{\"format\":"] {
        // The typed boundary never sees malformed text: JSON parsing refuses
        // it before any engine entry point runs.
        let parsed = serde_json::from_str::<Value>(text);
        assert!(parsed.is_err(), "expected a parse refusal for {text}");
        assert_error(&parsed.map_err(|error| error.to_string()));
        assert_eq!(snapshot_doc(&mut engine), accepted, "{text} changed state");
    }
}

#[test]
fn duplicate_identity_is_rejected_on_open_and_replacement() {
    for collection in [
        "parts",
        "definitions",
        "boards",
        "matrices",
        "nets",
        "constraints",
    ] {
        let mut candidate = baseline();
        duplicate(&mut candidate, collection);
        let mut engine = CoreEngine::new();
        let reply = open_json(&mut engine, &candidate);
        assert_refused(&reply, "Duplicate");
        assert_eq!(snapshot_doc(&mut engine)["revision"], 0, "{collection}");

        open_json(&mut engine, &baseline()).expect("open");
        let accepted = snapshot_doc(&mut engine);
        candidate["revision"] = accepted["revision"].clone();
        let reply = fixture::replace_json(
            &mut engine,
            "replace",
            accepted["revision"].as_u64().unwrap(),
            &[],
            &candidate,
        );
        assert_refused(&reply, "Duplicate");
        assert_eq!(
            snapshot_doc(&mut engine),
            accepted,
            "{collection} state moved"
        );
    }
}

#[test]
fn max_revision_open_is_rejected_without_replacing_the_accepted_document() {
    let mut engine = CoreEngine::new();
    open_json(&mut engine, &baseline()).expect("open");
    let accepted = snapshot_doc(&mut engine);

    let mut exhausted = baseline();
    exhausted["revision"] = json!(u64::MAX);
    let reply = open_json(&mut engine, &exhausted);
    assert_refused(&reply, "revision is exhausted");
    assert_eq!(snapshot_doc(&mut engine), accepted);
}

#[test]
fn max_minus_one_advances_to_max_then_refuses_the_next_advance_atomically() {
    let mut engine = CoreEngine::new();
    let mut document = baseline();
    document["revision"] = json!(u64::MAX - 1);
    open_json(&mut engine, &document).expect("open");

    let at_max = set_wiring(&mut engine, "advance", u64::MAX - 1, "direct").expect("advance");
    assert_eq!(at_max["scene"]["revision"], u64::MAX);
    let accepted = snapshot_doc(&mut engine);
    assert_eq!(accepted["revision"], u64::MAX);

    let refused = set_wiring(&mut engine, "refused", u64::MAX, "matrix");
    assert_refused(&refused, "revision is exhausted");
    assert_eq!(snapshot_doc(&mut engine), accepted);
}

#[test]
fn max_revision_undo_and_redo_are_refused_with_their_history_intact() {
    for (start, exhausted_operation) in [(u64::MAX - 1, "undo"), (u64::MAX - 2, "redo")] {
        let mut engine = CoreEngine::new();
        let mut document = baseline();
        document["revision"] = json!(start);
        open_json(&mut engine, &document).expect("open");
        let committed = set_wiring(&mut engine, "commit", start, "direct").expect("commit");
        let at_max = if exhausted_operation == "redo" {
            fixture::undo_json(&mut engine).expect("undo")
        } else {
            committed
        };
        assert_eq!(at_max["scene"]["revision"], u64::MAX);
        let accepted = snapshot_doc(&mut engine);
        let reply = if exhausted_operation == "redo" {
            fixture::redo_json(&mut engine)
        } else {
            fixture::undo_json(&mut engine)
        };
        assert_refused(&reply, "revision is exhausted");
        assert_eq!(snapshot_doc(&mut engine), accepted, "{exhausted_operation}");
    }
}

#[test]
fn remap_review_at_max_refuses_before_clearing_a_matching_protected_handoff() {
    let mut document = baseline();
    document["revision"] = json!(u64::MAX - 1);
    document["hardware"] = json!({
        "boards":[{
            "boardId":"board",
            "protectedHandoff":{"fingerprint":"reviewed-fingerprint","revision":0,"assignments":{}}
        }]
    });
    let mut engine = CoreEngine::new();
    open_json(&mut engine, &document).expect("open");

    let committed = set_wiring(&mut engine, "commit", u64::MAX - 1, "direct").expect("commit");
    assert_eq!(committed["scene"]["revision"], u64::MAX);
    let accepted = snapshot_doc(&mut engine);
    assert_eq!(
        accepted["hardware"]["boards"][0]["protectedHandoff"]["fingerprint"],
        "reviewed-fingerprint"
    );

    let refused = engine
        .review_electrical_remap(u64::MAX, "board".into(), "reviewed-fingerprint".into())
        .map(|_| Value::Null);
    assert_refused(&refused, "revision is exhausted");
    assert_eq!(snapshot_doc(&mut engine), accepted);
}

#[test]
fn refused_open_preserves_nonempty_history() {
    let mut engine = CoreEngine::new();
    open_json(&mut engine, &baseline()).expect("open");
    assert_eq!(
        set_wiring(&mut engine, "commit", 0, "direct").expect("commit")["scene"]["revision"],
        1
    );

    let mut duplicate_parts = baseline();
    duplicate(&mut duplicate_parts, "parts");
    assert_error(&open_json(&mut engine, &duplicate_parts));

    let accepted = snapshot_doc(&mut engine);
    assert_eq!(accepted["revision"], 1);
    let undone = fixture::undo_json(&mut engine).expect("undo");
    assert_eq!(undone["scene"]["revision"], 2);
    assert!(undone["document"].get("hardware").is_none());
}

fn two_matrix_document() -> Value {
    let mut document = unconstrained(baseline());
    document["parts"].as_array_mut().unwrap().push(json!(
        {"id":"c","definitionId":"def","reference":"SW3","pose":{"at":{"x":0,"y":-19},"rotation":0},"side":"front"}
    ));
    document["boards"][0]["partIds"] = json!(["a", "b", "c"]);
    document["matrices"].as_array_mut().unwrap().push(json!({
        "id":"second","rows":1,"columns":1,"pitch":{"x":19,"y":19},"origin":{"x":0,"y":-19},
        "definitionId":"def","partIds":["c"],"boardId":"board"
    }));
    document["layouts"] = json!([layout_record(&["matrix", "second"])]);
    document
}

#[test]
fn zero_and_negative_steps_are_accepted_while_axis_zero_steps_are_refused() {
    let mut engine = CoreEngine::new();
    let mut valid = two_matrix_document();
    valid["matrices"][0]["columnLayout"] = json!([{}, {"spread": -4.0}]);
    valid["matrices"][0]["rowLayout"] = json!([]);
    open_json(&mut engine, &valid).expect("negative");
    valid["matrices"][0]["columnLayout"] = json!([{}, {"spread": 0.0}]);
    open_json(&mut engine, &valid).expect("zero");
    let accepted = snapshot_doc(&mut engine);
    let mut axis_zero = valid.clone();
    axis_zero["matrices"][0]["columnLayout"] = json!([{"spread": 3.0}]);
    assert_refused(
        &open_json(&mut engine, &axis_zero),
        "no Spread or Padding at axis zero",
    );
    assert_eq!(snapshot_doc(&mut engine), accepted);
}

#[test]
fn anchors_must_resolve_to_an_in_range_key_in_the_same_layout() {
    let mut engine = CoreEngine::new();
    let mut valid = two_matrix_document();
    valid["matrices"][1]["anchor"] = json!({"matrixId": "matrix", "row": 0, "column": 1});
    open_json(&mut engine, &valid).expect("valid");
    let accepted = snapshot_doc(&mut engine);
    let mut cases = Vec::new();
    let mut out_of_range = valid.clone();
    out_of_range["matrices"][1]["anchor"]["column"] = json!(2);
    cases.push((
        "out-of-range",
        out_of_range,
        "anchor key matrix/matrix/r0c2 is missing",
    ));
    let mut other_layout = valid.clone();
    other_layout["layouts"] = json!([
        {"id":"layout","name":"Layout","boardId":"board","matrixIds":["matrix"],"partIds":[]},
        {"id":"other","name":"Other","boardId":"board","matrixIds":["second"],"partIds":[]}
    ]);
    cases.push((
        "other-layout",
        other_layout,
        "anchor must stay on the same board and Layout",
    ));
    let mut unowned = valid.clone();
    unowned["layouts"][0]["matrixIds"] = json!(["matrix"]);
    cases.push((
        "unowned",
        unowned,
        "Anchored matrix second must belong to a Layout",
    ));
    let mut cycle = valid.clone();
    cycle["matrices"][0]["anchor"] = json!({"matrixId": "second", "row": 0, "column": 0});
    cases.push(("cycle", cycle, "Matrix anchor cycle at"));
    let mut shared = valid.clone();
    shared["layouts"].as_array_mut().unwrap().push(json!(
        {"id":"again","name":"Again","boardId":"board","matrixIds":["second"],"partIds":[]}
    ));
    cases.push((
        "two-layouts",
        shared,
        "Each layout must own distinct matrices on its board",
    ));
    for (name, case, reason) in cases {
        assert_refused(&open_json(&mut engine, &case), reason);
        assert_eq!(snapshot_doc(&mut engine), accepted, "{name}");
    }
}

#[test]
fn anchors_without_any_layout_are_refused_not_read_as_world_origin() {
    let mut engine = CoreEngine::new();
    let mut document = two_matrix_document();
    document["matrices"][1]["anchor"] = json!({"matrixId": "matrix", "row": 0, "column": 0});
    document["layouts"] = json!([]);
    assert_refused(
        &open_json(&mut engine, &document),
        "must belong to a Layout",
    );
}

#[test]
fn non_finite_evaluated_layouts_and_empty_ownership_are_refused() {
    let mut engine = CoreEngine::new();
    let valid = two_matrix_document();
    open_json(&mut engine, &valid).expect("valid");
    let accepted = snapshot_doc(&mut engine);
    let mut overflow = valid.clone();
    overflow["matrices"][0]["columnLayout"] =
        json!([{}, {"offset": {"x": 1e308, "y": 0.0}, "stagger": 1e308}]);
    overflow["matrices"][0]["cells"] =
        json!([{"row":0,"column":1,"enabled":true,"shift":{"x":1.7e308,"y":0.0}}]);
    let mut orphan = valid.clone();
    orphan["layouts"][0]["matrixIds"] = json!(["matrix", "missing"]);
    let mut duplicate_member = valid.clone();
    duplicate_member["layouts"][0]["matrixIds"] = json!(["matrix", "matrix"]);
    let mut other_board = valid.clone();
    other_board["boards"].as_array_mut().unwrap().push(json!({
        "id":"board2","name":"Board 2","outlineIds":[],"partIds":[],"netIds":[],"thickness":1.6
    }));
    other_board["matrices"][1]["boardId"] = json!("board2");
    other_board["boards"][0]["partIds"] = json!(["a", "b"]);
    other_board["boards"][1]["partIds"] = json!(["c"]);
    for (name, case, reason) in [
        (
            "overflow",
            overflow,
            "layout values and evaluated results must be finite",
        ),
        ("orphan", orphan, "Logical matrix missing is missing"),
        (
            "duplicate-member",
            duplicate_member,
            "Each layout must own distinct matrices on its board",
        ),
        (
            "other-board",
            other_board,
            "Each layout must own distinct matrices on its board",
        ),
    ] {
        assert_refused(&open_json(&mut engine, &case), reason);
        assert_eq!(snapshot_doc(&mut engine), accepted, "{name}");
    }
}

fn edit(engine: &mut CoreEngine, revision: u64, operation: EditOperation) -> Result<Value, String> {
    fixture::commit_op(engine, "probe", revision, &[], operation)
}

#[test]
fn edits_that_orphan_an_anchor_or_empty_a_layout_are_refused_atomically() {
    let mut engine = CoreEngine::new();
    let mut document = two_matrix_document();
    document["matrices"][1]["anchor"] = json!({"matrixId": "matrix", "row": 0, "column": 1});
    let opened = open_json(&mut engine, &document).expect("valid");
    let accepted = snapshot_doc(&mut engine);
    let laid_out = arr(&opened["scene"]["matrixScenes"])
        .iter()
        .find(|scene| scene["matrixId"] == "second")
        .expect("anchored scene")["cells"][0]["pose"]
        .clone();
    let mut shrunk = accepted["matrices"][0].clone();
    shrunk["columns"] = json!(1);
    shrunk["partIds"] = json!(["a"]);
    // Ticket 19: shrinking detaches dependants with their frame instead of
    // refusing. The anchor never retargets the new key at the old coordinate.
    edit(
        &mut engine,
        0,
        EditOperation::SetMatrix {
            matrix: serde_json::from_value::<Matrix>(shrunk).expect("matrix fixture"),
            definitions: None,
        },
    )
    .expect("detach");
    let detached = snapshot_doc(&mut engine);
    assert_eq!(detached["matrices"][1]["anchor"], json!(null));
    assert_eq!(
        detached["matrices"][1]["origin"],
        json!({"x": 19.0, "y": -19.0})
    );
    let member_c = arr(&detached["parts"])
        .iter()
        .find(|part| part["id"] == "matrix/second/r0c0")
        .expect("detached member is kept");
    // The stale authored id "c" is normalized to its member id; its pose is
    // the laid-out one, unchanged by the detach.
    assert_eq!(member_c["pose"], laid_out);
    let mut unowned = detached["matrices"][1].clone();
    unowned["anchor"] = json!({"matrixId": "missing", "row": 0, "column": 0});
    assert_refused(
        &edit(
            &mut engine,
            1,
            EditOperation::SetMatrix {
                matrix: serde_json::from_value::<Matrix>(unowned).expect("matrix fixture"),
                definitions: None,
            },
        ),
        "anchor target missing is missing",
    );
    assert_eq!(snapshot_doc(&mut engine), detached);
}

#[test]
fn an_anchor_without_follow_follows_all_three_components() {
    let pose = |follow: Option<Value>| {
        let mut engine = CoreEngine::new();
        let mut document = two_matrix_document();
        document["matrices"][0]["rotation"] = json!(30.0);
        document["matrices"][1]["anchor"] = json!({"matrixId": "matrix", "row": 0, "column": 1});
        if let Some(follow) = follow {
            document["matrices"][1]["anchor"]["follow"] = follow;
        }
        let reply = open_json(&mut engine, &document).expect("follow");
        reply["scene"]["matrixScenes"][1]["cells"][0]["pose"].clone()
    };
    let default = pose(None);
    assert_eq!(default, pose(Some(json!(["x", "y", "rotation"]))));
    let own = pose(Some(json!([])));
    assert_ne!(default, own);
    // Following nothing contributes no anchor translation or rotation (pose pinned from output).
    let number = |value: &Value| value.as_f64().unwrap();
    assert_eq!(number(&own["at"]["x"]), 0.0);
    assert_eq!(number(&own["at"]["y"]), 0.0);
    assert_eq!(number(&own["rotation"]), 0.0);
}

/// Renames every string equal to `old` anywhere in the document.
fn rename_id(value: &mut Value, old: &str, new: &str) {
    match value {
        Value::String(text) if text == old => *text = new.to_string(),
        Value::Array(items) => items.iter_mut().for_each(|item| rename_id(item, old, new)),
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|item| rename_id(item, old, new)),
        _ => {}
    }
}

#[test]
fn anchor_keys_stay_free_of_constraints_and_self_anchors_are_refused() {
    let mut engine = CoreEngine::new();
    let mut document = two_matrix_document();
    document["matrices"][1]["anchor"] = json!({"matrixId": "matrix", "row": 0, "column": 1});
    open_json(&mut engine, &document).expect("valid");
    let accepted = snapshot_doc(&mut engine);
    let mut constrained = document.clone();
    for (old, new) in [
        ("a", "matrix/matrix/r0c0"),
        ("b", "matrix/matrix/r0c1"),
        ("c", "matrix/second/r0c0"),
    ] {
        rename_id(&mut constrained, old, new);
    }
    constrained["constraints"] = json!([{
        "kind":"framed","id":"constraint",
        "source":{"kind":"part","partId":"matrix/matrix/r0c0"},
        "target":{"kind":"part","partId":"matrix/matrix/r0c1"},
        "relation":{"kind":"offset","offset":{"x":19,"y":0},"rotation":0}
    }]);
    let mut itself = document.clone();
    itself["matrices"][1]["anchor"] = json!({"matrixId": "second", "row": 0, "column": 0});
    let mut part_in_matrix_layout = document.clone();
    part_in_matrix_layout["layouts"][0]["partIds"] = json!(["a"]);
    let mut duplicate_parts = document.clone();
    duplicate_parts["parts"].as_array_mut().unwrap().push(json!(
        {"id":"d","definitionId":"def","reference":"SW4","pose":{"at":{"x":0,"y":40},"rotation":0},"side":"front"}
    ));
    duplicate_parts["boards"][0]["partIds"] = json!(["a", "b", "c", "d"]);
    duplicate_parts["layouts"][0]["partIds"] = json!(["d", "d"]);
    for (name, case, reason) in [
        (
            "constrained-anchor-key",
            constrained,
            "is constraint-driven",
        ),
        ("self-anchor", itself, "Matrix anchor cycle at second"),
        (
            "matrix-part-in-layout",
            part_in_matrix_layout,
            "Layout components must be independent parts on the same board",
        ),
        (
            "duplicate-parts",
            duplicate_parts,
            "Layout components must be independent parts on the same board",
        ),
    ] {
        assert_refused(&open_json(&mut engine, &case), reason);
        assert_eq!(snapshot_doc(&mut engine), accepted, "{name}");
    }
}

const DIMENSION_REFUSAL: &str = "Matrix dimensions are invalid or exceed the part limit";
// MAX_MATRIX_PARTS (core/src/matrix.rs) + 1; the constant is pub(crate), so tests cannot import it.
const ONE_OVER_PART_LIMIT: u32 = 4097;

fn anchored_document() -> Value {
    let mut document = two_matrix_document();
    document["matrices"][1]["anchor"] = json!({"matrixId": "matrix", "row": 0, "column": 1});
    document
}

fn with_dimensions(document: &Value, rows: u32, columns: u32) -> Value {
    let mut case = document.clone();
    case["matrices"][0]["rows"] = json!(rows);
    case["matrices"][0]["columns"] = json!(columns);
    case
}

#[test]
fn oversized_matrices_are_refused_atomically_on_open_edit_and_draft_projection() {
    let document = anchored_document();
    for (rows, columns) in [(u32::MAX, 2), (1, u32::MAX), (ONE_OVER_PART_LIMIT, 1)] {
        let mut engine = CoreEngine::new();
        open_json(&mut engine, &document).expect("valid");
        let accepted = snapshot_doc(&mut engine);
        let oversized = with_dimensions(&document, rows, columns);
        assert_refused(&open_json(&mut engine, &oversized), DIMENSION_REFUSAL);
        assert_eq!(snapshot_doc(&mut engine), accepted, "open {rows}x{columns}");

        let mut matrix = accepted["matrices"][0].clone();
        matrix["rows"] = json!(rows);
        matrix["columns"] = json!(columns);
        let reply = edit(
            &mut engine,
            0,
            EditOperation::SetMatrix {
                matrix: serde_json::from_value::<Matrix>(matrix.clone()).expect("matrix fixture"),
                definitions: None,
            },
        );
        assert_refused(&reply, DIMENSION_REFUSAL);
        assert_eq!(
            snapshot_doc(&mut engine),
            accepted,
            "set-matrix {rows}x{columns}"
        );
        let draft: Vec<boardstudio_core::model::Matrix> =
            serde_json::from_value(json!([matrix])).expect("draft matrices");
        let reply = engine.project_matrices(0, draft).map(|_| Value::Null);
        // The golden transcript pins the kernel's wording for draft projections.
        assert_refused(&reply, "invalid matrix dimensions");
        assert_eq!(
            snapshot_doc(&mut engine),
            accepted,
            "project {rows}x{columns}"
        );
    }
}

/// Characterization: cells beyond rows x columns are refused during layout validation.
#[test]
fn cells_beyond_the_matrix_dimensions_are_refused_by_set_matrix() {
    let mut engine = CoreEngine::new();
    let document = anchored_document();
    open_json(&mut engine, &document).expect("valid");
    let accepted = snapshot_doc(&mut engine);
    let mut matrix = accepted["matrices"][1].clone();
    matrix["cells"] = json!([
        {"row":0,"column":0,"enabled":true},
        {"row":0,"column":1,"enabled":true}
    ]);
    let reply = edit(
        &mut engine,
        0,
        EditOperation::SetMatrix {
            matrix: serde_json::from_value::<Matrix>(matrix).expect("matrix fixture"),
            definitions: None,
        },
    );
    assert_refused(&reply, "Matrix cells exceed dimensions");
    assert_eq!(snapshot_doc(&mut engine), accepted);
}

#[test]
fn retired_fields_and_socket_tags_are_refused_at_typed_boundaries() {
    let mut engine = CoreEngine::new();
    let valid = baseline();
    open_json(&mut engine, &valid).expect("valid");
    let accepted = snapshot_doc(&mut engine);

    let mut with_scripts = valid.clone();
    with_scripts["scripts"] = json!([]);
    assert_refused(&open_json(&mut engine, &with_scripts), "scripts");
    assert_eq!(snapshot_doc(&mut engine), accepted);

    // The retired wire-only `itemKind` field has no typed form; the typed
    // boundary refuses a half exception for an unknown pair instead.
    let reply = edit(
        &mut engine,
        0,
        EditOperation::SetHalfException {
            pair_id: "pair".into(),
            mirror_id: "part".into(),
            state: HalfExceptionState::Local,
        },
    );
    assert_refused(&reply, "Unknown mirror pair");
    assert_eq!(snapshot_doc(&mut engine), accepted);

    for retired_socket in [json!("mill-max-low"), json!("pin-header")] {
        let mut with_socket_open = valid.clone();
        with_socket_open["parts"][0]["properties"] = json!({"socket": retired_socket});
        assert_refused(&open_json(&mut engine, &with_socket_open), "invalid socket");
        assert_eq!(snapshot_doc(&mut engine), accepted);

        let reply = match serde_json::from_value::<Part>(json!({
            "id": "part-retired-socket",
            "definitionId": "def",
            "reference": "SW99",
            "pose": {"at": {"x": 100.0, "y": 100.0}, "rotation": 0.0},
            "side": "front",
            "properties": {"socket": retired_socket}
        })) {
            Ok(part) => edit(
                &mut engine,
                0,
                EditOperation::AddPart {
                    part,
                    board_id: Some("board".into()),
                    definition: None,
                    layout_id: None,
                },
            ),
            Err(error) => Err(error.to_string()),
        };
        assert_refused(&reply, "invalid socket");
        assert_eq!(snapshot_doc(&mut engine), accepted);

        assert_refused(
            &fixture::replace_json(&mut engine, "probe", 0, &[], &with_socket_open),
            "invalid socket",
        );
        assert_eq!(snapshot_doc(&mut engine), accepted);
    }
}
