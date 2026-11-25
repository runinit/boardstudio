//! The Parts workspace root, component browser, definition details and naming, generator
//! settings, assemblies, custom and imported footprints, mechanical profiles and previews.
//!
//! Browser-only modules are `wasm32`-only; definition, naming, preset, profile,
//! generator-input and workspace admission logic also compile natively so their unit tests
//! run under `cargo test`.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code, unused_imports))]

// Modules keep the page bin's paths: `super::SelectionAdapter`,
// `super::objects::TreeContext`,
// `crate::footprint_forms`, `crate::runtime`.
pub(crate) use crate as presentation;
pub(crate) use boardstudio_web_catalogue::matrix_setup_operation;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_runtime::runtime;
pub(crate) use boardstudio_web_runtime::{bundled_models, parts_preview};
pub(crate) use boardstudio_web_ui_model::state::*;
pub(crate) use boardstudio_web_ui_shared::footprint_graphics;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_ui_shared::model_asset_import;
pub(crate) mod objects {
    #[cfg(target_arch = "wasm32")]
    pub use crate::parts::MatrixPlacementSource;
    pub use boardstudio_web_ui_model::tree::{ScopedTreeContext, TreeContext, context_for_part};
}

pub(crate) mod part_placement {
    pub use boardstudio_web_ui_model::state::ComponentPlacementAction;
}

pub mod parts_assembly_preset_draft;
pub mod parts_custom_definition;
pub mod parts_generator_input;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub mod parts_import_footprint;
#[path = "parts/mechanical_profile.rs"]
pub mod parts_mechanical_profile;
pub mod parts_new_component;
pub mod parts_view_generation;

#[path = "parts/preview_logic.rs"]
mod preview_logic;

mod workspace_logic;

#[cfg(target_arch = "wasm32")]
pub mod parts;
#[cfg(target_arch = "wasm32")]
pub mod workspace;

// Native catalogue/detail projection tests exercise host-compatible logic modules.
#[cfg(all(not(target_arch = "wasm32"), test))]
mod parts {
    #[path = "add_object_logic.rs"]
    mod add_object_logic;

    #[path = "details_logic.rs"]
    mod details_logic;

    #[path = "modules_catalogue_logic.rs"]
    mod modules_catalogue_logic;
}
