//! Wasm platform backends; A2 forwards these to the browser services.
use super::{CadTransport, Files, Scheduler, Store};
use std::future::Future;

/// IndexedDB-backed store (A2 forwards to `BrowserStore`).
pub struct WebStore;

impl Store for WebStore {
    fn load(&self, _key: &str) -> Option<String> {
        None
    }

    fn save(&self, _key: &str, _value: &str) {}
}

/// Worker-pool transport (A2 forwards to the CAD worker pool).
pub struct WebCadTransport;

impl CadTransport for WebCadTransport {
    fn is_available(&self) -> bool {
        false
    }
}

/// `spawn_local` scheduler.
pub struct WebScheduler;

impl Scheduler for WebScheduler {
    fn spawn<F>(&self, task: F)
    where
        F: Future<Output = ()> + 'static,
    {
        wasm_bindgen_futures::spawn_local(task);
    }
}

/// Blob/anchor downloads (A2 wires the download effect).
pub struct WebFiles;

impl Files for WebFiles {
    fn download(&self, _filename: &str, _bytes: &[u8]) {}
}
