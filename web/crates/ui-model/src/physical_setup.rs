//! Shared physical assembly setup vocabulary and context handle.
//!
//! PCB owns the setup controller and async catalogue preparation; Case and the
//! Setup Guide read the projected state and submit typed intents through
//! [`PhysicalSetupHandle`] without depending on the PCB crate.
use boardstudio_model::model::{HardwareTopology, HardwareTransport};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhysicalSetupIntent {
    ProjectTopology(bool),
    ProjectTransport(HardwareTransport),
    ProjectReversibleLayout(bool),
    CaseTransport(HardwareTransport),
    CasePcbDesign(String),
    CaseFlip(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseInstanceProjection {
    pub name: String,
    pub role: String,
    pub board_id: String,
    pub board_label: String,
    pub flipped: bool,
    pub has_board_reference: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseBoardProjection {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhysicalSetupProjection {
    pub topology: HardwareTopology,
    pub transport: HardwareTransport,
    pub reversible: bool,
    pub case_instance: Option<CaseInstanceProjection>,
    pub case_boards: Vec<CaseBoardProjection>,
    pub feedback: Option<String>,
    pub project_feedback: Option<String>,
    pub busy: bool,
}

/// Project-scoped handle provided by the PCB physical-setup controller.
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub struct PhysicalSetupHandle {
    pub projection: dioxus::prelude::Memo<PhysicalSetupProjection>,
    pub busy: dioxus::prelude::Signal<Option<boardstudio_application::OperationId>>,
    pub on_intent: dioxus::prelude::Callback<PhysicalSetupIntent>,
}

#[cfg(target_arch = "wasm32")]
impl PhysicalSetupHandle {
    pub fn submit(self, intent: PhysicalSetupIntent) {
        self.on_intent.call(intent);
    }
}
