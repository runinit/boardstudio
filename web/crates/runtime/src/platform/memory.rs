//! Native platform backends: in-memory or unavailable.
use super::{CadTransport, Files, Scheduler, Store};
use std::{cell::RefCell, collections::HashMap, future::Future};

/// In-memory key-value store.
pub struct MemoryStore {
    inner: RefCell<HashMap<String, String>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self {
            inner: RefCell::new(HashMap::new()),
        }
    }
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl Store for MemoryStore {
    fn load(&self, key: &str) -> Option<String> {
        self.inner.borrow().get(key).cloned()
    }

    fn save(&self, key: &str, value: &str) {
        self.inner
            .borrow_mut()
            .insert(key.to_owned(), value.to_owned());
    }
}

/// CAD is unavailable natively (renderer/CAD stay browser-only).
pub struct UnavailableCad;

impl CadTransport for UnavailableCad {
    fn is_available(&self) -> bool {
        false
    }
}

/// Native scheduler stub; A2 drives this with a `LocalPool`.
pub struct MemoryScheduler;

impl Scheduler for MemoryScheduler {
    fn spawn<F>(&self, _task: F)
    where
        F: Future<Output = ()> + 'static,
    {
    }
}

/// Native file sink; downloads are browser-only.
pub struct MemoryFiles;

impl Files for MemoryFiles {
    fn download(&self, _filename: &str, _bytes: &[u8]) {}
}
