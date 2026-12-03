#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Mechanical resolution for BoardStudio Core.

pub use boardstudio_model::model;

pub(crate) use boardstudio_core_kernel::{
    case, generators, geometry, geometry2d, hardware, hash, inputs, matrix,
};
pub(crate) use boardstudio_model::{electrical_jumpers, electrical_profiles};

pub mod electrical;
pub mod electrical_peripherals;
pub mod keymap;
pub mod mechanical;
pub mod mechanical_checks;
pub mod modules;
#[cfg(test)]
pub(crate) mod test_support;
