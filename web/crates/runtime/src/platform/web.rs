//! Wasm platform backends: the production browser services.
use super::{CadTransport, Files, Scheduler, Store};
use js_sys::{Array, Float32Array, Function, Reflect, Uint8Array};
use std::cell::RefCell;
use std::future::Future;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Blob, BlobPropertyBag, HtmlAnchorElement, Url};

/// Production project identity from `crypto.randomUUID`.
pub use boardstudio_web_host::browser::browser_uuid as new_unique_id;
/// The production CAD worker client.
pub use boardstudio_web_host::cad_worker::CadWorker;
/// The production document store: IndexedDB-backed `BrowserStore`.
pub use boardstudio_web_host::host::{
    BrowserStore as DocumentStore, PersistError, SaveError, SavedProject, StorageSession,
    StorageToken,
};
/// The browser file picker handle behind [`Runtime::import_file`](crate::runtime::Runtime::import_file).
pub use web_sys::File as UploadedFile;

impl Store for DocumentStore {
    fn load(&self, key: &str) -> Option<String> {
        boardstudio_web_host::dom::storage_get(key)
    }

    fn save(&self, key: &str, value: &str) {
        boardstudio_web_host::dom::storage_set(key, value);
    }
}

impl CadTransport for CadWorker {
    fn is_available(&self) -> bool {
        true
    }
}

/// `spawn_local` scheduler.
pub struct TaskScheduler;

impl TaskScheduler {
    pub fn new() -> Self {
        Self
    }
}

impl Default for TaskScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler for TaskScheduler {
    fn spawn<F>(&self, task: F)
    where
        F: Future<Output = ()> + 'static,
    {
        spawn_local(task);
    }
}

/// Blob/anchor downloads.
pub struct FileSink;

impl FileSink {
    pub fn new() -> Self {
        Self
    }
}

impl Default for FileSink {
    fn default() -> Self {
        Self::new()
    }
}

impl Files for FileSink {
    fn download(
        &self,
        filename: &str,
        bytes: &[u8],
        media_type: Option<&str>,
    ) -> Result<(), String> {
        let parts = Array::new();
        parts.push(&Uint8Array::from(bytes));
        let blob = if let Some(media_type) = media_type {
            let options = BlobPropertyBag::new();
            options.set_type(media_type);
            Blob::new_with_u8_array_sequence_and_options(&parts, &options)
                .map_err(|e| format!("{e:?}"))?
        } else {
            Blob::new_with_u8_array_sequence(&parts).map_err(|e| format!("{e:?}"))?
        };
        let url = Url::create_object_url_with_blob(&blob).map_err(|e| format!("{e:?}"))?;
        let result = (|| {
            let document = web_sys::window()
                .and_then(|w| w.document())
                .ok_or("document unavailable")?;
            let anchor = document
                .create_element("a")
                .map_err(|e| format!("{e:?}"))?
                .dyn_into::<HtmlAnchorElement>()
                .map_err(|e| format!("{e:?}"))?;
            anchor.set_href(&url);
            anchor.set_download(filename);
            let body = document.body().ok_or("document body unavailable")?;
            body.append_child(&anchor).map_err(|e| format!("{e:?}"))?;
            anchor.click();
            anchor.remove();
            Ok(())
        })();
        if result.is_ok() {
            spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(1_000).await;
                let _ = Url::revoke_object_url(&url);
            });
        } else {
            let _ = Url::revoke_object_url(&url);
        }
        result
    }
}

/// `request_animation_frame` handle; dropped after cancellation or delivery.
pub struct Frame {
    pub handle: i32,
    pub callback: wasm_bindgen::closure::Closure<dyn FnMut(f64)>,
}

impl Frame {
    pub fn cancel(self) {
        if let Some(window) = web_sys::window() {
            let _ = window.cancel_animation_frame(self.handle);
        }
    }
}

/// `beforeunload` guard while a save is in flight.
pub type BeforeUnload = wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>;

/// RAII timer handle for idle worker eviction; dropping cancels the timeout.
pub struct IdleTimer {
    _timeout: gloo_timers::callback::Timeout,
}

pub fn start_idle_timer(ms: u32, on_fire: impl FnOnce() + 'static) -> Option<IdleTimer> {
    Some(IdleTimer {
        _timeout: gloo_timers::callback::Timeout::new(ms, on_fire),
    })
}

/// RAII `document` `visibilitychange` listener; dropping removes the listener.
pub struct VisibilityListener {
    document: web_sys::Document,
    listener: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for VisibilityListener {
    fn drop(&mut self) {
        let _ = self.document.remove_event_listener_with_callback(
            "visibilitychange",
            self.listener.as_ref().unchecked_ref(),
        );
    }
}

pub fn is_document_hidden() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| document.hidden())
}

pub fn attach_visibility_hidden_listener(
    mut on_hidden: impl FnMut() + 'static,
) -> Option<VisibilityListener> {
    let document = web_sys::window().and_then(|window| window.document())?;
    let listener = Closure::<dyn FnMut(web_sys::Event)>::new(move |_event: web_sys::Event| {
        if is_document_hidden() {
            on_hidden();
        }
    });
    document
        .add_event_listener_with_callback("visibilitychange", listener.as_ref().unchecked_ref())
        .ok()?;
    Some(VisibilityListener { document, listener })
}

pub fn detach_before_unload(slot: &mut Option<BeforeUnload>) {
    if let Some(listener) = slot.take()
        && let Some(window) = web_sys::window()
    {
        let _ = window
            .remove_event_listener_with_callback("beforeunload", listener.as_ref().unchecked_ref());
    }
}

/// Wall-clock delay for polling loops and gesture coalescing.
pub async fn sleep(ms: u32) {
    gloo_timers::future::TimeoutFuture::new(ms).await;
}

/// Yield past the next browser paint frame before starting heavy synchronous work
/// (such as Case preview/CAD preparation) so newly mounted workspace chrome paints immediately.
///
/// Awaits two animation frames before yielding to a macrotask: the first `rAF`
/// runs *before* the current frame paints, so a single `rAF` + `setTimeout(0)`
/// can still fire inside the frame-1 paint window and block `raf2`.
pub async fn yield_for_paint() {
    struct RafGuard {
        handle: Option<i32>,
        _callback: Closure<dyn FnMut(f64)>,
    }
    impl Drop for RafGuard {
        fn drop(&mut self) {
            if let Some(handle) = self.handle.take()
                && let Some(window) = web_sys::window()
            {
                let _ = window.cancel_animation_frame(handle);
            }
        }
    }
    async fn next_frame(window: &web_sys::Window) {
        let (tx, rx) = futures_channel::oneshot::channel::<()>();
        let tx = RefCell::new(Some(tx));
        let callback = Closure::<dyn FnMut(f64)>::new(move |_ts: f64| {
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(());
            }
        });
        if let Ok(handle) = window.request_animation_frame(callback.as_ref().unchecked_ref()) {
            let mut guard = RafGuard {
                handle: Some(handle),
                _callback: callback,
            };
            let _ = rx.await;
            guard.handle = None;
        }
    }
    if let Some(window) = web_sys::window() {
        next_frame(&window).await;
        next_frame(&window).await;
    }
    gloo_timers::future::TimeoutFuture::new(0).await;
}

/// Detached task spawn for UI hooks whose work must observe unmount itself:
/// `spawn_local` here, the polled detached queue natively.
pub fn spawn_detached(task: impl Future<Output = ()> + 'static) {
    spawn_local(task);
}

/// The production runtime restores the last active project on boot.
pub const RESTORE_ACTIVE_PROJECT: bool = true;

/// Deployment base path: `/boardstudio/` under the staged base, `/` elsewhere.
pub fn deployment_prefix() -> Result<&'static str, String> {
    let path = web_sys::window()
        .ok_or("window unavailable")?
        .location()
        .pathname()
        .map_err(|e| format!("{e:?}"))?;
    Ok(
        if path == "/boardstudio" || path.starts_with("/boardstudio/") {
            "/boardstudio/"
        } else {
            "/"
        },
    )
}

/// Page-absolute URL for a staged asset path, honouring the deployment base.
pub fn resource_url(path: &str) -> Result<String, String> {
    let origin = web_sys::window()
        .ok_or("window unavailable")?
        .location()
        .origin()
        .map_err(|e| format!("{e:?}"))?;
    Ok(format!("{origin}{}{path}", deployment_prefix()?))
}

/// Open the document store: the scoped production database when restoring,
/// an isolated test database otherwise.
pub fn open_document_store(restore_active_project: bool) -> Result<DocumentStore, String> {
    let prefix = deployment_prefix()?;
    let store = if restore_active_project {
        DocumentStore::scoped(if prefix == "/" { "root" } else { "boardstudio" })
    } else {
        DocumentStore::new(format!("boardstudio-test-{}", new_unique_id()?))
    }
    .map_err(|e| e.to_string())?;
    Ok(store)
}

/// The production CAD worker client over the staged worker entry.
pub fn new_cad_worker() -> Result<CadWorker, String> {
    let url = resource_url("assets/cad-worker/entry.js")?;
    CadWorker::new(&url).map_err(|error| error.to_string())
}

/// Reserve one logical core for the page and cap the number of CAD WASM instances.
pub fn cad_pool_size() -> usize {
    let cores = web_sys::window().map_or(2.0, |window| window.navigator().hardware_concurrency());
    (cores as usize).saturating_sub(1).clamp(1, 3)
}

/// Warn on `beforeunload` while `should_warn` holds; the slot owns the listener.
pub fn arm_before_unload(
    slot: &RefCell<Option<BeforeUnload>>,
    should_warn: impl Fn() -> bool + 'static,
) {
    if let Some(window) = web_sys::window() {
        let listener = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
            if should_warn() {
                event.prevent_default();
                let _ = Reflect::set(event.as_ref(), &"returnValue".into(), &JsValue::TRUE);
            }
        });
        if window
            .add_event_listener_with_callback("beforeunload", listener.as_ref().unchecked_ref())
            .is_ok()
        {
            *slot.borrow_mut() = Some(listener);
        }
    }
}

/// Register the release service worker; test servers do not stage it, so the
/// caller only arms this outside tests.
pub fn spawn_offline_registration(
    scheduler: &TaskScheduler,
    scope: &'static str,
    on_error: impl FnOnce(String) + 'static,
) {
    scheduler.spawn(async move {
        if let Err(error) = boardstudio_web_host::host::register_offline(scope).await {
            on_error(format!("{error:?}"));
        }
    });
}

/// Request an animation frame running `callback`; `Ok(None)` never happens on
/// this backend, it only mirrors the native no-op.
pub fn request_frame(callback: impl FnMut(f64) + 'static) -> Result<Option<Frame>, String> {
    let callback = Closure::<dyn FnMut(f64)>::new(callback);
    let handle = web_sys::window()
        .ok_or_else(|| "window unavailable".to_owned())
        .and_then(|window| {
            window
                .request_animation_frame(callback.as_ref().unchecked_ref())
                .map_err(|e| format!("{e:?}"))
        })?;
    Ok(Some(Frame { handle, callback }))
}

/// Confirm a project switch, validating the incoming document and warning
/// about unsaved work or discarded form drafts.
pub fn confirm_project_replacement(
    document: &boardstudio_model::model::ProjectDoc,
    model: &boardstudio_application::ReadModel,
) -> Result<(), String> {
    use boardstudio_application::{CoreEngine, Durability};
    CoreEngine::validate_open(document)?;
    if matches!(model.durability, Durability::Saving { .. }) {
        return Err("Save the current keyboard before switching projects.".into());
    }
    let save_failed = matches!(model.durability, Durability::Failed { .. });
    if model.accepted.is_none() && !save_failed {
        return Ok(());
    }
    let message = if save_failed {
        format!(
            r#"Open "{}"? Your latest edits could not be saved and will be discarded."#,
            document.name
        )
    } else {
        format!(
            r#"Open "{}"? Uncommitted form drafts will be discarded."#,
            document.name
        )
    };
    let confirmed = web_sys::window()
        .and_then(|window| window.confirm_with_message(&message).ok())
        .unwrap_or(false);
    confirmed
        .then_some(())
        .ok_or_else(|| "Project switch canceled; your current work was kept.".into())
}

/// Byte length reported by a picked file, for the archive size guard.
pub fn file_byte_length(file: &UploadedFile) -> f64 {
    file.size()
}

/// Read a picked file into memory for archive import.
pub async fn read_file_bytes(file: UploadedFile) -> Result<Vec<u8>, String> {
    let buffer = JsFuture::from(file.array_buffer())
        .await
        .map_err(|error| format!("Import read failed: {error:?}"))?;
    Ok(Uint8Array::new(&buffer).to_vec())
}

async fn decode_model(
    name: &str,
    bytes: &[u8],
) -> Result<crate::model_delivery::MeshArrays, String> {
    use boardstudio_web_host::dom::js_error;
    use boardstudio_web_host::renderer_host::renderer_module_js;
    let module = renderer_module_js().await?;
    let decoder = Reflect::get(&module, &JsValue::from_str(name))
        .map_err(js_error)?
        .dyn_into::<Function>()
        .map_err(js_error)?;
    let mesh = decoder
        .call1(&module, &Uint8Array::from(bytes))
        .map_err(js_error)?;
    let array = |attribute: &str| Reflect::get(&mesh, &attribute.into()).map_err(js_error);
    let floats = |value: JsValue| {
        value
            .dyn_into::<Float32Array>()
            .map(|array| array.to_vec())
            .map_err(js_error)
    };
    let colors = array("colors")?;
    let colors = (!colors.is_null() && !colors.is_undefined())
        .then(|| floats(colors))
        .transpose()?;
    Ok(crate::model_delivery::MeshArrays {
        positions: floats(array("positions")?)?,
        normals: floats(array("normals")?)?,
        colors,
        step_bounds: None,
        vendor_step: None,
    })
}

/// Decode STL bytes through the renderer module shared with viewport mounts.
pub async fn decode_stl(bytes: Vec<u8>) -> Result<crate::model_delivery::MeshArrays, String> {
    decode_model("decodeStl", &bytes).await
}

/// Decode WRL bytes through the renderer module shared with viewport mounts.
pub async fn decode_wrl(bytes: Vec<u8>) -> Result<crate::model_delivery::MeshArrays, String> {
    decode_model("decodeWrl", &bytes).await
}

/// One-shot save gates are native-only; the browser suite gates saves through
/// the in-process adapters instead.
#[cfg(any(test, feature = "test-support"))]
pub fn hold_next_save(_store: &DocumentStore) {
    panic!("one-shot save gates are native-only");
}

/// One-shot save gates are native-only; the browser suite gates saves through
/// the in-process adapters instead.
#[cfg(any(test, feature = "test-support"))]
pub fn fail_next_save(_store: &DocumentStore, _reason: String) {
    panic!("one-shot save gates are native-only");
}

/// One-shot save gates are native-only; the browser suite gates saves through
/// the in-process adapters instead.
#[cfg(any(test, feature = "test-support"))]
pub fn save_entered(_store: &DocumentStore) -> bool {
    panic!("one-shot save gates are native-only");
}

/// One-shot save gates are native-only; the browser suite gates saves through
/// the in-process adapters instead.
#[cfg(any(test, feature = "test-support"))]
pub fn release_save(_store: &DocumentStore) {
    panic!("one-shot save gates are native-only");
}

/// One-shot save gates are native-only; the browser suite gates saves through
/// the in-process adapters instead.
#[cfg(any(test, feature = "test-support"))]
pub fn saved_document(
    _store: &DocumentStore,
    _project_id: &str,
) -> Option<boardstudio_model::model::ProjectDoc> {
    panic!("one-shot save gates are native-only");
}
