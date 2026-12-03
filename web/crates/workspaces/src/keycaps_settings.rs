//! Declarative keycap settings editors backed directly by synchronous `runtime.commit`.
use super::keycaps_scene::{KeycapsKey, KeycapsView};
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution, Scope, SnapshotToken};
use boardstudio_model::keycaps::{COLORWAY_PRESETS, ColorwayPreset, STUDIO_DEFAULT};
use boardstudio_model::model::{
    EditOperation, KeycapBoardChange, KeycapBoardSettings, KeycapKeyChange, KeycapKeySettings,
    KeycapMatrixChange, KeycapMatrixSettings, KeycapMount, KeycapProfile, ProjectDoc, Vec2,
};
use boardstudio_web_ui_model::{ScopedOwner, Workspace};
use boardstudio_web_ui_shared::dom;
use boardstudio_web_ui_shared::inspector_fields::{
    ColorSwatchPicker, NumericField, SelectField, TOUCH_CLS, TextCommitField, TextField,
    is_valid_hex_color,
};
use boardstudio_web_ui_shared::inspector_primitives::{ChoiceRow, PanelAccordion, PanelSection};
use boardstudio_web_ui_shared::scoped_commit::{LiveOwner, ScopedCommit, use_scoped_commit};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

pub const PROFILES: [KeycapProfile; 8] = [
    KeycapProfile::Cherry,
    KeycapProfile::Oem,
    KeycapProfile::Dcs,
    KeycapProfile::Dsa,
    KeycapProfile::Sa,
    KeycapProfile::HiPro,
    KeycapProfile::G20,
    KeycapProfile::Choc,
];

pub fn profile_label(profile: KeycapProfile) -> &'static str {
    match profile {
        KeycapProfile::Cherry => "Cherry",
        KeycapProfile::Oem => "OEM",
        KeycapProfile::Dcs => "DCS",
        KeycapProfile::Dsa => "DSA",
        KeycapProfile::Sa => "SA",
        KeycapProfile::HiPro => "Hi-Pro",
        KeycapProfile::G20 => "G20",
        KeycapProfile::Choc => "Choc",
    }
}

fn profile_options(default: &str) -> Vec<(String, String)> {
    std::iter::once((String::new(), default.to_owned()))
        .chain(PROFILES.map(|profile| {
            (
                profile_str(Some(profile)),
                profile_label(profile).to_owned(),
            )
        }))
        .collect()
}

const MOUNTS: &[(&str, &str)] = &[
    ("mx", "MX cross"),
    ("choc-v1", "Choc v1"),
    ("choc-v2", "Choc v2 cross"),
    ("alps", "Alps"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct KeycapsEditSource {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
}

#[derive(Clone)]
pub struct KeycapsSettingsActions {
    runtime: Rc<Runtime>,
    owner: ScopedOwner,
    workspace: Signal<Workspace>,
    commit: ScopedCommit,
}

impl PartialEq for KeycapsSettingsActions {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.runtime, &other.runtime)
            && self.owner == other.owner
            && self.workspace == other.workspace
            && self.commit == other.commit
    }
}

impl KeycapsSettingsActions {
    pub fn set_matrix_profile(&self, matrix_id: String, value: Option<KeycapProfile>) {
        self.commit(
            matrix_id.clone(),
            EditOperation::SetMatrixKeycaps {
                matrix_id,
                change: KeycapMatrixChange::Profile { value },
            },
        );
    }

    pub fn set_board_matrices_profile(
        &self,
        matrix_ids: Vec<String>,
        value: Option<KeycapProfile>,
    ) {
        self.commit_edit(move |document, scope| {
            let Some(board) = document
                .boards
                .iter()
                .find(|board| board.id == scope.board_id)
            else {
                return Resolution::Retire("This keycap board no longer exists.".into());
            };
            let canonical_ids = matrix_ids
                .iter()
                .filter(|id| {
                    document.matrices.iter().any(|matrix| {
                        matrix.id == **id
                            && (matrix.board_id.as_deref() == Some(board.id.as_str())
                                || matrix
                                    .part_ids
                                    .iter()
                                    .any(|part| board.part_ids.contains(part)))
                    })
                })
                .cloned()
                .collect::<Vec<_>>();
            if canonical_ids.is_empty() {
                return Resolution::Retire(
                    "A keycap matrix no longer belongs to this board.".into(),
                );
            }
            let changed = canonical_ids
                .iter()
                .filter(|id| {
                    document
                        .keycaps
                        .as_ref()
                        .and_then(|keycaps| keycaps.matrices.get(*id))
                        .and_then(|settings| settings.profile)
                        != value
                })
                .cloned()
                .collect::<Vec<_>>();
            if changed.is_empty() {
                return Resolution::Unchanged;
            }
            let mut document = document.clone();
            let matrices = &mut document
                .keycaps
                .get_or_insert_with(Default::default)
                .matrices;
            for id in &changed {
                matrices.entry(id.clone()).or_default().profile = value;
            }
            Resolution::submit(
                changed,
                EditOperation::ReplaceDocument {
                    document: Box::new(document),
                },
            )
        });
    }

    pub fn set_board_colorway(&self, board_id: String, color: String, legend_color: String) {
        self.commit(
            board_id.clone(),
            EditOperation::SetKeycapBoard {
                board_id,
                change: KeycapBoardChange::Colorway {
                    color,
                    legend_color,
                },
            },
        );
    }

    fn commit(&self, target_id: String, op: EditOperation) {
        self.commit_edit(move |_, _| Resolution::submit(vec![target_id.clone()], op.clone()));
    }

    fn commit_edit(&self, resolve: impl Fn(&ProjectDoc, &Scope) -> Resolution + 'static) {
        let scope = self.owner.scope.clone();
        let resolver = EditResolver::new("keycaps", move |accepted: &AcceptedSnapshot| {
            if accepted.session_epoch != scope.session_epoch
                || accepted.document.id != scope.document_id
            {
                return Resolution::Retire("This keycap settings target no longer exists.".into());
            }
            resolve(&accepted.document, &scope)
        });
        // ADR-0005: keycap edits rebase onto the accepted document in the same
        // session/epoch and document id while still enforcing scope (`scope_epoch`)
        // and Keycaps workspace lineage.
        self.commit.commit_for(
            &self.owner,
            LiveOwner::document(self.runtime.scope().as_ref()).with_workspace((self.workspace)()),
            "keycaps",
            None,
            || resolver,
        );
    }
}

pub fn use_keycaps_settings_actions(
    runtime: Rc<Runtime>,
    source: Option<KeycapsEditSource>,
    workspace: Signal<Workspace>,
) -> Option<KeycapsSettingsActions> {
    let commit = use_scoped_commit(runtime.clone());
    let current_scope = runtime.scope();
    let source = source.filter(|s| {
        *workspace.peek() == Workspace::Keycaps && current_scope.as_ref() == Some(&s.scope)
    })?;
    Some(KeycapsSettingsActions {
        runtime,
        owner: ScopedOwner::lineage(source.scope).with_workspace(Workspace::Keycaps),
        workspace,
        commit,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct SelectedKeySettings {
    pub key: KeycapsKey,
    pub settings: KeycapKeySettings,
    pub board_color: String,
}

pub fn project_selected_key(
    document: &ProjectDoc,
    view: &KeycapsView,
    selected_key_id: Option<&str>,
) -> Option<SelectedKeySettings> {
    let key_id = selected_key_id?;
    let key = view.keys.iter().find(|k| k.id.as_ref() == key_id)?.clone();
    let settings = document
        .keycaps
        .as_ref()
        .and_then(|k| k.keys.get(key_id))
        .cloned()
        .unwrap_or_default();
    let board_color = document
        .keycaps
        .as_ref()
        .and_then(|k| k.boards.get(view.board_id.as_ref()))
        .map_or_else(|| KeycapBoardSettings::default().color, |s| s.color.clone());
    Some(SelectedKeySettings {
        key,
        settings,
        board_color,
    })
}

fn options_with_default(first: &str, items: &[(&str, &str)]) -> Vec<(String, String)> {
    std::iter::once((String::new(), first.to_owned()))
        .chain(
            items
                .iter()
                .map(|(v, l)| ((*v).to_owned(), (*l).to_owned())),
        )
        .collect()
}

fn profile_str(p: Option<KeycapProfile>) -> String {
    match p {
        Some(KeycapProfile::Cherry) => "cherry",
        Some(KeycapProfile::Oem) => "oem",
        Some(KeycapProfile::Dcs) => "dcs",
        Some(KeycapProfile::Dsa) => "dsa",
        Some(KeycapProfile::Sa) => "sa",
        Some(KeycapProfile::HiPro) => "hi-pro",
        Some(KeycapProfile::G20) => "g20",
        Some(KeycapProfile::Choc) => "choc",
        None => "",
    }
    .to_owned()
}

fn parse_profile(s: &str) -> Option<KeycapProfile> {
    match s {
        "cherry" => Some(KeycapProfile::Cherry),
        "oem" => Some(KeycapProfile::Oem),
        "dcs" => Some(KeycapProfile::Dcs),
        "dsa" => Some(KeycapProfile::Dsa),
        "sa" => Some(KeycapProfile::Sa),
        "hi-pro" => Some(KeycapProfile::HiPro),
        "g20" => Some(KeycapProfile::G20),
        "choc" => Some(KeycapProfile::Choc),
        _ => None,
    }
}

fn mount_str(m: Option<KeycapMount>) -> String {
    match m {
        Some(KeycapMount::Mx) => "mx",
        Some(KeycapMount::ChocV1) => "choc-v1",
        Some(KeycapMount::ChocV2) => "choc-v2",
        Some(KeycapMount::Alps) => "alps",
        None => "",
    }
    .to_owned()
}

fn parse_mount(s: &str) -> Option<KeycapMount> {
    match s {
        "mx" => Some(KeycapMount::Mx),
        "choc-v1" => Some(KeycapMount::ChocV1),
        "choc-v2" => Some(KeycapMount::ChocV2),
        "alps" => Some(KeycapMount::Alps),
        _ => None,
    }
}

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

fn builtin_palette_id(name: &str) -> String {
    format!("builtin:{name}")
}

fn build_palette_swatches(cap: &str, legend: &str, chips: &[&str]) -> Vec<(String, String)> {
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

fn active_from_builtin(preset: &ColorwayPreset) -> ActiveColorwayPalette {
    ActiveColorwayPalette {
        id: builtin_palette_id(preset.name),
        name: preset.name.to_owned(),
        cap: preset.cap.to_ascii_lowercase(),
        legend: preset.legend.to_ascii_lowercase(),
        chips: preset.chips.map(|c| c.to_ascii_lowercase()),
        swatches: build_palette_swatches(preset.cap, preset.legend, &preset.chips),
        is_custom: false,
    }
}

fn active_from_custom(palette: &CustomColorwayPalette) -> ActiveColorwayPalette {
    let refs = [
        palette.chips[0].as_str(),
        palette.chips[1].as_str(),
        palette.chips[2].as_str(),
        palette.chips[3].as_str(),
    ];
    ActiveColorwayPalette {
        id: palette.id.clone(),
        name: palette.name.clone(),
        cap: palette.cap.clone(),
        legend: palette.legend.clone(),
        chips: palette.chips.clone(),
        swatches: build_palette_swatches(&palette.cap, &palette.legend, &refs),
        is_custom: true,
    }
}

fn encode_custom_palettes(palettes: &[CustomColorwayPalette]) -> String {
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

fn decode_custom_palettes(raw: &str) -> Vec<CustomColorwayPalette> {
    let Some(items) = serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|value| value.as_array().cloned())
    else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let id = obj.get("id")?.as_str()?.trim();
            let name = obj.get("name")?.as_str()?.trim();
            let cap = obj.get("cap")?.as_str()?;
            let legend = obj.get("legend")?.as_str()?;
            let chips_arr = obj.get("chips")?.as_array()?;
            if id.is_empty()
                || name.is_empty()
                || !is_valid_hex_color(cap)
                || !is_valid_hex_color(legend)
                || chips_arr.len() != 4
            {
                return None;
            }
            let chips = [
                chips_arr[0]
                    .as_str()
                    .filter(|s| is_valid_hex_color(s))?
                    .to_ascii_lowercase(),
                chips_arr[1]
                    .as_str()
                    .filter(|s| is_valid_hex_color(s))?
                    .to_ascii_lowercase(),
                chips_arr[2]
                    .as_str()
                    .filter(|s| is_valid_hex_color(s))?
                    .to_ascii_lowercase(),
                chips_arr[3]
                    .as_str()
                    .filter(|s| is_valid_hex_color(s))?
                    .to_ascii_lowercase(),
            ];
            Some(CustomColorwayPalette {
                id: id.to_owned(),
                name: name.to_owned(),
                cap: cap.to_ascii_lowercase(),
                legend: legend.to_ascii_lowercase(),
                chips,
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

fn next_custom_palette_name(existing: &[CustomColorwayPalette]) -> String {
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

        let find_by_id = |id: &str| -> Option<ActiveColorwayPalette> {
            if let Some(palette) = custom.iter().find(|p| p.id == id) {
                return Some(active_from_custom(palette));
            }
            std::iter::once(&STUDIO_DEFAULT)
                .chain(COLORWAY_PRESETS.iter())
                .find(|preset| builtin_palette_id(preset.name) == id)
                .map(active_from_builtin)
        };
        let find_by_colors = |cap: &str, legend: &str| -> Option<ActiveColorwayPalette> {
            if let Some(palette) = custom.iter().find(|p| p.cap == cap && p.legend == legend) {
                return Some(active_from_custom(palette));
            }
            std::iter::once(&STUDIO_DEFAULT)
                .chain(COLORWAY_PRESETS.iter())
                .find(|preset| {
                    preset.cap.eq_ignore_ascii_case(cap)
                        && preset.legend.eq_ignore_ascii_case(legend)
                })
                .map(active_from_builtin)
        };

        let active_id = {
            let mut state = self.tracker.borrow_mut();
            if state.board_id != board_id {
                state.board_id = board_id.to_owned();
                state.active_id = find_by_colors(&cur_cap, &cur_legend).map(|p| p.id);
            } else if state.last_cap != cur_cap || state.last_legend != cur_legend {
                let tracked_matches = state
                    .active_id
                    .as_deref()
                    .and_then(find_by_id)
                    .is_some_and(|p| p.cap == cur_cap && p.legend == cur_legend);
                if !tracked_matches && let Some(matched) = find_by_colors(&cur_cap, &cur_legend) {
                    state.active_id = Some(matched.id);
                }
            } else if state.active_id.is_none()
                && let Some(matched) = find_by_colors(&cur_cap, &cur_legend)
            {
                state.active_id = Some(matched.id);
            }
            state.last_cap = cur_cap.clone();
            state.last_legend = cur_legend.clone();
            state.active_id.clone()
        };

        if let Some(resolved) = active_id.as_deref().and_then(find_by_id) {
            return resolved;
        }

        let fallback_chips = [
            if is_valid_hex_color(&cur_cap) {
                cur_cap.clone()
            } else {
                STUDIO_DEFAULT.cap.to_owned()
            },
            STUDIO_DEFAULT.chips[1].to_owned(),
            STUDIO_DEFAULT.chips[2].to_owned(),
            if is_valid_hex_color(&cur_legend) {
                cur_legend.clone()
            } else {
                STUDIO_DEFAULT.legend.to_owned()
            },
        ];
        let chip_refs = [
            fallback_chips[0].as_str(),
            fallback_chips[1].as_str(),
            fallback_chips[2].as_str(),
            fallback_chips[3].as_str(),
        ];
        ActiveColorwayPalette {
            id: String::new(),
            name: "Current".to_owned(),
            cap: fallback_chips[0].clone(),
            legend: fallback_chips[3].clone(),
            chips: fallback_chips.clone(),
            swatches: build_palette_swatches(&fallback_chips[0], &fallback_chips[3], &chip_refs),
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

#[derive(Props, Clone, PartialEq)]
pub struct KeycapsBoardSettingsEditorProps {
    pub settings: KeycapBoardSettings,
    pub actions: KeycapsSettingsActions,
    pub palettes: ColorwayPaletteController,
    pub active_palette: ActiveColorwayPalette,
    #[props(default)]
    pub uniform_profile: Option<KeycapProfile>,
    #[props(default)]
    pub matrix_ids: Vec<String>,
}

#[component]
pub fn KeycapsBoardSettingsEditor(props: KeycapsBoardSettingsEditorProps) -> Element {
    let (settings, actions, palettes, active_palette, uniform_profile, matrix_ids) = (
        props.settings,
        props.actions,
        props.palettes,
        props.active_palette,
        props.uniform_profile,
        props.matrix_ids,
    );
    let board_id = actions.owner.scope.board_id.clone();
    let (a1, a2, a_prof) = (actions.clone(), actions.clone(), actions.clone());
    let (b1, b2) = (board_id.clone(), board_id.clone());
    let cur_cap = settings.color.to_ascii_lowercase();
    let cur_legend = settings.legend_color.to_ascii_lowercase();
    let has_matrices = !matrix_ids.is_empty();
    let custom_palettes = palettes.custom_palettes();

    let mut adding_palette = use_signal(|| false);
    let mut draft_name = use_signal(String::new);
    let mut draft_chips = use_signal(|| {
        [
            STUDIO_DEFAULT.chips[0].to_owned(),
            STUDIO_DEFAULT.chips[1].to_owned(),
            STUDIO_DEFAULT.chips[2].to_owned(),
            STUDIO_DEFAULT.chips[3].to_owned(),
        ]
    });
    let mut form_error = use_signal(|| None::<String>);

    let cur_cap_for_add = if is_valid_hex_color(&cur_cap) {
        cur_cap.clone()
    } else {
        STUDIO_DEFAULT.cap.to_owned()
    };
    let cur_legend_for_add = if is_valid_hex_color(&cur_legend) {
        cur_legend.clone()
    } else {
        STUDIO_DEFAULT.legend.to_owned()
    };
    let active_chips_for_add = active_palette.chips.clone();
    let palettes_for_add = palettes.clone();
    let mut pal_save = palettes.clone();
    let a_save = actions.clone();
    let b_save = board_id.clone();

    rsx! {
        PanelSection { title: "Board colorway".to_owned(),
            div { class: "od-preset-grid", role: "group", aria_label: "Colorway presets",
                for preset in COLORWAY_PRESETS.iter() {
                    {
                        let preset_id = builtin_palette_id(preset.name);
                        let is_active = active_palette.id == preset_id
                            && cur_cap == preset.cap
                            && cur_legend == preset.legend;
                        let a_col = actions.clone();
                        let b_col = board_id.clone();
                        let p_col = palettes.clone();
                        let cap = preset.cap;
                        let legend = preset.legend;
                        rsx! {
                            button {
                                key: "{preset_id}",
                                r#type: "button",
                                class: if is_active { "od-preset is-active" } else { "od-preset" },
                                aria_pressed: is_active,
                                title: "Apply {preset.name} colorway",
                                onclick: move |_| {
                                    p_col.select_palette(&b_col, cap, legend, &preset_id);
                                    a_col.set_board_colorway(b_col.clone(), cap.to_owned(), legend.to_owned());
                                },
                                span { "{preset.name}" }
                                span { class: "od-preset-chips", "aria-hidden": "true",
                                    for (idx, chip) in preset.chips.iter().enumerate() {
                                        i { key: "{idx}", style: "background: {chip}" }
                                    }
                                }
                            }
                        }
                    }
                }
                for custom in custom_palettes.iter() {
                    {
                        let is_active = active_palette.id == custom.id
                            && cur_cap == custom.cap
                            && cur_legend == custom.legend;
                        let a_col = actions.clone();
                        let b_col = board_id.clone();
                        let p_col = palettes.clone();
                        let cid = custom.id.clone();
                        let cname = custom.name.clone();
                        let cap = custom.cap.clone();
                        let legend = custom.legend.clone();
                        let chips = custom.chips.clone();
                        rsx! {
                            button {
                                key: "{cid}",
                                r#type: "button",
                                class: if is_active { "od-preset is-active" } else { "od-preset" },
                                aria_pressed: is_active,
                                title: "Apply {cname} colorway",
                                onclick: move |_| {
                                    p_col.select_palette(&b_col, &cap, &legend, &cid);
                                    a_col.set_board_colorway(b_col.clone(), cap.clone(), legend.clone());
                                },
                                span { "{cname}" }
                                span { class: "od-preset-chips", "aria-hidden": "true",
                                    for (idx, chip) in chips.iter().enumerate() {
                                        i { key: "{idx}", style: "background: {chip}" }
                                    }
                                }
                            }
                        }
                    }
                }
                button {
                    key: "__add_palette__",
                    r#type: "button",
                    class: "od-preset od-preset-add",
                    aria_expanded: adding_palette(),
                    title: "Create a custom colorway palette",
                    onclick: move |_| {
                        let next_open = !adding_palette();
                        if next_open {
                            let existing = palettes_for_add.custom_palettes();
                            draft_name.set(next_custom_palette_name(&existing));
                            draft_chips.set([
                                cur_cap_for_add.clone(),
                                active_chips_for_add[1].clone(),
                                active_chips_for_add[2].clone(),
                                cur_legend_for_add.clone(),
                            ]);
                            form_error.set(None);
                        }
                        adding_palette.set(next_open);
                    },
                    span { "+ Add palette" }
                    span { class: "od-preset-add-sub", "Custom" }
                }
            }
            if active_palette.is_custom && !adding_palette() {
                {
                    let mut pal_del = palettes.clone();
                    let del_id = active_palette.id.clone();
                    let del_name = active_palette.name.clone();
                    rsx! {
                        div { class: "flex justify-end",
                            Button {
                                variant: ButtonVariant::Ghost,
                                class: "h-auto px-2 py-1 text-xs text-muted-foreground {TOUCH_CLS}",
                                aria_label: format!("Remove custom palette {del_name}"),
                                onclick: move |_| pal_del.remove_custom_palette(&del_id),
                                "Remove \"{del_name}\""
                            }
                        }
                    }
                }
            }
            if adding_palette() {
                div { class: "od-item-card", role: "group", aria_label: "Create custom palette",
                    TextField {
                        id: "keycaps-custom-palette-name".to_owned(),
                        label: "Palette name".to_owned(),
                        aria_label: "Palette name",
                        placeholder: "My colorway",
                        value: draft_name(),
                        error: form_error(),
                        oninput: move |e: FormEvent| {
                            draft_name.set(e.value());
                            if form_error.peek().is_some() {
                                form_error.set(None);
                            }
                        },
                    }
                    div { class: "grid gap-1.5",
                        span { class: "text-[11px] font-semibold text-muted-foreground", "Palette swatches" }
                        div { class: "od-swatch-row", role: "group", aria_label: "Custom palette swatches",
                            for (idx, chip_label) in ["Cap", "Modifier", "Accent", "Legend"].iter().enumerate() {
                                {
                                    let val = draft_chips.read()[idx].clone();
                                    rsx! {
                                        label { key: "{idx}", class: "grid justify-items-center gap-1 text-[10px] text-muted-foreground",
                                            input {
                                                r#type: "color",
                                                class: "od-swatch od-swatch-input",
                                                aria_label: format!("{chip_label} swatch"),
                                                value: "{val}",
                                                oninput: move |e: FormEvent| {
                                                    let next = e.value();
                                                    if is_valid_hex_color(&next) {
                                                        draft_chips.write()[idx] = next.to_ascii_lowercase();
                                                    }
                                                },
                                                onchange: move |e: FormEvent| {
                                                    let next = e.value();
                                                    if is_valid_hex_color(&next) {
                                                        draft_chips.write()[idx] = next.to_ascii_lowercase();
                                                    }
                                                },
                                            }
                                            span { "{chip_label}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "flex flex-wrap gap-1.5",
                        Button {
                            variant: ButtonVariant::Default,
                            class: TOUCH_CLS,
                            onclick: move |_| {
                                let chips = draft_chips.read().clone();
                                if let Some(created) = pal_save.add_custom_palette(&b_save, draft_name(), chips) {
                                    a_save.set_board_colorway(b_save.clone(), created.cap, created.legend);
                                    adding_palette.set(false);
                                    form_error.set(None);
                                } else {
                                    form_error.set(Some("Enter a palette name.".to_owned()));
                                }
                            },
                            "Save palette"
                        }
                        Button {
                            variant: ButtonVariant::Secondary,
                            class: TOUCH_CLS,
                            onclick: move |_| {
                                adding_palette.set(false);
                                form_error.set(None);
                            },
                            "Cancel"
                        }
                    }
                }
            }
        }

        PanelSection { title: "Profile & legends".to_owned(),
            if has_matrices {
                ChoiceRow::<Option<KeycapProfile>> {
                    aria_label: "Common profiles".to_owned(),
                    value: uniform_profile,
                    options: [KeycapProfile::Cherry, KeycapProfile::Dsa, KeycapProfile::Choc, KeycapProfile::Sa]
                        .map(|profile| (Some(profile), profile_label(profile).to_owned()))
                        .to_vec(),
                    on_select: move |profile| a_prof.set_board_matrices_profile(matrix_ids.clone(), profile),
                }
            }
            ColorSwatchPicker {
                id: "keycaps-board-color".to_owned(),
                label: "Board cap color".to_owned(),
                aria_label: "Board keycap color".to_owned(),
                custom_aria_label: "Custom board cap color".to_owned(),
                value: settings.color.clone(),
                swatches: active_palette.swatches.clone(),
                on_select: move |color: String| {
                    a1.commit(
                        b1.clone(),
                        EditOperation::SetKeycapBoard {
                            board_id: b1.clone(),
                            change: KeycapBoardChange::Color { value: color },
                        },
                    );
                },
            }
            ColorSwatchPicker {
                id: "keycaps-board-legend".to_owned(),
                label: "Legend color".to_owned(),
                aria_label: "Board legend color".to_owned(),
                custom_aria_label: "Custom board legend color".to_owned(),
                value: settings.legend_color.clone(),
                swatches: active_palette.swatches,
                on_select: move |color: String| {
                    a2.commit(
                        b2.clone(),
                        EditOperation::SetKeycapBoard {
                            board_id: b2.clone(),
                            change: KeycapBoardChange::LegendColor { value: color },
                        },
                    );
                },
            }
            if let Some(msg) = actions.commit.error() {
                Alert { variant: AlertVariant::Destructive, "{msg}" }
            }
        }
    }
}

#[component]
pub fn KeycapsClearanceField(clearance: f64, actions: KeycapsSettingsActions) -> Element {
    let board_id = actions.owner.scope.board_id.clone();
    rsx! {
        NumericField {
            label: "Minimum clearance".to_owned(),
            unit: "mm",
            aria_label: "Keycap clearance",
            value: clearance,
            min: Some(0.0),
            max: Some(5.0),
            step: Some(0.1),
            on_commit: move |v: f64| actions.commit(board_id.clone(), EditOperation::SetKeycapBoard { board_id: board_id.clone(), change: KeycapBoardChange::Clearance { value: v } }),
        }
    }
}

#[derive(Props, Clone, PartialEq)]
pub struct KeycapsMatrixSettingsEditorProps {
    pub matrix_id: String,
    pub matrix_name: String,
    pub settings: KeycapMatrixSettings,
    pub actions: KeycapsSettingsActions,
}

#[component]
pub fn KeycapsMatrixSettingsEditor(props: KeycapsMatrixSettingsEditorProps) -> Element {
    let (mid, mname, settings, actions) = (
        props.matrix_id,
        props.matrix_name,
        props.settings,
        props.actions,
    );
    let (a1, a2, a3, a4) = (
        actions.clone(),
        actions.clone(),
        actions.clone(),
        actions.clone(),
    );
    let (m1, m2, m3, m4) = (mid.clone(), mid.clone(), mid.clone(), mid);
    rsx! {
        fieldset { class: "m-0 grid min-w-0 gap-2 border-0 p-0",
            legend { class: "mb-1 text-xs font-semibold text-foreground", "{mname}" }
            SelectField::<String> {
                label: "Profile".to_owned(), aria_label: format!("Keycap profile for {mname}"),
                value: profile_str(settings.profile), options: profile_options("Unassigned"),
                on_commit: move |v: String| a1.commit(m1.clone(), EditOperation::SetMatrixKeycaps { matrix_id: m1.clone(), change: KeycapMatrixChange::Profile { value: parse_profile(&v) } })
            }
            PanelAccordion { title: "Dimensions & socket".to_owned(), default_open: false,
                div { class: "od-field-row",
                    NumericField { label: "First row".to_owned(), aria_label: format!("First profile row for {mname}"), value: settings.first_row as f64, min: Some(1.0), max: Some(5.0), step: Some(1.0), precision: 0,
                        on_commit: move |v: f64| a2.commit(m2.clone(), EditOperation::SetMatrixKeycaps { matrix_id: m2.clone(), change: KeycapMatrixChange::FirstRow { value: v.round() as u8 } })
                    }
                    NumericField { label: "Wall".to_owned(), unit: "mm", aria_label: format!("Wall thickness for {mname}"), value: settings.wall_thickness, min: Some(0.8), max: Some(2.0), step: Some(0.1),
                        on_commit: move |v: f64| a3.commit(m3.clone(), EditOperation::SetMatrixKeycaps { matrix_id: m3.clone(), change: KeycapMatrixChange::WallThickness { value: v } })
                    }
                }
                SelectField::<String> {
                    label: "Socket".to_owned(), aria_label: format!("Keycap socket for {mname}"),
                    value: mount_str(settings.mount), options: options_with_default("From switch profile", MOUNTS),
                    on_commit: move |v: String| a4.commit(m4.clone(), EditOperation::SetMatrixKeycaps { matrix_id: m4.clone(), change: KeycapMatrixChange::Mount { value: parse_mount(&v) } })
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
pub struct KeycapsSettingsEditorProps {
    pub selected: SelectedKeySettings,
    pub actions: KeycapsSettingsActions,
    #[props(default)]
    pub palette_swatches: Vec<(String, String)>,
}

#[component]
pub fn KeycapsSettingsEditor(props: KeycapsSettingsEditorProps) -> Element {
    let (selected, actions, palette_swatches) =
        (props.selected, props.actions, props.palette_swatches);
    let (key, s) = (selected.key, selected.settings);
    let key_id = key.id.to_string();
    let commit_key = {
        let (a, id) = (actions.clone(), key_id.clone());
        move |change: KeycapKeyChange| {
            a.commit(
                id.clone(),
                EditOperation::SetKeycapKey {
                    key_id: id.clone(),
                    change,
                },
            );
        }
    };
    let (c_leg, c_inh, c_blk, c_col, c_rst, c_pro, c_mnt, c_row, c_row_rst, c_w, c_d, c_u_rst) = (
        commit_key.clone(),
        commit_key.clone(),
        commit_key.clone(),
        commit_key.clone(),
        commit_key.clone(),
        commit_key.clone(),
        commit_key.clone(),
        commit_key.clone(),
        commit_key.clone(),
        commit_key.clone(),
        commit_key.clone(),
        commit_key,
    );
    let units = s.units;
    rsx! {
        div { class: "grid min-w-0 gap-2 text-foreground", aria_label: "Keycap overrides for {key.reference}",
            ColorSwatchPicker {
                id: format!("keycaps-color-{}", dioxus::core::current_scope_id().0),
                label: "Cap color".to_owned(),
                aria_label: format!("Keycap color for {}", key.reference),
                custom_aria_label: format!("Custom cap color for {}", key.reference),
                value: s.color.as_deref().unwrap_or(&selected.board_color).to_owned(),
                swatches: palette_swatches,
                on_select: move |color: String| c_col(KeycapKeyChange::Color { value: Some(color) }),
            }
            if s.color.is_some() {
                Button { variant: ButtonVariant::Secondary, class: "justify-self-start {TOUCH_CLS}", onclick: move |_| c_rst(KeycapKeyChange::Color { value: None }), "Use board color" }
            }
            TextCommitField {
                label: "Legend text".to_owned(), aria_label: format!("Legend for {}", key.reference),
                value: s.legend.unwrap_or_default(),
                placeholder: if key.binding_label.is_empty() { "From binding".to_owned() } else { key.binding_label.to_string() },
                on_commit: move |v: String| c_leg(KeycapKeyChange::Legend { value: Some(v.chars().take(12).collect()) }),
            }
            div { class: "flex flex-wrap gap-1.5",
                Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, onclick: move |_| c_inh(KeycapKeyChange::Legend { value: None }), "Use binding" }
                Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, onclick: move |_| c_blk(KeycapKeyChange::Legend { value: Some(String::new()) }), "Blank cap" }
            }
            PanelAccordion { title: "Profile, socket & size".to_owned(), default_open: false,
                SelectField::<String> {
                    label: "Profile".to_owned(), aria_label: format!("Profile override for {}", key.reference),
                    value: profile_str(s.profile), options: profile_options("From matrix"),
                    on_commit: move |v: String| c_pro(KeycapKeyChange::Profile { value: parse_profile(&v) }),
                }
                SelectField::<String> {
                    label: "Socket".to_owned(), aria_label: format!("Socket override for {}", key.reference),
                    value: mount_str(s.mount), options: options_with_default("From matrix / switch", MOUNTS),
                    on_commit: move |v: String| c_mnt(KeycapKeyChange::Mount { value: parse_mount(&v) }),
                }
                NumericField {
                    label: "Profile row".to_owned(), aria_label: format!("Profile row for {}", key.reference),
                    value: s.row.map_or(f64::NAN, f64::from), min: Some(1.0), max: Some(5.0), step: Some(1.0), precision: 0,
                    placeholder: "From matrix",
                    on_commit: move |v: f64| c_row(KeycapKeyChange::Row { value: Some(v.round() as u8) }),
                }
                if s.row.is_some() {
                    Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, onclick: move |_| c_row_rst(KeycapKeyChange::Row { value: None }), "Use matrix row" }
                }
                div { class: "od-field-row",
                    NumericField {
                        label: "Width".to_owned(), unit: "u", aria_label: format!("Keycap width for {}", key.reference),
                        value: units.map_or(f64::NAN, |u| u.x), min: Some(0.75), max: Some(7.0), step: Some(0.25),
                        placeholder: "Auto",
                        on_commit: move |v: f64| c_w(KeycapKeyChange::Units { value: Some(Vec2 { x: v, y: units.map_or(1.0, |u| u.y) }) }),
                    }
                    NumericField {
                        label: "Depth".to_owned(), unit: "u", aria_label: format!("Keycap depth for {}", key.reference),
                        value: units.map_or(f64::NAN, |u| u.y), min: Some(0.75), max: Some(7.0), step: Some(0.25),
                        placeholder: "Auto",
                        on_commit: move |v: f64| c_d(KeycapKeyChange::Units { value: Some(Vec2 { x: units.map_or(1.0, |u| u.x), y: v }) }),
                    }
                }
                if units.is_some() {
                    Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, onclick: move |_| c_u_rst(KeycapKeyChange::Units { value: None }), "Use envelope size" }
                }
            }
            p { class: "od-hint", "Changes apply to the 2D and 3D keycaps as you edit." }
            if let Some(msg) = actions.commit.error() { Alert { variant: AlertVariant::Destructive, "{msg}" } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_selected_key_returns_board_color_and_settings() {
        let mut doc = ProjectDoc::empty("d", "P");
        doc.boards.push(boardstudio_model::model::Board {
            id: "b1".into(),
            name: "B".into(),
            outline_ids: vec![],
            part_ids: vec!["k1".into()],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let view = KeycapsView {
            board_id: Rc::from("b1"),
            board_settings: KeycapBoardSettings::default(),
            keys: vec![KeycapsKey {
                id: Rc::from("k1"),
                reference: Rc::from("K1"),
                pose: boardstudio_model::model::Pose2 {
                    at: Vec2 { x: 0.0, y: 0.0 },
                    rotation: 0.0,
                },
                size: Vec2 { x: 18.0, y: 18.0 },
                color: Rc::from("#ffffff"),
                legend_color: Rc::from("#182331"),
                legend: Rc::from("A"),
                legend_source: crate::keycaps_scene::LegendSource::Binding,
                binding_label: Rc::from("A"),
                search_text: "k1 a".into(),
            }],
            matrices: vec![],
            assigned_count: 1,
        };
        let sel = project_selected_key(&doc, &view, Some("k1")).expect("selected");
        assert_eq!(sel.board_color, KeycapBoardSettings::default().color);
        assert!(project_selected_key(&doc, &view, Some("missing")).is_none());
    }
}

#[cfg(test)]
mod behavior_tests;
