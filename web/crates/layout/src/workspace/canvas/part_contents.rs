//! Memoized per-part SVG contents (outline, footprint `<use>`, keycap overlay, reference label).

use crate::layout_matrix_relations;
use boardstudio_model::model::{ProjectDoc, Side, Vec2};
use boardstudio_web_ui_shared::svg_points::polygon_points;
use dioxus::prelude::*;
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct PartSource {
    pub document: Arc<ProjectDoc>,
    pub part_index: usize,
    pub definition_index: Option<usize>,
}

impl PartialEq for PartSource {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.document, &other.document)
            && self.part_index == other.part_index
            && self.definition_index == other.definition_index
    }
}

#[component]
pub(super) fn PartContents(
    source: PartSource,
    selected: bool,
    dimmed: bool,
    layer_visible: bool,
    footprints_on: bool,
    footprint_symbol: Option<String>,
    show_keycap: Option<Vec2>,
    #[props(default)] anchor_target: bool,
    #[props(default)] hovered: bool,
    label_font: f64,
    part_label_y: f64,
) -> Element {
    #[cfg(any(test, feature = "test-support"))]
    super::record_part_content_render();

    let part = &source.document.parts[source.part_index];
    let definition = source
        .definition_index
        .map(|index| &source.document.definitions[index]);
    let courtyard = definition
        .map(|definition| polygon_points(&definition.courtyard))
        .unwrap_or_default();
    let overlay_class = if selected {
        "pointer-events-none [&_rect]:fill-selected [&_rect]:stroke-primary [&_rect]:[stroke-width:0.22] [&_rect]:[fill-opacity:0.75]"
    } else if hovered && dimmed {
        "pointer-events-none [&_rect]:fill-muted-foreground [&_rect]:stroke-muted-foreground [&_rect]:[stroke-width:0.42]"
    } else if hovered {
        "pointer-events-none [&_rect]:fill-selected/60 [&_rect]:stroke-primary [&_rect]:[stroke-width:0.42]"
    } else {
        "pointer-events-none [&_rect]:fill-geometry-body [&_rect]:stroke-geometry-outline [&_rect]:[stroke-width:0.22] [&_rect]:[fill-opacity:0.75]"
    };

    rsx! {
        if layer_visible {
            layout_matrix_relations::RelationPartOutline {
                key: "{part.id}",
                part_id: part.id.clone(),
                selected,
                dimmed,
                anchor_target,
                hovered,
                points: courtyard,
            }
        }
        if layer_visible && footprints_on {
            if let Some(symbol) = footprint_symbol {
                r#use { href: "#{symbol}" }
            }
        }
        if let Some(size) = show_keycap {
            {
                let inset = 1.5_f64.min(size.x / 6.0).min(size.y / 6.0);
                rsx! {
                    g {
                        class: "{overlay_class}",
                        "aria-hidden": "true",
                        "data-geometry": "keycap",
                        "data-selected": "{selected}",
                        "data-dimmed": "{dimmed}",
                        "data-hovered": "{hovered}",
                        rect { x: "{-size.x / 2.0}", y: "{-size.y / 2.0}", width: "{size.x}", height: "{size.y}", rx: "0.9" }
                        rect { class: "[fill-opacity:0.25]! [stroke-width:0.14]!", x: "{-size.x / 2.0 + inset}", y: "{-size.y / 2.0 + inset}", width: "{size.x - inset * 2.0}", height: "{size.y - inset * 2.0}", rx: "0.7" }
                    }
                    rect {
                        class: "cursor-grab fill-transparent stroke-none [pointer-events:all]",
                        "data-geometry": "part-hit-area",
                        x: "{-size.x / 2.0}",
                        y: "{-size.y / 2.0}",
                        width: "{size.x}",
                        height: "{size.y}",
                    }
                }
            }
        }
        if layer_visible && show_keycap.is_none() {
            text {
                transform: if matches!(part.side, Side::Back) { "scale(-1,-1)" } else { "scale(1,-1)" },
                text_anchor: "middle",
                class: "pointer-events-none fill-geometry-label font-sans [font-variant-numeric:tabular-nums]",
                style: "font-size:{label_font}px",
                "data-part-label": "",
                x: "0",
                y: "{part_label_y}",
                "{part.reference}"
            }
        }
    }
}
