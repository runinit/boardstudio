//! Native inert backend for [`crate::dom`]: same item names, no DOM.
//!
//! Queries and rects return `None`, event helpers are no-ops, and storage is
//! a thread-local map so native tests can exercise the call path.
use std::{cell::RefCell, collections::HashMap};

/// Inert element handle; zero-sized natively.
#[derive(Clone, Copy, Debug, Default)]
pub struct Element;

impl Element {
    /// Inert accessor so escaping call sites compile without `cfg`; there is
    /// no DOM natively, so this returns the inert handle itself.
    pub fn as_web_sys(&self) -> &Self {
        self
    }
}

pub fn client_rect(_element: &Element) -> Option<(f64, f64, f64, f64)> {
    None
}

pub fn capture_pointer(_element: &Element, _pointer_id: i32) {}

pub fn release_pointer(_element: &Element, _pointer_id: i32) {}

/// No-op natively; accepts any event reference so Dioxus call sites compile.
/// On wasm UI code should use `ui_shared::dom::raw_stop_propagation`.
pub fn raw_stop_propagation<T>(_: &T) {}

/// No-op natively; accepts any event reference so Dioxus call sites compile.
/// On wasm UI code should use `ui_shared::dom::raw_prevent_default`.
pub fn raw_prevent_default<T>(_: &T) {}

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

pub fn prefers_reduced_motion() -> bool {
    false
}

/// Inert listener handle; [`DomEventListener::listen`] always returns `None`.
pub struct DomEventListener;

impl DomEventListener {
    pub fn listen<T, E>(
        _target: &T,
        _name: &'static str,
        _capture: bool,
        _handler: impl FnMut(E) + 'static,
    ) -> Option<Self> {
        None
    }
}

pub fn listen_window<E>(
    _name: &'static str,
    _capture: bool,
    _handler: impl FnMut(E) + 'static,
) -> Option<DomEventListener> {
    None
}

pub fn listen_document<E>(
    _name: &'static str,
    _capture: bool,
    _handler: impl FnMut(E) + 'static,
) -> Option<DomEventListener> {
    None
}
