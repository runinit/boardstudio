//! Port of `layout_anchor_badge_tests.rs`: the badge label, violet-target
//! highlight set, and dashed tie for a selection, computed from the accepted
//! document and Core's evaluated scenes through the real selection route.
use super::{SelectionHarness, badge_for, open_runtime, revision, select_harness, submit};
use crate::anchor_badge::AnchorBadge;
use crate::objects::TreeContext;
use boardstudio_model::model::{EditOperation, ProjectDoc};
use serde_json::json;

const MATRIX: &str = "main";
const ROWS: u32 = 2;
const COLUMNS: u32 = 5;

fn matrix_part_definition(id: &str, kind: &str, courtyard: [[f64; 2]; 4]) -> serde_json::Value {
    json!({
        "id": id, "name": id, "kind": kind,
        "courtyard": courtyard.map(|[x, y]| json!({ "x": x, "y": y })),
        "pads": [{ "id": "p0", "number": "1", "at": { "x": 0.0, "y": 0.0 },
                   "size": { "x": 2.0, "y": 2.0 }, "shape": "rect" }],
    })
}

fn base() -> ProjectDoc {
    let mut document =
        serde_json::to_value(ProjectDoc::empty("anchor-badge", "Anchor badge")).unwrap();
    let courtyard = [[-7.0, -7.0], [7.0, -7.0], [7.0, 7.0], [-7.0, 7.0]];
    document["definitions"] = json!([
        matrix_part_definition("switch", "switch", courtyard),
        matrix_part_definition("diode", "passive", courtyard)
    ]);
    document["boards"] = json!([{ "id": "board", "name": "Board", "outlineIds": [],
        "partIds": [], "netIds": [], "thickness": 1.6 }]);
    serde_json::from_value(document).unwrap()
}

/// A ROWS x COLUMNS matrix. `extra` replaces top-level matrix fields.
fn matrix_json(extra: serde_json::Value) -> serde_json::Value {
    let mut matrix = json!({
        "id": MATRIX, "rows": ROWS, "columns": COLUMNS,
        "pitch": { "x": 19.0, "y": 19.0 }, "origin": { "x": 0.0, "y": 0.0 },
        "definitionId": "switch", "boardId": "board", "partIds": []
    });
    for (key, value) in extra.as_object().into_iter().flatten() {
        matrix[key] = value.clone();
    }
    matrix
}

fn set_matrix(extra: serde_json::Value) -> EditOperation {
    EditOperation::SetMatrix {
        matrix: serde_json::from_value(matrix_json(extra)).expect("fixture matrix parses"),
        definitions: None,
    }
}

fn mount() -> SelectionHarness {
    let runtime = open_runtime(base());
    submit(&runtime, set_matrix(json!({})), "set-matrix");
    select_harness(runtime)
}

/// The `(row, column)` behind every badge-target member id.
fn highlighted_keys(badge: &AnchorBadge) -> Vec<(u32, u32)> {
    badge
        .highlight
        .iter()
        .map(|id| {
            let (_, cell) = id.rsplit_once("/r").expect("matrix member id");
            let (row, column) = cell.split_once('c').expect("row/column member id");
            (
                row.parse().expect("row parses"),
                column.parse().expect("column parses"),
            )
        })
        .collect()
}

/// Ticket 17: selecting a column badges the previous column it carries, and
/// the previous column keeps the violet dashed target.
#[test]
fn column_selection_badges_the_previous_column_it_carries() {
    let harness = mount();
    let context = TreeContext::Column {
        matrix_id: MATRIX.into(),
        column: 2,
    };
    let before = revision(&harness.runtime);
    harness.select(context.clone());
    assert_eq!(
        harness
            .selected()
            .as_ref()
            .map(|selected| &selected.context),
        Some(&context),
        "the column selection lands through the real route"
    );
    let badge = badge_for(&harness, &context).expect("the column draws a badge");
    assert_eq!(
        badge.label, "Column 2 · spread, stagger, splay carry",
        "the badge names what the column is placed from"
    );
    assert_eq!(
        highlighted_keys(&badge),
        vec![(0, 1), (1, 1)],
        "the previous column keeps the violet target"
    );
    assert!(badge.tied, "a dashed tie runs to the selection");
    assert_eq!(
        revision(&harness.runtime),
        before,
        "drawing the badge never writes a document revision"
    );
}

/// Ticket 17: an anchored matrix badges its anchor key ("follows X, Y,
/// rotation"), and the key keeps the violet dashed target.
#[test]
fn anchored_matrix_badges_its_anchor_key() {
    let runtime = open_runtime(base());
    submit(&runtime, set_matrix(json!({})), "set-matrix");
    let accepted = runtime.model().accepted.expect("accepted document");
    let mut document = (*accepted.document).clone();
    document.layouts.push(
        serde_json::from_value(
            json!({ "id": "layout", "name": "Layout", "boardId": "board",
            "matrixIds": ["main"], "partIds": [] }),
        )
        .unwrap(),
    );
    submit(
        &runtime,
        EditOperation::ReplaceDocument {
            document: Box::new(document),
        },
        "replace",
    );
    submit(
        &runtime,
        EditOperation::AddAnchoredMatrix {
            id: "thumb".into(),
            anchor: serde_json::from_value(json!({ "matrixId": "main", "row": 0, "column": 0,
                        "follow": ["x", "y", "rotation"] }))
            .expect("fixture anchor parses"),
        },
        "anchor",
    );
    let harness = select_harness(runtime);
    let context = TreeContext::Matrix {
        matrix_id: "thumb".into(),
    };
    harness.select(context.clone());
    let badge = badge_for(&harness, &context).expect("the matrix draws a badge");
    assert_eq!(
        badge.label, "main R1C1 · follows X, Y, rotation",
        "the badge names the anchor key"
    );
    assert_eq!(
        highlighted_keys(&badge),
        vec![(0, 0)],
        "the anchor key keeps the violet target"
    );
    assert!(badge.tied, "a dashed tie runs to the selection");
}

/// Ticket 17: a carried key badges the key below it, and that key keeps the
/// violet dashed target.
#[test]
fn key_selection_badges_the_key_below_it() {
    let harness = mount();
    let context = TreeContext::Key {
        matrix_id: MATRIX.into(),
        row: 1,
        column: 2,
    };
    harness.select(context.clone());
    let badge = badge_for(&harness, &context).expect("the key draws a badge");
    assert_eq!(
        badge.label, "Key R1C3 · carried from below",
        "the badge names the key below"
    );
    assert_eq!(
        highlighted_keys(&badge),
        vec![(0, 2)],
        "the key below keeps the violet target"
    );
    assert!(badge.tied, "a dashed tie runs to the selection");
}

/// Ticket 17: the badge draws on the selected half, including a dimmed one.
/// A key selected on the unfocused half badges its anchor with the violet
/// target, which wins over dimming like the selection does.
#[test]
fn badge_draws_on_the_dimmed_half() {
    let runtime = open_runtime(base());
    submit(
        &runtime,
        set_matrix(json!({"rows": 2, "columns": 2, "origin": {"x": -40.0, "y": 0.0}})),
        "set-matrix",
    );
    let accepted = runtime.model().accepted.expect("accepted document");
    let mut document = (*accepted.document).clone();
    document.layouts.push(
        serde_json::from_value(
            json!({ "id": "left", "name": "Left half", "boardId": "board",
            "matrixIds": ["main"], "partIds": [] }),
        )
        .unwrap(),
    );
    document.layouts.push(
        serde_json::from_value(
            json!({ "id": "right", "name": "Right half", "boardId": "board",
            "matrixIds": [], "partIds": [] }),
        )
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
    submit(
        &runtime,
        EditOperation::ReplaceDocument {
            document: Box::new(document),
        },
        "replace",
    );
    let harness = select_harness(runtime);
    let context = TreeContext::Key {
        matrix_id: "mirror_70616972_main".into(),
        row: 1,
        column: 1,
    };
    harness.select(context.clone());
    assert_eq!(
        harness
            .selected()
            .as_ref()
            .map(|selected| &selected.context),
        Some(&context),
        "the dimmed-half key selection lands through the real route"
    );
    let badge = badge_for(&harness, &context).expect("the dimmed half draws a badge");
    assert_eq!(
        badge.label, "Key R1C2 · carried from below",
        "the badge names the anchor on the dimmed half"
    );
    assert_eq!(
        highlighted_keys(&badge),
        vec![(0, 1)],
        "the badge target keeps the violet dashed outline, not the dim"
    );
    assert!(
        badge
            .highlight
            .iter()
            .all(|id| id.contains("mirror_70616972_main")),
        "the target lives on the dimmed half: {:?}",
        badge.highlight
    );
}

/// Ticket 17: the badge clears when the selection clears.
#[test]
fn clearing_the_selection_clears_the_badge() {
    let harness = mount();
    harness.select(TreeContext::Column {
        matrix_id: MATRIX.into(),
        column: 2,
    });
    let context = TreeContext::Board {
        board_id: "board".into(),
    };
    harness.select(context.clone());
    assert!(
        badge_for(&harness, &context).is_none(),
        "clearing the selection clears the badge and its target"
    );
}
