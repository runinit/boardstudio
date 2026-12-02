use crate::mechanical::resolve;
use crate::model::*;
use crate::test_support::{configuration, definition, part_at, rectangle, switch_document};

fn base_pcb() -> Vec<Contour> {
    vec![rectangle(0.0, 0.0, 90.0, 40.0)]
}

fn two_piece_spec(lip: Option<AlignmentLipSpec>, blocker: Option<BlockerSpec>) -> TwoPieceSpec {
    TwoPieceSpec {
        bezel_top_height: 8.0,
        bezel_margin: 4.0,
        parting_seam_z: None,
        lip,
        blocker,
    }
}

fn alignment_lip() -> AlignmentLipSpec {
    AlignmentLipSpec {
        width: 0.8,
        height: 1.0,
        radial_clearance: 0.15,
        vertical_clearance: 0.2,
    }
}

fn doc_with(mutate: impl FnOnce(&mut MechanicalConfiguration)) -> (ProjectDoc, Vec<Contour>) {
    let mut doc = switch_document(
        vec![
            part_at("sw1", "mx", 15.0, 20.0),
            part_at("sw2", "mx", 35.0, 20.0),
            part_at("sw3", "mx", 55.0, 20.0),
            part_at("sw4", "mx", 75.0, 20.0),
        ],
        vec![definition("mx", "switch", None)],
    );
    let mut cfg = configuration("board");
    mutate(&mut cfg);
    doc.mechanical = Some(cfg);
    doc.mechanical_auto = true;
    (doc, base_pcb())
}

fn gasket_doc(
    style: GasketStyle,
    carrier: GasketCarrier,
    plate_mode: PlateMode,
    closure: Option<CaseClosureSpec>,
    two_piece: Option<TwoPieceSpec>,
    sheet_middle: bool,
) -> (ProjectDoc, Vec<Contour>) {
    let input: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
    ))
    .unwrap();
    let mut doc: ProjectDoc = serde_json::from_value(input["document"].clone()).unwrap();
    let contours: Vec<Contour> = serde_json::from_value(input["contours"].clone()).unwrap();
    let cfg = doc.mechanical.as_mut().unwrap();
    cfg.architecture = Some(EnclosureArchitecture::Gasket {
        style,
        carrier,
        plate_mode,
        compression: Some(GasketCompressionSpec::poron_default()),
        closure,
        two_piece,
    });
    if sheet_middle {
        cfg.bottom_style = Some(MechanicalBottomStyle::Sheet);
        cfg.middle_frame = Some(true);
    }
    (doc, contours)
}

fn sandwich_layers() -> Vec<StackLayerSpec> {
    vec![
        StackLayerSpec {
            id: "base".into(),
            name: "Base".into(),
            kind: StackLayerKind::ClosedPlate,
            thickness: 3.0,
            inset: None,
        },
        StackLayerSpec {
            id: "mid".into(),
            name: "Mid".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 8.1,
            inset: Some(2.0),
        },
        StackLayerSpec {
            id: "diff".into(),
            name: "Diffuser".into(),
            kind: StackLayerKind::Diffuser,
            thickness: 2.0,
            inset: Some(2.0),
        },
        StackLayerSpec {
            id: "plate".into(),
            name: "Plate".into(),
            kind: StackLayerKind::SwitchPlate,
            thickness: 1.5,
            inset: None,
        },
        StackLayerSpec {
            id: "bezel".into(),
            name: "Bezel".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 3.0,
            inset: Some(2.0),
        },
    ]
}

#[test]
fn inventory_production_bodies_emitting_empty_ops() {
    let scenarios: Vec<(&str, ProjectDoc, Vec<Contour>)> = vec![
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::Tray);
                cfg.tray_profile = Some(TrayProfile::Recessed);
            });
            ("tray-recessed", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::Tray);
                cfg.tray_profile = Some(TrayProfile::LowProfile);
            });
            ("tray-low-profile", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::Tray);
                cfg.bottom_style = Some(MechanicalBottomStyle::Sheet);
                cfg.middle_frame = Some(true);
            });
            ("tray-sheet-middle", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::Tray);
                cfg.integrated_plate_frame = true;
            });
            ("tray-integrated", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::Rigid {
                    integrated_plate_frame: false,
                    bottom_style: Some(MechanicalBottomStyle::Shell),
                    middle_frame: false,
                });
            });
            ("rigid-shell", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::Rigid {
                    integrated_plate_frame: false,
                    bottom_style: Some(MechanicalBottomStyle::Sheet),
                    middle_frame: true,
                });
            });
            ("rigid-sheet-middle", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::Rigid {
                    integrated_plate_frame: true,
                    bottom_style: Some(MechanicalBottomStyle::Sheet),
                    middle_frame: false,
                });
            });
            ("rigid-integrated", d, c)
        },
        {
            let (d, c) = gasket_doc(
                GasketStyle::PoronStrip,
                GasketCarrier::Plate,
                PlateMode::Plated,
                Some(CaseClosureSpec::Screws { hardware_id: None }),
                None,
                false,
            );
            ("gasket-poron-plate", d, c)
        },
        {
            let (d, c) = gasket_doc(
                GasketStyle::GasketSock,
                GasketCarrier::Plate,
                PlateMode::Plated,
                Some(CaseClosureSpec::Screws { hardware_id: None }),
                None,
                false,
            );
            ("gasket-sock-plate", d, c)
        },
        {
            let (d, c) = gasket_doc(
                GasketStyle::Tadpole,
                GasketCarrier::Plate,
                PlateMode::Plated,
                Some(CaseClosureSpec::Screws { hardware_id: None }),
                None,
                false,
            );
            ("gasket-tadpole-plate", d, c)
        },
        {
            let (d, c) = gasket_doc(
                GasketStyle::LeafSpring,
                GasketCarrier::Plate,
                PlateMode::Plated,
                Some(CaseClosureSpec::Screws { hardware_id: None }),
                None,
                false,
            );
            ("gasket-leaf-plate", d, c)
        },
        {
            let (d, c) = gasket_doc(
                GasketStyle::ORing,
                GasketCarrier::Plate,
                PlateMode::Plated,
                Some(CaseClosureSpec::Screws { hardware_id: None }),
                None,
                false,
            );
            ("gasket-oring-plate", d, c)
        },
        {
            let (d, c) = gasket_doc(
                GasketStyle::PoronStrip,
                GasketCarrier::Pcb,
                PlateMode::Plateless,
                Some(CaseClosureSpec::Magnets {
                    diameter_mm: 3.0,
                    depth_mm: 2.1,
                    step_height_mm: 3.0,
                    radial_clearance_mm: 0.15,
                    min_per_half: 4,
                }),
                None,
                false,
            );
            ("gasket-pcb-plateless-magnets", d, c)
        },
        {
            let (d, c) = gasket_doc(
                GasketStyle::PoronStrip,
                GasketCarrier::Plate,
                PlateMode::Plated,
                Some(CaseClosureSpec::Screws { hardware_id: None }),
                Some(two_piece_spec(Some(alignment_lip()), None)),
                false,
            );
            ("gasket-with-lip", d, c)
        },
        {
            let (d, c) = gasket_doc(
                GasketStyle::PoronStrip,
                GasketCarrier::Plate,
                PlateMode::Plated,
                Some(CaseClosureSpec::Screws { hardware_id: None }),
                None,
                true,
            );
            ("gasket-sheet-middle", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::TwoPiece {
                    spec: two_piece_spec(None, None),
                });
            });
            ("two-piece-no-lip", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::TwoPiece {
                    spec: two_piece_spec(Some(alignment_lip()), None),
                });
            });
            ("two-piece-with-lip", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::TopMount {
                    two_piece: two_piece_spec(None, None),
                });
            });
            ("top-mount", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::BottomMount {
                    two_piece: two_piece_spec(None, None),
                });
            });
            ("bottom-mount", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::IntegratedPlate {
                    two_piece: two_piece_spec(None, None),
                });
            });
            ("integrated-plate", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::Sandwich {
                    layers: sandwich_layers(),
                });
            });
            ("sandwich", d, c)
        },
        {
            let (d, c) = doc_with(|cfg| {
                cfg.architecture = Some(EnclosureArchitecture::Tray);
                cfg.attachments = ModularAttachments {
                    weights: vec![WeightBaySpec {
                        id: "w1".into(),
                        name: "Weight".into(),
                        exposed: true,
                        width: 30.0,
                        depth: 15.0,
                        thickness: 1.5,
                        offset: Vec2 { x: 0.0, y: 0.0 },
                    }],
                    badges: vec![
                        BadgeSpec {
                            id: "b1".into(),
                            name: "Bottom Badge".into(),
                            side: AttachmentSide::Bottom,
                            width: 10.0,
                            height: 4.0,
                            thickness: 0.8,
                            offset: Vec2 { x: 10.0, y: 5.0 },
                        },
                        BadgeSpec {
                            id: "b2".into(),
                            name: "Side Badge".into(),
                            side: AttachmentSide::Rear,
                            width: 12.0,
                            height: 4.0,
                            thickness: 1.0,
                            offset: Vec2 { x: 0.0, y: 0.0 },
                        },
                    ],
                    daughterboard: Some(DaughterboardSpec {
                        id: "db1".into(),
                        preset: DaughterboardPreset::UnifiedC3,
                        width: 28.0,
                        depth: 18.0,
                        thickness: 1.6,
                        offset: Vec2 { x: 0.0, y: 0.0 },
                    }),
                    port_inserts: vec![],
                    side_panels: vec![SidePanelSpec {
                        id: "sp1".into(),
                        name: "Left Panel".into(),
                        side: AttachmentSide::Left,
                        thickness: 1.5,
                        inset: 1.0,
                    }],
                };
            });
            ("tray-with-attachments", d, c)
        },
    ];

    let mut empty_ops = Vec::new();
    let mut populated_ops = Vec::new();
    for (scenario, doc, contours) in &scenarios {
        let assembly = resolve(doc, contours);
        assert!(
            !assembly.generation_blocked,
            "scenario {scenario} blocked: {:?}",
            assembly.diagnostics
        );
        for body in &assembly.case.bodies {
            let entry = format!(
                "{scenario} :: {} (role={:?}, kind={:?}, pcb_source={}, ops={})",
                body.body.id,
                body.body.effective_role(),
                body.body.kind,
                body.body.pcb_source.is_some(),
                body.body.ops.len(),
            );
            if body.body.ops.is_empty() {
                empty_ops.push(entry);
            } else {
                populated_ops.push(entry);
            }
        }
    }
    eprintln!("=== POPULATED OPS ({}) ===", populated_ops.len());
    for entry in &populated_ops {
        eprintln!("  {entry}");
    }
    eprintln!("=== EMPTY OPS ({}) ===", empty_ops.len());
    for entry in &empty_ops {
        eprintln!("  {entry}");
    }
    // Check that populated ops never mix with legacy fields.
    for (scenario, doc, contours) in &scenarios {
        let assembly = resolve(doc, contours);
        for body in &assembly.case.bodies {
            if !body.body.ops.is_empty() {
                assert!(
                    body.body.mounts.as_ref().is_none_or(|m| m.is_empty())
                        && body.body.features.as_ref().is_none_or(|f| f.is_empty())
                        && body.body.openings.as_ref().is_none_or(|o| o.is_empty()),
                    "{scenario} :: {} mixes ops with legacy fields",
                    body.body.id
                );
            }
        }
    }
}
