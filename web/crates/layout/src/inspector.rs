//! Layout inspector modules plus re-export of the shared Position inspector.
pub use boardstudio_web_ui_shared::position_inspector::PositionInspector as Inspector;

mod companion_placement;
mod layout_component_inspector;
pub use companion_placement::{
    CompanionPlacementAction, CompanionPlacementInspector, CompanionPlacementOwner,
    CompanionPlacementProjection,
};
pub use layout_component_inspector::{
    ComponentInspectorView, ComponentPositionAxis, LayoutComponentInspector,
    LayoutComponentInspectorAction, LayoutComponentInspectorLifetime,
    LayoutComponentInspectorOwner, LayoutComponentInspectorOwnerKey,
};
