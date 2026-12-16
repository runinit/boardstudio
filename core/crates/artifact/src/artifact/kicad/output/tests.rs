use super::*;

fn contour() -> Vec<Contour> {
    vec![Contour {
        points: vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 10.0, y: 0.0 },
            Vec2 { x: 10.0, y: 5.0 },
            Vec2 { x: 0.0, y: 5.0 },
        ],
        hole: false,
    }]
}

fn board_document() -> ProjectDoc {
    let mut document = ProjectDoc::empty("doc", "Document");
    document.boards.push(Board {
        id: "board".into(),
        name: "Main board".into(),
        outline_ids: vec![],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    document
}

fn prepare(document: ProjectDoc, target: ExportTarget) -> ExportPlan {
    prepare_export(PrepareExportRequest {
        snapshot_token: "snapshot-1".into(),
        expected_revision: document.revision,
        document,
        target,
        contours: contour(),
        model_paths: BTreeMap::new(),
    })
    .expect("prepare")
}

fn generated_document() -> ProjectDoc {
    let mut document = board_document();
    document.definitions = ["d1", "d2"]
        .into_iter()
        .map(|id| PartDefinition {
            hardware_profile: None,
            input_profile: None,
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
            id: id.into(),
            name: format!("Part {id}"),
            kind: PartKind::Utility,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: BTreeMap::new(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![
                Vec2 { x: -1.0, y: -1.0 },
                Vec2 { x: 1.0, y: -1.0 },
                Vec2 { x: 1.0, y: 1.0 },
            ],
            pads: vec![],
            models: None,
            generator: Some(PartGenerator {
                source: "ceoloide/utility_text".into(),
                version: "1".into(),
                parameters: BTreeMap::new(),
            }),
        })
        .collect();
    for (index, id) in ["p1", "p2"].into_iter().enumerate() {
        document.parts.push(Part {
            anchor: None,
            id: id.into(),
            definition_id: format!("d{}", index + 1),
            reference: format!("U{}", index + 1),
            pose: Pose2 {
                at: Vec2 {
                    x: index as f64,
                    y: 0.0,
                },
                rotation: 0.0,
            },
            side: Side::Front,
            keycap: None,
            outline: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        });
        document.boards[0].part_ids.push(id.into());
    }
    document
}

fn asymmetric_definition() -> PartDefinition {
    PartDefinition {
        hardware_profile: None,
        input_profile: None,
        mechanical_profile: None,
        port_interfaces: vec![],
        mounting_tabs: vec![],
        top_interfaces: vec![],
        id: "asym".into(),
        name: "Asymmetric".into(),
        kind: PartKind::Custom,
        keycap: None,
        envelope_source: None,
        kicad_source: None,
        terminals: BTreeMap::new(),
        matrix_terminals: None,
        envelope_notice: None,
        courtyard: vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 4.0, y: 0.0 },
            Vec2 { x: 4.0, y: 3.0 },
            Vec2 { x: 0.0, y: 3.0 },
        ],
        pads: vec![Pad {
            id: "pad1".into(),
            number: "1".into(),
            at: Vec2 { x: 2.0, y: 3.0 },
            size: Vec2 { x: 2.0, y: 1.0 },
            shape: PadShape::Oval,
            drill: None,
            plated: None,
            side: None,
            rotation: Some(30.0),
            net_id: None,
        }],
        models: None,
        generator: None,
    }
}

fn result(plan: &ExportPlan, index: usize, source: &str, nets: Vec<ReservedNet>) -> RenderedJob {
    RenderedJob {
        snapshot_token: plan.snapshot_token.clone(),
        revision: plan.revision,
        job_id: plan.jobs[index].job_id.clone(),
        source: source.into(),
        nets,
    }
}

#[test]
fn numbers_match_javascript_fixed_six_decimal_semantics() {
    assert_eq!(num(1.2345675).unwrap(), "1.234568");
    assert_eq!(num(-1.2345675).unwrap(), "-1.234568");
    assert_eq!(num(0.0000005).unwrap(), "0");
    assert_eq!(num(-0.0000005).unwrap(), "0");
    assert_eq!(num(-0.0).unwrap(), "0");
}

#[test]
fn unicode_uuid_is_stable_and_matches_javascript_codepoints() {
    assert_eq!(
        deterministic_uuid("definition:café🚀"),
        "5d140fed-df0d-59c4-a661-76ff4c486855"
    );
}

#[test]
fn rotated_oblong_uses_absolute_angle_and_back_side_canonical_mirror() {
    let definition = asymmetric_definition();
    let part = Part {
        anchor: None,
        id: "placed".into(),
        definition_id: definition.id.clone(),
        reference: "U1".into(),
        pose: Pose2 {
            at: Vec2 { x: 11.0, y: 13.0 },
            rotation: 37.0,
        },
        side: Side::Front,
        keycap: None,
        outline: None,
        locked: None,
        properties: None,
        generator_parameters: None,
    };
    let front = native_footprint(
        &definition,
        &compile::authored_geometry(&definition, part.side.clone(), part.keycap).unwrap(),
        "board:part:placed",
        Some(&part),
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .unwrap();
    assert!(front.contains("(at 11 -13 37)"));
    assert!(front.contains("(at 2 -3 67) (size 2 1)"));

    let mut back_part = part;
    back_part.side = Side::Back;
    let back = native_footprint(
        &definition,
        &compile::authored_geometry(&definition, back_part.side.clone(), back_part.keycap).unwrap(),
        "board:part:placed",
        Some(&back_part),
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .unwrap();
    assert!(back.contains("(at 11 -13 -143)"));
    assert!(back.contains("(at 2 3 187) (size 2 1)"));
}

#[test]
fn footprint_without_any_courtyard_exports_no_courtyard_lines() {
    let mut definition = asymmetric_definition();
    definition.courtyard.clear();
    definition.pads.clear();
    definition.keycap = None;
    let geometry = compile::authored_geometry(&definition, Side::Front, None).unwrap();
    assert!(geometry.courtyard.is_empty());
    let footprint = native_footprint(
        &definition,
        &geometry,
        "empty-courtyard",
        None,
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .unwrap();
    assert!(footprint.contains("(property \"Reference\""));
    assert!(!footprint.contains("CrtYd"));
}

#[test]
fn native_models_use_safe_project_paths_and_kicad_axis_transforms() {
    let mut definition = asymmetric_definition();
    definition.models = Some(vec![PartModel {
        asset_id: "mesh".into(),
        offset: Vec3 {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        },
        rotation: Vec3 {
            x: 10.0,
            y: 20.0,
            z: 30.0,
        },
        scale: Vec3 {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        },
    }]);
    let paths = BTreeMap::from([("mesh".into(), "models/body.step".into())]);
    let geometry = compile::authored_geometry(&definition, Side::Front, None).unwrap();
    let footprint = native_footprint(
        &definition,
        &geometry,
        "model-test",
        None,
        &BTreeMap::new(),
        &paths,
    )
    .unwrap();
    assert!(footprint.contains("${KIPRJMOD}/models/body.step"));
    assert!(footprint.contains("(offset (xyz 1 -2 3))"));
    assert!(footprint.contains("(scale (xyz 1 2 3))"));
    assert!(footprint.contains("(rotate (xyz 10 20 -30))"));

    for unsafe_path in ["../escape.step", "/absolute.step", "models\\body.step"] {
        let paths = BTreeMap::from([("mesh".into(), unsafe_path.into())]);
        assert!(
            native_footprint(
                &definition,
                &geometry,
                "model-test",
                None,
                &BTreeMap::new(),
                &paths
            )
            .is_err()
        );
    }
}

#[test]
fn imported_source_rejects_nets_bound_to_removed_pad_ids() {
    let source_text = "(footprint \"Imported\" (layer \"F.Cu\") (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\")))";
    let imported = source::import_footprint(source_text, "imported").unwrap();
    let mut document = board_document();
    document.definitions.push(imported.definition);
    document.parts.push(Part {
        anchor: None,
        id: "imported-part".into(),
        definition_id: "imported".into(),
        reference: "U1".into(),
        pose: Pose2 {
            at: Vec2::default(),
            rotation: 0.0,
        },
        side: Side::Front,
        keycap: None,
        outline: None,
        locked: None,
        properties: None,
        generator_parameters: None,
    });
    document.boards[0].part_ids.push("imported-part".into());
    document.nets.push(Net {
        id: "net".into(),
        name: "SIGNAL".into(),
        pins: vec![Pin {
            part_id: "imported-part".into(),
            pad_id: "pad-1".into(),
        }],
    });
    document.boards[0].net_ids.push("net".into());
    let plan = prepare(
        document,
        ExportTarget::Board {
            board_id: "board".into(),
        },
    );
    let error = finish_export(FinishExportRequest {
        plan,
        results: vec![],
    })
    .unwrap_err();
    assert_eq!(error.code, ArtifactErrorCode::Validation);
    assert!(
        error
            .message
            .contains("Net references missing pad on part imported-part")
    );
}

#[test]
fn prepared_plan_is_deterministic_and_rejects_mutated_snapshot() {
    let target = ExportTarget::Board {
        board_id: "board".into(),
    };
    let one = prepare(board_document(), target.clone());
    let two = prepare(board_document(), target);
    let output = finish_export(FinishExportRequest {
        plan: one.clone(),
        results: vec![],
    })
    .unwrap();
    let repeated = finish_export(FinishExportRequest {
        plan: two,
        results: vec![],
    })
    .unwrap();
    assert_eq!(output.files, repeated.files);

    let mut altered = one.clone();
    altered.captured_document.name.push('!');
    assert_eq!(
        finish_export(FinishExportRequest {
            plan: altered,
            results: vec![]
        })
        .unwrap_err()
        .code,
        ArtifactErrorCode::MismatchedResults
    );

    let mut altered = one.clone();
    altered
        .model_paths
        .insert("asset".into(), "models/asset.step".into());
    assert_eq!(
        finish_export(FinishExportRequest {
            plan: altered,
            results: vec![]
        })
        .unwrap_err()
        .code,
        ArtifactErrorCode::MismatchedResults
    );
    let mut altered = one.clone();
    altered.contours[0].points[0].x = 3.0;
    assert_eq!(
        finish_export(FinishExportRequest {
            plan: altered,
            results: vec![]
        })
        .unwrap_err()
        .code,
        ArtifactErrorCode::MismatchedResults
    );
    let mut altered = one;
    altered.target = ExportTarget::Board {
        board_id: "other".into(),
    };
    assert_eq!(
        finish_export(FinishExportRequest {
            plan: altered,
            results: vec![]
        })
        .unwrap_err()
        .code,
        ArtifactErrorCode::MismatchedResults
    );
}

#[test]
fn generated_results_require_complete_ordered_snapshot_bound_jobs() {
    let plan = prepare(
        generated_document(),
        ExportTarget::Board {
            board_id: "board".into(),
        },
    );
    let footprint = "(footprint \"part\" (layer \"F.Cu\") (at 0 0) (uuid \"00000000-0000-5000-a000-000000000000\"))";
    let missing = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![result(&plan, 0, footprint, vec![])],
    })
    .unwrap_err();
    assert_eq!(missing.code, ArtifactErrorCode::MismatchedResults);

    let reordered = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![
            result(&plan, 1, footprint, vec![]),
            result(&plan, 0, footprint, vec![]),
        ],
    })
    .unwrap_err();
    assert_eq!(reordered.code, ArtifactErrorCode::MismatchedResults);

    let stale = RenderedJob {
        snapshot_token: "another-snapshot".into(),
        ..result(&plan, 0, footprint, vec![])
    };
    assert_eq!(
        finish_export(FinishExportRequest {
            plan: plan.clone(),
            results: vec![stale, result(&plan, 1, footprint, vec![])]
        })
        .unwrap_err()
        .code,
        ArtifactErrorCode::StaleResult
    );

    let complete = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![
            result(&plan, 0, footprint, vec![]),
            result(&plan, 1, footprint, vec![]),
        ],
    })
    .unwrap();
    assert_eq!(complete.files.len(), 1);
}

#[test]
fn ergogen_net_references_must_match_reserved_allocator_state() {
    let nets = vec![ReservedNet {
        name: "ROW".into(),
        index: 1,
    }];
    assert!(validate_generated_forms("(segment (net 2 \"ROW\"))", &nets).is_err());
    assert!(validate_generated_forms("(segment (net 1 \"COL\"))", &nets).is_err());
    assert!(
        validate_net_transition(
            &nets,
            &[
                ReservedNet {
                    name: "ROW".into(),
                    index: 1
                },
                ReservedNet {
                    name: "ROW".into(),
                    index: 2
                }
            ]
        )
        .is_err()
    );
}

#[test]
fn ergogen_validation_preserves_escaped_source_spans() {
    let source = r#"(gr_text "line\\nnext" (at 0 0) (layer "F.SilkS"))"#;
    assert_eq!(validate_generated_forms(source, &[]).unwrap(), vec![source]);
}

#[test]
fn standalone_bundles_report_board_utility_skips_but_single_export_errors() {
    let document = generated_document();
    let target = ExportTarget::StandaloneFootprints {
        definition_ids: vec!["d1".into(), "d2".into()],
    };
    let plan = prepare(document.clone(), target);
    let utility = r#"(gr_text "utility" (at 0 0) (layer "F.SilkS"))"#;
    let bundle = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![
            result(&plan, 0, "", vec![]),
            result(&plan, 1, utility, vec![]),
        ],
    })
    .unwrap();
    assert!(bundle.files.is_empty());
    assert_eq!(bundle.skipped_utilities, vec!["Part d1", "Part d2"]);

    let plan = prepare(
        document,
        ExportTarget::StandaloneFootprints {
            definition_ids: vec!["d1".into()],
        },
    );
    let error = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![result(&plan, 0, utility, vec![])],
    })
    .unwrap_err();
    assert!(
        error
            .message
            .contains("Part d1 emits board objects and must be exported on a board")
    );
}

#[test]
fn standalone_export_disambiguates_repeated_footprint_names() {
    let mut document = generated_document();
    document.definitions[0].name = "switch mx".into();
    document.definitions[1].name = "switch mx".into();
    let plan = prepare(
        document,
        ExportTarget::StandaloneFootprints {
            definition_ids: vec!["d1".into(), "d2".into()],
        },
    );
    let generated = "(footprint \"switch_mx\" (layer \"F.Cu\") (at 0 0) (uuid \"00000000-0000-5000-a000-000000000000\"))";
    let artifact = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![
            result(&plan, 0, generated, vec![]),
            result(&plan, 1, generated, vec![]),
        ],
    })
    .unwrap();

    assert_eq!(artifact.files.len(), 2);
    assert_ne!(artifact.files[0].filename, artifact.files[1].filename);
    for file in &artifact.files {
        let stem = file.filename.strip_suffix(".kicad_mod").unwrap();
        assert!(file.content.starts_with(&format!("(footprint \"{stem}\"")));
    }
}

#[test]
fn escapes_supported_control_whitespace_and_rejects_others() {
    let form = "(gr_text \"a\nb\rc\td\" (layer \"F.SilkS\"))";
    assert_eq!(
        escape_quoted_controls(form).unwrap(),
        "(gr_text \"a\\nb\\rc\\td\" (layer \"F.SilkS\"))"
    );
    assert!(escape_quoted_controls("(gr_text \"a\u{1}b\")").is_err());
}

/// A board holding `asym` (authored courtyard), `bare` (pads only) and a
/// `visualOnly` assembly member of `model-only` (pads only).
fn courtyard_document() -> ProjectDoc {
    let mut document = board_document();
    let authored = asymmetric_definition();
    let mut bare = asymmetric_definition();
    bare.id = "bare".into();
    bare.courtyard.clear();
    let mut model_only = bare.clone();
    model_only.id = "model-only".into();
    document.definitions = vec![authored, bare, model_only];
    for (index, (id, definition_id, visual_only)) in [
        ("authored-part", "asym", false),
        ("bare-part", "bare", false),
        ("visual-part", "model-only", true),
    ]
    .into_iter()
    .enumerate()
    {
        document.parts.push(Part {
            anchor: None,
            id: id.into(),
            definition_id: definition_id.into(),
            reference: format!("U{}", index + 1),
            pose: Pose2 {
                at: Vec2 {
                    x: 2.0 + index as f64 * 3.0,
                    y: 1.0,
                },
                rotation: 0.0,
            },
            side: Side::Front,
            keycap: None,
            outline: None,
            locked: None,
            properties: visual_only.then(|| {
                BTreeMap::from([("visualOnly".to_owned(), serde_json::Value::Bool(true))])
            }),
            generator_parameters: None,
        });
        document.boards[0].part_ids.push(id.into());
    }
    document
}

const BARE_WARNING: &str =
    "Footprint bare has no authored courtyard; an approximate rectangle was inferred";

#[test]
fn board_export_and_preview_surface_unauthored_courtyard_warnings() {
    let board = ExportTarget::Board {
        board_id: "board".into(),
    };
    let plan = prepare(courtyard_document(), board.clone());
    let artifact = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![],
    })
    .unwrap();
    assert_eq!(artifact.diagnostics, vec![BARE_WARNING]);
    assert!(artifact.files[0].content.contains("F.CrtYd"));
    let preview = finish_preview(FinishExportRequest {
        plan,
        results: vec![],
    })
    .unwrap();
    assert_eq!(
        preview
            .diagnostics
            .iter()
            .filter(|message| message.contains("courtyard"))
            .collect::<Vec<_>>(),
        vec![BARE_WARNING]
    );

    let mut authored = courtyard_document();
    authored.parts.retain(|part| part.id != "bare-part");
    authored.boards[0].part_ids.retain(|id| id != "bare-part");
    let plan = prepare(authored, board);
    let artifact = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![],
    })
    .unwrap();
    assert!(
        artifact.diagnostics.is_empty(),
        "authored and visualOnly members stay quiet"
    );
    let preview = finish_preview(FinishExportRequest {
        plan,
        results: vec![],
    })
    .unwrap();
    assert!(
        !preview
            .diagnostics
            .iter()
            .any(|message| message.contains("courtyard"))
    );
}

#[test]
fn standalone_export_surfaces_unauthored_courtyard_warnings() {
    let export = |ids: &[&str]| {
        let plan = prepare(
            courtyard_document(),
            ExportTarget::StandaloneFootprints {
                definition_ids: ids.iter().map(|id| (*id).to_owned()).collect(),
            },
        );
        finish_export(FinishExportRequest {
            plan,
            results: vec![],
        })
        .unwrap()
    };
    assert_eq!(export(&["asym", "bare"]).diagnostics, vec![BARE_WARNING]);
    assert!(export(&["asym"]).diagnostics.is_empty());
}

#[test]
fn placed_keycap_override_exports_its_inferred_courtyard() {
    let mut document = courtyard_document();
    document
        .parts
        .iter_mut()
        .find(|part| part.id == "bare-part")
        .expect("bare part")
        .keycap = Some(Vec2 { x: 20.0, y: 20.0 });
    let board = ExportTarget::Board {
        board_id: "board".into(),
    };
    let plan = prepare(document, board);
    let artifact = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![],
    })
    .unwrap();
    // The inferred ±10 mm rect, in footprint-local KiCad coordinates. The
    // definition-level fallback would only cover the pads.
    let content = &artifact.files[0].content;
    assert!(content.contains("(fp_line (start -10 10) (end 10 10)"));
    assert!(content.contains("(fp_line (start 10 -10) (end -10 -10)"));
    assert_eq!(artifact.diagnostics, vec![BARE_WARNING]);
    let preview = finish_preview(FinishExportRequest {
        plan,
        results: vec![],
    })
    .unwrap();
    assert!(preview.diagnostics.contains(&BARE_WARNING.to_owned()));
}

#[test]
fn tessellated_board_and_slot_round_trip_as_native_edge_cuts() {
    use crate::geometry2d::{distance, point_segment_distance};
    use boardstudio_core_kicad_source::{mechanical_extract, preview};
    use std::f64::consts::{FRAC_PI_2, PI};

    let point = |x, y| Vec2 { x, y };
    let arc = |center: Vec2, radius, first, sweep, chords| {
        sexpr::sample_arc(center, first, sweep, radius, chords)
            .into_iter()
            .map(|p| {
                point(
                    (p.x * 1000.0).round() / 1000.0,
                    (p.y * 1000.0).round() / 1000.0,
                )
            })
    };
    let mut perimeter = Vec::new();
    for (center, start) in [
        (point(28.0, 18.0), 0.0),
        (point(2.0, 18.0), FRAC_PI_2),
        (point(2.0, 2.0), PI),
        (point(28.0, 2.0), 3.0 * FRAC_PI_2),
    ] {
        perimeter.extend(arc(center, 2.0, start, FRAC_PI_2, 4));
    }
    perimeter.extend([point(30.0, 7.0), point(33.0, 7.0)]);
    perimeter.extend(arc(point(33.0, 9.0), 2.0, -FRAC_PI_2, PI, 12));
    perimeter.extend([point(30.0, 11.0)]);
    perimeter.rotate_left(2); // The input seam bisects the first fillet.
    let mut slot: Vec<_> = arc(point(17.0, 9.0), 0.5, FRAC_PI_2, -PI, 6).collect();
    slot.extend(arc(point(13.0, 9.0), 0.5, -FRAC_PI_2, -PI, 6));

    let document = board_document();
    let contours = vec![
        Contour {
            points: perimeter,
            hole: false,
        },
        Contour {
            points: slot,
            hole: true,
        },
    ];
    let plan = prepare_export(PrepareExportRequest {
        snapshot_token: "arc-round-trip".into(),
        expected_revision: document.revision,
        document,
        target: ExportTarget::Board {
            board_id: "board".into(),
        },
        contours: contours.clone(),
        model_paths: BTreeMap::new(),
    })
    .unwrap();
    let artifact = finish_export(FinishExportRequest {
        plan,
        results: vec![],
    })
    .unwrap();
    let content = &artifact.files[0].content;
    assert_eq!(content.matches("(gr_arc ").count(), 7);
    assert_eq!(content.matches("(gr_line ").count(), 9);
    let parsed = preview::parse_board(content).unwrap();
    let (source, _) = mechanical_extract::extract_board_source(&parsed, Vec2::default()).unwrap();
    assert_eq!(source.contours.len(), 2);
    assert_eq!(
        source
            .contours
            .iter()
            .filter(|c| c.outer_id.is_none())
            .count(),
        1
    );
    let mut unique = BTreeSet::new();
    for (ring, expected) in source.contours.iter().zip(&contours) {
        let endpoints: Vec<_> = ring
            .primitives
            .iter()
            .map(|primitive| {
                let (start, mid, end) = match primitive.geometry {
                    MechanicalShape::Line { start, end, .. } => (start, None, end),
                    MechanicalShape::Arc {
                        start,
                        mid: Some(mid),
                        end,
                        ..
                    } => {
                        let support = primitive.curve_support.unwrap();
                        let expected_radius = if expected.hole { 0.5 } else { 2.0 };
                        assert!((support.radius_mm - expected_radius).abs() <= 0.001);
                        assert_eq!(support.sweep_radians.is_sign_negative(), expected.hole);
                        (start, Some(xy(mid).unwrap()), end)
                    }
                    _ => panic!("expected native lines and three-point arcs"),
                };
                assert!(distance(start, end) > 0.001);
                let mut key = [xy(start).unwrap(), xy(end).unwrap()];
                key.sort();
                assert!(unique.insert((key, mid)));
                (start, end)
            })
            .collect();
        for i in 0..endpoints.len() {
            assert!(distance(endpoints[i].1, endpoints[(i + 1) % endpoints.len()].0) <= 0.001);
        }
    }

    let (round_trip, _) = preview::board_parsed(&parsed, 0).unwrap();
    for expected in &contours {
        let actual = round_trip
            .contours
            .iter()
            .find(|c| c.hole == expected.hole)
            .unwrap();
        for &point in &expected.points {
            let gap = actual
                .points
                .iter()
                .zip(actual.points.iter().cycle().skip(1))
                .map(|(&a, &b)| point_segment_distance(point, a, b))
                .fold(f64::INFINITY, f64::min);
            assert!(
                gap <= 0.001,
                "{point:?} missed the imported perimeter by {gap} mm"
            );
        }
    }
}

#[test]
fn authored_small_rounded_rectangle_exports_arcs_even_with_one_chord_per_corner() {
    use boardstudio_core_kernel::geometry::{board_contours, outlines};

    let mut document = board_document();
    document.boards[0].outline_ids.push("rounded".into());
    document.outline.push(OutlineFeature::Rect {
        id: "rounded".into(),
        center: Vec2 { x: 8.0, y: 9.0 },
        size: Vec2 { x: 12.0, y: 10.0 },
        radius: 0.15,
        rotation: None,
        anchor_part_id: None,
        operation: Operation::Add,
    });
    let (cache, _, _) = outlines(&document, None, &[]);
    let (mut boards, _, _) = board_contours(&document, &cache);
    let contours = boards.remove(0).contours;
    assert_eq!(contours[0].points.len(), 8);
    let plan = prepare_export(PrepareExportRequest {
        snapshot_token: "small-rounded-board".into(),
        expected_revision: document.revision,
        document,
        target: ExportTarget::Board {
            board_id: "board".into(),
        },
        contours,
        model_paths: BTreeMap::new(),
    })
    .unwrap();
    let artifact = finish_export(FinishExportRequest {
        plan,
        results: vec![],
    })
    .unwrap();
    let content = &artifact.files[0].content;
    assert_eq!(content.matches("(gr_arc ").count(), 4);
    assert_eq!(content.matches("(gr_line ").count(), 4);
    assert!(content.contains("(mid 13.956066 -13.956066)"));
}

#[test]
fn rotated_and_mirrored_gasket_tabs_and_flex_slot_round_trip() {
    use crate::geometry2d::{distance, point_segment_distance, ring_distance};
    use boardstudio_core_kernel::geometry::{
        board_contours, outlines, resolve_board_outline, valid_polygon,
    };
    use boardstudio_core_kicad_source::{mechanical_extract, preview};

    let mut document = generated_document();
    let point = |x, y| Vec2 { x, y };
    let mut body = asymmetric_definition();
    body.courtyard =
        crate::geometry2d::rect_corners(point(-35.0, -35.0), point(35.0, 35.0)).to_vec();
    for (index, part) in document.parts.iter_mut().enumerate() {
        part.definition_id = body.id.clone();
        part.pose.at = point(index as f64 * 100.0, 0.0);
        let id = format!("half-{index}");
        document.layouts.push(Layout {
            id: id.clone(),
            name: id.clone(),
            board_id: "board".into(),
            matrix_ids: vec![],
            part_ids: vec![part.id.clone()],
            mirror_link: None,
        });
        document.boards[0].outline_ids.push(id.clone());
        document.outline.push(OutlineFeature::PartEnvelope {
            id,
            part_ids: vec![part.id.clone()],
            margin: 0.0,
            operation: Operation::Add,
            connections: vec![],
            settings: OutlineSettings {
                corners: CornerStyle::Sharp,
                ..Default::default()
            },
        });
    }
    document
        .mirrored_pairs
        .push(boardstudio_model::mirrored_half::MirroredPair {
            id: "pair".into(),
            source: boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(
                "half-0".into(),
            ),
            destination: boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(
                "half-1".into(),
            ),
            mapping: boardstudio_core_kernel::matrix::layout::axis_mapping(50.0),
            overrides: vec![],
        });
    document.definitions = vec![body];
    let (cache, _, _) = outlines(&document, None, &[]);
    let untabbed = resolve_board_outline(&document, &cache, "board").unwrap();
    assert_eq!(untabbed.board_contours.len(), 2);

    let definition = boardstudio_core_kernel::generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|definition| {
            definition
                .generator
                .as_ref()
                .is_some_and(|g| g.source == "boardstudio/gasket_tab")
        })
        .unwrap();
    for (index, (id, at, rotation, side, profile)) in [
        (
            "double",
            point(-35.0, 0.0),
            90.0,
            Side::Front,
            "double-wing",
        ),
        (
            "simple",
            point(100.0, 35.0),
            0.0,
            Side::Back,
            "simple-rounded",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let face = if side == Side::Back { "B" } else { "F" };
        document.parts.push(Part {
            id: id.into(),
            definition_id: definition.id.clone(),
            reference: format!("TAB{index}"),
            pose: Pose2 { at, rotation },
            side,
            generator_parameters: Some(BTreeMap::from([
                ("profile".into(), profile.into()),
                ("side".into(), face.into()),
            ])),
            ..document.parts[index].clone()
        });
        document.boards[0].part_ids.push(id.into());
        if let OutlineFeature::PartEnvelope { part_ids, .. } = &mut document.outline[index] {
            part_ids.push(id.into());
        }
    }
    document.definitions.push(definition);
    document.flex_slots.insert(
        "board".into(),
        vec![FlexSlotSpec {
            id: "flex".into(),
            start: point(-8.0, -10.0),
            end: point(3.0, -7.0),
            width_mm: 0.762,
            end_radius_mm: 0.381,
        }],
    );

    let (cache, contours, findings) = outlines(&document, None, &[]);
    assert!(findings.is_empty(), "{findings:?}");
    let resolved = resolve_board_outline(&document, &cache, "board").unwrap();
    assert_eq!(resolved.base_board_contours, untabbed.board_contours);
    assert_eq!(resolved.board_contours, contours);
    assert_eq!(board_contours(&document, &cache).0[0].contours, contours);
    let [double, simple] = resolved.resolved_mounting_tabs.as_slice() else {
        panic!("expected exactly two resolved tabs");
    };
    assert_ne!(double.region_id, simple.region_id);
    assert!(distance(double.outward_normal, point(-1.0, 0.0)) < 1e-12);
    assert_eq!(simple.outward_normal, point(0.0, 1.0));
    assert_eq!(double.contact_pads.len(), 2);
    assert_eq!(simple.contact_pads[0].points[0], point(105.0, 36.0));
    assert_eq!(double.tab_id, "double:tab-0");
    assert_eq!(simple.tab_id, "simple:tab-0");

    let mut edited = document.clone();
    edited.parts[2].pose = Pose2 {
        at: point(0.0, 35.0),
        rotation: 0.0,
    };
    edited.parts[3].side = Side::Front;
    let (cache, _, _) = outlines(&edited, None, &[]);
    let edited = resolve_board_outline(&edited, &cache, "board").unwrap();
    assert_eq!(edited.base_board_contours, resolved.base_board_contours);
    for (before, after) in resolved
        .resolved_mounting_tabs
        .iter()
        .zip(edited.resolved_mounting_tabs)
    {
        assert_eq!(before.tab_id, after.tab_id);
        assert_eq!(before.region_id, after.region_id);
        assert_ne!(before.contact_pads, after.contact_pads);
    }

    for (part_pose, slot_end, diagnostic) in [
        (Some(point(-50.0, 0.0)), None, "double:tab-0"),
        (None, Some(point(37.0, -7.0)), "Flex slot flex"),
    ] {
        let mut invalid = document.clone();
        if let Some(at) = part_pose {
            invalid.parts[2].pose.at = at;
        }
        if let Some(end) = slot_end {
            invalid.flex_slots.get_mut("board").unwrap()[0].end = end;
        }
        let (cache, fallback, findings) = outlines(&invalid, None, &[]);
        assert_eq!(fallback, untabbed.board_contours);
        assert!(findings.iter().any(|finding| {
            finding.severity == Severity::Error && finding.message.contains(diagnostic)
        }));
        assert!(resolve_board_outline(&invalid, &cache, "board").is_err());
    }

    let artifact = export(PrepareExportRequest {
        snapshot_token: "tab-round-trip".into(),
        expected_revision: document.revision,
        document,
        target: ExportTarget::Board {
            board_id: "board".into(),
        },
        contours: contours.clone(),
        model_paths: BTreeMap::new(),
    })
    .unwrap();
    let parsed = preview::parse_board(&artifact.files[0].content).unwrap();
    let footprints: Vec<_> = sexpr::children(parsed.root(), "footprint")
        .filter(|fp| sexpr::atom_at(fp, 1) == Some("BoardStudio:GasketTab"))
        .collect();
    assert_eq!(footprints.len(), 2);
    assert_eq!(sexpr::field(footprints[1], "layer"), Some("B.Cu"));
    for &footprint in &footprints {
        let layers: BTreeSet<_> = sexpr::items(footprint)
            .into_iter()
            .flatten()
            .filter_map(|node| sexpr::field(node, "layer"))
            .collect();
        assert!(layers.contains("F.Fab") && layers.contains("B.Fab"));
        assert!(!layers.contains("Edge.Cuts"));
    }
    assert_eq!(
        footprints
            .iter()
            .flat_map(|fp| sexpr::children(fp, "zone"))
            .filter(|zone| sexpr::child(zone, "keepout").is_some())
            .count(),
        4
    );

    let (source, _) = mechanical_extract::extract_board_source(&parsed, Vec2::default()).unwrap();
    assert_eq!(
        source
            .contours
            .iter()
            .filter(|ring| ring.outer_id.is_none())
            .count(),
        2
    );
    assert_eq!(
        source
            .contours
            .iter()
            .filter(|ring| ring.outer_id.is_some())
            .count(),
        1
    );
    let mut radii = Vec::new();
    let mut edges = BTreeSet::new();
    for ring in &source.contours {
        let endpoints: Vec<_> = ring
            .primitives
            .iter()
            .map(|primitive| {
                let (start, end) = match primitive.geometry {
                    MechanicalShape::Line { start, end, .. } => (start, end),
                    MechanicalShape::Arc { start, end, .. } => {
                        radii.push(primitive.curve_support.unwrap().radius_mm);
                        (start, end)
                    }
                    _ => panic!("expected native KiCad lines and arcs"),
                };
                assert!(distance(start, end) > 0.001);
                let mut edge = [xy(start).unwrap(), xy(end).unwrap()];
                edge.sort();
                assert!(edges.insert(edge));
                (start, end)
            })
            .collect();
        for (current, next) in endpoints.iter().zip(endpoints.iter().cycle().skip(1)) {
            assert!(distance(current.1, next.0) <= 0.001);
        }
    }
    radii.sort_by(f64::total_cmp);
    let expected = [0.381, 0.381, 0.5, 0.5, 0.8, 0.8, 1.2, 1.2, 1.5, 1.5];
    assert_eq!(radii.len(), expected.len(), "{radii:?}");
    for (radius, expected) in radii.into_iter().zip(expected) {
        assert!((radius - expected).abs() <= 0.001, "{radius} vs {expected}");
    }

    let (imported, _) = preview::board_parsed(&parsed, 0).unwrap();
    // The preview reports unfilled zones, including C1's rule areas.
    assert!(
        imported
            .diagnostics
            .iter()
            .all(|message| message.starts_with("Zone has no saved fill")),
        "{:?}",
        imported.diagnostics
    );
    assert_eq!(imported.contours.len(), contours.len());
    assert!(
        imported
            .contours
            .iter()
            .all(|ring| valid_polygon(&ring.points))
    );
    for (index, ring) in imported.contours.iter().enumerate() {
        for other in &imported.contours[index + 1..] {
            assert!(ring_distance(&ring.points, &other.points) > 0.001);
        }
    }
    for expected in &contours {
        let gap = imported
            .contours
            .iter()
            .filter(|actual| actual.hole == expected.hole)
            .map(|actual| {
                expected
                    .points
                    .iter()
                    .map(|&point| {
                        actual
                            .points
                            .iter()
                            .zip(actual.points.iter().cycle().skip(1))
                            .map(|(&a, &b)| point_segment_distance(point, a, b))
                            .fold(f64::INFINITY, f64::min)
                    })
                    .fold(0.0, f64::max)
            })
            .fold(f64::INFINITY, f64::min);
        // The exact Edge.Cuts support and 0.001 mm joints are checked above.
        // Preview approximates the imported arcs with up to 0.0005 mm sagitta.
        assert!(gap <= 0.0015, "Imported ring deviates by {gap} mm");
    }
}

#[test]
fn straight_edged_polygons_never_export_as_gr_arc() {
    let regular = |sides: usize, r: f64| -> Contour {
        Contour {
            hole: false,
            points: (0..sides)
                .map(|i| {
                    let a = (i as f64) * std::f64::consts::TAU / (sides as f64);
                    Vec2 {
                        x: r * a.cos(),
                        y: r * a.sin(),
                    }
                })
                .collect(),
        }
    };
    let chamfered_square = Contour {
        hole: false,
        points: vec![
            Vec2 { x: -25.0, y: -30.0 },
            Vec2 { x: 25.0, y: -30.0 },
            Vec2 { x: 30.0, y: -25.0 },
            Vec2 { x: 30.0, y: 25.0 },
            Vec2 { x: 25.0, y: 30.0 },
            Vec2 { x: -25.0, y: 30.0 },
            Vec2 { x: -30.0, y: 25.0 },
            Vec2 { x: -30.0, y: -25.0 },
        ],
    };
    let doc = board_document();
    for (label, contour) in [
        ("hexagon", regular(6, 30.0)),
        ("octagon", regular(8, 30.0)),
        ("chamfered-square", chamfered_square),
    ] {
        let forms = super::edges::edge_forms(&[contour], &doc, &doc.boards[0]);
        assert!(
            forms
                .iter()
                .all(|form| !form.iter().any(|line| line.contains("gr_arc"))),
            "{label} must export only gr_line, got {forms:?}"
        );
    }
}

#[test]
fn decoupled_tab_and_slot_chord_error_reduces_tab_vertices_while_preserving_kicad_arcs() {
    use boardstudio_core_kernel::geometry::{board_contours, outlines};
    use boardstudio_core_kicad_source::{mechanical_extract, preview};

    let mut document = board_document();
    document.boards[0].outline_ids.push("rect".into());
    document.outline.push(OutlineFeature::Rect {
        id: "rect".into(),
        center: Vec2::default(),
        size: Vec2 { x: 40.0, y: 40.0 },
        radius: 0.0,
        rotation: None,
        anchor_part_id: None,
        operation: Operation::Add,
    });
    let tab_def = boardstudio_core_kernel::generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|definition| {
            definition
                .generator
                .as_ref()
                .is_some_and(|g| g.source == "boardstudio/gasket_tab")
        })
        .unwrap();
    for (id, y) in [("tab-top", 7.2), ("tab-bottom", -7.2)] {
        document.parts.push(Part {
            id: id.into(),
            definition_id: tab_def.id.clone(),
            reference: id.into(),
            pose: Pose2 {
                at: Vec2 { x: 20.0, y },
                rotation: -90.0,
            },
            side: Side::Front,
            keycap: None,
            outline: None,
            anchor: None,
            locked: None,
            generator_parameters: Some(BTreeMap::from([
                ("profile".into(), "simple-rounded".into()),
                ("side".into(), "F".into()),
            ])),
            properties: None,
        });
        document.boards[0].part_ids.push(id.into());
    }
    document.definitions.push(tab_def);
    document.flex_slots.insert(
        "board".into(),
        vec![FlexSlotSpec {
            id: "flex".into(),
            start: Vec2 { x: -8.0, y: 0.0 },
            end: Vec2 { x: 8.0, y: 0.0 },
            width_mm: 0.762,
            end_radius_mm: 0.381,
        }],
    );

    let (cache, contours, findings) = outlines(&document, None, &[]);
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(contours.len(), 2);
    assert_eq!(board_contours(&document, &cache).0[0].contours, contours);
    let outer = contours.iter().find(|c| !c.hole).unwrap();
    let slot = contours.iter().find(|c| c.hole).unwrap();
    // 0.005 mm tab tessellation keeps the outer perimeter compact while
    // 0.00025 mm slot tessellation preserves dense 0.381 mm semicircle arcs.
    assert!(
        outer.points.len() < 100,
        "expected coarse 0.005 mm tab perimeter (< 100 verts), got {}",
        outer.points.len()
    );
    assert!(
        slot.points.len() >= 86,
        "expected fine 0.00025 mm flex-slot hole (>= 86 verts), got {}",
        slot.points.len()
    );

    let artifact = export(PrepareExportRequest {
        snapshot_token: "decoupled-tab-slot".into(),
        expected_revision: document.revision,
        document,
        target: ExportTarget::Board {
            board_id: "board".into(),
        },
        contours,
        model_paths: BTreeMap::new(),
    })
    .unwrap();
    let content = &artifact.files[0].content;
    assert_eq!(content.matches("(gr_line ").count(), 13);
    assert_eq!(content.matches("(gr_arc ").count(), 10);

    let parsed = preview::parse_board(content).unwrap();
    let (source, _) = mechanical_extract::extract_board_source(&parsed, Vec2::default()).unwrap();
    let mut radii: Vec<f64> = source
        .contours
        .iter()
        .flat_map(|ring| &ring.primitives)
        .filter_map(|primitive| match primitive.geometry {
            MechanicalShape::Arc { .. } => Some(primitive.curve_support.unwrap().radius_mm),
            _ => None,
        })
        .collect();
    radii.sort_by(f64::total_cmp);
    let expected = [0.381, 0.381, 0.8, 0.8, 0.8, 0.8, 1.2, 1.2, 1.2, 1.2];
    assert_eq!(radii.len(), expected.len(), "{radii:?}");
    for (radius, expected) in radii.into_iter().zip(expected) {
        assert!((radius - expected).abs() <= 0.002, "{radius} vs {expected}");
    }
}

#[test]
fn preview_matches_parsed_export_content() {
    // `finish_preview` parses the finished `.kicad_pcb` text: the preview
    // must match a fresh parse of the export content in every pad, drill,
    // outline, silkscreen, text, courtyard, layer and coordinate. (Only
    // diagnostics differ: the preview also carries export-time findings.)
    let plan = prepare(
        courtyard_document(),
        ExportTarget::Board {
            board_id: "board".into(),
        },
    );
    let artifact = finish_export(FinishExportRequest {
        plan: plan.clone(),
        results: vec![],
    })
    .unwrap();
    let preview = finish_preview(FinishExportRequest {
        plan,
        results: vec![],
    })
    .unwrap();
    assert_eq!(artifact.files.len(), 1);
    let reparsed =
        boardstudio_core_kicad_source::preview::board(&artifact.files[0].content, preview.revision)
            .unwrap();
    assert_eq!(preview.revision, reparsed.revision);
    assert_eq!(preview.thickness, reparsed.thickness);
    assert_eq!(preview.contours, reparsed.contours);
    assert_eq!(preview.surfaces, reparsed.surfaces);
    assert_eq!(preview.holes, reparsed.holes);
    assert_eq!(preview.models, reparsed.models);
}

#[test]
fn validate_forms_canonicalizes_without_restore_when_escapeless() {
    // No backslash anywhere: quoted restoration would rebuild the identical
    // tree, so validation skips straight to canonicalization.
    let forms = validate_generated_forms(
        "(segment (start 0 0) (end 1 0) (width 0.2) (layer \"F.Cu\") (net 0))",
        &[],
    )
    .unwrap();
    assert_eq!(
        forms,
        ["(segment (start 0 0) (end 1 0) (width 0.2) (layer \"F.Cu\") (net 0))"]
    );
}

#[test]
fn validate_forms_restores_kicad_escapes_with_backslashes() {
    // A backslash escape keeps the full restore path: `\n` re-interprets to
    // a newline for canonicalization, then re-escapes for KiCad output.
    let forms =
        validate_generated_forms("(gr_text \"a\\nb\" (at 0 0) (layer \"F.SilkS\"))", &[]).unwrap();
    assert_eq!(forms, ["(gr_text \"a\\nb\" (at 0 0) (layer \"F.SilkS\"))"]);
}
