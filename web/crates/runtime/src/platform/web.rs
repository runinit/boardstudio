//! Wasm platform backends: the production browser services.
use super::{CadTransport, Files, Scheduler, Store};
use js_sys::{Array, Uint8Array};
use std::future::Future;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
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

/// Detached task spawn for UI hooks whose work must observe unmount itself:
/// `spawn_local` here, the polled detached queue natively.
pub fn spawn_detached(task: impl Future<Output = ()> + 'static) {
    spawn_local(task);
}
