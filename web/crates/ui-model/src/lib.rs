//! UI vocabulary shared by the page's presentation crates: tree contexts, selection,
//! workspace and view state, and canvas interaction ownership. Feature crates depend
//! on this crate instead of on each other or on the page shell, so it holds types and
//! small helpers only; an edit here recompiles every presentation crate.
//!
//! Browser-only modules are `wasm32`-only; the rest also compile natively so their
//! unit tests run under `cargo test`.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code, unused_imports))]

// Presentation code addresses the runtime as `crate::runtime`, as in the page bin.
pub(crate) use boardstudio_web_runtime::case_generation_lifecycle;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_runtime::runtime;

pub mod finding_navigation;
pub mod handoffs;
pub mod instance_selection;
pub mod owner;
pub use owner::ScopedOwner;
pub mod physical_setup;
pub mod scope_transition;
pub mod setup_guide;
pub mod spacing_ghost;
pub mod split_focus;
pub mod state;
pub mod store;
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub use store::{AppStore, try_use_app_store, use_app_store};
pub use store::{PtrArc, PtrRc};
pub mod transform_feedback;
pub mod tree;
pub mod wiring;

#[cfg(target_arch = "wasm32")]
pub mod selection;
#[cfg(target_arch = "wasm32")]
pub mod svg_coordinates;

mod workspace;
pub use workspace::Workspace;
