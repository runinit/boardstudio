#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Document engine, edit dispatch and stateless Core operations.

pub mod archive;
pub use boardstudio_core_artifact::artifact;
pub use boardstudio_core_electronics::{electrical, electrical_peripherals};
pub use boardstudio_model::electrical_jumpers;
pub use boardstudio_model::electrical_profiles;
pub mod firmware;
mod keycaps;
use boardstudio_core_electronics::keymap;
pub use boardstudio_core_mechanical::mechanical;
use boardstudio_core_mirrored_half as mirrored_half;
use boardstudio_core_modules::modules;
pub use boardstudio_model::document_format;
pub use boardstudio_model::model;
use std::sync::Mutex;
mod outline_validation;
mod validate;

pub use boardstudio_core_kernel::geometry::part_to_world;
use boardstudio_core_kernel::{
    case, constraints, geometry, geometry2d, hardware, inputs, matrix, outline_controls,
    outline_versions,
};
pub use boardstudio_core_kernel::{generators, hash, outline_edit, ports};

use geometry::{OutlineCache, outlines};
pub use matrix::kernel as layout_kernel;
use matrix::layout;
pub use matrix::layout::evaluated_part;
pub use matrix::layout::evaluated_part_pose;
pub use matrix::layout::is_matrix_key;
pub use matrix::layout::proposed_creation_gap;
use model::*;
use std::collections::{BTreeMap, BTreeSet};
mod apply;
#[cfg(test)]
mod courtyard_tests;
#[path = "dispatch.rs"]
mod dispatch;
#[cfg(test)]
#[path = "edit_tests.rs"]
mod edit_tests;
#[path = "preview.rs"]
mod preview;
mod scene_reuse;
#[cfg(test)]
mod test_support;

#[derive(Debug)]
pub struct CommittedScene {
    pub scene: SceneDelta,
    pub document: ProjectDoc,
}

/// A document validated by [`CoreEngine::prepare_open`], ready to commit with
/// [`CoreEngine::open_prepared`] without repeating validation. Only the engine
/// can construct one, so `open_prepared` never sees an unprepared document.
#[derive(Debug)]
pub struct PreparedOpen {
    document: ProjectDoc,
    resolved: Option<Box<ResolvedDoc>>,
}

#[derive(Debug)]
pub enum EditOutcome {
    Preview(SceneDelta),
    Committed(CommittedScene),
}

pub struct CoreEngine {
    document: ProjectDoc,
    resolved: Option<Box<ResolvedDoc>>,
    undo: Vec<ProjectDoc>,
    redo: Vec<ProjectDoc>,
    contours: Vec<Contour>,
    findings: Vec<Finding>,
    outline_cache: OutlineCache,
    erosion_cache: Mutex<outline_validation::ErosionCache>,
    /// Accepted projection when safe to reuse. Reply metadata is set per request.
    reusable_scene: Option<SceneDelta>,
    stagger_preview: Option<scene_reuse::StaggerPreview>,
    move_preview: Option<dispatch::MovePreview>,
    #[cfg(test)]
    stagger_outline_projections: std::cell::Cell<usize>,
    #[cfg(test)]
    full_scene_projections: std::cell::Cell<usize>,
    #[cfg(test)]
    independent_board_projections: std::cell::Cell<usize>,
    /// Session high-water marks; not part of any Undo snapshot or saved document.
    identity_ledger: mechanical::edit::MechanicalIdentityLedger,
}

impl CoreEngine {
    // Golden fixtures keep the native and wasm32 JSON boundary identical.
    #[cfg(feature = "wire-json")]
    pub fn request(&mut self, json: &str) -> String {
        let preflight = serde_json::from_str::<serde_json::Value>(json)
            .map_err(|error| error.to_string())
            .and_then(|value| {
                let candidate = if value["kind"] == "open" {
                    Some(&value["document"])
                } else if value["kind"] == "edit"
                    && value["command"]["operation"]["kind"] == "replace-document"
                {
                    Some(&value["command"]["operation"]["document"])
                } else {
                    None
                };
                candidate.map_or(Ok(()), document_format::require_current_value)
            });
        if let Err(message) = preflight {
            return boardstudio_model::wire::encode_core_reply(&CoreReply::Error {
                id: String::new(),
                message,
                revision: self.document.revision,
            });
        }
        let reply = match boardstudio_model::wire::decode_core_request(json) {
            Ok(request) => self.handle(request),
            Err(error) => CoreReply::Error {
                id: String::new(),
                message: error.to_string(),
                revision: self.document.revision,
            },
        };
        boardstudio_model::wire::encode_core_reply(&reply)
    }
}

/// Returns Core's reason when a linked item cannot change companion placement.
/// Accepts either the source or mirror part id so Inspectors can normalize either selection.
pub fn companion_placement_disabled_reason(
    document: &ProjectDoc,
    pair_id: &str,
    item_id: &str,
) -> Option<&'static str> {
    mirrored_half::companion_placement_disabled_reason(document, pair_id, item_id)
}

pub use boardstudio_model::case_readiness::case_preparation_ready;

impl Default for CoreEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreEngine {
    fn refresh_resolved(&mut self) {
        self.resolved = mirrored_half::project_if_paired(&self.document).map(Box::new);
    }

    fn geometry(&self) -> &ProjectDoc {
        self.resolved
            .as_deref()
            .map_or(&self.document, ResolvedDoc::geometry)
    }

    pub fn resolved_document_arc(
        &self,
        canonical: &std::sync::Arc<ProjectDoc>,
    ) -> std::sync::Arc<ProjectDoc> {
        self.resolved.as_ref().map_or_else(
            || std::sync::Arc::clone(canonical),
            |resolved| resolved.geometry_arc(),
        )
    }

    pub fn new() -> Self {
        let document = ProjectDoc::empty("untitled", "Untitled");
        Self {
            resolved: None,
            document,
            undo: vec![],
            redo: vec![],
            contours: vec![],
            findings: vec![],
            outline_cache: OutlineCache::default(),
            erosion_cache: Mutex::default(),
            reusable_scene: None,
            stagger_preview: None,
            move_preview: None,
            #[cfg(test)]
            stagger_outline_projections: std::cell::Cell::default(),
            #[cfg(test)]
            full_scene_projections: std::cell::Cell::default(),
            #[cfg(test)]
            independent_board_projections: std::cell::Cell::default(),
            identity_ledger: mechanical::edit::MechanicalIdentityLedger::default(),
        }
    }
}

pub use boardstudio_core_mirrored_half::{ResolvedDoc, project_document, resolved_document};
