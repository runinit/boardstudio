//! Platform ports the real `Runtime` uses. Wasm backends forward to browser
//! services, native backends are in-memory or unavailable. Both backends
//! export the same item names so `runtime` calls without `cfg`.
use std::future::Future;

/// Key-value persistence port (localStorage on wasm, a map natively).
pub trait Store {
    fn load(&self, key: &str) -> Option<String>;
    fn save(&self, key: &str, value: &str);
}

/// CAD compute transport port.
pub trait CadTransport {
    fn is_available(&self) -> bool;
}

/// Task-spawning port (`spawn_local` on wasm, a `LocalPool` natively).
pub trait Scheduler {
    fn spawn<F>(&self, task: F)
    where
        F: Future<Output = ()> + 'static;

    /// Drive spawned work synchronously. Delivery is already asynchronous on
    /// wasm so this is a no-op there; natively it runs the pool until it
    /// stalls so commands settle like the old synchronous test Runtime.
    fn pump(&self) {}
}

/// File download port (Blob/anchor on wasm, recorded natively).
pub trait Files {
    fn download(
        &self,
        filename: &str,
        bytes: &[u8],
        media_type: Option<&str>,
    ) -> Result<(), String>;
}

/// Render surface handle.
pub use boardstudio_web_host::dom::Element as Surface;

#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod backend;
#[cfg(not(target_arch = "wasm32"))]
#[path = "memory.rs"]
mod backend;

pub use backend::*;
