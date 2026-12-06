//! 2D footprint drawing: pads, member outlines and graphics, and the preview layer panel.
use super::*;

/// 2D pad SVG shared with the footprint graphics renderer: delegates to
/// [`footprint_graphics::render_pad_svg`] with the Parts 2D style (copper fill
/// `fill-geometry-part stroke-none`, [`footprint_graphics::pad_drill_class`]
/// drill holes with `is-mechanical` for non-plated holes, `require_positive_drill`
/// and pad number labels) so the preview and the custom-definition editor agree.
pub(super) fn render_pad(
    pad: &Pad,
    copper_layer: &str,
    hide_drill: bool,
    hide_number: bool,
) -> Element {
    footprint_graphics::render_pad_svg(
        pad,
        footprint_graphics::PadRenderStyle {
            show_copper: true,
            show_drill: !hide_drill,
            show_number: !hide_number,
            copper_layer: Some(copper_layer),
            drill_layer: Some("Drills"),
            rect_class: Some("fill-geometry-part stroke-none"),
            drill_class: footprint_graphics::pad_drill_class(pad),
            require_positive_drill: true,
        },
    )
}

#[component]
fn PartsPreviewLayers(
    layers: Vec<PreviewLayer>,
    hidden: BTreeSet<String>,
    on_toggle: EventHandler<String>,
) -> Element {
    let mut groups = Vec::<(&'static str, Vec<PreviewLayer>)>::new();
    for layer in layers {
        if let Some((_, entries)) = groups.iter_mut().find(|(group, _)| *group == layer.group) {
            entries.push(layer);
        } else {
            groups.push((layer.group, vec![layer]));
        }
    }
    rsx! {
        LayerPanel {
            trigger_label: "Preview layers",
            trigger_id: "m1-parts-preview-layers-trigger",
            list_id: "m1-parts-preview-layers-list",
            for (group_name, group_layers) in groups {
                div { key: "{group_name}", class: "grid gap-0.5 [&:not(:first-child)]:mt-1 [&:not(:first-child)]:pt-1 [&:not(:first-child)]:border-t [&:not(:first-child)]:border-border", role: "group", "aria-label": "{group_name}",
                    div { class: "pt-[9px] px-1.5 pb-1 text-muted-foreground font-semibold", "{group_name}" }
                    for layer in group_layers {
                        { let id = layer.id.clone();
                          let visible = !hidden.contains(&id);
                          let action = if visible { "Hide" } else { "Show" };
                          rsx! {
                              LayerToggleButton {
                                  key: "{layer.id}",
                                  label: layer.label.clone(),
                                  swatch: layer.label.clone(),
                                  aria_label: format!("{action} {}", layer.label),
                                  visible,
                                  on_toggle: move |_| on_toggle.call(id.clone()),
                              }
                          }
                        }
                    }
                }
            }
        }
    }
}

/// The 2D pane body: preparation/failure status, or the pan-zoom footprint
/// drawing with its local layer panel (dock-driven stages publish layers instead).
pub(super) fn footprint_content(
    definition: &PartDefinition,
    recipe_pending: bool,
    matching: Option<Result<PreviewContent, PreviewFailure>>,
    hidden: BTreeSet<String>,
    visibility: Signal<Visibility>,
    dock_driven: bool,
) -> Element {
    let svg_bg_class = if dock_driven {
        "block w-full h-full min-h-[200px] bg-transparent touch-none"
    } else {
        "block w-full h-full min-h-[250px] bg-canvas touch-none max-[760px]:h-[54svh] max-[760px]:min-h-[270px] [section[aria-roledescription=carousel]_&]:static [section[aria-roledescription=carousel]_&]:flex-1 [section[aria-roledescription=carousel]_&]:min-h-0 [section[aria-roledescription=carousel]_&]:h-[180px]"
    };
    let definition_id = definition.id.clone();
    let toggle_layer = move |layer_id: String| {
        toggle_layer_in(visibility, &definition_id, &layer_id);
    };
    rsx! {
        if recipe_pending {
            div { class: "parts-pane-message", role: "status", Spinner {} p { "Preparing assembly footprint preview…" } }
        } else { match matching {
            None => rsx! {
                div { class: "parts-pane-message", role: "status", Spinner {} p { "Preparing {definition.name} footprint preview…" } }
            },
            Some(Err(PreviewFailure::Unsupported)) => rsx! {
                div { class: "parts-pane-message", role: "status",
                    strong { "Footprint preview unavailable" }
                    p { "A source-backed Parts preview is not available for this definition yet." }
                }
            },
            Some(Err(PreviewFailure::Failed(error))) => rsx! {
                div { class: "parts-pane-message", role: "status",
                    Alert { variant: AlertVariant::Destructive, "Footprint preview failed: {error}" }
                }
            },
            Some(Ok(content)) => rsx! {
            if let Some(notice) = definition.envelope_notice.as_deref().filter(|notice| !notice.is_empty()) {
                div { role: "status", Callout { variant: CalloutVariant::Warning, "{notice}" } }
            }
            PartsPanZoomSvg {
                class: svg_bg_class.to_owned(),
                view_box: content.view_box.clone(),
                aria_label: format!("{} footprint preview", definition.name),
                g { transform: "scale(1,-1)",
                    for (part_index, member) in content.members.iter().enumerate() {
                        { let part_hidden = hidden.contains(&format!("part:{part_index}"));
                          let transform = format!("translate({} {}) rotate({})", member.at.x, member.at.y, member.rotation);
                          rsx! {
                            g { transform: "{transform}",
                                if !part_hidden {
                                    if let Some(outline) = &member.outline
                                        && !hidden.contains(&format!("outline:{}", outline.label)) {
                                        if outline.label == "Keycap" {
                                            if let Some((x, y, width, height)) =
                                                footprint_graphics::points_rect(&outline.points)
                                            {
                                                g { class: "pointer-events-none [&_rect]:fill-geometry-body [&_rect]:[fill-opacity:0.75] [&_rect]:stroke-geometry-outline [&_rect]:stroke-[0.22]", "data-layer": "Keycap",
                                                    rect { x: "{x}", y: "{y}", width: "{width}", height: "{height}", rx: "0.9" }
                                                }
                                            }
                                        } else {
                                            polygon { class: "fill-geometry-fill stroke-geometry-board stroke-[0.3]", "data-layer": "{outline.label}", points: polygon_points(&outline.points) }
                                        }
                                    }
                                    for pad in &member.definition.pads {
                                        { let pad_copper = copper_id(pad, &member.definition, &member.side);
                                          let pad_visible = !hidden.contains(&pad_copper);
                                          rsx! {
                                            if pad_visible {
                                                { render_pad(
                                                    pad,
                                                    pad_copper.trim_start_matches("copper:"),
                                                    hidden.contains("drills"),
                                                    hidden.contains("pad-labels"),
                                                ) }
                                            }
                                          }
                                        }
                                    }
                                    for (index, graphic) in member.drawings.iter().enumerate() {
                                        { let graphic_hidden = hidden.contains(&format!("graphics:{}", graphic.layer));
                                          rsx! { GraphicElement { key: "{part_index}-{index}", graphic: graphic.clone(), hidden: graphic_hidden } }
                                        }
                                    }
                                }
                            }
                          }
                        }
                    }
                }
            }
            if !dock_driven {
                PartsPreviewLayers { layers: content.layers, hidden, on_toggle: toggle_layer }
            }
            },
        }}
    }
}
