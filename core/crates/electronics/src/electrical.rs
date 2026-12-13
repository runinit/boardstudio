//! One reviewed circuit plan feeds the inspector, PCB handoff and firmware.
mod allocation;
mod discovery;
mod helpers;
mod materialize;
mod resolver;

pub use boardstudio_model::electrical::*;
pub use materialize::{
    handoff_assignments, materialize, materialize_reviewed, preserve_handoff,
    sync_terminal_parameters_for_parts,
};
pub use resolver::resolve;
