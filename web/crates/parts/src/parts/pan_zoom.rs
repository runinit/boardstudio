//! Parts-local pan/zoom `<svg>` that reuses `ui-shared::local_pan_zoom` math
//! and bridges 2D camera controls to the main-stage `CanvasBottomDock`.
use boardstudio_web_ui_shared::dom::{self, SvgElement};
use boardstudio_web_ui_shared::layout_camera::step_zoom;
use boardstudio_web_ui_shared::local_pan_zoom::{LocalCamera, panned, view_of, zoomed_at};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

type Rect = (f64, f64, f64, f64);
pub(crate) type ClientRectFn = Rc<dyn Fn() -> Option<Rect>>;

/// Stage-scoped pan/zoom bridge provided ONLY around `PartsPreviewWorkspace`
/// so `CanvasBottomDock` drives the active 2D preview SVG without rendering
/// a duplicate bottom-right `[aria-label="Preview view controls"]` pill.
#[derive(Clone)]
pub(crate) struct PartsStagePanZoom {
    pub(crate) camera: Signal<(String, LocalCamera)>,
    pub(crate) active_view_box: Signal<Option<(ScopeId, String)>>,
    pub(crate) client_rect: Rc<RefCell<Option<(ScopeId, ClientRectFn)>>>,
}

impl PartialEq for PartsStagePanZoom {
    fn eq(&self, other: &Self) -> bool {
        self.camera == other.camera
            && self.active_view_box == other.active_view_box
            && Rc::ptr_eq(&self.client_rect, &other.client_rect)
    }
}

impl PartsStagePanZoom {
    pub(crate) fn new() -> Self {
        Self {
            camera: use_signal(|| (String::new(), LocalCamera::default())),
            active_view_box: use_signal(|| None),
            client_rect: use_hook(|| Rc::new(RefCell::new(None))),
        }
    }

    pub(crate) fn active_camera(&self) -> Option<(String, LocalCamera)> {
        let active = (self.active_view_box)()?;
        let view_box = active.1;
        parse_view_box(&view_box)?;
        let camera = camera_for(&(self.camera)(), &view_box);
        Some((view_box, camera))
    }

    pub(crate) fn step_zoom(&self, direction: f64) {
        let Some((_, view_box)) = self.active_view_box.peek().clone() else {
            return;
        };
        let Some(base) = parse_view_box(&view_box) else {
            return;
        };
        let from = camera_for(&self.camera.peek(), &view_box);
        let zoom = step_zoom(from.zoom, direction);
        let client = self
            .client_rect
            .borrow()
            .as_ref()
            .and_then(|(_, getter)| getter());
        let next = client.map_or(LocalCamera { zoom, ..from }, |rect| {
            zoomed_at(
                base,
                from,
                rect,
                (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0),
                zoom,
            )
        });
        let mut camera = self.camera;
        camera.set((view_box, next));
    }

    pub(crate) fn reset(&self) {
        let Some((_, view_box)) = self.active_view_box.peek().clone() else {
            return;
        };
        let mut camera = self.camera;
        camera.set((view_box, LocalCamera::default()));
    }
}

pub(crate) fn parse_view_box(view_box: &str) -> Option<Rect> {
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

pub(crate) fn camera_for(state: &(String, LocalCamera), view_box: &str) -> LocalCamera {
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
    let stage = try_use_context::<PartsStagePanZoom>();
    let local_state = use_signal(|| (String::new(), LocalCamera::default()));
    let mut state = stage.as_ref().map_or(local_state, |s| s.camera);
    let mut dragging = use_signal(|| false);
    let owner = dioxus::dioxus_core::current_scope_id();

    let client: ClientRectFn = use_hook(|| {
        let svg = svg.clone();
        Rc::new(move || {
            svg.borrow()
                .as_ref()
                .and_then(|element| dom::client_rect(&dom::Element::from(element.clone())))
        })
    });

    let valid_view_box = parse_view_box(&view_box)
        .is_some()
        .then(|| view_box.clone());
    use_effect(use_reactive((&valid_view_box,), {
        let stage = stage.clone();
        move |(valid_view_box,)| {
            let Some(mut active_view_box) = stage.as_ref().map(|s| s.active_view_box) else {
                return;
            };
            match valid_view_box {
                Some(vb) => {
                    let next = Some((owner, vb));
                    if *active_view_box.peek() != next {
                        active_view_box.set(next);
                    }
                }
                None => {
                    if active_view_box
                        .peek()
                        .as_ref()
                        .is_some_and(|(scope, _)| *scope == owner)
                    {
                        active_view_box.set(None);
                    }
                }
            }
        }
    }));
    use_drop({
        let stage = stage.clone();
        move || {
            let Some(stage) = stage else {
                return;
            };
            let mut active_view_box = stage.active_view_box;
            if active_view_box
                .try_peek()
                .is_ok_and(|cur| cur.as_ref().is_some_and(|(scope, _)| *scope == owner))
            {
                let _ = active_view_box.try_write().map(|mut cur| *cur = None);
            }
            let mut slot = stage.client_rect.borrow_mut();
            if slot.as_ref().is_some_and(|(scope, _)| *scope == owner) {
                *slot = None;
            }
        }
    });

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
                let stage = stage.clone();
                let client = client.clone();
                move |event: MountedEvent| {
                    *svg.borrow_mut() = dom::mounted_svg_element(&event.data());
                    if let Some(stage) = &stage {
                        *stage.client_rect.borrow_mut() = Some((owner, client.clone()));
                    }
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
