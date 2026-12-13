#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Mechanical foundation for BoardStudio Core.

pub use boardstudio_model::model;

pub(crate) use boardstudio_core_kernel::{case, generators, geometry, geometry2d, hash, matrix};
pub(crate) use boardstudio_core_modules::modules;

pub mod mechanical;
pub mod mechanical_checks;
#[cfg(test)]
#[allow(dead_code)]
pub(crate) mod test_support;
