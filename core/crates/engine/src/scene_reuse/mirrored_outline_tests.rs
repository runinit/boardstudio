use super::*;
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
};
use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair, mirrored_part_id};
use boardstudio_model::outline_edit::{OutlineChange, OutlineEdit, OutlineEditTarget};

fn fixture() -> ProjectDoc {
    let mut doc: ProjectDoc = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/synthetic-outline.json"
    ))
    .unwrap();
    doc.format_version = document_format::CURRENT_VERSION;
    doc.matrices.clear();
    doc.layouts.clear();
    let ids = ["main/SW1".to_owned(), "main/SW2".to_owned()];
    doc.parts.retain(|part| ids.contains(&part.id));
    doc.parts[1].pose.at = Vec2 { x: 24.0, y: 0.0 };
    doc.boards[0].part_ids = ids.to_vec();
    let OutlineFeature::PartEnvelope {
        part_ids,
        margin,
        settings,
        ..
    } = &mut doc.outline[0]
    else {
        panic!("expected envelope");
    };
    *part_ids = ids.to_vec();
    *margin = 1.0;
    settings.bridge_width = 10.0;
    doc.boards.push(Board {
        id: "other".into(),
        name: "Other".into(),
        outline_ids: vec![],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    doc.mirrored_pairs.push(MirroredPair {
        id: "pair".into(),
        source: MirrorDestination::SecondBoard("main".into()),
        destination: MirrorDestination::SecondBoard("other".into()),
        mapping: Pose2 {
            at: Vec2 { x: 160.0, y: 23.0 },
            rotation: 19.0,
        },
        overrides: vec![],
    });
    doc.mechanical = Some(mechanical::edit::default_configuration(&doc, "main").unwrap());
    doc
}

fn wall(value: f64, mounting_hole: Option<Box<PartDefinition>>) -> EditOperation {
    EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: MechanicalTarget::Board {
                board_id: "main".into(),
            },
            change: MechanicalChange::SetDimension {
                field: MechanicalDimension::WallThickness,
                value,
            },
            mounting_hole,
        }),
    }
}

fn command(revision: u64, operation: EditOperation) -> EditCommand {
    EditCommand {
        base_revision: revision,
        transaction_id: "mirrored-outline-test".into(),
        phase: EditPhase::Commit,
        target_ids: vec![],
        operation,
    }
}

fn assert_same(a: &CommittedScene, b: &CommittedScene) {
    assert_eq!(a.scene, b.scene);
    assert_eq!(a.document, b.document);
    assert_eq!(
        serde_json::to_vec(&(&a.scene, &a.document)).unwrap(),
        serde_json::to_vec(&(&b.scene, &b.document)).unwrap(),
    );
}

fn independent_open(doc: &ProjectDoc) -> (CoreEngine, CoreEngine, CommittedScene) {
    let mut warm = CoreEngine::new();
    let mut full = CoreEngine::new();
    full.erosion_cache.get_mut().unwrap().disabled = true;
    let opened = warm.open(doc.clone()).unwrap();
    assert_same(&opened, &full.open(doc.clone()).unwrap());
    (warm, full, opened)
}

fn compare_commit(
    warm: &mut CoreEngine,
    full: &mut CoreEngine,
    cmd: EditCommand,
) -> CommittedScene {
    let actual = warm.commit_edit(cmd.clone()).unwrap();
    let EditOutcome::Committed(expected) = full.apply_edit_inner(cmd, false).unwrap() else {
        panic!("expected forced full commit");
    };
    assert_same(&actual, &expected);
    actual
}

fn guard(engine: &CoreEngine, cmd: &EditCommand) -> bool {
    let (mut draft, mut changed, _) = engine.settle_edit_draft(&cmd.operation, false).unwrap();
    if !layout::adapt_spacing(&mut draft, &engine.document)
        .unwrap()
        .is_empty()
    {
        layout::resolve(&mut draft).unwrap();
    }
    let settled = engine.project_settled_draft(&draft, &mut changed).unwrap();
    can_reuse_mirrored_outline(cmd, engine.resolved.geometry(), settled.geometry())
}

#[test]
fn mirrored_wall_commit_matches_forced_full_scene_and_history() {
    let (mut warm, mut full, opened) = independent_open(&fixture());
    let rev = opened.document.revision;
    let same = command(
        rev,
        wall(
            opened.document.mechanical.as_ref().unwrap().wall_thickness,
            None,
        ),
    );
    let repeated = compare_commit(&mut warm, &mut full, same);
    assert_eq!(repeated.document.revision, rev);
    assert!(warm.undo().is_err());

    let cmd = command(rev, wall(2.6, None));
    assert!(guard(&warm, &cmd));
    let mut preview = cmd.clone();
    preview.phase = EditPhase::Preview;
    assert!(!guard(&warm, &preview));
    let accepted = warm.resolved.geometry();
    let mut changed = accepted.clone();
    changed.parts[0].pose.at.x = -0.0;
    assert_eq!(accepted.parts[0].pose.at.x.to_bits(), 0.0f64.to_bits());
    assert_eq!(accepted.parts, changed.parts);
    assert!(!can_reuse_mirrored_outline(&cmd, accepted, &changed));

    let projections = warm.full_scene_projections.get();
    let erosion_hits = warm.erosion_cache.get_mut().unwrap().hits;
    let after = compare_commit(&mut warm, &mut full, cmd);
    assert_eq!(warm.full_scene_projections.get(), projections + 1);
    assert_eq!(warm.erosion_cache.get_mut().unwrap().hits - erosion_hits, 2);
    assert!(warm.reusable_scene.is_some());
    assert_eq!(after.document.revision, rev + 1);
    assert_eq!(after.scene.contours, opened.scene.contours);
    assert_eq!(
        after.scene.board_outline_scenes,
        opened.scene.board_outline_scenes
    );
    assert_same(&warm.snapshot().unwrap(), &full.snapshot().unwrap());
    assert_same(&warm.undo().unwrap(), &full.undo().unwrap());
    assert!(warm.undo().is_err());
    assert_same(&warm.redo().unwrap(), &full.redo().unwrap());
    assert!(warm.redo().is_err());
}

#[test]
fn mirrored_companion_placement_recomposes_even_without_outline_classification() {
    let doc = fixture();
    let mirror_id = mirrored_part_id(&doc, &doc.mirrored_pairs[0], "main/SW2");
    let (mut warm, mut full, opened) = independent_open(&doc);
    let pose = &opened
        .scene
        .transforms
        .iter()
        .find(|part| part.id == mirror_id)
        .unwrap()
        .pose;
    let operation = EditOperation::SetCompanionPlacement {
        pair_id: "pair".into(),
        targets: vec![CompanionPlacementTarget::Item {
            item_kind: MirroredItemKind::Part,
            mirror_id,
        }],
        mode: MirroredCompanionMode::LiteralMirrorWithTweak,
        tweak: Some(MirroredCompanionTweak {
            x: pose.at.x + 5.0,
            y: pose.at.y + 4.0,
            rotation: pose.rotation + 15.0,
        }),
    };
    assert!(!affects_outline(&operation));
    let after = compare_commit(
        &mut warm,
        &mut full,
        command(opened.document.revision, operation),
    );
    assert_ne!(after.scene.contours, opened.scene.contours);
    assert_ne!(
        after.scene.board_contours[1],
        opened.scene.board_contours[1]
    );
}

#[test]
fn mirrored_wall_with_new_closure_geometry_recomposes() {
    let mut doc = fixture();
    // Space the two switches far enough apart that DFM-sized automatic closure
    // bosses fit between their courtyards on the centered pill outline.
    doc.parts[1].pose.at.x = 28.0;
    check_mirrored_closure_projection(doc, true);
}

#[test]
fn mirrored_wall_with_outboard_closures_projects_no_pcb_holes() {
    // The tighter original spacing places suggested closures outside the PCB.
    check_mirrored_closure_projection(fixture(), false);
}

fn check_mirrored_closure_projection(mut doc: ProjectDoc, projects_holes: bool) {
    let config = doc.mechanical.as_mut().unwrap();
    config.closure_mounts = None;
    config.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::default(),
        middle_frame: false,
    };
    let hole = generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|definition| definition.id == "generator:ceoloide/mounting_hole_npth")
        .unwrap();
    let (mut warm, mut full, opened) = independent_open(&doc);
    let cmd = command(opened.document.revision, wall(2.6, Some(Box::new(hole))));
    assert_eq!(guard(&warm, &cmd), !projects_holes);
    let after = compare_commit(&mut warm, &mut full, cmd);
    let mechanical = after.document.mechanical.as_ref().unwrap();
    assert_eq!(mechanical.wall_thickness, 2.6);
    assert!(
        mechanical
            .closure_mounts
            .as_ref()
            .is_some_and(|mounts| !mounts.is_empty())
    );
    assert_eq!(
        after
            .document
            .parts
            .iter()
            .any(|part| part.id.starts_with("case-closure/")),
        projects_holes
    );
    if projects_holes {
        assert!(after.document.definitions.len() > opened.document.definitions.len());
    } else {
        assert_eq!(
            after.document.definitions.len(),
            opened.document.definitions.len()
        );
    }
}

#[test]
fn mirrored_wall_preserves_protected_and_linked_outline_recovery() {
    let mut doc = fixture();
    let opened = CoreEngine::new().open(doc.clone()).unwrap();
    let gap = &opened.scene.board_outline_scenes[0].gaps[0];
    let mut points: Vec<_> = gap
        .points
        .iter()
        .map(|point| OutlineControlPoint {
            at: outline_controls::point(&opened.document, point).unwrap(),
            part_id: None,
        })
        .collect();
    let collapse_at = Vec2 {
        x: points[1].at.x - points[0].at.x,
        y: points[1].at.y - points[0].at.y,
    };
    points[0].part_id = Some("main/SW1".into());
    let OutlineFeature::PartEnvelope { settings, .. } = &mut doc.outline[0] else {
        panic!("expected envelope");
    };
    settings.repair = Some(OutlineRepairSettings {
        keep_gaps: vec![ProtectedOutlineGap {
            id: gap.id.clone(),
            points,
        }],
        ..Default::default()
    });
    // The first open has no recovery record yet. Its protected recipe alone
    // must exclude reuse, even before publication writes a saved snapshot.
    assert!(doc.board_outlines.is_empty());
    assert!(!can_reuse_mirrored_outline(
        &command(0, wall(2.6, None)),
        &doc,
        &doc
    ));
    let mut builder = CoreEngine::new();
    let generated = builder.open(doc).unwrap();
    let mut linked = builder
        .commit_edit(command(
            generated.document.revision,
            EditOperation::ApplyOutlineEdit {
                edit: Box::new(OutlineEdit {
                    target: OutlineEditTarget::Board {
                        board_id: "main".into(),
                    },
                    change: OutlineChange::CreateLinkedRefinement {
                        version_id: "linked".into(),
                        name: "Linked".into(),
                    },
                    seed: 11,
                    reviewed: None,
                }),
            },
        ))
        .unwrap();
    // A saved linked recipe predating the gap still has a valid fallback.
    let OutlineFeature::PartEnvelope { settings, .. } = &mut linked.document.board_outlines[0]
        .versions[0]
        .geometry
        .features[0]
    else {
        panic!("expected saved envelope");
    };
    settings.repair.as_mut().unwrap().keep_gaps.clear();

    for (doc, linked) in [(generated.document, false), (linked.document, true)] {
        let (mut warm, mut full, opened) = independent_open(&doc);
        let broken = compare_commit(
            &mut warm,
            &mut full,
            command(
                opened.document.revision,
                EditOperation::MoveParts {
                    positions: vec![Position {
                        id: "main/SW1".into(),
                        at: collapse_at,
                    }],
                },
            ),
        );
        assert!(broken.scene.findings.iter().any(|finding| if linked {
            finding.id == "board:main:outline:linked:linked"
        } else {
            finding.id.contains("keep-gap:")
        }));
        let cmd = command(broken.document.revision, wall(2.6, None));
        assert!(!guard(&warm, &cmd));
        let after = compare_commit(&mut warm, &mut full, cmd);
        assert_eq!(
            after.document.board_outlines,
            broken.document.board_outlines
        );
        assert_eq!(after.scene.board_contours, broken.scene.board_contours);
        assert_eq!(after.scene.findings, broken.scene.findings);
        for _ in 0..2 {
            assert_same(&warm.undo().unwrap(), &full.undo().unwrap());
        }
        for _ in 0..2 {
            assert_same(&warm.redo().unwrap(), &full.redo().unwrap());
        }
    }
}
