//! Shared Layout transform-rail types and token helpers for the selected
//! matrix, row, column, key or independent part.

mod types;

pub use types::{
    LayoutTransformRuntime, LayoutTransformTool, ToolActivation, activate_transform_tool,
};
