use super::*;
use crate::support::fixture;

#[test]
fn open_preserves_generator_and_copper() {
    let mut doc = matrix_doc();
    doc.definitions[0]
        .pads
        .push(pad("p1", "1", PadShape::Circle));
    doc.definitions[0].pads[0].plated = Some(false);
    doc.definitions[0].pads[0].side = Some(Side::Back);
    doc.definitions[0].pads[0].rotation = Some(90.0);
    doc.definitions[0].generator = Some(PartGenerator {
        source: "builtin:mx-switch".into(),
        version: "1".into(),
        parameters: Default::default(),
    });
    doc.boards[0].traces.push(CopperTrace {
        id: "trace".into(),
        start: Vec2 { x: 0.0, y: 0.0 },
        end: Vec2 { x: 1.0, y: 0.0 },
        width: 0.25,
        layer: Side::Front,
        net_id: None,
    });
    doc.boards[0].vias.push(CopperVia {
        id: "via".into(),
        at: Vec2 { x: 1.0, y: 0.0 },
        size: 0.8,
        drill: 0.4,
        net_id: None,
    });
    let mut engine = CoreEngine::new();
    let reply = fixture::wire_open(&mut engine, "open", &doc);
    let CoreReply::Scene {
        document: reopened, ..
    } = serde_json::from_value(reply).unwrap()
    else {
        panic!("expected scene reply");
    };
    assert_eq!(
        reopened.definitions[0].generator.as_ref().unwrap().source,
        "builtin:mx-switch"
    );
    assert_eq!(reopened.boards[0].traces[0].id, "trace");
    assert_eq!(reopened.boards[0].vias[0].id, "via");
    assert_eq!(reopened.definitions[0].pads[0].plated, Some(false));
    assert_eq!(reopened.definitions[0].pads[0].rotation, Some(90.0));
}

#[test]
fn added_part_joins_board_and_envelope_then_removes_cleanly() {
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
    doc.outline.push(envelope("env", vec![], 1.0));
    doc.boards.push(Board {
        outline_ids: vec!["env".into()],
        ..fixture::board("board", "Board")
    });
    engine.open(doc).unwrap();
    let part = fixture::part("k1", "switch", "SW1");
    let (added, doc) = commit(&mut engine, 0, add_part(part, None, None, None));
    assert!(added.readiness.outline);
    assert_eq!(doc.boards[0].part_ids, vec!["k1"]);
    let OutlineFeature::PartEnvelope { part_ids, .. } = &doc.outline[0] else {
        panic!("expected envelope")
    };
    assert_eq!(part_ids, &vec!["k1"]);
    let (_, removed) = commit(
        &mut engine,
        1,
        EditOperation::RemoveParts {
            ids: vec!["k1".into()],
        },
    );
    assert!(removed.boards[0].part_ids.is_empty());
    let OutlineFeature::PartEnvelope { part_ids, .. } = &removed.outline[0] else {
        panic!("expected envelope")
    };
    assert!(part_ids.is_empty());
}

#[test]
fn invalid_definition_geometry_blocks_own_board() {
    let (mut engine, mut doc) = fresh();
    for (id, x) in [("left", -20.0), ("right", 20.0)] {
        doc.outline
            .push(fixture::rect(id, x, 0.0, 10.0, 10.0, Operation::Add));
        doc.boards.push(Board {
            outline_ids: vec![id.into()],
            part_ids: vec![format!("{id}-part")],
            ..fixture::board(id, id)
        });
        doc.parts.push(Part {
            pose: Pose2 {
                at: Vec2 { x, y: 0.0 },
                rotation: 0.0,
            },
            ..fixture::part(format!("{id}-part"), format!("{id}-def"), id)
        });
        doc.definitions.push(PartDefinition {
            courtyard: vec![Vec2 { x: 0.0, y: 0.0 }],
            pads: vec![Pad {
                drill: Some(0.5),
                ..pad("p1", "1", PadShape::Roundrect)
            }],
            ..fixture::part_definition(format!("{id}-def"), id, PartKind::Custom)
        });
    }
    let bad = &mut doc.definitions[1];
    bad.courtyard[0].x = f64::NAN;
    bad.pads[0].size.x = -1.0;
    bad.pads[0].drill = Some(-0.5);
    bad.pads.push(Pad {
        at: Vec2 {
            x: f64::INFINITY,
            y: 0.0,
        },
        ..pad("p1", "1", PadShape::Oval)
    });
    let (scene, _) = scene(engine.open(doc));
    assert!(scene.board_readiness[0].pcb);
    assert!(!scene.board_readiness[1].pcb);
    for suffix in [
        "courtyard",
        "pad:p1:size",
        "pad:p1:drill",
        "pad:p1:position",
        "pad:p1:duplicate-id",
    ] {
        assert!(
            scene.findings.iter().any(|finding| finding.id
                == format!("definition:right-def:{suffix}")
                && finding.target_ids.contains(&"right-part".to_string())),
            "missing {suffix}"
        );
    }
}

#[test]
fn matrix_duplicate_allocates_new_member_ids() {
    let (mut engine, _, _) = open_engine(matrix_doc());
    let (_, original) = commit(&mut engine, 0, fixture::set_matrix(matrix(1, 1)));
    let mut duplicate = original.matrices[0].clone();
    duplicate.id = "copy".into();
    duplicate.origin.x = 30.0;
    let (_, doc) = commit(&mut engine, 1, fixture::set_matrix(duplicate));
    assert_eq!(doc.matrices[0].part_ids, vec!["matrix/main/r0c0"]);
    assert_eq!(doc.matrices[1].part_ids, vec!["matrix/copy/r0c0"]);
    assert_ne!(doc.parts[0].reference, doc.parts[1].reference);
}

#[test]
fn matrix_shrink_prunes_net_pins_and_stale_members() {
    let (mut engine, _, _) = open_engine(matrix_doc());
    let (_, mut doc) = commit(&mut engine, 0, fixture::set_matrix(matrix(1, 2)));
    doc.nets.push(net("row", "ROW", "matrix/main/r0c1", "p1"));
    doc.constraints.push(Constraint::Framed {
        id: "linked".into(),
        source: ConstraintEndpoint::Part {
            part_id: "matrix/main/r0c0".into(),
        },
        target: ConstraintEndpoint::Part {
            part_id: "matrix/main/r0c1".into(),
        },
        relation: ConstraintRelation::Offset {
            offset: Vec2 { x: 19.0, y: 0.0 },
            rotation: 0.0,
        },
    });
    let (_, doc) = scene(engine.open(doc));
    assert_eq!(doc.nets[0].pins.len(), 1);
    let (_, shrunk) = commit(&mut engine, 1, fixture::set_matrix(matrix(1, 1)));
    assert!(shrunk.nets[0].pins.is_empty());
    assert!(shrunk.constraints.is_empty());
    assert_eq!(shrunk.matrices[0].part_ids, vec!["matrix/main/r0c0"]);
    assert!(
        shrunk
            .parts
            .iter()
            .all(|part| part.id != "matrix/main/r0c1")
    );
}

#[test]
fn matrix_accepts_stable_ergogen_catalogue_ids() {
    let definition: PartDefinition = serde_json::from_value(serde_json::json!({
        "id": "generator:ceoloide/switch_mx",
        "name": "MX switch",
        "kind": "switch",
        "courtyard": [{"x": -5.0, "y": -5.0}, {"x": 5.0, "y": -5.0}, {"x": 5.0, "y": 5.0}, {"x": -5.0, "y": 5.0}],
        "pads": [{"id": "pad-0", "number": "1", "at": {"x": -2.0, "y": 0.0}, "size": {"x": 1.0, "y": 1.0}, "shape": "rect"}, {"id": "pad-1", "number": "2", "at": {"x": 2.0, "y": 0.0}, "size": {"x": 1.0, "y": 1.0}, "shape": "rect"}],
        "matrixTerminals": {"row": "from", "column": "to"},
        "generator": {"source": "ceoloide/switch_mx", "version": "bundled-1", "parameters": {}}
    })).unwrap();
    let (mut engine, _, _) = open_engine(matrix_doc());
    let mut incoming = matrix(1, 1);
    incoming.definition_id = definition.id.clone();
    let reply = engine.commit_edit(edit(
        0,
        EditPhase::Commit,
        EditOperation::SetMatrix {
            matrix: incoming,
            definitions: Some(vec![definition]),
        },
    ));
    let (_, generated) = scene(reply);
    assert_eq!(
        generated.matrices[0].definition_id,
        "generator:ceoloide/switch_mx"
    );
}

#[test]
fn matrix_custom_splay_origin_survives_export_and_resize() {
    let (mut engine, _, _) = open_engine(matrix_doc());
    let mut value = matrix(2, 3);
    value.pitch = Vec2 { x: 20.0, y: 20.0 };
    crate::support::session::builders::set_column_splay(&mut value, vec![0.0, 90.0]);
    crate::support::session::builders::set_column_splay_origins(
        &mut value,
        vec![None, Some(Vec2 { x: -20.0, y: -20.0 })],
    );
    let (_, doc) = commit(&mut engine, 0, fixture::set_matrix(value));
    let key = doc
        .parts
        .iter()
        .find(|p| p.id == "matrix/main/r0c1")
        .unwrap();
    assert!((key.pose.at.x + 20.0).abs() < 1e-9);
    assert!(key.pose.at.y.abs() < 1e-9);
    assert_eq!(key.pose.rotation, 90.0);
    let reopened: ProjectDoc = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(
        reopened.matrices[0].column_layout[1].splay_origin,
        Vec2 { x: -20.0, y: -20.0 }
    );
    let mut value = reopened.matrices[0].clone();
    value.columns = 1;
    let (_, shrunk) = commit(&mut engine, 1, fixture::set_matrix(value));
    let origins = |doc: &ProjectDoc| {
        doc.matrices[0]
            .column_layout
            .iter()
            .map(|record| record.splay_origin)
            .collect::<Vec<_>>()
    };
    assert_eq!(origins(&shrunk), vec![Vec2::default()]);
    let (_, restored) = scene(engine.undo());
    assert_eq!(origins(&restored), origins(&reopened));
}

#[test]
fn deleting_matrix_row_preserves_surviving_part_and_binding_identity() {
    let (mut engine, _, _) = open_engine(matrix_doc());
    let (_, mut doc) = commit(&mut engine, 0, fixture::set_matrix(matrix(3, 1)));
    let survivor = doc
        .parts
        .iter_mut()
        .find(|part| part.id == "matrix/main/r2c0")
        .unwrap();
    survivor.keycap = Some(Vec2 { x: 1.0, y: 1.5 });
    let reference = survivor.reference.clone();
    doc.keymap = Some(KeymapConfiguration::default());
    doc.keymap.as_mut().unwrap().layers[0].bindings.insert(
        "matrix/main/r2c0".into(),
        KeyBinding::KeyPress {
            keycode: "A".into(),
        },
    );
    engine.open(doc).unwrap();
    let operation = serde_json::from_value(
        serde_json::json!({"kind":"remove-matrix-row","matrixId":"main","row":1}),
    )
    .expect("Core must remove a row rather than only shrink the last row");
    let (_, doc) = commit(&mut engine, 1, operation);
    assert_eq!(doc.matrices[0].rows, 2);
    let survivor = doc
        .parts
        .iter()
        .find(|part| part.id == "matrix/main/r1c0")
        .unwrap();
    assert_eq!(survivor.reference, reference);
    assert_eq!(survivor.keycap, Some(Vec2 { x: 1.0, y: 1.5 }));
    assert_eq!(
        doc.keymap.as_ref().unwrap().layers[0].bindings["matrix/main/r1c0"],
        KeyBinding::KeyPress {
            keycode: "A".into()
        }
    );
    assert!(
        !doc.keymap.as_ref().unwrap().layers[0]
            .bindings
            .contains_key("matrix/main/r2c0")
    );
}

#[test]
fn configured_case_preparation_requires_current_outline_material() {
    use boardstudio_model::case_readiness::case_preparation_ready;
    let (mut engine, mut doc) = fresh();
    doc.outline
        .push(fixture::rect("edge", 0.0, 0.0, 20.0, 20.0, Operation::Add));
    doc.boards.push(Board {
        outline_ids: vec!["edge".into()],
        ..fixture::board("board", "Board")
    });
    let (accepted, doc) = scene(engine.open(doc));
    assert!(case_preparation_ready(&doc, &accepted, "board", true));
    assert!(!case_preparation_ready(&doc, &accepted, "board", false));
    let mut stale = accepted.clone();
    stale.revision += 1;
    let mut unready = accepted.clone();
    unready.board_readiness[0].outline = false;
    let mut hole_only = accepted;
    hole_only.board_contours[0].contours[0].hole = true;
    for invalid in [stale, unready, hole_only] {
        assert!(!case_preparation_ready(&doc, &invalid, "board", true));
    }
}
