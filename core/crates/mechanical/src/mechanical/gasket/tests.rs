    use super::*;
    use crate::test_support::{
        configuration, definition, part_at, part_full, rectangle, switch_document,
    };

    #[test]
    fn union_retains_enclosed_voids_and_degenerate_rings_create_no_tracks() {
        let rect = |x0, y0, x1, y1| {
            crate::geometry2d::rect_corners(Vec2 { x: x0, y: y0 }, Vec2 { x: x1, y: y1 }).to_vec()
        };
        let base = Contour {
            points: rect(0., 0., 2., 10.),
            hole: false,
        };
        let out = union(
            &[base],
            &[
                rect(8., 0., 10., 10.),
                rect(1., 0., 9., 2.),
                rect(1., 8., 9., 10.),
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

    fn rectangle_gasket_fixture() -> (ProjectDoc, Vec<Contour>) {
        let input: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
        ))
        .unwrap();
        let document: ProjectDoc = serde_json::from_value(input["document"].clone()).unwrap();
        let contours: Vec<Contour> = serde_json::from_value(input["contours"].clone()).unwrap();
        (document, contours)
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
            document.mechanical.as_mut().unwrap().architecture =
                Some(EnclosureArchitecture::Gasket {
                    style,
                    carrier: GasketCarrier::Plate,
                    plate_mode: PlateMode::Plated,
                    compression: None,
                    closure: None,
                    two_piece: None,
                });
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
            crate::case::prepare(&assembly.case)
                .unwrap_or_else(|e| panic!("style {style:?} failed case::prepare: {e}"));

            let gasket_bodies: Vec<_> = assembly
                .case
                .bodies
                .iter()
                .filter(|b| b.body.role == Some(BodyRole::GasketElement))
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
                    let bottom = assembly
                        .case
                        .bodies
                        .iter()
                        .find(|b| b.body.id == "bottom")
                        .unwrap();
                    assert!(
                        bottom
                            .body
                            .features
                            .iter()
                            .flatten()
                            .any(|f| matches!(f, CaseFeature::SupportPrism { id, .. } if id.starts_with("retainer:")))
                    );
                    // B4: Closure lands must remain outside every O-ring relief channel opening.
                    let gasket_openings: Vec<_> = bottom
                        .body
                        .openings
                        .iter()
                        .flatten()
                        .enumerate()
                        .filter(|(idx, _)| {
                            bottom.body.feature_semantics.get(&format!("opening:{idx}"))
                                == Some(&FeatureSemantic::GasketSeat)
                        })
                        .map(|(_, opening)| opening)
                        .collect();
                    for feature in bottom.body.features.iter().flatten() {
                        if let CaseFeature::RoundSeat { id, at, .. } = feature
                            && id.starts_with("closure:")
                        {
                            assert!(
                                gasket_openings.iter().all(|opening| {
                                    !boardstudio_contracts::polygon_contains(&opening.points, *at)
                                }),
                                "O-ring channel must not cut away closure land {id} at {at:?}"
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
                    let plate = assembly
                        .case
                        .bodies
                        .iter()
                        .find(|b| b.body.id == "plate")
                        .unwrap();
                    assert!(
                        plate
                            .body
                            .feature_semantics
                            .values()
                            .any(|s| *s == FeatureSemantic::ReliefSlot)
                    );
                }
            }
        }
    }

    #[test]
    fn poron_strip_honours_two_piece_bezel_top_height() {
        let (mut document, contours) = rectangle_gasket_fixture();
        document.mechanical.as_mut().unwrap().architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: None,
            two_piece: Some(TwoPieceSpec {
                bezel_top_height: 15.0,
                bezel_margin: 3.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            }),
        });
        let assembly = crate::mechanical::resolve(&document, &contours);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let top = assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "top-case")
            .unwrap();
        // `bezel_top_height` is measured from `pcb_top = 0.0` (M2).
        assert!(top.body.z.unwrap() + top.body.thickness >= 15.0 - 1e-9);
    }

    #[test]
    fn triangular_and_concave_l_shaped_outlines_generate_gaskets_without_four_side_error() {
        let (base_doc, _) = rectangle_gasket_fixture();
        let mut triangle_doc = base_doc.clone();
        triangle_doc.parts.clear();
        triangle_doc.layouts.clear();
        let triangle_contours = vec![Contour {
            hole: false,
            points: vec![
                Vec2 { x: 0., y: 0. },
                Vec2 { x: 160., y: 0. },
                Vec2 { x: 80., y: 140. },
            ],
        }];
        let tri_assembly = crate::mechanical::resolve(&triangle_doc, &triangle_contours);
        assert!(
            !tri_assembly.generation_blocked,
            "triangle blocked: {:?}",
            tri_assembly.diagnostics
        );
        assert!(
            !tri_assembly
                .diagnostics
                .iter()
                .any(|d| d.id.starts_with("gasket-coverage:"))
        );
        crate::case::prepare(&tri_assembly.case).unwrap();

        let l_contours = vec![Contour {
            hole: false,
            points: vec![
                Vec2 { x: 0., y: 0. },
                Vec2 { x: 180., y: 0. },
                Vec2 { x: 180., y: 70. },
                Vec2 { x: 90., y: 70. },
                Vec2 { x: 90., y: 140. },
                Vec2 { x: 0., y: 140. },
            ],
        }];
        let l_assembly = crate::mechanical::resolve(&triangle_doc, &l_contours);
        assert!(
            !l_assembly.generation_blocked,
            "L-shape blocked: {:?}",
            l_assembly.diagnostics
        );
        assert!(
            !l_assembly
                .diagnostics
                .iter()
                .any(|d| d.id.starts_with("gasket-coverage:"))
        );
        crate::case::prepare(&l_assembly.case).unwrap();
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

    fn gasket_tab_catalogue_definition() -> PartDefinition {
        crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|entry| {
                entry
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == "boardstudio/gasket_tab")
            })
            .unwrap()
    }

    /// Cherish-75-style floating-PCB board: double-wing tabs on opposing long
    /// edges plus five internal flex slots.
    fn cherish_document(plate_mode: PlateMode) -> (ProjectDoc, Vec<Contour>) {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut tab = gasket_tab_catalogue_definition();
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
        config.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode,
            compression: Some(cherish_compression()),
            closure: Some(cherish_magnets()),
            two_piece: None,
        });
        doc.mechanical = Some(config);
        (doc, vec![rectangle(0.0, 0.0, 120.0, 60.0)])
    }

    fn case_body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
        assembly
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.id == id)
            .unwrap()
    }

    #[track_caller]
    fn assert_z(actual: Option<f64>, expected: f64) {
        let actual = actual.unwrap();
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected z {expected}, got {actual}"
        );
    }

    fn min_point_to_rings(point: Vec2, rings: &[Contour]) -> f64 {
        rings
            .iter()
            .flat_map(|ring| {
                ring.points.iter().enumerate().map(|(index, a)| {
                    let b = ring.points[(index + 1) % ring.points.len()];
                    crate::geometry2d::point_segment_distance(point, *a, b)
                })
            })
            .fold(f64::INFINITY, f64::min)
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
                assert_z(pad.body.z, -3.3);
                assert!((pad.body.thickness - 1.7).abs() < 1e-9);
                assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::LowerGasket));
            }
            for pad in &uppers {
                assert_z(pad.body.z, 0.0);
                assert!((pad.body.thickness - 1.7).abs() < 1e-9);
                assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::UpperGasket));
            }
            let lower_seat = lowers[0].body.z.unwrap();
            let upper_seat = uppers[0].body.z.unwrap() + uppers[0].body.thickness;
            assert!((upper_seat - lower_seat - 5.0).abs() < 1e-9);

            // Magnetic closure lowers to exact shells: opposed blind pockets
            // plus the interlocking 3.0 mm alignment step.
            let bottom = case_body(&assembly, "bottom");
            let top = case_body(&assembly, "top-case");
            assert_z(top.body.z, 1.7);
            assert!((top.body.z.unwrap() + top.body.thickness - bezel_top).abs() < 1e-9);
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
                assert!((radius * 2. - 3.1).abs() < 1e-9);
                assert!((*z_min - -0.4).abs() < 1e-9);
                assert!((*z_max - 1.7).abs() < 1e-9);
            }
            assert!(top.body.ops.iter().any(|op| matches!(
                op,
                BodyOp::SubtractCylinder { id, z_min, z_max, .. }
                if id.starts_with("magnet-pocket-upper:")
                    && (*z_min - 1.7).abs() < 1e-9
                    && (*z_max - 3.8).abs() < 1e-9
            )));
            let (bottom_step, top_step) = (
                bottom.body.ops.iter().find_map(|op| match op {
                    BodyOp::StepRabbet {
                        z_min,
                        z_max,
                        inset,
                        ..
                    } => Some((*z_min, *z_max, *inset)),
                    _ => None,
                }),
                top.body.ops.iter().find_map(|op| match op {
                    BodyOp::StepRabbet {
                        z_min,
                        z_max,
                        inset,
                        ..
                    } => Some((*z_min, *z_max, *inset)),
                    _ => None,
                }),
            );
            let (bottom_step, top_step) = (bottom_step.unwrap(), top_step.unwrap());
            assert!((bottom_step.0 - 1.7).abs() < 1e-9);
            assert!((bottom_step.1 - 4.7).abs() < 1e-9);
            assert!((bottom_step.2 - 1.0).abs() < 1e-9);
            assert!((top_step.0 - 1.7).abs() < 1e-9);
            assert!((top_step.1 - 4.85).abs() < 1e-9);
            assert!((top_step.2 - -1.2).abs() < 1e-9);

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
                assert!((z_top - -1.85).abs() < 1e-9);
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
                        gap = gap.min(min_point_to_rings(*point, &holes));
                    }
                }
                assert!(gap >= 1.0 - 1e-6, "floating plate gap {gap}");
            } else {
                assert!(assembly.plate_contours.is_empty());
                assert!(assembly.nominal_plate_contours.is_empty());
            }
            crate::case::prepare(&assembly.case).unwrap();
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
            crate::case::prepare(&assembly.case).unwrap();
        }
    }

    #[test]
    fn blossom_plate_tab_gasket_seats_and_outboard_screw_closure() {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = switch_document(
            vec![
                part_at("a", "switch", 30.0, 30.0),
                part_at("b", "switch", 60.0, 30.0),
                part_at("c", "switch", 90.0, 30.0),
            ],
            vec![switch],
        );
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: Some(CaseClosureSpec::Screws { hardware_id: None }),
            two_piece: None,
        });
        doc.mechanical = Some(config);
        let contours = vec![rectangle(0.0, 0.0, 120.0, 60.0)];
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
        let lower = case_body(&assembly, "bottom");
        let pads: Vec<_> = assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.role == Some(BodyRole::GasketElement))
            .collect();
        assert!(!pads.is_empty());
        for pad in &pads {
            if pad.body.id.ends_with(":lower") {
                assert_z(pad.body.z, 1.8);
                assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::LowerGasket));
            } else if pad.body.id.ends_with(":upper") {
                assert_z(pad.body.z, 5.0);
                assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::UpperGasket));
            } else {
                panic!("unexpected pad body {}", pad.body.id);
            }
            assert!((pad.body.thickness - 1.7).abs() < 1e-9);
        }
        // Outboard bottom-entry screws with blind upper receivers.
        let features = lower.body.features.clone().unwrap_or_default();
        assert!(features.iter().any(|feature| matches!(
            feature,
            CaseFeature::RoundSeat { id, .. } if id.starts_with("bore:")
        )));
        let top = case_body(&assembly, "top-case");
        let top_features = top.body.features.clone().unwrap_or_default();
        assert!(top_features.iter().any(|feature| matches!(
            feature,
            CaseFeature::RoundSeat { id, .. }
            if id.starts_with("insert:") || id.starts_with("tap:")
        )));
        assert!(
            assembly
                .generated_hardware
                .iter()
                .any(|hardware| hardware.id.starts_with("screw:"))
        );
        crate::case::prepare(&assembly.case).unwrap();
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
        compression: Option<GasketCompressionSpec>,
        closure: Option<CaseClosureSpec>,
        two_piece: Option<TwoPieceSpec>,
    ) {
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            two_piece,
        });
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
            None,
            Some(CaseClosureSpec::Screws { hardware_id: None }),
            Some(TwoPieceSpec {
                bezel_top_height: 8.5,
                bezel_margin: 2.0,
                parting_seam_z: Some(5.0),
                lip: None,
                blocker: None,
            }),
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        // Shells split at the authored seam while pad seats stay solved.
        let bottom = case_body(&assembly, "bottom");
        let top = case_body(&assembly, "top-case");
        let wall_top =
            bottom.body.z.unwrap() + bottom.body.thickness + bottom.body.wall_height.unwrap();
        assert!((wall_top - 5.0).abs() < 1e-9);
        assert_z(top.body.z, 5.0);
        for pad in assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.role == Some(BodyRole::GasketElement))
        {
            if pad.body.id.ends_with(":lower") {
                assert_z(pad.body.z, 1.8);
            } else if pad.body.id.ends_with(":upper") {
                assert_z(pad.body.z, 5.0);
            }
        }
        // The split pad pockets void across the seam in the upper shell.
        assert!(
            top.body
                .openings
                .iter()
                .flatten()
                .any(|opening| opening.z <= 5.0 && opening.z + opening.height >= 6.7 - 1e-9),
            "upper shell voids the split pockets"
        );
        crate::case::prepare(&assembly.case).unwrap();

        // A seam outside the pad sandwich would unload the preload: reject it.
        for seam in [0.0, 7.0] {
            let (mut doc, contours) = switched_board();
            gasket_configured(
                &mut doc,
                GasketStyle::PoronStrip,
                GasketCarrier::Plate,
                PlateMode::Plated,
                None,
                None,
                Some(TwoPieceSpec {
                    bezel_top_height: 8.5,
                    bezel_margin: 2.0,
                    parting_seam_z: Some(seam),
                    lip: None,
                    blocker: None,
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
            None,
            None,
            Some(TwoPieceSpec {
                bezel_top_height: 8.5,
                bezel_margin: 4.0,
                parting_seam_z: None,
                lip: None,
                blocker: Some(BlockerSpec {
                    gap_mm: 1.0,
                    blocked_regions: vec![rectangle(51.0, 21.0, 75.0, 39.0).points],
                }),
            }),
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        let bottom = case_body(&assembly, "bottom");
        assert!((bottom.body.wall_thickness.unwrap() - 4.0).abs() < 1e-9);
        // The blocked middle switch stays solid while its neighbors open.
        let top = case_body(&assembly, "top-case");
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
        crate::case::prepare(&assembly.case).unwrap();
    }

    #[test]
    fn gasket_alignment_lip_lowers_to_stepped_exact_shells() {
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            None,
            Some(CaseClosureSpec::Screws { hardware_id: None }),
            Some(TwoPieceSpec {
                bezel_top_height: 8.5,
                bezel_margin: 2.0,
                parting_seam_z: None,
                lip: Some(AlignmentLipSpec {
                    width: 1.0,
                    height: 0.8,
                    radial_clearance: 0.2,
                    vertical_clearance: 0.15,
                }),
                blocker: None,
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
        let bottom = case_body(&assembly, "bottom");
        let tongue = bottom.body.ops.iter().find_map(|op| match op {
            BodyOp::StepRabbet {
                z_min,
                z_max,
                inset,
                ..
            } => Some((*z_min, *z_max, *inset)),
            _ => None,
        });
        let (z_min, z_max, inset) = tongue.unwrap();
        assert!((z_min - seam).abs() < 1e-9);
        assert!((z_max - seam - 0.8).abs() < 1e-9);
        assert!((inset - 1.0).abs() < 1e-9);
        let top = case_body(&assembly, "top-case");
        let rabbet = top.body.ops.iter().find_map(|op| match op {
            BodyOp::StepRabbet {
                z_min,
                z_max,
                inset,
                ..
            } => Some((*z_min, *z_max, *inset)),
            _ => None,
        });
        let (z_min, z_max, inset) = rabbet.unwrap();
        assert!((z_min - seam).abs() < 1e-9);
        assert!((z_max - seam - 0.95).abs() < 1e-9);
        assert!((inset - -1.2).abs() < 1e-9);
        crate::case::prepare(&assembly.case).unwrap();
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
        stab_profile.cutouts = vec![
            crate::geometry2d::rect_corners(Vec2 { x: -3.0, y: -1.5 }, Vec2 { x: 3.0, y: 1.5 })
                .to_vec(),
        ];
        config.stabilizers = Some(vec![MechanicalStabilizerOverride {
            profile: Some(stab_profile),
            part_id: "a".into(),
            kind: MechanicalStabilizerKind::PlateMount,
            units: 2.0,
            rotation: None,
        }]);
        config.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plateless,
            compression: Some(cherish_compression()),
            closure: None,
            two_piece: None,
        });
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
            None,
            None,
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
            None,
            Some(CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.15,
                min_per_half: 6,
            }),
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
                .filter(|mount| mount.id.starts_with("magnet:"))
                .count(),
            6
        );
        // Every pocket keeps a 1.0 mm blind roof below the bezel top.
        let top = case_body(&assembly, "top-case");
        let bezel_top = top.body.z.unwrap() + top.body.thickness;
        for op in top.body.ops.iter() {
            if let BodyOp::SubtractCylinder { z_max, .. } = op {
                assert!(*z_max <= bezel_top - 1.0 + 1e-9);
            }
        }
        crate::case::prepare(&assembly.case).unwrap();
    }

    #[test]
    fn screw_lands_clear_the_swept_tab_envelope() {
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Pcb,
            PlateMode::Plated,
            Some(cherish_compression()),
            Some(CaseClosureSpec::Screws { hardware_id: None }),
            None,
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        // Closure rails stay outside the swept PCB + tab + lateral envelope.
        let bottom = case_body(&assembly, "bottom");
        let lands: Vec<_> = bottom
            .body
            .features
            .iter()
            .flatten()
            .filter_map(|feature| match feature {
                CaseFeature::SupportPrism { id, points, .. } if id.starts_with("land:") => {
                    Some(points)
                }
                _ => None,
            })
            .collect();
        assert!(!lands.is_empty());
        for land in lands {
            for point in land {
                assert!(
                    min_point_to_rings(*point, &contours) >= 0.5 - 1e-6,
                    "closure land intrudes into the swept envelope"
                );
            }
        }
        crate::case::prepare(&assembly.case).unwrap();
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
            Some(cherish_compression()),
            Some(cherish_magnets()),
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
                .filter(|mount| mount.id.starts_with("magnet:"))
                .count(),
            8
        );
        for pad in assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.role == Some(BodyRole::GasketElement))
        {
            if pad.body.id.ends_with(":lower") {
                assert_z(pad.body.z, -3.3);
            } else if pad.body.id.ends_with(":upper") {
                assert_z(pad.body.z, 0.0);
            }
        }
        crate::case::prepare(&assembly.case).unwrap();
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
        let tab = gasket_tab_catalogue_definition();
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
            Some(cherish_compression()),
            Some(CaseClosureSpec::Screws { hardware_id: None }),
            None,
        );
        let set_carrier = |doc: &mut ProjectDoc, new_carrier| {
            let Some(EnclosureArchitecture::Gasket { carrier, .. }) =
                &mut doc.mechanical.as_mut().unwrap().architecture
            else {
                panic!("configured gasket architecture");
            };
            *carrier = new_carrier;
        };
        let config = doc.mechanical.as_mut().unwrap();
        // Allow the physical PCB tabs to clear the cavity with either carrier.
        config.clearance = 1.2;
        config.gasket_layout = Some(fallback_gasket_layout());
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
        doc.mechanical
            .as_mut()
            .unwrap()
            .gasket_layout
            .as_mut()
            .unwrap()
            .supports = saved.clone();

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
        assert_eq!(
            doc.mechanical
                .as_ref()
                .unwrap()
                .gasket_layout
                .as_ref()
                .unwrap()
                .supports,
            saved
        );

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
                (carrier == GasketCarrier::Pcb).then(cherish_compression),
                None,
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
            Some(cherish_compression()),
            None,
            None,
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "oring plateless blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly
                .case
                .bodies
                .iter()
                .any(|entry| entry.body.id == "gasket:o-ring"
                    && (entry.body.z.unwrap() - -3.3).abs() < 1e-9)
        );
    }

    #[test]
    fn unmodeled_closures_warn_and_fall_back_to_screws() {
        for closure in [
            CaseClosureSpec::Screws {
                hardware_id: Some("third-party-m2x6".into()),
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
                None,
                Some(closure),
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
