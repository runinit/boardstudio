use boardstudio_application::CoreEngine;
use boardstudio_core_mechanical::mechanical::{MechanicalChange, MechanicalEdit, MechanicalTarget};
use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
use boardstudio_model::model::{
    Board, ColumnLayout, EditCommand, EditOperation, EditPhase, EnclosureArchitecture,
    EnvelopeOrigin, EnvelopeSource, Follow, KeymapConfiguration, Layout, Material, Matrix,
    MatrixAnchor, Mirror, Operation, OutlineFeature, OutlineSettings, Part, PartDefinition,
    PartKind, Pose2, ProjectDoc, RowLayout, Side, Transform, Vec2,
};
use boardstudio_web_catalogue::catalogue::load_generator_definition;
mod keymaps;

use keymaps::{default_macro12_keymap, default_split42_keymap, default_studio60_keymap};

#[derive(Clone, Copy)]
pub(crate) struct DemoProject {
    pub(crate) name: &'static str,
    pub(crate) summary: &'static str,
    layout: DemoLayout,
}

#[derive(Clone, Copy)]
enum DemoLayout {
    Split42,
    Studio60,
    Macro12,
}

pub(crate) const DEMO_PROJECTS: [DemoProject; 3] = [
    DemoProject {
        name: "Split 42",
        summary: "An ergonomic column-staggered split layout with thumb cluster and nice!nano MCU.",
        layout: DemoLayout::Split42,
    },
    DemoProject {
        name: "Studio 60",
        summary: "A compact staggered layout for everyday typing.",
        layout: DemoLayout::Studio60,
    },
    DemoProject {
        name: "Macro 12",
        summary: "A small 3 × 4 pad for shortcuts and macros.",
        layout: DemoLayout::Macro12,
    },
];

struct DemoBuilder {
    engine: CoreEngine,
    revision: u64,
}

impl DemoBuilder {
    fn open(document: ProjectDoc) -> Result<Self, String> {
        let mut engine = CoreEngine::new();
        let opened = engine.open(document)?;
        Ok(Self {
            engine,
            revision: opened.document.revision,
        })
    }

    fn commit(&mut self, operation: EditOperation) -> Result<(ProjectDoc, Vec<Transform>), String> {
        let rev = self.revision;
        let committed = self.engine.commit_edit(EditCommand {
            base_revision: rev,
            transaction_id: format!("demo-{rev}"),
            phase: EditPhase::Commit,
            target_ids: vec![],
            operation,
        })?;
        self.revision = committed.document.revision;
        Ok((committed.document, committed.scene.transforms))
    }
}

const DEMO_PITCH: Vec2 = Vec2 { x: 19.05, y: 19.05 };
const DEMO_GAP: Vec2 = Vec2 { x: 1.05, y: 1.05 };

fn demo_shell(name: &str) -> ProjectDoc {
    let mut doc = ProjectDoc::empty("demo-template", name);
    doc.definitions.push(PartDefinition {
        hardware_profile: None,
        input_profile: None,
        id: "demo-switch".into(),
        name: "Demo switch".into(),
        kind: PartKind::Switch,
        keycap: Some(Vec2 { x: 18.0, y: 18.0 }),
        envelope_source: Some(EnvelopeSource {
            courtyard: Some(EnvelopeOrigin::Authored),
            keycap: Some(EnvelopeOrigin::Authored),
        }),
        kicad_source: None,
        terminals: Default::default(),
        matrix_terminals: None,
        envelope_notice: None,
        courtyard: vec![
            Vec2 { x: -7.0, y: -7.0 },
            Vec2 { x: 7.0, y: -7.0 },
            Vec2 { x: 7.0, y: 7.0 },
            Vec2 { x: -7.0, y: 7.0 },
        ],
        pads: vec![],
        models: None,
        generator: None,
        mechanical_profile: None,
        port_interfaces: vec![],
        mounting_tabs: vec![],
        top_interfaces: vec![],
    });
    doc.outline.push(OutlineFeature::PartEnvelope {
        connections: vec![],
        settings: OutlineSettings::default(),
        id: "demo-outline".into(),
        part_ids: vec![],
        margin: 4.0,
        operation: Operation::Add,
    });
    doc.boards.push(Board {
        id: "demo-board".into(),
        name: "Main board".into(),
        outline_ids: vec!["demo-outline".into()],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    doc.materials.push(Material {
        id: "pla".into(),
        name: "PLA".into(),
        thickness: 3.0,
    });
    doc
}

fn demo_matrix(id: &str, name: Option<&str>, rows: u32, columns: u32, origin: Vec2) -> Matrix {
    Matrix {
        id: id.into(),
        name: name.map(str::to_owned),
        rows,
        columns,
        pitch: DEMO_PITCH,
        origin,
        definition_id: "demo-switch".into(),
        part_ids: vec![],
        board_id: None,
        mirror: None,
        rotation: None,
        edge_gap: Some(DEMO_GAP),
        diode_direction: None,
        column_layout: vec![],
        row_layout: vec![],
        anchor: None,
        cells: vec![],
    }
}

fn single_matrix(
    name: &str,
    rows: u32,
    cols: u32,
    origin: Vec2,
    keymap: fn(&ProjectDoc, &[Transform]) -> KeymapConfiguration,
) -> ProjectDoc {
    let mut b = DemoBuilder::open(demo_shell(name)).expect("open demo");
    let mut m = demo_matrix("main", Some("Main"), rows, cols, origin);
    m.row_layout = vec![
        RowLayout::default(),
        RowLayout {
            shift: Vec2 { x: 4.7625, y: 0.0 },
            ..Default::default()
        },
    ];
    let (mut doc, _) = b
        .commit(EditOperation::SetMatrix {
            matrix: m,
            definitions: None,
        })
        .expect("matrix");
    doc.layouts.push(Layout {
        id: "layout".into(),
        name: "Main".into(),
        board_id: "demo-board".into(),
        matrix_ids: vec!["main".into()],
        part_ids: vec![],
        mirror_link: None,
    });
    let (mut doc, transforms) = b
        .commit(EditOperation::ReplaceDocument {
            document: Box::new(doc),
        })
        .expect("replace");
    doc.keymap = Some(keymap(&doc, &transforms));
    doc.revision = 0;
    doc
}

/// Flagship Split 42 default (Locked-In Decision #1): Cherish-style Floating-PCB
/// Tab Gasket - PCB carrier, Poron strip, plated, outboard screws, 2.0 mm @ 15%
/// preload - over a 2-piece framed case. Mirrors the Case inspector's
/// Floating-PCB Gasket quick-preset; Core auto-places editable
/// `BoardStudio:GasketTab` parts when it commits.
fn floating_pcb_gasket() -> EnclosureArchitecture {
    EnclosureArchitecture::floating_pcb_gasket_default()
}

/// Outboard shift of each Split 42 half from the pre-gasket layout: the
/// Floating-PCB gasket shells expand ~10.6 mm per side and the inner-edge tabs
/// protrude 4.0 mm into the gap, so the halves sit 10 mm further apart to keep
/// the per-half case offsets from merging across the split.
const SPLIT42_GASKET_HALF_SHIFT: f64 = 10.0;

fn split42(name: &str) -> ProjectDoc {
    let mut shell = demo_shell(name);
    let switch_def = (*load_generator_definition("ceoloide/switch_mx", false)
        .expect("bundled ceoloide/switch_mx definition"))
    .clone();
    let switch_def_id = switch_def.id.clone();
    let mcu_def = (*load_generator_definition("ceoloide/mcu_nice_nano", false)
        .expect("bundled ceoloide/mcu_nice_nano definition"))
    .clone();
    let mcu_def_id = mcu_def.id.clone();
    let diode_def = (*load_generator_definition("ceoloide/diode_tht_sod123", false)
        .expect("bundled ceoloide/diode_tht_sod123 definition"))
    .clone();
    let diode_def_id = diode_def.id.clone();
    let reset_def = (*load_generator_definition("ceoloide/reset_switch_smd_side", false)
        .expect("bundled ceoloide/reset_switch_smd_side definition"))
    .clone();
    let reset_def_id = reset_def.id.clone();
    shell.definitions = vec![switch_def, mcu_def, diode_def, reset_def];

    let mut b = DemoBuilder::open(shell).expect("open split42");
    // Column-staggered 3×6 left half in Y-up world coordinates (row 0 = bottom,
    // row 2 = top; mirror::X steps columns outward from col 0 inner index to col 5 outer pinky).
    let mut lm = demo_matrix(
        "left-main",
        Some("Left main"),
        3,
        6,
        Vec2 {
            x: -46.0 - SPLIT42_GASKET_HALF_SHIFT,
            y: -19.05,
        },
    );
    lm.definition_id = switch_def_id.clone();
    lm.mirror = Some(Mirror::X);
    let col = |stagger| ColumnLayout {
        stagger,
        ..Default::default()
    };
    lm.column_layout = vec![
        col(0.0),  // col 0: inner index (T/G/B)
        col(2.5),  // col 1: index (R/F/V) -> +2.5
        col(3.0),  // col 2: middle (E/D/C) -> +5.5
        col(-3.0), // col 3: ring (W/S/X) -> +2.5
        col(-5.0), // col 4: pinky (Q/A/Z) -> -2.5
        col(0.0),  // col 5: outer pinky (TAB/ESC/LSHFT) -> -2.5
    ];
    let (mut doc, _) = b
        .commit(EditOperation::SetMatrix {
            matrix: lm,
            definitions: None,
        })
        .expect("left-main");
    // Place nice!nano v2 controller inboard of col 0 with USB-C facing the top-rear edge (+Y).
    let mcu_part = Part {
        id: "mcu-left".into(),
        reference: "U1".into(),
        definition_id: mcu_def_id,
        pose: Pose2 {
            at: Vec2 {
                x: -24.5 - SPLIT42_GASKET_HALF_SHIFT,
                y: 11.0,
            },
            rotation: 0.0,
        },
        side: Side::Front,
        keycap: None,
        outline: None,
        anchor: None,
        locked: None,
        generator_parameters: Default::default(),
        properties: Default::default(),
    };
    doc.parts.push(mcu_part);
    if let Some(board) = doc.boards.iter_mut().find(|board| board.id == "demo-board") {
        board.part_ids.push("mcu-left".into());
    }
    doc.layouts.push(Layout {
        id: "left".into(),
        name: "Left".into(),
        board_id: "demo-board".into(),
        matrix_ids: vec!["left-main".into()],
        part_ids: vec!["mcu-left".into()],
        mirror_link: None,
    });
    b.commit(EditOperation::ReplaceDocument {
        document: Box::new(doc),
    })
    .expect("replace");
    // Anchor the 3-key thumb cluster below the bottom inner corner (row 0, col 0)
    // and fan it ergonomically inward under the MCU.
    let anchor = MatrixAnchor {
        matrix_id: "left-main".into(),
        row: 0,
        column: 0,
        follow: Follow {
            x: true,
            y: true,
            rotation: true,
        },
        aggregate: None,
    };
    b.commit(EditOperation::AddAnchoredMatrix {
        id: "left-thumb".into(),
        anchor: anchor.clone(),
    })
    .expect("thumb");
    let mut lt = demo_matrix(
        "left-thumb",
        Some("Left thumb"),
        1,
        3,
        Vec2 { x: 15.0, y: -23.5 },
    );
    lt.definition_id = switch_def_id;
    lt.board_id = Some("demo-board".into());
    lt.mirror = Some(Mirror::X);
    lt.anchor = Some(anchor);
    lt.column_layout = vec![
        ColumnLayout {
            stagger: 0.0,
            rotation: 18.0,
            ..Default::default()
        },
        ColumnLayout {
            spread: Some(21.0),
            stagger: 3.5,
            rotation: 9.0,
            ..Default::default()
        },
        ColumnLayout {
            spread: Some(20.0),
            stagger: 1.5,
            rotation: 0.0,
            ..Default::default()
        },
    ];
    let (mut doc, left_transforms) = b
        .commit(EditOperation::SetMatrix {
            matrix: lt,
            definitions: None,
        })
        .expect("left-thumb");
    // Populate one diode per left-half switch plus a side reset switch below the MCU
    // (all mirror automatically to the right half via the `right` MirroredPair).
    let mut extra_part_ids = Vec::new();
    let switch_poses: Vec<(Pose2, usize)> = doc
        .parts
        .iter()
        .filter(|part| part.definition_id == doc.definitions[0].id)
        .enumerate()
        .map(|(index, part)| {
            let pose = left_transforms
                .iter()
                .find(|t| t.id == part.id)
                .map_or(part.pose, |t| t.pose);
            (pose, index + 1)
        })
        .collect();
    for (pose, index) in switch_poses {
        let rad = pose.rotation.to_radians();
        let dx = 6.5 * rad.sin();
        let dy = -6.5 * rad.cos();
        let id = format!("diode-left-{index}");
        doc.parts.push(Part {
            id: id.clone(),
            reference: format!("D{index}"),
            definition_id: diode_def_id.clone(),
            pose: Pose2 {
                at: Vec2 {
                    x: pose.at.x + dx,
                    y: pose.at.y + dy,
                },
                rotation: pose.rotation,
            },
            side: Side::Front,
            keycap: None,
            outline: None,
            anchor: None,
            locked: None,
            generator_parameters: Default::default(),
            properties: Default::default(),
        });
        extra_part_ids.push(id);
    }
    doc.parts.push(Part {
        id: "reset-left".into(),
        reference: "RST1".into(),
        definition_id: reset_def_id,
        pose: Pose2 {
            at: Vec2 {
                x: -24.5 - SPLIT42_GASKET_HALF_SHIFT,
                y: -6.5,
            },
            rotation: 90.0,
        },
        side: Side::Front,
        keycap: None,
        outline: None,
        anchor: None,
        locked: None,
        generator_parameters: Default::default(),
        properties: Default::default(),
    });
    extra_part_ids.push("reset-left".into());
    if let Some(board) = doc.boards.iter_mut().find(|board| board.id == "demo-board") {
        board.part_ids.extend(extra_part_ids.iter().cloned());
    }
    if let Some(layout) = doc.layouts.iter_mut().find(|layout| layout.id == "left") {
        layout.part_ids.extend(extra_part_ids);
    }
    doc.layouts.push(Layout {
        id: "right".into(),
        name: "Right".into(),
        board_id: "demo-board".into(),
        matrix_ids: vec![],
        part_ids: vec![],
        mirror_link: None,
    });
    doc.mirrored_pairs.push(MirroredPair {
        id: "right".into(),
        source: MirrorDestination::SameBoardLayout("left".into()),
        destination: MirrorDestination::SameBoardLayout("right".into()),
        mapping: Pose2 {
            at: Vec2::default(),
            rotation: 0.0,
        },
        overrides: vec![],
    });
    // Include the MCU and reset switch in the generated PartEnvelope alongside the switch matrices.
    for feature in &mut doc.outline {
        if let OutlineFeature::PartEnvelope { part_ids, .. } = feature {
            for id in ["mcu-left", "reset-left"] {
                if !part_ids.iter().any(|existing| existing == id) {
                    part_ids.push(id.into());
                }
            }
        }
    }
    let (_, transforms) = b
        .commit(EditOperation::ReplaceDocument {
            document: Box::new(doc),
        })
        .expect("replace");
    // Split 42 opens as the flagship Floating-PCB Tab Gasket: committing the
    // preset through the engine auto-places editable `BoardStudio:GasketTab`
    // parts on both halves and recomputes the outline around them.
    let (mut doc, _) = b
        .commit(EditOperation::ApplyMechanicalEdit {
            edit: Box::new(MechanicalEdit {
                target: MechanicalTarget::Board {
                    board_id: "demo-board".into(),
                },
                change: MechanicalChange::SetArchitecture(Some(floating_pcb_gasket())),
                mounting_hole: None,
            }),
        })
        .expect("split42 gasket preset");
    doc.keymap = Some(default_split42_keymap(&doc, &transforms));
    doc.keycaps = Some(boardstudio_model::model::KeycapConfiguration::default());
    doc.revision = 0;
    doc
}

impl DemoProject {
    pub(crate) fn document(self) -> ProjectDoc {
        match self.layout {
            DemoLayout::Studio60 => single_matrix(
                self.name,
                5,
                12,
                Vec2 {
                    x: -104.775,
                    y: -38.1,
                },
                default_studio60_keymap,
            ),
            DemoLayout::Macro12 => single_matrix(
                self.name,
                3,
                4,
                Vec2 {
                    x: -28.575,
                    y: -19.05,
                },
                default_macro12_keymap,
            ),
            DemoLayout::Split42 => split42(self.name),
        }
    }
}

#[cfg(test)]
mod demo_rebuild_tests {
    use super::keymaps::{kp, mo};
    use super::*;
    use boardstudio_core_kernel::document_format::CURRENT_VERSION;
    use boardstudio_model::{matrix::member_id, mirrored_half::mirrored_part_id};
    use std::collections::BTreeSet;

    fn build_demo(name: &str) -> ProjectDoc {
        DEMO_PROJECTS
            .iter()
            .find(|d| d.name == name)
            .expect("demo")
            .document()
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
        // Flagship default (Locked-In Decision #1): Floating-PCB Tab Gasket.
        let mechanical = doc
            .mechanical
            .as_ref()
            .expect("Split 42 mechanical default");
        assert!(
            matches!(
                mechanical.architecture,
                Some(EnclosureArchitecture::Gasket {
                    carrier: boardstudio_model::model::GasketCarrier::Pcb,
                    ..
                })
            ),
            "Split 42 should open as a Floating-PCB Tab Gasket: {:?}",
            mechanical.architecture
        );
        // Editable BoardStudio:GasketTab parts are pre-placed on both halves
        // (left at x < 0, mirrored right at x > 0).
        let tab_definitions: BTreeSet<&str> = doc
            .definitions
            .iter()
            .filter(|definition| {
                definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == "boardstudio/gasket_tab")
            })
            .map(|definition| definition.id.as_str())
            .collect();
        assert!(
            !tab_definitions.is_empty(),
            "Split 42 should carry the BoardStudio:GasketTab definition"
        );
        let tab_halves: BTreeSet<bool> = doc
            .parts
            .iter()
            .filter(|part| tab_definitions.contains(part.definition_id.as_str()))
            .map(|part| part.pose.at.x < 0.0)
            .collect();
        assert_eq!(
            tab_halves,
            BTreeSet::from([false, true]),
            "Split 42 should pre-place gasket tabs on both halves"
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
            boardstudio_core_mechanical::mechanical::inputs::effective_document(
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
            assembly.case.bodies.iter().any(|entry| entry
                .body
                .openings
                .as_ref()
                .is_some_and(|openings| !openings.is_empty())),
            "Split 42 gasket case should cut USB port openings"
        );
        assert!(
            boardstudio_core_kernel::case::prepare(&assembly.case).is_ok(),
            "Split 42 CaseAssemblyIR must prepare cleanly"
        );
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
        if let Some(openings) = body.openings.as_ref() {
            for (index, opening) in openings.iter().enumerate() {
                let key = format!("opening:{index}");
                if let Some(semantic) = body.feature_semantics.get(&key) {
                    let (min, max) = cut_bounds(&opening.points);
                    out.push(TaggedCut {
                        semantic: *semantic,
                        min,
                        max,
                        z: opening.z,
                        height: opening.height,
                    });
                }
            }
        }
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
    fn has_cut_along_ray(cuts: &[TaggedCut], from: Vec2, out: Vec2, reach: f64) -> bool {
        use boardstudio_model::model::FeatureSemantic;
        cuts.iter().any(|cut| {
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
        })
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
        let display_def = (*load_generator_definition("ceoloide/display_nice_view", false)
            .expect("display"))
        .clone();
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
        // Seat the nice!view 2.0 mm back from the USB-C jack face so the cable
        // hood has unobstructed access along +Y.
        display_pose.at.y -= 2.0;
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
                for id in ["power-left", "reset-edge-left"] {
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
            shared_construction: None,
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
        if let Some(EnclosureArchitecture::Gasket { two_piece, .. }) = doc
            .mechanical
            .as_mut()
            .and_then(|m| m.architecture.as_mut())
        {
            *two_piece = Some(boardstudio_model::model::TwoPieceSpec {
                parting_seam_z: None,
                bezel_top_height: 12.0,
                bezel_margin: 1.0,
                lip: None,
                blocker: None,
            });
        }
        let mechanical = doc
            .mechanical
            .as_ref()
            .expect("wireless fixture mechanical default");
        assert!(
            matches!(
                mechanical.architecture,
                Some(EnclosureArchitecture::Gasket {
                    carrier: GasketCarrier::Pcb,
                    ..
                })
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
            boardstudio_core_mechanical::mechanical::inputs::effective_document(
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
            .find(|entry| entry.body.effective_role() == BodyRole::TopCase)
            .expect("top-case");
        let outers_containing = top_case
            .contours
            .iter()
            .filter(|c| {
                !c.hole && boardstudio_model::model::polygon_contains(&c.points, display_at)
            })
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
        let roof_top = top_case.body.z.expect("top z") + top_case.body.thickness;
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
            ("USB-C", Vec2 { x: -34.5, y: 11.0 }),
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
            ("Recessed Tray", EnclosureArchitecture::Tray),
            (
                "Top Mount",
                EnclosureArchitecture::TopMount {
                    two_piece: TwoPieceSpec {
                        parting_seam_z: Some(3.0),
                        bezel_top_height: 8.0,
                        bezel_margin: 1.0,
                        lip: None,
                        blocker: None,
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
                            change: MechanicalChange::SetArchitecture(Some(arch)),
                            mounting_hole: None,
                        }),
                    },
                })
                .unwrap_or_else(|err| panic!("{label}: commit failed: {err}"));
            let (eff_doc, eff_contours) =
                boardstudio_core_mechanical::mechanical::inputs::effective_document(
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
            let prepared = boardstudio_core_kernel::case::prepare(&assembly.case)
                .unwrap_or_else(|err| panic!("{label}: case::prepare failed: {err}"));
            for body in &prepared.bodies {
                if !body.body.ops.is_empty() {
                    assert!(
                        body.regions.iter().all(|r| r.cavities.is_empty()
                            && r.mounts.is_empty()
                            && r.gaskets.is_empty()),
                        "{label}: BodyOp body '{}' must not carry legacy region cavities/mounts/gaskets",
                        body.body.id
                    );
                }
            }
        }
    }
}
