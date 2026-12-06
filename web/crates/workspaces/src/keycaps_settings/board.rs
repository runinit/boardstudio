use super::palette::{
    ActiveColorwayPalette, ColorwayPaletteController, CustomColorwayPalette, PaletteChoice,
    colorway_chips, next_custom_palette_name,
};
use super::{KeycapsSettingsActions, profile_label};
use boardstudio_model::keycaps::{COLORWAY_PRESETS, STUDIO_DEFAULT};
use boardstudio_model::model::{KeycapBoardChange, KeycapBoardSettings, KeycapProfile};
use boardstudio_web_ui_shared::inspector_fields::{
    ColorSwatchPicker, NumericField, TOUCH_CLS, TextField, is_valid_hex_color,
};
use boardstudio_web_ui_shared::inspector_primitives::{ChoiceRow, PanelSection};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
};
use dioxus::prelude::*;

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
    let custom_palettes = props.palettes.custom_palettes();
    let draft = PaletteDraft {
        open: use_signal(|| false),
        name: use_signal(String::new),
        chips: use_signal(|| STUDIO_DEFAULT.chips.map(str::to_owned)),
        error: use_signal(|| None),
    };
    let colorway = colorway_section(&props, &custom_palettes, draft);
    let profile_and_legends = profile_and_legends_section(props);
    rsx! { {colorway} {profile_and_legends} }
}

#[derive(Clone, Copy)]
struct PaletteDraft {
    open: Signal<bool>,
    name: Signal<String>,
    chips: Signal<[String; 4]>,
    error: Signal<Option<String>>,
}

fn colorway_section(
    props: &KeycapsBoardSettingsEditorProps,
    custom_palettes: &[CustomColorwayPalette],
    mut draft: PaletteDraft,
) -> Element {
    let active = &props.active_palette;
    let cur_cap = props.settings.color.to_ascii_lowercase();
    let cur_legend = props.settings.legend_color.to_ascii_lowercase();
    let draft_chips = colorway_chips(
        &cur_cap,
        &cur_legend,
        active.chips.each_ref().map(String::as_str),
    );
    let preset_button = |preset: PaletteChoice<'_>| {
        let is_active =
            preset.matches_id(&active.id) && cur_cap == preset.cap && cur_legend == preset.legend;
        render_palette_button(preset, is_active, &props.actions, &props.palettes)
    };
    let palettes_for_add = props.palettes.clone();

    rsx! {
        PanelSection { title: "Board colorway".to_owned(),
            div { class: "od-preset-grid", role: "group", aria_label: "Colorway presets",
                for preset in COLORWAY_PRESETS.iter() {
                    {preset_button(PaletteChoice::builtin(preset))}
                }
                for custom in custom_palettes {
                    {preset_button(PaletteChoice::custom(custom))}
                }
                button {
                    key: "__add_palette__",
                    r#type: "button",
                    class: "od-preset od-preset-add",
                    aria_expanded: (draft.open)(),
                    title: "Create a custom colorway palette",
                    onclick: move |_| {
                        let next_open = !(draft.open)();
                        if next_open {
                            let existing = palettes_for_add.custom_palettes();
                            draft.name.set(next_custom_palette_name(&existing));
                            draft.chips.set(draft_chips.clone());
                            draft.error.set(None);
                        }
                        draft.open.set(next_open);
                    },
                    span { "+ Add palette" }
                    span { class: "od-preset-add-sub", "Custom" }
                }
            }
            if active.is_custom && !(draft.open)() {
                {
                    let mut palettes = props.palettes.clone();
                    let id = active.id.clone();
                    let name = &active.name;
                    rsx! {
                        div { class: "flex justify-end",
                            Button {
                                variant: ButtonVariant::Ghost,
                                class: "h-auto px-2 py-1 text-xs text-muted-foreground {TOUCH_CLS}",
                                aria_label: format!("Remove custom palette {name}"),
                                onclick: move |_| palettes.remove_custom_palette(&id),
                                "Remove \"{name}\""
                            }
                        }
                    }
                }
            }
            if (draft.open)() {
                {custom_palette_form(draft, props.palettes.clone(), props.actions.clone())}
            }
        }
    }
}

fn render_palette_button(
    preset: PaletteChoice<'_>,
    is_active: bool,
    actions: &KeycapsSettingsActions,
    palettes: &ColorwayPaletteController,
) -> Element {
    let id = preset.id();
    let actions = actions.clone();
    let palettes = palettes.clone();
    let name = preset.name;
    let cap = preset.cap.to_owned();
    let legend = preset.legend.to_owned();
    let chips = preset.chips;
    rsx! {
        button {
            key: "{id}",
            r#type: "button",
            class: if is_active { "od-preset is-active" } else { "od-preset" },
            aria_pressed: is_active,
            title: "Apply {name} colorway",
            onclick: move |_| {
                let board_id = actions.board_id();
                palettes.select_palette(board_id, &cap, &legend, &id);
                actions.set_board_colorway(board_id.to_owned(), cap.clone(), legend.clone());
            },
            span { "{name}" }
            span { class: "od-preset-chips", "aria-hidden": "true",
                for (idx, chip) in chips.iter().enumerate() {
                    i { key: "{idx}", style: "background: {chip}" }
                }
            }
        }
    }
}

fn custom_palette_form(
    mut draft: PaletteDraft,
    mut palettes: ColorwayPaletteController,
    actions: KeycapsSettingsActions,
) -> Element {
    rsx! {
        div { class: "od-item-card", role: "group", aria_label: "Create custom palette",
            TextField {
                id: "keycaps-custom-palette-name".to_owned(),
                label: "Palette name".to_owned(),
                aria_label: "Palette name",
                placeholder: "My colorway",
                value: (draft.name)(),
                error: (draft.error)(),
                oninput: move |e: FormEvent| {
                    draft.name.set(e.value());
                    if draft.error.peek().is_some() {
                        draft.error.set(None);
                    }
                },
            }
            div { class: "grid gap-1.5",
                span { class: "text-[11px] font-semibold text-muted-foreground", "Palette swatches" }
                div { class: "od-swatch-row", role: "group", aria_label: "Custom palette swatches",
                    for (idx, chip_label) in ["Cap", "Modifier", "Accent", "Legend"].iter().enumerate() {
                        {
                            let val = draft.chips.read()[idx].clone();
                            let mut chips = draft.chips;
                            let update = move |e: FormEvent| {
                                let next = e.value();
                                if is_valid_hex_color(&next) {
                                    chips.write()[idx] = next.to_ascii_lowercase();
                                }
                            };
                            rsx! {
                                label { key: "{idx}", class: "grid justify-items-center gap-1 text-[10px] text-muted-foreground",
                                    input {
                                        r#type: "color",
                                        class: "od-swatch od-swatch-input",
                                        aria_label: format!("{chip_label} swatch"),
                                        value: "{val}",
                                        oninput: update,
                                        onchange: update,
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
                        let chips = draft.chips.read().clone();
                        let board_id = actions.board_id();
                        if let Some(created) = palettes.add_custom_palette(board_id, (draft.name)(), chips) {
                            actions.set_board_colorway(board_id.to_owned(), created.cap, created.legend);
                            draft.open.set(false);
                            draft.error.set(None);
                        } else {
                            draft.error.set(Some("Enter a palette name.".to_owned()));
                        }
                    },
                    "Save palette"
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    class: TOUCH_CLS,
                    onclick: move |_| {
                        draft.open.set(false);
                        draft.error.set(None);
                    },
                    "Cancel"
                }
            }
        }
    }
}

fn profile_and_legends_section(props: KeycapsBoardSettingsEditorProps) -> Element {
    let KeycapsBoardSettingsEditorProps {
        settings,
        actions,
        active_palette,
        uniform_profile,
        matrix_ids,
        ..
    } = props;
    let profile_actions = actions.clone();
    let cap_actions = actions.clone();
    let legend_actions = actions.clone();
    rsx! {
        PanelSection { title: "Profile & legends".to_owned(),
            if !matrix_ids.is_empty() {
                ChoiceRow::<Option<KeycapProfile>> {
                    aria_label: "Common profiles".to_owned(),
                    value: uniform_profile,
                    options: [KeycapProfile::Cherry, KeycapProfile::Dsa, KeycapProfile::Choc, KeycapProfile::Sa]
                        .map(|profile| (Some(profile), profile_label(profile).to_owned()))
                        .to_vec(),
                    on_select: move |profile| profile_actions.set_board_matrices_profile(matrix_ids.clone(), profile),
                }
            }
            ColorSwatchPicker {
                id: "keycaps-board-color".to_owned(),
                label: "Board cap color".to_owned(),
                aria_label: "Board keycap color".to_owned(),
                custom_aria_label: "Custom board cap color".to_owned(),
                value: settings.color,
                swatches: active_palette.swatches.clone(),
                on_select: move |value: String| cap_actions.set_board(KeycapBoardChange::Color { value }),
            }
            ColorSwatchPicker {
                id: "keycaps-board-legend".to_owned(),
                label: "Legend color".to_owned(),
                aria_label: "Board legend color".to_owned(),
                custom_aria_label: "Custom board legend color".to_owned(),
                value: settings.legend_color,
                swatches: active_palette.swatches,
                on_select: move |value: String| legend_actions.set_board(KeycapBoardChange::LegendColor { value }),
            }
            if let Some(msg) = actions.commit.error() {
                Alert { variant: AlertVariant::Destructive, "{msg}" }
            }
        }
    }
}

#[component]
pub fn KeycapsClearanceField(clearance: f64, actions: KeycapsSettingsActions) -> Element {
    rsx! {
        NumericField {
            label: "Minimum clearance".to_owned(),
            unit: "mm",
            aria_label: "Keycap clearance",
            value: clearance,
            min: Some(0.0),
            max: Some(5.0),
            step: Some(0.1),
            on_commit: move |value: f64| actions.set_board(KeycapBoardChange::Clearance { value }),
        }
    }
}
