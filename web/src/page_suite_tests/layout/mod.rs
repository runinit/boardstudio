//! Relocated Layout page-suite browser tests (single page WASM test binary).
//!
//! Only real focus/pointer/CTM/layout-geometry cases stay mounted here; the
//! non-DOM-geometry cases run natively as `boardstudio-web-layout`'s
//! `ported_suite`.
pub(crate) use boardstudio_core::model::{Pose2, ProjectDoc, SceneDelta, Transform, Vec2};
pub(crate) use boardstudio_web_layout::anchor_badge;
pub(crate) use boardstudio_web_layout::canvas_interaction::{
    CanvasEvent, CanvasMode, GestureSeed, LayoutInteraction,
};
pub(crate) use boardstudio_web_layout::workspace::{focus_workbench_if_body, use_layout_input};
pub(crate) use boardstudio_web_ui_model::state::RelationHighlight;
pub(crate) use dioxus::prelude::*;
pub(crate) use std::sync::Arc;

mod layout_canvas;
mod layout_input_tests;
mod mirror_workflow_browser_tests;
mod test_mount_helpers;
