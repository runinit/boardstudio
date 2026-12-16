use super::*;
use boardstudio_application::SessionEpoch;
use boardstudio_model::model::{
    BoardContours, Contour, Part, Pose2, Readiness, SceneDelta, Side, Vec2,
};

fn accepted(imported: bool) -> (AcceptedSnapshot, Scope) {
    let mut document = crate::test_support::TestDoc::new("doc")
        .board("left", &["part-1"])
        .build();
    document.name = "Split board".into();
    document.revision = 7;
    document.boards[0].name = "Left".into();
    document.parts.push(Part {
        anchor: None,
        keycap: None,
        outline: None,
        id: "part-1".into(),
        definition_id: "mcu".into(),
        reference: "U1".into(),
        pose: Pose2 {
            at: Vec2 { x: 2.0, y: 3.0 },
            rotation: 0.0,
        },
        side: Side::Front,
        locked: None,
        properties: None,
        generator_parameters: None,
    });
    if imported {
        document.assets.push(Asset {
            id: "board-source".into(),
            name: "board.kicad_pcb".into(),
            media_type: "application/vnd.kicad.pcb".into(),
            sha256: "abc123".into(),
            license: None,
            source: None,
        });
        document.board_references.push(BoardReference {
            id: "left-reference".into(),
            board_id: "left".into(),
            asset_id: "board-source".into(),
            enabled: true,
            pose: Pose2 {
                at: Vec2 {
                    x: 500.0,
                    y: -300.0,
                },
                rotation: 180.0,
            },
            elevation: 9.0,
            model_assets: BTreeMap::new(),
        });
    }
    let scope = Scope {
        session_epoch: SessionEpoch(2),
        scope_epoch: 0,
        document_id: "doc".into(),
        board_id: "left".into(),
        instance_id: Some("flipped-left".into()),
    };
    let snapshot = AcceptedSnapshot {
        token: SnapshotToken(11),
        session_epoch: scope.session_epoch,
        document: Arc::new(document),
        scene: Arc::new(SceneDelta {
            module_scenes: vec![],
            revision: 7,
            transaction_id: "accepted".into(),
            changed_ids: vec![],
            transforms: vec![],
            matrix_scenes: vec![],
            contours: vec![],
            board_contours: vec![BoardContours {
                board_id: "left".into(),
                contours: vec![Contour {
                    points: vec![
                        Vec2 { x: 1.0, y: 2.0 },
                        Vec2 { x: 4.0, y: 2.0 },
                        Vec2 { x: 4.0, y: 5.0 },
                    ],
                    hole: false,
                }],
            }],
            board_readiness: vec![],
            board_outline_scenes: vec![],
            finding_markers: vec![],
            findings: vec![],
            readiness: Readiness {
                layout: true,
                outline: true,
                pcb: true,
                case_ready: false,
            },
        }),
    };
    (snapshot, scope)
}

fn capture_source(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    generation: u64,
    request_id: &str,
) -> Result<LayoutSourceCapture, String> {
    LayoutSourceCapture::capture(
        snapshot,
        scope,
        generation,
        request_id.into(),
        BTreeMap::new(),
    )
}

fn source_capture(snapshot: &AcceptedSnapshot, scope: &Scope) -> LayoutSourceCapture {
    capture_source(snapshot, scope, 3, "layout-preview-11").unwrap()
}

#[test]
fn authored_capture_uses_canonical_document_and_board_contours_independent_of_instance() {
    let (snapshot, scope) = accepted(false);
    let capture = source_capture(&snapshot, &scope);
    let mut another_instance = scope.clone();
    another_instance.instance_id = Some("other-physical-half".into());
    let other = source_capture(&snapshot, &another_instance);

    assert_eq!(capture.document.as_ref(), snapshot.document.as_ref());
    assert_eq!(capture.contours, snapshot.scene.board_contours[0].contours);
    assert_eq!(capture.contours, other.contours);
    assert_ne!(capture.owner, other.owner);
    let LayoutPreviewRequest::Authored(request) = capture.request else {
        panic!("authored board should use PreviewPcb");
    };
    assert_eq!(request.document.parts[0].pose.at.x, 2.0);
    assert_eq!(request.contours, snapshot.scene.board_contours[0].contours);
    assert_eq!(
        request.target,
        ExportTarget::Board {
            board_id: "left".into()
        }
    );
}

#[test]
fn retained_module_bodies_and_models_resolve_against_current_membership() {
    let (snapshot, scope) = accepted(false);
    let mut document = (*snapshot.document).clone();
    document.modules.push(
        serde_json::from_value(serde_json::json!({
            "id": "daughter/1", "definitionId": "daughter", "hostBoardId": "left",
            "hostFace": "front", "facingFace": "front", "at": {"x": 0, "y": 0},
            "rotation": 0, "gap": 0, "attachment": "board"
        }))
        .unwrap(),
    );
    let resolved: ResolvedModule = serde_json::from_value(serde_json::json!({
        "id": "daughter/1", "definitionId": "daughter", "at": {"x": 0, "y": 0},
        "rotation": 0, "midplaneZ": 1, "flipped": false,
        "board": [], "volumes": [], "openings": [], "mounts": [], "gates": [],
        "models": [{
            "assetId": "step", "offset": {"x": 0, "y": 0, "z": 0},
            "rotation": {"x": 0, "y": 0, "z": 0}, "scale": {"x": 1, "y": 1, "z": 1}
        }]
    }))
    .unwrap();
    let mut snapshot = snapshot;
    snapshot.document = Arc::new(document.clone());
    Arc::make_mut(&mut snapshot.scene)
        .module_scenes
        .push(resolved);
    let preview = source_capture(&snapshot, &scope)
        .accept_preview(PcbPreview {
            revision: snapshot.document.revision,
            thickness: 1.6,
            contours: vec![],
            surfaces: vec![],
            holes: vec![],
            models: vec![],
            diagnostics: vec![],
        })
        .unwrap();
    let retained = preview.module_scenes.as_slice();
    for id in ["module:daughter/1:pcb:0", "module-model/daughter/1/0"] {
        assert_eq!(
            preview.module_for_current_pick(&snapshot, id).as_deref(),
            Some("daughter/1")
        );
        assert_eq!(
            mounted_module_for_pick(&document, retained, &scope.board_id, id).as_deref(),
            Some("daughter/1")
        );
        assert_eq!(
            mounted_module_for_pick(&document, retained, "right", id),
            None
        );
    }
    assert_eq!(
        mounted_module_for_pick(&document, retained, "left", "module-model/daughter/1/1"),
        None
    );
    let id = "module-model/daughter/1/0";
    let mut replaced = snapshot.clone();
    replaced.document = Arc::new(document.clone());
    assert_eq!(preview.module_for_current_pick(&replaced, id), None);
    preview.lease.invalidate();
    assert_eq!(preview.module_for_current_pick(&snapshot, id), None);
    document.modules.clear();
    assert_eq!(
        mounted_module_for_pick(&document, retained, "left", "module:daughter/1:pcb:0"),
        None
    );
}
