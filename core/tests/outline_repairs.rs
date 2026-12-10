use crate::support::fixture::{self, outline_document as synthetic_document};
use crate::support::query;
use boardstudio_core::{CommittedScene, CoreEngine, EditOutcome, model::*};

fn open(document: ProjectDoc) -> SceneDelta {
    match CoreEngine::new().open(document) {
        Ok(CommittedScene { scene, .. }) => scene,
        reply => panic!("{reply:?}"),
    }
}

fn world_point(document: &ProjectDoc, control: &OutlineControlPoint) -> Vec2 {
    let Some(id) = &control.part_id else {
        return control.at;
    };
    let part = document.parts.iter().find(|part| &part.id == id).unwrap();
    let (sin, cos) = part.pose.rotation.to_radians().sin_cos();
    let x = if part.side == Side::Back {
        -control.at.x
    } else {
        control.at.x
    };
    Vec2 {
        x: part.pose.at.x + x * cos - control.at.y * sin,
        y: part.pose.at.y + x * sin + control.at.y * cos,
    }
}

fn gap_probe(document: &ProjectDoc, gap: &OutlineGap) -> Vec2 {
    let points: Vec<_> = gap
        .points
        .iter()
        .map(|control| world_point(document, control))
        .collect();
    let count = points.len() as f64;
    Vec2 {
        x: points.iter().map(|point| point.x).sum::<f64>() / count,
        y: points.iter().map(|point| point.y).sum::<f64>() / count,
    }
}

fn protected_gap_document() -> (ProjectDoc, Vec2, String) {
    let mut document = synthetic_document();
    // Two authored square courtyards with a 4 mm gap produce automatic bridge pockets,
    // independent of recesses in any shipped board.
    document
        .parts
        .iter_mut()
        .find(|part| part.id == "main/SW2")
        .expect("the second synthetic switch exists")
        .pose
        .at = Vec2 { x: 24.0, y: 0.0 };
    let OutlineFeature::PartEnvelope {
        part_ids,
        margin,
        settings,
        ..
    } = &mut document.outline[0]
    else {
        unreachable!("the synthetic outline is a part envelope")
    };
    *part_ids = vec!["main/SW1".into(), "main/SW2".into()];
    *margin = 1.0;
    settings.bridge_width = 10.0;
    document.boards[0].part_ids = vec!["main/SW1".into(), "main/SW2".into()];
    let result = open(document.clone());
    let gap = result.board_outline_scenes[0]
        .gaps
        .first()
        .expect("the synthetic component bridge exposes a candidate gap")
        .clone();
    let probe = gap_probe(&document, &gap);
    let source = gap
        .points
        .iter()
        .find_map(|point| point.part_id.clone())
        .expect("the selected concavity follows a component frame");
    if let OutlineFeature::PartEnvelope { settings, .. } = &mut document.outline[0] {
        settings.repair = Some(OutlineRepairSettings {
            keep_gaps: vec![ProtectedOutlineGap {
                id: gap.id,
                points: gap.points,
            }],
            ..Default::default()
        });
    }
    (document, probe, source)
}

#[test]
fn default_outline_uses_the_synthetic_component_envelopes() {
    let result = open(synthetic_document());
    assert!(!result.board_contours[0].contours.is_empty());
    // The fixture places a switch courtyard at the origin, so its centre belongs to the board.
    assert!(query::contains(
        &result.board_contours[0].contours,
        0.0,
        0.0
    ));
}

fn two_matrix_component_outline(second_x: f64, second_y: f64) -> ProjectDoc {
    let mut document = synthetic_document();
    document.outline.truncate(1);
    document.boards[0].outline_ids = vec!["board-envelope".into()];
    let second = document
        .parts
        .iter_mut()
        .find(|part| part.id == "matrix/matrix/r0c1")
        .unwrap();
    second.pose.at = Vec2 {
        x: second_x,
        y: second_y,
    };
    document.matrices[0].pitch.x = second_x;
    crate::support::session::builders::set_column_stagger(
        &mut document.matrices[0],
        vec![0.0, second_y],
    );
    if let OutlineFeature::PartEnvelope {
        part_ids,
        margin,
        settings,
        ..
    } = &mut document.outline[0]
    {
        *part_ids = vec!["matrix/matrix/r0c0".into(), "matrix/matrix/r0c1".into()];
        *margin = 0.0;
        settings.size = 0.0;
        settings.bridge_width = 20.0;
    }
    document.boards[0].part_ids = vec!["matrix/matrix/r0c0".into(), "matrix/matrix/r0c1".into()];
    document
}

#[test]
fn an_automatic_bridge_exposes_the_matrix_context_of_its_members() {
    let result = open(two_matrix_component_outline(24.0, 0.0));
    let bridge = result.board_outline_scenes[0]
        .bridges
        .iter()
        .find(|bridge| bridge.part_ids.contains(&"matrix/matrix/r0c0".into()))
        .expect("the authored component gap produces an automatic bridge");
    assert_eq!(
        bridge.part_ids,
        vec!["matrix/matrix/r0c0", "matrix/matrix/r0c1"]
    );
    assert_eq!(bridge.matrix_ids, vec!["matrix"]);
    assert!(!bridge.authored);
}

#[test]
fn a_shallow_matrix_stagger_fills_in_cohesive_mode_and_stays_stepped_in_stepped_mode() {
    let cohesive_doc = two_matrix_component_outline(19.0, 3.0);
    let cohesive = open(cohesive_doc.clone());
    assert!(
        cohesive.board_outline_scenes[0].bridges.is_empty(),
        "shallow steps are not converted into automatic bridges: {:?}",
        cohesive.board_outline_scenes[0].bridges
    );
    assert!(
        !cohesive.board_outline_scenes[0].gaps.is_empty(),
        "cohesive mode exposes the shallow stagger recess as an inspectable gap"
    );
    let cohesive_keeps_sharp_step = cohesive.board_contours[0]
        .contours
        .iter()
        .flat_map(|contour| &contour.points)
        .any(|point| (point.x - 9.0).abs() < 0.1 && (point.y - 8.0).abs() < 0.1);
    assert!(
        !cohesive_keeps_sharp_step,
        "cohesive default fills the 3 mm shallow stagger corner"
    );

    let mut stepped_doc = cohesive_doc;
    if let OutlineFeature::PartEnvelope { settings, .. } = &mut stepped_doc.outline[0] {
        settings.repair = Some(OutlineRepairSettings {
            style: OutlineCleanupStyle::Stepped,
            ..Default::default()
        });
    }
    let stepped = open(stepped_doc);
    assert!(
        stepped.board_outline_scenes[0].bridges.is_empty(),
        "stepped mode does not add automatic bridges: {:?}",
        stepped.board_outline_scenes[0].bridges
    );
    let retained_shallow_corner = stepped.board_contours[0]
        .contours
        .iter()
        .flat_map(|contour| &contour.points)
        .any(|point| (point.x - 9.0).abs() < 0.1 && (point.y - 8.0).abs() < 0.1);
    assert!(
        retained_shallow_corner,
        "stepped mode retains the 3 mm authored stagger shallow boundary corner"
    );
}

#[test]
fn cohesive_cleanup_fills_corner_to_edge_gap_from_rotated_part() {
    let mut document = two_matrix_component_outline(20.0, 4.0);
    document
        .parts
        .iter_mut()
        .find(|part| part.id == "matrix/matrix/r0c1")
        .unwrap()
        .pose
        .rotation = 25.0;

    let mut disabled_doc = document.clone();
    if let OutlineFeature::PartEnvelope { settings, .. } = &mut disabled_doc.outline[0] {
        settings.repair = Some(OutlineRepairSettings {
            enabled: false,
            ..Default::default()
        });
    }
    let raw = open(disabled_doc);
    let cohesive = open(document);

    assert_eq!(cohesive.board_contours[0].contours.len(), 1);
    assert!(
        !cohesive.board_outline_scenes[0].gaps.is_empty(),
        "rotated neighbour wedge is detected as a fillable gap"
    );
    // At least one detected gap centroid lies outside the raw outline and inside the cohesive outline.
    let filled_gap = cohesive.board_outline_scenes[0].gaps.iter().any(|gap| {
        let p = gap_probe(&raw_doc_with_rotation(), gap);
        !query::contains(&raw.board_contours[0].contours, p.x, p.y)
            && query::contains(&cohesive.board_contours[0].contours, p.x, p.y)
    });
    assert!(
        filled_gap,
        "cohesive cleanup fills the corner-to-edge wedge created by the rotated part"
    );
}

fn raw_doc_with_rotation() -> ProjectDoc {
    let mut document = two_matrix_component_outline(20.0, 4.0);
    document
        .parts
        .iter_mut()
        .find(|part| part.id == "matrix/matrix/r0c1")
        .unwrap()
        .pose
        .rotation = 25.0;
    document
}

#[test]
fn gap_join_round_and_bevel_produce_distinct_inside_corner_geometry() {
    let mut round_doc = two_matrix_component_outline(19.0, 6.0);
    if let OutlineFeature::PartEnvelope { settings, .. } = &mut round_doc.outline[0] {
        settings.repair = Some(OutlineRepairSettings {
            style: OutlineCleanupStyle::Cohesive,
            gap_join: OutlineGapJoin::Round,
            ..Default::default()
        });
    }
    let mut bevel_doc = round_doc.clone();
    if let OutlineFeature::PartEnvelope { settings, .. } = &mut bevel_doc.outline[0] {
        settings.repair = Some(OutlineRepairSettings {
            style: OutlineCleanupStyle::Cohesive,
            gap_join: OutlineGapJoin::Bevel,
            ..Default::default()
        });
    }
    let round = open(round_doc);
    let bevel = open(bevel_doc);
    assert_eq!(round.board_contours[0].contours.len(), 1);
    assert_eq!(bevel.board_contours[0].contours.len(), 1);
    let round_pts = round.board_contours[0].contours[0].points.len();
    let bevel_pts = bevel.board_contours[0].contours[0].points.len();
    assert!(
        round_pts > bevel_pts,
        "round gap join should tessellate curved fillets ({round_pts} pts) vs flat bevel ({bevel_pts} pts)"
    );
}

#[test]
fn repair_style_and_gap_join_edits_roundtrip_and_undo() {
    use boardstudio_core::outline_edit::{OutlineChange, OutlineEdit, OutlineEditTarget};

    let mut engine = CoreEngine::new();
    let doc = two_matrix_component_outline(19.0, 3.0);
    let board_id = doc.boards[0].id.clone();
    let Ok(CommittedScene { scene: initial, .. }) = engine.open(doc) else {
        panic!("open")
    };
    let Ok(EditOutcome::Committed(CommittedScene {
        scene: stepped,
        document: stepped_doc,
        ..
    })) = engine.apply_edit(EditCommand {
        base_revision: initial.revision,
        transaction_id: "style-stepped".into(),
        phase: EditPhase::Commit,
        target_ids: vec!["board-envelope".into()],
        operation: EditOperation::ApplyOutlineEdit {
            edit: Box::new(OutlineEdit {
                target: OutlineEditTarget::Board {
                    board_id: board_id.clone(),
                },
                change: OutlineChange::SetRepairStyle {
                    style: OutlineCleanupStyle::Stepped,
                },
                seed: 1,
                reviewed: None,
            }),
        },
    })
    else {
        panic!("set repair style")
    };
    assert_ne!(initial.board_contours, stepped.board_contours);
    if let OutlineFeature::PartEnvelope { settings, .. } = &stepped_doc.outline[0] {
        assert_eq!(
            settings.repair.as_ref().unwrap().style,
            OutlineCleanupStyle::Stepped
        );
    } else {
        panic!("expected part envelope");
    }

    let Ok(EditOutcome::Committed(CommittedScene {
        document: beveled_doc,
        ..
    })) = engine.apply_edit(EditCommand {
        base_revision: stepped.revision,
        transaction_id: "join-bevel".into(),
        phase: EditPhase::Commit,
        target_ids: vec!["board-envelope".into()],
        operation: EditOperation::ApplyOutlineEdit {
            edit: Box::new(OutlineEdit {
                target: OutlineEditTarget::Board { board_id },
                change: OutlineChange::SetRepairGapJoin {
                    gap_join: OutlineGapJoin::Bevel,
                },
                seed: 2,
                reviewed: None,
            }),
        },
    })
    else {
        panic!("set repair gap join")
    };
    if let OutlineFeature::PartEnvelope { settings, .. } = &beveled_doc.outline[0] {
        assert_eq!(
            settings.repair.as_ref().unwrap().gap_join,
            OutlineGapJoin::Bevel
        );
    } else {
        panic!("expected part envelope");
    }

    let Ok(CommittedScene { scene: undone1, .. }) = engine.undo() else {
        panic!("undo 1")
    };
    let Ok(CommittedScene { scene: undone2, .. }) = engine.undo() else {
        panic!("undo 2")
    };
    assert_eq!(undone1.board_contours, stepped.board_contours);
    assert_eq!(undone2.board_contours, initial.board_contours);
}

#[test]
fn a_kept_gap_follows_its_component_frame_when_the_board_moves() {
    let (mut document, probe, _) = protected_gap_document();
    let result = open(document.clone());
    assert!(!query::contains(
        &result.board_contours[0].contours,
        probe.x,
        probe.y
    ));

    for part in &mut document.parts {
        part.pose.at.x += 25.0;
    }
    for matrix in &mut document.matrices {
        matrix.origin.x += 25.0;
    }
    let moved = open(document);
    assert!(!query::contains(
        &moved.board_contours[0].contours,
        probe.x + 25.0,
        probe.y
    ));
}

#[test]
fn changing_a_recess_identity_keeps_its_original_protection_removable() {
    let (mut document, _, source) = protected_gap_document();
    let protected_id = match &document.outline[0] {
        OutlineFeature::PartEnvelope { settings, .. } => {
            settings.repair.as_ref().unwrap().keep_gaps[0].id.clone()
        }
        _ => unreachable!(),
    };
    let original = open(document.clone()).board_outline_scenes[0]
        .gaps
        .iter()
        .find(|gap| gap.id == protected_id)
        .unwrap()
        .clone();
    document
        .parts
        .iter_mut()
        .find(|part| part.id == source)
        .unwrap()
        .pose
        .at
        .y += 2.0;
    let after = open(document);
    let protected = after.board_outline_scenes[0]
        .gaps
        .iter()
        .find(|gap| gap.protected)
        .expect("the protected gap remains visible after its source moves");
    assert_ne!(protected.id, original.id);
    let value = serde_json::to_value(protected).unwrap();
    assert_eq!(value["protectedIds"], serde_json::json!([original.id]));
}

#[test]
fn removing_a_protected_gap_source_retains_last_valid_geometry() {
    let mut engine = CoreEngine::new();
    let (document, _, source) = protected_gap_document();
    let Ok(CommittedScene {
        scene: before,
        document,
        ..
    }) = engine.open(document)
    else {
        panic!("open")
    };
    assert!(
        document
            .board_outlines
            .first()
            .is_some_and(|state| state.generated_last_valid.is_some())
    );
    let reply = engine.apply_edit(EditCommand {
        base_revision: before.revision,
        transaction_id: "remove".into(),
        phase: EditPhase::Commit,
        target_ids: vec![source.clone()],
        operation: EditOperation::RemoveParts { ids: vec![source] },
    });
    let Ok(EditOutcome::Committed(CommittedScene {
        scene: after,
        document,
        ..
    })) = reply
    else {
        panic!("remove")
    };
    assert_eq!(before.board_contours, after.board_contours);
    assert!(!after.board_readiness[0].outline);
    assert!(
        after
            .findings
            .iter()
            .any(|finding| finding.id.contains(":keep-gap:"))
    );
    assert!(!after.finding_markers.is_empty());
    let reopened = open(document);
    assert_eq!(after.board_contours, reopened.board_contours);
    assert!(!reopened.board_readiness[0].outline);
}

#[test]
fn an_authored_cutout_subtracts_material_at_its_declared_centre() {
    let mut document = synthetic_document();
    document.outline.push(fixture::rect(
        "synthetic-cutout",
        0.0,
        0.0,
        2.0,
        2.0,
        Operation::Subtract,
    ));
    document.boards[0]
        .outline_ids
        .push("synthetic-cutout".into());
    let result = open(document);
    assert!(!query::contains(
        &result.board_contours[0].contours,
        0.0,
        0.0
    ));
}

#[test]
fn bevel_and_round_gap_repairs_eliminate_micro_slivers_at_corner_joins() {
    for gap_join in [OutlineGapJoin::Round, OutlineGapJoin::Bevel] {
        let mut document = two_matrix_component_outline(19.0, 5.0);
        if let OutlineFeature::PartEnvelope { settings, .. } = &mut document.outline[0] {
            settings.repair = Some(OutlineRepairSettings {
                style: OutlineCleanupStyle::Cohesive,
                gap_join,
                ..Default::default()
            });
        }
        let result = open(document);
        let pts = &result.board_outline_scenes[0].source_contours[0].points;
        assert!(pts.len() >= 4);
        for index in 0..pts.len() {
            let a = pts[index];
            let b = pts[(index + 1) % pts.len()];
            let edge = (b.x - a.x).hypot(b.y - a.y);
            assert!(
                edge >= 0.08,
                "gap join {gap_join:?} should not emit micro-sliver edge ({edge:.4} mm between {a:?} and {b:?})"
            );
        }
    }
}
