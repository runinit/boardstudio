//! Combined Library, Keymap, Keycaps, Export, and Setup Guide workspaces.
//!
//! Pure projection, bounds, rename-admission, keycap-fit, keymap-edit,
//! setup-guide state, and settings modules compile natively so their unit tests
//! run under `cargo test`; Dioxus views and the 3D assembly viewer stay
//! `wasm32`-only.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code, unused_imports))]

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) use boardstudio_web_runtime::runtime;

#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_ui_model::state::*;

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) mod demo_projects;
#[cfg(target_arch = "wasm32")]
pub mod library;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) mod project_name;

#[cfg(any(target_arch = "wasm32", test))]
pub mod design_toolbar;
#[cfg(target_arch = "wasm32")]
pub mod export_workspace;
#[cfg(any(target_arch = "wasm32", test))]
pub mod keycaps_workspace;
#[cfg(any(target_arch = "wasm32", test))]
pub mod keymap_workspace;
#[cfg(any(target_arch = "wasm32", test))]
pub mod setup;
#[cfg(target_arch = "wasm32")]
pub mod zmk_firmware_export;

pub mod binding;
pub mod encoder;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) mod layer_edit;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) mod macro_edit;

#[cfg(target_arch = "wasm32")]
pub mod keymap;

#[cfg(all(not(target_arch = "wasm32"), test))]
pub mod keymap {
    #[path = "view.rs"]
    mod view;
    #[path = "view_controls.rs"]
    mod view_controls;

    pub use view::{KeymapKey, KeymapView, project};
    pub use view_controls::{fit_camera, selected_bounds};
}

pub(crate) mod keycap_support;
pub mod keycaps_scene;

#[cfg(any(target_arch = "wasm32", test))]
pub mod keycaps_finding_marker;
#[cfg(any(target_arch = "wasm32", test))]
pub mod keycaps_fit;
#[cfg(any(target_arch = "wasm32", test))]
pub mod keycaps_navigation;
#[cfg(any(target_arch = "wasm32", test))]
pub mod keycaps_settings;
#[cfg(target_arch = "wasm32")]
pub mod keycaps_viewer;

#[cfg(target_arch = "wasm32")]
pub use export_workspace::ExportWorkspace;
#[cfg(target_arch = "wasm32")]
pub use keycaps_workspace::KeycapsWorkspace;
#[cfg(target_arch = "wasm32")]
pub use keymap_workspace::{ActiveLayer, KeymapWorkspace, use_active_layer_provider};
#[cfg(target_arch = "wasm32")]
pub use setup::{
    ProjectSetupGuide, SetupGuideController, SetupGuideControllerInput, SetupGuideFeaturePanels,
    SetupHardwarePreview, SetupWorkspaceState, activate_stage, focus_settings, read_preferences,
    reveal_panels, use_keyboard_creation, use_setup_guide_controller, use_setup_workspace_state,
    write_preferences,
};
