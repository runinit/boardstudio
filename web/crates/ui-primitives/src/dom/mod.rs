//! UI-facing DOM facade: re-exports [`boardstudio_web_dom`] and provides the
//! Dioxus event and mount adapters.
//!
//! The backend is selected by target (`web.rs` on wasm32, `inert.rs`
//! natively); both expose the same item names so UI code calls without `cfg`.
pub use boardstudio_web_dom::*;

#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod backend;
#[cfg(not(target_arch = "wasm32"))]
#[path = "inert.rs"]
mod backend;

pub use backend::*;
