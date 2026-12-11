#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Mechanical editing, live interference, and full mechanical facade for BoardStudio Core.

pub use boardstudio_model::model;

#[cfg(test)]
pub(crate) use boardstudio_core_kernel::geometry;
pub use boardstudio_core_kernel::geometry2d;
pub(crate) use boardstudio_core_kernel::{case, generators, matrix};

#[cfg(test)]
#[path = "../../mechanical-base/src/test_support.rs"]
#[allow(dead_code)]
pub(crate) mod test_support;
pub use boardstudio_core_mechanical_base::{
    electrical, electrical_peripherals, keymap, mechanical_checks, modules,
};

pub mod mechanical;
