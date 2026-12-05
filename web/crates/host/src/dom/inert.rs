//! Native inert backend for [`crate::dom`]: same item names, no DOM.
//!
//! Queries and rects return `None`, event helpers are no-ops, and storage is
//! a thread-local map so native tests can exercise the call path.
use std::{cell::RefCell, collections::HashMap};

/// Inert element handle; zero-sized natively.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Element;

impl Element {
    /// Inert accessor so escaping call sites compile without `cfg`; there is
    /// no DOM natively, so this returns the inert handle itself.
    pub fn as_web_sys(&self) -> &Self {
        self
    }
}

/// Inert canvas handle; never constructed because mounts never fire natively.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SvgElement;

impl From<SvgElement> for Element {
    fn from(_: SvgElement) -> Self {
        Self
    }
}

pub fn client_rect(_element: &Element) -> Option<(f64, f64, f64, f64)> {
    None
}

pub fn capture_pointer(_element: &Element, _pointer_id: i32) {}

pub fn release_pointer(_element: &Element, _pointer_id: i32) {}

pub fn has_pointer_capture(_element: &Element, _pointer_id: i32) -> bool {
    false
}

pub fn try_capture_pointer(_element: &Element, _pointer_id: i32) -> Result<(), String> {
    Ok(())
}

/// No-op natively; accepts any event reference so Dioxus call sites compile.
/// On wasm UI code should use `ui_shared::dom::raw_stop_propagation`.
pub fn raw_stop_propagation<T>(_: &T) {}

/// No-op natively; accepts any event reference so Dioxus call sites compile.
/// On wasm UI code should use `ui_shared::dom::raw_prevent_default`.
pub fn raw_prevent_default<T>(_: &T) {}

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

pub fn focus(_element: &Element) {}

pub fn focus_prevent_scroll(_element: &Element) {}

pub fn blur(_element: &Element) {}

pub fn click(_element: &Element) {}

pub fn clear_input_value(_element: &Element) {}

pub fn set_scroll_top(_element: &Element, _value: i32) {}

pub fn query_all(_selector: &str) -> Vec<Element> {
    Vec::new()
}

pub fn query_in(_element: &Element, _selector: &str) -> Option<Element> {
    None
}

pub fn query_all_in(_element: &Element, _selector: &str) -> Vec<Element> {
    Vec::new()
}

pub fn get_element_by_id(_id: &str) -> Option<Element> {
    None
}

pub fn get_attribute(_element: &Element, _name: &str) -> Option<String> {
    None
}

pub fn set_attribute(_element: &Element, _name: &str, _value: &str) {}

pub fn remove_attribute(_element: &Element, _name: &str) {}

pub fn has_attribute(_element: &Element, _name: &str) -> bool {
    false
}

pub fn id(_element: &Element) -> String {
    String::new()
}

pub fn tag_name(_element: &Element) -> String {
    String::new()
}

pub fn text_content(_element: &Element) -> Option<String> {
    None
}

pub fn parent_element(_element: &Element) -> Option<Element> {
    None
}

pub fn contains(_parent: &Element, _child: &Element) -> bool {
    false
}

pub fn is_connected(_element: &Element) -> bool {
    false
}

pub fn closest(_element: &Element, _selector: &str) -> Option<Element> {
    None
}

pub fn matches(_element: &Element, _selector: &str) -> bool {
    false
}

pub fn owner_active_element(_element: &Element) -> Option<Element> {
    None
}

pub fn document_active_element() -> Option<Element> {
    None
}

pub fn body() -> Option<Element> {
    None
}

/// A child node: text (with its value) or an element. Natively there are no
/// nodes, so [`child_nodes`] always returns an empty vector.
pub enum ChildNode {
    Text(String),
    Element(Element),
}

pub fn child_nodes(_element: &Element) -> Vec<ChildNode> {
    Vec::new()
}

pub fn tab_index(_element: &Element) -> i32 {
    -1
}

pub fn set_tab_index(_element: &Element, _index: i32) {}

pub fn is_visible(_element: &Element) -> bool {
    false
}

pub fn match_media(_query: &str) -> bool {
    false
}

pub fn viewport_size() -> Option<(f64, f64)> {
    None
}

/// Inert clock; UI timing only fires on real browser events.
pub fn now_ms() -> f64 {
    0.0
}

/// Dropped natively: there are no frames without a renderer.
pub fn request_frame(_task: impl FnOnce() + 'static) {}

/// Never fires natively; always `None`.
pub fn on_escape_key(_handler: impl FnMut() + 'static) -> Option<DomEventListener> {
    None
}

/// Inert resize observer handle; [`observe_size`] always returns `None`.
pub struct ResizeObserver;

/// Never observes natively; always `None`.
pub fn observe_size(
    _element: &Element,
    _on_size: impl FnMut(f64, f64) + 'static,
) -> Option<ResizeObserver> {
    None
}

/// Inert mutation observer handle; [`observe_mutations`] always returns `None`.
pub struct MutationObserver;

/// Never observes natively; always `None`.
pub fn observe_mutations(
    _element: &Element,
    _attribute_filter: &[&str],
    _notify: impl Fn() + 'static,
) -> Option<MutationObserver> {
    None
}

pub fn svg_point(_element: &Element, _client_x: f64, _client_y: f64) -> Option<(f64, f64)> {
    None
}

pub fn query(_selector: &str) -> Option<Element> {
    None
}

thread_local! {
    static MEMORY_STORAGE: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

pub fn storage_get(key: &str) -> Option<String> {
    MEMORY_STORAGE.with(|storage| storage.borrow().get(key).cloned())
}

pub fn storage_set(key: &str, value: &str) {
    MEMORY_STORAGE.with(|storage| {
        storage
            .borrow_mut()
            .insert(key.to_owned(), value.to_owned());
    });
}

pub fn storage_get_checked(key: &str) -> Result<Option<String>, super::StorageError> {
    Ok(storage_get(key))
}

pub fn storage_set_checked(key: &str, value: &str) -> Result<(), super::StorageError> {
    storage_set(key, value);
    Ok(())
}

/// Native tests serve no deployment base.
pub fn deployment_prefix() -> Result<String, String> {
    Ok("/".to_owned())
}

/// Staged-asset URLs need a page origin.
pub fn resource_url(_path: &str) -> Result<String, String> {
    Err("resource URLs are unavailable outside the browser".into())
}

pub async fn fetch_bytes(_url: &str) -> Result<Vec<u8>, String> {
    Err("fetch is unavailable outside the browser".into())
}

pub fn prefers_reduced_motion() -> bool {
    false
}

/// Never fires natively; always `None`.
pub fn random_uuid() -> Option<String> {
    None
}

/// Native builds verify hashes synchronously via caller fallbacks.
pub async fn subtle_sha256_hex(_bytes: &[u8]) -> Option<String> {
    None
}

/// Percent-encode one URI path segment (`encodeURIComponent` semantics):
/// `A-Za-z0-9 - _ . ! ~ * ' ( )` pass through, every other UTF-8 byte
/// becomes uppercase `%XX`.
pub fn encode_uri_component(segment: &str) -> String {
    const UNESCAPED: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*'()";
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if UNESCAPED.contains(&byte) {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Never fires natively; always `false`.
pub fn mouse_click_from_pointer(
    _event: &dioxus::prelude::Event<dioxus::prelude::MouseData>,
) -> bool {
    false
}

/// Inert listener handle; [`DomEventListener::listen`] always returns `None`.
pub struct DomEventListener;

/// Native event placeholder. Listeners never fire natively; the concrete
/// type only lets `|_|` closures infer without annotating `web_sys` types.
pub struct NativeEvent;

impl DomEventListener {
    pub fn listen<T>(
        _target: &T,
        _name: &'static str,
        _capture: bool,
        _handler: impl FnMut(NativeEvent) + 'static,
    ) -> Option<Self> {
        None
    }
}

pub fn listen_window(
    _name: &'static str,
    _capture: bool,
    _handler: impl FnMut(NativeEvent) + 'static,
) -> Option<DomEventListener> {
    None
}

pub fn listen_document(
    _name: &'static str,
    _capture: bool,
    _handler: impl FnMut(NativeEvent) + 'static,
) -> Option<DomEventListener> {
    None
}
