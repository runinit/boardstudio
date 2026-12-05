//! Keycap colorway presets and the key-role palette shared by the 2D Keycaps
//! view, the 3D procedural keycaps and the CAD `KeycapSpec`, so the three
//! consumers cannot drift apart.
use crate::keymap::KeyBinding;
use crate::model::{Part, PartDefinition, Vec2};

/// A cap colour and the legend colour printed on it.
pub type CapInk = (&'static str, &'static str);

/// One colorway: the standard pair plus distinct pairs for function and homing keys.
pub struct ColorwayPreset {
    pub name: &'static str,
    pub cap: &'static str,
    pub legend: &'static str,
    pub function: CapInk,
    pub homing: CapInk,
    pub chips: [&'static str; 4],
}

/// The colorway of a default board; not offered as a preset button.
pub const STUDIO_DEFAULT: ColorwayPreset = ColorwayPreset {
    name: "Studio Default",
    cap: "#e8e4dc",
    legend: "#202630",
    function: ("#d4cfc4", "#202630"),
    homing: ("#3f5d7d", "#f5f7fa"),
    chips: ["#e8e4dc", "#d4cfc4", "#3f5d7d", "#202630"],
};

pub const COLORWAY_PRESETS: [ColorwayPreset; 8] = [
    ColorwayPreset {
        name: "Graphite Lab",
        cap: "#252a32",
        legend: "#edf1f7",
        function: ("#3a414d", "#edf1f7"),
        homing: ("#8e5aa5", "#ffffff"),
        chips: ["#252a32", "#3a414d", "#8e5aa5", "#edf1f7"],
    },
    ColorwayPreset {
        name: "Botanical Teal",
        cap: "#397568",
        legend: "#f5f7f6",
        function: ("#1e2a28", "#d8e4df"),
        homing: ("#d8e4df", "#1e2a28"),
        chips: ["#397568", "#599184", "#d8e4df", "#1e2a28"],
    },
    ColorwayPreset {
        name: "Dolch Dark",
        cap: "#2d3035",
        legend: "#e6e8ec",
        function: ("#5a5f66", "#ffffff"),
        homing: ("#b89660", "#2d3035"),
        chips: ["#2d3035", "#5a5f66", "#b89660", "#e6e8ec"],
    },
    ColorwayPreset {
        name: "Terminal",
        cap: "#1d2420",
        legend: "#7fd696",
        function: ("#2f4739", "#9ee6b2"),
        homing: ("#5ca874", "#1d2420"),
        chips: ["#1d2420", "#2f4739", "#5ca874", "#9ee6b2"],
    },
    ColorwayPreset {
        name: "Porcelain",
        cap: "#ece8df",
        legend: "#182331",
        function: ("#d4cfc4", "#182331"),
        homing: ("#55718f", "#ffffff"),
        chips: ["#ece8df", "#d4cfc4", "#55718f", "#182331"],
    },
    ColorwayPreset {
        name: "Orchid Dusk",
        cap: "#3d2f45",
        legend: "#f3e8f8",
        function: ("#694a78", "#f3e8f8"),
        homing: ("#c27ba0", "#2a1f30"),
        chips: ["#3d2f45", "#694a78", "#c27ba0", "#f3e8f8"],
    },
    ColorwayPreset {
        name: "Red Clay",
        cap: "#8c4a3c",
        legend: "#f7efe8",
        function: ("#262322", "#e6d4c3"),
        homing: ("#4f6d5c", "#f7efe8"),
        chips: ["#e6d4c3", "#8c4a3c", "#4f6d5c", "#262322"],
    },
    ColorwayPreset {
        name: "North Coast",
        cap: "#29445c",
        legend: "#f0f5fa",
        function: ("#3f6485", "#ffffff"),
        homing: ("#d69d52", "#10202e"),
        chips: ["#dce6ef", "#6286a3", "#d69d52", "#29445c"],
    },
];

/// The colorway whose standard pair equals `cap`/`legend` (case-insensitive).
pub fn preset_for(cap: &str, legend: &str) -> Option<&'static ColorwayPreset> {
    const DEFAULT: &ColorwayPreset = &STUDIO_DEFAULT;
    std::iter::once(DEFAULT)
        .chain(COLORWAY_PRESETS.iter())
        .find(|preset| {
            preset.cap.eq_ignore_ascii_case(cap) && preset.legend.eq_ignore_ascii_case(legend)
        })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum KeycapKeyRole {
    #[default]
    Standard,
    Homing,
    Function,
}

const HOMING: [&str; 2] = ["F", "J"];
const FUNCTION_NAMED: [&str; 40] = [
    "LSHFT",
    "RSHFT",
    "LSHIFT",
    "RSHIFT",
    "LCTRL",
    "RCTRL",
    "LCTL",
    "RCTL",
    "LALT",
    "RALT",
    "LGUI",
    "RGUI",
    "LCMD",
    "RCMD",
    "LWIN",
    "RWIN",
    "CAPS",
    "CAPSLOCK",
    "ESC",
    "ESCAPE",
    "TAB",
    "ENTER",
    "RET",
    "RETURN",
    "BSPC",
    "BACKSPACE",
    "DEL",
    "DELETE",
    "INS",
    "INSERT",
    "HOME",
    "END",
    "PG_UP",
    "PG_DN",
    "UP",
    "DOWN",
    "LEFT",
    "RIGHT",
    "PSCRN",
    "MENU",
];
const FUNCTION_EXTRA: [&str; 9] = [
    "SLCK",
    "PAUSE_BREAK",
    "K_APP",
    "UP_ARROW",
    "DOWN_ARROW",
    "LEFT_ARROW",
    "RIGHT_ARROW",
    "SYS_RESET",
    "BOOTLOADER",
];
const FUNCTION_PREFIXES: [&str; 3] = ["C_", "BT_", "OUT_"];

fn keycode_role(keycode: &str) -> KeycapKeyRole {
    let code = keycode.trim().to_ascii_uppercase();
    if HOMING.contains(&code.as_str()) {
        return KeycapKeyRole::Homing;
    }
    let function_key = code
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n));
    if function_key
        || FUNCTION_NAMED.contains(&code.as_str())
        || FUNCTION_EXTRA.contains(&code.as_str())
        || FUNCTION_PREFIXES
            .iter()
            .any(|prefix| code.starts_with(prefix))
    {
        KeycapKeyRole::Function
    } else {
        KeycapKeyRole::Standard
    }
}

/// Homing wins over function so a home-row mod keeps its landmark colour.
fn tap_role(tap: &str, otherwise: KeycapKeyRole) -> KeycapKeyRole {
    match keycode_role(tap) {
        KeycapKeyRole::Homing => KeycapKeyRole::Homing,
        _ => otherwise,
    }
}

fn legacy_role(binding: &str) -> KeycapKeyRole {
    let mut parts = binding.split_whitespace();
    match parts.next() {
        Some("&kp" | "&sk") => parts.next().map_or(KeycapKeyRole::Standard, keycode_role),
        Some("&mt") => parts.nth(1).map_or(KeycapKeyRole::Function, |tap| {
            tap_role(tap, KeycapKeyRole::Function)
        }),
        Some("&lt") => parts.nth(1).map_or(KeycapKeyRole::Function, |tap| {
            tap_role(tap, KeycapKeyRole::Function)
        }),
        Some(
            "&mo" | "&tog" | "&to" | "&sl" | "&bt" | "&out" | "&sys_reset" | "&bootloader"
            | "&studio_unlock",
        ) => KeycapKeyRole::Function,
        Some(name) if name.starts_with("&macro") => KeycapKeyRole::Function,
        _ => KeycapKeyRole::Standard,
    }
}

/// Role of a key from its base-layer binding. A typed keymap binding wins over
/// the legacy hardware binding string; no binding is a standard key.
pub fn classify_key_role(binding: Option<&KeyBinding>, legacy: Option<&str>) -> KeycapKeyRole {
    match binding {
        Some(KeyBinding::KeyPress { keycode } | KeyBinding::StickyKey { keycode }) => {
            keycode_role(keycode)
        }
        Some(KeyBinding::ModTap { tap, .. } | KeyBinding::LayerTap { tap, .. }) => {
            tap_role(tap, KeycapKeyRole::Function)
        }
        Some(
            KeyBinding::MomentaryLayer { .. }
            | KeyBinding::ToggleLayer { .. }
            | KeyBinding::ToLayer { .. }
            | KeyBinding::StickyLayer { .. }
            | KeyBinding::Macro { .. },
        ) => KeycapKeyRole::Function,
        Some(KeyBinding::Transparent | KeyBinding::None) => KeycapKeyRole::Standard,
        None => legacy.map_or(KeycapKeyRole::Standard, legacy_role),
    }
}

fn channel(hex: &str, start: usize) -> Option<f64> {
    let s = f64::from(u8::from_str_radix(hex.get(start..start + 2)?, 16).ok()?) / 255.0;
    Some(if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    })
}

fn luminance(color: &str) -> Option<f64> {
    let hex = color.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    Some(0.2126 * channel(hex, 0)? + 0.7152 * channel(hex, 2)? + 0.0722 * channel(hex, 4)?)
}

/// WCAG 2 contrast ratio between two `#RRGGBB` colours; `None` if either is malformed.
pub fn contrast_ratio(a: &str, b: &str) -> Option<f64> {
    let (a, b) = (luminance(a)?, luminance(b)?);
    Some((a.max(b) + 0.05) / (a.min(b) + 0.05))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedKeycapColors {
    pub cap: String,
    pub legend: String,
}

const INK_DARK: &str = "#182331";
const INK_LIGHT: &str = "#ffffff";

/// The cap and legend colour of one key. A per-key `key_cap` overrides the cap;
/// the role legend is kept while it stays readable (>= 4.5:1) on that cap,
/// else the better of a dark and a light ink is used.
pub fn resolve_keycap_colors(
    board_cap: &str,
    board_legend: &str,
    key_cap: Option<&str>,
    role: KeycapKeyRole,
) -> ResolvedKeycapColors {
    let (role_cap, role_legend) = match (preset_for(board_cap, board_legend), role) {
        (Some(preset), KeycapKeyRole::Function) => preset.function,
        (Some(preset), KeycapKeyRole::Homing) => preset.homing,
        _ => (board_cap, board_legend),
    };
    let Some(cap) = key_cap else {
        return ResolvedKeycapColors {
            cap: role_cap.into(),
            legend: role_legend.into(),
        };
    };
    let readable = |ink: &str| contrast_ratio(cap, ink).is_some_and(|ratio| ratio >= 4.5);
    let legend = if readable(role_legend) {
        role_legend
    } else if contrast_ratio(cap, INK_DARK) >= contrast_ratio(cap, INK_LIGHT) {
        INK_DARK
    } else {
        INK_LIGHT
    };
    ResolvedKeycapColors {
        cap: cap.into(),
        legend: legend.into(),
    }
}

/// Center-to-center key pitch in mm; each units axis spans one pitch per unit.
pub const KEYCAP_PITCH_MM: f64 = 19.05;
/// Inter-key gap in mm subtracted from each units-scaled axis.
pub const KEYCAP_GAP_MM: f64 = 0.85;
/// Display size of a 1u cap, and the fallback when no envelope is authored.
pub const DEFAULT_KEYCAP_MM: f64 = 18.2;

/// The display size of `part`'s keycap in millimetres, shared by the 2D
/// Keycaps view, the 3D procedural keycaps and the CAD `KeycapSpec`.
/// Authored `units` scale by the 19.05 mm pitch minus the 0.85 mm gap;
/// non-finite or non-positive units fall back like `None` to the part
/// envelope, then the definition envelope, then the default 1u cap.
pub fn keycap_display_size(
    part: &Part,
    definition: Option<&PartDefinition>,
    units: Option<Vec2>,
) -> Vec2 {
    if let Some(units) = units.filter(|units| units.is_finite() && units.x > 0.0 && units.y > 0.0) {
        Vec2 {
            x: units.x * KEYCAP_PITCH_MM - KEYCAP_GAP_MM,
            y: units.y * KEYCAP_PITCH_MM - KEYCAP_GAP_MM,
        }
    } else {
        part.keycap
            .or_else(|| definition.and_then(|definition| definition.keycap))
            .unwrap_or(Vec2 {
                x: DEFAULT_KEYCAP_MM,
                y: DEFAULT_KEYCAP_MM,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeycapKeyRole::*;

    fn kp(code: &str) -> KeyBinding {
        KeyBinding::KeyPress {
            keycode: code.into(),
        }
    }

    #[test]
    fn roles_follow_the_base_binding() {
        for (binding, role) in [
            (kp("F"), Homing),
            (kp("j"), Homing),
            (kp("A"), Standard),
            (kp("SPACE"), Standard),
            (kp("N1"), Standard),
            (kp("TAB"), Function),
            (kp("ESC"), Function),
            (kp("RET"), Function),
            (kp("LSHFT"), Function),
            (kp("F5"), Function),
            (kp("F24"), Function),
            (kp("F25"), Standard),
            (kp("UP_ARROW"), Function),
            (kp("C_VOL_UP"), Function),
            (
                KeyBinding::MomentaryLayer {
                    layer_id: "lower".into(),
                },
                Function,
            ),
            (
                KeyBinding::ModTap {
                    hold: "LSHFT".into(),
                    tap: "F".into(),
                },
                Homing,
            ),
            (
                KeyBinding::ModTap {
                    hold: "LSHFT".into(),
                    tap: "A".into(),
                },
                Function,
            ),
            (KeyBinding::Transparent, Standard),
            (KeyBinding::None, Standard),
        ] {
            assert_eq!(classify_key_role(Some(&binding), None), role, "{binding:?}");
        }
        for (legacy, role) in [
            ("&kp J", Homing),
            ("&kp Q", Standard),
            ("&kp ENTER", Function),
            ("&mo 1", Function),
            ("&mt LSHFT F", Homing),
            ("&trans", Standard),
        ] {
            assert_eq!(classify_key_role(None, Some(legacy)), role, "{legacy}");
        }
        assert_eq!(classify_key_role(None, None), Standard);
    }

    #[test]
    fn every_role_pair_is_readable_and_roles_are_distinct() {
        for preset in std::iter::once(&STUDIO_DEFAULT).chain(COLORWAY_PRESETS.iter()) {
            let pairs = [(preset.cap, preset.legend), preset.function, preset.homing];
            for (cap, legend) in pairs {
                let ratio = contrast_ratio(cap, legend).unwrap();
                assert!(ratio >= 4.5, "{} {cap}/{legend} is {ratio:.2}", preset.name);
            }
            assert!(
                pairs[0] != pairs[1] && pairs[0] != pairs[2] && pairs[1] != pairs[2],
                "{} roles must differ",
                preset.name
            );
        }
    }

    #[test]
    fn colour_precedence_is_key_then_role_then_board() {
        let preset = &COLORWAY_PRESETS[0];
        let resolve = |key, role| resolve_keycap_colors(preset.cap, preset.legend, key, role);
        assert_eq!(resolve(None, Standard).cap, preset.cap);
        assert_eq!(resolve(None, Homing).cap, preset.homing.0);
        assert_eq!(resolve(None, Function).legend, preset.function.1);
        // A per-key cap wins; its legend stays readable.
        let light = resolve(Some("#ffffff"), Homing);
        assert_eq!(light.cap, "#ffffff");
        assert!(contrast_ratio(&light.cap, &light.legend).unwrap() >= 4.5);
        // Custom board colours have no role palette.
        let custom = resolve_keycap_colors("#123456", "#abcdef", None, Homing);
        assert_eq!(
            (custom.cap.as_str(), custom.legend.as_str()),
            ("#123456", "#abcdef")
        );
    }

    fn sized_part(keycap: Option<Vec2>) -> Part {
        use crate::model::{Pose2, Side};
        Part {
            keycap,
            outline: None,
            id: "k".into(),
            definition_id: "def".into(),
            reference: "K1".into(),
            pose: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        }
    }

    fn sized_definition(keycap: Option<Vec2>) -> PartDefinition {
        use crate::model::PartKind;
        PartDefinition {
            hardware_profile: None,
            input_profile: None,
            id: "def".into(),
            name: "Switch".into(),
            kind: PartKind::Switch,
            keycap,
            envelope_source: None,
            kicad_source: None,
            terminals: std::collections::BTreeMap::new(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![],
            pads: vec![],
            models: None,
            generator: None,
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
        }
    }

    fn assert_size(size: Vec2, x: f64, y: f64) {
        assert!(
            (size.x - x).abs() < 1e-9 && (size.y - y).abs() < 1e-9,
            "got {size:?}, want ({x}, {y})"
        );
    }

    #[test]
    fn display_size_scales_authored_units_by_pitch_minus_gap() {
        let part = sized_part(None);
        for (units, x, y) in [
            ((1.0, 1.0), 18.2, 18.2),
            ((1.5, 1.0), 27.725, 18.2),
            ((2.0, 1.0), 37.25, 18.2),
            ((1.0, 2.0), 18.2, 37.25),
            ((6.25, 1.0), 118.2125, 18.2),
        ] {
            let size = keycap_display_size(
                &part,
                None,
                Some(Vec2 {
                    x: units.0,
                    y: units.1,
                }),
            );
            assert_size(size, x, y);
        }
    }

    #[test]
    fn display_size_prefers_units_then_part_then_definition_then_default() {
        let part_cap = Vec2 { x: 30.0, y: 12.0 };
        let def_cap = Vec2 { x: 17.0, y: 17.0 };
        let part = sized_part(Some(part_cap));
        let bare_part = sized_part(None);
        let definition = sized_definition(Some(def_cap));
        let bare_definition = sized_definition(None);
        let units = Some(Vec2 { x: 2.0, y: 1.0 });

        // Authored units win over both envelopes.
        assert_size(
            keycap_display_size(&part, Some(&definition), units),
            37.25,
            18.2,
        );
        // The part envelope wins over the definition envelope.
        assert_eq!(
            keycap_display_size(&part, Some(&definition), None),
            part_cap
        );
        // The definition envelope fills in for a bare part.
        assert_eq!(
            keycap_display_size(&bare_part, Some(&definition), None),
            def_cap
        );
        // No envelope anywhere falls back to the default 1u cap.
        assert_eq!(
            keycap_display_size(&bare_part, Some(&bare_definition), None),
            Vec2 { x: 18.2, y: 18.2 }
        );
        assert_eq!(
            keycap_display_size(&bare_part, None, None),
            Vec2 { x: 18.2, y: 18.2 }
        );
    }

    #[test]
    fn display_size_ignores_non_positive_or_non_finite_units() {
        let part_cap = Vec2 { x: 30.0, y: 12.0 };
        let part = sized_part(Some(part_cap));
        let bare_part = sized_part(None);
        let default = Vec2 { x: 18.2, y: 18.2 };
        for units in [
            Vec2 { x: 0.0, y: 1.0 },
            Vec2 { x: 1.0, y: 0.0 },
            Vec2 { x: -2.0, y: 1.0 },
            Vec2 { x: 1.0, y: -1.0 },
            Vec2 {
                x: f64::NAN,
                y: 1.0,
            },
            Vec2 {
                x: 1.0,
                y: f64::NAN,
            },
            Vec2 {
                x: f64::INFINITY,
                y: 1.0,
            },
            Vec2 {
                x: 1.0,
                y: f64::NEG_INFINITY,
            },
        ] {
            assert_eq!(
                keycap_display_size(&part, None, Some(units)),
                part_cap,
                "bad units {units:?} fall back to the part envelope"
            );
            assert_eq!(
                keycap_display_size(&bare_part, None, Some(units)),
                default,
                "bad units {units:?} fall back to the default cap"
            );
        }
    }
}
