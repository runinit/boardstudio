use super::*;
use crate::{CommittedScene, CoreEngine, document_format, mechanical};
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
};
use boardstudio_model::outline_edit::{OutlineChange, OutlineEdit, OutlineEditTarget};

fn ring(points: &[[f64; 2]], hole: bool) -> Contour {
    Contour {
        points: points.iter().map(|&[x, y]| Vec2 { x, y }).collect(),
        hole,
    }
}

fn material() -> BoardContours {
    BoardContours {
        board_id: "main".into(),
        contours: vec![
            ring(&[[0., 0.], [24., 0.], [24., 12.], [0., 12.]], false),
            ring(&[[11., 1.], [11., 11.], [13., 11.], [13., 1.]], true),
        ],
    }
}

fn check_cores(cache: &mut ErosionCache, board: &BoardContours, width: f64, hit: bool) {
    let paths = paths(&board.contours);
    let prior = cache.hits;
    assert_eq!(
        cache
            .cores(
                board,
                &paths,
                width,
                &mut geometry::OutlineClipper::default()
            )
            .as_ref(),
        erode(
            &board.contours,
            &paths,
            width,
            &mut geometry::OutlineClipper::default()
        ),
    );
    assert_eq!(cache.hits - prior, usize::from(hit));
}

#[test]
fn erosion_key_requires_exact_width_bits_and_complete_ordered_material() {
    let mut board = material();
    let mut cache = ErosionCache::default();
    let width = 2.0_f64;
    check_cores(&mut cache, &board, width, false);
    check_cores(&mut cache, &board, width, true);
    let width = f64::from_bits(width.to_bits() + 1);
    check_cores(&mut cache, &board, width, false);
    board.contours[1].points[0].x += 0.5;
    check_cores(&mut cache, &board, width, false);
    board.contours[1].hole = false;
    check_cores(&mut cache, &board, width, false);
    board.contours.swap(0, 1);
    check_cores(&mut cache, &board, width, false);
    board.contours[1].points.rotate_left(1);
    check_cores(&mut cache, &board, width, false);
    board.contours[1].points[3].x = -0.0;
    check_cores(&mut cache, &board, width, false);
    check_cores(&mut cache, &board, width, true);
}

#[test]
fn erosion_residency_bypasses_extra_boards_and_oversized_material() {
    let mut cache = ErosionCache::default();
    let mut board = material();
    let original = board.board_id.clone();
    check_cores(&mut cache, &board, 2.0, false);
    for n in 0..EROSION_CACHE_BOARDS {
        board.board_id = format!("board-{n}");
        check_cores(&mut cache, &board, 2.0, false);
    }
    assert_eq!(cache.entries.len(), EROSION_CACHE_BOARDS);
    check_cores(&mut cache, &board, 2.0, false);
    board.board_id = original;
    check_cores(&mut cache, &board, 2.0, true);

    // Collinear vertices inflate retained input size without changing the outline.
    let outer = &mut board.contours[0].points;
    outer.splice(
        1..1,
        (1..=8192).map(|n| Vec2 {
            x: f64::from(n) / 512.0,
            y: 0.0,
        }),
    );
    for _ in 0..2 {
        check_cores(&mut cache, &board, 2.0, false);
        assert!(
            cache
                .entries
                .iter()
                .all(|entry| entry.board_id != board.board_id)
        );
    }
}

fn rect(id: &str, center: Vec2, size: Vec2, operation: Operation) -> OutlineFeature {
    OutlineFeature::Rect {
        id: id.into(),
        anchor_part_id: None,
        center,
        size,
        radius: 0.0,
        rotation: None,
        operation,
    }
}

fn slot(height: f64) -> OutlineFeature {
    rect(
        "slot",
        Vec2 { x: 46.0, y: 0.0 },
        Vec2 { x: 4.0, y: height },
        Operation::Subtract,
    )
}

fn fabrication_fixture() -> ProjectDoc {
    let mut doc: ProjectDoc = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/synthetic-outline.json"
    ))
    .unwrap();
    doc.format_version = document_format::CURRENT_VERSION;
    doc.matrices.clear();
    doc.layouts.clear();
    doc.parts = (0..9)
        .map(|i| {
            let mut part = doc.parts[0].clone();
            part.id = format!("support-{i}");
            part.reference = format!("SW{i}");
            part.pose.at = Vec2 {
                x: 8.0 * f64::from(i) - 32.0,
                y: 8.0,
            };
            part
        })
        .collect();
    let definition = &mut doc.definitions[0];
    definition.courtyard = ring(&[[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]], false).points;
    definition.pads = vec![Pad {
        id: "required".into(),
        number: "1".into(),
        at: Vec2::default(),
        size: Vec2 { x: 1.2, y: 1.2 },
        shape: PadShape::Circle,
        drill: Some(0.6),
        plated: Some(true),
        side: None,
        rotation: None,
        net_id: None,
    }];
    doc.boards[0].part_ids = doc.parts.iter().map(|part| part.id.clone()).collect();
    let OutlineFeature::PartEnvelope {
        part_ids,
        settings,
        margin,
        ..
    } = &mut doc.outline[0]
    else {
        panic!("expected the fixture envelope");
    };
    *part_ids = vec![doc.parts[0].id.clone()];
    *margin = 0.0;
    settings.size = 0.0;
    settings.repair = Some(OutlineRepairSettings {
        enabled: false,
        minimum_connection_width: 0.5,
        ..Default::default()
    });
    doc.outline.extend([
        rect(
            "outer",
            Vec2::default(),
            Vec2 { x: 120.0, y: 20.0 },
            Operation::Add,
        ),
        slot(18.0),
    ]);
    doc.boards[0]
        .outline_ids
        .extend(["outer".into(), "slot".into()]);
    doc.mechanical = Some(mechanical::edit::default_configuration(&doc, "main").unwrap());
    doc
}

fn outline(change: OutlineChange) -> EditOperation {
    EditOperation::ApplyOutlineEdit {
        edit: Box::new(OutlineEdit {
            target: OutlineEditTarget::Board {
                board_id: "main".into(),
            },
            change,
            seed: 11,
            reviewed: None,
        }),
    }
}

fn assert_same(warm: &CommittedScene, full: &CommittedScene) {
    assert_eq!(warm.scene, full.scene);
    assert_eq!(warm.document, full.document);
    assert_eq!(
        serde_json::to_vec(&(&warm.scene, &warm.document)).unwrap(),
        serde_json::to_vec(&(&full.scene, &full.document)).unwrap(),
    );
}

fn commit(
    warm: &mut CoreEngine,
    full: &mut CoreEngine,
    current: &CommittedScene,
    operation: EditOperation,
    hit: bool,
) -> CommittedScene {
    let command = EditCommand {
        base_revision: current.document.revision,
        transaction_id: "erosion-cache".into(),
        phase: EditPhase::Commit,
        target_ids: vec![],
        operation,
    };
    let hits = warm.erosion_cache.get_mut().unwrap().hits;
    let after = warm.commit_edit(command.clone()).unwrap();
    assert_same(&after, &full.commit_edit(command).unwrap());
    assert_eq!(
        warm.erosion_cache.get_mut().unwrap().hits - hits,
        usize::from(hit)
    );
    after
}

#[test]
fn active_fabrication_and_export_gate_follow_clearance_width_holes_and_history() {
    let doc = fabrication_fixture();
    let mut warm = CoreEngine::new();
    let mut full = CoreEngine::new();
    full.erosion_cache.get_mut().unwrap().disabled = true;
    let opened = warm.open(doc.clone()).unwrap();
    assert_same(&opened, &full.open(doc.clone()).unwrap());
    assert!(opened.scene.board_readiness[0].pcb);
    assert_eq!(
        opened.scene.board_contours[0]
            .contours
            .iter()
            .filter(|r| r.hole)
            .count(),
        1
    );

    let clearance = commit(
        &mut warm,
        &mut full,
        &opened,
        outline(OutlineChange::SetEdgeClearance { value: 5.0 }),
        true,
    );
    assert_eq!(clearance.scene.board_contours, opened.scene.board_contours);
    assert_eq!(clearance.scene.transforms, opened.scene.transforms);
    assert!(!clearance.scene.board_readiness[0].pcb);
    let findings = clearance
        .scene
        .findings
        .iter()
        .filter(|finding| finding.id.starts_with("board:main:outline:support:"))
        .collect::<Vec<_>>();
    assert_eq!(findings.len(), 9);
    for (finding, part) in findings.into_iter().zip(&doc.parts) {
        assert_eq!(finding.severity, Severity::Error);
        assert_eq!(finding.scope, Scope::Pcb);
        assert_eq!(finding.target_ids, ["main", part.id.as_str()]);
        assert!(
            clearance
                .scene
                .finding_markers
                .iter()
                .any(|marker| marker.board_id == "main"
                    && marker.finding_id == finding.id
                    && !marker.contours.is_empty())
        );
    }
    let restored = warm.undo().unwrap();
    assert_same(&restored, &full.undo().unwrap());
    assert!(restored.scene.board_readiness[0].pcb);
    let redone = warm.redo().unwrap();
    assert_same(&redone, &full.redo().unwrap());
    assert!(!redone.scene.board_readiness[0].pcb);

    let restored = warm.undo().unwrap();
    assert_same(&restored, &full.undo().unwrap());
    let narrowed = commit(
        &mut warm,
        &mut full,
        &restored,
        outline(OutlineChange::SetMinimumConnectionWidth { value: 2.0 }),
        false,
    );
    let neck = "board:main:outline:connection:0";
    assert_eq!(narrowed.scene.board_contours, restored.scene.board_contours);
    assert!(
        narrowed
            .scene
            .finding_markers
            .iter()
            .any(|marker| marker.finding_id == neck)
    );
    assert!(!narrowed.scene.board_readiness[0].pcb);
    let wall = EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: MechanicalTarget::Board {
                board_id: "main".into(),
            },
            change: MechanicalChange::SetDimension {
                field: MechanicalDimension::WallThickness,
                value: 2.6,
            },
            mounting_hole: None,
        }),
    };
    let warm_neck = commit(&mut warm, &mut full, &narrowed, wall, true);
    assert_eq!(
        warm_neck.scene.finding_markers,
        narrowed.scene.finding_markers
    );
    let changed = commit(
        &mut warm,
        &mut full,
        &warm_neck,
        outline(OutlineChange::SetFeature {
            feature: slot(12.0),
        }),
        false,
    );
    assert_ne!(changed.scene.board_contours, warm_neck.scene.board_contours);
    assert!(changed.scene.board_readiness[0].pcb);
    assert_same(&warm.undo().unwrap(), &full.undo().unwrap());
    assert_same(&warm.redo().unwrap(), &full.redo().unwrap());

    assert_same(
        &warm.open(doc.clone()).unwrap(),
        &full.open(doc.clone()).unwrap(),
    );
    let hits = warm.erosion_cache.get_mut().unwrap().hits;
    assert_same(&warm.open(doc.clone()).unwrap(), &full.open(doc).unwrap());
    assert_eq!(warm.erosion_cache.get_mut().unwrap().hits, hits);
}
