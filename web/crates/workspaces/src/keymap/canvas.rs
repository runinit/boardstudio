use super::view::KeymapView;
use crate::keycaps_scene::DesignBoardOutline;
use boardstudio_model::model::Contour;
use boardstudio_web_ui_shared::canvas_surface::CanvasGestureHost;
use dioxus::prelude::*;
use std::{collections::BTreeSet, rc::Rc};

/// Render key targets into the existing board SVG coordinate system.
#[component]
pub fn KeymapCanvas(
    view: Rc<KeymapView>,
    contours: Rc<[Contour]>,
    selected_ids: BTreeSet<String>,
    on_select_key: EventHandler<String>,
) -> Element {
    rsx! {
        g {
            DesignBoardOutline { contours }
            for (index, key) in view.keys.iter().enumerate() {
                KeymapKeyTile {
                    key: "{key.id}",
                    key_item: KeymapTileKey { view: view.clone(), index },
                    selected: selected_ids.contains(key.id.as_ref()),
                    on_select_key,
                }
            }
        }
    }
}

#[derive(Clone)]
struct KeymapTileKey {
    view: Rc<KeymapView>,
    index: usize,
}

impl PartialEq for KeymapTileKey {
    fn eq(&self, other: &Self) -> bool {
        (Rc::ptr_eq(&self.view, &other.view) && self.index == other.index)
            || self.view.keys[self.index] == other.view.keys[other.index]
    }
}

#[component]
fn KeymapKeyTile(
    key_item: KeymapTileKey,
    selected: bool,
    on_select_key: EventHandler<String>,
) -> Element {
    let key = &key_item.view.keys[key_item.index];
    let id = &key.id;
    let click_id = id.clone();
    let keyboard_id = id.clone();
    let reference = &key.reference;
    let color = &key.color;
    let pan_armed = try_use_context::<CanvasGestureHost>().map(|host| host.pan_armed);
    let pose = key.pose;
    let size = key.size;
    let binding = key.binding_title.as_ref();
    let visible_binding = if binding == "Unassigned" {
        "—"
    } else {
        binding
    };
    let font_size = (4.4_f64).min(14.0 / (visible_binding.chars().count().max(1) as f64) * 1.3);
    rsx! {
        g {
            class: if selected { "cursor-pointer outline-none [&>rect]:fill-selected [&>rect]:stroke-primary [&>rect]:stroke-[0.8] [&_text]:pointer-events-none" } else { "cursor-pointer outline-none hover:[&>rect]:stroke-primary focus-visible:[&>rect]:fill-selected focus-visible:[&>rect]:stroke-primary focus-visible:[&>rect]:stroke-[0.8] [&_text]:pointer-events-none" },
            transform: "translate({pose.at.x} {pose.at.y}) rotate({pose.rotation})",
            role: "button",
            tabindex: "0",
            "aria-label": "Edit key {reference}, binding {binding}, key ID {id}",
            onclick: move |event| {
                event.stop_propagation();
                // A drag that ends over a tile pans; it never selects.
                if pan_armed.as_ref().is_some_and(|armed| armed()) {
                    return;
                }
                on_select_key.call(click_id.to_string());
            },
            onkeydown: move |event: KeyboardEvent| {
                let pressed = event.data().key().to_string();
                if pressed == "Enter" || pressed == " " {
                    event.prevent_default();
                    event.stop_propagation();
                    on_select_key.call(keyboard_id.to_string());
                }
            },
            rect {
                class: "fill-keycap-face stroke-keycap-rule stroke-[0.25]",
                x: "{-size.x / 2.0}",
                y: "{-size.y / 2.0}",
                width: "{size.x}",
                height: "{size.y}",
                rx: "1.3",
                "data-document-color": "{color}",
            }
            g { transform: "scale(1 -1)",
                text {
                    class: if binding == "Unassigned" {
                        "fill-muted-foreground font-sans text-[4.6px] font-medium pointer-events-none"
                    } else {
                        "fill-keycap-ink font-sans text-[4.6px] font-semibold pointer-events-none"
                    },
                    text_anchor: "middle",
                    dominant_baseline: "central",
                    font_size: "{font_size}",
                    "{visible_binding}"
                }
            }
        }
    }
}
