//! Public vertical-slice Layout workspace module.

mod assembly_3d;
mod canvas;
mod canvas_adapter;
mod context_summary;
mod cross_workspace;
mod empty_board;
mod input;
mod pending_picks;
mod runtime_providers;
mod scene;
mod selection_handlers;
mod view;

#[cfg(feature = "test-support")]
pub mod test_support;

pub use crate::part_placement::ComponentPlacementAction;
pub use boardstudio_web_parts::parts::MatrixPlacementSource;
pub use cross_workspace::{
    ExportObjects, GuideControllerPickerPanel, GuideMatrixSetupPanel, PcbAddObjectControl,
    PcbCommandToolbar,
};
pub use empty_board::EmptyBoardCanvas;
pub use input::{LayoutInput, focus_workbench_if_body, use_layout_input};
pub use runtime_providers::{LayoutRuntimeBundle, use_layout_runtime_providers};
pub use view::LayoutWorkspace;
