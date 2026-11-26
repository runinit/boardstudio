//! Relocated Layout page-suite browser tests (single page WASM test binary).
//!
//! Only real focus/pointer/CTM/layout-geometry cases stay mounted here; the
//! non-DOM-geometry cases run natively as `boardstudio-web-layout`'s
//! `ported_suite`.
pub(crate) use crate::shell::router::Editor;
pub(crate) use boardstudio_core::model::{Pose2, ProjectDoc, SceneDelta, Transform, Vec2};
pub(crate) use boardstudio_web_layout::anchor_badge;
pub(crate) use boardstudio_web_layout::canvas_interaction::{
    CanvasEvent, CanvasMode, GestureSeed, LayoutInteraction,
};
pub(crate) use boardstudio_web_layout::workspace::{focus_workbench_if_body, use_layout_input};
pub(crate) use boardstudio_web_runtime::runtime::Runtime;
pub(crate) use boardstudio_web_ui_model::selection::SelectionAdapter;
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

mod layout_canvas;
mod layout_input_tests;
mod layout_split_focus_tests;
mod test_mount_helpers;
