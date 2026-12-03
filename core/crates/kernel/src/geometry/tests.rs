use super::features::feature_geometry;
use super::rings::signed_ring_area;
use super::*;
use crate::geometry2d::{
    FloatShapes as Shapes, MAX_ARC_SEGMENTS, MAX_CHORD_ERROR_MM, MAX_PERSISTED_OUTLINE_POINTS,
    rounded_rect_path as rect,
};
use crate::model::{
    Board, Operation, OutlineFeature, Part, PartDefinition, PartKind, Pose2, ProjectDoc, Side, Vec2,
};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;

#[test]
fn fixed_scale_overlay_reports_invalid_subject_and_clip_coordinates() {
    let valid = [[0., 0.], [1., 0.], [0., 1.]];
    for invalid in [f64::NAN, f64::INFINITY, 1e20] {
        let bad = [[0., 0.], [invalid, 0.], [0., 1.]];
        for (subject, clip) in [(&bad, &valid), (&valid, &bad)] {
            assert!(
                overlay_fixed_scale(
                    &subject.as_slice(),
                    &clip.as_slice(),
                    BooleanOverlayRule::Union
                )
                .is_err()
            );
        }
    }
    assert_eq!(
        overlay_fixed_scale(
            &valid.as_slice(),
            &valid.as_slice(),
            BooleanOverlayRule::Difference
        ),
        Ok(vec![]),
    );
}

#[test]
fn linked_halves_do_not_bridge_automatic_envelopes() {
    let mut doc = fixture(2);
    doc.parts[1].pose.at.x = 40.0;
    doc.outline.truncate(1);
    if let OutlineFeature::PartEnvelope {
        part_ids, settings, ..
    } = &mut doc.outline[0]
    {
        *part_ids = vec!["key-0".into(), "key-1".into()];
        settings.bridge_width = 10.0;
    }
    doc.layouts = serde_json::from_value(serde_json::json!([
        {"id":"left","name":"Left","boardId":"board","matrixIds":["left-matrix"],"partIds":["key-0"]},
        {"id":"right","name":"Right","boardId":"board","matrixIds":["right-matrix"],"partIds":["key-1"],"mirrorLink":{"sourceId":"left","axisX":20.0}}
    ])).unwrap();
    let shapes = feature_geometry(&doc, &doc.outline[0]).unwrap().shapes;
    assert_eq!(
        shapes.len(),
        2,
        "split halves must retain separate outlines"
    );
}

#[test]
fn outline_clipper_matches_fresh_overlays_in_order_and_coordinate_bits() {
    let mut clipper = OutlineClipper::default();
    let exterior = [[-17.005, -9.0], [15.1, -9.0], [15.1, 10.0], [-17.005, 10.0]];
    let hole = [[-2.0, -2.0], [-2.0, 2.0], [2.0, 2.0], [2.0, -2.0]];
    let near_edge = [[15.0999, -5.0], [20.0, 2.25], [40.0, 4.5], [8.75, 5.0]];
    let island = [[800.0, 1.0], [825.0, 1.0], [825.0, 2.0], [800.0, 2.0]];
    let mut shapes = Shapes::new();
    for (path, rule, fill) in [
        (&exterior, OverlayRule::Union, FillRule::NonZero),
        (&hole, OverlayRule::Difference, FillRule::EvenOdd),
        (&near_edge, OverlayRule::Union, FillRule::NonZero),
        (&island, OverlayRule::Union, FillRule::EvenOdd),
        (&exterior, OverlayRule::Difference, FillRule::EvenOdd),
    ] {
        let fresh = shapes.overlay(path, rule, fill);
        shapes = clipper.overlay(&shapes, path, rule, fill);
        assert_eq!(shapes, fresh);
        assert!(
            shapes
                .iter()
                .flatten()
                .flatten()
                .zip(fresh.iter().flatten().flatten())
                .all(|(actual, expected)| actual.map(f64::to_bits) == expected.map(f64::to_bits))
        );
    }
}

#[test]
fn ensure_ccw_and_cw_orient_rings() {
    let cw = [[0.0, 0.0], [0.0, 2.0], [2.0, 2.0], [2.0, 0.0]];
    let ccw = ensure_ccw(&cw);
    assert!(signed_ring_area(&ccw) > 0.0);
    assert_eq!(ensure_ccw(&ccw), ccw);
    assert!(signed_ring_area(&ensure_cw(&ccw)) < 0.0);
    assert_eq!(ensure_ccw(&[[1.0, 1.0]]), vec![[1.0, 1.0]]);
}

#[test]
fn non_zero_overlay_unions_overlapping_ccw_shapes_in_one_call() {
    let a = ensure_ccw(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]);
    let b = ensure_ccw(&[[2.0, 0.0], [6.0, 0.0], [6.0, 4.0], [2.0, 4.0]]);
    let subject: Vec<Vec<[f64; 2]>> = vec![a, b];
    let empty: Vec<[f64; 2]> = vec![];
    let shapes = overlay_non_zero(&subject, &empty, BooleanOverlayRule::Union);
    assert_eq!(shapes.len(), 1);
    let area: f64 = shapes[0]
        .iter()
        .map(|path| signed_ring_area(path).abs())
        .sum();
    assert!((area - 24.0).abs() < 1e-9, "union area {area}");
    let mut clipper = OutlineClipper::default();
    assert_eq!(
        clipper.overlay_non_zero(&subject, &empty, BooleanOverlayRule::Union),
        shapes
    );
}

#[test]
fn direct_board_outline_matches_full_projection() {
    let mut doc = fixture(3);
    doc.boards.push(Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: doc.outline.iter().map(|f| f.id().to_owned()).collect(),
        part_ids: doc.parts.iter().map(|part| part.id.clone()).collect(),
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    let (cache, _, _) = outlines(&doc, None, &[]);
    let full = resolve_board_outline(&doc, &cache, "board").unwrap();
    let direct = resolve_board_outline_direct(&doc, "board").unwrap();
    assert_eq!(
        serde_json::to_value(&direct.board_contours).unwrap(),
        serde_json::to_value(&full.board_contours).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&direct.base_board_contours).unwrap(),
        serde_json::to_value(&full.base_board_contours).unwrap()
    );
    assert!(resolve_board_outline_direct(&doc, "missing").is_err());
}

#[test]
fn generated_case_outline_omits_a_feature_shadowed_by_another_board() {
    let mut doc = fixture(1);
    doc.boards = serde_json::from_value(serde_json::json!([
        {"id":"generated","name":"Generated","outlineIds":["edge-0"],"partIds":["key-0"],"netIds":[],"thickness":1.6},
        {"id":"fixed","name":"Fixed","outlineIds":[],"partIds":[],"netIds":[],"thickness":1.6}
    ])).unwrap();
    doc.board_outlines = serde_json::from_value(serde_json::json!([
        {"boardId":"fixed","activeVersionId":"fixed-version","versions":[
            {"id":"fixed-version","name":"Fixed","source":{"revision":0},"geometry":{
                "features":[{"id":"edge-0","kind":"rect","center":{"x":50,"y":50},
                    "size":{"x":10,"y":10},"radius":0,"operation":"add"}],
                "settings":{},"expectedRegions":1
            }}
        ]}
    ]))
    .unwrap();
    let (cache, _, _) = outlines(&doc, None, &[]);
    let projected = board_scene_geometry(&doc, &cache);
    let direct = resolve_board_outline_direct(&doc, "generated").unwrap();
    assert_ne!(projected.contours[0].contours, direct.board_contours);
    assert!(projected.outlines[0].case_outline.is_none());
}

#[test]
fn repeated_envelopes_still_resolve_each_side_and_keycap_override() {
    let mut doc = fixture(5);
    doc.definitions[0].courtyard = vec![
        Vec2 { x: -1.0, y: -2.0 },
        Vec2 { x: 4.0, y: -2.0 },
        Vec2 { x: 4.0, y: 2.0 },
        Vec2 { x: -1.0, y: 2.0 },
    ];
    for (part, x) in doc.parts.iter_mut().zip([0.0, 1.0, 2.0, 3.0, 4.0]) {
        part.pose.at.x = x;
    }
    doc.parts[2].side = Side::Back;
    doc.parts[3].keycap = Some(Vec2 { x: 2.0, y: 4.0 });
    doc.parts[4].keycap = Some(Vec2 { x: 4.0, y: 4.0 });
    doc.outline.truncate(1);
    let OutlineFeature::PartEnvelope {
        part_ids, margin, ..
    } = &mut doc.outline[0]
    else {
        unreachable!();
    };
    *part_ids = doc.parts.iter().map(|part| part.id.clone()).collect();
    *margin = 0.0;

    let (_, contours, _) = outlines(&doc, None, &[]);
    assert_eq!(contours.len(), 1);
    let x: Vec<_> = contours[0].points.iter().map(|point| point.x).collect();
    assert_eq!(x.iter().copied().reduce(f64::min), Some(-2.0));
    assert_eq!(x.into_iter().reduce(f64::max), Some(6.0));

    doc.parts[4].keycap.as_mut().unwrap().x = 0.0;
    let (_, contours, findings) = outlines(&doc, None, &[]);
    assert!(contours.is_empty());
    assert!(findings.iter().any(|finding| {
        finding.id == "outline:edge-0:invalid"
            && finding.message == "Keycap dimensions must be positive"
    }));
}

#[test]
fn oversized_authored_outline_stays_saved_and_reports_a_finding() {
    let mut doc = fixture(1);
    let points = (0..=MAX_PERSISTED_OUTLINE_POINTS)
        .map(|index| {
            let angle =
                std::f64::consts::TAU * index as f64 / (MAX_PERSISTED_OUTLINE_POINTS + 1) as f64;
            Vec2 {
                x: angle.cos() * 20.0,
                y: angle.sin() * 20.0,
            }
        })
        .collect();
    doc.outline[0] = OutlineFeature::Polygon {
        anchor_part_id: None,
        id: "large-outline".into(),
        points,
        operation: crate::model::Operation::Add,
    };
    let (cache, _, findings) = outlines(&doc, None, &[]);

    assert!(matches!(
        &doc.outline[0],
        OutlineFeature::Polygon { points, .. }
            if points.len() == MAX_PERSISTED_OUTLINE_POINTS + 1
    ));
    assert!(findings.iter().any(|finding| {
        finding.id == "outline:large-outline:invalid" && finding.message.contains("1024 points")
    }));
    assert!(cache.paths["large-outline"].1.is_err());
}

const PITCH: f64 = 19.05;

fn fixture(keys: usize) -> ProjectDoc {
    let mut doc = ProjectDoc::empty("bench", "Benchmark");
    doc.definitions.push(PartDefinition {
        hardware_profile: None,
        input_profile: None,
        mechanical_profile: None,
        port_interfaces: vec![],
        mounting_tabs: vec![],
        top_interfaces: vec![],
        id: "switch".into(),
        name: "Switch".into(),
        kind: PartKind::Switch,
        courtyard: vec![
            Vec2 { x: -7.0, y: -7.0 },
            Vec2 { x: 7.0, y: -7.0 },
            Vec2 { x: 7.0, y: 7.0 },
            Vec2 { x: -7.0, y: 7.0 },
        ],
        pads: vec![],
        models: None,
        keycap: None,
        envelope_source: None,
        kicad_source: None,
        terminals: Default::default(),
        matrix_terminals: None,
        envelope_notice: None,
        generator: None,
    });
    for index in 0..keys {
        let id = format!("key-{index}");
        doc.parts.push(Part {
            anchor: None,
            id: id.clone(),
            definition_id: "switch".into(),
            reference: format!("SW{}", index + 1),
            pose: Pose2 {
                at: Vec2 {
                    x: (index % 20) as f64 * PITCH,
                    y: (index / 20) as f64 * PITCH,
                },
                rotation: 0.0,
            },
            side: Side::Front,
            locked: None,
            keycap: None,
            outline: None,
            properties: None,
            generator_parameters: None,
        });
        doc.outline.push(OutlineFeature::PartEnvelope {
            connections: vec![],
            id: format!("edge-{index}"),
            part_ids: vec![id],
            settings: Default::default(),
            margin: 1.0,
            operation: Operation::Add,
        });
    }
    doc
}

#[test]
fn finishing_findings_retain_outline_targets() {
    let mut doc = fixture(1);
    if let OutlineFeature::PartEnvelope { settings, .. } = &mut doc.outline[0] {
        settings.size = 100.0;
        settings.corners = crate::model::CornerStyle::Fillet;
    }
    let (cache, _, findings) = outlines(&doc, None, &[]);
    let fitted = findings
        .iter()
        .find(|finding| finding.id == "outline:corners:fitted")
        .expect("oversized corners should be fitted");
    assert_eq!(fitted.target_ids, vec!["edge-0"]);
    let (_, _, cached) = outlines(&doc, Some(&cache), &[]);
    assert_eq!(
        serde_json::to_value(findings).unwrap(),
        serde_json::to_value(cached).unwrap()
    );
}

#[test]
fn rounded_rect_uses_physical_chord_tolerance() {
    let small = rect(Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 2.0, y: 2.0 }, 0.5);
    let large = rect(Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 200.0, y: 200.0 }, 50.0);
    assert!(large.len() > small.len());
    assert!(large.len() <= (MAX_ARC_SEGMENTS + 1) * 4);
    for (radius, path) in [(0.5, small), (50.0, large)] {
        let segments = path.len() / 4 - 1;
        let sagitta = radius * (1.0 - (std::f64::consts::FRAC_PI_2 / segments as f64 / 2.0).cos());
        assert!(sagitta <= MAX_CHORD_ERROR_MM);
    }
}

#[test]
fn cached_move_matches_full_and_reuses_paths() {
    let mut doc = fixture(4);
    let (old, _, _) = outlines(&doc, None, &[]);
    doc.parts[0].pose.at.x += 3.0;
    let (cached, contours, findings) = outlines(&doc, Some(&old), &["key-0".into()]);
    let (full, expected, expected_findings) = outlines(&doc, None, &[]);
    assert_eq!(contours, expected);
    assert_eq!(findings, expected_findings);
    assert_ne!(cached.paths["edge-0"].1, old.paths["edge-0"].1);
    assert_eq!(cached.paths["edge-1"].1, old.paths["edge-1"].1);
    assert_eq!(cached.paths["edge-0"].1, full.paths["edge-0"].1);
}

#[test]
fn stagger_envelope_cache_keeps_only_stationary_offsets_and_one_ordered_prefix() {
    let mut doc = fixture(4);
    doc.outline.truncate(1);
    let OutlineFeature::PartEnvelope { part_ids, .. } = &mut doc.outline[0] else {
        unreachable!();
    };
    // Union order follows the document's parts, regardless of feature membership order.
    *part_ids = doc.parts.iter().rev().map(|part| part.id.clone()).collect();
    doc.boards.push(Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec!["edge-0".into()],
        part_ids: part_ids.clone(),
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    doc.parts[0].pose.rotation = 7.0;
    doc.parts[1].side = Side::Back;
    let (accepted, _, _) = outlines(&doc, None, &[]);
    let mut envelopes = EnvelopeCache::default();
    for (index, value, prefix_len, offset_count) in [
        (3, 0.125, 3, 3),
        (3, -4.0, 3, 3),
        (0, 27.123, 3, 4),
        (3, 4.125, 3, 4),
        (2, -7.0, 2, 4),
        (2, 1.125, 2, 4),
        (3, 3.125, 3, 4),
    ] {
        doc.parts[index].pose.at.y = value;
        let moved = [doc.parts[index].id.clone()];
        let ((cache, contours, findings), board) =
            outlines_with_board_reuse(&doc, &accepted, &moved, &mut envelopes);
        let (expected, cold_contours, cold_findings) = outlines(&doc, None, &[]);
        assert_eq!(cache.paths, expected.paths);
        let board = board.unwrap();
        assert_eq!(board.contours, board_contours(&doc, &expected).0);
        assert_eq!(board.outlines, board_outline_scenes(&doc, &expected));
        assert_eq!(contours, cold_contours);
        assert_eq!(findings, cold_findings);
        assert_eq!(envelopes.offsets.len(), offset_count);
        assert_eq!(envelopes.prefixes.len(), 1);
        assert_eq!(envelopes.prefixes[&0].0, prefix_len);
        doc.parts[index].pose.at.y = 0.0;
    }
}

#[test]
fn part_to_world_bit_order() {
    // Pinned bitwise: poses are persisted and hashed, so even a 1-ULP
    // drift from reordering the transform breaks saved geometry.
    let pose = Pose2 {
        at: Vec2 { x: 10.5, y: -3.75 },
        rotation: 90.0,
    };
    // These inputs are order-sensitive: at 90 deg, reassociating Y changes
    // the last bit; at 123 deg (back face), reassociating either axis
    // changes the last bit, so the pins below catch any reordering.
    let point = Vec2 { x: 1.1, y: -2.25 };
    let front = part_to_world(point, &pose, Side::Front);
    assert_eq!(front.x.to_bits(), 0x4029800000000000);
    assert_eq!(front.y.to_bits(), 0xc005333333333333);
    let back = part_to_world(point, &pose, Side::Back);
    assert_eq!(back.x.to_bits(), 0x4029800000000000);
    assert_eq!(back.y.to_bits(), 0xc013666666666666);
    let rotated = Pose2 {
        at: pose.at,
        rotation: 123.0,
    };
    let front_rotated = part_to_world(point, &rotated, Side::Front);
    assert_eq!(front_rotated.x.to_bits(), 0x4027936864e8c357);
    assert_eq!(front_rotated.y.to_bits(), 0xbff9a1e47da812df);
    let back_rotated = part_to_world(point, &rotated, Side::Back);
    assert_eq!(back_rotated.x.to_bits(), 0x4029f8e3a2883a1f);
    assert_eq!(back_rotated.y.to_bits(), 0xc00b93a90ecd7090);
    // The outline-controls entry point delegates bit-identically.
    assert_eq!(
        crate::outline_controls::world(point, &pose, Side::Front),
        front
    );
    assert_eq!(
        crate::outline_controls::world(point, &pose, Side::Back),
        back
    );
}
