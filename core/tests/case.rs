use crate::support::fixture;
use boardstudio_core::CommittedScene;
use boardstudio_core::CoreEngine;
use boardstudio_core::model::*;

fn commit_edit(
    base_revision: u64,
    id: &str,
    mode: boardstudio_core::electrical::ElectricalMode,
) -> EditCommand {
    fixture::commit(
        format!("edit-{id}"),
        format!("tx-{id}"),
        base_revision,
        EditOperation::SetWiringMode {
            board_id: "board".into(),
            mode,
        },
    )
}

fn case_ir(assembly_revision: u64, body_revision: u64) -> CaseAssemblyIR {
    CaseAssemblyIR {
        revision: assembly_revision,
        bodies: vec![CaseIR {
            revision: body_revision,
            body: CaseBody {
                features: None,
                openings: None,
                id: "case".into(),
                name: "Case".into(),
                board_id: "board".into(),
                kind: CaseKind::Plate,
                thickness: 2.0,
                clearance: 0.0,
                material_id: None,
                z: None,
                wall_height: None,
                wall_thickness: None,
                mounts: None,
                cavity_corner_radius: None,
                pcb_source: None,
                gasket: None,
                ..CaseBody::default()
            },
            contours: vec![Contour {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 20.0, y: 0.0 },
                    Vec2 { x: 20.0, y: 10.0 },
                    Vec2 { x: 0.0, y: 10.0 },
                ],
                hole: false,
            }],
        }],
    }
}

fn snapshot(engine: &mut CoreEngine) -> ProjectDoc {
    match engine.snapshot() {
        Ok(committed) => committed.document,
        Err(message) => panic!("expected scene snapshot, got {message}"),
    }
}

#[test]
fn case_preparation_uses_request_revision_and_preserves_document_and_history() {
    let mut engine = CoreEngine::new();
    let mut doc = ProjectDoc::empty("project", "Project");
    doc.outline.push(fixture::rect(
        "initial",
        0.0,
        0.0,
        20.0,
        10.0,
        Operation::Add,
    ));
    doc.boards.push(fixture::board("board", "Board"));
    assert!(engine.open(doc).is_ok());
    assert!(
        engine
            .commit_edit(commit_edit(
                0,
                "first",
                boardstudio_core::electrical::ElectricalMode::Direct
            ))
            .is_ok()
    );
    assert!(
        engine
            .commit_edit(commit_edit(
                1,
                "second",
                boardstudio_core::electrical::ElectricalMode::Matrix
            ))
            .is_ok()
    );
    assert!(engine.undo().is_ok());

    let before = snapshot(&mut engine);
    assert_eq!(before.revision, 3);
    let request_revision = 77;
    let reply = CoreEngine::prepare_case(&case_ir(request_revision, request_revision));
    match reply {
        Ok(ir) => {
            assert_eq!(ir.revision, request_revision);
            assert_eq!(ir.bodies[0].revision, request_revision);
        }
        other => panic!("expected prepared case, got {other:?}"),
    }
    assert_eq!(snapshot(&mut engine), before);

    let stale_assembly_revision = 88;
    let reply = CoreEngine::prepare_case(&case_ir(stale_assembly_revision, request_revision));
    match reply {
        Err(message) => {
            assert!(message.contains("stale revision"), "{message}");
        }
        other => panic!("expected stale revision error, got {other:?}"),
    }
    assert_eq!(snapshot(&mut engine), before);

    match engine.undo() {
        Ok(CommittedScene { scene, .. }) => assert_eq!(scene.revision, before.revision + 1),
        other => panic!("preparation changed undo history: {other:?}"),
    }
    match engine.redo() {
        Ok(CommittedScene { scene, .. }) => assert_eq!(scene.revision, before.revision + 2),
        other => panic!("preparation changed redo history: {other:?}"),
    }
}

#[test]
fn adoption_inventory_preserves_authorable_case_features_through_public_preparation() {
    for source in [
        include_str!("../../cad/core/tests/fixtures/adoption/cone-clipped-height.json"),
        include_str!("../../cad/core/tests/fixtures/adoption/cone-wall.json"),
        include_str!("../../cad/core/tests/fixtures/adoption/sealed-round-seat.json"),
        include_str!("../../cad/core/tests/fixtures/adoption/sealed-opening.json"),
        include_str!("../../cad/core/tests/fixtures/adoption/opening-ring-island.json"),
        include_str!("../../cad/core/tests/fixtures/adoption/overlapping-openings-lineage.json"),
    ] {
        let expected: PreparedCaseIR = serde_json::from_str(source).unwrap();
        let reply = CoreEngine::prepare_case(&CaseAssemblyIR {
            revision: expected.revision,
            bodies: vec![CaseIR {
                revision: expected.revision,
                body: expected.body.clone(),
                contours: vec![Contour {
                    points: expected.regions[0].outer.clone(),
                    hole: false,
                }],
            }],
        });
        match reply {
            Ok(ir) => assert_eq!(ir.bodies, vec![expected]),
            other => panic!("valid authorable adoption fixture refused: {other:?}"),
        }
    }
}

#[test]
fn adoption_inventory_keeps_all_source_drills_slots_and_outline_segments() {
    for (source, literal) in [
        (
            include_str!("../../cad/core/tests/fixtures/adoption/pcb-edge-drill.kicad_pcb"),
            include_str!("../../cad/core/tests/fixtures/adoption/pcb-edge-drill.json"),
        ),
        (
            include_str!("../../cad/core/tests/fixtures/adoption/pcb-overlapping-drills.kicad_pcb"),
            include_str!("../../cad/core/tests/fixtures/adoption/pcb-overlapping-drills.json"),
        ),
        (
            include_str!("../../cad/core/tests/fixtures/adoption/pcb-drill-in-slot.kicad_pcb"),
            include_str!("../../cad/core/tests/fixtures/adoption/pcb-drill-in-slot.json"),
        ),
    ] {
        let reply: serde_json::Value = serde_json::from_str(&boardstudio_core::artifact::request(
            &serde_json::json!({"id":"adoption-source","kind":"read-board-source",
                "source":source,"placement":{"at":{"x":0.,"y":0.},"rotation":0.},
                "flipped":false})
            .to_string(),
        ))
        .unwrap();
        assert_eq!(reply["kind"], "read-board-source", "{reply}");
        let board = &reply["result"];
        let literal: PreparedCaseIR = serde_json::from_str(literal).unwrap();
        let actual_source: CasePcbSource =
            serde_json::from_value(board["pcbSource"].clone()).unwrap();
        let actual_drills: Vec<Mount> =
            serde_json::from_value(board["roundDrills"].clone()).unwrap();
        // Source drills now live on `pcbSource.drills`; the fixture literals
        // predate that field, so compare the source with drills stripped and
        // then check the drills match the round-drill mounts exactly.
        let mut stripped_source = actual_source.clone();
        stripped_source.drills.clear();
        assert_eq!(Some(stripped_source), literal.body.pcb_source);
        assert_eq!(Some(actual_drills.clone()), literal.body.mounts);
        assert_eq!(
            actual_source
                .drills
                .iter()
                .map(|drill| (drill.id.clone(), drill.at, drill.diameter))
                .collect::<Vec<_>>(),
            actual_drills
                .iter()
                .map(|mount| (mount.id.clone(), mount.at, mount.hole_diameter))
                .collect::<Vec<_>>()
        );
        let drills = board["roundDrills"].as_array().unwrap();
        let slots = board["pcbSource"]["slots"].as_array().unwrap();
        assert_eq!(drills.len(), if source.contains("pad-1") { 2 } else { 1 });
        assert_eq!(slots.len(), usize::from(source.contains("tstamp slot")));
        assert!(
            drills
                .iter()
                .all(|drill| drill["id"].as_str().unwrap().starts_with("footprint/pad-"))
        );
        let primitives = board["pcbSource"]["contours"][0]["primitives"]
            .as_array()
            .unwrap();
        assert_eq!(primitives.len(), 4);
        for (index, primitive) in primitives.iter().enumerate() {
            assert_eq!(primitive["sourceId"], "edge");
            assert_eq!(primitive["segmentIndex"], index);
        }
        let prepared: serde_json::Value = serde_json::from_str(
            &CoreEngine::new().request(
                &serde_json::json!({"id":"adoption-pcb","kind":"prepare-case","ir":{
                "revision":1,"bodies":[{"revision":1,"contours":board["contours"],
                    "body":{"id":"pcb","name":"PCB","boardId":"board","kind":"plate",
                        "thickness":1.6,"clearance":0.,"pcb_source":board["pcbSource"],
                        "mounts":board["roundDrills"]}}]}})
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(prepared["kind"], "case-prepared", "{prepared}");
        assert_eq!(
            prepared["ir"]["bodies"][0]["body"]["pcb_source"],
            board["pcbSource"]
        );
        assert_eq!(
            prepared["ir"]["bodies"][0]["body"]["mounts"],
            board["roundDrills"]
        );
    }
}
