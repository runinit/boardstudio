#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

//! Combined Library, Keymap, Keycaps, Export, and Setup Guide workspaces.
//!
//! Every module compiles on every target behind the `host::dom` and
//! `runtime::platform` facades; unit tests run under native `cargo test`.
pub(crate) use boardstudio_web_runtime::runtime;

pub(crate) use boardstudio_web_ui_model::state::*;

pub(crate) mod demo_projects;
pub mod library;
pub(crate) mod project_name;

pub mod export_workspace;
pub mod keycaps_workspace;
pub mod keymap_workspace;
pub mod setup;
pub mod zmk_firmware_export;

pub mod binding;
pub mod encoder;
pub(crate) mod layer_edit;
pub(crate) mod macro_edit;

pub mod keymap;

pub(crate) mod keycap_support;
pub mod keycaps_scene;

pub mod keycaps_finding_marker;
pub mod keycaps_fit;
pub mod keycaps_navigation;
pub mod keycaps_settings;

pub use export_workspace::ExportWorkspace;
pub use keycaps_workspace::KeycapsWorkspace;
pub use keymap_workspace::{ActiveLayer, KeymapWorkspace, use_active_layer_provider};
pub use setup::{
    ProjectSetupGuide, SetupGuideChromeInput, SetupHardwarePreview, activate_stage, focus_settings,
    read_preferences, reveal_panels, use_keyboard_creation, use_setup_guide_chrome,
    write_preferences,
};
