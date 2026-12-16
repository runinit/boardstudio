use super::*;
use crate::support::fixture;

#[test]
fn preview_does_not_commit_and_stale_edit_fails() {
    let (mut engine, mut doc) = fresh();
    doc.definitions.push(fixture::part_definition(
        "switch",
        "Switch",
        PartKind::Switch,
    ));
    doc.parts.push(fixture::part("k1", "switch", "SW1"));
    engine.open(doc).unwrap();
    let op = move_key("k1", 10.0, 5.0);
    let preview = preview_edit(&mut engine, 0, op.clone());
    assert_eq!(preview.revision, 0);
    assert_eq!(preview.transforms[0].pose.at.x, 10.0);
    let (_, snapshot) = scene(engine.snapshot());
    assert_eq!(snapshot.parts[0].pose.at.x, 0.0);
    assert!(engine.undo().is_err());
    let failed = move_parts(&[("k1", 20.0, 0.0), ("missing", 0.0, 0.0)]);
    assert!(
        engine
            .apply_edit(edit(0, EditPhase::Preview, failed))
            .is_err()
    );
    let (_, snapshot) = scene(engine.snapshot());
    assert_eq!(snapshot.parts[0].pose.at.x, 0.0);
    let (committed, _) = commit(&mut engine, 0, op.clone());
    assert_eq!(committed.revision, 1);
    assert!(engine.commit_edit(edit(0, EditPhase::Commit, op)).is_err());
}

#[test]
fn undo_redo_increments_revision() {
    use boardstudio_core::electrical::ElectricalMode;
    let (mut engine, mut doc) = fresh();
    doc.boards.push(fixture::board("board", "Board"));
    scene(engine.open(doc));
    let op = EditOperation::SetWiringMode {
        board_id: "board".into(),
        mode: ElectricalMode::Direct,
    };
    commit(&mut engine, 0, op);
    let (undo, doc) = scene(engine.undo());
    assert_eq!(undo.revision, 2);
    assert!(doc.hardware.is_none());
    let (redo, doc) = scene(engine.redo());
    assert_eq!(redo.revision, 3);
    assert_eq!(
        doc.hardware.as_ref().unwrap().boards[0].mode,
        ElectricalMode::Direct
    );
}

#[test]
fn mechanical_holes_do_not_need_pad_numbers() {
    let mut doc = matrix_doc();
    doc.definitions[0].pads = vec!["center", "left", "right"]
        .into_iter()
        .map(|id| Pad {
            number: String::new(),
            at: Vec2::default(),
            size: Vec2 { x: 2.0, y: 2.0 },
            drill: Some(2.0),
            plated: Some(false),
            ..pad(id, "", PadShape::Circle)
        })
        .collect();
    doc.parts.push(fixture::part("switch", "switch", "SW1"));
    let mut engine = CoreEngine::new();
    let (scene, _) = scene(engine.open(doc));
    assert!(
        !scene
            .findings
            .iter()
            .any(|finding| finding.id.contains(":number")
                || finding.id.contains(":duplicate-number"))
    );
}

#[test]
fn part_envelope_tracks_committed_move() {
    let (mut engine, mut doc) = fresh();
    doc.definitions.push(PartDefinition {
        courtyard: vec![
            Vec2 { x: -1.0, y: -1.0 },
            Vec2 { x: 1.0, y: -1.0 },
            Vec2 { x: 1.0, y: 1.0 },
            Vec2 { x: -1.0, y: 1.0 },
        ],
        ..fixture::part_definition("switch", "Switch", PartKind::Switch)
    });
    doc.parts.push(fixture::part("k1", "switch", "SW1"));
    doc.outline
        .push(envelope("boundary", vec!["k1".into()], 1.0));
    doc.boards.push(Board {
        outline_ids: vec!["boundary".into()],
        part_ids: vec!["k1".into()],
        ..fixture::board("board", "Board")
    });
    let (before, _) = scene(engine.open(doc));
    let op = move_key("k1", 10.0, 0.0);
    let (after, _) = commit(&mut engine, 0, op);
    let before_min = before.board_contours[0].contours[0]
        .points
        .iter()
        .map(|p| p.x)
        .fold(f64::INFINITY, f64::min);
    let after_min = after.board_contours[0].contours[0]
        .points
        .iter()
        .map(|p| p.x)
        .fold(f64::INFINITY, f64::min);
    assert_eq!(after_min - before_min, 10.0);
}

#[test]
fn add_part_targets_board_and_removal_cleans_both_boards() {
    let mut engine = CoreEngine::new();
    let mut doc = matrix_doc();
    doc.outline.push(envelope("right-edge", vec![], 3.0));
    doc.boards.push(Board {
        outline_ids: vec!["right-edge".into()],
        ..fixture::board("right", "Right")
    });
    engine.open(doc).unwrap();
    let part = fixture::part("k1", "switch", "SW1");
    let op = add_part(part.clone(), Some("right".into()), None, None);
    let preview = preview_edit(&mut engine, 0, op.clone());
    assert!(preview.board_readiness[1].pcb);
    assert!(!preview.board_readiness[0].pcb);
    assert!(scene(engine.snapshot()).1.parts.is_empty());
    assert!(engine.undo().is_err());
    let (_, added) = commit(&mut engine, 0, op);
    assert!(added.boards[0].part_ids.is_empty());
    assert_eq!(added.boards[1].part_ids, vec!["k1"]);
    let OutlineFeature::PartEnvelope { part_ids: left, .. } = &added.outline[0] else {
        panic!("expected envelope")
    };
    let OutlineFeature::PartEnvelope {
        part_ids: right, ..
    } = &added.outline[1]
    else {
        panic!("expected envelope")
    };
    assert!(left.is_empty());
    assert_eq!(right, &vec!["k1"]);
    let mut invalid = add_part(part, Some("missing".into()), None, None);
    assert!(
        engine
            .commit_edit(edit(1, EditPhase::Commit, invalid.clone()))
            .is_err()
    );
    if let EditOperation::AddPart { part, .. } = &mut invalid {
        part.id = "k2".into();
    }
    assert!(
        engine
            .commit_edit(edit(1, EditPhase::Commit, invalid))
            .is_err()
    );
    let (_, removed) = commit(
        &mut engine,
        1,
        EditOperation::RemoveParts {
            ids: vec!["k1".into()],
        },
    );
    assert!(removed.boards.iter().all(|board| board.part_ids.is_empty()));
    assert!(removed.outline.iter().all(|feature| matches!(feature, OutlineFeature::PartEnvelope { part_ids, .. } if part_ids.is_empty())));
}

#[test]
fn empty_definition_and_pad_ids_are_reported() {
    let (mut engine, mut doc) = fresh();
    doc.definitions.push(PartDefinition {
        pads: vec![Pad {
            drill: Some(f64::INFINITY),
            ..pad("", "", PadShape::Oval)
        }],
        ..fixture::part_definition("", "Custom", PartKind::Custom)
    });
    doc.parts.push(fixture::part("p", "", "U1"));
    let (scene, _) = scene(engine.open(doc));
    for suffix in ["id", "pad:0:id", "pad:0:drill"] {
        assert!(
            scene
                .findings
                .iter()
                .any(|finding| finding.id == format!("definition::{suffix}")),
            "missing {suffix}"
        );
    }
}

#[test]
fn add_part_refuses_definition_id_mismatch_without_mutation() {
    let (mut engine, document) = linked_pair();
    let mut definition = document.definitions[0].clone();
    definition.id = "catalogue/other-switch".into();
    let mut part = document.parts[0].clone();
    part.id = "board/mismatched-definition".into();
    part.reference = "MISMATCH1".into();
    let reply = engine.commit_edit(edit(
        document.revision,
        EditPhase::Commit,
        add_part(
            part,
            Some("board".into()),
            Some(definition),
            Some("left-layout".into()),
        ),
    ));
    assert!(reply.is_err(), "{reply:?}");
    let (_, after_refusal) = scene(engine.snapshot());
    assert_eq!(after_refusal, document);
}

#[test]
fn matrix_cells_preserve_survivors_and_companions() {
    let (mut engine, _, _) = open_engine(matrix_doc());
    let mut value = matrix(2, 2);
    set_row_offsets(
        &mut value,
        vec![Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 3.0, y: 0.0 }],
    );
    value.cells = vec![
        MatrixCell {
            enabled: false,
            ..fixture::cell(0, 1)
        },
        MatrixCell {
            variant: Some("hotswap".into()),
            offset: Some(Vec2 { x: 2.0, y: 1.0 }),
            rotation: Some(10.0),
            assemblies: vec![MatrixAssembly {
                id: "led".into(),
                definition_id: "switch".into(),
                offset: Vec2 { x: 0.0, y: 4.0 },
                rotation: None,
                side: None,
            }],
            ..fixture::cell(1, 0)
        },
    ];
    let (_, doc) = commit(&mut engine, 0, fixture::set_matrix(value.clone()));
    assert_eq!(doc.matrices[0].part_ids.len(), 4);
    assert!(!doc.parts.iter().any(|part| part.id == "matrix/main/r0c1"));
    let host = doc
        .parts
        .iter()
        .find(|part| part.id == "matrix/main/r1c0")
        .unwrap();
    assert_eq!(host.pose.at, Vec2 { x: 5.0, y: 20.0 });
    assert_eq!(host.pose.rotation, 10.0);
    assert_eq!(host.properties.as_ref().unwrap()["variant"], "hotswap");
    let companion = doc
        .parts
        .iter()
        .find(|part| part.id == "matrix/main/r1c0/led")
        .unwrap();
    assert!((companion.pose.at.x - 4.305407289332279).abs() < 1e-9);
    assert!((companion.pose.at.y - 23.939231012048833).abs() < 1e-9);
    let reference = host.reference.clone();
    value.columns = 3;
    let (_, grown) = commit(&mut engine, 1, fixture::set_matrix(value.clone()));
    assert_eq!(
        grown
            .parts
            .iter()
            .find(|part| part.id == host.id)
            .unwrap()
            .reference,
        reference
    );
    assert!(grown.parts.iter().any(|part| part.id == "matrix/main/r0c2"));
}

#[test]
fn matrix_registers_definitions_atomically() {
    let mut doc = matrix_doc();
    let definitions = std::mem::take(&mut doc.definitions);
    let (mut engine, _, _) = open_engine(doc);
    let operation = EditOperation::SetMatrix {
        matrix: matrix(1, 1),
        definitions: Some(definitions),
    };
    let projected = preview_edit(&mut engine, 0, operation.clone());
    assert_eq!(projected.transforms.len(), 1);
    let (_, snapshot) = scene(engine.snapshot());
    assert!(snapshot.definitions.is_empty());
    assert!(snapshot.parts.is_empty());
    assert!(engine.undo().is_err());
    let (_, placed) = commit(&mut engine, 0, operation);
    assert_eq!(placed.definitions.len(), 1);
    assert_eq!(placed.parts.len(), 1);
    let mut conflicting = placed.definitions[0].clone();
    conflicting.name = "Changed".into();
    assert!(
        engine
            .commit_edit(edit(
                1,
                EditPhase::Commit,
                EditOperation::SetMatrix {
                    matrix: matrix(1, 1),
                    definitions: Some(vec![conflicting]),
                }
            ))
            .is_err()
    );
    let (_, undone) = scene(engine.undo());
    assert!(undone.definitions.is_empty());
    assert!(undone.parts.is_empty());
}

#[test]
fn matrix_mirror_rotation_and_bad_dimensions() {
    let (mut engine, _, _) = open_engine(matrix_doc());
    let mut value = matrix(1, 2);
    value.mirror = Some(Mirror::X);
    value.rotation = Some(90.0);
    let (_, doc) = commit(&mut engine, 0, fixture::set_matrix(value));
    let second = doc
        .parts
        .iter()
        .find(|part| part.id == "matrix/main/r0c1")
        .unwrap();
    assert!((second.pose.at.x).abs() < 1e-9);
    assert!((second.pose.at.y + 19.0).abs() < 1e-9);
    assert_eq!(doc.matrices[0].edge_gap, Some(Vec2 { x: 1.0, y: 1.0 }));
    let mut bad_gap = matrix(1, 1);
    bad_gap.edge_gap = Some(Vec2 { x: 19.0, y: 1.0 });
    assert!(
        engine
            .commit_edit(edit(1, EditPhase::Commit, fixture::set_matrix(bad_gap)))
            .is_err()
    );
    let bad = matrix(0, 3);
    assert!(
        engine
            .commit_edit(edit(1, EditPhase::Commit, fixture::set_matrix(bad)))
            .is_err()
    );
}

#[test]
fn deleting_matrix_removes_its_container_and_parts_in_one_edit() {
    let (mut engine, _, _) = open_engine(matrix_doc());
    let (_, before) = commit(&mut engine, 0, fixture::set_matrix(matrix(2, 2)));
    let operation: EditOperation =
        serde_json::from_value(serde_json::json!({"kind":"remove-matrix", "id":"main"})).unwrap();
    let (_, removed) = commit(&mut engine, before.revision, operation);
    assert!(removed.matrices.is_empty());
    assert!(
        !removed
            .parts
            .iter()
            .any(|part| before.matrices[0].part_ids.contains(&part.id))
    );
    let (_, restored) = scene(engine.undo());
    assert_eq!(restored.matrices, before.matrices);
    assert_eq!(restored.parts, before.parts);
    let (_, deleted_again) = scene(engine.redo());
    assert!(deleted_again.matrices.is_empty());
    let (_, restored) = scene(engine.undo());
    let (_, empty) = commit(
        &mut engine,
        restored.revision,
        EditOperation::RemoveParts {
            ids: restored.matrices[0].part_ids.clone(),
        },
    );
    assert!(empty.matrices[0].part_ids.is_empty());
    let (_, removed_empty) = commit(
        &mut engine,
        empty.revision,
        EditOperation::RemoveMatrix { id: "main".into() },
    );
    assert!(removed_empty.matrices.is_empty());
    let (_, restored_empty) = scene(engine.undo());
    assert_eq!(restored_empty.matrices, empty.matrices);
}

#[test]
fn deleting_last_matrix_row_removes_matrix_and_key_metadata_and_is_undoable() {
    let (mut engine, _, _) = open_engine(matrix_doc());
    let (_, mut doc) = commit(&mut engine, 0, fixture::set_matrix(matrix(1, 1)));
    doc.keymap = Some(KeymapConfiguration::default());
    doc.keymap.as_mut().unwrap().layers[0]
        .bindings
        .insert("matrix/main/r0c0".into(), KeyBinding::None);
    engine.open(doc.clone()).unwrap();
    let (_, removed) = commit(
        &mut engine,
        doc.revision,
        EditOperation::RemoveMatrixRow {
            matrix_id: "main".into(),
            row: 0,
        },
    );
    assert!(removed.matrices.is_empty());
    assert!(removed.parts.is_empty());
    assert!(removed.keymap.unwrap().layers[0].bindings.is_empty());
    let (_, restored) = scene(engine.undo());
    assert_eq!(restored.matrices, doc.matrices);
    assert_eq!(restored.keymap, doc.keymap);
}
