use super::tests::wire;
use super::*;
use boardstudio_core_kernel::{generators, geometry};
use boardstudio_core_mechanical::mechanical::{self, ClosureProposalCache};
use boardstudio_model::outline_edit::{OutlineChange, OutlineEdit, OutlineEditTarget};
use boardstudio_web_host::accepted_mechanical::{MechanicalRequest, MechanicalResolution};
use serde_json::json;

fn tabbed_board() -> ProjectDoc {
    let mut doc = ProjectDoc::empty("case-outline", "Case outline");
    let catalogue = generators::catalogue().unwrap();
    let tab = catalogue
        .into_iter()
        .find(|definition| definition.id == "generator:boardstudio/gasket_tab")
        .unwrap();
    let tab_id = tab.id.clone();
    doc.definitions.push(tab);
    doc.definitions.push(
        serde_json::from_value(json!({
            "id": "component", "name": "Component", "kind": "custom",
            "courtyard": [{"x": -50, "y": -35}, {"x": 50, "y": -35},
                          {"x": 50, "y": 35}, {"x": -50, "y": 35}],
            "pads": []
        }))
        .unwrap(),
    );
    for (id, definition, x, y) in [
        ("body", "component", 50.0, 35.0),
        ("right-tab", tab_id.as_str(), 75.0, 70.0),
        ("left-tab", tab_id.as_str(), 25.0, 70.0),
    ] {
        doc.parts.push(
            serde_json::from_value(json!({
                "id": id, "definitionId": definition, "reference": id,
                "pose": {"at": {"x": x, "y": y}, "rotation": 0}, "side": "front"
            }))
            .unwrap(),
        );
    }
    doc.boards.push(
        serde_json::from_value(json!({
            "id": "board", "name": "Board", "outlineIds": ["base"],
            "partIds": ["body", "left-tab", "right-tab"], "netIds": [], "thickness": 1.6
        }))
        .unwrap(),
    );
    doc.outline.push(OutlineFeature::PartEnvelope {
        id: "base".into(),
        part_ids: vec!["body".into()],
        connections: vec![],
        settings: OutlineSettings {
            corners: CornerStyle::Fillet,
            size: 1.5,
            ..Default::default()
        },
        // Margin beyond the fillet reach, so corner finishing rounds the
        // envelope without cutting into the body it wraps.
        margin: 2.0,
        operation: Operation::Add,
    });
    doc.flex_slots.insert(
        "board".into(),
        vec![FlexSlotSpec {
            id: "flex".into(),
            start: Vec2 { x: 36.0, y: 26.0 },
            end: Vec2 { x: 48.0, y: 26.0 },
            width_mm: 0.8,
            end_radius_mm: 0.4,
        }],
    );
    doc.mechanical = Some(mechanical::edit::default_configuration(&doc, "board").unwrap());
    doc.hardware = Some(
        serde_json::from_value(json!({"instances": [
            {"id":"flipped","name":"Flipped","boardId":"board","half":"right","role":"central","flipped":true}
        ]}))
        .unwrap(),
    );
    doc
}

fn compare(
    document: ProjectDoc,
    scene: SceneDelta,
    instance_id: Option<&str>,
) -> (Vec<Contour>, bool) {
    let scope = Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: document.id.clone(),
        board_id: "board".into(),
        instance_id: instance_id.map(str::to_owned),
    };
    let direct_scene: SceneDelta = serde_json::from_slice(&wire(&scene)).unwrap();
    let snapshot = AcceptedSnapshot {
        token: SnapshotToken(document.revision),
        session_epoch: scope.session_epoch,
        document: Arc::new(document),
        scene: Arc::new(scene),
    };
    let direct = AcceptedSnapshot {
        scene: Arc::new(direct_scene),
        ..snapshot.clone()
    };
    let read = |snapshot: &AcceptedSnapshot| {
        clear_captured_case_caches();
        let (assembly, config) = resolved_mechanical_cached(snapshot, &scope).unwrap();
        let preview = prepare_captured_case(snapshot, &scope, false).map(|capture| {
            wire(&(
                capture.identity,
                capture.prepared,
                capture.mechanical_assembly,
            ))
        });
        (wire(&*assembly), wire(&config), preview)
    };
    let carried = read(&snapshot);
    assert_eq!(carried, read(&direct));
    let captured = captured_case_inputs_cached(&snapshot, &scope).unwrap();
    let request = mechanical_request(&snapshot, &scope, &captured).unwrap();
    if instance_id.is_none()
        && let Some(outline) = snapshot
            .scene
            .board_outline_scenes
            .iter()
            .find(|entry| entry.board_id == scope.board_id)
            .and_then(|entry| entry.case_outline.as_ref())
    {
        assert_eq!(
            wire(&request.outline),
            wire(&Some(
                boardstudio_web_host::accepted_mechanical::MechanicalOutline::from(outline)
            ))
        );
    }
    let frame = wire(&request);
    let request: MechanicalRequest<'_> = serde_json::from_slice(&frame).unwrap();
    let resolved = request
        .resolve_frame(&mut ClosureProposalCache::default())
        .unwrap();
    let resolved: MechanicalResolution = serde_json::from_slice(&wire(&resolved)).unwrap();
    assert_eq!(wire(&resolved.assembly), carried.0);
    clear_captured_case_caches();
    assert!(prepare_captured_case_cached(&snapshot, &scope).is_err());
    let mut stale: MechanicalResolution = serde_json::from_slice(&wire(&resolved)).unwrap();
    stale.assembly.revision += 1;
    assert!(matches!(
        publish_mechanical_resolution(&snapshot, &scope, stale),
        Err(CadJobError::Stale(_))
    ));
    assert!(try_resolved_mechanical_cached(&snapshot, &scope).is_none());
    publish_mechanical_resolution(&snapshot, &scope, resolved).unwrap();
    let preview = prepare_captured_case_cached(&snapshot, &scope).map(|capture| {
        wire(&(
            capture.identity,
            capture.prepared,
            capture.mechanical_assembly,
        ))
    });
    assert_eq!(preview, carried.2);
    (
        snapshot.scene.board_contours[0].contours.clone(),
        carried.2.is_ok(),
    )
}

#[test]
fn accepted_case_uses_finished_base_and_ordered_tabs_through_history() {
    let mut engine = CoreEngine::new();
    let opened = engine.open(tabbed_board()).unwrap();
    let outline = &opened.scene.board_outline_scenes[0];
    let Some(CaseOutlineProjection::PcbFeatures(features)) = &outline.case_outline else {
        panic!("the generated board should carry its PCB features");
    };
    let direct = geometry::resolve_board_outline_direct(&opened.document, "board").unwrap();
    assert_ne!(
        features.base_contours.as_ref().unwrap(),
        &outline.source_contours
    );
    assert_eq!(
        wire(features.base_contours.as_ref().unwrap()),
        wire(&direct.base_board_contours)
    );
    assert_eq!(features.mounting_tabs, direct.resolved_mounting_tabs);
    assert_eq!(
        features
            .mounting_tabs
            .iter()
            .map(|tab| tab.part_id.as_str())
            .collect::<Vec<_>>(),
        ["right-tab", "left-tab"],
    );
    compare(
        opened.document.clone(),
        opened.scene.clone(),
        Some("flipped"),
    );
    let revision = opened.document.revision;
    let (before, _) = compare(opened.document, opened.scene, None);
    let moved = engine
        .commit_edit(EditCommand {
            base_revision: revision,
            transaction_id: "move-tab".into(),
            phase: EditPhase::Commit,
            target_ids: vec!["left-tab".into()],
            operation: EditOperation::MoveParts {
                positions: vec![Position {
                    id: "left-tab".into(),
                    at: Vec2 { x: 27.0, y: 70.0 },
                }],
            },
        })
        .unwrap();
    let (changed, _) = compare(moved.document, moved.scene, None);
    assert_ne!(wire(&before), wire(&changed));
    let undone = engine.undo().unwrap();
    assert_eq!(
        wire(&before),
        wire(&compare(undone.document, undone.scene, None).0)
    );
    let redone = engine.redo().unwrap();
    assert_eq!(
        wire(&changed),
        wire(&compare(redone.document, redone.scene, None).0)
    );
}

#[test]
fn accepted_case_matches_direct_resolution_for_feature_errors_and_saved_owners() {
    let mut engine = CoreEngine::new();
    let mut doc = tabbed_board();
    doc.flex_slots.get_mut("board").unwrap()[0].end.x = 120.0;
    let blocked = engine.open(doc).unwrap();
    let Some(CaseOutlineProjection::Failed(message)) =
        &blocked.scene.board_outline_scenes[0].case_outline
    else {
        panic!("the invalid flex slot should carry its first composition error");
    };
    assert_eq!(
        **message,
        geometry::resolve_board_outline_direct(&blocked.document, "board")
            .err()
            .unwrap()
    );
    assert!(!compare(blocked.document, blocked.scene, None).1);

    for change in [
        OutlineChange::Copy {
            version_id: "fixed".into(),
            name: "Fixed".into(),
        },
        OutlineChange::CreateLinkedRefinement {
            version_id: "linked".into(),
            name: "Linked".into(),
        },
    ] {
        let opened = engine.open(tabbed_board()).unwrap();
        let accepted = engine
            .commit_edit(EditCommand {
                base_revision: opened.document.revision,
                transaction_id: "activate-version".into(),
                phase: EditPhase::Commit,
                target_ids: vec![],
                operation: EditOperation::ApplyOutlineEdit {
                    edit: Box::new(OutlineEdit {
                        target: OutlineEditTarget::Board {
                            board_id: "board".into(),
                        },
                        change,
                        seed: 47,
                        reviewed: None,
                    }),
                },
            })
            .unwrap();
        assert!(
            accepted.scene.board_outline_scenes[0]
                .case_outline
                .is_none()
        );
        compare(accepted.document, accepted.scene, None);
    }
}
