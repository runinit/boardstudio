//! Public vertical-slice Layout workspace module.

mod board_panel;
mod canvas;
mod canvas_adapter;
mod cross_workspace;
mod empty_board;
mod input;
mod inspector_panel;
mod pending_picks;
mod runtime_providers;
mod scene;
mod selection_handlers;
mod types;
mod view;

#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(feature = "test-support", allow(clippy::unwrap_used))]
pub mod test_support;

pub use crate::part_placement::ComponentPlacementAction;
pub use boardstudio_web_ui_model::handoffs::MatrixPlacementSource;
pub use cross_workspace::GuideMatrixSetupPanel;
pub use empty_board::EmptyBoardCanvas;
pub use input::{LayoutInput, focus_workbench_if_body, use_layout_input};
pub use runtime_providers::{
    LayoutRuntimeBundle, LayoutRuntimeHandle, use_layout_runtime_providers,
};
#[cfg(test)]
pub(crate) use scene::scene_layers;
pub(crate) use scene::upright_svg_text_transform;
pub use view::LayoutWorkspace;
#[cfg(test)]
pub(crate) use view::anchor_readout_text;
