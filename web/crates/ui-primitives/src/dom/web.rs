//! Wasm Dioxus event adapters for [`crate::dom`].
use boardstudio_web_dom::{Element, SvgElement, raw_prevent_default, raw_stop_propagation};
use wasm_bindgen::JsCast;

/// Extract the mounted [`Element`] from a Dioxus `onmounted` event.
pub fn mounted_element(data: &dioxus::prelude::MountedData) -> Option<Element> {
    data.downcast::<web_sys::Element>()
        .cloned()
        .map(Element::from)
}

/// Extract the mounted `<svg>` element from a Dioxus `onmounted` event.
pub fn mounted_svg_element(data: &dioxus::prelude::MountedData) -> Option<SvgElement> {
    data.downcast::<web_sys::Element>()
        .cloned()
        .and_then(|element| element.dyn_into::<SvgElement>().ok())
}

/// Stop propagation on the raw event behind a Dioxus event (for native DOM
/// listeners, which Dioxus synthetic `stop_propagation` does not reach).
pub fn raw_stop_propagation_event<T>(event: &dioxus::prelude::Event<T>)
where
    T: dioxus_web::WebEventExt + 'static,
    T::WebEvent: wasm_bindgen::JsCast,
{
    if let Some(raw) = event.data().try_as_web_event() {
        let base: &web_sys::Event = raw.unchecked_ref();
        raw_stop_propagation(base);
    }
}

/// Prevent default on the raw event behind a Dioxus event.
pub fn raw_prevent_default_event<T>(event: &dioxus::prelude::Event<T>)
where
    T: dioxus_web::WebEventExt + 'static,
    T::WebEvent: wasm_bindgen::JsCast,
{
    if let Some(raw) = event.data().try_as_web_event() {
        let base: &web_sys::Event = raw.unchecked_ref();
        raw_prevent_default(base);
    }
}

/// Target element behind a Dioxus event; `None` when unavailable or not an element.
pub fn event_target<T>(event: &dioxus::prelude::Event<T>) -> Option<Element>
where
    T: dioxus_web::WebEventExt + 'static,
    T::WebEvent: wasm_bindgen::JsCast,
{
    let raw = event.data().try_as_web_event()?;
    let base: &web_sys::Event = raw.unchecked_ref();
    base.target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        .map(Element::from)
}

/// Freshly focused element behind a Dioxus focus event; `None` when it is not
/// an element.
pub fn focus_related_target(event: &dioxus::prelude::FocusEvent) -> Option<Element> {
    use dioxus_web::WebEventExt;
    let raw: web_sys::FocusEvent = event.data().try_as_web_event()?;
    raw.related_target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        .map(Element::from)
}

/// True when a click event carries a real pointer activation (`detail() != 0`,
/// which pointer handlers already consumed). Keyboard-synthesized clicks
/// report `detail() == 0` and must still run.
pub fn mouse_click_from_pointer(
    event: &dioxus::prelude::Event<dioxus::prelude::MouseData>,
) -> bool {
    use dioxus_web::WebEventExt;
    event
        .data()
        .try_as_web_event()
        .is_some_and(|event| event.detail() != 0)
}
