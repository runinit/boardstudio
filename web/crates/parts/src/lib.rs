#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

//! The Parts workspace root, component browser, definition details and naming, generator
//! settings, assemblies, custom and imported footprints, mechanical profiles and previews.
//!
//! Every module compiles on all targets: browser-only behavior goes through
//! the `ui_shared::dom` facade, so unit tests run under `cargo test` unchanged.

// Modules keep the page bin's paths: `super::SelectionAdapter`,
// `super::objects::TreeContext`,
// `crate::footprint_forms`, `crate::runtime`.
pub(crate) use crate as presentation;
pub(crate) use boardstudio_web_catalogue::matrix_setup_operation;
pub(crate) use boardstudio_web_runtime::runtime;
pub(crate) use boardstudio_web_runtime::{bundled_models, parts_preview};
pub(crate) use boardstudio_web_ui_model::state::*;
pub(crate) use boardstudio_web_ui_shared::footprint_graphics;
pub(crate) use boardstudio_web_ui_shared::model_asset_import;
pub(crate) mod objects {
    pub use crate::parts::MatrixPlacementSource;
    pub use boardstudio_web_ui_model::tree::{ScopedTreeContext, TreeContext, context_for_part};
}

pub(crate) mod part_placement {
    pub use boardstudio_web_ui_model::state::ComponentPlacementAction;
}

pub mod parts_assembly_preset_draft;
pub mod parts_custom_definition;
pub mod parts_generator_input;
pub mod parts_import_footprint;
#[path = "parts/mechanical_profile.rs"]
pub mod parts_mechanical_profile;
pub mod parts_new_component;
pub mod parts_view_generation;

#[path = "parts/preview_logic.rs"]
mod preview_logic;

mod workspace_logic;

pub mod parts;
pub mod workspace;
