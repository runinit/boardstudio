#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Mounted daughterboard modules: placement, occupancy, circuit ownership, and preview.

pub mod modules {
    use boardstudio_model::electrical_peripherals::PeripheralRequirement;
    use boardstudio_model::model::{Finding, ProjectDoc};
    use std::collections::BTreeMap;

    pub fn connection_findings(_doc: &ProjectDoc, _board_id: &str) -> Vec<Finding> {
        Vec::new()
    }

    pub fn host_requirements(_doc: &ProjectDoc, _board_id: &str) -> Vec<PeripheralRequirement> {
        Vec::new()
    }

    pub fn connection_locks(_doc: &ProjectDoc, _board_id: &str) -> BTreeMap<String, String> {
        BTreeMap::new()
    }
}
