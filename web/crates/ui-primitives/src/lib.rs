#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Leaf Dioxus UI primitives, icons, generic inspector/toolbar/dock chrome, and
//! Dioxus DOM event adapters over [`boardstudio_web_dom`].
//!
//! Intentionally depends only on `boardstudio-web-dom` among BoardStudio
//! workspace crates so pure UI widgets compile near DAG depth 0 and never
//! recompile on `core` or `runtime` edits.

mod choice_popup;

pub mod dom;
pub use dom::DomEventListener;

pub mod inspector_primitives;
pub mod keyboard;
pub mod layer_dock;
pub mod tool_dock;
pub mod ui;
