//! Relations projection tests: scenes come from a real `CoreEngine`, never hand-built.

use super::super::engine_test_support::{edit_engine, open_engine};
use super::*;
use boardstudio_model::model::SceneDelta;
use boardstudio_model::model::{ConstraintEndpoint, ConstraintRelation, EditOperation};
use serde_json::json;
use std::collections::BTreeSet;

const MATRIX: &str = "main";

struct World {
    document: ProjectDoc,
    scene: MatrixScene,
    scenes: Vec<MatrixScene>,
}

fn definition(id: &str, kind: &str) -> serde_json::Value {
    json!({
        "id": id, "name": id, "kind": kind,
        "courtyard": [
            { "x": -7.0, "y": -7.0 }, { "x": 7.0, "y": -7.0 },
            { "x": 7.0, "y": 7.0 }, { "x": -7.0, "y": 7.0 }
        ],
        "pads": [{ "id": "p0", "number": "1", "at": { "x": 0.0, "y": 0.0 },
                   "size": { "x": 2.0, "y": 2.0 }, "shape": "rect" }],
    })
}

fn base() -> ProjectDoc {
    let mut document = serde_json::to_value(ProjectDoc::empty("relations", "Relations")).unwrap();
    document["definitions"] = json!([
        definition("switch", "switch"),
        definition("diode", "passive")
    ]);
    document["boards"] = json!([{ "id": "board", "name": "Board", "outlineIds": [],
        "partIds": [], "netIds": [], "thickness": 1.6 }]);
    serde_json::from_value(document).unwrap()
}

fn matrix(rows: u32, columns: u32, extra: serde_json::Value) -> serde_json::Value {
    let mut matrix = json!({
        "id": MATRIX, "rows": rows, "columns": columns,
        "pitch": { "x": 19.0, "y": 19.0 }, "origin": { "x": 0.0, "y": 0.0 },
        "definitionId": "switch", "boardId": "board", "partIds": []
    });
    for (key, value) in extra.as_object().into_iter().flatten() {
        matrix[key] = value.clone();
    }
    matrix
}

fn world_of(delta: SceneDelta, document: ProjectDoc, matrix_id: &str) -> World {
    let scene = delta
        .matrix_scenes
        .iter()
        .find(|scene| scene.matrix_id == matrix_id)
        .expect("the matrix has a scene")
        .clone();
    World {
        document,
        scene,
        scenes: delta.matrix_scenes,
    }
}

fn set_matrix(matrix: serde_json::Value) -> EditOperation {
    EditOperation::SetMatrix {
        matrix: serde_json::from_value(matrix).unwrap(),
        definitions: None,
    }
}

fn world(matrix_json: serde_json::Value) -> World {
    let (mut engine, _, opened) = open_engine(base());
    let (delta, document) = edit_engine(&mut engine, &opened, set_matrix(matrix_json));
    world_of(delta, document, MATRIX)
}

fn reopen(document: ProjectDoc, matrix_id: &str) -> World {
    let (_, scene, document) = open_engine(document);
    world_of(scene, document, matrix_id)
}

fn relations(world: &World, context: TreeContext) -> Option<MatrixRelations> {
    matrix_relations(&world.document, &world.scene, &context, &world.scenes)
}

fn anchored_pair() -> (World, World) {
    let main = matrix(2, 2, json!({}));
    let thumb = matrix(
        1,
        2,
        json!({"id": "thumb",
               "anchor": {"matrixId": "main", "row": 1, "column": 1,
                          "follow": ["x", "y"]}}),
    );
    let mut document = serde_json::to_value(base()).unwrap();
    document["matrices"] = json!([main, thumb]);
    document["layouts"] = json!([{ "id": "layout", "name": "Layout",
        "boardId": "board", "matrixIds": ["main", "thumb"], "partIds": [] }]);
    let (_, scene, document) = open_engine(serde_json::from_value(document).unwrap());
    (
        world_of(scene.clone(), document.clone(), MATRIX),
        world_of(scene, document, "thumb"),
    )
}

#[test]
fn anchored_and_aggregate_matrices_name_their_follow_keys_dependants_and_anchored_parts() {
    // anchored matrices name their follow key subset and dependants
    {
        let (main, thumb) = anchored_pair();
        let thumb_matrix = TreeContext::Matrix {
            matrix_id: "thumb".into(),
        };
        let follows = relations(&thumb, thumb_matrix).unwrap();
        let item = follows
            .structure
            .iter()
            .find(|item| item.label == "Follows")
            .expect("an anchored matrix follows its anchor key");
        assert_eq!(numbers(&item.value), [2.0, 2.0]);
        assert!(item.value.contains("main"));
        assert_eq!(
            item.target,
            Some(TreeContext::Key {
                matrix_id: MATRIX.into(),
                row: 1,
                column: 1,
            })
        );

        let main_matrix = TreeContext::Matrix {
            matrix_id: MATRIX.into(),
        };
        let followed = relations(&main, main_matrix).unwrap();
        let item = followed
            .structure
            .iter()
            .find(|item| item.label == "Followed by")
            .expect("an anchor matrix names its dependants");
        assert!(item.value.contains("thumb"), "{}", item.value);
        assert_eq!(
            item.target,
            Some(TreeContext::Matrix {
                matrix_id: "thumb".into(),
            })
        );

        let anchor_key = relations(&main, key(1, 1)).unwrap();
        let item = anchor_key
            .structure
            .iter()
            .find(|item| item.label == "Followed by")
            .expect("an anchor key names the matrices it moves");
        assert!(item.value.contains("thumb"), "{}", item.value);
    }

    // aggregate anchors render one chain entry per part
    {
        let (main, thumb) = aggregate_pair();
        let chain = relations(&thumb, matrix_in("thumb")).unwrap();
        assert_numbers(&chain.structure, "Anchor", &[2.0]);
        let anchor = chain
            .structure
            .iter()
            .find(|item| item.label == "Anchor")
            .expect("the aggregate names its method");
        assert!(anchor.opens_editor, "the Anchor entry opens the Inspector");
        let parts: Vec<&RelationItem> = chain
            .structure
            .iter()
            .filter(|item| item.label == "Anchor part")
            .collect();
        assert_eq!(parts.len(), 2, "one chain entry per part");
        assert_eq!(numbers(&parts[0].value), [1.0, 1.0]);
        assert_eq!(parts[0].target, Some(key_in(MATRIX, 0, 0)));
        assert_eq!(parts[0].highlight, vec!["matrix/main/r0c0"]);
        assert!(!parts[0].opens_editor, "part entries navigate");
        assert_eq!(numbers(&parts[1].value), [1.0, 3.0]);
        assert_eq!(parts[1].target, Some(key_in(MATRIX, 0, 2)));
        assert_eq!(parts[1].highlight, vec!["matrix/main/r0c2"]);
        let follows = chain
            .structure
            .iter()
            .find(|item| item.label == "Follows")
            .expect("the aggregate names its Follow subset");
        assert!(follows.value.contains("rotation"), "{}", follows.value);
        assert_eq!(follows.target, None, "no single key to navigate to");
        assert_eq!(
            follows.highlight,
            vec!["matrix/main/r0c0", "matrix/main/r0c2"],
            "the Follow subset highlights every part"
        );

        let followed = relations(&main, matrix_context()).unwrap();
        assert!(
            followed
                .structure
                .iter()
                .any(|item| item.label == "Followed by" && item.value.contains("thumb")),
            "a matrix depended on through a part names its dependant"
        );
        let key_chain = relations(&main, key(0, 0)).unwrap();
        assert!(
            key_chain
                .structure
                .iter()
                .any(|item| item.label == "Followed by" && item.value.contains("thumb")),
            "a part key names the aggregate depending on it"
        );
        let row_chain = relations(&thumb, row_in("thumb", 0)).unwrap();
        let frames: Vec<&RelationItem> = row_chain
            .structure
            .iter()
            .filter(|item| item.label == "Anchor frame")
            .collect();
        assert_eq!(frames.len(), 2, "the row chain carries one frame per part");
        assert_eq!(numbers(&frames[0].value), [1.0, 1.0]);
        assert_eq!(frames[0].target, Some(key_in(MATRIX, 0, 0)));
        assert_eq!(frames[0].highlight, vec!["matrix/main/r0c0"]);
    }

    // an anchor key names the parts anchored to it
    {
        let mut document = serde_json::to_value(base()).unwrap();
        document["matrices"] = json!([matrix(2, 2, json!({}))]);
        document["boards"] = json!([{ "id": "board", "name": "Board", "outlineIds": [],
            "partIds": ["u1"], "netIds": [], "thickness": 1.6 }]);
        document["layouts"] = json!([{ "id": "layout", "name": "Layout",
            "boardId": "board", "matrixIds": [MATRIX], "partIds": ["u1"] }]);
        document["parts"] = json!([{
            "id": "u1", "definitionId": "switch", "reference": "U1",
            "pose": { "at": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 }, "side": "front",
            "anchor": { "matrixId": MATRIX, "row": 0, "column": 1,
              "follow": ["x", "y", "rotation"],
              "spread": 0.0, "stagger": 0.0, "splay": 0.0,
              "offset": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 } }]);
        let (_, scene, document) = open_engine(serde_json::from_value(document).unwrap());
        let world = world_of(scene, document, MATRIX);
        let anchored = relations(&world, key(0, 1)).expect("the anchor key has a chain");
        let item = anchored
            .structure
            .iter()
            .find(|item| item.label == "Anchors part")
            .expect("the anchor key lists its anchored part");
        assert_eq!(item.value, "U1");
        assert_eq!(
            item.target,
            Some(TreeContext::Component {
                part_id: Some("u1".into()),
                matrix_id: None,
                row: None,
                column: None,
                assembly_id: None,
            })
        );
        let unanchored = relations(&world, key(0, 0)).expect("the plain key has a chain");
        assert!(
            unanchored
                .structure
                .iter()
                .all(|item| item.label != "Anchors part"),
            "a key with no anchored parts names none"
        );
    }
}

fn matrix_context() -> TreeContext {
    TreeContext::Matrix {
        matrix_id: MATRIX.into(),
    }
}

/// Ticket 32 slice, RED: an aggregate anchor renders one chain entry per part
/// from Core facts; part entries navigate to their key and hovering one
/// highlights exactly that part key. The pair is built through Core edits so
/// member parts materialize the way the canvas sees them.
fn aggregate_pair() -> (World, World) {
    let main = matrix(1, 3, json!({}));
    let thumb = matrix(
        1,
        1,
        json!({"id": "thumb",
               "anchor": {"follow": ["x", "y", "rotation"],
                          "aggregate": {"method": "average",
                              "parts": [{"matrixId": "main", "row": 0, "column": 0},
                                        {"matrixId": "main", "row": 0, "column": 2}]}}}),
    );
    // Member parts materialize the scene identities the chain highlights.
    let parts: Vec<serde_json::Value> = ["main/r0c0", "main/r0c1", "main/r0c2", "thumb/r0c0"]
        .iter()
        .enumerate()
        .map(|(index, key)| {
            json!({ "id": format!("matrix/{key}"), "definitionId": "switch",
                    "reference": format!("K{}", index + 1),
                    "pose": { "at": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 },
                    "side": "front" })
        })
        .collect();
    let part_ids: Vec<serde_json::Value> = parts.iter().map(|part| part["id"].clone()).collect();
    let mut document = serde_json::to_value(base()).unwrap();
    document["matrices"] = json!([main, thumb]);
    document["matrices"][0]["partIds"] =
        json!(["matrix/main/r0c0", "matrix/main/r0c1", "matrix/main/r0c2"]);
    document["matrices"][1]["partIds"] = json!(["matrix/thumb/r0c0"]);
    document["boards"][0]["partIds"] = serde_json::Value::Array(part_ids);
    document["parts"] = serde_json::Value::Array(parts);
    document["layouts"] = json!([{ "id": "layout", "name": "Layout",
        "boardId": "board", "matrixIds": ["main", "thumb"], "partIds": [] }]);
    let (_, scene, document) = open_engine(serde_json::from_value(document).unwrap());
    (
        world_of(scene.clone(), document.clone(), MATRIX),
        world_of(scene, document, "thumb"),
    )
}

fn row_in(matrix_id: &str, row: u32) -> TreeContext {
    TreeContext::Row {
        matrix_id: matrix_id.into(),
        row,
    }
}

fn column(column: u32) -> TreeContext {
    TreeContext::Column {
        matrix_id: MATRIX.into(),
        column,
    }
}

fn row(row: u32) -> TreeContext {
    TreeContext::Row {
        matrix_id: MATRIX.into(),
        row,
    }
}

fn key(row: u32, column: u32) -> TreeContext {
    key_in(MATRIX, row, column)
}

fn key_in(matrix_id: &str, row: u32, column: u32) -> TreeContext {
    TreeContext::Key {
        matrix_id: matrix_id.into(),
        row,
        column,
    }
}

fn matrix_in(matrix_id: &str) -> TreeContext {
    TreeContext::Matrix {
        matrix_id: matrix_id.into(),
    }
}

/// The signed numbers in a rendered value, so tests pin the projected facts
/// rather than the sentence or the minus glyph around them.
fn numbers(text: &str) -> Vec<f64> {
    let normalized = text.replace('\u{2212}', "-");
    let mut out = Vec::new();
    let mut token = String::new();
    for ch in normalized.chars().chain(std::iter::once(' ')) {
        let continues = ch.is_ascii_digit()
            || (ch == '.' && !token.is_empty())
            || (ch == '-' && token.is_empty());
        if continues {
            token.push(ch);
        } else {
            if let Ok(number) = token.parse() {
                out.push(number);
            }
            token.clear();
        }
    }
    out
}

fn assert_numbers(items: &[RelationItem], label: &str, expected: &[f64]) {
    assert_eq!(numbers(value(items, label)), expected, "{label}");
}

fn value<'a>(items: &'a [RelationItem], label: &str) -> &'a str {
    &items
        .iter()
        .find(|item| item.label == label)
        .unwrap_or_else(|| panic!("no {label:?} in {items:#?}"))
        .value
}

#[test]
fn matrix_summaries_show_structure_common_values_and_no_per_half_split_when_unmirrored() {
    // a blank matrix shows structure at once and no departures or constraints
    {
        let world = world(matrix(5, 7, json!({})));

        let matrix = relations(&world, matrix_context()).unwrap();
        assert_numbers(&matrix.structure, "Matrix", &[5.0, 7.0, 35.0]);
        assert_numbers(&matrix.structure, "Pitch", &[19.0, 19.0]);
        assert_numbers(&matrix.structure, "Origin", &[0.0, 0.0]);
        assert_eq!(value(&matrix.structure, "Linked half"), "Independent");
        assert!(matrix.departures.is_empty() && matrix.constraints.is_empty());
        assert_eq!(
            matrix.structure[0].highlight.len(),
            35,
            "the matrix item highlights every key"
        );

        let third = relations(&world, column(2)).unwrap();
        assert_numbers(&third.structure, "Stagger", &[0.0, 2.0]);
        let inherited: Vec<_> = third
            .structure
            .iter()
            .filter(|item| item.label == "Inherited by")
            .map(|item| numbers(&item.value))
            .collect();
        assert_eq!(inherited, [[4.0], [5.0], [6.0], [7.0]]);
        assert!(third.departures.is_empty() && third.constraints.is_empty());

        let key = relations(&world, key(0, 0)).unwrap();
        assert_numbers(&key.structure, "Pitch cell", &[1.0, 1.0]);
        assert!(key.departures.is_empty() && key.constraints.is_empty());
    }

    // a matrix chain shows common values or varies
    {
        let world = world(matrix(
            2,
            2,
            json!({
                "columnLayout": [{}, {"stagger": 2.0}],
                "rowLayout": [{}, {"shift": {"x": 1.0, "y": 0.0}}],
            }),
        ));

        let summary = relations(&world, matrix_context()).unwrap();
        assert_eq!(value(&summary.structure, "Column stagger"), "Varies");
        assert_numbers(&summary.structure, "Column spread", &[19.0]);
        assert_eq!(value(&summary.structure, "Row shift"), "Varies");
        assert_eq!(value(&summary.structure, "Key shift"), "none");
    }

    // an unmirrored matrix has no per half split
    {
        let world = world(matrix(2, 5, json!({})));
        let preview = preview(&world, column(1), MatrixTransformField::ColumnSpread)
            .expect("spread previews the keys it carries");
        assert_eq!(preview.parts.len(), 8);
        assert_eq!(numbers(&preview.hint), [8.0], "{}", preview.hint);
    }
}

#[test]
fn chains_read_relative_cumulative_transported_or_varying_values() {
    // staggers read relative to the previous column with a cumulative value
    {
        let world = world(matrix(
            1,
            3,
            json!({ "columnLayout": [{"stagger": 0.0}, {"stagger": 2.0}, {"stagger": -1.0}]
            }),
        ));

        let first = relations(&world, column(0)).unwrap();
        assert_numbers(&first.structure, "Stagger", &[0.0]);
        let second = relations(&world, column(1)).unwrap();
        assert_numbers(&second.structure, "Stagger", &[2.0, 1.0, 2.0]);
        let third = relations(&world, column(2)).unwrap();
        assert_numbers(&third.structure, "Stagger", &[-1.0, 2.0, 1.0]);
    }

    // a bent key reports its transported cumulative shift from core facts
    {
        // Row 0 shifts (10, 0) then bends 90; row 1 shifts (10, 0) into the turned
        // heading. A raw sum would read (20, 0); the kernel transports the second
        // shift through the carried bend, so the matrix-axes cumulative shift at
        // row 1 is (10, 10).
        let world = world(matrix(
            2,
            1,
            json!({ "rowLayout": [{ "shift": { "x": 10.0, "y": 0.0 }, "bend": 90.0 },
                                  { "shift": { "x": 10.0, "y": 0.0 } }] }),
        ));

        let first = relations(&world, key(0, 0)).unwrap();
        assert_numbers(&first.structure, "Cumulative shift", &[10.0, 0.0]);
        assert_numbers(&first.structure, "Cumulative bend", &[90.0]);

        let key = relations(&world, key(1, 0)).unwrap();
        assert_numbers(&key.structure, "Row shift", &[10.0, 0.0]);
        assert_eq!(value(&key.structure, "Key shift"), "none");
        assert_eq!(value(&key.structure, "Row bend"), "none");
        assert_numbers(&key.structure, "Cumulative shift", &[10.0, 10.0]);
        assert_numbers(&key.structure, "Cumulative bend", &[90.0]);
        assert_eq!(
            key.structure
                .iter()
                .find(|item| item.label == "Row shift")
                .and_then(|item| item.target.clone()),
            Some(TreeContext::Row {
                matrix_id: MATRIX.into(),
                row: 1,
            }),
            "a carried contribution navigates to the row that authors it"
        );
    }

    // a row chain shows its padding and mixed key shifts as varies
    {
        let world = world(matrix(
            3,
            2,
            json!({
                "rowLayout": [{}, {"padding": 5.0, "shift": {"x": 1.0, "y": 0.0}}, {}],
                "cells": [
                    {"row": 1, "column": 0, "enabled": true, "shift": {"x": 3.0, "y": 0.0}},
                    {"row": 1, "column": 1, "enabled": true, "shift": {"x": 4.0, "y": 0.0}},
                ],
            }),
        ));

        let row = relations(&world, row(1)).unwrap();
        assert_numbers(&row.structure, "Padding", &[5.0]);
        assert_numbers(&row.structure, "Row shift", &[1.0, 0.0]);
        assert_eq!(value(&row.structure, "Key shift"), "Varies");
        assert_eq!(value(&row.structure, "Cumulative shift"), "Varies");
        assert_numbers(&row.structure, "Cumulative bend", &[0.0]);
        let inherited: Vec<_> = row
            .structure
            .iter()
            .filter(|item| item.label == "Inherited by")
            .map(|item| numbers(&item.value))
            .collect();
        assert_eq!(inherited, [[3.0]]);
    }

    // a column chain marks before turns totals and mixed shifts as varies
    {
        let world = world(matrix(
            2,
            2,
            json!({
                "columnLayout": [{}, {"spread": 20.0, "stagger": 2.0, "splay": 15.0,
                                     "rotation": 5.0}],
                "cells": [
                    {"row": 0, "column": 1, "enabled": true, "shift": {"x": 3.0, "y": 0.0}},
                ],
            }),
        ));

        let col = relations(&world, column(1)).unwrap();
        assert_numbers(&col.structure, "Stagger", &[2.0, 1.0, 2.0]);
        assert_numbers(&col.structure, "Column spread", &[20.0]);
        assert_numbers(&col.structure, "Column turn", &[15.0, 5.0]);
        assert_eq!(value(&col.structure, "Key shift"), "Varies");
        let first = relations(&world, column(0)).unwrap();
        assert_numbers(&first.structure, "Column spread", &[1.0]);
    }
}

#[test]
fn cross_matrix_selection_notes_and_removed_or_foreign_contexts_project_nothing_or_one_note() {
    // selected parts in two matrices yield a single context note
    {
        let (mut engine, _, opened) = open_engine(base());
        let (_, first) = edit_engine(
            &mut engine,
            &opened,
            set_matrix(matrix(1, 1, json!({"id": "left"}))),
        );
        let (scene, _) = edit_engine(
            &mut engine,
            &first,
            set_matrix(matrix(1, 1, json!({"id": "right"}))),
        );
        let members: Vec<String> = scene
            .matrix_scenes
            .iter()
            .flat_map(|scene| scene.cells.iter().filter_map(|cell| cell.member_id.clone()))
            .collect();
        assert_eq!(members.len(), 2, "one live member per matrix");
        let context = TreeContext::Key {
            matrix_id: "left".into(),
            row: 0,
            column: 0,
        };
        let note =
            cross_matrix_note(&scene.matrix_scenes, &context, &members).expect("two matrices");
        assert_eq!(numbers(&note).first(), Some(&2.0), "{note}");
        assert!(
            cross_matrix_note(&scene.matrix_scenes, &context, &members[..1]).is_none(),
            "one matrix stays note-free"
        );
    }

    // a context naming a removed or foreign object projects nothing
    {
        let world = world(matrix(
            2,
            2,
            json!({ "cells": [
                { "row": 0, "column": 1, "enabled": false, "deleted": true },
                { "row": 1, "column": 1, "enabled": false }
            ] }),
        ));

        assert!(relations(&world, key(0, 1)).is_none(), "a removed key");
        assert!(
            relations(&world, key(1, 1)).is_some(),
            "a disabled key still exists"
        );
        assert!(
            relations(&world, column(2)).is_none(),
            "a column past the matrix"
        );
        assert!(
            relations(
                &world,
                TreeContext::Row {
                    matrix_id: MATRIX.into(),
                    row: 2
                }
            )
            .is_none(),
            "a row past the matrix"
        );
        assert!(
            relations(
                &world,
                TreeContext::Matrix {
                    matrix_id: "other".into()
                }
            )
            .is_none(),
            "another matrix"
        );
        let summary = relations(&world, matrix_context()).unwrap();
        assert_numbers(&summary.structure, "Matrix", &[2.0, 2.0, 2.0, 1.0, 1.0]);
    }
}

#[test]
fn column_offsets_are_one_departure_that_converts_only_when_two_dimensional() {
    // a column offset is one departure on that column only
    {
        let world = world(matrix(
            2,
            3,
            json!({ "columnLayout": [{"offset": {"x": 0.0, "y": 0.0}}, {"offset": {"x": 1.5, "y": 2.0}}]
            }),
        ));

        let offset = relations(&world, column(1)).unwrap();
        assert_eq!(offset.departures.len(), 1);
        let departure = &offset.departures[0];
        assert_eq!(departure.parameter, "Column offset");
        assert_eq!(numbers(&departure.value), [1.5, 2.0]);
        assert_eq!(
            departure.actions,
            [DepartureAction::Reset, DepartureAction::Convert]
        );
        assert_eq!(departure.target, Some(column(1)));

        assert!(relations(&world, column(0)).unwrap().departures.is_empty());
        assert!(relations(&world, column(2)).unwrap().departures.is_empty());
        let summary = relations(&world, matrix_context()).unwrap();
        assert_eq!(summary.departures.len(), 1);
        assert_eq!(summary.departures[0].parameter, "Columns with an offset");
    }

    // an x only column offset can reset but not convert
    {
        let world = world(matrix(
            2,
            3,
            json!({ "columnLayout": [{"offset": {"x": 0.0, "y": 0.0}}, {"offset": {"x": 1.5, "y": 0.0}}]
            }),
        ));
        let offset = relations(&world, column(1)).unwrap();
        assert_eq!(offset.departures.len(), 1);
        assert_eq!(offset.departures[0].actions, [DepartureAction::Reset]);
    }
}

#[test]
fn companions_show_their_core_mode_and_a_constrained_one_names_its_source() {
    let assemblies = |ids: [&str; 3]| -> Vec<serde_json::Value> {
        ids.iter()
            .enumerate()
            .map(|(index, id)| {
                json!({ "id": id, "definitionId": "diode", "offset": { "x": 0.0, "y": 8.0 + index as f64 * 3.0 } })
            })
            .collect()
    };
    let generated = world(matrix(
        1,
        1,
        json!({ "cells": [{ "row": 0, "column": 0, "enabled": true,
            "assemblies": assemblies(["a", "b", "c"]) }] }),
    ));
    let ids: Vec<String> = generated
        .scene
        .companions
        .iter()
        .map(|companion| companion.part_id.clone())
        .collect();
    assert_eq!(ids.len(), 3);

    // Core decides the modes: one authored by position override, one by a constraint.
    let mut document = generated.document.clone();
    document
        .parts
        .iter_mut()
        .find(|part| part.id == ids[1])
        .unwrap()
        .properties
        .get_or_insert_with(Default::default)
        .insert("layoutOverride".into(), json!(1));
    document.constraints.push(Constraint::Offset {
        id: "tie".into(),
        source_part_id: "matrix/main/r0c0".into(),
        target_part_id: ids[2].clone(),
        offset: Vec2 { x: 0.0, y: 12.0 },
        rotation: 0.0,
    });
    let world = reopen(document, MATRIX);

    let key = relations(&world, key(0, 0)).unwrap();
    let source = world
        .document
        .parts
        .iter()
        .find(|part| part.id == "matrix/main/r0c0")
        .unwrap()
        .reference
        .clone();
    let modes: Vec<&str> = key
        .structure
        .iter()
        .filter(|item| item.label.starts_with("Companion "))
        .map(|item| item.value.as_str())
        .collect();
    assert_eq!(modes.len(), 3);
    assert_eq!(
        modes.iter().collect::<BTreeSet<_>>().len(),
        3,
        "each Core mode reads differently: {modes:?}"
    );
    // Only the constrained companion names its source.
    let constrained = *modes
        .iter()
        .find(|mode| mode.contains(source.as_str()))
        .unwrap_or_else(|| panic!("no mode names source {source}: {modes:?}"));
    assert_eq!(
        modes
            .iter()
            .filter(|mode| mode.contains(source.as_str()))
            .count(),
        1
    );

    assert_eq!(
        key.departures.len(),
        1,
        "only the authored companion departs"
    );
    assert_eq!(key.departures[0].parameter, "Authored companion");
    assert_eq!(key.constraints.len(), 1);
    assert!(key.constraints[0].takes_precedence);
    assert_eq!(key.constraints[0].target.part_id, ids[2]);

    let component = relations(
        &world,
        TreeContext::Component {
            part_id: Some(ids[2].clone()),
            matrix_id: None,
            row: None,
            column: None,
            assembly_id: None,
        },
    )
    .unwrap();
    assert_eq!(value(&component.structure, "Placement"), constrained);
    assert_eq!(component.constraints.len(), 1);
}

#[test]
fn framed_constraints_project_their_relation_kind_and_authored_endpoint_views() {
    let generated = world(matrix(
        1,
        1,
        json!({ "cells": [{ "row": 0, "column": 0, "enabled": true,
            "assemblies": [{ "id": "D1", "definitionId": "diode", "offset": { "x": 0.0, "y": 8.0 } }] }] }),
    ));
    let key_id = generated.scene.cells[0]
        .member_id
        .clone()
        .expect("the matrix creates its key");
    let diode_id = generated.scene.companions[0].part_id.clone();
    let endpoints = || {
        (
            ConstraintEndpoint::Part {
                part_id: key_id.clone(),
            },
            ConstraintEndpoint::Part {
                part_id: diode_id.clone(),
            },
        )
    };
    let cases = [
        (
            "board-offset",
            ConstraintRelation::Offset {
                offset: Vec2 { x: 1.0, y: 2.0 },
                rotation: 3.0,
            },
            ConstraintKind::Offset,
        ),
        (
            "part-offset",
            ConstraintRelation::PartOffset {
                offset: Vec2 { x: 4.0, y: 5.0 },
                rotation: 6.0,
            },
            ConstraintKind::PartOffset,
        ),
        (
            "mirror-line",
            ConstraintRelation::MirrorLine {
                at: Vec2 { x: 7.0, y: -8.0 },
                angle: 37.0,
            },
            ConstraintKind::MirrorLine,
        ),
    ];

    for (id, relation, kind) in cases {
        let (source, target) = endpoints();
        let mut document = generated.document.clone();
        document.constraints.push(Constraint::Framed {
            id: id.into(),
            source: source.clone(),
            target: target.clone(),
            relation: relation.clone(),
        });
        let world = reopen(document, MATRIX);
        let projected = relations(&world, key(0, 0)).expect("the key projects");
        let item = projected
            .constraints
            .iter()
            .find(|item| item.id == id)
            .unwrap_or_else(|| panic!("the framed constraint {id:?} is listed"));

        assert_eq!(item.kind, kind, "the relation kind is not flattened");
        assert_eq!(
            item.source_endpoint, source,
            "the authored source view survives"
        );
        assert_eq!(
            item.target_endpoint, target,
            "the authored target view survives"
        );
        assert_eq!(item.relation.as_ref(), Some(&relation));
        assert_eq!(item.source.part_id, key_id);
        assert_eq!(item.target.part_id, diode_id);
    }
}

/// Ticket 16: hovering or focusing an Inspector number field previews, in
/// amber, the keys a change to that field would move. The pure projection
/// below resolves the affected members (including mirrored keys) without
/// writing the document; the canvas hint reads "Moves N keys (n per half)".
use crate::matrix_transform_operation::MatrixTransformField;
use boardstudio_model::model::MatrixSplayAffect;

fn preview(
    world: &World,
    context: TreeContext,
    field: MatrixTransformField,
) -> Option<FieldPreview> {
    field_preview(
        &world.document,
        &world.scenes,
        &context,
        field,
        MatrixSplayAffect::Following,
    )
}
