//! Layout's findings navigation request/source re-exports; UI lives in `ui_shared::findings_inspector`.
pub use boardstudio_web_ui_model::finding_navigation::{
    LayoutFindingRequest as Request, LayoutFindingSource as Source,
    target_has_live_layout_destination,
};
pub use boardstudio_web_ui_shared::findings_inspector::LayoutFindingsInspector;
