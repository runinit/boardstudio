//! The Case workspace: workspace container (`workspace`), case viewer and bodies,
//! mechanical settings, closure clearance, and CAD presentation. The shared 3D viewer
//! (`<Viewport3D />`), case display preferences, and assembly layers live in
//! `boardstudio-web-ui-shared` below every workspace; this crate re-exports them
//! under their historical paths.
//!
//! Every module compiles on every target behind the `host::dom` and
//! `runtime::platform` facades; unit tests run under native `cargo test`.

// Modules keep the page bin's paths: `super::InstanceSelection`, `super::objects::TreeContext`,
// `crate::presentation::model_delivery`, `crate::runtime`.
pub(crate) use boardstudio_web_runtime::case_generation_lifecycle;
pub(crate) use boardstudio_web_runtime::{
    case_gesture_preview, case_preview, model_delivery, runtime,
};
pub(crate) use boardstudio_web_ui_model::selection;
pub(crate) use boardstudio_web_ui_model::state::*;

pub(crate) mod objects {
    pub use boardstudio_web_ui_model::tree::context_for_part;
    pub use boardstudio_web_ui_model::tree::{TreeContext, resolve_selection};
}

pub(crate) mod parts {
    pub use boardstudio_web_catalogue::bundled::load_mounting_hole_definition;
}

pub mod case_body_edit;
pub use boardstudio_web_ui_shared::case_display;
pub mod case_generation_admission;
pub mod case_gesture_math;
mod case_handles;
pub mod closure_clearance;
pub mod mechanical_pair;
pub mod mechanical_projection;
pub mod mechanical_rules;

pub mod cad_presentation;
pub use boardstudio_web_ui_shared::viewport_3d::assembly_layers as case_assembly_layers;
pub mod case_bodies;
mod case_collision;
pub mod case_controller;
pub mod case_preview_lifecycle;
pub mod case_selection;
mod case_viewport;
mod mechanical_fits;
mod mechanical_layers;
mod mechanical_profiles;
pub mod mechanical_settings;
mod pair_controls;
pub mod workspace;
/// The shared 3D viewer now lives in `ui-shared`; Case selection state and
/// the typed Case edit handles stay here and are re-exported alongside it so
/// existing `shared_viewer::…` paths in the page shell keep resolving.
pub mod shared_viewer {
    pub use boardstudio_web_ui_shared::viewport_3d::*;

    pub use crate::case_handles::{CaseMountTarget, ViewerHandle, ViewerHandleTarget};
    pub use crate::case_viewport::{
        BodySelection, CaseBodyEditDispatch, CaseBodyEditPortal, CaseSelection, LayerSelection,
    };
    pub(crate) use crate::case_viewport::{CaseViewport, CaseViewportSource};
}
pub(crate) use boardstudio_web_ui_shared::viewport_3d::camera as viewport_camera;
