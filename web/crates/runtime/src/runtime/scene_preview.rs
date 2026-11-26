//! The CAD scene, Case gesture preview, native Case preview and parts library preview.
use super::*;

impl Runtime {
    pub fn cad_scene(&self) -> Option<Rc<CadScene>> {
        let current_scope = self.scope()?;
        let accepted = self.accepted_snapshot()?;
        crate::case_generation_lifecycle::current_cad_scene(
            &mut self.previews.cad_scene.borrow_mut(),
            &current_scope,
            &accepted,
        )
    }

    pub fn case_gesture_preview_scene(&self, source: &CadScene) -> Option<Rc<CadScene>> {
        let owner = self.previews.case_gesture_preview.borrow().active_owner()?;
        if !self.case_gesture_preview_is_current(&owner)
            || owner.scope != source.scope
            || owner.snapshot_token != source.token
            || owner.revision != source.snapshot.document.revision
        {
            return None;
        }
        self.previews.case_gesture_preview.borrow().scene(
            &owner.scope,
            owner.snapshot_token,
            owner.revision,
        )
    }

    pub fn case_gesture_preview_message(&self) -> Option<String> {
        let owner = self.previews.case_gesture_preview.borrow().active_owner()?;
        self.case_gesture_preview_is_current(&owner)
            .then(|| self.previews.case_gesture_preview.borrow().message(&owner))
            .flatten()
    }

    /// Start a disposable preview of one Case gesture draft. It uses the
    /// accepted scene and snapshot identity, but only the Case CAD preview
    /// result is overlaid; it never replaces the accepted generation cache.
    pub fn update_case_gesture_preview(
        self: &Rc<Self>,
        scope: Scope,
        token: SnapshotToken,
        revision: u64,
        draft_document: ProjectDoc,
    ) -> Option<CaseGesturePreviewOwner> {
        let accepted = self.accepted_snapshot()?;
        if !self.snapshot_current(token, &scope)
            || accepted.document.revision != revision
            || draft_document.id != accepted.document.id
            || draft_document.revision != revision
            || accepted.scene.revision != revision
        {
            return None;
        }
        // A newer pointer sample replaces the pending owner while retaining
        // the last accepted provisional scene for display. Retiring only the
        // worker job here also makes its eventual reply stale without ending
        // the gesture overlay itself.
        if let Some(previous) = self.previews.case_gesture_preview.borrow().active_owner()
            && let Some((_, job)) = self
                .previews
                .case_gesture_preview_job
                .borrow_mut()
                .take_if(|(current, _)| current == &previous)
        {
            self.workers.cancel_case_job(&job);
        }
        let owner = self
            .previews
            .case_gesture_preview
            .borrow_mut()
            .begin(scope.clone(), token, revision)
            .ok()?;
        let job_id = format!("case-gesture-{}-{}-{}", token.0, revision, owner.generation);
        *self.previews.case_gesture_preview_job.borrow_mut() =
            Some((owner.clone(), job_id.clone()));
        let mut draft_snapshot = accepted;
        draft_snapshot.document = std::sync::Arc::new(draft_document);
        self.notify_dirty(DirtySlices::PREVIEWS);
        let runtime = Rc::downgrade(self);
        let worker_job_id = job_id.clone();
        let task_owner = owner.clone();
        self.scheduler.spawn(async move {
            let Some(runtime) = runtime.upgrade() else {
                return;
            };
            let result = runtime
                .prepare_case_gesture_preview(
                    task_owner.clone(),
                    draft_snapshot,
                    worker_job_id.clone(),
                )
                .await;
            let _ = runtime
                .previews
                .case_gesture_preview_job
                .borrow_mut()
                .take_if(|(current, _)| current == &task_owner);
            match result {
                Ok(scene) if runtime.case_gesture_preview_is_current(&task_owner) => {
                    runtime
                        .previews
                        .case_gesture_preview
                        .borrow_mut()
                        .publish(&task_owner, Rc::new(scene));
                    runtime.notify_dirty(DirtySlices::PREVIEWS);
                }
                Err(error) if runtime.case_gesture_preview_is_current(&task_owner) => {
                    runtime
                        .previews
                        .case_gesture_preview
                        .borrow_mut()
                        .fail(&task_owner, error);
                    runtime.notify_dirty(DirtySlices::PREVIEWS);
                }
                _ => {}
            }
        });
        Some(owner)
    }

    pub(super) async fn prepare_case_gesture_preview(
        self: &Rc<Self>,
        owner: CaseGesturePreviewOwner,
        snapshot: AcceptedSnapshot,
        job_id: String,
    ) -> Result<CadScene, String> {
        let is_current = || self.case_gesture_preview_is_current(&owner);
        if !is_current() {
            return Err("Case gesture preview was superseded".into());
        }
        // Coalesce rapid pointer samples. A newer move advances the owner while
        // this delay is pending, so only the latest draft reaches Core/CAD.
        platform::sleep(45).await;
        if !is_current() {
            return Err("Case gesture preview was superseded".into());
        }
        let prepared = prepare_captured_case(&snapshot, &owner.scope, false)
            .map_err(|error| format!("Case preview preparation failed: {error:?}"))?;
        if !is_current() {
            return Err("Case gesture preview was superseded".into());
        }
        let worker = self.workers.case_worker(&owner.scope, true)?;
        worker.ready().await.map_err(|error| error.to_string())?;
        if !is_current() {
            let _ = worker.cancel(&job_id);
            return Err("Case gesture preview was superseded".into());
        }
        let request = prepared_cad_request(
            format!("{job_id}-preview"),
            job_id,
            &prepared.identity,
            CadOperation::Preview,
            prepared.prepared.clone(),
        );
        let reply = worker
            .request(request.clone())
            .await
            .map_err(|error| error.to_string())?;
        if !is_current() {
            return Err("Case gesture preview was superseded".into());
        }
        let mut result = validate_reply(&request, reply, &prepared.identity)
            .map_err(|error| format!("Case preview CAD failed: {error:?}"))?;
        result.step.clear();
        let contours = captured_board_contours(&snapshot, &owner.scope)
            .map_err(|error| format!("Case preview contours failed: {error:?}"))?
            .ok_or_else(|| "Case preview contours are unavailable".to_owned())?;
        Ok(CadScene {
            scope: owner.scope.clone(),
            token: owner.snapshot_token,
            snapshot,
            result,
            prepared: prepared.prepared,
            physical_fingerprint: None,
            mechanical: prepared.mechanical_assembly,
            exact: false,
            contours,
        })
    }

    pub fn native_case_preview(&self) -> Option<Rc<NativePreviewSnapshot>> {
        self.previews.native_case_preview.published_if(|preview| {
            preview.lease.matches(&preview.owner)
                && self.snapshot_current(preview.owner.snapshot_token, &preview.owner.scope)
        })
    }

    pub fn native_case_preview_pending(&self) -> bool {
        self.previews
            .native_case_preview
            .pending_if(|owner| self.preview_owner_is_current(owner))
    }

    pub fn native_case_preview_error(&self) -> Option<String> {
        self.previews
            .native_case_preview
            .current_error(|owner| self.preview_owner_is_current(owner))
    }

    pub fn native_case_preview_key(&self) -> Option<(Scope, SnapshotToken, u64)> {
        let scope = self.scope()?;
        let accepted = self.accepted_snapshot()?;
        crate::model_delivery::accepted_matches_scope(&accepted, &scope).then_some((
            scope,
            accepted.token,
            accepted.document.revision,
        ))
    }

    pub fn native_model_delivery(
        &self,
        preview: &NativePreviewSnapshot,
    ) -> Option<ModelDeliveryRows> {
        self.previews
            .native_model_delivery
            .borrow()
            .published
            .as_ref()
            .filter(|(owner, _)| owner == &preview.owner && preview.lease.matches(owner))
            .map(|(_, rows)| rows.clone())
    }

    /// Decode all models for this exact accepted native preview. The published
    /// rows replace the pending state only after the batch settles, preserving
    /// React's board-first / Promise.all success behavior.
    pub async fn deliver_native_case_models(
        self: &Rc<Self>,
        preview: Rc<NativePreviewSnapshot>,
    ) -> Result<(), String> {
        if !self.native_preview_snapshot_is_current(&preview) {
            return Ok(());
        }
        let guarded = preview.clone();
        let source_is_current =
            self.weak_guard(move |runtime| runtime.native_preview_snapshot_is_current(&guarded));
        let batch = self.preview_model_batch(
            &preview.owner.scope,
            preview.owner.snapshot_token,
            preview.accepted_document.revision,
            preview.lease.clone(),
            source_is_current,
        );
        let Some(bundled_ids_by_path) = resolve_native_model_paths(
            &self.previews.native_model_delivery,
            &preview.owner,
            unique_model_paths(&preview.preview.models),
            || self.native_preview_snapshot_is_current(&preview),
            || self.notify_dirty(DirtySlices::PREVIEWS),
            |paths| async move {
                crate::bundled_models::generated_model_asset_ids_for_paths(&paths).await
            },
        )
        .await?
        else {
            return Ok(());
        };
        let results = batch
            .deliver_board_models(
                &preview.preview.models,
                preview.board_reference.as_ref(),
                &preview.path_assets,
                &preview.accepted_document,
                &bundled_ids_by_path,
            )
            .await;
        let mut state = self.previews.native_model_delivery.borrow_mut();
        if state.pending.as_ref() == Some(&preview.owner) {
            state.pending = None;
        }
        let published = if let Some(rows) = results
            && self.native_preview_snapshot_is_current(&preview)
        {
            state.published = Some((preview.owner.clone(), rows));
            true
        } else {
            false
        };
        drop(state);
        if published {
            self.notify_dirty(DirtySlices::PREVIEWS);
        }
        Ok(())
    }

    pub(super) fn native_preview_snapshot_is_current(
        &self,
        expected: &NativePreviewSnapshot,
    ) -> bool {
        self.native_case_preview().is_some_and(|current| {
            current.owner == expected.owner && Rc::ptr_eq(&current.lease, &expected.lease)
        })
    }

    pub(super) fn model_delivery_ports(
        self: &Rc<Self>,
        scope: Scope,
        token: SnapshotToken,
        revision: u64,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> ModelDeliveryPorts {
        let weak = Rc::downgrade(self);
        let scope_load = scope.clone();
        let current_load = is_current.clone();
        let load_verified_bytes = Rc::new(
            move |asset: ResolvedModelAsset| -> ModelFuture<Option<VerifiedModelBytes>> {
                Box::pin(load_verified_model_asset(
                    weak.clone(),
                    asset,
                    scope_load.clone(),
                    token,
                    current_load.clone(),
                ))
            },
        );
        #[cfg(target_arch = "wasm32")]
        let decode_stl = Rc::new(|bytes: VerifiedModelBytes| -> ModelFuture<MeshArrays> {
            Box::pin(
                async move { crate::renderer_host_page::decode_stl(bytes.bytes().to_vec()).await },
            )
        });
        #[cfg(target_arch = "wasm32")]
        let decode_wrl = Rc::new(|bytes: VerifiedModelBytes| -> ModelFuture<MeshArrays> {
            Box::pin(
                async move { crate::renderer_host_page::decode_wrl(bytes.bytes().to_vec()).await },
            )
        });
        #[cfg(not(target_arch = "wasm32"))]
        let decode_stl = Rc::new(|_: VerifiedModelBytes| -> ModelFuture<MeshArrays> {
            Box::pin(async move { Err("renderer unavailable natively".into()) })
        });
        #[cfg(not(target_arch = "wasm32"))]
        let decode_wrl = Rc::new(|_: VerifiedModelBytes| -> ModelFuture<MeshArrays> {
            Box::pin(async move { Err("renderer unavailable natively".into()) })
        });
        let weak = Rc::downgrade(self);
        let read_step = Rc::new(
            move |bytes: VerifiedModelBytes,
                  owner: ModelOwnerIdentity|
                  -> ModelFuture<MeshArrays> {
                let (weak, scope, is_current) = (weak.clone(), scope.clone(), is_current.clone());
                Box::pin(async move {
                    if !owner.is_current(token) || !is_current() {
                        return Err("STEP model request became stale before reading".into());
                    }
                    let runtime = weak
                        .upgrade()
                        .ok_or_else(|| "Model runtime was closed".to_owned())?;
                    let ctx = StepReadContext {
                        scope,
                        token,
                        revision,
                        is_current,
                        collision: false,
                    };
                    runtime
                        .read_step_model(bytes, Default::default(), ctx)
                        .await
                })
            },
        );
        ModelDeliveryPorts {
            load_verified_bytes,
            decode_stl,
            decode_wrl,
            read_step,
        }
    }
}

async fn load_verified_model_asset(
    weak: Weak<Runtime>,
    asset: ResolvedModelAsset,
    scope: Scope,
    token: SnapshotToken,
    is_current: Rc<dyn Fn() -> bool>,
) -> Result<Option<VerifiedModelBytes>, String> {
    let sha256 = asset.sha256.clone();
    let runtime = weak
        .upgrade()
        .ok_or_else(|| "Model runtime was closed".to_owned())?;
    if !is_current() {
        return Err("Model asset request became stale before loading".into());
    }
    let packaged = matches!(asset.source, ModelAssetSource::Packaged { .. });
    let mut cache_packaged = false;
    let bytes = if packaged {
        let cached = runtime.storage.assets.borrow().get(&sha256).cloned();
        if cached.is_some() {
            cached
        } else {
            if packaged_model_asset(&asset.id).as_ref() != Some(&asset) {
                return Err("Packaged model descriptor no longer matches the catalogue".into());
            }
            cache_packaged = true;
            Some(crate::bundled_models::bundled_model_bytes(&asset.id).await?)
        }
    } else {
        runtime.load_document_asset(&sha256).await?
    };
    if !is_current() || !runtime.snapshot_current(token, &scope) {
        return Err("Model asset request became stale after loading".into());
    }
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let verified = VerifiedModelBytes::verify(bytes.clone(), &sha256)?;
    let verified = if packaged {
        verified.with_packaged_source()
    } else {
        verified
    };
    if cache_packaged {
        runtime.storage.assets.borrow_mut().insert(sha256, bytes);
    }
    Ok(Some(verified))
}

pub(super) struct BoardPreviewTarget<'a> {
    pub(super) request: &'a BoardPreviewRequest,
    pub(super) scope: &'a Scope,
    pub(super) generation: u64,
    pub(super) operation: u64,
    pub(super) revision: u64,
    pub(super) prefix: &'a str,
    pub(super) label: &'a str,
}

impl Runtime {
    pub(super) async fn execute_and_settle_preview<Id, Snapshot>(
        &self,
        slot: &PreviewSlot<Id, Snapshot>,
        lease: &Rc<PreviewLease<Id>>,
        target: BoardPreviewTarget<'_>,
        is_current: Rc<dyn Fn() -> bool>,
        accept: impl FnOnce(PcbPreview) -> Result<Snapshot, String>,
    ) -> Result<(), (bool, String)>
    where
        Id: Clone + PartialEq,
        Snapshot: PreviewSnapshot<Id>,
    {
        let (label, generation) = (target.label, target.generation);
        let result = match target.request {
            BoardPreviewRequest::Authored(prepare) => self.run_preview_pipeline(
                prepare.as_ref().clone(),
                target.operation,
                target.scope.clone(),
                generation,
                is_current.clone(),
            ),
            BoardPreviewRequest::Imported { asset, .. } => {
                let request_id = format!("{}-{}-imported", target.prefix, target.operation);
                self.run_imported_board_preview(
                    asset,
                    request_id,
                    target.revision,
                    is_current.clone(),
                )
                .await
            }
        }
        .and_then(accept);
        match result {
            Ok(snapshot) => {
                let cancelled = format!("{label} preview owner was cancelled before publication");
                if is_current() {
                    slot.publish(snapshot, generation, &cancelled)
                        .map_err(|e| (false, e))
                } else {
                    snapshot.source().1.invalidate();
                    Err((
                        false,
                        format!("{label} preview result became stale before publication"),
                    ))
                }
            }
            Err(error) => {
                let current = is_current();
                if current {
                    slot.fail(lease, error.clone());
                } else {
                    lease.invalidate();
                }
                Err((current, error))
            }
        }
    }

    pub(super) fn capture_slot<Id: PartialEq, Snapshot: PreviewSnapshot<Id>, C>(
        &self,
        slot: &PreviewSlot<Id, Snapshot>,
        accepted: &AcceptedSnapshot,
        names: (&str, &str),
        fallback: impl FnOnce(u64, String) -> Id,
        capture: impl FnOnce(u64, String) -> Result<C, String>,
    ) -> Result<(u64, C), String> {
        let generation = slot.next_generation(names.1)?;
        let fail = |hint, error: String| {
            slot.fail_before_begin(fallback(generation, hint), error.clone());
            self.notify_dirty(DirtySlices::PREVIEWS);
            Err(error)
        };
        let op = match self.next_safe_operation("Preview operation identity") {
            Ok(op) => op,
            Err(error) => return fail(String::new(), error),
        };
        let token = format!(
            "{}-{}-{}-{op}",
            names.0, accepted.token.0, accepted.document.revision
        );
        match capture(generation, token.clone()) {
            Ok(captured) => Ok((op, captured)),
            Err(error) => fail(token, error),
        }
    }

    pub async fn prepare_native_case_preview(
        self: &Rc<Self>,
        expected_scope: Scope,
        expected_token: SnapshotToken,
        expected_revision: u64,
    ) -> Result<(), String> {
        let accepted =
            self.accepted_for_preview(&expected_scope, expected_token, expected_revision, "Case")?;
        if self.native_case_preview().is_some() || self.native_case_preview_pending() {
            return Ok(());
        }
        let (operation, capture) = self.capture_slot(
            &self.previews.native_case_preview,
            &accepted,
            ("case-preview", "Case preview generation identity exhausted"),
            |generation, tok| {
                CasePreviewOwnerIdentity::capture(&accepted, &expected_scope, generation, tok)
            },
            |generation, tok| {
                crate::case_preview::capture_native_preview(
                    &accepted,
                    &expected_scope,
                    generation,
                    tok,
                )
            },
        )?;
        self.set_native_preview_pending(capture.lease.clone());
        let (owner, lease) = (capture.owner.clone(), capture.lease.clone());
        let is_current = self.weak_guard(move |runtime| {
            runtime.preview_owner_is_current(&owner)
                && runtime.previews.native_case_preview.owns(&owner)
                && lease.matches(&owner)
        });
        let target = BoardPreviewTarget {
            request: &capture.request,
            scope: &capture.owner.scope,
            generation: capture.owner.projection_generation,
            operation,
            revision: capture.document.revision,
            prefix: "case-preview",
            label: "Case",
        };
        let cap = capture.clone();
        match self
            .execute_and_settle_preview(
                &self.previews.native_case_preview,
                &capture.lease,
                target,
                is_current,
                move |preview| crate::case_preview::accept_native_preview(cap, preview),
            )
            .await
        {
            Ok(()) => {
                self.notify_dirty(DirtySlices::PREVIEWS);
                Ok(())
            }
            Err((current, error)) => {
                if current {
                    self.report(format!("Case board preview failed: {error}"));
                }
                Err(error)
            }
        }
    }

    /// Prepare a Parts-only disposable sample through the existing Core,
    /// generator worker, and model-delivery ports. `capture` is owned by the
    /// mounted Parts preview and becomes stale as soon as that selection or
    /// accepted project changes.
    pub async fn prepare_parts_library_preview(
        self: &Rc<Self>,
        capture: PartsPreviewCapture,
    ) -> Result<PartsPreviewSnapshot, String> {
        if !self.parts_preview_capture_is_current(&capture) {
            capture.lease.invalidate();
            return Err("Parts preview source changed before preparation".into());
        }
        let Ok(operation) = self.next_safe_operation("Parts preview operation identity") else {
            capture.lease.invalidate();
            return Err(
                "Parts preview operation identity is outside the safe integer range".into(),
            );
        };
        let current_capture = capture.clone();
        let is_current = self
            .weak_guard(move |runtime| runtime.parts_preview_capture_is_current(&current_capture));
        let preview = self.run_preview_pipeline(
            capture.request.clone(),
            operation,
            capture.sample_scope.clone(),
            capture.owner.source_generation,
            is_current.clone(),
        )?;
        if !is_current() {
            capture.lease.invalidate();
            return Err("Parts preview became stale after geometry preparation".into());
        }
        let batch = self.preview_model_batch(
            &capture.owner.scope,
            capture.owner.snapshot_token,
            capture.sample_document.revision,
            capture.lease.clone(),
            is_current.clone(),
        );
        let model_rows = batch
            .deliver_board_with_bundled(
                &preview.models,
                None,
                &capture.path_assets,
                &capture.sample_document,
            )
            .await?;
        if !is_current() {
            capture.lease.invalidate();
            return Err("Parts model delivery became stale before publication".into());
        }
        let model_rows =
            model_rows.ok_or_else(|| "Parts model delivery was superseded".to_owned())?;
        capture.accept_preview(preview, Some(model_rows))
    }

    pub(super) fn parts_preview_capture_is_current(&self, capture: &PartsPreviewCapture) -> bool {
        capture.lease.matches(&capture.owner)
            && self.snapshot_current(capture.owner.snapshot_token, &capture.owner.scope)
    }

    pub fn parts_preview_snapshot_is_current(&self, preview: &PartsPreviewSnapshot) -> bool {
        preview.lease.matches(&preview.owner)
            && self.snapshot_current(preview.owner.snapshot_token, &preview.owner.scope)
    }

    pub(super) fn set_native_preview_pending(&self, lease: Rc<CasePreviewOwnerLease>) {
        self.previews.cancel_native_jobs(&self.workers, |_| true);
        self.previews.native_case_preview.begin(lease);
        self.notify_dirty(DirtySlices::PREVIEWS);
    }

    pub(super) fn preview_owner_is_current(&self, owner: &CasePreviewOwnerIdentity) -> bool {
        self.snapshot_current(owner.snapshot_token, &owner.scope)
            && self.previews.native_case_preview.generation() == owner.projection_generation
    }

    /// One Core request shared by canonical Layout
    /// and the physical Case producer. Source construction and liveness stay with
    /// each workflow; this method owns only the established preview pipeline.
    pub(super) fn run_preview_pipeline(
        &self,
        request: PrepareExportRequest,
        _operation: u64,
        scope: Scope,
        source_generation: u64,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<PcbPreview, String> {
        if source_generation == 0 || source_generation > MAX_SAFE_INTEGER {
            return Err("Preview source generation is outside the safe integer range".into());
        }
        if request.expected_revision != request.document.revision
            || request.target
                != (boardstudio_model::model::ExportTarget::Board {
                    board_id: scope.board_id.clone(),
                })
        {
            return Err("Preview request does not match its captured board source".into());
        }
        if !is_current() {
            return Err("Accepted board preview source became stale".into());
        }
        let expected_revision = request.expected_revision;
        let preview = boardstudio_core::artifact::preview_pcb(request)
            .map_err(|error| error.format_with_diagnostics())?;
        if preview.revision != expected_revision {
            return Err("Core returned a board preview for another revision".into());
        }
        Ok(preview)
    }
}
