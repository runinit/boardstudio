//! Consumer-owned headless application session and interaction policy.
//!
//! Edit resolvers run synchronously against the accepted snapshot.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod interactions;
pub mod session;
pub use session::*;

pub use boardstudio_core_engine::{CoreEngine, resolved_document};

use boardstudio_model::model::ProjectDoc;
use std::sync::Arc;

/// Keep the accepted snapshot's pointer identity when no projection is needed.
pub fn resolved_document_arc(document: &Arc<ProjectDoc>) -> Arc<ProjectDoc> {
    match resolved_document(document) {
        std::borrow::Cow::Borrowed(_) => Arc::clone(document),
        std::borrow::Cow::Owned(projected) => Arc::new(projected),
    }
}
