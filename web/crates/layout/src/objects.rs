mod add_matrix_surface;
mod existing_half;
mod keycap_size;
mod layout_align;
mod layout_anchor_pick;
mod layout_rail;
mod layout_rail_chrome;
mod layout_rail_menu;
mod layout_toolbar;
mod matrix_inspector;
mod matrix_preparation;
mod matrix_preset;
mod matrix_setup;
mod matrix_setup_controller;
mod matrix_setup_fields;
mod matrix_transform;
mod mirrored_pair;
mod shared_types;
#[cfg(test)]
mod test_fixtures;
mod workspace_state;

pub use add_matrix_surface::{AddMatrixMode, AddMatrixSurface};
pub use boardstudio_web_layout_core::layout_rail_tool::transform_tools;
pub use boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind;
pub use existing_half::{ExistingHalfController, ExistingHalfSetup, use_existing_half};
pub use keycap_size::{KeySizeControls, KeySizeState, use_key_size};
pub use layout_align::{AlignCommand, AlignReference, LayoutAlignState, use_canvas_align};
pub use layout_anchor_pick::{AnchorPickOwner, LayoutAnchorPickOverlay};
pub use layout_rail::{
    LayoutRailOverlay, LayoutTransformRuntime, LayoutTransformTool, RailDeleteAction, RailTarget,
    ToolActivation, activate_transform_tool, part_world_top_offset,
};
pub use layout_rail_menu::{LayoutTransformActions, LayoutTransformToolbar};
pub(crate) use layout_toolbar::close_layout_command_menu;
pub(crate) use layout_toolbar::scope_choices as layout_scope_choices;
pub use layout_toolbar::{
    GestureSnapInputs, LayoutCanvasGridStyle, LayoutCommandMenu, LayoutCommandPill,
    LayoutSnapIntent, LayoutSnapSettings, LayoutToolbarConfig, LayoutToolbarDelete,
    LayoutToolbarParts, TreeCellAnchor, context_for_selection_kind, gesture_snap_inputs,
    layout_canvas_grid_style, snap_label as layout_snap_label, use_layout_toolbar_parts,
};
pub use matrix_inspector::{MatrixInspector, MatrixInspectorHandle, use_matrix_inspector};
pub use matrix_preset::{
    MatrixPreset, SwitchOrientation as MatrixSwitchOrientation, matrix_with_preset,
};
pub use matrix_setup::{
    MatrixPlacementInput, MatrixPlacementMove, MatrixPlacementSession, MatrixPlacementSource,
    MatrixSetup, MatrixSetupController, MatrixSetupCreateRequest, MatrixSetupOwner,
    MatrixSetupProjection, use_matrix_placement,
};
pub use matrix_setup_controller::use_matrix_setup;
pub use matrix_transform::{
    DepartureControl, MatrixTransformController, MatrixTransformInspector,
    MatrixTransformInspectorOwner, MatrixTransformProjection, SelectionDeleteControl,
    use_workspace_matrix_transform,
};
pub use mirrored_pair::{
    MirroredPairCanvasOverlay, MirroredPairCreated, MirroredPairMove, MirroredPairSession,
    use_mirrored_pair,
};
#[allow(unused_imports)]
use shared_types::focus_add_object;
pub use shared_types::{
    ScopedTreeContext, TreeContext, TreeNudgeRequest, TreeSelectRequest,
    component_context_for_finding_part, context_for_cell, context_for_part, context_label,
    matrix_id_for_context, matrix_visible_on_board, publish_layout_target, resolve_selection,
    stop_space_pan,
};
pub use workspace_state::{
    ComponentInspectorDraftEntry, ComponentInspectorDraftOwner, ComponentInspectorDrafts,
    LayoutWorkspaceState, use_layout_workspace_state,
};
