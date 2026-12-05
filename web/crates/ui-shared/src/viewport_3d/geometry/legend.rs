use super::keycap::{KEYCAP_TOP_GRID, KeycapTop, PrismPlacement};
use boardstudio_model::model::{
    KeyBinding, KeycapKeySettings, KeycapSpec, ProjectDoc, Side, keycap_roof,
};
use boardstudio_web_host::renderer_host::LegendDecal;
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
};

pub(super) const LEGEND_LIFT_MM: f32 = 0.03;

pub(super) fn procedural_decal(
    owner_id: String,
    text: String,
    color: String,
    top: &KeycapTop,
    placement: PrismPlacement,
) -> LegendDecal {
    let half_cell = legend_half_size(top.half_width.into(), top.half_depth.into()) as f32;
    // Keep the cap's exact diagonals. Sampling a finer analytical grid would
    // sink below this coarse rendered dish even with the lift.
    decal_grid(
        owner_id,
        text,
        color,
        KEYCAP_TOP_GRID,
        top.dir < 0.0,
        |ix, iy| {
            let (u, v) = (
                KeycapTop::grid_coordinate(ix),
                KeycapTop::grid_coordinate(iy),
            );
            let (x, y) = (u * top.half_width, v * top.half_depth);
            (
                placement.apply(x, y, top.height(u, v) + top.dir * LEGEND_LIFT_MM),
                [
                    0.5 + x / (2.0 * half_cell),
                    0.5 - top.dir * y / (2.0 * half_cell),
                ],
            )
        },
    )
}

pub(in crate::viewport_3d) fn cad_decal(
    owner_id: &str,
    spec: &KeycapSpec,
    cap_positions: &[f32],
) -> Option<LegendDecal> {
    let text = spec.legend.trim();
    if text.is_empty() {
        return None;
    }
    let half_depth = spec.top_size.y * 0.5;
    let cell_size = 2.0 * legend_half_size(spec.top_size.x * 0.5, half_depth);
    let (sin, cos) = spec.pose.rotation.to_radians().sin_cos();
    let side = if spec.side == Side::Back { -1.0 } else { 1.0 };
    let slope = spec.tilt.to_radians().tan();
    let local_uv = |[x, y, _]: [f32; 3]| {
        let (x, y) = (f64::from(x) - spec.pose.at.x, f64::from(y) - spec.pose.at.y);
        // Invert CAD's placed_mesh: rotate about Z, then undo the back-side
        // reflection of local Y. Positive local Y is the top of the lettering.
        let (x, y) = (x * cos + y * sin, (-x * sin + y * cos) * side);
        [0.5 + x / cell_size, 0.5 - y / cell_size]
    };
    let roof_vertex = |[_, _, z]: [f32; 3], [u, v]: [f64; 2]| {
        let (x, y) = ((u - 0.5) * cell_size, (0.5 - v) * cell_size);
        let sag = keycap_roof::dish_sag(half_depth, spec.dish_depth, spec.spherical, x, y);
        let roof = keycap_roof::surface_z(spec.height, slope, y, sag);
        ((f64::from(z) - spec.z) * side - roof).abs() < 0.001
    };
    let mut decal = LegendDecal {
        owner_id: owner_id.to_owned(),
        text: text.to_owned(),
        color: spec.legend_color.clone(),
        positions: Vec::new(),
        uvs: Vec::new(),
        indices: Vec::new(),
    };
    let mut vertices = HashMap::new();
    // The worker already delivered the tessellated cap. Reuse its roof facets
    // under the cell: especially on wide spherical caps, the analytical dish
    // between vertices can sit more than the decal lift below the display mesh.
    for &[a, b, c] in cap_positions.as_chunks::<3>().0.as_chunks::<3>().0 {
        let points = [a, b, c];
        let uvs = points.map(local_uv);
        if (0..2)
            .any(|axis| uvs.iter().all(|uv| uv[axis] < 0.0) || uvs.iter().all(|uv| uv[axis] > 1.0))
            || !points
                .into_iter()
                .zip(uvs)
                .all(|(point, uv)| roof_vertex(point, uv))
        {
            continue;
        }
        for (point, uv) in points.into_iter().zip(uvs) {
            let index = vertices.entry(point.map(f32::to_bits)).or_insert_with(|| {
                let index = decal.positions.len() as u32;
                let [x, y, z] = point;
                decal
                    .positions
                    .push([x, y, z + side as f32 * LEGEND_LIFT_MM]);
                decal.uvs.push(uv.map(|coordinate| coordinate as f32));
                index
            });
            decal.indices.push(*index);
        }
    }
    (!decal.indices.is_empty()).then_some(decal)
}

fn legend_half_size(half_width: f64, half_depth: f64) -> f64 {
    // Square cells keep glyphs proportional on both 1u and wide caps.
    (half_width.min(half_depth) * 0.72).min(4.5)
}

fn decal_grid(
    owner_id: String,
    text: String,
    color: String,
    grid: usize,
    reverse_winding: bool,
    vertex: impl Fn(usize, usize) -> ([f32; 3], [f32; 2]),
) -> LegendDecal {
    let stride = grid + 1;
    let (positions, uvs) = (0..stride)
        .flat_map(|iy| (0..stride).map(move |ix| (ix, iy)))
        .map(|(ix, iy)| vertex(ix, iy))
        .unzip();
    let mut indices = Vec::with_capacity(grid * grid * 6);
    let stride = stride as u32;
    for iy in 0..grid as u32 {
        for ix in 0..grid as u32 {
            let a = iy * stride + ix;
            let (b, c, d) = (a + 1, a + stride + 1, a + stride);
            indices.extend(if reverse_winding {
                [a, c, b, a, d, c]
            } else {
                [a, b, c, a, c, d]
            });
        }
    }
    LegendDecal {
        owner_id,
        text,
        color,
        positions,
        uvs,
        indices,
    }
}

fn keycode_legend(code: &str) -> &str {
    match code.trim() {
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
