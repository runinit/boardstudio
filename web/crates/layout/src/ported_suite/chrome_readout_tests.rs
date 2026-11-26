//! Port of the readout case in `screen_chrome_render_tests.rs`: a part
//! selection names the half origin in the readout, and clearing the
//! selection clears the readout with the ring. (The zoom cases keep real
//! `getBBox` geometry in Chrome.)
use super::{SelectionHarness, badge_for, open_runtime, select_harness};
use crate::objects::TreeContext;
use crate::workspace::anchor_readout_text;
use crate::workspace::test_support::{one_key_matrix, switch_document};
use boardstudio_core::model::ProjectDoc;
use serde_json::json;

/// A split pair with a detached diode part: left/right 1x1 switch
/// matrices under a mirror link, plus `d1` placed from the left half
/// origin so the canvas draws the dim label, the axis note, the ring
/// and a part name together.
fn chrome_document() -> ProjectDoc {
    let mut document = switch_document("chrome", "Chrome", &["matrix/left/r0c0"]);
    document
        .matrices
        .push(one_key_matrix("left", "matrix/left/r0c0", -30.0));
    document.boards[0].part_ids.push("d1".into());
    document.parts.push(
        serde_json::from_value(json!({
            "id": "d1", "definitionId": "diode", "reference": "D1",
            "pose": {"at": {"x": -20.0, "y": 10.0}, "rotation": 0.0}, "side": "front",
            "keycap": null
        }))
        .unwrap(),
    );
    document.definitions.push(
        serde_json::from_value(json!({
            "id": "diode", "name": "Diode", "kind": "passive",
            "courtyard": [
                {"x": -7.0, "y": -7.0}, {"x": 7.0, "y": -7.0},
                {"x": 7.0, "y": 7.0}, {"x": -7.0, "y": 7.0}
            ],
            "pads": []
        }))
        .unwrap(),
    );
    document.layouts.push(
        serde_json::from_value(json!({
            "id": "left", "name": "Left half", "boardId": "board",
            "matrixIds": ["left"], "partIds": ["d1"]
        }))
        .unwrap(),
    );
    document.layouts.push(
        serde_json::from_value(json!({
            "id": "right", "name": "Right half", "boardId": "board",
            "matrixIds": [], "partIds": []
        }))
        .unwrap(),
    );
    document.mirrored_pairs = serde_json::from_value(json!([{
        "id": "pair",
        "source": {"kind": "sameBoardLayout", "id": "left"},
        "destination": {"kind": "sameBoardLayout", "id": "right"},
        "mapping": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0},
        "overrides": []
    }]))
    .unwrap();
    document
}

fn mount() -> SelectionHarness {
    select_harness(open_runtime(chrome_document()))
}

/// Ticket 02: a part selection names the half origin in the readout, and
/// clearing the selection clears the readout with the ring.
#[test]
fn part_selection_reads_placed_from_and_clears() {
    let harness = mount();
    let context = TreeContext::Component {
        part_id: Some("d1".into()),
        matrix_id: None,
        row: None,
        column: None,
        assembly_id: None,
    };
    harness.select(context.clone());
    assert_eq!(
        harness
            .selected()
            .as_ref()
            .map(|selected| &selected.context),
        Some(&context),
        "the part selection lands through the real route"
    );
    let badge = badge_for(&harness, &context).expect("the part draws a badge");
    assert_eq!(
        anchor_readout_text(&badge.label),
        "Placed from Left half origin · default",
        "the readout carries the full Placed from text"
    );
    // The badge existing is what renders the 7 px ring while the readout
    // stands; the tie stays off because the points coincide.
    assert!(
        !badge.tied,
        "no dashed tie when the anchor sits on the selection"
    );
    let cleared = TreeContext::Board {
        board_id: "board".into(),
    };
    harness.select(cleared.clone());
    assert!(
        badge_for(&harness, &cleared).is_none(),
        "clearing the selection clears the ring with the readout"
    );
}
