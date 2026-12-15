#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! UI vocabulary shared by the page's presentation crates: tree contexts, selection,
//! workspace and view state, and canvas interaction ownership. Feature crates depend
//! on this crate instead of on each other or on the page shell, so it holds types and
//! small helpers only; an edit here recompiles every presentation crate.
//!
//! Every module compiles on all targets against the real `Runtime` and the
//! `host::dom` facade; unit tests run under `cargo test`.

// Presentation code addresses the runtime as `crate::runtime`, as in the page bin.
pub(crate) use boardstudio_web_runtime::case_generation_lifecycle;
pub(crate) use boardstudio_web_runtime::runtime;

pub mod assembly_recipes;
pub mod bounds;
pub use bounds::Bounds2;
pub mod finding_navigation;
pub mod handoffs;
pub mod instance_selection;
pub mod mechanical_export;
pub mod owner;
pub use owner::ScopedOwner;
pub mod parts_state;
pub mod physical_setup;
pub mod scope_transition;
pub mod setup_guide;
pub mod socket;
pub mod spacing_ghost;
pub mod split_focus;
pub mod state;
pub mod store;
pub use store::{AppStore, try_use_app_store, use_app_store};
pub use store::{PtrArc, PtrRc};
pub mod transform_feedback;
pub mod tree;
pub mod wiring;

pub mod selection;
pub mod svg_coordinates;

mod workspace;
pub use workspace::Workspace;

/// ZMK release targeted by the firmware tooling.
pub const ZMK_TARGET_VERSION: &str = "ZMK v0.3.0";
