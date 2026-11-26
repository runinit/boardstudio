//! The PCB workspace: the `PcbWorkspace` root, wiring, routed-board references,
//! module footprints and the module inspector, physical setup, layers, the PCB
//! scene, and the legacy firmware-position map.
//!
//! Every module compiles on all targets: browser-only behavior goes through
//! the `ui_shared::dom` facade, so unit tests run under `cargo test` unchanged.

// Modules keep the page bin's paths: `super::SelectionAdapter`, `crate::runtime`.
pub(crate) use board_reference_owner::{
    board_reference_owner_is_current, board_reference_owner_lineage_is_current,
    dispatch_board_reference_action, submit_board_reference_document,
};
pub(crate) use boardstudio_web_catalogue::physical_setup;
pub(crate) use boardstudio_web_runtime::firmware_position_projection;
pub(crate) use boardstudio_web_runtime::runtime;
pub(crate) use boardstudio_web_ui_model::selection::{
    self, SelectionAdapter, active_board_scope_matches,
};
pub(crate) use boardstudio_web_ui_model::state::*;
pub(crate) use boardstudio_web_ui_shared::footprint_graphics;
pub(crate) use boardstudio_web_ui_shared::{
    board_reference_effect, canvas_layers, model_asset_import,
};

pub mod connector_admission;
pub mod firmware_position_choices;
mod pcb_layer_inventory;
mod pcb_layer_projection;
pub mod pcb_physical_setup;

pub mod board_reference_owner;
pub mod firmware_positions;
pub mod pcb_board_reference;
pub mod pcb_layers;
pub mod pcb_module_footprints;
pub mod pcb_module_inspector;
pub mod pcb_scene;
pub mod pcb_wiring;
pub mod workspace;
