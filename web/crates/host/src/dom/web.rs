//! Wasm backend for [`crate::dom`]: thin `web_sys` wrappers.
use wasm_bindgen::JsCast;

/// Handle to a DOM element; built from `MountedData`, an event target, or [`query`].
#[derive(Clone, Debug)]
pub struct Element(web_sys::Element);

impl Element {
    pub fn from_web_sys(element: web_sys::Element) -> Self {
        Self(element)
    }

    pub fn as_web_sys(&self) -> &web_sys::Element {
        &self.0
    }
}

impl From<web_sys::Element> for Element {
    fn from(element: web_sys::Element) -> Self {
        Self(element)
    }
}

impl From<web_sys::SvgElement> for Element {
    fn from(element: web_sys::SvgElement) -> Self {
        Self(element.unchecked_into())
    }
}

/// Bounding client rect as `(x, y, width, height)`.
pub fn client_rect(element: &Element) -> Option<(f64, f64, f64, f64)> {
    let rect = element.0.get_bounding_client_rect();
    Some((rect.left(), rect.top(), rect.width(), rect.height()))
}

pub fn capture_pointer(element: &Element, pointer_id: i32) {
    let _ = element.0.set_pointer_capture(pointer_id);
}

pub fn release_pointer(element: &Element, pointer_id: i32) {
    let _ = element.0.release_pointer_capture(pointer_id);
}

/// Stop propagation on an already-downcast raw event. UI code with a Dioxus
/// event should use `ui_shared::dom::raw_stop_propagation` instead.
pub fn raw_stop_propagation(event: &web_sys::Event) {
    event.stop_propagation();
}

/// Prevent default on an already-downcast raw event. UI code with a Dioxus
/// event should use `ui_shared::dom::raw_prevent_default` instead.
pub fn raw_prevent_default(event: &web_sys::Event) {
    event.prevent_default();
}

/// Map a client point to SVG-local coordinates via the bounding rect.
/// Native builds return `None`.
pub fn svg_point(element: &Element, client_x: f64, client_y: f64) -> Option<(f64, f64)> {
    let rect = element.0.get_bounding_client_rect();
    Some((client_x - rect.left(), client_y - rect.top()))
}

/// First element matching `selector`, or `None`.
pub fn query(selector: &str) -> Option<Element> {
    let document = web_sys::window()?.document()?;
    document.query_selector(selector).ok()?.map(Element)
}

pub fn storage_get(key: &str) -> Option<String> {
    let window = web_sys::window()?;
    let storage = window.local_storage().ok()??;
    storage.get_item(key).ok()?
}

pub fn storage_set(key: &str, value: &str) {
    if let Some(window) = web_sys::window()
        && let Ok(Some(storage)) = window.local_storage()
    {
        let _ = storage.set_item(key, value);
    }
}

pub fn prefers_reduced_motion() -> bool {
    web_sys::window()
        .and_then(|window| {
            window
                .match_media("(prefers-reduced-motion: reduce)")
                .ok()
                .flatten()
        })
        .is_some_and(|query| query.matches())
}

/// RAII DOM listener: attaches in `listen`, detaches on drop (replaces
/// `Closure::wrap` + manual `use_drop`; mirrors `host::renderer_host::Listener`).
pub struct DomEventListener {
    target: web_sys::EventTarget,
    name: &'static str,
    callback: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
    capture: bool,
}

impl DomEventListener {
    /// Attach `handler`; `None` when the browser rejects the listener.
    pub fn listen(
        target: &web_sys::EventTarget,
        name: &'static str,
        capture: bool,
        handler: impl FnMut(web_sys::Event) + 'static,
    ) -> Option<Self> {
        let callback = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(handler);
        let function = wasm_bindgen::JsCast::unchecked_ref(callback.as_ref());
        let attached = if capture {
            target.add_event_listener_with_callback_and_bool(name, function, true)
        } else {
            target.add_event_listener_with_callback(name, function)
        };
        attached.ok().map(|()| Self {
            target: target.clone(),
            name,
            callback,
            capture,
        })
    }
}

impl Drop for DomEventListener {
    fn drop(&mut self) {
        let function = wasm_bindgen::JsCast::unchecked_ref(self.callback.as_ref());
        if self.capture {
            let _ = self
                .target
                .remove_event_listener_with_callback_and_bool(self.name, function, true);
        } else {
            let _ = self
                .target
                .remove_event_listener_with_callback(self.name, function);
        }
    }
}

/// Listen on `window`; `None` when unavailable or rejected.
pub fn listen_window(
    name: &'static str,
    capture: bool,
    handler: impl FnMut(web_sys::Event) + 'static,
) -> Option<DomEventListener> {
    let window = web_sys::window()?;
    let target: &web_sys::EventTarget = window.unchecked_ref();
    DomEventListener::listen(target, name, capture, handler)
}

/// Listen on `document`; `None` when unavailable or rejected.
pub fn listen_document(
    name: &'static str,
    capture: bool,
    handler: impl FnMut(web_sys::Event) + 'static,
) -> Option<DomEventListener> {
    let document = web_sys::window()?.document()?;
    let target: &web_sys::EventTarget = document.unchecked_ref();
    DomEventListener::listen(target, name, capture, handler)
}
