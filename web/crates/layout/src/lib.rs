#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

//! The Layout workspace's features, canvas, input handling, objects tree, matrix/outline/part
//! inspectors, placement workflows, and vertical-slice `workspace` entrypoint.
//!
//! Every module compiles on all targets against the real `Runtime` and the
//! `host::dom` facade; unit tests run under `cargo test`.

// Shared imports keep the paths used by Layout's view and controller modules.
pub(crate) use crate as presentation;
pub mod canvas_interaction;
pub(crate) use boardstudio_web_catalogue::matrix_setup_operation;
pub(crate) use boardstudio_web_layout_core::outline as outline_lifecycle;
pub(crate) use boardstudio_web_parts::parts;
pub(crate) use boardstudio_web_runtime::operation_outcomes;
pub(crate) use boardstudio_web_runtime::runtime;
pub(crate) use boardstudio_web_ui_model::selection;
pub(crate) use boardstudio_web_ui_model::svg_coordinates::{coordinates, coordinates_with_scale};

pub use boardstudio_web_layout_core::{
    anchor_badge, anchor_pick, canvas_projection, companion_placement, component_inspector,
    component_offset, inspector_types, keycap_resize, keycap_size_logic, layout_align_geometry,
    layout_align_logic, layout_delete, layout_rail_tool, layout_selection_kind,
    layout_toolbar_logic, matrix_preset_logic, matrix_relations, matrix_setup_logic,
    matrix_transform_lifecycle, matrix_transform_operation, mirror_existing_half, mirror_links,
    mirrored_pair_geometry, mirrored_pair_lifecycle, outline_settings, part_rail, screen_scale,
    tree_projection_logic,
};
pub mod outline;
#[cfg(test)]
mod ported_suite;

pub mod board_inspector;
pub mod component_dispatch;
pub mod inspector;
pub mod layout_key_selection_actions;
pub mod layout_matrix_relations;
pub mod objects;
pub use boardstudio_web_layout_core::outline_snapping;
pub mod part_placement;
pub mod workspace;

/// Distinguish a return to a previous owner from the original editing session.
pub(crate) use boardstudio_web_ui_shared::use_owner_generation;
