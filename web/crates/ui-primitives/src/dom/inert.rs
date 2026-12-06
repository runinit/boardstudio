//! Native inert Dioxus event adapters for [`crate::dom`].
use boardstudio_web_dom::{Element, SvgElement};

/// No-op natively; the wasm backend downcasts the raw event.
pub fn raw_stop_propagation_event<T>(_: &dioxus::prelude::Event<T>) {}

/// No-op natively; the wasm backend downcasts the raw event.
pub fn raw_prevent_default_event<T>(_: &dioxus::prelude::Event<T>) {}

/// No target natively; always `None`.
pub fn event_target<T>(_: &dioxus::prelude::Event<T>) -> Option<Element> {
    None
}

/// No focus natively; always `None`.
pub fn focus_related_target(_: &dioxus::prelude::FocusEvent) -> Option<Element> {
    None
}

/// No mount data natively; always `None`.
pub fn mounted_element(_data: &dioxus::prelude::MountedData) -> Option<Element> {
    None
}

/// No mount data natively; always `None`.
pub fn mounted_svg_element(_data: &dioxus::prelude::MountedData) -> Option<SvgElement> {
    None
}

/// Never fires natively; always `false`.
pub fn mouse_click_from_pointer(
    _event: &dioxus::prelude::Event<dioxus::prelude::MouseData>,
) -> bool {
    false
}
