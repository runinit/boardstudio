//! Outline planning, direct projection, and synchronous commit helpers.

pub use boardstudio_web_layout_core::outline::{
    self as planner, EditablePerimeter, OutlineAction, OutlineActionEnvelope, OutlineActionKind,
    OutlineDrawTool, OutlineFeedback, OutlinePointTarget, OutlineVersionChoice,
    OutlineVersionOwnership, PerimeterAnchor, active_outline, attach_connection_point,
    blocked_export_labels, connection_point_world, editable_perimeter, evaluate_outline_edit,
    gap_focus_camera, move_connection_point, outline_action_matches_saved_owner, outline_edit,
    outline_state, outline_version, target_ids, version_geometry,
};

pub(crate) mod inspector;
pub(crate) mod overlays;
pub(crate) mod state;

pub(crate) use inspector::OutlineContourPreview;
pub use inspector::OutlineVersionInspector;
pub use overlays::{OutlineDraftCanvasOverlay, OutlinePointCanvasOverlay};
pub use state::{
    OutlineCanvasUi, OutlineGeometryData, OutlineInspectorData, OutlineRuntimeHandle,
    OutlineSession, OutlineSettingsData, OutlineUiState, OutlineVersionUi, OutlineVersionsView,
    commit_outline_action, focus_outline_gap, outline_action_is_current, preview_outline_perimeter,
    project_outline_inspector, use_outline_state,
};
