//! Consumer-owned headless application session and interaction policy.
//!
//! Edit resolvers run synchronously against the accepted snapshot.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod interactions;
pub mod session;
pub use session::*;

/// Returns `document` with mirror-link derived halves materialized for read-only consumers.
pub fn resolved_document(
    document: &boardstudio_model::model::ProjectDoc,
) -> std::borrow::Cow<'_, boardstudio_model::model::ProjectDoc> {
    if document.mirrored_pairs.is_empty() {
        std::borrow::Cow::Borrowed(document)
    } else {
        std::borrow::Cow::Owned(
            boardstudio_core_engine::project_document(document)
                .geometry()
                .clone(),
        )
    }
}

pub use boardstudio_core_engine::CoreEngine;
