use super::*;
use crate::geometry2d::{inside_outline, same_ring_points};
use crate::mechanical::{datums::EnclosureDatums, keepouts::KeepoutMap, resolve};
pub(in crate::compilers) use crate::test_support::body;
use crate::test_support::{
    catalogue_definition, configuration, definition, part_at, rectangle, switch_document,
    two_piece_spec,
};

#[test]
fn overhang_inset_clamps_to_the_largest_inset_that_leaves_an_opening() {
    let base = [rectangle(0.0, 0.0, 20.0, 10.0)];
    let keycap = [rectangle(2.0, 2.0, 18.0, 8.0)];
    let resolved = overhang_inset(&base, &keycap, 30.0).unwrap();
    assert!(
        (4.5..=5.0).contains(&resolved.effective),
        "effective {}",
        resolved.effective
    );
    assert!(!resolved.inset.is_empty());
    assert!(resolved.saturated_at.is_none());
}

#[test]
fn overhang_inset_reports_saturation_against_keycap_clearance() {
    let base = [rectangle(0.0, 0.0, 100.0, 40.0)];
    let keycap = [rectangle(10.0, 10.0, 90.0, 30.0)];
    // The inset enters the keycap rectangle once it reaches 10 mm.
    let saturated = overhang_inset(&base, &keycap, 14.0).unwrap();
    assert!((saturated.effective - 14.0).abs() < 0.01);
    let at = saturated.saturated_at.expect("saturated");
    assert!((9.8..=10.3).contains(&at), "saturated_at {at}");
    // Below that threshold the overhang is fully effective.
    let plain = overhang_inset(&base, &keycap, 4.0).unwrap();
    assert!((plain.effective - 4.0).abs() < 0.01);
    assert!(plain.saturated_at.is_none());
}

#[test]
fn grazing_fastener_disc_is_bridged_instead_of_hanging_on_a_hairline() {
    // A 3 mm boss centred 2.99 mm inside the window edge overlaps the frame by
    // a ~0.5 mm chord, under the minimum web. It must get the full bridge.
    let mut windows = vec![rectangle(0.0, 0.0, 100.0, 40.0)];
    let mut mount = fastener("graze", 50.0, 2.99);
    mount.boss_diameter = Some(6.0);
    reserve_fastener_material(&mut windows, &mount, 0.8).unwrap();
    for x in [49.0, 51.0] {
        assert!(
            !inside_outline(Vec2 { x, y: 0.05 }, &windows),
            "the neck beside the boss at x = {x} must be solid frame material"
        );
    }
    // A disc reaching well past the edge is already solidly joined: only the
    // disc is reserved, without a bridge stretching across the opening.
    let mut windows = vec![rectangle(0.0, 0.0, 100.0, 40.0)];
    let mut mount = fastener("joined", 50.0, 1.0);
    mount.boss_diameter = Some(6.0);
    reserve_fastener_material(&mut windows, &mount, 0.8).unwrap();
    assert!(inside_outline(Vec2 { x: 52.9, y: 0.05 }, &windows));
}

pub(in crate::compilers) fn spec() -> TwoPieceSpec {
    two_piece_spec(4.0, None, None)
}

pub(in crate::compilers) fn document(architecture: EnclosureArchitecture) -> ProjectDoc {
    let mut doc = switch_document(vec![], vec![]);
    let mut config = configuration("board");
    config.architecture = architecture;
    config.closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Screw,
        fastener("case-screw", 2.0, 8.0),
    )]);
    doc.mechanical = Some(config);
    doc
}

pub(in crate::compilers) fn fastener(id: &str, x: f64, y: f64) -> Mount {
    Mount {
        id: id.into(),
        at: Vec2 { x, y },
        kind: MountKind::Hole,
        hole_diameter: 2.0,
        boss_diameter: Some(5.0),
        height: None,
    }
}

pub(in crate::compilers) fn compile(
    doc: &ProjectDoc,
    pcb: &[Contour],
    compiler: impl ArchitectureCompiler,
) -> CompiledEnclosure {
    let config = doc.mechanical.as_ref().unwrap();
    let frame =
        expanded_outline(pcb, config.wall_thickness + config.clearance, doc.revision).unwrap();
    let d = EnclosureDatums::solve(crate::mechanical::datums::DatumSolveInput {
        config,
        nominal_floor_z: -config.pcb_thickness,
        occupied_floor_z: -config.pcb_thickness,
        battery_top_z: -config.pcb_thickness,
        battery_height: config.battery_height(),
        wedge_gain_mm: 0.0,
        battery_sloped: false,
    });
    compiler.compile(&CompileContext {
        document: doc,
        config,
        contours: pcb,
        plate_contours: &frame,
        frame_contours: &frame,
        plate_foam_contours: pcb,
        bottom_foam_contours: pcb,
        profile_openings: &[],
        auto_openings: &[],
        component_volumes: &[],
        keepouts: &KeepoutMap::from_configuration(config),
        datums: &d,
        suspension_bosses: &[],
        prior_blocked: false,
        underside_tilt: None,
    })
}

#[test]
fn choc_top_mount_keeps_untouched_cavity_walls_exact_across_the_ledge() {
    let choc = catalogue_definition("ceoloide/switch_choc_v1_v2");
    let parts = [0.0, 17.0]
        .into_iter()
        .flat_map(|y| {
            let id = &choc.id;
            [0.0, 18.0]
                .into_iter()
                .map(move |x| part_at(&format!("sw-{x}-{y}"), id, x, y))
        })
        .collect();
    let mut doc = switch_document(parts, vec![choc]);
    let mut config = configuration("board");
    config.plate_thickness = 1.3;
    config.plate_to_pcb = 2.2;
    config.architecture = EnclosureArchitecture::TopMount {
        two_piece: TwoPieceSpec {
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: Some(3.0),
            ..spec()
        },
    };
    doc.mechanical = Some(config);
    let pcb = [rectangle(-9.123, -8.456, 27.123, 25.456)];
    doc.boards[0].outline_ids.push("choc-outline".into());
    doc.outline.push(OutlineFeature::Polygon {
        anchor_part_id: None,
        id: "choc-outline".into(),
        points: pcb[0].points.clone(),
        operation: Operation::Add,
    });
    let assembly = resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let top = body(&assembly, "top-case");
    let profile = |prefix: &str, expected| {
        top.body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::Extrude {
                    id,
                    holes,
                    z_min,
                    z_max,
                    ..
                } if id.starts_with(prefix) => {
                    assert_eq!((*z_min, *z_max), expected);
                    Some(&holes[0])
                }
                _ => None,
            })
            .unwrap()
    };
    let lower = profile("lower-skirt", (3.0, 3.5));
    // The rim rises past the requested 8 mm to the receiver height
    // (plate top 3.5 + seat 3.5 + roof 1.5), covering the blind bosses.
    let upper = profile("top-bezel", (3.5, 8.5));
    let vertices = |ring: &ExactRing| {
        std::iter::once(ring.start)
            .chain(ring.segments.iter().map(|edge| match edge {
                RingSegment::Line { end } | RingSegment::Arc { end, .. } => *end,
            }))
            .map(|p| (p.x.to_bits(), p.y.to_bits()))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let lower = vertices(lower);
    let upper = vertices(upper);
    assert!(
        upper.len() > lower.len(),
        "bearing pads should modify the bezel window"
    );
    assert!(
        lower.is_subset(&upper),
        "untouched cavity corners drifted: {:?}",
        lower.difference(&upper).collect::<Vec<_>>()
    );
    let prepared = crate::case::prepare(&assembly.case).unwrap();
    assert!(
        prepared
            .bodies
            .iter()
            .any(|entry| entry.body.id == "top-case")
    );
}

#[test]
fn strict_cnc_top_case_accepts_the_two_piece_lower_skirt_cavity() {
    let mut doc = document(EnclosureArchitecture::TwoPiece {
        spec: TwoPieceSpec {
            parting_seam_z: Some(3.0),
            lip: Some(AlignmentLipSpec {
                width: 1.0,
                height: 0.8,
                radial_clearance: 0.2,
                vertical_clearance: 0.15,
            }),
            ..spec()
        },
    });
    let config = doc.mechanical.as_mut().unwrap();
    config.method = PlateMethod::Cnc;
    let profile = ManufacturingProcessProfile::JlcCncMetal;
    let mut process = crate::mechanical::default_layer_process("top-case", PlateMethod::Cnc, 3.0);
    process.profile = Some(profile);
    process.material = profile.material_options()[0].into();
    config.part_processes = Some(vec![process]);

    let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 60.0, 40.0)]);
    let top = body(&assembly, "top-case");
    assert_eq!(top.body.role, BodyRole::TopCase);
    assert!(top.body.wall_height_from_ops() > 0.0);
    assert!(top.body.thickness > 0.0);
    assert!(
        !assembly.diagnostics.iter().any(|finding| {
            finding.severity == Severity::Error
                && finding.id == "mechanical:dfm:cavity-radius:top-case"
        }),
        "{:?}",
        assembly.diagnostics
    );
    assert!(top.body.ops.iter().any(|op| matches!(
        op,
        BodyOp::Extrude { id, holes, .. }
            if id.starts_with("lower-skirt:") && holes.iter().any(has_arcs)
    )));
}

#[test]
fn cnc_two_piece_shells_publish_exact_cavities_to_cad() {
    use crate::mechanical::{ClosureProposalCache, resolve_accepted};

    let spec = TwoPieceSpec {
        parting_seam_z: Some(3.0),
        lip: Some(AlignmentLipSpec {
            width: 1.0,
            height: 0.8,
            radial_clearance: 0.2,
            vertical_clearance: 0.15,
        }),
        ..spec()
    };
    let mut doc = document(EnclosureArchitecture::TwoPiece { spec: spec.clone() });
    let config = doc.mechanical.as_mut().unwrap();
    config.method = PlateMethod::Cnc;
    let mut process = crate::mechanical::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
    process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
    process.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
    config.part_processes = Some(vec![process]);
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let (assembly, prepared) =
        resolve_accepted(&doc, &pcb, None, &mut ClosureProposalCache::default());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let shells: Vec<_> = prepared
        .unwrap()
        .bodies
        .into_iter()
        .filter(|entry| matches!(entry.body.id.as_str(), "bottom" | "top-case"))
        .collect();
    assert_eq!(shells.len(), 2);
    assert_eq!(
        shells,
        crate::case::prepare(&assembly.case)
            .unwrap()
            .bodies
            .into_iter()
            .filter(|entry| matches!(entry.body.id.as_str(), "bottom" | "top-case"))
            .collect::<Vec<_>>()
    );
    let mut cavities = shells
        .iter()
        .flat_map(|entry| entry.body.ops.iter())
        .filter_map(|op| match op {
            BodyOp::SubtractPrism { id, ring, .. } if id.starts_with("cavity:") => Some(ring),
            BodyOp::Extrude { id, holes, .. } if id.starts_with("lower-skirt:") => holes.first(),
            _ => None,
        });
    let bottom = cavities.next().unwrap();
    assert!(has_arcs(bottom));
    assert_eq!(cavities.next(), Some(bottom));
    assert!(cavities.next().is_none());

    let fixture = include_str!(
        "../../../../../../cad/core/tests/fixtures/layered/cnc-fillet-shells.prepared.json"
    );
    if std::env::var_os("BLESS_MECHANICAL_FIXTURES").is_some() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../cad/core/tests/fixtures/layered/cnc-fillet-shells.prepared.json");
        let text = serde_json::to_string_pretty(&shells).unwrap();
        std::fs::write(path, format!("{text}\n")).unwrap();
    } else {
        let expected: Vec<PreparedCaseIR> = serde_json::from_str(fixture).unwrap();
        assert_eq!(shells, expected);
    }

    let config = doc.mechanical.as_mut().unwrap();
    config.architecture = EnclosureArchitecture::IntegratedPlate {
        two_piece: TwoPieceSpec { lip: None, ..spec },
    };
    config.closure_mounts = Some(Vec::new());
    let assembly = resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        body(&assembly, "top-case")
            .body
            .ops
            .iter()
            .any(|op| matches!(
                op,
                BodyOp::Extrude { id, holes, .. }
                    if id.starts_with("lower-bezel:") && holes.iter().any(has_arcs)
            ))
    );
}

#[test]
fn two_piece_bezel_and_blocker_windows_keep_unoccupied_slots_solid() {
    let mut two_piece = spec();
    two_piece.blocker = Some(BlockerSpec {
        gap_mm: 1.0,
        blocked_regions: vec![rectangle(12.0, 8.0, 16.0, 25.0).points],
    });
    let mut switch = definition("switch", "switch", None);
    switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    let mut doc = switch_document(
        vec![
            part_at("a", "switch", 20.0, 20.0),
            part_at("b", "switch", 39.05, 20.0),
            part_at("c", "switch", 77.15, 20.0),
        ],
        vec![switch],
    );
    doc.parts.push(part_at("off-board", "switch", 58.1, 20.0));
    doc.mechanical = document(EnclosureArchitecture::TwoPiece { spec: two_piece }).mechanical;
    let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 96.0, 40.0)]);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let top = body(&assembly, "top-case");
    assert_eq!(top.body.role, BodyRole::TopCase);
    assert_eq!(top.body.wall_height_from_ops(), 1.5);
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
        &crate::geometry::tessellate_exact_ring(cavity_ring, 0.005),
    );
    assert!((cav_lo.x - outer_lo.x - 4.0).abs() < 1e-6);
    assert!((outer_hi.x - cav_hi.x - 4.0).abs() < 1e-6);
    assert!((cav_lo.y - outer_lo.y - 4.0).abs() < 1e-6);
    assert!((outer_hi.y - cav_hi.y - 4.0).abs() < 1e-6);
    assert_eq!(bottom.body.extrude_z_span().unwrap().1, top.body.z.unwrap());
    assert_eq!(top.body.extrude_z_span().unwrap().1, 8.0);
    assert_eq!(
        crate::geometry2d::contour_bounds(&bottom.contours),
        crate::geometry2d::contour_bounds(&top.contours)
    );
    for x in [20.0, 29.525, 39.05, 77.15] {
        assert!(
            !inside_outline(Vec2 { x, y: 20.0 }, &top.contours),
            "window at x={x}"
        );
    }
    for x in [14.0, 58.1] {
        assert!(
            inside_outline(Vec2 { x, y: 20.0 }, &top.contours),
            "blocker at x={x}"
        );
    }
    assert!(crate::case::prepare(&assembly.case).is_ok());
}

#[test]
fn blocker_windows_merge_instead_of_leaving_sub_web_slivers_on_a_standard_pitch() {
    // 18 mm keycaps with a 0.5 mm gap make 19 mm windows; on the standard
    // 19.05 mm pitch neighbours would leave an unprintable 0.05 mm web.
    // Neighbours closer than the minimum web share one merged window, while
    // genuinely separate windows keep the material between them.
    let mut two_piece = spec();
    two_piece.blocker = Some(BlockerSpec {
        gap_mm: 0.5,
        blocked_regions: Vec::new(),
    });
    let mut switch = definition("switch", "switch", None);
    switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    let mut doc = switch_document(
        vec![
            part_at("a", "switch", 20.0, 20.0),
            part_at("b", "switch", 39.05, 20.0),
            part_at("c", "switch", 77.15, 20.0),
        ],
        vec![switch],
    );
    doc.mechanical = document(EnclosureArchitecture::TwoPiece { spec: two_piece }).mechanical;
    let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 96.0, 40.0)]);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let top = body(&assembly, "top-case");
    // The 0.05 mm sliver between the first two windows is gone: one window.
    assert!(
        !inside_outline(Vec2 { x: 29.525, y: 20.0 }, &top.contours),
        "merged window between adjacent keys"
    );
    // Material between the merged pair and the distant key stays solid.
    assert!(
        inside_outline(Vec2 { x: 58.1, y: 20.0 }, &top.contours),
        "solid material before the separate window"
    );
    assert!(crate::case::prepare(&assembly.case).is_ok());
}

#[test]
fn usb_cutout_follows_the_parting_seam_with_and_without_an_alignment_lip() {
    let mut usb = definition("usb", "connector", None);
    usb.port_interfaces.push(PortInterface {
        cable_access: None,
        id: "usb".into(),
        label: "USB-C".into(),
        at: Vec2 { x: 0.0, y: 0.0 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 9.0,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius: 0.0,
        max_reach: None,
    });
    let mut doc = switch_document(vec![part_at("jack", "usb", 30.0, 35.0)], vec![usb]);
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let lip = AlignmentLipSpec {
        width: 1.0,
        height: 0.8,
        radial_clearance: 0.2,
        vertical_clearance: 0.15,
    };
    for alignment in [None, Some(lip.clone())] {
        let mut spec = spec();
        spec.parting_seam_z = Some(3.0);
        spec.lip = alignment.clone();
        doc.mechanical = document(EnclosureArchitecture::TwoPiece { spec }).mechanical;
        let assembly = resolve(&doc, &pcb);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(crate::case::prepare(&assembly.case).is_ok());
        // Port shares split at each shell's op stock span, so with a lip the
        // bottom share also clears the tongue (seam + lip height).
        let bottom_high = if alignment.is_some() { 3.8 } else { 3.0 };
        for (id, low, high) in [("bottom", 1.3, bottom_high), ("top-case", 3.0, 6.2)] {
            let shell = body(&assembly, id);
            let spans: Vec<_> = shell
                .body
                .ops
                .iter()
                .filter_map(|op| match op {
                    BodyOp::SubtractPrism {
                        z_min,
                        z_max,
                        semantic: Some(FeatureSemantic::PortCutout),
                        ..
                    } => Some((*z_min, *z_max)),
                    _ => None,
                })
                .collect();
            assert_eq!(spans.len(), 1, "{id}");
            let span = spans[0];
            if alignment.is_some() {
                let mut ops = shell.body.ops.iter();
                let Some(BodyOp::StepRabbet {
                    z_min,
                    z_max,
                    inset,
                    ..
                }) = ops.find(|op| {
                    matches!(
                        op,
                        BodyOp::StepRabbet {
                            semantic: Some(FeatureSemantic::AlignmentLip),
                            ..
                        }
                    )
                })
                else {
                    panic!("missing lip or rabbet on {id}");
                };
                assert_eq!(*z_min, 3.0);
                let (expected_inset, expected_depth) = if id == "bottom" {
                    (1.0, 0.8)
                } else {
                    (-1.2, 0.95)
                };
                assert_eq!(*inset, expected_inset);
                assert!((z_max - z_min - expected_depth).abs() < 1e-9);
                if id == "bottom" {
                    assert!(shell.body.ops.iter().any(|op| matches!(
                        op, BodyOp::SubtractPrism { id, z_min, z_max, .. }
                            if id.starts_with("lip-clearance:") && (*z_min, *z_max) == (3.0, 3.8)
                    )));
                }
            }
            assert!(
                (span.0 - low).abs() < 1e-9 && (span.1 - high).abs() < 1e-9,
                "{id}: {span:?}"
            );
        }
    }
}

#[test]
fn seam_must_be_strictly_between_floor_and_bezel_top() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    for seam in [-3.0, 8.0] {
        let spec = TwoPieceSpec {
            parting_seam_z: Some(seam),
            ..spec()
        };
        let doc = document(EnclosureArchitecture::TwoPiece { spec });
        let assembly = resolve(&doc, &pcb);
        assert!(assembly.generation_blocked);
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|finding| finding.id == "mechanical:parting-seam"
                    && finding.severity == Severity::Error)
        );
    }
}

#[test]
fn stage3_finishing_bounds_blind_drills_and_relieves_the_alignment_lip() {
    let ring = |x0, y0, x1, y1| ExactRing::from_polygon(&rectangle(x0, y0, x1, y1).points);
    let shell = |id: &str, role| {
        let mut ir = crate::mechanical::plate_case_ir(
            0,
            id,
            id,
            "board",
            Some(0.0),
            1.0,
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        );
        ir.body.role = role;
        ir
    };
    let mut top = shell("top-case", BodyRole::TopCase);
    top.body.ops = vec![
        BodyOp::Extrude {
            id: "shell-stock:0".into(),
            outer: ring(0.0, 0.0, 60.0, 40.0),
            holes: Vec::new(),
            z_min: 3.0,
            z_max: 8.0,
            semantic: None,
        },
        BodyOp::SubtractCylinder {
            id: "seat:blind:1".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            radius: 1.6,
            z_min: 3.0,
            z_max: 4.5,
            semantic: Some(FeatureSemantic::HeatSetInsert),
        },
        BodyOp::SubtractCylinder {
            id: "hole:blind".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            radius: 1.1,
            z_min: 3.0,
            z_max: 8.0,
            semantic: None,
        },
        BodyOp::SubtractCylinder {
            id: "hole:through".into(),
            at: Vec2 { x: 50.0, y: 30.0 },
            radius: 1.1,
            z_min: 3.0,
            z_max: 8.0,
            semantic: None,
        },
        // A port dipping below the lip top relieves the tongue; the integrated
        // underside relief never does.
        BodyOp::SubtractPrism {
            id: "port:4".into(),
            ring: ring(20.0, -1.0, 30.0, 3.0),
            z_min: 2.0,
            z_max: 5.0,
            semantic: Some(FeatureSemantic::PortCutout),
        },
        BodyOp::SubtractPrism {
            id: "underside-relief:0:0".into(),
            ring: ring(40.0, 10.0, 45.0, 15.0),
            z_min: 3.0,
            z_max: 4.0,
            semantic: Some(FeatureSemantic::ReliefSlot),
        },
    ];
    let mut bottom = shell("bottom", BodyRole::BottomCase);
    bottom.body.ops = vec![
        BodyOp::Extrude {
            id: "bottom-stock:0".into(),
            outer: ring(0.0, 0.0, 60.0, 40.0),
            holes: Vec::new(),
            z_min: -4.0,
            z_max: 3.8,
            semantic: None,
        },
        BodyOp::StepRabbet {
            id: "alignment-lip:0".into(),
            ring: ring(0.0, 0.0, 60.0, 40.0),
            z_min: 3.0,
            z_max: 3.8,
            inset: 1.0,
            semantic: Some(FeatureSemantic::AlignmentLip),
        },
    ];
    let mut bodies = vec![bottom, top];
    relieve_alignment_lips(&mut bodies);
    let top_ids: Vec<&str> = bodies[1].body.ops.iter().map(BodyOp::id).collect();
    assert!(
        !top_ids.contains(&"hole:blind"),
        "blind drill dropped: {top_ids:?}"
    );
    assert!(
        top_ids.contains(&"hole:through"),
        "through drill stays: {top_ids:?}"
    );
    assert!(top_ids.contains(&"seat:blind:1"), "seat stays: {top_ids:?}");
    let relief: Vec<_> = bodies[0]
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractPrism {
                id, z_min, z_max, ..
            } if id.starts_with("lip-clearance:") => Some((*z_min, *z_max)),
            _ => None,
        })
        .collect();
    assert_eq!(relief, vec![(2.0, 3.8)]);
    // Idempotent on settled bodies without a lip.
    let mut plain = vec![shell("bottom", BodyRole::BottomCase)];
    relieve_alignment_lips(&mut plain);
    assert!(plain[0].body.ops.is_empty());
}

#[test]
fn integrated_plate_rejects_seams_above_plate_bottom() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let spec = TwoPieceSpec {
        parting_seam_z: Some(4.0),
        ..spec()
    };
    let doc = document(EnclosureArchitecture::IntegratedPlate { two_piece: spec });
    let assembly = resolve(&doc, &pcb);
    assert!(assembly.generation_blocked);
    let finding = assembly
        .diagnostics
        .iter()
        .find(|finding| finding.id == "mechanical:parting-seam")
        .unwrap();
    assert_eq!(finding.severity, Severity::Error);
    assert!(
        finding.message.contains("switch web"),
        "{}",
        finding.message
    );
}

// Wave 0 baseline, preserved by Wave 2: without `overlap` the construction is
// flush with an upward skirt. Both shells share one outer perimeter; the skirt
// runs upward from the seam to the plate (2.0 mm here), never downward around
// the bottom skeleton. The `wave2_overlap_*` tests below cover the expanding
// shroud selected by `ShellOverlapSpec`.
#[test]
fn wave0_two_piece_is_flush_only_with_upward_skirt_and_no_overlap() {
    let spec = TwoPieceSpec {
        parting_seam_z: Some(3.0),
        ..spec()
    };
    let value = serde_json::to_value(&spec).unwrap();
    let object = value.as_object().unwrap();
    assert!(
        !object.contains_key("overlap"),
        "TwoPieceSpec must not carry overlap yet: {object:?}"
    );
    let doc = document(EnclosureArchitecture::TwoPiece { spec });
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let assembly = resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let top = body(&assembly, "top-case");
    assert_eq!(
        crate::geometry2d::contour_bounds(&bottom.contours),
        crate::geometry2d::contour_bounds(&top.contours),
        "flush seam shares one outer perimeter"
    );
    let config = doc.mechanical.as_ref().unwrap();
    let plate_top = config.plate_to_pcb + config.plate_thickness;
    assert!(
        (plate_top - 5.0).abs() < 1e-9,
        "expected plate_top 5.0, got {plate_top}"
    );
    // Upward skirt: seam 3.0 to plate_top 5.0 = 2.0 mm wall above the seam.
    assert_eq!(top.body.wall_height_from_ops(), 2.0);
    assert_eq!(top.body.z, Some(3.0));
    for op in &top.body.ops {
        if let BodyOp::Extrude { z_min, .. }
        | BodyOp::UnionPrism { z_min, .. }
        | BodyOp::UnionCylinder { z_min, .. }
        | BodyOp::StepRabbet { z_min, .. } = op
        {
            assert!(
                *z_min >= 3.0 - 1e-9,
                "top-case stock must not drop below the 3.0 mm seam: {op:?}"
            );
        }
    }
}

fn overlap_spec(drop_mm: f64) -> TwoPieceSpec {
    TwoPieceSpec {
        parting_seam_z: Some(3.0),
        overlap: Some(ShellOverlapSpec {
            drop_mm,
            skirt_thickness_mm: 2.0,
            radial_clearance_mm: 0.3,
            edge_clearance_mm: 0.5,
            seam_gasket: None,
        }),
        ..spec()
    }
}

fn cavity_bounds(body: &crate::model::CaseIR) -> (Vec2, Vec2) {
    let ring = body
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::SubtractPrism { id, ring, .. } if id.starts_with("cavity:") => Some(ring),
            _ => None,
        })
        .expect("bottom cavity ring");
    crate::geometry2d::points_bounds(&crate::geometry::tessellate_exact_ring(ring, 0.005))
}

// Wave 2 (Lane C): a partial 4.0 mm drop hangs real top stock below the seam
// on an expanded shroud while the bottom skeleton — contours, cavity, plate,
// and closure joints — stays bit-identical to the flush build.
#[test]
fn wave2_overlap_drops_a_shroud_outside_the_unchanged_skeleton() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let flush = resolve(
        &document(EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                parting_seam_z: Some(3.0),
                ..spec()
            },
        }),
        &pcb,
    );
    assert!(!flush.generation_blocked, "{:?}", flush.diagnostics);
    let overlapped = resolve(
        &document(EnclosureArchitecture::TwoPiece {
            spec: overlap_spec(4.0),
        }),
        &pcb,
    );
    assert!(
        !overlapped.generation_blocked,
        "{:?}",
        overlapped.diagnostics
    );
    assert!(crate::case::prepare(&overlapped.case).is_ok());
    let flush_bottom = body(&flush, "bottom");
    let (bottom, top) = (body(&overlapped, "bottom"), body(&overlapped, "top-case"));
    assert_eq!(bottom.contours, flush_bottom.contours);
    assert_eq!(
        (bottom.body.z, bottom.body.thickness),
        (flush_bottom.body.z, flush_bottom.body.thickness)
    );
    let (lo, hi) = cavity_bounds(bottom);
    let (flush_lo, flush_hi) = cavity_bounds(flush_bottom);
    for (actual, expected) in [
        (lo.x, flush_lo.x),
        (lo.y, flush_lo.y),
        (hi.x, flush_hi.x),
        (hi.y, flush_hi.y),
    ] {
        assert!(
            (actual - expected).abs() < 1e-6,
            "cavity drifted: {actual} vs {expected}"
        );
    }
    assert_eq!(
        body(&overlapped, "plate").body.ops,
        body(&flush, "plate").body.ops
    );
    let compiled_joints = |spec: TwoPieceSpec| {
        compile(
            &document(EnclosureArchitecture::TwoPiece { spec: spec.clone() }),
            &pcb,
            TwoPieceCompiler { spec },
        )
        .joints
        .into_iter()
        .map(|joint| (joint.id, joint.z_from, joint.z_to))
        .collect::<Vec<_>>()
    };
    assert_eq!(
        compiled_joints(overlap_spec(4.0)),
        compiled_joints(TwoPieceSpec {
            parting_seam_z: Some(3.0),
            ..spec()
        })
    );
    // The shroud expands the exterior by radial clearance + skirt thickness.
    let (outer_lo, outer_hi) = crate::geometry2d::contour_bounds(&top.contours);
    let (struct_lo, struct_hi) = crate::geometry2d::contour_bounds(&bottom.contours);
    for (actual, expected) in [
        (outer_lo.x, struct_lo.x - 2.3),
        (outer_lo.y, struct_lo.y - 2.3),
        (outer_hi.x, struct_hi.x + 2.3),
        (outer_hi.y, struct_hi.y + 2.3),
    ] {
        assert!(
            (actual - expected).abs() < 1e-6,
            "shroud expansion drifted: {actual} vs {expected}"
        );
    }
    // Real top stock below the seam: the skirt ring band plus the extended span.
    let skirt = top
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
            assert_eq!((*z_min, *z_max), (-1.0, 3.0));
            assert_eq!(holes.len(), 1);
        }
        op => panic!("expected a skirt ring extrusion, got {op:?}"),
    }
    assert_eq!(top.body.z, Some(-1.0));
    assert_eq!(top.body.thickness, 9.0);
    let stack = overlapped
        .stack
        .iter()
        .find(|layer| layer.id == "top-case")
        .unwrap();
    assert_eq!((stack.z, stack.thickness), (-1.0, 9.0));
    assert!(
        !top.body
            .ops
            .iter()
            .any(|op| matches!(op, BodyOp::StepRabbet { .. })),
        "overlap carries no alignment lip"
    );
    // Live placement reaches USB across the exterior shroud, not the skeleton.
    let live = overlapped.live_placement.as_ref().unwrap();
    assert_eq!(
        crate::geometry2d::contour_bounds(&live.outer_shell_contours),
        crate::geometry2d::contour_bounds(&top.contours)
    );
}

// Wave 3G: live placement preserves the structural skeleton directly
// alongside the exterior shroud (no lossy inset), on a nonrectangular
// L-shaped board. Flush (no overlap) keeps both identical as the control.
#[test]
fn wave3g_live_placement_preserves_structural_skeleton_directly() {
    let l_shape = Contour {
        hole: false,
        points: vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 60.0, y: 0.0 },
            Vec2 { x: 60.0, y: 20.0 },
            Vec2 { x: 20.0, y: 20.0 },
            Vec2 { x: 20.0, y: 40.0 },
            Vec2 { x: 0.0, y: 40.0 },
        ],
    };
    let pcb = [l_shape];
    let flush = resolve(
        &document(EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                parting_seam_z: Some(3.0),
                ..spec()
            },
        }),
        &pcb,
    );
    assert!(!flush.generation_blocked, "{:?}", flush.diagnostics);
    let flush_live = flush.live_placement.as_ref().expect("live placement");
    // No-overlap control: structural and exterior coincide on the flush shell.
    assert!(!flush_live.structural_shell_contours.is_empty());
    assert_eq!(
        flush_live.structural_shell_contours, flush_live.outer_shell_contours,
        "flush structural must equal exterior directly"
    );
    assert_eq!(
        flush_live.structural_shell_contours,
        body(&flush, "bottom").contours,
        "flush structural must be the bottom skeleton itself"
    );

    let overlapped = resolve(
        &document(EnclosureArchitecture::TwoPiece {
            spec: overlap_spec(4.0),
        }),
        &pcb,
    );
    assert!(
        !overlapped.generation_blocked,
        "{:?}",
        overlapped.diagnostics
    );
    let live = overlapped.live_placement.as_ref().expect("live placement");
    let bottom = body(&overlapped, "bottom");
    let top = body(&overlapped, "top-case");
    // Structural is the bottom skeleton itself (bit-identical, not an inset).
    assert_eq!(
        live.structural_shell_contours, bottom.contours,
        "structural must preserve the bottom skeleton directly"
    );
    assert_eq!(
        live.structural_shell_contours,
        body(&flush, "bottom").contours,
        "overlap must not shrink the structural skeleton"
    );
    // Exterior is the expanded shroud (USB reach + overall dimensions).
    assert_eq!(
        crate::geometry2d::contour_bounds(&live.outer_shell_contours),
        crate::geometry2d::contour_bounds(&top.contours)
    );
    assert_ne!(
        live.structural_shell_contours, live.outer_shell_contours,
        "overlap must split structural from exterior"
    );
    // Region identity: the single L region stays single on both sides.
    assert_eq!(
        live.structural_shell_contours
            .iter()
            .filter(|c| !c.hole)
            .count(),
        1
    );
    assert_eq!(
        live.outer_shell_contours.iter().filter(|c| !c.hole).count(),
        1
    );
    // The concave notch survives on both (lossy insets round it off).
    for contours in [&live.structural_shell_contours, &live.outer_shell_contours] {
        let outer = contours.iter().find(|c| !c.hole).unwrap();
        assert!(
            outer.points.len() >= 6,
            "L notch must survive, got {} points",
            outer.points.len()
        );
    }
}

// Wave 2 (Lane C): a deep near-full-coverage drop still compiles with the skirt
// band extended, while a drop past the edge-clearance limit blocks with the
// maximum admissible drop.
#[test]
fn wave2_overlap_deep_drop_succeeds_and_over_limit_drop_blocks() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let deep = resolve(
        &document(EnclosureArchitecture::TwoPiece {
            spec: overlap_spec(6.0),
        }),
        &pcb,
    );
    assert!(!deep.generation_blocked, "{:?}", deep.diagnostics);
    assert!(crate::case::prepare(&deep.case).is_ok());
    let top = body(&deep, "top-case");
    assert_eq!(top.body.z, Some(-3.0));
    assert!(
        top.body
            .ops
            .iter()
            .any(|op| matches!(op, BodyOp::Extrude { id, z_min, z_max, .. }
                if id == "overlap-skirt:0" && (*z_min, *z_max) == (-3.0, 3.0))),
        "deep skirt band must span -3.0..3.0"
    );
    let blocked = resolve(
        &document(EnclosureArchitecture::TwoPiece {
            spec: overlap_spec(20.0),
        }),
        &pcb,
    );
    assert!(blocked.generation_blocked);
    let finding = blocked
        .diagnostics
        .iter()
        .find(|finding| finding.id == "mechanical:shell-overlap")
        .unwrap();
    assert_eq!(finding.severity, Severity::Error);
    assert!(
        finding.message.contains("reduce drop_mm"),
        "{}",
        finding.message
    );
}

// Wave 2 (Lane C): the optional seam gasket cuts its partitioned seat into
// the bottom structural wall below the seam while plate stock, closure
// joints, and the exact drop stay untouched. The top carries the skirt only.
#[test]
fn wave2_overlap_seam_gasket_seats_without_touching_suspension() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let mut gasketed = overlap_spec(4.0);
    gasketed.overlap.as_mut().unwrap().seam_gasket = Some(SeamGasketSpec {
        thickness_mm: 0.8,
        width_mm: 1.0,
    });
    let assembly = resolve(
        &document(EnclosureArchitecture::TwoPiece {
            spec: gasketed.clone(),
        }),
        &pcb,
    );
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(crate::case::prepare(&assembly.case).is_ok());
    let (bottom, top) = (body(&assembly, "bottom"), body(&assembly, "top-case"));
    let seats: Vec<_> = bottom
        .body
        .ops
        .iter()
        .filter(|op| op.id().starts_with("seam-gasket-seat:"))
        .collect();
    assert!(!seats.is_empty(), "bottom must carry the gasket seat");
    for seat in seats {
        match seat {
            BodyOp::SubtractPrism {
                z_min,
                z_max,
                semantic,
                ..
            } => {
                assert!(
                    (z_min - 2.2).abs() < 1e-9 && (z_max - 3.0).abs() < 1e-9,
                    "seat band drifted: ({z_min}, {z_max})"
                );
                assert_eq!(*semantic, Some(FeatureSemantic::GasketSeat));
            }
            op => panic!("seat must be a pure subtraction, got {op:?}"),
        }
    }
    for id in ["bottom", "top-case"] {
        assert!(
            !body(&assembly, id)
                .body
                .ops
                .iter()
                .any(|op| op.id().starts_with("seam-gasket-seat-restore")),
            "{id} must not restore the seat interior"
        );
    }
    assert!(
        !top.body
            .ops
            .iter()
            .any(|op| op.id().starts_with("seam-gasket-seat")),
        "top carries the skirt only, never the seat"
    );
    // Exact drop preserved: skirt band and spans match the plain overlap.
    assert_eq!(top.body.z, Some(-1.0));
    assert_eq!(top.body.thickness, 9.0);
    let plain = resolve(
        &document(EnclosureArchitecture::TwoPiece {
            spec: overlap_spec(4.0),
        }),
        &pcb,
    );
    assert_eq!(
        body(&assembly, "plate").body.ops,
        body(&plain, "plate").body.ops
    );
    let (lo, hi) = cavity_bounds(bottom);
    let (plain_lo, plain_hi) = cavity_bounds(body(&plain, "bottom"));
    for (actual, expected) in [
        (lo.x, plain_lo.x),
        (lo.y, plain_lo.y),
        (hi.x, plain_hi.x),
        (hi.y, plain_hi.y),
    ] {
        assert!(
            (actual - expected).abs() < 1e-6,
            "cavity drifted: {actual} vs {expected}"
        );
    }
    let compiled_joints = |spec: TwoPieceSpec| {
        compile(
            &document(EnclosureArchitecture::TwoPiece { spec: spec.clone() }),
            &pcb,
            TwoPieceCompiler { spec },
        )
        .joints
    };
    assert_eq!(
        compiled_joints(gasketed),
        compiled_joints(overlap_spec(4.0))
    );
}

// Wave 2 (Lane C): the partitioned seat never refills the cavity. An empty
// cavity decoy point at the groove Z stays outside every seat cut, and no
// union op exists to restore interior stock.
#[test]
fn wave2_overlap_seam_seat_leaves_empty_cavity_void() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let mut gasketed = overlap_spec(4.0);
    gasketed.overlap.as_mut().unwrap().seam_gasket = Some(SeamGasketSpec {
        thickness_mm: 0.8,
        width_mm: 1.0,
    });
    let assembly = resolve(
        &document(EnclosureArchitecture::TwoPiece { spec: gasketed }),
        &pcb,
    );
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let seats: Vec<_> = bottom
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractPrism { id, ring, .. } if id.starts_with("seam-gasket-seat:") => {
                Some(crate::geometry::tessellate_exact_ring(ring, 0.005))
            }
            _ => None,
        })
        .collect();
    assert!(!seats.is_empty());
    // Empty cavity decoy: the cavity center at groove Z is void.
    let (lo, hi) = cavity_bounds(bottom);
    let decoy = Vec2 {
        x: (lo.x + hi.x) / 2.0,
        y: (lo.y + hi.y) / 2.0,
    };
    assert!(
        !seats
            .iter()
            .any(|poly| boardstudio_contracts::polygon_contains(poly, decoy)),
        "seat must not cover the empty cavity decoy"
    );
    assert!(
        !bottom.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::UnionPrism { id, .. } if id.starts_with("seam-gasket")
        )),
        "no seat union may refill the cavity"
    );
    assert!(crate::case::prepare(&assembly.case).is_ok());
}

// Wave 2 (Lane C): the rigid path emits a separate soft seal matched to the
// groove plus its BOM entry, as the gasket path does. The seal carries no
// suspension load and never affects motion validation.
#[test]
fn wave2_overlap_seam_seal_matches_groove_and_bom() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let mut gasketed = overlap_spec(4.0);
    gasketed.overlap.as_mut().unwrap().seam_gasket = Some(SeamGasketSpec {
        thickness_mm: 0.8,
        width_mm: 1.0,
    });
    let assembly = resolve(
        &document(EnclosureArchitecture::TwoPiece { spec: gasketed }),
        &pcb,
    );
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let seal = body(&assembly, "gasket:seam");
    assert_eq!(seal.body.role, BodyRole::GasketElement);
    assert_eq!(seal.body.explosion_group, None);
    assert!(
        seal.body.z.is_some_and(|z| (z - 2.2).abs() < 1e-9)
            && (seal.body.thickness - 0.8).abs() < 1e-9,
        "seal band drifted: {:?} + {}",
        seal.body.z,
        seal.body.thickness
    );
    // Annular band: one outer ring plus its inner hole, spanning the groove
    // offsets (outer +0.3, inner -0.7) around the structural wall.
    let (outer, holes): (Vec<_>, Vec<_>) = seal.contours.iter().partition(|ring| !ring.hole);
    assert_eq!(outer.len(), 1);
    assert_eq!(holes.len(), 1);
    let (outer_lo, outer_hi) = crate::geometry2d::points_bounds(&outer[0].points);
    let (bottom_lo, bottom_hi) =
        crate::geometry2d::contour_bounds(&body(&assembly, "bottom").contours);
    for (actual, expected) in [
        (outer_lo.x, bottom_lo.x - 0.3),
        (outer_lo.y, bottom_lo.y - 0.3),
        (outer_hi.x, bottom_hi.x + 0.3),
        (outer_hi.y, bottom_hi.y + 0.3),
    ] {
        assert!(
            (actual - expected).abs() < 1e-6,
            "seal outer drifted: {actual} vs {expected}"
        );
    }
    let material = assembly
        .generated_materials
        .iter()
        .find(|entry| entry.id == "seam-gasket:perimeter")
        .expect("seam gasket BOM entry");
    assert_eq!(material.feature_id, "gasket:seam");
    assert_eq!(material.quantity, 1);
    assert_eq!(material.material.as_deref(), Some("Silicone seam gasket"));
    assert!((material.size.y - 1.0).abs() < 1e-9);
    assert!((material.size.z - 0.8).abs() < 1e-9);
    assert!(material.size.x > 0.0);
    assert!(crate::case::prepare(&assembly.case).is_ok());
}

// Wave 2 (Lane C): seam gaskets that cannot span the sliding gap or that
// break through the wall block with actionable shell-overlap diagnostics.
#[test]
fn wave2_overlap_seam_gasket_validates_span_and_wall() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    for (width, fragment) in [
        (0.3, "must exceed the overlap radial clearance"),
        (20.0, "breaks through"),
    ] {
        let mut bad = overlap_spec(4.0);
        bad.overlap.as_mut().unwrap().seam_gasket = Some(SeamGasketSpec {
            thickness_mm: 0.8,
            width_mm: width,
        });
        let blocked = resolve(
            &document(EnclosureArchitecture::TwoPiece { spec: bad }),
            &pcb,
        );
        assert!(blocked.generation_blocked, "width {width}");
        let finding = blocked
            .diagnostics
            .iter()
            .find(|finding| finding.id == "mechanical:shell-overlap")
            .unwrap();
        assert_eq!(finding.severity, Severity::Error);
        assert!(finding.message.contains(fragment), "{}", finding.message);
    }
}

// Wave 2 (Lane C): an explicit alignment lip is suppressed loudly under overlap
// because the telescoping skirt registers the shells.
#[test]
fn overlap_keeps_the_authored_lip_on_the_structural_wall() {
    let mut lipped = overlap_spec(4.0);
    lipped.lip = Some(AlignmentLipSpec {
        width: 1.0,
        height: 0.8,
        radial_clearance: 0.2,
        vertical_clearance: 0.15,
    });
    let assembly = resolve(
        &document(EnclosureArchitecture::TwoPiece { spec: lipped }),
        &[rectangle(0.0, 0.0, 60.0, 40.0)],
    );
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    for id in ["bottom", "top-case"] {
        assert!(
            body(&assembly, id)
                .body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::StepRabbet { .. })),
            "{id}"
        );
    }
    crate::case::prepare(&assembly.case).unwrap();
}

#[test]
fn deep_rigid_skirt_blocks_only_wall_hugging_drivers() {
    let config = configuration("board");
    let mut section = overlap::ShellSection::resolve(
        &[rectangle(0., 0., 60., 40.)],
        3.,
        &overlap_spec(6.).overlap.unwrap(),
        0,
        -4.,
    )
    .unwrap();
    let edge = fastener("edge", 0.5, 20.);
    let (_, hw) = joints::receiver_hardware(&config, "top-case", edge.hole_diameter, 6., 3.);
    assert!(
        check_driver_access(&section, &edge, -3.5, &hw, 0.2)
            .unwrap_err()
            .contains("driver")
    );
    check_driver_access(&section, &fastener("inboard", 5., 20.), -3.5, &hw, 0.2).unwrap();
    section.skirt_lower_z = 1.;
    check_driver_access(&section, &edge, -3.5, &hw, 0.2).unwrap();
}

// Wave 2 (Lane C): manual openings cut full-depth through the descending skirt,
// reaching below the seam on the top case while the bottom keeps its share.
#[test]
fn wave2_overlap_cuts_manual_openings_through_the_skirt() {
    let mut doc = document(EnclosureArchitecture::TwoPiece {
        spec: overlap_spec(4.0),
    });
    doc.mechanical.as_mut().unwrap().openings = Some(vec![MechanicalOpening {
        id: "skirt-slot".into(),
        vertices: rectangle(10.0, -5.0, 20.0, 5.0)
            .points
            .into_iter()
            .enumerate()
            .map(|(index, point)| MechanicalOpeningVertex {
                id: format!("v{index}"),
                point,
            })
            .collect(),
        z: 0.0,
        height: 5.0,
        next_vertex_identity: 4,
    }]);
    let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 60.0, 40.0)]);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(crate::case::prepare(&assembly.case).is_ok());
    let spans = |id: &str| {
        body(&assembly, id)
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractPrism {
                    id, z_min, z_max, ..
                } if id.starts_with("opening:") => Some((*z_min, *z_max)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(spans("bottom"), [(0.0, 3.0)]);
    assert_eq!(spans("top-case"), [(0.0, 5.0)]);
}

// Wave 2 (skirt clipping): shared read-back of the bottom wedge plane and the
// top skirt trim for the tilted overlap tests below.
fn wedge_and_trim(
    assembly: &crate::model::MechanicalAssembly,
) -> (crate::mechanical::tilt::SlopedUnderside, Vec3, Vec3) {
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
    let wedge = crate::mechanical::tilt::SlopedUnderside::from_plane(wedge_origin, wedge_normal)
        .expect("wedge plane");
    let (trim_origin, trim_normal) = clip("overlap-skirt-clip", "top-case");
    (wedge, trim_origin, trim_normal)
}

// Wave 2 (Lane C): under a typing wedge the skirt clips above the deepest
// underside corner plus the edge clearance — not the flat bottom.
#[test]
fn wave2_overlap_clips_the_skirt_above_the_tilted_wedge() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let mut doc = document(EnclosureArchitecture::TwoPiece {
        spec: overlap_spec(4.0),
    });
    doc.mechanical
        .as_mut()
        .unwrap()
        .exterior_profile
        .typing_angle_deg = 5.0;
    let assembly = resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let deepest = body(&assembly, "bottom").body.z.unwrap();
    let skirt_lo = body(&assembly, "top-case").body.z.unwrap();
    assert_eq!(skirt_lo, -1.0);
    assert!(
        skirt_lo >= deepest + 0.5 - 1e-9,
        "skirt {skirt_lo} must clear the wedge corner {deepest} + 0.5 edge"
    );
    // One millimetre past the tilted limit blocks with the overlap error.
    let past_limit = 3.0 - (deepest + 0.5) + 1.0;
    let mut deep_doc = document(EnclosureArchitecture::TwoPiece {
        spec: overlap_spec(past_limit),
    });
    deep_doc
        .mechanical
        .as_mut()
        .unwrap()
        .exterior_profile
        .typing_angle_deg = 5.0;
    let blocked = resolve(&deep_doc, &pcb);
    assert!(blocked.generation_blocked);
    assert!(
        blocked
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:shell-overlap"
                && finding.severity == Severity::Error),
        "{:?}",
        blocked.diagnostics
    );
}

#[test]
fn overlapping_rigid_modes_build_a_prepared_shroud() {
    let spec = TwoPieceSpec {
        bezel_margin: 8.0,
        parting_seam_z: None,
        ..overlap_spec(4.0)
    };
    for architecture in [
        EnclosureArchitecture::TopMount {
            two_piece: spec.clone(),
        },
        EnclosureArchitecture::BottomMount {
            two_piece: spec.clone(),
        },
        EnclosureArchitecture::IntegratedPlate { two_piece: spec },
    ] {
        let mut doc = document(architecture);
        doc.mechanical.as_mut().unwrap().closure_mounts = None;
        let assembly = resolve(&doc, &[rectangle(0., 0., 100., 70.)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(
            body(&assembly, "top-case")
                .body
                .ops
                .iter()
                .any(|op| op.id().starts_with("overlap-skirt:"))
        );
        crate::case::prepare(&assembly.case).unwrap();
    }
}

// Wave 2 (skirt clipping): under a typing wedge the actual skirt stock trims
// XY-varying to max(parting - drop, height_at(xy) + edge_clearance) on both a
// partial drop (front bites, rear reaches) and a near-limit deep drop. The
// flat band, the structural bottom datum, and the above-seam closures stay
// intact, and the trim never leaks onto the decoy bodies.
#[test]
fn wave2_overlap_skirt_clips_xy_varying_on_tilted_partial_and_deep_drops() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    for drop in [8.0, 10.5] {
        let mut doc = document(EnclosureArchitecture::TwoPiece {
            spec: overlap_spec(drop),
        });
        doc.mechanical
            .as_mut()
            .unwrap()
            .exterior_profile
            .typing_angle_deg = 5.0;
        let assembly = resolve(&doc, &pcb);
        assert!(
            !assembly.generation_blocked,
            "drop {drop}: {:?}",
            assembly.diagnostics
        );
        assert!(crate::case::prepare(&assembly.case).is_ok());
        let (bottom, top) = (body(&assembly, "bottom"), body(&assembly, "top-case"));
        // Flat band preserved: the deepest corner still reaches the drop line.
        let skirt_lo = 3.0 - drop;
        assert!(
            top.body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::Extrude { id, z_min, z_max, .. }
                    if id == "overlap-skirt:0" && (*z_min, *z_max) == (skirt_lo, 3.0))),
            "drop {drop}: skirt band must span {skirt_lo}..3.0"
        );
        assert_eq!(top.body.z, Some(skirt_lo));
        // One trim on the common offset plane, one band, nothing duplicated.
        let (wedge, trim_origin, trim_normal) = wedge_and_trim(&assembly);
        assert_eq!(trim_normal, wedge.normal);
        assert!((trim_origin.x - wedge.origin.x).abs() < 1e-9);
        assert!((trim_origin.y - wedge.origin.y).abs() < 1e-9);
        assert!((trim_origin.z - wedge.origin.z - 0.5).abs() < 1e-9);
        assert_eq!(
            top.body
                .ops
                .iter()
                .filter(|op| op.id().starts_with("overlap-skirt:"))
                .count(),
            1,
            "drop {drop}: exactly one skirt band"
        );
        for decoy in [bottom, body(&assembly, "plate")] {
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
        assert!(
            (bottom.body.z.unwrap() - wedge.min_height_over_contours(&bottom.contours)).abs()
                < 1e-9
        );
        // XY-varying edge: the shallow front clips above the drop line while
        // the deep rear reaches it.
        let spec = overlap_spec(drop).overlap.unwrap();
        let (lo, hi) = crate::geometry2d::contour_bounds(&bottom.contours);
        let mid_x = (lo.x + hi.x) / 2.0;
        let edge_at =
            |p: Vec2| crate::mechanical::tilt::clipped_skirt_edge_z_at(p, &wedge, 3.0, &spec);
        let front = edge_at(Vec2 { x: mid_x, y: lo.y });
        let rear = edge_at(Vec2 { x: mid_x, y: hi.y });
        assert!(
            front > skirt_lo + 1.0,
            "drop {drop}: front edge {front} must clip above {skirt_lo}"
        );
        assert!(
            (rear - skirt_lo).abs() < 1e-9,
            "drop {drop}: rear edge {rear} must reach {skirt_lo}"
        );
        // The trim stays below the seam over the whole shell, so blind
        // receivers and seats above it are provably untouched.
        for corner in [
            Vec2 { x: lo.x, y: lo.y },
            Vec2 { x: hi.x, y: lo.y },
            Vec2 { x: lo.x, y: hi.y },
            Vec2 { x: hi.x, y: hi.y },
        ] {
            assert!(
                wedge.height_at(corner) + 0.5 < 3.0,
                "drop {drop}: trim must stay below the seam at {corner:?}"
            );
        }
    }
}

// Wave 2 (skirt clipping): flat parity — without tilt the skirt band is exact
// and no ClipPlane exists anywhere in the assembly.
#[test]
fn wave2_overlap_flat_skirt_carries_no_clip_plane() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    for drop in [4.0, 6.0] {
        let assembly = resolve(
            &document(EnclosureArchitecture::TwoPiece {
                spec: overlap_spec(drop),
            }),
            &pcb,
        );
        assert!(
            !assembly.generation_blocked,
            "drop {drop}: {:?}",
            assembly.diagnostics
        );
        assert!(crate::case::prepare(&assembly.case).is_ok());
        let top = body(&assembly, "top-case");
        assert!(
            top.body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::Extrude { id, z_min, z_max, .. }
                    if id == "overlap-skirt:0" && (*z_min, *z_max) == (3.0 - drop, 3.0))),
            "drop {drop}: flat skirt band must span {}..3.0",
            3.0 - drop
        );
        for entry in &assembly.case.bodies {
            assert!(
                !entry
                    .body
                    .ops
                    .iter()
                    .any(|op| matches!(op, BodyOp::ClipPlane { .. })),
                "drop {drop}: flat build must not clip {}",
                entry.body.id
            );
        }
    }
}

// Wave 2 (skirt clipping): opposite tenting corners — the trim plane follows
// the low side as the deepest corner flips across the shell.
#[test]
fn wave2_overlap_skirt_tracks_opposite_tenting_corners() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let mut trims = Vec::new();
    for tenting in [8.0, -8.0] {
        let mut doc = document(EnclosureArchitecture::TwoPiece {
            spec: overlap_spec(10.0),
        });
        doc.mechanical
            .as_mut()
            .unwrap()
            .exterior_profile
            .tenting_angle_deg = tenting;
        let assembly = resolve(&doc, &pcb);
        assert!(
            !assembly.generation_blocked,
            "tenting {tenting}: {:?}",
            assembly.diagnostics
        );
        assert!(crate::case::prepare(&assembly.case).is_ok());
        let (bottom, top) = (body(&assembly, "bottom"), body(&assembly, "top-case"));
        let (wedge, trim_origin, trim_normal) = wedge_and_trim(&assembly);
        assert_eq!(trim_normal, wedge.normal);
        assert!((trim_origin.z - wedge.origin.z - 0.5).abs() < 1e-9);
        // The high side clips above the drop line while the low side reaches
        // it, mirrored across the shell.
        let spec = overlap_spec(10.0).overlap.unwrap();
        let (lo, hi) = crate::geometry2d::contour_bounds(&bottom.contours);
        let mid_y = (lo.y + hi.y) / 2.0;
        let edge_at =
            |p: Vec2| crate::mechanical::tilt::clipped_skirt_edge_z_at(p, &wedge, 3.0, &spec);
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
        assert!(
            (low - -7.0).abs() < 1e-9,
            "tenting {tenting}: low edge {low} must reach -7.0"
        );
        assert!(
            high > -7.0 + 1.0,
            "tenting {tenting}: high edge {high} must clip above -7.0"
        );
        assert_eq!(top.body.z, Some(-7.0));
        trims.push((trim_origin, trim_normal));
    }
    // The two trims mirror: opposite anchor sides, opposite X slopes.
    assert!(trims[0].0.x < trims[1].0.x);
    assert!(trims[0].1.x < 0.0 && trims[1].1.x > 0.0);
}

// Wave 2 (skirt clipping): the tilted trim coexists with the bottom seam
// seat — the groove, the soft seal, and the clip all land, and the seat band
// stays exact.
#[test]
fn wave2_overlap_tilted_skirt_clip_preserves_seam_seat_and_seal() {
    let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
    let mut spec = overlap_spec(8.0);
    spec.overlap.as_mut().unwrap().seam_gasket = Some(SeamGasketSpec {
        thickness_mm: 0.8,
        width_mm: 1.0,
    });
    let mut doc = document(EnclosureArchitecture::TwoPiece { spec });
    doc.mechanical
        .as_mut()
        .unwrap()
        .exterior_profile
        .typing_angle_deg = 5.0;
    let assembly = resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(crate::case::prepare(&assembly.case).is_ok());
    let (bottom, top) = (body(&assembly, "bottom"), body(&assembly, "top-case"));
    let seats: Vec<_> = bottom
        .body
        .ops
        .iter()
        .filter(|op| op.id().starts_with("seam-gasket-seat:"))
        .collect();
    assert!(!seats.is_empty(), "bottom must keep the seam seat");
    for seat in seats {
        match seat {
            BodyOp::SubtractPrism {
                z_min,
                z_max,
                semantic,
                ..
            } => {
                assert!((z_min - 2.2).abs() < 1e-9 && (z_max - 3.0).abs() < 1e-9);
                assert_eq!(*semantic, Some(FeatureSemantic::GasketSeat));
            }
            op => panic!("seat must be a pure subtraction, got {op:?}"),
        }
    }
    let seal = body(&assembly, "gasket:seam");
    assert!(
        seal.body.z.is_some_and(|z| (z - 2.2).abs() < 1e-9)
            && (seal.body.thickness - 0.8).abs() < 1e-9,
        "seal band drifted: {:?} + {}",
        seal.body.z,
        seal.body.thickness
    );
    let (wedge, trim_origin, trim_normal) = wedge_and_trim(&assembly);
    assert_eq!(trim_normal, wedge.normal);
    assert!((trim_origin.z - wedge.origin.z - 0.5).abs() < 1e-9);
    assert!(
        top.body
            .ops
            .iter()
            .any(|op| matches!(op, BodyOp::Extrude { id, z_min, z_max, .. }
                if id == "overlap-skirt:0" && (*z_min, *z_max) == (-5.0, 3.0))),
        "skirt band must span -5.0..3.0"
    );
}

#[test]
fn flush_lid_omits_cavity_redundant_with_a_stock_hole() {
    // A flush Separate lid with a plain window insets the same outer by the
    // same wall twice: the shell-stock hole and the lid cavity subtract
    // coincide exactly, and the hole already voids the cavity band over a
    // superset Z span. Kernel readers dedup the pair (`add_cavity`), while
    // exact CAD trips on the coincident band caps, so the compiler must omit
    // the redundant cavity. Reshaped windows (blocker, overhang, fastener
    // pads) and filleted cavities still emit both.
    let mut doc = document(EnclosureArchitecture::TwoPiece { spec: spec() });
    doc.mechanical.as_mut().unwrap().closure_mounts = Some(vec![]);
    let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 73.0, 52.0)]);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let ring_points = |ring: &ExactRing| -> Option<Vec<Vec2>> {
        let mut points = vec![ring.start];
        for segment in &ring.segments {
            match segment {
                RingSegment::Line { end } => points.push(*end),
                RingSegment::Arc { .. } => return None,
            }
        }
        Some(points)
    };
    let mut redundancies = Vec::new();
    for entry in &assembly.case.bodies {
        let mut stock: Vec<(Vec<Vec2>, f64, f64)> = Vec::new();
        for op in &entry.body.ops {
            if let BodyOp::Extrude {
                holes,
                z_min,
                z_max,
                ..
            } = op
            {
                for hole in holes {
                    if let Some(points) = ring_points(hole) {
                        stock.push((points, *z_min, *z_max));
                    }
                }
            }
        }
        for op in &entry.body.ops {
            if let BodyOp::SubtractPrism {
                id,
                ring,
                z_min,
                z_max,
                ..
            } = op
                && id.starts_with("cavity:")
                && let Some(points) = ring_points(ring)
            {
                for (hole, hole_z0, hole_z1) in &stock {
                    if *z_min >= hole_z0 - 1e-9
                        && *z_max <= hole_z1 + 1e-9
                        && same_ring_points(hole, &points)
                    {
                        redundancies.push(format!(
                            "{}:{id} duplicates a stock hole over {z_min:.2}..{z_max:.2}",
                            entry.body.id
                        ));
                    }
                }
            }
        }
    }
    assert!(
        redundancies.is_empty(),
        "redundant cavities:\n{}",
        redundancies.join("\n")
    );
}

#[test]
fn wave2_overlap_split_seam_seal_emits_per_region_bodies_and_bom() {
    let pcb = [
        rectangle(0.0, 0.0, 60.0, 40.0),
        rectangle(90.0, 0.0, 150.0, 40.0),
    ];
    let mut switch = definition("switch", "switch", None);
    switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    let mut doc = switch_document(
        vec![
            part_at("sw-left", "switch", 30.0, 20.0),
            part_at("sw-right", "switch", 120.0, 20.0),
        ],
        vec![switch],
    );
    doc.layouts = ["left", "right"]
        .into_iter()
        .zip(["sw-left", "sw-right"])
        .map(|(region, part_id)| Layout {
            id: region.into(),
            name: region.into(),
            board_id: "board".into(),
            matrix_ids: Vec::new(),
            part_ids: vec![part_id.into()],
            mirror_link: None,
        })
        .collect();
    let mut spec = overlap_spec(4.0);
    spec.overlap.as_mut().unwrap().seam_gasket = Some(SeamGasketSpec {
        thickness_mm: 0.8,
        width_mm: 1.0,
    });
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::TwoPiece { spec: spec.clone() };
    config.closure_mounts = Some(vec![
        ClosureMount::new(
            ClosureMountKind::Screw,
            fastener("case-screw-left", 2.0, 8.0),
        ),
        ClosureMount::new(
            ClosureMountKind::Screw,
            fastener("case-screw-right", 92.0, 8.0),
        ),
    ]);
    doc.mechanical = Some(config);
    let assembly = resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(crate::case::prepare(&assembly.case).is_ok());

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
    for region in ["left", "right"] {
        let body_id = format!("gasket:seam:{region}");
        let seal = body(&assembly, &body_id);
        assert_eq!(seal.body.role, BodyRole::GasketElement);
        assert_eq!(seal.body.explosion_group, None);
        assert!(
            seal.body.z.is_some_and(|z| (z - 2.2).abs() < 1e-9)
                && (seal.body.thickness - 0.8).abs() < 1e-9,
            "{body_id}: {:?} + {}",
            seal.body.z,
            seal.body.thickness
        );
        let material = assembly
            .generated_materials
            .iter()
            .find(|entry| entry.id == format!("seam-gasket:{region}"))
            .unwrap_or_else(|| panic!("missing BOM entry for {region}"));
        assert_eq!(material.feature_id, body_id);
        assert_eq!(material.quantity, 1);
        assert!((material.size.y - 1.0).abs() < 1e-9);
        assert!((material.size.z - 0.8).abs() < 1e-9);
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

    // Without a seam gasket on split, no seam seal body, BOM entry, or seat op is emitted.
    let mut seamless_doc = doc;
    if let EnclosureArchitecture::TwoPiece { spec } =
        &mut seamless_doc.mechanical.as_mut().unwrap().architecture
    {
        spec.overlap.as_mut().unwrap().seam_gasket = None;
    }
    let seamless = resolve(&seamless_doc, &pcb);
    assert!(!seamless.generation_blocked, "{:?}", seamless.diagnostics);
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
    assert!(
        !body(&seamless, "bottom")
            .body
            .ops
            .iter()
            .any(|op| op.id().starts_with("seam-gasket-seat:"))
    );
}
