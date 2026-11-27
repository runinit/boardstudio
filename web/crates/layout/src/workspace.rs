//! Public vertical-slice Layout workspace module.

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

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use crate::part_placement::ComponentPlacementAction;
pub use boardstudio_web_parts::parts::MatrixPlacementSource;
pub use cross_workspace::{
    ExportObjects, GuideControllerPickerPanel, GuideMatrixSetupPanel, PcbAddObjectControl,
    use_pcb_toolbar_parts,
};
pub use empty_board::EmptyBoardCanvas;
pub use input::{LayoutInput, focus_workbench_if_body, use_layout_input};
pub use runtime_providers::{LayoutRuntimeBundle, use_layout_runtime_providers};
#[cfg(test)]
pub(crate) use scene::scene_layers;
pub use view::LayoutWorkspace;
#[cfg(test)]
pub(crate) use view::anchor_readout_text;
