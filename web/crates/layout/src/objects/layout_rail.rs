//! The Layout canvas rail: labelled handle tokens over the selected matrix, row, column, key or
//! independent part. One overlay renders the rail and routes pointer drags through
//! [`LayoutInteraction`](crate::canvas_interaction::LayoutInteraction) into `CanvasInteraction`;
//! pure gesture math lives in `layout_core::rail_gesture`.

mod feedback;
mod interaction;
mod tokens;
mod types;
mod view;

pub(super) use feedback::raise_toast;
pub(super) use tokens::glyph;
pub(super) use types::GLYPH_ANCHOR;
pub use types::{
    LayoutTransformRuntime, LayoutTransformTool, RailDeleteAction, RailTarget, ToolActivation,
    activate_transform_tool, part_world_top_offset,
};
pub use view::LayoutRailOverlay;
