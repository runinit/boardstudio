use boardstudio_application::CoreEngine;
use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
use boardstudio_model::model::{
    Board, ColumnLayout, EditCommand, EditOperation, EditPhase, EnvelopeOrigin, EnvelopeSource,
    Follow, KeymapConfiguration, Layout, Material, Matrix, MatrixAnchor, Mirror, Operation,
    OutlineFeature, OutlineSettings, PartDefinition, PartKind, Pose2, ProjectDoc, RowLayout,
    Transform, Vec2,
};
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
        summary: "A staggered split layout with a compact thumb cluster.",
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

fn split42(name: &str) -> ProjectDoc {
    let mut b = DemoBuilder::open(demo_shell(name)).expect("open split42");
    let mut lm = demo_matrix(
        "left-main",
        Some("Left main"),
        3,
        6,
        Vec2 {
            x: -31.0,
            y: -19.05,
        },
    );
    lm.mirror = Some(Mirror::X);
    let shift = RowLayout {
        shift: Vec2 { x: -2.5, y: 0.0 },
        ..Default::default()
    };
    lm.row_layout = vec![RowLayout::default(), shift, shift];
    let (mut doc, _) = b
        .commit(EditOperation::SetMatrix {
            matrix: lm,
            definitions: None,
        })
        .expect("left-main");
    doc.layouts.push(Layout {
        id: "left".into(),
        name: "Left".into(),
        board_id: "demo-board".into(),
        matrix_ids: vec!["left-main".into()],
        part_ids: vec![],
        mirror_link: None,
    });
    b.commit(EditOperation::ReplaceDocument {
        document: Box::new(doc),
    })
    .expect("replace");
    let anchor = MatrixAnchor {
        matrix_id: "left-main".into(),
        row: 2,
        column: 2,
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
        Vec2 { x: 0.1, y: 20.95 },
    );
    lt.board_id = Some("demo-board".into());
    lt.mirror = Some(Mirror::X);
    lt.anchor = Some(anchor);
    let stag = ColumnLayout {
        stagger: 3.0,
        ..Default::default()
    };
    lt.column_layout = vec![ColumnLayout::default(), stag, stag];
    let (mut doc, _) = b
        .commit(EditOperation::SetMatrix {
            matrix: lt,
            definitions: None,
        })
        .expect("left-thumb");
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
    let (mut doc, transforms) = b
        .commit(EditOperation::ReplaceDocument {
            document: Box::new(doc),
        })
        .expect("replace");
    doc.keymap = Some(default_split42_keymap(&doc, &transforms));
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
            let switch_ids = resolved
                .geometry()
                .parts
                .iter()
                .filter(|part| part.definition_id == "demo-switch")
                .map(|part| part.id.as_str())
                .collect::<BTreeSet<_>>();
            assert_eq!(switch_ids.len(), expected_keys);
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
        let near_top = member_id("left-main", 0, 0);
        let thumb_middle = member_id("left-thumb", 0, 1);
        for (layer, id, expected) in [
            ("base", member_id("left-main", 0, 4), kp("Q")),
            ("base", near_top.clone(), kp("T")),
            ("base", right(&near_top), kp("Y")),
            ("base", right(&member_id("left-main", 0, 4)), kp("P")),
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
}
