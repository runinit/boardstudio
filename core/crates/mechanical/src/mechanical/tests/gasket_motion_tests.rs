use crate::geometry2d::inside_outline;
use crate::mechanical::gasket::internal::motion::*;
use crate::model::*;

fn validate(
    config: &MechanicalConfiguration,
    assembly: &MechanicalAssembly,
    components: &[(String, CaseOpening)],
) -> Result<(), String> {
    let prepared = crate::case::prepare(&assembly.case)?;
    validate_final(config, assembly, components, &prepared, None)
}

fn support(id: &str, points: &[Vec2], z_min: f64, z_max: f64) -> BodyOp {
    BodyOp::UnionPrism {
        id: id.into(),
        ring: ExactRing::from_polygon(points),
        z_min,
        z_max,
        semantic: None,
        allow_exterior: false,
    }
}

/// Clears foam at the configured gasket's downward travel, as staging does.
fn clear_foam_at_travel(
    config: &MechanicalConfiguration,
    assembly: &mut MechanicalAssembly,
) -> Result<(), String> {
    let spec = crate::mechanical::gasket::shared::GasketSpec::of(&config.architecture)
        .ok_or("not a gasket architecture")?;
    let settings = crate::mechanical::gasket::shared::GasketSettings::resolve(spec);
    clear_foam(
        config,
        &settings,
        spec.compression.downward_travel_mm,
        assembly,
    )
}

fn rectangle_build() -> (ProjectDoc, Vec<Contour>) {
    let input: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
    ))
    .unwrap();
    (
        serde_json::from_value(input["document"].clone()).unwrap(),
        serde_json::from_value(input["contours"].clone()).unwrap(),
    )
}

#[test]
fn resolution_blocks_a_backside_component_on_a_finalized_daughterboard_boss() {
    use crate::test_support::{definition, part_at, rectangle};
    let (mut document, contours) = rectangle_build();
    document
        .definitions
        .push(definition("socket", "utility", None));
    let mut part = part_at("back-socket", "socket", 39.8, 29.0);
    part.side = Side::Back;
    document.boards[0].part_ids.push(part.id.clone());
    document.parts.push(part);
    let config = document.mechanical.as_mut().unwrap();
    config.profiles.push(
        serde_json::from_value(serde_json::json!({
            "definitionId": "socket",
            "source": "test",
            "cutouts": [],
            "plateToPcb": 5.0,
            "clearanceVolumes": [{
                "points": rectangle(-0.2, -0.2, 0.2, 0.2).points,
            "z": -4.5,
            "height": 1.0
            }]
        }))
        .unwrap(),
    );
    let clear = crate::mechanical::resolve(&document, &contours);
    assert!(!clear.generation_blocked, "{:?}", clear.diagnostics);

    document
        .mechanical
        .as_mut()
        .unwrap()
        .attachments
        .daughterboard = Some(DaughterboardSpec {
        id: "usb-bay".into(),
        preset: DaughterboardPreset::UnifiedC3,
        width: 36.0,
        depth: 20.0,
        thickness: 0.1,
        offset: Vec2::default(),
    });
    let assembly = crate::mechanical::resolve(&document, &contours);
    assert!(assembly.generation_blocked);
    assert!(
        assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:gasket-motion"
                && finding.severity == Severity::Error
                && finding
                    .message
                    .contains("back-socket collides with bottom during downward travel")
                && finding.message.contains("Z clearance deficit 0.100 mm")),
        "{:?}; bottom: {:?}",
        assembly.diagnostics,
        assembly
            .case
            .bodies
            .iter()
            .find(|body| body.body.id == "bottom")
            .map(|shell| (&shell.body.z, shell.body.ops.len()))
    );
}

#[test]
fn band_folder_matches_per_band_section_material_bit_for_bit() {
    let (document, contours) = rectangle_build();
    let assembly = crate::mechanical::resolve(&document, &contours);
    let prepared = crate::case::prepare(&assembly.case).unwrap();
    let (mut resumed, mut screened) = (0, 0);
    for body in &prepared.bodies {
        let sections = sections(body);
        let mut levels: Vec<f64> = sections.iter().flat_map(|s| [s.z.low, s.z.high]).collect();
        levels.sort_unstable_by(f64::total_cmp);
        levels.dedup();
        let all: Vec<ZRange> = levels
            .windows(2)
            .map(|window| ZRange::new(window[0], window[1]))
            .collect();
        // Every band, and every other band (checkpoints off the previous
        // band's path must be discarded, not reused); with and without
        // screened-out bands abandoning their trailing cuts midway.
        for (bands, screen) in [
            (all.clone(), false),
            (all.iter().copied().step_by(2).collect(), false),
            (all.clone(), true),
        ] {
            let mut clipper = crate::geometry::OutlineClipper::default();
            let mut folder = BandFolder::new(&sections, &bands);
            for (index, &band) in bands.iter().enumerate() {
                let mut uncut = None;
                let folded = folder.next_material(&mut clipper, |profile, _| {
                    uncut = Some(profile.to_vec());
                    !screen || index % 2 == 0
                });
                let fresh = section_material(
                    sections.iter(),
                    band,
                    &mut crate::geometry::OutlineClipper::default(),
                );
                let label = (body.body.id.as_str(), band.low, band.high);
                match folded {
                    Some(folded) => assert_eq!(folded, fresh, "{label:?}"),
                    None => {
                        screened += 1;
                        // The screened superset covers the cut material.
                        let uncut = uncut.unwrap();
                        assert!(combine(&fresh, &uncut, Difference).is_empty(), "{label:?}");
                    }
                }
                resumed += usize::from(folder.has_checkpoints());
            }
        }
    }
    assert!(
        resumed > 0,
        "the fixture should exercise checkpoint resumption"
    );
    assert!(screened > 0, "the fixture should exercise screened bands");
}

#[test]
fn negative_z_component_uses_downward_travel_and_tolerance() {
    use crate::test_support::rectangle;
    let (document, contours) = rectangle_build();
    let mut assembly = crate::mechanical::resolve(&document, &contours);
    let floor = assembly
        .case
        .bodies
        .iter_mut()
        .find(|body| body.body.id == "bottom")
        .unwrap();
    // Hold the finalized floor fixed. Normal resolution lowers the floor to
    // fit known components, which would conceal a regression in the sweep.
    for op in &mut floor.body.ops {
        match op {
            BodyOp::Extrude { id, z_min, .. } if id.starts_with("shell-stock:") => *z_min = -7.1,
            BodyOp::SubtractPrism { id, z_min, .. } if id.starts_with("cavity:") => *z_min = -4.6,
            _ => {}
        }
    }
    let mut config = document.mechanical.clone().unwrap();
    let EnclosureArchitecture::Gasket { compression, .. } = &mut config.architecture else {
        panic!("the rectangle fixture is a gasket build");
    };
    compression.downward_travel_mm = 0.5;
    let mut component = CaseOpening {
        z: -4.5,
        height: 1.0,
        points: rectangle(49.0, 30.0, 51.0, 32.0).points,
    };
    let error = validate(
        &config,
        &assembly,
        &[("rear-socket".into(), component.clone())],
    )
    .unwrap_err();
    assert!(
        error.contains("rear-socket collides with bottom during downward travel"),
        "{error}"
    );
    assert!(error.contains("Z clearance deficit 0.450 mm"), "{error}");
    component.z = -4.04;
    validate(&config, &assembly, &[("rear-socket".into(), component)]).unwrap();
}

#[test]
fn pcb_hard_stop_engages_at_nominal_travel_but_blocks_early_contact() {
    use crate::test_support::rectangle;
    let (document, contours) = rectangle_build();
    let config = document.mechanical.as_ref().unwrap();
    let mut assembly = crate::mechanical::resolve(&document, &contours);
    let bottom = assembly
        .case
        .bodies
        .iter()
        .position(|body| body.body.id == "bottom")
        .unwrap();
    let points = rectangle(20.0, 20.0, 24.0, 24.0).points;
    let hard_stop = |top| support("hard-stop:0", &points, -1.8, top);
    assembly.case.bodies[bottom].body.ops.push(hard_stop(-1.7));
    validate(config, &assembly, &[]).unwrap();
    *assembly.case.bodies[bottom].body.ops.last_mut().unwrap() = hard_stop(-1.69);
    let error = validate(config, &assembly, &[]).unwrap_err();
    assert!(
        error.contains("pcb-reference collides with bottom during downward travel"),
        "{error}"
    );
}

#[test]
fn switch_plate_excludes_pcb_tab_and_flex_slot() {
    use crate::test_support::part_at;
    let (mut document, contours) = rectangle_build();
    document.outline.push(OutlineFeature::Polygon {
        id: "base".into(),
        anchor_part_id: None,
        points: contours[0].points.clone(),
        operation: Operation::Add,
    });
    let definition = crate::generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|d| {
            d.generator
                .as_ref()
                .is_some_and(|g| g.source == "boardstudio/gasket_tab")
        })
        .unwrap();
    document.boards[0].outline_ids.push("base".into());
    document.boards[0].part_ids.push("pcb-tab".into());
    document
        .parts
        .push(part_at("pcb-tab", &definition.id, 25.0, 70.0));
    document.definitions.push(definition);
    document.flex_slots.insert(
        "board".into(),
        vec![FlexSlotSpec {
            id: "flex".into(),
            start: Vec2 { x: 36.0, y: 26.0 },
            end: Vec2 { x: 48.0, y: 26.0 },
            width_mm: 0.8,
            end_radius_mm: 0.4,
        }],
    );
    let (cache, _, _) = crate::geometry::outlines(&document, None, &[]);
    let outline = crate::geometry::resolve_board_outline(&document, &cache, "board").unwrap();
    let assembly = crate::mechanical::resolve(&document, &outline.base_board_contours);
    let pcb = assembly.pcb_reference.as_ref().unwrap();
    // Stay outside the plate carrier's independently generated support ears.
    let tab = Vec2 { x: 25.0, y: 72.0 };
    let slot = Vec2 { x: 42.0, y: 26.0 };
    assert!(inside_outline(tab, &pcb.contours));
    assert!(!inside_outline(tab, &assembly.plate_contours));
    assert!(!inside_outline(slot, &pcb.contours));
    assert!(inside_outline(slot, &assembly.plate_contours));
}

#[test]
fn foam_clears_supports_only_within_its_swept_height() {
    let (mut document, contours) = rectangle_build();
    document.mechanical.as_mut().unwrap().plate_foam_thickness = 3.0;
    document.mechanical.as_mut().unwrap().bottom_foam_thickness = 1.0;
    let config = document.mechanical.as_ref().unwrap();
    let mut assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let pcb = assembly.pcb_reference.clone();
    let plate = assembly.plate_contours.clone();
    let square = |x: f64| {
        vec![
            Vec2 { x, y: 20. },
            Vec2 { x: x + 4., y: 20. },
            Vec2 { x: x + 4., y: 24. },
            Vec2 { x, y: 24. },
        ]
    };
    assembly
        .case
        .bodies
        .iter_mut()
        .find(|b| b.body.id == "plate-foam")
        .unwrap()
        .contours
        .push(Contour {
            hole: true,
            points: square(10.),
        });
    assembly
        .case
        .bodies
        .iter_mut()
        .find(|b| b.body.id == "bottom")
        .unwrap()
        .body
        .ops
        .extend([
            support("foam-support", &square(30.), 0.5, 1.5),
            support("bottom-foam-support", &square(40.), -2.5, -2.),
            support("travel-only", &square(60.), 3.1, 3.2),
            support("above-foam", &square(50.), 4., 4.3),
        ]);
    assert!(
        validate(config, &assembly, &[])
            .unwrap_err()
            .contains("foam")
    );
    clear_foam_at_travel(config, &mut assembly).unwrap();
    let foam = assembly
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "plate-foam")
        .unwrap();
    assert!(
        foam.contours
            .iter()
            .any(|c| c.hole && c.points.iter().any(|p| p.x < 30. && p.x > 29.))
    );
    assert!(
        !foam
            .contours
            .iter()
            .any(|c| c.hole && c.points.iter().any(|p| p.x > 49. && p.x < 55.))
    );
    assert!(
        foam.contours
            .iter()
            .any(|c| c.hole && c.points.iter().any(|p| (p.x - 10.).abs() < 1e-5))
    );
    assert!(
        foam.contours
            .iter()
            .any(|c| c.hole && c.points.iter().any(|p| p.x < 60. && p.x > 59.))
    );
    let bottom_foam = assembly
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom-foam")
        .unwrap();
    assert!(
        bottom_foam
            .contours
            .iter()
            .any(|c| c.hole && c.points.iter().any(|p| p.x < 40. && p.x > 39.))
    );
    assert_eq!(assembly.pcb_reference, pcb);
    assert_eq!(assembly.plate_contours, plate);
    validate(config, &assembly, &[]).unwrap();
    assembly
        .case
        .bodies
        .iter_mut()
        .find(|b| b.body.id == "bottom")
        .unwrap()
        .body
        .ops
        .push(support("pcb-collision", &square(70.), -1., 1.));
    clear_foam_at_travel(config, &mut assembly).unwrap();
    assert!(
        validate(config, &assembly, &[])
            .unwrap_err()
            .contains("pcb-reference")
    );
}

#[test]
fn skirt_like_stock_inside_swept_envelope_fails_motion_validation() {
    use crate::test_support::rect_points;
    let (document, contours) = rectangle_build();
    let config = document.mechanical.as_ref().unwrap().clone();
    let mut assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    validate(&config, &assembly, &[]).unwrap();
    let top = assembly
        .case
        .bodies
        .iter()
        .position(|body| body.body.id == "top-case")
        .unwrap();
    // Fixed stock far outboard of the swept assembly stays silent.
    let bottom = assembly
        .case
        .bodies
        .iter()
        .find(|body| body.body.id == "bottom")
        .unwrap();
    let outer_points: Vec<Vec2> = bottom
        .contours
        .iter()
        .flat_map(|ring| ring.points.clone())
        .collect();
    let max = crate::geometry2d::points_bounds(&outer_points).1;
    let outboard = rect_points(max.x + 10.0, max.y / 2.0, max.x + 14.0, max.y / 2.0 + 4.0);
    assembly.case.bodies[top]
        .body
        .ops
        .push(support("skirt-wall:outboard", &outboard, 0.05, 0.5));
    validate(&config, &assembly, &[]).unwrap();
    // The same wall crossing the PCB sweep (proven PCB footprint from the
    // hard-stop suite) fails at the upward travel extreme.
    assembly.case.bodies[top].body.ops.pop();
    let points = rect_points(20.0, 20.0, 24.0, 24.0);
    assembly.case.bodies[top]
        .body
        .ops
        .push(support("skirt-wall:inboard", &points, 0.05, 0.5));
    let error = validate(&config, &assembly, &[]).unwrap_err();
    assert!(
        error.contains("pcb-reference collides with top-case during upward travel"),
        "{error}"
    );
    assert!(error.contains("Z clearance deficit 0.100 mm"), "{error}");
}

#[test]
fn seam_gasket_body_never_blocks_motion() {
    use crate::test_support::{rect_points, two_piece_spec};
    let (mut document, contours) = rectangle_build();
    let mut spec = two_piece_spec(2.0, None, None);
    spec.overlap = Some(ShellOverlapSpec {
        drop_mm: 6.0,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm: 0.2,
        edge_clearance_mm: 0.5,
        seam_gasket: Some(SeamGasketSpec {
            thickness_mm: 1.0,
            width_mm: 1.5,
        }),
    });
    document.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: Some(spec),
    };
    let config = document.mechanical.as_ref().unwrap().clone();
    let mut assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:gasket-motion"),
        "{:?}",
        assembly.diagnostics
    );
    validate(&config, &assembly, &[]).unwrap();
    // Even seam-body stock crossing the PCB sweep stays silent: soft
    // elements never obstruct motion, unlike fixed skirt walls.
    let seam = assembly
        .case
        .bodies
        .iter()
        .position(|body| body.body.id == "gasket:seam")
        .unwrap();
    let points = rect_points(20.0, 20.0, 24.0, 24.0);
    assembly.case.bodies[seam]
        .body
        .ops
        .push(support("seam:sweep-crossing", &points, 0.05, 0.5));
    validate(&config, &assembly, &[]).unwrap();
}

// Wave 2 (lanes D/C): motion validation runs against the real overlapping
// stock — the descending skirt band is present on the top case — and the
// outboard shroud stays clear of the PCB sweep at both travel extremes,
// matching the flush verdict.
#[test]
fn overlap_real_skirt_passes_motion_validation() {
    use crate::test_support::{assert_prepares, two_piece_spec};
    let (document, contours) = rectangle_build();
    let flush = crate::mechanical::resolve(&document, &contours);
    assert!(!flush.generation_blocked, "{:?}", flush.diagnostics);
    let mut overlapped_doc = document.clone();
    let mut spec = two_piece_spec(2.0, None, None);
    spec.overlap = Some(ShellOverlapSpec {
        drop_mm: 6.0,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm: 0.2,
        edge_clearance_mm: 0.5,
        seam_gasket: None,
    });
    overlapped_doc.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: Some(spec),
    };
    let config = overlapped_doc.mechanical.as_ref().unwrap().clone();
    let assembly = crate::mechanical::resolve(&overlapped_doc, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert_prepares(&assembly);
    // Real skirt stock below the seam participated in validation.
    let skirt = assembly
        .case
        .bodies
        .iter()
        .find(|body| body.body.id == "top-case")
        .unwrap()
        .body
        .ops
        .iter()
        .find(|op| matches!(op, BodyOp::Extrude { id, .. } if id == "overlap-skirt:0"))
        .expect("descending skirt band");
    match skirt {
        BodyOp::Extrude {
            holes,
            z_min,
            z_max,
            ..
        } => {
            assert_eq!(holes.len(), 1);
            assert!(*z_max > *z_min);
        }
        op => panic!("expected a skirt ring extrusion, got {op:?}"),
    }
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:gasket-motion"),
        "{:?}",
        assembly.diagnostics
    );
    validate(&config, &assembly, &[]).unwrap();
}
