//! Layout 2D SVG scene composition, rails, outline overlays, spacing ghost, and 3D toggle.

use crate::objects::{self, TreeContext};
use crate::outline::{OutlineInspectorData, OutlinePointCanvasOverlay, OutlineRuntimeHandle};
use crate::workspace::canvas::{LayoutCanvasScene, SceneHighlights, SceneLayers, SceneViewport};
use boardstudio_model::model::OutlineBridge;
use boardstudio_web_ui_model::finding_navigation::FocusedFinding;
use boardstudio_web_ui_model::split_focus;
use boardstudio_web_ui_shared::svg_points::polygon_points;
use boardstudio_web_ui_shared::viewport_3d::morph::render_morphed_stage;
use boardstudio_web_ui_shared::viewport_3d::morph::use_stage_morph;
use boardstudio_web_ui_shared::viewport_3d::sources::use_layout_preview_retention;
use boardstudio_web_ui_shared::workbench_actions::WorkbenchActions;
use boardstudio_web_ui_shared::{
    canvas_surface::CanvasEventHandlers, findings_inspector::FindingNavigator,
};
use dioxus::prelude::*;

mod inputs;
mod live_hits;
mod overlays;
mod stage_3d;
#[cfg(test)]
mod stage_tests;

pub(crate) use inputs::LayoutCanvasInputs;
use live_hits::layout_live_hit_overlay;
use overlays::{
    finding_marker_draft, placement_preview, scene_placement_previews, snap_guide_overlay,
    use_layout_rails,
};
use stage_3d::{LayoutMorphProps, use_layout_assembly, use_projected_rail};

pub(crate) use overlays::{use_canvas_selection_state, use_outline_overlay};
#[cfg(test)]
pub(crate) use stage_3d::{Layout3dViewerInput, ProjectedStagePoint};
pub(crate) use stage_3d::{Stage3dBridge, use_live_stage_3d_bridge};

/// The canvas layer flags behind a `LayerVisibility` state: each entry of the
/// hidden set switches one scene layer off, and footprints need both their
/// toggle and a visible layer.
pub(crate) fn scene_layers(
    hidden: &std::collections::BTreeSet<String>,
    footprints: bool,
) -> SceneLayers {
    SceneLayers {
        keys: !hidden.contains("Keys"),
        components: !hidden.contains("Components"),
        keycaps: !hidden.contains("Keycaps"),
        footprints: footprints && !hidden.contains("Footprints"),
    }
}

pub(crate) fn render_layout_canvas(
    input: LayoutCanvasInputs<'_>,
    status_pills: impl FnOnce() -> Element,
    stage_3d: Option<&Stage3dBridge>,
) -> Element {
    // Same-board previews stay warm across 2D <-> 3D toggles; board/project
    // switches and leaving Layout retire them.
    use_layout_preview_retention(input.store.runtime());
    let layout_assembly_3d = input.layout_state.assembly_3d();
    let focused_keycaps_finding: Option<FocusedFinding> =
        try_use_context::<FindingNavigator>().and_then(|nav| nav.current_focused_finding());
    let on_mounted_module_pick =
        try_use_context::<WorkbenchActions>().map(|actions| actions.select_module);
    let assembly_3d = layout_assembly_3d();
    let target_z = stage_3d.map_or(1.6_f32, |b| b.board_plane_z) * 0.5;
    let morph = use_stage_morph(
        assembly_3d,
        stage_3d.is_some(),
        input.store.camera,
        input.camera.bounds,
        input.zoom_surface_size,
        target_z,
    );

    let keep_3d = assembly_3d || morph.phase.keeps_3d_mounted();
    let bridge = stage_3d.filter(|_| keep_3d);
    let stage = use_projected_rail(
        &input,
        stage_3d.filter(|_| assembly_3d && morph.tween.is_none()),
        !assembly_3d && morph.tween.is_none(),
    );
    let rails = use_layout_rails(&input, stage);
    let assembly = use_layout_assembly(
        &input,
        bridge,
        focused_keycaps_finding.clone(),
        on_mounted_module_pick,
        (assembly_3d && stage.is_some()).then_some(rails.clone()),
        LayoutMorphProps {
            tween: morph.tween,
            on_settled: Some(morph.on_settled),
            on_first_frame: Some(morph.on_first_frame),
        },
    );

    render_morphed_stage(
        morph.view(),
        || {
            rsx! {
                {render_layout_svg(&input, focused_keycaps_finding.clone(), input.handlers)}
                if stage.is_some() { {rails.clone()} }
                {status_pills()}
            }
        },
        || {
            render_layout_svg(
                &input,
                focused_keycaps_finding.clone(),
                &morph.inert_handlers,
            )
        },
        || assembly,
    )
}

fn render_layout_svg(
    input: &LayoutCanvasInputs<'_>,
    focused_keycaps_finding: Option<FocusedFinding>,
    handlers: &CanvasEventHandlers,
) -> Element {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:layout_scene");
    let bundle = input.bundle;
    let camera = input.camera;
    let bridge = match input
        .selection
        .selected_tree_context
        .as_ref()
        .map(|s| &s.context)
    {
        Some(TreeContext::Bridge {
            board_id,
            bridge_id,
        }) => input
            .snapshot
            .scene
            .board_outline_scenes
            .iter()
            .find(|scene| scene.board_id == *board_id)
            .and_then(|scene| scene.bridges.iter().find(|b| b.id == *bridge_id)),
        _ => None,
    };
    let focused_half = split_focus::has_split(&camera.canvas_source.document)
        .then(|| (input.layout_state.split_focus())());
    let canvas_grid = &input.overlay.canvas_grid;
    let CanvasEventHandlers {
        mount,
        start_pan,
        move_pointer,
        end_pointer,
        cancel_pointer,
        lost_capture,
        wheel,
        keyboard,
        key_up,
    } = *handlers;
    let width = camera.width;
    let layer_visibility = &input.store.layers;
    let canvas_source = camera.canvas_source.clone();
    let outline_inspector = bundle.outline_inspector.as_ref();
    let scene_boards = render_scene_boards(input, outline_inspector, bridge);
    let scene_previews = scene_placement_previews(
        layer_visibility,
        &bundle.matrix_placement,
        &bundle.mirrored_pair,
    );
    let place_preview = placement_preview(
        &bundle.part_placement,
        &input.snapshot.document,
        &input.scope.board_id,
        width,
        input.zoom_surface_size,
    );
    let markers_draft = finding_marker_draft(input, focused_keycaps_finding, outline_inspector);
    let snap_guides = snap_guide_overlay(input.snap_guide, camera, input.zoom_surface_size);
    let live_hits = layout_live_hit_overlay(input, width);

    let world_bounds = camera.bounds;
    let stable_world_width = (world_bounds.1 - world_bounds.0).max(50.0);
    let snap_settings = (input.layout_state.snap_settings())();
    let grid_pitch = input
        .selection
        .selected_tree_context
        .as_ref()
        .and_then(|s| objects::matrix_id_for_context(&s.context))
        .and_then(|id| {
            input
                .snapshot
                .document
                .matrices
                .iter()
                .find(|matrix| matrix.id == id)
        })
        .map(|matrix| matrix.pitch.x.min(matrix.pitch.y));

    rsx! {
        LayoutSvgViewport {
            aria_label: input.canvas_aria_label.to_owned(),
            world_bounds,
            surface_size: input.zoom_surface_size,
            snap_fraction: snap_settings.snap_fraction,
            grid_pitch,
            outline_editing: outline_inspector.is_some(),
            fallback_grid: *canvas_grid,
            handlers: LayoutSvgHandlers(CanvasEventHandlers {
                mount,
                start_pan,
                move_pointer,
                end_pointer,
                cancel_pointer,
                lost_capture,
                keyboard,
                key_up,
                wheel,
            }),
            g { transform: "scale(1,-1)",
                {scene_boards}
                {scene_previews}
                LayoutCanvasScene {
                    source: canvas_source,
                    highlights: SceneHighlights {
                        preview_active: input.model.display_preview.is_some(),
                        accepted_scene: input
                            .model
                            .display_preview
                            .as_ref()
                            .map(|_| input.snapshot.scene.clone()),
                        spacing_ghost: input.selection.spacing_ghost_prop.clone(),
                    },
                    viewport: SceneViewport {
                        view_width_world: stable_world_width,
                        surface_width_px: 1000.0,
                        focused_half,
                        anchor_badge: input.selection.canvas_anchor_badge.clone(),
                    },
                    layers: scene_layers(
                        &(layer_visibility.hidden)(),
                        (layer_visibility.footprints)(),
                    ),
                    selected_ids: input.model.selected_part_ids.clone(),
                    selected_context: input.selection.selected_tree_context.clone(),
                    on_matrix_pointer_down: input.pointer.matrix_pointer_down,
                    on_part_pointer_down: input.pointer.part_pointer_down,
                }
                {place_preview}
                {snap_guides}
                {markers_draft}
                {live_hits}
            }
        }
    }
}

#[derive(Clone)]
struct LayoutSvgHandlers(CanvasEventHandlers);

impl PartialEq for LayoutSvgHandlers {
    fn eq(&self, _other: &Self) -> bool {
        false
    }
}

#[component]
fn LayoutSvgViewport(
    aria_label: String,
    world_bounds: (f64, f64, f64, f64),
    surface_size: Signal<(f64, f64)>,
    snap_fraction: f64,
    grid_pitch: Option<f64>,
    outline_editing: bool,
    fallback_grid: objects::LayoutCanvasGridStyle,
    handlers: LayoutSvgHandlers,
    children: Element,
) -> Element {
    let (view_x, view_y, width, height) = boardstudio_web_ui_model::try_use_app_store()
        .map(|store| {
            let camera = store.camera.read();
            boardstudio_web_ui_shared::canvas_surface::camera_view_rect(world_bounds, &camera)
        })
        .unwrap_or_else(|| {
            let (min_x, max_x, min_y, max_y) = world_bounds;
            let w = (max_x - min_x).max(50.0);
            let h = (max_y - min_y).max(50.0);
            ((min_x + max_x - w) * 0.5, -(min_y + max_y + h) * 0.5, w, h)
        });
    let view_box = format!("{view_x} {view_y} {width} {height}");
    let (surf_w, _) = surface_size();
    let canvas_grid = if outline_editing && surf_w > 1.0 {
        objects::layout_canvas_grid_style(
            width,
            surf_w,
            grid_pitch.unwrap_or(19.05),
            snap_fraction,
            true,
        )
    } else {
        fallback_grid
    };
    let small_step = canvas_grid.spacing_mm;
    let large_step = small_step * 5.0;
    let h = handlers.0;
    let cursor = try_use_context::<boardstudio_web_ui_shared::canvas_surface::PanUiSignal>()
        .map_or("auto", |pan| pan.0.read().cursor());
    rsx! {
        svg {
            class: "block h-full min-h-0 w-full flex-1 touch-none bg-canvas",
            style: "cursor: {cursor}",
            onauxclick: |e: PointerEvent| e.prevent_default(),
            view_box: "{view_box}",
            preserve_aspect_ratio: "xMidYMid meet",
            tabindex: "0",
            role: "group",
            "aria-label": "{aria_label}",
            onmounted: h.mount,
            onpointerdown: h.start_pan,
            onpointermove: h.move_pointer,
            onpointerup: h.end_pointer,
            onpointercancel: h.cancel_pointer,
            onlostpointercapture: h.lost_capture,
            onwheel: h.wheel,
            defs {
                pattern {
                    id: "m1-layout-grid-small",
                    width: "{small_step}",
                    height: "{small_step}",
                    pattern_units: "userSpaceOnUse",
                    path {
                        d: "M {small_step} 0 H 0 V {small_step}",
                        fill: "none",
                        stroke: "var(--grid-small)",
                        stroke_width: "0.18",
                    }
                }
                pattern {
                    id: "m1-layout-grid-large",
                    width: "{large_step}",
                    height: "{large_step}",
                    pattern_units: "userSpaceOnUse",
                    rect { width: "{large_step}", height: "{large_step}", fill: "url(#m1-layout-grid-small)" }
                    path {
                        d: "M {large_step} 0 H 0 V {large_step}",
                        fill: "none",
                        stroke: "var(--grid-large)",
                        stroke_width: "0.24",
                    }
                }
            }
            rect { x: "{view_x}", y: "{view_y}", width: "{width}", height: "{height}", fill: "url(#m1-layout-grid-large)", opacity: "0.55" }
            {children}
        }
    }
}

pub(crate) fn upright_svg_text_transform(x: f64, y: f64) -> String {
    format!("translate({x} {y}) scale(1,-1)")
}

pub(crate) fn contour_is_primary_side(
    contour_hole: bool,
    points: &[boardstudio_model::model::Vec2],
    split_axis_x: Option<f64>,
) -> bool {
    if contour_hole || points.is_empty() {
        return false;
    }
    let Some(axis_x) = split_axis_x else {
        return true;
    };
    let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    for pt in points {
        min_x = min_x.min(pt.x);
        max_x = max_x.max(pt.x);
    }
    ((min_x + max_x) * 0.5) < axis_x
}

fn render_scene_boards(
    input: &LayoutCanvasInputs<'_>,
    outline_inspector: Option<&OutlineInspectorData>,
    selected_bridge: Option<&OutlineBridge>,
) -> Element {
    let runtime = input.store.runtime();
    let layer_visibility = &input.store.layers;
    let model = input.model;
    let scene = &input.snapshot.scene;
    let overlay = input.overlay;
    let svg = input.svg;
    let camera = input.camera;
    let outline_pointer_down = input.pointer.outline_pointer_down;
    let split_axis = split_focus::has_split(&input.snapshot.document)
        .then(|| split_focus::split_axis_x(&input.snapshot.document))
        .flatten();
    let outline_selected = matches!(
        input
            .selection
            .selected_tree_context
            .as_ref()
            .map(|s| &s.context),
        Some(
            TreeContext::Outline { board_id } | TreeContext::OutlineVersion { board_id, .. }
        ) if *board_id == model.active_board_id
    );
    let (view_x, view_y, width, height) =
        (camera.view_x, camera.view_y, camera.width, camera.height);
    rsx! {
        if !(layer_visibility.hidden)().contains("Board") {
            for contour in scene.board_contours.iter().filter(|b| b.board_id == model.active_board_id).flat_map(|b| &b.contours) {
                if contour_is_primary_side(contour.hole, &contour.points, split_axis) {
                    polygon {
                        points: boardstudio_web_ui_shared::svg_points::polygon_points_display(&contour.points),
                        class: if outline_selected {
                            "cursor-pointer fill-geometry-fill stroke-primary stroke-[0.55]"
                        } else {
                            "cursor-pointer fill-geometry-fill stroke-geometry-board stroke-[0.3]"
                        },
                        "data-outline-selectable": "true",
                        onpointerdown: move |ev| outline_pointer_down.call(ev),
                    }
                } else {
                    polygon {
                        points: boardstudio_web_ui_shared::svg_points::polygon_points_display(&contour.points),
                        class: if contour.hole { "fill-canvas stroke-destructive stroke-[0.3]" } else { "fill-geometry-fill stroke-geometry-board stroke-[0.3]" },
                    }
                }
            }
        }
        if let Some(data) = outline_inspector.filter(|d| (d.session.ui.editing_points)()) {
            OutlinePointCanvasOverlay {
                key: "{overlay.outline_overlay_key.as_deref().unwrap_or_default()}",
                session: data.session.clone(),
                geometry: data.geometry.clone(),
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
        if let Some(bridge) = selected_bridge {
            polygon {
                points: polygon_points(&bridge.points),
                class: "pointer-events-none fill-none stroke-primary stroke-[1.25]",
                "data-outline-bridge": bridge.id.clone(),
            }
        }
    }
}
