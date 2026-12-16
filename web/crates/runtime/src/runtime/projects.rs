//! Project lifecycle: creating, opening, importing, deleting and recovering saved projects.
use super::*;

fn new_keyboard() -> Result<ProjectDoc, String> {
    let project_id = platform::new_unique_id()?;
    let board_id = platform::new_unique_id()?;
    let outline_id = platform::new_unique_id()?;
    let mut document = ProjectDoc::empty(&project_id, "Untitled keyboard");
    document.outline.push(OutlineFeature::PartEnvelope {
        connections: Vec::new(),
        settings: OutlineSettings::default(),
        id: outline_id.clone(),
        part_ids: Vec::new(),
        margin: 7.0,
        operation: Operation::Add,
    });
    document.boards.push(Board {
        id: board_id,
        name: "Main board".into(),
        outline_ids: vec![outline_id],
        part_ids: Vec::new(),
        net_ids: Vec::new(),
        thickness: 1.6,
        traces: Vec::new(),
        vias: Vec::new(),
    });
    document.materials.push(Material {
        id: "pla".into(),
        name: "PLA".into(),
        thickness: 3.0,
    });
    Ok(document)
}

impl Runtime {
    pub fn create_new_keyboard(
        self: Rc<Self>,
    ) -> Result<impl Future<Output = Result<Option<AcceptedSnapshot>, String>>, String> {
        let sequence = self.storage.begin_open()?;
        let document = new_keyboard()?;
        self.confirm_project_replacement(&document)?;
        let open = self.clone().start_open(document);
        Ok(async move {
            let saved = open.await?;
            // Later Library actions suppress the guide, even if they never submit a replacement.
            Ok((self.storage.open_sequence.get() == sequence).then_some(saved))
        })
    }

    pub fn open_demo_copy(self: &Rc<Self>, mut document: ProjectDoc) -> Result<(), String> {
        self.storage.begin_open()?;
        document.id = platform::new_unique_id()?;
        document.revision = 0;
        self.confirm_project_replacement(&document)?;
        self.submit_open(self.operation(), document);
        Ok(())
    }

    pub(super) fn submit_open(self: &Rc<Self>, operation: OperationId, document: ProjectDoc) {
        let _span = crate::perf::PerfSpan::new("bs:open_document");
        self.apply_async(|session| session.open_document(operation, document));
    }

    // Register and submit synchronously. Native saves and invalid opens can
    // already have settled by the time the owner first polls the result.
    fn start_open(
        self: Rc<Self>,
        document: ProjectDoc,
    ) -> impl Future<Output = Result<AcceptedSnapshot, String>> {
        let id = document.id.clone();
        let epoch = self.session.borrow().next_open_epoch();
        let operation = self.operation();
        let outcome = self.operation_outcomes.observe(operation);
        self.submit_open(operation, document);
        async move {
            #[cfg(any(test, feature = "test-support"))]
            test_hooks::run_pending(&self).await;
            match outcome.await {
                Ok(TerminalOutcome::Completed) => {}
                Ok(
                    TerminalOutcome::Rejected(reason)
                    | TerminalOutcome::PersistenceFailed(reason)
                    | TerminalOutcome::ExecutorFailed(reason),
                ) => return Err(reason),
                Ok(TerminalOutcome::Superseded) => {
                    return Err("A newer project open superseded this one.".into());
                }
                _ => return Err("The keyboard could not be opened. Try again.".into()),
            }
            // The request sequence guards loads before submission. Only an admitted
            // replacement can supersede a saved variant while its caller awaits delivery.
            let session = self.session.borrow();
            let model = session.read_model();
            model
                .accepted
                .as_ref()
                .filter(|saved| {
                    let revision = saved.document.revision;
                    !session.has_pending_open()
                        && saved.session_epoch == epoch
                        && saved.document.id == id
                        && model.lifecycle == Lifecycle::Ready
                        && model.durability == Durability::Saved { revision }
                })
                .cloned()
                .ok_or_else(|| {
                    "The keyboard changed or closed before it could open. Try again.".into()
                })
        }
    }

    pub async fn open_variant(
        self: &Rc<Self>,
        document: ProjectDoc,
    ) -> Result<AcceptedSnapshot, String> {
        self.storage.begin_open()?;
        self.open_replacement(document).await
    }

    async fn open_replacement(
        self: &Rc<Self>,
        document: ProjectDoc,
    ) -> Result<AcceptedSnapshot, String> {
        use std::{pin::pin, task::Poll};
        let mut open = pin!(self.clone().start_open(document));
        let mut deadline = pin!(platform::sleep(30_000));
        std::future::poll_fn(|cx| {
            if let Poll::Ready(result) = open.as_mut().poll(cx) {
                return Poll::Ready(result);
            }
            deadline
                .as_mut()
                .poll(cx)
                .map(|()| Err("Saving timed out. The original keyboard was kept.".into()))
        })
        .await
    }

    pub async fn delete_saved_project(self: &Rc<Self>, project_id: String) -> Result<(), String> {
        self.storage.begin_open()?;
        self.storage.project_deletion_pending.set(true);
        let _deletion = ProjectDeletionLease {
            runtime: self.clone(),
        };
        let model = self.model();
        let deleting_active = model
            .accepted
            .as_ref()
            .is_some_and(|accepted| accepted.document.id == project_id);
        let expected = self
            .storage
            .persistence
            .borrow()
            .observed_token(&project_id);
        if deleting_active {
            if !matches!(model.durability, Durability::Saved { .. }) {
                return Err("Save the active keyboard before deleting it.".into());
            }
            let remaining = self
                .store
                .list_documents()
                .await
                .map_err(|error| error.to_string())?;
            let replacement = match remaining
                .into_iter()
                .filter(|document| document.id != project_id)
                .min_by(|left, right| left.name.cmp(&right.name))
            {
                Some(next) => self.remember_saved(self.load_saved(next.id).await?),
                None => new_keyboard()?,
            };
            let current = self.model();
            if current.accepted.as_ref().map(|accepted| accepted.token)
                != model.accepted.as_ref().map(|accepted| accepted.token)
                || !matches!(current.durability, Durability::Saved { .. })
            {
                return Err("The active keyboard changed during deletion.".into());
            }
            self.open_replacement(replacement).await?;
        }
        self.store
            .delete_project_expected(project_id.clone(), expected.as_ref())
            .await
            .map_err(|error| format!("Could not delete the saved keyboard: {error}"))?;
        Ok(())
    }

    pub(super) fn cancel_frames(&self) {
        for (_, frame) in std::mem::take(&mut *self.frames.borrow_mut()) {
            frame.cancel();
        }
    }

    pub fn import_file(self: &Rc<Self>, file: platform::UploadedFile) {
        if platform::file_byte_length(&file)
            > boardstudio_model::model::MAX_PROJECT_ARCHIVE_BYTES as f64
        {
            self.apply_report(
                RuntimeReport::status("Project archive exceeds the 128 MiB size limit.")
                    .transient_error(),
            );
            return;
        }
        let sequence = match self.storage.begin_open() {
            Ok(sequence) => sequence,
            Err(error) => {
                self.report(error);
                return;
            }
        };
        self.spawn_project_open(move |this| async move {
            let bytes = platform::read_file_bytes(file).await;
            if this.storage.open_sequence.get() != sequence {
                return;
            }
            let result = bytes.and_then(|bytes| this.import_archive(bytes));
            if let Err(error) = result {
                this.apply_report(RuntimeReport::status(error).transient_error());
            }
        });
    }

    /// Import a `.boardstudio` archive from already-read bytes, for Dioxus
    /// `FileData` callers on every target. The browser `File` entry point
    /// above stays for the page suite.
    pub fn import_project_bytes(self: &Rc<Self>, bytes: Vec<u8>) {
        if bytes.len() > boardstudio_model::model::MAX_PROJECT_ARCHIVE_BYTES {
            self.apply_report(
                RuntimeReport::status("Project archive exceeds the 128 MiB size limit.")
                    .transient_error(),
            );
            return;
        }
        let sequence = match self.storage.begin_open() {
            Ok(sequence) => sequence,
            Err(error) => {
                self.report(error);
                return;
            }
        };
        self.spawn_project_open(move |this| async move {
            if this.storage.open_sequence.get() != sequence {
                return;
            }
            if let Err(error) = this.import_archive(bytes) {
                this.apply_report(RuntimeReport::status(error).transient_error());
            }
        });
    }

    fn import_archive(self: &Rc<Self>, bytes: Vec<u8>) -> Result<(), String> {
        let (metadata, mut buffers) =
            boardstudio_core_engine::archive::request("{\"kind\":\"unpack-project\"}", &[bytes]);
        let reply = serde_json::from_str(&metadata).map_err(|error| error.to_string())?;
        let ArchiveReply::Unpacked {
            project_json,
            assets,
        } = reply
        else {
            return Err(format!("Archive rejected: {reply:?}"));
        };
        let document = serde_json::from_str(&project_json).map_err(|error| error.to_string())?;
        let copied = assets
            .into_iter()
            .map(|asset| {
                buffers
                    .get_mut(asset.buffer_index as usize)
                    .map(|bytes| (asset.sha256, std::mem::take(bytes)))
                    .ok_or("Archive omitted an asset buffer")
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        self.confirm_project_replacement(&document)?;
        self.storage.assets.borrow_mut().extend(copied);
        self.submit_open(self.operation(), document);
        Ok(())
    }
    pub fn open_saved(self: &Rc<Self>, id: String) {
        let sequence = match self.storage.begin_open() {
            Ok(sequence) => sequence,
            Err(error) => {
                self.report(error);
                return;
            }
        };
        self.spawn_project_open(move |this| async move {
            let loaded = this.load_saved(id).await;
            if this.storage.open_sequence.get() != sequence {
                return;
            }
            let result = (|| {
                let saved = loaded?;
                this.confirm_project_replacement(&saved.document)?;
                this.submit_open(this.operation(), this.remember_saved(saved));
                Ok::<(), String>(())
            })();
            if let Err(error) = result {
                this.report(format!("Could not open the saved keyboard: {error}"));
            }
        });
    }

    fn spawn_project_open<F: Future<Output = ()> + 'static>(
        self: &Rc<Self>,
        open: impl FnOnce(Rc<Self>) -> F,
    ) {
        #[cfg(any(test, feature = "test-support"))]
        let observer = self
            .test
            .in_process_adapters
            .borrow()
            .as_ref()
            .and_then(|adapters| adapters.take_open_observer());
        let work = open(self.clone());
        self.scheduler.spawn(async move {
            work.await;
            #[cfg(any(test, feature = "test-support"))]
            if let Some(done) = observer {
                let _ = done.send(());
            }
        });
    }

    /// Reopen a durable project after an owned variant operation failed, but only while the
    /// session/document that requested recovery is still active. The saved copy is confirmed
    /// through the same Session open/recovery outcome used by the project library.
    pub async fn reopen_saved_if_current(
        self: &Rc<Self>,
        id: String,
        expected: &AcceptedSnapshot,
        expected_scope: &Scope,
    ) -> Result<AcceptedSnapshot, String> {
        let still_expected = |runtime: &Runtime| {
            runtime.session.borrow().read_model().lifecycle == Lifecycle::Ready
                && runtime.snapshot_current(expected.token, expected_scope)
        };
        if !still_expected(self) {
            return Err("A newer project open superseded recovery of the original project.".into());
        }
        let sequence = self.storage.begin_open()?;
        let document = self.load_saved(id).await?;
        if self.storage.open_sequence.get() != sequence || !still_expected(self) {
            return Err("A newer project open superseded recovery of the original project.".into());
        }
        let document = self.remember_saved(document);
        self.open_replacement(document).await
    }

    async fn load_saved(&self, id: String) -> Result<SavedProject, String> {
        self.store
            .load_document_with_token(id.clone())
            .await
            .map_err(|error| error.to_string())?
            .filter(|saved| saved.document.id == id)
            .ok_or_else(|| "The saved keyboard is unavailable.".into())
    }

    pub(super) fn remember_saved(&self, saved: SavedProject) -> ProjectDoc {
        self.storage
            .persistence
            .borrow()
            .observe_token(saved.document.id.clone(), saved.token);
        saved.document
    }

    pub fn download_raw_project(
        self: &Rc<Self>,
        key: boardstudio_web_host::project_listing::RawProjectKey,
    ) {
        let this = self.clone();
        let task = this.clone();
        this.scheduler.spawn(async move {
            let result = match task.store.raw_project(&key).await {
                Ok(Some((json, _))) => task.files.download(
                    "boardstudio-unreadable-project.json",
                    json.as_bytes(),
                    Some("application/json"),
                ),
                Ok(None) => Err("The saved record is no longer available.".into()),
                Err(error) => Err(error.to_string()),
            };
            if let Err(error) = result {
                task.apply_report(
                    RuntimeReport::status(format!(
                        "Raw saved data could not be downloaded: {error}"
                    ))
                    .transient_error(),
                );
            }
        });
    }

    pub(super) fn confirm_project_replacement(&self, document: &ProjectDoc) -> Result<(), String> {
        platform::confirm_project_replacement(document, &self.model())
    }

    pub(super) async fn pack_archive(
        &self,
        export_id: OperationId,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        embed_used_models: bool,
    ) -> Result<Vec<u8>, String> {
        let guard = || self.require_export_current(export_id, snapshot, scope);
        let document = snapshot.document.as_ref();
        guard()?;
        let mut bundled_bytes = Vec::new();
        if embed_used_models {
            let generated_ids = crate::bundled_models::generated_model_ids(document).await?;
            guard()?;
            let existing_ids = document
                .assets
                .iter()
                .map(|asset| asset.id.as_str())
                .collect::<BTreeSet<_>>();
            for model in crate::portable_archive::referenced_models(document, generated_ids)? {
                if existing_ids.contains(model.id) {
                    continue;
                }
                let bytes = crate::bundled_models::bundled_model_bytes(model.id).await?;
                guard()?;
                bundled_bytes.push((model, bytes));
            }
        }
        let mut local_asset_bytes = BTreeMap::new();
        for asset in &document.assets {
            let bytes = self
                .load_document_asset(&asset.sha256)
                .await?
                .ok_or_else(|| format!("Missing asset: {}", asset.name))?;
            guard()?;
            local_asset_bytes.insert(asset.sha256.clone(), bytes);
        }
        let prepared = crate::portable_archive::prepare_archive(
            document,
            &local_asset_bytes,
            bundled_bytes,
            embed_used_models,
        )?;
        guard()?;
        let (metadata, buffers) =
            boardstudio_core_engine::archive::request(&prepared.metadata, &prepared.buffers);
        match serde_json::from_str::<ArchiveReply>(&metadata).map_err(|e| e.to_string())? {
            ArchiveReply::Packed => buffers
                .into_iter()
                .next()
                .ok_or_else(|| "Archive returned no bytes.".into()),
            reply => Err(format!("Archive export rejected: {reply:?}")),
        }
    }
}

#[test]
fn creation_only_reveals_its_current_saved_project() {
    use crate::test_support::{block_on, new_native_runtime};
    use std::task::{Context, Poll, Waker};
    let mut cx = Context::from_waker(Waker::noop());
    let runtime = new_native_runtime();
    let create = || runtime.clone().create_new_keyboard().unwrap();
    runtime.hold_next_save();
    let mut held = std::pin::pin!(create());
    assert!(held.as_mut().poll(&mut cx).is_pending());
    runtime.release_save();
    let Poll::Ready(Ok(Some(saved))) = held.poll(&mut cx) else {
        panic!("the saved project must be delivered on release");
    };
    assert_eq!(
        runtime.saved_document(&saved.document.id).unwrap(),
        *saved.document
    );

    let changed = create();
    runtime.submit_open(runtime.operation(), ProjectDoc::empty("other", "Other"));
    assert!(block_on(changed).is_err());
    let superseded = create();
    runtime.open_saved("missing".into());
    assert!(
        block_on(superseded).unwrap().is_none(),
        "suppress the guide without reporting a failed save"
    );
    let saved = create();
    let same = runtime.accepted_snapshot().unwrap().document;
    runtime.submit_open(runtime.operation(), (*same).clone());
    assert!(block_on(saved).is_err(), "the same ID was reopened");
    let saved = create();
    runtime.hold_next_save();
    runtime.submit_open(runtime.operation(), ProjectDoc::empty("next", "Next"));
    assert!(block_on(saved).is_err());
    runtime.release_save();
    let edited = create();
    runtime.hold_next_save();
    runtime
        .commit(
            "rename",
            boardstudio_application::EditResolver::rename_project("rename", "Edited".into()),
        )
        .unwrap();
    assert!(block_on(edited).is_err());
    runtime.release_save();
    let missing = create();
    *runtime.session.borrow_mut() = Session::new();
    assert!(block_on(missing).is_err());
    let closed = create();
    runtime.close();
    assert!(block_on(closed).is_err());

    let runtime = new_native_runtime();
    runtime.hold_next_save();
    let mut observed = test_hooks::observe_next(&runtime);
    let cancelled = runtime.clone().create_new_keyboard().unwrap();
    runtime.close();
    assert_eq!(observed.try_recv(), Ok(Some(TerminalOutcome::Cancelled)));
    assert!(block_on(cancelled).is_err());
    runtime.release_save();
    assert!(runtime.accepted_snapshot().is_none());
}

#[test]
fn deletion_needs_a_durable_replacement_even_after_failure_or_timeout() {
    use crate::test_support::{block_on, new_native_runtime};
    let runtime = new_native_runtime();
    runtime
        .open_project(ProjectDoc::empty("original", "Original"))
        .unwrap();
    let delete = || block_on(runtime.delete_saved_project("original".into()));
    runtime.fail_next_save("disk full");
    assert!(delete().unwrap_err().contains("disk full"));
    assert!(runtime.saved_document("original").is_some());
    runtime.hold_next_save();
    let mut deleting = std::pin::pin!(runtime.delete_saved_project("original".into()));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(deleting.as_mut().poll(&mut cx).is_pending());
    assert!(runtime.save_entered());
    assert!(runtime.clone().create_new_keyboard().is_err());
    assert!(block_on(deleting).is_err());
    runtime.release_save();
    assert!(runtime.saved_document("original").is_some());
    runtime.open_saved("original".into());
    assert_eq!(runtime.scope().unwrap().document_id, "original");
    delete().unwrap();
    assert!(runtime.saved_document("original").is_none());
    assert!(
        runtime
            .saved_document(&runtime.scope().unwrap().document_id)
            .is_some()
    );
}
