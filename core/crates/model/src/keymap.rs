use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum KeyBinding {
    KeyPress {
        keycode: String,
    },
    ModTap {
        hold: String,
        tap: String,
    },
    LayerTap {
        #[serde(rename = "layerId")]
        layer_id: String,
        tap: String,
    },
    MomentaryLayer {
        #[serde(rename = "layerId")]
        layer_id: String,
    },
    ToggleLayer {
        #[serde(rename = "layerId")]
        layer_id: String,
    },
    ToLayer {
        #[serde(rename = "layerId")]
        layer_id: String,
    },
    StickyLayer {
        #[serde(rename = "layerId")]
        layer_id: String,
    },
    StickyKey {
        keycode: String,
    },
    Macro {
        #[serde(rename = "macroId")]
        macro_id: String,
    },
    Transparent,
    None,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MacroStep {
    Tap { binding: KeyBinding },
    Press { binding: KeyBinding },
    Release { binding: KeyBinding },
    Wait { ms: u32 },
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeymapMacro {
    pub id: String,
    pub name: String,
    pub steps: Vec<MacroStep>,
    pub tap_ms: u32,
    pub wait_ms: u32,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EncoderBinding {
    pub clockwise: KeyBinding,
    pub counterclockwise: KeyBinding,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct KeymapLayer {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub bindings: BTreeMap<String, KeyBinding>,
    #[serde(default)]
    pub sensors: BTreeMap<String, EncoderBinding>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct KeymapConfiguration {
    pub layers: Vec<KeymapLayer>,
    #[serde(default)]
    pub macros: Vec<KeymapMacro>,
}
impl Default for KeymapConfiguration {
    fn default() -> Self {
        Self {
            layers: vec![KeymapLayer {
                id: "base".into(),
                name: "Base".into(),
                bindings: BTreeMap::new(),
                sensors: BTreeMap::new(),
            }],
            macros: vec![],
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum KeymapChange {
    EditMacro {
        #[serde(rename = "macroId")]
        macro_id: String,
        change: MacroChange,
    },
    Binding {
        #[serde(rename = "layerId")]
        layer_id: String,
        #[serde(rename = "keyId")]
        key_id: String,
        binding: KeyBinding,
    },
    AddLayer {
        id: String,
        name: String,
    },
    RenameLayer {
        id: String,
        name: String,
    },
    RemoveLayer {
        id: String,
    },
    ReplaceLayer {
        id: String,
        #[serde(rename = "replacementId")]
        replacement_id: String,
    },
    SaveMacro {
        value: KeymapMacro,
    },
    RemoveMacro {
        id: String,
    },
    Encoder {
        #[serde(rename = "layerId")]
        layer_id: String,
        #[serde(rename = "encoderId")]
        encoder_id: String,
        direction: EncoderDirection,
        binding: KeyBinding,
    },
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EncoderDirection {
    Clockwise,
    Counterclockwise,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MacroChange {
    Name { value: String },
    TapMs { value: u32 },
    WaitMs { value: u32 },
    AddStep { value: MacroStep },
    Step { index: usize, value: MacroStep },
    RemoveStep { index: usize },
}
pub fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
pub fn name(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\' || b == b' ')
}
/// Safe keycode/modifier expressions such as LC(LS(A)); no DTS delimiters.
pub fn keycode(value: &str) -> bool {
    fn expression(s: &str, depth: u8) -> bool {
        if depth > 8 || s.is_empty() {
            return false;
        }
        if let Some(i) = s.find('(') {
            let wrappers = ["LS", "RS", "LC", "RC", "LA", "RA", "LG", "RG"];
            s.ends_with(')')
                && wrappers.contains(&&s[..i])
                && expression(&s[i + 1..s.len() - 1], depth + 1)
        } else {
            s.len() <= 48
                && s.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        }
    }
    expression(value, 0)
}
pub fn legacy_binding(value: &str) -> bool {
    matches!(value, "&none" | "&trans") || value.strip_prefix("&kp ").is_some_and(keycode)
}
pub fn zmk_binding(binding: &KeyBinding, map: &KeymapConfiguration) -> Result<String, String> {
    let code = |value: &str| {
        if keycode(value) {
            Ok(value.to_string())
        } else {
            Err(format!("Invalid keycode expression {value}"))
        }
    };
    let layer = |id: &str| {
        map.layers
            .iter()
            .position(|l| l.id == id)
            .ok_or_else(|| format!("Unknown layer {id}"))
    };
    Ok(match binding {
        KeyBinding::KeyPress { keycode } => format!("&kp {}", code(keycode)?),
        KeyBinding::ModTap { hold, tap } => format!("&mt {} {}", code(hold)?, code(tap)?),
        KeyBinding::LayerTap { layer_id, tap } => {
            format!("&lt {} {}", layer(layer_id)?, code(tap)?)
        }
        KeyBinding::MomentaryLayer { layer_id } => format!("&mo {}", layer(layer_id)?),
        KeyBinding::ToggleLayer { layer_id } => format!("&tog {}", layer(layer_id)?),
        KeyBinding::ToLayer { layer_id } => format!("&to {}", layer(layer_id)?),
        KeyBinding::StickyLayer { layer_id } => format!("&sl {}", layer(layer_id)?),
        KeyBinding::StickyKey { keycode } => format!("&sk {}", code(keycode)?),
        KeyBinding::Macro { macro_id } => format!(
            "&bs_macro_{}",
            map.macros
                .iter()
                .position(|m| m.id == *macro_id)
                .ok_or_else(|| format!("Unknown macro {macro_id}"))?
        ),
        KeyBinding::Transparent => "&trans".into(),
        KeyBinding::None => "&none".into(),
    })
}
/// Identifies a binding outside the layer being removed.
#[derive(Debug, PartialEq, Eq)]
pub enum LayerReference {
    Key {
        layer: usize,
        key_id: String,
    },
    Encoder {
        layer: usize,
        encoder_id: String,
        direction: EncoderDirection,
    },
    MacroStep {
        item: usize,
        step: usize,
    },
}

impl KeyBinding {
    fn targets_layer(&self, id: &str) -> bool {
        match self {
            Self::LayerTap { layer_id, .. }
            | Self::MomentaryLayer { layer_id }
            | Self::ToggleLayer { layer_id }
            | Self::ToLayer { layer_id }
            | Self::StickyLayer { layer_id } => layer_id == id,
            _ => false,
        }
    }
}

impl MacroStep {
    fn binding(&self) -> Option<&KeyBinding> {
        match self {
            Self::Tap { binding } | Self::Press { binding } | Self::Release { binding } => {
                Some(binding)
            }
            Self::Wait { .. } => None,
        }
    }
}

fn layer_bindings(
    layer: &KeymapLayer,
) -> impl Iterator<Item = (&str, Option<EncoderDirection>, &KeyBinding)> {
    layer
        .bindings
        .iter()
        .map(|(id, binding)| (id.as_str(), None, binding))
        .chain(layer.sensors.iter().flat_map(|(id, encoder)| {
            [
                (
                    id.as_str(),
                    Some(EncoderDirection::Clockwise),
                    &encoder.clockwise,
                ),
                (
                    id.as_str(),
                    Some(EncoderDirection::Counterclockwise),
                    &encoder.counterclockwise,
                ),
            ]
        }))
}

impl KeymapConfiguration {
    pub fn layer_references<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Iterator<Item = (LayerReference, &'a KeyBinding)> + 'a {
        let layers = self
            .layers
            .iter()
            .enumerate()
            .filter(move |(_, layer)| layer.id != id)
            .flat_map(move |(layer, value)| {
                layer_bindings(value)
                    .filter(move |(_, _, binding)| binding.targets_layer(id))
                    .map(move |(key, direction, binding)| {
                        let location = match direction {
                            None => LayerReference::Key {
                                layer,
                                key_id: key.to_owned(),
                            },
                            Some(direction) => LayerReference::Encoder {
                                layer,
                                encoder_id: key.to_owned(),
                                direction,
                            },
                        };
                        (location, binding)
                    })
            });
        let macros = self.macros.iter().enumerate().flat_map(move |(item, mac)| {
            mac.steps
                .iter()
                .enumerate()
                .filter_map(move |(step, step_value)| {
                    let binding = step_value
                        .binding()
                        .filter(|binding| binding.targets_layer(id))?;
                    Some((LayerReference::MacroStep { item, step }, binding))
                })
        });
        layers.chain(macros)
    }

    pub fn rewrite_layer_references(&mut self, id: &str, replacement_id: &str) {
        let locations: Vec<_> = self
            .layer_references(id)
            .map(|(location, _)| location)
            .collect();
        for location in locations {
            let binding =
                match location {
                    LayerReference::Key { layer, key_id } => {
                        self.layers[layer].bindings.get_mut(&key_id)
                    }
                    LayerReference::Encoder {
                        layer,
                        encoder_id,
                        direction,
                    } => self.layers[layer]
                        .sensors
                        .get_mut(&encoder_id)
                        .map(|encoder| match direction {
                            EncoderDirection::Clockwise => &mut encoder.clockwise,
                            EncoderDirection::Counterclockwise => &mut encoder.counterclockwise,
                        }),
                    LayerReference::MacroStep { item, step } => {
                        match &mut self.macros[item].steps[step] {
                            MacroStep::Tap { binding }
                            | MacroStep::Press { binding }
                            | MacroStep::Release { binding } => Some(binding),
                            MacroStep::Wait { .. } => None,
                        }
                    }
                };
            if let Some(
                KeyBinding::LayerTap { layer_id, .. }
                | KeyBinding::MomentaryLayer { layer_id }
                | KeyBinding::ToggleLayer { layer_id }
                | KeyBinding::ToLayer { layer_id }
                | KeyBinding::StickyLayer { layer_id },
            ) = binding
            {
                replacement_id.clone_into(layer_id);
            }
        }
    }
}

pub fn validate(map: &KeymapConfiguration) -> Result<(), String> {
    if map.layers.is_empty() || map.layers.len() > 32 {
        return Err("Keymap needs 1–32 layers".into());
    }
    let mut ids = BTreeSet::new();
    for layer in &map.layers {
        if !identifier(&layer.id) || !name(&layer.name) || !ids.insert(&layer.id) {
            return Err("Layers need unique ids and valid names of 1–32 characters".into());
        }
        for (_, _, binding) in layer_bindings(layer) {
            zmk_binding(binding, map)?;
        }
    }
    ids.clear();
    if map.macros.len() > 128 {
        return Err("At most 128 macros are supported".into());
    }
    for mac in &map.macros {
        if !identifier(&mac.id)
            || !name(&mac.name)
            || !ids.insert(&mac.id)
            || mac.steps.is_empty()
            || mac.steps.len() > 128
            || mac.tap_ms > 10000
            || mac.wait_ms > 10000
        {
            return Err(
                "Macros require unique ids, a name, 1–128 steps and timings within 10000 ms".into(),
            );
        }
        let cells: usize = mac
            .steps
            .iter()
            .map(|step| {
                if matches!(step, MacroStep::Wait { .. }) {
                    4
                } else {
                    2
                }
            })
            .sum();
        if cells > 256 {
            return Err("Macro exceeds ZMK's 256 expanded binding limit".into());
        }
        for step in &mac.steps {
            if let Some(binding) = step.binding() {
                if matches!(binding, KeyBinding::Macro { .. }) {
                    return Err("Nested macro calls are not supported".into());
                }
                zmk_binding(binding, map)?;
            } else if matches!(step, MacroStep::Wait { ms } if *ms > 10000) {
                return Err("Macro wait exceeds 10000 ms".into());
            }
        }
    }
    Ok(())
}
fn zmk_layer_bindings(
    map: &KeymapConfiguration,
    keys: &[String],
    legacy: &[String],
    index: usize,
) -> Result<Vec<String>, String> {
    let layer = map
        .layers
        .get(index)
        .ok_or_else(|| format!("Unknown layer index {index}"))?;
    keys.iter()
        .enumerate()
        .map(|(position, id)| match layer.bindings.get(id) {
            Some(binding) => zmk_binding(binding, map),
            None if index == 0 => Ok(legacy
                .get(position)
                .cloned()
                .unwrap_or_else(|| "&none".into())),
            None => Ok("&trans".into()),
        })
        .collect()
}

fn zmk_layer_node(index: usize, name: &str, bindings: &str, sensor: &str) -> String {
    format!("layer_{index} {{ label = \"{name}\"; bindings = <{bindings}>; {sensor} }};")
}

/// Render the key bindings for a layer using the firmware matrix order.
/// Legacy bindings, when present, must be in the same order as the keys.
pub fn zmk_layer_preview(
    map: &KeymapConfiguration,
    keys: &[String],
    legacy: &[String],
    layer_index: usize,
) -> Result<String, String> {
    validate(map)?;
    let values = zmk_layer_bindings(map, keys, legacy, layer_index)?;
    let layer = &map.layers[layer_index];
    let bindings = if values.len() > 6 {
        let rows = values
            .chunks(6)
            .map(|row| row.join(" "))
            .collect::<Vec<_>>();
        format!("\n  {}\n", rows.join("\n  "))
    } else {
        values.join(" ")
    };
    Ok(zmk_layer_node(layer_index, &layer.name, &bindings, ""))
}

pub fn source(
    map: &KeymapConfiguration,
    keys: &[String],
    legacy: &[String],
    encoders: &[String],
) -> Result<String, String> {
    validate(map)?;
    let mut nodes = String::new();
    for (i, mac) in map.macros.iter().enumerate() {
        let steps = mac
            .steps
            .iter()
            .map(|step| {
                Ok(match step {
                    MacroStep::Wait { ms } => format!(
                        "<&macro_wait_time {ms}>, <&macro_press &none>, <&macro_wait_time {}>",
                        mac.wait_ms
                    ),
                    MacroStep::Tap { binding: b } => {
                        format!("<&macro_tap>, <{}>", zmk_binding(b, map)?)
                    }
                    MacroStep::Press { binding: b } => {
                        format!("<&macro_press>, <{}>", zmk_binding(b, map)?)
                    }
                    MacroStep::Release { binding: b } => {
                        format!("<&macro_release>, <{}>", zmk_binding(b, map)?)
                    }
                })
            })
            .collect::<Result<Vec<_>, String>>()?
            .join(", ");
        nodes += &format!(
            "bs_macro_{i}: bs_macro_{i} {{ compatible = \"zmk,behavior-macro\"; #binding-cells = <0>; tap-ms = <{}>; wait-ms = <{}>; bindings = {steps}; }};\n",
            mac.tap_ms, mac.wait_ms
        );
    }
    let mut layers = String::new();
    for (i, layer) in map.layers.iter().enumerate() {
        let values = zmk_layer_bindings(map, keys, legacy, i)?.join(" ");
        let mut sensors = vec![];
        for (j, id) in encoders.iter().enumerate() {
            let default = EncoderBinding {
                clockwise: KeyBinding::None,
                counterclockwise: KeyBinding::None,
            };
            let b = layer.sensors.get(id).unwrap_or(&default);
            let label = format!("bs_sensor_{i}_{j}");
            nodes += &format!(
                "{label}: {label} {{ compatible = \"zmk,behavior-sensor-rotate\"; #sensor-binding-cells = <0>; bindings = <{}>, <{}>; }};\n",
                zmk_binding(&b.clockwise, map)?,
                zmk_binding(&b.counterclockwise, map)?
            );
            sensors.push(format!("&{label}"));
        }
        let sensor = if sensors.is_empty() {
            String::new()
        } else {
            format!("sensor-bindings = <{}>;", sensors.join(" "))
        };
        layers += &zmk_layer_node(i, &layer.name, &values, &sensor);
        layers.push('\n');
    }
    Ok(format!(
        "#include <behaviors.dtsi>\n#include <dt-bindings/zmk/keys.h>\n/ {{ behaviors {{ {nodes} }}; keymap {{ compatible = \"zmk,keymap\"; {layers} }}; }};\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_uses_export_bindings_in_firmware_matrix_order() {
        let mut map = KeymapConfiguration::default();
        map.layers.push(KeymapLayer {
            id: "nav".into(),
            name: "Navigation".into(),
            bindings: BTreeMap::new(),
            sensors: BTreeMap::new(),
        });
        map.macros.push(KeymapMacro {
            id: "greeting".into(),
            name: "Greeting".into(),
            steps: vec![MacroStep::Tap {
                binding: KeyBinding::KeyPress {
                    keycode: "H".into(),
                },
            }],
            tap_ms: 40,
            wait_ms: 40,
        });
        let cases = [
            (
                "z",
                KeyBinding::ModTap {
                    hold: "LSHIFT".into(),
                    tap: "ENTER".into(),
                },
                "&mt LSHIFT ENTER",
            ),
            (
                "a",
                KeyBinding::LayerTap {
                    layer_id: "nav".into(),
                    tap: "SPACE".into(),
                },
                "&lt 1 SPACE",
            ),
            (
                "q",
                KeyBinding::MomentaryLayer {
                    layer_id: "nav".into(),
                },
                "&mo 1",
            ),
            (
                "b",
                KeyBinding::Macro {
                    macro_id: "greeting".into(),
                },
                "&bs_macro_0",
            ),
            ("c", KeyBinding::Transparent, "&trans"),
        ];
        let mut keys = Vec::new();
        for (id, binding, expected) in cases {
            assert_eq!(zmk_binding(&binding, &map).unwrap(), expected);
            map.layers[0].bindings.insert(id.into(), binding);
            keys.push(id.into());
        }
        keys.push("legacy".into());
        let mut legacy = vec!["&none".into(); keys.len()];
        legacy[5] = "&kp F1".into();
        map.layers[1].bindings.insert("a".into(), KeyBinding::None);
        let export = source(&map, &keys, &legacy, &[]).unwrap();
        for (index, label, expected) in [
            (
                0,
                "Base",
                "&mt LSHIFT ENTER &lt 1 SPACE &mo 1 &bs_macro_0 &trans &kp F1",
            ),
            (1, "Navigation", "&trans &none &trans &trans &trans &trans"),
        ] {
            let preview = zmk_layer_preview(&map, &keys, &legacy, index).unwrap();
            assert!(preview.starts_with(&format!("layer_{index} {{ label = \"{label}\";")));
            assert!(preview.contains(&format!("bindings = <{expected}>;")));
            assert!(export.contains(&preview));
        }
        assert!(zmk_layer_preview(&map, &keys, &legacy, 2).is_err());
    }
}
