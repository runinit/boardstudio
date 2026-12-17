//! Shared Layout transform-rail types and token helpers for the selected
//! matrix, row, column, key or independent part.

mod feedback;
mod types;

pub(super) use feedback::raise_toast;
pub(super) use types::GLYPH_ANCHOR;
pub use types::{
    LayoutTransformRuntime, LayoutTransformTool, ToolActivation, activate_transform_tool,
    part_world_top_offset,
};
