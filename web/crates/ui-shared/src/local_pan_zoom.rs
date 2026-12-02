//! A self-contained pan/zoom `<svg>` for previews that own no workspace camera
//! (Parts footprint and module previews): drag or middle-drag to pan, wheel to
//! zoom at the cursor, and Zoom −/+/Reset controls. Math is pure and unit-tested.
use crate::dom::{self, SvgElement};
use crate::layout_camera::{MAX_ZOOM, MIN_ZOOM, step_zoom};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

type Rect = (f64, f64, f64, f64);

/// Zoom plus the view-box shift (in view-box units) from the base framing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalCamera {
    pub zoom: f64,
    pub offset: (f64, f64),
}

impl Default for LocalCamera {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            offset: (0.0, 0.0),
        }
    }
}

/// The view box shown for `camera` over the `base` framing.
#[must_use]
pub fn view_of(base: Rect, camera: LocalCamera) -> Rect {
    let (x, y, w, h) = base;
    let (vw, vh) = (w / camera.zoom, h / camera.zoom);
    (
        x + (w - vw) / 2.0 + camera.offset.0,
        y + (h - vh) / 2.0 + camera.offset.1,
        vw,
        vh,
    )
}

/// Pixels per view-box unit under `xMidYMid meet`.
fn fit_scale(client: Rect, view: Rect) -> Option<f64> {
    let scale = (client.2 / view.2).min(client.3 / view.3);
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

/// The camera after dragging `delta_px` from `start`, so content follows the pointer.
#[must_use]
pub fn panned(base: Rect, start: LocalCamera, client: Rect, delta_px: (f64, f64)) -> LocalCamera {
    let Some(scale) = fit_scale(client, view_of(base, start)) else {
        return start;
    };
    LocalCamera {
        offset: (
            start.offset.0 - delta_px.0 / scale,
            start.offset.1 - delta_px.1 / scale,
        ),
        ..start
    }
}

/// The camera at `zoom`, keeping the view-box point under `pointer_px` fixed.
#[must_use]
pub fn zoomed_at(
    base: Rect,
    from: LocalCamera,
    client: Rect,
    pointer_px: (f64, f64),
    zoom: f64,
) -> LocalCamera {
    let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    let view = view_of(base, from);
    let Some(scale) = fit_scale(client, view) else {
        return LocalCamera { zoom, ..from };
    };
    let content_left = client.0 + (client.2 - view.2 * scale) / 2.0;
    let content_top = client.1 + (client.3 - view.3 * scale) / 2.0;
    let anchor = (
        view.0 + (pointer_px.0 - content_left) / scale,
        view.1 + (pointer_px.1 - content_top) / scale,
    );
    let target = LocalCamera {
        zoom,
        offset: (0.0, 0.0),
    };
    let unshifted = view_of(base, target);
    let Some(next_scale) = fit_scale(client, unshifted) else {
        return target;
    };
    let next_left = client.0 + (client.2 - unshifted.2 * next_scale) / 2.0;
    let next_top = client.1 + (client.3 - unshifted.3 * next_scale) / 2.0;
    LocalCamera {
        zoom,
        offset: (
            anchor.0 - (pointer_px.0 - next_left) / next_scale - unshifted.0,
            anchor.1 - (pointer_px.1 - next_top) / next_scale - unshifted.1,
        ),
    }
}

fn parse_view_box(view_box: &str) -> Option<Rect> {
    let mut values = view_box
        .split_whitespace()
        .map(|part| part.parse::<f64>().ok().filter(|value| value.is_finite()));
    let rect = (
        values.next()??,
        values.next()??,
        values.next()??,
        values.next()??,
    );
    (values.next().is_none() && rect.2 > 0.0 && rect.3 > 0.0).then_some(rect)
}

#[derive(Clone, Copy)]
struct Drag {
    pointer_id: i32,
    origin: (f64, f64),
    start: LocalCamera,
}

/// An `<svg>` whose camera is local to the preview. The camera resets whenever
/// `view_box` (the content's base framing) changes.
#[component]
pub fn PanZoomSvg(
    view_box: String,
    class: String,
    #[props(default)] style: String,
    aria_label: String,
    children: Element,
) -> Element {
    let svg: Rc<RefCell<Option<SvgElement>>> = use_hook(|| Rc::new(RefCell::new(None)));
    let drag = use_hook(|| Rc::new(RefCell::new(None::<Drag>)));
    let mut state = use_signal(|| (String::new(), LocalCamera::default()));
    let mut dragging = use_signal(|| false);
    let Some(base) = parse_view_box(&view_box) else {
        return rsx! {
            svg { class: "{class}", style: "{style}", view_box: "{view_box}", preserve_aspect_ratio: "xMidYMid meet", role: "img", "aria-label": "{aria_label}", {children} }
        };
    };
    let camera = camera_for(&state.read(), &view_box);
    let (vx, vy, vw, vh) = view_of(base, camera);
    let client = {
        let svg = svg.clone();
        move || {
            svg.borrow()
                .as_ref()
                .and_then(|element| dom::client_rect(&dom::Element::from(element.clone())))
        }
    };
    let key = view_box.clone();
    let cursor = if dragging() { "grabbing" } else { "grab" };
    let controls = [("Zoom out", "−", -1.0), ("Zoom in", "+", 1.0)];
    rsx! {
        svg {
            class: "{class}",
            style: "{style}; cursor: {cursor}",
            view_box: "{vx} {vy} {vw} {vh}",
            preserve_aspect_ratio: "xMidYMid meet",
            role: "img",
            tabindex: "0",
            "aria-label": "{aria_label}",
            onmounted: {
                let svg = svg.clone();
                move |event: MountedEvent| {
                    *svg.borrow_mut() = dom::mounted_svg_element(&event.data());
                }
            },
            onauxclick: |event: PointerEvent| event.prevent_default(),
            onpointerdown: {
                let (svg, drag, key) = (svg.clone(), drag.clone(), key.clone());
                move |event: PointerEvent| {
                    use dioxus::html::input_data::MouseButton;
                    if !matches!(
                        event.trigger_button(),
                        Some(MouseButton::Primary | MouseButton::Auxiliary)
                    ) {
                        return;
                    }
                    let id = event.pointer_id();
                    let captured = svg.borrow().as_ref().is_some_and(|element| {
                        dom::try_capture_pointer(&dom::Element::from(element.clone()), id).is_ok()
                    });
                    if !captured {
                        return;
                    }
                    event.prevent_default();
                    let point = event.client_coordinates();
                    let start = camera_for(&state.peek(), &key);
                    *drag.borrow_mut() = Some(Drag {
                        pointer_id: id,
                        origin: (point.x, point.y),
                        start,
                    });
                    dragging.set(true);
                }
            },
            onpointermove: {
                let (drag, client, key) = (drag.clone(), client.clone(), key.clone());
                move |event: PointerEvent| {
                    let Some(active) = *drag.borrow() else { return };
                    if active.pointer_id != event.pointer_id() {
                        return;
                    }
                    let (Some(rect), point) = (client(), event.client_coordinates()) else {
                        return;
                    };
                    let next = panned(
                        base,
                        active.start,
                        rect,
                        (point.x - active.origin.0, point.y - active.origin.1),
                    );
                    state.set((key.clone(), next));
                }
            },
            onpointerup: {
                let (svg, drag) = (svg.clone(), drag.clone());
                move |event: PointerEvent| end_drag(&svg, &drag, &mut dragging, event.pointer_id())
            },
            onpointercancel: {
                let (svg, drag) = (svg.clone(), drag.clone());
                move |event: PointerEvent| end_drag(&svg, &drag, &mut dragging, event.pointer_id())
            },
            onlostpointercapture: {
                let (svg, drag) = (svg.clone(), drag.clone());
                move |event: PointerEvent| end_drag(&svg, &drag, &mut dragging, event.pointer_id())
            },
            onwheel: {
                let (client, key) = (client.clone(), key.clone());
                move |event: WheelEvent| {
                    event.prevent_default();
                    let delta_y = match event.delta() {
                        dioxus::html::geometry::WheelDelta::Pixels(delta) => delta.y,
                        dioxus::html::geometry::WheelDelta::Lines(delta) => delta.y,
                        dioxus::html::geometry::WheelDelta::Pages(delta) => delta.y,
                    };
                    let Some(rect) = client() else { return };
                    let point = event.client_coordinates();
                    let from = camera_for(&state.peek(), &key);
                    let next = zoomed_at(
                        base,
                        from,
                        rect,
                        (point.x, point.y),
                        step_zoom(from.zoom, -delta_y.signum()),
                    );
                    state.set((key.clone(), next));
                }
            },
            {children}
        }
        div { class: "absolute bottom-3 right-3 z-10 flex items-center gap-1 rounded-lg border border-border bg-card/90 p-1 shadow-sm", role: "group", aria_label: "Preview view controls",
            for (label, glyph, direction) in controls {
                button {
                    key: "{label}",
                    class: "dock-ctrl",
                    r#type: "button",
                    aria_label: "{label}",
                    title: "{label}",
                    onkeydown: crate::keyboard::stop_space_pan,
                    onclick: {
                        let (client, key) = (client.clone(), key.clone());
                        move |_| {
                            let from = camera_for(&state.peek(), &key);
                            let zoom = step_zoom(from.zoom, direction);
                            let next = client().map_or(LocalCamera { zoom, ..from }, |rect| {
                                zoomed_at(base, from, rect, (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0), zoom)
                            });
                            state.set((key.clone(), next));
                        }
                    },
                    "{glyph}"
                }
            }
            button {
                class: "dock-ctrl",
                r#type: "button",
                aria_label: "Reset view",
                title: "Reset view",
                onkeydown: crate::keyboard::stop_space_pan,
                onclick: move |_| state.set((key.clone(), LocalCamera::default())),
                "Reset"
            }
        }
    }
}

/// The stored camera, valid only for the framing it was made for.
fn camera_for(state: &(String, LocalCamera), view_box: &str) -> LocalCamera {
    if state.0 == view_box {
        state.1
    } else {
        LocalCamera::default()
    }
}

fn end_drag(
    svg: &Rc<RefCell<Option<SvgElement>>>,
    drag: &Rc<RefCell<Option<Drag>>>,
    dragging: &mut Signal<bool>,
    pointer_id: i32,
) {
    if drag
        .borrow()
        .is_none_or(|active| active.pointer_id != pointer_id)
    {
        return;
    }
    *drag.borrow_mut() = None;
    if let Some(element) = svg.borrow().as_ref() {
        dom::release_pointer(&dom::Element::from(element.clone()), pointer_id);
    }
    dragging.set(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: Rect = (-50.0, -25.0, 100.0, 50.0);
    // A 400x200 canvas shows the base at 4 px per unit.
    const CLIENT: Rect = (10.0, 20.0, 400.0, 200.0);

    #[test]
    fn default_camera_shows_the_base_framing_and_zoom_shrinks_it_about_the_center() {
        assert_eq!(view_of(BASE, LocalCamera::default()), BASE);
        let view = view_of(
            BASE,
            LocalCamera {
                zoom: 2.0,
                offset: (0.0, 0.0),
            },
        );
        assert_eq!(view, (-25.0, -12.5, 50.0, 25.0));
    }

    #[test]
    fn dragging_moves_content_with_the_pointer() {
        let camera = panned(BASE, LocalCamera::default(), CLIENT, (40.0, -20.0));
        // Content moved right/up on screen, so the view box moves left/down.
        assert_eq!(camera.offset, (-10.0, 5.0));
        assert_eq!(view_of(BASE, camera).0, -60.0);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor_fixed_and_clamps() {
        let from = LocalCamera::default();
        let pointer = (110.0, 70.0);
        let to = zoomed_at(BASE, from, CLIENT, pointer, 2.0);
        let (view, next) = (view_of(BASE, from), view_of(BASE, to));
        let world = |view: Rect| {
            let scale = fit_scale(CLIENT, view).unwrap();
            let left = CLIENT.0 + (CLIENT.2 - view.2 * scale) / 2.0;
            let top = CLIENT.1 + (CLIENT.3 - view.3 * scale) / 2.0;
            (
                view.0 + (pointer.0 - left) / scale,
                view.1 + (pointer.1 - top) / scale,
            )
        };
        let (a, b) = (world(view), world(next));
        assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        assert_eq!(zoomed_at(BASE, from, CLIENT, pointer, 99.0).zoom, MAX_ZOOM);
        assert_eq!(zoomed_at(BASE, from, CLIENT, pointer, 0.0).zoom, MIN_ZOOM);
    }

    #[test]
    fn view_boxes_parse_strictly() {
        assert_eq!(parse_view_box("-50 -25 100 50"), Some(BASE));
        for bad in ["", "1 2 3", "1 2 3 4 5", "a 2 3 4", "0 0 0 5"] {
            assert_eq!(parse_view_box(bad), None, "{bad:?}");
        }
    }
}
