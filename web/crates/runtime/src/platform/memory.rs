//! Native platform backends: in-memory or unavailable. Renderer and CAD effects
//! stay browser-only; persistence, downloads, identity and task spawning work
//! in memory so native tests drive the real `Runtime`.
use super::{CadTransport, Files, Scheduler, Store};
#[cfg(any(test, feature = "test-support"))]
use crate::gate_driver::{GateDriver, OneShotBehavior};
use boardstudio_model::model::{KeycapSpec, ProjectDoc};
use boardstudio_web_host::cad_jobs::{CadReply, CadRequest, CadResult, CadSnapshotIdentity};
use futures_executor::{LocalPool, LocalSpawner};
use futures_task::{LocalFutureObj, LocalSpawn as _};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    future::Future,
    pin::Pin,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    task::{Context, Poll},
};

/// Same conflict message as the browser store so native and mounted runs agree.
const CONFLICT: &str =
    "This keyboard was changed or deleted in another tab. Your pending edits have been preserved.";

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Process-unique identity for native tests (the browser uses `crypto.randomUUID`).
pub fn new_unique_id() -> Result<String, String> {
    Ok(format!(
        "native-{}",
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Yield once so pool tasks interleave; wall-clock sleeping would stall native tests.
pub async fn sleep(_ms: u32) {
    struct YieldOnce(bool);

    impl Future for YieldOnce {
        type Output = ();

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if self.0 {
                Poll::Ready(())
            } else {
                self.0 = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }

    YieldOnce(false).await;
}

/// No-op natively so VirtualDom and runtime tests stay deterministic and synchronous.
pub async fn yield_for_paint() {}

#[cfg(test)]
thread_local! {
    static WARNINGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Emit a non-fatal warning (recorded in native tests, no-op otherwise).
pub fn warn(msg: &str) {
    #[cfg(test)]
    WARNINGS.with_borrow_mut(|warnings| warnings.push(msg.to_owned()));
    #[cfg(not(test))]
    let _ = msg;
}

#[cfg(test)]
pub(crate) fn take_warnings() -> Vec<String> {
    WARNINGS.with_borrow_mut(std::mem::take)
}

thread_local! {
    static TASKS: RefCell<Vec<Pin<Box<dyn Future<Output = ()>>>>> = RefCell::default();
}

/// Queue a detached future for UI hooks whose work must observe unmount
/// itself; native `VirtualDom` lifecycle tests drive it with [`poll_detached`].
pub fn spawn_detached(task: impl Future<Output = ()> + 'static) {
    TASKS.with_borrow_mut(|tasks| tasks.push(Box::pin(task)));
}

/// Drive every detached future until it pends, mirroring the browser microtask queue.
#[cfg(any(test, feature = "test-support"))]
pub fn poll_detached() {
    use std::task::Waker;
    TASKS.with_borrow_mut(|tasks| {
        tasks.retain_mut(|task| {
            task.as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        });
    });
}

/// Number of detached futures still pending on the shared queue.
#[cfg(any(test, feature = "test-support"))]
pub fn pending_detached() -> usize {
    TASKS.with_borrow(|tasks| tasks.len())
}

/// Drop every queued detached future without polling it.
#[cfg(any(test, feature = "test-support"))]
pub fn clear_detached() {
    TASKS.with_borrow_mut(Vec::clear);
}

/// Native save token; content-derived in the browser, a nonce in memory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StorageToken(String);

fn fresh_token() -> StorageToken {
    StorageToken(format!(
        "memory-token-{}",
        NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
    ))
}

impl StorageToken {
    pub fn for_document(_document: &ProjectDoc) -> Result<Self, PersistError> {
        Ok(fresh_token())
    }
}

/// Native persistence failure; same variants as the browser store.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SaveError {
    Conflict,
    Storage(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict => f.write_str(CONFLICT),
            Self::Storage(message) => f.write_str(message),
        }
    }
}

impl From<PersistError> for SaveError {
    fn from(error: PersistError) -> Self {
        Self::Storage(error.0)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PersistError(pub String);

impl std::fmt::Display for PersistError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PersistError {}

#[derive(Clone, Debug)]
pub struct SavedProject {
    pub document: ProjectDoc,
    pub token: StorageToken,
}

/// Native storage needs no lease; the session guard is a placeholder.
pub struct StorageSession;

#[cfg(any(test, feature = "test-support"))]
struct ParkedSave {
    document: ProjectDoc,
    assets: BTreeMap<String, Vec<u8>>,
    done: futures_channel::oneshot::Sender<StorageToken>,
}

struct MemoryDatabase {
    documents: BTreeMap<String, ProjectDoc>,
    assets: BTreeMap<String, Vec<u8>>,
    tokens: BTreeMap<String, StorageToken>,
    active: String,
    strings: HashMap<String, String>,
    #[cfg(any(test, feature = "test-support"))]
    gates: GateDriver,
    #[cfg(any(test, feature = "test-support"))]
    save_entered: bool,
    #[cfg(any(test, feature = "test-support"))]
    parked: Option<ParkedSave>,
}

/// In-memory document store with the `BrowserStore` surface `Runtime` uses.
/// Clones share one database like the browser store's shared IndexedDB handle.
#[derive(Clone)]
pub struct DocumentStore {
    inner: Rc<RefCell<MemoryDatabase>>,
}

impl DocumentStore {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(MemoryDatabase {
                documents: BTreeMap::new(),
                assets: BTreeMap::new(),
                tokens: BTreeMap::new(),
                active: String::new(),
                strings: HashMap::new(),
                #[cfg(any(test, feature = "test-support"))]
                gates: GateDriver::default(),
                #[cfg(any(test, feature = "test-support"))]
                save_entered: false,
                #[cfg(any(test, feature = "test-support"))]
                parked: None,
            })),
        }
    }

    pub fn observed_token(&self, id: &str) -> Option<StorageToken> {
        self.inner.borrow().tokens.get(id).cloned()
    }

    pub fn observe_token(&self, id: String, token: StorageToken) {
        self.inner.borrow_mut().tokens.insert(id, token);
    }

    pub async fn save_document_expected(
        &self,
        document: &ProjectDoc,
        assets: &BTreeMap<String, Vec<u8>>,
        expected: Option<&StorageToken>,
    ) -> Result<StorageToken, SaveError> {
        #[cfg(any(test, feature = "test-support"))]
        let behavior = self.inner.borrow_mut().gates.take_save();
        #[cfg(any(test, feature = "test-support"))]
        if let Some(behavior) = behavior {
            match behavior {
                OneShotBehavior::Fail(reason) => return Err(SaveError::Storage(reason)),
                OneShotBehavior::Hold => {
                    let (done, wait) = futures_channel::oneshot::channel();
                    {
                        let mut inner = self.inner.borrow_mut();
                        inner.save_entered = true;
                        inner.parked = Some(ParkedSave {
                            document: document.clone(),
                            assets: assets.clone(),
                            done,
                        });
                    }
                    return wait
                        .await
                        .map_err(|_| SaveError::Storage("held save was abandoned".into()));
                }
            }
        }
        self.commit_save(document, assets, expected)
    }

    fn commit_save(
        &self,
        document: &ProjectDoc,
        assets: &BTreeMap<String, Vec<u8>>,
        expected: Option<&StorageToken>,
    ) -> Result<StorageToken, SaveError> {
        let mut inner = self.inner.borrow_mut();
        if inner.tokens.get(&document.id) != expected {
            return Err(SaveError::Conflict);
        }
        let token = StorageToken::for_document(document)?;
        inner
            .documents
            .insert(document.id.clone(), document.clone());
        inner.assets.extend(
            assets
                .iter()
                .map(|(sha, bytes)| (sha.clone(), bytes.clone())),
        );
        inner.tokens.insert(document.id.clone(), token.clone());
        inner.active = document.id.clone();
        Ok(token)
    }

    /// Session-startup mirror: the memory store needs no lease and has no
    /// deferred cleanup, so there is never anything to hold or report.
    pub async fn start_session(
        &self,
    ) -> Result<(Option<StorageSession>, Option<PersistError>), PersistError> {
        Ok((None, None))
    }

    pub async fn load_document_with_token(
        &self,
        project_id: String,
    ) -> Result<Option<SavedProject>, PersistError> {
        let inner = self.inner.borrow();
        Ok(inner
            .documents
            .get(&project_id)
            .cloned()
            .and_then(|document| {
                inner
                    .tokens
                    .get(&project_id)
                    .cloned()
                    .map(|token| SavedProject { document, token })
            }))
    }

    pub async fn list_documents(&self) -> Result<Vec<ProjectDoc>, PersistError> {
        Ok(self.inner.borrow().documents.values().cloned().collect())
    }

    /// Library listing mirror: the memory store only holds decoded documents,
    /// so the unreadable side is always empty.
    pub async fn list_projects(
        &self,
    ) -> Result<boardstudio_web_host::project_listing::ProjectListing, PersistError> {
        use boardstudio_web_host::project_listing::ProjectListing;
        Ok(ProjectListing {
            documents: self.list_documents().await?,
            unreadable: Vec::new(),
        })
    }

    /// Unreadable-record deletion mirror; unreachable because [`Self::list_projects`]
    /// never reports unreadable records.
    pub async fn delete_unreadable_by_key(
        &self,
        _record: &boardstudio_web_host::project_listing::UnreadableProject,
    ) -> Result<(), PersistError> {
        Ok(())
    }

    /// Raw-record read mirror; always absent for the same reason.
    pub async fn raw_project(
        &self,
        _key: &boardstudio_web_host::project_listing::RawProjectKey,
    ) -> Result<Option<(String, StorageToken)>, PersistError> {
        Ok(None)
    }

    pub async fn load_asset(&self, sha256: String) -> Result<Option<Vec<u8>>, PersistError> {
        Ok(self.inner.borrow().assets.get(&sha256).cloned())
    }

    /// Verified asset write mirroring `BrowserStore::save_asset_bytes`.
    pub async fn save_asset_bytes(
        &self,
        sha256: String,
        bytes: Vec<u8>,
    ) -> Result<(), PersistError> {
        if boardstudio_core_kernel::hash::sha256_hex(&bytes) != sha256 {
            return Err(PersistError(format!(
                "asset bytes do not match SHA-256 key {sha256}"
            )));
        }
        self.inner.borrow_mut().assets.insert(sha256, bytes);
        Ok(())
    }

    pub async fn delete_project_expected(
        &self,
        project_id: String,
        expected: Option<&StorageToken>,
    ) -> Result<(), PersistError> {
        let mut inner = self.inner.borrow_mut();
        if inner.tokens.get(&project_id) != expected {
            return Err(PersistError(CONFLICT.into()));
        }
        inner.documents.remove(&project_id);
        inner.tokens.remove(&project_id);
        Ok(())
    }

    pub fn active_project_id(&self, fallback: &str) -> Result<String, PersistError> {
        let active = self.inner.borrow().active.clone();
        Ok(if active.is_empty() {
            fallback.to_owned()
        } else {
            active
        })
    }

    /// Hold the next save at this store; mirrors the old stub's gate surface.
    /// Tests observe it through `Runtime::{hold_next_save, save_entered, release_save}`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_next_save(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.save_entered = false;
        inner.gates.hold_next_save();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_next_save(&self, reason: impl Into<String>) {
        self.inner.borrow_mut().gates.fail_next_save(reason);
    }

    /// Whether a held save has reached this store and is still parked.
    #[cfg(any(test, feature = "test-support"))]
    pub fn save_entered(&self) -> bool {
        self.inner.borrow().save_entered
    }

    /// Complete the parked save; panics when no save is parked like the old stub.
    #[cfg(any(test, feature = "test-support"))]
    pub fn release_save(&self) {
        let parked = self.inner.borrow_mut().parked.take();
        let Some(parked) = parked else {
            panic!("no parked save");
        };
        self.inner.borrow_mut().save_entered = false;
        let token = fresh_token();
        let mut inner = self.inner.borrow_mut();
        let id = parked.document.id.clone();
        inner.documents.insert(id.clone(), parked.document);
        inner.assets.extend(parked.assets);
        inner.tokens.insert(id.clone(), token.clone());
        inner.active = id;
        let _ = parked.done.send(token);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn saved_document(&self, project_id: &str) -> Option<ProjectDoc> {
        self.inner.borrow().documents.get(project_id).cloned()
    }
}

impl Default for DocumentStore {
    fn default() -> Self {
        Self::new()
    }
}

impl Store for DocumentStore {
    fn load(&self, key: &str) -> Option<String> {
        self.inner.borrow().strings.get(key).cloned()
    }

    fn save(&self, key: &str, value: &str) {
        self.inner
            .borrow_mut()
            .strings
            .insert(key.to_owned(), value.to_owned());
    }
}

pub fn cad_pool_size() -> usize {
    1
}

/// CAD is unavailable natively; tests can supply a provider at the request boundary.
pub struct CadWorker {
    #[cfg(test)]
    reply: Box<MockCadReply>,
    #[cfg(test)]
    keycaps_print_reply: Option<Box<MockKeycapsPrintReply>>,
    #[cfg(test)]
    ready: Cell<bool>,
    #[cfg(test)]
    fail_ready: Cell<bool>,
    #[cfg(test)]
    hang_ready: Cell<bool>,
    #[cfg(test)]
    closed: Cell<bool>,
    #[cfg(test)]
    cancellations: RefCell<Vec<String>>,
}

#[cfg(test)]
type MockCadResponse = Pin<Box<dyn Future<Output = Result<CadReply, String>>>>;
#[cfg(test)]
type MockCadReply = dyn Fn(&CadRequest) -> MockCadResponse;
#[cfg(test)]
type MockKeycapsPrintResponse = Pin<Box<dyn Future<Output = Result<CadResult, String>>>>;
#[cfg(test)]
type MockKeycapsPrintReply =
    dyn Fn(&str, &str, &CadSnapshotIdentity, &[KeycapSpec]) -> MockKeycapsPrintResponse;

impl CadWorker {
    #[cfg(test)]
    pub fn mock(reply: impl Fn(&CadRequest) -> Result<CadReply, String> + 'static) -> Self {
        Self::mock_async(move |request| std::future::ready(reply(request)))
    }

    #[cfg(test)]
    pub fn mock_async<F>(reply: impl Fn(&CadRequest) -> F + 'static) -> Self
    where
        F: Future<Output = Result<CadReply, String>> + 'static,
    {
        Self {
            reply: Box::new(move |request| Box::pin(reply(request))),
            keycaps_print_reply: None,
            ready: Cell::new(true),
            fail_ready: Cell::new(false),
            hang_ready: Cell::new(false),
            closed: Cell::new(false),
            cancellations: RefCell::default(),
        }
    }

    #[cfg(test)]
    pub fn mock_keycaps_print(
        reply: impl Fn(&str, &str, &CadSnapshotIdentity, &[KeycapSpec]) -> Result<CadResult, String>
        + 'static,
    ) -> Self {
        Self::mock_keycaps_print_async(move |request_id, job_id, identity, specs| {
            std::future::ready(reply(request_id, job_id, identity, specs))
        })
    }

    #[cfg(test)]
    pub fn mock_keycaps_print_async<F>(
        reply: impl Fn(&str, &str, &CadSnapshotIdentity, &[KeycapSpec]) -> F + 'static,
    ) -> Self
    where
        F: Future<Output = Result<CadResult, String>> + 'static,
    {
        Self {
            reply: Box::new(|_| Box::pin(std::future::ready(Err("unexpected CAD request".into())))),
            keycaps_print_reply: Some(Box::new(move |request_id, job_id, identity, specs| {
                Box::pin(reply(request_id, job_id, identity, specs))
            })),
            ready: Cell::new(true),
            fail_ready: Cell::new(false),
            hang_ready: Cell::new(false),
            closed: Cell::new(false),
            cancellations: RefCell::default(),
        }
    }

    #[cfg(test)]
    pub fn mock_unready(reply: impl Fn(&CadRequest) -> Result<CadReply, String> + 'static) -> Self {
        let worker = Self::mock(reply);
        worker.ready.set(false);
        worker
    }

    #[cfg(test)]
    pub fn fail_ready(&self) {
        self.fail_ready.set(true);
    }

    #[cfg(test)]
    pub fn hang_ready(&self) {
        self.hang_ready.set(true);
    }

    pub fn new(_url: &str) -> Result<Self, String> {
        Err("CAD unavailable natively".into())
    }

    pub fn is_closed(&self) -> bool {
        #[cfg(test)]
        {
            self.closed.get()
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    pub fn is_ready(&self) -> bool {
        #[cfg(test)]
        {
            self.ready.get() && !self.closed.get()
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    pub fn take_ready_timing(&self) -> Option<(f64, f64)> {
        None
    }

    pub async fn ready(&self) -> Result<(), String> {
        #[cfg(test)]
        {
            if !self.is_closed() && self.hang_ready.get() {
                std::future::pending::<()>().await;
            }
            if !self.is_closed() && !self.fail_ready.get() {
                return Ok(());
            }
        }
        Err("CAD unavailable natively".into())
    }

    pub async fn request(
        &self,
        request: impl std::borrow::Borrow<CadRequest>,
    ) -> Result<CadReply, String> {
        #[cfg(test)]
        if !self.is_closed() {
            let reply = (self.reply)(request.borrow()).await;
            if !self.is_closed() {
                return reply;
            }
        }
        let _ = request;
        Err("CAD unavailable natively".into())
    }

    pub async fn request_packaged_step(&self, request: CadRequest) -> Result<CadReply, String> {
        self.request(request).await
    }

    pub async fn request_keycaps_preview(
        &self,
        _request_id: String,
        _job_id: String,
        _identity: CadSnapshotIdentity,
        _specs: Vec<KeycapSpec>,
    ) -> Result<CadResult, String> {
        Err("CAD unavailable natively".into())
    }

    pub async fn request_keycaps_print(
        &self,
        request_id: String,
        job_id: String,
        identity: CadSnapshotIdentity,
        specs: Vec<KeycapSpec>,
    ) -> Result<CadResult, String> {
        #[cfg(test)]
        if !self.is_closed()
            && let Some(reply) = self.keycaps_print_reply.as_ref()
        {
            let result = reply(&request_id, &job_id, &identity, &specs).await;
            if !self.is_closed() {
                return result;
            }
        }
        let _ = (request_id, job_id, identity, specs);
        Err("CAD unavailable natively".into())
    }

    pub fn cancel(&self, job_id: &str) -> Result<(), String> {
        #[cfg(test)]
        if !self.is_closed() {
            self.cancellations.borrow_mut().push(job_id.to_owned());
        }
        let _ = job_id;
        Ok(())
    }

    #[cfg(test)]
    pub fn cancellations(&self) -> Vec<String> {
        self.cancellations.borrow().clone()
    }

    pub fn close(&self) {
        #[cfg(test)]
        self.closed.set(true);
    }
}

impl CadTransport for CadWorker {
    fn is_available(&self) -> bool {
        false
    }
}

/// `LocalPool` scheduler. `spawn` also pumps the pool so native commands
/// settle synchronously; nested spawns reenter through the outer pump.
pub struct TaskScheduler {
    pool: RefCell<LocalPool>,
    spawner: LocalSpawner,
    pumping: Cell<bool>,
}

impl TaskScheduler {
    pub fn new() -> Self {
        let pool = LocalPool::new();
        let spawner = pool.spawner();
        Self {
            pool: RefCell::new(pool),
            spawner,
            pumping: Cell::new(false),
        }
    }
}

impl Default for TaskScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler for TaskScheduler {
    fn spawn<F>(&self, task: F)
    where
        F: Future<Output = ()> + 'static,
    {
        // The pool is owned by this scheduler and never shuts down, so
        // spawning cannot fail; a dropped task would hide a settled effect.
        let _ = self
            .spawner
            .spawn_local_obj(LocalFutureObj::new(Box::new(task)));
        self.pump();
    }

    fn pump(&self) {
        if self.pumping.get() {
            return;
        }
        self.pumping.set(true);
        self.pool.borrow_mut().run_until_stalled();
        self.pumping.set(false);
    }
}

/// A download recorded natively; delivery is browser-only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedDownload {
    pub filename: String,
    pub bytes: Vec<u8>,
    pub media_type: Option<String>,
}

/// Native download sink; deliveries are recorded for tests.
pub struct FileSink {
    downloads: RefCell<Vec<RecordedDownload>>,
}

impl FileSink {
    pub fn new() -> Self {
        Self {
            downloads: RefCell::new(Vec::new()),
        }
    }

    #[cfg(test)]
    pub(crate) fn take_downloads(&self) -> Vec<RecordedDownload> {
        self.downloads.take()
    }
}

impl Default for FileSink {
    fn default() -> Self {
        Self::new()
    }
}

impl Files for FileSink {
    fn download(
        &self,
        filename: &str,
        bytes: &[u8],
        media_type: Option<&str>,
    ) -> Result<(), String> {
        self.downloads.borrow_mut().push(RecordedDownload {
            filename: filename.to_owned(),
            bytes: bytes.to_vec(),
            media_type: media_type.map(str::to_owned),
        });
        Ok(())
    }
}

/// No animation frames natively; gesture frames are driven explicitly.
pub struct Frame;

impl Frame {
    pub fn cancel(self) {}
}

/// No unload guard natively.
pub struct BeforeUnload;

/// No-op idle timer handle on native.
pub struct IdleTimer;

pub fn start_idle_timer(_ms: u32, _on_fire: impl FnOnce() + 'static) -> Option<IdleTimer> {
    None
}

/// No-op `visibilitychange` listener handle on native.
pub struct VisibilityListener;

pub fn is_document_hidden() -> bool {
    false
}

pub fn attach_visibility_hidden_listener(
    _on_hidden: impl FnMut() + 'static,
) -> Option<VisibilityListener> {
    None
}

pub fn detach_before_unload(slot: &mut Option<BeforeUnload>) {
    *slot = None;
}

/// Native tests build a blank runtime; nothing restores.
pub const RESTORE_ACTIVE_PROJECT: bool = false;

/// Native tests serve no deployment base.
pub fn deployment_prefix() -> Result<&'static str, String> {
    Ok("/")
}

/// Staged-asset URLs need a page origin.
pub fn resource_url(_path: &str) -> Result<String, String> {
    Err("resource URLs are unavailable outside the browser".into())
}

/// The in-memory store is ready immediately; restoration is a no-op.
pub fn open_document_store(_restore_active_project: bool) -> Result<DocumentStore, String> {
    Ok(DocumentStore::new())
}

/// CAD is unavailable natively; construction fails fast like every request.
pub fn new_cad_worker() -> Result<CadWorker, String> {
    Err("CAD unavailable natively".into())
}

/// No unload guard natively.
pub fn arm_before_unload(
    _slot: &RefCell<Option<BeforeUnload>>,
    _should_warn: impl Fn() -> bool + 'static,
) {
}

/// No animation frames natively; tests drive `gesture_frame` explicitly.
pub fn request_frame(_callback: impl FnMut(f64) + 'static) -> Result<Option<Frame>, String> {
    Ok(None)
}

/// Native tests switch projects without prompts or validation.
pub fn confirm_project_replacement(
    _document: &ProjectDoc,
    _model: &boardstudio_application::ReadModel,
) -> Result<(), String> {
    Ok(())
}

/// File picking is browser-only; this handle is never constructed natively.
pub struct UploadedFile;

/// Byte length reported by a picked file, for the archive size guard.
pub fn file_byte_length(_file: &UploadedFile) -> f64 {
    0.0
}

/// File picking is browser-only.
pub async fn read_file_bytes(_file: UploadedFile) -> Result<Vec<u8>, String> {
    Err("file import is unavailable natively".into())
}

/// Model decoding needs the browser renderer.
pub async fn decode_stl(_bytes: Vec<u8>) -> Result<crate::model_delivery::MeshArrays, String> {
    Err("renderer unavailable natively".into())
}

/// Model decoding needs the browser renderer.
pub async fn decode_wrl(_bytes: Vec<u8>) -> Result<crate::model_delivery::MeshArrays, String> {
    Err("renderer unavailable natively".into())
}

/// Hold the next save at this store; mirrors the old stub's gate surface.
#[cfg(any(test, feature = "test-support"))]
pub fn hold_next_save(store: &DocumentStore) {
    store.hold_next_save();
}

/// Fail the next save at this store; mirrors the old stub's gate surface.
#[cfg(any(test, feature = "test-support"))]
pub fn fail_next_save(store: &DocumentStore, reason: String) {
    store.fail_next_save(reason);
}

/// Whether a held save has reached the in-memory store.
#[cfg(any(test, feature = "test-support"))]
pub fn save_entered(store: &DocumentStore) -> bool {
    store.save_entered()
}

/// Complete the parked save; panics when no save is parked like the old stub.
#[cfg(any(test, feature = "test-support"))]
pub fn release_save(store: &DocumentStore) {
    store.release_save();
}

/// The copy a completed save left in the in-memory store.
#[cfg(any(test, feature = "test-support"))]
pub fn saved_document(store: &DocumentStore, project_id: &str) -> Option<ProjectDoc> {
    store.saved_document(project_id)
}
