use super::super::layout_rail_chrome::compute_handle_rail_placement;
use super::super::layout_toolbar::{GestureSnapInputs, LayoutSnapSettings};
use super::interaction::{
    RailView, abandon_rail_drag, focus_rail_front, handle_token_keydown, start_rail_drag,
};
use super::tokens::{glyph, matrix_tokens, part_tokens};
use super::types::{
    LayoutTransformRuntime, LayoutTransformTool as T, RailDeleteAction, RailPlacement,
    RailShelfState, RailTarget, StagePlane, SurfaceRef, Token, context_column, rail_value_below,
};
use crate::canvas_interaction::{CanvasMode, LayoutInteraction};
use crate::outline_snapping::Origin;
use boardstudio_model::model::{MatrixSplayAffect, Vec2};
use boardstudio_web_runtime::platform;
use boardstudio_web_ui_model::state::{FieldPreview, FieldPreviewSourceSlot};
use boardstudio_web_ui_model::transform_feedback::FeedbackState;
use boardstudio_web_ui_shared::dom;
use dioxus::prelude::*;
use std::rc::Rc;

#[component]
pub fn LayoutRailOverlay(
    runtime: LayoutTransformRuntime,
    surface: SurfaceRef,
    target: RailTarget,
    tools: Vec<T>,
    snap_settings: LayoutSnapSettings,
    #[props(into)] snap_origins: Rc<Vec<Origin>>,
    splay_affect: Signal<MatrixSplayAffect>,
    #[props(default)] surface_size: Option<Signal<(f64, f64)>>,
    view_x: f64,
    view_y: f64,
    width: f64,
    height: f64,
    #[props(default)] stage_size: Option<(f64, f64)>,
    #[props(default)] stage_anchor: Option<(f64, f64)>,
    #[props(default)] dock_clearance: f64,
    #[props(default)] stage_plane: Option<StagePlane>,
    #[props(default)] anchor_button: Option<Element>,
    #[props(default)] active_tool: Option<T>,
    #[props(default)] anchor_points_2d: Option<Vec<Vec2>>,
    #[props(default)] anchor_bounds_2d: Option<(f64, f64, f64, f64)>,
    #[props(default)] delete_action: Option<RailDeleteAction>,
) -> Element {
    let _ = surface_size.map(|s| s());
    let store_opt = boardstudio_web_ui_model::try_use_app_store();
    let runtime = runtime.0;
    let interaction = use_context::<LayoutInteraction>();
    let _ = interaction.version();
    let control = interaction.control_down();
    let mut shelf = use_signal(|| RailShelfState::Closed);
    let mut front_tool = use_signal(|| None::<T>);
    let pending_promote = use_hook(|| Rc::new(std::cell::Cell::new(None::<T>)));
    let frozen_placement = use_hook(|| Rc::new(std::cell::Cell::new(None::<RailPlacement>)));
    let (feedback, toast_gen) = (use_signal(FeedbackState::default), use_signal(|| 0_u64));
    let accepted = runtime.model().accepted;
    let (snap_fraction, geometry_snap) = (snap_settings.snap_fraction, snap_settings.geometry_snap);
    let (mode, snap) = match &target {
        RailTarget::Matrix { matrix, .. } => (
            CanvasMode::DraggingMatrixRail,
            GestureSnapInputs {
                pitch: matrix.pitch,
                snap_fraction,
                geometry_snap,
                gap: None,
            },
        ),
        RailTarget::Part { snap, .. } => (CanvasMode::DraggingPartRail, *snap),
    };
    let preview_source =
        try_use_context::<FieldPreviewSourceSlot>().and_then(|slot| slot.current());
    // Narrow 2D camera tracking: compute the live camera view rect here so both
    // the 2D drag math (`rv.view`) and the 2D screen anchor follow pan/zoom
    // without re-rendering the workspace body.
    let live_view = if stage_plane.is_none()
        && let (Some(bounds), Some(store)) = (anchor_bounds_2d, store_opt.as_ref())
    {
        let camera = store.camera.read();
        boardstudio_web_ui_shared::canvas_surface::camera_view_rect(bounds, &camera)
    } else {
        (view_x, view_y, width, height)
    };
    let rv = RailView {
        runtime: runtime.clone(),
        surface,
        interaction,
        target: target.clone(),
        feedback,
        toast_gen,
        view: live_view,
        snap,
        origins: snap_origins,
        preview: try_use_context::<FieldPreview>(),
        preview_source,
        affect: splay_affect(),
        stage_plane,
        front_tool,
        shelf,
        pending_promote,
        frozen_placement: frozen_placement.clone(),
    };
    let frozen_for_drop = frozen_placement.clone();
    use_drop(move || abandon_rail_drag(interaction, mode, frozen_for_drop));
    let ctx_key = match &target {
        RailTarget::Matrix { context, .. } => format!("{context:?}"),
        RailTarget::Part { part_id, .. } => format!("part:{part_id}"),
    };
    let frozen_for_reset = frozen_placement.clone();
    use_effect(use_reactive((&ctx_key, &tools), move |_| {
        abandon_rail_drag(interaction, mode, frozen_for_reset.clone());
        if *shelf.peek() != RailShelfState::Closed {
            shelf.set(RailShelfState::Closed);
        }
        if front_tool.peek().is_some() {
            front_tool.set(None);
        }
    }));
    let Some(accepted) = accepted else {
        return rsx! {};
    };
    let (mut tokens, origin_pt) = match &target {
        RailTarget::Matrix {
            matrix,
            projection,
            context,
        } => {
            let col = context_column(context);
            let orig = tools
                .iter()
                .any(|t| matches!(t, T::Splay | T::Origin))
                .then(|| {
                    projection
                        .columns
                        .iter()
                        .find(|b| Some(b.column) == col)
                        .map(|b| b.splay_origin)
                })
                .flatten();
            (
                matrix_tokens(&tools, matrix, projection, context, &rv.affect, control),
                orig,
            )
        }
        RailTarget::Part { part_id, .. } => {
            let (t, _, _) = part_tokens(&tools, part_id, &accepted);
            (t, None)
        }
    };
    if let Some(prop_size) = stage_size {
        if origin_pt.is_some() && tools.contains(&T::Origin) {
            tokens.push(Token(
                T::Origin,
                "Drag to move splay origin",
                String::new(),
                0.0,
                false,
            ));
        }
        // Promote the locally chosen or active tool to the front (`.rail-front`).
        if let Some(promoted_tool) = front_tool().or(active_tool)
            && let Some(pos) = tokens.iter().position(|t| t.0 == promoted_tool)
            && pos > 0
        {
            let promoted = tokens.remove(pos);
            tokens.insert(0, promoted);
        }
        let live_anchor_2d = if stage_plane.is_none()
            && let Some(points) = anchor_points_2d.as_ref()
        {
            let mut projected = points.iter().filter_map(|pt| {
                boardstudio_web_ui_model::svg_coordinates::project_2d_world_point(
                    *pt, live_view, prop_size,
                )
            });
            projected.next().map(|(x, y)| {
                let (left, right, top) = projected.fold((x, x, y), |(l, r, t), (x, y)| {
                    (l.min(x), r.max(x), t.min(y))
                });
                ((left + right) / 2.0, top)
            })
        } else {
            None
        };
        return projected_handle_rail(
            &rv,
            tokens,
            control,
            (live_anchor_2d.or(stage_anchor), prop_size, dock_clearance),
            (anchor_button, delete_action),
            shelf,
        );
    }
    rsx! {}
}

fn projected_handle_rail(
    view: &RailView,
    tokens: Vec<Token>,
    control: bool,
    (anchor, stage_size, dock_clearance): (Option<(f64, f64)>, (f64, f64), f64),
    (anchor_button, delete_action): (Option<Element>, Option<RailDeleteAction>),
    mut shelf: Signal<RailShelfState>,
) -> Element {
    let interaction = view.interaction;
    let target_px = if dom::match_media("(pointer: coarse)") {
        44.0
    } else {
        28.0
    };
    let has_shelf = tokens.len() > 1;
    let has_preceding = !tokens.is_empty() || anchor_button.is_some() || has_shelf;
    let front_width = tokens.first().map_or(0.0, |token| {
        (token.0.label().len() as f64 * 6.5 + 36.0).max(target_px + 28.0)
    });
    let extra_base_items = usize::from(anchor_button.is_some())
        + usize::from(has_shelf)
        + usize::from(delete_action.is_some());
    let sep_width = if delete_action.is_some() && has_preceding {
        9.0
    } else {
        0.0
    };
    let base_width = (10.0 + front_width + (target_px + 4.0) * extra_base_items as f64 + sep_width)
        .max(target_px + 10.0);
    let shelf_width = if has_shelf {
        (tokens.len() - 1) as f64 * (target_px + 4.0) + 10.0
    } else {
        0.0
    };
    let is_dragging = interaction.rail_drag().is_some();
    let computed_placement = compute_handle_rail_placement(
        anchor,
        stage_size,
        dock_clearance,
        (base_width, target_px + 8.0),
        shelf_width,
    );
    // Keep the rail anchored in place while actively dragging (matches OpenDesign placeRail).
    // Pure render: the drag start captures the freeze and the drag end clears it.
    let placement = if is_dragging {
        view.frozen_placement.get().or(computed_placement)
    } else {
        computed_placement
    };
    let offscreen = placement.is_none();
    let (x, y, opens_left, room) = placement.unwrap_or_default();
    let value_below = rail_value_below(y);
    let expanded = has_shelf && shelf() != RailShelfState::Closed && !is_dragging;
    let class = if opens_left {
        "handle-rail opens-left"
    } else {
        "handle-rail"
    };
    let mut buttons: Vec<Element> = tokens
        .into_iter()
        .enumerate()
        .map(|(idx, token)| projected_rail_token(view, token, control, idx == 0, placement))
        .collect();
    let primary = (!buttons.is_empty()).then(|| buttons.remove(0));
    let state = (view.feedback)();
    rsx! {
        div {
            id: "handleRail",
            class,
            "data-offscreen": offscreen.then_some("true"),
            "data-value-below": value_below.then_some("true"),
            "data-dragging": is_dragging.then_some("true"),
            hidden: offscreen,
            inert: (offscreen).then_some(""),
            style: "left:{x}px;top:{y}px;--rail-room:{room}px",
            onpointerdown: move |event: PointerEvent| event.stop_propagation(),
            onpointermove: move |event: PointerEvent| { interaction.route_pointer(&event, false); },
            onpointerup: move |event: PointerEvent| { interaction.route_pointer(&event, true); },
            onpointercancel: move |event: PointerEvent| interaction.cancel(event.pointer_id()),
            onlostpointercapture: move |event: PointerEvent| interaction.cancel(event.pointer_id()),
            onpointerleave: move |_| {
                if shelf() == RailShelfState::Hover {
                    shelf.set(RailShelfState::Closed);
                }
            },
            div { class: "rail-card",
                div { class: "rail-base",
                    {primary}
                    {anchor_button}
                    if has_shelf {
                        button {
                            r#type: "button",
                            class: "rail-stack",
                            aria_label: "More transform handles",
                            aria_controls: "handleRailShelf",
                            aria_expanded: expanded,
                            title: "More transform handles",
                            onpointerenter: move |_| {
                                if !dom::match_media("(pointer: coarse)")
                                    && shelf() == RailShelfState::Closed
                                {
                                    shelf.set(RailShelfState::Hover);
                                }
                            },
                            onclick: move |_| {
                                let next = if shelf() == RailShelfState::Pinned {
                                    RailShelfState::Closed
                                } else {
                                    RailShelfState::Pinned
                                };
                                shelf.set(next);
                            },
                            onkeydown: move |event: KeyboardEvent| {
                                let forward = if opens_left { Key::ArrowLeft } else { Key::ArrowRight };
                                if event.key() == forward || event.key() == Key::ArrowDown {
                                    event.prevent_default();
                                    shelf.set(RailShelfState::Pinned);
                                    spawn(async move {
                                        platform::sleep(0).await;
                                        if let Some(el) = dom::query("#handleRailShelf button") {
                                            dom::focus(&el);
                                        }
                                    });
                                }
                            },
                            boardstudio_web_ui_shared::ui::icons::ChevronRight {}
                        }
                    }
                    if let Some(delete) = delete_action {
                        if has_preceding {
                            span {
                                class: "mx-0.5 h-3 w-px flex-none bg-[var(--toolbar-border)]",
                                "aria-hidden": "true",
                            }
                        }
                        button {
                            r#type: "button",
                            class: "rail-btn rail-delete",
                            "data-rail-delete": "true",
                            aria_label: delete.label,
                            title: "{delete.label} (Delete / Backspace)",
                            disabled: !delete.enabled,
                            onpointerdown: move |event: PointerEvent| event.stop_propagation(),
                            onclick: move |_| delete.on_delete.call(()),
                            boardstudio_web_ui_shared::ui::icons::Trash2 {}
                        }
                    }
                }
                if has_shelf {
                    div {
                        id: "handleRailShelf",
                        class: "rail-shelf",
                        "data-open": expanded,
                        hidden: !expanded,
                        inert: (!expanded).then_some(""),
                        div { class: "rail-options", for button in buttons { {button} } }
                    }
                }
            }
            if let Some(popup) = state.popup {
                output { class: "rail-value", "{popup.name} {popup.value}" }
            }
        }
        if let Some(toast) = state.toast {
            div { class: "layout-stage-toast", role: "status", "{toast.text()} · 1 Undo step" }
        }
    }
}

fn projected_rail_token(
    view: &RailView,
    token: Token,
    control: bool,
    is_front: bool,
    freeze: Option<RailPlacement>,
) -> Element {
    let Token(tool, label, value, angle, disabled) = token;
    let quick = control && matches!(tool, T::Stagger | T::Offset);
    let active = view
        .interaction
        .rail_drag()
        .is_some_and(|drag| drag.tool_label == tool.label());
    let (drag, nudge, hover, leave, focus, blur) = (
        view.clone(),
        view.clone(),
        view.clone(),
        view.clone(),
        view.clone(),
        view.clone(),
    );
    let mut front_sig = view.front_tool;
    let mut shelf_sig = view.shelf;
    let hover_value = value.clone();
    let btn_class = if is_front {
        "rail-btn rail-front"
    } else {
        "rail-btn"
    };
    rsx! {
        button {
            key: "{tool.label()}",
            r#type: "button",
            class: btn_class,
            "data-transform-handle": "true",
            "data-rail-drag": (!disabled).then_some("true"),
            "data-grabbed": active.then_some("true"),
            aria_label: label,
            aria_pressed: active,
            disabled,
            title: "{label} · {value}",
            onclick: move |_| {
                if !is_front {
                    front_sig.set(Some(tool));
                    shelf_sig.set(RailShelfState::Closed);
                    focus_rail_front();
                }
            },
            onpointerdown: move |event: PointerEvent| {
                if let RailTarget::Part { on_focus_half, .. } = &drag.target { on_focus_half.call(()); }
                drag.pending_promote.set((!is_front).then_some(tool));
                start_rail_drag(&drag, &event, tool, freeze);
            },
            onkeydown: move |event: KeyboardEvent| handle_token_keydown(&nudge, tool, &event),
            onpointerenter: move |_| hover.choose_token(tool, tool.label(), &hover_value),
            onpointerleave: move |_| leave.blur_token(),
            onfocus: move |_| focus.choose_token(tool, tool.label(), &value),
            onblur: move |_| blur.blur_token(),
            if tool == T::Origin { span { "aria-hidden": "true", "⊙" } }
            else {
                svg { view_box: "-8 -8 16 16", "aria-hidden": "true",
                    {glyph(tool, quick, angle, "currentColor")}
                }
            }
            if is_front {
                span { "{tool.label()}" }
            }
        }
    }
}
