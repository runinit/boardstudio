//! Focused SVG layer renderers composed by `LayoutCanvasScene`.

use crate::anchor_badge;
use crate::canvas_projection::{Projection, resolved_matrix_keycap};
use crate::layout_matrix_relations;
use crate::objects::{ScopedTreeContext, TreeContext};
use boardstudio_model::model::{PartDefinition, PartKind, Side};
use boardstudio_web_ui_model::split_focus;
use boardstudio_web_ui_shared::footprint_graphics::{
    PadRenderStyle, render_footprint_graphics, render_pad_svg,
};
use dioxus::prelude::*;
use std::collections::{BTreeMap, HashMap};

use super::part_contents::{PartContents, PartSource};
use super::prepare::{GhostRect, PreparedScene};
use super::{MatrixPointerDown, PartPointerDown, SceneLayers};

pub(super) fn render_matrix_keys_layer(
    prepared: &PreparedScene<'_>,
    projection: &Projection<'_>,
    selected_ids: &[String],
    selected_context: Option<&ScopedTreeContext>,
    hovered_id: Option<&str>,
    on_matrix_pointer_down: EventHandler<MatrixPointerDown>,
) -> Element {
    rsx! {
        for matrix in &prepared.matrices {
            if let Some(projected) = prepared.matrix_scenes.get(matrix.id.as_str()) {
                for cell in projected.cells.iter().filter(|cell| cell.enabled) {
                    {
                        let member = cell
                            .member_id
                            .as_deref()
                            .and_then(|id| projection.visible_by_id.get(id).copied());
                        let definition = match member {
                            Some(part) => prepared.definitions.get(part.definition_id.as_str()).copied(),
                            None => prepared.definitions.get(matrix.definition_id.as_str()).copied(),
                        };
                        let size = resolved_matrix_keycap(member, definition, matrix);
                        let selected = cell
                            .member_id
                            .as_ref()
                            .is_some_and(|id| selected_ids.contains(id))
                            || selected_context.is_some_and(|selected| {
                                matches!(
                                    &selected.context,
                                    TreeContext::Key { matrix_id, row, column }
                                        if matrix_id == &matrix.id && *row == cell.row && *column == cell.column
                                )
                            });
                        let anchor_target = cell
                            .member_id
                            .as_ref()
                            .is_some_and(|id| prepared.badge_highlight.contains(id));
                        let matrix_id = matrix.id.clone();
                        let row = cell.row;
                        let column = cell.column;
                        let part_id = cell.member_id.clone();
                        let dimmed = prepared.dimmed_half.is_some_and(|dimmed| {
                            split_focus::matrix_half(prepared.document, &matrix.id) == Some(dimmed)
                        });
                        let hovered = cell.member_id.as_ref().is_some_and(|id| {
                            hovered_id == Some(id.as_str())
                        });
                        rsx! {
                            layout_matrix_relations::RelationMatrixKey {
                                key: "{matrix.id}-{cell.row}-{cell.column}",
                                part_id: cell.member_id.clone(),
                                selected,
                                anchor_target,
                                dimmed,
                                hovered,
                                x: -size.x / 2.0,
                                y: -size.y / 2.0,
                                width: size.x,
                                height: size.y,
                                transform: format!("translate({} {}) rotate({})", cell.pose.at.x, cell.pose.at.y, cell.pose.rotation),
                                matrix_id: matrix.id.clone(),
                                row: cell.row,
                                column: cell.column,
                                on_pointer_down: move |event: PointerEvent| {
                                    on_matrix_pointer_down.call(MatrixPointerDown {
                                        event,
                                        matrix_id: matrix_id.clone(),
                                        row,
                                        column,
                                        part_id: part_id.clone(),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn render_ghosts_and_labels_layer(
    prepared: &PreparedScene<'_>,
    ghosts: &[GhostRect],
) -> Element {
    let ghost_class = if prepared.is_spacing_ghost {
        "pointer-events-none fill-none stroke-border-strong stroke-[0.3] [stroke-dasharray:0.8_0.8]"
    } else {
        "pointer-events-none fill-none stroke-foreground stroke-[0.3] [stroke-dasharray:3_2] opacity-60"
    };
    let label_font = prepared.label_font;
    rsx! {
        for ghost in ghosts {
            rect {
                key: "ghost-{ghost.matrix_id}-{ghost.row}-{ghost.column}",
                class: "{ghost_class}",
                "data-ghost": if prepared.is_spacing_ghost { "spacing" } else { "scene" },
                x: "{-ghost.size.x / 2.0}",
                y: "{-ghost.size.y / 2.0}",
                width: "{ghost.size.x}",
                height: "{ghost.size.y}",
                transform: "translate({ghost.pose.at.x} {ghost.pose.at.y}) rotate({ghost.pose.rotation})",
            }
        }
        if let Some((axis_x, note_y, note)) = &prepared.spacing_note_anchor {
            text {
                key: "spacing-ghost-note-{axis_x}",
                transform: crate::workspace::scene::upright_svg_text_transform(*axis_x, *note_y),
                text_anchor: "middle",
                class: "pointer-events-none fill-warning font-sans [font-variant-numeric:tabular-nums]",
                "data-ghost-note": "spacing",
                style: "font-size:{label_font}px",
                "{note}"
            }
        }
        if let Some((dimmed, label_x, label_top)) = prepared.dim_label_anchor {
            text {
                key: "{dimmed.label()}-focus-label",
                transform: crate::workspace::scene::upright_svg_text_transform(
                    label_x,
                    label_top + prepared.px(10.0),
                ),
                text_anchor: "middle",
                class: "pointer-events-none fill-muted-foreground font-sans [font-variant-numeric:tabular-nums]",
                "data-focus-label": "split",
                style: "font-size:{label_font}px",
                "data-dimmed-half": "{dimmed.label()}",
                "{dimmed.dim_label()}"
            }
        }
    }
}

struct LayoutFootprintTemplate<'a> {
    index: usize,
    definition: &'a PartDefinition,
    parameters: &'a Option<BTreeMap<String, serde_json::Value>>,
}

pub(super) fn render_footprints_and_parts_layer(
    prepared: &PreparedScene<'_>,
    projection: &Projection<'_>,
    layers: SceneLayers,
    selected_ids: &[String],
    hovered_id: Option<&str>,
    mut hovered_part: Signal<Option<String>>,
    on_part_pointer_down: EventHandler<PartPointerDown>,
) -> Element {
    let mut fp_index: HashMap<(&str, Option<String>), usize> = HashMap::new();
    let mut fp_templates: Vec<LayoutFootprintTemplate<'_>> = Vec::new();
    let mut part_fp_symbols: Vec<Option<String>> = Vec::with_capacity(prepared.visible.len());
    if layers.footprints {
        for part in &prepared.visible {
            let Some(definition) = prepared
                .definitions
                .get(part.definition_id.as_str())
                .copied()
            else {
                part_fp_symbols.push(None);
                continue;
            };
            let params_key = part
                .generator_parameters
                .as_ref()
                .filter(|params| !params.is_empty())
                .and_then(|params| serde_json::to_string(params).ok());
            let key = (definition.id.as_str(), params_key);
            let idx = *fp_index.entry(key).or_insert_with(|| {
                let next = fp_templates.len();
                fp_templates.push(LayoutFootprintTemplate {
                    index: next,
                    definition,
                    parameters: &part.generator_parameters,
                });
                next
            });
            part_fp_symbols.push(Some(format!("layout-fp-{idx}")));
        }
    } else {
        part_fp_symbols.resize(prepared.visible.len(), None);
    }
    let label_font = prepared.label_font;
    rsx! {
        if !fp_templates.is_empty() {
            defs {
                for tpl in fp_templates {
                    g { key: "layout-fp-{tpl.index}", id: "layout-fp-{tpl.index}",
                        {render_footprint_graphics(tpl.definition, tpl.parameters, None, None)}
                        for pad in &tpl.definition.pads {
                            {render_pad_svg(
                                pad,
                                PadRenderStyle {
                                    show_copper: pad.plated != Some(false),
                                    show_drill: true,
                                    show_number: false,
                                    copper_layer: None,
                                    drill_layer: None,
                                    rect_class: Some("fill-geometry-part stroke-none"),
                                    drill_class: "fill-canvas stroke-none",
                                    require_positive_drill: false,
                                },
                            )}
                        }
                    }
                }
            }
        }
        for ((part_index, part), footprint_symbol) in prepared.visible_indices.iter().zip(&prepared.visible).zip(part_fp_symbols) {
            {
                let pose = projection
                    .part_transforms
                    .get(part.id.as_str())
                    .copied()
                    .unwrap_or(part.pose);
                let definition = prepared.definitions.get(part.definition_id.as_str()).copied();
                let selected = selected_ids.contains(&part.id);
                let side_transform = if matches!(part.side, Side::Back) { "scale(-1 1)" } else { "" };
                let is_matrix_key = projection.matrix_keycaps.contains_key(part.id.as_str());
                let is_switch = is_matrix_key || definition.is_some_and(|definition| matches!(definition.kind, PartKind::Switch));
                let layer_visible = if is_switch { layers.keys } else { layers.components };
                let is_encoder = definition.is_some_and(|definition| {
                    matches!(definition.kind, PartKind::Encoder)
                        || definition.input_profile.as_ref().is_some_and(|profile| profile.rotary.is_some())
                });
                let standalone_switch = definition.is_some_and(|definition| matches!(definition.kind, PartKind::Switch));
                let keycap = if is_encoder {
                    None
                } else if is_matrix_key || standalone_switch {
                    part.keycap
                        .or_else(|| definition.and_then(|definition| definition.keycap))
                        .or_else(|| projection.matrix_keycaps.get(part.id.as_str()).copied())
                } else {
                    None
                };
                let show_keycap = keycap.filter(|_| layers.keycaps);
                let footprints_on = layers.footprints;
                let part_id = part.id.clone();
                let hover_id = part.id.clone();
                let unhover_id = part.id.clone();
                let dimmed = prepared.dimmed_half.is_some_and(|dimmed| {
                    split_focus::part_half(prepared.document, &part.id) == Some(dimmed)
                });
                let anchor_target = prepared.badge_highlight.contains(&part.id);
                let hovered = hovered_id == Some(part.id.as_str());
                let label_top = definition
                    .map(|definition| {
                        definition
                            .courtyard
                            .iter()
                            .map(|point| point.y)
                            .fold(f64::NEG_INFINITY, f64::max)
                    })
                    .filter(|top| top.is_finite())
                    .unwrap_or(0.0);
                let part_label_y = label_top - prepared.px(12.0);
                rsx! {
                    if layer_visible || show_keycap.is_some() {
                        g {
                            key: "{part.id}",
                            class: "cursor-grab",
                            transform: "translate({pose.at.x},{pose.at.y}) rotate({pose.rotation}) {side_transform}",
                            "data-geometry": "scene-part",
                            "data-part-id": "{part.id}",
                            onpointerdown: move |event: PointerEvent| {
                                on_part_pointer_down.call(PartPointerDown { event, part_id: part_id.clone() });
                            },
                            onpointerenter: move |_| {
                                hovered_part.set(Some(hover_id.clone()));
                            },
                            onpointerleave: move |_| {
                                if hovered_part().as_deref() == Some(unhover_id.as_str()) {
                                    hovered_part.set(None);
                                }
                            },
                            PartContents {
                                source: PartSource {
                                    document: prepared.document.clone(),
                                    part_index: *part_index,
                                    definition_index: prepared.definition_indices.get(part.definition_id.as_str()).copied(),
                                },
                                selected, dimmed, layer_visible, footprints_on, footprint_symbol, show_keycap, anchor_target,
                                hovered, label_font, part_label_y,
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn render_anchor_badge_layer(
    prepared: &PreparedScene<'_>,
    badge: Option<&anchor_badge::AnchorBadge>,
) -> Element {
    let Some(badge) = badge else {
        return rsx! {};
    };
    let anchor_x = badge.anchor.x;
    let anchor_y = badge.anchor.y;
    let selection_x = badge.selection.x;
    let selection_y = badge.selection.y;
    let ring_r = prepared.px(3.5);
    let ring_w = prepared.px(1.5);
    rsx! {
        if badge.tied {
            line {
                class: "pointer-events-none stroke-geometry-anchor stroke-[0.4] [stroke-dasharray:1.2_0.8]",
                "data-anchor-chrome": "tie",
                x1: "{anchor_x}", y1: "{anchor_y}",
                x2: "{selection_x}", y2: "{selection_y}",
            }
            circle {
                class: "pointer-events-none fill-geometry-anchor",
                "data-anchor-chrome": "tie-dot",
                cx: "{selection_x}", cy: "{selection_y}", r: "0.9",
            }
        }
        g {
            class: "pointer-events-none",
            "data-anchor-chrome": "badge",
            transform: "translate({anchor_x} {anchor_y})",
            "aria-hidden": "true",
            circle { class: "pointer-events-none fill-card stroke-geometry-anchor", "data-anchor-chrome": "ring", r: "{ring_r}", stroke_width: "{ring_w}" }
        }
    }
}
