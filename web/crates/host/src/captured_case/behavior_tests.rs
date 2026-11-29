use super::*;
use boardstudio_application::{SessionEpoch, SnapshotToken};
use std::sync::Arc;

fn board_json() -> serde_json::Value {
    serde_json::json!({
        "id": "board", "name": "Board", "outlineIds": [], "partIds": [], "netIds": [],
        "thickness": 1.6, "traces": [], "vias": []
    })
}

/// An opened one-board document plus an enabled PCB reference whose asset hash is `sha256`.
fn snapshot_with_reference(sha256: &str, pose_x: f64) -> (AcceptedSnapshot, Scope) {
    let mut document = ProjectDoc::empty("doc", "Fixture");
    document
        .boards
        .push(serde_json::from_value(board_json()).unwrap());
    document.assets.push(
        serde_json::from_value(serde_json::json!({
            "id": "raw", "name": "routed.kicad_pcb", "mediaType": "application/vnd.kicad.pcb",
            "sha256": sha256
        }))
        .unwrap(),
    );
    document.board_references.push(BoardReference {
        id: "reference".into(),
        board_id: "board".into(),
        asset_id: "raw".into(),
        enabled: true,
        pose: Pose2 {
            at: Vec2 { x: pose_x, y: 0. },
            rotation: 0.,
        },
        elevation: 0.,
        model_assets: Default::default(),
    });
    let opened = CoreEngine::new().open(document).expect("fixture opens");
    let snapshot = AcceptedSnapshot {
        token: SnapshotToken(1),
        session_epoch: SessionEpoch(1),
        document: Arc::new(opened.document),
        scene: Arc::new(opened.scene),
    };
    (snapshot, scope("board", None))
}

fn scope(board_id: &str, instance_id: Option<&str>) -> Scope {
    Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: "doc".into(),
        board_id: board_id.into(),
        instance_id: instance_id.map(str::to_owned),
    }
}

#[test]
fn pcb_source_capture_blocks_unusable_sources_and_missing_targets() {
    let blocked = |result: Result<Option<CapturedPcbSource>, CadJobError>| {
        matches!(result, Err(CadJobError::Blocked(_)))
    };
    let (valid, board_scope) = snapshot_with_reference(&"0".repeat(64), 1.);
    assert!(captured_pcb_source(&valid, &board_scope).unwrap().is_some());
    assert!(blocked(captured_pcb_source(&valid, &scope("absent", None))));
    assert!(blocked(captured_pcb_source(
        &valid,
        &scope("board", Some("no-such-instance"))
    )));
    let (non_finite, board_scope) = snapshot_with_reference(&"0".repeat(64), f64::NAN);
    assert!(blocked(captured_pcb_source(&non_finite, &board_scope)));
    let (unhashed, board_scope) = snapshot_with_reference("", 1.);
    assert!(blocked(captured_pcb_source(&unhashed, &board_scope)));
}

#[test]
fn case_inputs_reject_targets_that_are_missing_or_belong_to_another_board() {
    let (snapshot, _) = snapshot_with_reference(&"0".repeat(64), 1.);
    assert!(captured_case_scene(&snapshot, &scope("board", None)).is_ok());
    assert!(captured_case_document(&snapshot, &scope("board", None)).is_ok());
    for target in [scope("absent", None), scope("board", Some("missing"))] {
        assert!(matches!(
            captured_case_scene(&snapshot, &target),
            Err(CadJobError::Blocked(_))
        ));
    }
    let mut stale = scope("board", None);
    stale.document_id = "other".into();
    assert!(matches!(
        captured_case_document(&snapshot, &stale),
        Err(CadJobError::Stale(_))
    ));
}

#[test]
fn preparation_refuses_boards_that_are_not_ready_or_beyond_the_cad_integer_range() {
    let (snapshot, board_scope) = snapshot_with_reference(&"0".repeat(64), 1.);
    assert!(matches!(
        prepare_captured_case(&snapshot, &board_scope, false),
        Err(CadJobError::Blocked(_))
    ));
    let mut beyond = snapshot.clone();
    Arc::make_mut(&mut beyond.document).revision = u64::MAX;
    assert!(matches!(
        prepare_captured_case(&beyond, &board_scope, true),
        Err(CadJobError::Blocked(_))
    ));
}

#[test]
fn incomplete_board_prepares_auto_case_with_capture_only_contours() {
    let mut document = ProjectDoc::empty("doc", "Fixture");
    let mut board = board_json();
    board["partIds"] = serde_json::json!(["switch"]);
    document.boards.push(serde_json::from_value(board).unwrap());
    document.definitions.push(serde_json::from_value(serde_json::json!({
        "id": "switch-def", "name": "Switch", "kind": "switch", "pads": [],
        "courtyard": [{"x": -8., "y": -8.}, {"x": 8., "y": -8.}, {"x": 8., "y": 8.}, {"x": -8., "y": 8.}],
    })).unwrap());
    document.parts.push(
        serde_json::from_value(serde_json::json!({
            "id": "switch", "definitionId": "switch-def", "reference": "SW1", "side": "front",
            "pose": {"at": {"x": 25., "y": 30.}, "rotation": 0.},
        }))
        .unwrap(),
    );
    let opened = CoreEngine::new().open(document).unwrap();
    let snapshot = AcceptedSnapshot {
        token: SnapshotToken(1),
        session_epoch: SessionEpoch(1),
        document: Arc::new(opened.document),
        scene: Arc::new(opened.scene),
    };
    let scope = scope("board", None);
    assert!(!snapshot.scene.readiness.pcb);
    let accepted_contours = &snapshot.scene.board_contours;
    assert!(
        accepted_contours
            .iter()
            .all(|entry| entry.contours.is_empty())
    );
    let (effective, scene) = captured_case_inputs(&snapshot, &scope).unwrap();
    assert!(effective.mechanical.is_some());
    let contours = &scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == "board")
        .unwrap()
        .contours;
    assert!(
        contours
            .iter()
            .any(|contour| !contour.hole && contour.points.len() >= 3)
    );
    let prepared = prepare_captured_case(&snapshot, &scope, false).unwrap();
    assert!(
        prepared
            .prepared
            .bodies
            .iter()
            .any(|body| body.body.id == "plate" && !body.regions.is_empty())
    );
    assert!(
        prepared
            .mechanical_assembly
            .unwrap()
            .diagnostics
            .iter()
            .any(|finding| {
                finding.id == "mechanical:temporary-board-outline"
                    && finding.severity == Severity::Warning
            })
    );
    assert!(snapshot.document.mechanical.is_none());
    assert!(snapshot.document.outline.is_empty());
}

#[test]
fn blocked_case_preparation_preserves_the_assembly_diagnostics() {
    use boardstudio_core_mechanical::mechanical::{MechanicalTarget, effective_inputs};
    let (mut snapshot, scope) = snapshot_with_reference(&"0".repeat(64), 0.0);
    let doc = Arc::make_mut(&mut snapshot.document);
    doc.outline.push(
        serde_json::from_value(serde_json::json!({
            "kind": "polygon",
            "id": "board-outline",
            "operation": "add",
            "points": [
                {"x": 0.0, "y": 0.0},
                {"x": 60.0, "y": 0.0},
                {"x": 60.0, "y": 40.0},
                {"x": 0.0, "y": 40.0}
            ]
        }))
        .unwrap(),
    );
    doc.boards[0].outline_ids.push("board-outline".into());
    let mut config = effective_inputs(
        doc,
        &snapshot.scene.board_contours,
        &MechanicalTarget::Board {
            board_id: scope.board_id.clone(),
        },
    )
    .unwrap()
    .configuration;
    config.plate_foam_thickness = config.plate_to_pcb + 10.0;
    doc.mechanical = Some(config);
    let opened = CoreEngine::new().open(doc.clone()).expect("fixture opens");
    snapshot.document = Arc::new(opened.document);
    snapshot.scene = Arc::new(opened.scene);
    let (assembly, _) = resolved_mechanical_cached(&snapshot, &scope).unwrap();
    let foam = assembly
        .diagnostics
        .iter()
        .find(|finding| finding.id == "mechanical:foam-engagement")
        .expect("the mechanical assembly reports the excessive foam thickness");
    assert!(assembly.generation_blocked);
    let Err(CadJobError::Blocked(reason)) = prepare_captured_case(&snapshot, &scope, false) else {
        panic!("the invalid mechanical assembly was admitted");
    };
    assert!(reason.lines().any(|line| line == foam.message));
}

#[test]
fn legacy_authored_case_capture_preserves_saved_bodies_with_auto_enabled() {
    let mut document = ProjectDoc::empty("doc", "Fixture");
    let mut board = board_json();
    board["outlineIds"] = serde_json::json!(["outline"]);
    document.boards.push(serde_json::from_value(board).unwrap());
    document.outline.push(OutlineFeature::Rect {
        id: "outline".into(),
        center: Vec2 { x: 25., y: 30. },
        size: Vec2 { x: 42., y: 31. },
        radius: 0.,
        operation: Operation::Add,
        rotation: None,
        anchor_part_id: None,
    });
    document.case_bodies.push(
        serde_json::from_value(serde_json::json!({
            "id": "saved-lid", "name": "Saved lid", "boardId": "board", "kind": "plate",
            "thickness": 2.0, "clearance": 0.0, "z": 7.0,
        }))
        .unwrap(),
    );
    let opened = CoreEngine::new().open(document).unwrap();
    let snapshot = AcceptedSnapshot {
        token: SnapshotToken(1),
        session_epoch: SessionEpoch(1),
        document: Arc::new(opened.document),
        scene: Arc::new(opened.scene),
    };
    let board_scope = scope("board", None);
    assert!(!snapshot.document.mechanical_disabled);
    let (_, captured, _, configured) = preparation_inputs(&snapshot, &board_scope).unwrap();
    assert!(!configured);
    assert_eq!(captured.case_bodies, snapshot.document.case_bodies);
    let prepared = prepare_captured_case(&snapshot, &board_scope, false).unwrap();
    assert!(prepared.mechanical_assembly.is_none());
    let [body] = prepared.prepared.bodies.as_slice() else {
        panic!("expected exactly the saved lid");
    };
    assert_eq!(body.body, snapshot.document.case_bodies[0]);
    assert!(!body.regions.is_empty());
}
