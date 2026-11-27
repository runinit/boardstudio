use super::catalogue::{CatalogEntry, preferred_label};
use super::details_logic::{category_label, envelope_size, source_detail, source_name};
use boardstudio_web_ui_shared::inspector_primitives::{KeyValueRow, SectionHeading};
use dioxus::prelude::*;

#[component]
pub fn SelectedDefinition(entry: Option<CatalogEntry>) -> Element {
    let Some(entry) = entry else {
        return rsx! {
            section { class: "flex flex-col gap-1.5", "aria-label": "Selected component",
                SectionHeading { title: "Select a component".to_owned() }
                p { class: "m-0 text-xs text-muted-foreground", "Choose a footprint from the catalogue to inspect its definition." }
            }
        };
    };
    let definition = entry.definition;
    let category = category_label(&definition);
    let source_name = source_name(entry.source, &definition);
    let source_detail = source_detail(&definition);
    let envelope = envelope_size(&definition);

    rsx! {
        section { class: "flex flex-col gap-1.5", "aria-label": "Selected component details",
            SectionHeading {
                title: preferred_label(&definition),
                badge: category,
            }
            div { class: "flex flex-col",
                KeyValueRow { label: "Definition ID".to_owned(), value: definition.id.clone(), wrap: true }
                KeyValueRow { label: "Catalogue source".to_owned(), value: source_name.to_owned() }
                if let Some(source_detail) = source_detail {
                    KeyValueRow { label: "Source detail".to_owned(), value: source_detail, wrap: true }
                }
                KeyValueRow { label: "Pads".to_owned(), value: definition.pads.len().to_string() }
                if let Some((width, height)) = envelope {
                    KeyValueRow { label: "Courtyard".to_owned(), value: format!("{width:.1} × {height:.1} mm") }
                }
            }
        }
    }
}

// Category, source and envelope predicates live in the host-compatible
// `details_logic` module so the same projection runs under `cargo test`.
