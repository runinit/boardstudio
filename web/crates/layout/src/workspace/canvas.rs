//! Read-only Layout canvas projection and scene rendering.

use crate::layout_matrix_relations;
use crate::objects::{ScopedTreeContext, TreeContext};
use crate::screen_scale::px_to_world;
use crate::{
    anchor_badge,
    canvas_projection::{project, resolved_matrix_keycap},
    outline_snapping,
};
use boardstudio_model::model::{MatrixScene, PartKind, Pose2, ProjectDoc, SceneDelta, Side, Vec2};
use boardstudio_web_ui_model::split_focus::{self, SplitHalf};
use boardstudio_web_ui_shared::footprint_graphics::{
    PadRenderStyle, render_footprint_graphics, render_pad_svg,
};
use dioxus::prelude::*;
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

pub fn snap_origins(
    document: &ProjectDoc,
    board_id: &str,
    scene: &SceneDelta,
) -> Vec<outline_snapping::Origin> {
    let board_parts: HashSet<_> = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .into_iter()
        .flat_map(|board| board.part_ids.iter().map(String::as_str))
        .collect();
    let definitions: BTreeMap<_, _> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    document
        .parts
        .iter()
        .filter(|part| board_parts.contains(part.id.as_str()))
        .map(|part| {
            let definition = definitions.get(part.definition_id.as_str()).copied();
            let keycap = definition
                .filter(|definition| definition.kind == PartKind::Switch)
                .and_then(|definition| part.keycap.or(definition.keycap));
            let local = if let Some(size) = keycap {
                vec![
                    Vec2 {
                        x: -size.x / 2.0,
                        y: -size.y / 2.0,
                    },
                    Vec2 {
                        x: size.x / 2.0,
                        y: -size.y / 2.0,
                    },
                    Vec2 {
                        x: size.x / 2.0,
                        y: size.y / 2.0,
                    },
                    Vec2 {
                        x: -size.x / 2.0,
                        y: size.y / 2.0,
                    },
                ]
            } else {
                definition.map_or_else(Vec::new, |definition| definition.courtyard.clone())
            };
            // Snap half-frame parts at their evaluated board pose, like the canvas draws them.
            let pose = scene
                .transforms
                .iter()
                .find(|transform| transform.id == part.id)
                .map(|transform| transform.pose)
                .unwrap_or_else(|| {
                    boardstudio_core_kernel::matrix::layout::evaluated_part_pose(document, part)
                });
            let (sin, cos) = pose.rotation.to_radians().sin_cos();
            let world = local
                .into_iter()
                .map(|point| Vec2 {
                    x: pose.at.x + point.x * cos - point.y * sin,
                    y: pose.at.y + point.x * sin + point.y * cos,
                })
                .collect();
            outline_snapping::Origin {
                reference: part.reference.clone(),
                center: pose.at,
                polygon: outline_snapping::convex_hull(world),
            }
        })
        .collect()
}

pub use boardstudio_web_ui_shared::canvas_surface::CanvasSceneSource as SceneSource;

/// Ghost of the previous spacing. After a committed edit changes a split pair's evaluated
/// spacing, this carries the pre-commit scene plus the spacing delta and pair axis.
#[derive(Clone, Debug)]
pub struct SpacingGhost {
    pub scene: Arc<SceneDelta>,
    pub delta_mm: f64,
    pub axis_x: f64,
}

impl PartialEq for SpacingGhost {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.scene, &other.scene)
            && self.delta_mm == other.delta_mm
            && self.axis_x == other.axis_x
    }
}

#[derive(Clone, PartialEq)]
pub struct SceneViewport {
    pub view_width_world: f64,
    pub surface_width_px: f64,
    pub focused_half: Option<SplitHalf>,
    pub anchor_badge: Option<anchor_badge::AnchorBadge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneLayers {
    pub keys: bool,
    pub components: bool,
    pub keycaps: bool,
    pub footprints: bool,
}

#[derive(Clone)]
pub struct SceneHighlights {
    pub preview_active: bool,
    pub accepted_scene: Option<Arc<SceneDelta>>,
    pub spacing_ghost: Option<SpacingGhost>,
}

impl PartialEq for SceneHighlights {
    fn eq(&self, other: &Self) -> bool {
        self.preview_active == other.preview_active
            && match (&self.accepted_scene, &other.accepted_scene) {
                (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
                (None, None) => true,
                _ => false,
            }
            && self.spacing_ghost == other.spacing_ghost
    }
}

#[derive(Props, Clone)]
pub struct LayoutCanvasProps {
    pub source: SceneSource,
    pub highlights: SceneHighlights,
    pub viewport: SceneViewport,
    pub layers: SceneLayers,
    pub selected_ids: Vec<String>,
    pub selected_context: Option<ScopedTreeContext>,
    pub on_matrix_pointer_down: EventHandler<MatrixPointerDown>,
    pub on_part_pointer_down: EventHandler<PartPointerDown>,
}

impl PartialEq for LayoutCanvasProps {
    fn eq(&self, other: &Self) -> bool {
        // Props memoization refreshes callbacks even when the geometry does not rerender.
        self.source == other.source
            && self.highlights == other.highlights
            && self.viewport == other.viewport
            && self.layers == other.layers
            && self.selected_ids == other.selected_ids
            && self.selected_context == other.selected_context
    }
}

#[component]
pub fn LayoutCanvasScene(props: LayoutCanvasProps) -> Element {
    let LayoutCanvasProps {
        source,
        highlights,
        viewport,
        layers,
        selected_ids,
        selected_context,
        on_matrix_pointer_down,
        on_part_pointer_down,
    } = props;
    #[cfg(any(test, feature = "test-support"))]
    SCENE_RENDERS.with(|count| count.set(count.get() + 1));

    let document = &source.document;
    let scene_data = &source.scene;
    let board_part_ids: HashSet<_> = document
        .boards
        .iter()
        .find(|board| board.id == source.board_id)
        .into_iter()
        .flat_map(|board| board.part_ids.iter().map(String::as_str))
        .collect();
    let visible_indices: Vec<_> = document
        .parts
        .iter()
        .enumerate()
        .filter(|(_, part)| board_part_ids.contains(part.id.as_str()))
        .map(|(index, _)| index)
        .collect();
    let visible: Vec<_> = visible_indices
        .iter()
        .map(|index| &document.parts[*index])
        .collect();
    let definition_indices: BTreeMap<_, _> = document
        .definitions
        .iter()
        .enumerate()
        .map(|(index, definition)| (definition.id.as_str(), index))
        .collect();
    let definitions: BTreeMap<_, _> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let matrices: Vec<_> = document
        .matrices
        .iter()
        .filter(|matrix| {
            matrix
                .board_id
                .as_deref()
                .is_some_and(|id| id == source.board_id)
                || (matrix.board_id.is_none()
                    && (matrix
                        .part_ids
                        .iter()
                        .any(|id| board_part_ids.contains(id.as_str()))
                        || (matrix.part_ids.is_empty() && document.boards.len() <= 1)))
        })
        .collect();
    let matrix_scenes: BTreeMap<_, _> = scene_data
        .matrix_scenes
        .iter()
        .map(|matrix| (matrix.matrix_id.as_str(), matrix))
        .collect();

    let preview_active = highlights.preview_active;
    let spacing_source: Option<&Arc<SceneDelta>> = (!preview_active)
        .then(|| highlights.spacing_ghost.as_ref().map(|ghost| &ghost.scene))
        .flatten();
    let ghost_source: Option<&Arc<SceneDelta>> =
        highlights.accepted_scene.as_ref().or(spacing_source);
    let ghost_matrix_scenes: Option<BTreeMap<&str, &MatrixScene>> = ghost_source.map(|src| {
        src.matrix_scenes
            .iter()
            .map(|matrix| (matrix.matrix_id.as_str(), matrix))
            .collect()
    });
    let spacing_note: Option<(f64, f64)> = if preview_active {
        None
    } else {
        highlights
            .spacing_ghost
            .as_ref()
            .map(|ghost| (ghost.axis_x, ghost.delta_mm))
    };

    let projection = project(&visible, &matrices, &matrix_scenes, &scene_data.transforms);
    let px =
        |pixels: f64| px_to_world(pixels, viewport.view_width_world, viewport.surface_width_px);

    let mut hovered_part = use_signal(|| None::<String>);
    let hovered_id = hovered_part().filter(|id| !layout_matrix_relations::field_previews(Some(id)));
    let dimmed_half = viewport
        .focused_half
        .map(|focused| focused.other())
        .filter(|_| split_focus::has_split(document));
    let dim_label_anchor = dimmed_half.and_then(|dimmed| {
        let mut count = 0_u32;
        let (mut sum_x, mut top_y) = (0.0, f64::NEG_INFINITY);
        for matrix in &matrices {
            if split_focus::matrix_half(document, &matrix.id) != Some(dimmed) {
                continue;
            }
            let size = resolved_matrix_keycap(
                None,
                definitions.get(matrix.definition_id.as_str()).copied(),
                matrix,
            );
            if let Some(projected) = matrix_scenes.get(matrix.id.as_str()) {
                for cell in projected.cells.iter().filter(|cell| cell.enabled) {
                    count += 1;
                    sum_x += cell.pose.at.x;
                    top_y = top_y.max(cell.pose.at.y + size.y / 2.0);
                }
            }
        }
        (count > 0 && top_y.is_finite()).then(|| (dimmed, sum_x / f64::from(count), top_y))
    });

    let mut ghosts: Vec<(String, u32, u32, Pose2, Vec2)> = Vec::new();
    let ghost_class = if spacing_note.is_some() {
        "pointer-events-none fill-none stroke-border-strong stroke-[0.3] [stroke-dasharray:0.8_0.8]"
    } else {
        "pointer-events-none fill-none stroke-foreground stroke-[0.3] [stroke-dasharray:3_2] opacity-60"
    };
    if let Some(accepted_scenes) = ghost_matrix_scenes.as_ref() {
        for matrix in &matrices {
            if let (Some(displayed), Some(accepted)) = (
                matrix_scenes.get(matrix.id.as_str()),
                accepted_scenes.get(matrix.id.as_str()),
            ) {
                for cell in accepted.cells.iter().filter(|cell| cell.enabled) {
                    let unchanged = displayed.cells.iter().any(|shown| {
                        shown.enabled
                            && shown.row == cell.row
                            && shown.column == cell.column
                            && shown.pose == cell.pose
                    });
                    if unchanged {
                        continue;
                    }
                    let member = cell
                        .member_id
                        .as_deref()
                        .and_then(|id| projection.visible_by_id.get(id).copied());
                    let definition = match member {
                        Some(part) => definitions.get(part.definition_id.as_str()).copied(),
                        None => definitions.get(matrix.definition_id.as_str()).copied(),
                    };
                    ghosts.push((
                        matrix.id.clone(),
                        cell.row,
                        cell.column,
                        cell.pose,
                        resolved_matrix_keycap(member, definition, matrix),
                    ));
                }
            }
        }
    }

    let badge = viewport.anchor_badge.as_ref();
    let badge_highlight: Vec<String> = badge
        .map(|badge| badge.highlight.clone())
        .unwrap_or_default();
    let spacing_note_anchor: Option<(f64, f64, String)> =
        spacing_note.and_then(|(axis_x, delta_mm)| {
            let mut top_y = f64::NEG_INFINITY;
            for matrix in &matrices {
                let size = resolved_matrix_keycap(
                    None,
                    definitions.get(matrix.definition_id.as_str()).copied(),
                    matrix,
                );
                if let Some(projected) = matrix_scenes.get(matrix.id.as_str()) {
                    for cell in projected.cells.iter().filter(|cell| cell.enabled) {
                        top_y = top_y.max(cell.pose.at.y + size.y / 2.0);
                    }
                }
            }
            top_y.is_finite().then(|| {
                (
                    axis_x,
                    top_y + px(14.0),
                    boardstudio_web_ui_model::spacing_ghost::spacing_note(delta_mm),
                )
            })
        });
    let label_font = px(11.0);

    rsx! {
        g {
            class: if preview_active { "[&_[data-matrix-id]]:stroke-warning [&_[data-geometry=keycap]_rect]:stroke-warning" } else { "" },
            "data-scene-preview": "{preview_active}",
            if layers.keys {
                for matrix in &matrices {
                    if let Some(projected) = matrix_scenes.get(matrix.id.as_str()) {
                        for cell in projected.cells.iter().filter(|cell| cell.enabled) {
                            {
                                let member = cell
                                    .member_id
                                    .as_deref()
                                    .and_then(|id| projection.visible_by_id.get(id).copied());
                                let definition = match member {
                                    Some(part) => definitions.get(part.definition_id.as_str()).copied(),
                                    None => definitions.get(matrix.definition_id.as_str()).copied(),
                                };
                                let size = resolved_matrix_keycap(member, definition, matrix);
                                let selected = cell
                                    .member_id
                                    .as_ref()
                                    .is_some_and(|id| selected_ids.contains(id))
                                    || selected_context.as_ref().is_some_and(|selected| {
                                        matches!(
                                            &selected.context,
                                            TreeContext::Key { matrix_id, row, column }
                                                if matrix_id == &matrix.id && *row == cell.row && *column == cell.column
                                        )
                                    });
                                let anchor_target = cell
                                    .member_id
                                    .as_ref()
                                    .is_some_and(|id| badge_highlight.contains(id));
                                let matrix_id = matrix.id.clone();
                                let row = cell.row;
                                let column = cell.column;
                                let part_id = cell.member_id.clone();
                                let dimmed = dimmed_half.is_some_and(|dimmed| {
                                    split_focus::matrix_half(document, &matrix.id) == Some(dimmed)
                                });
                                let hovered = cell.member_id.as_ref().is_some_and(|id| {
                                    hovered_id.as_deref() == Some(id.as_str())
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
            for (matrix_id, row, column, pose, size) in &ghosts {
                rect {
                    key: "ghost-{matrix_id}-{row}-{column}",
                    class: "{ghost_class}",
                    "data-ghost": if spacing_note.is_some() { "spacing" } else { "scene" },
                    x: "{-size.x / 2.0}",
                    y: "{-size.y / 2.0}",
                    width: "{size.x}",
                    height: "{size.y}",
                    transform: "translate({pose.at.x} {pose.at.y}) rotate({pose.rotation})",
                }
            }
            if let Some((axis_x, note_y, note)) = spacing_note_anchor {
                text {
                    key: "spacing-ghost-note-{axis_x}",
                    transform: "translate({axis_x} {note_y}) scale(1,-1)",
                    text_anchor: "middle",
                    class: "pointer-events-none fill-warning font-mono",
                    "data-ghost-note": "spacing",
                    style: "font-size:{label_font}px",
                    "{note}"
                }
            }
            if let Some((dimmed, label_x, label_top)) = dim_label_anchor {
                text {
                    key: "{dimmed.label()}-focus-label",
                    transform: "translate({label_x} {label_top + px(10.0)}) scale(1,-1)",
                    text_anchor: "middle",
                    class: "pointer-events-none fill-muted-foreground font-mono",
                    "data-focus-label": "split",
                    style: "font-size:{label_font}px",
                    "data-dimmed-half": "{dimmed.label()}",
                    "{dimmed.dim_label()}"
                }
            }
            {
                struct LayoutFootprintTemplate<'a> {
                    index: usize,
                    definition: &'a boardstudio_model::model::PartDefinition,
                    parameters: &'a Option<BTreeMap<String, serde_json::Value>>,
                }
                let mut fp_index: std::collections::HashMap<(&str, Option<String>), usize> =
                    std::collections::HashMap::new();
                let mut fp_templates: Vec<LayoutFootprintTemplate<'_>> = Vec::new();
                let mut part_fp_symbols: Vec<Option<String>> = Vec::with_capacity(visible.len());
                if layers.footprints {
                    for part in &visible {
                        let Some(definition) = definitions.get(part.definition_id.as_str()).copied() else {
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
                    part_fp_symbols.resize(visible.len(), None);
                }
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
                                                drill_class: "fill-canvas stroke-geometry-outline stroke-[0.1]",
                                                require_positive_drill: false,
                                            },
                                        )}
                                    }
                                }
                            }
                        }
                    }
                    for ((part_index, part), footprint_symbol) in visible_indices.iter().zip(&visible).zip(part_fp_symbols) {
                {
                    let pose = projection
                        .part_transforms
                        .get(part.id.as_str())
                        .copied()
                        .unwrap_or(part.pose);
                    let definition = &definitions.get(part.definition_id.as_str()).copied();
                    let selected = selected_ids.contains(&part.id);
                    let side_transform = if matches!(part.side, Side::Back) { "scale(-1 1)" } else { "" };
                    let is_matrix_key = projection.matrix_keycaps.contains_key(part.id.as_str());
                    let is_switch = is_matrix_key || definition.is_some_and(|definition| matches!(definition.kind, PartKind::Switch));
                    let layer_visible = if is_switch { layers.keys } else { layers.components };
                    let is_encoder = definition.is_some_and(|definition| matches!(definition.kind, PartKind::Encoder) || definition.input_profile.as_ref().is_some_and(|profile| profile.rotary.is_some()));
                    let standalone_switch = definition.is_some_and(|definition| matches!(definition.kind, PartKind::Switch));
                    let keycap = if is_encoder { None } else if is_matrix_key || standalone_switch {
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
                    let dimmed = dimmed_half.is_some_and(|dimmed| {
                        split_focus::part_half(document, &part.id) == Some(dimmed)
                    });
                    let anchor_target = badge_highlight.contains(&part.id);
                    let hovered = hovered_id.as_deref() == Some(part.id.as_str());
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
                    let part_label_y = label_top - px(12.0);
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
                                        document: document.clone(),
                                        part_index: *part_index,
                                        definition_index: definition_indices.get(part.definition_id.as_str()).copied(),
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
            if let Some(badge) = badge {
                {
                    let anchor_x = badge.anchor.x;
                    let anchor_y = badge.anchor.y;
                    let selection_x = badge.selection.x;
                    let selection_y = badge.selection.y;
                    let ring_r = px(3.5);
                    let ring_w = px(1.5);
                    rsx! {
                        if badge.tied {
                            line {
                                class: "pointer-events-none stroke-geometry-part stroke-[0.4] [stroke-dasharray:1.2_0.8]",
                                "data-anchor-chrome": "tie",
                                x1: "{anchor_x}", y1: "{anchor_y}",
                                x2: "{selection_x}", y2: "{selection_y}",
                            }
                            circle {
                                class: "pointer-events-none fill-geometry-part",
                                "data-anchor-chrome": "tie-dot",
                                cx: "{selection_x}", cy: "{selection_y}", r: "0.9",
                            }
                        }
                        g {
                            class: "pointer-events-none",
                            "data-anchor-chrome": "badge",
                            transform: "translate({anchor_x} {anchor_y})",
                            "aria-hidden": "true",
                            circle { class: "pointer-events-none fill-card stroke-geometry-part", "data-anchor-chrome": "ring", r: "{ring_r}", stroke_width: "{ring_w}" }
                        }
                    }
                }
            }
        }
    }
}

pub struct MatrixPointerDown {
    pub event: PointerEvent,
    pub matrix_id: String,
    pub row: u32,
    pub column: u32,
    pub part_id: Option<String>,
}

pub struct PartPointerDown {
    pub event: PointerEvent,
    pub part_id: String,
}

#[derive(Clone)]
struct PartSource {
    document: Arc<ProjectDoc>,
    part_index: usize,
    definition_index: Option<usize>,
}

impl PartialEq for PartSource {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.document, &other.document)
            && self.part_index == other.part_index
            && self.definition_index == other.definition_index
    }
}

#[component]
fn PartContents(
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
    PART_CONTENT_RENDERS.with(|count| count.set(count.get() + 1));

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
        "pointer-events-none [&_rect]:fill-muted-foreground [&_rect]:stroke-muted-foreground [&_rect]:[stroke-width:1.5px] [&_rect]:[vector-effect:non-scaling-stroke]"
    } else if hovered {
        "pointer-events-none [&_rect]:fill-selected/60 [&_rect]:stroke-primary [&_rect]:[stroke-width:1.5px] [&_rect]:[vector-effect:non-scaling-stroke]"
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
                class: "pointer-events-none fill-geometry-label font-mono",
                style: "font-size:{label_font}px",
                "data-part-label": "",
                x: "0",
                y: "{part_label_y}",
                "{part.reference}"
            }
        }
    }
}

fn polygon_points(points: &[Vec2]) -> String {
    points
        .iter()
        .map(|point| format!("{},{}", point.x, point.y))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static SCENE_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PART_CONTENT_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(any(test, feature = "test-support"))]
pub fn render_count() -> usize {
    SCENE_RENDERS.with(std::cell::Cell::get)
}

#[cfg(any(test, feature = "test-support"))]
pub fn part_content_render_count() -> usize {
    PART_CONTENT_RENDERS.with(std::cell::Cell::get)
}

#[cfg(any(test, feature = "test-support"))]
pub fn reset_render_count() {
    SCENE_RENDERS.with(|count| count.set(0));
    PART_CONTENT_RENDERS.with(|count| count.set(0));
}
