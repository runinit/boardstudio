//! Parts-local pan/zoom `<svg>` that reuses `ui-shared::local_pan_zoom` math.
use boardstudio_web_ui_shared::dom::{self, SvgElement};
use boardstudio_web_ui_shared::layout_camera::step_zoom;
use boardstudio_web_ui_shared::local_pan_zoom::{LocalCamera, panned, view_of, zoomed_at};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

type Rect = (f64, f64, f64, f64);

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

fn camera_for(state: &(String, LocalCamera), view_box: &str) -> LocalCamera {
    if state.0 == view_box {
        state.1
    } else {
        LocalCamera::default()
    }
}

#[derive(Clone, Copy)]
struct Drag {
    pointer_id: i32,
    origin: (f64, f64),
    start: LocalCamera,
}

fn end_drag(
    svg: &Rc<RefCell<Option<SvgElement>>>,
    drag: &Rc<RefCell<Option<Drag>>>,
    dragging: &mut Signal<bool>,
    pointer_id: i32,
) {
    let Some(active) = *drag.borrow() else {
        return;
    };
    if active.pointer_id != pointer_id {
        return;
    }
    *drag.borrow_mut() = None;
    dragging.set(false);
    if let Some(svg) = svg.borrow().as_ref() {
        dom::release_pointer(&dom::Element::from(svg.clone()), pointer_id);
    }
}

#[component]
pub(crate) fn PartsPanZoomSvg(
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
    let key = view_box.clone();
    let cursor = if dragging() { "grabbing" } else { "grab" };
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
                let (drag, svg, key) = (drag.clone(), svg.clone(), key.clone());
                move |event: PointerEvent| {
                    let Some(active) = *drag.borrow() else { return; };
                    if active.pointer_id != event.pointer_id() {
                        return;
                    }
                    let Some(rect) = svg.borrow().as_ref().and_then(|element| dom::client_rect(&dom::Element::from(element.clone()))) else {
                        return;
                    };
                    let point = event.client_coordinates();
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
                let (svg, key) = (svg.clone(), key.clone());
                move |event: WheelEvent| {
                    event.prevent_default();
                    let delta_y = match event.delta() {
                        dioxus::html::geometry::WheelDelta::Pixels(delta) => delta.y,
                        dioxus::html::geometry::WheelDelta::Lines(delta) => delta.y,
                        dioxus::html::geometry::WheelDelta::Pages(delta) => delta.y,
                    };
                    let Some(rect) = svg.borrow().as_ref().and_then(|element| dom::client_rect(&dom::Element::from(element.clone()))) else { return; };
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview_logic::test_fixtures::collect_dom_attrs;
    use dioxus::core::VirtualDom;

    #[test]
    fn parse_view_box_accepts_positive_four_tuple_only() {
        assert_eq!(
            parse_view_box("-10 -5 20 10"),
            Some((-10.0, -5.0, 20.0, 10.0))
        );
        assert_eq!(parse_view_box("0 0 0 10"), None);
        assert_eq!(parse_view_box("0 0 10"), None);
        assert_eq!(parse_view_box("0 0 10 10 1"), None);
    }

    #[test]
    fn parts_pan_zoom_svg_omits_legacy_preview_view_controls_pill() {
        fn host() -> Element {
            rsx! {
                PartsPanZoomSvg {
                    view_box: "-10 -10 20 20".to_owned(),
                    class: String::new(),
                    aria_label: "MX footprint preview".to_owned(),
                    rect { x: "-2", y: "-2", width: "4", height: "4" }
                }
            }
        }
        let mut dom = VirtualDom::new(host);
        dom.rebuild_to_vec();
        let mut aria_labels = Vec::new();
        let root = dom.base_scope().root_node();
        collect_dom_attrs(
            &dom,
            root,
            root.template.roots,
            "aria-label",
            &mut aria_labels,
        );
        assert!(
            aria_labels
                .iter()
                .any(|label| label == "MX footprint preview")
        );
        assert!(
            !aria_labels
                .iter()
                .any(|label| label == "Preview view controls")
        );
    }
}
