//! Private canonical Layout preview source capture and pick mapping.
//!
//! This module deliberately does not own async jobs, asset storage, model decoding,
//! or a renderer. Runtime and the shared viewer supply those owners and recheck this
//! captured identity after each asynchronous boundary.

use crate::model_delivery::{
    PreviewLease, PreviewSlot, accepted_matches_scope, capture_board_contours,
    capture_board_preview_request, impl_preview_snapshot,
};
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
#[cfg(test)]
use boardstudio_model::model::{Asset, ExportTarget};
use boardstudio_model::model::{
    BoardReference, Contour, KeycapSpec, PcbPreview, ProjectDoc, ResolvedModule, Transform,
};
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutSourceIdentity {
    /// Keep the complete active scope, including a retained physical instance.
    /// The instance participates in freshness only; it never projects geometry.
    pub scope: Scope,
    pub snapshot_token: SnapshotToken,

    pub source_generation: u64,
}

pub use crate::model_delivery::BoardPreviewRequest as LayoutPreviewRequest;
pub type LayoutSourceLease = PreviewLease<LayoutSourceIdentity>;

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutSourceCapture {
    pub owner: LayoutSourceIdentity,
    pub lease: Rc<LayoutSourceLease>,
    /// The accepted (authored) document; identity checks compare its address.
    pub document: Arc<ProjectDoc>,
    /// `document` with mirrored halves materialized, resolved once per capture
    /// (the same `Arc` as `document` when it has no mirrored pairs).
    pub resolved_document: Arc<ProjectDoc>,
    /// Evaluated part poses from the same accepted SceneDelta (matrix anchors,
    /// half-frame offsets) so placeholders sit where Core places the parts.
    pub transforms: Arc<[Transform]>,
    /// Current resolved modules from the same accepted SceneDelta as this capture.
    pub module_scenes: Vec<ResolvedModule>,
    pub contours: Vec<Contour>,
    pub path_assets: BTreeMap<String, String>,
    pub request: LayoutPreviewRequest,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutPreviewSnapshot {
    pub owner: LayoutSourceIdentity,
    pub lease: Rc<LayoutSourceLease>,
    pub document: Arc<ProjectDoc>,
    pub resolved_document: Arc<ProjectDoc>,
    pub transforms: Arc<[Transform]>,
    /// Preview model ID -> the board Part it renders (mirrored halves disambiguated
    /// by placement); see `case_preview::preview_model_part_ids`.
    pub model_parts: BTreeMap<String, String>,
    /// Board-scoped resolved modules captured with the accepted Layout source.
    pub module_scenes: Vec<ResolvedModule>,
    pub contours: Vec<Contour>,
    pub path_assets: BTreeMap<String, String>,
    pub board_reference: Option<BoardReference>,
    pub preview: PcbPreview,
}

/// Keycap metadata from the exact mesh generation supplied to the current viewer.
pub struct LayoutKeycapPickSource<'a> {
    pub scope: &'a Scope,
    pub snapshot_token: SnapshotToken,
    pub revision: u64,
    pub generation: u64,
    pub rendered_generation: u64,
    pub specs: &'a [KeycapSpec],
    pub body_ids: &'a [String],
}

impl_preview_snapshot!(LayoutPreviewSnapshot, LayoutSourceIdentity);

pub type LayoutPreviewState = PreviewSlot<LayoutSourceIdentity, LayoutPreviewSnapshot>;

impl LayoutSourceIdentity {
    pub fn from_accepted(
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        source_generation: u64,
    ) -> Self {
        Self {
            scope: scope.clone(),
            snapshot_token: snapshot.token,

            source_generation,
        }
    }

    pub fn matches_current(
        &self,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        source_generation: u64,
    ) -> bool {
        self.scope == *scope
            && self.source_generation == source_generation
            && snapshot.token == self.snapshot_token
            && accepted_matches_scope(snapshot, scope)
    }
}

impl LayoutSourceCapture {
    /// Build the canonical selected-board request from the accepted source.
    /// `model_paths` comes from the existing bundled/document model path owner.
    pub fn capture(
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        source_generation: u64,
        request_token: String,
        model_paths: BTreeMap<String, String>,
    ) -> Result<Self, String> {
        if request_token.is_empty() {
            return Err("Layout preview request token must not be empty".into());
        }
        if source_generation == 0 {
            return Err("Layout source generation must be nonzero".into());
        }
        if !accepted_matches_scope(snapshot, scope) {
            return Err("Layout preview scope does not match its accepted source".into());
        }
        let resolved_document = match boardstudio_application::resolved_document(&snapshot.document)
        {
            std::borrow::Cow::Borrowed(_) => snapshot.document.clone(),
            std::borrow::Cow::Owned(resolved) => Arc::new(resolved),
        };
        let contours = capture_board_contours(
            &resolved_document,
            &snapshot.scene,
            &scope.board_id,
            "accepted Layout",
            true,
        )?;

        let request = capture_board_preview_request(
            &resolved_document,
            &scope.board_id,
            &contours,
            &model_paths,
            request_token,
            "accepted document",
        )?;

        let owner = LayoutSourceIdentity::from_accepted(snapshot, scope, source_generation);
        let module_scenes = snapshot
            .scene
            .module_scenes
            .iter()
            .filter(|resolved| {
                resolved_document.modules.iter().any(|module| {
                    module.id == resolved.id && module.host_board_id == scope.board_id
                })
            })
            .cloned()
            .collect();
        Ok(Self {
            lease: LayoutSourceLease::new(owner.clone()),
            owner,
            document: snapshot.document.clone(),
            resolved_document,
            transforms: Arc::from(snapshot.scene.transforms.as_slice()),
            module_scenes,
            contours,
            path_assets: model_paths,
            request,
        })
    }

    /// Accept only a preview for this accepted revision. Core reply/request IDs are
    /// checked by Runtime before this method is called.
    pub fn accept_preview(&self, preview: PcbPreview) -> Result<LayoutPreviewSnapshot, String> {
        if preview.revision != self.document.revision {
            return Err("Core returned a Layout board preview for another revision".into());
        }
        let model_parts = crate::case_preview::preview_model_part_ids(
            &self.resolved_document,
            &self.transforms,
            &self.owner.scope.board_id,
            &preview,
        );
        Ok(LayoutPreviewSnapshot {
            owner: self.owner.clone(),
            lease: self.lease.clone(),
            document: self.document.clone(),
            resolved_document: self.resolved_document.clone(),
            transforms: self.transforms.clone(),
            model_parts,
            module_scenes: self.module_scenes.clone(),
            contours: self.contours.clone(),
            path_assets: self.path_assets.clone(),
            board_reference: self.request.board_reference(),
            preview,
        })
    }
}

/// Resolve IDs from the displayed module geometry against current board membership.
pub fn mounted_module_for_pick(
    document: &ProjectDoc,
    module_scenes: &[ResolvedModule],
    board_id: &str,
    renderer_id: &str,
) -> Option<String> {
    let module_id = module_scenes.iter().find_map(|module| {
        if let Some(body) = renderer_id.strip_prefix(&format!("module:{}:", module.id)) {
            return ["pcb:", "volume:", "standoff:"]
                .iter()
                .any(|kind| body.starts_with(kind))
                .then_some(module.id.as_str());
        }
        let model_index = renderer_id
            .strip_prefix("module-model/")?
            .strip_prefix(&format!("{}/", module.id))?
            .parse::<usize>()
            .ok()?;
        module.models.get(model_index).map(|_| module.id.as_str())
    })?;
    document
        .modules
        .iter()
        .any(|m| m.id == module_id && m.host_board_id == board_id)
        .then(|| module_id.to_owned())
}

impl LayoutPreviewSnapshot {
    pub fn same_live_source(&self, expected: &Self) -> bool {
        self.owner == expected.owner
            && Rc::ptr_eq(&self.lease, &expected.lease)
            && self.lease.matches(&self.owner)
    }

    fn is_current_for_pick(
        &self,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        source_generation: u64,
    ) -> bool {
        self.owner
            .matches_current(snapshot, scope, source_generation)
            && self.document.id == scope.document_id
            && Arc::ptr_eq(&self.document, &snapshot.document)
            && self.preview.revision == self.document.revision
            && self.lease.matches(&self.owner)
    }

    /// Resolve a private Layout renderer ID to the mounted placement represented
    /// by this accepted scene, rejecting stale or cross-board pick events.
    pub fn module_for_current_pick(
        &self,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        source_generation: u64,
        renderer_id: &str,
    ) -> Option<String> {
        if !self.is_current_for_pick(snapshot, scope, source_generation) {
            return None;
        }
        mounted_module_for_pick(
            &self.resolved_document,
            &self.module_scenes,
            &scope.board_id,
            renderer_id,
        )
    }

    /// A renderer reference selects only a unique Part on this captured board and
    /// only while the full accepted scope and source generation still match.
    pub fn part_for_current_pick(
        &self,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        source_generation: u64,
        model_reference: &str,
        keycaps: Option<&LayoutKeycapPickSource<'_>>,
    ) -> Option<String> {
        if !self.is_current_for_pick(snapshot, scope, source_generation) {
            return None;
        }
        if let Some(id) = model_reference
            .strip_prefix("keycap:")
            .or_else(|| model_reference.strip_prefix("keycap-legend:"))
        {
            let keycaps = keycaps?;
            if keycaps.scope != scope
                || keycaps.snapshot_token != snapshot.token
                || keycaps.revision != snapshot.document.revision
                || keycaps.generation == 0
                || keycaps.generation != keycaps.rendered_generation
                || keycaps
                    .body_ids
                    .iter()
                    .filter(|id| id.as_str() == model_reference)
                    .count()
                    != 1
            {
                return None;
            }
            let mut matching_specs = keycaps.specs.iter().filter(|spec| spec.id == id);
            let spec = matching_specs.next()?;
            if matching_specs.next().is_some() {
                return None;
            }
            let board = self
                .resolved_document
                .boards
                .iter()
                .find(|board| board.id == scope.board_id)?;
            let mut matching_parts = self
                .resolved_document
                .parts
                .iter()
                .filter(|part| part.id == spec.id && board.part_ids.contains(&part.id));
            let part = matching_parts.next()?;
            return matching_parts.next().is_none().then(|| part.id.clone());
        }
        crate::case_preview::part_for_native_preview_reference(
            &self.resolved_document,
            &self.transforms,
            &scope.board_id,
            &self.preview,
            model_reference,
        )
    }
}

#[cfg(test)]
mod tests;
