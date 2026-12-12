use super::*;
use crate::mechanical::{datums::EnclosureDatums, keepouts::KeepoutMap, resolve};
pub(in crate::compilers) use crate::test_support::body;
use crate::test_support::{
    body_openings, catalogue_definition, configuration, definition, part_at, rectangle,
    switch_document, two_piece_spec,
};
use std::collections::BTreeMap;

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
    assert_eq!(top.body.kind, CaseKind::Lid);
    assert!(top.body.wall_height.unwrap() > 0.0);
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
    assert_eq!(top.body.kind, CaseKind::Lid);
    assert_eq!(top.body.wall_height, Some(1.5));
    assert_eq!(bottom.body.wall_thickness, Some(4.0));
    assert_eq!(
        bottom.body.z.unwrap() + bottom.body.thickness + bottom.body.wall_height.unwrap(),
        top.body.z.unwrap()
    );
    assert_eq!(
        top.body.z.unwrap() + top.body.thickness + top.body.wall_height.unwrap_or(0.0),
        8.0
    );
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
        for (id, low, high) in [("bottom", 1.3, 3.0), ("top-case", 3.0, 6.2)] {
            let shell = body(&assembly, id);
            let span = if alignment.is_some() {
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
                assert_eq!(spans.len(), 1);
                if id == "bottom" {
                    assert!(shell.body.ops.iter().any(|op| matches!(
                        op, BodyOp::SubtractPrism { id, z_min, z_max, .. }
                            if id.starts_with("lip-clearance:") && (*z_min, *z_max) == (3.0, 3.8)
                    )));
                }
                assert!(shell.body.openings.is_none());
                spans[0]
            } else {
                let openings = body_openings(shell);
                assert_eq!(openings.len(), 1);
                (openings[0].z, openings[0].z + openings[0].height)
            };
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
fn shared_lowering_translates_every_feature_variant() {
    let mut semantics = BTreeMap::from([
        ("seat".into(), FeatureSemantic::HeatSetInsert),
        ("cone".into(), FeatureSemantic::Countersink),
    ]);
    let mut ops = Vec::new();
    lower_legacy_features_to_ops(
        &[
            CaseFeature::RoundSeat {
                id: "seat".into(),
                at: Vec2 { x: 10.0, y: 10.0 },
                z: 3.5,
                height: 2.0,
                diameter: 3.2,
            },
            CaseFeature::ConicalSeat {
                id: "cone".into(),
                at: Vec2 { x: 20.0, y: 20.0 },
                z: 3.5,
                height: 1.0,
                diameter: 4.0,
                end_diameter: 2.2,
            },
            CaseFeature::SupportPrism {
                id: "rib".into(),
                points: vec![
                    Vec2 { x: 30.0, y: 30.0 },
                    Vec2 { x: 34.0, y: 30.0 },
                    Vec2 { x: 34.0, y: 34.0 },
                    Vec2 { x: 30.0, y: 34.0 },
                ],
                z: 3.5,
                height: 1.0,
            },
            // Equal-diameter cones lower to straight cylinders.
            CaseFeature::ConicalSeat {
                id: "straight".into(),
                at: Vec2 { x: 40.0, y: 20.0 },
                z: 3.5,
                height: 1.0,
                diameter: 2.2,
                end_diameter: 2.2,
            },
        ],
        &mut semantics,
        &mut ops,
    )
    .unwrap();
    assert!(
        matches!(&ops[1], BodyOp::SubtractCylinder { id, radius, z_min, z_max, semantic, .. }
                if id.starts_with("seat") && (*radius - 1.6).abs() < 1e-9
                    && (*z_min, *z_max) == (3.5, 5.5)
                    && *semantic == Some(FeatureSemantic::HeatSetInsert)),
        "{ops:?}"
    );
    assert!(
        matches!(&ops[2], BodyOp::SubtractCone { id, r_bottom, r_top, semantic, .. }
                if id.starts_with("cone") && (*r_bottom - 2.0).abs() < 1e-9
                    && (*r_top - 1.1).abs() < 1e-9
                    && *semantic == Some(FeatureSemantic::Countersink)),
        "{ops:?}"
    );
    assert!(
        matches!(&ops[0], BodyOp::UnionPrism { id, z_min, z_max, allow_exterior, .. }
                if id.starts_with("rib") && (*z_min, *z_max) == (3.5, 4.5) && !allow_exterior),
        "{ops:?}"
    );
    assert!(
        matches!(&ops[3], BodyOp::SubtractCylinder { id, .. } if id.starts_with("straight")),
        "{ops:?}"
    );
    assert!(semantics.is_empty(), "{semantics:?}");
}

#[test]
fn shared_lowering_reports_degenerate_features_instead_of_dropping_them() {
    for (feature, fragment) in [
        (
            CaseFeature::RoundSeat {
                id: "flat".into(),
                at: Vec2 { x: 0.0, y: 0.0 },
                z: 0.0,
                height: 0.0,
                diameter: 2.0,
            },
            "'flat'",
        ),
        (
            CaseFeature::SupportPrism {
                id: "line".into(),
                points: vec![Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 1.0, y: 0.0 }],
                z: 0.0,
                height: 1.0,
            },
            "'line'",
        ),
    ] {
        let error = lower_legacy_features_to_ops(
            std::slice::from_ref(&feature),
            &mut BTreeMap::new(),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(error.contains(fragment), "{error}");
    }
}

#[test]
fn pending_shells_lower_every_variant_and_bound_blind_drills() {
    let mut shell = plate_case_ir(
        0,
        "top-case",
        "Top case",
        "board",
        Some(3.5),
        4.5,
        vec![rectangle(0.0, 0.0, 60.0, 40.0)],
    );
    shell.body.mounts = Some(vec![
        Mount {
            id: "blind".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        },
        Mount {
            id: "through".into(),
            at: Vec2 { x: 50.0, y: 30.0 },
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        },
    ]);
    shell.body.features = Some(vec![
        CaseFeature::RoundSeat {
            id: "seat:blind".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            z: 5.0,
            height: 1.5,
            diameter: 3.2,
        },
        CaseFeature::ConicalSeat {
            id: "cone".into(),
            at: Vec2 { x: 20.0, y: 20.0 },
            z: 6.5,
            height: 1.0,
            diameter: 4.0,
            end_diameter: 2.2,
        },
        CaseFeature::SupportPrism {
            id: "rib".into(),
            points: vec![
                Vec2 { x: 30.0, y: 30.0 },
                Vec2 { x: 34.0, y: 30.0 },
                Vec2 { x: 34.0, y: 34.0 },
                Vec2 { x: 30.0, y: 34.0 },
            ],
            z: 3.5,
            height: 1.0,
        },
    ]);
    shell
        .body
        .feature_semantics
        .insert("seat:blind".into(), FeatureSemantic::HeatSetInsert);
    let stock = vec![BodyOp::Extrude {
        id: "stock:0".into(),
        outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 60.0, 40.0).points),
        holes: Vec::new(),
        z_min: 3.5,
        z_max: 8.0,
        semantic: None,
    }];
    let mut bodies = vec![shell];
    let diagnostics = lower_pending_exact_shells(&mut bodies, vec![("top-case".into(), stock)]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let ops = &bodies[0].body.ops;
    assert!(
        ops.iter().any(
            |op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("seat:blind"))
        ),
        "round seat lowers: {ops:?}"
    );
    assert!(
        ops.iter()
            .any(|op| matches!(op, BodyOp::SubtractCone { id, .. } if id.starts_with("cone"))),
        "conical seat lowers: {ops:?}"
    );
    assert!(
        ops.iter()
            .any(|op| matches!(op, BodyOp::UnionPrism { id, .. } if id.starts_with("rib"))),
        "support prism lowers: {ops:?}"
    );
    assert!(
        !ops.iter()
            .any(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id == "hole:blind")),
        "blind drill suppressed: {ops:?}"
    );
    assert!(
        ops.iter()
            .any(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id == "hole:through")),
        "through drill stays: {ops:?}"
    );
    // Invalid features surface as error diagnostics, never silent drops.
    let mut shell = plate_case_ir(
        0,
        "top-case",
        "Top case",
        "board",
        Some(3.5),
        4.5,
        vec![rectangle(0.0, 0.0, 60.0, 40.0)],
    );
    shell.body.features = Some(vec![CaseFeature::RoundSeat {
        id: "flat".into(),
        at: Vec2 { x: 10.0, y: 10.0 },
        z: 5.0,
        height: 0.0,
        diameter: 3.2,
    }]);
    let mut bodies = vec![shell];
    let diagnostics = lower_pending_exact_shells(&mut bodies, vec![("top-case".into(), vec![])]);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].id, "mechanical:exact-shell-lowering");
    assert_eq!(diagnostics[0].severity, Severity::Error);
    assert!(
        diagnostics[0].message.contains("'flat'"),
        "{}",
        diagnostics[0].message
    );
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

#[test]
fn lid_boss_hangs_from_the_roof_slab() {
    // Lid stock: walls `[2.0, 6.0)`, roof slab `[6.0, 8.0]`. Lid bosses hang
    // from `wall_z_max - height` (matching `sculpting::ensure_ops_shell`);
    // the drifted `base + thickness` would float the boss `[4.0, 7.0]`
    // half-embedded in the roof slab.
    let mut shell = plate_case_ir(
        0,
        "top-case",
        "Top case",
        "board",
        Some(2.0),
        2.0,
        vec![rectangle(0.0, 0.0, 60.0, 40.0)],
    );
    shell.body.kind = CaseKind::Lid;
    shell.body.wall_height = Some(4.0);
    shell.body.mounts = Some(vec![Mount {
        id: "lid-boss".into(),
        at: Vec2 { x: 10.0, y: 10.0 },
        kind: MountKind::Boss,
        hole_diameter: 2.0,
        boss_diameter: Some(5.0),
        height: Some(3.0),
    }]);
    let stock = vec![BodyOp::Extrude {
        id: "stock:0".into(),
        outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 60.0, 40.0).points),
        holes: Vec::new(),
        z_min: 2.0,
        z_max: 8.0,
        semantic: None,
    }];
    let mut bodies = vec![shell];
    let diagnostics = lower_pending_exact_shells(&mut bodies, vec![("top-case".into(), stock)]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let ops = &bodies[0].body.ops;
    let mut boss = None;
    let mut drill = None;
    for op in ops {
        match op {
            BodyOp::UnionCylinder {
                id, z_min, z_max, ..
            } if id == "boss:lid-boss" => boss = Some((*z_min, *z_max)),
            BodyOp::SubtractCylinder {
                id, z_min, z_max, ..
            } if id == "hole:lid-boss" => drill = Some((*z_min, *z_max)),
            _ => {}
        }
    }
    assert_eq!(
        boss.unwrap_or_else(|| panic!("lid boss lowers: {ops:?}")),
        (3.0, 6.0)
    );
    assert_eq!(
        drill.unwrap_or_else(|| panic!("lid drill lowers: {ops:?}")),
        (2.0, 8.0)
    );
}
