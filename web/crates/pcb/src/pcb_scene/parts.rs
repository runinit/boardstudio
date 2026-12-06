use super::{PcbFootprints, PcbPartHit, PcbPartPointerDown, PcbSceneProps, part_pose};
use boardstudio_model::model::{Pose2, Side, Vec2};
use boardstudio_web_ui_shared::dom;
use boardstudio_web_ui_shared::footprint_graphics::points_rect;
use boardstudio_web_ui_shared::svg_points::polygon_points;
use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use std::collections::{BTreeSet, HashMap};

pub(super) fn render(
    props: &PcbSceneProps,
    footprints: &PcbFootprints,
    transforms: &HashMap<&str, Pose2>,
    hidden_layers: &BTreeSet<String>,
    show_footprints: bool,
) -> Element {
    let PcbSceneProps {
        snapshot,
        document,
        scope,
        selected_ids,
        generation,
        on_part_hit,
        on_part_pointer_down,
        ..
    } = props;
    let generation = *generation;
    let on_part_hit = *on_part_hit;
    let on_part_pointer_down = *on_part_pointer_down;
    let selected_set: BTreeSet<&str> = selected_ids.iter().map(String::as_str).collect();

    rsx! {
        for (part, definition, template_id) in footprints.instances(document) {
            {
                let pose = part_pose(transforms, part);
                let is_back = matches!(&part.side, Side::Back);
                let side_transform = if is_back { "scale(-1 1)" } else { "" };
                let text_transform = if is_back { "scale(-1,-1)" } else { "scale(1,-1)" };
                let selected = selected_set.contains(part.id.as_str());
                let part_id = part.id.clone();
                let hit = PcbPartHit {
                    scope: scope.clone(),
                    token: snapshot.token,
                    generation,
                    part_id: part_id.clone(),
                    additive: false,
                    range: false,
                };
                let click_target = hit.clone();
                let keyboard_target = hit.clone();
                let reference = &part.reference;
                let definition_name = definition.map(|definition| definition.name.as_str()).unwrap_or("Part definition unavailable");
                let label = format!("{reference}, {definition_name}, X {:.2} Y {:.2}", pose.at.x, pose.at.y);
                let resolved = definition.map(|definition| definition.effective_courtyard(part.keycap));
                let courtyard_points: &[Vec2] = resolved.as_ref().map(|resolved| &*resolved.points).unwrap_or(&[]);
                let courtyard = polygon_points(courtyard_points);
                // Preserve the missing-definition hit affordance without drawing a courtyard.
                let hit_bounds = points_rect(courtyard_points).unwrap_or((-4.0, -4.0, 8.0, 8.0));
                rsx! {
                    g {
                        key: "part-{part_id}",
                        class: "cursor-grab",
                        style: "cursor: pointer",
                        transform: "translate({pose.at.x} {pose.at.y}) rotate({pose.rotation}) {side_transform}",
                        role: "button",
                        tabindex: "0",
                        "aria-pressed": "{selected}",
                        "aria-label": "{label}",
                        "data-part-id": "{part.id}",
                        onpointerdown: move |event: PointerEvent| {
                            if event.trigger_button() != Some(MouseButton::Primary) { return; }
                            // Stop Dioxus bubbling as well as the native event below.
                            // A deselected part starts no drag to guard the empty-space path.
                            event.prevent_default();
                            event.stop_propagation();
                            let modifiers = event.data().modifiers();
                            let client = event.client_coordinates();
                            on_part_pointer_down.call(PcbPartPointerDown {
                                scope: hit.scope.clone(),
                                token: hit.token,
                                generation: hit.generation,
                                part_id: hit.part_id.clone(),
                                pointer_id: i64::from(event.pointer_id()),
                                client_x: client.x as i32,
                                client_y: client.y as i32,
                                additive: modifiers.ctrl() || modifiers.meta(),
                                range: modifiers.shift(),
                            });
                        },
                        onclick: move |event: MouseEvent| {
                            event.stop_propagation();
                            // Pointer selection is already applied on pointerdown.
                            // Capture can retarget this compatibility click to the SVG.
                            // Keep click-only accessibility activation, without toggling twice.
                            if dom::mouse_click_from_pointer(&event) {
                                return;
                            }
                            let modifiers = event.data().modifiers();
                            on_part_hit.call(PcbPartHit {
                                additive: modifiers.ctrl() || modifiers.meta(),
                                range: modifiers.shift(),
                                ..click_target.clone()
                            });
                        },
                        onkeydown: move |event: KeyboardEvent| {
                            let key = event.data().key().to_string();
                            if key != "Enter" && key != " " { return; }
                            event.prevent_default();
                            event.stop_propagation();
                            let modifiers = event.data().modifiers();
                            on_part_hit.call(PcbPartHit {
                                additive: modifiers.ctrl() || modifiers.meta(),
                                range: modifiers.shift(),
                                ..keyboard_target.clone()
                            });
                        },
                        if !courtyard.is_empty() && !hidden_layers.contains("Courtyards") {
                            polygon { points: "{courtyard}", "data-layer": "Courtyards", class: if selected { "fill-selected stroke-primary stroke-[0.8] cursor-grab" } else { "fill-geometry-body stroke-geometry-part stroke-[0.4] cursor-grab" } }
                        }
                        if show_footprints && let Some(idx) = template_id {
                            r#use { href: "#pcb-fp-{idx}" }
                        }
                        if !hidden_layers.contains("References") {
                            text { transform: "{text_transform}", text_anchor: "middle", class: "font-mono text-[1.8px] fill-geometry-label pointer-events-none", "data-layer": "References", x: "0", y: "-5.2", "{reference}" }
                        }
                        rect {
                            class: "fill-transparent stroke-none [pointer-events:all] cursor-grab",
                            style: "cursor: pointer",
                            x: "{hit_bounds.0}",
                            y: "{hit_bounds.1}",
                            width: "{hit_bounds.2}",
                            height: "{hit_bounds.3}",
                        }
                    }
                }
            }
        }
    }
}
