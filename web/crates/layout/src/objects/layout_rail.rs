//! Shared Layout transform-rail types and token/gesture helpers for the
//! selected matrix, row, column, key or independent part. Pure gesture math
//! lives in `layout_core::rail_gesture`.

mod feedback;
mod tokens;
mod types;

pub(super) use feedback::raise_toast;
pub(super) use tokens::glyph;
pub(super) use types::GLYPH_ANCHOR;
pub use types::{
    LayoutTransformRuntime, LayoutTransformTool, RailDeleteAction, RailTarget, ToolActivation,
    activate_transform_tool, part_world_top_offset,
};
