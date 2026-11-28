//! In-flow Sidenav adapted from rust-ui `app_crates/registry/src/ui/sidenav.rs`
//! at `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). The caller owns layout and preferences.

use crate::dom;
use crate::panels::{
    DEFAULT_PANEL_WIDTH, PanelSettings, PanelSide, clamp_panel_width, minimum_panel_width,
};
use crate::ui::class_merge::merge_classes;
use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ResizeEdge {
    Right,
    Left,
    Top,
}

impl ResizeEdge {
    fn coordinate(self, event: &PointerEvent) -> f64 {
        let point = event.client_coordinates();
        if self == Self::Top { point.y } else { point.x }
    }

    fn direction(self) -> f64 {
        if self == Self::Right { 1.0 } else { -1.0 }
    }

    fn keyboard_size(self, key: Key, step: f64, size: f64, min: f64, max: f64) -> Option<f64> {
        let delta = match (self, key) {
            (_, Key::Home) => return Some(min),
            (_, Key::End) => return Some(max),
            (Self::Top, Key::ArrowUp) => step,
            (Self::Top, Key::ArrowDown) => -step,
            (Self::Left | Self::Right, Key::ArrowRight) => step * self.direction(),
            (Self::Left | Self::Right, Key::ArrowLeft) => -step * self.direction(),
            _ => return None,
        };
        Some((size + delta).clamp(min, max))
    }
}

#[derive(Clone, Copy)]
struct ResizeDrag {
    pointer_id: i32,
    start_position: f64,
    start_size: f64,
}

impl ResizeDrag {
    fn requested_size(self, pointer_id: i32, position: f64, edge: ResizeEdge) -> Option<f64> {
        (self.pointer_id == pointer_id && position.is_finite())
            .then(|| self.start_size + (position - self.start_position) * edge.direction())
    }
}

/// The in-flow Sidenav form. Visibility and available workspace geometry belong to the caller.
#[component]
pub fn Sidenav(
    side: PanelSide,
    mut settings: Signal<PanelSettings>,
    aria_label: String,
    #[props(default = ReadSignal::new(Signal::new(f64::MAX)))] available_width: ReadSignal<f64>,
    #[props(into, optional)] class: Option<String>,
    children: Element,
) -> Element {
    let mut preview = use_signal(|| None::<f64>);
    let width = clamp_panel_width(
        preview()
            .or(settings().width)
            .unwrap_or(DEFAULT_PANEL_WIDTH),
        available_width(),
    );
    let class = merge_classes!(
        "relative flex flex-col shrink-0 min-h-0 h-full rounded-xl bg-sidenav text-sidenav-foreground shadow-sm",
        class.as_deref().unwrap_or("")
    );
    let edge = if side == PanelSide::Objects {
        ResizeEdge::Right
    } else {
        ResizeEdge::Left
    };
    rsx! {
        aside {
            "data-slot": "sidenav", "data-side": side.storage_side(), "data-collapsible": "none",
            aria_label: aria_label.clone(), class,
            style: "width:{width}px",
            div { "data-slot": "sidenav-content", class: "flex flex-col min-h-0 flex-1 overflow-auto p-4", {children} }
            PanelResizeHandle {
                edge, label: format!("Resize {aria_label}"), size: width,
                min: minimum_panel_width(), max: clamp_panel_width(f64::MAX, available_width()),
                on_preview: move |value| preview.set(value),
                on_commit: move |width| settings.with_mut(|next| next.width = Some(width)),
            }
        }
    }
}

#[component]
pub(crate) fn PanelResizeHandle(
    edge: ResizeEdge,
    label: String,
    size: f64,
    min: f64,
    max: f64,
    #[props(into, optional)] controls: Option<String>,
    on_preview: EventHandler<Option<f64>>,
    on_commit: EventHandler<f64>,
) -> Element {
    let mut drag = use_signal(|| None::<ResizeDrag>);
    let mut handle = use_signal(|| None::<dom::Element>);
    let mut preview = use_signal(|| None::<f64>);
    let mut finish = move |pointer_id, commit| {
        if drag
            .peek()
            .is_some_and(|active| active.pointer_id == pointer_id)
        {
            drag.set(None);
            if commit && let Some(size) = *preview.peek() {
                on_commit.call(size.clamp(min, max));
            }
            preview.set(None);
            on_preview.call(None);
            if let Some(element) = handle.peek().as_ref() {
                dom::release_pointer(element, pointer_id);
            }
        }
    };
    use_drop(move || {
        if let (Some(active), Some(element)) = (*drag.peek(), handle.peek().as_ref()) {
            dom::release_pointer(element, active.pointer_id);
        }
    });
    rsx! {
        div {
            "data-slot": "sidenav-resize",
            "data-edge": match edge { ResizeEdge::Top => "top", ResizeEdge::Left => "left", ResizeEdge::Right => "right" },
            "data-dragging": drag().is_some().then_some(""),
            class: "panel-resize-handle", role: "separator", aria_label: label, aria_controls: controls,
            aria_orientation: if edge == ResizeEdge::Top { "horizontal" } else { "vertical" },
            aria_valuemin: "{min}", aria_valuemax: "{max}", aria_valuenow: "{size}",
            tabindex: 0,
            onmounted: move |event| handle.set(dom::mounted_element(&event.data())),
            onkeydown: move |event: KeyboardEvent| {
                let step = if event.modifiers().shift() { 40.0 } else { 20.0 };
                let Some(next) = edge.keyboard_size(event.key(), step, size, min, max) else { return; };
                event.prevent_default();
                event.stop_propagation();
                on_commit.call(next);
            },
            onpointerdown: move |event: PointerEvent| {
                if event.trigger_button() != Some(MouseButton::Primary) || drag.peek().is_some() {
                    return;
                }
                let Some(target) = handle.peek().clone() else { return; };
                if dom::try_capture_pointer(&target, event.pointer_id()).is_err() {
                    return;
                }
                event.prevent_default();
                event.stop_propagation();
                dom::focus(&target);
                drag.set(Some(ResizeDrag {
                    pointer_id: event.pointer_id(),
                    start_position: edge.coordinate(&event),
                    start_size: size,
                }));
            },
            onpointermove: move |event: PointerEvent| {
                let requested = drag.peek().and_then(|active| {
                    active.requested_size(event.pointer_id(), edge.coordinate(&event), edge)
                });
                if let Some(requested) = requested {
                    event.stop_propagation();
                    let next = requested.clamp(min, max);
                    preview.set(Some(next));
                    on_preview.call(Some(next));
                }
            },
            onpointerup: move |event: PointerEvent| finish(event.pointer_id(), true),
            onpointercancel: move |event: PointerEvent| finish(event.pointer_id(), false),
            onlostpointercapture: move |event: PointerEvent| finish(event.pointer_id(), true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_delta_is_local_to_the_active_pointer_and_edge() {
        let drag = ResizeDrag {
            pointer_id: 7,
            start_position: 700.0,
            start_size: 300.0,
        };
        assert_eq!(
            drag.requested_size(7, 750.0, ResizeEdge::Right),
            Some(350.0)
        );
        assert_eq!(drag.requested_size(7, 750.0, ResizeEdge::Left), Some(250.0));
        assert_eq!(drag.requested_size(7, 650.0, ResizeEdge::Top), Some(350.0));
        assert_eq!(drag.requested_size(8, 750.0, ResizeEdge::Top), None);
        assert_eq!(drag.requested_size(7, f64::NAN, ResizeEdge::Top), None);
    }

    #[test]
    fn sheet_keyboard_resize_respects_axis_and_bounds() {
        let size = |key, step| ResizeEdge::Top.keyboard_size(key, step, 300.0, 224.0, 320.0);
        assert_eq!(size(Key::ArrowUp, 40.0), Some(320.0));
        assert_eq!(size(Key::ArrowDown, 20.0), Some(280.0));
        assert_eq!(size(Key::ArrowLeft, 20.0), None);
        assert_eq!(size(Key::Home, 20.0), Some(224.0));
        assert_eq!(size(Key::End, 20.0), Some(320.0));
    }
}
