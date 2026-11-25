//! Typed cross-workspace handoff values and project-scoped bridge handles.
//!
//! Feature crates read and dispatch these typed intents without introducing
//! workspace-to-workspace Cargo edges.
use crate::state::ComponentPlacementAction;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_model::model::{AssemblyDefinition, PartDefinition};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatrixPresetId {
    MxSolder,
    MxHotswap,
    ChocSolder,
    ChocHotswap,
    MxRgb,
    ChocRgb,
    MxHotswapRgb,
    ChocHotswapRgb,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitchOrientation {
    #[default]
    South,
    North,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MatrixPlacementSource {
    Preset(MatrixPresetId),
    Assembly {
        assembly: AssemblyDefinition,
        definitions: Vec<PartDefinition>,
    },
}

/// Typed destination for Parts → PCB mounted-module navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountedModuleDestination {
    pub scope: Scope,
    pub module_id: String,
    pub definition_id: String,
    pub snapshot_token: SnapshotToken,
    pub revision: u64,
}

/// Typed request for PCB / Parts / Setup Guide → Layout actions.
#[derive(Clone, Debug, PartialEq)]
pub enum PendingLayoutRequest {
    OpenMatrixSetup,
    PlaceComponent(ComponentPlacementAction),
    PlaceController,
    PlaceMatrixAssembly(MatrixPlacementSource),
    OpenOutline { scope: Scope, board_id: String },
}

/// Project-scoped bridge exposing Layout placement & matrix-setup actions to
/// Parts, PCB, and the Setup Guide without `parts -> layout` or `pcb -> layout`.
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub struct LayoutPlacementBridge {
    pub busy: dioxus::prelude::Signal<bool>,
    pub error: dioxus::prelude::Signal<Option<String>>,
    pub controller_placement_enabled: dioxus::prelude::Signal<bool>,
    pub controller_back: dioxus::prelude::Signal<Option<dioxus::prelude::EventHandler<()>>>,
    pub layout_target: dioxus::prelude::Signal<Option<String>>,
    pub can_open_matrix_setup: dioxus::prelude::Signal<bool>,
    pub on_place_component: dioxus::prelude::EventHandler<ComponentPlacementAction>,
    pub on_place_controller: dioxus::prelude::EventHandler<String>,
    pub on_choose_controller: dioxus::prelude::EventHandler<()>,
    pub on_place_assembly: dioxus::prelude::EventHandler<MatrixPlacementSource>,
    pub on_open_matrix_setup: dioxus::prelude::EventHandler<()>,
    pub on_board_placed: dioxus::prelude::EventHandler<()>,
}
