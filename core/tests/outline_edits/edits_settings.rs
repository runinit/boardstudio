use super::*;

/// Case 1: named settings, connection and gap changes cross the typed operation and
/// report precise owners instead of a replacement document.
#[test]
fn named_settings_connection_and_gap_edits_report_precise_owners() {
    let (mut engine, opened) = open((14.0, 0.0));
    // Generated settings change: the board and the generated feature it changed.
    let changed = edit(
        &mut engine,
        opened.revision,
        board_op(
            "board",
            serde_json::json!({ "set-margin": { "margin": 2.5 } }),
            7,
        ),
    );
    assert_eq!(changed.changed_ids, vec!["board", "gen"]);
    assert_eq!(document(&mut engine).outline[0].part_envelope_margin(), 2.5);

    // A connection is Core-allocated from the seed and reports its own identity.
    let changed = edit(
        &mut engine,
        changed.revision,
        board_op(
            "board",
            serde_json::json!({ "add-connection": { "connection": connection("outline-connection-9", 3.0) } }),
            9,
        ),
    );
    assert_eq!(
        changed.changed_ids,
        vec!["board", "gen", "outline-connection-9"]
    );
    let accepted = document(&mut engine);
    assert_eq!(
        accepted.outline[0].connections()[0].id,
        "outline-connection-9"
    );
    assert_eq!(accepted.outline[0].connections()[0].width, 3.0);

    // An authored protected gap reports its own identity and is removable.
    let changed = edit(
        &mut engine,
        changed.revision,
        board_op(
            "board",
            serde_json::json!({ "set-protected-gap": { "gap_id": "gap-1", "points": [
                { "at": { "x": -6.0, "y": -6.0 } },
                { "at": { "x": 6.0, "y": -6.0 } },
                { "at": { "x": 6.0, "y": 6.0 } }
            ] } }),
            11,
        ),
    );
    assert_eq!(changed.changed_ids, vec!["board", "gap-1", "gen"]);
    let accepted = document(&mut engine);
    assert!(
        accepted.outline[0]
            .keep_gap_ids()
            .contains(&"gap-1".to_owned())
    );

    let removed = edit(
        &mut engine,
        changed.revision,
        board_op(
            "board",
            serde_json::json!({ "remove-protected-gap": { "gap_id": "gap-1" } }),
            12,
        ),
    );
    assert_eq!(removed.changed_ids, vec!["board", "gap-1", "gen"]);
    assert!(document(&mut engine).outline[0].keep_gap_ids().is_empty());
}

/// Case 3: equal values settle without a revision step and a no-op keeps redo intact.
#[test]
fn equal_values_settle_unchanged_and_preserve_redo() {
    let (mut engine, opened) = open((14.0, 0.0));
    let committed = edit(
        &mut engine,
        opened.revision,
        board_op(
            "board",
            serde_json::json!({ "set-margin": { "margin": 2.5 } }),
            7,
        ),
    );
    let undone = undo(&mut engine);
    assert_ne!(committed.revision, undone.revision);
    // Generated is already active: this typed activation changes nothing.
    let unchanged = edit(
        &mut engine,
        undone.revision,
        board_op("board", serde_json::json!("activate"), 7),
    );
    assert!(unchanged.changed_ids.is_empty());
    assert_eq!(unchanged.revision, undone.revision, "no revision step");
    let restored = redo(&mut engine);
    assert_eq!(restored.revision, undone.revision + 1);
    assert_eq!(document(&mut engine).outline[0].part_envelope_margin(), 2.5);

    // An equal settings value is also Unchanged, through the shared evaluation rule.
    let accepted = document(&mut engine);
    let disposition = evaluate(
        &accepted,
        &OutlineEdit {
            target: OutlineEditTarget::Board {
                board_id: "board".into(),
            },
            change: OutlineChange::SetMargin { margin: 2.5 },
            seed: 7,
            reviewed: None,
        },
    )
    .unwrap();
    assert_eq!(disposition, OutlineEditDisposition::Unchanged);
}

/// Case 3: malformed submitted geometry fails with a Core error and changes nothing.
#[test]
fn malformed_polygon_fails_without_mutation() {
    let (mut engine, opened) = open((14.0, 0.0));
    let before = snapshot_value(&mut engine);
    let failed = reply(
        &mut engine,
        opened.revision,
        board_op(
            "board",
            serde_json::json!({ "add-feature": { "feature": {
                "kind": "polygon", "id": "drawn",
                "points": [
                    { "x": 0.0, "y": 0.0 }, { "x": 10.0, "y": 0.0 }
                ],
                "operation": "add"
            } } }),
            5,
        ),
    );
    let Err(message) = failed else {
        panic!("malformed geometry must fail");
    };
    assert!(message.contains("three finite points"), "{message}");
    assert_eq!(document(&mut engine).revision, opened.revision);
    let after = snapshot_value(&mut engine);
    assert_eq!(before, after, "a malformed edit changes nothing");
}

/// Case 5: new identities avoid persisted collisions, and a removed identity can never
/// redirect a pending edit at its replacement.
#[test]
fn new_ids_avoid_collisions_and_removed_ids_never_redirect() {
    let (mut engine, opened) = open((14.0, 0.0));
    let created = create_refined(&mut engine, opened.revision);
    // The requested id already names the version's own envelope feature: Core allocates.
    let added = edit(
        &mut engine,
        created.revision,
        version_op(
            "refined",
            serde_json::json!({ "add-feature": { "feature": {
                "kind": "polygon", "id": ENVELOPE,
                "points": [
                    { "x": 40.0, "y": 40.0 }, { "x": 50.0, "y": 40.0 },
                    { "x": 50.0, "y": 50.0 }, { "x": 40.0, "y": 50.0 }
                ],
                "operation": "add"
            } } }),
            11,
        ),
    );
    assert_eq!(
        added.changed_ids,
        vec!["board", "outline-feature-11", "refined"]
    );
    let accepted = document(&mut engine);
    let version = version_of(&accepted, "refined").unwrap();
    assert!(
        version
            .geometry
            .features
            .iter()
            .any(|feature| feature.id() == "outline-feature-11"),
        "the collision was allocated a free identity"
    );

    // A queued edit for the removed version is never redirected at its replacement.
    edit(
        &mut engine,
        added.revision,
        board_op(
            "board",
            serde_json::json!({ "copy": { "version_id": "copy", "name": "Copy" } }),
            20,
        ),
    );
    let accepted = document(&mut engine);
    let pending = OutlineEdit {
        target: OutlineEditTarget::Version {
            board_id: "board".into(),
            version_id: "copy".into(),
        },
        change: OutlineChange::SetBridgeWidth { bridge_width: 4.0 },
        seed: 21,
        reviewed: None,
    };
    let before = serde_json::to_value(&accepted).unwrap();
    assert_eq!(
        evaluate(&accepted, &pending).unwrap(),
        OutlineEditDisposition::Changed
    );
    let deleted = edit(
        &mut engine,
        accepted.revision,
        version_op("copy", serde_json::json!("delete"), 22),
    );
    let after = document(&mut engine);
    let refined_before = serde_json::to_value(version_of(&accepted, "refined").unwrap()).unwrap();
    let refined_after = serde_json::to_value(version_of(&after, "refined").unwrap()).unwrap();
    assert_eq!(
        refined_before, refined_after,
        "removing another version changes no other version"
    );
    assert!(
        after
            .board_outlines
            .iter()
            .find(|state| state.board_id == "board")
            .unwrap()
            .retired_version_ids
            .contains(&"copy".to_owned())
    );
    assert_eq!(
        evaluate(&after, &pending).unwrap(),
        OutlineEditDisposition::Retire
    );
    // Recreating the removed identity is refused, so nothing can redirect the intent.
    let refused = reply(
        &mut engine,
        deleted.revision,
        board_op(
            "board",
            serde_json::json!({ "copy": { "version_id": "copy", "name": "Copy again" } }),
            23,
        ),
    );
    let Err(message) = refused else {
        panic!("a retired identity must stay reserved");
    };
    assert!(message.contains("stays reserved"), "{message}");
    let _ = before;
}

/// Case 4: a reviewed generated-shape edit retires when the relevant source geometry
/// changed, while unrelated metadata or another board's edit does not.
#[test]
fn a_relevant_generated_shape_change_retires_a_reviewed_edit() {
    let (mut engine, opened) = open((14.0, 0.0));
    let scene = scene(engine.snapshot());
    let reviewed = source_contours_of(&scene);
    let pending = OutlineEdit {
        target: OutlineEditTarget::Board {
            board_id: "board".into(),
        },
        change: OutlineChange::EditGeneratedPerimeter {
            contour: 0,
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 5.0, y: 0.0 },
                Vec2 { x: 5.0, y: 5.0 },
            ],
        },
        seed: 30,
        reviewed: Some(reviewed),
    };
    let accepted = document(&mut engine);
    assert_eq!(
        evaluate(&accepted, &pending).unwrap(),
        OutlineEditDisposition::Changed
    );

    // Unrelated metadata on another board does not retire it.
    let unrelated = edit(
        &mut engine,
        opened.revision,
        board_op(
            "spare",
            serde_json::json!({ "set-margin": { "margin": 4.0 } }),
            31,
        ),
    );
    let accepted = document(&mut engine);
    assert_eq!(
        evaluate(&accepted, &pending).unwrap(),
        OutlineEditDisposition::Changed
    );

    // A relevant component move changes the reviewed generated shape.
    raw_edit(
        &mut engine,
        unrelated.revision,
        EditOperation::MoveParts {
            positions: vec![Position {
                id: "b".into(),
                at: Vec2 { x: 20.0, y: 0.0 },
            }],
        },
    );
    let accepted = document(&mut engine);
    assert_eq!(
        evaluate(&accepted, &pending).unwrap(),
        OutlineEditDisposition::Retire
    );
}

/// Case 2: copy/edit/activate of the generated perimeter is one accepted edit and one
/// Undo step.
#[test]
fn copy_edit_and_activate_is_one_operation_one_undo() {
    let (mut engine, opened) = open((14.0, 0.0));
    let committed = edit(
        &mut engine,
        opened.revision,
        board_op(
            "board",
            serde_json::json!({ "edit-generated-perimeter": { "contour": 0, "points": [
                { "x": -10.0, "y": -10.0 }, { "x": 30.0, "y": -10.0 },
                { "x": 30.0, "y": 10.0 }, { "x": -10.0, "y": 10.0 }
            ] } }),
            5,
        ),
    );
    assert_eq!(committed.revision, opened.revision + 1);
    assert_eq!(committed.changed_ids, vec!["board", "outline-version-5"]);
    let accepted = document(&mut engine);
    let state = &accepted.board_outlines[0];
    assert_eq!(
        state.active_version_id.as_deref(),
        Some("outline-version-5")
    );
    let version = version_of(&accepted, "outline-version-5").unwrap();
    assert!(version.ownership.is_fixed());
    assert_eq!(
        bounds(&[Contour::from_feature(&version.geometry.features[0])]).0,
        -10.0
    );

    let undone = undo(&mut engine);
    assert!(
        document(&mut engine)
            .board_outlines
            .iter()
            .all(|state| state.versions.is_empty()),
        "one Undo removes the created version"
    );
    let redone = redo(&mut engine);
    assert_eq!(redone.revision, undone.revision + 1);
    assert_eq!(
        document(&mut engine).board_outlines[0]
            .active_version_id
            .as_deref(),
        Some("outline-version-5")
    );
    assert_eq!(redone.board_contours, committed.board_contours);
}

/// Case 2: creating a linked refinement and selecting it Undo atomically; Freeze retains
/// the link and produces a fixed selected copy.
#[test]
fn linked_refinement_creation_and_freeze_are_atomic() {
    let (mut engine, opened) = open((14.0, 0.0));
    let created = create_refined(&mut engine, opened.revision);
    assert_eq!(created.changed_ids, vec!["board", "refined"]);
    let accepted = document(&mut engine);
    let state = &accepted.board_outlines[0];
    assert_eq!(state.active_version_id.as_deref(), Some("refined"));
    let linked = version_of(&accepted, "refined").unwrap();
    assert!(!linked.ownership.is_fixed(), "the refinement stays linked");
    let linked_before = board_bounds(&created, "board");

    // The link follows its source.
    let moved = raw_edit(
        &mut engine,
        created.revision,
        EditOperation::MoveParts {
            positions: vec![Position {
                id: "b".into(),
                at: Vec2 { x: 22.0, y: 0.0 },
            }],
        },
    );
    let linked_after = board_bounds(&moved, "board");
    assert!(
        linked_after.2 > linked_before.2,
        "the refinement follows the moved source"
    );

    // Freeze copies the current resolved projection and retains the linked version.
    let frozen = edit(
        &mut engine,
        moved.revision,
        version_op(
            "refined",
            serde_json::json!({ "freeze": { "name": "Frozen" } }),
            6,
        ),
    );
    assert_eq!(frozen.changed_ids, vec!["board", "outline-version-6"]);
    let accepted = document(&mut engine);
    let state = &accepted.board_outlines[0];
    assert_eq!(
        state.active_version_id.as_deref(),
        Some("outline-version-6")
    );
    let linked = version_of(&accepted, "refined").unwrap();
    assert!(
        !linked.ownership.is_fixed(),
        "freeze retains the linked refinement"
    );
    let fixed = version_of(&accepted, "outline-version-6").unwrap();
    assert!(fixed.ownership.is_fixed());
    let fixed_before = serde_json::to_value(&fixed.geometry).unwrap();

    // Moving the source again reshapes the linked refinement, not the frozen copy.
    raw_edit(
        &mut engine,
        frozen.revision,
        EditOperation::MoveParts {
            positions: vec![Position {
                id: "b".into(),
                at: Vec2 { x: 14.0, y: 0.0 },
            }],
        },
    );
    let accepted = document(&mut engine);
    let fixed = version_of(&accepted, "outline-version-6").unwrap();
    assert_eq!(
        serde_json::to_value(&fixed.geometry).unwrap(),
        fixed_before,
        "the fixed edited copy keeps its geometry"
    );

    let _undone = undo(&mut engine);
}

/// Case 6: geometry-affecting edits refresh contours while metadata-only naming does
/// not, and Undo/Redo returns ownership and geometry exactly.
#[test]
fn geometry_edits_refresh_contours_and_undo_restores_exactly() {
    let (mut engine, opened) = open((14.0, 0.0));
    let created = create_refined(&mut engine, opened.revision);
    let before_document = snapshot_value(&mut engine);
    let before_contours = board_bounds(&created, "board");

    let renamed = edit(
        &mut engine,
        created.revision,
        version_op(
            "refined",
            serde_json::json!({ "rename": { "name": "Renamed" } }),
            4,
        ),
    );
    assert_eq!(renamed.changed_ids, vec!["board", "refined"]);
    assert_eq!(
        renamed.board_contours, created.board_contours,
        "naming preserves the geometry cache"
    );
    let renamed_document = snapshot_value(&mut engine);
    assert_eq!(
        renamed_document["boardOutlines"][0]["versions"][0]["geometry"],
        before_document["boardOutlines"][0]["versions"][0]["geometry"],
        "naming changes no geometry"
    );

    let grown = edit(
        &mut engine,
        renamed.revision,
        version_op(
            "refined",
            serde_json::json!({ "set-margin": { "margin": 5.0 } }),
            4,
        ),
    );
    assert_ne!(
        grown.board_contours, created.board_contours,
        "a geometry edit refreshes contours"
    );
    assert!(
        board_bounds(&grown, "board").0 < before_contours.0,
        "the larger margin grows the resolved boundary"
    );
    let grown_document = snapshot_value(&mut engine);

    undo(&mut engine);
    let after_first_undo = snapshot_value(&mut engine);
    assert_eq!(
        after_first_undo["boardOutlines"], renamed_document["boardOutlines"],
        "one Undo returns the accepted geometry"
    );
    undo(&mut engine);
    let after_second_undo = snapshot_value(&mut engine);
    assert_eq!(
        after_second_undo["boardOutlines"], before_document["boardOutlines"],
        "Undo returns ownership and geometry exactly"
    );
    let redone = redo(&mut engine);
    assert_eq!(redone.board_contours, created.board_contours);
    let redone_document = snapshot_value(&mut engine);
    assert_eq!(
        redone_document["boardOutlines"][0]["versions"][0]["geometry"],
        renamed_document["boardOutlines"][0]["versions"][0]["geometry"],
        "Redo returns the accepted geometry"
    );
    let redone_again = redo(&mut engine);
    assert_eq!(redone_again.board_contours, grown.board_contours);
    assert_eq!(
        snapshot_value(&mut engine)["boardOutlines"][0]["versions"][0]["geometry"],
        grown_document["boardOutlines"][0]["versions"][0]["geometry"],
        "Redo returns the edited geometry"
    );
}
