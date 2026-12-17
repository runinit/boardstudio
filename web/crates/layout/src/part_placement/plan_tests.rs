//! Native unit tests for the pure placement planning functions in `super::plan`.
use super::plan::*;
use super::test_support::*;
use boardstudio_model::model::{EditOperation, OutlineFeature, PartDefinition, PartKind, Vec2};
use boardstudio_web_ui_model::state::LayoutSnapSettings;

fn test_layout(id: &str, matrix_id: &str) -> boardstudio_model::model::Layout {
    boardstudio_model::model::Layout {
        id: id.into(),
        name: id.into(),
        board_id: "board-main".into(),
        matrix_ids: vec![matrix_id.into()],
        part_ids: vec![],
    }
}

fn snap_options(
    fraction: f64,
    geometry: bool,
    free: bool,
    pitch: Option<Vec2>,
) -> PlacementSnapOptions {
    PlacementSnapOptions {
        snap_fraction: fraction,
        geometry_snap: geometry,
        gap: None,
        free,
        pitch,
    }
}

#[test]
fn standalone_placement_accepts_a_non_controller_and_updates_memberships_atomically() {
    let mut accepted = fixture();
    accepted.layouts = vec![
        test_layout("layout-main", "matrix-main"),
        test_layout("layout-other", "matrix-other"),
    ];
    let original = accepted.clone();
    let definition = passive_definition("imported:reset-switch");
    let placed = part(&definition.id, "part-reset-switch", "J1");

    let proposed = replacement(
        placement_operation(
            &accepted,
            "board-main",
            &definition,
            &placed,
            Some("layout-main"),
        )
        .expect("the ordinary component action accepts non-controller definitions"),
    );

    assert_eq!(proposed.definitions, vec![definition]);
    assert_eq!(proposed.parts, vec![placed]);
    assert_eq!(proposed.boards[0].part_ids, vec!["part-reset-switch"]);
    let OutlineFeature::PartEnvelope { part_ids, .. } = &proposed.outline[0] else {
        panic!("fixture outline is an envelope");
    };
    assert_eq!(part_ids, &["part-reset-switch"]);
    assert_eq!(proposed.layouts[0].part_ids, vec!["part-reset-switch"]);
    assert!(proposed.layouts[1].part_ids.is_empty());
    assert_eq!(
        accepted, original,
        "proposal construction does not mutate accepted state"
    );
}

#[test]
fn catalogue_placement_emits_typed_linked_and_mirror_only_operations_only_for_pair_intents() {
    use boardstudio_application::{CoreEngine, resolved_document};
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
    use boardstudio_model::model::{EditCommand, EditPhase, Pose2};

    let mut accepted = mirrored_fixture();
    accepted.mirrored_pairs.push(MirroredPair {
        id: "split".into(),
        source: MirrorDestination::SecondBoard("board-main".into()),
        destination: MirrorDestination::SecondBoard("board-mirror".into()),
        mapping: Pose2 {
            at: Vec2 { x: 200.0, y: 6.0 },
            rotation: 90.0,
        },
        overrides: vec![],
    });
    let definition = passive_definition("catalog:linked-part");
    let placed = part(&definition.id, "part-new", "J1");
    for intent in [
        PlacementIntent::LinkedCatalogueDefault,
        PlacementIntent::MirrorOnly,
    ] {
        let mut engine = CoreEngine::new();
        let original = engine.open(accepted.clone()).unwrap().document;
        let operation = placement_operation_for_intent(
            &original,
            "board-mirror",
            &definition,
            &placed,
            None,
            intent,
        )
        .unwrap();
        let added = engine
            .commit_edit(EditCommand {
                base_revision: original.revision,
                transaction_id: "place".into(),
                phase: EditPhase::Commit,
                target_ids: vec![],
                operation,
            })
            .unwrap()
            .document;
        let resolved = resolved_document(&added);
        let mirror = resolved
            .parts
            .iter()
            .filter(|p| {
                p.definition_id == definition.id && resolved.boards[1].part_ids.contains(&p.id)
            })
            .collect::<Vec<_>>();
        assert_eq!(mirror.len(), 1);
        assert_eq!(
            landed_part_id(&added, "board-mirror", placed.id.clone()),
            mirror[0].id
        );
        assert!((mirror[0].pose.at.x - placed.pose.at.x).abs() < 1e-9);
        assert!((mirror[0].pose.at.y - placed.pose.at.y).abs() < 1e-9);
        assert_eq!(mirror[0].pose.rotation, placed.pose.rotation);
        if intent == PlacementIntent::MirrorOnly {
            assert_eq!(added.boards[0], original.boards[0]);
            assert_eq!(mirror[0].id, placed.id);
        } else {
            assert!(added.boards[0].part_ids.contains(&placed.id));
            assert_eq!(added.boards[1], original.boards[1]);
        }
        assert_eq!(engine.undo().unwrap().document.parts, original.parts);
    }
    accepted.layouts = vec![
        test_layout("layout-main", "matrix-main"),
        // The mirror layout belongs to the mirror board, not the main board.
        boardstudio_model::model::Layout {
            board_id: "board-mirror".into(),
            ..test_layout("layout-mirror", "matrix-mirror")
        },
    ];
    assert_eq!(
        placement_operation_for_intent(
            &accepted,
            "board-main",
            &definition,
            &placed,
            Some("layout-main"),
            PlacementIntent::LinkedCatalogueDefault
        )
        .unwrap(),
        EditOperation::AddPart {
            part: placed.clone(),
            board_id: Some("board-main".into()),
            definition: Some(definition.clone()),
            layout_id: Some("layout-main".into())
        }
    );
    assert!(
        placement_operation_for_intent(
            &accepted,
            "board-mirror",
            &definition,
            &placed,
            Some("layout-mirror"),
            PlacementIntent::LinkedCatalogueDefault
        )
        .is_err()
    );

    assert_eq!(
        placement_operation_for_intent(
            &accepted,
            "board-mirror",
            &definition,
            &placed,
            Some("layout-mirror"),
            PlacementIntent::MirrorOnly,
        )
        .unwrap(),
        EditOperation::AddPart {
            part: placed.clone(),
            board_id: Some("board-mirror".into()),
            definition: Some(definition.clone()),
            layout_id: Some("layout-mirror".into()),
        }
    );

    assert!(matches!(
        placement_operation_for_intent(
            &fixture(),
            "board-main",
            &definition,
            &placed,
            None,
            PlacementIntent::LinkedCatalogueDefault,
        ),
        Ok(EditOperation::ReplaceDocument { .. })
    ));
    assert!(
        placement_operation_for_intent(
            &accepted,
            "board-main",
            &definition,
            &placed,
            None,
            PlacementIntent::MirrorOnly,
        )
        .is_err()
    );
    let mut ambiguous = accepted.clone();
    let duplicate_pair = ambiguous.mirrored_pairs[0].clone();
    ambiguous.mirrored_pairs.push(duplicate_pair);
    assert!(
        placement_operation_for_intent(
            &ambiguous,
            "board-mirror",
            &definition,
            &placed,
            None,
            PlacementIntent::LinkedCatalogueDefault,
        )
        .is_err()
    );
    assert!(matches!(
        placement_operation_for_intent(
            &accepted,
            "board-main",
            &definition,
            &placed,
            None,
            PlacementIntent::Existing,
        ),
        Ok(EditOperation::ReplaceDocument { .. })
    ));
}

#[test]
fn conflicting_definitions_and_missing_layout_targets_reject_without_mutating_source() {
    let mut accepted = fixture();
    let original = accepted.clone();
    let definition = controller_definition("catalog:controller");
    let placed = part(&definition.id, "part-controller", "U1");
    accepted.definitions.push(
        serde_json::from_value(serde_json::json!({
            "id": "catalog:controller",
            "name": "Conflicting controller",
            "kind": "controller",
            "courtyard": [],
            "pads": []
        }))
        .unwrap(),
    );
    let conflict = placement_operation(&accepted, "board-main", &definition, &placed, None);
    assert!(conflict.is_err());
    assert_eq!(accepted.revision, original.revision);
    assert!(accepted.parts.is_empty());

    let missing_layout = placement_operation(
        &original,
        "board-main",
        &definition,
        &placed,
        Some("missing-layout"),
    );
    assert!(missing_layout.is_err());
    assert!(original.parts.is_empty());
}

#[test]
fn component_references_use_react_kind_prefixes_and_lowest_free_number() {
    let mut document = fixture();
    document.parts = ["S1", "S3", "U1", "E2", "J1"]
        .iter()
        .enumerate()
        .map(|(index, reference)| part("existing", &format!("part-{index}"), reference))
        .collect();
    for (kind, expected) in [
        (PartKind::Switch, "S2"),
        (PartKind::Controller, "U2"),
        (PartKind::Encoder, "E1"),
        (PartKind::Passive, "J2"),
    ] {
        assert_eq!(next_component_reference(&document, &kind), expected);
    }
}

#[test]
fn cursor_placement_uses_project_grid_and_alt_free_position_policy() {
    let pending = controller_part(
        controller_definition("catalog:controller"),
        "part-controller".into(),
        "U1".into(),
        Vec2::default(),
    )
    .unwrap();
    let point = Vec2 { x: 4.6, y: -4.6 };
    // (snap fraction, expected grid point): quarter pitch, absolute 0.5 mm, disabled.
    for (fraction, expected) in [
        (
            0.25,
            Vec2 {
                x: 4.7625,
                y: -4.7625,
            },
        ),
        (-0.5, Vec2 { x: 4.5, y: -4.5 }),
        (0.0, point),
    ] {
        assert_eq!(grid_snap_point(point, fraction, None), expected);
        assert_eq!(
            snap_placement_at(
                &fixture(),
                "board-main",
                &pending,
                point,
                snap_options(fraction, false, false, None)
            ),
            expected
        );
    }
    // Alt-free placement bypasses even geometry snap.
    assert_eq!(
        snap_placement_at(
            &fixture(),
            "board-main",
            &pending,
            point,
            snap_options(0.25, true, true, None)
        ),
        point
    );
}

#[test]
fn placement_geometry_snap_uses_pending_definition_and_current_gap_preference() {
    let mut document = fixture();
    let obstacle_definition = controller_definition("existing:controller");
    document.definitions.push(obstacle_definition.clone());
    let mut obstacle = part(&obstacle_definition.id, "existing-controller", "U2");
    obstacle.pose.at = Vec2 { x: 11.0, y: 0.0 };
    document.parts.push(obstacle);
    document.boards[0]
        .part_ids
        .push("existing-controller".into());

    let definition = controller_definition("catalog:controller");
    let pending = controller_part(
        definition.clone(),
        "part-controller".into(),
        "U1".into(),
        Vec2::default(),
    )
    .unwrap();
    let snap_document = document_with_pending_definition(&document, &definition);
    let at = snap_placement_at(
        &snap_document,
        "board-main",
        &pending,
        Vec2 { x: 10.2, y: 0.0 },
        snap_options(0.25, true, false, None),
    );
    assert_eq!(at.x, 11.0);

    let mut settings = LayoutSnapSettings::default();
    assert_eq!(placement_gap(&settings), Some(1.0));
    settings.gap_override = "0.7".into();
    assert_eq!(placement_gap(&settings), Some(0.7));
    settings.gap_snap = false;
    assert_eq!(placement_gap(&settings), None);
}

#[test]
fn component_placement_snap_uses_the_selected_matrix_pitch() {
    // Ticket 22: the selected matrix uses a 20 mm pitch, so a quarter snap
    // steps 5 mm (ticket 08 decision 1: pitch x snap fraction, 19.05 mm only
    // when none is selected).
    let mut document = fixture();
    document.matrices.push(
        serde_json::from_value(serde_json::json!({
            "id": "matrix",
            "rows": 1,
            "columns": 2,
            "pitch": {"x": 20.0, "y": 20.0},
            "origin": {"x": 0.0, "y": 0.0},
            "definitionId": "catalog:controller",
            "partIds": [],
            "boardId": "board-main",
            "cells": []
        }))
        .unwrap(),
    );
    let definition = controller_definition("catalog:controller");
    let pending = controller_part(
        definition,
        "part-controller".into(),
        "U1".into(),
        Vec2::default(),
    )
    .expect("controller placement");
    assert_eq!(
        snap_placement_at(
            &document,
            "board-main",
            &pending,
            Vec2 { x: 4.6, y: -4.6 },
            snap_options(0.25, false, false, Some(Vec2 { x: 20.0, y: 20.0 })),
        ),
        Vec2 { x: 5.0, y: -5.0 }
    );
}

#[test]
fn same_board_mirrored_split_places_controller_into_source_layout_and_reflects_right_drops() {
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};

    let mut document = fixture();
    let mut left_key = part("catalog:switch", "sw-left-1", "S1");
    left_key.pose.at = Vec2 { x: -40.0, y: 10.0 };
    document.parts.push(left_key);
    document.boards[0].part_ids.push("sw-left-1".into());
    document.layouts = vec![
        boardstudio_model::model::Layout {
            part_ids: vec!["sw-left-1".into()],
            ..test_layout("layout-left", "matrix-left")
        },
        test_layout("layout-right", "matrix-right"),
    ];
    document.mirrored_pairs.push(MirroredPair {
        id: "pair-split".into(),
        source: MirrorDestination::SameBoardLayout("layout-left".into()),
        destination: MirrorDestination::SameBoardLayout("layout-right".into()),
        mapping: boardstudio_model::model::Pose2 {
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
        overrides: vec![],
    });
    // Mirror the wizard's ReuseBoard split hardware record where both halves
    // reference the same canonical board.
    document.hardware = Some(
        serde_json::from_value(serde_json::json!({
            "topology": "split",
            "transport": "wireless",
            "boards": [],
            "instances": [
                {
                    "id": "instance-left", "name": "Left", "boardId": "board-main",
                    "half": "left", "role": "central", "flipped": false,
                    "controllerPartId": null, "mechanical": null
                },
                {
                    "id": "instance-right", "name": "Right", "boardId": "board-main",
                    "half": "right", "role": "peripheral", "flipped": false,
                    "controllerPartId": null, "mechanical": null
                }
            ],
            "pairs": [{
                "id": "pair-hw",
                "members": ["instance-left", "instance-right"],
                "constructionSource": "instance-left",
                "mapping": { "at": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 },
                "construction": {
                    "method": "printed", "architecture": {
                        "kind": "rigid", "integratedPlateFrame": false,
                        "bottomStyle": "shell", "middleFrame": false
                    },
                    "plateThickness": 1.5,
                    "plateFoamThickness": 0.0, "bottomFoamThickness": 0.0,
                    "bottomThickness": 2.0, "plateToPcb": 3.5,
                    "wallThickness": 2.0, "clearance": 0.2
                },
                "halves": {
                    "sourceBoardId": "board-main",
                    "mirrorBoardId": "board-main"
                }
            }]
        }))
        .unwrap(),
    );

    assert_eq!(
        default_mirrored_source_layout_id(&document, "board-main"),
        Some("layout-left")
    );
    assert_eq!(
        mirrored_preview_pose(&document, "board-main", None, Vec2 { x: -20.0, y: 5.0 }),
        Some(Vec2 { x: 20.0, y: 5.0 })
    );

    let definition = controller_definition("catalog:controller");
    // Drop on the left (source) half with layout_id = None -> binds to source layout as-is.
    let mut left_drop = part(&definition.id, "part-ctrl-l", "U1");
    left_drop.pose.at = Vec2 { x: -18.0, y: 12.0 };
    let op_left = placement_operation_for_intent(
        &document,
        "board-main",
        &definition,
        &left_drop,
        None,
        PlacementIntent::LinkedCatalogueDefault,
    )
    .expect("left-half controller placement");
    assert_eq!(
        op_left,
        EditOperation::AddPart {
            part: left_drop,
            board_id: Some("board-main".into()),
            definition: Some(definition.clone()),
            layout_id: Some("layout-left".into()),
        }
    );

    // Drop on the right (mirrored) half -> reflects into source layout frame so both halves land symmetrically.
    let mut right_drop = part(&definition.id, "part-ctrl-r", "U2");
    right_drop.pose.at = Vec2 { x: 24.0, y: 15.0 };
    right_drop.pose.rotation = 10.0;
    let op_right = placement_operation_for_intent(
        &document,
        "board-main",
        &definition,
        &right_drop,
        None,
        PlacementIntent::LinkedCatalogueDefault,
    )
    .expect("right-half controller placement");
    match op_right {
        EditOperation::AddPart {
            part: stored,
            layout_id,
            ..
        } => {
            assert_eq!(layout_id.as_deref(), Some("layout-left"));
            assert_eq!(stored.pose.at, Vec2 { x: -24.0, y: 15.0 });
            assert_eq!(stored.pose.rotation, -10.0);
        }
        other => panic!("expected AddPart, got {other:?}"),
    }
}

#[test]
fn contour_aware_placement_snaps_mcu_and_side_switch_flush_with_port_flush_guide() {
    use boardstudio_application::interactions::{SnapGuideKind, board_contours_for};
    use boardstudio_model::model::{BoardContours, Contour};

    let mut document = fixture();
    let mcu_def: PartDefinition = serde_json::from_value(serde_json::json!({
        "id": "catalog:mcu-usbc",
        "name": "MCU with USB-C",
        "kind": "controller",
        "courtyard": [
            {"x": -9.0, "y": -16.5},
            {"x": 9.0, "y": -16.5},
            {"x": 9.0, "y": 16.5},
            {"x": -9.0, "y": 16.5}
        ],
        "pads": [],
        "portInterfaces": [{
            "id": "usb-c",
            "label": "USB-C",
            "at": {"x": 0.0, "y": 16.5},
            "out": {"x": 0.0, "y": 1.0},
            "width": 9.0,
            "zBottom": 0.0,
            "height": 3.2,
            "cornerRadius": 1.0
        }]
    }))
    .unwrap();
    let side_switch_def: PartDefinition = serde_json::from_value(serde_json::json!({
        "id": "catalog:side-switch",
        "name": "Power Switch",
        "kind": "passive",
        "courtyard": [
            {"x": -3.0, "y": -4.4},
            {"x": 3.0, "y": -4.4},
            {"x": 3.0, "y": 4.4},
            {"x": -3.0, "y": 4.4}
        ],
        "pads": [],
        "portInterfaces": [{
            "id": "power-switch",
            "label": "Power switch",
            "at": {"x": 2.845, "y": 0.0},
            "out": {"x": 1.0, "y": 0.0},
            "width": 7.0,
            "zBottom": 0.0,
            "height": 2.5,
            "cornerRadius": 0.5
        }]
    }))
    .unwrap();

    let contours = vec![Contour {
        hole: false,
        points: vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 100.0, y: 0.0 },
            Vec2 { x: 100.0, y: 60.0 },
            Vec2 { x: 0.0, y: 60.0 },
        ],
    }];
    let mut snapshot = accepted(document.clone(), 1);
    let mut scene_val = (*snapshot.scene).clone();
    scene_val.board_contours = vec![BoardContours {
        board_id: "board-main".into(),
        contours: contours.clone(),
    }];
    snapshot.scene = std::sync::Arc::new(scene_val);

    let board_contours = board_contours_for(&document, &snapshot.scene, "board-main");
    assert_eq!(board_contours, Some(contours.as_slice()));

    // MCU placed near top board edge (y = 60.0) snaps USB-C port flush to y = 60.0.
    let mcu_pending = controller_part(
        mcu_def.clone(),
        "mcu-1".into(),
        "U1".into(),
        Vec2::default(),
    )
    .expect("controller part");
    let mcu_doc = document_with_pending_definition(&document, &mcu_def);
    let mcu_snap = snap_placement_with_contours(
        &mcu_doc,
        "board-main",
        &mcu_pending,
        Vec2 { x: 50.0, y: 42.3 },
        snap_options(0.25, true, false, None),
        board_contours,
    );
    assert!((mcu_snap.at.y - (60.0 - 16.5)).abs() < 1e-6);
    let mcu_guide = mcu_snap.guide.expect("MCU placement emits PortFlush guide");
    assert_eq!(mcu_guide.lines[0].kind, SnapGuideKind::PortFlush);
    assert!(mcu_guide.label.contains("USB-C flush with board edge"));

    // Side-mounted switch placed near right board edge (x = 100.0) snaps flush to x = 100.0.
    let sw_pending = component_part(
        side_switch_def.clone(),
        "sw-1".into(),
        "J1".into(),
        Vec2::default(),
    );
    let sw_doc = document_with_pending_definition(&document, &side_switch_def);
    let sw_snap = snap_placement_with_contours(
        &sw_doc,
        "board-main",
        &sw_pending,
        Vec2 { x: 96.0, y: 30.0 },
        snap_options(0.25, true, false, None),
        board_contours,
    );
    assert!((sw_snap.at.x - (100.0 - 2.845)).abs() < 1e-6);
    let sw_guide = sw_snap
        .guide
        .expect("Side switch placement emits PortFlush guide");
    assert_eq!(sw_guide.lines[0].kind, SnapGuideKind::PortFlush);
    assert!(
        sw_guide
            .label
            .contains("Power switch flush with board edge")
    );

    // Free (Alt) placement bypasses geometry snap and omits any SnapGuide.
    let free_snap = snap_placement_with_contours(
        &mcu_doc,
        "board-main",
        &mcu_pending,
        Vec2 { x: 50.0, y: 42.3 },
        snap_options(0.25, true, true, None),
        board_contours,
    );
    assert_eq!(free_snap.at, Vec2 { x: 50.0, y: 42.3 });
    assert!(free_snap.guide.is_none());

    // Keep unused mutable binding quiet if document isn't mutated further.
    let _ = &mut document;
}
