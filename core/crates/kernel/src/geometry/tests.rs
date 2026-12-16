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
        {"id":"right","name":"Right","boardId":"board","matrixIds":["right-matrix"],"partIds":["key-1"]}
    ])).unwrap();
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
    doc.mirrored_pairs.push(MirroredPair {
        id: "pair".into(),
        source: MirrorDestination::SameBoardLayout("left".into()),
        destination: MirrorDestination::SameBoardLayout("right".into()),
        mapping: crate::matrix::layout::axis_mapping(20.0),
        overrides: vec![],
    });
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

fn mirrored_pair_doc(mapping: Pose2, stagger: f64, splay: f64) -> ProjectDoc {
    use boardstudio_model::mechanical::pair;
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};

    let mut doc = fixture(0);
    doc.definitions[0].keycap = None;
    let mut source_ids = vec![];
    let mut mirrored_ids = vec![];
    // Two widely spaced staggered columns: each half joins four islands with
    // automatic bridges, leaving concave web notches for gap repair to list.
    for (index, (x, y, rotation)) in [
        (0.0, 0.0, splay),
        (60.0, stagger, -splay),
        (0.0, 2.0 * PITCH, -splay),
        (60.0, 2.0 * PITCH + stagger, splay),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("key-{index}");
        let at = Vec2 { x, y };
        doc.parts.push(Part {
            anchor: None,
            id: id.clone(),
            definition_id: "switch".into(),
            reference: format!("SW{}", index + 1),
            pose: Pose2 { at, rotation },
            side: Side::Front,
            locked: None,
            keycap: None,
            outline: None,
            properties: None,
            generator_parameters: None,
        });
        let mirrored_at = pair::forward(mapping, at);
        // The model derives mirrored part ids; outline mirroring resolves pairs through it.
        let mirrored_id = boardstudio_model::mirrored_half::mirrored_entity_id(
            &MirroredPair {
                id: "pair".into(),
                source: MirrorDestination::SameBoardLayout("left".into()),
                destination: MirrorDestination::SameBoardLayout("right".into()),
                mapping,
                overrides: vec![],
            },
            "part",
            &id,
        );
        doc.parts.push(Part {
            anchor: None,
            id: mirrored_id.clone(),
            definition_id: "switch".into(),
            reference: format!("SW{}M", index + 1),
            pose: Pose2 {
                at: mirrored_at,
                rotation: pair::forward_angle(mapping, rotation),
            },
            side: Side::Front,
            locked: None,
            keycap: None,
            outline: None,
            properties: None,
            generator_parameters: None,
        });
        source_ids.push(id);
        mirrored_ids.push(mirrored_id);
    }
    doc.layouts = serde_json::from_value(serde_json::json!([
        {"id":"left","name":"Left","boardId":"board","matrixIds":[],"partIds":source_ids},
        {"id":"right","name":"Right","boardId":"board","matrixIds":[],"partIds":mirrored_ids}
    ]))
    .unwrap();
    doc.mirrored_pairs = vec![MirroredPair {
        id: "pair".into(),
        source: MirrorDestination::SameBoardLayout("left".into()),
        destination: MirrorDestination::SameBoardLayout("right".into()),
        mapping,
        overrides: vec![],
    }];
    let mut part_ids = source_ids;
    part_ids.extend(mirrored_ids);
    doc.boards.push(Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec!["edge".into()],
        part_ids: part_ids.clone(),
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    doc.outline.push(OutlineFeature::PartEnvelope {
        connections: vec![],
        id: "edge".into(),
        part_ids,
        settings: Default::default(),
        margin: 4.0,
        operation: Operation::Add,
    });
    doc
}

/// Maximum deviation between `ring` and the pair-mapped `source` (reversed back to
/// CCW). The solved half itself is grid-snapped, so the expectation snaps too.
fn mirror_deviation(mapping: Pose2, source: &[[f64; 2]], ring: &[[f64; 2]]) -> f64 {
    use boardstudio_model::mechanical::pair;
    assert_eq!(source.len(), ring.len(), "halves must share vertex counts");
    let snap = |v: f64| (v * 1000.0).round() / 1000.0;
    let mut reflected: Vec<[f64; 2]> = source
        .iter()
        .map(|p| {
            let mapped = pair::forward(mapping, Vec2 { x: p[0], y: p[1] });
            [snap(mapped.x), snap(mapped.y)]
        })
        .collect();
    reflected.reverse();
    reflected
        .iter()
        .zip(ring.iter())
        .map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]))
        .fold(0.0, f64::max)
}

#[test]
fn same_board_mirror_is_vertex_exact_and_lists_source_gaps_once() {
    use boardstudio_model::mechanical::pair;
    for (mapping, stagger, splay) in [
        (
            Pose2 {
                at: Vec2 { x: 200.0, y: 0.0 },
                rotation: 0.0,
            },
            6.0,
            0.0,
        ),
        (
            Pose2 {
                at: Vec2 { x: 200.0, y: 0.0 },
                rotation: 0.0,
            },
            6.0,
            12.0,
        ),
        (
            Pose2 {
                at: Vec2 { x: 200.0, y: 0.0 },
                rotation: 30.0,
            },
            6.0,
            12.0,
        ),
    ] {
        let doc = mirrored_pair_doc(mapping, stagger, splay);
        let solved = feature_geometry(&doc, &doc.outline[0]).unwrap();
        assert_eq!(solved.shapes.len(), 2, "halves must not bridge");
        let source = &solved.shapes[0][0];
        let mirrored = &solved.shapes[1][0];
        let deviation = mirror_deviation(mapping, source, mirrored);
        assert!(
            deviation < 1e-6,
            "mirrored half must be vertex-exact ({deviation})"
        );
        assert_eq!(solved.bridges.len() % 2, 0);
        let (source_bridges, mirrored_bridges) = solved.bridges.split_at(solved.bridges.len() / 2);
        for (left, right) in source_bridges.iter().zip(mirrored_bridges.iter()) {
            assert!(
                right.id.starts_with("edge:bridge:"),
                "mirrored automatic bridges reuse the solve-time identity, got {}",
                right.id
            );
            assert_ne!(
                right.id, left.id,
                "mirrored bridge ids must differ from their source"
            );
            assert!(
                right.part_ids.windows(2).all(|pair| pair[0] <= pair[1]),
                "mirrored part ids must be sorted, got {:?}",
                right.part_ids
            );
            assert_eq!(left.points.len(), right.points.len());
            let mut reflected: Vec<Vec2> = left
                .points
                .iter()
                .map(|p| pair::forward(mapping, *p))
                .collect();
            reflected.reverse();
            for (a, b) in reflected.iter().zip(right.points.iter()) {
                assert!((a.x - b.x).hypot(a.y - b.y) < 1e-6);
            }
        }
        // Every listed gap resolves onto the source half: no duplicate mirrored rows.
        assert!(!solved.gaps.is_empty(), "staggered halves must list gaps");
        let source_at = doc.parts[0].pose.at;
        let source_side = crate::outline_versions::axis_signed_distance(mapping, source_at) < 0.0;
        for gap in &solved.gaps {
            for control in &gap.points {
                let world = crate::outline_controls::point(&doc, control).unwrap();
                assert_eq!(
                    crate::outline_versions::axis_signed_distance(mapping, world) < 0.0,
                    source_side,
                    "gap {} must resolve onto the source half",
                    gap.id
                );
            }
        }
    }
}

#[test]
fn mirrored_automatic_bridge_ids_survive_the_per_half_fallback() {
    use boardstudio_model::mirrored_half::{MirrorOverride, PartOverride, mirrored_part_id};
    for (mapping, stagger, splay) in [
        (
            Pose2 {
                at: Vec2 { x: 200.0, y: 0.0 },
                rotation: 0.0,
            },
            6.0,
            0.0,
        ),
        (
            Pose2 {
                at: Vec2 { x: 200.0, y: 0.0 },
                rotation: 30.0,
            },
            6.0,
            12.0,
        ),
    ] {
        let doc = mirrored_pair_doc(mapping, stagger, splay);
        assert!(shares_mirrored_gaps(&doc, "board"));
        let pair = &doc.mirrored_pairs[0];
        let mut wanted = [
            mirrored_part_id(&doc, pair, "key-0"),
            mirrored_part_id(&doc, pair, "key-2"),
        ];
        wanted.sort();
        let wanted = wanted.to_vec();
        let solved = feature_geometry(&doc, &doc.outline[0]).unwrap();
        let mirrored_id = solved
            .bridges
            .iter()
            .find(|bridge| !bridge.authored && bridge.part_ids == wanted)
            .unwrap_or_else(|| {
                panic!(
                    "pure-mirror solve must bridge mirrored key-0/key-2, got {:?}",
                    solved
                        .bridges
                        .iter()
                        .map(|bridge| &bridge.part_ids)
                        .collect::<Vec<_>>()
                )
            })
            .id
            .clone();
        // Rotating the mirrored key-3 breaks the exact reflection and forces the
        // per-half fallback; the untouched key-0/key-2 bridge keeps its id.
        let mut skewed = doc.clone();
        let index = skewed
            .parts
            .iter()
            .position(|part| part.id.ends_with("/part/key-3"))
            .unwrap();
        skewed.parts[index].pose.rotation += 15.0;
        assert!(!shares_mirrored_gaps(&skewed, "board"));
        let per_half = feature_geometry(&skewed, &skewed.outline[0]).unwrap();
        let kept = per_half
            .bridges
            .iter()
            .find(|bridge| !bridge.authored && bridge.part_ids == wanted)
            .unwrap();
        assert_eq!(kept.id, mirrored_id);
        // An override on key-3 forces the same fallback without moving any geometry
        // at all; the untouched bridge keeps its id here too.
        let mut overridden = doc.clone();
        overridden.mirrored_pairs[0].overrides.push(PartOverride {
            source_id: "key-3".into(),
            state: MirrorOverride::Omitted,
        });
        assert!(!shares_mirrored_gaps(&overridden, "board"));
        let per_half = feature_geometry(&overridden, &overridden.outline[0]).unwrap();
        let kept = per_half
            .bridges
            .iter()
            .find(|bridge| !bridge.authored && bridge.part_ids == wanted)
            .unwrap();
        assert_eq!(kept.id, mirrored_id);
    }
}

#[test]
fn inexact_mirror_halves_solve_per_half_and_do_not_share_gaps() {
    let mapping = Pose2 {
        at: Vec2 { x: 200.0, y: 0.0 },
        rotation: 0.0,
    };
    let doc = mirrored_pair_doc(mapping, 6.0, 0.0);
    assert!(shares_mirrored_gaps(&doc, "board"));
    // Turning one destination part off its reflected heading means reflecting the
    // source half would no longer draw that half's actual footprint.
    let mut skewed = doc.clone();
    let index = skewed
        .parts
        .iter()
        .position(|part| part.id.ends_with("/part/key-0"))
        .unwrap();
    skewed.parts[index].pose.rotation += 15.0;
    assert!(!shares_mirrored_gaps(&skewed, "board"));
    let per_half = feature_geometry(&skewed, &skewed.outline[0]).unwrap();
    let source_side =
        crate::outline_versions::axis_signed_distance(mapping, skewed.parts[0].pose.at) < 0.0;
    assert!(
        per_half
            .gaps
            .iter()
            .any(|gap| gap.points.iter().any(|control| {
                let world = crate::outline_controls::point(&skewed, control).unwrap();
                (crate::outline_versions::axis_signed_distance(mapping, world) < 0.0) != source_side
            })),
        "the per-half solve lists the destination half's own gaps"
    );
}

#[test]
fn mirrored_gap_protection_covers_both_halves() {
    use boardstudio_model::mechanical::pair;
    let mapping = Pose2 {
        at: Vec2 { x: 200.0, y: 0.0 },
        rotation: 0.0,
    };
    let mut doc = mirrored_pair_doc(mapping, 6.0, 12.0);
    let area = |solved: &super::automatic::FeatureShape| -> f64 {
        solved
            .shapes
            .iter()
            .flatten()
            .map(|ring| boardstudio_contracts::path_signed_area(ring).abs())
            .sum()
    };
    let open = feature_geometry(&doc, &doc.outline[0]).unwrap();
    assert!(!open.gaps.is_empty());
    let gap = open.gaps[0].clone();
    let OutlineFeature::PartEnvelope { settings, .. } = &mut doc.outline[0] else {
        unreachable!();
    };
    settings.repair = Some(crate::model::OutlineRepairSettings {
        keep_gaps: vec![crate::model::ProtectedOutlineGap {
            id: gap.id.clone(),
            points: gap.points.clone(),
        }],
        ..Default::default()
    });
    let kept = feature_geometry(&doc, &doc.outline[0]).unwrap();
    assert_eq!(kept.gaps.len(), open.gaps.len());
    assert!(
        kept.gaps
            .iter()
            .any(|listed| listed.id == gap.id && listed.protected)
    );
    assert!(area(&kept) < area(&open), "kept gap must cut both halves");
    assert_eq!(kept.shapes.len(), 2);
    assert!(mirror_deviation(mapping, &kept.shapes[0][0], &kept.shapes[1][0]) < 1e-6);
    // A protection authored on the mirrored half (world frame) still lands on the
    // source gap through region matching, keeping both halves identical.
    let mirrored_points: Vec<_> = gap
        .points
        .iter()
        .map(|control| {
            let world = crate::outline_controls::point(&doc, control).unwrap();
            crate::model::OutlineControlPoint {
                at: pair::forward(mapping, world),
                part_id: None,
            }
        })
        .collect();
    let OutlineFeature::PartEnvelope { settings, .. } = &mut doc.outline[0] else {
        unreachable!();
    };
    settings.repair = Some(crate::model::OutlineRepairSettings {
        keep_gaps: vec![crate::model::ProtectedOutlineGap {
            id: "mirrored-keep".into(),
            points: mirrored_points,
        }],
        ..Default::default()
    });
    let relinked = feature_geometry(&doc, &doc.outline[0]).unwrap();
    assert!(
        relinked
            .gaps
            .iter()
            .any(|listed| listed.id == gap.id && listed.protected),
        "mirrored-side protection must reach the source gap"
    );
    assert!(mirror_deviation(mapping, &relinked.shapes[0][0], &relinked.shapes[1][0]) < 1e-6);
}

#[test]
fn overridden_mirror_falls_back_to_independent_symmetric_halves() {
    use boardstudio_model::mirrored_half::{MirrorOverride, PartOverride};
    let mapping = Pose2 {
        at: Vec2 { x: 200.0, y: 0.0 },
        rotation: 30.0,
    };
    let mut doc = mirrored_pair_doc(mapping, 6.0, 12.0);
    doc.mirrored_pairs[0].overrides.push(PartOverride {
        source_id: "key-0".into(),
        state: MirrorOverride::Omitted,
    });
    let solved = feature_geometry(&doc, &doc.outline[0]).unwrap();
    assert_eq!(solved.shapes.len(), 2, "rotated halves must still split");
    let areas: Vec<f64> = solved
        .shapes
        .iter()
        .map(|shape| boardstudio_contracts::path_signed_area(&shape[0]).abs())
        .collect();
    assert!(
        (areas[0] - areas[1]).abs() / areas[0] < 0.01,
        "independent rotated halves must stay symmetric: {areas:?}"
    );
}

#[test]
fn second_board_halves_match_within_tolerance() {
    use boardstudio_model::mechanical::pair;
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
    let mapping = Pose2 {
        at: Vec2 { x: 200.0, y: 0.0 },
        rotation: 0.0,
    };
    let mut canonical = mirrored_pair_doc(mapping, 6.0, 12.0);
    canonical.boards.truncate(1);
    canonical.boards[0].id = "source".into();
    canonical.boards[0]
        .part_ids
        .retain(|id| id.starts_with("key-"));
    canonical.boards.push(Board {
        id: "destination".into(),
        name: "Destination".into(),
        outline_ids: vec![],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    canonical.layouts.clear();
    canonical.mirrored_pairs = vec![MirroredPair {
        id: "pair".into(),
        source: MirrorDestination::SecondBoard("source".into()),
        destination: MirrorDestination::SecondBoard("destination".into()),
        mapping,
        overrides: vec![],
    }];
    canonical.parts.retain(|part| part.id.starts_with("key-"));
    if let OutlineFeature::PartEnvelope { part_ids, .. } = &mut canonical.outline[0] {
        part_ids.retain(|id| id.starts_with("key-"));
    }
    let resolved = boardstudio_core_mirrored_half::project_document(&canonical);
    let geometry = resolved.geometry();
    assert_eq!(geometry.boards.len(), 2);
    let (cache, _, findings) = outlines(geometry, None, &[]);
    assert!(
        findings
            .iter()
            .all(|finding| finding.severity != crate::model::Severity::Error)
    );
    let scenes = board_outline_scenes(geometry, &cache);
    assert_eq!(scenes.len(), 2);
    let points = |scene: &crate::model::BoardOutlineScene| -> Vec<[f64; 2]> {
        scene
            .source_contours
            .iter()
            .filter(|contour| !contour.hole)
            .flat_map(|contour| contour.points.iter().map(|p| [p.x, p.y]))
            .collect()
    };
    let left = points(&scenes[0]);
    let right: Vec<[f64; 2]> = points(&scenes[1])
        .iter()
        .map(|p| {
            let back = pair::inverse(mapping, Vec2 { x: p[0], y: p[1] });
            [back.x, back.y]
        })
        .collect();
    assert_eq!(left.len(), right.len(), "halves must share vertex counts");
    // Independent overlay solves order vertices differently, so match by
    // nearest neighbor in both directions (Hausdorff distance).
    let nearest = |from: &[[f64; 2]], to: &[[f64; 2]]| {
        from.iter()
            .map(|a| {
                to.iter()
                    .map(|b| (a[0] - b[0]).hypot(a[1] - b[1]))
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max)
    };
    let deviation = nearest(&left, &right).max(nearest(&right, &left));
    assert!(
        deviation < 0.02,
        "second-board halves must match ({deviation})"
    );
    assert_eq!(scenes[0].gaps.len(), scenes[1].gaps.len());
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

#[test]
fn exact_ring_predicates_resolve_arc_bulges_between_chord_samples() {
    use crate::model::{Contour, ExactRing, RingSegment};

    // Rounded 30 x 20 rectangle centered at (50, 30) with r = 1.5 mm fillets.
    let (x0, y0, x1, y1, r) = (35.0, 20.0, 65.0, 40.0, 1.5);
    let make_rounded = |ccw: bool| -> ExactRing {
        if ccw {
            ExactRing {
                start: Vec2 { x: x0 + r, y: y0 },
                segments: vec![
                    RingSegment::Line {
                        end: Vec2 { x: x1 - r, y: y0 },
                    },
                    RingSegment::Arc {
                        end: Vec2 { x: x1, y: y0 + r },
                        center: Vec2 {
                            x: x1 - r,
                            y: y0 + r,
                        },
                        ccw: true,
                    },
                    RingSegment::Line {
                        end: Vec2 { x: x1, y: y1 - r },
                    },
                    RingSegment::Arc {
                        end: Vec2 { x: x1 - r, y: y1 },
                        center: Vec2 {
                            x: x1 - r,
                            y: y1 - r,
                        },
                        ccw: true,
                    },
                    RingSegment::Line {
                        end: Vec2 { x: x0 + r, y: y1 },
                    },
                    RingSegment::Arc {
                        end: Vec2 { x: x0, y: y1 - r },
                        center: Vec2 {
                            x: x0 + r,
                            y: y1 - r,
                        },
                        ccw: true,
                    },
                    RingSegment::Line {
                        end: Vec2 { x: x0, y: y0 + r },
                    },
                    RingSegment::Arc {
                        end: Vec2 { x: x0 + r, y: y0 },
                        center: Vec2 {
                            x: x0 + r,
                            y: y0 + r,
                        },
                        ccw: true,
                    },
                ],
            }
        } else {
            ExactRing {
                start: Vec2 { x: x0 + r, y: y0 },
                segments: vec![
                    RingSegment::Arc {
                        end: Vec2 { x: x0, y: y0 + r },
                        center: Vec2 {
                            x: x0 + r,
                            y: y0 + r,
                        },
                        ccw: false,
                    },
                    RingSegment::Line {
                        end: Vec2 { x: x0, y: y1 - r },
                    },
                    RingSegment::Arc {
                        end: Vec2 { x: x0 + r, y: y1 },
                        center: Vec2 {
                            x: x0 + r,
                            y: y1 - r,
                        },
                        ccw: false,
                    },
                    RingSegment::Line {
                        end: Vec2 { x: x1 - r, y: y1 },
                    },
                    RingSegment::Arc {
                        end: Vec2 { x: x1, y: y1 - r },
                        center: Vec2 {
                            x: x1 - r,
                            y: y1 - r,
                        },
                        ccw: false,
                    },
                    RingSegment::Line {
                        end: Vec2 { x: x1, y: y0 + r },
                    },
                    RingSegment::Arc {
                        end: Vec2 { x: x1 - r, y: y0 },
                        center: Vec2 {
                            x: x1 - r,
                            y: y0 + r,
                        },
                        ccw: false,
                    },
                    RingSegment::Line {
                        end: Vec2 { x: x0 + r, y: y0 },
                    },
                ],
            }
        }
    };

    // Quarter-circle at CASE_CHORD_ERROR_MM = 0.005 uses 10 steps -> chord midpoint at 40.5 deg has r = 1.495376 mm.
    let corner_center = Vec2 {
        x: x1 - r,
        y: y1 - r,
    };
    let theta = (40.5_f64).to_radians();
    let dir = Vec2 {
        x: theta.cos(),
        y: theta.sin(),
    };
    let hit_pt = Vec2 {
        x: corner_center.x + 1.498 * dir.x,
        y: corner_center.y + 1.498 * dir.y,
    };
    let clear_pt = Vec2 {
        x: corner_center.x + 1.502 * dir.x,
        y: corner_center.y + 1.502 * dir.y,
    };
    let hit_rect = vec![
        hit_pt,
        Vec2 {
            x: hit_pt.x + 4.0,
            y: hit_pt.y,
        },
        Vec2 {
            x: hit_pt.x + 4.0,
            y: hit_pt.y + 4.0,
        },
        Vec2 {
            x: hit_pt.x,
            y: hit_pt.y + 4.0,
        },
    ];
    let clear_rect = vec![
        clear_pt,
        Vec2 {
            x: clear_pt.x + 4.0,
            y: clear_pt.y,
        },
        Vec2 {
            x: clear_pt.x + 4.0,
            y: clear_pt.y + 4.0,
        },
        Vec2 {
            x: clear_pt.x,
            y: clear_pt.y + 4.0,
        },
    ];
    let tangent = Vec2 {
        x: -dir.y,
        y: dir.x,
    };
    let graze_mid = hit_pt;
    let g0 = Vec2 {
        x: graze_mid.x - 1.0 * tangent.x,
        y: graze_mid.y - 1.0 * tangent.y,
    };
    let g1 = Vec2 {
        x: graze_mid.x + 1.0 * tangent.x,
        y: graze_mid.y + 1.0 * tangent.y,
    };
    let graze_rect = vec![
        g0,
        g1,
        Vec2 {
            x: g1.x + 2.0 * dir.x,
            y: g1.y + 2.0 * dir.y,
        },
        Vec2 {
            x: g0.x + 2.0 * dir.x,
            y: g0.y + 2.0 * dir.y,
        },
    ];

    for ccw in [true, false] {
        let ring = make_rounded(ccw);
        let sampled = tessellate_exact_ring(&ring, 0.005);
        assert!(
            !crate::geometry2d::overlaps(&sampled, &hit_rect),
            "control premise: chord polygon misses r=1.498 mm corner"
        );
        assert!(exact_ring_contains(&ring, hit_pt));
        assert!(exact_ring_overlaps_polygon(&ring, &hit_rect));
        assert!(exact_ring_overlaps_polygon(&ring, &graze_rect));

        assert!(!exact_ring_contains(&ring, clear_pt));
        assert!(!exact_ring_overlaps_polygon(&ring, &clear_rect));

        let chamfer_contour = |dist_mm: f64| -> Vec<Contour> {
            let m = Vec2 {
                x: corner_center.x + dist_mm * dir.x,
                y: corner_center.y + dist_mm * dir.y,
            };
            let k = m.x * dir.x + m.y * dir.y;
            let x_top = (k - 42.0 * dir.y) / dir.x;
            let y_right = (k - 67.0 * dir.x) / dir.y;
            vec![Contour {
                points: vec![
                    Vec2 { x: 33.0, y: 18.0 },
                    Vec2 { x: 67.0, y: 18.0 },
                    Vec2 {
                        x: 67.0,
                        y: y_right,
                    },
                    Vec2 { x: x_top, y: 42.0 },
                    Vec2 { x: 33.0, y: 42.0 },
                ],
                hole: false,
            }]
        };
        let bulge_clip = chamfer_contour(1.498);
        assert!(
            crate::geometry2d::polygon_within_contours(&sampled, &bulge_clip),
            "chord sample must stay inside slanted contour"
        );
        assert!(!exact_ring_within_contours(&ring, &sampled, &bulge_clip));
        assert!(exact_ring_within_contours(
            &ring,
            &sampled,
            &chamfer_contour(1.502)
        ));
    }
}
