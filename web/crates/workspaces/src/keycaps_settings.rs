//! Declarative keycap settings editors backed directly by synchronous `runtime.commit`.
use super::keycaps_scene::{KeycapsKey, KeycapsView};
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution, Scope, SnapshotToken};
use boardstudio_model::model::{
    EditOperation, KeycapBoardChange, KeycapBoardSettings, KeycapKeyChange, KeycapKeySettings,
    KeycapMatrixChange, KeycapMatrixSettings, KeycapMount, KeycapProfile, ProjectDoc, Vec2,
};
use boardstudio_web_ui_model::{ScopedOwner, Workspace};
use boardstudio_web_ui_shared::inspector_fields::{
    NumericField, SelectField, TOUCH_CLS, TextCommitField, TextField,
};
use boardstudio_web_ui_shared::inspector_primitives::{ChoiceRow, DisclosureCard, SectionHeading};
use boardstudio_web_ui_shared::scoped_commit::{LiveOwner, ScopedCommit, use_scoped_commit};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
    input::InputType,
};
use dioxus::prelude::*;
use std::rc::Rc;

struct ColorwayPreset {
    name: &'static str,
    cap: &'static str,
    legend: &'static str,
    chips: [&'static str; 4],
}

const COLORWAY_PRESETS: [ColorwayPreset; 8] = [
    ColorwayPreset {
        name: "Graphite Lab",
        cap: "#252a32",
        legend: "#edf1f7",
        chips: ["#252a32", "#3a414d", "#8e5aa5", "#edf1f7"],
    },
    ColorwayPreset {
        name: "Botanical Teal",
        cap: "#397568",
        legend: "#f5f7f6",
        chips: ["#397568", "#599184", "#d8e4df", "#1e2a28"],
    },
    ColorwayPreset {
        name: "Dolch Dark",
        cap: "#2d3035",
        legend: "#e6e8ec",
        chips: ["#2d3035", "#5a5f66", "#b89660", "#e6e8ec"],
    },
    ColorwayPreset {
        name: "Terminal",
        cap: "#1d2420",
        legend: "#7fd696",
        chips: ["#1d2420", "#2f4739", "#5ca874", "#9ee6b2"],
    },
    ColorwayPreset {
        name: "Porcelain",
        cap: "#ece8df",
        legend: "#182331",
        chips: ["#ece8df", "#d4cfc4", "#55718f", "#182331"],
    },
    ColorwayPreset {
        name: "Orchid Dusk",
        cap: "#3d2f45",
        legend: "#f3e8f8",
        chips: ["#3d2f45", "#694a78", "#c27ba0", "#f3e8f8"],
    },
    ColorwayPreset {
        name: "Red Clay",
        cap: "#8c4a3c",
        legend: "#f7efe8",
        chips: ["#e6d4c3", "#8c4a3c", "#4f6d5c", "#262322"],
    },
    ColorwayPreset {
        name: "North Coast",
        cap: "#29445c",
        legend: "#f0f5fa",
        chips: ["#dce6ef", "#6286a3", "#d69d52", "#29445c"],
    },
];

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
            if matrix_ids.iter().any(|id| {
                !document.matrices.iter().any(|matrix| {
                    matrix.id == *id
                        && (matrix.board_id.as_deref() == Some(board.id.as_str())
                            || matrix
                                .part_ids
                                .iter()
                                .any(|part| board.part_ids.contains(part)))
                })
            }) {
                return Resolution::Retire(
                    "A keycap matrix no longer belongs to this board.".into(),
                );
            }
            let changed = matrix_ids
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
        workspace() == Workspace::Keycaps && current_scope.as_ref() == Some(&s.scope)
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

#[derive(Props, Clone, PartialEq)]
pub struct KeycapsBoardSettingsEditorProps {
    pub settings: KeycapBoardSettings,
    pub actions: KeycapsSettingsActions,
    #[props(default)]
    pub uniform_profile: Option<KeycapProfile>,
    #[props(default)]
    pub matrix_ids: Vec<String>,
}

#[component]
pub fn KeycapsBoardSettingsEditor(props: KeycapsBoardSettingsEditorProps) -> Element {
    let (settings, actions, uniform_profile, matrix_ids) = (
        props.settings,
        props.actions,
        props.uniform_profile,
        props.matrix_ids,
    );
    let board_id = actions.owner.scope.board_id.clone();
    let (a1, a2, a_prof) = (actions.clone(), actions.clone(), actions.clone());
    let (b1, b2) = (board_id.clone(), board_id.clone());
    let cur_cap = settings.color.to_ascii_lowercase();
    let cur_legend = settings.legend_color.to_ascii_lowercase();
    let has_matrices = !matrix_ids.is_empty();

    rsx! {
        section { class: "od-panel-section", aria_label: "Board colorway",
            SectionHeading { title: "Board colorway".to_owned() }
            div { class: "od-preset-grid", role: "group", aria_label: "Colorway presets",
                for preset in COLORWAY_PRESETS.iter() {
                    {
                        let is_active = cur_cap == preset.cap && cur_legend == preset.legend;
                        let a_col = actions.clone();
                        let b_col = board_id.clone();
                        let cap = preset.cap;
                        let legend = preset.legend;
                        rsx! {
                            button {
                                key: "{preset.name}",
                                r#type: "button",
                                class: if is_active { "od-preset is-active" } else { "od-preset" },
                                aria_pressed: is_active,
                                title: "Apply {preset.name} colorway",
                                onclick: move |_| {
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
            }
        }

        section { class: "od-panel-section", aria_label: "Profile & legends",
            SectionHeading { title: "Profile & legends".to_owned() }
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
            div { class: "od-field-row",
                TextField {
                    id: "keycaps-board-color".to_owned(),
                    label: "Board cap color".to_owned(),
                    aria_label: "Board keycap color",
                    r#type: InputType::Color,
                    value: settings.color.clone(),
                    oninput: move |e: FormEvent| a1.commit(b1.clone(), EditOperation::SetKeycapBoard { board_id: b1.clone(), change: KeycapBoardChange::Color { value: e.value() } }),
                }
                TextField {
                    id: "keycaps-board-legend".to_owned(),
                    label: "Legend color".to_owned(),
                    aria_label: "Board legend color",
                    r#type: InputType::Color,
                    value: settings.legend_color.clone(),
                    oninput: move |e: FormEvent| a2.commit(b2.clone(), EditOperation::SetKeycapBoard { board_id: b2.clone(), change: KeycapBoardChange::LegendColor { value: e.value() } }),
                }
            }
            div { class: "od-swatch-row", role: "group", aria_label: "Legend color swatches",
                for (swatch, label) in [
                    ("#edf1f7", "Ivory legend"), ("#182331", "Ink legend"), ("#ffffff", "White legend"),
                    ("#b89660", "Gold legend"), ("#7fd696", "Mint legend"), ("#c27ba0", "Orchid legend"),
                ] {
                    {
                        let a_sw = actions.clone();
                        let b_sw = board_id.clone();
                        let is_active = cur_legend == swatch;
                        rsx! {
                            button {
                                key: "{swatch}",
                                r#type: "button",
                                class: if is_active { "od-swatch is-active" } else { "od-swatch" },
                                style: "background: {swatch}",
                                aria_label: label,
                                aria_pressed: is_active,
                                onclick: move |_| a_sw.commit(b_sw.clone(), EditOperation::SetKeycapBoard { board_id: b_sw.clone(), change: KeycapBoardChange::LegendColor { value: swatch.to_owned() } }),
                            }
                        }
                    }
                }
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
            DisclosureCard { title: "Dimensions & socket".to_owned(), default_open: false,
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
}

#[component]
pub fn KeycapsSettingsEditor(props: KeycapsSettingsEditorProps) -> Element {
    let (selected, actions) = (props.selected, props.actions);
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
            TextField {
                id: format!("keycaps-color-{}", dioxus::core::current_scope_id().0),
                label: "Cap color".to_owned(), aria_label: format!("Keycap color for {}", key.reference),
                r#type: InputType::Color, value: s.color.as_deref().unwrap_or(&selected.board_color).to_owned(),
                oninput: move |e: FormEvent| c_col(KeycapKeyChange::Color { value: Some(e.value()) }),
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
            DisclosureCard { title: "Profile, socket & size".to_owned(), default_open: false,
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
