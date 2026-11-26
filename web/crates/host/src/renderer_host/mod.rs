//! Packaged renderer initialization and lifetime of a canvas attachment.
//!
//! The backend is selected by target (`web.rs` on wasm32, `inert.rs`
//! natively); both expose the same item names so viewport code calls without
//! `cfg`. Scene packets cross the boundary as `serde_json::Value`; only the
//! wasm backend converts them to JS values.
#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod backend;
#[cfg(not(target_arch = "wasm32"))]
#[path = "inert.rs"]
mod backend;

pub use backend::*;

#[derive(Debug, PartialEq, Eq)]
pub enum RendererStatus {
    ContextLost,
    ContextRestored,
    Error(String),
}

pub(crate) type Status = std::rc::Rc<dyn Fn(RendererStatus)>;

#[cfg(target_arch = "wasm32")]
pub use crate::browser::js_error;
