//! Shared leaf types, traits, and pure helpers extracted from `runtime` so
//! sibling modules can depend downward without forming import cycles.

use crate::case_generation_lifecycle::CadScene;
use crate::case_preview::NativePreviewSnapshot;
use crate::fingerprint::content_fingerprint;
use crate::model_delivery::{CadCollisionPairFinding, ModelDeliveryRows};
use crate::platform::{DocumentStore, SaveError, StorageToken};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::ProjectDoc;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

/// The document persistence port: the save Runtime performs for Session `Persist` effects.
/// Loading, listing, deleting and the active-project preference stay on the browser store.
/// Production saves through IndexedDB; tests install the in-process memory adapter from
/// `in_process_support`.
pub trait DocumentPersistence {
    fn observed_token(&self, id: &str) -> Option<StorageToken>;
    fn observe_token(&self, id: String, token: StorageToken);

    fn save_document<'a>(
        &'a self,
        document: &'a ProjectDoc,
        assets: &'a BTreeMap<String, Vec<u8>>,
        expected: Option<&'a StorageToken>,
    ) -> Pin<Box<dyn Future<Output = Result<StorageToken, SaveError>> + 'a>>;
}

impl DocumentPersistence for DocumentStore {
    fn observed_token(&self, id: &str) -> Option<StorageToken> {
        DocumentStore::observed_token(self, id)
    }

    fn observe_token(&self, id: String, token: StorageToken) {
        DocumentStore::observe_token(self, id, token);
    }

    fn save_document<'a>(
        &'a self,
        document: &'a ProjectDoc,
        assets: &'a BTreeMap<String, Vec<u8>>,
        expected: Option<&'a StorageToken>,
    ) -> Pin<Box<dyn Future<Output = Result<StorageToken, SaveError>> + 'a>> {
        Box::pin(async move {
            DocumentStore::save_document_expected(self, document, assets, expected).await
        })
    }
}

/// Test-adapter port installed into `Runtime` by `test_support::in_process_support`.
#[cfg(any(test, feature = "test-support"))]
pub trait InstalledAdapters: std::any::Any {
    fn deliver(&self, bytes: &[u8], filename: &str, media_type: Option<&str>);
    fn take_open_observer(&self) -> Option<futures_channel::oneshot::Sender<()>>;
}

/// Identifies which workspace preview lane requested a PCB preview job.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewPcbCaller {
    Layout,
    Case,
}

/// Compute the deterministic input fingerprint for keycap CAD preview generation.
pub fn keycaps_input_fingerprint(snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<[u8; 32]> {
    let captured = crate::captured_case::captured_case_inputs_cached(snapshot, scope).ok()?;
    let document = &captured.0;
    let keycaps = document.keycaps.as_ref()?;
    let board = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)?;
    let parts: Vec<_> = document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
        .map(|part| {
            let definition = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id);
            let switch_family_override = definition.and_then(|definition| {
                if definition
                    .mechanical_profile
                    .as_ref()
                    .is_some_and(|profile| profile.switch_family.is_some())
                {
                    return None;
                }
                document
                    .mechanical
                    .as_ref()?
                    .profiles
                    .iter()
                    .find(|profile| profile.definition_id == definition.id)?
                    .switch_family
            });
            let matrix = document
                .matrices
                .iter()
                .find(|matrix| matrix.part_ids.contains(&part.id));
            (
                part,
                boardstudio_core_kernel::matrix::layout::evaluated_part_pose(document, part),
                definition,
                switch_family_override,
                matrix.map(|matrix| &matrix.id),
            )
        })
        .collect();
    let base = document
        .keymap
        .as_ref()
        .and_then(|keymap| keymap.layers.first())
        .map(|layer| &layer.bindings);
    let legacy = document
        .hardware
        .as_ref()
        .and_then(|hardware| hardware.board(&scope.board_id))
        .map(|board| &board.key_bindings);
    content_fingerprint(&(keycaps, board.thickness, parts, base, legacy))
}

/// The accepted scene, native preview and delivered model rows captured for one check.
#[derive(Clone, PartialEq)]
pub struct CollisionCheckInput {
    pub(crate) scene: Rc<CadScene>,
    pub(crate) preview: Option<Rc<NativePreviewSnapshot>>,
    pub(crate) rows: Option<ModelDeliveryRows>,
}

impl CollisionCheckInput {
    /// Capture the source inputs displayed by the Case view.
    pub fn new(
        scene: Rc<CadScene>,
        preview: Option<Rc<NativePreviewSnapshot>>,
        rows: Option<ModelDeliveryRows>,
    ) -> Self {
        Self {
            scene,
            preview,
            rows,
        }
    }
}

/// One settled collision check: the findings for every unordered pair attempted, the
/// errors that did not stop the remaining pairs, and the fewer-than-two-operands note.
#[derive(Clone, Debug, PartialEq)]
pub struct CollisionCheckReport {
    pub findings: Vec<CadCollisionPairFinding>,
    pub errors: Vec<String>,
    pub message: Option<String>,
}
