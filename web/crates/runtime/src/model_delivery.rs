//! Private model-asset selection, identity, validation, and bounded mesh reuse.
//!
//! Runtime byte access, renderer decoding, STEP reading, viewer composition, and
//! renderer scene submission are supplied by the page owners. In particular,
//! model-batch liveness is independent of the renderer's scene sequence.

use boardstudio_application::SnapshotToken;
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_core_kernel::hash::sha256_hex;
use boardstudio_model::model::{
    Asset, BoardReference, Contour, ExportTarget, ModuleModelPlacement, PcbModel,
    PrepareExportRequest, ProjectDoc,
};
use boardstudio_web_host::cad_jobs::{
    CadBounds, CadMesh, CadStepImportOptions, CadVendorStep, is_sha256_hex, validate_vendor_step,
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    future::{Future, poll_fn},
    pin::Pin,
    rc::{Rc, Weak},
    task::Poll,
};

const MESH_CACHE_CAPACITY: usize = 80;
const MAX_MODEL_BYTES: usize = 32 * 1024 * 1024;

/// A producer owns the lease. Model batches only hold a weak reference to its liveness.
#[derive(Debug)]
pub struct PreviewLease<Id> {
    active: Cell<bool>,
    identity: Id,
}

impl<Id> PreviewLease<Id> {
    pub(crate) fn new(identity: Id) -> Rc<Self> {
        Rc::new(Self {
            active: Cell::new(true),
            identity,
        })
    }

    pub fn is_active(&self) -> bool {
        self.active.get()
    }

    pub fn invalidate(&self) {
        self.active.set(false);
    }

    pub(crate) fn identity(&self) -> &Id {
        &self.identity
    }
}

impl<Id: PartialEq> PreviewLease<Id> {
    pub fn matches(&self, identity: &Id) -> bool {
        self.is_active() && self.identity == *identity
    }
}

impl<Id> PartialEq for PreviewLease<Id> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

pub trait PreviewSnapshot<Id> {
    fn source(&self) -> (&Id, &Rc<PreviewLease<Id>>);
}

macro_rules! impl_preview_snapshot {
    ($snapshot:ty, $id:ty) => {
        impl crate::model_delivery::PreviewSnapshot<$id> for $snapshot {
            fn source(&self) -> (&$id, &std::rc::Rc<crate::model_delivery::PreviewLease<$id>>) {
                (&self.owner, &self.lease)
            }
        }
    };
}
pub(crate) use impl_preview_snapshot;

pub struct PreviewSlot<Id: PartialEq, Snapshot: PreviewSnapshot<Id>> {
    state: RefCell<PreviewState<Id, Snapshot>>,
    generation: Cell<u64>,
}

struct PreviewState<Id, Snapshot> {
    published: Option<Rc<Snapshot>>,
    pending: Option<Rc<PreviewLease<Id>>>,
    error: Option<(Id, String)>,
}

impl<Id: PartialEq, Snapshot: PreviewSnapshot<Id>> Default for PreviewSlot<Id, Snapshot> {
    fn default() -> Self {
        Self {
            state: RefCell::new(PreviewState {
                published: None,
                pending: None,
                error: None,
            }),
            generation: Cell::new(0),
        }
    }
}

impl<Id: PartialEq, Snapshot: PreviewSnapshot<Id>> PreviewSlot<Id, Snapshot> {
    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    pub(crate) fn set_generation(&self, generation: u64) {
        self.generation.set(generation);
    }

    pub fn next_generation(&self, exhausted: &str) -> Result<u64, String> {
        let generation = self
            .generation()
            .checked_add(1)
            .ok_or_else(|| exhausted.to_owned())?;
        self.set_generation(generation);
        Ok(generation)
    }

    pub fn pending(&self) -> Option<Rc<PreviewLease<Id>>> {
        self.state.borrow().pending.clone()
    }

    pub fn published(&self) -> Option<Rc<Snapshot>> {
        self.state.borrow().published.clone()
    }

    pub fn published_if(&self, pred: impl FnOnce(&Snapshot) -> bool) -> Option<Rc<Snapshot>> {
        self.published().filter(|snapshot| pred(snapshot))
    }

    pub fn pending_if(&self, pred: impl FnOnce(&Id) -> bool) -> bool {
        self.pending()
            .is_some_and(|lease| lease.is_active() && pred(lease.identity()))
    }

    pub fn begin(&self, lease: Rc<PreviewLease<Id>>) {
        self.retire();
        self.state.borrow_mut().pending = Some(lease);
    }

    pub fn owns(&self, owner: &Id) -> bool {
        let state = self.state.borrow();
        state
            .published
            .as_ref()
            .is_some_and(|snapshot| snapshot.source().1.matches(owner))
            || state
                .pending
                .as_ref()
                .is_some_and(|lease| lease.matches(owner))
    }

    pub fn with_owner<T>(&self, read: impl FnOnce(&Id) -> T) -> Option<T> {
        let state = self.state.borrow();
        state
            .published
            .as_ref()
            .map(|snapshot| snapshot.source().0)
            .or_else(|| state.pending.as_ref().map(|lease| lease.identity()))
            .or_else(|| state.error.as_ref().map(|(owner, _)| owner))
            .map(read)
    }

    pub fn is_stale(&self, is_current: impl Fn(&Id) -> bool) -> bool {
        let state = self.state.borrow();
        state
            .published
            .as_ref()
            .is_some_and(|snapshot| !is_current(snapshot.source().0))
            || state
                .pending
                .as_ref()
                .is_some_and(|lease| !is_current(lease.identity()))
            || state
                .error
                .as_ref()
                .is_some_and(|(owner, _)| !is_current(owner))
    }

    pub fn current_error(&self, is_current: impl FnOnce(&Id) -> bool) -> Option<String> {
        let state = self.state.borrow();
        let (owner, error) = state.error.as_ref()?;
        is_current(owner).then(|| error.clone())
    }

    pub fn publish(
        &self,
        snapshot: Snapshot,
        generation: u64,
        cancelled: &str,
    ) -> Result<(), String> {
        let (owner, lease) = snapshot.source();
        let mut state = self.state.borrow_mut();
        if self.generation() != generation
            || !state
                .pending
                .as_ref()
                .is_some_and(|pending| Rc::ptr_eq(pending, lease) && pending.matches(owner))
        {
            lease.invalidate();
            return Err(cancelled.into());
        }
        state.pending = None;
        state.error = None;
        state.published = Some(Rc::new(snapshot));
        Ok(())
    }

    pub fn fail(&self, lease: &Rc<PreviewLease<Id>>, error: String)
    where
        Id: Clone,
    {
        let mut state = self.state.borrow_mut();
        if let Some(pending) = state.pending.take_if(|pending| Rc::ptr_eq(pending, lease)) {
            pending.invalidate();
            state.error = Some((pending.identity().clone(), error));
        }
    }

    pub fn fail_before_begin(&self, owner: Id, error: String) {
        self.state.borrow_mut().error = Some((owner, error));
    }

    pub fn retire_generation(&self, generation: u64) -> bool {
        if generation != self.generation() {
            return false;
        }
        self.retire();
        self.set_generation(generation.saturating_add(1));
        true
    }

    pub(crate) fn retire(&self) {
        let mut state = self.state.borrow_mut();
        if let Some(snapshot) = state.published.take() {
            snapshot.source().1.invalidate();
        }
        if let Some(lease) = state.pending.take() {
            lease.invalidate();
        }
        state.error = None;
    }
}

pub(crate) fn accepted_matches_scope(snapshot: &AcceptedSnapshot, scope: &Scope) -> bool {
    snapshot.session_epoch == scope.session_epoch
        && snapshot.document.id == scope.document_id
        && snapshot.scene.revision == snapshot.document.revision
}

pub(crate) fn capture_board_contours(
    document: &ProjectDoc,
    scene: &boardstudio_model::model::SceneDelta,
    board_id: &str,
    label: &str,
    require_contours: bool,
) -> Result<Vec<Contour>, String> {
    let mut boards = document.boards.iter().filter(|b| b.id == board_id);
    if boards.next().is_none() {
        return Err(format!(
            "Selected board is unavailable in the {label} document"
        ));
    }
    if boards.next().is_some() {
        return Err(format!(
            "Selected board identity is ambiguous in the {label} document"
        ));
    }
    let mut contours = scene
        .board_contours
        .iter()
        .filter(|e| e.board_id == board_id);
    let picked = match (contours.next(), require_contours) {
        (Some(entry), _) => entry.contours.clone(),
        (None, true) => {
            return Err(format!(
                "Selected board contours are unavailable in the {label} scene"
            ));
        }
        (None, false) => Vec::new(),
    };
    if contours.next().is_some() {
        return Err(format!(
            "Selected board contours are ambiguous in the {label} scene"
        ));
    }
    Ok(picked)
}

/// Warm worker reuse across intra-project tab/half switches: the visit epoch
/// (`scope_epoch`) changes while the location (project, board, instance)
/// stays put, so match with [`Scope::same_location`] and rebind the stored
/// scope to the current visit. Eviction still happens on project change/close
/// via the caller's `session_epoch` check in `on_session_refresh`.
pub(crate) fn reuse_scope_worker_slot<W>(
    slot: &RefCell<Option<(Scope, Rc<W>)>>,
    scope: &Scope,
    usable: impl FnOnce(&W) -> bool,
    create: impl FnOnce() -> Result<Rc<W>, String>,
) -> Result<Rc<W>, String> {
    let current = slot.borrow().as_ref().and_then(|(current, worker)| {
        (current.same_location(scope) && usable(worker)).then(|| worker.clone())
    });
    if let Some(worker) = current {
        if let Some((stored, _)) = slot.borrow_mut().as_mut() {
            stored.scope_epoch = scope.scope_epoch;
        }
        return Ok(worker);
    }
    let worker = create()?;
    *slot.borrow_mut() = Some((scope.clone(), worker.clone()));
    Ok(worker)
}

impl<Id: PartialEq, Snapshot: PreviewSnapshot<Id>> Drop for PreviewSlot<Id, Snapshot> {
    fn drop(&mut self) {
        self.retire();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum BoardPreviewRequest {
    Authored(Box<PrepareExportRequest>),
    Imported {
        reference: BoardReference,
        asset: Asset,
    },
}

impl BoardPreviewRequest {
    pub(crate) fn board_reference(&self) -> Option<BoardReference> {
        match self {
            Self::Imported { reference, .. } => Some(reference.clone()),
            Self::Authored(_) => None,
        }
    }
}

/// `document` must already be resolved (`boardstudio_application::resolved_document`):
/// re-resolving a resolved document would project its mirrored halves twice.
pub(crate) fn capture_board_preview_request(
    document: &ProjectDoc,
    board_id: &str,
    contours: &[Contour],
    model_paths: &BTreeMap<String, String>,
    request_token: String,
    source: &str,
) -> Result<BoardPreviewRequest, String> {
    let mut references = document
        .board_references
        .iter()
        .filter(|reference| reference.board_id == board_id && reference.enabled);
    let Some(reference) = references.next() else {
        return Ok(BoardPreviewRequest::Authored(Box::new(
            authored_board_preview_request(
                document,
                board_id,
                contours,
                model_paths,
                request_token,
            ),
        )));
    };
    if references.next().is_some() {
        return Err("Selected board has multiple enabled imported-board sources".into());
    }
    let mut assets = document
        .assets
        .iter()
        .filter(|asset| asset.id == reference.asset_id);
    let asset = assets
        .next()
        .filter(|asset| !asset.sha256.is_empty())
        .ok_or_else(|| format!("Imported board asset is unavailable in the {source}"))?;
    if assets.next().is_some() {
        return Err(format!(
            "Imported board asset identity is ambiguous in the {source}"
        ));
    }
    Ok(BoardPreviewRequest::Imported {
        reference: reference.clone(),
        asset: asset.clone(),
    })
}

/// `document` must already be resolved; see [`capture_board_preview_request`].
pub(crate) fn authored_board_preview_request(
    document: &ProjectDoc,
    board_id: &str,
    contours: &[Contour],
    model_paths: &BTreeMap<String, String>,
    request_token: String,
) -> PrepareExportRequest {
    PrepareExportRequest {
        snapshot_token: request_token,
        expected_revision: document.revision,
        document: document.clone(),
        target: ExportTarget::Board {
            board_id: board_id.to_owned(),
        },
        contours: contours.to_vec(),
        model_paths: model_paths.clone(),
    }
}

pub(crate) trait ModelSourceLease {
    fn is_active(&self) -> bool;
}

impl<Id> ModelSourceLease for PreviewLease<Id> {
    fn is_active(&self) -> bool {
        self.is_active()
    }
}

pub type ModelFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + 'static>>;

/// The owner of model work. Renderer scene submissions intentionally are not
/// part of this identity: healthy model completions can outlive a newer scene
/// sequence while remaining attached to this exact Case projection.
#[derive(Clone)]
pub struct ModelOwnerIdentity {
    token: SnapshotToken,
    source: Weak<dyn ModelSourceLease>,
}

impl ModelOwnerIdentity {
    pub(crate) fn capture(token: SnapshotToken, source: Rc<dyn ModelSourceLease>) -> Self {
        Self {
            token,
            source: Rc::downgrade(&source),
        }
    }

    pub(crate) fn is_current(&self, token: SnapshotToken) -> bool {
        self.token == token && self.is_active()
    }

    fn is_active(&self) -> bool {
        self.source
            .upgrade()
            .is_some_and(|source| source.is_active())
    }
}

/// Resolved document asset identity. The path is deliberately not used as a
/// byte-store key; only `sha256` crosses the Runtime storage port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedModelAsset {
    pub id: String,
    pub sha256: String,
    pub filename: String,
    pub source: ModelAssetSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelAssetSource {
    Document,
    Packaged { url_path: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetSelection {
    Archived(ResolvedModelAsset),
    Packaged(ResolvedModelAsset),
    MissingDocumentAsset { asset_id: String },
    MissingBundledProvider { asset_id: String },
    NoAssetId,
}

/// Prefer the reference mapping, then preview paths, then the bundled asset ID.
pub fn select_model_asset(
    model_path: &str,
    reference: Option<&BoardReference>,
    native_path_assets: &BTreeMap<String, String>,
    document_assets: &[Asset],
    bundled_model_asset_id: impl FnOnce(&str) -> Option<String>,
) -> AssetSelection {
    let asset_id = reference
        .and_then(|item| item.model_assets.get(model_path).cloned())
        .or_else(|| {
            native_path_assets
                .get(model_path)
                .or_else(|| {
                    // Core emits project-prefixed model paths from the export-relative table.
                    model_path
                        .strip_prefix("${KIPRJMOD}/")
                        .and_then(|path| native_path_assets.get(path))
                })
                .cloned()
        })
        .or_else(|| bundled_model_asset_id(model_path));
    let Some(asset_id) = asset_id else {
        return AssetSelection::NoAssetId;
    };

    select_model_asset_id(&asset_id, document_assets, |_| None)
}

/// Bytes crossing the page-model adapter must be revalidated even if they
/// came from the current-import memory map rather than BrowserStore.
#[derive(Clone, Debug)]
pub struct VerifiedModelBytes {
    bytes: Rc<[u8]>,
    sha256: String,
    packaged: bool,
}

impl VerifiedModelBytes {
    pub fn verify(bytes: Vec<u8>, expected_sha256: &str) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_MODEL_BYTES {
            return Err("Model file must be between 1 byte and 32 MiB".into());
        }
        let actual = sha256_hex(&bytes);
        if actual != expected_sha256 {
            return Err("Model asset failed SHA-256 verification".into());
        }
        Ok(Self {
            bytes: Rc::from(bytes),
            sha256: actual,
            packaged: false,
        })
    }

    pub async fn verify_async(bytes: Vec<u8>, expected_sha256: &str) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_MODEL_BYTES {
            return Err("Model file must be between 1 byte and 32 MiB".into());
        }
        let actual = if bytes.len() >= 64 * 1024 {
            match boardstudio_web_host::dom::subtle_sha256_hex(&bytes).await {
                Some(hex) => hex,
                None => sha256_hex(&bytes),
            }
        } else {
            sha256_hex(&bytes)
        };
        if actual != expected_sha256 {
            return Err("Model asset failed SHA-256 verification".into());
        }
        Ok(Self {
            bytes: Rc::from(bytes),
            sha256: actual,
            packaged: false,
        })
    }

    pub(crate) fn with_packaged_source(mut self) -> Self {
        self.packaged = true;
        self
    }

    pub(crate) fn is_packaged(&self) -> bool {
        self.packaged
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelFormat {
    Stl,
    Wrl,
    Step,
}

impl ModelFormat {
    pub fn from_filename(filename: &str) -> Result<Self, String> {
        match filename
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
        {
            Some(ext) if ext == "stl" => Ok(Self::Stl),
            Some(ext) if ext == "wrl" => Ok(Self::Wrl),
            Some(ext) if ext == "step" || ext == "stp" => Ok(Self::Step),
            _ => Err("Unsupported model format; use STL, WRL, STEP, or STP".into()),
        }
    }
}

/// Ports supplied by Runtime and RendererPageHost. `load_verified_bytes`
/// accepts an exact source descriptor; decoding callbacks consume verified bytes.
/// STEP uses the existing identity-checked CAD worker rather than a second
/// parser implementation in presentation code.
#[derive(Clone)]
pub struct ModelDeliveryPorts {
    pub load_verified_bytes:
        Rc<dyn Fn(ResolvedModelAsset) -> ModelFuture<Option<VerifiedModelBytes>>>,
    pub decode_stl: Rc<dyn Fn(VerifiedModelBytes) -> ModelFuture<MeshArrays>>,
    pub decode_wrl: Rc<dyn Fn(VerifiedModelBytes) -> ModelFuture<MeshArrays>>,
    pub read_step: Rc<dyn Fn(VerifiedModelBytes, ModelOwnerIdentity) -> ModelFuture<MeshArrays>>,
}

impl ModelDeliveryPorts {
    pub async fn load(
        &self,
        asset: &ResolvedModelAsset,
    ) -> Result<Option<VerifiedModelBytes>, String> {
        let result = (self.load_verified_bytes)(asset.clone()).await?;
        if let Some(bytes) = &result
            && bytes.sha256() != asset.sha256
        {
            return Err("Model byte provider returned a different SHA-256 asset".into());
        }
        Ok(result)
    }

    pub async fn decode(
        &self,
        format: ModelFormat,
        bytes: VerifiedModelBytes,
        owner: ModelOwnerIdentity,
    ) -> Result<ValidatedMesh, String> {
        let arrays = match format {
            ModelFormat::Stl => (self.decode_stl)(bytes).await?,
            ModelFormat::Wrl => (self.decode_wrl)(bytes).await?,
            ModelFormat::Step => (self.read_step)(bytes, owner).await?,
        };
        ValidatedMesh::try_from(arrays)
    }
}

/// Arrays are held in Rc-backed immutable slices so repeated model rows share
/// one decoded allocation. Adapters should create/copy JS typed arrays at most
/// once per decoded asset and retain their JS handles alongside these slices.
#[derive(Clone, Debug, Default)]
pub struct MeshArrays {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub colors: Option<Vec<f32>>,
    pub step_bounds: Option<CadBounds>,
    pub vendor_step: Option<Rc<CadVendorStep>>,
}

#[derive(Clone, Debug)]
pub struct ValidatedMesh {
    pub positions: Rc<[f32]>,
    pub normals: Rc<[f32]>,
    pub colors: Option<Rc<[f32]>>,
    pub step_bounds: Option<CadBounds>,
    pub vendor_step: Option<Rc<CadVendorStep>>,
}

impl TryFrom<MeshArrays> for ValidatedMesh {
    type Error = String;

    fn try_from(arrays: MeshArrays) -> Result<Self, Self::Error> {
        if arrays.positions.is_empty() || !arrays.positions.len().is_multiple_of(9) {
            return Err("Model positions must contain complete triangles".into());
        }
        if arrays.normals.len() != arrays.positions.len() {
            return Err("Model normals must match the position buffer".into());
        }
        if arrays
            .positions
            .iter()
            .chain(&arrays.normals)
            .any(|value| !value.is_finite())
        {
            return Err("Model mesh contains non-finite positions or normals".into());
        }
        if let Some(colors) = &arrays.colors {
            if colors.len() != arrays.positions.len() {
                return Err("Model RGB colors must match the position buffer".into());
            }
            if colors.iter().any(|value| !value.is_finite()) {
                return Err("Model mesh contains non-finite colors".into());
            }
        }
        if let Some(vendor_step) = &arrays.vendor_step {
            let bounds = arrays
                .step_bounds
                .as_ref()
                .ok_or_else(|| "STEP model asset omitted bounds".to_owned())?;
            validate_vendor_step(
                &vendor_step.source_sha256,
                vendor_step.import_options,
                &CadMesh {
                    positions: arrays.positions.clone(),
                    normals: arrays.normals.clone(),
                },
                bounds,
                vendor_step,
            )?;
        }
        Ok(Self {
            positions: Rc::from(arrays.positions),
            normals: Rc::from(arrays.normals),
            colors: arrays.colors.map(Rc::from),
            step_bounds: arrays.step_bounds,
            vendor_step: arrays.vendor_step,
        })
    }
}

pub fn derived_step_cache_key(
    sha256: &str,
    options: CadStepImportOptions,
) -> Result<String, String> {
    if !is_sha256_hex(sha256) {
        return Err("STEP cache key requires a canonical 64-hex SHA-256".into());
    }
    let options = options.validate()?;
    let mut key = match options.preview_repair_budget_mm {
        None => sha256.to_owned(),
        Some(budget) => format!("{sha256}:repair={:016x}", budget.to_bits()),
    };
    if let Some(target) = options.target_deflection_mm {
        key.push_str(&format!(":deflection={:016x}", target.to_bits()));
    }
    Ok(key)
}

#[derive(Clone, Debug)]
pub struct DeliveredModel {
    pub id: String,
    pub mesh: Rc<ValidatedMesh>,
    /// Core-resolved module placement in the renderer's accepted board frame.
    pub matrix: Option<[f64; 16]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelFailure {
    pub reference: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default)]
pub struct ModelDeliveryRows {
    pub delivered: Vec<DeliveredModel>,
    pub pending: Vec<String>,
    pub failures: Vec<ModelFailure>,
}

impl ModelDeliveryRows {
    pub(crate) fn extend(&mut self, other: Self) {
        self.delivered.extend(other.delivered);
        self.pending.extend(other.pending);
        self.failures.extend(other.failures);
    }

    fn push_model(
        &mut self,
        id: &str,
        reference: &str,
        matrix: Option<[f64; 16]>,
        result: Option<ModelResult>,
    ) {
        match result {
            Some(Ok(mesh)) => self.delivered.push(DeliveredModel {
                id: id.to_owned(),
                mesh,
                matrix,
            }),
            Some(Err(reason)) => self.failures.push(ModelFailure {
                reference: reference.to_owned(),
                reason,
            }),
            None => self.pending.push(id.to_owned()),
        }
    }
}

impl PartialEq for ModelDeliveryRows {
    fn eq(&self, other: &Self) -> bool {
        self.pending == other.pending
            && self.failures == other.failures
            && self.delivered.len() == other.delivered.len()
            && self
                .delivered
                .iter()
                .zip(&other.delivered)
                .all(|(left, right)| {
                    left.id == right.id
                        && left.matrix == right.matrix
                        && Rc::ptr_eq(&left.mesh, &right.mesh)
                })
    }
}

/// Resolve a mounted-module model's direct asset identity using the same
/// document-first and packaged-provider semantics as preview path assets.
pub fn select_model_asset_id(
    asset_id: &str,
    document_assets: &[Asset],
    packaged_asset: impl FnOnce(&str) -> Option<ResolvedModelAsset>,
) -> AssetSelection {
    if let Some(asset) = document_assets.iter().find(|asset| asset.id == asset_id) {
        return AssetSelection::Archived(ResolvedModelAsset {
            id: asset.id.clone(),
            sha256: asset.sha256.clone(),
            filename: asset.name.clone(),
            source: ModelAssetSource::Document,
        });
    }
    packaged_asset(asset_id)
        .map(AssetSelection::Packaged)
        .unwrap_or_else(|| {
            if asset_id.starts_with("bundled-model:") {
                AssetSelection::MissingBundledProvider {
                    asset_id: asset_id.to_owned(),
                }
            } else {
                AssetSelection::MissingDocumentAsset {
                    asset_id: asset_id.to_owned(),
                }
            }
        })
}

type ModelResult = Result<Rc<ValidatedMesh>, String>;
type DeliveryTask<'a> = Pin<Box<dyn Future<Output = ()> + 'a>>;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum MeshKey {
    Preview(String, ModelFormat, bool),
    Evidence(String),
    Parametric(String),
}

impl MeshKey {
    fn for_asset(asset: &ResolvedModelAsset) -> Result<Self, String> {
        let format = ModelFormat::from_filename(&asset.filename)?;
        // Packaged STEP can use baked geometry from the worker. A document
        // asset with the same bytes uses the regular STEP reader.
        let baked = format == ModelFormat::Step
            && matches!(asset.source, ModelAssetSource::Packaged { .. });
        Ok(Self::Preview(asset.sha256.clone(), format, baked))
    }
}

#[derive(Default)]
pub struct ModelDeliveryAdapter {
    meshes: RefCell<VecDeque<(MeshKey, Rc<ValidatedMesh>)>>,
}

impl ModelDeliveryAdapter {
    fn cached(&self, key: &MeshKey) -> Option<Rc<ValidatedMesh>> {
        let mut meshes = self.meshes.borrow_mut();
        let index = meshes.iter().position(|(id, _)| id == key)?;
        let entry = meshes.remove(index)?;
        let mesh = entry.1.clone();
        meshes.push_back(entry);
        Some(mesh)
    }

    fn cache(&self, key: MeshKey, mesh: Rc<ValidatedMesh>) {
        let mut meshes = self.meshes.borrow_mut();
        meshes.retain(|(id, _)| id != &key);
        if meshes.len() == MESH_CACHE_CAPACITY {
            meshes.pop_front();
        }
        meshes.push_back((key, mesh));
    }

    pub(crate) fn clear(&self) {
        self.meshes.borrow_mut().clear();
    }

    /// Synchronous parametric socket mesh for one model path, cached by path.
    /// `None` when the path is not a parametric socket model.
    fn parametric_model(&self, path: &str) -> Option<ModelResult> {
        let key = MeshKey::Parametric(path.to_owned());
        if let Some(hit) = self.cached(&key) {
            return Some(Ok(hit));
        }
        match crate::parametric_sockets::mesh_for_path(path) {
            Some(Ok(mesh)) => {
                let mesh = Rc::new(mesh);
                self.cache(key, mesh.clone());
                Some(Ok(mesh))
            }
            Some(Err(reason)) => Some(Err(reason)),
            None => None,
        }
    }

    pub(crate) fn cached_board_models(
        &self,
        models: &[PcbModel],
        selections: &BTreeMap<String, AssetSelection>,
    ) -> ModelDeliveryRows {
        let mut rows = ModelDeliveryRows::default();
        for model in models {
            if let Some(result) = self.parametric_model(&model.path) {
                rows.push_model(&model.id, &model.reference, None, Some(result));
                continue;
            }
            let result = selected_asset(selections.get(&model.id)).and_then(MeshKey::for_asset);
            let result = match result {
                Ok(key) => self.cached(&key).map(Ok),
                Err(reason) => Some(Err(reason)),
            };
            rows.push_model(&model.id, &model.reference, None, result);
        }
        rows
    }

    pub async fn refresh_step_evidence(
        &self,
        sha: &str,
        options: CadStepImportOptions,
        batch: &str,
        is_current: Rc<dyn Fn() -> bool>,
        load: impl Future<Output = Result<MeshArrays, String>>,
    ) -> Result<Rc<ValidatedMesh>, String> {
        if !is_current() {
            return Err("evidence preparation became stale".into());
        }
        // A new collision batch may need a fresh worker proof for the same source.
        let key = MeshKey::Evidence(format!("{batch}/{}", derived_step_cache_key(sha, options)?));
        if let Some(mesh) = self.cached(&key) {
            return Ok(mesh);
        }
        let arrays = load.await?;
        if !is_current() {
            return Err("evidence preparation became stale after parsing".into());
        }
        if arrays.vendor_step.is_none() {
            return Err("evidence preparation omitted the full STEP asset".into());
        }
        let mesh = Rc::new(ValidatedMesh::try_from(arrays)?);
        self.cache(key, mesh.clone());
        Ok(mesh)
    }

    pub async fn deliver_models(
        &self,
        models: &[PcbModel],
        selections: &BTreeMap<String, AssetSelection>,
        ports: &ModelDeliveryPorts,
        owner: &ModelOwnerIdentity,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Option<ModelDeliveryRows> {
        self.deliver(
            models.iter().map(|model| {
                (
                    model.id.as_str(),
                    model.reference.as_str(),
                    None,
                    Some(model.path.as_str()),
                )
            }),
            selections,
            ports,
            owner,
            is_current,
        )
        .await
    }

    pub async fn deliver_module_placements(
        &self,
        placements: &[ModuleModelPlacement],
        selections: &BTreeMap<String, AssetSelection>,
        ports: &ModelDeliveryPorts,
        owner: &ModelOwnerIdentity,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Option<ModelDeliveryRows> {
        self.deliver(
            placements.iter().map(|placement| {
                (
                    placement.id.as_str(),
                    placement.id.as_str(),
                    Some(placement.matrix),
                    None,
                )
            }),
            selections,
            ports,
            owner,
            is_current,
        )
        .await
    }

    async fn deliver<'a>(
        &self,
        models: impl Iterator<Item = (&'a str, &'a str, Option<[f64; 16]>, Option<&'a str>)>,
        selections: &BTreeMap<String, AssetSelection>,
        ports: &ModelDeliveryPorts,
        owner: &ModelOwnerIdentity,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Option<ModelDeliveryRows> {
        let owner_current = owner.clone();
        let is_current: Rc<dyn Fn() -> bool> =
            Rc::new(move || owner_current.is_active() && is_current());
        if !is_current() {
            return None;
        }

        let mut assets = BTreeMap::new();
        let models = models
            .map(|(id, reference, matrix, path)| {
                // Parametric socket meshes resolve synchronously from the
                // model path: no asset selection, byte load, or decode port.
                if let Some(path) = path
                    && let Some(direct) = self.parametric_model(path)
                {
                    return (id, reference, matrix, Err(direct));
                }
                let key = selected_asset(selections.get(id)).and_then(|asset| {
                    let key = MeshKey::for_asset(asset)?;
                    assets.entry(key.clone()).or_insert(asset);
                    Ok(key)
                });
                (id, reference, matrix, Ok(key))
            })
            .collect::<Vec<_>>();

        let results = RefCell::new(BTreeMap::new());
        let mut tasks: Vec<DeliveryTask<'_>> = Vec::new();
        for (key, asset) in assets {
            let results = &results;
            let current = is_current.clone();
            tasks.push(Box::pin(async move {
                let result = async {
                    if !current() {
                        return Err("Model request became stale before loading".into());
                    }
                    if let Some(mesh) = self.cached(&key) {
                        return Ok(mesh);
                    }
                    let format = ModelFormat::from_filename(&asset.filename)?;
                    let mesh = Rc::new(
                        load_and_decode(ports, asset, format, owner.clone(), current).await?,
                    );
                    self.cache(key.clone(), mesh.clone());
                    Ok(mesh)
                }
                .await;
                results.borrow_mut().insert(key, result);
            }));
        }
        join_all(tasks).await;
        if !is_current() {
            return None;
        }

        let results = results.into_inner();
        let mut rows = ModelDeliveryRows::default();
        for (id, reference, matrix, key) in models {
            let result = match key {
                Err(direct) => Some(direct),
                Ok(key) => match key {
                    Ok(key) => results.get(&key).cloned(),
                    Err(reason) => Some(Err(reason)),
                },
            };
            rows.push_model(id, reference, matrix, result);
        }
        Some(rows)
    }
}

async fn load_and_decode(
    ports: &ModelDeliveryPorts,
    asset: &ResolvedModelAsset,
    format: ModelFormat,
    owner: ModelOwnerIdentity,
    is_current: Rc<dyn Fn() -> bool>,
) -> Result<ValidatedMesh, String> {
    let bytes = ports
        .load(asset)
        .await?
        .ok_or_else(|| format!("Model asset {} is not stored", asset.id))?;
    if !is_current() {
        return Err("Model request became stale after loading bytes".into());
    }
    let mesh = ports.decode(format, bytes, owner).await?;
    if !is_current() {
        return Err("Model request became stale after decoding".into());
    }
    Ok(mesh)
}

fn selected_asset(selection: Option<&AssetSelection>) -> Result<&ResolvedModelAsset, String> {
    match selection {
        Some(AssetSelection::Archived(asset) | AssetSelection::Packaged(asset)) => Ok(asset),
        Some(AssetSelection::MissingDocumentAsset { asset_id }) => {
            Err(format!("Document model asset {asset_id} is missing"))
        }
        Some(AssetSelection::MissingBundledProvider { asset_id }) => Err(format!(
            "Bundled model provider is unavailable for {asset_id}"
        )),
        Some(AssetSelection::NoAssetId) => Err("No model asset ID is mapped".into()),
        None => Err("No model asset mapping was provided".into()),
    }
}

async fn join_all(futures: Vec<DeliveryTask<'_>>) {
    let mut futures = futures.into_iter().map(Some).collect::<Vec<_>>();
    poll_fn(move |context| {
        let mut all_ready = true;
        for future in &mut futures {
            if let Some(task) = future.as_mut() {
                if task.as_mut().poll(context).is_ready() {
                    *future = None;
                } else {
                    all_ready = false;
                }
            }
        }
        if all_ready {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await
}

/// Resolve all row asset identities without inventing byte locations. The
/// document is supplied as a captured snapshot; no separate asset registry is
/// retained in this module.
pub fn resolve_preview_assets(
    models: &[PcbModel],
    reference: Option<&BoardReference>,
    native_path_assets: &BTreeMap<String, String>,
    document: &ProjectDoc,
    bundled_model_asset_id: impl Fn(&str) -> Option<String>,
    packaged_asset: impl Fn(&str) -> Option<ResolvedModelAsset>,
) -> Vec<(String, AssetSelection)> {
    models
        .iter()
        .map(|model| {
            let selection = select_model_asset(
                &model.path,
                reference,
                native_path_assets,
                &document.assets,
                |path| bundled_model_asset_id(path),
            );
            let selection = match selection {
                AssetSelection::MissingBundledProvider { asset_id } => packaged_asset(&asset_id)
                    .map(AssetSelection::Packaged)
                    .unwrap_or(AssetSelection::MissingBundledProvider { asset_id }),
                selection => selection,
            };
            (model.id.clone(), selection)
        })
        .collect()
}

/// Native preparation records paths by source asset ID because Core needs that
/// direction when materializing export artifacts. `PcbPreview` rows point the
/// other way (path -> model row), so invert only at this consumer boundary.
pub fn native_model_path_assets(
    source_paths_by_asset_id: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    source_paths_by_asset_id
        .iter()
        .map(|(asset_id, path)| (path.clone(), asset_id.clone()))
        .collect()
}

mod collision;
pub use collision::*;

#[cfg(test)]
mod tests;
