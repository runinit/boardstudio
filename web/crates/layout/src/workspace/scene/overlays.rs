use super::inputs::{CanvasSelectionState, LayoutCanvasInputs, OutlineOverlay};
use super::stage_3d::ProjectedRail;
use crate::mirrored_pair_geometry;
use crate::objects::{
    self, LayoutSnapSettings, LayoutWorkspaceState, MatrixPlacementSession, MirroredPairSession,
    TreeContext,
};
use crate::outline::{OutlineDraftCanvasOverlay, OutlineInspectorData, OutlineRuntimeHandle};
use crate::part_placement::PartPlacementSession;
use crate::screen_scale::ui_px_to_world;
use crate::workspace::canvas::{SpacingGhost, snap_origins};
use crate::workspace::canvas_adapter::matrix_snap_parameters;
use crate::{anchor_badge, part_rail};
use boardstudio_application::{
    AcceptedSnapshot, ReadModel, Scope,
    interactions::{SnapGuide, SnapGuideKind, SnapGuideLine},
};
use boardstudio_model::model::{ProjectDoc, Vec2};
use boardstudio_web_ui_model::AppStore;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_model::finding_navigation::FocusedFinding;
use boardstudio_web_ui_model::selection::SelectionAdapter;
use boardstudio_web_ui_model::selection::current_tree_context;
use boardstudio_web_ui_model::spacing_ghost;
use boardstudio_web_ui_model::split_focus;
use boardstudio_web_ui_model::state::LayerVisibility;
use boardstudio_web_ui_model::state::LayoutOwnerIdentity;
use boardstudio_web_ui_model::tree::OwnedTreeCellAnchor;
use boardstudio_web_ui_model::tree::tree_cell_anchor_for_owner;
use boardstudio_web_ui_shared::svg_points::polygon_points;
use boardstudio_web_ui_shared::viewport_3d::assembly_viewer::FocusedFindingMarker;
use boardstudio_web_ui_shared::{
    canvas_surface::SceneBounds, footprint_graphics::FootprintGraphics,
};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};

fn preview_cell_rects(
    prefix: &str,
    cells: Vec<mirrored_pair_geometry::PairPreviewCell>,
) -> Element {
    rsx! {
        for cell in cells {
            g { key: "{prefix}{cell.row}-{cell.column}", transform: "translate({cell.center.x} {cell.center.y}) rotate({cell.rotation})",
                rect { class: "fill-primary/20 stroke-primary stroke-[0.35]", x: "{-cell.size.x / 2.0}", y: "{-cell.size.y / 2.0}", width: "{cell.size.x}", height: "{cell.size.y}", rx: "1" }
            }
        }
    }
}

pub(crate) fn scene_placement_previews(
    layer_visibility: &LayerVisibility,
    matrix_placement: &MatrixPlacementSession,
    mirrored_pair: &MirroredPairSession,
) -> Element {
    rsx! {
        if !(layer_visibility.hidden)().contains("Keys") {
            if let Some(active) = matrix_placement.placement.as_ref() {
                g {
                    class: "pointer-events-none",
                    "aria-label": "Matrix placement preview",
                    transform: "translate({active.matrix.origin.x} {active.matrix.origin.y})",
                    {preview_cell_rects("", mirrored_pair_geometry::preview_cells(&active.scene, &active.matrix))}
                }
            }
            if let Some(active_pair) = mirrored_pair.placement.as_ref() {
                {
                    let pair = &active_pair.pair;
                    let line_half_height = f64::from(pair.matrix.rows) * pair.matrix.pitch.y / 2.0 + 16.0;
                    rsx! {
                        g { class: "pointer-events-none", "aria-label": "Mirrored pair placement preview", transform: "translate({pair.center.x} {pair.center.y})",
                            line { class: "stroke-primary stroke-[0.35] [stroke-dasharray:2_2]", x1: "0", x2: "0", y1: "{-line_half_height}", y2: "{line_half_height}" }
                            {preview_cell_rects("left-", mirrored_pair_geometry::preview_cells(&active_pair.left_scene, &pair.matrix))}
                            {preview_cell_rects("right-", mirrored_pair_geometry::preview_cells(&active_pair.right_scene, &pair.right_preview))}
                        }
                    }
                }
            }
        }
    }
}

/// The same tool inventory and target drive both the SVG and projected rails.
pub(super) fn use_layout_rails(
    input: &LayoutCanvasInputs<'_>,
    stage: Option<ProjectedRail>,
) -> Element {
    let state = input.layout_state;
    let selection = input.selection;
    let active_tool = (state.transform_tool())();
    let handles = (state.transform_handles())();
    let on_focus_half = {
        let document = input.snapshot.document.clone();
        let context = selection
            .selected_tree_context
            .as_ref()
            .map(|selected| selected.context.clone());
        let mut split_focus = state.split_focus();
        use_callback(move |()| {
            if let Some(context) = &context
                && let Some(half) = split_focus::context_half(&document, context)
                && half != split_focus()
            {
                split_focus.set(half);
            }
        })
    };
    let show_delete = handles && input.delete_action.is_some();
    let (target, pick_owner, tools, snap_settings, snap_origins) =
        if let Some((matrix, projection, context)) = &selection.layout_transform_target {
            let tools = objects::transform_tools(context, active_tool, handles, None)
                .into_iter()
                .filter(|tool| {
                    *tool != objects::LayoutTransformTool::Anchor || matrix.anchor.is_some()
                })
                .collect();
            (
                objects::RailTarget::Matrix {
                    matrix: matrix.clone(),
                    projection: projection.clone(),
                    context: context.clone(),
                },
                objects::AnchorPickOwner::Matrix {
                    matrix: matrix.clone(),
                    projection: projection.clone(),
                    context: context.clone(),
                },
                tools,
                (state.snap_settings())(),
                input.overlay.outline_snap_origins.clone(),
            )
        } else if let (Some((part_id, facts)), Some(selected), Some(snap)) = (
            &selection.part_rail_selection,
            &selection.selected_tree_context,
            selection.part_rail_snap,
        ) {
            (
                objects::RailTarget::Part {
                    part_id: part_id.clone(),
                    snap,
                    on_focus_half,
                },
                objects::AnchorPickOwner::Part {
                    part_id: part_id.clone(),
                },
                objects::transform_tools(&selected.context, active_tool, handles, Some(*facts)),
                LayoutSnapSettings::default(),
                Rc::new(Vec::new()),
            )
        } else if show_delete
            && let Some(selected) = &selection.selected_tree_context
            && let TreeContext::Component {
                part_id: Some(part_id),
                ..
            } = &selected.context
        {
            (
                objects::RailTarget::Part {
                    part_id: part_id.clone(),
                    snap: objects::gesture_snap_inputs(&LayoutSnapSettings::default(), None, None),
                    on_focus_half,
                },
                objects::AnchorPickOwner::Part {
                    part_id: part_id.clone(),
                },
                Vec::new(),
                LayoutSnapSettings::default(),
                Rc::new(Vec::new()),
            )
        } else {
            return rsx! {};
        };
    if tools.is_empty() && !show_delete {
        return rsx! {};
    }
    let pick = tools
        .contains(&objects::LayoutTransformTool::Anchor)
        .then_some(pick_owner);
    let runtime = objects::LayoutTransformRuntime(input.store.runtime());
    let _ = (
        &input.svg,
        &input.camera,
        &input.zoom_surface_size,
        &state,
        &target,
        &snap_settings,
        &snap_origins,
        &active_tool,
        show_delete,
    );
    if let Some(pick_owner) = pick {
        rsx! {
            objects::LayoutAnchorPickOverlay {
                runtime,
                pick_owner,
                project: stage.map(|stage| stage.project),
                projected_rail: None,
            }
        }
    } else {
        rsx! {}
    }
}

struct SnapLineStyle {
    kind_tag: &'static str,
    line_class: &'static str,
    marker_class: &'static str,
    pill_box_class: &'static str,
    pill_text_class: &'static str,
    stroke_width: f64,
    dash_array: String,
    dot_radius: f64,
    tick_half: f64,
    point_ring_radius: Option<f64>,
}

fn snap_line_style(kind: SnapGuideKind, width: f64, surface_w: f64) -> SnapLineStyle {
    let px = |p: f64| ui_px_to_world(p, width, surface_w);
    match kind {
        SnapGuideKind::PortFlush => SnapLineStyle {
            kind_tag: "port-flush",
            line_class: "pointer-events-none stroke-primary",
            marker_class: "pointer-events-none fill-primary stroke-primary",
            pill_box_class: "fill-primary stroke-primary-dark",
            pill_text_class: "fill-primary-foreground font-sans font-semibold [font-variant-numeric:tabular-nums]",
            stroke_width: px(1.8),
            dash_array: format!("{} {}", px(5.5), px(2.5)),
            dot_radius: px(2.2),
            tick_half: px(4.5),
            point_ring_radius: None,
        },
        SnapGuideKind::BoardEdge => SnapLineStyle {
            kind_tag: "board-edge",
            line_class: "pointer-events-none stroke-geometry-board",
            marker_class: "pointer-events-none fill-geometry-board stroke-geometry-board",
            pill_box_class: "fill-card stroke-geometry-board",
            pill_text_class: "fill-foreground font-sans font-semibold [font-variant-numeric:tabular-nums]",
            stroke_width: px(1.5),
            dash_array: format!("{} {}", px(5.0), px(2.5)),
            dot_radius: px(2.0),
            tick_half: px(4.0),
            point_ring_radius: None,
        },
        SnapGuideKind::EnvelopeGap => SnapLineStyle {
            kind_tag: "envelope-gap",
            line_class: "pointer-events-none stroke-warning",
            marker_class: "pointer-events-none fill-warning stroke-warning",
            pill_box_class: "fill-card stroke-warning",
            pill_text_class: "fill-warning-dark font-sans font-semibold [font-variant-numeric:tabular-nums]",
            stroke_width: px(1.4),
            dash_array: format!("{} {}", px(2.5), px(2.0)),
            dot_radius: px(1.8),
            tick_half: px(5.0),
            point_ring_radius: None,
        },
        SnapGuideKind::Point => SnapLineStyle {
            kind_tag: "point",
            line_class: "pointer-events-none stroke-primary",
            marker_class: "pointer-events-none fill-primary stroke-primary",
            pill_box_class: "fill-card stroke-primary",
            pill_text_class: "fill-foreground font-sans font-medium [font-variant-numeric:tabular-nums]",
            stroke_width: px(1.1),
            dash_array: format!("{} {}", px(3.0), px(2.5)),
            dot_radius: px(1.8),
            tick_half: 0.0,
            point_ring_radius: Some(px(3.6)),
        },
        SnapGuideKind::AlignmentX | SnapGuideKind::AlignmentY | SnapGuideKind::Collinear => {
            let kind_tag = match kind {
                SnapGuideKind::AlignmentX => "alignment-x",
                SnapGuideKind::AlignmentY => "alignment-y",
                SnapGuideKind::Collinear => "collinear",
                _ => "alignment",
            };
            SnapLineStyle {
                kind_tag,
                line_class: "pointer-events-none stroke-geometry-anchor",
                marker_class: "pointer-events-none fill-geometry-anchor stroke-geometry-anchor",
                pill_box_class: "fill-card stroke-geometry-anchor",
                pill_text_class: "fill-foreground font-sans font-medium [font-variant-numeric:tabular-nums]",
                stroke_width: px(1.1),
                dash_array: format!("{} {}", px(4.0), px(3.0)),
                dot_radius: px(1.7),
                tick_half: px(3.0),
                point_ring_radius: None,
            }
        }
    }
}

pub(super) fn resolved_guide_lines(guide: &SnapGuide) -> Vec<SnapGuideLine> {
    if guide.lines.is_empty() {
        vec![SnapGuideLine {
            from: guide.from,
            to: guide.to,
            kind: SnapGuideKind::AlignmentX,
            label: guide.label.clone(),
        }]
    } else {
        guide.lines.clone()
    }
}

struct SnapPill {
    kind_tag: &'static str,
    box_class: &'static str,
    text_class: &'static str,
    center: Vec2,
    width: f64,
    height: f64,
    label: String,
}

/// Visible world rectangle `(min_x, max_x, min_y, max_y)` of the live camera view. The
/// scene draws world geometry inside `scale(1,-1)`, so world Y is the negated SVG Y.
fn visible_world_rect(camera: &SceneBounds) -> (f64, f64, f64, f64) {
    (
        camera.view_x,
        camera.view_x + camera.width,
        -(camera.view_y + camera.height),
        -camera.view_y,
    )
}

/// Keeps a pill of `size` inside `view` with `inset` clearance, so a long guide line whose
/// midpoint lies off-screen still shows its label at the nearest visible spot.
fn clamp_pill_center(center: Vec2, size: Vec2, view: (f64, f64, f64, f64), inset: f64) -> Vec2 {
    let (min_x, max_x, min_y, max_y) = view;
    let clamp_axis = |value: f64, half: f64, lo: f64, hi: f64| {
        let (lo, hi) = (lo + half + inset, hi - half - inset);
        if lo <= hi {
            value.clamp(lo, hi)
        } else {
            (lo + hi) * 0.5
        }
    };
    Vec2 {
        x: clamp_axis(center.x, size.x * 0.5, min_x, max_x),
        y: clamp_axis(center.y, size.y * 0.5, min_y, max_y),
    }
}

fn layout_snap_pills(
    guide: &SnapGuide,
    lines: &[SnapGuideLine],
    world_width: f64,
    surface_w: f64,
    view: (f64, f64, f64, f64),
) -> Vec<SnapPill> {
    let px = |p: f64| ui_px_to_world(p, world_width, surface_w);
    let font_size = px(10.5);
    let pad_x = px(6.0);
    let pad_y = px(3.0);
    let pill_height = font_size + pad_y * 2.0;
    let margin = px(4.0);
    let mut pills: Vec<SnapPill> = Vec::new();

    for line in lines {
        let raw_label = line.label.trim();
        let label = if raw_label.is_empty() {
            guide.label.trim()
        } else {
            raw_label
        };
        if label.is_empty() || pills.iter().any(|existing| existing.label == label) {
            continue;
        }
        let style = snap_line_style(line.kind, world_width, surface_w);
        let pill_width = (label.chars().count() as f64) * font_size * 0.56 + pad_x * 2.0;
        let dx = line.to.x - line.from.x;
        let dy = line.to.y - line.from.y;
        let base = if dx.hypot(dy) > 1e-6 {
            Vec2 {
                x: (line.from.x + line.to.x) * 0.5,
                y: (line.from.y + line.to.y) * 0.5,
            }
        } else {
            guide.at
        };
        let mut center = clamp_pill_center(
            if dy.abs() > dx.abs() {
                Vec2 {
                    x: base.x + pill_width * 0.5 + px(10.0),
                    y: base.y,
                }
            } else {
                Vec2 {
                    x: base.x,
                    y: base.y + pill_height * 0.5 + px(8.0),
                }
            },
            Vec2 {
                x: pill_width,
                y: pill_height,
            },
            view,
            margin,
        );
        // Nudge downward (negative world Y inside scale(1,-1)) if overlapping a prior pill.
        for _ in 0..4 {
            let collides = pills.iter().any(|other| {
                (center.x - other.center.x).abs() < (pill_width + other.width) * 0.5 + margin
                    && (center.y - other.center.y).abs() < pill_height + margin
            });
            if !collides {
                break;
            }
            center.y -= pill_height + margin;
        }
        pills.push(SnapPill {
            kind_tag: style.kind_tag,
            box_class: style.pill_box_class,
            text_class: style.pill_text_class,
            center,
            width: pill_width,
            height: pill_height,
            label: label.to_owned(),
        });
    }
    pills
}

pub(super) fn snap_guide_overlay(
    guide: Option<&SnapGuide>,
    camera: &SceneBounds,
    zoom_surface_size: Signal<(f64, f64)>,
) -> Element {
    let Some(guide) = guide else {
        return rsx! {};
    };
    let width = camera.width;
    let raw_surface_w = zoom_surface_size().0;
    let surface_w = if raw_surface_w > 1.0 {
        raw_surface_w
    } else {
        1000.0
    };
    let lines = resolved_guide_lines(guide);
    let pills = layout_snap_pills(guide, &lines, width, surface_w, visible_world_rect(camera));
    let font_size = ui_px_to_world(10.5, width, surface_w);
    let pill_rx = ui_px_to_world(4.0, width, surface_w);
    let pill_stroke = ui_px_to_world(0.9, width, surface_w);

    rsx! {
        g {
            class: "pointer-events-none",
            "aria-label": "Snap alignment guides",
            "data-snap-guide": "active",
            for (index, line) in lines.iter().enumerate() {
                {
                    let style = snap_line_style(line.kind, width, surface_w);
                    let dx = line.to.x - line.from.x;
                    let dy = line.to.y - line.from.y;
                    let len = dx.hypot(dy);
                    let ticks = (len > 1e-6 && style.tick_half > 0.0).then(|| {
                        let nx = -dy / len;
                        let ny = dx / len;
                        let tx = nx * style.tick_half;
                        let ty = ny * style.tick_half;
                        (
                            (line.from.x - tx, line.from.y - ty, line.from.x + tx, line.from.y + ty),
                            (line.to.x - tx, line.to.y - ty, line.to.x + tx, line.to.y + ty),
                        )
                    });
                    rsx! {
                        g {
                            key: "snap-line-{index}-{style.kind_tag}",
                            class: "pointer-events-none",
                            line {
                                class: "{style.line_class}",
                                "data-snap-guide-kind": "{style.kind_tag}",
                                x1: "{line.from.x}",
                                y1: "{line.from.y}",
                                x2: "{line.to.x}",
                                y2: "{line.to.y}",
                                stroke_width: "{style.stroke_width}",
                                stroke_dasharray: "{style.dash_array}",
                            }
                            if let Some(((ax1, ay1, ax2, ay2), (bx1, by1, bx2, by2))) = ticks {
                                line {
                                    class: "{style.line_class}",
                                    "data-snap-guide-marker": "{style.kind_tag}",
                                    x1: "{ax1}",
                                    y1: "{ay1}",
                                    x2: "{ax2}",
                                    y2: "{ay2}",
                                    stroke_width: "{style.stroke_width}",
                                }
                                line {
                                    class: "{style.line_class}",
                                    "data-snap-guide-marker": "{style.kind_tag}",
                                    x1: "{bx1}",
                                    y1: "{by1}",
                                    x2: "{bx2}",
                                    y2: "{by2}",
                                    stroke_width: "{style.stroke_width}",
                                }
                            }
                            if len > 1e-6 {
                                circle {
                                    class: "{style.marker_class}",
                                    "data-snap-guide-marker": "{style.kind_tag}",
                                    cx: "{line.from.x}",
                                    cy: "{line.from.y}",
                                    r: "{style.dot_radius}",
                                }
                            }
                            circle {
                                class: "{style.marker_class}",
                                "data-snap-guide-marker": "{style.kind_tag}",
                                cx: "{line.to.x}",
                                cy: "{line.to.y}",
                                r: "{style.dot_radius}",
                            }
                            if let Some(ring_r) = style.point_ring_radius {
                                circle {
                                    class: "pointer-events-none fill-none stroke-primary",
                                    "data-snap-guide-marker": "point-ring",
                                    cx: "{line.to.x}",
                                    cy: "{line.to.y}",
                                    r: "{ring_r}",
                                    stroke_width: "{style.stroke_width}",
                                }
                            }
                        }
                    }
                }
            }
            for (index, pill) in pills.iter().enumerate() {
                g {
                    key: "snap-pill-{index}-{pill.kind_tag}",
                    class: "pointer-events-none",
                    transform: "translate({pill.center.x} {pill.center.y})",
                    "data-snap-guide-pill": "{pill.kind_tag}",
                    rect {
                        class: "{pill.box_class}",
                        x: "{-pill.width * 0.5}",
                        y: "{-pill.height * 0.5}",
                        width: "{pill.width}",
                        height: "{pill.height}",
                        rx: "{pill_rx}",
                        stroke_width: "{pill_stroke}",
                    }
                    text {
                        class: "{pill.text_class}",
                        transform: crate::workspace::scene::upright_svg_text_transform(0.0, 0.0),
                        x: "0",
                        y: "0",
                        text_anchor: "middle",
                        dominant_baseline: "central",
                        style: "font-size:{font_size}px",
                        "{pill.label}"
                    }
                }
            }
        }
    }
}

pub(super) fn placement_preview(
    part_placement: &PartPlacementSession,
    document: &ProjectDoc,
    board_id: &str,
    width: f64,
    zoom_surface_size: Signal<(f64, f64)>,
) -> Element {
    rsx! {
        if let Some(placement) = part_placement.projection.as_ref() {
            {
                let definition = placement.pending.definition.clone();
                let at = placement.pending.part.pose.at;
                let mirrored_at = crate::part_placement::plan::mirrored_preview_pose(
                    document,
                    board_id,
                    placement.owner.layout_id.as_deref(),
                    at,
                );
                let courtyard = polygon_points(&definition.courtyard);
                let reference = placement.pending.part.reference.clone();
                let preview_courtyard_top = definition
                    .courtyard
                    .iter()
                    .map(|point| point.y)
                    .fold(f64::NEG_INFINITY, f64::max);
                let preview_courtyard_top = if preview_courtyard_top.is_finite() {
                    preview_courtyard_top
                } else {
                    0.0
                };
                let preview_label_font = ui_px_to_world(11.0, width, zoom_surface_size().0);
                let preview_label_y = preview_courtyard_top - ui_px_to_world(12.0, width, zoom_surface_size().0);
                let render_ghost = |pos: Vec2, preview_kind: &'static str| {
                    rsx! {
                        g {
                            class: "pointer-events-none opacity-[0.68]",
                            "data-placement-preview": preview_kind,
                            transform: "translate({pos.x},{pos.y})",
                            "aria-hidden": "true",
                            polygon { points: "{courtyard}", class: "fill-selected stroke-primary stroke-[0.7] [stroke-dasharray:2_1]" }
                            FootprintGraphics {
                                definition: definition.clone(),
                                parameters: placement.pending.part.generator_parameters.clone(),
                            }
                            for pad in &definition.pads {
                                g { transform: "translate({pad.at.x} {pad.at.y}) rotate({pad.rotation.unwrap_or(0.0)})",
                                    if pad.plated != Some(false) {
                                        rect { class: "fill-geometry-part stroke-none", x: "{-pad.size.x / 2.0}", y: "{-pad.size.y / 2.0}", width: "{pad.size.x}", height: "{pad.size.y}" }
                                    }
                                    if let Some(drill) = pad.drill {
                                        circle { class: "fill-canvas stroke-none", r: "{drill / 2.0}" }
                                    }
                                }
                            }
                            text { transform: "scale(1,-1)", text_anchor: "middle", class: "pointer-events-none fill-geometry-label font-sans [font-variant-numeric:tabular-nums]", style: "font-size:{preview_label_font}px", x: "0", y: "{preview_label_y}", "{reference}" }
                        }
                    }
                };
                rsx! {
                    {render_ghost(at, "part")}
                    if let Some(mirror_pos) = mirrored_at {
                        {render_ghost(mirror_pos, "part-mirror")}
                    }
                }
            }
        }
    }
}

pub(super) fn finding_marker_draft(
    input: &LayoutCanvasInputs<'_>,
    focused_finding: Option<FocusedFinding>,
    outline_inspector: Option<&OutlineInspectorData>,
) -> Element {
    let runtime = &input.store.runtime();
    let scope = input.scope;
    let snapshot = input.snapshot;
    let model = input.model;
    let overlay = input.overlay;
    let svg = input.svg;
    let camera = input.camera;
    let (view_x, view_y, width, height) =
        (camera.view_x, camera.view_y, camera.width, camera.height);
    // `FocusedFindingMarker` only reads `markers` while a finding is focused;
    // skip the per-render clone of every marker (with contours) otherwise.
    let markers: Rc<[boardstudio_model::model::FindingMarker]> = if focused_finding.is_some() {
        Rc::from(snapshot.scene.finding_markers.as_slice())
    } else {
        Rc::from([])
    };
    rsx! {
        FocusedFindingMarker {
            workspace: Workspace::Layout,
            scope: Some(scope.clone()),
            token: Some(snapshot.token),
            revision: Some(snapshot.document.revision),
            active_board_id: model.active_board_id.clone(),
            finding: focused_finding,
            markers,
        }
        if let Some(data) = outline_inspector.filter(|d| (d.session.ui.drawing_operation)().is_some()) {
            OutlineDraftCanvasOverlay {
                key: "{overlay.outline_overlay_key.as_deref().unwrap_or_default()}-draft",
                session: data.session.clone(),
                snap_paths: data.geometry.snap_paths.clone(),
                runtime: OutlineRuntimeHandle::new(runtime.clone()),
                svg: svg.clone(),
                view_x,
                view_y,
                width,
                height,
                snap_settings: overlay.outline_snap_settings.clone(),
                pitch: overlay.outline_pitch,
                origins: overlay.outline_snap_origins.as_ref().clone(),
            }
        }
    }
}

pub(crate) fn use_canvas_selection_state(
    store: AppStore,
    snapshot: &AcceptedSnapshot,
    model: &ReadModel,
    document: &Arc<ProjectDoc>,
    scope: &Scope,
    owner: &LayoutOwnerIdentity,
    camera: &SceneBounds,
) -> CanvasSelectionState {
    let adapter = use_context::<SelectionAdapter>();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let runtime = store.runtime();

    let mut last_spacing_seen = use_signal(|| None::<spacing_ghost::SeenAccepted>);
    let mut spacing_ghost_state = use_signal(|| None::<spacing_ghost::SpacingGhostState>);
    let ghost_effect_runtime = runtime.clone();
    let ghost_effect_selection = adapter.selected_context;
    use_effect(move || {
        let _ = store.snapshot_meta.read();
        let _ = store.document.read();
        let _ = store.scene.read();
        let _ = store.selection.read();
        let tree_context = (ghost_effect_selection)();
        let model = ghost_effect_runtime.model();
        let Some(snapshot) = model.accepted.clone() else {
            return;
        };
        let current = spacing_ghost::AcceptedView {
            revision: snapshot.document.revision,
            transaction: snapshot.scene.transaction_id.clone(),
            document: snapshot.document.clone(),
            scene: snapshot.scene.clone(),
            selected_ids: model.selected_part_ids.clone(),
            selected_context: tree_context,
        };
        let seen_before = last_spacing_seen.peek().clone();
        let ghost_before = spacing_ghost_state.peek().clone();
        match spacing_ghost::advance_spacing_ghost(
            seen_before.as_ref(),
            &current,
            ghost_before.as_ref(),
        ) {
            spacing_ghost::GhostAdvance::Keep => {}
            spacing_ghost::GhostAdvance::Set { seen, ghost } => {
                if Some(&seen) != seen_before.as_ref() {
                    last_spacing_seen.set(Some(seen));
                }
                if ghost != ghost_before {
                    spacing_ghost_state.set(ghost);
                }
            }
        }
    });

    let layer_visibility = store.layers;
    let layout_snap_settings = layout_state.snap_settings();
    let selected_tree_context = current_tree_context(&adapter, model, scope);
    let canvas_anchor_badge = (!(layer_visibility.hidden)().contains("Keys"))
        .then(|| {
            selected_tree_context.as_ref().and_then(|selected| {
                let scene_refs: Vec<_> = camera.canvas_source.scene.matrix_scenes.iter().collect();
                anchor_badge::anchor_badge(
                    &camera.canvas_source.document,
                    &scene_refs,
                    Some(&selected.context),
                )
            })
        })
        .flatten();
    let spacing_ghost_prop = spacing_ghost_state
        .read()
        .clone()
        .filter(|state| {
            state.revision == snapshot.document.revision
                && state.selected_ids == model.selected_part_ids
                && state.selected_context == selected_tree_context
                && model.display_preview.is_none()
        })
        .map(|state| SpacingGhost {
            scene: state.scene.clone(),
            delta_mm: state.delta_mm,
            axis_x: state.axis_x,
        });

    let accepted_source = &camera.accepted_canvas_source;
    let canvas_source = &camera.canvas_source;
    let transform_matrix_id = selected_tree_context
        .as_ref()
        .filter(|selected| selected.scope == *scope)
        .and_then(|selected| objects::matrix_id_for_context(&selected.context).map(str::to_owned));
    let layout_transform_target = use_memo(use_reactive(
        (
            accepted_source,
            canvas_source,
            &transform_matrix_id,
            &selected_tree_context,
        ),
        |(accepted_src, src, matrix_id, selected)| {
            let matrix_id = matrix_id.as_ref()?;
            let matrix = accepted_src
                .document
                .matrices
                .iter()
                .find(|matrix| matrix.id == *matrix_id)
                .cloned()
                .map(Rc::new)?;
            let projection = src
                .scene
                .matrix_scenes
                .iter()
                .find(|matrix| matrix.matrix_id == *matrix_id)
                .cloned()
                .map(Rc::new)?;
            Some((matrix, projection, selected.as_ref()?.context.clone()))
        },
    ))();

    let (part_rail_selection, part_rail_snap) = selected_tree_context
        .as_ref()
        .and_then(|selected| match &selected.context {
            TreeContext::Component {
                part_id: Some(part_id),
                matrix_id: None,
                ..
            } => {
                let part = document.parts.iter().find(|part| &part.id == part_id)?;
                let anchor_pitch = part
                    .anchor
                    .as_ref()
                    .and_then(|anchor| {
                        document
                            .matrices
                            .iter()
                            .find(|matrix| matrix.id == anchor.matrix_id)
                    })
                    .map(|matrix| matrix.pitch);
                Some((
                    (
                        part_id.clone(),
                        part_rail::PartRailFacts {
                            anchored: part.anchor.is_some(),
                            anchor_column: part.anchor.as_ref().map_or(0, |anchor| anchor.column),
                            locked: part.locked == Some(true),
                            member_or_companion: document
                                .matrices
                                .iter()
                                .any(|matrix| matrix.part_ids.contains(part_id)),
                        },
                    ),
                    objects::gesture_snap_inputs(
                        &layout_snap_settings.read().clone(),
                        anchor_pitch,
                        None,
                    ),
                ))
            }
            _ => None,
        })
        .unzip();

    let transform_tool_owner = (
        owner.scope.clone(),
        owner.scope.as_ref().map_or(0, |s| s.scope_epoch),
        layout_transform_target
            .as_ref()
            .map(|(matrix, _, _)| matrix.id.clone()),
        Workspace::Layout,
        false, // Both stage modes share the same transform-tool owner.
    );
    use_effect(use_reactive((&transform_tool_owner,), move |(owner,)| {
        layout_state.observe_transform_tool_owner(owner);
    }));

    CanvasSelectionState {
        selected_tree_context,
        canvas_anchor_badge,
        spacing_ghost_prop,
        layout_transform_target,
        part_rail_selection,
        part_rail_snap,
    }
}

pub(crate) fn use_outline_overlay(
    model: &ReadModel,
    scope: &Scope,
    owner: &LayoutOwnerIdentity,
    tree_cell_anchor: &Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    camera: &SceneBounds,
    zoom_surface_size: Signal<(f64, f64)>,
    outline_inspector: Option<&OutlineInspectorData>,
) -> OutlineOverlay {
    let adapter = use_context::<SelectionAdapter>();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let accepted_source = &camera.accepted_canvas_source;
    let layout_snap_settings = layout_state.snap_settings();
    let width = camera.width;
    let outline_pitch = {
        let retained = tree_cell_anchor_for_owner(tree_cell_anchor, owner);
        matrix_snap_parameters(model, scope, &adapter, retained.as_ref())
            .0
            .unwrap_or(Vec2 { x: 19.05, y: 19.05 })
    };
    let outline_snap_origins = use_memo(use_reactive((accepted_source,), |(source,)| {
        Rc::new(snap_origins(
            &source.document,
            &source.board_id,
            &source.scene,
        ))
    }))();
    let outline_snap_settings = layout_snap_settings.read().clone();
    let outline_grid_active =
        outline_inspector.is_some_and(|data| (data.session.ui.editing_points)());
    let canvas_grid = objects::layout_canvas_grid_style(
        width,
        zoom_surface_size().0,
        outline_pitch.x,
        outline_snap_settings.snap_fraction,
        outline_grid_active,
    );
    let outline_overlay_key = outline_inspector.map(|data| {
        data.session
            .canvas_edit_key(data.versions.active_version_id.as_deref())
    });
    OutlineOverlay {
        outline_pitch,
        outline_snap_origins,
        outline_snap_settings,
        canvas_grid,
        outline_overlay_key,
    }
}

#[cfg(test)]
mod snap_pill_tests {
    use super::{Vec2, clamp_pill_center};

    #[test]
    fn snap_pills_stay_inside_the_visible_view() {
        let view = (0.0, 100.0, -50.0, 50.0);
        let size = Vec2 { x: 20.0, y: 4.0 };
        // Midpoint of a long edge far off-screen to the right and above.
        let clamped = clamp_pill_center(Vec2 { x: 400.0, y: 300.0 }, size, view, 1.0);
        assert_eq!(clamped, Vec2 { x: 89.0, y: 47.0 });
        // A pill already in view does not move.
        let inside = Vec2 { x: 30.0, y: 0.0 };
        assert_eq!(clamp_pill_center(inside, size, view, 1.0), inside);
        // A view narrower than the pill centers it.
        let narrow = clamp_pill_center(inside, size, (0.0, 10.0, -50.0, 50.0), 1.0);
        assert_eq!(narrow.x, 5.0);
    }
}
