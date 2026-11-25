//! The Layout workspace's features: the objects tree and its matrix, mirrored-pair, keycap
//! and alignment tools, outline versions and snapping, part placement, the layout viewer and
//! findings, the board and component inspectors, matrix relations, and the new-keyboard setup
//! guide. The Layout workspace container stays in the page shell.
//!
//! Browser-only modules are `wasm32`-only; transform, mirrored-pair, outline-setting and
//! setup-guide state logic also compiles natively so its unit tests run under `cargo test`.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code, unused_imports))]

// Shared imports keep the paths used by Layout's view and controller modules.
pub(crate) use crate as presentation;
#[cfg(target_arch = "wasm32")]
pub mod canvas_interaction;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_catalogue::matrix_setup_operation;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
pub(crate) use boardstudio_web_catalogue::matrix_setup_operation;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_layout_core::outline as outline_lifecycle;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_parts::parts;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_runtime::operation_outcomes;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_runtime::runtime;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
pub(crate) use boardstudio_web_runtime::runtime;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_ui_model::selection::{self, SelectionAdapter};
pub(crate) use boardstudio_web_ui_model::state::*;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_ui_model::svg_coordinates::{coordinates, coordinates_with_scale};
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_ui_shared::panels;

pub use boardstudio_web_layout_core::{
    anchor_badge, anchor_pick, canvas_projection, companion_placement, component_inspector,
    component_offset, inspector_types, keycap_resize, keycap_size_logic, layout_align_geometry,
    layout_align_logic, layout_rail_tool, layout_selection_kind, layout_toolbar_logic,
    matrix_preset_logic, matrix_relations, matrix_setup_logic, matrix_transform_lifecycle,
    matrix_transform_operation, mirror_existing_half, mirror_links, mirrored_pair_geometry,
    mirrored_pair_lifecycle, outline_settings, part_rail, screen_scale, setup_guide_state,
    tree_projection_logic,
};
mod findings_return;
pub mod outline;

#[cfg(target_arch = "wasm32")]
pub mod board_inspector;
#[cfg(target_arch = "wasm32")]
pub mod component_dispatch;
#[cfg(target_arch = "wasm32")]
pub mod inspector;
#[cfg(target_arch = "wasm32")]
pub mod layout_findings;
#[cfg(target_arch = "wasm32")]
pub mod layout_findings_state;
#[cfg(target_arch = "wasm32")]
pub mod layout_key_selection_actions;
#[cfg(target_arch = "wasm32")]
pub mod layout_matrix_relations;
pub mod objects;
#[cfg(target_arch = "wasm32")]
pub use boardstudio_web_layout_core::outline_snapping;
pub mod part_placement;
#[cfg(target_arch = "wasm32")]
pub mod setup_guide;

/// Distinguish a return to a previous owner from the original editing session.
#[cfg(any(target_arch = "wasm32", test))]
fn use_owner_generation<K: PartialEq + Clone + 'static>(key: &K) -> u64 {
    use dioxus::prelude::*;
    let mut previous = use_hook(|| CopyValue::new((key.clone(), 0_u64)));
    let mut state = previous.write();
    if &state.0 != key {
        *state = (key.clone(), state.1.wrapping_add(1));
    }
    state.1
}
