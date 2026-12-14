use super::*;
use crate::test_support::*;

#[test]
fn stack_is_explicit_and_revision_tagged() {
    let mut doc = ProjectDoc::empty("test", "test");
    doc.revision = 7;
    doc.boards.push(board("board", vec![], 1.6));
    doc.mechanical = Some(config());
    let result = resolve(&doc, &[]);
    assert_eq!(result.revision, 7);
    assert_eq!(
        result.stack.iter().find(|l| l.id == "bottom").unwrap().z,
        -4.1
    );
    assert_eq!(result.case.bodies[0].contours, result.plate_contours);
}
#[test]
fn custom_dimensions_and_disabled_foam_survive_normalization() {
    let mut c = config();
    c.plate_thickness = 1.8;
    c.plate_foam_thickness = 0.0;
    c.bottom_foam_thickness = 0.0;
    c.bottom_thickness = 4.2;
    c.clearance = 0.45;
    let processes = normalized_processes(&c);
    assert_eq!(c.plate_thickness, 1.8);
    assert_eq!(c.bottom_thickness, 4.2);
    assert_eq!(c.clearance, 0.45);
    assert_eq!(
        processes
            .iter()
            .find(|item| item.part_id == "plate-foam")
            .unwrap()
            .thickness,
        Some(0.0)
    );
    assert_eq!(
        processes
            .iter()
            .find(|item| item.part_id == "bottom-foam")
            .unwrap()
            .thickness,
        Some(0.0)
    );
}
#[test]
fn foam_fallback_cutouts_are_preserved_and_only_inferred_parts_are_reported() {
    let mut doc = ProjectDoc::empty("foam", "foam");
    doc.boards.push(board(
        "board",
        vec![
            "front-a".into(),
            "front-b".into(),
            "back".into(),
            "back-b".into(),
        ],
        1.6,
    ));
    doc.parts.extend([
        part_full(
            "front-a",
            "courtyard-part",
            "U1",
            20.0,
            20.0,
            0.0,
            Side::Front,
        ),
        part_full(
            "front-b",
            "courtyard-part",
            "U2",
            23.0,
            20.0,
            0.0,
            Side::Front,
        ),
        part_full("back", "pad-only-part", "J1", 70.0, 70.0, 0.0, Side::Back),
        part_full("back-b", "pad-only-part", "J2", 90.0, 70.0, 0.0, Side::Back),
    ]);
    doc.definitions.extend([
        serde_json::from_value(serde_json::json!({
            "id":"courtyard-part", "name":"No model front component", "kind":"custom",
            "courtyard":[{"x":-4,"y":-3},{"x":4,"y":-3},{"x":4,"y":3},{"x":-4,"y":3}],
            "pads":[]
        }))
        .unwrap(),
        serde_json::from_value(serde_json::json!({
            "id":"pad-only-part", "name":"No model back component", "kind":"connector",
            "courtyard":[], "pads":[{"id":"1","number":"1","at":{"x":1,"y":0},
            "size":{"x":4,"y":2},"shape":"rect","rotation":90}]
        }))
        .unwrap(),
    ]);
    let mut configuration = config();
    configuration.clearance = 0.3;
    doc.mechanical = Some(configuration);
    let outline = [rectangle(0.0, 0.0, 100.0, 100.0)];

    let assembly = resolve(&doc, &outline);
    let plate_foam = assembly
        .case
        .bodies
        .iter()
        .find(|body| body.body.id == "plate-foam")
        .unwrap();
    let bottom_foam = assembly
        .case
        .bodies
        .iter()
        .find(|body| body.body.id == "bottom-foam")
        .unwrap();
    let hole_bounds = |body: &CaseIR| {
        body.contours
            .iter()
            .filter(|contour| contour.hole)
            .map(|contour| {
                let min_x = contour
                    .points
                    .iter()
                    .map(|point| point.x)
                    .fold(f64::INFINITY, f64::min);
                let max_x = contour
                    .points
                    .iter()
                    .map(|point| point.x)
                    .fold(f64::NEG_INFINITY, f64::max);
                (min_x, max_x)
            })
            .collect::<Vec<_>>()
    };
    let front_holes = hole_bounds(plate_foam);
    let mut back_holes = hole_bounds(bottom_foam);
    back_holes.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(
        front_holes.len(),
        1,
        "overlapping courtyard clearances are unioned"
    );
    assert!((front_holes[0].0 - 15.7).abs() < 0.01);
    assert!((front_holes[0].1 - 27.3).abs() < 0.01);
    assert_eq!(back_holes.len(), 2, "back-side pads clear only bottom foam");
    assert!((back_holes[0].0 - 67.45).abs() < 0.01);
    assert!((back_holes[0].1 - 70.55).abs() < 0.01);
    assert!((back_holes[1].0 - 87.45).abs() < 0.01);
    assert!((back_holes[1].1 - 90.55).abs() < 0.01);
    let approximation_findings: Vec<_> = assembly
        .diagnostics
        .iter()
        .filter(|finding| finding.id.starts_with("mechanical:foam-approximation"))
        .collect();
    assert_eq!(
        approximation_findings.len(),
        1,
        "{approximation_findings:?}"
    );
    let finding = approximation_findings[0];
    assert_eq!(finding.id, "mechanical:foam-approximation");
    assert_eq!(finding.severity, Severity::Info);
    assert_eq!(finding.scope, Scope::Case);
    assert_eq!(finding.target_ids, ["back", "back-b"]);
    assert!(!assembly.generation_blocked);
}

#[test]
fn absent_foam_bounds_and_missing_definitions_still_warn_per_part() {
    let mut doc = switch_document(
        vec![
            part_at("bare", "bare-definition", 15.0, 20.0),
            part_at("undefined", "missing-definition", 30.0, 20.0),
        ],
        vec![definition("bare-definition", "custom", None)],
    );
    doc.mechanical = Some(config());

    let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 50.0, 50.0)]);
    let warnings: Vec<_> = assembly
        .diagnostics
        .iter()
        .filter(|finding| finding.id.starts_with("mechanical:foam-bounds:"))
        .collect();
    assert_eq!(warnings.len(), 2, "{:?}", assembly.diagnostics);
    for part_id in ["bare", "undefined"] {
        assert!(warnings.iter().any(|finding| {
            finding.id == format!("mechanical:foam-bounds:{part_id}")
                && finding.severity == Severity::Warning
                && finding.target_ids == [part_id]
        }));
    }
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id.starts_with("mechanical:foam-approximation"))
    );
}

#[test]
fn integrated_frame_uses_lid_and_separate_bottom() {
    let mut doc = ProjectDoc::empty("test", "test");
    doc.boards.push(board("board", vec![], 1.6));
    let mut c = config();
    c.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: true,
        bottom_style: MechanicalBottomStyle::Shell,
        middle_frame: false,
    };
    doc.mechanical = Some(c);
    let resolved = resolve(&doc, &[rectangle(0.0, 0.0, 50.0, 50.0)]);
    let plate = &resolved
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "plate")
        .unwrap()
        .body;
    assert_eq!(plate.role, BodyRole::Plate);
    assert!(plate.wall_height_from_ops() > 0.0);
    assert!((plate.z.unwrap() + plate.wall_height_from_ops() - 3.5).abs() < 1e-9);
    let bottom = &resolved
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom")
        .unwrap()
        .body;
    assert_eq!(bottom.role, BodyRole::BottomCase);
    assert!(
        !bottom.ops.iter().any(|op| op.id().starts_with("cavity:")),
        "separate bottom stays a flat sheet"
    );
}

#[test]
fn integrated_plate_keeps_walls_roof_boss_and_through_hole_with_and_without_allowance() {
    for allowance in [None, Some(0.25)] {
        let mut doc = ProjectDoc::empty("test", "test");
        doc.boards.push(board("board", vec![], 1.6));
        let mut c = config();
        c.wall_thickness = 8.0;
        c.opening_allowance = allowance;
        c.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: true,
            bottom_style: MechanicalBottomStyle::Shell,
            middle_frame: false,
        };
        c.closure_mounts = Some(vec![ClosureMount::new(
            ClosureMountKind::Screw,
            Mount {
                id: "closure-1".into(),
                at: Vec2 { x: 10.0, y: 46.0 },
                kind: MountKind::Boss,
                hole_diameter: 2.2,
                boss_diameter: Some(6.0),
                height: Some(4.0),
            },
        )]);
        doc.mechanical = Some(c);
        let resolved = resolve(&doc, &[rectangle(0.0, 0.0, 80.0, 50.0)]);
        assert!(
            !resolved.generation_blocked,
            "allowance={allowance:?}: {:?}",
            resolved.diagnostics
        );
        let plate = &resolved
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "plate")
            .unwrap()
            .body;
        assert_eq!(plate.role, BodyRole::Plate);
        assert!(plate.is_lid_shell());
        assert!(!plate.is_flat_plate());
        let wall_base = plate.z.expect("plate z");
        assert!(
            (wall_base + plate.wall_height_from_ops() - 3.5).abs() < 1e-6,
            "walls must reach plate_bottom (3.5)"
        );
        assert!(
            plate.ops.iter().any(|op| matches!(
                op,
                BodyOp::Extrude { id, z_min, z_max, .. }
                    if id == "shell-stock:0"
                        && (*z_min - wall_base).abs() < 1e-6
                        && (*z_max - 5.0).abs() < 1e-6
            )),
            "allowance={allowance:?}: missing shell-stock:0 [{wall_base}..5.0]: {:?}",
            plate.ops
        );
        assert!(
            plate.ops.iter().any(|op| matches!(
                op,
                BodyOp::SubtractPrism { id, z_min, z_max, .. }
                    if id == "cavity:0:0"
                        && (*z_min - wall_base).abs() < 1e-6
                        && (*z_max - 3.5).abs() < 1e-6
            )),
            "allowance={allowance:?}: missing cavity:0:0 [{wall_base}..3.5]: {:?}",
            plate.ops
        );
        assert!(
            plate.ops.iter().any(|op| matches!(
                op,
                BodyOp::UnionCylinder { id, z_min, z_max, .. }
                    if id == "boss:closure-1"
                        && (*z_min - -0.5).abs() < 1e-6
                        && (*z_max - 3.5).abs() < 1e-6
            )),
            "allowance={allowance:?}: missing boss:closure-1 [-0.5..3.5]: {:?}",
            plate.ops
        );
        assert!(
            plate.ops.iter().any(|op| matches!(
                op,
                BodyOp::SubtractCylinder { id, z_min, z_max, .. }
                    if id == "hole:closure-1"
                        && (*z_min - wall_base).abs() < 1e-6
                        && (*z_max - 5.0).abs() < 1e-6
            )),
            "allowance={allowance:?}: missing through hole:closure-1 [{wall_base}..5.0]: {:?}",
            plate.ops
        );
    }

    // DFM screens wall thickness on integrated lid-like plates (skipped on flat plates).
    let mut doc = ProjectDoc::empty("dfm-wall", "dfm-wall");
    doc.boards.push(board("board", vec![], 1.6));
    let mut c = config();
    c.wall_thickness = 0.4;
    c.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: true,
        bottom_style: MechanicalBottomStyle::Shell,
        middle_frame: false,
    };
    doc.mechanical = Some(c);
    let resolved = resolve(&doc, &[rectangle(0.0, 0.0, 80.0, 50.0)]);
    assert!(
        resolved
            .diagnostics
            .iter()
            .any(|f| f.id == "mechanical:dfm:wall:plate"),
        "expected DFM wall check on integrated plate: {:?}",
        resolved.diagnostics
    );
}
#[test]
fn gasket_mode_places_discrete_supports_and_retaining_frame_from_defaults() {
    let mut doc = ProjectDoc::empty("gaskets", "Gaskets");
    doc.boards.push(board("board", vec![], 1.6));
    let mut settings = config();
    settings.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    doc.mechanical = Some(settings);
    let contours = vec![rectangle(0., 0., 130., 90.)];
    let result = resolve(&doc, &contours);
    assert!(!result.generation_blocked, "{:?}", result.diagnostics);
    assert!(
        result
            .case
            .bodies
            .iter()
            .any(|b| b.body.id == "top-case" && b.body.role == BodyRole::TopCase)
    );
    assert!(
        BodyDetails::new(&prepare_body(body(&result, "bottom")))
            .openings
            .iter()
            .any(|detail| detail.semantic == Some(FeatureSemantic::GasketSeat))
    );
}

#[test]
fn manual_gasket_anchors_are_exact_persistent_and_invalidated_by_outline_changes() {
    let mut doc = ProjectDoc::empty("gaskets", "Gaskets");
    doc.boards.push(board("board", vec![], 1.6));
    let mut settings = config();
    // The pre-cutover manual phase pinned explicit 12x3 mm pads
    // (`gasket_layout.length = 12`); the new pad default is 80 mm, whose
    // manual-anchor fallback length blows the pocket wall budget. Keep
    // `auto_size` on: the old `auto_size: None` defaulted to true.
    let mut architecture = snug_plate_tab_gasket();
    if let EnclosureArchitecture::Gasket { pad, .. } = &mut architecture {
        pad.length_mm = 12.0;
    }
    settings.architecture = architecture;
    doc.mechanical = Some(settings);
    let mut contours = vec![rectangle(0., 0., 130., 90.)];
    let first = resolve(&doc, &contours);
    let support = &first.gasket_supports[0];
    let anchor = support.anchor + 0.0007;
    doc.mechanical.as_mut().unwrap().gasket_supports = vec![MechanicalGasketAnchor {
        length: None,
        width: None,
        placement: None,
        id: support.id.clone(),
        region_id: support.region_id.clone(),
        outline_key: support.outline_key.clone(),
        anchor,
        unlinked: false,
    }];
    let moved = resolve(&doc, &contours);
    assert!(!moved.generation_blocked, "{:?}", moved.diagnostics);
    assert!((moved.gasket_supports[0].anchor - anchor).abs() < 1e-9);
    let saved = serde_json::to_string(&doc).unwrap();
    let reopened: ProjectDoc = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        moved.gasket_supports,
        resolve(&reopened, &contours).gasket_supports
    );
    contours[0].points[1].x += 1.;
    assert!(resolve(&doc, &contours).generation_blocked);
}

#[test]
fn gasket_support_reaches_plate_without_rigid_contact() {
    let mut doc = ProjectDoc::empty("test", "test");
    doc.boards.push(board("board", vec![], 1.6));
    let mut c = config();
    c.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    doc.mechanical = Some(c);
    let resolved = resolve(&doc, &[rectangle(0.0, 0.0, 50.0, 50.0)]);
    assert!(!resolved.generation_blocked, "{:?}", resolved.diagnostics);
    let bottom_case = body(&resolved, "bottom");
    let bottom = &bottom_case.body;
    let top_case = resolved
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "top-case")
        .unwrap();
    assert_eq!(top_case.body.role, BodyRole::TopCase);
    assert!((bottom.extrude_z_span().unwrap().1 - top_case.body.z.unwrap()).abs() < 1e-9);
    assert!(
        BodyDetails::new(&prepare_body(bottom_case))
            .openings
            .iter()
            .any(|detail| detail.semantic == Some(FeatureSemantic::GasketSeat))
    );
}
#[test]
fn cable_exit_regenerates_single_foam_envelope_without_mutation() {
    let mut doc = ProjectDoc::empty("test", "test");
    doc.boards.push(board("board", vec![], 1.6));
    let mut c = config();
    c.battery = Some(MechanicalBattery {
        size: Vec3 {
            x: 8.0,
            y: 8.0,
            z: 3.0,
        },
        at: Vec2 { x: 20.0, y: 20.0 },
        cable_exit: Vec2 { x: 35.0, y: 20.0 },
        cable_width: Some(2.0),
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    doc.mechanical = Some(c);
    let outline = [rectangle(0.0, 0.0, 50.0, 50.0)];
    let saved = doc.clone();
    let first = resolve(&doc, &outline);
    assert_eq!(doc, saved);
    doc.mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .cable_exit
        .y = 35.0;
    let second = resolve(&doc, &outline);
    let foam = |assembly: MechanicalAssembly| {
        assembly
            .case
            .bodies
            .into_iter()
            .find(|body| body.body.id == "bottom-foam")
            .unwrap()
            .contours
    };
    let a = foam(first);
    let b = foam(second);
    assert_ne!(a, b);
    assert_eq!(a.iter().filter(|contour| contour.hole).count(), 1);
    assert_eq!(b.iter().filter(|contour| contour.hole).count(), 1);
}
#[test]
fn rejects_impossible_gasket_foam() {
    let foam = "mechanical:foam-engagement";
    for (thickness, expected) in [(4.0, true), (1.0, false)] {
        let mut doc = ProjectDoc::empty("test", "test");
        let mut c = config();
        c.plate_foam_thickness = thickness;
        c.architecture = EnclosureArchitecture::plate_tab_gasket_default();
        doc.mechanical = Some(c);
        let result = resolve(&doc, &[]);
        assert_eq!(
            result.diagnostics.iter().any(|d| d.id == foam),
            expected,
            "foam {thickness}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn tray_supports_follow_the_floor_on_a_sheet_bottom() {
    let mut doc = ProjectDoc::empty("stack", "Stack");
    doc.boards.push(board("board", vec![], 1.6));
    let mut configuration = config();
    configuration.mounts = vec![Mount {
        id: "suspension".into(),
        at: Vec2 { x: 10.0, y: 10.0 },
        kind: MountKind::Hole,
        hole_diameter: 2.0,
        boss_diameter: Some(5.0),
        height: None,
    }];
    let mut bottom = part_process("bottom");
    bottom.method = PlateMethod::CutSheet;
    configuration.part_processes = Some(vec![bottom]);
    for foam in [0.0, 0.5, 1.2] {
        configuration.bottom_foam_thickness = foam;
        doc.mechanical = Some(configuration.clone());
        let result = resolve(&doc, &[rectangle(0.0, 0.0, 30.0, 30.0)]);
        assert!(!result.generation_blocked, "{:?}", result.diagnostics);
        let spacer = result
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "spacer:suspension");
        if foam == 0.0 {
            assert!(spacer.is_none());
            let bottom = result
                .case
                .bodies
                .iter()
                .find(|b| b.body.id == "bottom")
                .unwrap();
            assert!(
                BodyDetails::new(&prepare_body(bottom))
                    .regions
                    .iter()
                    .flat_map(|region| &region.mounts)
                    .any(|mount| mount.id == "suspension"
                        && mount.bore.is_some()
                        && mount.boss.is_none())
            );
        } else {
            let spacer = &spacer.unwrap().body;
            assert!((spacer.z.unwrap() + 1.6 + foam).abs() < 1e-9);
            assert!((spacer.thickness - foam).abs() < 1e-9);
        }
    }
}

#[test]
fn legacy_web_and_fr4_corners_remain_advisory() {
    let mut doc = ProjectDoc::empty("checks", "Checks");
    doc.boards.push(board("board", vec![], 1.6));
    let mut hole = rectangle(0.5, 10., 8., 17.);
    hole.hole = true;
    let outline = [rectangle(0., 0., 30., 30.), hole];
    let mut config = config();
    config.wall_thickness = 0.1;
    config.clearance = 0.0;
    doc.mechanical = Some(config);
    let assembly = resolve(&doc, &outline);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        assembly
            .diagnostics
            .iter()
            .any(|f| f.id.starts_with("mechanical:dfm:web:") && f.severity == Severity::Warning)
    );

    let config = doc.mechanical.as_mut().unwrap();
    config.method = PlateMethod::PcbFr4;
    let assembly = resolve(&doc, &outline);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        assembly
            .diagnostics
            .iter()
            .any(|f| f.id.starts_with("mechanical:dfm:routed-radius:plate:")
                && f.severity == Severity::Warning)
    );
}

#[test]
fn a_project_profile_overrides_the_definition_profile() {
    let mut document = ProjectDoc::empty("profile-override", "Profile override");
    document
        .boards
        .push(board("board", vec!["part".into()], 1.6));
    document
        .parts
        .push(part_at("part", "component", 10.0, 10.0));

    let mut inherited = profile("component");
    inherited.cutouts = vec![rectangle(-1.0, -1.0, 1.0, 1.0).points];
    let mut definition = definition("component", "controller", None);
    definition.mechanical_profile = Some(inherited.clone());
    document.definitions.push(definition);

    let mut configuration = config();
    let fallback = super::super::stack::resolve_profiles(&document, &configuration).unwrap();
    assert_eq!(fallback.config.profiles, [inherited.clone()]);

    let mut project = inherited;
    project.cutouts = vec![rectangle(-2.0, -2.0, 2.0, 2.0).points];
    configuration.profiles.push(project.clone());
    let effective = super::super::stack::resolve_profiles(&document, &configuration).unwrap();
    assert_eq!(effective.config.profiles, [project]);
}

#[test]
fn profiled_tray_standoffs_clear_bottom_components_and_the_pcb() {
    use ManufacturingProcessProfile::*;
    let mut doc = switch_document(
        vec![part_full("diode", "diode", "D1", 20., 20., 0., Side::Back)],
        vec![definition("diode", "passive", None)],
    );
    let mut config = crate::mechanical::edit::default_configuration(&doc, "board").unwrap();
    config.closure_mounts = Some(vec![]);
    config.mounts = vec![Mount {
        id: "tray-support".into(),
        at: Vec2 { x: 10., y: 10. },
        kind: MountKind::Hole,
        hole_diameter: 2.2,
        boss_diameter: Some(6.2),
        height: None,
    }];
    let pcb = [rectangle(0., 0., 80., 60.)];
    for process in [
        Jlc3dpFdm,
        Jlc3dpSla,
        Jlc3dpMjfSls,
        JlcCncMetal,
        JlcCncPlastic,
    ] {
        let bottom = config
            .part_processes
            .as_mut()
            .unwrap()
            .iter_mut()
            .find(|part| part.part_id == "bottom")
            .unwrap();
        bottom.profile = Some(process);
        bottom.method = process.method();
        bottom.material = process.material_options()[0].into();
        for protrusion in [0., 4.] {
            let mut diode = profile("diode");
            diode.clearance_volumes = (protrusion > 0.).then(|| {
                vec![CaseOpening {
                    points: rectangle(-1., -1., 1., 1.).points,
                    z: -config.pcb_thickness - protrusion,
                    height: protrusion,
                }]
            });
            config.profiles = if protrusion > 0. {
                vec![diode]
            } else {
                Vec::new()
            };
            doc.mechanical = Some(config.clone());
            let assembly = resolve(&doc, &pcb);
            assert!(
                !assembly.generation_blocked,
                "{process:?} {:?}",
                assembly.diagnostics
            );
            let prepared = prepare_body(body(&assembly, "bottom"));
            let body = &prepared.body;
            let details = BodyDetails::new(&prepared);
            let standoff = details.regions[0].mounts[0].boss.unwrap();
            let expected = protrusion.max(2.5);
            assert!((standoff.span.high - standoff.span.low - expected).abs() < 1e-7);
            assert!(
                (body.z.unwrap() + body.thickness + config.pcb_thickness + expected).abs() < 1e-7
            );
        }
    }
}

#[test]
fn pure_middle_frame_produces_exact_outer_and_inner_ring_contours_for_printed_and_cnc() {
    let mut doc = ProjectDoc::empty("mid", "Middle");
    doc.boards.push(board("board", vec![], 1.6));
    let mut cfg = config();
    cfg.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Sheet,
        middle_frame: true,
    };
    cfg.wall_thickness = 6.0;
    cfg.clearance = 0.2;
    cfg.closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Screw,
        Mount {
            id: "c1".into(),
            at: Vec2 { x: -3.2, y: 20.0 },
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        },
    )]);
    doc.mechanical = Some(cfg);

    let outline = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let printed = resolve(&doc, &outline);
    assert!(!printed.generation_blocked, "{:?}", printed.diagnostics);
    let mid = printed
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "middle-frame")
        .unwrap();
    assert_eq!(mid.body.role, BodyRole::MidLayer);
    assert_eq!(mid.body.wall_height_from_ops(), 0.0);
    let outers: Vec<_> = mid.contours.iter().filter(|c| !c.hole).collect();
    let holes: Vec<_> = mid.contours.iter().filter(|c| c.hole).collect();
    assert_eq!(outers.len(), 1);
    assert_eq!(holes.len(), 1);
    let bounds = |pts: &[Vec2]| {
        (
            pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
            pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
            pts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max),
            pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max),
        )
    };
    assert_eq!(bounds(&outers[0].points), (-6.2, -6.2, 66.2, 46.2));
    assert_eq!(bounds(&holes[0].points), (-0.2, -0.2, 60.2, 40.2));

    // CNC middle-frame applies corner clearance relief and rounds internal ring corners.
    let mut cnc_doc = doc.clone();
    let cnc_cfg = cnc_doc.mechanical.as_mut().unwrap();
    cnc_cfg.part_processes = Some(vec![MechanicalPartProcess {
        profile: Some(ManufacturingProcessProfile::JlcCncMetal),
        ..default_layer_process("middle-frame", PlateMethod::Cnc, 1.0)
    }]);
    let cnc = resolve(&cnc_doc, &outline);
    assert!(!cnc.generation_blocked, "{:?}", cnc.diagnostics);
    let cnc_mid = cnc
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "middle-frame")
        .unwrap();
    let cnc_hole = cnc_mid.contours.iter().find(|c| c.hole).unwrap();
    assert!(cnc_hole.points.len() > 4);
    assert!(!cnc.diagnostics.iter().any(|f| {
        f.id.starts_with("mechanical:dfm:routed-radius:middle-frame")
    }));
}

#[test]
fn resolve_dispatches_via_architecture_and_warns_cleanly_for_wave5b_variants() {
    let mut doc = ProjectDoc::empty("arch", "Arch");
    doc.boards.push(board("board", vec![], 1.6));
    let mut cfg = config();
    cfg.architecture = EnclosureArchitecture::default();
    cfg.mounts = vec![Mount {
        id: "m1".into(),
        at: Vec2 { x: 15.0, y: 15.0 },
        kind: MountKind::Hole,
        hole_diameter: 2.2,
        boss_diameter: Some(5.0),
        height: None,
    }];
    doc.mechanical = Some(cfg);
    let outline = [rectangle(0.0, 0.0, 40.0, 40.0)];

    // Explicit EnclosureArchitecture::Tray routes through TrayCompiler even if legacy mount=Rigid.
    let tray = resolve(&doc, &outline);
    assert!(!tray.generation_blocked, "{:?}", tray.diagnostics);
    let plate = tray
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "plate")
        .unwrap();
    assert!(
        !plate.body.ops.iter().any(|op| {
            let id = op.id();
            id.contains("m1")
                && (id.starts_with("hole:")
                    || id.starts_with("boss:")
                    || id.starts_with("seat:")
                    || id.starts_with("counterbore:")
                    || id.starts_with("countersink:"))
        }),
        "Tray architecture must not drill suspension holes through plate"
    );
    assert!(
        tray.pcb_mount_requirements
            .iter()
            .any(|req| req.id == "m1" && (req.drill_diameter - 2.2).abs() < 1e-9)
    );

    // Wave 5B TwoPiece architecture compiles real BottomCase + TopCase + Plate shells cleanly.
    doc.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::TwoPiece {
        spec: TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
            overlap: None,
        },
    };
    let two_piece = resolve(&doc, &outline);
    assert!(!two_piece.generation_blocked, "{:?}", two_piece.diagnostics);
    assert!(
        !two_piece
            .diagnostics
            .iter()
            .any(|f| f.id == "mechanical:architecture-pending"),
        "TwoPiece should compile via its real Wave 5B compiler without pending warnings"
    );
    assert!(
        two_piece
            .case
            .bodies
            .iter()
            .any(|body| body.body.role == BodyRole::TopCase)
    );
    assert!(
        two_piece
            .case
            .bodies
            .iter()
            .any(|body| body.body.role == BodyRole::BottomCase)
    );
}

#[test]
fn middle_frame_supports_multi_region_cnc_fillets_and_split_dumbbell_cavities() {
    let mut doc = ProjectDoc::empty("mid-multi", "MiddleMulti");
    doc.boards.push(board("board", vec![], 1.6));
    let mut cfg = config();
    cfg.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Sheet,
        middle_frame: true,
    };
    cfg.wall_thickness = 4.0;
    cfg.clearance = 0.2;
    cfg.part_processes = Some(vec![MechanicalPartProcess {
        profile: Some(ManufacturingProcessProfile::JlcCncMetal),
        ..default_layer_process("middle-frame", PlateMethod::Cnc, 1.0)
    }]);
    doc.mechanical = Some(cfg);

    // Two disjoint regions: both cavities must be filleted (M1).
    let two_regions = [
        rectangle(0.0, 0.0, 30.0, 30.0),
        rectangle(60.0, 0.0, 90.0, 30.0),
    ];
    let multi = resolve(&doc, &two_regions);
    assert!(!multi.generation_blocked, "{:?}", multi.diagnostics);
    let mid = multi
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "middle-frame")
        .unwrap();
    let holes: Vec<_> = mid.contours.iter().filter(|c| c.hole).collect();
    assert_eq!(holes.len(), 2);
    assert!(holes.iter().all(|hole| hole.points.len() > 4));

    // Narrow-neck dumbbell polygon where inward `-wall_thickness` splits one outer ring
    // into two inner cavities (M2): verify multi-result offset_polygon and solid collapse.
    let dumbbell_points = vec![
        Vec2 { x: 0.0, y: 0.0 },
        Vec2 { x: 24.0, y: 0.0 },
        Vec2 { x: 24.0, y: 9.0 },
        Vec2 { x: 36.0, y: 9.0 },
        Vec2 { x: 36.0, y: 0.0 },
        Vec2 { x: 60.0, y: 0.0 },
        Vec2 { x: 60.0, y: 24.0 },
        Vec2 { x: 36.0, y: 24.0 },
        Vec2 { x: 36.0, y: 15.0 },
        Vec2 { x: 24.0, y: 15.0 },
        Vec2 { x: 24.0, y: 24.0 },
        Vec2 { x: 0.0, y: 24.0 },
    ];
    let split_holes =
        crate::case::offset_polygon(&dumbbell_points, -4.0, "middle-frame").expect("offset");
    assert_eq!(
        split_holes.len(),
        2,
        "narrow-neck dumbbell should split into two inner cavities"
    );
    let collapsed =
        crate::case::offset_polygon(&rectangle(0.0, 0.0, 6.0, 6.0).points, -4.0, "middle-frame")
            .expect("collapse");
    assert!(
        collapsed.is_empty(),
        "narrow region should collapse cleanly to a solid middle frame"
    );
}

#[test]
fn gasket_saved_closure_mounts_report_pcb_mount_requirements() {
    let mut doc = ProjectDoc::empty("gasket-req", "GasketReq");
    doc.boards.push(board("board", vec![], 1.6));
    let mut cfg = config();
    cfg.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    cfg.closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::GasketScrew,
        Mount {
            id: "gc-1".into(),
            at: Vec2 { x: 20.0, y: 20.0 },
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(5.0),
            height: Some(4.0),
        },
    )]);
    doc.mechanical = Some(cfg);
    let outline = [rectangle(0.0, 0.0, 80.0, 40.0)];
    let assembly = resolve(&doc, &outline);
    assert!(
        assembly
            .pcb_mount_requirements
            .iter()
            .any(|req| req.id == "gc-1"),
        "saved gasket closure mounts must appear in pcb_mount_requirements"
    );
}
