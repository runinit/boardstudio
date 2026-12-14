//! Rebuild tests for the bundled demo projects, factored out of [`super`].
use super::keymaps::{kp, mo};
use super::*;
use boardstudio_core_kernel::document_format::CURRENT_VERSION;
use boardstudio_core_mechanical_compilers::mechanical::change::{BatteryChange, ProcessChange};
use boardstudio_model::{matrix::member_id, mirrored_half::mirrored_part_id};
use std::collections::BTreeSet;

fn build_demo(name: &str) -> ProjectDoc {
    DEMO_PROJECTS
        .iter()
        .find(|d| d.name == name)
        .expect("demo")
        .document()
        .expect("build demo")
}

#[test]
fn all_demos_build_through_core_with_expected_key_counts_and_invariants() {
    for (name, expected_keys) in [("Split 42", 42), ("Studio 60", 60), ("Macro 12", 12)] {
        let doc = build_demo(name);
        assert_eq!(doc.format_version, CURRENT_VERSION);
        assert_eq!((doc.boards.len(), doc.materials.len()), (1, 1));
        assert!(doc.hardware.is_none() && doc.nets.is_empty() && doc.modules.is_empty());
        let resolved = boardstudio_core::project_document(&doc);
        let switch_defs = resolved
            .geometry()
            .definitions
            .iter()
            .filter(|def| def.kind == PartKind::Switch)
            .map(|def| def.id.as_str())
            .collect::<BTreeSet<_>>();
        let switch_ids = resolved
            .geometry()
            .parts
            .iter()
            .filter(|part| switch_defs.contains(part.definition_id.as_str()))
            .map(|part| part.id.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(switch_ids.len(), expected_keys);
        if name == "Split 42" {
            let controller_defs = resolved
                .geometry()
                .definitions
                .iter()
                .filter(|def| def.kind == PartKind::Controller)
                .map(|def| def.id.as_str())
                .collect::<BTreeSet<_>>();
            let controller_count = resolved
                .geometry()
                .parts
                .iter()
                .filter(|part| controller_defs.contains(part.definition_id.as_str()))
                .count();
            assert_eq!(
                controller_count, 2,
                "Split 42 has left + mirrored right MCU"
            );
        }
        let keymap = doc.keymap.as_ref().expect("default demo keymap");
        assert!(
            boardstudio_model::keymap::validate(keymap).is_ok(),
            "{name} default keymap should validate"
        );
        assert_eq!(
            keymap.layers[0]
                .bindings
                .keys()
                .map(String::as_str)
                .collect::<BTreeSet<_>>(),
            switch_ids,
            "{name} base layer should bind exactly the resolved switches"
        );
        for m in &doc.matrices {
            assert_eq!((m.pitch, m.edge_gap), (DEMO_PITCH, Some(DEMO_GAP)));
        }
    }
}

#[test]
fn split42_binds_known_switches_across_both_halves() {
    let doc = build_demo("Split 42");
    let right = |id: &str| mirrored_part_id(&doc, &doc.mirrored_pairs[0], id);
    let keymap = doc.keymap.as_ref().expect("default split keymap");
    // In Y-up world coordinates, row 2 is the top row (TAB Q W E R T | Y U I O P BSPC)
    // and left-thumb sits below row 0.
    let near_top = member_id("left-main", 2, 0);
    let thumb_middle = member_id("left-thumb", 0, 1);
    for (layer, id, expected) in [
        ("base", member_id("left-main", 2, 4), kp("Q")),
        ("base", near_top.clone(), kp("T")),
        ("base", right(&near_top), kp("Y")),
        ("base", right(&member_id("left-main", 2, 4)), kp("P")),
        ("base", thumb_middle.clone(), mo("lower")),
        ("base", right(&thumb_middle), mo("raise")),
        ("lower", near_top.clone(), kp("N5")),
        ("raise", right(&near_top), kp("F6")),
    ] {
        let layer = keymap.layers.iter().find(|l| l.id == layer).unwrap();
        assert_eq!(
            layer.bindings.get(&id),
            Some(&expected),
            "{} {id}",
            layer.name
        );
    }
}

#[test]
fn split42_has_clean_two_region_outline_and_resolves_case_with_usb_cutouts() {
    let doc = build_demo("Split 42");
    let mechanical = doc
        .mechanical
        .as_ref()
        .expect("Split 42 mechanical default");
    assert!(
        matches!(
            mechanical.architecture,
            EnclosureArchitecture::Gasket {
                carrier: boardstudio_model::model::GasketCarrier::Plate,
                ..
            }
        ),
        "Split 42 should open as Plate-Tab Gasket without PCB gasket tabs: {:?}",
        mechanical.architecture
    );
    // No BoardStudio:GasketTab (GT*) parts or case-closure (MH*) parts by default.
    assert!(
        doc.definitions.iter().all(|definition| {
            !definition.generator.as_ref().is_some_and(|generator| {
                matches!(
                    generator.source.as_str(),
                    "boardstudio/gasket_tab" | "ceoloide/mounting_hole_npth"
                )
            })
        }),
        "Split 42 should not pre-place PCB gasket tabs or mounting holes by default"
    );
    let mut engine = CoreEngine::new();
    let opened = engine.open(doc.clone()).expect("open Split 42");
    let outline_errors: Vec<_> = opened
        .scene
        .findings
        .iter()
        .filter(|f| f.severity == boardstudio_model::model::Severity::Error)
        .collect();
    assert!(
        outline_errors.is_empty(),
        "Split 42 should open with zero outline errors: {outline_errors:?}"
    );
    let contours = &opened.scene.board_contours[0].contours;
    let outer_count = contours.iter().filter(|c| !c.hole).count();
    assert_eq!(outer_count, 2, "Split 42 should form 2 clean split halves");
    let resolved = boardstudio_core::project_document(&doc);
    let case_doc = resolved.geometry().clone();
    assert!(
        case_doc.mechanical.is_some(),
        "the resolved case should keep the demo gasket configuration"
    );
    let assembly = CoreEngine::resolve_mechanical(&case_doc, contours);
    let (eff_doc, eff_contours) =
        boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document(
            &doc,
            &MechanicalTarget::Board {
                board_id: "demo-board".into(),
            },
        )
        .expect("effective_document");
    let eff_assembly = CoreEngine::resolve_mechanical(&eff_doc, &eff_contours);
    assert!(
        !eff_assembly.generation_blocked,
        "Split 42 effective_document resolution must not be blocked: {:?}",
        eff_assembly.diagnostics
    );
    assert!(
        eff_assembly
            .diagnostics
            .iter()
            .all(|d| d.severity != boardstudio_model::model::Severity::Error),
        "Split 42 effective_document resolution must have zero errors: {:?}",
        eff_assembly.diagnostics
    );
    assert!(
        !assembly.generation_blocked,
        "Split 42 case generation must not be blocked: {:?}",
        assembly.diagnostics
    );
    let case_errors: Vec<_> = assembly
        .diagnostics
        .iter()
        .filter(|d| d.severity == boardstudio_model::model::Severity::Error)
        .collect();
    assert!(
        case_errors.is_empty(),
        "Split 42 gasket case should resolve with zero errors: {case_errors:?}"
    );
    for side in ["lower", "upper"] {
        assert!(
            assembly
                .case
                .bodies
                .iter()
                .any(|entry| entry.body.id.ends_with(&format!(":{side}"))),
            "Split 42 gasket case should emit {side} Poron pads"
        );
    }
    assert!(
        !assembly.gasket_supports.is_empty()
            && assembly.gasket_supports.iter().all(|support| {
                boardstudio_core::mechanical::rules::is_standard_gasket_support_length(
                    support.length,
                )
            }),
        "Split 42 auto-placed gaskets must use >= 20 mm 10 mm-increment lengths: {:?}",
        assembly.gasket_supports
    );
    for assembly in [&assembly, &eff_assembly] {
        let prepared = boardstudio_core_kernel::case::prepare(&assembly.case)
            .expect("Split 42 CaseAssemblyIR must prepare cleanly");
        for id in ["bottom", "top-case"] {
            let housing = prepared
                .bodies
                .iter()
                .find(|entry| entry.body.id == id)
                .unwrap();
            assert!(
                !housing.body.ops.is_empty(),
                "Split 42 {id} must emit BodyOps"
            );
        }
        assert!(
            prepared.bodies.iter().any(|entry| tagged_cuts(&entry.body)
                .iter()
                .any(|cut| cut.semantic == boardstudio_model::model::FeatureSemantic::PortCutout)),
            "Split 42 gasket case should cut USB port openings"
        );
        assert!(
            !assembly
                .diagnostics
                .iter()
                .any(|d| d.id.starts_with("mechanical:component-plate:")),
            "Split 42 plate cutouts must clear both MCUs without warnings: {:?}",
            assembly.diagnostics
        );
        let mcu_left = eff_doc
            .parts
            .iter()
            .find(|p| p.id == "mcu-left")
            .expect("mcu-left");
        for x in [mcu_left.pose.at.x, -mcu_left.pose.at.x] {
            let at = Vec2 {
                x,
                y: mcu_left.pose.at.y,
            };
            assert!(
                !boardstudio_core_kernel::geometry2d::inside_outline(at, &assembly.plate_contours),
                "Split 42 plate_contours must cut MCU opening at {at:?}"
            );
        }
    }
}

/// One semantically tagged cut across both body representations (legacy
/// openings and lowered [`BodyOp::SubtractPrism`](boardstudio_model::model::BodyOp) ops).
#[derive(Debug)]
struct TaggedCut {
    semantic: boardstudio_model::model::FeatureSemantic,
    min: Vec2,
    max: Vec2,
    z: f64,
    height: f64,
}

fn cut_bounds(points: &[Vec2]) -> (Vec2, Vec2) {
    (
        Vec2 {
            x: points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
            y: points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
        },
        Vec2 {
            x: points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max),
            y: points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max),
        },
    )
}

fn tagged_cuts(body: &boardstudio_model::model::CaseBody) -> Vec<TaggedCut> {
    use boardstudio_model::model::{BodyOp, RingSegment};
    let mut out = Vec::new();
    for op in &body.ops {
        if let BodyOp::SubtractPrism {
            ring,
            z_min,
            z_max,
            semantic: Some(semantic),
            ..
        } = op
        {
            let mut points = vec![ring.start];
            for segment in &ring.segments {
                points.push(match *segment {
                    RingSegment::Line { end } => end,
                    RingSegment::Arc { end, .. } => end,
                });
            }
            let (min, max) = cut_bounds(&points);
            out.push(TaggedCut {
                semantic: *semantic,
                min,
                max,
                z: *z_min,
                height: z_max - z_min,
            });
        }
    }
    out
}

/// Whether a port cutout sits along the exit ray from `from` toward `out`.
/// The asserted rays run 25+ mm apart while cutouts span under 9 mm, so a
/// match unambiguously attributes the cutout to its part.
fn cut_hits_ray(cut: &TaggedCut, from: Vec2, out: Vec2, reach: f64) -> bool {
    use boardstudio_model::model::FeatureSemantic;
    cut.semantic == FeatureSemantic::PortCutout
        && (0..=(reach as usize)).any(|step| {
            let point = Vec2 {
                x: from.x + out.x * step as f64,
                y: from.y + out.y * step as f64,
            };
            point.x >= cut.min.x
                && point.x <= cut.max.x
                && point.y >= cut.min.y
                && point.y <= cut.max.y
        })
}

fn has_cut_along_ray(cuts: &[TaggedCut], from: Vec2, out: Vec2, reach: f64) -> bool {
    cuts.iter().any(|cut| cut_hits_ray(cut, from, out, reach))
}

/// Sorted Z bands of the port cutouts sampled along an exit ray.
fn cut_z_along_ray(cuts: &[TaggedCut], from: Vec2, out: Vec2, reach: f64) -> Vec<f64> {
    let mut hits: Vec<f64> = cuts
        .iter()
        .filter(|cut| cut_hits_ray(cut, from, out, reach))
        .map(|cut| cut.z)
        .collect();
    hits.sort_by(f64::total_cmp);
    hits
}

/// USB-C exit ray of the left Split 42 nice!nano (USB faces +Y at the top-rear edge).
fn mcu_left_usb_ray(doc: &ProjectDoc) -> (Vec2, Vec2) {
    let at = doc
        .parts
        .iter()
        .find(|part| part.id == "mcu-left")
        .expect("mcu-left")
        .pose
        .at;
    (at, Vec2 { x: 0.0, y: 1.0 })
}

#[test]
fn split42_wireless_complete_fixture_resolves_mcu_display_switches_and_battery() {
    use boardstudio_model::model::{
        BodyRole, FeatureSemantic, GasketCarrier, HardwareConfiguration, HardwareTopology,
        HardwareTransport, PartStackSpec, Severity, SocketKind,
    };
    // The wireless-complete fixture builds on the flagship demo without
    // changing it: a Mill-Max socketed MCU, a display stacked over it,
    // top-edge power/reset switches and a wireless battery envelope.
    let mut doc = split42("Split 42 Wireless");
    {
        let mut wireless_builder = DemoBuilder::open(doc).expect("open split42 for wireless");
        (doc, _) = wireless_builder
            .commit(EditOperation::ApplyMechanicalEdit {
                edit: Box::new(MechanicalEdit {
                    target: MechanicalTarget::Board {
                        board_id: "demo-board".into(),
                    },
                    change: MechanicalChange::SetArchitecture(
                        EnclosureArchitecture::floating_pcb_gasket_default(),
                    ),
                    mounting_hole: None,
                }),
            })
            .expect("switch wireless fixture to floating PCB gasket");
    }
    let display_def =
        (*load_generator_definition("ceoloide/display_nice_view", false).expect("display")).clone();
    let display_def_id = display_def.id.clone();
    let power_def =
        (*load_generator_definition("infused-kim/switch_power", false).expect("power")).clone();
    let power_def_id = power_def.id.clone();
    let reset_def =
        (*load_generator_definition("infused-kim/switch_reset", false).expect("reset")).clone();
    let reset_def_id = reset_def.id.clone();
    doc.definitions.extend([display_def, power_def, reset_def]);

    let mcu_pose = doc
        .parts
        .iter()
        .find(|part| part.id == "mcu-left")
        .expect("demo mcu")
        .pose;
    doc.parts
        .iter_mut()
        .find(|part| part.id == "mcu-left")
        .expect("demo mcu")
        .set_socket_kind(Some(SocketKind::Direct));
    let mut display_pose = mcu_pose;
    // Seat the nice!view 6.0 mm back from the USB-C jack face so the cable
    // hood has unobstructed access along +Y.
    display_pose.at.y -= 6.0;
    let mut display = Part {
        id: "display-left".into(),
        reference: "DSP1".into(),
        definition_id: display_def_id,
        pose: display_pose,
        side: Side::Front,
        keycap: None,
        outline: None,
        anchor: None,
        locked: None,
        generator_parameters: Default::default(),
        properties: Default::default(),
    };
    display.set_stacked_on(Some(PartStackSpec {
        parent_part_id: "mcu-left".into(),
        clearance_z_mm: 1.0,
    }));
    // Side-actuated edge switches above the key field, ports exiting +Y
    // through the top wall (rotation 90 maps the local +X exit to +Y).
    let switch_part = |id: &str, reference: &str, definition_id: String, x: f64| Part {
        id: id.into(),
        reference: reference.into(),
        definition_id,
        pose: Pose2 {
            at: Vec2 { x, y: 41.0 },
            rotation: 90.0,
        },
        side: Side::Front,
        keycap: None,
        outline: None,
        anchor: None,
        locked: None,
        generator_parameters: Default::default(),
        properties: Default::default(),
    };
    doc.parts.extend([
        display,
        switch_part("power-left", "PW1", power_def_id, -70.0),
        switch_part("reset-edge-left", "RS1", reset_def_id, -95.0),
    ]);
    if let Some(board) = doc.boards.iter_mut().find(|board| board.id == "demo-board") {
        board.part_ids.extend(
            ["display-left", "power-left", "reset-edge-left"]
                .into_iter()
                .map(str::to_owned),
        );
    }
    for feature in &mut doc.outline {
        if let OutlineFeature::PartEnvelope { part_ids, .. } = feature {
            for id in ["display-left", "power-left", "reset-edge-left"] {
                if !part_ids.iter().any(|existing| existing == id) {
                    part_ids.push(id.into());
                }
            }
        }
    }
    doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Unibody,
        transport: HardwareTransport::Wireless,
        instances: vec![],
        boards: vec![],
        pairs: vec![],
    });

    let mcu = doc
        .parts
        .iter()
        .find(|part| part.id == "mcu-left")
        .expect("mcu");
    assert_eq!(mcu.socket_kind(), Some(SocketKind::Direct));
    let display = doc
        .parts
        .iter()
        .find(|part| part.id == "display-left")
        .expect("display");
    assert_eq!(
        display.stacked_on(),
        Some(PartStackSpec {
            parent_part_id: "mcu-left".into(),
            clearance_z_mm: 1.0,
        })
    );
    // Raise the gasket bezel to 12.0 mm so the stacked nice!view (top 9.0 mm
    // + 0.25 mm upward gasket travel) clears the 2.5 mm acrylic-recessed roof.
    if let EnclosureArchitecture::Gasket { two_piece, .. } = &mut doc
        .mechanical
        .as_mut()
        .expect("wireless fixture mechanical")
        .architecture
    {
        *two_piece = Some(boardstudio_model::model::TwoPieceSpec {
            parting_seam_z: None,
            bezel_top_height: 12.0,
            bezel_margin: 1.0,
            bezel_overhang: 0.0,
            lip: None,
            blocker: None,
            overlap: None,
        });
    }
    let mechanical = doc
        .mechanical
        .as_ref()
        .expect("wireless fixture mechanical default");
    assert!(
        matches!(
            mechanical.architecture,
            EnclosureArchitecture::Gasket {
                carrier: GasketCarrier::Pcb,
                ..
            }
        ),
        "wireless fixture keeps the Floating-PCB Tab Gasket: {:?}",
        mechanical.architecture
    );
    assert_eq!(
        (
            mechanical.plate_foam_thickness,
            mechanical.bottom_foam_thickness
        ),
        (3.0, 1.5),
        "wireless fixture keeps the default acoustic foam"
    );

    let mut engine = CoreEngine::new();
    let opened = engine.open(doc.clone()).expect("open wireless fixture");
    let outline_errors: Vec<_> = opened
        .scene
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert!(
        outline_errors.is_empty(),
        "wireless fixture should open with zero outline errors: {outline_errors:?}"
    );
    let contours = &opened.scene.board_contours[0].contours;
    assert_eq!(
        contours.iter().filter(|c| !c.hole).count(),
        2,
        "wireless fixture keeps 2 clean split halves"
    );

    let (eff_doc, eff_contours) =
        boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document(
            &doc,
            &MechanicalTarget::Board {
                board_id: "demo-board".into(),
            },
        )
        .expect("effective_document");
    let assembly = CoreEngine::resolve_mechanical(&eff_doc, &eff_contours);
    assert!(
        !assembly.generation_blocked,
        "wireless fixture resolution must not be blocked: {:?}",
        assembly.diagnostics
    );
    let errors: Vec<_> = assembly
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "wireless fixture should resolve with zero errors: {errors:?}"
    );
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|d| d.id.starts_with("mechanical:top-interface-")),
        "wireless fixture must fit cleanly with zero top-interface warnings or errors: {:?}",
        assembly.diagnostics
    );
    assert!(
        boardstudio_core_kernel::case::prepare(&assembly.case).is_ok(),
        "wireless fixture CaseAssemblyIR must prepare cleanly"
    );

    // Verify top-case actually bridges solid roof stock over the display
    // (not open keywell air) before cutting the window and recess ledge.
    let display_at = Vec2 { x: -34.5, y: 9.0 };
    let top_case = assembly
        .case
        .bodies
        .iter()
        .find(|entry| entry.body.role == BodyRole::TopCase)
        .expect("top-case");
    let outers_containing = top_case
        .contours
        .iter()
        .filter(|c| !c.hole && boardstudio_model::model::polygon_contains(&c.points, display_at))
        .count();
    let holes_containing = top_case
        .contours
        .iter()
        .filter(|c| c.hole && boardstudio_model::model::polygon_contains(&c.points, display_at))
        .count();
    assert!(
        outers_containing > holes_containing,
        "top-case must bridge solid roof stock over the display at {display_at:?} (outers={outers_containing}, holes={holes_containing})"
    );

    // The stacked display cuts a window plus a wider, shallower underside
    // recess pocket seating the acrylic ledge in the roof band.
    let roof_top = top_case
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            boardstudio_model::model::BodyOp::Extrude { z_max, .. }
            | boardstudio_model::model::BodyOp::UnionPrism { z_max, .. } => Some(*z_max),
            _ => None,
        })
        .reduce(f64::max)
        .expect("top-case stock ops");
    let roof_cuts: Vec<TaggedCut> = tagged_cuts(&top_case.body)
        .into_iter()
        .filter(|cut| {
            cut.semantic == FeatureSemantic::DisplayWindow
                && display_at.x >= cut.min.x
                && display_at.x <= cut.max.x
                && display_at.y >= cut.min.y
                && display_at.y <= cut.max.y
        })
        .collect();
    let through_window = roof_cuts
        .iter()
        .find(|cut| (cut.z + cut.height - roof_top).abs() < 1e-4)
        .expect("through viewing window reaching roof top");
    let recess = roof_cuts
        .iter()
        .find(|cut| {
            (cut.z - through_window.z).abs() < 1e-4 && cut.height < through_window.height - 0.1
        })
        .expect("shallower underside acrylic recess pocket");
    assert!(
        recess.min.x < through_window.min.x
            && recess.min.y < through_window.min.y
            && recess.max.x > through_window.max.x
            && recess.max.y > through_window.max.y,
        "recess pocket must strictly contain the viewing window: window={through_window:?}, recess={recess:?}"
    );

    // USB-C plus both edge switches cut the case wall along their exit rays.
    let port_cuts: Vec<TaggedCut> = assembly
        .case
        .bodies
        .iter()
        .flat_map(|entry| tagged_cuts(&entry.body))
        .collect();
    for (label, from) in [
        ("USB-C", Vec2 { x: -34.5, y: 15.0 }),
        ("power switch", Vec2 { x: -70.0, y: 41.0 }),
        ("reset switch", Vec2 { x: -95.0, y: 41.0 }),
    ] {
        assert!(
            has_cut_along_ray(&port_cuts, from, Vec2 { x: 0.0, y: 1.0 }, 30.0),
            "{label} port cutout is missing along its exit ray: {port_cuts:?}"
        );
    }

    // The wireless battery envelope is retained with zero collision.
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|d| d.id == "mechanical:auto-battery-omitted"),
        "wireless synthesis must place a LiPo battery envelope: {:?}",
        assembly.diagnostics
    );
    assert!(
        assembly.stack.iter().any(|layer| layer.id == "battery"),
        "resolved stack must retain the battery layer: {:?}",
        assembly
            .stack
            .iter()
            .map(|layer| &layer.id)
            .collect::<Vec<_>>()
    );
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|d| d.id.starts_with("mechanical:component-battery:")),
        "battery must not collide with components: {:?}",
        assembly.diagnostics
    );
}

#[test]
fn split42_switches_cleanly_across_all_five_curated_presets() {
    use boardstudio_model::model::{StackLayerKind, StackLayerSpec, TwoPieceSpec};
    let presets: Vec<(&str, EnclosureArchitecture)> = vec![
        (
            "Floating-PCB Gasket",
            EnclosureArchitecture::floating_pcb_gasket_default(),
        ),
        (
            "Recessed Tray",
            EnclosureArchitecture::Tray {
                profile: Default::default(),
                rim_height_mm: None,
            },
        ),
        (
            "Top Mount",
            EnclosureArchitecture::TopMount {
                two_piece: TwoPieceSpec {
                    parting_seam_z: Some(3.0),
                    bezel_top_height: 8.0,
                    bezel_margin: 1.0,
                    bezel_overhang: 0.0,
                    lip: None,
                    blocker: None,
                    overlap: None,
                },
            },
        ),
        (
            "Plate-Tab Gasket",
            EnclosureArchitecture::plate_tab_gasket_default(),
        ),
        (
            "Sandwich (Framed)",
            EnclosureArchitecture::Sandwich {
                layers: vec![
                    StackLayerSpec {
                        id: "bottom-plate".into(),
                        name: "Bottom plate".into(),
                        kind: StackLayerKind::ClosedPlate,
                        thickness: 3.0,
                        inset: None,
                    },
                    StackLayerSpec {
                        id: "mid-frame".into(),
                        name: "Mid frame".into(),
                        kind: StackLayerKind::OpenMidFrame,
                        thickness: 8.1,
                        inset: Some(2.0),
                    },
                    StackLayerSpec {
                        id: "switch-plate".into(),
                        name: "Switch plate".into(),
                        kind: StackLayerKind::SwitchPlate,
                        thickness: 1.5,
                        inset: None,
                    },
                    StackLayerSpec {
                        id: "top-bezel".into(),
                        name: "Top bezel".into(),
                        kind: StackLayerKind::OpenMidFrame,
                        thickness: 3.0,
                        inset: Some(2.0),
                    },
                ],
            },
        ),
    ];
    for (label, arch) in presets {
        let mut engine = CoreEngine::new();
        let doc = split42("Split 42");
        engine.open(doc).expect("open Split 42");
        let updated = engine
            .commit_edit(EditCommand {
                base_revision: 0,
                transaction_id: format!("preset-{label}"),
                target_ids: Vec::new(),
                phase: EditPhase::Commit,
                operation: EditOperation::ApplyMechanicalEdit {
                    edit: Box::new(MechanicalEdit {
                        target: MechanicalTarget::Board {
                            board_id: "demo-board".into(),
                        },
                        change: MechanicalChange::SetArchitecture(arch),
                        mounting_hole: None,
                    }),
                },
            })
            .unwrap_or_else(|err| panic!("{label}: commit failed: {err}"));
        let (eff_doc, eff_contours) =
            boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document(
                &updated.document,
                &MechanicalTarget::Board {
                    board_id: "demo-board".into(),
                },
            )
            .unwrap_or_else(|err| panic!("{label}: effective_document failed: {err}"));
        // Acoustic foam is on by default (MX: 3.0 mm plate foam, 1.5 mm
        // bottom foam) and every preset must resolve with it in place.
        let mechanical = eff_doc.mechanical.as_ref().expect("effective mechanical");
        assert_eq!(
            (
                mechanical.plate_foam_thickness,
                mechanical.bottom_foam_thickness
            ),
            (3.0, 1.5),
            "{label}: default acoustic foam stays on"
        );
        let assembly = CoreEngine::resolve_mechanical(&eff_doc, &eff_contours);
        assert!(
            !assembly.generation_blocked,
            "{label}: blocked: {:?}",
            assembly.diagnostics
        );
        // `prepare` validates every resolved BodyOp body. Legacy region
        // cavities no longer exist on `PreparedCaseRegion`; cuts are read from
        // ops, so there is no separate projection left to assert.
        boardstudio_core_kernel::case::prepare(&assembly.case)
            .unwrap_or_else(|err| panic!("{label}: case::prepare failed: {err}"));
    }
}

/// Enabling the Case battery auto-places a clear envelope on every demo and
/// regenerates enclosure bodies with a floor deep enough for the cell.
#[test]
fn demo_battery_toggle_regenerates_a_deeper_case() {
    use boardstudio_core_mechanical_compilers::mechanical::inputs::{
        effective_document_with_contours, effective_inputs,
    };
    use boardstudio_model::model::Severity;
    let target = MechanicalTarget::Board {
        board_id: "demo-board".into(),
    };
    for demo in DEMO_PROJECTS {
        let name = demo.name;
        let mut builder =
            DemoBuilder::open(demo.document().expect("build demo")).expect("open demo");
        let accepted = CoreEngine::new()
            .open(demo.document().expect("build demo"))
            .expect("reopen demo")
            .scene
            .board_contours;
        let case = |doc: &ProjectDoc| {
            let (effective, contours) =
                effective_document_with_contours(doc, &target, &accepted).expect("effective");
            CoreEngine::resolve_mechanical(&effective, &contours)
        };
        let floor = |assembly: &boardstudio_model::model::MechanicalAssembly| {
            assembly
                .stack
                .iter()
                .map(|layer| layer.z)
                .fold(f64::INFINITY, f64::min)
        };
        let before = case(&demo.document().expect("build demo"));
        let (doc, _) = builder
            .commit(EditOperation::ApplyMechanicalEdit {
                edit: Box::new(MechanicalEdit {
                    target: target.clone(),
                    change: MechanicalChange::Battery(BatteryChange::SetEnabled(true)),
                    mounting_hole: None,
                }),
            })
            .expect("enable battery");
        let battery = effective_inputs(&doc, &accepted, &target)
            .expect("inputs")
            .configuration
            .battery
            .expect("battery envelope");
        let after = case(&doc);
        let errors: Vec<_> = after
            .diagnostics
            .iter()
            .filter(|finding| finding.severity == Severity::Error)
            .collect();
        assert!(
            errors.is_empty() && !after.generation_blocked,
            "{name} battery {battery:?} must resolve cleanly: {errors:?}"
        );
        assert!(
            after.case.bodies.iter().any(|entry| entry.body.id != "pcb"),
            "{name} must regenerate enclosure bodies"
        );
        assert!(
            floor(&after) < floor(&before),
            "{name} floor must drop for the battery: {} -> {}",
            floor(&before),
            floor(&after)
        );
    }
}

/// Every battery preset either resolves cleanly on each demo or fails only with
/// battery findings, in which case Auto-place explains that nothing fits.
///
/// Recorded outcomes (`--nocapture` prints them): Studio 60 fits every preset;
/// Split 42 and Macro 12 fit all presets except `YDL546280` (62 × 80 mm),
/// stacking wider cells beneath hotswap sockets / switch pins and deepening the
/// case cavity accordingly.
fn assert_demo_battery_presets_fit_or_explain_filtered(
    demo_name: &str,
    mut include: impl FnMut(usize) -> bool,
) {
    use boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document_with_contours;
    use boardstudio_model::model::{BATTERY_PRESETS, Severity};
    let demo = DEMO_PROJECTS
        .iter()
        .find(|d| d.name == demo_name)
        .unwrap_or_else(|| panic!("unknown demo project {demo_name}"));
    let target = MechanicalTarget::Board {
        board_id: "demo-board".into(),
    };
    let change = |change: MechanicalChange| EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: target.clone(),
            change,
            mounting_hole: None,
        }),
    };
    let name = demo.name;
    let doc_base = demo.document().expect("build demo");
    let accepted = CoreEngine::new()
        .open(doc_base.clone())
        .expect("reopen demo")
        .scene
        .board_contours;
    for (index, preset) in BATTERY_PRESETS.iter().enumerate() {
        if !include(index) {
            continue;
        }
        let mut builder = DemoBuilder::open(doc_base.clone()).expect("open demo");
        builder
            .commit(change(MechanicalChange::Battery(
                BatteryChange::SetEnabled(true),
            )))
            .expect("enable battery");
        let (doc, _) = builder
            .commit(change(MechanicalChange::Battery(BatteryChange::SetPreset(
                Some(preset.id.into()),
            ))))
            .expect("a preset is always selectable");
        let (effective, contours) =
            effective_document_with_contours(&doc, &target, &accepted).expect("effective");
        let assembly = CoreEngine::resolve_mechanical(&effective, &contours);
        let errors: Vec<String> = assembly
            .diagnostics
            .into_iter()
            .filter(|finding| finding.severity == Severity::Error)
            .map(|finding| finding.id)
            .collect();
        if errors.is_empty() {
            assert!(
                assembly.battery.is_some(),
                "{name} {} must publish resolved battery geometry for 3D rendering",
                preset.id
            );
            println!("{name} {}: fits", preset.id);
            continue;
        }
        println!("{name} {}: {errors:?}", preset.id);
        assert!(
            errors.iter().all(|id| id.contains("battery")),
            "{name} {} reports non-battery errors: {errors:?}",
            preset.id
        );
        let refused = builder
            .commit(change(MechanicalChange::Battery(BatteryChange::AutoPlace)))
            .expect_err("auto-place must explain a misfit");
        assert!(
            format!("{refused:?}").contains("No clear underside fits"),
            "{name} {}: {refused:?}",
            preset.id
        );
    }
}

fn assert_demo_battery_presets_fit_or_explain(demo_name: &str) {
    assert_demo_battery_presets_fit_or_explain_filtered(demo_name, |_| true);
}

const SPLIT42_BATTERY_PRESET_SHARDS: usize = 3;

#[test]
fn demo_battery_presets_fit_or_explain_split42_part1() {
    assert_demo_battery_presets_fit_or_explain_filtered("Split 42", |index| {
        index % SPLIT42_BATTERY_PRESET_SHARDS == 0
    });
}

#[test]
fn demo_battery_presets_fit_or_explain_split42_part2() {
    assert_demo_battery_presets_fit_or_explain_filtered("Split 42", |index| {
        index % SPLIT42_BATTERY_PRESET_SHARDS == 1
    });
}

#[test]
fn demo_battery_presets_fit_or_explain_split42_part3() {
    assert_demo_battery_presets_fit_or_explain_filtered("Split 42", |index| {
        index % SPLIT42_BATTERY_PRESET_SHARDS == 2
    });
}

#[test]
fn demo_battery_presets_fit_or_explain_studio60() {
    assert_demo_battery_presets_fit_or_explain("Studio 60");
}

#[test]
fn demo_battery_presets_fit_or_explain_macro12() {
    assert_demo_battery_presets_fit_or_explain("Macro 12");
}

#[test]
fn demo_battery_presets_fit_or_explain_covers_all_demos() {
    let actual: Vec<&str> = DEMO_PROJECTS.iter().map(|demo| demo.name).collect();
    assert_eq!(
        actual,
        ["Split 42", "Studio 60", "Macro 12"],
        "every DEMO_PROJECTS entry must have a dedicated battery preset test"
    );
    let covered: Vec<usize> = (0..boardstudio_model::model::BATTERY_PRESETS.len())
        .filter(|index| {
            (0..SPLIT42_BATTERY_PRESET_SHARDS)
                .any(|shard| index % SPLIT42_BATTERY_PRESET_SHARDS == shard)
        })
        .collect();
    assert_eq!(
        covered,
        (0..boardstudio_model::model::BATTERY_PRESETS.len()).collect::<Vec<_>>(),
        "Split 42 battery preset shards must cover every BATTERY_PRESETS entry exactly once"
    );
}

#[test]
fn split42_wide_battery_deepens_case_below_hotswap_and_cnc_avoids_cascade_web_error() {
    use boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document_with_contours;
    use boardstudio_model::model::{ManufacturingProcessProfile, Severity};
    let target = MechanicalTarget::Board {
        board_id: "demo-board".into(),
    };
    let change = |change: MechanicalChange| EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: target.clone(),
            change,
            mounting_hole: None,
        }),
    };
    let doc = split42("Split 42");
    let accepted = CoreEngine::new()
        .open(doc.clone())
        .expect("open Split 42")
        .scene
        .board_contours;
    let floor = |assembly: &boardstudio_model::model::MechanicalAssembly| {
        assembly
            .stack
            .iter()
            .map(|layer| layer.z)
            .fold(f64::INFINITY, f64::min)
    };
    let mut builder = DemoBuilder::open(doc).expect("open Split 42");
    builder
        .commit(change(MechanicalChange::Battery(
            BatteryChange::SetEnabled(true),
        )))
        .expect("enable battery");
    let (thin_doc, _) = builder
        .commit(change(MechanicalChange::Battery(BatteryChange::SetPreset(
            Some("301230".into()),
        ))))
        .expect("301230");
    let (thin_eff, contours) =
        effective_document_with_contours(&thin_doc, &target, &accepted).expect("effective");
    let thin = CoreEngine::resolve_mechanical(&thin_eff, &contours);
    assert!(!thin.generation_blocked, "{:?}", thin.diagnostics);
    assert!(thin.battery.is_some());

    // 503450 (5.0 x 34 x 50 mm) is wider than the MCU bay, so it stacks below
    // the Kailh hotswap sockets inside a split half and drops the case floor.
    let (wide_doc, _) = builder
        .commit(change(MechanicalChange::Battery(BatteryChange::SetPreset(
            Some("503450".into()),
        ))))
        .expect("503450");
    let (wide_eff, contours) =
        effective_document_with_contours(&wide_doc, &target, &accepted).expect("effective");
    let wide = CoreEngine::resolve_mechanical(&wide_eff, &contours);
    assert!(!wide.generation_blocked, "{:?}", wide.diagnostics);
    assert!(wide.battery.is_some());
    assert!(
        floor(&wide) < floor(&thin),
        "503450 below hotswap sockets must drop the floor below 301230: {} vs {}",
        floor(&wide),
        floor(&thin)
    );

    // Oversized YDL546280 under CNC metal must report only battery containment
    // errors, never a spurious cascade `dfm:web:bottom` on an un-fitted port.
    builder
        .commit(change(MechanicalChange::Process(
            ProcessChange::SetPreset {
                part_id: "bottom".into(),
                profile: ManufacturingProcessProfile::JlcCncMetal,
            },
        )))
        .expect("cnc preset");
    let (oversized_doc, _) = builder
        .commit(change(MechanicalChange::Battery(BatteryChange::SetPreset(
            Some("YDL546280".into()),
        ))))
        .expect("YDL546280");
    let (ov_eff, contours) =
        effective_document_with_contours(&oversized_doc, &target, &accepted).expect("effective");
    let ov = CoreEngine::resolve_mechanical(&ov_eff, &contours);
    let errors: Vec<String> = ov
        .diagnostics
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .map(|f| f.id.clone())
        .collect();
    assert!(!errors.is_empty());
    assert!(
        errors.iter().all(|id| id.contains("battery")),
        "oversized CNC battery must not emit spurious cascade DFM errors: {errors:?}"
    );
}

#[test]
fn worker_board_packets_round_trip_the_two_case_demos() {
    use boardstudio_application::{AcceptedSnapshot, Scope, SessionEpoch, SnapshotToken};
    use boardstudio_board_mesh::{
        BoardContourInput, BoardGeometryInput, BoardSurfaceInput, board_input_fingerprint,
        build_board_local_geometry, decode_board_local_geometry,
    };
    use boardstudio_model::model::{Contour, PcbPreview};
    use boardstudio_web_runtime::{
        case_preview::capture_native_preview, model_delivery::BoardPreviewRequest,
    };
    use boardstudio_web_worker_host::accepted_mechanical::{
        MechanicalWorkerFrame, decode_preview_metadata, resolve_test_frame,
    };
    use std::{borrow::Cow, sync::Arc};

    let xy = |points: &[Vec2]| {
        points
            .iter()
            .map(|p| [p.x as f32, p.y as f32])
            .collect::<Vec<_>>()
    };
    for name in ["Split 42", "Studio 60"] {
        let opened = CoreEngine::new().open(build_demo(name)).unwrap();
        let accepted = AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(1),
            document: Arc::new(opened.document),
            scene: Arc::new(opened.scene),
        };
        let scope = Scope {
            session_epoch: accepted.session_epoch,
            scope_epoch: 0,
            document_id: accepted.document.id.clone(),
            board_id: accepted.document.boards[0].id.clone(),
            instance_id: None,
        };
        let captured = capture_native_preview(&accepted, &scope, 1, name.into()).unwrap();
        let BoardPreviewRequest::Authored(request) = captured.request else {
            panic!("{name} should use the authored Case preview");
        };
        let frame = MechanicalWorkerFrame::PreviewPcbWithBoard {
            request: Cow::Borrowed(&request),
            key: name.into(),
        };
        let mut first = None;
        let binary = resolve_test_frame(&serde_json::to_vec(&frame).unwrap(), |preview| {
            first = Some(decode_preview_metadata(&preview).unwrap());
            Ok(())
        })
        .unwrap();
        let preview: PcbPreview = boardstudio_core::artifact::preview_pcb(*request).unwrap();
        let metadata = first.unwrap();
        assert_eq!(
            metadata,
            PcbPreview {
                surfaces: Vec::new(),
                ..preview.clone()
            },
            "{name} metadata"
        );

        let contour_points = captured
            .contours
            .iter()
            .map(|contour: &Contour| xy(&contour.points))
            .collect::<Vec<_>>();
        let contours = captured
            .contours
            .iter()
            .zip(&contour_points)
            .map(|(contour, points)| BoardContourInput {
                hole: contour.hole,
                points,
            })
            .collect::<Vec<_>>();
        let surface_points = preview
            .surfaces
            .iter()
            .map(|surface| xy(&surface.points))
            .collect::<Vec<_>>();
        let surfaces = preview
            .surfaces
            .iter()
            .zip(&surface_points)
            .map(|(surface, points)| BoardSurfaceInput {
                layer: &surface.layer,
                points,
                width: surface.width as f32,
                filled: surface.filled,
                text: &surface.text,
                rotation: surface.rotation as f32,
                text_size: surface.text_size as f32,
            })
            .collect::<Vec<_>>();
        let holes = preview
            .holes
            .iter()
            .map(|hole| xy(hole))
            .collect::<Vec<_>>();
        let input = BoardGeometryInput {
            thickness: preview.thickness as f32,
            contours: &contours,
            surfaces: &surfaces,
            holes: &holes,
        };
        let expected = build_board_local_geometry(&input, "pcb", "dark").unwrap();
        assert!(
            !expected.print_layers.is_empty(),
            "{name} should cover print meshes"
        );
        if name == "Split 42" {
            assert!(
                !expected.holes.is_empty(),
                "Split 42 covers retained drills"
            );
        }
        let (key, geometry) = decode_board_local_geometry(&binary).unwrap();
        assert_eq!(key.key, name);
        assert_eq!(
            key.fingerprint,
            board_input_fingerprint(&input, "pcb", "dark")
        );
        assert_eq!(geometry, expected, "{name} local geometry");
    }
}

/// Writes the accepted-mechanical resolver inputs for the Case demos to
/// `$BOARDSTUDIO_MECH_BENCH_DIR/{split-42,studio-60,macro-12}.json` so the native
/// `boardstudio-core-mechanical` finalize-stage bench can replay them without
/// building the web crates in release.
#[test]
#[ignore = "manual fixture export for the native mechanical finalize bench"]
fn export_case_demo_mechanical_bench_inputs() {
    let dir = std::env::var("BOARDSTUDIO_MECH_BENCH_DIR").expect("BOARDSTUDIO_MECH_BENCH_DIR");
    for (name, file) in [
        ("Split 42", "split-42"),
        ("Studio 60", "studio-60"),
        ("Macro 12", "macro-12"),
    ] {
        let doc = build_demo(name);
        let (effective, contours) =
            boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document(
                &doc,
                &MechanicalTarget::Board {
                    board_id: doc.boards[0].id.clone(),
                },
            )
            .expect("effective_document");
        // Match the worker: resolve the projected geometry document.
        let document = boardstudio_core::project_document(&effective)
            .geometry()
            .clone();
        let json = serde_json::json!({ "document": document, "contours": contours });
        std::fs::write(
            format!("{dir}/{file}.json"),
            serde_json::to_vec(&json).expect("serialize"),
        )
        .expect("write bench input");
    }
}

#[test]
fn stress_demos_build_through_core_with_valid_outline_mechanical_and_keycaps() {
    use boardstudio_model::model::Severity;
    assert_eq!(
        DEMO_PROJECTS.len(),
        3,
        "default demo catalog stays unchanged"
    );
    for (name, expected_keys) in [("Stress 200", 200), ("Stress 625", 625)] {
        let doc = STRESS_DEMO_PROJECTS
            .iter()
            .find(|d| d.name == name)
            .expect("stress demo")
            .document()
            .unwrap_or_else(|err| panic!("build {name}: {err}"));
        assert_eq!(doc.format_version, CURRENT_VERSION);
        assert_eq!((doc.boards.len(), doc.materials.len()), (1, 1));
        assert!(
            doc.keycaps.is_some(),
            "{name} should include keycaps config"
        );
        let mechanical = doc
            .mechanical
            .as_ref()
            .expect("stress demo mechanical config");
        assert!(
            matches!(
                mechanical.architecture,
                EnclosureArchitecture::Gasket {
                    carrier: boardstudio_model::model::GasketCarrier::Pcb,
                    ..
                }
            ),
            "{name} should configure Floating-PCB gasket: {:?}",
            mechanical.architecture
        );

        let mut engine = CoreEngine::new();
        let opened = engine
            .open(doc.clone())
            .unwrap_or_else(|err| panic!("open {name}: {err}"));
        let outline_errors: Vec<_> = opened
            .scene
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .collect();
        assert!(
            outline_errors.is_empty(),
            "{name} should open with zero outline errors: {outline_errors:?}"
        );
        let contours = &opened.scene.board_contours[0].contours;
        assert_eq!(
            contours.iter().filter(|c| !c.hole).count(),
            1,
            "{name} should form 1 clean outer contour"
        );

        let resolved = boardstudio_core::project_document(&doc);
        let switch_defs = resolved
            .geometry()
            .definitions
            .iter()
            .filter(|def| def.kind == PartKind::Switch)
            .map(|def| def.id.as_str())
            .collect::<BTreeSet<_>>();
        let switch_ids = resolved
            .geometry()
            .parts
            .iter()
            .filter(|part| switch_defs.contains(part.definition_id.as_str()))
            .map(|part| part.id.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(switch_ids.len(), expected_keys);

        let keymap = doc.keymap.as_ref().expect("stress demo keymap");
        assert!(
            boardstudio_model::keymap::validate(keymap).is_ok(),
            "{name} keymap should validate"
        );
        assert_eq!(
            keymap.layers[0]
                .bindings
                .keys()
                .map(String::as_str)
                .collect::<BTreeSet<_>>(),
            switch_ids,
            "{name} base layer should bind all switches"
        );

        let mut keycap_doc = doc.clone();
        keycap_doc
            .keycaps
            .as_mut()
            .expect("stress keycaps")
            .matrices
            .insert(
                "main".into(),
                boardstudio_model::model::KeycapMatrixSettings {
                    profile: Some(boardstudio_model::model::KeycapProfile::Cherry),
                    ..Default::default()
                },
            );
        let keycap_fit = CoreEngine::resolve_keycaps(&keycap_doc, "demo-board", None);
        assert_eq!(
            keycap_fit.specs.len(),
            expected_keys,
            "{name} keycap specs should cover every switch: {:?}",
            keycap_fit.findings
        );

        let (eff_doc, eff_contours) =
            boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document(
                &doc,
                &MechanicalTarget::Board {
                    board_id: "demo-board".into(),
                },
            )
            .unwrap_or_else(|err| panic!("{name} effective_document: {err}"));
        let assembly = CoreEngine::resolve_mechanical(&eff_doc, &eff_contours);
        assert!(
            !assembly.generation_blocked,
            "{name} case generation must not be blocked: {:?}",
            assembly.diagnostics
        );
        let case_errors: Vec<_> = assembly
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert!(
            case_errors.is_empty(),
            "{name} gasket case should resolve with zero errors: {case_errors:?}"
        );
        assert!(
            !assembly.gasket_supports.is_empty(),
            "{name} should resolve editable gasket supports"
        );
        assert!(
            boardstudio_core_kernel::case::prepare(&assembly.case).is_ok(),
            "{name} CaseAssemblyIR must prepare cleanly"
        );
    }
}

#[test]
fn split42_diodes_are_key_assemblies_that_follow_moves_and_swap_cleanly() {
    let mut doc = split42("Split 42");
    assert!(
        !doc.parts.iter().any(|p| p.id.starts_with("diode-left-")),
        "Split 42 diodes must live on key assemblies rather than unanchored standalone parts"
    );

    let mut diode_refs: Vec<String> = doc
        .parts
        .iter()
        .filter(|p| p.id.ends_with("/diode"))
        .map(|p| p.reference.clone())
        .collect();
    diode_refs.sort();
    let mut expected_diode_refs: Vec<String> = (1..=21).map(|i| format!("D{i}")).collect();
    expected_diode_refs.sort();
    assert_eq!(
        diode_refs, expected_diode_refs,
        "Split 42 companion diodes should keep D1..D21 references"
    );

    let mut alt_diode = doc
        .definitions
        .iter()
        .find(|d| d.id == "generator:ceoloide/diode_tht_sod123")
        .expect("Split 42 diode definition")
        .clone();
    alt_diode.id = "custom-smd-diode".into();
    alt_diode.name = "Custom SMD Diode".into();
    doc.definitions.push(alt_diode);

    let mut engine = CoreEngine::new();
    let opened = engine.open(doc).expect("open Split 42");
    let rev = opened.document.revision;

    let key_id = member_id("left-main", 1, 2);
    let diode_id = format!("{key_id}/diode");
    let thumb_id = member_id("left-thumb", 0, 0);
    let thumb_diode_id = format!("{thumb_id}/diode");
    let part_pose = |doc: &ProjectDoc, id: &str| {
        doc.parts
            .iter()
            .find(|p| p.id == id)
            .unwrap_or_else(|| panic!("missing part {id}"))
            .pose
    };

    let main_key_before = part_pose(&opened.document, &key_id);
    let main_diode_before = part_pose(&opened.document, &diode_id);
    let thumb_key_before = part_pose(&opened.document, &thumb_id);
    let thumb_diode_before = part_pose(&opened.document, &thumb_diode_id);

    // Move one main key and one rotated thumb key via MoveParts (canvas drag / nudge route).
    let moved = engine
        .commit_edit(EditCommand {
            base_revision: rev,
            transaction_id: "move-keys-check-diodes".into(),
            phase: EditPhase::Commit,
            target_ids: vec![key_id.clone(), thumb_id.clone()],
            operation: EditOperation::MoveParts {
                positions: vec![
                    boardstudio_model::model::Position {
                        id: key_id.clone(),
                        at: Vec2 {
                            x: main_key_before.at.x + 4.0,
                            y: main_key_before.at.y - 3.5,
                        },
                    },
                    boardstudio_model::model::Position {
                        id: thumb_id.clone(),
                        at: Vec2 {
                            x: thumb_key_before.at.x - 2.5,
                            y: thumb_key_before.at.y + 1.5,
                        },
                    },
                ],
            },
        })
        .expect("move keys")
        .document;

    let main_diode_after = part_pose(&moved, &diode_id);
    assert!(
        (main_diode_after.at.x - (main_diode_before.at.x + 4.0)).abs() < 1e-6
            && (main_diode_after.at.y - (main_diode_before.at.y - 3.5)).abs() < 1e-6,
        "main key diode must follow key move: before={main_diode_before:?}, after={main_diode_after:?}"
    );
    let thumb_diode_after = part_pose(&moved, &thumb_diode_id);
    assert!(
        (thumb_diode_after.at.x - (thumb_diode_before.at.x - 2.5)).abs() < 1e-6
            && (thumb_diode_after.at.y - (thumb_diode_before.at.y + 1.5)).abs() < 1e-6,
        "thumb key diode must follow key move: before={thumb_diode_before:?}, after={thumb_diode_after:?}"
    );

    // Mirrored right-half switch and diode follow symmetrically.
    let eff = boardstudio_application::resolved_document(&moved);
    let pair = &moved.mirrored_pairs[0];
    let right_key_id = mirrored_part_id(&moved, pair, &key_id);
    let right_diode_id = mirrored_part_id(&moved, pair, &diode_id);
    let right_key_pose = part_pose(eff.as_ref(), &right_key_id);
    let right_diode_pose = part_pose(eff.as_ref(), &right_diode_id);
    assert!(
        (right_key_pose.at.x + main_key_before.at.x + 4.0).abs() < 1e-6
            && (right_diode_pose.at.x + main_diode_after.at.x).abs() < 1e-6
            && (right_diode_pose.at.y - main_diode_after.at.y).abs() < 1e-6,
        "mirrored right-half diode must track mirrored key: key={right_key_pose:?}, diode={right_diode_pose:?}"
    );

    // Rotate the key and swap out its diode assembly definition in one cell update.
    let mut main_matrix = moved
        .matrices
        .iter()
        .find(|m| m.id == "left-main")
        .expect("left-main matrix")
        .clone();
    let cell = main_matrix
        .cells
        .iter_mut()
        .find(|c| c.row == 1 && c.column == 2)
        .expect("left-main r1c2 cell");
    cell.rotation = Some(15.0);
    cell.assemblies[0].definition_id = "custom-smd-diode".into();
    let swapped = engine
        .commit_edit(EditCommand {
            base_revision: moved.revision,
            transaction_id: "rotate-key-and-swap-diode".into(),
            phase: EditPhase::Commit,
            target_ids: vec![main_matrix.id.clone()],
            operation: EditOperation::SetMatrix {
                matrix: main_matrix,
                definitions: None,
            },
        })
        .expect("rotate key and swap diode assembly")
        .document;

    let key_rotated = part_pose(&swapped, &key_id);
    let diode_swapped = swapped
        .parts
        .iter()
        .find(|p| p.id == diode_id)
        .expect("swapped diode part");
    assert_eq!(diode_swapped.definition_id, "custom-smd-diode");
    let rad = key_rotated.rotation.to_radians();
    let expected_x = key_rotated.at.x + 6.5 * rad.sin();
    let expected_y = key_rotated.at.y - 6.5 * rad.cos();
    assert!(
        (diode_swapped.pose.at.x - expected_x).abs() < 1e-6
            && (diode_swapped.pose.at.y - expected_y).abs() < 1e-6
            && (diode_swapped.pose.rotation - key_rotated.rotation).abs() < 1e-6,
        "swapped diode must stay anchored in key's rotated frame: got={:?}, expected=({expected_x}, {expected_y}, {})",
        diode_swapped.pose,
        key_rotated.rotation
    );

    let eff_swapped = boardstudio_application::resolved_document(&swapped);
    let mirrored_diode = eff_swapped
        .parts
        .iter()
        .find(|p| p.id == right_diode_id)
        .expect("mirrored swapped diode");
    assert_eq!(
        mirrored_diode.definition_id, "custom-smd-diode",
        "mirrored right-half diode should reflect swapped assembly definition"
    );
}

#[test]
fn demo_projects_resolve_top_and_bottom_perimeter_chamfers_cleanly() {
    use boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document_with_contours;
    use boardstudio_model::model::{BodyOp, ExteriorProfileSpec, FeatureSemantic};

    for name in ["Split 42", "Studio 60", "Macro 12"] {
        let doc_base = build_demo(name);
        let accepted = CoreEngine::new()
            .open(doc_base.clone())
            .expect("open demo")
            .scene
            .board_contours;
        let target = MechanicalTarget::Board {
            board_id: doc_base.boards[0].id.clone(),
        };
        let mut builder = DemoBuilder::open(doc_base).expect("open builder");
        let (doc, _) = builder
            .commit(EditOperation::ApplyMechanicalEdit {
                edit: Box::new(MechanicalEdit {
                    target: target.clone(),
                    change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                        top_chamfer_mm: 1.0,
                        bottom_chamfer_mm: 1.0,
                        ..ExteriorProfileSpec::default()
                    }),
                    mounting_hole: None,
                }),
            })
            .expect("apply top/bottom chamfers");

        let (effective, contours) =
            effective_document_with_contours(&doc, &target, &accepted).expect("effective contours");
        let assembly = CoreEngine::resolve_mechanical(&effective, &contours);
        assert!(
            !assembly.generation_blocked,
            "{name} blocked with top/bottom chamfers: {:?}",
            assembly.diagnostics
        );
        let prepared = boardstudio_core_kernel::case::prepare(&assembly.case)
            .unwrap_or_else(|error| panic!("{name} failed case preparation: {error}"));
        assert!(!prepared.bodies.is_empty());

        let top_chamfers: Vec<_> = assembly
            .case
            .bodies
            .iter()
            .flat_map(|body| &body.body.ops)
            .filter_map(|op| match op {
                BodyOp::PerimeterChamfer {
                    top: true,
                    target_normal,
                    semantic: Some(FeatureSemantic::ExteriorChamfer),
                    ..
                } => Some(*target_normal),
                _ => None,
            })
            .collect();
        let bottom_chamfers: Vec<_> = assembly
            .case
            .bodies
            .iter()
            .flat_map(|body| &body.body.ops)
            .filter_map(|op| match op {
                BodyOp::PerimeterChamfer {
                    top: false,
                    target_normal,
                    semantic: Some(FeatureSemantic::ExteriorChamfer),
                    ..
                } => Some(*target_normal),
                _ => None,
            })
            .collect();
        assert!(
            !top_chamfers.is_empty(),
            "{name} missing top PerimeterChamfer"
        );
        assert!(
            !bottom_chamfers.is_empty(),
            "{name} missing bottom PerimeterChamfer"
        );
        assert!(
            top_chamfers.iter().all(Option::is_none),
            "{name} top chamfer on flat board must have target_normal: None: {top_chamfers:?}"
        );
        assert!(
            bottom_chamfers.iter().all(Option::is_none),
            "{name} bottom chamfer on flat board must have target_normal: None: {bottom_chamfers:?}"
        );
    }

    // Wedged demo board emits target_normal on the sloped bottom chamfer while keeping top None.
    let doc_base = build_demo("Studio 60");
    let accepted = CoreEngine::new()
        .open(doc_base.clone())
        .expect("open demo")
        .scene
        .board_contours;
    let target = MechanicalTarget::Board {
        board_id: doc_base.boards[0].id.clone(),
    };
    let mut builder = DemoBuilder::open(doc_base).expect("open builder");
    let (doc, _) = builder
        .commit(EditOperation::ApplyMechanicalEdit {
            edit: Box::new(MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                    typing_angle_deg: 6.0,
                    top_chamfer_mm: 1.0,
                    bottom_chamfer_mm: 1.0,
                    ..ExteriorProfileSpec::default()
                }),
                mounting_hole: None,
            }),
        })
        .expect("apply wedged chamfers");
    let (effective, contours) =
        effective_document_with_contours(&doc, &target, &accepted).expect("effective contours");
    let assembly = CoreEngine::resolve_mechanical(&effective, &contours);
    assert!(
        !assembly.generation_blocked,
        "Studio 60 blocked with wedged chamfers: {:?}",
        assembly.diagnostics
    );
    let top_chamfer_normal = assembly
        .case
        .bodies
        .iter()
        .flat_map(|body| &body.body.ops)
        .find_map(|op| match op {
            BodyOp::PerimeterChamfer {
                top: true,
                target_normal,
                semantic: Some(FeatureSemantic::ExteriorChamfer),
                ..
            } => Some(*target_normal),
            _ => None,
        })
        .expect("Studio 60 wedged top PerimeterChamfer");
    let bottom_chamfer_normal = assembly
        .case
        .bodies
        .iter()
        .flat_map(|body| &body.body.ops)
        .find_map(|op| match op {
            BodyOp::PerimeterChamfer {
                top: false,
                target_normal,
                semantic: Some(FeatureSemantic::ExteriorChamfer),
                ..
            } => Some(*target_normal),
            _ => None,
        })
        .expect("Studio 60 wedged bottom PerimeterChamfer");
    assert!(top_chamfer_normal.is_none());
    assert!(bottom_chamfer_normal.is_some());
}

#[test]
fn split42_pcb_gasket_kicad_export_carries_eight_tab_footprints() {
    use boardstudio_model::model::{ExportTarget, PrepareExportRequest};
    use std::collections::BTreeMap;

    let mut engine = CoreEngine::new();
    let doc = split42("Split 42");
    engine.open(doc).expect("open Split 42");
    let updated = engine
        .commit_edit(EditCommand {
            base_revision: 0,
            transaction_id: "preset-pcb-gasket".into(),
            target_ids: Vec::new(),
            phase: EditPhase::Commit,
            operation: EditOperation::ApplyMechanicalEdit {
                edit: Box::new(MechanicalEdit {
                    target: MechanicalTarget::Board {
                        board_id: "demo-board".into(),
                    },
                    change: MechanicalChange::SetArchitecture(
                        EnclosureArchitecture::floating_pcb_gasket_default(),
                    ),
                    mounting_hole: None,
                }),
            },
        })
        .expect("pcb gasket commits");
    // Four canonical source tabs, eight across the mirror projection.
    let canonical = updated
        .document
        .parts
        .iter()
        .filter(|part| part.id.starts_with("gasket-tab/"))
        .count();
    assert_eq!(canonical, 4);
    let projected = boardstudio_core::project_document(&updated.document);
    let projected_tabs = projected
        .geometry()
        .parts
        .iter()
        .filter(|part| part.id.starts_with("gasket-tab/") || part.id.contains("/part/gasket-tab/"))
        .count();
    assert_eq!(projected_tabs, 8);
    // The KiCad board carries one footprint per tab; like every read-only
    // consumer the export runs on the projected document.
    let export_doc = projected.geometry().clone();
    let contours = updated
        .scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == "demo-board")
        .map(|entry| entry.contours.clone())
        .unwrap_or_default();
    let plan = boardstudio_core::artifact::kicad::prepare_export(PrepareExportRequest {
        snapshot_token: "test".into(),
        expected_revision: export_doc.revision,
        document: export_doc.clone(),
        target: ExportTarget::Board {
            board_id: "demo-board".into(),
        },
        contours: contours.clone(),
        model_paths: BTreeMap::new(),
    })
    .expect("kicad plan");
    let planned_tabs = plan
        .jobs
        .iter()
        .filter(|job| job.part.reference.starts_with("GT"))
        .count();
    assert_eq!(planned_tabs, 8, "the export plan carries eight tab jobs");
    // 3D model files are irrelevant here; stub each missing model path the
    // renderer reports until the export succeeds.
    let mut model_paths = BTreeMap::new();
    let exported = loop {
        match boardstudio_core::artifact::export_pcb(PrepareExportRequest {
            snapshot_token: "test".into(),
            expected_revision: export_doc.revision,
            document: export_doc.clone(),
            target: ExportTarget::Board {
                board_id: "demo-board".into(),
            },
            contours: contours.clone(),
            model_paths: model_paths.clone(),
        }) {
            Ok(exported) => break exported,
            Err(error) => {
                let missing = error
                    .message
                    .rsplit_once(": ")
                    .map(|(_, path)| path.to_owned())
                    .expect("model path in message");
                assert!(model_paths.len() < 50, "too many missing models: {missing}");
                assert!(
                    model_paths
                        .insert(missing, "models/test-dummy.stp".into())
                        .is_none(),
                    "export keeps failing: {}",
                    error.message
                );
            }
        }
    };
    let board_file = exported
        .files
        .iter()
        .find(|file| file.filename.ends_with(".kicad_pcb"))
        .expect("board file");
    let gt_refs = board_file
        .content
        .matches("(property \"Reference\" \"GT")
        .count();
    assert_eq!(gt_refs, 8, "eight GT footprints in the export");
}

#[test]
fn split42_sloped_battery_auto_place_and_follow_toggle_keep_case_unblocked_with_cutouts() {
    use boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document_with_contours;
    use boardstudio_model::model::{ExteriorProfileSpec, Severity, TrayProfile};

    let target = MechanicalTarget::Board {
        board_id: "demo-board".into(),
    };
    let change = |change: MechanicalChange| EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: target.clone(),
            change,
            mounting_hole: None,
        }),
    };
    for (label, typing, tenting, follow, make_tray) in [
        ("gasket-flat", 0.0, 0.0, false, false),
        ("tray-typing6-sloped", 6.0, 0.0, true, true),
        ("tray-tenting10-sloped", 0.0, 10.0, true, true),
        ("gasket-typing6-sloped", 6.0, 0.0, true, false),
    ] {
        let doc = split42("Split 42");
        let accepted = CoreEngine::new()
            .open(doc.clone())
            .expect("open")
            .scene
            .board_contours;
        let mut builder = DemoBuilder::open(doc).expect("open");
        if make_tray {
            builder
                .commit(change(MechanicalChange::SetArchitecture(
                    boardstudio_model::model::EnclosureArchitecture::Tray {
                        profile: TrayProfile::default(),
                        rim_height_mm: None,
                    },
                )))
                .expect("tray");
        }
        if typing > 0.0 || tenting != 0.0 {
            builder
                .commit(change(MechanicalChange::SetExteriorProfile(
                    ExteriorProfileSpec {
                        typing_angle_deg: typing,
                        tenting_angle_deg: tenting,
                        ..ExteriorProfileSpec::default()
                    },
                )))
                .expect("tilt");
        }
        builder
            .commit(change(MechanicalChange::Battery(
                BatteryChange::SetEnabled(true),
            )))
            .expect("enable battery");
        if follow {
            let (nudged_doc, _) = builder
                .commit(change(MechanicalChange::Battery(
                    BatteryChange::SetFollowUnderside(true),
                )))
                .expect("enable follow_underside");
            let (eff, contours) =
                effective_document_with_contours(&nudged_doc, &target, &accepted).expect("eff");
            let after_toggle = CoreEngine::resolve_mechanical(&eff, &contours);
            assert!(
                !after_toggle.generation_blocked,
                "[{label}] enabling follow_underside must not self-block: {:?}",
                after_toggle.diagnostics
            );
        }
        let (final_doc, _) = builder
            .commit(change(MechanicalChange::Battery(BatteryChange::AutoPlace)))
            .expect("auto-place must succeed");
        let (eff, contours) =
            effective_document_with_contours(&final_doc, &target, &accepted).expect("eff");
        let assembly = CoreEngine::resolve_mechanical(&eff, &contours);
        let errors: Vec<_> = assembly
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert!(
            !assembly.generation_blocked && errors.is_empty(),
            "[{label}] auto-placed sloped battery must resolve cleanly: {errors:?}"
        );
        let holes_for = |id: &str| {
            assembly
                .case
                .bodies
                .iter()
                .find(|b| b.body.id == id)
                .map(|b| b.contours.iter().filter(|c| c.hole).count())
        };
        assert_eq!(holes_for("plate"), Some(42), "[{label}] plate cutouts");
        assert_eq!(
            holes_for("plate-foam"),
            Some(42),
            "[{label}] plate-foam cutouts"
        );
        assert!(
            holes_for("bottom-foam").is_some_and(|n| n >= 1),
            "[{label}] bottom-foam battery cutout"
        );
        CoreEngine::prepare_case(&assembly.case).unwrap_or_else(|e| panic!("[{label}] {e}"));
    }
}

/// Progressive corners pick their largest radius tier by edge length alone. Next to
/// the flush USB face of the Split 42 nice!nano that tier (6 mm) used to round into
/// the controller body, leaving a blocking "component body overhangs the outline"
/// error that stopped Case generation. Corner finishing now shrinks such corners.
#[test]
fn split42_rounded_corners_never_cut_into_the_flush_controller_body() {
    for corners in ["progressive", "fillet", "chamfer"] {
        for nudge in [Vec2::default(), Vec2 { x: 3.25, y: 2.08 }] {
            let mut doc = build_demo("Split 42");
            for part in &mut doc.parts {
                if part.id == "mcu-left" {
                    part.pose.at.x += nudge.x;
                    part.pose.at.y += nudge.y;
                }
            }
            for feature in &mut doc.outline {
                if let OutlineFeature::PartEnvelope { settings, .. } = feature {
                    settings.corners = serde_json::from_value(serde_json::json!(corners)).unwrap();
                    settings.size = 2.0;
                }
            }
            let mut engine = CoreEngine::new();
            let opened = engine.open(doc).expect("open Split 42");
            let errors: Vec<_> = opened
                .scene
                .findings
                .iter()
                .filter(|f| f.severity == boardstudio_model::model::Severity::Error)
                .map(|f| f.message.as_str())
                .collect();
            assert!(
                errors.is_empty(),
                "{corners} corners, nudge {nudge:?}: {errors:?}"
            );
        }
    }
}

/// A tweaked Split 42 (controller nudged toward its flush USB edge, progressive
/// corners, rigid top-mount with a keycap blocker) used to be unable to generate
/// a case three ways over: corner finishing rounded into the controller body,
/// 19 mm keycap windows on a 19.05 mm pitch left 0.05 mm webs in the top case,
/// and a USB port landing a film above the parting seam failed the pocket-floor
/// check. All three fixed, the board opens clean and the case generates.
#[test]
fn split42_top_mount_with_blocker_and_rounded_corners_generates_a_case() {
    use boardstudio_model::model::{BlockerSpec, Severity, TwoPieceSpec};
    // Default seam (plate underside), plus a seam 0.1 mm below the stock USB
    // port's underside, which exercises the seam-film port merge end to end.
    for parting_seam_z in [None, Some(1.0)] {
        let mut doc = build_demo("Split 42");
        for part in &mut doc.parts {
            if part.id == "mcu-left" {
                part.pose.at.x += 3.25;
                part.pose.at.y += 2.08;
            }
        }
        for feature in &mut doc.outline {
            if let OutlineFeature::PartEnvelope { settings, .. } = feature {
                settings.corners =
                    serde_json::from_value(serde_json::json!("progressive")).unwrap();
                settings.size = 2.0;
            }
        }
        let mech = doc.mechanical.as_mut().expect("demo mechanical");
        mech.architecture = EnclosureArchitecture::TopMount {
            two_piece: TwoPieceSpec {
                parting_seam_z,
                bezel_top_height: 8.0,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                lip: None,
                blocker: Some(BlockerSpec {
                    gap_mm: 0.5,
                    blocked_regions: Vec::new(),
                }),
                overlap: None,
            },
        };
        let mut engine = CoreEngine::new();
        let opened = engine.open(doc.clone()).expect("open Split 42");
        let pcb_errors: Vec<_> = opened
            .scene
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .map(|f| f.message.as_str())
            .collect();
        assert!(
            pcb_errors.is_empty(),
            "seam {parting_seam_z:?}: PCB errors: {pcb_errors:?}"
        );
        let (eff_doc, eff_contours) =
            boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document(
                &doc,
                &MechanicalTarget::Board {
                    board_id: "demo-board".into(),
                },
            )
            .expect("effective_document");
        let assembly = CoreEngine::resolve_mechanical(&eff_doc, &eff_contours);
        let case_errors: Vec<_> = assembly
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| (d.id.as_str(), d.message.as_str()))
            .collect();
        assert!(
            !assembly.generation_blocked && case_errors.is_empty(),
            "seam {parting_seam_z:?}: case errors: {case_errors:?}"
        );
        CoreEngine::prepare_case(&assembly.case)
            .unwrap_or_else(|e| panic!("seam {parting_seam_z:?}: prepare_case: {e}"));
    }
}

/// Wave 4 integrated socket proof: seating the Split 42 MCU on a Mill-Max 315
/// paired assembly persists through save/reload and raises the shared USB-C
/// datum end to end — the datum-driven corridor cutout along the MCU exit ray
/// shifts by the 2.41 mm standoff while fixed-height cuts, the plate MCU
/// opening, and the error-free resolve hold.
#[test]
fn split42_socketed_mcu_shares_its_seating_datum_with_usb_cutouts() {
    use boardstudio_core_mechanical_compilers::mechanical::change::PartMountingChange;
    use boardstudio_model::model::{McuPinPreset, PcbSocketPreset, Severity, SocketKind};

    let target = MechanicalTarget::Board {
        board_id: "demo-board".into(),
    };
    let change = |change: MechanicalChange| EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: target.clone(),
            change,
            mounting_hole: None,
        }),
    };
    let resolve_all = |doc: &ProjectDoc| {
        let (eff_doc, eff_contours) =
            boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document(
                &doc, &target,
            )
            .expect("effective_document");
        let assembly = CoreEngine::resolve_mechanical(&eff_doc, &eff_contours);
        let prepared = CoreEngine::prepare_case(&assembly.case).expect("prepare_case");
        (assembly, prepared)
    };
    let port_cuts = |prepared: &boardstudio_model::model::PreparedCaseAssemblyIR| {
        prepared
            .bodies
            .iter()
            .flat_map(|entry| tagged_cuts(&entry.body))
            .collect::<Vec<_>>()
    };

    let doc = build_demo("Split 42");
    let (from, out) = mcu_left_usb_ray(&doc);
    let (baseline_assembly, baseline_prepared) = resolve_all(&doc);
    assert!(
        !baseline_assembly.generation_blocked
            && baseline_assembly
                .diagnostics
                .iter()
                .all(|d| d.severity != Severity::Error),
        "baseline Split 42 must resolve cleanly: {:?}",
        baseline_assembly.diagnostics
    );
    let baseline_z = cut_z_along_ray(&port_cuts(&baseline_prepared), from, out, 30.0);
    assert!(
        !baseline_z.is_empty(),
        "baseline Split 42 must cut USB along the mcu-left ray"
    );

    let socket = SocketKind::Assembly {
        pcb: PcbSocketPreset::MillMax315,
        mcu_pin: McuPinPreset::MachinedRoundPin,
    };
    let mut builder = DemoBuilder::open(doc).expect("open");
    let (seated_doc, _) = builder
        .commit(change(MechanicalChange::PartMounting(
            PartMountingChange::SetSocket {
                part_id: "mcu-left".into(),
                socket: Some(socket),
            },
        )))
        .expect("seat mcu-left on Mill-Max 315");
    let seated_part = seated_doc
        .parts
        .iter()
        .find(|part| part.id == "mcu-left")
        .expect("mcu-left");
    assert_eq!(seated_part.socket_kind(), Some(socket));

    let (seated_assembly, seated_prepared) = resolve_all(&seated_doc);
    let seated_errors: Vec<_> = seated_assembly
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert!(
        !seated_assembly.generation_blocked && seated_errors.is_empty(),
        "socketed Split 42 must resolve cleanly: {:?}",
        seated_assembly.diagnostics
    );
    let seated_z = cut_z_along_ray(&port_cuts(&seated_prepared), from, out, 30.0);
    assert_eq!(
        seated_z.len(),
        baseline_z.len(),
        "socketing must move USB cuts, not add or drop them: {baseline_z:?} -> {seated_z:?}"
    );
    // The datum-driven corridor cut rides the 2.41 mm standoff exactly; the
    // fixed-height case cuts stay put.
    assert!(
        (seated_z[0] - baseline_z[0] - 2.41).abs() < 0.05,
        "the corridor USB cut must ride the 2.41 mm seating datum: {baseline_z:?} -> {seated_z:?}"
    );
    for (before, after) in baseline_z.iter().zip(&seated_z).skip(1) {
        assert!(
            (after - before).abs() < 1e-9,
            "fixed-height USB cuts must not move with the socket: {baseline_z:?} -> {seated_z:?}"
        );
    }
    for x in [from.x, -from.x] {
        let at = Vec2 { x, y: from.y };
        assert!(
            !boardstudio_core_kernel::geometry2d::inside_outline(
                at,
                &seated_assembly.plate_contours
            ),
            "socketed Split 42 must keep the MCU plate opening cut at {at:?}"
        );
    }

    // Save/reload preserves the socket and the clean resolve.
    let reloaded: ProjectDoc =
        serde_json::from_value(serde_json::to_value(&seated_doc).expect("serialize"))
            .expect("deserialize");
    let reloaded_part = reloaded
        .parts
        .iter()
        .find(|part| part.id == "mcu-left")
        .expect("mcu-left");
    assert_eq!(reloaded_part.socket_kind(), Some(socket));
    let (reloaded_assembly, _) = resolve_all(&reloaded);
    assert!(
        !reloaded_assembly.generation_blocked
            && reloaded_assembly
                .diagnostics
                .iter()
                .all(|d| d.severity != Severity::Error),
        "reloaded socketed Split 42 must resolve cleanly: {:?}",
        reloaded_assembly.diagnostics
    );
}

/// Wave 4 integrated overlap proof: an overlapping gasket shell on Split 42
/// preserves the interior cavity exactly (plate contours identical to Flush)
/// and expands the exterior bodies. The shroud pushes the demo's deep USB
/// wall past the cable max recess, so the default skirt reports exactly that
/// documented DFM conflict and withholds the unseat-able opening; a tighter
/// skirt clears the limit and cuts USB again.
#[test]
fn split42_overlapping_gasket_shell_preserves_interior_and_cuts_usb() {
    use boardstudio_model::model::{SeamGasketSpec, Severity, ShellOverlapSpec, TwoPieceSpec};

    let target = MechanicalTarget::Board {
        board_id: "demo-board".into(),
    };
    let change = |change: MechanicalChange| EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: target.clone(),
            change,
            mounting_hole: None,
        }),
    };
    let resolve_all = |doc: &ProjectDoc| {
        let (eff_doc, eff_contours) =
            boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document(
                &doc, &target,
            )
            .expect("effective_document");
        let assembly = CoreEngine::resolve_mechanical(&eff_doc, &eff_contours);
        let prepared = CoreEngine::prepare_case(&assembly.case).expect("prepare_case");
        (assembly, prepared)
    };

    let doc = build_demo("Split 42");
    let (from, out) = mcu_left_usb_ray(&doc);
    let (baseline_assembly, baseline_prepared) = resolve_all(&doc);
    let baseline_json = serde_json::to_value(&baseline_prepared).expect("serialize");
    let gasket_with_overlap = |doc: &ProjectDoc, overlap: ShellOverlapSpec| {
        let mut arch = doc
            .mechanical
            .as_ref()
            .expect("demo mechanical")
            .architecture
            .clone();
        match &mut arch {
            EnclosureArchitecture::Gasket { two_piece, .. } => {
                *two_piece = Some(TwoPieceSpec {
                    bezel_top_height: 8.0,
                    bezel_margin: 2.0,
                    bezel_overhang: 2.0,
                    parting_seam_z: None,
                    lip: None,
                    blocker: None,
                    overlap: Some(overlap),
                });
            }
            other => panic!("Split 42 must stay Gasket, got {other:?}"),
        }
        arch
    };
    let overlap = ShellOverlapSpec {
        drop_mm: 4.0,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm: 0.3,
        edge_clearance_mm: 0.5,
        seam_gasket: None,
    };

    let overlap_arch = gasket_with_overlap(&doc, overlap);
    let mut builder = DemoBuilder::open(doc).expect("open");
    let (overlapped_doc, _) = builder
        .commit(change(MechanicalChange::SetArchitecture(overlap_arch)))
        .expect("overlap");
    assert!(
        matches!(
            &overlapped_doc.mechanical.as_ref().expect("mech").architecture,
            EnclosureArchitecture::Gasket {
                two_piece: Some(spec),
                ..
            } if spec.overlap == Some(overlap)
        ),
        "overlap switch must persist the skirt spec"
    );
    let (overlapped_assembly, overlapped_prepared) = resolve_all(&overlapped_doc);
    let overlap_errors: Vec<_> = overlapped_assembly
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert!(
        !overlap_errors.is_empty()
            && overlap_errors
                .iter()
                .all(|d| d.id.starts_with("mechanical:usb-recess-blocked:")),
        "the default skirt must report only the USB-recess DFM conflict: {:?}",
        overlapped_assembly.diagnostics
    );
    assert_eq!(
        overlapped_assembly.plate_contours, baseline_assembly.plate_contours,
        "the overlapping shroud must preserve the interior cavity exactly"
    );
    assert_ne!(
        serde_json::to_value(&overlapped_prepared).expect("serialize"),
        baseline_json,
        "the overlapping shroud must expand the exterior bodies"
    );
    let port_cuts: Vec<TaggedCut> = overlapped_prepared
        .bodies
        .iter()
        .flat_map(|entry| tagged_cuts(&entry.body))
        .collect();
    assert!(
        !has_cut_along_ray(&port_cuts, from, out, 30.0),
        "a recess-blocked opening must be withheld, not cut: {port_cuts:?}"
    );

    // The 0.8 x 1.0 seam gasket groove breaks the demo's 2 mm minimum wall
    // to the interior cavity, so it reports exactly that DFM conflict.
    let sealed_overlap = ShellOverlapSpec {
        seam_gasket: Some(SeamGasketSpec {
            thickness_mm: 0.8,
            width_mm: 1.0,
        }),
        ..overlap
    };
    let sealed_arch = gasket_with_overlap(&overlapped_doc, sealed_overlap);
    let (sealed_doc, _) = builder
        .commit(change(MechanicalChange::SetArchitecture(sealed_arch)))
        .expect("seam gasket");
    let (sealed_assembly, _) = resolve_all(&sealed_doc);
    let sealed_errors: Vec<_> = sealed_assembly
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert!(
        sealed_errors.len() == 1 && sealed_errors[0].id == "mechanical:gasket-layout",
        "the seam gasket must report only the min-wall DFM conflict: {:?}",
        sealed_assembly.diagnostics
    );

    // A tighter skirt pulls the wall back inside the cable max recess.
    let tight_overlap = ShellOverlapSpec {
        drop_mm: 2.0,
        skirt_thickness_mm: 1.0,
        radial_clearance_mm: 0.2,
        edge_clearance_mm: 0.3,
        seam_gasket: None,
    };
    let tight_arch = gasket_with_overlap(&overlapped_doc, tight_overlap);
    let (tight_doc, _) = builder
        .commit(change(MechanicalChange::SetArchitecture(tight_arch)))
        .expect("tight skirt");
    let (tight_assembly, tight_prepared) = resolve_all(&tight_doc);
    assert!(
        !tight_assembly.generation_blocked
            && tight_assembly
                .diagnostics
                .iter()
                .all(|d| d.severity != Severity::Error),
        "a tighter skirt must clear the recess limit: {:?}",
        tight_assembly.diagnostics
    );
    assert_eq!(
        tight_assembly.plate_contours, baseline_assembly.plate_contours,
        "the tighter shroud must preserve the interior cavity exactly"
    );
    let tight_cuts: Vec<TaggedCut> = tight_prepared
        .bodies
        .iter()
        .flat_map(|entry| tagged_cuts(&entry.body))
        .collect();
    assert!(
        has_cut_along_ray(&tight_cuts, from, out, 30.0),
        "the tighter shell must still cut USB along the mcu-left ray"
    );
}

/// Wave 4 integrated Sandwich proof: a thin upper bezel warns with explicit
/// raise guidance while keeping the USB opening (top-edge notch path), and
/// raising the bezel clears the warning with an enclosed USB cutout.
#[test]
fn split42_sandwich_thin_bezels_warn_with_raise_guidance_and_thick_encloses_usb() {
    use boardstudio_model::model::{Severity, StackLayerKind, StackLayerSpec};

    let target = MechanicalTarget::Board {
        board_id: "demo-board".into(),
    };
    let change = |change: MechanicalChange| EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: target.clone(),
            change,
            mounting_hole: None,
        }),
    };
    let resolve_all = |doc: &ProjectDoc| {
        let (eff_doc, eff_contours) =
            boardstudio_core_mechanical_compilers::mechanical::inputs::effective_document(
                &doc, &target,
            )
            .expect("effective_document");
        let assembly = CoreEngine::resolve_mechanical(&eff_doc, &eff_contours);
        let prepared = CoreEngine::prepare_case(&assembly.case).expect("prepare_case");
        (assembly, prepared)
    };
    let layers_with_bezel = |thickness: f64| {
        vec![
            StackLayerSpec {
                id: "bottom".into(),
                name: "Bottom plate".into(),
                kind: StackLayerKind::ClosedPlate,
                thickness: 3.0,
                inset: None,
            },
            StackLayerSpec {
                id: "mid".into(),
                name: "Mid frame".into(),
                kind: StackLayerKind::OpenMidFrame,
                thickness: 8.1,
                inset: None,
            },
            StackLayerSpec {
                id: "plate".into(),
                name: "Switch plate".into(),
                kind: StackLayerKind::SwitchPlate,
                thickness: 1.5,
                inset: None,
            },
            StackLayerSpec {
                id: "bezel".into(),
                name: "Upper bezel".into(),
                kind: StackLayerKind::OpenMidFrame,
                thickness,
                inset: None,
            },
        ]
    };

    let doc = build_demo("Split 42");
    let (from, out) = mcu_left_usb_ray(&doc);
    let mut builder = DemoBuilder::open(doc).expect("open");
    let (thin_doc, _) = builder
        .commit(change(MechanicalChange::SetArchitecture(
            EnclosureArchitecture::Sandwich {
                layers: layers_with_bezel(1.0),
            },
        )))
        .expect("thin bezel");
    let (thin_assembly, thin_prepared) = resolve_all(&thin_doc);
    let headroom: Vec<_> = thin_assembly
        .diagnostics
        .iter()
        .filter(|d| d.id == "mechanical:sandwich-usb-headroom")
        .collect();
    assert!(
        !headroom.is_empty()
            && headroom
                .iter()
                .all(|d| d.severity == Severity::Warning && d.message.contains("bezel")),
        "a thin bezel must warn with bezel raise guidance: {:?}",
        thin_assembly.diagnostics
    );
    assert!(
        thin_assembly
            .diagnostics
            .iter()
            .all(|d| d.severity != Severity::Error),
        "a thin bezel must warn, not error: {:?}",
        thin_assembly.diagnostics
    );
    let thin_cuts: Vec<TaggedCut> = thin_prepared
        .bodies
        .iter()
        .flat_map(|entry| tagged_cuts(&entry.body))
        .collect();
    assert!(
        has_cut_along_ray(&thin_cuts, from, out, 30.0),
        "a thin bezel must keep the USB opening (notch path)"
    );

    let (thick_doc, _) = builder
        .commit(change(MechanicalChange::SetArchitecture(
            EnclosureArchitecture::Sandwich {
                layers: layers_with_bezel(8.0),
            },
        )))
        .expect("thick bezel");
    let (thick_assembly, thick_prepared) = resolve_all(&thick_doc);
    assert!(
        thick_assembly
            .diagnostics
            .iter()
            .all(|d| d.severity != Severity::Error && d.id != "mechanical:sandwich-usb-headroom"),
        "raising the bezel must enclose USB with no headroom warning: {:?}",
        thick_assembly.diagnostics
    );
    let thick_cuts: Vec<TaggedCut> = thick_prepared
        .bodies
        .iter()
        .flat_map(|entry| tagged_cuts(&entry.body))
        .collect();
    assert!(
        has_cut_along_ray(&thick_cuts, from, out, 30.0),
        "a raised bezel must keep the enclosed USB cutout"
    );
}
