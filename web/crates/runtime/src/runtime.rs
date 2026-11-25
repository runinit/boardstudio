//! Browser composition runs identified effects; the headless session remains authoritative.
use crate::case_gesture_preview::{CaseGesturePreviewOwner, CaseGesturePreviewState};
use crate::case_preview::{
    CasePreviewOwnerIdentity, CasePreviewOwnerLease, NativePreviewSnapshot, NativePreviewState,
};
use crate::layout_viewer_source::{
    LayoutPreviewSnapshot, LayoutPreviewState, LayoutSourceCapture, LayoutSourceIdentity,
};
use crate::mechanical_package::{
    critical_fit_drawing, mechanical_fabrication_notes, mechanical_filename_component,
    mechanical_stl, push_mechanical_file,
};
use crate::model_delivery::{
    BoardPreviewRequest, CadCollisionResult, CadCollisionSubject, MeshArrays, ModelAssetSource,
    ModelDeliveryAdapter, ModelDeliveryPorts, ModelDeliveryRows, ModelFuture, ModelOwnerIdentity,
    ModelSourceLease, PreviewLease, PreviewSlot, PreviewSnapshot, ResolvedModelAsset,
    VerifiedModelBytes,
};
use crate::native_model_mapping::{NativeModelDeliveryState, resolve_native_model_paths};
use crate::parts_preview::{PartsPreviewCapture, PartsPreviewSnapshot};
use crate::physical_pcb::{install_source_pcb, verify_source_digest};
pub use crate::runtime_report::RuntimeNotification;
use crate::runtime_report::{RuntimeReport, publish};
pub use boardstudio_application::DirtySlices;
use boardstudio_application::{
    AcceptedSnapshot, Completion, CoreEngine, Durability, Effect, Event, JobId, Lifecycle,
    OperationId, ReadModel, SaveResult, Scope, Session, SnapshotToken, TerminalOutcome,
};
use boardstudio_core_mechanical::electrical::{
    ElectricalMode, ElectricalPlan, ElectricalPlanRequest,
};
use boardstudio_model::model::{
    ArchiveReply, Board, BoardReference, CaseAssemblyIR, CaseIR, CompiledFootprint,
    HardwareTopology, KeycapSpec, Material, MechanicalAssembly, MechanicalBuiltinProfile,
    MechanicalConfiguration, MechanicalExtraction, MechanicalPartProfile, MechanicalPurposeMapping,
    MechanicalSwitchFamily, Operation, OutlineExportFormat, OutlineFeature, OutlineSettings,
    PcbModel, PcbPreview, PrepareExportRequest, PreparedCaseAssemblyIR, PreparedCaseIR, ProjectDoc,
    Severity,
};

use boardstudio_web_host::browser::browser_uuid;
use boardstudio_web_host::host::{
    BrowserStore, SaveError, SavedProject, StorageSession, StorageToken,
};
use boardstudio_web_host::{
    cad_jobs::{
        CadCollisionQuery, CadGeneratedAnalysis, CadGeneratedAnalysisRequest, CadJobError,
        CadOperation, CadRequest, CadResult, CadSnapshotIdentity, CadStepImportOptions,
        CadVendorStep, MAX_SAFE_INTEGER, captured_case_document, captured_case_scene,
        captured_pcb_source, prepare_captured_case, validate_reply,
    },
    cad_worker::CadWorker,
};

fn new_cad_worker() -> Result<Rc<CadWorker>, String> {
    let url = resource_url("assets/cad-worker/entry.js")?;
    CadWorker::new(&url)
        .map(Rc::new)
        .map_err(|error| error.to_string())
}

fn prepared_cad_request(
    request_id: String,
    job_id: String,
    identity: &CadSnapshotIdentity,
    operation: CadOperation,
    prepared: boardstudio_model::model::PreparedCaseAssemblyIR,
) -> CadRequest {
    CadRequest {
        prepared: Some(prepared),
        ..cad_request(request_id, job_id, identity, operation)
    }
}

fn cad_request(
    request_id: String,
    job_id: String,
    identity: &CadSnapshotIdentity,
    operation: CadOperation,
) -> CadRequest {
    CadRequest {
        request_id,
        job_id,
        identity: identity.clone(),
        operation,
        prepared: None,
        source_sha256: None,
        step_import_options: None,
        collision_query: None,
        generated_analysis_request: None,
        collision_meshes: None,
        input_bytes: Vec::new(),
    }
}

fn captured_board_contours(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<Option<Vec<boardstudio_model::model::Contour>>, CadJobError> {
    Ok(captured_case_scene(snapshot, scope)?
        .board_contours
        .into_iter()
        .find(|board| board.board_id == scope.board_id)
        .map(|board| board.contours))
}

struct PhysicalStepAssembly {
    prepared: boardstudio_web_host::cad_jobs::PreparedCadSnapshot,
    pcb_source: Option<boardstudio_web_host::cad_jobs::CapturedPcbSource>,
    pcb_source_thickness: Option<f64>,
}

pub use crate::case_generation_lifecycle::CadScene;

#[derive(Clone, Debug, PartialEq)]
pub struct KeycapsPreviewInput {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub specs: Vec<KeycapSpec>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeycapsCadPreview {
    pub generation: u64,
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub specs: Vec<KeycapSpec>,
    pub bodies: Vec<boardstudio_web_host::cad_jobs::CadBodyMesh>,
}

use gloo_timers::future::TimeoutFuture;
use js_sys::{Array, Reflect, Uint8Array};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, VecDeque},
    future::Future,
    pin::Pin,
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Blob, BlobPropertyBag, HtmlAnchorElement, SvgElement, Url};

type Notifier = Rc<dyn Fn()>;
pub type DirtyNotifier = Rc<dyn Fn(DirtySlices)>;
type Frame = (i32, Closure<dyn FnMut(f64)>);
fn terminal_report(outcome: TerminalOutcome, export: Option<&ExportKind>) -> Option<RuntimeReport> {
    let (message, alert, transient) = match outcome {
        TerminalOutcome::Completed => match export? {
            ExportKind::BoardOutline { .. } => return None,
            kind => {
                let status = match kind {
                    ExportKind::Firmware => "Saved locally.",
                    ExportKind::ProjectCopy { .. } => "Project copy downloaded.",
                    _ => "Export finished.",
                };
                (status.into(), false, true)
            }
        },
        TerminalOutcome::Rejected(reason) | TerminalOutcome::ExecutorFailed(reason) => {
            (reason, export.is_some(), export.is_some())
        }
        TerminalOutcome::PersistenceFailed(_) => return None,
        TerminalOutcome::Cancelled => (
            "Cancelled.".into(),
            false,
            !matches!(export, Some(ExportKind::BoardOutline { .. })),
        ),
        TerminalOutcome::Closed => ("Editor closed.".into(), false, false),
        TerminalOutcome::Superseded => return None,
    };
    Some(RuntimeReport {
        message,
        is_alert: alert,
        notification_error: transient.then_some(alert),
    })
}

fn pcb_wiring_is_applied(document: &ProjectDoc, plan: &ElectricalPlan) -> bool {
    let Some(board_id) = plan.board_id.as_deref() else {
        return false;
    };
    if plan.revision != document.revision {
        return false;
    }
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return false;
    };
    let configuration = document.hardware.as_ref().and_then(|hardware| {
        hardware
            .boards
            .iter()
            .find(|entry| entry.board_id == board_id)
    });
    let prefix = format!("generated/electrical/{board_id}/");
    let current = document
        .nets
        .iter()
        .filter(|net| net.id.starts_with(&prefix))
        .collect::<Vec<_>>();
    current.len() == plan.nets.len()
        && configuration.is_some_and(|configuration| {
            configuration.mode == plan.mode
                && configuration.controller_part_id == plan.controller_part_id
        })
        && plan
            .nets
            .iter()
            .all(|net| current.contains(&net) && board.net_ids.contains(&net.id))
}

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

impl DocumentPersistence for BrowserStore {
    fn observed_token(&self, id: &str) -> Option<StorageToken> {
        BrowserStore::observed_token(self, id)
    }

    fn observe_token(&self, id: String, token: StorageToken) {
        BrowserStore::observe_token(self, id, token);
    }

    fn save_document<'a>(
        &'a self,
        document: &'a ProjectDoc,
        assets: &'a BTreeMap<String, Vec<u8>>,
        expected: Option<&'a StorageToken>,
    ) -> Pin<Box<dyn Future<Output = Result<StorageToken, SaveError>> + 'a>> {
        Box::pin(async move {
            BrowserStore::save_document_expected(self, document, assets, expected).await
        })
    }
}

impl PartialEq for CadScene {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

/// Allocate the same browser UUID used by the Session-owned project lifecycle.
pub fn new_project_id() -> Result<String, String> {
    browser_uuid()
}

type GeneratedAnalysisResult =
    Result<Rc<boardstudio_web_host::cad_jobs::CadGeneratedAnalysis>, String>;
struct PendingGeneratedAnalysis {
    task: String,
    batch: u64,
    waiters: Vec<futures_channel::oneshot::Sender<GeneratedAnalysisResult>>,
}

struct StepReadContext {
    scope: Scope,
    token: SnapshotToken,
    revision: u64,
    is_current: Rc<dyn Fn() -> bool>,
    collision: bool,
}

fn generated_analysis_cache_key(
    scene: &CadScene,
    geometry_identity: &str,
    target: Option<f64>,
) -> String {
    format!(
        "{:?}/{}/{geometry_identity}/{:?}",
        scene.scope,
        scene.token.0,
        target.map(f64::to_bits)
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExportKind {
    ProjectCopy { embed_used_models: bool },
    Step,
    KeycapsStl,
    Firmware,
    Footprints,
    PcbHandoff { draft: bool },
    Mechanical { filename: String },
    BoardOutline { dxf: bool },
}

#[derive(Clone)]
struct ExportState {
    kind: ExportKind,
    token: SnapshotToken,
    scope: Scope,
}

type BeforeUnloadClosure = Closure<dyn FnMut(web_sys::Event)>;

pub struct Runtime {
    session: RefCell<Session>,
    pub(crate) operation_outcomes: crate::operation_outcomes::OperationOutcomes,
    pub store: BrowserStore,
    next_operation: Cell<u64>,
    frames: RefCell<BTreeMap<u64, Frame>>,
    surface: RefCell<Option<SvgElement>>,
    dirty_notifier: RefCell<Option<DirtyNotifier>>,
    notify: RefCell<Option<Notifier>>,
    notify_durability: RefCell<Option<Notifier>>,
    status: RefCell<RuntimeReport>,
    notifications: RefCell<Vec<RuntimeNotification>>,
    embed_used_models: Cell<bool>,
    storage: state::StorageState,
    workers: state::CadWorkerPool,
    previews: state::PreviewState,
    collision: state::CollisionState,
    #[cfg(any(test, feature = "test-support"))]
    test: TestRuntimeState,
}

#[cfg(any(test, feature = "test-support"))]
type KeycapsPreviewTestExecutor = dyn Fn(
    KeycapsPreviewInput,
) -> crate::model_delivery::ModelFuture<
    Vec<boardstudio_web_host::cad_jobs::CadBodyMesh>,
>;

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct TestRuntimeState {
    keycaps_preview_test_executor: RefCell<Option<Rc<KeycapsPreviewTestExecutor>>>,
    in_process_adapters: RefCell<Option<Rc<dyn test_hooks::InstalledAdapters>>>,
    held_effects: RefCell<Vec<Effect>>,
    in_process_drives: RefCell<Vec<futures_channel::oneshot::Receiver<()>>>,
}

#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(
    feature = "test-support",
    allow(clippy::unwrap_used, clippy::expect_used)
)]
impl Runtime {
    pub fn set_cad_scene_test(&self, scene: Option<Rc<CadScene>>) {
        *self.previews.cad_scene.borrow_mut() = scene;
        self.notify_dirty(DirtySlices::PREVIEWS);
    }

    pub fn set_keycaps_preview_executor_test(&self, executor: Rc<KeycapsPreviewTestExecutor>) {
        *self.test.keycaps_preview_test_executor.borrow_mut() = Some(executor);
    }
}

struct ProjectDeletionLease {
    runtime: Rc<Runtime>,
}

impl Drop for ProjectDeletionLease {
    fn drop(&mut self) {
        self.runtime.storage.project_deletion_pending.set(false);
    }
}

mod collision;
mod effects;
mod export_bytes;
mod exports;
mod state;
fn packaged_model_asset(asset_id: &str) -> Option<crate::model_delivery::ResolvedModelAsset> {
    use crate::model_delivery::{ModelAssetSource, ResolvedModelAsset};
    let model = crate::bundled_models::bundled_model(asset_id)?;
    Some(ResolvedModelAsset {
        id: model.id.to_owned(),
        sha256: model.sha256.to_owned(),
        filename: model.filename.to_owned(),
        source: ModelAssetSource::Packaged {
            url_path: model.url_path.to_owned(),
        },
    })
}

fn unique_model_paths(models: &[PcbModel]) -> Vec<String> {
    models
        .iter()
        .map(|model| model.path.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

async fn bundled_preview_paths(
    models: &[PcbModel],
) -> Result<BTreeMap<String, Option<String>>, String> {
    let paths = unique_model_paths(models);
    if paths.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids = crate::bundled_models::generated_model_asset_ids_for_paths(&paths).await?;
    if ids.len() != paths.len() {
        return Err("Model path resolver returned an incomplete mapping".into());
    }
    Ok(paths.into_iter().zip(ids).collect())
}

struct PreviewModelBatch<'a> {
    adapter: &'a ModelDeliveryAdapter,
    owner: ModelOwnerIdentity,
    ports: ModelDeliveryPorts,
    is_current: Rc<dyn Fn() -> bool>,
}

impl PreviewModelBatch<'_> {
    async fn deliver_board_with_bundled(
        &self,
        models: &[PcbModel],
        reference: Option<&BoardReference>,
        path_assets: &BTreeMap<String, String>,
        document: &ProjectDoc,
    ) -> Result<Option<ModelDeliveryRows>, String> {
        let bundled = bundled_preview_paths(models).await?;
        if !(self.is_current)() {
            return Ok(None);
        }
        Ok(self
            .deliver_board_models(models, reference, path_assets, document, &bundled)
            .await)
    }

    async fn deliver_board_models(
        &self,
        models: &[PcbModel],
        reference: Option<&BoardReference>,
        path_assets: &BTreeMap<String, String>,
        document: &ProjectDoc,
        bundled_ids_by_path: &BTreeMap<String, Option<String>>,
    ) -> Option<ModelDeliveryRows> {
        let native_paths = crate::model_delivery::native_model_path_assets(path_assets);
        let selections = crate::model_delivery::resolve_preview_assets(
            models,
            reference,
            &native_paths,
            document,
            |path| bundled_ids_by_path.get(path).cloned().flatten(),
            packaged_model_asset,
        )
        .into_iter()
        .collect();
        self.adapter
            .deliver_models(
                models,
                &selections,
                &self.ports,
                &self.owner,
                self.is_current.clone(),
            )
            .await
    }

    async fn deliver_module_placements(
        &self,
        placements: &[boardstudio_model::model::ModuleModelPlacement],
        document: &ProjectDoc,
    ) -> Option<ModelDeliveryRows> {
        let selections = placements
            .iter()
            .map(|placement| {
                let selection = crate::model_delivery::select_model_asset_id(
                    &placement.asset_id,
                    &document.assets,
                    packaged_model_asset,
                );
                (placement.id.clone(), selection)
            })
            .collect::<BTreeMap<_, _>>();
        self.adapter
            .deliver_module_placements(
                placements,
                &selections,
                &self.ports,
                &self.owner,
                self.is_current.clone(),
            )
            .await
    }
}

mod layout_preview;
mod mechanical_export;
mod projects;
mod scene_preview;
mod sources;

use mechanical_export::authored_case_filename;

impl Runtime {
    fn weak_guard(
        self: &Rc<Self>,
        check: impl Fn(&Self) -> bool + 'static,
    ) -> Rc<dyn Fn() -> bool> {
        let weak = Rc::downgrade(self);
        Rc::new(move || weak.upgrade().is_some_and(|runtime| check(&runtime)))
    }

    fn accepted_for_preview(
        &self,
        scope: &Scope,
        token: SnapshotToken,
        revision: u64,
        label: &str,
    ) -> Result<AcceptedSnapshot, String> {
        let accepted = self
            .accepted_snapshot()
            .ok_or_else(|| format!("No accepted project is available for {label} preview"))?;
        if !self.snapshot_current(token, scope) || accepted.document.revision != revision {
            return Err(format!(
                "The accepted {label} preview source changed before preparation"
            ));
        }
        Ok(accepted)
    }

    fn next_safe_operation(&self, label: &str) -> Result<u64, String> {
        let operation = self.operation().0;
        if operation == 0 || operation > MAX_SAFE_INTEGER {
            return Err(format!("{label} is outside the safe integer range"));
        }
        Ok(operation)
    }

    fn preview_model_batch(
        self: &Rc<Self>,
        scope: &Scope,
        token: SnapshotToken,
        revision: u64,
        lease: Rc<dyn ModelSourceLease>,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> PreviewModelBatch<'_> {
        PreviewModelBatch {
            adapter: &self.previews.case_model_delivery,
            owner: ModelOwnerIdentity::capture(token, lease),
            ports: self.model_delivery_ports(scope.clone(), token, revision, is_current.clone()),
            is_current,
        }
    }

    async fn load_document_asset(&self, sha256: &str) -> Result<Option<Vec<u8>>, String> {
        let cached = self.storage.assets.borrow().get(sha256).cloned();
        if cached.is_some() {
            return Ok(cached);
        }
        self.store
            .load_asset(sha256.to_owned())
            .await
            .map(|bytes| bytes.map(|bytes| bytes.to_vec()))
            .map_err(|error| error.to_string())
    }

    pub fn new() -> Result<Rc<Self>, String> {
        Self::new_with_restoration(true)
    }

    fn new_with_restoration(restore_active_project: bool) -> Result<Rc<Self>, String> {
        let prefix = deployment_prefix()?;
        let store = if restore_active_project {
            BrowserStore::scoped(if prefix == "/" { "root" } else { "boardstudio" })
        } else {
            BrowserStore::new(format!("boardstudio-test-{}", browser_uuid()?))
        }
        .map_err(|e| e.to_string())?;
        Self::new_with_store(restore_active_project, store)
    }

    fn new_with_store(
        restore_active_project: bool,
        store: BrowserStore,
    ) -> Result<Rc<Self>, String> {
        #[cfg(not(any(test, feature = "test-support")))]
        let prefix = deployment_prefix()?;
        let storage = state::StorageState::new(&store, restore_active_project);
        let runtime = Rc::new(Self {
            session: RefCell::new(Session::new()),
            operation_outcomes: crate::operation_outcomes::OperationOutcomes::default(),
            store,
            next_operation: Cell::new(1),
            frames: RefCell::new(BTreeMap::new()),
            surface: RefCell::new(None),
            dirty_notifier: RefCell::default(),
            notify: RefCell::default(),
            notify_durability: RefCell::default(),
            status: RefCell::new(RuntimeReport::status(
                "Open a saved keyboard or an editable demo copy.",
            )),
            notifications: RefCell::default(),
            embed_used_models: Cell::new(true),
            storage,
            workers: Default::default(),
            previews: Default::default(),
            collision: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            test: Default::default(),
        });
        // Storage cleanup finishes before any editor, import, or restored history can use assets.
        if restore_active_project {
            let weak = Rc::downgrade(&runtime);
            let store = runtime.store.clone();
            spawn_local(async move {
                let result = store.start_session().await;
                if let Some(runtime) = weak.upgrade() {
                    match result {
                        Ok((lease, cleanup_error)) => {
                            *runtime.storage.storage_session.borrow_mut() = lease;
                            runtime.storage.storage_initializing.set(false);
                            runtime.restore_active_project();
                            if let Some(error) = cleanup_error {
                                runtime.report(format!("Unused model cleanup was deferred; saved keyboards were kept: {error}"));
                            }
                            runtime.notify_dirty(DirtySlices::STATUS);
                        }
                        Err(error) => {
                            runtime.storage_initialization_failed(&error.to_string());
                        }
                    }
                }
            });
        }
        // Test servers do not serve the release service worker, so registering it only races
        // a 404 report against whatever status the test is observing.
        #[cfg(not(any(test, feature = "test-support")))]
        let weak = Rc::downgrade(&runtime);
        #[cfg(not(any(test, feature = "test-support")))]
        spawn_local(async move {
            if let Err(error) = boardstudio_web_host::host::register_offline(prefix).await
                && let Some(runtime) = weak.upgrade()
            {
                runtime.report(format!("Offline setup failed; this keyboard still needs an online connection: {error:?}"));
            }
        });
        if restore_active_project && let Some(window) = web_sys::window() {
            let runtime_ref = Rc::downgrade(&runtime);
            let listener =
                Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
                    if runtime_ref.upgrade().is_some_and(|runtime| {
                        runtime.with_model(|model| {
                            matches!(
                                model.durability,
                                Durability::Saving { .. } | Durability::Failed { .. }
                            )
                        })
                    }) {
                        event.prevent_default();
                        let _ = Reflect::set(event.as_ref(), &"returnValue".into(), &JsValue::TRUE);
                    }
                });
            if window
                .add_event_listener_with_callback("beforeunload", listener.as_ref().unchecked_ref())
                .is_ok()
            {
                *runtime.storage.before_unload.borrow_mut() = Some(listener);
            }
        }
        Ok(runtime)
    }
    fn restore_active_project(self: &Rc<Self>) {
        match self.store.active_project_id("") {
            Ok(project_id) if !project_id.is_empty() => self.open_saved(project_id),
            Ok(_) => {}
            Err(error) => self.report(format!(
                "Could not read the last active keyboard preference; choose a saved keyboard from the library. {error}"
            )),
        }
    }
    pub fn operation(&self) -> OperationId {
        let id = self.next_operation.get();
        self.next_operation.set(id.saturating_add(1));
        OperationId(id)
    }
    pub fn scope(&self) -> Option<boardstudio_application::Scope> {
        self.session.borrow().scope()
    }
    pub fn scope_epoch(&self) -> u64 {
        self.session.borrow().scope_epoch()
    }

    pub fn model(&self) -> ReadModel {
        self.with_model(Clone::clone)
    }

    /// Read the current model during a synchronous borrow of the session.
    pub fn with_model<R>(&self, f: impl FnOnce(&ReadModel) -> R) -> R {
        f(self.session.borrow().read_model())
    }

    fn accepted_snapshot(&self) -> Option<AcceptedSnapshot> {
        self.with_model(|model| model.accepted.clone())
    }

    /// Load a reviewed bundled switch fit into the Parts editor's local draft.
    /// This never submits an accepted edit; the existing Parts profile Save path
    /// remains the sole owner of document history.
    pub fn standard_switch_profile(
        &self,
        definition_id: String,
        family: MechanicalSwitchFamily,
        plate_to_pcb: f64,
    ) -> Result<MechanicalPartProfile, String> {
        let source = match family {
            MechanicalSwitchFamily::Mx => MechanicalBuiltinProfile::MxSwitch,
            MechanicalSwitchFamily::ChocV1 => MechanicalBuiltinProfile::ChocV1Switch,
            MechanicalSwitchFamily::ChocV2 => MechanicalBuiltinProfile::ChocV2Switch,
        };
        CoreEngine::mechanical_profile(definition_id, source, plate_to_pcb)
    }

    /// Import a source-owned KiCad footprint through the existing artifact worker.
    /// The Parts owner admits the returned definition into Session after rechecking scope.
    pub fn import_footprint(
        &self,
        _request_id: String,
        definition_id: String,
        source: String,
    ) -> Result<CompiledFootprint, String> {
        boardstudio_core::artifact::import_footprint(&source, &definition_id)
            .map_err(|error| error.format_with_diagnostics())
    }

    /// Read KiCad mechanical geometry for a Parts editor draft. The caller owns the
    /// selected-definition and scope admission before applying any returned geometry.
    pub fn extract_mechanical_profile(
        &self,
        _request_id: String,
        source: String,
        mappings: Vec<MechanicalPurposeMapping>,
        max_deviation_mm: f64,
    ) -> Result<MechanicalExtraction, String> {
        boardstudio_core::artifact::extract_mechanical(&source, &mappings, max_deviation_mm)
            .map_err(|error| error.format_with_diagnostics())
    }

    /// Ask the document Core to project candidate matrices with its authoritative
    /// layout geometry. This is a private preview path; candidates are never installed in Session.
    pub fn project_matrices(
        &self,
        base_revision: u64,
        matrices: Vec<boardstudio_model::model::Matrix>,
    ) -> Result<Vec<boardstudio_model::model::MatrixScene>, String> {
        let session = self.session.borrow();
        if session.read_model().lifecycle == Lifecycle::Closed {
            return Err("Matrix preview failed: editor is closed".into());
        }
        session.project_matrices(base_revision, matrices)
    }
    fn storage_initialization_failed(&self, error: &str) {
        let message =
            format!("Storage could not be initialized safely. Reload this page to retry. {error}");
        *self.storage.storage_error.borrow_mut() = Some(message.clone());
        self.apply_report(RuntimeReport::alert(message));
    }

    /// Whether storage is ready for project imports, or why initialization failed.
    pub fn storage_readiness(&self) -> Result<bool, String> {
        match self.storage.storage_error.borrow().as_ref() {
            Some(error) => Err(error.clone()),
            None => Ok(!self.storage.storage_initializing.get()),
        }
    }
    pub fn status(&self) -> String {
        self.status.borrow().message.clone()
    }
    pub fn status_is_alert(&self) -> bool {
        self.status.borrow().is_alert
    }
    pub fn status_is_transient(&self) -> bool {
        self.status.borrow().notification_error.is_some()
    }
    /// Drain every pending result in order, including identical results between renders.
    /// Only the shell consumes this queue; reading it does not trigger another render.
    pub fn take_notifications(&self) -> Vec<RuntimeNotification> {
        crate::runtime_report::take_notifications(&self.notifications)
    }
    pub fn embed_used_models(&self) -> bool {
        self.embed_used_models.get()
    }
    pub fn set_embed_used_models(&self, value: bool) {
        if self.embed_used_models.replace(value) != value {
            self.notify_dirty(DirtySlices::STATUS);
        }
    }

    pub fn subscribe_dirty(&self, notify: DirtyNotifier) {
        *self.dirty_notifier.borrow_mut() = Some(notify);
    }

    pub fn unsubscribe_dirty(&self) {
        self.dirty_notifier.borrow_mut().take();
    }

    // Wave 2–3 compatibility for UI callers using the separate legacy callbacks.
    pub fn subscribe(&self, notify: Notifier) {
        *self.notify.borrow_mut() = Some(notify);
    }
    /// Observe save-only changes independently of workbench snapshots.
    pub fn subscribe_durability(&self, notify: Notifier) {
        *self.notify_durability.borrow_mut() = Some(notify);
    }

    pub fn unsubscribe_durability(&self) {
        self.notify_durability.borrow_mut().take();
    }

    pub fn unsubscribe(&self) {
        self.notify.borrow_mut().take();
    }
    pub fn surface(&self, surface: SvgElement) {
        *self.surface.borrow_mut() = Some(surface);
    }
    pub fn report(&self, status: impl Into<String>) {
        self.apply_report(RuntimeReport::status(status));
    }
    fn alert(&self, status: impl Into<String>) {
        self.apply_report(RuntimeReport::alert(status));
    }
    fn apply_report(&self, report: RuntimeReport) {
        self.record_report(report);
        self.notify_dirty(DirtySlices::STATUS);
    }

    fn record_report(&self, report: RuntimeReport) {
        publish(&self.status, &self.notifications, report, || {});
    }
    fn notify_dirty(&self, dirty: DirtySlices) {
        if dirty.is_empty() {
            return;
        }
        let dirty_notifier = self.dirty_notifier.borrow().clone();
        let durability_only =
            crate::runtime_report::legacy_durability_only(dirty, &self.status.borrow());
        let legacy_notifier = if durability_only {
            self.notify_durability.borrow().clone()
        } else {
            None
        }
        .or_else(|| self.notify.borrow().clone());

        if let Some(notify) = dirty_notifier {
            notify(dirty);
        }
        if let Some(notify) = legacy_notifier {
            notify();
        }
    }
    pub fn cancel_case_gesture_preview(
        &self,
        owner: &crate::case_gesture_preview::CaseGesturePreviewOwner,
    ) {
        if self.previews.cancel_gesture(owner, &self.workers) {
            self.notify_dirty(DirtySlices::PREVIEWS);
        }
    }

    fn case_gesture_preview_is_current(
        &self,
        owner: &crate::case_gesture_preview::CaseGesturePreviewOwner,
    ) -> bool {
        self.previews
            .case_gesture_preview
            .borrow()
            .is_current(owner)
            && self.snapshot_current(owner.snapshot_token, &owner.scope)
    }

    pub fn cancel_native_case_preview(&self) {
        self.previews.cancel_native_case_preview(&self.workers);
    }

    pub fn observe_operation(
        &self,
        operation: OperationId,
    ) -> crate::operation_outcomes::OutcomeSlot {
        self.operation_outcomes.observe(operation)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.storage.detach_before_unload();
        self.cancel_frames();
        self.workers.close_all();
    }
}

#[path = "collision_check.rs"]
mod collision_check;

pub use collision_check::{CollisionCheckInput, CollisionCheckReport};

pub fn deployment_prefix() -> Result<&'static str, String> {
    let path = web_sys::window()
        .ok_or("window unavailable")?
        .location()
        .pathname()
        .map_err(|e| format!("{e:?}"))?;
    Ok(
        if path == "/boardstudio" || path.starts_with("/boardstudio/") {
            "/boardstudio/"
        } else {
            "/"
        },
    )
}
pub fn resource_url(path: &str) -> Result<String, String> {
    let origin = web_sys::window()
        .ok_or("window unavailable")?
        .location()
        .origin()
        .map_err(|e| format!("{e:?}"))?;
    Ok(format!("{origin}{}{path}", deployment_prefix()?))
}
fn deliver(bytes: &[u8], filename: &str, media_type: Option<&str>) -> Result<(), String> {
    let parts = Array::new();
    parts.push(&Uint8Array::from(bytes));
    let blob = if let Some(media_type) = media_type {
        let options = BlobPropertyBag::new();
        options.set_type(media_type);
        Blob::new_with_u8_array_sequence_and_options(&parts, &options)
            .map_err(|e| format!("{e:?}"))?
    } else {
        Blob::new_with_u8_array_sequence(&parts).map_err(|e| format!("{e:?}"))?
    };
    let url = Url::create_object_url_with_blob(&blob).map_err(|e| format!("{e:?}"))?;
    let result = (|| {
        let document = web_sys::window()
            .and_then(|w| w.document())
            .ok_or("document unavailable")?;
        let anchor = document
            .create_element("a")
            .map_err(|e| format!("{e:?}"))?
            .dyn_into::<HtmlAnchorElement>()
            .map_err(|e| format!("{e:?}"))?;
        anchor.set_href(&url);
        anchor.set_download(filename);
        let body = document.body().ok_or("document body unavailable")?;
        body.append_child(&anchor).map_err(|e| format!("{e:?}"))?;
        anchor.click();
        anchor.remove();
        Ok(())
    })();
    if result.is_ok() {
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(1_000).await;
            let _ = Url::revoke_object_url(&url);
        });
    } else {
        let _ = Url::revoke_object_url(&url);
    }
    result
}

#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(
    feature = "test-support",
    allow(clippy::unwrap_used, clippy::expect_used)
)]
#[path = "test_hooks.rs"]
pub mod test_hooks;
