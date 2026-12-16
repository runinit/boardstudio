//! Consumer-owned headless application session and interaction policy.
//!
//! Edit resolvers run synchronously against the accepted snapshot.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod interactions;
pub mod session;
pub use session::*;

pub use boardstudio_core_engine::{CoreEngine, resolved_document};
