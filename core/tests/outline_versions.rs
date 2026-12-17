use crate::support::fixture::{
    self, outline_document as fixture, outline_snapshot as document, scene,
};
use boardstudio_core::outline_edit::{OutlineChange, OutlineEdit, OutlineEditTarget};
use boardstudio_core::{CoreEngine, model::*};

fn edit(engine: &mut CoreEngine, revision: u64, operation: EditOperation) -> SceneDelta {
    scene(engine.commit_edit(fixture::commit(
        "outline-edit",
        "outline-edit",
        revision,
        operation,
    )))
}

/// A typed outline edit applying `change` to `target` at `seed`.
///
/// Pure construction shared by this module's setups: each call site keeps
/// its exact target, change and seed inline, and no assertion moves in here.
fn outline_op(target: OutlineEditTarget, change: OutlineChange, seed: u64) -> EditOperation {
    EditOperation::ApplyOutlineEdit {
        edit: Box::new(OutlineEdit {
            target,
            change,
            seed,
            reviewed: None,
        }),
    }
}

#[test]
fn fixed_copy_preserves_shape_when_components_move_and_generated_stays_available() {
    let mut engine = CoreEngine::new();
    let original = scene(engine.open(fixture()));
    let copied = edit(
        &mut engine,
        original.revision,
        outline_op(
            OutlineEditTarget::Board {
                board_id: "main".into(),
            },
            OutlineChange::Copy {
                version_id: "fixed".into(),
                name: "My outline".into(),
            },
            1,
        ),
    );
    assert_eq!(original.board_contours, copied.board_contours);
    let moved = edit(
        &mut engine,
        copied.revision,
        EditOperation::MoveParts {
            positions: vec![Position {
                id: "main/U1".into(),
                at: Vec2 { x: 24.0, y: 35.0 },
            }],
        },
    );
    assert_eq!(copied.board_contours, moved.board_contours);
    assert!(
        !moved.board_readiness[0].outline,
        "Missing controller support must block dependent fabrication"
    );
    assert!(
        !moved.finding_markers.is_empty(),
        "The missing material must be located on the workbench"
    );
    // Persist a genuinely invalid inactive fixed copy: its feature follows U1, which a
    // fixed snapshot is forbidden to do. The attachment is entirely inside the board,
    // so it isolates the ownership finding from generated geometry and fabrication fit.
    let mut with_invalid_inactive_copy = serde_json::to_value(document(&mut engine)).unwrap();
    with_invalid_inactive_copy["boardOutlines"][0]["versions"][0]["geometry"]["features"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "kind": "polygon",
            "id": "inactive-live-attachment",
            "anchorPartId": "main/U1",
            "points": [
                { "x": -1.0, "y": -1.0 },
                { "x": 1.0, "y": -1.0 },
                { "x": 0.0, "y": 1.0 }
            ],
            "operation": "add"
        }));
    let mut engine = CoreEngine::new();
    let active_fixed =
        scene(engine.open(serde_json::from_value(with_invalid_inactive_copy).unwrap()));
    let generated = edit(
        &mut engine,
        active_fixed.revision,
        outline_op(
            OutlineEditTarget::Board {
                board_id: "main".into(),
            },
            OutlineChange::Activate,
            2,
        ),
    );
    assert_ne!(copied.board_contours, generated.board_contours);
    assert!(
        generated.board_readiness[0].outline,
        "Invalid inactive copies cannot block Generated: {:?}",
        generated.findings
    );
    let saved = serde_json::to_value(document(&mut engine)).unwrap();
    assert_eq!(
        saved["boardOutlines"][0]["versions"][0]["name"],
        "My outline"
    );
}

#[test]
fn editing_one_version_leaves_other_versions_and_generated_source_intact() {
    let mut engine = CoreEngine::new();
    let opened = scene(engine.open(fixture()));
    let first = edit(
        &mut engine,
        opened.revision,
        outline_op(
            OutlineEditTarget::Board {
                board_id: "main".into(),
            },
            OutlineChange::Copy {
                version_id: "a".into(),
                name: "First".into(),
            },
            1,
        ),
    );
    let second = edit(
        &mut engine,
        first.revision,
        outline_op(
            OutlineEditTarget::Board {
                board_id: "main".into(),
            },
            OutlineChange::Copy {
                version_id: "b".into(),
                name: "Second".into(),
            },
            2,
        ),
    );
    let saved = document(&mut engine);
    let mut feature = saved.board_outlines[0].versions[1].geometry.features[0].clone();
    if let OutlineFeature::Polygon { points, .. } = &mut feature {
        points[0].x -= 1.0;
    }
    let modified = edit(
        &mut engine,
        second.revision,
        // Ticket 37: raw SetOutline is deleted; SetFeature on the version is live.
        outline_op(
            OutlineEditTarget::Version {
                board_id: "main".into(),
                version_id: "b".into(),
            },
            OutlineChange::SetFeature { feature },
            3,
        ),
    );
    assert_ne!(modified.board_contours, opened.board_contours);
    let after = document(&mut engine);
    assert_eq!(after.outline, saved.outline);
    assert_eq!(after.parts, saved.parts);
    assert_eq!(
        after.board_outlines[0].versions[0],
        saved.board_outlines[0].versions[0]
    );
    let selected = edit(
        &mut engine,
        modified.revision,
        outline_op(
            OutlineEditTarget::Version {
                board_id: "main".into(),
                version_id: "a".into(),
            },
            OutlineChange::Activate,
            4,
        ),
    );
    assert_eq!(selected.board_contours, opened.board_contours);
}

#[test]
fn first_drawn_feature_and_its_fixed_copy_undo_together() {
    let mut engine = CoreEngine::new();
    let opened = scene(engine.open(fixture()));
    let copied = edit(
        &mut engine,
        opened.revision,
        outline_op(
            OutlineEditTarget::Board {
                board_id: "main".into(),
            },
            OutlineChange::AddFeature {
                feature: serde_json::from_value(serde_json::json!({ "id": "hole", "kind": "polygon",
                    "points": [{"x":-2.5,"y":-2.5},{"x":2.5,"y":-2.5},{"x":2.5,"y":2.5},{"x":-2.5,"y":2.5}],
                    "operation":"subtract" }))
                .expect("hole feature fixture"),
            },
            5,
        ),
    );
    assert!(
        copied.board_contours[0]
            .contours
            .iter()
            .any(|contour| contour.hole)
    );
    let undone = scene(engine.undo());
    assert_eq!(opened.board_contours, undone.board_contours);
    assert!(document(&mut engine).board_outlines.is_empty());
}

#[test]
fn copying_keeps_an_authored_rounded_cutout_as_a_world_cad_primitive() {
    let mut doc = fixture();
    doc.outline.push(OutlineFeature::Rect {
        id: "rounded-opening".into(),
        anchor_part_id: Some("main/U1".into()),
        rotation: Some(12.0),
        center: Vec2 { x: 0.0, y: 0.0 },
        size: Vec2 { x: 5.0, y: 5.0 },
        radius: 1.0,
        operation: Operation::Subtract,
    });
    doc.boards[0].outline_ids.push("rounded-opening".into());
    let mut engine = CoreEngine::new();
    let opened = scene(engine.open(doc));
    let copied = edit(
        &mut engine,
        opened.revision,
        outline_op(
            OutlineEditTarget::Board {
                board_id: "main".into(),
            },
            OutlineChange::Copy {
                version_id: "cad-copy".into(),
                name: "CAD copy".into(),
            },
            6,
        ),
    );
    assert_eq!(opened.board_contours, copied.board_contours);
    assert!(document(&mut engine).board_outlines[0].versions[0].geometry.features.iter().any(|feature| matches!(feature,
        OutlineFeature::Rect { anchor_part_id:None, radius, operation:Operation::Subtract, .. } if *radius == 1.0)), "Canonical rounded cutouts must not be reconstructed from sampled fillets during later DXF work");
}
