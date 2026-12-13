#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Electrical circuit planning, peripherals, and keymap compilation for BoardStudio Core.

pub(crate) use boardstudio_core_kernel::{hash, inputs};
pub(crate) use boardstudio_core_modules::modules;
pub(crate) use boardstudio_model::{electrical_jumpers, electrical_profiles, model};

pub mod electrical;
pub mod electrical_peripherals;
pub mod keymap;
