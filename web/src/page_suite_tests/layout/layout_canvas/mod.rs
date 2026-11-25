//! Relocated Layout canvas browser rendering tests backed by `boardstudio-web-layout/test-support`.
pub(super) use super::*;
pub(super) use boardstudio_web_layout::workspace::test_support::{
    LayoutCanvasScene as Scene, SceneHighlights, SceneLayers, SceneSource, SceneViewport,
    SpacingGhost, part_content_render_count, render_count,
};
pub(super) use boardstudio_web_ui_model::split_focus::SplitHalf;

mod ghost_tests;
mod screen_chrome_render_tests;
mod spacing_ghost_render_tests;
mod tests;
