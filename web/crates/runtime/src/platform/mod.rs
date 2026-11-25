//! Platform ports the real `Runtime` uses; A2 routes `runtime.rs` effects
//! through these. Wasm backends forward to browser services, native backends
//! are in-memory or unavailable. Minimal stubs for A1; no effect rewiring yet.
use std::future::Future;

/// Key-value persistence port.
pub trait Store {
    fn load(&self, key: &str) -> Option<String>;
    fn save(&self, key: &str, value: &str);
}

/// CAD compute transport port.
pub trait CadTransport {
    fn is_available(&self) -> bool;
}

/// Task-spawning port (`spawn_local` on wasm).
pub trait Scheduler {
    fn spawn<F>(&self, task: F)
    where
        F: Future<Output = ()> + 'static;
}

/// File download/upload port.
pub trait Files {
    fn download(&self, filename: &str, bytes: &[u8]);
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
