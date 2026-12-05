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

impl PartialEq for Element {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for Element {}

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

impl From<web_sys::HtmlElement> for Element {
    fn from(element: web_sys::HtmlElement) -> Self {
        Self(element.unchecked_into())
    }
}

impl From<web_sys::HtmlCanvasElement> for Element {
    fn from(element: web_sys::HtmlCanvasElement) -> Self {
        Self(element.unchecked_into())
    }
}

/// Canvas element handle. On wasm this is the real `SvgElement` (so wasm-only
/// crates keep sharing `SvgRef` slots unchanged); natively it is an inert
/// handle that is never constructed because mounts never produce elements.
pub type SvgElement = web_sys::SvgElement;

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

pub fn try_capture_pointer(element: &Element, pointer_id: i32) -> Result<(), String> {
    element.0.set_pointer_capture(pointer_id).map_err(js_error)
}

/// Canonical browser `JsValue` error text.
pub fn js_error(error: wasm_bindgen::JsValue) -> String {
    error
        .as_string()
        .or_else(|| {
            js_sys::Reflect::get(&error, &wasm_bindgen::JsValue::from_str("message"))
                .ok()
                .and_then(|value| value.as_string())
        })
        .unwrap_or_else(|| format!("{error:?}"))
}

pub fn focus(element: &Element) {
    if let Some(html) = element.0.dyn_ref::<web_sys::HtmlElement>() {
        let _ = html.focus();
    } else if let Some(svg) = element.0.dyn_ref::<web_sys::SvgElement>() {
        let _ = svg.focus();
    }
}

pub fn focus_prevent_scroll(element: &Element) {
    let options = web_sys::FocusOptions::new();
    options.set_prevent_scroll(true);
    if let Some(html) = element.0.dyn_ref::<web_sys::HtmlElement>() {
        let _ = html.focus_with_options(&options);
    } else if let Some(svg) = element.0.dyn_ref::<web_sys::SvgElement>() {
        let _ = svg.focus_with_options(&options);
    }
}

pub fn blur(element: &Element) {
    if let Some(html) = element.0.dyn_ref::<web_sys::HtmlElement>() {
        let _ = html.blur();
    } else if let Some(svg) = element.0.dyn_ref::<web_sys::SvgElement>() {
        let _ = svg.blur();
    }
}

pub fn click(element: &Element) {
    if let Some(html) = element.0.dyn_ref::<web_sys::HtmlElement>() {
        html.click();
    }
}

/// Clear a file input's value so picking the same file again re-fires `change`.
pub fn clear_input_value(element: &Element) {
    if let Some(input) = element.0.dyn_ref::<web_sys::HtmlInputElement>() {
        input.set_value("");
    }
}

pub fn set_scroll_top(element: &Element, value: i32) {
    if let Some(html) = element.0.dyn_ref::<web_sys::HtmlElement>() {
        html.set_scroll_top(value);
    }
}

fn collect_list(list: web_sys::NodeList) -> Vec<Element> {
    (0..list.length())
        .filter_map(|index| list.item(index))
        .filter_map(|node| node.dyn_into::<web_sys::Element>().ok())
        .map(Element::from)
        .collect()
}

/// Every element matching `selector`, or empty when the document is missing.
pub fn query_all(selector: &str) -> Vec<Element> {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector_all(selector).ok())
        .map(collect_list)
        .unwrap_or_default()
}

/// First descendant of `element` matching `selector`, or `None`.
pub fn query_in(element: &Element, selector: &str) -> Option<Element> {
    element
        .0
        .query_selector(selector)
        .ok()
        .flatten()
        .map(Element::from)
}

/// Every descendant of `element` matching `selector`.
pub fn query_all_in(element: &Element, selector: &str) -> Vec<Element> {
    element
        .0
        .query_selector_all(selector)
        .map(collect_list)
        .unwrap_or_default()
}

pub fn get_element_by_id(id: &str) -> Option<Element> {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id(id))
        .map(Element::from)
}

pub fn get_attribute(element: &Element, name: &str) -> Option<String> {
    element.0.get_attribute(name)
}

pub fn set_attribute(element: &Element, name: &str, value: &str) {
    let _ = element.0.set_attribute(name, value);
}

pub fn remove_attribute(element: &Element, name: &str) {
    let _ = element.0.remove_attribute(name);
}

pub fn has_attribute(element: &Element, name: &str) -> bool {
    element.0.has_attribute(name)
}

pub fn id(element: &Element) -> String {
    element.0.id()
}

pub fn tag_name(element: &Element) -> String {
    element.0.tag_name()
}

pub fn text_content(element: &Element) -> Option<String> {
    element.0.text_content()
}

pub fn parent_element(element: &Element) -> Option<Element> {
    element.0.parent_element().map(Element::from)
}

pub fn contains(parent: &Element, child: &Element) -> bool {
    parent.0.contains(Some(&child.0))
}

pub fn is_connected(element: &Element) -> bool {
    element.0.is_connected()
}

pub fn closest(element: &Element, selector: &str) -> Option<Element> {
    element
        .0
        .closest(selector)
        .ok()
        .flatten()
        .map(Element::from)
}

/// Whether the element matches `selector`; `false` when the query is rejected.
pub fn matches(element: &Element, selector: &str) -> bool {
    element.0.matches(selector).unwrap_or(false)
}

pub fn owner_active_element(element: &Element) -> Option<Element> {
    element
        .0
        .owner_document()
        .and_then(|document| document.active_element())
        .map(Element::from)
}

pub fn document_active_element() -> Option<Element> {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.active_element())
        .map(Element::from)
}

pub fn body() -> Option<Element> {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.body())
        .map(Element::from)
}

/// A child node: text (with its value) or an element. Comments and other
/// node kinds are skipped, matching `text_content`-style traversal.
pub enum ChildNode {
    Text(String),
    Element(Element),
}

pub fn child_nodes(element: &Element) -> Vec<ChildNode> {
    let nodes = element.0.child_nodes();
    (0..nodes.length())
        .filter_map(|index| nodes.item(index))
        .filter_map(|node| {
            if node.node_type() == web_sys::Node::TEXT_NODE {
                Some(ChildNode::Text(node.node_value().unwrap_or_default()))
            } else if node.node_type() == web_sys::Node::ELEMENT_NODE {
                node.dyn_into::<web_sys::Element>()
                    .ok()
                    .map(|element| ChildNode::Element(Element::from(element)))
            } else {
                None
            }
        })
        .collect()
}

pub fn tab_index(element: &Element) -> i32 {
    element
        .0
        .dyn_ref::<web_sys::HtmlElement>()
        .map_or(-1, |html| html.tab_index())
}

pub fn set_tab_index(element: &Element, index: i32) {
    if let Some(html) = element.0.dyn_ref::<web_sys::HtmlElement>() {
        html.set_tab_index(index);
    }
}

/// Whether the computed `visibility` style resolves to `visible`.
pub fn is_visible(element: &Element) -> bool {
    web_sys::window()
        .and_then(|window| {
            window
                .get_computed_style(element.as_web_sys())
                .ok()
                .flatten()
        })
        .and_then(|style| style.get_property_value("visibility").ok())
        .is_some_and(|value| value == "visible")
}

pub fn match_media(query: &str) -> bool {
    web_sys::window()
        .and_then(|window| window.match_media(query).ok().flatten())
        .is_some_and(|query| query.matches())
}

/// Viewport size in CSS pixels from `window.innerWidth/innerHeight`.
pub fn viewport_size() -> Option<(f64, f64)> {
    let window = web_sys::window()?;
    let width = window.inner_width().ok()?.as_f64()?;
    let height = window.inner_height().ok()?.as_f64()?;
    Some((width, height))
}

/// Epoch milliseconds for UI timing (typeahead windows, test bounds).
pub fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// Run `task` on the next animation frame; dropped without a window.
pub fn request_frame(task: impl FnOnce() + 'static) {
    if let Some(window) = web_sys::window() {
        let callback = wasm_bindgen::closure::Closure::once_into_js(task);
        let _ = window.request_animation_frame(callback.unchecked_ref());
    }
}

/// Close-on-Escape guard for non-modal sheets: runs `handler` for an
/// unhandled Escape keydown on `window` (bubble phase, after document
/// listeners), having prevented its default.
pub fn on_escape_key(mut handler: impl FnMut() + 'static) -> Option<DomEventListener> {
    listen_window("keydown", false, move |event: web_sys::Event| {
        let event: web_sys::KeyboardEvent = event.unchecked_into();
        if event.key() == "Escape" && !event.default_prevented() {
            event.prevent_default();
            handler();
        }
    })
}

/// RAII resize observer reporting the element's bounding size; disconnects on drop.
pub struct ResizeObserver {
    observer: web_sys::ResizeObserver,
    _callback: wasm_bindgen::closure::Closure<dyn FnMut(js_sys::Array, web_sys::ResizeObserver)>,
}

impl Drop for ResizeObserver {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

/// Observe `element`'s bounding size; `None` when the observer is unavailable.
pub fn observe_size(
    element: &Element,
    on_size: impl FnMut(f64, f64) + 'static,
) -> Option<ResizeObserver> {
    let mut on_size = on_size;
    let measured = element.0.clone();
    let callback = wasm_bindgen::closure::Closure::<
        dyn FnMut(js_sys::Array, web_sys::ResizeObserver),
    >::new(move |entries: js_sys::Array, _| {
        let len = entries.length();
        if len > 0
            && let Ok(entry) = entries
                .get(len - 1)
                .dyn_into::<web_sys::ResizeObserverEntry>()
        {
            let rect = entry.content_rect();
            on_size(rect.width(), rect.height());
            return;
        }
        let rect = measured.get_bounding_client_rect();
        on_size(rect.width(), rect.height());
    });
    let observer = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()).ok()?;
    observer.observe(&element.0);
    Some(ResizeObserver {
        observer,
        _callback: callback,
    })
}

/// RAII mutation observer; disconnects on drop.
pub struct MutationObserver {
    observer: web_sys::MutationObserver,
    _callback: wasm_bindgen::closure::Closure<dyn FnMut()>,
}

impl Drop for MutationObserver {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

/// Observe attribute/child/subtree mutations, filtering attributes to
/// `attribute_filter`; `None` when the observer is unavailable.
pub fn observe_mutations(
    element: &Element,
    attribute_filter: &[&str],
    notify: impl Fn() + 'static,
) -> Option<MutationObserver> {
    let callback = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(notify);
    let native = web_sys::MutationObserver::new(callback.as_ref().unchecked_ref()).ok()?;
    let options = web_sys::MutationObserverInit::new();
    options.set_attributes(true);
    let filter = attribute_filter
        .iter()
        .map(|name| wasm_bindgen::JsValue::from_str(name))
        .collect::<js_sys::Array>();
    options.set_attribute_filter(&filter);
    options.set_child_list(true);
    options.set_subtree(true);
    native.observe_with_options(&element.0, &options).ok()?;
    Some(MutationObserver {
        observer: native,
        _callback: callback,
    })
}

/// Fallible `localStorage` read: `Err` when storage is missing or throws, so
/// callers can raise the preference-storage warning.
pub fn storage_get_checked(key: &str) -> Result<Option<String>, super::StorageError> {
    let storage = web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .ok_or(super::StorageError)?;
    storage.get_item(key).map_err(|_| super::StorageError)
}

/// Fallible `localStorage` write: `Err` when storage is missing or throws.
pub fn storage_set_checked(key: &str, value: &str) -> Result<(), super::StorageError> {
    let storage = web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .ok_or(super::StorageError)?;
    storage
        .set_item(key, value)
        .map_err(|_| super::StorageError)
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

pub fn has_pointer_capture(element: &Element, pointer_id: i32) -> bool {
    element.0.has_pointer_capture(pointer_id)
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

fn page_location() -> Result<web_sys::Location, String> {
    Ok(web_sys::window()
        .ok_or_else(|| "Browser window is unavailable.".to_owned())?
        .location())
}

fn location_deployment_prefix(location: &web_sys::Location) -> Result<&'static str, String> {
    let pathname = location.pathname().map_err(js_error)?;
    Ok(
        if pathname == "/boardstudio" || pathname.starts_with("/boardstudio/") {
            "/boardstudio/"
        } else {
            "/"
        },
    )
}

/// Deployment base path: `/boardstudio/` under the staged base, `/` elsewhere.
pub fn deployment_prefix() -> Result<String, String> {
    location_deployment_prefix(&page_location()?).map(str::to_owned)
}

/// Page-absolute URL for a staged asset path, honouring the deployment base.
pub fn resource_url(path: &str) -> Result<String, String> {
    let location = page_location()?;
    let prefix = location_deployment_prefix(&location)?;
    let origin = location.origin().map_err(js_error)?;
    Ok(format!("{origin}{prefix}{path}"))
}

/// Fetch a same-origin asset's bytes; `Err` on transport, HTTP, or read failure.
pub async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or_else(|| "Browser window is unavailable.".to_owned())?;
    let response: web_sys::Response = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(js_error)?
        .dyn_into()
        .map_err(|error| format!("Could not read asset {url}: {error:?}"))?;
    if !response.ok() {
        return Err(format!("Asset {url} unavailable ({})", response.status()));
    }
    let buffer = JsFuture::from(
        response
            .array_buffer()
            .map_err(|error| format!("Could not read asset {url}: {error:?}"))?,
    )
    .await
    .map_err(|error| format!("Could not read asset {url}: {error:?}"))?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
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

/// `crypto.randomUUID()` when the browser offers it; `None` otherwise.
/// Callers fall back to a clock-derived identity.
pub fn random_uuid() -> Option<String> {
    let crypto = js_sys::Reflect::get(
        &js_sys::global(),
        &wasm_bindgen::JsValue::from_str("crypto"),
    )
    .ok()?;
    let random_uuid = js_sys::Reflect::get(&crypto, &wasm_bindgen::JsValue::from_str("randomUUID"))
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    random_uuid.call0(&crypto).ok()?.as_string()
}

/// Async hardware-backed `crypto.subtle.digest("SHA-256", bytes)` hex digest,
/// returning `None` outside secure contexts so callers can fall back cleanly.
pub async fn subtle_sha256_hex(bytes: &[u8]) -> Option<String> {
    use wasm_bindgen::JsValue;
    use wasm_bindgen_futures::JsFuture;

    let crypto = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("crypto")).ok()?;
    let subtle = js_sys::Reflect::get(&crypto, &JsValue::from_str("subtle")).ok()?;
    let digest_fn = js_sys::Reflect::get(&subtle, &JsValue::from_str("digest"))
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    // Copy into a JS-owned Uint8Array before `.await` so WASM linear-memory growth
    // cannot invalidate a view while the promise settles.
    let copy = js_sys::Uint8Array::new_with_length(u32::try_from(bytes.len()).ok()?);
    copy.copy_from(bytes);
    let promise: js_sys::Promise = digest_fn
        .call2(&subtle, &JsValue::from_str("SHA-256"), &copy)
        .ok()?
        .dyn_into()
        .ok()?;
    let buffer = JsFuture::from(promise).await.ok()?;
    let out = js_sys::Uint8Array::new(&buffer);
    if out.length() != 32 {
        return None;
    }
    let mut raw = [0u8; 32];
    out.copy_to(&mut raw);
    let mut hex = String::with_capacity(64);
    for byte in raw {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    Some(hex)
}

/// Percent-encode one URI path segment (`encodeURIComponent` semantics).
pub fn encode_uri_component(segment: &str) -> String {
    js_sys::encode_uri_component(segment)
        .as_string()
        .unwrap_or_default()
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
