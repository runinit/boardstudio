use boardstudio_application::CoreEngine;
use boardstudio_core_mechanical_compilers::mechanical::{
    MechanicalChange, MechanicalEdit, MechanicalTarget,
};
use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
use boardstudio_model::model::{
    Board, ColumnLayout, EditCommand, EditOperation, EditPhase, EnclosureArchitecture,
    EnvelopeOrigin, EnvelopeSource, Follow, KeymapConfiguration, Layout, Material, Matrix,
    MatrixAnchor, Mirror, Operation, OutlineFeature, OutlineSettings, Part, PartDefinition,
    PartKind, Pose2, ProjectDoc, RowLayout, Side, Transform, Vec2,
};
use boardstudio_web_catalogue::catalogue::load_generator_definition;
mod keymaps;
#[cfg(test)]
mod tests;

use keymaps::{
    default_macro12_keymap, default_split42_keymap, default_stress_keymap, default_studio60_keymap,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct DemoProject {
    pub(crate) name: &'static str,
    pub(crate) summary: &'static str,
    layout: DemoLayout,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DemoLayout {
    Split42,
    Studio60,
    Macro12,
    Stress200,
    Stress625,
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

pub(crate) const STRESS_DEMO_PROJECTS: [DemoProject; 2] = [
    DemoProject {
        name: "Stress 200",
        summary: "Opt-in 10 × 20 MX gasket-mount stress fixture (200 keys).",
        layout: DemoLayout::Stress200,
    },
    DemoProject {
        name: "Stress 625",
        summary: "Opt-in 25 × 25 MX gasket-mount stress fixture (625 keys).",
        layout: DemoLayout::Stress625,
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
) -> Result<ProjectDoc, String> {
    let mut b = DemoBuilder::open(demo_shell(name))?;
    let mut m = demo_matrix("main", Some("Main"), rows, cols, origin);
    m.row_layout = vec![
        RowLayout::default(),
        RowLayout {
            shift: Vec2 { x: 4.7625, y: 0.0 },
            ..Default::default()
        },
    ];
    let (mut doc, _) = b.commit(EditOperation::SetMatrix {
        matrix: m,
        definitions: None,
    })?;
    doc.layouts.push(Layout {
        id: "layout".into(),
        name: "Main".into(),
        board_id: "demo-board".into(),
        matrix_ids: vec!["main".into()],
        part_ids: vec![],
        mirror_link: None,
    });
    let (mut doc, transforms) = b.commit(EditOperation::ReplaceDocument {
        document: Box::new(doc),
    })?;
    doc.keymap = Some(keymap(&doc, &transforms));
    doc.revision = 0;
    Ok(doc)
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

#[cfg(test)]
fn split42(name: &str) -> ProjectDoc {
    try_split42(name).expect("build the Split 42 demo")
}

fn try_split42(name: &str) -> Result<ProjectDoc, String> {
    let mut shell = demo_shell(name);
    let switch_def = (*load_generator_definition("ceoloide/switch_mx", false)?).clone();
    let switch_def_id = switch_def.id.clone();
    let mcu_def = (*load_generator_definition("ceoloide/mcu_nice_nano", false)?).clone();
    let mcu_def_id = mcu_def.id.clone();
    let diode_def = (*load_generator_definition("ceoloide/diode_tht_sod123", false)?).clone();
    let diode_def_id = diode_def.id.clone();
    let reset_def = (*load_generator_definition("ceoloide/reset_switch_smd_side", false)?).clone();
    let reset_def_id = reset_def.id.clone();
    shell.definitions = vec![switch_def, mcu_def, diode_def, reset_def];

    let mut b = DemoBuilder::open(shell)?;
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
    let (mut doc, _) = b.commit(EditOperation::SetMatrix {
        matrix: lm,
        definitions: None,
    })?;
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
    })?;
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
    })?;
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
    let (mut doc, left_transforms) = b.commit(EditOperation::SetMatrix {
        matrix: lt,
        definitions: None,
    })?;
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
    let (_, transforms) = b.commit(EditOperation::ReplaceDocument {
        document: Box::new(doc),
    })?;
    // Split 42 opens as the flagship Floating-PCB Tab Gasket: committing the
    // preset through the engine auto-places editable `BoardStudio:GasketTab`
    // parts on both halves and recomputes the outline around them.
    let (mut doc, _) = b.commit(EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: MechanicalTarget::Board {
                board_id: "demo-board".into(),
            },
            change: MechanicalChange::SetArchitecture(Some(floating_pcb_gasket())),
            mounting_hole: None,
        }),
    })?;
    doc.keymap = Some(default_split42_keymap(&doc, &transforms));
    doc.keycaps = Some(boardstudio_model::model::KeycapConfiguration::default());
    doc.revision = 0;
    Ok(doc)
}

fn try_stress_grid(name: &str, rows: u32, cols: u32) -> Result<ProjectDoc, String> {
    let mut shell = demo_shell(name);
    let switch_def = (*load_generator_definition("ceoloide/switch_mx", false)?).clone();
    let switch_def_id = switch_def.id.clone();
    let mcu_def = (*load_generator_definition("ceoloide/mcu_nice_nano", false)?).clone();
    let mcu_def_id = mcu_def.id.clone();
    shell.definitions = vec![switch_def, mcu_def];

    let mut b = DemoBuilder::open(shell)?;
    let origin = Vec2 {
        x: -((cols.saturating_sub(1)) as f64) * DEMO_PITCH.x * 0.5,
        y: -((rows.saturating_sub(1)) as f64) * DEMO_PITCH.y * 0.5,
    };
    let mut matrix = demo_matrix("main", Some("Main"), rows, cols, origin);
    matrix.definition_id = switch_def_id;
    let (mut doc, _) = b.commit(EditOperation::SetMatrix {
        matrix,
        definitions: None,
    })?;

    // Place the controller outboard of the rightmost column, flush with the top edge
    // so USB-C exits cleanly along +Y without overlapping any switch courtyard.
    let right_x = ((cols.saturating_sub(1)) as f64) * DEMO_PITCH.x * 0.5;
    let top_y = ((rows.saturating_sub(1)) as f64) * DEMO_PITCH.y * 0.5;
    doc.parts.push(Part {
        id: "mcu-main".into(),
        reference: "U1".into(),
        definition_id: mcu_def_id,
        pose: Pose2 {
            at: Vec2 {
                x: right_x + 20.0,
                y: top_y - 8.0,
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
    });
    if let Some(board) = doc.boards.iter_mut().find(|board| board.id == "demo-board") {
        board.part_ids.push("mcu-main".into());
    }
    doc.layouts.push(Layout {
        id: "layout".into(),
        name: "Main".into(),
        board_id: "demo-board".into(),
        matrix_ids: vec!["main".into()],
        part_ids: vec!["mcu-main".into()],
        mirror_link: None,
    });
    for feature in &mut doc.outline {
        if let OutlineFeature::PartEnvelope { part_ids, .. } = feature
            && !part_ids.iter().any(|existing| existing == "mcu-main")
        {
            part_ids.push("mcu-main".into());
        }
    }
    let (_, transforms) = b.commit(EditOperation::ReplaceDocument {
        document: Box::new(doc),
    })?;
    let (mut doc, _) = b.commit(EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: MechanicalTarget::Board {
                board_id: "demo-board".into(),
            },
            change: MechanicalChange::SetArchitecture(Some(floating_pcb_gasket())),
            mounting_hole: None,
        }),
    })?;
    doc.keymap = Some(default_stress_keymap(&doc, &transforms));
    doc.keycaps = Some(boardstudio_model::model::KeycapConfiguration::default());
    doc.revision = 0;
    Ok(doc)
}

impl DemoProject {
    /// Build the demo document; a bundled-definition or engine failure is
    /// reported to the caller instead of opening an empty shell.
    pub(crate) fn document(self) -> Result<ProjectDoc, String> {
        let name = self.name;
        let result = match self.layout {
            DemoLayout::Studio60 => single_matrix(
                name,
                5,
                12,
                Vec2 {
                    x: -104.775,
                    y: -38.1,
                },
                default_studio60_keymap,
            ),
            DemoLayout::Macro12 => single_matrix(
                name,
                3,
                4,
                Vec2 {
                    x: -28.575,
                    y: -19.05,
                },
                default_macro12_keymap,
            ),
            DemoLayout::Split42 => try_split42(name),
            DemoLayout::Stress200 => try_stress_grid(name, 10, 20),
            DemoLayout::Stress625 => try_stress_grid(name, 25, 25),
        };
        result.map_err(|error| format!("Cannot build the {name} demo: {error}"))
    }
}
