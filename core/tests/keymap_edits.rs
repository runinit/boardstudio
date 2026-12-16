use crate::support::fixture;
use boardstudio_core::{CoreEngine, model::*};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn fixture() -> ProjectDoc {
    let mut doc = ProjectDoc::empty("keys", "Keys");
    doc.definitions.push(
        serde_json::from_value(
            json!({"id":"switch","name":"Switch","kind":"switch","pads":[],"courtyard":[]}),
        )
        .unwrap(),
    );
    doc.parts.push(serde_json::from_value(json!({"id":"matrix/m/r0c0","definitionId":"switch","reference":"SW1","side":"front","pose":{"at":{"x":0,"y":0},"rotation":0}})).unwrap());
    doc.matrices.push(serde_json::from_value(json!({"id":"m","rows":1,"columns":1,"pitch":{"x":19,"y":19},"origin":{"x":0,"y":0},"definitionId":"switch","partIds":["matrix/m/r0c0"],"boardId":"board"})).unwrap());
    doc.boards.push(serde_json::from_value(json!({"id":"board","name":"Board","thickness":1.6,"partIds":["matrix/m/r0c0"],"outlineIds":[],"netIds":[]})).unwrap());
    doc.boards.push(serde_json::from_value(json!({"id":"other","name":"Other","thickness":1.6,"partIds":[],"outlineIds":[],"netIds":[]})).unwrap());
    doc
}

fn open(doc: ProjectDoc) -> CoreEngine {
    let mut engine = CoreEngine::default();
    assert!(engine.open(doc).is_ok());
    engine
}

fn edit(engine: &mut CoreEngine, revision: u64, operation: Value) -> CoreReply {
    serde_json::from_str(&engine.request(&json!({"id":"edit","kind":"edit","command":{"baseRevision":revision,"transactionId":"keymap","phase":"commit","targetIds":[],"operation":operation}}).to_string())).unwrap()
}

fn edit_keymap(key_id: &str, keycode: &str) -> Value {
    json!({"kind":"edit-keymap","change":{"kind":"binding","layerId":"base","keyId":key_id,"binding":{"kind":"key-press","keycode":keycode}}})
}

fn key_press(keycode: &str) -> KeyBinding {
    KeyBinding::KeyPress {
        keycode: keycode.into(),
    }
}

fn document(reply: CoreReply) -> ProjectDoc {
    let CoreReply::Scene { document, .. } = reply else {
        panic!("expected committed scene: {reply:?}")
    };
    *document
}

#[test]
fn bindings_create_defaults_preserve_geometry_and_support_history() {
    let original = fixture();
    let mut engine = open(original.clone());
    let doc = document(edit(&mut engine, 0, edit_keymap("matrix/m/r0c0", "A")));
    assert_eq!(doc.parts, original.parts);
    assert_eq!(
        doc.keymap.as_ref().unwrap().layers[0].bindings["matrix/m/r0c0"],
        key_press("A")
    );
    assert_eq!(doc.revision, 1);
    let undone = fixture::document(engine.undo());
    assert!(undone.keymap.is_none());
    let redone = fixture::document(engine.redo());
    assert_eq!(
        redone.keymap.unwrap().layers[0].bindings["matrix/m/r0c0"],
        key_press("A")
    );
}

#[test]
fn field_edits_preserve_other_keys_boards_and_handoff_protection() {
    let mut doc = fixture();
    doc.hardware = Some(serde_json::from_value(json!({"boards":[{"boardId":"board","locks":{"row":"P1"},"protectedHandoff":{"fingerprint":"pins","revision":5,"assignments":{"row":"P1"}}},{"boardId":"other","locks":{"other":"P2"}}]})).unwrap());
    doc.keymap = Some(KeymapConfiguration {
        layers: vec![KeymapLayer {
            id: "base".into(),
            name: "Base".into(),
            bindings: BTreeMap::from([("existing".into(), key_press("B"))]),
            sensors: BTreeMap::new(),
        }],
        macros: vec![],
    });
    let before = doc.hardware.clone().unwrap();
    let mut engine = open(doc);
    let next = document(edit(&mut engine, 0, edit_keymap("matrix/m/r0c0", "A")));
    let hardware = next.hardware.unwrap();
    assert_eq!(
        hardware.boards[0].protected_handoff,
        before.boards[0].protected_handoff
    );
    assert_eq!(hardware.boards[0].locks, before.boards[0].locks);
    assert_eq!(hardware.boards[1], before.boards[1]);
    let bindings = &next.keymap.unwrap().layers[0].bindings;
    assert_eq!(bindings["existing"], key_press("B"));
    assert_eq!(bindings["matrix/m/r0c0"], key_press("A"));
}

#[test]
fn matrix_and_key_edits_merge_fields_and_distinguish_blank_from_inherited() {
    let mut engine = open(fixture());
    let doc = document(edit(
        &mut engine,
        0,
        json!({"kind":"set-matrix-keycaps","matrixId":"m","change":{"kind":"profile","value":"dsa"}}),
    ));
    assert_eq!(
        doc.keycaps.as_ref().unwrap().matrices["m"].wall_thickness,
        1.2
    );
    let doc = document(edit(
        &mut engine,
        1,
        json!({"kind":"set-matrix-keycaps","matrixId":"m","change":{"kind":"wall-thickness","value":1.5}}),
    ));
    assert_eq!(
        doc.keycaps.as_ref().unwrap().matrices["m"].profile,
        Some(KeycapProfile::Dsa)
    );
    document(edit(
        &mut engine,
        2,
        json!({"kind":"set-keycap-key","keyId":"matrix/m/r0c0","change":{"kind":"color","value":"#ff0000"}}),
    ));
    let doc = document(edit(
        &mut engine,
        3,
        json!({"kind":"set-keycap-key","keyId":"matrix/m/r0c0","change":{"kind":"legend","value":""}}),
    ));
    let settings = &doc.keycaps.as_ref().unwrap().keys["matrix/m/r0c0"];
    assert_eq!(settings.legend.as_deref(), Some(""));
    assert_eq!(settings.color.as_deref(), Some("#ff0000"));
    let doc = document(edit(
        &mut engine,
        4,
        json!({"kind":"set-keycap-key","keyId":"matrix/m/r0c0","change":{"kind":"legend","value":null}}),
    ));
    let settings = &doc.keycaps.as_ref().unwrap().keys["matrix/m/r0c0"];
    assert!(settings.legend.is_none());
    assert_eq!(settings.color.as_deref(), Some("#ff0000"));
}

#[test]
fn board_colorway_sets_cap_and_legend_colours_in_one_undoable_revision() {
    let mut engine = open(fixture());
    let doc = document(edit(
        &mut engine,
        0,
        json!({"kind":"set-keycap-board","boardId":"board","change":{"kind":"colorway","color":"#112233","legendColor":"#ddeeff"}}),
    ));
    assert_eq!(doc.revision, 1);
    let board = &doc.keycaps.as_ref().unwrap().boards["board"];
    assert_eq!(
        (board.color.as_str(), board.legend_color.as_str()),
        ("#112233", "#ddeeff")
    );
    let undone = document(
        serde_json::from_str(&engine.request(&json!({"kind":"undo","id":"undo"}).to_string()))
            .unwrap(),
    );
    assert!(undone.keycaps.is_none(), "one undo restores both colours");

    for operation in [
        json!({"kind":"set-keycap-board","boardId":"board","change":{"kind":"colorway","color":"#112233","legendColor":"white"}}),
        json!({"kind":"set-keycap-board","boardId":"missing","change":{"kind":"colorway","color":"#112233","legendColor":"#ddeeff"}}),
    ] {
        assert!(matches!(
            edit(&mut engine, undone.revision, operation),
            CoreReply::Error { .. }
        ));
        assert!(fixture::document(engine.snapshot()).keycaps.is_none());
    }
    // The rejections above were validation failures, not a stale base revision.
    document(edit(
        &mut engine,
        undone.revision,
        json!({"kind":"set-keycap-board","boardId":"board","change":{"kind":"colorway","color":"#445566","legendColor":"#ffffff"}}),
    ));
}

#[test]
fn invalid_targets_values_and_stale_revisions_are_atomic() {
    let mut engine = open(fixture());
    for operation in [
        json!({"kind":"edit-keymap","change":{"kind":"binding","layerId":"missing","keyId":"matrix/m/r0c0","binding":{"kind":"key-press","keycode":"A"}}}),
        json!({"kind":"set-matrix-keycaps","matrixId":"missing","change":{"kind":"profile","value":"dsa"}}),
        json!({"kind":"set-keycap-board","boardId":"board","change":{"kind":"clearance","value":-1}}),
        json!({"kind":"set-keycap-board","boardId":"board","change":{"kind":"color","value":"red"}}),
        json!({"kind":"set-keycap-key","keyId":"matrix/m/r0c0","change":{"kind":"units","value":{"x":0,"y":1}}}),
        json!({"kind":"set-keycap-key","keyId":"missing","change":{"kind":"legend","value":"A"}}),
    ] {
        assert!(matches!(
            edit(&mut engine, 0, operation),
            CoreReply::Error { .. }
        ));
        let snapshot = fixture::document(engine.snapshot());
        assert_eq!(snapshot.revision, 0);
        assert!(snapshot.keycaps.is_none());
        assert!(snapshot.hardware.is_none());
    }
    document(edit(
        &mut engine,
        0,
        json!({"kind":"set-keycap-board","boardId":"board","change":{"kind":"color","value":"#123456"}}),
    ));
    assert!(matches!(
        edit(
            &mut engine,
            0,
            json!({"kind":"set-keycap-board","boardId":"board","change":{"kind":"clearance","value":1}})
        ),
        CoreReply::Error { .. }
    ));
}

#[test]
fn encoder_push_bindings_merge_into_the_base_layer() {
    let mut doc = fixture();
    doc.definitions.push(
        serde_json::from_value(
            json!({"id":"encoder","name":"Encoder","kind":"encoder","pads":[],"courtyard":[],"inputProfile":{"press":{"row":"S1","column":"S2","independent":true},"rotary":{"a":"A","b":"C","common":"B"}}}),
        )
        .unwrap(),
    );
    doc.parts.push(serde_json::from_value(json!({"id":"encoder","definitionId":"encoder","reference":"RE1","side":"front","pose":{"at":{"x":40,"y":0},"rotation":0}})).unwrap());
    doc.boards[0].part_ids.push("encoder".into());
    let mut engine = open(doc);
    let next = document(edit(&mut engine, 0, edit_keymap("encoder/push", "MUTE")));
    assert_eq!(
        next.keymap.unwrap().layers[0].bindings["encoder/push"],
        key_press("MUTE")
    );
}
