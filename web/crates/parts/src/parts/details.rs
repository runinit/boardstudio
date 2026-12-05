use super::assembly_editor::{MatrixPresetId, preset_info};
use super::catalogue::{CatalogEntry, preferred_label};
use super::details_logic::{category_label, envelope_size, source_detail, source_name};
use boardstudio_web_ui_shared::inspector_primitives::{KeyValueRow, PanelSection};
use dioxus::prelude::*;

#[component]
pub fn SelectedDefinition(
    entry: Option<CatalogEntry>,
    #[props(default)] active_assembly: Option<MatrixPresetId>,
) -> Element {
    if let Some(preset_id) = active_assembly {
        let info = preset_info(preset_id);
        return rsx! {
            PanelSection {
                title: "Definition & fit".to_owned(),
                aria_label: "Selected assembly details",
                badge: info.mount_label(),
                div { class: "flex flex-col",
                    KeyValueRow { label: "Definition ID".to_owned(), value: info.definition_id.to_owned(), wrap: true }
                    KeyValueRow { label: "Source".to_owned(), value: "BoardStudio assembly preset".to_owned() }
                    KeyValueRow { label: "Composition".to_owned(), value: info.composition_label().to_owned() }
                    KeyValueRow { label: "Mount".to_owned(), value: info.mount_label().to_owned() }
                    KeyValueRow { label: "Switch profile".to_owned(), value: format!("{} · from selected part", info.mount_label()) }
                    KeyValueRow { label: "Cutout".to_owned(), value: info.cutout_label().to_owned() }
                    if let Some(entry) = entry.as_ref() {
                        if let Some((width, height)) = envelope_size(&entry.definition) {
                            KeyValueRow { label: "Courtyard".to_owned(), value: format!("{width:.1} × {height:.1} mm") }
                        }
                    }
                }
            }
        };
    }

    let Some(entry) = entry else {
        return rsx! {
            PanelSection {
                title: "Definition & fit".to_owned(),
                aria_label: "Selected component",
                p { class: "od-hint", "Choose a part or assembly from Catalog to inspect and customize it." }
            }
        };
    };
    let definition = entry.definition;
    let category = category_label(&definition);
    let source_name = source_name(entry.source, &definition);
    let source_detail = source_detail(&definition);
    let envelope = envelope_size(&definition);

    rsx! {
        PanelSection {
            title: "Definition & fit".to_owned(),
            aria_label: "Selected component details",
            badge: category,
            div { class: "flex flex-col",
                KeyValueRow { label: "Name".to_owned(), value: preferred_label(&definition).to_owned() }
                KeyValueRow { label: "Definition ID".to_owned(), value: definition.id.clone(), wrap: true }
                KeyValueRow { label: "Source".to_owned(), value: source_name.to_owned() }
                if let Some(source_detail) = source_detail {
                    KeyValueRow { label: "Library".to_owned(), value: source_detail, wrap: true }
                }
                KeyValueRow { label: "Pad count".to_owned(), value: format!("{} pads", definition.pads.len()) }
                if let Some((width, height)) = envelope {
                    KeyValueRow { label: "Courtyard".to_owned(), value: format!("{width:.1} × {height:.1} mm") }
                }
            }
        }
    }
}

// Category, source and envelope predicates live in the host-compatible
// `details_logic` module so the same projection runs under `cargo test`.
