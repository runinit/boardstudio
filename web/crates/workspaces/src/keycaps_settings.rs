//! Declarative keycap settings editors backed directly by synchronous `runtime.commit`.
use super::keycaps_scene::{KeycapsKey, KeycapsView};
use boardstudio_model::model::{KeycapBoardSettings, KeycapKeySettings, KeycapProfile, ProjectDoc};

mod actions;
mod board;
mod editors;
mod palette;

pub use actions::{KeycapsEditSource, KeycapsSettingsActions, use_keycaps_settings_actions};
pub use board::{
    KeycapsBoardSettingsEditor, KeycapsBoardSettingsEditorProps, KeycapsClearanceField,
    KeycapsClearanceFieldProps,
};
pub use editors::{
    KeycapsMatrixSettingsEditor, KeycapsMatrixSettingsEditorProps, KeycapsSettingsEditor,
    KeycapsSettingsEditorProps,
};
pub use palette::{
    ActiveColorwayPalette, CUSTOM_PALETTES_STORAGE_KEY, ColorwayPaletteController,
    CustomColorwayPalette, load_custom_palettes, save_custom_palettes,
    use_colorway_palette_controller,
};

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

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::Vec2;
    use std::rc::Rc;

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
