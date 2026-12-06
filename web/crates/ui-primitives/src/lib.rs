#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Leaf Dioxus UI primitives, icons, generic inspector/toolbar/dock chrome, and
//! target-agnostic DOM facade.
//!
//! Intentionally depends on zero BoardStudio workspace crates so pure UI widgets
//! compile at DAG depth 0 and never recompile on `core` or `runtime` edits.

pub mod dom;
pub use dom::DomEventListener;

pub mod inspector_primitives;
pub mod keyboard;
pub mod layer_dock;
pub mod stage_toolbar;
pub mod ui;
