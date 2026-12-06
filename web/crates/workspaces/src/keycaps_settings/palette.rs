use boardstudio_model::keycaps::{COLORWAY_PRESETS, ColorwayPreset, STUDIO_DEFAULT};
use boardstudio_model::model::KeycapBoardSettings;
use boardstudio_web_ui_shared::{dom, inspector_fields::is_valid_hex_color};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

pub const CUSTOM_PALETTES_STORAGE_KEY: &str = "boardstudio:v2:keycaps-custom-palettes";

/// User-created colorway palette persisted in browser localStorage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomColorwayPalette {
    pub id: String,
    pub name: String,
    pub cap: String,
    pub legend: String,
    pub chips: [String; 4],
}

/// Active colorway metadata and deduplicated swatches shared across board and key pickers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveColorwayPalette {
    pub id: String,
    pub name: String,
    pub cap: String,
    pub legend: String,
    pub chips: [String; 4],
    pub swatches: Vec<(String, String)>,
    pub is_custom: bool,
}

pub(super) fn build_palette_swatches(
    cap: &str,
    legend: &str,
    chips: &[&str],
) -> Vec<(String, String)> {
    let mut swatches: Vec<(String, String)> = Vec::new();
    for raw in chips.iter().copied().chain([cap, legend]) {
        if !is_valid_hex_color(raw) {
            continue;
        }
        let hex = raw.to_ascii_lowercase();
        if swatches
            .iter()
            .any(|(existing, _)| existing.eq_ignore_ascii_case(&hex))
        {
            continue;
        }
        let label = format!("Select {hex}");
        swatches.push((hex, label));
    }
    swatches
}

pub(super) struct PaletteChoice<'a> {
    id: &'a str,
    pub(super) name: &'a str,
    pub(super) cap: &'a str,
    pub(super) legend: &'a str,
    pub(super) chips: [&'a str; 4],
    is_custom: bool,
}

impl<'a> PaletteChoice<'a> {
    pub(super) fn builtin(preset: &'a ColorwayPreset) -> Self {
        Self {
            id: preset.name,
            name: preset.name,
            cap: preset.cap,
            legend: preset.legend,
            chips: preset.chips,
            is_custom: false,
        }
    }

    pub(super) fn custom(palette: &'a CustomColorwayPalette) -> Self {
        Self {
            id: &palette.id,
            name: &palette.name,
            cap: &palette.cap,
            legend: &palette.legend,
            chips: palette.chips.each_ref().map(String::as_str),
            is_custom: true,
        }
    }

    pub(super) fn id(&self) -> String {
        if self.is_custom {
            self.id.to_owned()
        } else {
            format!("builtin:{}", self.id)
        }
    }

    pub(super) fn matches_id(&self, id: &str) -> bool {
        if self.is_custom {
            id == self.id
        } else {
            id.strip_prefix("builtin:") == Some(self.id)
        }
    }

    fn matches_colors(&self, cap: &str, legend: &str) -> bool {
        if self.is_custom {
            self.cap == cap && self.legend == legend
        } else {
            self.cap.eq_ignore_ascii_case(cap) && self.legend.eq_ignore_ascii_case(legend)
        }
    }

    fn into_active(self) -> ActiveColorwayPalette {
        ActiveColorwayPalette {
            id: self.id(),
            name: self.name.to_owned(),
            cap: self.cap.to_ascii_lowercase(),
            legend: self.legend.to_ascii_lowercase(),
            chips: self.chips.map(str::to_ascii_lowercase),
            swatches: build_palette_swatches(self.cap, self.legend, &self.chips),
            is_custom: self.is_custom,
        }
    }
}

pub(super) fn colorway_chips(cap: &str, legend: &str, chips: [&str; 4]) -> [String; 4] {
    let color_or = |color: &str, fallback: &str| {
        if is_valid_hex_color(color) {
            color.to_owned()
        } else {
            fallback.to_owned()
        }
    };
    [
        color_or(cap, STUDIO_DEFAULT.cap),
        chips[1].to_owned(),
        chips[2].to_owned(),
        color_or(legend, STUDIO_DEFAULT.legend),
    ]
}

pub(super) fn encode_custom_palettes(palettes: &[CustomColorwayPalette]) -> String {
    let items: Vec<serde_json::Value> = palettes
        .iter()
        .map(|palette| {
            serde_json::json!({
                "id": palette.id,
                "name": palette.name,
                "cap": palette.cap,
                "legend": palette.legend,
                "chips": palette.chips,
            })
        })
        .collect();
    serde_json::Value::Array(items).to_string()
}

pub(super) fn decode_custom_palettes(raw: &str) -> Vec<CustomColorwayPalette> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(raw) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let id = obj.get("id")?.as_str()?.trim();
            let name = obj.get("name")?.as_str()?.trim();
            if id.is_empty() || name.is_empty() {
                return None;
            }
            let normalize = |value: &serde_json::Value| {
                let color = value.as_str()?;
                is_valid_hex_color(color).then(|| color.to_ascii_lowercase())
            };
            let chips: &[_; 4] = obj.get("chips")?.as_array()?.as_slice().try_into().ok()?;
            let [cap, modifier, accent, legend] = chips.each_ref().map(normalize);
            Some(CustomColorwayPalette {
                id: id.to_owned(),
                name: name.to_owned(),
                cap: normalize(obj.get("cap")?)?,
                legend: normalize(obj.get("legend")?)?,
                chips: [cap?, modifier?, accent?, legend?],
            })
        })
        .collect()
}

pub fn load_custom_palettes() -> Vec<CustomColorwayPalette> {
    dom::storage_get(CUSTOM_PALETTES_STORAGE_KEY)
        .map(|raw| decode_custom_palettes(&raw))
        .unwrap_or_default()
}

pub fn save_custom_palettes(palettes: &[CustomColorwayPalette]) {
    dom::storage_set(
        CUSTOM_PALETTES_STORAGE_KEY,
        &encode_custom_palettes(palettes),
    );
}

pub(super) fn next_custom_palette_name(existing: &[CustomColorwayPalette]) -> String {
    for idx in 1usize.. {
        let candidate = format!("Custom {idx}");
        if !existing
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    "Custom".to_owned()
}

fn next_custom_palette_id(existing: &[CustomColorwayPalette]) -> String {
    for idx in 1usize.. {
        let candidate = format!("custom-{idx}");
        if !existing.iter().any(|p| p.id == candidate) {
            return candidate;
        }
    }
    "custom".to_owned()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ActivePaletteTracker {
    board_id: String,
    last_cap: String,
    last_legend: String,
    active_id: Option<String>,
}

/// Manages user-created colorway palettes and keeps the active palette stable
/// while tweaking individual cap/legend colors.
#[derive(Clone)]
pub struct ColorwayPaletteController {
    custom_palettes: Signal<Vec<CustomColorwayPalette>>,
    tracker: Rc<RefCell<ActivePaletteTracker>>,
}

impl PartialEq for ColorwayPaletteController {
    fn eq(&self, other: &Self) -> bool {
        self.custom_palettes == other.custom_palettes && Rc::ptr_eq(&self.tracker, &other.tracker)
    }
}

impl ColorwayPaletteController {
    pub fn custom_palettes(&self) -> Vec<CustomColorwayPalette> {
        self.custom_palettes.read().clone()
    }

    pub fn select_palette(&self, board_id: &str, cap: &str, legend: &str, palette_id: &str) {
        let mut state = self.tracker.borrow_mut();
        state.board_id = board_id.to_owned();
        state.last_cap = cap.to_ascii_lowercase();
        state.last_legend = legend.to_ascii_lowercase();
        state.active_id = Some(palette_id.to_owned());
    }

    pub fn add_custom_palette(
        &mut self,
        board_id: &str,
        name: String,
        chips: [String; 4],
    ) -> Option<CustomColorwayPalette> {
        let trimmed = name.trim();
        if trimmed.is_empty() || !chips.iter().all(|c| is_valid_hex_color(c)) {
            return None;
        }
        let normalized = chips.map(|c| c.to_ascii_lowercase());
        let mut next_list = self.custom_palettes.read().clone();
        let palette = CustomColorwayPalette {
            id: next_custom_palette_id(&next_list),
            name: trimmed.to_owned(),
            cap: normalized[0].clone(),
            legend: normalized[3].clone(),
            chips: normalized,
        };
        next_list.push(palette.clone());
        save_custom_palettes(&next_list);
        self.custom_palettes.set(next_list);
        self.select_palette(board_id, &palette.cap, &palette.legend, &palette.id);
        Some(palette)
    }

    pub fn remove_custom_palette(&mut self, palette_id: &str) {
        let mut next_list = self.custom_palettes.read().clone();
        next_list.retain(|p| p.id != palette_id);
        save_custom_palettes(&next_list);
        self.custom_palettes.set(next_list);
        let mut state = self.tracker.borrow_mut();
        if state.active_id.as_deref() == Some(palette_id) {
            state.active_id = None;
        }
    }

    pub fn resolve(&self, board_id: &str, settings: &KeycapBoardSettings) -> ActiveColorwayPalette {
        let custom = self.custom_palettes.read();
        let cur_cap = settings.color.to_ascii_lowercase();
        let cur_legend = settings.legend_color.to_ascii_lowercase();

        let choices = || {
            custom.iter().map(PaletteChoice::custom).chain(
                std::iter::once(&STUDIO_DEFAULT)
                    .chain(COLORWAY_PRESETS.iter())
                    .map(PaletteChoice::builtin),
            )
        };
        let find_by_id = |id: &str| choices().find(|palette| palette.matches_id(id));
        let mut state = self.tracker.borrow_mut();
        if state.board_id != board_id {
            state.board_id = board_id.to_owned();
            state.active_id = None;
        }
        let active = state.active_id.as_deref().and_then(find_by_id);
        let colors_changed = state.last_cap != cur_cap || state.last_legend != cur_legend;
        let active_matches = active
            .as_ref()
            .is_some_and(|p| p.matches_colors(&cur_cap, &cur_legend));
        let resolved = if (state.active_id.is_none() || (colors_changed && !active_matches))
            && let Some(matched) = choices().find(|p| p.matches_colors(&cur_cap, &cur_legend))
        {
            state.active_id = Some(matched.id());
            state.active_id.as_deref().and_then(find_by_id)
        } else {
            active
        };
        state.last_cap.clone_from(&cur_cap);
        state.last_legend.clone_from(&cur_legend);
        if let Some(resolved) = resolved {
            return resolved.into_active();
        }

        let fallback_chips = colorway_chips(&cur_cap, &cur_legend, STUDIO_DEFAULT.chips);
        ActiveColorwayPalette {
            id: String::new(),
            name: "Current".to_owned(),
            cap: fallback_chips[0].clone(),
            legend: fallback_chips[3].clone(),
            swatches: build_palette_swatches(
                &fallback_chips[0],
                &fallback_chips[3],
                &fallback_chips.each_ref().map(String::as_str),
            ),
            chips: fallback_chips,
            is_custom: false,
        }
    }
}

pub fn use_colorway_palette_controller() -> ColorwayPaletteController {
    let custom_palettes = use_signal(load_custom_palettes);
    let tracker = use_hook(|| Rc::new(RefCell::new(ActivePaletteTracker::default())));
    ColorwayPaletteController {
        custom_palettes,
        tracker,
    }
}
