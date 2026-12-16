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

fn demo_layer(id: &str, name: &str, rows: &[Vec<String>], spec: &[&[KeyBinding]]) -> KeymapLayer {
    let mut bindings = BTreeMap::new();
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
    layer(id, name, bindings)
}

fn layer(id: &str, name: &str, bindings: BTreeMap<String, KeyBinding>) -> KeymapLayer {
    KeymapLayer {
        id: id.into(),
        name: name.into(),
        bindings,
        sensors: BTreeMap::new(),
    }
}

pub(super) fn default_split42_keymap(
    document: &ProjectDoc,
    transforms: &[Transform],
) -> KeymapConfiguration {
    let rows = visual_key_rows(document, transforms);
    let base = demo_layer(
        "base",
        "Base",
        &rows,
        &[
            &[
                "TAB", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "BSPC",
            ]
            .map(kp),
            &[
                "ESC", "A", "S", "D", "F", "G", "H", "J", "K", "L", "SEMI", "SQT",
            ]
            .map(kp),
            &[
                "LSHFT", "Z", "X", "C", "V", "B", "N", "M", "COMMA", "DOT", "FSLH", "RSHFT",
            ]
            .map(kp),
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
    let lower = demo_layer(
        "lower",
        "Lower",
        &rows[..2],
        &[
            &[
                "GRAVE", "N1", "N2", "N3", "N4", "N5", "N6", "N7", "N8", "N9", "N0", "DEL",
            ]
            .map(kp),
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
    let raise = demo_layer(
        "raise",
        "Raise",
        &rows[..1],
        &[&[
            "ESC", "F1", "F2", "F3", "F4", "F5", "F6", "LBKT", "RBKT", "BSLH", "MINUS", "EQUAL",
        ]
        .map(kp)],
    );
    KeymapConfiguration {
        layers: vec![base, lower, raise],
        macros: vec![],
    }
}

pub(super) fn default_studio60_keymap(
    document: &ProjectDoc,
    transforms: &[Transform],
) -> KeymapConfiguration {
    let rows = visual_key_rows(document, transforms);
    let base = demo_layer(
        "base",
        "Base",
        &rows,
        &[
            &[
                "ESC", "N1", "N2", "N3", "N4", "N5", "N6", "N7", "N8", "N9", "N0", "BSPC",
            ]
            .map(kp),
            &[
                "TAB", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "DEL",
            ]
            .map(kp),
            &[
                "LCTRL", "A", "S", "D", "F", "G", "H", "J", "K", "L", "SEMI", "ENTER",
            ]
            .map(kp),
            &[
                "LSHFT", "Z", "X", "C", "V", "B", "N", "M", "COMMA", "DOT", "FSLH", "RSHFT",
            ]
            .map(kp),
            &[
                "LGUI", "LALT", "LCTRL", "MINUS", "SPACE", "SPACE", "EQUAL", "LEFT", "DOWN", "UP",
                "RIGHT", "RALT",
            ]
            .map(kp),
        ],
    );
    KeymapConfiguration {
        layers: vec![base],
        macros: vec![],
    }
}

pub(super) fn default_macro12_keymap(
    document: &ProjectDoc,
    transforms: &[Transform],
) -> KeymapConfiguration {
    let rows = visual_key_rows(document, transforms);
    let base = demo_layer(
        "base",
        "Base",
        &rows,
        &[
            &["N7", "N8", "N9", "BSPC"].map(kp),
            &["N4", "N5", "N6", "TAB"].map(kp),
            &["N1", "N2", "N3", "ENTER"].map(kp),
        ],
    );
    KeymapConfiguration {
        layers: vec![base],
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
    let base = rows
        .into_iter()
        .flatten()
        .zip(STRESS_KEYCODES.iter().cycle())
        .map(|(id, code)| (id, kp(code)))
        .collect();
    KeymapConfiguration {
        layers: vec![layer("base", "Base", base)],
        macros: vec![],
    }
}
