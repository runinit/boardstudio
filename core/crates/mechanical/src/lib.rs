#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Mechanical editing, live interference, and full mechanical facade for BoardStudio Core.

pub use boardstudio_model::model;

#[cfg(test)]
pub(crate) use boardstudio_core_kernel::geometry;
pub use boardstudio_core_kernel::geometry2d;
pub(crate) use boardstudio_core_kernel::{case, generators, matrix};

pub use boardstudio_core_mechanical_base::mechanical_checks;
#[cfg(any(test, feature = "test-support"))]
pub use boardstudio_core_mechanical_base::test_support;

pub mod mechanical;
