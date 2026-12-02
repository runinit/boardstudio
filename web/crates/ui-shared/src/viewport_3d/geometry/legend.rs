use super::keycap::{KEYCAP_TOP_GRID, KeycapTop};
use super::{PrismPlacement, glyph};
use boardstudio_model::model::{KeyBinding, KeycapKeySettings, ProjectDoc};
use std::{borrow::Cow, collections::BTreeMap};

pub(super) const LEGEND_LIFT_MM: f32 = 0.04;

/// Split an ink rectangle along the cap's grid and diagonals. Each resulting
/// triangle stays on a single rendered dish plane, including along its edges.
fn push_legend_rect(
    mesh: &mut (Vec<f32>, Vec<f32>),
    top: &KeycapTop,
    placement: PrismPlacement,
    [left, bottom, right, upper]: [f32; 4],
) {
    for iy in 0..KEYCAP_TOP_GRID {
        let (v0, v1) = (
            KeycapTop::grid_coordinate(iy),
            KeycapTop::grid_coordinate(iy + 1),
        );
        let (bottom, upper) = (bottom.max(v0), upper.min(v1));
        if bottom >= upper {
            continue;
        }
        for ix in 0..KEYCAP_TOP_GRID {
            let (u0, u1) = (
                KeycapTop::grid_coordinate(ix),
                KeycapTop::grid_coordinate(ix + 1),
            );
            let (left, right) = (left.max(u0), right.min(u1));
            if left >= right {
                continue;
            }
            let corners = [
                [left, bottom],
                [right, bottom],
                [right, upper],
                [left, upper],
            ]
            .map(|[u, v]| [(u - u0) / (u1 - u0), (v - v0) / (v1 - v0)]);
            let z00 = top.height(u0, v0);
            let z11 = top.height(u1, v1);
            for side in [1.0, -1.0] {
                let diagonal = |[x, y]: [f32; 2]| side * (x - y);
                if corners.iter().all(|&point| diagonal(point) <= 0.0) {
                    continue;
                }
                let mut polygon = Vec::with_capacity(5);
                for (index, &a) in corners.iter().enumerate() {
                    let b = corners[(index + 1) % corners.len()];
                    let (da, db) = (diagonal(a), diagonal(b));
                    if da >= 0.0 {
                        polygon.push(a);
                    }
                    if da * db < 0.0 {
                        let t = da / (da - db);
                        polygon.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                    }
                }
                for edge in polygon[1..].windows(2) {
                    let [a, b, c] = [polygon[0], edge[0], edge[1]];
                    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                    // A stroke corner on the diagonal can leave a roundoff sliver.
                    if area <= f32::EPSILON {
                        continue;
                    }
                    let mut triangle = [a, b, c];
                    if top.dir < 0.0 {
                        triangle.swap(1, 2);
                    }
                    for [x, y] in triangle {
                        let z = if side > 0.0 {
                            (1.0 - x) * z00 + (x - y) * top.height(u1, v0) + y * z11
                        } else {
                            (1.0 - y) * z00 + (y - x) * top.height(u0, v1) + x * z11
                        };
                        let (position, normal) = top.vertex(
                            placement,
                            u0 + x * (u1 - u0),
                            v0 + y * (v1 - v0),
                            z + top.dir * LEGEND_LIFT_MM,
                        );
                        mesh.0.extend(position);
                        mesh.1.extend(normal);
                    }
                }
            }
        }
    }
}

pub(super) fn keycap_legend_mesh(
    legend: &str,
    top: &KeycapTop,
    placement: PrismPlacement,
) -> (Vec<f32>, Vec<f32>) {
    const MAX_CHARS: usize = 12;
    const CELL_ASPECT: f32 = 0.72;
    let count = legend.chars().take(MAX_CHARS).count();
    let columns = count as f32 * 6.0 - 1.0;
    let cell = (5.2_f32 / 7.0)
        .min(top.half_depth * 1.4 / 7.0)
        .min(top.half_width * 1.6 / (columns * CELL_ASPECT));
    let w = cell * CELL_ASPECT / top.half_width;
    let h = cell / top.half_depth;
    let mut mesh = (Vec::new(), Vec::new());
    for (index, character) in legend.chars().take(MAX_CHARS).enumerate() {
        for (row, bits) in glyph::glyph(character).into_iter().enumerate() {
            let upper = (3.5 - row as f32) * h;
            let ink = |column| column < 5 && bits & (16_u8 >> column) != 0;
            let mut column = 0;
            while column < 5 {
                if !ink(column) {
                    column += 1;
                    continue;
                }
                let start = column;
                while ink(column) {
                    column += 1;
                }
                let x = |column: i32| {
                    // Viewed from the back, the part's local X runs right to left.
                    (index as f32 * 6.0 + column as f32 - columns * 0.5) * w * top.dir
                };
                let (a, b) = (x(start), x(column));
                push_legend_rect(
                    &mut mesh,
                    top,
                    placement,
                    [a.min(b), upper - h, a.max(b), upper],
                );
            }
        }
    }
    mesh
}

fn keycode_legend(code: &str) -> &str {
    match code {
        "SPACE" | "SPACEBAR" => "SPC",
        "ENTER" | "RETURN" => "ENT",
        "ESCAPE" => "ESC",
        "BACKSPACE" => "BSPC",
        "DELETE" => "DEL",
        "CAPSLOCK" | "CAPS" => "CAPS",
        "LSHFT" | "RSHFT" | "LEFT_SHIFT" | "RIGHT_SHIFT" => "SHFT",
        "LCTRL" | "RCTRL" | "LEFT_CONTROL" | "RIGHT_CONTROL" => "CTRL",
        "LALT" | "RALT" | "LEFT_ALT" | "RIGHT_ALT" => "ALT",
        "LGUI" | "RGUI" | "LEFT_GUI" | "RIGHT_GUI" => "GUI",
        "MINUS" => "-",
        "EQUAL" => "=",
        "LBKT" | "LEFT_BRACKET" => "[",
        "RBKT" | "RIGHT_BRACKET" => "]",
        "BSLH" | "BACKSLASH" => "\\",
        "SEMI" | "SEMICOLON" => ";",
        "SQT" | "SINGLE_QUOTE" | "APOSTROPHE" => "'",
        "COMMA" => ",",
        "DOT" | "PERIOD" => ".",
        "FSLH" | "SLASH" => "/",
        "GRAVE" => "`",
        "UP" | "UP_ARROW" => "↑",
        "DOWN" | "DOWN_ARROW" => "↓",
        "LEFT" | "LEFT_ARROW" => "←",
        "RIGHT" | "RIGHT_ARROW" => "→",
        value if matches!(value.as_bytes(), [b'N', b'0'..=b'9']) => &value[1..],
        value => value,
    }
}

pub(in crate::viewport_3d) fn legacy_key_bindings<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> Option<&'a BTreeMap<String, String>> {
    document
        .hardware
        .as_ref()?
        .board(board_id)
        .map(|board| &board.key_bindings)
}

pub(in crate::viewport_3d) fn procedural_legend<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
    part_id: &str,
    key: Option<&'a KeycapKeySettings>,
) -> Option<Cow<'a, str>> {
    let legend = if let Some(legend) = key.and_then(|key| key.legend.as_deref()) {
        Cow::Borrowed(legend.trim())
    } else if let Some(map) = &document.keymap
        && let Some(binding) = map
            .layers
            .first()
            .and_then(|layer| layer.bindings.get(part_id))
    {
        match binding {
            KeyBinding::KeyPress { keycode } | KeyBinding::StickyKey { keycode } => {
                Cow::Borrowed(keycode_legend(keycode))
            }
            KeyBinding::ModTap { tap, .. } | KeyBinding::LayerTap { tap, .. } => {
                Cow::Borrowed(keycode_legend(tap))
            }
            KeyBinding::MomentaryLayer { layer_id }
            | KeyBinding::ToggleLayer { layer_id }
            | KeyBinding::ToLayer { layer_id }
            | KeyBinding::StickyLayer { layer_id } => {
                let index = map.layers.iter().position(|layer| layer.id == *layer_id)?;
                match (binding, layer_id.as_str()) {
                    (KeyBinding::MomentaryLayer { .. }, "lower") => Cow::Borrowed("LWR"),
                    (KeyBinding::MomentaryLayer { .. }, "raise") => Cow::Borrowed("RSE"),
                    (KeyBinding::MomentaryLayer { .. }, _) => Cow::Owned(format!("MO{index}")),
                    (KeyBinding::ToggleLayer { .. }, _) => Cow::Owned(format!("TG{index}")),
                    (KeyBinding::ToLayer { .. }, _) => Cow::Owned(format!("TO{index}")),
                    _ => Cow::Owned(format!("SL{index}")),
                }
            }
            KeyBinding::Macro { .. } => Cow::Borrowed("MAC"),
            KeyBinding::Transparent | KeyBinding::None => return None,
        }
    } else {
        let code = legacy_key_bindings(document, board_id)?
            .get(part_id)?
            .strip_prefix("&kp ")?;
        Cow::Borrowed(keycode_legend(code))
    };
    (!legend.is_empty()).then_some(legend)
}

/// The palette role of a key, from its base-layer binding (typed first, then legacy).
pub(super) fn key_role(
    document: &ProjectDoc,
    board_id: &str,
    part_id: &str,
) -> boardstudio_model::keycaps::KeycapKeyRole {
    boardstudio_model::keycaps::classify_key_role(
        document
            .keymap
            .as_ref()
            .and_then(|map| map.layers.first())
            .and_then(|layer| layer.bindings.get(part_id)),
        legacy_key_bindings(document, board_id)
            .and_then(|bindings| bindings.get(part_id))
            .map(String::as_str),
    )
}

pub(super) fn legend_color<'a>(configured: Option<&'a str>, cap_color: &str) -> &'a str {
    if let Some(color) = configured {
        return color;
    }

    fn luminance(color: &str) -> Option<f32> {
        let hex = color.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let linear = |start| {
            let s = f32::from(u8::from_str_radix(&hex[start..start + 2], 16).ok()?) / 255.0;
            Some(if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            })
        };
        Some(0.2126 * linear(0)? + 0.7152 * linear(2)? + 0.0722 * linear(4)?)
    }

    let cap = luminance(cap_color).unwrap_or(1.0);
    let contrast = |ink: f32| (cap.max(ink) + 0.05) / (cap.min(ink) + 0.05);
    // Choose the studio neutral with greater contrast against the actual cap.
    const DARK: &str = "#2a3444";
    const LIGHT: &str = "#f1f5f9";
    if contrast(luminance(DARK).unwrap_or(0.0)) >= contrast(luminance(LIGHT).unwrap_or(1.0)) {
        DARK
    } else {
        LIGHT
    }
}
