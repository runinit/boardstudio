#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

//! The Case workspace: workspace container (`workspace`), case viewer,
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
pub(crate) use boardstudio_web_runtime::{case_preview, model_delivery, runtime};
pub(crate) use boardstudio_web_ui_model::selection;
pub(crate) use boardstudio_web_ui_model::state::*;

pub(crate) mod objects {
    pub use boardstudio_web_ui_model::tree::context_for_part;
    pub use boardstudio_web_ui_model::tree::{TreeContext, resolve_selection};
}

pub(crate) mod parts {
    pub use boardstudio_web_catalogue::bundled::load_mounting_hole_definition;
}

pub use boardstudio_web_ui_shared::case_display;
pub mod battery_height_map_overlay;
pub mod case_generation_admission;
pub mod case_gesture_math;
mod case_handles;
mod case_live_preview;
pub mod closure_clearance;
mod draft_mesh;
pub mod mechanical_pair;
pub mod mechanical_projection;
pub mod mechanical_rules;

pub mod cad_presentation;
pub use boardstudio_web_ui_shared::viewport_3d::assembly_layers as case_assembly_layers;
mod case_collision;
pub mod case_preview_lifecycle;
pub mod case_selection;
mod case_viewport;
mod mechanical_fits;
mod mechanical_layers;
mod mechanical_profiles;
pub mod mechanical_settings;
pub(crate) mod parametric_preview;
mod placement_types;
#[cfg(test)]
pub(crate) mod test_support;
pub mod workspace;
/// The shared 3D viewer now lives in `ui-shared`; Case selection state and
/// the typed Case edit handles stay here and are re-exported alongside it so
/// existing `shared_viewer::…` paths in the page shell keep resolving.
pub mod shared_viewer {
    pub use boardstudio_web_ui_shared::viewport_3d::*;

    pub use crate::case_handles::{ViewerHandle, ViewerHandleTarget};
    pub use crate::case_viewport::{CaseSelection, LayerSelection};
    pub(crate) use crate::case_viewport::{CaseViewport, CaseViewportSource};
}
pub(crate) use boardstudio_web_ui_shared::viewport_3d::camera as viewport_camera;

/// Canonical `MechanicalTarget` and owner ID for a board or physical instance.
pub(crate) fn mechanical_target_for_parts(
    board_id: &str,
    instance_id: Option<&str>,
) -> (
    boardstudio_core_mechanical::mechanical::change::MechanicalTarget,
    String,
) {
    use boardstudio_core_mechanical::mechanical::change::MechanicalTarget::{Board, Instance};
    match instance_id {
        Some(instance_id) => (
            Instance {
                instance_id: instance_id.to_owned(),
            },
            instance_id.to_owned(),
        ),
        None => (
            Board {
                board_id: board_id.to_owned(),
            },
            board_id.to_owned(),
        ),
    }
}

/// Canonical `MechanicalTarget` and owner ID for an active workspace [`Scope`].
pub(crate) fn mechanical_target_for_scope(
    scope: &boardstudio_application::Scope,
) -> (
    boardstudio_core_mechanical::mechanical::change::MechanicalTarget,
    String,
) {
    mechanical_target_for_parts(&scope.board_id, scope.instance_id.as_deref())
}

/// Canonical `MechanicalTarget` for a physical board instance.
pub(crate) fn mechanical_target_for_instance(
    instance_id: &str,
) -> boardstudio_core_mechanical::mechanical::change::MechanicalTarget {
    mechanical_target_for_parts("", Some(instance_id)).0
}
