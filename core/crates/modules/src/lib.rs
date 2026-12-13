#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Mounted daughterboard modules: placement, occupancy, circuit ownership, and preview.

pub(crate) use boardstudio_core_kernel::{case, geometry, geometry2d, hardware, matrix};
pub(crate) use boardstudio_model::{electrical_profiles, model};

pub mod modules;
pub use modules::*;
