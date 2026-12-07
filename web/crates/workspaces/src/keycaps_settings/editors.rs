use super::{KeycapsSettingsActions, PROFILES, SelectedKeySettings, profile_label};
use boardstudio_model::model::{
    KeycapKeyChange, KeycapMatrixChange, KeycapMatrixSettings, KeycapMount, KeycapProfile, Vec2,
};
use boardstudio_web_ui_shared::inspector_fields::{
    ColorSwatchPicker, NumericField, SelectField, TOUCH_CLS, TextCommitField,
};
use boardstudio_web_ui_shared::inspector_primitives::{PanelAccordion, SubSection};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
};
use dioxus::prelude::*;
use std::rc::Rc;

const MOUNTS: [(KeycapMount, &str, &str); 4] = [
    (KeycapMount::Mx, "mx", "MX cross"),
    (KeycapMount::ChocV1, "choc-v1", "Choc v1"),
    (KeycapMount::ChocV2, "choc-v2", "Choc v2 cross"),
    (KeycapMount::Alps, "alps", "Alps"),
];

fn select_options(default: &str, choices: &[(&str, &str)]) -> Vec<(String, String)> {
    std::iter::once(("", default))
        .chain(choices.iter().copied())
        .map(|(value, label)| (value.to_owned(), label.to_owned()))
        .collect()
}

fn profile_options(default: &str) -> Vec<(String, String)> {
    select_options(
        default,
        &PROFILES.map(|p| (profile_id(p), profile_label(p))),
    )
}

fn mount_options(default: &str) -> Vec<(String, String)> {
    select_options(default, &MOUNTS.map(|(_, id, label)| (id, label)))
}

fn profile_id(profile: KeycapProfile) -> &'static str {
    match profile {
        KeycapProfile::Cherry => "cherry",
        KeycapProfile::Oem => "oem",
        KeycapProfile::Dcs => "dcs",
        KeycapProfile::Dsa => "dsa",
        KeycapProfile::Sa => "sa",
        KeycapProfile::HiPro => "hi-pro",
        KeycapProfile::G20 => "g20",
        KeycapProfile::Choc => "choc",
    }
}

pub(super) fn profile_str(profile: Option<KeycapProfile>) -> String {
    profile.map_or("", profile_id).to_owned()
}

pub(super) fn parse_profile(value: &str) -> Option<KeycapProfile> {
    PROFILES
        .into_iter()
        .find(|profile| profile_id(*profile) == value)
}

pub(super) fn mount_str(mount: Option<KeycapMount>) -> String {
    MOUNTS
        .iter()
        .find_map(|&(m, id, _)| (Some(m) == mount).then_some(id))
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn parse_mount(value: &str) -> Option<KeycapMount> {
    MOUNTS
        .iter()
        .find_map(|&(mount, id, _)| (id == value).then_some(mount))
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
    let KeycapsMatrixSettingsEditorProps {
        matrix_id,
        matrix_name,
        settings,
        actions,
    } = props;
    let commit = Rc::new(move |change| actions.set_matrix(matrix_id.clone(), change));
    let [set_profile, set_first_row, set_wall, set_mount] = std::array::from_fn(|_| commit.clone());
    rsx! {
        SubSection { title: matrix_name.clone(),
            SelectField::<String> {
                label: "Profile".to_owned(), aria_label: format!("Keycap profile for {matrix_name}"),
                value: profile_str(settings.profile), options: profile_options("Unassigned"),
                on_commit: move |v: String| set_profile(KeycapMatrixChange::Profile { value: parse_profile(&v) })
            }
            PanelAccordion { title: "Dimensions & socket".to_owned(), default_open: false,
                div { class: "od-field-row",
                    NumericField { label: "First row".to_owned(), aria_label: format!("First profile row for {matrix_name}"), value: settings.first_row as f64, min: Some(1.0), max: Some(5.0), step: Some(1.0), precision: 0,
                        on_commit: move |v: f64| set_first_row(KeycapMatrixChange::FirstRow { value: v.round() as u8 })
                    }
                    NumericField { label: "Wall".to_owned(), unit: "mm", aria_label: format!("Wall thickness for {matrix_name}"), value: settings.wall_thickness, min: Some(0.8), max: Some(2.0), step: Some(0.1),
                        on_commit: move |value: f64| set_wall(KeycapMatrixChange::WallThickness { value })
                    }
                }
                SelectField::<String> {
                    label: "Socket".to_owned(), aria_label: format!("Keycap socket for {matrix_name}"),
                    value: mount_str(settings.mount), options: mount_options("From switch profile"),
                    on_commit: move |v: String| set_mount(KeycapMatrixChange::Mount { value: parse_mount(&v) })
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
    let commit = {
        let actions = actions.clone();
        let key_id = key.id.to_string();
        Rc::new(move |change| actions.set_key(key_id.clone(), change))
    };
    let [
        set_color,
        reset_color,
        set_legend,
        use_binding,
        blank_legend,
        set_profile,
        set_mount,
        set_row,
        reset_row,
        set_width,
        set_depth,
        reset_size,
    ] = std::array::from_fn(|_| commit.clone());
    let units = s.units;
    let has_custom_legend = s.legend.is_some();
    let blank = s.legend.as_deref() == Some("");
    let legend_label = if blank {
        "Legend · blank"
    } else if has_custom_legend {
        "Legend override"
    } else {
        "Legend · from binding"
    };
    rsx! {
        div { class: "grid min-w-0 gap-2 text-foreground", aria_label: "Keycap overrides for {key.reference}",
            ColorSwatchPicker {
                id: format!("keycaps-color-{}", dioxus::core::current_scope_id().0),
                label: "Cap color".to_owned(),
                aria_label: format!("Keycap color for {}", key.reference),
                custom_aria_label: format!("Custom cap color for {}", key.reference),
                value: s.color.as_deref().unwrap_or(&selected.board_color).to_owned(),
                swatches: palette_swatches,
                on_select: move |color: String| set_color(KeycapKeyChange::Color { value: Some(color) }),
            }
            if s.color.is_some() {
                Button { variant: ButtonVariant::Ghost, class: "justify-self-start {TOUCH_CLS}", onclick: move |_| reset_color(KeycapKeyChange::Color { value: None }), "Restore board color" }
            } else {
                p { class: "od-hint", "Inherited from board" }
            }
            TextCommitField {
                label: legend_label.to_owned(),
                aria_label: format!("Legend for {}", key.reference),
                value: s.legend.unwrap_or_default(),
                placeholder: if blank { "Blank cap".to_owned() } else if key.binding_label.is_empty() { "From binding".to_owned() } else { key.binding_label.to_string() },
                on_commit: move |v: String| set_legend(KeycapKeyChange::Legend { value: Some(v.chars().take(12).collect()) }),
            }
            div { class: "flex flex-wrap gap-1.5",
                if has_custom_legend {
                    Button { variant: ButtonVariant::Ghost, class: TOUCH_CLS, onclick: move |_| use_binding(KeycapKeyChange::Legend { value: None }), "Restore binding legend" }
                }
                Button { variant: ButtonVariant::Outline, class: TOUCH_CLS, disabled: blank, onclick: move |_| blank_legend(KeycapKeyChange::Legend { value: Some(String::new()) }), "Blank cap" }
            }
            PanelAccordion { title: "Profile, socket & size".to_owned(), default_open: false,
                SelectField::<String> {
                    label: "Profile".to_owned(), aria_label: format!("Profile override for {}", key.reference),
                    value: profile_str(s.profile), options: profile_options("From matrix"),
                    on_commit: move |v: String| set_profile(KeycapKeyChange::Profile { value: parse_profile(&v) }),
                }
                SelectField::<String> {
                    label: "Socket".to_owned(), aria_label: format!("Socket override for {}", key.reference),
                    value: mount_str(s.mount), options: mount_options("From matrix / switch"),
                    on_commit: move |v: String| set_mount(KeycapKeyChange::Mount { value: parse_mount(&v) }),
                }
                NumericField {
                    label: "Profile row".to_owned(), aria_label: format!("Profile row for {}", key.reference),
                    value: s.row.map_or(f64::NAN, f64::from), min: Some(1.0), max: Some(5.0), step: Some(1.0), precision: 0,
                    placeholder: "From matrix",
                    on_commit: move |v: f64| set_row(KeycapKeyChange::Row { value: Some(v.round() as u8) }),
                }
                if s.row.is_some() {
                    Button { variant: ButtonVariant::Ghost, class: TOUCH_CLS, onclick: move |_| reset_row(KeycapKeyChange::Row { value: None }), "Restore matrix row" }
                }
                div { class: "od-field-row",
                    NumericField {
                        label: "Width".to_owned(), unit: "u", aria_label: format!("Keycap width for {}", key.reference),
                        value: units.map_or(f64::NAN, |u| u.x), min: Some(0.75), max: Some(7.0), step: Some(0.25),
                        placeholder: "Auto",
                        on_commit: move |v: f64| set_width(KeycapKeyChange::Units { value: Some(Vec2 { x: v, y: units.map_or(1.0, |u| u.y) }) }),
                    }
                    NumericField {
                        label: "Depth".to_owned(), unit: "u", aria_label: format!("Keycap depth for {}", key.reference),
                        value: units.map_or(f64::NAN, |u| u.y), min: Some(0.75), max: Some(7.0), step: Some(0.25),
                        placeholder: "Auto",
                        on_commit: move |v: f64| set_depth(KeycapKeyChange::Units { value: Some(Vec2 { x: units.map_or(1.0, |u| u.x), y: v }) }),
                    }
                }
                if units.is_some() {
                    Button { variant: ButtonVariant::Ghost, class: TOUCH_CLS, onclick: move |_| reset_size(KeycapKeyChange::Units { value: None }), "Restore automatic size" }
                }
            }
            p { class: "od-hint", "Changes apply to the 2D and 3D keycaps as you edit." }
            if let Some(msg) = actions.commit.error() { Alert { variant: AlertVariant::Destructive, "{msg}" } }
        }
    }
}
