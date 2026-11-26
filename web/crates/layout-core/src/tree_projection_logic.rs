//! Host-compatible tree projection for the Objects dock grouping.
//!
//! The production Objects tree (wasm) delegates to this module so the same
//! grouping runs under `cargo test` without a browser.

pub use boardstudio_web_ui_model::tree::{AcceptedSource, grouped_part_tree};
