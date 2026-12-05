//! Typed cross-workspace handoff values and project-scoped bridge handles.
//!
//! Feature crates read and dispatch these typed intents without introducing
//! workspace-to-workspace Cargo edges.
use crate::state::ComponentPlacementAction;
use boardstudio_model::model::{AssemblyDefinition, PartDefinition};

pub use boardstudio_web_catalogue::matrix_setup_operation::MatrixSetupPreset as MatrixPresetId;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitchOrientation {
    #[default]
    South,
    North,
}

impl SwitchOrientation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::South => "south",
            Self::North => "north",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MatrixPlacementSource {
    Preset(MatrixPresetId),
    Assembly {
        assembly: AssemblyDefinition,
        definitions: Vec<PartDefinition>,
    },
}

/// Project-scoped bridge exposing Layout placement actions to Parts and PCB
/// without `parts -> layout` or `pcb -> layout`.
#[derive(Clone, Copy)]
pub struct LayoutPlacementBridge {
    pub busy: dioxus::prelude::Signal<bool>,
    pub error: dioxus::prelude::Signal<Option<String>>,
    pub controller_placement_enabled: dioxus::prelude::Signal<bool>,
    pub controller_back: dioxus::prelude::Signal<Option<dioxus::prelude::EventHandler<()>>>,
    pub layout_target: dioxus::prelude::Signal<Option<String>>,
    pub on_place_component: dioxus::prelude::EventHandler<ComponentPlacementAction>,
    pub on_place_controller: dioxus::prelude::EventHandler<String>,
    pub on_choose_controller: dioxus::prelude::EventHandler<()>,
    pub on_place_assembly: dioxus::prelude::EventHandler<MatrixPlacementSource>,
    pub on_board_placed: dioxus::prelude::EventHandler<()>,
}
