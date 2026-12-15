use crate::geometry2d::point_ring_distance;
use crate::mechanical::gasket::*;
use crate::model::*;
use crate::test_support::{
    BodyDetails, assert_close, assert_prepares, body, body_openings, catalogue_definition,
    configuration, definition, part_at, part_full, prepare_body, rect_points, rectangle,
    rectangle_gasket_fixture, switch_document, two_piece_spec,
};

#[test]
fn union_retains_enclosed_voids_and_degenerate_rings_create_no_tracks() {
    let base = rectangle(0., 0., 2., 10.);
    let out = union(
        &[base],
        &[
            rect_points(8., 0., 10., 10.),
            rect_points(1., 0., 9., 2.),
            rect_points(1., 8., 9., 10.),
        ],
    );
    assert_eq!(out.len(), 2);
    assert!(out.iter().any(|ring| ring.hole
        && boardstudio_contracts::polygon_contains(&ring.points, Vec2 { x: 5., y: 5. })));
    for points in [
        vec![],
        vec![Vec2::default()],
        vec![Vec2::default(), Vec2 { x: 1., y: 0. }],
    ] {
        assert!(
            outer_rings(&[Contour {
                points,
                hole: false
            }])
            .is_empty()
        );
    }
}

#[test]
fn all_five_gasket_styles_compile_and_prepare_cleanly() {
    let (base_doc, contours) = rectangle_gasket_fixture();
    for style in [
        GasketStyle::PoronStrip,
        GasketStyle::GasketSock,
        GasketStyle::Tadpole,
        GasketStyle::ORing,
        GasketStyle::LeafSpring,
    ] {
        let mut document = base_doc.clone();
        document.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Gasket {
            style,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_screws(),
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        };
        let assembly = crate::mechanical::resolve(&document, &contours);
        assert!(
            !assembly.generation_blocked,
            "style {style:?} blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            !assembly
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:gasket-style-fallback"),
            "style {style:?} emitted fallback warning"
        );
        assert_prepares(&assembly);
        for id in ["bottom", "top-case"] {
            assert!(!body(&assembly, id).body.ops.is_empty(), "{style:?} / {id}");
        }

        let gasket_bodies: Vec<_> = assembly
            .case
            .bodies
            .iter()
            .filter(|b| b.body.role == BodyRole::GasketElement)
            .collect();
        assert!(
            !gasket_bodies.is_empty(),
            "style {style:?} missing GasketElement bodies"
        );

        match style {
            GasketStyle::PoronStrip => {
                assert!(gasket_bodies.iter().any(|b| b.body.id.ends_with(":lower")));
                assert!(gasket_bodies.iter().any(|b| b.body.id.ends_with(":upper")));
                assert!(
                    assembly
                        .generated_materials
                        .iter()
                        .any(|m| m.id.starts_with("foam:"))
                );
            }
            GasketStyle::GasketSock => {
                assert!(gasket_bodies.iter().any(|b| b.body.id.ends_with(":sock")));
                assert!(
                    gasket_bodies
                        .iter()
                        .any(|b| b.body.id.ends_with(":sock-upper"))
                );
                assert!(
                    gasket_bodies
                        .iter()
                        .any(|b| b.body.id.ends_with(":sock-cap"))
                );
                assert!(
                    assembly
                        .generated_materials
                        .iter()
                        .all(|m| m.material.as_deref() == Some("Silicone gasket sock"))
                );
            }
            GasketStyle::Tadpole => {
                assert!(
                    gasket_bodies
                        .iter()
                        .any(|b| b.body.id.ends_with(":tadpole"))
                );
                assert!(
                    gasket_bodies
                        .iter()
                        .any(|b| b.body.id.ends_with(":tadpole-stem"))
                );
                assert!(
                    gasket_bodies
                        .iter()
                        .any(|b| b.body.id.ends_with(":tadpole-upper"))
                );
                assert!(
                    assembly
                        .generated_materials
                        .iter()
                        .all(|m| m.material.as_deref() == Some("Silicone tadpole pin"))
                );
                assert!(
                    assembly.plate_contours.iter().any(|c| c.hole),
                    "Tadpole plate should have circular pin holes"
                );
            }
            GasketStyle::ORing => {
                assert_eq!(gasket_bodies.len(), 1);
                assert_eq!(gasket_bodies[0].body.id, "gasket:o-ring");
                assert!(
                    assembly
                        .generated_materials
                        .iter()
                        .any(|m| m.material.as_deref() == Some("Silicone O-ring"))
                );
                let bottom = body(&assembly, "bottom");
                let prepared = prepare_body(bottom);
                let details = BodyDetails::new(&prepared);
                assert!(
                        details
                            .features
                            .iter()
                            .any(|f| matches!(&f.kind, crate::case::readers::OpFeatureKind::SupportPrism { .. } if f.id.starts_with("retainer:")))
                    );
                // B4: Closure lands must remain outside every O-ring relief channel opening.
                let gasket_openings: Vec<_> = details
                    .openings
                    .iter()
                    .filter(|detail| detail.semantic == Some(FeatureSemantic::GasketSeat))
                    .map(|detail| &detail.opening)
                    .collect();
                for feature in details.features {
                    if let crate::case::readers::OpFeatureKind::RoundSeat { at, .. } = &feature.kind
                        && feature.id.starts_with("closure:")
                    {
                        assert!(
                            gasket_openings.iter().all(|opening| {
                                !boardstudio_contracts::polygon_contains(&opening.points, *at)
                            }),
                            "O-ring channel must not cut away closure land {} at {at:?}",
                            feature.id
                        );
                    }
                }
            }
            GasketStyle::LeafSpring => {
                assert!(gasket_bodies.iter().any(|b| b.body.id.ends_with(":lower")));
                assert!(
                    assembly
                        .generated_materials
                        .iter()
                        .all(|m| m.material.as_deref() == Some("Leaf-spring gasket pad"))
                );
                assert!(
                    assembly
                        .plate_contours
                        .iter()
                        .any(|c| !c.hole && c.points.len() > 4),
                    "Leaf-spring plate should have relief slot notches"
                );
            }
        }
    }
}

#[test]
fn poron_strip_honours_two_piece_bezel_top_height() {
    let (mut document, contours) = rectangle_gasket_fixture();
    document.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: Some(TwoPieceSpec {
            bezel_top_height: 15.0,
            ..two_piece_spec(3.0, None, None)
        }),
    };
    let assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let top = body(&assembly, "top-case");
    // `bezel_top_height` is measured from `pcb_top = 0.0` (M2).
    assert!(top.body.z.unwrap() + top.body.thickness >= 15.0 - 1e-9);
}

#[test]
fn triangular_and_concave_l_shaped_outlines_generate_gaskets_without_four_side_error() {
    let (base_doc, _) = rectangle_gasket_fixture();
    let mut doc = base_doc;
    doc.parts.clear();
    doc.layouts.clear();
    let cases = [
        (
            "triangle",
            vec![Contour {
                hole: false,
                points: vec![
                    Vec2 { x: 0., y: 0. },
                    Vec2 { x: 160., y: 0. },
                    Vec2 { x: 80., y: 140. },
                ],
            }],
        ),
        (
            "L-shape",
            vec![Contour {
                hole: false,
                points: vec![
                    Vec2 { x: 0., y: 0. },
                    Vec2 { x: 180., y: 0. },
                    Vec2 { x: 180., y: 70. },
                    Vec2 { x: 90., y: 70. },
                    Vec2 { x: 90., y: 140. },
                    Vec2 { x: 0., y: 140. },
                ],
            }],
        ),
    ];
    for (label, contours) in cases {
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "{label} blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            !assembly
                .diagnostics
                .iter()
                .any(|d| d.id.starts_with("gasket-coverage:"))
        );
        assert_prepares(&assembly);
    }
}

#[test]
fn stepped_outline_fits_balanced_gaskets_between_automatic_closures() {
    let (mut doc, _) = rectangle_gasket_fixture();
    let mut config = crate::mechanical::profiles::default_configuration(&doc, "board").unwrap();
    config.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    doc.mechanical = Some(config);
    let contour = Contour {
        hole: false,
        points: [
            (0., 0.),
            (102., 0.),
            (102., 20.),
            (68., 20.),
            (68., 40.),
            (34., 40.),
            (34., 60.),
            (0., 60.),
        ]
        .map(|(x, y)| Vec2 { x, y })
        .to_vec(),
    };
    let assembly = crate::mechanical::resolve(&doc, std::slice::from_ref(&contour));
    assert_prepares(&assembly);
    assert_eq!(assembly.suggested_mounts.len(), 4);
    let normals: Vec<_> = assembly.gasket_supports.iter().map(|s| s.normal).collect();
    assert!(has_balanced_perimeter_coverage(&normals));

    // Pin each generated pad at the location the editor showed. The compiler
    // must keep the recovered screw layout and reproduce each accepted pad.
    for support in &assembly.gasket_supports {
        doc.mechanical.as_mut().unwrap().gasket_supports = vec![MechanicalGasketAnchor {
            id: support.id.clone(),
            region_id: support.region_id.clone(),
            outline_key: support.outline_key.clone(),
            anchor: support.anchor,
            length: Some(support.length),
            width: Some(support.width),
            unlinked: support.unlinked,
            placement: Some(GasketPlacement::User),
        }];
        let pinned = crate::mechanical::resolve(&doc, std::slice::from_ref(&contour));
        assert_prepares(&pinned);
        assert_eq!(pinned.suggested_mounts, assembly.suggested_mounts);
        let regenerated = pinned
            .gasket_supports
            .iter()
            .find(|s| s.id == support.id)
            .unwrap();
        assert_eq!(regenerated.length, support.length);
        assert!((regenerated.anchor - support.anchor).abs() < 1e-6);
    }
}

fn cherish_compression() -> GasketCompressionSpec {
    GasketCompressionSpec {
        free_thickness_mm: 2.0,
        preload_ratio: 0.15,
        downward_travel_mm: 0.25,
        upward_travel_mm: 0.2,
        tolerance_mm: 0.05,
        max_compression_ratio: 0.5,
        lateral_clearance_mm: 0.5,
        hard_stop_clearance_mm: 0.4,
    }
}

fn cherish_magnets() -> CaseClosureSpec {
    CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.15,
        min_per_half: 4,
    }
}

/// Cherish-75-style floating-PCB board: double-wing tabs on opposing long
/// edges plus five internal flex slots.
fn cherish_document(plate_mode: PlateMode) -> (ProjectDoc, Vec<Contour>) {
    let mut switch = definition("switch", "switch", None);
    switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    let mut tab = catalogue_definition("boardstudio/gasket_tab");
    tab.generator
        .as_mut()
        .unwrap()
        .parameters
        .insert("profile".into(), serde_json::json!("double-wing"));
    let tab_id = tab.id.clone();
    let mut doc = switch_document(
        vec![
            part_at("a", "switch", 30.0, 30.0),
            part_at("b", "switch", 60.0, 30.0),
            part_at("c", "switch", 90.0, 30.0),
            part_full("tab-bottom", &tab_id, "GT1", 60.0, 0.0, 180.0, Side::Front),
            part_full("tab-top", &tab_id, "GT2", 60.0, 60.0, 0.0, Side::Front),
        ],
        vec![switch, tab],
    );
    doc.flex_slots.insert(
        "board".into(),
        (0..5)
            .map(|slot| FlexSlotSpec {
                id: format!("flex-{slot}"),
                start: Vec2 {
                    x: 20. + slot as f64 * 20.,
                    y: 20.,
                },
                end: Vec2 {
                    x: 20. + slot as f64 * 20.,
                    y: 40.,
                },
                width_mm: 0.762,
                end_radius_mm: 0.381,
            })
            .collect(),
    );
    doc.outline.push(OutlineFeature::Rect {
        anchor_part_id: None,
        id: "board-outline".into(),
        center: Vec2 { x: 60.0, y: 30.0 },
        size: Vec2 { x: 120.0, y: 60.0 },
        radius: 0.0,
        rotation: None,
        operation: Operation::Add,
    });
    doc.boards[0].outline_ids.push("board-outline".into());
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode,
        compression: cherish_compression(),
        closure: cherish_magnets(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    doc.mechanical = Some(config);
    (doc, vec![rectangle(0.0, 0.0, 120.0, 60.0)])
}

fn step_rabbet(shell: &CaseIR) -> (f64, f64, f64) {
    shell
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::StepRabbet {
                z_min,
                z_max,
                inset,
                ..
            } => Some((*z_min, *z_max, *inset)),
            _ => None,
        })
        .expect("StepRabbet op")
}

#[test]
fn cherish_floating_pcb_gasket_seats_magnets_step_and_hard_stops() {
    for (plate_mode, bezel_top, with_plate) in [
        (PlateMode::Plated, 8.5, true),
        (PlateMode::Plateless, 8.0, false),
    ] {
        let (doc, contours) = cherish_document(plate_mode);
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "{plate_mode:?} blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .all(|finding| finding.severity != Severity::Error),
            "{plate_mode:?} errors: {:?}",
            assembly.diagnostics
        );
        // Opposed Poron seats around the PCB at -3.30 / +1.70 (2.0 mm @
        // 15% preload), locking a rigid 5.00 mm seat-to-seat gap.
        let lowers: Vec<_> = assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.id.ends_with(":lower"))
            .collect();
        let uppers: Vec<_> = assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.id.ends_with(":upper"))
            .collect();
        assert_eq!(lowers.len(), 4, "{plate_mode:?} lower pads");
        assert_eq!(lowers.len(), uppers.len(), "{plate_mode:?} pad pairs");
        for pad in &lowers {
            assert_close(pad.body.z.unwrap(), -3.3);
            assert_close(pad.body.thickness, 1.7);
            assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::LowerGasket));
        }
        for pad in &uppers {
            assert_close(pad.body.z.unwrap(), 0.0);
            assert_close(pad.body.thickness, 1.7);
            assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::UpperGasket));
        }
        let lower_seat = lowers[0].body.z.unwrap();
        let upper_seat = uppers[0].body.z.unwrap() + uppers[0].body.thickness;
        assert_close(upper_seat - lower_seat, 5.0);

        // Magnetic closure lowers to exact shells: opposed blind pockets
        // plus the interlocking 3.0 mm alignment step.
        let bottom = body(&assembly, "bottom");
        let top = body(&assembly, "top-case");
        assert_close(top.body.z.unwrap(), 1.7);
        assert_close(top.body.z.unwrap() + top.body.thickness, bezel_top);
        let lower_pockets: Vec<_> = bottom
                .body
                .ops
                .iter()
                .filter(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("magnet-pocket-lower:")))
                .collect();
        assert!(lower_pockets.len() >= 4, "magnet sites per half");
        for op in &lower_pockets {
            let BodyOp::SubtractCylinder {
                radius,
                z_min,
                z_max,
                ..
            } = op
            else {
                unreachable!()
            };
            assert_close(radius * 2., 3.1);
            assert_close(*z_min, -0.4);
            assert_close(*z_max, 1.7);
        }
        assert!(top.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractCylinder { id, z_min, z_max, .. }
            if id.starts_with("magnet-pocket-upper:")
                && (*z_min - 1.7).abs() < 1e-9
                && (*z_max - 3.8).abs() < 1e-9
        )));
        let (bottom_step, top_step) = (step_rabbet(bottom), step_rabbet(top));
        assert_close(bottom_step.0, 1.7);
        assert_close(bottom_step.1, 4.7);
        assert_close(bottom_step.2, 1.0);
        assert_close(top_step.0, 1.7);
        assert_close(top_step.1, 4.85);
        assert_close(top_step.2, -1.15);

        // Floor hard stops bottom out at full downward travel.
        let stops: Vec<_> = bottom
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::UnionPrism { id, z_max, .. } if id.starts_with("hard-stop:") => {
                    Some(*z_max)
                }
                _ => None,
            })
            .collect();
        assert!(!stops.is_empty(), "hard-stop bosses");
        for z_top in stops {
            assert_close(z_top, -1.85);
        }

        // The optional switch plate floats on the switches: it never
        // inherits PCB tabs and clears the bezel inner wall by 1.0 mm.
        let plates: Vec<_> = assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.id == "plate")
            .collect();
        assert_eq!(plates.len(), usize::from(with_plate));
        if with_plate {
            for tip in [Vec2 { x: 60.0, y: -4.0 }, Vec2 { x: 60.0, y: 64.0 }] {
                assert!(
                    !crate::geometry2d::inside_outline(tip, &assembly.plate_contours),
                    "tab tip {tip:?} leaks onto the plate"
                );
            }
            let holes: Vec<_> = top
                .contours
                .iter()
                .filter(|ring| ring.hole)
                .cloned()
                .collect();
            assert!(!holes.is_empty());
            let mut gap = f64::INFINITY;
            for ring in plates[0].contours.iter().filter(|ring| !ring.hole) {
                for point in &ring.points {
                    for hole in &holes {
                        gap = gap.min(point_ring_distance(*point, &hole.points));
                    }
                }
            }
            assert!(gap >= 1.0 - 1e-6, "floating plate gap {gap}");
        } else {
            assert!(assembly.plate_contours.is_empty());
            assert!(assembly.nominal_plate_contours.is_empty());
        }
        assert_prepares(&assembly);
    }
}

#[test]
fn cherish_floating_pcb_gasket_resolves_with_default_acoustic_foam() {
    for plate_mode in [PlateMode::Plated, PlateMode::Plateless] {
        let (mut doc, contours) = cherish_document(plate_mode);
        let config = doc.mechanical.as_mut().unwrap();
        config.plate_foam_thickness =
            crate::mechanical::default_plate_foam_thickness(config.plate_to_pcb);
        config.bottom_foam_thickness = crate::mechanical::DEFAULT_BOTTOM_FOAM_THICKNESS;
        assert_eq!(config.plate_foam_thickness, 3.0);
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked
                && assembly
                    .diagnostics
                    .iter()
                    .all(|finding| finding.severity != Severity::Error),
            "{plate_mode:?} with default foam: {:?}",
            assembly.diagnostics
        );
        let has_body = |id: &str| assembly.case.bodies.iter().any(|entry| entry.body.id == id);
        // Bottom foam always resolves; plate foam follows the plate
        // itself, so plateless builds omit it even at the default
        // thickness. Zero errors above also covers the gasket motion
        // foam-clearance and final validation inside `generate`.
        assert!(has_body("bottom-foam"), "{plate_mode:?} bottom foam");
        assert_eq!(has_body("plate-foam"), plate_mode == PlateMode::Plated);
        assert_eq!(
            assembly.stack.iter().any(|layer| layer.id == "plate-foam"),
            plate_mode == PlateMode::Plated
        );
        assert_prepares(&assembly);
    }
}

#[test]
fn blossom_plate_tab_gasket_seats_and_outboard_screw_closure() {
    let (mut doc, contours) = switched_board();
    gasket_configured(
        &mut doc,
        GasketStyle::PoronStrip,
        GasketCarrier::Plate,
        PlateMode::Plated,
        GasketCompressionSpec::poron_default(),
        CaseClosureSpec::default_screws(),
        None,
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    assert!(
        assembly
            .diagnostics
            .iter()
            .all(|finding| finding.severity != Severity::Error)
    );
    // Plate tabs seat at +1.80 / +6.70 around the switch plate.
    let lower = body(&assembly, "bottom");
    let pads: Vec<_> = assembly
        .case
        .bodies
        .iter()
        .filter(|entry| entry.body.role == BodyRole::GasketElement)
        .collect();
    assert!(!pads.is_empty());
    for pad in &pads {
        if pad.body.id.ends_with(":lower") {
            assert_close(pad.body.z.unwrap(), 1.8);
            assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::LowerGasket));
        } else if pad.body.id.ends_with(":upper") {
            assert_close(pad.body.z.unwrap(), 5.0);
            assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::UpperGasket));
        } else {
            panic!("unexpected pad body {}", pad.body.id);
        }
        assert_close(pad.body.thickness, 1.7);
    }
    // Outboard bottom-entry screws with blind upper receivers.
    assert!(
        BodyDetails::read_features(&lower.body).any(|feature| matches!(
            &feature.kind,
            crate::case::readers::OpFeatureKind::RoundSeat { .. }
            if feature.id.starts_with("bore:")
        ))
    );
    let top = body(&assembly, "top-case");
    assert!(
        BodyDetails::read_features(&top.body).any(|feature| matches!(
            &feature.kind,
            crate::case::readers::OpFeatureKind::RoundSeat { .. }
            if feature.id.starts_with("insert:") || feature.id.starts_with("tap:")
        ))
    );
    assert!(
        assembly
            .generated_hardware
            .iter()
            .any(|hardware| hardware.id.starts_with("screw:"))
    );
    assert_prepares(&assembly);
}

fn switched_board() -> (ProjectDoc, Vec<Contour>) {
    let mut switch = definition("switch", "switch", None);
    switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    let doc = switch_document(
        vec![
            part_at("a", "switch", 30.0, 30.0),
            part_at("b", "switch", 60.0, 30.0),
            part_at("c", "switch", 90.0, 30.0),
        ],
        vec![switch],
    );
    (doc, vec![rectangle(0.0, 0.0, 120.0, 60.0)])
}

fn gasket_configured(
    doc: &mut ProjectDoc,
    style: GasketStyle,
    carrier: GasketCarrier,
    plate_mode: PlateMode,
    compression: GasketCompressionSpec,
    closure: CaseClosureSpec,
    two_piece: Option<TwoPieceSpec>,
) {
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::Gasket {
        style,
        carrier,
        plate_mode,
        compression,
        closure,
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece,
    };
    doc.mechanical = Some(config);
}

#[test]
fn gasket_parting_seam_splits_shells_without_moving_seats() {
    let (mut doc, contours) = switched_board();
    gasket_configured(
        &mut doc,
        GasketStyle::PoronStrip,
        GasketCarrier::Plate,
        PlateMode::Plated,
        GasketCompressionSpec::poron_default(),
        CaseClosureSpec::default_screws(),
        Some(TwoPieceSpec {
            bezel_top_height: 8.5,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: Some(5.0),
            lip: None,
            blocker: None,
            overlap: None,
        }),
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    // Shells split at the authored seam while pad seats stay solved.
    let bottom = body(&assembly, "bottom");
    let top = body(&assembly, "top-case");
    let wall_top = bottom.body.extrude_z_span().unwrap().1;
    assert_close(wall_top, 5.0);
    assert_close(top.body.z.unwrap(), 5.0);
    for pad in assembly
        .case
        .bodies
        .iter()
        .filter(|entry| entry.body.role == BodyRole::GasketElement)
    {
        if pad.body.id.ends_with(":lower") {
            assert_close(pad.body.z.unwrap(), 1.8);
        } else if pad.body.id.ends_with(":upper") {
            assert_close(pad.body.z.unwrap(), 5.0);
        }
    }
    // The split pad pockets void across the seam in the upper shell.
    assert!(
        body_openings(top)
            .iter()
            .any(|opening| opening.z <= 5.0 && opening.z + opening.height >= 6.7 - 1e-9),
        "upper shell voids the split pockets"
    );
    assert_prepares(&assembly);

    // A seam outside the pad sandwich would unload the preload: reject it.
    for seam in [0.0, 7.0] {
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            GasketCompressionSpec::poron_default(),
            CaseClosureSpec::default_screws(),
            Some(TwoPieceSpec {
                bezel_top_height: 8.5,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                parting_seam_z: Some(seam),
                lip: None,
                blocker: None,
                overlap: None,
            }),
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            assembly.generation_blocked,
            "seam {seam} must block: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|finding| finding.id == "mechanical:gasket-layout"),
            "seam {seam}: {:?}",
            assembly.diagnostics
        );
    }
}

#[test]
fn gasket_two_piece_bezel_margin_and_blocker_shape_the_bezel() {
    let (mut doc, contours) = switched_board();
    doc.parts.retain(|part| part.id != "b");
    doc.boards[0].part_ids.retain(|id| id != "b");
    gasket_configured(
        &mut doc,
        GasketStyle::PoronStrip,
        GasketCarrier::Plate,
        PlateMode::Plated,
        GasketCompressionSpec::poron_default(),
        CaseClosureSpec::default_screws(),
        Some(TwoPieceSpec {
            bezel_top_height: 8.5,
            bezel_margin: 4.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: Some(BlockerSpec {
                gap_mm: 1.0,
                blocked_regions: vec![rect_points(51.0, 21.0, 75.0, 39.0)],
            }),
            overlap: None,
        }),
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    let bottom = body(&assembly, "bottom");
    let (outer_lo, outer_hi) = crate::geometry2d::contour_bounds(&bottom.contours);
    let cavity_ring = bottom
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::SubtractPrism { id, ring, .. } if id.starts_with("cavity:") => Some(ring),
            _ => None,
        })
        .expect("bottom cavity ring");
    let (cav_lo, cav_hi) = crate::geometry2d::points_bounds(
        &boardstudio_core_kernel::geometry::tessellate_exact_ring(cavity_ring, 0.005),
    );
    assert_close(cav_lo.x - outer_lo.x, 4.0);
    assert_close(outer_hi.x - cav_hi.x, 4.0);
    assert_close(cav_lo.y - outer_lo.y, 4.0);
    assert_close(outer_hi.y - cav_hi.y, 4.0);
    // The blocked middle switch stays solid while its neighbors open.
    let top = body(&assembly, "top-case");
    assert!(crate::geometry2d::inside_outline(
        Vec2 { x: 60.0, y: 30.0 },
        &top.contours
    ));
    for open in [Vec2 { x: 30.0, y: 30.0 }, Vec2 { x: 90.0, y: 30.0 }] {
        assert!(
            !crate::geometry2d::inside_outline(open, &top.contours),
            "key window stays open above {open:?}"
        );
    }
    assert_prepares(&assembly);
}

#[test]
fn gasket_alignment_lip_lowers_to_stepped_exact_shells() {
    let (mut doc, contours) = switched_board();
    gasket_configured(
        &mut doc,
        GasketStyle::PoronStrip,
        GasketCarrier::Plate,
        PlateMode::Plated,
        GasketCompressionSpec::poron_default(),
        CaseClosureSpec::default_screws(),
        Some(TwoPieceSpec {
            bezel_top_height: 8.5,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: Some(AlignmentLipSpec {
                width: 1.0,
                height: 0.8,
                radial_clearance: 0.2,
                vertical_clearance: 0.15,
            }),
            blocker: None,
            overlap: None,
        }),
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    // The upper gasket seat doubles as the default parting plane.
    let seam = 5.0 + 2.0 * (1.0 - 0.15);
    let (z_min, z_max, inset) = step_rabbet(body(&assembly, "bottom"));
    assert_close(z_min, seam);
    assert_close(z_max, seam + 0.8);
    assert_close(inset, 1.0);
    let (z_min, z_max, inset) = step_rabbet(body(&assembly, "top-case"));
    assert_close(z_min, seam);
    assert_close(z_max, seam + 0.95);
    assert_close(inset, -1.2);
    assert_prepares(&assembly);
}

#[test]
fn plateless_validates_switch_and_stabilizer_retention() {
    let (mut doc, contours) = switched_board();
    doc.parts[0].properties = Some(
        [("pins".to_string(), serde_json::json!(3))]
            .into_iter()
            .collect(),
    );
    let mut config = configuration("board");
    let mut stab_profile = crate::test_support::profile("switch");
    stab_profile.cutouts = vec![rect_points(-3.0, -1.5, 3.0, 1.5)];
    config.stabilizers = Some(vec![MechanicalStabilizerOverride {
        profile: Some(stab_profile),
        part_id: "a".into(),
        kind: MechanicalStabilizerKind::PlateMount,
        units: 2.0,
        rotation: None,
    }]);
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plateless,
        compression: cherish_compression(),
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    doc.mechanical = Some(config);
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    for id in ["plateless-switch-retention", "plateless-stabilizers"] {
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|finding| finding.id == id && finding.severity == Severity::Warning),
            "missing {id}: {:?}",
            assembly.diagnostics
        );
    }
    // Synthesized tabs keep an untabbed board compiling cleanly.
    assert!(
        assembly
            .gasket_supports
            .iter()
            .all(|support| support.placement == Some(GasketPlacement::Generated))
    );
    assert!(!assembly.gasket_supports.is_empty());
}

#[test]
fn oring_builds_one_interfering_ring_per_physical_half() {
    let mut switch = definition("switch", "switch", None);
    switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    let mut doc = switch_document(
        vec![
            part_at("a", "switch", 20.0, 30.0),
            part_at("b", "switch", 40.0, 30.0),
            part_at("c", "switch", 110.0, 30.0),
            part_at("d", "switch", 130.0, 30.0),
        ],
        vec![switch],
    );
    let contours = vec![
        rectangle(0.0, 0.0, 60.0, 60.0),
        rectangle(90.0, 0.0, 150.0, 60.0),
    ];
    gasket_configured(
        &mut doc,
        GasketStyle::ORing,
        GasketCarrier::Plate,
        PlateMode::Plated,
        GasketCompressionSpec::poron_default(),
        CaseClosureSpec::default_screws(),
        None,
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    let cords: Vec<_> = assembly
        .case
        .bodies
        .iter()
        .filter(|entry| entry.body.id.starts_with("gasket:o-ring"))
        .collect();
    assert_eq!(cords.len(), 2);
    for cord in &cords {
        let outer: Vec<_> = cord.contours.iter().filter(|ring| !ring.hole).collect();
        let holes: Vec<_> = cord.contours.iter().filter(|ring| ring.hole).collect();
        assert_eq!(outer.len(), 1);
        assert_eq!(holes.len(), 1);
        let width = |points: &[Vec2]| {
            points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max)
                - points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min)
        };
        // Ø2.0 cord biting the carrier edge by 0.30 mm/side.
        assert!((width(&outer[0].points) - width(&holes[0].points) - 4.0).abs() < 0.05);
        assert_eq!(cord.body.explosion_group, Some(ExplosionGroup::LowerGasket));
    }
    let materials: Vec<_> = assembly
        .generated_materials
        .iter()
        .filter(|material| material.material.as_deref() == Some("Silicone O-ring"))
        .collect();
    assert_eq!(materials.len(), 2);
    assert!(
        materials
            .iter()
            .all(|material| material.notes.contains("radial interference"))
    );
    crate::case::prepare(&assembly.case).unwrap();
}

#[test]
fn magnet_closure_honors_per_half_minimum_and_blind_roofs() {
    let (mut doc, contours) = switched_board();
    gasket_configured(
        &mut doc,
        GasketStyle::PoronStrip,
        GasketCarrier::Plate,
        PlateMode::Plated,
        GasketCompressionSpec::poron_default(),
        CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 6,
        },
        None,
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    assert_eq!(
        assembly
            .suggested_mounts
            .iter()
            .filter(|closure| closure.kind == ClosureMountKind::Magnet)
            .count(),
        6
    );
    // Every pocket keeps a 1.0 mm blind roof below the bezel top.
    let top = body(&assembly, "top-case");
    let bezel_top = top.body.z.unwrap() + top.body.thickness;
    for op in top.body.ops.iter() {
        if let BodyOp::SubtractCylinder { z_max, .. } = op {
            assert!(*z_max <= bezel_top - 1.0 + 1e-9);
        }
    }
    assert_prepares(&assembly);
}

#[test]
fn screw_lands_clear_the_swept_tab_envelope() {
    let (mut doc, contours) = switched_board();
    gasket_configured(
        &mut doc,
        GasketStyle::PoronStrip,
        GasketCarrier::Pcb,
        PlateMode::Plated,
        cherish_compression(),
        CaseClosureSpec::default_screws(),
        None,
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    // Closure rails stay outside the swept PCB + tab + lateral envelope.
    let bottom = body(&assembly, "bottom");
    let lands: Vec<_> = BodyDetails::read_features(&bottom.body)
        .filter_map(|detail| {
            let crate::case::readers::OpFeatureKind::SupportPrism { points, .. } = &detail.kind
            else {
                return None;
            };
            detail.id.starts_with("land:").then(|| (*points).clone())
        })
        .collect();
    assert!(!lands.is_empty());
    for land in lands {
        for point in land {
            let dist = contours
                .iter()
                .map(|ring| point_ring_distance(point, &ring.points))
                .fold(f64::INFINITY, f64::min);
            assert!(
                dist >= 0.5 - 1e-6,
                "closure land intrudes into the swept envelope"
            );
        }
    }
    assert_prepares(&assembly);
}

#[test]
fn split_floating_pcb_gasket_synthesizes_tabs_and_magnets_per_half() {
    let mut switch = definition("switch", "switch", None);
    switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    let mut doc = switch_document(
        vec![
            part_at("a", "switch", 30.0, 30.0),
            part_at("b", "switch", 120.0, 30.0),
        ],
        vec![switch],
    );
    gasket_configured(
        &mut doc,
        GasketStyle::PoronStrip,
        GasketCarrier::Pcb,
        PlateMode::Plated,
        cherish_compression(),
        cherish_magnets(),
        None,
    );
    let contours = vec![
        rectangle(0.0, 0.0, 60.0, 60.0),
        rectangle(90.0, 0.0, 150.0, 60.0),
    ];
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    assert!(
        assembly
            .diagnostics
            .iter()
            .all(|finding| finding.severity != Severity::Error),
        "errors: {:?}",
        assembly.diagnostics
    );
    // Four canonical tabs and four magnet sites per physical half.
    assert_eq!(assembly.gasket_supports.len(), 8);
    assert_eq!(
        assembly
            .suggested_mounts
            .iter()
            .filter(|closure| closure.kind == ClosureMountKind::Magnet)
            .count(),
        8
    );
    for pad in assembly
        .case
        .bodies
        .iter()
        .filter(|entry| entry.body.role == BodyRole::GasketElement)
    {
        if pad.body.id.ends_with(":lower") {
            assert_close(pad.body.z.unwrap(), -3.3);
        } else if pad.body.id.ends_with(":upper") {
            assert_close(pad.body.z.unwrap(), 0.0);
        }
    }
    assert_prepares(&assembly);
}

#[test]
fn switching_gasket_carrier_pcb_to_plate_and_back_preserves_saved_pcb_tab_supports() {
    let (mut doc, contours) = switched_board();
    doc.outline.push(OutlineFeature::Polygon {
        id: "base-perimeter".into(),
        anchor_part_id: None,
        points: contours[0].points.clone(),
        operation: Operation::Add,
    });
    doc.boards[0].outline_ids.push("base-perimeter".into());
    let tab = catalogue_definition("boardstudio/gasket_tab");
    for (id, reference, x, y, rotation) in [
        ("gasket-tab/1", "GT1", 60., 60., 0.),
        ("gasket-tab/2", "GT2", 120., 30., 270.),
    ] {
        doc.parts.push(part_full(
            id,
            &tab.id,
            reference,
            x,
            y,
            rotation,
            Side::Front,
        ));
        doc.boards[0].part_ids.push(id.into());
    }
    doc.definitions.push(tab);
    gasket_configured(
        &mut doc,
        GasketStyle::PoronStrip,
        GasketCarrier::Pcb,
        PlateMode::Plated,
        cherish_compression(),
        CaseClosureSpec::default_screws(),
        None,
    );
    let set_carrier = |doc: &mut ProjectDoc, new_carrier| {
        let EnclosureArchitecture::Gasket { carrier, .. } =
            &mut doc.mechanical.as_mut().unwrap().architecture
        else {
            panic!("configured gasket architecture");
        };
        *carrier = new_carrier;
    };
    let config = doc.mechanical.as_mut().unwrap();
    // Allow the physical PCB tabs to clear the cavity with either carrier.
    config.clearance = 1.2;
    let EnclosureArchitecture::Gasket { pad, .. } = &mut config.architecture else {
        panic!("configured gasket architecture");
    };
    pad.auto_size = false;
    pad.length_mm = crate::mechanical::rules::MIN_GASKET_SUPPORT_LENGTH_MM;
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let saved: Vec<_> = assembly
        .gasket_supports
        .iter()
        .filter(|support| support.id.contains(":gasket-tab/"))
        .map(|support| MechanicalGasketAnchor {
            id: support.id.clone(),
            region_id: support.region_id.clone(),
            outline_key: support.outline_key.clone(),
            anchor: support.anchor,
            length: Some(support.length),
            width: Some(support.width),
            placement: Some(GasketPlacement::User),
            unlinked: support.unlinked,
        })
        .collect();
    assert_eq!(saved.len(), 2);
    doc.mechanical.as_mut().unwrap().gasket_supports = saved.clone();

    set_carrier(&mut doc, GasketCarrier::Plate);
    let plate = crate::mechanical::resolve(&doc, &contours);
    assert!(!plate.generation_blocked, "{:?}", plate.diagnostics);
    assert!(
        plate
            .diagnostics
            .iter()
            .all(|d| d.severity != Severity::Error)
    );
    assert!(!plate.gasket_supports.is_empty());
    assert!(
        plate
            .gasket_supports
            .iter()
            .all(|s| !s.id.contains(":gasket-tab/"))
    );
    crate::case::prepare(&plate.case).unwrap();
    assert_eq!(doc.mechanical.as_ref().unwrap().gasket_supports, saved);

    set_carrier(&mut doc, GasketCarrier::Pcb);
    let restored = crate::mechanical::resolve(&doc, &contours);
    assert!(!restored.generation_blocked, "{:?}", restored.diagnostics);
    assert_eq!(restored.gasket_supports.len(), saved.len());
    for anchor in saved {
        let support = restored
            .gasket_supports
            .iter()
            .find(|s| s.id == anchor.id)
            .unwrap();
        assert_eq!(support.region_id, anchor.region_id);
        assert_eq!(support.outline_key, anchor.outline_key);
        assert_eq!(support.anchor, anchor.anchor);
        assert_eq!(Some(support.length), anchor.length);
        assert_eq!(Some(support.width), anchor.width);
        assert_eq!(support.placement, anchor.placement);
    }
    crate::case::prepare(&restored.case).unwrap();
}

#[test]
fn invalid_carrier_style_combinations_error_actionably() {
    for (style, carrier, plate_mode) in [
        (
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plateless,
        ),
        (GasketStyle::Tadpole, GasketCarrier::Pcb, PlateMode::Plated),
        (
            GasketStyle::LeafSpring,
            GasketCarrier::Pcb,
            PlateMode::Plated,
        ),
    ] {
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            style,
            carrier,
            plate_mode,
            if carrier == GasketCarrier::Pcb {
                cherish_compression()
            } else {
                GasketCompressionSpec::poron_default()
            },
            CaseClosureSpec::default_screws(),
            None,
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            assembly.generation_blocked,
            "{style:?}/{carrier:?}/{plate_mode:?} must block"
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|finding| finding.id == "mechanical:gasket-layout"
                    && finding.severity == Severity::Error),
            "{style:?}/{carrier:?}/{plate_mode:?}: {:?}",
            assembly.diagnostics
        );
    }
    // A plateless O-ring suspends the PCB directly instead of erroring.
    let (mut doc, contours) = switched_board();
    gasket_configured(
        &mut doc,
        GasketStyle::ORing,
        GasketCarrier::Plate,
        PlateMode::Plateless,
        cherish_compression(),
        CaseClosureSpec::default_screws(),
        None,
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "oring plateless blocked: {:?}",
        assembly.diagnostics
    );
    assert!(assembly.case.bodies.iter().any(
        |entry| entry.body.id == "gasket:o-ring" && (entry.body.z.unwrap() - -3.3).abs() < 1e-9
    ));
}

#[test]
fn unmodeled_closures_warn_and_fall_back_to_screws() {
    for closure in [
        CaseClosureSpec::Screws {
            hardware_id: Some("third-party-m2x6".into()),
            hardware: Box::new(InternalClosureHardware::default_m2()),
        },
        CaseClosureSpec::Snap {
            clip_width_mm: 6.0,
            undercut_mm: 0.4,
        },
    ] {
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            GasketCompressionSpec::poron_default(),
            closure,
            None,
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|finding| finding.id.starts_with("closure-")
                    && finding.severity == Severity::Warning),
            "missing closure fallback warning: {:?}",
            assembly.diagnostics
        );
    }
}

#[test]
fn magnetic_rails_bar_closure_builds_opposed_prism_pockets_for_cnc_and_printed() {
    for (method, expect_arcs) in [(PlateMethod::Printed, false), (PlateMethod::Cnc, true)] {
        let (mut doc, contours) = cherish_document(PlateMode::Plated);
        let config = doc.mechanical.as_mut().unwrap();
        config.method = method.clone();
        config.closure_mounts = Some(vec![ClosureMount::new(
            ClosureMountKind::Screw,
            Mount {
                id: "stale-closure".into(),
                at: Vec2 { x: 60.0, y: 30.0 },
                kind: MountKind::Hole,
                hole_diameter: 2.5,
                boss_diameter: None,
                height: None,
            },
        )]);
        if let EnclosureArchitecture::Gasket { closure, .. } = &mut config.architecture {
            *closure = CaseClosureSpec::default_magnetic_rails();
        }
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "{method:?} blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly.magnetic_rails.len() >= 3,
            "{method:?} expected >= 3 rails, got {}",
            assembly.magnetic_rails.len()
        );
        // Stale closure_mounts must not emit spurious PCB closure drills.
        assert!(
            !assembly.case.bodies.iter().any(|b| b.body.id == "bottom"
                && b.body
                    .ops
                    .iter()
                    .any(|op| op.id().contains("stale-closure"))),
            "{method:?} projected stale closure mount"
        );
        assert!(
            assembly.pcb_mount_requirements.is_empty(),
            "{method:?} projected stale closure mount onto PCB mount requirements: {:?}",
            assembly.pcb_mount_requirements
        );

        let bottom = body(&assembly, "bottom");
        let top = body(&assembly, "top-case");
        let bottom_step = step_rabbet(bottom);
        let top_step = step_rabbet(top);
        assert_close(bottom_step.2, 1.0);
        assert_close(top_step.2, -1.2);

        let lower_rails: Vec<_> = bottom
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractPrism {
                    id,
                    ring,
                    z_min,
                    z_max,
                    semantic,
                } if id.starts_with("magnet-rail-lower:") => {
                    Some((id, ring, *z_min, *z_max, *semantic))
                }
                _ => None,
            })
            .collect();
        let upper_rails: Vec<_> = top
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractPrism {
                    id,
                    ring,
                    z_min,
                    z_max,
                    semantic,
                } if id.starts_with("magnet-rail-upper:") => {
                    Some((id, ring, *z_min, *z_max, *semantic))
                }
                _ => None,
            })
            .collect();
        assert_eq!(lower_rails.len(), assembly.magnetic_rails.len());
        assert_eq!(upper_rails.len(), assembly.magnetic_rails.len());

        let bottom_floor = bottom.body.z.unwrap();
        let top_roof = top.body.z.unwrap() + top.body.thickness;
        for (id, ring, z_min, z_max, semantic) in &lower_rails {
            assert_eq!(*semantic, Some(FeatureSemantic::MagnetRail), "{id}");
            assert!(
                *z_min >= bottom_floor + 1.0 - 1e-6,
                "{id} lower floor violated: z_min={z_min}, floor={bottom_floor}"
            );
            assert!(z_max > z_min);
            let has_arcs = ring
                .segments
                .iter()
                .any(|seg| matches!(seg, RingSegment::Arc { .. }));
            assert_eq!(
                has_arcs, expect_arcs,
                "{method:?} rail {id} arc expectation mismatch"
            );
        }
        for (id, _, z_min, z_max, semantic) in &upper_rails {
            assert_eq!(*semantic, Some(FeatureSemantic::MagnetRail), "{id}");
            assert!(
                *z_max <= top_roof - 1.0 + 1e-6,
                "{id} upper roof violated: z_max={z_max}, roof={top_roof}"
            );
            assert!(z_max > z_min);
        }

        let bom_total: u32 = assembly
            .generated_materials
            .iter()
            .filter(|item| item.id.starts_with("magnet-rail:"))
            .map(|item| item.quantity)
            .sum();
        assert_eq!(bom_total, (assembly.magnetic_rails.len() * 2) as u32);
        assert_prepares(&assembly);
    }
}

#[test]
fn magnetic_rails_disc_array_closure_builds_opposed_round_seats_and_bom() {
    let (mut doc, contours) = cherish_document(PlateMode::Plated);
    let config = doc.mechanical.as_mut().unwrap();
    if let EnclosureArchitecture::Gasket { closure, .. } = &mut config.architecture {
        *closure = CaseClosureSpec::MagneticRails {
            strip_width_mm: 5.0,
            strip_depth_mm: 2.0,
            recess_clearance_mm: 0.10,
            min_wall_mm: 1.0,
            min_segment_length_mm: 15.0,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.20,
            profile: MagneticRailProfile::DiscArray { spacing_mm: 8.0 },
        };
    }
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "disc array blocked: {:?}",
        assembly.diagnostics
    );
    assert!(!assembly.magnetic_rails.is_empty());
    let total_discs: usize = assembly
        .magnetic_rails
        .iter()
        .map(|rail| {
            assert!(
                !rail.disc_centers.is_empty(),
                "rail {} missing discs",
                rail.id
            );
            rail.disc_centers.len()
        })
        .sum();

    let bottom = body(&assembly, "bottom");
    let top = body(&assembly, "top-case");
    let lower_discs: Vec<_> = bottom
        .body
        .ops
        .iter()
        .filter(|op| {
            matches!(
                op,
                BodyOp::SubtractCylinder {
                    id,
                    radius,
                    semantic: Some(FeatureSemantic::MagnetRail),
                    ..
                } if id.starts_with("magnet-rail-disc-lower:") && (*radius * 2.0 - 5.2).abs() < 1e-6
            )
        })
        .collect();
    let upper_discs: Vec<_> = top
        .body
        .ops
        .iter()
        .filter(|op| {
            matches!(
                op,
                BodyOp::SubtractCylinder {
                    id,
                    radius,
                    semantic: Some(FeatureSemantic::MagnetRail),
                    ..
                } if id.starts_with("magnet-rail-disc-upper:") && (*radius * 2.0 - 5.2).abs() < 1e-6
            )
        })
        .collect();
    assert_eq!(lower_discs.len(), total_discs);
    assert_eq!(upper_discs.len(), total_discs);

    let bom_total: u32 = assembly
        .generated_materials
        .iter()
        .filter(|item| item.id.starts_with("magnet-rail:"))
        .map(|item| item.quantity)
        .sum();
    assert_eq!(bom_total, (total_discs * 2) as u32);
    assert_prepares(&assembly);
}

#[test]
fn discrete_magnets_enforce_floor_septum_and_tag_magnet_pocket_semantic() {
    let (mut doc, contours) = cherish_document(PlateMode::Plated);
    if let EnclosureArchitecture::Gasket { closure, .. } =
        &mut doc.mechanical.as_mut().unwrap().architecture
    {
        *closure = CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 4.5,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        };
    }
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "deep magnets blocked: {:?}",
        assembly.diagnostics
    );
    let bottom = body(&assembly, "bottom");
    let top = body(&assembly, "top-case");
    let bottom_floor = bottom.body.z.unwrap();
    let mut lower_count = 0usize;
    for op in &bottom.body.ops {
        if let BodyOp::SubtractCylinder {
            id,
            z_min,
            semantic,
            ..
        } = op
            && id.starts_with("magnet-pocket-lower:")
        {
            lower_count += 1;
            assert_eq!(*semantic, Some(FeatureSemantic::MagnetPocket));
            assert!(
                *z_min >= bottom_floor + 1.0 - 1e-6,
                "magnet floor breach: z_min={z_min}, floor={bottom_floor}"
            );
        }
    }
    assert!(lower_count >= 4);
    assert!(top.body.ops.iter().any(|op| matches!(
        op,
        BodyOp::SubtractCylinder {
            id,
            semantic: Some(FeatureSemantic::MagnetPocket),
            ..
        } if id.starts_with("magnet-pocket-upper:")
    )));
    assert_prepares(&assembly);
}

#[test]
fn magnetic_rails_coexist_with_o_ring_gasket() {
    let (mut doc, contours) = rectangle_gasket_fixture();
    gasket_configured(
        &mut doc,
        GasketStyle::ORing,
        GasketCarrier::Pcb,
        PlateMode::Plateless,
        GasketCompressionSpec::poron_default(),
        CaseClosureSpec::default_magnetic_rails(),
        None,
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "oring + magnetic rails blocked: {:?}",
        assembly.diagnostics
    );
    assert!(
        assembly
            .case
            .bodies
            .iter()
            .any(|entry| entry.body.id == "gasket:o-ring")
    );
    assert!(!assembly.magnetic_rails.is_empty());
    assert_prepares(&assembly);
}

#[test]
fn magnetic_rails_planning_order_user_rails_and_openings() {
    let (mut doc, contours) = cherish_document(PlateMode::Plated);
    if let EnclosureArchitecture::Gasket { closure, .. } =
        &mut doc.mechanical.as_mut().unwrap().architecture
    {
        *closure = CaseClosureSpec::default_magnetic_rails();
    }
    let baseline = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !baseline.generation_blocked,
        "baseline blocked: {:?}",
        baseline.diagnostics
    );
    let seed = baseline
        .magnetic_rails
        .iter()
        .find(|rail| rail.normal.y < -0.5)
        .expect("bottom auto rail")
        .clone();

    let config = doc.mechanical.as_mut().unwrap();
    // Pin a user rail centered on the bottom edge; gasket supports must yield to its exclusion zone.
    config.magnetic_rails = Some(vec![MagneticRailAnchor {
        id: "user-rail:bottom".into(),
        region_id: seed.region_id.clone(),
        outline_key: seed.outline_key.clone(),
        anchor: seed.anchor,
        length: Some(seed.length),
        placement: Some(GasketPlacement::User),
        unlinked: true,
        suppressed: false,
    }]);
    // Add an opening splitting the right edge into short stubs (< 15 mm) that must be dropped.
    config.openings = Some(vec![MechanicalOpening {
        id: "side-port".into(),
        vertices: crate::test_support::rect_points(118.0, 14.0, 132.0, 46.0)
            .into_iter()
            .enumerate()
            .map(|(idx, point)| MechanicalOpeningVertex {
                id: format!("v{idx}"),
                point,
            })
            .collect(),
        z: -5.0,
        height: 15.0,
        next_vertex_identity: 4,
    }]);

    let updated = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !updated.generation_blocked,
        "user rail + opening blocked: {:?}",
        updated.diagnostics
    );
    let pinned = updated
        .magnetic_rails
        .iter()
        .find(|rail| rail.id == "user-rail:bottom")
        .expect("pinned user rail preserved");
    assert_eq!(pinned.placement, Some(GasketPlacement::User));
    assert!(
        !updated
            .magnetic_rails
            .iter()
            .any(|rail| rail.normal.x > 0.5),
        "short stubs below min_segment_length_mm on split right edge must be dropped: {:?}",
        updated.magnetic_rails
    );
    for support in &updated.gasket_supports {
        if support.normal.y < -0.5 && support.region_id == pinned.region_id {
            let support_half = support.length * 0.5;
            let rail_half = pinned.length * 0.5;
            let gap = (support.at.x - pinned.channel_center.x).abs() - support_half - rail_half;
            assert!(
                gap >= 0.0,
                "gasket support {} overlapped user rail {} (gap={gap})",
                support.id,
                pinned.id
            );
        }
    }
    assert_prepares(&updated);
}

#[test]
fn magnetic_rail_coverage_error_when_sides_missing() {
    let (mut doc, contours) = cherish_document(PlateMode::Plated);
    let config = doc.mechanical.as_mut().unwrap();
    if let EnclosureArchitecture::Gasket { closure, .. } = &mut config.architecture {
        *closure = CaseClosureSpec::default_magnetic_rails();
    }
    // Block Top, Left, and Right perimeters with openings so only Bottom can hold a rail.
    config.openings = Some(vec![
        MechanicalOpening {
            id: "block-top".into(),
            vertices: crate::test_support::rect_points(10.0, 58.0, 110.0, 72.0)
                .into_iter()
                .enumerate()
                .map(|(idx, point)| MechanicalOpeningVertex {
                    id: format!("t{idx}"),
                    point,
                })
                .collect(),
            z: -5.0,
            height: 15.0,
            next_vertex_identity: 4,
        },
        MechanicalOpening {
            id: "block-left".into(),
            vertices: crate::test_support::rect_points(-12.0, 10.0, 2.0, 50.0)
                .into_iter()
                .enumerate()
                .map(|(idx, point)| MechanicalOpeningVertex {
                    id: format!("l{idx}"),
                    point,
                })
                .collect(),
            z: -5.0,
            height: 15.0,
            next_vertex_identity: 4,
        },
        MechanicalOpening {
            id: "block-right".into(),
            vertices: crate::test_support::rect_points(118.0, 10.0, 132.0, 50.0)
                .into_iter()
                .enumerate()
                .map(|(idx, point)| MechanicalOpeningVertex {
                    id: format!("r{idx}"),
                    point,
                })
                .collect(),
            z: -5.0,
            height: 15.0,
            next_vertex_identity: 4,
        },
    ]);
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        assembly.generation_blocked,
        "expected insufficient magnetic rail coverage to block: {:?}",
        assembly.diagnostics
    );
    assert!(
        assembly.diagnostics.iter().any(|f| {
            f.id.starts_with("magnetic-rail-coverage:") && f.severity == Severity::Error
        }),
        "expected magnetic-rail-coverage error: {:?}",
        assembly.diagnostics
    );
}

#[test]
fn magnetic_rail_bar_stadium_arcs_and_bom_corners_fit_clearance() {
    for method in [PlateMethod::Cnc, PlateMethod::Printed] {
        let (mut doc, contours) = cherish_document(PlateMode::Plated);
        let config = doc.mechanical.as_mut().unwrap();
        config.method = method.clone();
        let recess = 0.15;
        let strip_w = 3.0;
        let channel_w = strip_w + 2.0 * recess;
        if let EnclosureArchitecture::Gasket { closure, .. } = &mut config.architecture {
            *closure = CaseClosureSpec::MagneticRails {
                strip_width_mm: strip_w,
                strip_depth_mm: 2.0,
                recess_clearance_mm: recess,
                min_wall_mm: 1.0,
                min_segment_length_mm: 15.0,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.2,
                profile: MagneticRailProfile::Bar {
                    end_cap: MagneticRailEndCap::Auto,
                },
            };
        }
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "{method:?} blocked: {:?}",
            assembly.diagnostics
        );
        let bottom = body(&assembly, "bottom");
        for rail in &assembly.magnetic_rails {
            let pocket_op = bottom
                .body
                .ops
                .iter()
                .find_map(|op| match op {
                    BodyOp::SubtractPrism { id, ring, .. }
                        if id.starts_with(&format!("magnet-rail-lower:{}:", rail.id)) =>
                    {
                        Some(ring)
                    }
                    _ => None,
                })
                .expect("lower bar pocket");
            let tess = boardstudio_core_kernel::geometry::tessellate_exact_ring(pocket_op, 0.01);
            let signed_area: f64 = tess
                .iter()
                .zip(tess.iter().cycle().skip(1))
                .map(|(a, b)| a.x * b.y - b.x * a.y)
                .sum::<f64>()
                * 0.5;
            assert!(
                signed_area > 0.0,
                "{method:?} bar pocket {} must be CCW positive area: {signed_area}",
                rail.id
            );
            let arcs: Vec<_> = pocket_op
                .segments
                .iter()
                .filter_map(|seg| match seg {
                    RingSegment::Arc { center, ccw, .. } => Some((*center, *ccw)),
                    _ => None,
                })
                .collect();
            if method == PlateMethod::Cnc {
                assert_eq!(arcs.len(), 2, "{method:?} expected 2 stadium end arcs");
                assert!(arcs.iter().all(|(_, ccw)| *ccw), "arcs must sweep outward");
            }
            let bom = assembly
                .generated_materials
                .iter()
                .find(|item| item.feature_id == rail.id)
                .expect("rail BOM entry");
            let half_len = bom.size.x * 0.5;
            let half_w = bom.size.y * 0.5;
            assert_close(bom.size.y, strip_w);
            if method == PlateMethod::Cnc {
                assert_close(bom.size.x, (rail.length - channel_w).max(1.0));
            } else {
                assert_close(bom.size.x, (rail.length - 2.0 * recess).max(1.0));
            }
            for sx in [-1.0, 1.0] {
                for sy in [-1.0, 1.0] {
                    let pt = Vec2 {
                        x: rail.channel_center.x
                            + sx * half_len * rail.tangent.x
                            + sy * half_w * rail.normal.x,
                        y: rail.channel_center.y
                            + sx * half_len * rail.tangent.y
                            + sy * half_w * rail.normal.y,
                    };
                    assert!(
                        boardstudio_contracts::polygon_contains(&tess, pt),
                        "{method:?} BOM corner {pt:?} outside pocket {}",
                        rail.id
                    );
                    let dist = point_ring_distance(pt, &tess);
                    assert!(
                        dist + 0.01 >= recess,
                        "{method:?} BOM corner clearance {dist} < {recess}"
                    );
                }
            }
        }
    }
}

#[test]
fn discrete_magnets_with_o_ring_and_custom_radial_clearance_respect_both() {
    let (mut doc, contours) = rectangle_gasket_fixture();
    gasket_configured(
        &mut doc,
        GasketStyle::ORing,
        GasketCarrier::Pcb,
        PlateMode::Plateless,
        GasketCompressionSpec::poron_default(),
        CaseClosureSpec::Magnets {
            diameter_mm: 4.0,
            depth_mm: 2.0,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.35,
            min_per_half: 2,
        },
        None,
    );
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "oring + discrete magnets blocked: {:?}",
        assembly.diagnostics
    );
    assert!(
        assembly
            .case
            .bodies
            .iter()
            .any(|entry| entry.body.id == "gasket:o-ring")
    );
    let bottom = body(&assembly, "bottom");
    let top = body(&assembly, "top-case");
    assert_close(step_rabbet(top).2, -1.35);
    let groove = bottom
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::SubtractPrism {
                ring,
                semantic: Some(FeatureSemantic::GasketSeat),
                ..
            } => Some(boardstudio_core_kernel::geometry::tessellate_exact_ring(
                ring, 0.01,
            )),
            _ => None,
        })
        .expect("o-ring bottom groove");
    let pocket_radii: Vec<_> = bottom
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractCylinder {
                id,
                at,
                radius,
                semantic: Some(FeatureSemantic::MagnetPocket),
                ..
            } if id.starts_with("magnet-pocket-lower:") => Some((*at, *radius)),
            _ => None,
        })
        .collect();
    assert!(pocket_radii.len() >= 2);
    for (at, radius) in pocket_radii {
        assert_close(radius * 2.0, 4.1);
        assert!(!boardstudio_contracts::polygon_contains(&groove, at));
        assert!(point_ring_distance(at, &groove) > radius + 0.5);
    }
    assert_prepares(&assembly);
}

#[test]
fn magnetic_rail_suppressed_anchor_and_omitted_pair_id_skip_auto_fill() {
    let (mut doc, contours) = cherish_document(PlateMode::Plated);
    if let EnclosureArchitecture::Gasket { closure, .. } =
        &mut doc.mechanical.as_mut().unwrap().architecture
    {
        *closure = CaseClosureSpec::default_magnetic_rails();
    }
    let baseline = crate::mechanical::resolve(&doc, &contours);
    let bottom_rail = baseline
        .magnetic_rails
        .iter()
        .find(|rail| rail.normal.y < -0.5)
        .expect("baseline bottom rail")
        .clone();

    // Suppressing one rail prevents auto-fill on that run while other sides stay active.
    doc.mechanical.as_mut().unwrap().magnetic_rails = Some(vec![MagneticRailAnchor {
        id: bottom_rail.id.clone(),
        region_id: bottom_rail.region_id.clone(),
        outline_key: bottom_rail.outline_key.clone(),
        anchor: bottom_rail.anchor,
        length: Some(bottom_rail.length),
        placement: Some(GasketPlacement::User),
        unlinked: false,
        suppressed: true,
    }]);
    let suppressed_assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(!suppressed_assembly.generation_blocked);
    assert!(
        !suppressed_assembly
            .magnetic_rails
            .iter()
            .any(|rail| rail.id == bottom_rail.id
                || crate::geometry2d::distance(rail.at, bottom_rail.at) < 1.0),
        "suppressed run must not be auto-filled: {:?}",
        suppressed_assembly.magnetic_rails
    );
    assert!(suppressed_assembly.magnetic_rails.len() >= 2);

    // An omitted pair rail member must not be reused or auto-filled under that id.
    let mut pair_doc = doc.clone();
    let base_config = pair_doc.mechanical.take().unwrap();
    let mut clean_config = base_config.clone();
    clean_config.magnetic_rails = None;
    pair_doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Split,
        transport: HardwareTransport::None,
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: "controller".into(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(clean_config.clone()),
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_disabled: false,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "right".into(),
                board_id: "board".into(),
                half: "right".into(),
                role: "peripheral".into(),
                flipped: true,
                controller_part_id: None,
                mechanical: Some(clean_config.clone()),
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_disabled: false,
                mechanical_identity_reservation: None,
            },
        ],
        boards: Vec::new(),
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            mapping: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction: SharedEnclosureSpec::from_configuration(&clean_config),
            construction_source: "left".into(),
            halves: None,
            features: vec![MechanicalFeature {
                id: bottom_rail.id.clone(),
                kind: MechanicalFeatureKind::MagneticRail,
                author: "left".into(),
                value: MechanicalFeatureValue::MagneticRail {
                    rail: MagneticRailAnchor {
                        id: bottom_rail.id.clone(),
                        region_id: bottom_rail.region_id.clone(),
                        outline_key: bottom_rail.outline_key.clone(),
                        anchor: bottom_rail.anchor,
                        length: Some(bottom_rail.length),
                        placement: Some(GasketPlacement::User),
                        unlinked: false,
                        suppressed: false,
                    },
                },
                members: vec![
                    MechanicalFeatureMember {
                        instance_id: "left".into(),
                        feature_id: bottom_rail.id.clone(),
                        state: MechanicalFeatureState::Linked,
                    },
                    MechanicalFeatureMember {
                        instance_id: "right".into(),
                        feature_id: bottom_rail.id.clone(),
                        state: MechanicalFeatureState::Omitted,
                    },
                ],
            }],
        }],
    });
    pair_doc.physical_instance_id = Some("right".into());
    let right_target = crate::mechanical::change::MechanicalTarget::Instance {
        instance_id: "right".into(),
    };
    let (eff_right, right_contours) = crate::mechanical::inputs::effective_document_with_contours(
        &pair_doc,
        &right_target,
        &[BoardContours {
            board_id: "board".into(),
            contours: contours.clone(),
        }],
    )
    .unwrap();
    let right_resolved = crate::mechanical::resolve(&eff_right, &right_contours);
    assert!(
        !right_resolved
            .magnetic_rails
            .iter()
            .any(|rail| rail.id == bottom_rail.id),
        "omitted pair rail id {} must stay unused on right half",
        bottom_rail.id
    );
}

#[test]
fn pair_projected_magnetic_rail_corner_bridge_sets_fit_error() {
    let (mut doc, left_contours) = cherish_document(PlateMode::Plated);
    if let EnclosureArchitecture::Gasket { closure, .. } =
        &mut doc.mechanical.as_mut().unwrap().architecture
    {
        *closure = CaseClosureSpec::default_magnetic_rails();
    }
    let left_baseline = crate::mechanical::resolve(&doc, &left_contours);
    let left_bottom = left_baseline
        .magnetic_rails
        .iter()
        .find(|rail| rail.normal.y < -0.5)
        .expect("left bottom rail")
        .clone();

    // Right board mirrors left, except an interior notch at x = -60..-45 splits the straight bottom run.
    let mut right_board = doc.boards[0].clone();
    right_board.id = "board-right".into();
    right_board.outline_ids = vec!["right-outline".into()];
    right_board.part_ids.clear();
    doc.boards.push(right_board);
    let notched_right = Contour {
        points: vec![
            Vec2 { x: -120.0, y: 0.0 },
            Vec2 { x: -65.0, y: 0.0 },
            Vec2 { x: -65.0, y: 12.0 },
            Vec2 { x: -55.0, y: 12.0 },
            Vec2 { x: -55.0, y: 0.0 },
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 0.0, y: 60.0 },
            Vec2 { x: -120.0, y: 60.0 },
        ],
        hole: false,
    };
    let clean_config = doc.mechanical.take().unwrap();
    doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Split,
        transport: HardwareTransport::None,
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: "controller".into(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(clean_config.clone()),
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_disabled: false,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "right".into(),
                board_id: "board-right".into(),
                half: "right".into(),
                role: "peripheral".into(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(clean_config.clone()),
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_disabled: false,
                mechanical_identity_reservation: None,
            },
        ],
        boards: Vec::new(),
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            mapping: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction: SharedEnclosureSpec::from_configuration(&clean_config),
            construction_source: "left".into(),
            halves: None,
            features: vec![MechanicalFeature {
                id: left_bottom.id.clone(),
                kind: MechanicalFeatureKind::MagneticRail,
                author: "left".into(),
                value: MechanicalFeatureValue::MagneticRail {
                    rail: MagneticRailAnchor {
                        id: left_bottom.id.clone(),
                        region_id: left_bottom.region_id.clone(),
                        outline_key: left_bottom.outline_key.clone(),
                        anchor: left_bottom.anchor,
                        length: Some(left_bottom.length),
                        placement: Some(GasketPlacement::User),
                        unlinked: false,
                        suppressed: false,
                    },
                },
                members: vec![
                    MechanicalFeatureMember {
                        instance_id: "left".into(),
                        feature_id: left_bottom.id.clone(),
                        state: MechanicalFeatureState::Linked,
                    },
                    MechanicalFeatureMember {
                        instance_id: "right".into(),
                        feature_id: left_bottom.id.clone(),
                        state: MechanicalFeatureState::Linked,
                    },
                ],
            }],
        }],
    });
    let board_contours = vec![
        BoardContours {
            board_id: "board".into(),
            contours: left_contours,
        },
        BoardContours {
            board_id: "board-right".into(),
            contours: vec![notched_right],
        },
    ];
    let right_target = crate::mechanical::change::MechanicalTarget::Instance {
        instance_id: "right".into(),
    };
    let (eff_right, right_contours) = crate::mechanical::inputs::effective_document_with_contours(
        &doc,
        &right_target,
        &board_contours,
    )
    .unwrap();
    let right_resolved = crate::mechanical::resolve(&eff_right, &right_contours);
    let projected = right_resolved
        .magnetic_rails
        .iter()
        .find(|rail| rail.id == left_bottom.id)
        .expect("pair projected rail on right");
    assert!(
        projected.fit_error.is_some(),
        "corner-bridging projected rail must report fit_error: {projected:?}"
    );
}

#[test]
fn invalid_saved_support_anchor_degrades_to_an_editable_fit_error() {
    let (mut document, contours) = rectangle_gasket_fixture();
    document.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let assembly = crate::mechanical::resolve(&document, &contours);
    assert!(
        !assembly.generation_blocked,
        "baseline resolves: {:?}",
        assembly.diagnostics
    );
    let first = assembly
        .gasket_supports
        .iter()
        .find(|support| support.id.ends_with(":0"))
        .expect("slot-zero support")
        .clone();
    let config = document.mechanical.as_mut().unwrap();
    config.gasket_supports = vec![MechanicalGasketAnchor {
        length: None,
        width: None,
        placement: Some(GasketPlacement::User),
        id: first.id.clone(),
        region_id: first.region_id.clone(),
        outline_key: first.outline_key.clone(),
        anchor: 1.5,
        unlinked: false,
    }];
    let rerun = crate::mechanical::resolve(&document, &contours);
    // The assembly keeps its resolved supports instead of failing with a
    // single `mechanical:gasket-layout` error.
    assert!(
        !rerun
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:gasket-layout"),
        "no fatal layout error: {:?}",
        rerun.diagnostics
    );
    let degraded = rerun
        .gasket_supports
        .iter()
        .find(|support| support.id == first.id)
        .expect("saved support survives with a fit_error");
    assert!(
        degraded
            .fit_error
            .as_deref()
            .is_some_and(|message| message.contains("anchor")),
        "degraded fit_error names the anchor: {degraded:?}"
    );
    assert!(
        rerun
            .diagnostics
            .iter()
            .any(|finding| finding.id == format!("gasket-fit:{}", first.id)),
        "fit_error surfaces as a diagnostic: {:?}",
        rerun.diagnostics
    );
}

// Wave 2 lane D: overlapping-shell integration on the gasket path. Overlap
// must preserve the structural contour (suspension, screws, magnets, rails,
// travel, preload) while suppressing the redundant magnetic step, seating an
// optional non-suspension seam seal, and keeping bottom-up drivers clear.

fn overlap_spec(seam_gasket: Option<SeamGasketSpec>) -> ShellOverlapSpec {
    ShellOverlapSpec {
        drop_mm: 6.0,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm: 0.2,
        edge_clearance_mm: 0.5,
        seam_gasket,
    }
}

fn seam_gasket_spec() -> SeamGasketSpec {
    SeamGasketSpec {
        thickness_mm: 1.0,
        width_mm: 1.5,
    }
}

fn gasket_architecture_with(
    document: &mut ProjectDoc,
    closure: CaseClosureSpec,
    two_piece: Option<TwoPieceSpec>,
) {
    document.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure,
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece,
    };
}

fn resolve_with_closure(
    closure: CaseClosureSpec,
    overlap: Option<ShellOverlapSpec>,
) -> (ProjectDoc, Vec<Contour>, MechanicalAssembly) {
    let (mut document, contours) = rectangle_gasket_fixture();
    let mut spec = two_piece_spec(2.0, None, None);
    spec.overlap = overlap;
    gasket_architecture_with(&mut document, closure, Some(spec));
    let assembly = crate::mechanical::resolve(&document, &contours);
    (document, contours, assembly)
}

fn magnet_closure() -> CaseClosureSpec {
    CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.15,
        min_per_half: 4,
    }
}

fn has_alignment_step(assembly: &MechanicalAssembly) -> bool {
    assembly.case.bodies.iter().any(|entry| {
        entry
            .body
            .ops
            .iter()
            .any(|op| op.id().starts_with("alignment-"))
    })
}

/// Structural parting line read off the built shells: the upper-band stock
/// always starts exactly at the parting, flush or overlapped.
fn parting_of(assembly: &MechanicalAssembly) -> f64 {
    body(assembly, "top-case")
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::Extrude { id, z_min, .. } if id.starts_with("top-stock:") => Some(*z_min),
            _ => None,
        })
        .expect("top-stock band")
}

/// Bottom exterior read off the tub stock span.
fn bottom_exterior_of(assembly: &MechanicalAssembly) -> f64 {
    body(assembly, "bottom")
        .body
        .extrude_z_span()
        .expect("bottom stock span")
        .0
}

/// The descending skirt ring band on the overlapped top case.
fn skirt_band_of(assembly: &MechanicalAssembly) -> (f64, f64) {
    match body(assembly, "top-case")
        .body
        .ops
        .iter()
        .find(|op| matches!(op, BodyOp::Extrude { id, .. } if id == "overlap-skirt:0"))
    {
        Some(BodyOp::Extrude {
            holes,
            z_min,
            z_max,
            ..
        }) => {
            assert_eq!(holes.len(), 1, "the skirt is one ring, sliding gap open");
            (*z_min, *z_max)
        }
        op => panic!("expected a skirt ring extrusion, got {op:?}"),
    }
}

#[test]
fn overlap_preserves_suspension_closures_rails_preload_and_structure() {
    for (name, closure) in [
        ("screws", CaseClosureSpec::default_screws()),
        ("magnets", magnet_closure()),
        ("rails", CaseClosureSpec::default_magnetic_rails()),
    ] {
        let (_, _, flush) = resolve_with_closure(closure.clone(), None);
        assert!(!flush.generation_blocked, "{name}: {:?}", flush.diagnostics);
        let (_, _, overlapped) = resolve_with_closure(closure, Some(overlap_spec(None)));
        assert!(
            !overlapped.generation_blocked,
            "{name}: {:?}",
            overlapped.diagnostics
        );
        // Suspension records carry z (= contact) and thickness (= compressed):
        // full equality pins unchanged seats, travel datums, and preload.
        assert_eq!(overlapped.gasket_supports, flush.gasket_supports, "{name}");
        assert_eq!(
            overlapped.suggested_mounts, flush.suggested_mounts,
            "{name}"
        );
        assert_eq!(overlapped.magnetic_rails, flush.magnetic_rails, "{name}");
        assert_eq!(
            body(&overlapped, "bottom").contours,
            body(&flush, "bottom").contours,
            "{name} structural outer"
        );
        // Bottom stock is bit-identical except for the suppressed automatic
        // magnetic step (tongue stock + lip clearance), which the dedicated
        // suppression test pins separately.
        let bottom_features = |assembly: &MechanicalAssembly| {
            body(assembly, "bottom")
                .body
                .ops
                .iter()
                .filter(|op| {
                    !op.id().starts_with("shell-stock:")
                        && !op.id().starts_with("cavity:")
                        && !op.id().starts_with("alignment-")
                        && !op.id().starts_with("lip-clearance:")
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(
            bottom_features(&overlapped),
            bottom_features(&flush),
            "{name} bottom features"
        );
        if name == "screws" {
            assert_eq!(
                body(&overlapped, "bottom").body.ops,
                body(&flush, "bottom").body.ops,
                "{name} bottom stock"
            );
        }
        // The parting datum is unchanged; the top-case span extends below it
        // by exactly the 6.0 mm skirt drop.
        let parting = parting_of(&flush);
        assert_close(parting_of(&overlapped), parting);
        assert_close(body(&overlapped, "top-case").body.z.unwrap(), parting - 6.0);
    }
}

// Wave 2 (lanes D/C): a partial 6.0 mm drop hangs real top stock below the
// seam on an expanded shroud while the bottom skeleton — contours, stock,
// plate, suspension, and closure hardware — stays bit-identical to flush.
#[test]
fn overlap_drops_a_shroud_outside_the_unchanged_skeleton() {
    let (_, _, flush) = resolve_with_closure(CaseClosureSpec::default_screws(), None);
    let (_, _, overlapped) =
        resolve_with_closure(CaseClosureSpec::default_screws(), Some(overlap_spec(None)));
    assert_prepares(&overlapped);
    let parting = parting_of(&flush);
    let (bottom, top) = (body(&overlapped, "bottom"), body(&overlapped, "top-case"));
    let (flush_bottom, flush_top) = (body(&flush, "bottom"), body(&flush, "top-case"));
    // Bottom skeleton bit-identical: contours, span, and every op.
    assert_eq!(bottom.contours, flush_bottom.contours);
    assert_eq!(
        (bottom.body.z, bottom.body.thickness),
        (flush_bottom.body.z, flush_bottom.body.thickness)
    );
    assert_eq!(bottom.body.ops, flush_bottom.body.ops);
    // Plate, suspension, closures, and hardware untouched.
    assert_eq!(
        body(&overlapped, "plate").body.ops,
        body(&flush, "plate").body.ops
    );
    assert_eq!(overlapped.gasket_supports, flush.gasket_supports);
    assert_eq!(overlapped.generated_hardware, flush.generated_hardware);
    // The shroud expands the exterior by radial clearance + skirt thickness.
    let (outer_lo, outer_hi) = crate::geometry2d::contour_bounds(&top.contours);
    let (struct_lo, struct_hi) = crate::geometry2d::contour_bounds(&bottom.contours);
    for (actual, expected) in [
        (outer_lo.x, struct_lo.x - 2.2),
        (outer_lo.y, struct_lo.y - 2.2),
        (outer_hi.x, struct_hi.x + 2.2),
        (outer_hi.y, struct_hi.y + 2.2),
    ] {
        assert!(
            (actual - expected).abs() < 1e-6,
            "shroud expansion drifted: {actual} vs {expected}"
        );
    }
    // Interior windows, seats, and closure receivers lower identically; only
    // the stock extrusions (expanded upper band + skirt ring) differ.
    let non_stock = |entry: &CaseIR| {
        entry
            .body
            .ops
            .iter()
            .filter(|op| !matches!(op, BodyOp::Extrude { .. }))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(non_stock(top), non_stock(flush_top));
    // Real top stock below the seam: the skirt ring band plus the extended span.
    assert_eq!(skirt_band_of(&overlapped), (parting - 6.0, parting));
    assert_eq!(top.body.z, Some(parting - 6.0));
    assert_close(top.body.thickness, flush_top.body.thickness + 6.0);
    let stack = overlapped
        .stack
        .iter()
        .find(|layer| layer.id == "top-case")
        .unwrap();
    assert_close(stack.z, parting - 6.0);
    assert_close(stack.thickness, flush_top.body.thickness + 6.0);
    // No alignment step on the screw path, and no buggy disc-restore seat ops
    // (the bottom groove lands via the shared `apply_seam_seat` after merge).
    assert!(
        !top.body
            .ops
            .iter()
            .any(|op| matches!(op, BodyOp::StepRabbet { .. })),
        "overlap carries no alignment lip"
    );
    for id in ["bottom", "top-case"] {
        assert!(
            !body(&overlapped, id)
                .body
                .ops
                .iter()
                .any(|op| op.id().starts_with("seam-gasket-seat")),
            "{id} must not carry disc-restore seat ops"
        );
    }
    // Live placement reaches across the exterior shroud, not the skeleton.
    let live = overlapped.live_placement.as_ref().unwrap();
    assert_eq!(
        crate::geometry2d::contour_bounds(&live.outer_shell_contours),
        crate::geometry2d::contour_bounds(&top.contours)
    );
    let ids = |assembly: &MechanicalAssembly| {
        assembly
            .diagnostics
            .iter()
            .map(|finding| finding.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&overlapped), ids(&flush));
}

#[test]
fn overlap_suppresses_automatic_magnetic_step_but_keeps_authored_lip() {
    // Flush magnetic closure builds the interlocking step (control).
    let (_, _, flush) = resolve_with_closure(magnet_closure(), None);
    assert!(!flush.generation_blocked, "{:?}", flush.diagnostics);
    assert!(has_alignment_step(&flush));
    // Overlap suppresses the automatic step and says so.
    let (_, _, overlapped) = resolve_with_closure(magnet_closure(), Some(overlap_spec(None)));
    assert!(
        !overlapped.generation_blocked,
        "{:?}",
        overlapped.diagnostics
    );
    assert!(!has_alignment_step(&overlapped));
    assert!(
        overlapped
            .diagnostics
            .iter()
            .any(|finding| finding.id == "gasket-overlap-step-suppressed"),
        "{:?}",
        overlapped.diagnostics
    );
    // An authored lip still wins under overlap.
    let (mut document, contours) = rectangle_gasket_fixture();
    let mut spec = two_piece_spec(
        2.0,
        Some(AlignmentLipSpec {
            width: 1.0,
            height: 1.5,
            radial_clearance: 0.15,
            vertical_clearance: 0.15,
        }),
        None,
    );
    spec.overlap = Some(overlap_spec(None));
    gasket_architecture_with(&mut document, magnet_closure(), Some(spec));
    let assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(has_alignment_step(&assembly));
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id == "gasket-overlap-step-suppressed"),
        "{:?}",
        assembly.diagnostics
    );
}

#[test]
fn seam_gasket_emits_non_suspension_seal_and_bom_without_moving_seats() {
    for style in [GasketStyle::PoronStrip, GasketStyle::ORing] {
        let (mut document, contours) = rectangle_gasket_fixture();
        let mut spec = two_piece_spec(2.0, None, None);
        spec.overlap = Some(overlap_spec(Some(seam_gasket_spec())));
        gasket_architecture_with(&mut document, CaseClosureSpec::default_screws(), Some(spec));
        if let EnclosureArchitecture::Gasket { style: slot, .. } =
            &mut document.mechanical.as_mut().unwrap().architecture
        {
            *slot = style;
        }
        let assembly = crate::mechanical::resolve(&document, &contours);
        assert!(
            !assembly.generation_blocked,
            "{style:?}: {:?}",
            assembly.diagnostics
        );
        assert_prepares(&assembly);
        // The seal is a soft element with no suspension identity: distinct
        // IDs, no explosion group, no support record.
        let seal = body(&assembly, "gasket:seam");
        assert_eq!(seal.body.role, BodyRole::GasketElement);
        assert_eq!(seal.body.explosion_group, None);
        assert!(
            !seal.body.ops.is_empty(),
            "{style:?}: seal carries stock ops"
        );
        let material = assembly
            .generated_materials
            .iter()
            .find(|material| material.id == "seam-gasket:perimeter")
            .unwrap_or_else(|| panic!("{style:?}: {:?}", assembly.generated_materials));
        assert_eq!(material.material.as_deref(), Some("Silicone seam gasket"));
        assert_close(material.size.y, 1.5);
        assert_close(material.size.z, 1.0);
        assert!(material.size.x > 0.0);
        assert!(
            assembly
                .gasket_supports
                .iter()
                .all(|support| !support.id.contains("seam")),
            "{style:?}: seal must not read as a support"
        );
        let parting = parting_of(&assembly);
        assert_eq!(skirt_band_of(&assembly), (parting - 6.0, parting));
        let mut pieces = 0;
        for id in ["bottom", "top-case"] {
            for op in &body(&assembly, id).body.ops {
                if !op.id().starts_with("seam-gasket-seat") {
                    continue;
                }
                assert_eq!(id, "bottom");
                let BodyOp::SubtractPrism {
                    z_min,
                    z_max,
                    semantic: Some(FeatureSemantic::GasketSeat),
                    ..
                } = op
                else {
                    panic!("unexpected seat operation {op:?}");
                };
                assert_close(*z_min, seal.body.z.unwrap());
                assert_close(*z_max, parting);
                assert_close(z_max - z_min, seal.body.thickness);
                pieces += 1;
            }
        }
        assert!(pieces > 0, "{style:?}: missing bottom seam groove");
        // Suspension seats and parting match the matching seamless run.
        let mut plain_doc = document.clone();
        if let EnclosureArchitecture::Gasket {
            two_piece: Some(spec),
            ..
        } = &mut plain_doc.mechanical.as_mut().unwrap().architecture
        {
            spec.overlap.as_mut().unwrap().seam_gasket = None;
        }
        let seamless = crate::mechanical::resolve(&plain_doc, &contours);
        assert_eq!(assembly.gasket_supports, seamless.gasket_supports);
        assert_eq!(
            body(&assembly, "top-case").body.z,
            body(&seamless, "top-case").body.z
        );
    }
}

#[test]
fn seam_groove_violations_block_with_actionable_messages() {
    for (seam, fragment) in [
        (
            SeamGasketSpec {
                thickness_mm: 1.0,
                width_mm: 0.2,
            },
            "must exceed the overlap radial clearance",
        ),
        (
            SeamGasketSpec {
                thickness_mm: 1.0,
                width_mm: 2.2,
            },
            "breaks the 2.00 mm minimum wall",
        ),
    ] {
        let (_, _, assembly) = resolve_with_closure(
            CaseClosureSpec::default_screws(),
            Some(overlap_spec(Some(seam))),
        );
        assert!(assembly.generation_blocked);
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|finding| finding.message.contains(fragment)),
            "{fragment}: {:?}",
            assembly.diagnostics
        );
    }
    // Tower-top rule derives from the resolved parting/contact datums.
    let (_, _, plain) =
        resolve_with_closure(CaseClosureSpec::default_screws(), Some(overlap_spec(None)));
    let parting = parting_of(&plain);
    let contact = plain.gasket_supports[0].z;
    let (_, _, assembly) = resolve_with_closure(
        CaseClosureSpec::default_screws(),
        Some(overlap_spec(Some(SeamGasketSpec {
            thickness_mm: parting - contact,
            width_mm: 1.5,
        }))),
    );
    assert!(assembly.generation_blocked);
    assert!(
        assembly
            .diagnostics
            .iter()
            .any(|finding| finding.message.contains("reaches the suspension seats")),
        "{:?}",
        assembly.diagnostics
    );
}

#[test]
fn invalid_overlap_specs_block_with_actionable_messages() {
    let mut cases = vec![
        (
            "drop",
            ShellOverlapSpec {
                drop_mm: 0.0,
                ..overlap_spec(None)
            },
            "Overlap drop",
        ),
        (
            "thickness",
            ShellOverlapSpec {
                skirt_thickness_mm: 0.0,
                ..overlap_spec(None)
            },
            "Overlap skirt thickness",
        ),
        (
            "radial",
            ShellOverlapSpec {
                radial_clearance_mm: -0.1,
                ..overlap_spec(None)
            },
            "Overlap radial clearance",
        ),
        (
            "edge",
            ShellOverlapSpec {
                edge_clearance_mm: -0.5,
                ..overlap_spec(None)
            },
            "Overlap edge clearance",
        ),
        (
            "seam",
            overlap_spec(Some(SeamGasketSpec {
                thickness_mm: 0.0,
                width_mm: 1.5,
            })),
            "Seam gasket thickness",
        ),
    ];
    for (name, spec, fragment) in cases.drain(..) {
        let (_, _, assembly) = resolve_with_closure(CaseClosureSpec::default_screws(), Some(spec));
        assert!(assembly.generation_blocked, "{name}");
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|finding| finding.message.contains(fragment)),
            "{name}: {:?}",
            assembly.diagnostics
        );
    }
}

#[test]
fn deep_overlap_keeps_bottom_up_screw_installation() {
    let (_, _, plain) =
        resolve_with_closure(CaseClosureSpec::default_screws(), Some(overlap_spec(None)));
    let parting = parting_of(&plain);
    let bottom_z = bottom_exterior_of(&plain);
    // Near-full coverage: stop 0.1 mm above the edge-clearance limit so the
    // driver provably meets the skirt in Z; the M2 driver still fits and the
    // joint installation is unchanged. (Tight shrouds blocking live in the
    // closures unit suite, where the wall gap is directly controllable.)
    let max_drop = parting - (bottom_z + 0.5);
    let mut deep = overlap_spec(None);
    deep.drop_mm = max_drop - 0.1;
    let (_, _, assembly) = resolve_with_closure(CaseClosureSpec::default_screws(), Some(deep));
    assert!(
        !assembly.generation_blocked,
        "M2 driver fits the shroud: {:?}",
        assembly.diagnostics
    );
    assert_prepares(&assembly);
    let (skirt_lo, skirt_hi) = skirt_band_of(&assembly);
    assert_close(skirt_hi, parting);
    assert_close(skirt_lo, bottom_z + 0.6);
    let joint_ops = |assembly: &MechanicalAssembly| {
        ["bottom", "top-case"]
            .iter()
            .flat_map(|id| {
                body(assembly, id)
                    .body
                    .ops
                    .iter()
                    .map(|op| op.id().to_string())
            })
            .filter(|id| {
                ["bore:", "head:", "insert:", "tap:"]
                    .iter()
                    .any(|prefix| id.starts_with(prefix))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(joint_ops(&assembly), joint_ops(&plain));
    assert!(!joint_ops(&assembly).is_empty());
    assert_eq!(assembly.generated_hardware, plain.generated_hardware);
}

#[test]
fn over_limit_drop_blocks_with_maximum_drop() {
    let (_, _, plain) =
        resolve_with_closure(CaseClosureSpec::default_screws(), Some(overlap_spec(None)));
    let parting = parting_of(&plain);
    let bottom_z = bottom_exterior_of(&plain);
    let mut over = overlap_spec(None);
    over.drop_mm = parting - (bottom_z + 0.5) + 1.0;
    let (_, _, assembly) = resolve_with_closure(CaseClosureSpec::default_screws(), Some(over));
    assert!(assembly.generation_blocked);
    assert!(
        assembly
            .diagnostics
            .iter()
            .any(|finding| finding.message.contains("reduce drop_mm")),
        "{:?}",
        assembly.diagnostics
    );
}

// Wave 2 (lanes D/C): manual openings notch full-depth through the descending
// skirt, reaching below the seam on the top case while the bottom keeps its
// share and the assembly still prepares.
#[test]
fn overlap_cuts_manual_openings_through_the_skirt() {
    let (_, _, control) = resolve_with_closure(CaseClosureSpec::default_screws(), None);
    let parting = parting_of(&control);
    let (mut document, contours) = rectangle_gasket_fixture();
    let mut spec = two_piece_spec(2.0, None, None);
    spec.overlap = Some(overlap_spec(None));
    gasket_architecture_with(&mut document, CaseClosureSpec::default_screws(), Some(spec));
    // Slot across the right wall spanning 3 mm below to 3 mm above the parting.
    let (slot_z, slot_height) = (parting - 3.0, 6.0);
    document.mechanical.as_mut().unwrap().openings = Some(vec![MechanicalOpening {
        id: "skirt-slot".into(),
        vertices: rect_points(105.0, 30.0, 115.0, 40.0)
            .into_iter()
            .enumerate()
            .map(|(index, point)| MechanicalOpeningVertex {
                id: format!("v{index}"),
                point,
            })
            .collect(),
        z: slot_z,
        height: slot_height,
        next_vertex_identity: 4,
    }]);
    let assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert_prepares(&assembly);
    // The slot crosses both the structural wall and the shroud exterior, so it
    // is a real wall notch rather than an interior cutout.
    let (_, struct_hi) = crate::geometry2d::contour_bounds(&body(&assembly, "bottom").contours);
    let (_, shroud_hi) = crate::geometry2d::contour_bounds(&body(&assembly, "top-case").contours);
    assert!(105.0 < struct_hi.x && struct_hi.x < 115.0);
    assert!(105.0 < shroud_hi.x && shroud_hi.x < 115.0);
    // Both shells carry the slot over its full span; the top share reaches
    // below the parting into the real skirt band.
    let (skirt_lo, _) = skirt_band_of(&assembly);
    for id in ["bottom", "top-case"] {
        let spans: Vec<(f64, f64)> = body(&assembly, id)
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractPrism {
                    id, z_min, z_max, ..
                } if id.starts_with("opening:") => Some((*z_min, *z_max)),
                _ => None,
            })
            .collect();
        assert!(
            spans.contains(&(slot_z, slot_z + slot_height)),
            "{id}: full-span slot missing from {spans:?}"
        );
    }
    assert!(
        slot_z < parting && slot_z >= skirt_lo,
        "slot {slot_z} must notch the skirt band [{skirt_lo}, {parting}]"
    );
}

// Wave 2 (skirt clipping): tilted overlap resolve on the gasket path.
fn resolve_tilted_overlap(
    typing_deg: f64,
    tenting_deg: f64,
    drop_mm: f64,
    seam_gasket: Option<SeamGasketSpec>,
) -> (ProjectDoc, Vec<Contour>, MechanicalAssembly) {
    let (mut document, contours) = rectangle_gasket_fixture();
    let config = document.mechanical.as_mut().unwrap();
    config.exterior_profile.typing_angle_deg = typing_deg;
    config.exterior_profile.tenting_angle_deg = tenting_deg;
    let mut spec = two_piece_spec(2.0, None, None);
    let mut overlap = overlap_spec(seam_gasket);
    overlap.drop_mm = drop_mm;
    spec.overlap = Some(overlap);
    gasket_architecture_with(&mut document, CaseClosureSpec::default_screws(), Some(spec));
    let assembly = crate::mechanical::resolve(&document, &contours);
    (document, contours, assembly)
}

// Wave 2 (skirt clipping): shared read-back of the bottom wedge plane and the
// top skirt trim for the tilted gasket overlap tests below.
fn gasket_wedge_and_trim(
    assembly: &MechanicalAssembly,
) -> (crate::mechanical::SlopedUnderside, Vec3, Vec3) {
    let clip = |id: &str, body_id: &str| {
        body(assembly, body_id)
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::ClipPlane {
                    id: op_id,
                    origin,
                    normal,
                    ..
                } if op_id == id => Some((*origin, *normal)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{body_id} must carry {id}"))
    };
    let (wedge_origin, wedge_normal) = clip("typing-wedge", "bottom");
    let wedge = crate::mechanical::SlopedUnderside::from_plane(wedge_origin, wedge_normal)
        .expect("wedge plane");
    let (trim_origin, trim_normal) = clip("overlap-skirt-clip", "top-case");
    (wedge, trim_origin, trim_normal)
}

// Wave 2 (lanes D/C): a seam-spanning port corridor straddles the bottom tub
// and the shroud, and the top share reaches through the real skirt stock —
// the spans post-shell USB cuts inherit.
#[test]
fn overlap_port_corridor_straddles_bottom_and_shroud_with_full_depth_top_share() {
    let (_, _, flush) = resolve_with_closure(CaseClosureSpec::default_screws(), None);
    let (_, _, overlapped) =
        resolve_with_closure(CaseClosureSpec::default_screws(), Some(overlap_spec(None)));
    let parting = parting_of(&flush);
    // Corridor from the cavity (x 100) through the shroud exterior (x 120),
    // spanning 2 mm below to 2 mm above the parting.
    let port = crate::mechanical::ports::AutoPort {
        part_id: "usb-test".into(),
        max_reach: 18.0,
        corner_radius: 0.0,
        opening: CaseOpening {
            points: rect_points(100.0, 30.0, 120.0, 34.0),
            z: parting - 2.0,
            height: 4.0,
        },
        cable: None,
    };
    let shares = |assembly: &MechanicalAssembly| {
        crate::mechanical::ports::straddled_bodies(&assembly.case.bodies, &port)
            .into_iter()
            .map(|(index, lo, hi)| (assembly.case.bodies[index].body.id.clone(), lo, hi))
            .collect::<Vec<_>>()
    };
    // Flush control: the bottom takes the lower share and the top share stops
    // above the skirt band.
    let flush_shares = shares(&flush);
    assert_eq!(flush_shares.len(), 2);
    assert_eq!(
        flush_shares[0],
        ("bottom".to_string(), parting - 2.0, parting)
    );
    assert_eq!(flush_shares[1].0, "top-case");
    assert_eq!(flush_shares[1].2, parting + 2.0);
    assert!(
        flush_shares[1].1 > parting - 2.0,
        "flush top share must not reach the skirt band: {:?}",
        flush_shares[1]
    );
    // Overlapped: the bottom share is unchanged and the top share runs the
    // full corridor depth through the skirt.
    assert_eq!(
        shares(&overlapped),
        vec![
            ("bottom".to_string(), parting - 2.0, parting),
            ("top-case".to_string(), parting - 2.0, parting + 2.0),
        ]
    );
}

// Wave 2 (skirt clipping): under a typing wedge the gasket skirt stock trims
// XY-varying to max(parting - drop, height_at(xy) + edge_clearance) on both a
// partial drop and a near-limit deep drop. Both drops exceed the flat maximum,
// so passing proves the tilted (not flat) limit; parting, suspension, and the
// structural bottom datum stay intact.
#[test]
fn overlap_skirt_clips_xy_varying_on_tilted_partial_and_deep_drops() {
    let (_, _, flat) =
        resolve_with_closure(CaseClosureSpec::default_screws(), Some(overlap_spec(None)));
    assert!(!flat.generation_blocked, "{:?}", flat.diagnostics);
    let parting = parting_of(&flat);
    let flat_max_drop = parting - (bottom_exterior_of(&flat) + 0.5);
    for drop in [14.0, 19.0] {
        assert!(
            drop > flat_max_drop + 1.0,
            "drop {drop} must exceed the flat maximum {flat_max_drop}"
        );
        let (_, _, tilted) = resolve_tilted_overlap(5.0, 0.0, drop, None);
        assert!(
            !tilted.generation_blocked,
            "drop {drop}: {:?}",
            tilted.diagnostics
        );
        assert_prepares(&tilted);
        // Structural preservation: parting, suspension, and bottom XY match
        // the flat overlap exactly.
        assert_close(parting_of(&tilted), parting);
        assert_eq!(tilted.gasket_supports, flat.gasket_supports);
        assert_eq!(
            body(&tilted, "bottom").contours,
            body(&flat, "bottom").contours
        );
        // Flat band preserved: the deepest corner still reaches the drop line.
        let skirt_lo = parting - drop;
        assert_eq!(skirt_band_of(&tilted), (skirt_lo, parting));
        assert_close(body(&tilted, "top-case").body.z.unwrap(), skirt_lo);
        // One trim on the common offset plane, one band, nothing duplicated.
        let (bottom, top) = (body(&tilted, "bottom"), body(&tilted, "top-case"));
        let (wedge, trim_origin, trim_normal) = gasket_wedge_and_trim(&tilted);
        assert_eq!(trim_normal, wedge.normal);
        assert_close(trim_origin.x, wedge.origin.x);
        assert_close(trim_origin.y, wedge.origin.y);
        assert_close(trim_origin.z, wedge.origin.z + 0.5);
        assert_eq!(
            top.body
                .ops
                .iter()
                .filter(|op| op.id().starts_with("overlap-skirt:"))
                .count(),
            1,
            "drop {drop}: exactly one skirt band"
        );
        for decoy in [bottom, body(&tilted, "plate")] {
            assert!(
                !decoy
                    .body
                    .ops
                    .iter()
                    .any(|op| op.id() == "overlap-skirt-clip"),
                "drop {drop}: {} must not carry the skirt trim",
                decoy.body.id
            );
        }
        // Structural bottom datum preserved on the tilted boundary.
        assert_close(
            bottom.body.z.unwrap(),
            wedge.min_height_over_contours(&bottom.contours),
        );
        // XY-varying edge: the shallow front clips above the drop line while
        // the deep rear reaches it.
        let mut spec = overlap_spec(None);
        spec.drop_mm = drop;
        let (lo, hi) = crate::geometry2d::contour_bounds(&bottom.contours);
        let mid_x = (lo.x + hi.x) / 2.0;
        let edge_at =
            |p: Vec2| crate::mechanical::tilt::clipped_skirt_edge_z_at(p, &wedge, parting, &spec);
        let front = edge_at(Vec2 { x: mid_x, y: lo.y });
        let rear = edge_at(Vec2 { x: mid_x, y: hi.y });
        assert!(
            front > skirt_lo + 1.0,
            "drop {drop}: front edge {front} must clip above {skirt_lo}"
        );
        assert_close(rear, skirt_lo);
        // The trim stays below the seam over the whole shell, so suspension
        // seats and closures above it are provably untouched.
        for corner in [
            Vec2 { x: lo.x, y: lo.y },
            Vec2 { x: hi.x, y: lo.y },
            Vec2 { x: lo.x, y: hi.y },
            Vec2 { x: hi.x, y: hi.y },
        ] {
            assert!(
                wedge.height_at(corner) + 0.5 < parting,
                "drop {drop}: trim must stay below the seam at {corner:?}"
            );
        }
    }
}

// Wave 2 (skirt clipping): flat parity — without tilt the gasket skirt band
// is exact and no ClipPlane exists anywhere in the assembly.
#[test]
fn overlap_flat_skirt_carries_no_clip_plane() {
    let (_, _, flat) =
        resolve_with_closure(CaseClosureSpec::default_screws(), Some(overlap_spec(None)));
    assert_prepares(&flat);
    let parting = parting_of(&flat);
    assert_eq!(skirt_band_of(&flat), (parting - 6.0, parting));
    for entry in &flat.case.bodies {
        assert!(
            !entry
                .body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::ClipPlane { .. })),
            "flat build must not clip {}",
            entry.body.id
        );
    }
}

// Wave 2 (skirt clipping): opposite tenting corners — the gasket trim follows
// the low side as the deepest corner flips across the shell.
#[test]
fn overlap_skirt_tracks_opposite_tenting_corners() {
    let mut trims = Vec::new();
    for tenting in [5.0, -5.0] {
        let (_, _, tilted) = resolve_tilted_overlap(0.0, tenting, 14.0, None);
        assert!(
            !tilted.generation_blocked,
            "tenting {tenting}: {:?}",
            tilted.diagnostics
        );
        assert_prepares(&tilted);
        let parting = parting_of(&tilted);
        let skirt_lo = parting - 14.0;
        assert_eq!(skirt_band_of(&tilted), (skirt_lo, parting));
        let (wedge, trim_origin, trim_normal) = gasket_wedge_and_trim(&tilted);
        assert_eq!(trim_normal, wedge.normal);
        assert_close(trim_origin.z, wedge.origin.z + 0.5);
        // The high side clips above the drop line while the low side reaches
        // it, mirrored across the shell.
        let mut spec = overlap_spec(None);
        spec.drop_mm = 14.0;
        let (lo, hi) = crate::geometry2d::contour_bounds(&body(&tilted, "bottom").contours);
        let mid_y = (lo.y + hi.y) / 2.0;
        let edge_at =
            |p: Vec2| crate::mechanical::tilt::clipped_skirt_edge_z_at(p, &wedge, parting, &spec);
        let (low_x, high_x) = if tenting > 0.0 {
            (hi.x, lo.x)
        } else {
            (lo.x, hi.x)
        };
        let low = edge_at(Vec2 { x: low_x, y: mid_y });
        let high = edge_at(Vec2 {
            x: high_x,
            y: mid_y,
        });
        assert_close(low, skirt_lo);
        assert!(
            high > skirt_lo + 1.0,
            "tenting {tenting}: high edge {high} must clip above {skirt_lo}"
        );
        trims.push((trim_origin, trim_normal));
    }
    // The two trims mirror: opposite anchor sides, opposite X slopes.
    assert!(trims[0].0.x < trims[1].0.x);
    assert!(trims[0].1.x < 0.0 && trims[1].1.x > 0.0);
}

// Wave 2 (skirt clipping): the tilted gasket trim coexists with the bottom
// seam seat — the groove, the soft seal, and the clip all land, suspension is
// untouched, and the seat band stays exact.
#[test]
fn overlap_tilted_skirt_clip_preserves_seam_seat_and_seal() {
    let (_, _, flat) = resolve_with_closure(
        CaseClosureSpec::default_screws(),
        Some(overlap_spec(Some(seam_gasket_spec()))),
    );
    assert!(!flat.generation_blocked, "{:?}", flat.diagnostics);
    let (_, _, tilted) = resolve_tilted_overlap(5.0, 0.0, 14.0, Some(seam_gasket_spec()));
    assert!(!tilted.generation_blocked, "{:?}", tilted.diagnostics);
    assert_prepares(&tilted);
    assert_eq!(tilted.gasket_supports, flat.gasket_supports);
    let parting = parting_of(&tilted);
    assert_close(parting, parting_of(&flat));
    assert_eq!(skirt_band_of(&tilted), (parting - 14.0, parting));
    let mut pieces = 0;
    for id in ["bottom", "top-case"] {
        for op in &body(&tilted, id).body.ops {
            if !op.id().starts_with("seam-gasket-seat") {
                continue;
            }
            assert_eq!(id, "bottom");
            let BodyOp::SubtractPrism {
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::GasketSeat),
                ..
            } = op
            else {
                panic!("unexpected seat operation {op:?}");
            };
            assert_close(*z_min, parting - 1.0);
            assert_close(*z_max, parting);
            pieces += 1;
        }
    }
    assert!(pieces > 0, "tilted bottom must keep the seam groove");
    let seal = body(&tilted, "gasket:seam");
    assert_eq!(seal.body.role, BodyRole::GasketElement);
    assert_close(seal.body.z.unwrap(), parting - 1.0);
    assert_close(seal.body.thickness, 1.0);
    let (wedge, trim_origin, trim_normal) = gasket_wedge_and_trim(&tilted);
    assert_eq!(trim_normal, wedge.normal);
    assert_close(trim_origin.z, wedge.origin.z + 0.5);
}

#[test]
fn split_seam_gasket_emits_per_region_seal_and_bom_without_moving_seats() {
    let mut switch = definition("switch", "switch", None);
    switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    let mut doc = switch_document(
        vec![
            part_at("a", "switch", 30.0, 30.0),
            part_at("b", "switch", 120.0, 30.0),
        ],
        vec![switch],
    );
    doc.layouts = [("left", "a"), ("right", "b")]
        .into_iter()
        .map(|(region, part_id)| Layout {
            id: region.into(),
            name: region.into(),
            board_id: "board".into(),
            matrix_ids: Vec::new(),
            part_ids: vec![part_id.into()],
            mirror_link: None,
        })
        .collect();
    let mut spec = two_piece_spec(2.0, None, None);
    spec.overlap = Some(overlap_spec(Some(seam_gasket_spec())));
    let mut config = configuration("board");
    config.wall_thickness = 4.0;
    doc.mechanical = Some(config);
    gasket_architecture_with(&mut doc, CaseClosureSpec::default_screws(), Some(spec));
    let contours = vec![
        rectangle(0.0, 0.0, 60.0, 60.0),
        rectangle(90.0, 0.0, 150.0, 60.0),
    ];
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(
        !assembly.generation_blocked,
        "blocked: {:?}",
        assembly.diagnostics
    );
    assert_prepares(&assembly);
    assert!(
        !assembly
            .case
            .bodies
            .iter()
            .any(|entry| entry.body.id == "gasket:seam"),
        "split build must qualify seam seal bodies per region"
    );
    assert!(
        !assembly
            .generated_materials
            .iter()
            .any(|entry| entry.id == "seam-gasket:perimeter"),
        "split build must qualify seam gasket BOM entries per region"
    );
    let parting = parting_of(&assembly);
    for region in ["left", "right"] {
        let body_id = format!("gasket:seam:{region}");
        let seal = body(&assembly, &body_id);
        assert_eq!(seal.body.role, BodyRole::GasketElement);
        assert_eq!(seal.body.explosion_group, None);
        assert_close(seal.body.z.unwrap(), parting - 1.0);
        assert_close(seal.body.thickness, 1.0);
        let material = assembly
            .generated_materials
            .iter()
            .find(|entry| entry.id == format!("seam-gasket:{region}"))
            .unwrap_or_else(|| panic!("missing BOM entry for {region}"));
        assert_eq!(material.feature_id, body_id);
        assert_eq!(material.quantity, 1);
        assert_eq!(material.material.as_deref(), Some("Silicone seam gasket"));
        assert_close(material.size.y, 1.5);
        assert_close(material.size.z, 1.0);
        assert!(material.size.x > 0.0);
    }
    let bottom = body(&assembly, "bottom");
    for idx in 0..2 {
        assert!(
            bottom
                .body
                .ops
                .iter()
                .any(|op| op.id().starts_with(&format!("seam-gasket-seat:{idx}:"))),
            "missing split seat cuts for region {idx}"
        );
    }
    assert!(
        assembly
            .gasket_supports
            .iter()
            .all(|support| !support.id.contains("seam"))
    );

    let mut plain_doc = doc;
    if let EnclosureArchitecture::Gasket {
        two_piece: Some(spec),
        ..
    } = &mut plain_doc.mechanical.as_mut().unwrap().architecture
    {
        spec.overlap.as_mut().unwrap().seam_gasket = None;
    }
    let seamless = crate::mechanical::resolve(&plain_doc, &contours);
    assert_eq!(assembly.gasket_supports, seamless.gasket_supports);
    assert!(
        !seamless
            .case
            .bodies
            .iter()
            .any(|entry| entry.body.id.starts_with("gasket:seam"))
    );
    assert!(
        !seamless
            .generated_materials
            .iter()
            .any(|entry| entry.id.starts_with("seam-gasket:"))
    );
}
