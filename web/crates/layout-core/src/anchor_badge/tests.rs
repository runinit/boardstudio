//! Ticket 17: the canvas anchor badge draws the right badge, label and target
//! for each selection kind, and clears when the selection clears.

use super::*;
use boardstudio_core_kernel::matrix::kernel::ComposedFrame;
use boardstudio_model::model::{MatrixSceneCell, Pose2};

fn frame() -> ComposedFrame {
    ComposedFrame {
        origin: Vec2 { x: 0.0, y: 0.0 },
        rotation: 0.0,
        axis_x: Vec2 { x: 1.0, y: 0.0 },
        axis_y: Vec2 { x: 0.0, y: 1.0 },
    }
}

fn cell(row: u32, column: u32, x: f64, y: f64) -> MatrixSceneCell {
    MatrixSceneCell {
        row,
        column,
        enabled: true,
        member_id: Some(format!("matrix/main/r{row}c{column}")),
        pose: Pose2 {
            at: Vec2 { x, y },
            rotation: 0.0,
        },
        shift_frame: frame(),
        offset_frame: frame(),
        row_shift: Vec2::default(),
        key_shift: Vec2::default(),
        row_bend: 0.0,
        key_bend: 0.0,
        cumulative_shift: Vec2::default(),
        cumulative_bend: 0.0,
    }
}

fn thumb_cell() -> MatrixSceneCell {
    MatrixSceneCell {
        row: 0,
        column: 0,
        enabled: true,
        member_id: Some("matrix/thumb/r0c0".to_owned()),
        pose: Pose2 {
            at: Vec2 { x: 60.0, y: 0.0 },
            rotation: 0.0,
        },
        shift_frame: frame(),
        offset_frame: frame(),
        row_shift: Vec2::default(),
        key_shift: Vec2::default(),
        row_bend: 0.0,
        key_bend: 0.0,
        cumulative_shift: Vec2::default(),
        cumulative_bend: 0.0,
    }
}

/// A 2x3 `main` plus a 1x1 `thumb` anchored to `main` R1C1, on a
/// same-board mirrored pair (axis 0): unanchored selections badge their own
/// base while the label still names the half origin.
fn document() -> ProjectDoc {
    let mut document = serde_json::to_value(ProjectDoc::empty("badge", "Badge")).unwrap();
    document["boards"] = serde_json::json!([{ "id": "board", "name": "Board", "outlineIds": [],
        "partIds": [], "netIds": [], "thickness": 1.6 }]);
    document["parts"] = serde_json::json!([
        { "id": "u1", "definitionId": "switch", "reference": "U1",
          "pose": { "at": { "x": -5.0, "y": 2.0 }, "rotation": 0.0 }, "side": "front",
          "anchor": { "matrixId": "main", "row": 0, "column": 0,
            "follow": ["x", "y", "rotation"],
            "spread": 5.0, "stagger": 2.0, "splay": 0.0,
            "offset": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 } },
        { "id": "u2", "definitionId": "switch", "reference": "U2",
          "pose": { "at": { "x": 10.0, "y": 5.0 }, "rotation": 0.0 }, "side": "front" }
    ]);
    document["layouts"] = serde_json::json!([
        { "id": "left", "name": "Left half", "boardId": "board",
          "matrixIds": ["main"], "partIds": ["u1", "u2"] },
        { "id": "right", "name": "Right half", "boardId": "board",
          "matrixIds": ["thumb"], "partIds": [] }
    ]);
    document["mirroredPairs"] = serde_json::json!([{
        "id": "pair",
        "source": { "kind": "sameBoardLayout", "id": "left" },
        "destination": { "kind": "sameBoardLayout", "id": "right" },
        "mapping": { "at": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 },
        "overrides": []
    }]);
    document["matrices"] = serde_json::json!([
        { "id": "main", "name": "Main", "rows": 2, "columns": 3,
          "pitch": { "x": 19.0, "y": 19.0 }, "origin": { "x": -10.0, "y": 0.0 },
          "definitionId": "switch", "boardId": "board", "partIds": [],
          "cells": [] },
        { "id": "thumb", "name": "Thumb", "rows": 1, "columns": 1,
          "pitch": { "x": 19.0, "y": 19.0 }, "origin": { "x": 60.0, "y": 0.0 },
          "definitionId": "switch", "boardId": "board", "partIds": [],
          "anchor": { "matrixId": "main", "row": 0, "column": 0,
            "follow": ["x", "y", "rotation"] },
          "cells": [] }
    ]);
    serde_json::from_value(document).unwrap()
}

fn basis(column: u32, x: f64, y: f64) -> boardstudio_model::model::MatrixColumnBasis {
    boardstudio_model::model::MatrixColumnBasis {
        column,
        base: Vec2 { x, y },
        rotation: 0.0,
        relative_origin: Vec2 { x: 0.0, y: 0.0 },
        spread_axis: None,
        splay_origin: Vec2 { x: 0.0, y: 0.0 },
        splay_angle: 0.0,
        custom_origin: false,
        axis_x: Vec2 { x: 1.0, y: 0.0 },
        axis_y: Vec2 { x: 0.0, y: 1.0 },
        stagger_axis: Vec2 { x: 0.0, y: 1.0 },
    }
}

fn scenes() -> Vec<MatrixScene> {
    vec![
        MatrixScene {
            matrix_id: "main".to_owned(),
            cells: vec![
                cell(0, 0, -30.0, 0.0),
                cell(0, 1, -11.0, 0.0),
                cell(0, 2, 8.0, 0.0),
                cell(1, 0, -30.0, 19.0),
                cell(1, 1, -11.0, 19.0),
                cell(1, 2, 8.0, 19.0),
            ],
            columns: vec![
                basis(0, -30.0, 0.0),
                basis(1, -11.0, 0.0),
                basis(2, 8.0, 0.0),
            ],
            companions: vec![],
        },
        MatrixScene {
            matrix_id: "thumb".to_owned(),
            cells: vec![thumb_cell()],
            columns: vec![basis(0, 60.0, 0.0)],
            companions: vec![],
        },
    ]
}

fn badge(context: TreeContext) -> Option<AnchorBadge> {
    let document = document();
    let scenes = scenes();
    let refs: Vec<&MatrixScene> = scenes.iter().collect();
    anchor_badge(&document, &refs, Some(&context))
}

fn part_context(part_id: &str) -> TreeContext {
    TreeContext::Component {
        part_id: Some(part_id.to_owned()),
        matrix_id: None,
        row: None,
        column: None,
        assembly_id: None,
    }
}

fn at(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

#[test]
fn each_selection_kind_badges_its_anchor_highlight_tie_and_label_facts() {
    let column = |matrix_id: &str, column| TreeContext::Column {
        matrix_id: matrix_id.into(),
        column,
    };
    let matrix = |matrix_id: &str| TreeContext::Matrix {
        matrix_id: matrix_id.into(),
    };
    let key = |row, column| TreeContext::Key {
        matrix_id: "main".into(),
        row,
        column,
    };
    let row = |row| TreeContext::Row {
        matrix_id: "main".into(),
        row,
    };
    // (context, anchor, selection, highlighted members, tied, label facts)
    type Case<'a> = (TreeContext, Vec2, Vec2, Vec<&'a str>, bool, &'a [&'a str]);
    let cases: Vec<Case> = vec![
        (
            column("main", 2),
            at(-11.0, 0.0),
            at(8.0, 0.0),
            vec!["matrix/main/r0c1", "matrix/main/r1c1"],
            true,
            &["Column 2"],
        ),
        (
            column("main", 0),
            at(-30.0, 0.0),
            at(-30.0, 0.0),
            vec![],
            false,
            &["Main"],
        ),
        (
            column("thumb", 0),
            at(60.0, 0.0),
            at(60.0, 0.0),
            vec!["matrix/main/r0c0"],
            false,
            &["Thumb", "Main R1C1"],
        ),
        (
            matrix("thumb"),
            at(-30.0, 0.0),
            at(60.0, 0.0),
            vec!["matrix/main/r0c0"],
            true,
            &["Main R1C1"],
        ),
        (
            matrix("main"),
            at(-30.0, 0.0),
            at(-30.0, 0.0),
            vec![],
            false,
            &["Left half"],
        ),
        (
            key(1, 2),
            at(8.0, 0.0),
            at(8.0, 19.0),
            vec!["matrix/main/r0c2"],
            true,
            &["R1C3"],
        ),
        (
            key(0, 1),
            at(-11.0, 0.0),
            at(-11.0, 0.0),
            vec![],
            false,
            &["Column 2"],
        ),
        (
            row(1),
            at(-30.0, 0.0),
            at(-30.0, 19.0),
            vec!["matrix/main/r0c0", "matrix/main/r0c1", "matrix/main/r0c2"],
            true,
            &["Row 1"],
        ),
        (row(0), at(-30.0, 0.0), at(-30.0, 0.0), vec![], false, &[]),
        (
            TreeContext::Component {
                part_id: Some("matrix/main/r1c2".into()),
                matrix_id: Some("main".into()),
                row: Some(1),
                column: Some(2),
                assembly_id: None,
            },
            at(8.0, 0.0),
            at(8.0, 19.0),
            vec!["matrix/main/r0c2"],
            true,
            &["R1C3"],
        ),
        (
            part_context("u1"),
            at(-30.0, 0.0),
            at(-5.0, 2.0),
            vec!["matrix/main/r0c0"],
            true,
            &["Main R1C1"],
        ),
        (
            part_context("u2"),
            at(10.0, 5.0),
            at(10.0, 5.0),
            vec![],
            false,
            &["Left half"],
        ),
    ];
    for (context, anchor, selection, highlight, tied, label_facts) in cases {
        let badge = badge(context.clone()).unwrap_or_else(|| panic!("{context:?} badges"));
        assert_eq!(badge.anchor, anchor, "{context:?} anchor");
        assert_eq!(badge.selection, selection, "{context:?} selection");
        assert_eq!(badge.highlight, highlight, "{context:?} highlight");
        assert_eq!(badge.tied, tied, "{context:?} tie");
        for fact in label_facts {
            assert!(
                badge.label.contains(fact),
                "{context:?}: {:?} lacks {fact}",
                badge.label
            );
        }
    }
}

#[test]
fn stale_cleared_and_non_matrix_selections_have_no_badge() {
    let document = document();
    let scenes = scenes();
    let refs: Vec<&MatrixScene> = scenes.iter().collect();
    let thumb = TreeContext::Matrix {
        matrix_id: "thumb".into(),
    };
    assert!(anchor_badge(&document, &refs, Some(&thumb)).is_some());
    assert_eq!(anchor_badge(&document, &refs, None), None);
    assert_eq!(
        anchor_badge(
            &document,
            &refs,
            Some(&TreeContext::Board {
                board_id: "board".into()
            })
        ),
        None,
        "a board selection is not a matrix object"
    );
    assert!(badge(part_context("matrix/main/r0c0")).is_none());
    assert!(badge(part_context("missing-part")).is_none());

    let mut gone = scenes.clone();
    gone[0]
        .cells
        .retain(|cell| !(cell.row == 0 && cell.column == 0));
    let refs: Vec<&MatrixScene> = gone.iter().collect();
    assert_eq!(
        anchor_badge(&document, &refs, Some(&thumb)),
        None,
        "a removed anchor key leaves no badge"
    );
}
