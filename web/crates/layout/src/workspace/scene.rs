//! Layout 2D SVG scene composition, rails, outline overlays, spacing ghost, and 3D toggle.

use crate::canvas_interaction::{GestureSeed, LayoutInteraction, client_point};
use crate::mirrored_pair_geometry;
use crate::objects::{
    self, LayoutSnapSettings, LayoutTransformActions, LayoutWorkspaceState, MatrixPlacementSession,
    MatrixTransformController, MirroredPairSession, ScopedTreeContext, TreeContext,
};
use crate::outline::{
    OutlineDraftCanvasOverlay, OutlineInspectorData, OutlinePointCanvasOverlay,
    OutlineRuntimeHandle,
};
use crate::outline_snapping;
use crate::part_placement::PartPlacementSession;
use crate::screen_scale::px_to_world;
use crate::workspace::assembly_3d::{FocusedFindingMarker, LayoutAssemblyViewer};
use crate::workspace::canvas::{
    LayoutCanvasScene, SceneHighlights, SceneLayers, SceneSource, SceneViewport, SpacingGhost,
    snap_origins,
};
use crate::workspace::canvas_adapter::{LayoutPointer, matrix_snap_parameters};
use crate::workspace::selection_handlers::layout_owner_is_current;
use crate::{anchor_badge, part_rail};
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope};
use boardstudio_model::model::{
    Matrix, MatrixScene, OutlineBridge, Part, Position, ProjectDoc, SceneDelta, Vec2,
};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::FocusedFinding,
    selection::{SelectionAdapter, current_tree_context},
    spacing_ghost,
    split_focus::{self, SplitHalf},
    state::{LayerVisibility, LayoutOwnerIdentity},
    svg_coordinates::coordinates,
    tree::{OwnedTreeCellAnchor, tree_cell_anchor_for_owner},
};
use boardstudio_web_ui_shared::{
    canvas_surface::{CanvasEventHandlers, SceneBounds, SvgRef},
    findings_inspector::FindingNavigator,
    footprint_graphics::FootprintGraphics,
};
use dioxus::prelude::*;
use dioxus_web::WebEventExt;
use std::{cell::RefCell, rc::Rc, sync::Arc};

pub(crate) fn polygon_points(points: &[Vec2]) -> String {
    points
        .iter()
        .map(|p| format!("{},{}", p.x, p.y))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) struct LayoutCanvasExtras {
    pub bridge: Option<OutlineBridge>,
    pub focused_half: Option<SplitHalf>,
    pub anchor: Option<(f64, f64, f64)>,
}

pub(crate) struct LayoutCanvasInputs<'a> {
    pub store: AppStore,
    pub layout_state: LayoutWorkspaceState,
    pub scope: &'a Scope,
    pub snapshot: &'a AcceptedSnapshot,
    pub model: &'a ReadModel,
    pub owner: &'a LayoutOwnerIdentity,
    pub camera: &'a SceneBounds,
    pub svg: &'a SvgRef,
    pub zoom_surface_size: Signal<(f64, f64)>,
    pub handlers: &'a CanvasEventHandlers,
    pub pointer: &'a LayoutPointer,
    pub matrix_transform_inspector: &'a MatrixTransformController,
    pub matrix_placement: &'a MatrixPlacementSession,
    pub mirrored_pair: &'a MirroredPairSession,
    pub part_placement: &'a PartPlacementSession,
    pub outline_inspector: Option<&'a OutlineInspectorData>,
    pub overlay: &'a OutlineOverlay,
    pub selection: &'a CanvasSelectionState,
    pub transform_actions: &'a LayoutTransformActions,
    pub canvas_aria_label: &'a str,
    pub extras: LayoutCanvasExtras,
}

pub(crate) fn render_layout_canvas(input: LayoutCanvasInputs<'_>) -> Element {
    let layout_assembly_3d = input.layout_state.assembly_3d();
    let focused_keycaps_finding: Option<FocusedFinding> =
        try_use_context::<FindingNavigator>().and_then(|nav| nav.current_focused_finding());
    if layout_assembly_3d() {
        return rsx! {
            LayoutAssemblyViewer {
                focused_finding: focused_keycaps_finding,
            }
        };
    }

    let LayoutCanvasExtras {
        bridge,
        focused_half,
        anchor,
    } = input.extras;
    let canvas_grid = &input.overlay.canvas_grid;
    let selected_bridge = bridge.as_ref();
    let CanvasEventHandlers {
        mount,
        start_pan,
        move_pointer,
        end_pointer,
        cancel_pointer,
        lost_capture,
        wheel,
        ..
    } = *input.handlers;
    let camera = input.camera;
    let view_box = &camera.view_box;
    let (view_x, view_y, width, height) =
        (camera.view_x, camera.view_y, camera.width, camera.height);
    let layer_visibility = &input.store.layers;
    let runtime = input.store.runtime();
    let canvas_source = SceneSource {
        document: camera.canvas_source.document.clone(),
        scene: camera.canvas_source.scene.clone(),
        board_id: camera.canvas_source.board_id.clone(),
    };
    let scene_boards = render_scene_boards(
        &runtime,
        layer_visibility,
        input.model,
        &input.snapshot.scene,
        input.outline_inspector,
        input.overlay,
        input.svg,
        camera,
        selected_bridge,
    );
    let scene_previews = scene_placement_previews(
        layer_visibility,
        input.matrix_placement,
        input.mirrored_pair,
    );
    let sel_anchor = selection_anchor(
        &runtime,
        input.store.workspace,
        input.owner,
        input.scope,
        input.svg,
        input.zoom_surface_size,
        camera,
        input.matrix_transform_inspector,
        input.selection,
        anchor,
        input.transform_actions,
    );
    let transform_ovs = transform_overlays(
        &runtime,
        input.layout_state,
        input.svg,
        input.zoom_surface_size,
        camera,
        input.selection,
        input.overlay,
    );
    let p_rail = part_rail_overlay(
        &runtime,
        input.layout_state,
        &input.snapshot.document,
        input.svg,
        input.zoom_surface_size,
        camera,
        input.selection,
    );
    let place_preview = placement_preview(input.part_placement, width, input.zoom_surface_size);
    let markers_draft = finding_marker_draft(
        &runtime,
        focused_keycaps_finding,
        input.scope,
        input.snapshot,
        input.model,
        input.outline_inspector,
        input.overlay,
        input.svg,
        camera,
    );

    rsx! {
        svg {
            class: "mt-[76px] block h-[calc(100%-120px)] min-h-0 w-full touch-none bg-canvas max-[760px]:mt-0 max-[760px]:h-full",
            view_box: "{view_box}",
            preserve_aspect_ratio: "xMidYMid meet",
            tabindex: "0",
            role: "group",
            "aria-label": "{input.canvas_aria_label}",
            onmounted: mount,
            onpointerdown: start_pan,
            onpointermove: move_pointer,
            onpointerup: end_pointer,
            onpointercancel: cancel_pointer,
            onlostpointercapture: lost_capture,
            onwheel: wheel,
            defs {
                pattern {
                    id: "m1-layout-grid-small",
                    width: "{canvas_grid.spacing_mm}",
                    height: "{canvas_grid.spacing_mm}",
                    pattern_units: "userSpaceOnUse",
                    circle { cx: "0", cy: "0", r: "{canvas_grid.radius_mm}", fill: "var(--grid-large)", stroke: "none" }
                }
            }
            rect { x: "{view_x}", y: "{view_y}", width: "{width}", height: "{height}", fill: "url(#m1-layout-grid-small)" }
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
                        view_width_world: width,
                        surface_width_px: (input.zoom_surface_size)().0,
                        focused_half,
                        anchor_badge: input.selection.canvas_anchor_badge.clone(),
                    },
                    layers: SceneLayers {
                        keys: !(layer_visibility.hidden)().contains("Keys"),
                        components: !(layer_visibility.hidden)().contains("Components"),
                        keycaps: !(layer_visibility.hidden)().contains("Keycaps"),
                        footprints: (layer_visibility.footprints)()
                            && !(layer_visibility.hidden)().contains("Footprints"),
                    },
                    selected_ids: input.model.selected_part_ids.clone(),
                    selected_context: input.selection.selected_tree_context.clone(),
                    on_matrix_pointer_down: input.pointer.matrix_pointer_down,
                    on_part_pointer_down: input.pointer.part_pointer_down,
                }
                {sel_anchor}
                {transform_ovs}
                {p_rail}
                {place_preview}
                {markers_draft}
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_scene_boards(
    runtime: &Rc<crate::runtime::Runtime>,
    layer_visibility: &LayerVisibility,
    model: &ReadModel,
    scene: &SceneDelta,
    outline_inspector: Option<&OutlineInspectorData>,
    overlay: &OutlineOverlay,
    svg: &SvgRef,
    camera: &SceneBounds,
    selected_bridge: Option<&OutlineBridge>,
) -> Element {
    let (view_x, view_y, width, height) =
        (camera.view_x, camera.view_y, camera.width, camera.height);
    rsx! {
        if !(layer_visibility.hidden)().contains("Board") {
            for contour in scene.board_contours.iter().filter(|b| b.board_id == model.active_board_id).flat_map(|b| &b.contours) {
                polygon {
                    points: polygon_points(&contour.points),
                    class: if contour.hole { "fill-canvas stroke-destructive stroke-[0.3] [stroke-dasharray:0.8_0.55]" } else { "fill-geometry-fill stroke-geometry-board stroke-[0.3]" },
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

pub(crate) fn scene_placement_previews(
    layer_visibility: &LayerVisibility,
    matrix_placement: &MatrixPlacementSession,
    mirrored_pair: &MirroredPairSession,
) -> Element {
    rsx! {
        if !(layer_visibility.hidden)().contains("Keys") {
            if let Some(active) = matrix_placement.placement.as_ref() {
                {
                    let cells = mirrored_pair_geometry::preview_cells(&active.scene, &active.matrix);
                    rsx! {
                        g {
                            class: "pointer-events-none",
                            "aria-label": "Matrix placement preview",
                            transform: "translate({active.matrix.origin.x} {active.matrix.origin.y})",
                            for cell in cells {
                                g { key: "{cell.row}-{cell.column}", transform: "translate({cell.center.x} {cell.center.y}) rotate({cell.rotation})",
                                    rect { class: "fill-primary/20 stroke-primary stroke-[0.35]", x: "{-cell.size.x / 2.0}", y: "{-cell.size.y / 2.0}", width: "{cell.size.x}", height: "{cell.size.y}", rx: "1" }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(active_pair) = mirrored_pair.placement.as_ref() {
                {
                    let pair = &active_pair.pair;
                    let left_cells = mirrored_pair_geometry::preview_cells(&active_pair.left_scene, &pair.matrix);
                    let right_cells = mirrored_pair_geometry::preview_cells(&active_pair.right_scene, &pair.right_preview);
                    let line_half_height = f64::from(pair.matrix.rows) * pair.matrix.pitch.y / 2.0 + 16.0;
                    rsx! {
                        g { class: "pointer-events-none", "aria-label": "Mirrored pair placement preview", transform: "translate({pair.center.x} {pair.center.y})",
                            line { class: "stroke-primary stroke-[0.35] [stroke-dasharray:2_2]", x1: "0", x2: "0", y1: "{-line_half_height}", y2: "{line_half_height}" }
                            for cell in left_cells {
                                g { key: "left-{cell.row}-{cell.column}", transform: "translate({cell.center.x} {cell.center.y}) rotate({cell.rotation})",
                                    rect { class: "fill-primary/20 stroke-primary stroke-[0.35]", x: "{-cell.size.x / 2.0}", y: "{-cell.size.y / 2.0}", width: "{cell.size.x}", height: "{cell.size.y}", rx: "1" }
                                }
                            }
                            for cell in right_cells {
                                g { key: "right-{cell.row}-{cell.column}", transform: "translate({cell.center.x} {cell.center.y}) rotate({cell.rotation})",
                                    rect { class: "fill-primary/20 stroke-primary stroke-[0.35]", x: "{-cell.size.x / 2.0}", y: "{-cell.size.y / 2.0}", width: "{cell.size.x}", height: "{cell.size.y}", rx: "1" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn selection_anchor(
    runtime: &Rc<crate::runtime::Runtime>,
    workspace: Signal<Workspace>,
    owner: &LayoutOwnerIdentity,
    scope: &Scope,
    svg: &SvgRef,
    _zoom_surface_size: Signal<(f64, f64)>,
    camera: &SceneBounds,
    matrix_transform_inspector: &MatrixTransformController,
    selection: &CanvasSelectionState,
    selection_geometry_anchor: Option<(f64, f64, f64)>,
    tools: &LayoutTransformActions,
) -> Element {
    let selected_tree_context = &selection.selected_tree_context;
    let (view_x, view_y, width, height) =
        (camera.view_x, camera.view_y, camera.width, camera.height);
    rsx! {
        if let Some((x, y, scale)) = selection_geometry_anchor
            && matrix_transform_inspector.is_active()
        {
            g {
                foreignObject {
                    class: "overflow-visible",
                    transform: "translate({x - 60.0 * scale} {y - 66.0 * scale}) scale({scale} {-scale})",
                    width: "120",
                    height: "44",
                    objects::SelectionDeleteControl { controller: matrix_transform_inspector.clone() }
                }
                if !matches!(
                    selected_tree_context.as_ref().map(|selected| &selected.context),
                    Some(TreeContext::Column { .. } | TreeContext::Row { .. })
                ) {
                    {
                        let runtime = runtime.clone();
                        let svg = svg.clone();
                        let owner = owner.clone();
                        let arbiter = consume_context::<LayoutInteraction>();
                        let scope = scope.clone();
                        let on_show_properties = tools.on_show_properties;
                        rsx! {
                            g {
                                class: "cursor-grab touch-none fill-card stroke-current text-primary outline-none [pointer-events:all] [stroke-width:0.4] active:cursor-grabbing focus-visible:stroke-foreground [&_path]:fill-none",
                                transform: "translate({x} {y - 18.0 * scale}) scale({scale * 3.0})",
                                role: "button",
                                tabindex: "0",
                                "aria-label": "Move selection",
                                "aria-description": "Drag to move. Press Enter to edit the exact position.",
                                onkeydown: move |event: KeyboardEvent| {
                                    if event.key() == Key::Enter || event.key() == Key::Character(" ".into()) {
                                        event.prevent_default();
                                        event.stop_propagation();
                                        on_show_properties.call(());
                                    }
                                },
                                onpointerdown: move |event: PointerEvent| {
                                    let Some(pointer) = event.data().try_as_web_event() else { return; };
                                    if pointer.button() != 0
                                        || arbiter.current().is_some()
                                        || !layout_owner_is_current(&runtime, workspace, &owner)
                                        || runtime.model().gesture.is_some()
                                    {
                                        return;
                                    }
                                    pointer.prevent_default();
                                    pointer.stop_propagation();
                                    let Some(origin) = coordinates(&svg, &pointer, view_x, view_y, width, height) else { return; };
                                    let current = runtime.model();
                                    let Some(snapshot) = current.accepted else { return; };
                                    let positions: Vec<_> = snapshot
                                        .document
                                        .parts
                                        .iter()
                                        .filter(|p| current.selected_part_ids.contains(&p.id))
                                        .map(|p| Position { id: p.id.clone(), at: p.pose.at })
                                        .collect();
                                    if positions.is_empty() {
                                        return;
                                    }
                                    crate::workspace::canvas_adapter::capture_canvas_drag(
                                        arbiter,
                                        pointer.pointer_id(),
                                        client_point(&pointer),
                                        pointer.ctrl_key(),
                                        GestureSeed::PartDrag {
                                            scope: scope.clone(),
                                            generation: scope.scope_epoch,
                                            origin_mm: origin,
                                            positions,
                                        },
                                        &runtime,
                                        &svg,
                                    );
                                },
                                circle { r: "5" }
                                path { d: "M0 -3.2v6.4M-3.2 0h6.4M-1.4 -1.8 0 -3.2l1.4 1.4M-1.4 1.8 0 3.2l1.4 -1.4M-1.8 -1.4-3.2 0l1.4 1.4M1.8 -1.4 3.2 0l-1.4 1.4" }
                                title { "Move selection" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_rail_with_anchor_pick(
    runtime: &Rc<crate::runtime::Runtime>,
    layout_state: LayoutWorkspaceState,
    svg: &SvgRef,
    zoom_surface_size: Signal<(f64, f64)>,
    camera: &SceneBounds,
    target: objects::RailTarget,
    pick_owner: objects::AnchorPickOwner,
    tools: Vec<objects::LayoutTransformTool>,
    snap_settings: LayoutSnapSettings,
    snap_origins: Rc<Vec<outline_snapping::Origin>>,
) -> Element {
    let splay_affect = layout_state.splay_affect();
    let anchored = tools.contains(&objects::LayoutTransformTool::Anchor);
    let slots = tools.len();
    rsx! {
        objects::LayoutRailOverlay {
            runtime: objects::LayoutTransformRuntime(runtime.clone()),
            surface: svg.clone(),
            target,
            tools,
            snap_settings,
            snap_origins: snap_origins.clone(),
            splay_affect,
            surface_size: Some(zoom_surface_size),
            view_x: camera.view_x,
            view_y: camera.view_y,
            width: camera.width,
            height: camera.height,
        }
        if anchored {
            objects::LayoutAnchorPickOverlay {
                runtime: objects::LayoutTransformRuntime(runtime.clone()),
                surface: svg.clone(),
                pick_owner,
                rail_slots: slots,
                surface_size: Some(zoom_surface_size),
                view_x: camera.view_x,
                view_y: camera.view_y,
                width: camera.width,
                height: camera.height,
            }
        }
    }
}

fn transform_overlays(
    runtime: &Rc<crate::runtime::Runtime>,
    layout_state: LayoutWorkspaceState,
    svg: &SvgRef,
    zoom_surface_size: Signal<(f64, f64)>,
    camera: &SceneBounds,
    selection: &CanvasSelectionState,
    overlay: &OutlineOverlay,
) -> Element {
    let layout_assembly_3d = layout_state.assembly_3d();
    let layout_transform_target = selection.layout_transform_target.clone();
    let layout_transform_tool = layout_state.transform_tool();
    let layout_snap_settings = layout_state.snap_settings();
    let outline_snap_origins = &overlay.outline_snap_origins;
    rsx! {
        if !layout_assembly_3d()
            && let Some((matrix, projection, context)) = layout_transform_target.clone()
        {
            {
                let tools: Vec<_> = objects::transform_tools(&context, layout_transform_tool(), layout_state.transform_handles()(), None)
                    .into_iter()
                    .filter(|tool| *tool != objects::LayoutTransformTool::Anchor || matrix.anchor.is_some())
                    .collect();
                render_rail_with_anchor_pick(
                    runtime,
                    layout_state,
                    svg,
                    zoom_surface_size,
                    camera,
                    objects::RailTarget::Matrix {
                        matrix: matrix.clone(),
                        projection: projection.clone(),
                        context: context.clone(),
                    },
                    objects::AnchorPickOwner::Matrix {
                        matrix,
                        projection,
                        context,
                    },
                    tools,
                    layout_snap_settings.read().clone(),
                    outline_snap_origins.clone(),
                )
            }
        }
    }
}

fn part_rail_overlay(
    runtime: &Rc<crate::runtime::Runtime>,
    layout_state: LayoutWorkspaceState,
    document: &Arc<ProjectDoc>,
    svg: &SvgRef,
    zoom_surface_size: Signal<(f64, f64)>,
    camera: &SceneBounds,
    selection: &CanvasSelectionState,
) -> Element {
    let layout_assembly_3d = layout_state.assembly_3d();
    let part_rail_selection = selection.part_rail_selection.clone();
    let selected_tree_context = &selection.selected_tree_context;
    let part_rail_snap = selection.part_rail_snap;
    let layout_transform_tool = layout_state.transform_tool();
    let split_focus = layout_state.split_focus();
    rsx! {
        if !layout_assembly_3d()
            && let Some((part_id, facts)) = part_rail_selection.clone()
            && let Some(selected) = selected_tree_context.clone()
            && let Some(part_snap) = part_rail_snap
        {
            {
                let part_context = selected.context.clone();
                let tools = objects::transform_tools(&part_context, layout_transform_tool(), layout_state.transform_handles()(), Some(facts));
                let on_focus_half = {
                    let document = document.clone();
                    let mut split_focus = split_focus;
                    let part_context = part_context.clone();
                    EventHandler::new(move |_| {
                        if let Some(half) = split_focus::context_half(&document, &part_context)
                            && half != split_focus()
                        {
                            split_focus.set(half);
                        }
                    })
                };
                render_rail_with_anchor_pick(
                    runtime,
                    layout_state,
                    svg,
                    zoom_surface_size,
                    camera,
                    objects::RailTarget::Part {
                        part_id: part_id.clone(),
                        snap: part_snap,
                        on_focus_half,
                    },
                    objects::AnchorPickOwner::Part { part_id },
                    tools,
                    Default::default(),
                    Rc::new(Vec::new()),
                )
            }
        }
    }
}

fn placement_preview(
    part_placement: &PartPlacementSession,
    width: f64,
    zoom_surface_size: Signal<(f64, f64)>,
) -> Element {
    rsx! {
        if let Some(placement) = part_placement.projection.as_ref() {
            {
                let definition = placement.pending.definition.clone();
                let at = placement.pending.part.pose.at;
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
                let preview_label_font = px_to_world(11.0, width, zoom_surface_size().0);
                let preview_label_y = preview_courtyard_top - px_to_world(12.0, width, zoom_surface_size().0);
                rsx! {
                    g {
                        class: "pointer-events-none opacity-[0.68]",
                        "data-placement-preview": "part",
                        transform: "translate({at.x},{at.y})",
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
                                    circle { class: "fill-canvas stroke-geometry-outline stroke-[0.1]", r: "{drill / 2.0}" }
                                }
                            }
                        }
                        text { transform: "scale(1,-1)", text_anchor: "middle", class: "pointer-events-none fill-geometry-label font-mono", style: "font-size:{preview_label_font}px", x: "0", y: "{preview_label_y}", "{reference}" }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn finding_marker_draft(
    runtime: &Rc<crate::runtime::Runtime>,
    focused_finding: Option<FocusedFinding>,
    scope: &Scope,
    snapshot: &AcceptedSnapshot,
    model: &ReadModel,
    outline_inspector: Option<&OutlineInspectorData>,
    overlay: &OutlineOverlay,
    svg: &SvgRef,
    camera: &SceneBounds,
) -> Element {
    let (view_x, view_y, width, height) =
        (camera.view_x, camera.view_y, camera.width, camera.height);
    rsx! {
        FocusedFindingMarker {
            workspace: Workspace::Layout,
            scope: Some(scope.clone()),
            token: Some(snapshot.token),
            revision: Some(snapshot.document.revision),
            active_board_id: model.active_board_id.clone(),
            finding: focused_finding,
            markers: Rc::from(snapshot.scene.finding_markers.clone()),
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

pub(crate) struct CanvasSelectionState {
    pub selected_tree_context: Option<ScopedTreeContext>,
    pub canvas_anchor_badge: Option<anchor_badge::AnchorBadge>,
    pub spacing_ghost_prop: Option<SpacingGhost>,
    pub layout_transform_target: Option<(Rc<Matrix>, Rc<MatrixScene>, TreeContext)>,
    pub part_rail_selection: Option<(String, part_rail::PartRailFacts)>,
    pub part_rail_snap: Option<objects::GestureSnapInputs>,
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
    let layout_assembly_3d = layout_state.assembly_3d();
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

    let accepted_source = SceneSource {
        document: camera.accepted_canvas_source.document.clone(),
        scene: camera.accepted_canvas_source.scene.clone(),
        board_id: camera.accepted_canvas_source.board_id.clone(),
    };
    let canvas_source = SceneSource {
        document: camera.canvas_source.document.clone(),
        scene: camera.canvas_source.scene.clone(),
        board_id: camera.canvas_source.board_id.clone(),
    };
    let transform_matrix_id = selected_tree_context
        .as_ref()
        .filter(|selected| selected.scope == *scope)
        .and_then(|selected| {
            let matrix_id = match &selected.context {
                TreeContext::Matrix { matrix_id }
                | TreeContext::Row { matrix_id, .. }
                | TreeContext::Column { matrix_id, .. }
                | TreeContext::Key { matrix_id, .. } => matrix_id.as_str(),
                TreeContext::Component {
                    matrix_id: Some(matrix_id),
                    ..
                } => matrix_id.as_str(),
                _ => return None,
            };
            Some(matrix_id.to_owned())
        });
    let layout_transform_target = use_memo(use_reactive(
        (
            &accepted_source,
            &canvas_source,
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
        layout_assembly_3d(),
    );
    layout_state.observe_transform_tool_owner(transform_tool_owner);

    CanvasSelectionState {
        selected_tree_context,
        canvas_anchor_badge,
        spacing_ghost_prop,
        layout_transform_target,
        part_rail_selection,
        part_rail_snap,
    }
}

pub(crate) fn split_focused_half(
    document: &ProjectDoc,
    split_focus: Signal<SplitHalf>,
) -> Option<SplitHalf> {
    if split_focus::has_split(document) {
        Some(split_focus())
    } else {
        None
    }
}

pub(crate) fn selected_bridge(
    snapshot: &AcceptedSnapshot,
    selected: Option<&ScopedTreeContext>,
) -> Option<OutlineBridge> {
    let TreeContext::Bridge {
        board_id,
        bridge_id,
    } = &selected?.context
    else {
        return None;
    };
    snapshot
        .scene
        .board_outline_scenes
        .iter()
        .find(|scene| scene.board_id == *board_id)
        .and_then(|scene| scene.bridges.iter().find(|bridge| bridge.id == *bridge_id))
        .cloned()
}

pub(crate) struct OutlineOverlay {
    pub outline_pitch: Vec2,
    pub outline_snap_origins: Rc<Vec<outline_snapping::Origin>>,
    pub outline_snap_settings: LayoutSnapSettings,
    pub canvas_grid: objects::LayoutCanvasGridStyle,
    pub outline_overlay_key: Option<String>,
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
    let accepted_source = SceneSource {
        document: camera.accepted_canvas_source.document.clone(),
        scene: camera.accepted_canvas_source.scene.clone(),
        board_id: camera.accepted_canvas_source.board_id.clone(),
    };
    let layout_snap_settings = layout_state.snap_settings();
    let width = camera.width;
    let outline_pitch = {
        let retained = tree_cell_anchor_for_owner(tree_cell_anchor, owner);
        matrix_snap_parameters(model, scope, &adapter, retained.as_ref())
            .0
            .unwrap_or(Vec2 { x: 19.05, y: 19.05 })
    };
    let outline_snap_origins = use_memo(use_reactive((&accepted_source,), |(source,)| {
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn selection_geometry_anchor(
    visible: &[&Part],
    scene: &SceneDelta,
    selected_ids: &[String],
    svg_mounted: bool,
    zoom_surface_size: Signal<(f64, f64)>,
    width: f64,
    height: f64,
    view_x: f64,
) -> Option<(f64, f64, f64)> {
    let points: Vec<_> = visible
        .iter()
        .filter(|part| selected_ids.contains(&part.id))
        .map(|part| {
            scene
                .transforms
                .iter()
                .find(|t| t.id == part.id)
                .map_or(part.pose.at, |t| t.pose.at)
        })
        .collect();
    if points.is_empty() {
        return None;
    }
    let scale = if svg_mounted {
        let (surface_width, surface_height) = zoom_surface_size();
        (width / surface_width.max(1.0)).max(height / surface_height.max(1.0))
    } else {
        1.0
    };
    let x = (points.iter().map(|p| p.x).sum::<f64>() / points.len() as f64).clamp(
        view_x + 60.0 * scale,
        (view_x + width - 60.0 * scale).max(view_x + 60.0 * scale),
    );
    let y = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min) - 12.0 - 6.0 * scale;
    Some((x, y, scale))
}
