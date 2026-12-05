use boardstudio_model::model::{
    KeyBinding, KeymapConfiguration, KeymapLayer, PartKind, ProjectDoc, Transform,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn kp(code: &str) -> KeyBinding {
    KeyBinding::KeyPress {
        keycode: code.into(),
    }
}

pub(super) fn mo(layer_id: &str) -> KeyBinding {
    KeyBinding::MomentaryLayer {
        layer_id: layer_id.into(),
    }
}

/// Group projected switch transforms into visual rows (top-to-bottom by Y, then
/// left-to-right by X) so default keymaps match physical layout order even
/// across mirrored halves.
fn visual_key_rows(document: &ProjectDoc, transforms: &[Transform]) -> Vec<Vec<String>> {
    let resolved = boardstudio_application::resolved_document(document);
    let switch_definitions = resolved
        .definitions
        .iter()
        .filter(|definition| definition.kind == PartKind::Switch)
        .map(|definition| definition.id.as_str())
        .collect::<BTreeSet<_>>();
    let switch_parts = resolved
        .parts
        .iter()
        .filter(|part| switch_definitions.contains(part.definition_id.as_str()))
        .map(|part| part.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut switches: Vec<(f64, f64, String)> = transforms
        .iter()
        .filter(|transform| switch_parts.contains(transform.id.as_str()))
        .map(|transform| {
            (
                transform.pose.at.y,
                transform.pose.at.x,
                transform.id.clone(),
            )
        })
        .collect();
    // World coordinates are Y-up (+Y is top/rear, -Y is bottom/front), so visual
    // rows order top-to-bottom by descending Y, then left-to-right by ascending X.
    switches.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut rows: Vec<(f64, Vec<(f64, String)>)> = Vec::new();
    for (y, x, id) in switches {
        if let Some((_, row)) = rows
            .last_mut()
            .filter(|(row_y, _)| (y - *row_y).abs() < 10.0)
        {
            row.push((x, id));
        } else {
            rows.push((y, vec![(x, id)]));
        }
    }
    rows.into_iter()
        .map(|(_, mut row)| {
            row.sort_by(|a, b| a.0.total_cmp(&b.0));
            row.into_iter().map(|(_, id)| id).collect()
        })
        .collect()
}

fn assign_row_bindings(
    bindings: &mut BTreeMap<String, KeyBinding>,
    rows: &[Vec<String>],
    spec: &[&[KeyBinding]],
) {
    assert_eq!(rows.len(), spec.len(), "demo keymap row count");
    for (index, (row_ids, row_keys)) in rows.iter().zip(spec).enumerate() {
        assert_eq!(
            row_ids.len(),
            row_keys.len(),
            "demo keymap row {index} length"
        );
        for (id, binding) in row_ids.iter().zip(row_keys.iter()) {
            bindings.insert(id.clone(), binding.clone());
        }
    }
}

pub(super) fn default_split42_keymap(
    document: &ProjectDoc,
    transforms: &[Transform],
) -> KeymapConfiguration {
    let rows = visual_key_rows(document, transforms);
    let mut base = BTreeMap::new();
    assign_row_bindings(
        &mut base,
        &rows,
        &[
            &[
                kp("TAB"),
                kp("Q"),
                kp("W"),
                kp("E"),
                kp("R"),
                kp("T"),
                kp("Y"),
                kp("U"),
                kp("I"),
                kp("O"),
                kp("P"),
                kp("BSPC"),
            ],
            &[
                kp("ESC"),
                kp("A"),
                kp("S"),
                kp("D"),
                kp("F"),
                kp("G"),
                kp("H"),
                kp("J"),
                kp("K"),
                kp("L"),
                kp("SEMI"),
                kp("SQT"),
            ],
            &[
                kp("LSHFT"),
                kp("Z"),
                kp("X"),
                kp("C"),
                kp("V"),
                kp("B"),
                kp("N"),
                kp("M"),
                kp("COMMA"),
                kp("DOT"),
                kp("FSLH"),
                kp("RSHFT"),
            ],
            &[
                kp("LGUI"),
                mo("lower"),
                kp("SPACE"),
                kp("ENTER"),
                mo("raise"),
                kp("RALT"),
            ],
        ],
    );
    // Overlay layers bind only their leading rows. The other keys fall through.
    let mut lower = BTreeMap::new();
    assign_row_bindings(
        &mut lower,
        &rows[..2],
        &[
            &[
                kp("GRAVE"),
                kp("N1"),
                kp("N2"),
                kp("N3"),
                kp("N4"),
                kp("N5"),
                kp("N6"),
                kp("N7"),
                kp("N8"),
                kp("N9"),
                kp("N0"),
                kp("DEL"),
            ],
            &[
                KeyBinding::Transparent,
                kp("LEFT"),
                kp("DOWN"),
                kp("UP"),
                kp("RIGHT"),
                kp("LCTRL"),
                kp("LEFT"),
                kp("DOWN"),
                kp("UP"),
                kp("RIGHT"),
                kp("MINUS"),
                kp("EQUAL"),
            ],
        ],
    );
    let mut raise = BTreeMap::new();
    assign_row_bindings(
        &mut raise,
        &rows[..1],
        &[&[
            kp("ESC"),
            kp("F1"),
            kp("F2"),
            kp("F3"),
            kp("F4"),
            kp("F5"),
            kp("F6"),
            kp("LBKT"),
            kp("RBKT"),
            kp("BSLH"),
            kp("MINUS"),
            kp("EQUAL"),
        ]],
    );
    KeymapConfiguration {
        layers: vec![
            KeymapLayer {
                id: "base".into(),
                name: "Base".into(),
                bindings: base,
                sensors: BTreeMap::new(),
            },
            KeymapLayer {
                id: "lower".into(),
                name: "Lower".into(),
                bindings: lower,
                sensors: BTreeMap::new(),
            },
            KeymapLayer {
                id: "raise".into(),
                name: "Raise".into(),
                bindings: raise,
                sensors: BTreeMap::new(),
            },
        ],
        macros: vec![],
    }
}

pub(super) fn default_studio60_keymap(
    document: &ProjectDoc,
    transforms: &[Transform],
) -> KeymapConfiguration {
    let rows = visual_key_rows(document, transforms);
    let mut base = BTreeMap::new();
    assign_row_bindings(
        &mut base,
        &rows,
        &[
            &[
                kp("ESC"),
                kp("N1"),
                kp("N2"),
                kp("N3"),
                kp("N4"),
                kp("N5"),
                kp("N6"),
                kp("N7"),
                kp("N8"),
                kp("N9"),
                kp("N0"),
                kp("BSPC"),
            ],
            &[
                kp("TAB"),
                kp("Q"),
                kp("W"),
                kp("E"),
                kp("R"),
                kp("T"),
                kp("Y"),
                kp("U"),
                kp("I"),
                kp("O"),
                kp("P"),
                kp("DEL"),
            ],
            &[
                kp("LCTRL"),
                kp("A"),
                kp("S"),
                kp("D"),
                kp("F"),
                kp("G"),
                kp("H"),
                kp("J"),
                kp("K"),
                kp("L"),
                kp("SEMI"),
                kp("ENTER"),
            ],
            &[
                kp("LSHFT"),
                kp("Z"),
                kp("X"),
                kp("C"),
                kp("V"),
                kp("B"),
                kp("N"),
                kp("M"),
                kp("COMMA"),
                kp("DOT"),
                kp("FSLH"),
                kp("RSHFT"),
            ],
            &[
                kp("LGUI"),
                kp("LALT"),
                kp("LCTRL"),
                kp("MINUS"),
                kp("SPACE"),
                kp("SPACE"),
                kp("EQUAL"),
                kp("LEFT"),
                kp("DOWN"),
                kp("UP"),
                kp("RIGHT"),
                kp("RALT"),
            ],
        ],
    );
    KeymapConfiguration {
        layers: vec![KeymapLayer {
            id: "base".into(),
            name: "Base".into(),
            bindings: base,
            sensors: BTreeMap::new(),
        }],
        macros: vec![],
    }
}

pub(super) fn default_macro12_keymap(
    document: &ProjectDoc,
    transforms: &[Transform],
) -> KeymapConfiguration {
    let rows = visual_key_rows(document, transforms);
    let mut base = BTreeMap::new();
    assign_row_bindings(
        &mut base,
        &rows,
        &[
            &[kp("N7"), kp("N8"), kp("N9"), kp("BSPC")],
            &[kp("N4"), kp("N5"), kp("N6"), kp("TAB")],
            &[kp("N1"), kp("N2"), kp("N3"), kp("ENTER")],
        ],
    );
    KeymapConfiguration {
        layers: vec![KeymapLayer {
            id: "base".into(),
            name: "Base".into(),
            bindings: base,
            sensors: BTreeMap::new(),
        }],
        macros: vec![],
    }
}

const STRESS_KEYCODES: &[&str] = &[
    "ESC", "N1", "N2", "N3", "N4", "N5", "N6", "N7", "N8", "N9", "N0", "MINUS", "EQUAL", "BSPC",
    "TAB", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "LBKT", "RBKT", "BSLH", "LCTRL", "A",
    "S", "D", "F", "G", "H", "J", "K", "L", "SEMI", "SQT", "ENTER", "LSHFT", "Z", "X", "C", "V",
    "B", "N", "M", "COMMA", "DOT", "FSLH", "RSHFT", "LGUI", "LALT", "SPACE", "RALT", "LEFT",
    "DOWN", "UP", "RIGHT", "DEL",
];

pub(super) fn default_stress_keymap(
    document: &ProjectDoc,
    transforms: &[Transform],
) -> KeymapConfiguration {
    let rows = visual_key_rows(document, transforms);
    let mut base = BTreeMap::new();
    let mut code_index = 0usize;
    for row in rows {
        for id in row {
            base.insert(id, kp(STRESS_KEYCODES[code_index % STRESS_KEYCODES.len()]));
            code_index += 1;
        }
    }
    KeymapConfiguration {
        layers: vec![KeymapLayer {
            id: "base".into(),
            name: "Base".into(),
            bindings: base,
            sensors: BTreeMap::new(),
        }],
        macros: vec![],
    }
}
