#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Stateless artifact operations for BoardStudio Core.

pub use boardstudio_model::model;

pub(crate) use boardstudio_core_kernel::{generators, geometry2d, hash, matrix};
pub(crate) use boardstudio_core_mechanical_base::modules;
pub(crate) use boardstudio_core_mechanical_compilers::mechanical;

pub mod artifact;
