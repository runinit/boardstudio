use super::*;
use boardstudio_web_runtime::test_support::TestDoc;

fn switch() -> PartDefinition {
    TestDoc::new("d")
        .switch_definition()
        .build()
        .definitions
        .remove(0)
}

fn document() -> ProjectDoc {
    TestDoc::new("d")
        .board("board", &["a"])
        .part("a", 0.0, 0.0)
        .build()
}

#[test]
fn only_controller_definitions_build_a_pending_controller() {
    let at = Vec2 { x: 1.0, y: 2.0 };
    assert!(controller_part(switch(), "p".into(), "P".into(), at).is_none());
    let mut controller = switch();
    controller.kind = PartKind::Controller;
    let pending = controller_part(controller, "p".into(), "P".into(), at).unwrap();
    assert_eq!((pending.part.pose.at, pending.part.side), (at, Side::Front));
    assert!(pending.part.anchor.is_none(), "drops start detached");
}

#[test]
fn dragging_a_pending_part_moves_the_part_and_its_marker_together() {
    let mut pending = component_part(switch(), "p".into(), "P".into(), Vec2::default());
    update_pending_part(&mut pending, Vec2 { x: 5.0, y: -3.0 });
    assert_eq!(
        (pending.at, pending.part.pose.at),
        (Vec2 { x: 5.0, y: -3.0 }, Vec2 { x: 5.0, y: -3.0 })
    );
    let centre = canvas_world_center(0.0, 10.0, -4.0, 4.0, Vec2 { x: 1.0, y: 2.0 });
    assert_eq!(centre, Vec2 { x: 6.0, y: 2.0 });
    assert!(pointer_release_commits(0));
    assert!(!pointer_release_commits(2));
}

#[test]
fn a_conflicting_source_definition_is_renamed_to_a_stable_module_scoped_id() {
    let source = switch();
    let mut accepted = TestDoc::new("d").build();
    assert_eq!(
        placement_source_definition(&accepted, "mod", source.clone()),
        source
    );
    // A different definition already owns the id: the source moves to a module-scoped id.
    let mut taken = source.clone();
    taken.name = "Other".into();
    accepted.definitions.push(taken);
    let renamed = placement_source_definition(&accepted, "mod", source.clone());
    assert_ne!(renamed.id, source.id);
    assert!(renamed.id.starts_with("module-source/3/mod:"));
    // Re-planning against a document that already holds the renamed copy reuses it;
    // a different occupant of that id forces the next suffix.
    accepted.definitions.push(renamed.clone());
    assert_eq!(
        placement_source_definition(&accepted, "mod", source.clone()),
        renamed
    );
    accepted.definitions.last_mut().unwrap().name = "Squatter".into();
    let next = placement_source_definition(&accepted, "mod", source);
    assert_eq!(next.id, format!("{}/1", renamed.id));
}

#[test]
fn snapping_uses_the_pitch_times_fraction_or_an_absolute_step() {
    let at = Vec2 { x: 10.0, y: 4.0 };
    assert_eq!(grid_snap_point(at, 0.0, None), at);
    let pitch = Some(Vec2 { x: 10.0, y: 5.0 });
    assert_eq!(grid_snap_point(at, 1.0, pitch), Vec2 { x: 10.0, y: 5.0 });
    assert_eq!(
        grid_snap_point(Vec2 { x: 7.0, y: 7.4 }, 0.5, pitch),
        Vec2 { x: 5.0, y: 7.5 }
    );
    // A negative fraction is an absolute millimetre step.
    assert_eq!(
        grid_snap_point(Vec2 { x: 3.2, y: 4.9 }, -2.0, pitch),
        Vec2 { x: 4.0, y: 4.0 }
    );
    let non_finite = grid_snap_point(Vec2 { x: 3.0, y: 3.0 }, f64::NAN, pitch);
    assert_eq!(non_finite, Vec2 { x: 2.5, y: 2.5 });
    assert_eq!(snap_pitch(None), Vec2 { x: 19.05, y: 19.05 });
}

#[test]
fn a_pending_definition_is_added_to_the_snap_document_once() {
    let base = document();
    let definition = switch();
    let with = document_with_pending_definition(&base, &definition);
    assert_eq!(with.definitions.len(), base.definitions.len());
    let mut new_definition = definition;
    new_definition.id = "fresh".into();
    let added = document_with_pending_definition(&base, &new_definition);
    assert_eq!(added.definitions.len(), base.definitions.len() + 1);
}

#[test]
fn placement_is_refused_for_incomplete_duplicate_or_missing_targets() {
    let accepted = document();
    let definition = accepted.definitions[0].clone();
    let part = |id: &str, reference: &str| {
        component_part(
            definition.clone(),
            id.into(),
            reference.into(),
            Vec2::default(),
        )
        .part
    };
    let err = |board: &str, definition: &PartDefinition, part: &Part, layout: Option<&str>| {
        placement_operation(&accepted, board, definition, part, layout).unwrap_err()
    };
    assert!(err("board", &definition, &part("", "R1"), None).contains("incomplete"));
    assert!(err("board", &definition, &part("a", "R1"), None).contains("identity"));
    assert!(err("nowhere", &definition, &part("n", "R1"), None).contains("board"));
    let used_reference = accepted.parts[0].reference.clone();
    assert!(err("board", &definition, &part("n", &used_reference), None).contains("reference"));
    let mut changed = definition.clone();
    changed.name = "Edited".into();
    assert!(err("board", &changed, &part("n", "R9"), None).contains("changed"));
    assert!(
        err(
            "board",
            &definition,
            &part("n", "R9"),
            Some("missing-layout")
        )
        .contains("layout")
    );

    let operation =
        placement_operation(&accepted, "board", &definition, &part("n", "R9"), None).unwrap();
    let EditOperation::ReplaceDocument { document } = operation else {
        panic!("placement proposes a document replacement");
    };
    assert!(document.parts.iter().any(|p| p.id == "n"));
    assert!(document.boards[0].part_ids.contains(&"n".to_owned()));
}
