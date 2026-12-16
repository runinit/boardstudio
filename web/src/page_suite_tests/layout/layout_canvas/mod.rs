//! Relocated Layout canvas browser rendering tests backed by `boardstudio-web-layout/test-support`.
pub(super) use super::*;
pub(super) use boardstudio_web_layout::workspace::test_support::{
    LayoutCanvasScene as Scene, SceneHighlights, SceneLayers, SceneSource, SceneViewport,
    one_key_matrix, one_key_scene, part_content_render_count, render_count, scene, switch_document,
};
pub(super) use boardstudio_web_ui_model::split_focus::SplitHalf;

mod screen_chrome_render_tests;
mod tests;
