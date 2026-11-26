//! Port of `layout_field_preview_tests.rs`: the amber at-rest preview for
//! one Inspector number field, resolved against the live accepted document
//! and scenes, plus the show/release/clear signal lifecycle.
use super::{SelectionHarness, open_runtime, revision, select_harness};
use crate::matrix_relations::field_preview;
use crate::matrix_transform_operation::MatrixTransformField;
use crate::objects::TreeContext;
use boardstudio_model::model::{MatrixSplayAffect, ProjectDoc};
use boardstudio_web_ui_model::state::{FieldPreview, FieldPreviewState};
use dioxus::prelude::*;
use serde_json::json;
use std::cell::Cell;
use std::rc::Rc;

const ROWS: u32 = 2;
const COLUMNS: u32 = 4;

/// A mirrored pair opened directly, following the ticket-14 split-document
/// pattern: the pair link (not an edit) is what the preview reads for the
/// mirrored half. The right origin is the reflection of the left (-20)
/// about the pair axis (10).
fn mirrored_document() -> ProjectDoc {
    fn matrix_part_definition(id: &str, kind: &str, courtyard: [[f64; 2]; 4]) -> serde_json::Value {
        json!({
            "id": id, "name": id, "kind": kind,
            "courtyard": courtyard.map(|[x, y]| json!({ "x": x, "y": y })),
            "pads": [{ "id": "p0", "number": "1", "at": { "x": 0.0, "y": 0.0 },
                       "size": { "x": 2.0, "y": 2.0 }, "shape": "rect" }],
        })
    }
    let mut document = ProjectDoc::empty("field-preview", "Field preview");
    let courtyard = [[-7.0, -7.0], [7.0, 7.0], [7.0, -7.0], [-7.0, 7.0]];
    document.definitions.push(
        serde_json::from_value(matrix_part_definition("switch", "switch", courtyard)).unwrap(),
    );
    // Materialized key parts with canonical member ids, following the
    // ticket-14 split-document pattern: scenes resolve members against
    // these, so the preview names both halves.
    let mut board_parts = Vec::new();
    let mut matrices = Vec::new();
    for (id, origin_x, prefix) in [("left-matrix", -20.0, "L")] {
        let mut part_ids = Vec::new();
        let mut cells = Vec::new();
        for row in 0..ROWS {
            for column in 0..COLUMNS {
                let part_id = format!("matrix/{id}/r{row}c{column}");
                part_ids.push(part_id.clone());
                board_parts.push(part_id.clone());
                document.parts.push(
                    serde_json::from_value(json!({
                        "id": part_id, "definitionId": "switch",
                        "reference": format!("{prefix}{row}{column}"),
                        "pose": {"at": {"x": origin_x + column as f64 * 19.0,
                                                "y": row as f64 * 19.0},
                                         "rotation": 0},
                        "side": "front"
                    }))
                    .unwrap(),
                );
                cells.push(json!({"row": row, "column": column, "enabled": true}));
            }
        }
        matrices.push(json!({
            "id": id, "rows": ROWS, "columns": COLUMNS,
            "pitch": { "x": 19.0, "y": 19.0 }, "origin": { "x": origin_x, "y": 0.0 },
            "definitionId": "switch", "boardId": "board", "partIds": part_ids,
            "cells": cells
        }));
    }
    for matrix in matrices {
        document
            .matrices
            .push(serde_json::from_value(matrix).unwrap());
    }
    document.boards.push(
        serde_json::from_value(json!({
            "id": "board", "name": "Board", "outlineIds": [],
            "partIds": board_parts, "netIds": [], "thickness": 1.6
        }))
        .unwrap(),
    );
    // Layout records go through JSON so additive optional link fields
    // (half-frame contract work in flight) cannot break this fixture.
    document.layouts.push(
        serde_json::from_value(json!({
            "id": "source-layout", "name": "Left half", "boardId": "board",
            "matrixIds": ["left-matrix"], "partIds": []
        }))
        .unwrap(),
    );
    document.layouts.push(
        serde_json::from_value(json!({
            "id": "paired-layout", "name": "Right half", "boardId": "board",
            "matrixIds": [], "partIds": []
        }))
        .unwrap(),
    );
    document.mirrored_pairs = serde_json::from_value(json!([{
        "id": "pair",
        "source": {"kind": "sameBoardLayout", "id": "source-layout"},
        "destination": {"kind": "sameBoardLayout", "id": "paired-layout"},
        "mapping": {"at": {"x": 20.0, "y": 0.0}, "rotation": 0.0},
        "overrides": []
    }]))
    .unwrap();
    document
}

fn mount() -> SelectionHarness {
    let runtime = open_runtime(mirrored_document());
    let harness = select_harness(runtime);
    harness.select(TreeContext::Column {
        matrix_id: "left-matrix".into(),
        column: 1,
    });
    harness
}

fn spread_preview(harness: &SelectionHarness, context: &TreeContext) -> Option<FieldPreviewState> {
    let model = harness.runtime.model();
    let accepted = model.accepted.as_ref().expect("accepted document");
    // The hovered field resolves against the resolved document and live
    // accepted scenes from the Editor-provided preview source.
    let document = boardstudio_application::resolved_document(&accepted.document);
    field_preview(
        &document,
        &accepted.scene.matrix_scenes,
        context,
        MatrixTransformField::ColumnSpread,
        MatrixSplayAffect::Following,
    )
    .map(|preview| FieldPreviewState {
        parts: preview.parts,
        hint: preview.hint,
    })
}

/// The `(matrix, column)` behind every previewed member id.
fn previewed_slots(parts: &[String]) -> Vec<(String, u32)> {
    parts
        .iter()
        .map(|id| {
            let id = id.strip_prefix("matrix/").expect("matrix member id");
            let (matrix, cell) = id.rsplit_once("/r").expect("row member id");
            let (_, column) = cell.split_once('c').expect("column member id");
            (matrix.to_owned(), column.parse().expect("column parses"))
        })
        .collect()
}

type PreviewProbe = Rc<Cell<Option<FieldPreview>>>;

fn preview_host() -> Element {
    let probe = use_context::<PreviewProbe>();
    let signal = use_signal(|| None::<FieldPreviewState>);
    probe.set(Some(FieldPreview(signal)));
    rsx! {}
}

fn preview_signal() -> (FieldPreview, VirtualDom) {
    let probe = PreviewProbe::default();
    let mut dom = VirtualDom::new(preview_host);
    dom.provide_root_context(probe.clone());
    dom.rebuild_in_place();
    (probe.take().expect("preview host provides the signal"), dom)
}

/// Hovering (or keyboard-focusing) the column Spread field previews columns
/// 2-4 on both halves: 12 keys, "Moves 12 keys (6 per half)". Leaving (or
/// blurring) clears it. Previewing and clearing write no revision.
#[test]
fn hovering_a_column_field_previews_its_keys_on_both_halves() {
    let harness = mount();
    let context = TreeContext::Column {
        matrix_id: "left-matrix".into(),
        column: 1,
    };
    assert_eq!(
        harness
            .selected()
            .as_ref()
            .map(|selected| &selected.context),
        Some(&context),
        "the column selection lands through the real route"
    );
    let before = revision(&harness.runtime);
    let preview = spread_preview(&harness, &context).expect("Spread previews the keys it carries");
    assert_eq!(
        preview.parts.len(),
        12,
        "Spread carries 6 own + 6 mirrored keys"
    );
    let slots = previewed_slots(&preview.parts);
    assert!(
        slots.iter().all(|(_, column)| [1, 2, 3].contains(column)),
        "only columns 2-4 move: {slots:?}"
    );
    assert_eq!(
        slots
            .iter()
            .filter(|(matrix, _)| matrix == "left-matrix")
            .count(),
        6,
        "the own half moves: {slots:?}"
    );
    assert_eq!(
        slots
            .iter()
            .filter(|(matrix, _)| matrix == "mirror_70616972_left-matrix")
            .count(),
        6,
        "the mirrored half moves: {slots:?}"
    );
    assert!(
        slots
            .iter()
            .all(|(matrix, _)| matrix == "left-matrix" || matrix == "mirror_70616972_left-matrix"),
        "no other matrix moves: {slots:?}"
    );
    assert_eq!(
        preview.hint, "Moves 12 keys (6 per half)",
        "the canvas hint names the move"
    );
    // Only the persistent anchor target stays violet: the previous column.
    let badge = super::badge_for(&harness, &context).expect("the column draws a badge");
    assert_eq!(
        badge.highlight.len(),
        2,
        "the previous column is the anchor target"
    );
    assert_eq!(
        revision(&harness.runtime),
        before,
        "previewing writes no revision"
    );

    // Leaving the field clears its preview; clearing writes no revision.
    let (shown, _dom) = preview_signal();
    shown.show(preview.clone());
    assert_eq!(shown.0.peek().as_ref(), Some(&preview));
    shown.release(&preview.parts);
    assert!(shown.0.peek().is_none());
    assert_eq!(
        revision(&harness.runtime),
        before,
        "clearing writes no revision"
    );
}

/// Focus and blur drive the same show/clear lifecycle as hover and leave,
/// and leaving one field never clears the preview of another that has focus.
#[test]
fn field_preview_signal_shows_and_releases_by_ownership() {
    let (shown, _dom) = preview_signal();
    assert!(shown.0.peek().is_none());
    let first = FieldPreviewState {
        parts: vec!["matrix/left-matrix/r0c1".into()],
        hint: "Moves 1 key".into(),
    };
    shown.show(first.clone());
    assert_eq!(shown.0.peek().as_ref(), Some(&first));
    // A stale leave for another field's parts leaves the preview standing.
    shown.release(&["matrix/left-matrix/r0c2".into()]);
    assert_eq!(shown.0.peek().as_ref(), Some(&first));
    // Blur (or leave) releases the preview it showed.
    shown.release(&first.parts);
    assert!(shown.0.peek().is_none());
    // Clearing an empty preview is a silent no-op.
    shown.clear();
    assert!(shown.0.peek().is_none());
}

/// Changing the selection ends the field preview: Spread carries nothing for
/// a key selection, so the Editor clears the stale column preview.
#[test]
fn changing_the_selection_clears_the_field_preview() {
    let harness = mount();
    let column = TreeContext::Column {
        matrix_id: "left-matrix".into(),
        column: 1,
    };
    let preview =
        spread_preview(&harness, &column).expect("the column preview stands before the change");
    let (shown, _dom) = preview_signal();
    shown.show(preview);
    assert!(shown.0.peek().is_some());

    let key = TreeContext::Key {
        matrix_id: "left-matrix".into(),
        row: 0,
        column: 0,
    };
    harness.select(key.clone());
    assert_eq!(
        harness
            .selected()
            .as_ref()
            .map(|selected| &selected.context),
        Some(&key),
        "the key selection lands through the real route"
    );
    assert!(
        spread_preview(&harness, &key).is_none(),
        "Spread carries nothing once a key is selected"
    );
    shown.clear();
    assert!(shown.0.peek().is_none());
}
