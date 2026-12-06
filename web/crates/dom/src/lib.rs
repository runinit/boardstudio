#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Target-agnostic, non-Dioxus DOM facade for shared element, listener,
//! observer, and storage helpers used across UI and host crates.
//!
//! The backend is selected by target (`web.rs` on wasm32, `inert.rs`
//! natively); both expose the same item names so callers compile without `cfg`.

#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod backend;
#[cfg(not(target_arch = "wasm32"))]
#[path = "inert.rs"]
mod backend;

pub use backend::*;

/// `localStorage` is missing or threw; callers raise the preference warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageError;
