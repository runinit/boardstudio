//! Relocated Layout page-suite browser tests (single page WASM test binary).
pub(crate) use crate::shell::notifications;
pub(crate) use crate::shell::router::Editor;
pub(crate) use boardstudio_core::model::{
    EditOperation, Part, Pose2, ProjectDoc, SceneDelta, Transform, Vec2,
};
pub(crate) use boardstudio_web_layout::anchor_badge;
pub(crate) use boardstudio_web_layout::canvas_interaction::{
    CanvasEvent, CanvasMode, GestureSeed, LayoutInteraction,
};
pub(crate) use boardstudio_web_layout::inspector;
pub(crate) use boardstudio_web_layout::layout_key_selection_actions;
pub(crate) use boardstudio_web_layout::objects;
pub(crate) use boardstudio_web_layout::workspace::{focus_workbench_if_body, use_layout_input};
pub(crate) use boardstudio_web_runtime::runtime::Runtime;
pub(crate) use boardstudio_web_ui_model::selection::{self, SelectionAdapter};
pub(crate) use boardstudio_web_ui_model::state::{
    AppearanceState, CompactPanelState, InstanceSelection, LayerVisibility,
    PreferenceStorageWarning, RelationHighlight, ResolvedAppearance, SetupGuideRequest, ThemeState,
    WorkspaceState,
};
pub(crate) use dioxus::prelude::*;
pub(crate) use std::collections::BTreeSet;
pub(crate) use std::rc::Rc;
pub(crate) use std::sync::Arc;
pub(crate) use web_sys::HtmlElement;

mod layout_anchor_badge_tests;
mod layout_canvas;
mod layout_field_preview_tests;
mod layout_input_tests;
mod layout_key_selection_actions_tests;
mod layout_layers_tests;
mod layout_remainder_tests;
mod layout_split_focus_tests;
mod layout_workspace;
mod test_mount_helpers;
