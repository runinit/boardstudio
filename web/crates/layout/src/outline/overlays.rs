//! Canvas overlays for editing and previewing outlines.
use boardstudio_web_layout_core::rail_gesture::grid_step;
use boardstudio_web_ui_shared::inspector_fields::NumericField;

use super::state::{
    OutlineRuntimeHandle, OutlineSession, commit_outline_action, preview_outline_perimeter,
};
use crate::canvas_interaction::{
    ActiveOutlineDrag, CanvasEvent, CanvasKey, CanvasMode, GestureSeed, LayoutInteraction,
    OutlineHandleSeed, PointerSample, client_point, release_capture,
};
use crate::runtime::Runtime;
use boardstudio_model::model::{EditPhase, Operation, OutlineFeature, Vec2, polygon_signed_area};
use boardstudio_web_layout_core::outline::{
    OutlineActionEnvelope, OutlineActionKind, OutlineDrawTool, OutlinePointTarget,
};
use boardstudio_web_ui_shared::dom::{self, SvgElement};
use boardstudio_web_ui_shared::svg_points::polygon_points;
use dioxus::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
struct PointSnapInputs {
    paths: Vec<Vec<Vec2>>,
    origins: Rc<Vec<crate::presentation::outline_snapping::Origin>>,
    grid: Vec2,
    geometry_snap: bool,
}

fn snap_options(
    svg: &Rc<RefCell<Option<SvgElement>>>,
    width: f64,
    inputs: &PointSnapInputs,
    free: bool,
) -> crate::presentation::outline_snapping::Options {
    let pixel_width = svg
        .borrow()
        .as_ref()
        .and_then(|surface| {
            dom::client_rect(&dom::Element::from(surface.clone())).map(|(_, _, w, _)| w)
        })
        .unwrap_or(1.0)
        .max(1.0);
    crate::presentation::outline_snapping::Options {
        grid: inputs.grid,
        tolerance: width / pixel_width * 7.0,
        enabled: inputs.geometry_snap,
        free,
    }
}

fn perimeter_action(
    envelope: OutlineActionEnvelope,
    target: OutlinePointTarget,
    points: Vec<Vec2>,
    phase: EditPhase,
    transaction_id: String,
) -> boardstudio_web_layout_core::outline::OutlineAction {
    boardstudio_web_layout_core::outline::OutlineAction {
        envelope,
        kind: OutlineActionKind::EditPerimeter {
            target,
            points,
            phase,
            transaction_id,
        },
    }
}

#[derive(Clone)]
struct PointOverlayCtx {
    arbiter: LayoutInteraction,
    runtime: Rc<Runtime>,
    session: OutlineSession,
    svg: Rc<RefCell<Option<SvgElement>>>,
    snap: PointSnapInputs,
    view: (f64, f64, f64, f64),
    preview: Signal<Option<Vec<Vec2>>>,
    guides: Signal<Option<crate::presentation::outline_snapping::Snap>>,
    inserted_midpoint: Signal<bool>,
    last_core_preview_ms: Signal<f64>,
}

fn clear_outline_preview_and_chrome(
    runtime: &Rc<Runtime>,
    active: &ActiveOutlineDrag,
    mut preview: Signal<Option<Vec<Vec2>>>,
    mut guides: Signal<Option<crate::presentation::outline_snapping::Snap>>,
    mut inserted_midpoint: Signal<bool>,
) {
    if active.preview_submitted {
        runtime.clear_preview(
            active.envelope.token,
            active.envelope.revision,
            &active.envelope.board_id,
            &active.transaction_id,
        );
    }
    if let Ok(mut state) = preview.try_write() {
        *state = None;
    }
    if let Ok(mut state) = guides.try_write() {
        *state = None;
    }
    if let Ok(mut inserted) = inserted_midpoint.try_write() {
        *inserted = false;
    }
}

fn start_outline_point_drag(
    ctx: &PointOverlayCtx,
    event: &PointerEvent,
    seed: OutlineHandleSeed,
    inserted: bool,
) {
    let pointer = PointerSample::from_event(event);
    if pointer.button() != 0 || ctx.arbiter.current().is_some() {
        return;
    }
    let Some(handle) = dom::event_target(event)
        .filter(|target| dom::get_attribute(target, "role").as_deref() == Some("button"))
    else {
        return;
    };
    let point_index = seed.point_index;
    let preview_points = seed.preview_points.clone();
    let id = pointer.pointer_id();
    if !ctx
        .arbiter
        .handle(CanvasEvent::PointerDown {
            id,
            client: client_point(&pointer),
            control: pointer.ctrl_key(),
            seed: Some(GestureSeed::OutlineHandle(seed)),
        })
        .is_empty()
        && ctx.svg.borrow().as_ref().is_some_and(|surface| {
            dom::try_capture_pointer(&dom::Element::from(surface.clone()), id).is_ok()
        })
    {
        event.prevent_default();
        dom::focus_prevent_scroll(&handle);
        let (mut preview, mut inserted_sig, mut canvas_ui, mut last_ms) = (
            ctx.preview,
            ctx.inserted_midpoint,
            ctx.session.ui.canvas_ui,
            ctx.last_core_preview_ms,
        );
        canvas_ui.write().selected_point = point_index;
        inserted_sig.set(inserted);
        last_ms.set(0.0);
        if inserted {
            preview.set(Some(preview_points));
        }
        let cancel_ctx = ctx.clone();
        ctx.arbiter.on_cancel(move || {
            if let Some(canceled) = cancel_ctx.arbiter.take_canceled_outline_drag() {
                release_capture(&cancel_ctx.svg, canceled.pointer_id);
                clear_outline_preview_and_chrome(
                    &cancel_ctx.runtime,
                    &canceled,
                    cancel_ctx.preview,
                    cancel_ctx.guides,
                    cancel_ctx.inserted_midpoint,
                );
            }
        });
        let motion_ctx = ctx.clone();
        ctx.arbiter.on_pointer(move |pointer, released| {
            let sample = PointerSample::from_event(pointer);
            let Some(active) = motion_ctx
                .arbiter
                .outline_drag()
                .filter(|drag| drag.pointer_id == sample.pointer_id())
            else {
                return;
            };
            pointer.stop_propagation();
            if released {
                finish_outline_point(&motion_ctx, &sample, active);
            } else {
                move_outline_point(&motion_ctx, &sample);
            }
        });
    } else {
        ctx.arbiter.end(CanvasMode::DraggingOutlineHandle);
    }
}

fn move_outline_point(ctx: &PointOverlayCtx, pointer: &PointerSample) {
    let borrowed = ctx.svg.borrow();
    let element = borrowed
        .as_ref()
        .map(|surface| boardstudio_web_ui_shared::dom::Element::from(surface.clone()));
    let Some(at) = crate::coordinates(
        element.as_ref(),
        pointer.client_x(),
        pointer.client_y(),
        ctx.view.0,
        ctx.view.1,
        ctx.view.2,
        ctx.view.3,
    ) else {
        return;
    };
    let options = snap_options(&ctx.svg, ctx.view.2, &ctx.snap, pointer.alt_key());
    ctx.arbiter
        .sample_outline_drag(at, &ctx.snap.paths, &ctx.snap.origins, options);
    let Some(active) = ctx
        .arbiter
        .outline_drag()
        .filter(|drag| drag.pointer_id == pointer.pointer_id())
    else {
        return;
    };
    let (mut preview, mut guides, mut last_ms) =
        (ctx.preview, ctx.guides, ctx.last_core_preview_ms);
    preview.set(Some(active.preview_points.clone()));
    guides.set(active.snap.clone());
    let now = dom::now_ms();
    let throttle_ready = (now - *last_ms.peek()) >= 50.0 || now <= 0.0;
    let operation = (active.moved && throttle_ready)
        .then(|| {
            last_ms.set(now);
            let tx = active.transaction_id.clone();
            preview_outline_perimeter(
                &ctx.runtime,
                ctx.session.ui,
                &perimeter_action(
                    active.envelope.clone(),
                    active.target.clone(),
                    active.pending.clone(),
                    EditPhase::Preview,
                    tx.clone(),
                ),
                &tx,
            )
        })
        .flatten();
    if operation.is_some() {
        ctx.arbiter.note_outline_preview_submitted();
    }
    ctx.arbiter.handle(CanvasEvent::PointerMove {
        id: pointer.pointer_id(),
        client: client_point(pointer),
        operation,
    });
}

fn finish_outline_point(
    ctx: &PointOverlayCtx,
    pointer: &PointerSample,
    mut active: ActiveOutlineDrag,
) {
    let borrowed = ctx.svg.borrow();
    let element = borrowed
        .as_ref()
        .map(|surface| boardstudio_web_ui_shared::dom::Element::from(surface.clone()));
    if (active.moved || active.start_client != client_point(pointer))
        && let Some(at) = crate::coordinates(
            element.as_ref(),
            pointer.client_x(),
            pointer.client_y(),
            ctx.view.0,
            ctx.view.1,
            ctx.view.2,
            ctx.view.3,
        )
    {
        let options = snap_options(&ctx.svg, ctx.view.2, &ctx.snap, pointer.alt_key());
        ctx.arbiter
            .sample_outline_drag(at, &ctx.snap.paths, &ctx.snap.origins, options);
        if let Some(updated) = ctx.arbiter.outline_drag() {
            active = updated;
        }
    }
    let was_inserted = (ctx.inserted_midpoint)();
    ctx.arbiter.handle(CanvasEvent::PointerUp {
        id: pointer.pointer_id(),
        operation: None,
    });
    release_capture(&ctx.svg, pointer.pointer_id());
    let (mut preview, mut guides, mut inserted_sig) =
        (ctx.preview, ctx.guides, ctx.inserted_midpoint);
    preview.set(None);
    guides.set(None);
    inserted_sig.set(false);
    if active.moved || was_inserted {
        commit_outline_action(
            &ctx.runtime,
            ctx.session.ui,
            ctx.session.selected_context,
            ctx.session.workspace,
            perimeter_action(
                active.envelope,
                active.target,
                active.pending,
                EditPhase::Commit,
                active.transaction_id,
            ),
        );
    } else if active.preview_submitted {
        ctx.runtime.clear_preview(
            active.envelope.token,
            active.envelope.revision,
            &active.envelope.board_id,
            &active.transaction_id,
        );
    }
}

#[component]
pub fn OutlinePointCanvasOverlay(
    session: OutlineSession,
    geometry: super::OutlineGeometryData,
    runtime: OutlineRuntimeHandle,
    svg: Rc<RefCell<Option<SvgElement>>>,
    view_x: f64,
    view_y: f64,
    width: f64,
    height: f64,
    snap_settings: crate::objects::LayoutSnapSettings,
    pitch: Vec2,
    origins: Vec<crate::presentation::outline_snapping::Origin>,
) -> Element {
    let arbiter = use_context::<LayoutInteraction>();
    let _ = arbiter.version();
    let preview = use_signal(|| None::<Vec<Vec2>>);
    let guides = use_signal(|| None::<crate::presentation::outline_snapping::Snap>);
    let hovered_point = use_signal(|| None::<usize>);
    let hovered_edge = use_signal(|| None::<usize>);
    let inserted_midpoint = use_signal(|| false);
    let last_core_preview_ms = use_signal(|| 0.0_f64);
    let token = session.token;
    let revision = session.revision;
    let drop_board_id = session.board_id.clone();
    use_drop(move || {
        if let Some(active) = arbiter.outline_drag()
            && active.envelope.board_id == drop_board_id
            && active.envelope.token == token
            && active.envelope.revision == revision
        {
            arbiter.handle(CanvasEvent::PointerCancel(active.pointer_id));
        }
    });
    let Some(perimeter) = geometry
        .perimeter
        .as_ref()
        .filter(|_| (session.ui.editing_points)())
    else {
        return rsx! {};
    };
    if perimeter.canvas_points.len() < 3 {
        return rsx! {};
    }
    let canvas_ui = session.ui.canvas_ui;
    let saved_points = perimeter.points.clone();
    let canvas_points = perimeter.canvas_points.clone();
    let target = perimeter.target.clone();
    let anchor = perimeter.anchor;
    let enabled = session.enabled;
    let envelope = session.action_envelope();
    let grid = grid_step(pitch, snap_settings.snap_fraction).unwrap_or_default();
    let snap_inputs = PointSnapInputs {
        paths: geometry.snap_paths,
        origins: Rc::new(origins),
        grid,
        geometry_snap: snap_settings.geometry_snap,
    };

    let ctx = PointOverlayCtx {
        arbiter,
        runtime: runtime.0.clone(),
        session,
        svg: svg.clone(),
        snap: snap_inputs,
        view: (view_x, view_y, width, height),
        preview,
        guides,
        inserted_midpoint,
        last_core_preview_ms,
    };
    let active_drag_index = arbiter.outline_drag().map(|d| d.point_index);
    let rendered_points = preview().unwrap_or(canvas_points.clone());
    let screen_width = svg
        .borrow()
        .as_ref()
        .and_then(|surface| {
            dom::client_rect(&dom::Element::from(surface.clone())).map(|(_, _, w, _)| w)
        })
        .filter(|value| *value > 0.0)
        .unwrap_or(800.0);
    let px = (width / screen_width).max(0.01);
    let ui_px = px * crate::screen_scale::UI_SCALE;
    let handle_radius = ui_px * 4.2;
    let active_handle_radius = ui_px * 5.4;
    let hit_radius = ui_px * 10.5;
    let mid_radius = ui_px * 2.8;
    let mid_hover_radius = ui_px * 4.0;
    let mid_hit_radius = ui_px * 8.0;
    let rendered_count = rendered_points.len();
    let rendered_point_string = polygon_points(&rendered_points);
    rsx! {
        g { "aria-label": "Outline perimeter points",
            if let Some(snap) = guides().as_ref().filter(|snap| !snap.guides.is_empty()) {
                g { "aria-label": "Outline alignment guides",
                    for (index, guide) in snap.guides.iter().enumerate() {
                        line {
                            key: "guide-{index}-{guide.id}",
                            class: "pointer-events-none stroke-selected-foreground",
                            stroke_width: "{px * 1.0}",
                            stroke_dasharray: "{px * 4.0} {px * 3.0}",
                            x1: "{guide.from.x - guide.direction.x * width * 2.0}",
                            y1: "{guide.from.y - guide.direction.y * width * 2.0}",
                            x2: "{guide.from.x + guide.direction.x * width * 2.0}",
                            y2: "{guide.from.y + guide.direction.y * width * 2.0}",
                            "data-guide": "{guide.label}"
                        }
                        text {
                            class: "pointer-events-none fill-selected-foreground stroke-canvas [paint-order:stroke] font-medium",
                            font_size: "{ui_px * 10.5}px",
                            stroke_width: "{px * 2.5}",
                            transform: crate::workspace::upright_svg_text_transform(
                                snap.at.x - ui_px * 8.0,
                                snap.at.y - ui_px * (16.0 + index as f64 * 14.0),
                            ),
                            text_anchor: "end",
                            "{guide.label}"
                        }
                    }
                }
            }
            polygon {
                class: if active_drag_index.is_some() { "pointer-events-none fill-primary/10 stroke-none" } else { "pointer-events-none fill-primary/4 stroke-none" },
                points: "{rendered_point_string}",
            }
            for edge_index in 0..rendered_count {
                {
                    let next_index = (edge_index + 1) % rendered_count;
                    let a = rendered_points[edge_index];
                    let b = rendered_points[next_index];
                    let edge_len = (b.x - a.x).hypot(b.y - a.y);
                    let edge_hovered = hovered_edge() == Some(edge_index);
                    let show_midpoint = active_drag_index.is_none()
                        && enabled
                        && edge_len >= px * 26.0;
                    let mid = Vec2 {
                        x: (a.x + b.x) * 0.5,
                        y: (a.y + b.y) * 0.5,
                    };
                    let mut hover_edge_enter = hovered_edge;
                    let mut hover_edge_leave = hovered_edge;
                    let mid_ctx = ctx.clone();
                    let (mut mid_points, mut mid_canvas_points, mid_target, mid_envelope) = (
                        saved_points.clone(),
                        canvas_points.clone(),
                        target.clone(),
                        envelope.clone(),
                    );
                    rsx! {
                        g { key: "outline-edge-group-{edge_index}",
                            line {
                                class: if edge_hovered { "pointer-events-none stroke-primary" } else { "pointer-events-none stroke-primary/80" },
                                stroke_width: if edge_hovered { px * 2.1 } else { px * 1.4 },
                                stroke_dasharray: if edge_hovered { String::new() } else { format!("{} {}", px * 4.5, px * 2.5) },
                                x1: "{a.x}", y1: "{a.y}",
                                x2: "{b.x}", y2: "{b.y}",
                            }
                            if active_drag_index.is_none() {
                                line {
                                    class: "cursor-crosshair fill-none stroke-transparent [pointer-events:stroke]",
                                    stroke_width: "{px * 10.0}",
                                    x1: "{a.x}", y1: "{a.y}",
                                    x2: "{b.x}", y2: "{b.y}",
                                    onpointerenter: move |_| hover_edge_enter.set(Some(edge_index)),
                                    onpointerleave: move |_| {
                                        if *hover_edge_leave.peek() == Some(edge_index) {
                                            hover_edge_leave.set(None);
                                        }
                                    },
                                }
                            }
                            if show_midpoint {
                                {
                                    let r_vis = if edge_hovered { mid_hover_radius } else { mid_radius };
                                    let mut hover_mid_enter = hovered_edge;
                                    let mut hover_mid_leave = hovered_edge;
                                    rsx! {
                                        circle {
                                            class: if edge_hovered { "pointer-events-none fill-card stroke-primary opacity-100" } else { "pointer-events-none fill-card/90 stroke-primary/70 opacity-75" },
                                            stroke_width: "{px * 1.2}",
                                            cx: "{mid.x}", cy: "{mid.y}", r: "{r_vis}",
                                        }
                                        if edge_hovered || edge_len >= px * 34.0 {
                                            g {
                                                class: if edge_hovered { "pointer-events-none stroke-primary opacity-100" } else { "pointer-events-none stroke-primary/70 opacity-75" },
                                                stroke_width: "{px * 1.1}",
                                                line { x1: "{mid.x - px * 1.6}", y1: "{mid.y}", x2: "{mid.x + px * 1.6}", y2: "{mid.y}" }
                                                line { x1: "{mid.x}", y1: "{mid.y - px * 1.6}", x2: "{mid.x}", y2: "{mid.y + px * 1.6}" }
                                            }
                                        }
                                        circle {
                                            class: "cursor-copy fill-transparent stroke-none [pointer-events:all]",
                                            role: "button",
                                            tabindex: "-1",
                                            "aria-label": format!("Insert point after {}", edge_index + 1),
                                            cx: "{mid.x}", cy: "{mid.y}", r: "{mid_hit_radius}",
                                            onpointerenter: move |_| hover_mid_enter.set(Some(edge_index)),
                                            onpointerleave: move |_| {
                                                if *hover_mid_leave.peek() == Some(edge_index) {
                                                    hover_mid_leave.set(None);
                                                }
                                            },
                                            onpointerdown: move |event: PointerEvent| {
                                                if !enabled || mid_ctx.arbiter.current().is_some() || mid_canvas_points.len() < 3 {
                                                    return;
                                                }
                                                let next_idx = (edge_index + 1).min(mid_canvas_points.len());
                                                let saved_mid = anchor.map_or(mid, |a| a.local(mid));
                                                mid_points.insert(next_idx, saved_mid);
                                                mid_canvas_points.insert(next_idx, mid);
                                                start_outline_point_drag(
                                                    &mid_ctx,
                                                    &event,
                                                    OutlineHandleSeed {
                                                        point_index: next_idx,
                                                        points: mid_points.clone(),
                                                        preview_points: mid_canvas_points.clone(),
                                                        original_world: mid,
                                                        target: mid_target.clone(),
                                                        anchor,
                                                        envelope: mid_envelope.clone(),
                                                        transaction_id: format!(
                                                            "outline-drag-{}",
                                                            mid_ctx.runtime.operation().0
                                                        ),
                                                    },
                                                    true,
                                                );
                                            },
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            for (index, point) in rendered_points.iter().copied().enumerate() {
                {
                    let is_selected = canvas_ui.read().selected_point == index;
                    let is_hovered = hovered_point() == Some(index);
                    let is_dragging = active_drag_index == Some(index);
                    let is_active = is_selected || is_hovered || is_dragging;
                    let mut point_selected = canvas_ui;
                    let mut hover_enter = hovered_point;
                    let mut hover_leave = hovered_point;
                    let point_id = format!("outline-point-{index}");
                    let point_label = format!("Outline point {}", index + 1);
                    let down_ctx = ctx.clone();
                    let (down_points, down_canvas_points, down_target, down_envelope) = (
                        saved_points.clone(),
                        canvas_points.clone(),
                        target.clone(),
                        envelope.clone(),
                    );
                    let key_ctx = ctx.clone();
                    let (key_target, key_points) = (target.clone(), saved_points.clone());
                    let dbl_ctx = ctx.clone();
                    let (mut dbl_points, dbl_target) = (saved_points.clone(), target.clone());
                    let mut dbl_selected = canvas_ui;
                    let vis_r = if is_active { active_handle_radius } else { handle_radius };
                    rsx! {
                        g { key: "{point_id}-group",
                            if is_active {
                                circle {
                                    class: "pointer-events-none fill-primary/20 stroke-none",
                                    cx: "{point.x}", cy: "{point.y}", r: "{ui_px * 8.5}",
                                }
                            }
                            circle {
                                class: if is_selected || is_dragging { "pointer-events-none fill-primary stroke-card" } else { "pointer-events-none fill-card stroke-primary" },
                                stroke_width: "{px * 1.4}",
                                cx: "{point.x}", cy: "{point.y}", r: "{vis_r}",
                            }
                            circle {
                                class: if is_dragging { "cursor-grabbing fill-transparent stroke-none [pointer-events:all] focus-visible:outline-none" } else { "cursor-grab fill-transparent stroke-none [pointer-events:all] focus-visible:outline-none" },
                                role: "button",
                                tabindex: "0",
                                "aria-label": "{point_label}",
                                "aria-pressed": "{is_selected}",
                                cx: "{point.x}", cy: "{point.y}", r: "{hit_radius}",
                                onfocus: move |_| point_selected.write().selected_point = index,
                                onpointerenter: move |_| hover_enter.set(Some(index)),
                                onpointerleave: move |_| {
                                    if *hover_leave.peek() == Some(index) {
                                        hover_leave.set(None);
                                    }
                                },
                                onpointerdown: move |event: PointerEvent| {
                                    if !enabled { return; }
                                    start_outline_point_drag(
                                        &down_ctx,
                                        &event,
                                        OutlineHandleSeed {
                                            point_index: index,
                                            points: down_points.clone(),
                                            preview_points: down_canvas_points.clone(),
                                            original_world: down_canvas_points[index],
                                            target: down_target.clone(),
                                            anchor,
                                            envelope: down_envelope.clone(),
                                            transaction_id: format!(
                                                "outline-drag-{}",
                                                down_ctx.runtime.operation().0
                                            ),
                                        },
                                        false,
                                    );
                                },
                                ondoubleclick: move |event: MouseEvent| {
                                    if !enabled || dbl_ctx.arbiter.current().is_some() || dbl_points.len() <= 3 {
                                        return;
                                    }
                                    event.prevent_default();
                                    event.stop_propagation();
                                    dbl_points.remove(index);
                                    dbl_selected.write().selected_point = index.saturating_sub(1);
                                    dbl_ctx.session.dispatch(OutlineActionKind::EditPerimeter {
                                        target: dbl_target.clone(),
                                        points: dbl_points.clone(),
                                        phase: EditPhase::Commit,
                                        transaction_id: format!(
                                            "outline-delete-{}-{}",
                                            dbl_ctx.runtime.operation().0,
                                            index
                                        ),
                                    });
                                },
                                onkeydown: move |event: KeyboardEvent| {
                                    let pressed = event.key();
                                    if pressed == Key::Escape && key_ctx.arbiter.outline_drag().is_some() {
                                        event.prevent_default(); event.stop_propagation();
                                        key_ctx.arbiter.handle(CanvasEvent::KeyDown {
                                            key: CanvasKey::Escape, layout: true, canvas: true, typing: false, prevented: false,
                                        });
                                        return;
                                    }
                                    if pressed == Key::Escape {
                                        event.prevent_default(); event.stop_propagation();
                                        if key_ctx.session.selected_context.read().as_ref().is_some_and(|sel| {
                                            sel.scope == key_ctx.session.scope
                                                && matches!(&sel.context, crate::objects::TreeContext::Outline { board_id } if board_id == &key_ctx.session.board_id)
                                        }) {
                                            let mut editing_points = key_ctx.session.ui.editing_points;
                                            editing_points.set(false);
                                        }
                                        return;
                                    }
                                    if key_ctx.arbiter.current().is_some() || !enabled { return; }
                                    let mut points = key_points.clone();
                                    let shift = event.modifiers().shift();
                                    let step_x = grid.x.max(0.1) * if shift { 10.0 } else { 1.0 };
                                    let step_y = grid.y.max(0.1) * if shift { 10.0 } else { 1.0 };
                                    let world = anchor.map_or(point, |a| a.world(key_points[index]));
                                    let (dx, dy) = match &pressed {
                                        Key::ArrowLeft => (-step_x, 0.0), Key::ArrowRight => (step_x, 0.0),
                                        Key::ArrowUp => (0.0, step_y), Key::ArrowDown => (0.0, -step_y),
                                        _ if pressed == Key::Delete || pressed == Key::Backspace => {
                                            event.prevent_default(); event.stop_propagation();
                                            if points.len() <= 3 { return; }
                                            points.remove(index); point_selected.write().selected_point = index.saturating_sub(1);
                                            key_ctx.session.dispatch(OutlineActionKind::EditPerimeter {
                                                target: key_target.clone(), points, phase: EditPhase::Commit,
                                                transaction_id: format!("outline-delete-{}-{}", key_ctx.runtime.operation().0, index),
                                            });
                                            return;
                                        }
                                        _ => return,
                                    };
                                    event.prevent_default(); event.stop_propagation();
                                    let next = Vec2 { x: world.x + dx, y: world.y + dy };
                                    points[index] = anchor.map_or(next, |a| a.local(next));
                                    key_ctx.session.dispatch(OutlineActionKind::EditPerimeter {
                                        target: key_target.clone(), points, phase: EditPhase::Commit,
                                        transaction_id: format!("outline-nudge-{}-{}", key_ctx.runtime.operation().0, index),
                                    });
                                }
                            }
                            if is_active {
                                text {
                                    class: "pointer-events-none fill-foreground stroke-canvas [paint-order:stroke] font-medium tabular-nums",
                                    font_size: "{ui_px * 10.5}px",
                                    stroke_width: "{px * 2.5}",
                                    transform: crate::workspace::upright_svg_text_transform(
                                        point.x + ui_px * 8.0,
                                        point.y + ui_px * 8.0,
                                    ),
                                    "aria-hidden": "true",
                                    if is_dragging {
                                        "#{index + 1} ({point.x:.2}, {point.y:.2})"
                                    } else {
                                        "#{index + 1}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn OutlineDraftCanvasOverlay(
    session: OutlineSession,
    snap_paths: Vec<Vec<Vec2>>,
    runtime: OutlineRuntimeHandle,
    svg: Rc<RefCell<Option<SvgElement>>>,
    view_x: f64,
    view_y: f64,
    width: f64,
    height: f64,
    snap_settings: crate::objects::LayoutSnapSettings,
    pitch: Vec2,
    origins: Vec<crate::presentation::outline_snapping::Origin>,
) -> Element {
    let arbiter = use_context::<LayoutInteraction>();
    let Some(tool) = (session.ui.drawing_operation)() else {
        return rsx! {};
    };
    let minimum_points = if tool == OutlineDrawTool::Connect {
        2
    } else {
        3
    };
    let mut drawing_operation = session.ui.drawing_operation;
    let mut canvas_ui = session.ui.canvas_ui;
    let paths = snap_paths;
    let origins = Rc::new(origins);
    let grid = grid_step(pitch, snap_settings.snap_fraction).unwrap_or_default();
    let geometry_snap = snap_settings.geometry_snap;
    let draft = canvas_ui.read().drawing_points.clone();
    let point_string = polygon_points(&draft);
    let runtime = runtime.0.clone();
    let enabled = session.enabled;
    let board_id = session.board_id.clone();
    let revision = session.revision;
    let finish_session = session;
    let finish = {
        let mut canvas_ui = canvas_ui;
        let runtime = runtime.clone();
        move || {
            let draft = canvas_ui.read().drawing_points.clone();
            if draft.len() < minimum_points
                || matches!(tool, OutlineDrawTool::Polygon(_))
                    && polygon_signed_area(&draft).abs() < 1e-6
            {
                return;
            }
            match tool {
                OutlineDrawTool::Polygon(operation) => {
                    let feature = OutlineFeature::Polygon {
                        id: format!(
                            "outline-manual-{board_id}-{}-{}",
                            revision,
                            runtime.operation().0
                        ),
                        points: draft,
                        anchor_part_id: None,
                        operation,
                    };
                    finish_session.dispatch(OutlineActionKind::AddFeature {
                        context: finish_session.selection_context.clone(),
                        feature,
                    });
                }
                OutlineDrawTool::Connect => {
                    finish_session.dispatch(OutlineActionKind::AddConnection { points: draft });
                }
            }
            canvas_ui.write().drawing_points.clear();
            drawing_operation.set(None);
        }
    };
    rsx! {
        g { class: "[&_rect]:cursor-crosshair [&_rect]:[pointer-events:all] [&_rect:focus-visible]:outline-none [&_rect:focus-visible]:stroke-primary [&_rect:focus-visible]:stroke-[0.4]", "aria-label": match tool { OutlineDrawTool::Polygon(Operation::Add) => "Draw addition", OutlineDrawTool::Polygon(Operation::Subtract) => "Draw cutout", OutlineDrawTool::Connect => "Connect points" },
            rect {
                transform: "scale(1,-1)",
                x: "{view_x}", y: "{view_y}", width: "{width}", height: "{height}",
                fill: "transparent", tabindex: "0", role: "application",
                "aria-label": "Outline drawing canvas. Click to add points. Enter finishes; Escape cancels.",
                onpointerdown: move |event: PointerEvent| {
                    let pointer = PointerSample::from_event(&event);
                    if !enabled || pointer.button() != 0 || arbiter.current().is_some() { return; }
                    let borrowed = svg.borrow();
                    let element = borrowed.as_ref().map(|surface| {
                        dom::Element::from(surface.clone())
                    });
                    let Some(at) = crate::coordinates(
                        element.as_ref(),
                        pointer.client_x(),
                        pointer.client_y(),
                        view_x,
                        view_y,
                        width,
                        height,
                    ) else { return; };
                    let path_points = canvas_ui.read().drawing_points.clone();
                    let context = crate::presentation::outline_snapping::Context { anchor: path_points.last().copied(), previous: path_points.iter().rev().nth(1).copied(), exclude: None, neighbor: None };
                    let px = svg.borrow().as_ref().and_then(|surface| dom::client_rect(&dom::Element::from(surface.clone())).map(|(_, _, w, _)| w)).unwrap_or(1.0).max(1.0);
                    let tolerance = width / px * 7.0;
                    let mut snapped = crate::presentation::outline_snapping::snap_outline_point(at, context, &paths, crate::presentation::outline_snapping::Options { grid, tolerance, enabled: geometry_snap, free: pointer.alt_key() }, None);
                    if !pointer.alt_key() && geometry_snap && snapped.guides.is_empty()
                        && let Some((at, _)) = crate::presentation::outline_snapping::snap_origin(at, &origins, tolerance)
                    {
                        snapped.at = at;
                    }
                    if !path_points.iter().any(|point| (point.x-snapped.at.x).abs() < 1e-7 && (point.y-snapped.at.y).abs() < 1e-7) {
                        canvas_ui.write().drawing_points.push(snapped.at);
                    }
                    event.prevent_default();
                    if let Some(target) = dom::event_target(&event) {
                        dom::focus_prevent_scroll(&target);
                    }
                },
                onkeydown: {
                    let mut finish = finish.clone();
                    let mut canvas_ui = canvas_ui;
                    let mut drawing_operation = drawing_operation;
                    move |event: KeyboardEvent| {
                        match event.key() {
                            Key::Enter => { event.prevent_default(); event.stop_propagation(); finish(); },
                            Key::Escape => { event.prevent_default(); event.stop_propagation(); canvas_ui.write().drawing_points.clear(); drawing_operation.set(None); },
                            Key::Backspace | Key::Delete => { event.prevent_default(); event.stop_propagation(); canvas_ui.write().drawing_points.pop(); },
                            _ => {}
                        }
                    }
                },
            }
            if !draft.is_empty() {
                polyline { class: "pointer-events-none fill-none stroke-primary stroke-[0.65] [stroke-dasharray:1.5_1]", points: "{point_string}" }
                for (index, point) in draft.iter().enumerate() {
                    circle { key: "outline-draft-point-{index}", class: "pointer-events-none fill-primary stroke-card stroke-[0.35]", cx: "{point.x}", cy: "{point.y}", r: "1.5" }
                }
            }
        }
    }
}

#[component]
pub(super) fn OutlineDimension(
    label: &'static str,
    value: f64,
    minimum: f64,
    editable: bool,
    on_commit: EventHandler<f64>,
    #[props(into, optional)] description: Option<String>,
) -> Element {
    rsx! {
        NumericField {
            label: label.to_owned(),
            value,
            min: minimum,
            unit: "mm",
            step: 0.1,
            disabled_reason: (!editable).then(|| "Editing is unavailable".to_owned()),
            description,
            on_commit,
        }
    }
}

#[component]
pub(super) fn OutlineCoordinate(
    label: String,
    value: f64,
    editable: bool,
    on_commit: EventHandler<f64>,
) -> Element {
    rsx! {
        NumericField {
            label,
            value,
            unit: "mm",
            step: 0.1,
            disabled_reason: (!editable).then(|| "Editing is unavailable".to_owned()),
            on_commit,
        }
    }
}
