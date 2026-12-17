use crate::common;

use boardstudio_application::interactions::{
    DragSnapOptions, MagneticSnapState, normalize_drag_with_contours,
    snap_part_in_board_with_contours,
};
use boardstudio_model::model::{Part, Position, ProjectDoc, Vec2};
use common::{OPEN_DIRTY, assert_no_settled, open, switch_board_doc};

fn fixture() -> ProjectDoc {
    switch_board_doc(
        "snap",
        "Snap",
        &[("moving", 0.0), ("right", 30.0), ("left", -30.0)],
        &[("main", &["moving", "right", "left"])],
    )
}

#[test]
fn snap_ties_keep_document_order_and_exclude_other_boards() {
    let mut document = fixture();
    let moving = document.parts[0].clone();
    let snap =
        snap_part_in_board_with_contours(&document, "main", &moving, 12.0, None, None).unwrap();
    assert_eq!(snap.at, Vec2 { x: -12.0, y: 0.0 });
    assert!(snap.label.contains("left"), "{}", snap.label);
    document.boards[0].part_ids.retain(|id| id != "left");
    let snap =
        snap_part_in_board_with_contours(&document, "main", &moving, 12.0, None, None).unwrap();
    assert_eq!(snap.at, Vec2 { x: 12.0, y: 0.0 });
    assert!(snap.label.contains("right"), "{}", snap.label);
}

#[test]
fn gap_snap_preserves_edge_alignment_for_rotated_envelopes() {
    let mut document = fixture();
    let moving = Part {
        pose: boardstudio_model::model::Pose2 {
            at: Vec2 { x: 10.9, y: 0.3 },
            rotation: 0.0,
        },
        ..document.parts[0].clone()
    };
    for rotation in [0.0, 90.0] {
        document.parts[1].pose.rotation = rotation;
        let snap =
            snap_part_in_board_with_contours(&document, "main", &moving, 2.0, Some(1.0), None)
                .unwrap();
        assert!((snap.at.x - 11.0).abs() < 1e-9);
        assert!(snap.at.y.abs() < 1e-9);
        assert!(snap.label.contains("aligned"), "{}", snap.label);
    }
}

#[test]
fn gap_edge_alignment_does_not_push_snap_outside_attraction_radius() {
    let mut document = fixture();
    document.parts.retain(|part| part.id != "left");
    document.boards[0].part_ids.retain(|id| id != "left");
    let moving = Part {
        pose: boardstudio_model::model::Pose2 {
            at: Vec2 { x: 9.1, y: 1.9 },
            rotation: 0.0,
        },
        ..document.parts[0].clone()
    };

    let snap =
        snap_part_in_board_with_contours(&document, "main", &moving, 2.0, Some(1.0), None).unwrap();

    assert!((snap.at.x - 11.0).abs() < 1e-9);
    assert!((snap.at.y - 1.9).abs() < 1e-9);
    assert!(!snap.label.contains("aligned"), "{}", snap.label);
}

#[test]
fn legacy_unindexed_board_and_missing_board_keep_their_distinct_policies() {
    let mut document = fixture();
    let moving = document.parts[0].clone();
    assert!(
        snap_part_in_board_with_contours(&document, "missing", &moving, 12.0, None, None).is_none()
    );
    document.boards[0].part_ids.clear();
    let legacy = snap_part_in_board_with_contours(&document, "main", &moving, 12.0, None, None);
    assert!(legacy.is_some());
    document.boards.clear();
    assert_eq!(
        snap_part_in_board_with_contours(&document, "missing", &moving, 12.0, None, None),
        legacy
    );
}

#[test]
fn component_drag_pulls_smoothly_toward_the_drag_start_grid_anchor() {
    let document = fixture();
    let mut state = MagneticSnapState::default();
    let start = vec![Position {
        id: "moving".into(),
        at: Vec2::default(),
    }];
    let (positions, guide) = normalize_drag_with_contours(
        &document,
        &start,
        vec![Position {
            id: "moving".into(),
            at: Vec2 { x: 4.0, y: 0.0 },
        }],
        DragSnapOptions {
            board_id: "main",
            pitch: Vec2 { x: 40.0, y: 40.0 },
            fraction: 0.25,
            geometry_snap: false,
            gap: None,
            targets: &["moving".into()],
            alt: false,
            pixels_per_world: Some(1.0),
            state: &mut state,
        },
        None,
    );

    assert!((positions[0].at.x - 0.416).abs() < 1e-9);
    assert!(guide.is_none());

    let (zoomed_positions, _) = normalize_drag_with_contours(
        &document,
        &start,
        vec![Position {
            id: "moving".into(),
            at: Vec2 { x: 2.0, y: 0.0 },
        }],
        DragSnapOptions {
            board_id: "main",
            pitch: Vec2 { x: 40.0, y: 40.0 },
            fraction: 0.25,
            geometry_snap: false,
            gap: None,
            targets: &["moving".into()],
            alt: false,
            pixels_per_world: Some(2.0),
            state: &mut state,
        },
        None,
    );
    assert!((zoomed_positions[0].at.x * 2.0 - positions[0].at.x).abs() < 1e-9);

    let off_grid_start = vec![Position {
        id: "moving".into(),
        at: Vec2 { x: 1.3, y: 0.0 },
    }];
    let (anchored, _) = normalize_drag_with_contours(
        &document,
        &off_grid_start,
        vec![Position {
            id: "moving".into(),
            at: Vec2 { x: 11.3, y: 0.0 },
        }],
        DragSnapOptions {
            board_id: "main",
            pitch: Vec2 { x: 40.0, y: 40.0 },
            fraction: 0.25,
            geometry_snap: false,
            gap: None,
            targets: &["moving".into()],
            alt: false,
            pixels_per_world: Some(1.0),
            state: &mut state,
        },
        None,
    );
    assert_eq!(anchored[0].at.x, 11.3);
}

#[test]
fn component_drag_captures_exactly_and_releases_after_the_wider_hysteresis_radius() {
    let document = fixture();
    let start = vec![Position {
        id: "moving".into(),
        at: Vec2::default(),
    }];
    let targets = vec!["moving".into()];
    let mut state = MagneticSnapState::default();
    let sample = |x, alt, state: &mut MagneticSnapState| {
        normalize_drag_with_contours(
            &document,
            &start,
            vec![Position {
                id: "moving".into(),
                at: Vec2 { x, y: 0.0 },
            }],
            DragSnapOptions {
                board_id: "main",
                pitch: Vec2 { x: 20.0, y: 20.0 },
                fraction: 1.0,
                geometry_snap: false,
                gap: None,
                targets: &targets,
                alt,
                pixels_per_world: Some(1.0),
                state,
            },
            None,
        )
        .0[0]
            .at
    };

    assert_eq!(sample(2.0, false, &mut state).x, 0.0);
    assert_eq!(sample(13.0, false, &mut state).x, 0.0);
    assert!((sample(15.0, false, &mut state).x - 18.24).abs() < 1e-9);

    assert_eq!(sample(2.0, false, &mut state).x, 0.0);
    assert_eq!(sample(4.0, true, &mut state).x, 4.0);
    assert!(sample(13.0, false, &mut state).x > 13.0);
}

#[test]
fn an_eligible_geometry_target_wins_even_when_the_grid_is_closer() {
    let document = fixture();
    let mut state = MagneticSnapState::default();
    let start = vec![Position {
        id: "moving".into(),
        at: Vec2 { x: 4.0, y: 0.0 },
    }];
    let (positions, guide) = normalize_drag_with_contours(
        &document,
        &start,
        vec![Position {
            id: "moving".into(),
            at: Vec2 { x: 23.5, y: 0.0 },
        }],
        DragSnapOptions {
            board_id: "main",
            pitch: Vec2 { x: 20.0, y: 20.0 },
            fraction: 1.0,
            geometry_snap: true,
            gap: None,
            targets: &["moving".into()],
            alt: false,
            pixels_per_world: Some(1.0),
            state: &mut state,
        },
        None,
    );

    assert_eq!(positions[0].at.x, 21.0);
    assert!(guide.is_some());
}

#[test]
fn multi_component_drag_keeps_its_relative_placement() {
    let document = fixture();
    let mut state = MagneticSnapState::default();
    let start = vec![
        Position {
            id: "moving".into(),
            at: Vec2::default(),
        },
        Position {
            id: "right".into(),
            at: Vec2 { x: 30.0, y: 0.0 },
        },
    ];
    let (positions, guide) = normalize_drag_with_contours(
        &document,
        &start,
        vec![
            Position {
                id: "moving".into(),
                at: Vec2 { x: 19.9, y: 0.0 },
            },
            Position {
                id: "right".into(),
                at: Vec2 { x: 49.9, y: 0.0 },
            },
        ],
        DragSnapOptions {
            board_id: "main",
            pitch: Vec2 { x: 20.0, y: 20.0 },
            fraction: 1.0,
            geometry_snap: true,
            gap: None,
            targets: &["moving".into(), "right".into()],
            alt: false,
            pixels_per_world: Some(1.0),
            state: &mut state,
        },
        None,
    );

    assert!(guide.is_none());
    assert_eq!(positions[0].at.x, 20.0);
    assert_eq!(positions[1].at.x - positions[0].at.x, 30.0);
}

#[test]
fn stale_edit_preserves_drag_and_terminal_owners_settle_once() {
    use boardstudio_application::{
        Completion, DirtySlices, Effect, GestureBegin, GestureEndOutcome, OperationId, Session,
    };

    let mut document = fixture();
    document.revision = 1;
    let mut session = Session::new();
    let opened = open(&mut session, 1, document);
    assert_eq!(opened.dirty, OPEN_DIRTY);
    assert_eq!(session.scope_epoch(), 1);

    let scope = session.scope().unwrap();
    let token = session.read_model().accepted.as_ref().unwrap().token;
    let export = OperationId(2);
    let started = session.start_export(export, scope.clone());
    assert!(
        started.dirty.is_empty(),
        "starting an export touches no ReadModel slice"
    );
    assert!(
        started
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::RunExport { .. }))
    );

    let positions = |x| {
        vec![Position {
            id: "moving".into(),
            at: Vec2 { x, y: 0.0 },
        }]
    };
    let begun = session.begin_gesture(GestureBegin {
        pointer_id: 1,
        target_ids: vec!["moving".into()],
        transaction_id: "drag".into(),
        start: positions(0.0),
        pitch: Vec2 { x: 19.0, y: 19.0 },
        snap_fraction: 0.0,
        geometry_snap: false,
        gap: None,
        pixels_per_world: None,
        alt: false,
    });
    assert_no_settled(&begun);
    assert_eq!(begun.result, Ok(true));
    assert_eq!(begun.dirty, DirtySlices::INTERACTION);
    assert_eq!(begun.effects, [Effect::CapturePointer { pointer_id: 1 }]);

    // A stale remap review rejects inline without disturbing the live drag.
    let stale = session.review_electrical_remap(0, scope.board_id.clone(), String::new());
    assert_no_settled(&stale);
    assert!(stale.result.is_err());
    assert!(stale.dirty.is_empty());
    assert!(session.read_model().gesture.is_some());

    let ended = session.gesture_end(1, positions(5.0), None, false);
    assert!(matches!(ended.result, Ok(GestureEndOutcome::Committed(_))));
    assert!(
        ended
            .effects
            .contains(&Effect::ReleasePointer { pointer_id: 1 })
    );
    assert!(ended.effects.contains(&Effect::CancelExport {
        operation_id: export
    }));
    let settled: Vec<_> = ended
        .effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Settled { .. }))
        .collect();
    assert_eq!(
        settled,
        vec![&Effect::Settled {
            operation_id: export,
            outcome: boardstudio_application::TerminalOutcome::Cancelled,
        }],
        "drag commit settles only the interrupted async export"
    );
    assert_eq!(
        ended.dirty,
        DirtySlices::DOCUMENT
            | DirtySlices::SCENE
            | DirtySlices::DURABILITY
            | DirtySlices::INTERACTION
    );
    if let Ok(GestureEndOutcome::Committed(snapshot)) = ended.result {
        assert_eq!(snapshot.document.revision, 2);
    } else {
        panic!("drag must commit, got {:?}", ended.effects);
    }
    assert!(session.read_model().gesture.is_none());
    assert_eq!(session.scope_epoch(), 1);

    let cancelled = session.gesture_cancel(1);
    assert_eq!(cancelled.result, Ok(()));
    assert!(cancelled.dirty.is_empty());
    assert!(cancelled.effects.is_empty());

    let inactive = session.gesture_end(1, positions(9.0), None, false);
    assert_eq!(inactive.result, Ok(GestureEndOutcome::Inactive));
    assert!(inactive.dirty.is_empty());
    assert!(inactive.effects.is_empty());

    for result in [Ok((token, scope)), Err("late failure".into())] {
        let done = session.complete(Completion::Export {
            operation_id: export,
            result,
        });
        assert!(done.effects.is_empty());
        assert!(done.dirty.is_empty());
    }
}

#[test]
fn gesture_sample_and_frame_report_interaction_and_scene() {
    use boardstudio_application::{
        Completion, Effect, GestureBegin, OperationId, SaveResult, Session,
    };

    let mut session = Session::new();
    let opening = session.open_document(OperationId(1), fixture());
    let save_attempt_id = opening
        .effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Persist {
                save_attempt_id, ..
            } => Some(save_attempt_id),
            _ => None,
        })
        .expect("opening schedules persistence");
    session.complete(Completion::Persist {
        save_attempt_id,
        result: SaveResult::Committed,
    });

    let positions = |x| {
        vec![Position {
            id: "moving".into(),
            at: Vec2 { x, y: 0.0 },
        }]
    };
    let begun = session.begin_gesture(GestureBegin {
        pointer_id: 1,
        target_ids: vec!["moving".into()],
        transaction_id: "drag".into(),
        start: positions(0.0),
        pitch: Vec2 { x: 19.0, y: 19.0 },
        snap_fraction: 0.0,
        geometry_snap: false,
        gap: None,
        pixels_per_world: None,
        alt: false,
    });
    assert_eq!(begun.result, Ok(true));

    // A second begin while a drag is live is a silent no-op.
    let rebegun = session.begin_gesture(GestureBegin {
        pointer_id: 2,
        target_ids: vec!["moving".into()],
        transaction_id: "drag-2".into(),
        start: positions(0.0),
        pitch: Vec2 { x: 19.0, y: 19.0 },
        snap_fraction: 0.0,
        geometry_snap: false,
        gap: None,
        pixels_per_world: None,
        alt: false,
    });
    assert_eq!(rebegun.result, Ok(false));
    assert!(rebegun.dirty.is_empty());
    assert!(rebegun.effects.is_empty());

    let sampled = session.gesture_sample(1, positions(5.0), None, false);
    assert_eq!(sampled.result, Ok(()));
    assert!(
        sampled
            .dirty
            .contains(boardstudio_application::DirtySlices::INTERACTION),
        "sampling updates the gesture view, got {:?}",
        sampled.dirty
    );
    assert!(!sampled.dirty.intersects(
        boardstudio_application::DirtySlices::DOCUMENT
            | boardstudio_application::DirtySlices::DURABILITY
            | boardstudio_application::DirtySlices::SELECTION
            | boardstudio_application::DirtySlices::SCOPE
            | boardstudio_application::DirtySlices::CAMERA
    ));

    let generation = session
        .read_model()
        .gesture
        .as_ref()
        .expect("live gesture")
        .generation;
    let framed = session.gesture_frame(generation);
    assert_eq!(framed.result, Ok(()));
    assert_eq!(framed.dirty, boardstudio_application::DirtySlices::SCENE);
    assert!(framed.effects.is_empty());

    let stale_frame = session.gesture_frame(generation + 100);
    assert!(stale_frame.dirty.is_empty());
    assert!(stale_frame.effects.is_empty());

    // Cancelling clears the gesture view plus the live drag preview.
    let cancelled = session.gesture_cancel(1);
    assert_eq!(cancelled.result, Ok(()));
    assert_eq!(
        cancelled.dirty,
        boardstudio_application::DirtySlices::INTERACTION
            | boardstudio_application::DirtySlices::SCENE
    );

    // Ending a drag back at its start clears without committing.
    let begun = session.begin_gesture(GestureBegin {
        pointer_id: 1,
        target_ids: vec!["moving".into()],
        transaction_id: "drag-3".into(),
        start: positions(0.0),
        pitch: Vec2 { x: 19.0, y: 19.0 },
        snap_fraction: 0.0,
        geometry_snap: false,
        gap: None,
        pixels_per_world: None,
        alt: false,
    });
    assert_eq!(begun.result, Ok(true));
    let ended = session.gesture_end(1, positions(0.0), None, false);
    assert_eq!(
        ended.result,
        Ok(boardstudio_application::GestureEndOutcome::Unchanged)
    );
    assert_eq!(
        ended.dirty,
        boardstudio_application::DirtySlices::INTERACTION
    );
    assert_eq!(ended.effects, [Effect::ReleasePointer { pointer_id: 1 }]);
}
