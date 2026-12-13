//! The CAD scene, native Case preview and parts library preview.
use super::*;
use crate::case_preview::{pcb_fingerprint_for_inputs, pcb_preview_fingerprint};
use boardstudio_web_host::renderer_host::PendingBoardMeshes;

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

    /// The Tier 1 placeholder for `scope` from the mechanical worker's meshes,
    /// if it meshed every body. It never resolves, and it is never retained in
    /// the `cad_scene` slot, so it cannot replace completed exact output.
    pub fn case_fast_preview(&self, scope: &Scope) -> Option<Rc<CadScene>> {
        use crate::captured_case::{
            captured_case_inputs_cached, try_preview_bodies_cached, try_resolved_mechanical_cached,
        };
        let accepted = self.accepted_snapshot()?;
        let bodies = try_preview_bodies_cached(&accepted, scope)?;
        let (assembly, _) = try_resolved_mechanical_cached(&accepted, scope)?;
        let captured = captured_case_inputs_cached(&accepted, scope).ok()?;
        let contours = captured
            .1
            .board_contours
            .iter()
            .find(|entry| entry.board_id == scope.board_id)
            .map_or(&[][..], |entry| entry.contours.as_slice())
            .into();
        let revision = accepted.document.revision;
        Some(Rc::new(CadScene {
            scope: scope.clone(),
            token: accepted.token,
            snapshot: accepted,
            result: CadResult {
                revision,
                bodies: bodies.to_vec(),
                ..CadResult::default()
            },
            prepared: Rc::new(PreparedCaseAssemblyIR {
                revision,
                bodies: Vec::new(),
            }),
            physical_fingerprint: None,
            mechanical: Some(assembly),
            fidelity: crate::case_generation_lifecycle::CaseSceneFidelity::FastPreview,
            contours,
        }))
    }

    /// Read-only live clearance snapshot for the accepted revision at
    /// `scope`, shared by Case handle drags and Layout-originated part
    /// drags. Resolved and cached per accepted identity by the host
    /// ([`crate::captured_case::live_clearance_snapshot_cached`], failures included),
    /// so repeated reads never re-resolve; the Move path stays synchronous.
    pub fn live_clearance_snapshot(
        &self,
        scope: &Scope,
    ) -> Option<Rc<boardstudio_core_mechanical::mechanical::LiveClearanceSnapshot>> {
        let accepted = self.accepted_snapshot()?;
        crate::captured_case::live_clearance_snapshot_cached(&accepted, scope).ok()
    }

    pub fn native_case_preview(&self) -> Option<Rc<NativePreviewSnapshot>> {
        self.previews.native_case_preview.published_if(|preview| {
            preview.lease.matches(&preview.owner) && self.owner_is_current(&preview.owner)
        })
    }

    pub fn native_case_preview_pending(&self) -> bool {
        self.previews
            .native_case_preview
            .pending_if(|owner| self.owner_is_current(owner))
    }

    pub fn native_case_preview_error(&self) -> Option<String> {
        self.previews
            .native_case_preview
            .current_error(|owner| self.owner_is_current(owner))
    }

    pub fn native_case_preview_key(&self) -> Option<NativeCasePreviewKey> {
        if self.with_model(|model| model.lifecycle == Lifecycle::Closed) {
            return None;
        }
        let scope = self.scope()?;
        let accepted = self.accepted_snapshot()?;
        let content_fingerprint = pcb_preview_fingerprint(&accepted, &scope)?;
        Some(NativeCasePreviewKey {
            scope,
            content_fingerprint,
        })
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

    // Rebind verified geometry to the new preview before the PCB becomes
    // visible. A row's transform still comes from this preview's PCB packet.
    fn bind_cached_case_models(&self, preview: &NativePreviewSnapshot) {
        let models = &preview.pcb.preview().models;
        let paths = unique_model_paths(models);
        let ids = boardstudio_core_kernel::generators::model_asset_ids_for_paths(&paths);
        let selections = board_model_selections(
            models,
            preview.pcb.reference(),
            &preview.path_assets,
            &preview.inputs.0,
            &paths.into_iter().zip(ids).collect(),
        );
        let rows = self
            .previews
            .case_model_delivery
            .cached_board_models(models, &selections);
        if !rows.delivered.is_empty() {
            self.previews.native_model_delivery.borrow_mut().published =
                Some((preview.owner.clone(), rows));
        }
    }

    /// Decode missing models for this exact accepted native preview.
    pub async fn deliver_native_case_models(
        self: &Rc<Self>,
        preview: Rc<NativePreviewSnapshot>,
    ) -> Result<(), String> {
        if !self.native_preview_snapshot_is_current(&preview) {
            return Ok(());
        }
        struct PendingOwnerGuard<'a> {
            state: &'a std::cell::RefCell<crate::native_model_mapping::NativeModelDeliveryState>,
            owner: &'a crate::case_preview::CasePreviewOwnerIdentity,
        }
        impl Drop for PendingOwnerGuard<'_> {
            fn drop(&mut self) {
                let mut state = self.state.borrow_mut();
                if state.pending.as_ref() == Some(self.owner) {
                    state.pending = None;
                }
            }
        }
        let guarded = preview.clone();
        let source_is_current =
            self.weak_guard(move |runtime| runtime.native_preview_snapshot_is_current(&guarded));
        let batch = self.preview_model_batch(
            &preview.owner.scope,
            preview.owner.snapshot_token,
            preview.inputs.0.revision,
            preview.lease.clone(),
            source_is_current,
        );
        let Some(bundled_ids_by_path) = resolve_native_model_paths(
            &self.previews.native_model_delivery,
            &preview.owner,
            unique_model_paths(&preview.pcb.preview().models),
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
        let _pending_guard = PendingOwnerGuard {
            state: &self.previews.native_model_delivery,
            owner: &preview.owner,
        };
        let results = batch
            .deliver_board_models(
                &preview.pcb.preview().models,
                preview.pcb.reference(),
                &preview.path_assets,
                &preview.inputs.0,
                &bundled_ids_by_path,
            )
            .await;
        let published = if let Some(rows) = results
            && self.native_preview_snapshot_is_current(&preview)
        {
            self.previews.native_model_delivery.borrow_mut().published =
                Some((preview.owner.clone(), rows));
            true
        } else {
            false
        };
        drop(_pending_guard);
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
        let current_load = is_current.clone();
        let load_verified_bytes = Rc::new(
            move |asset: ResolvedModelAsset| -> ModelFuture<Option<VerifiedModelBytes>> {
                Box::pin(load_verified_model_asset(
                    weak.clone(),
                    asset,
                    current_load.clone(),
                ))
            },
        );
        let decode_stl = Rc::new(|bytes: VerifiedModelBytes| -> ModelFuture<MeshArrays> {
            Box::pin(async move { crate::platform::decode_stl(bytes.bytes().to_vec()).await })
        });
        let decode_wrl = Rc::new(|bytes: VerifiedModelBytes| -> ModelFuture<MeshArrays> {
            Box::pin(async move { crate::platform::decode_wrl(bytes.bytes().to_vec()).await })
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
    if !is_current() {
        return Err("Model asset request became stale after loading".into());
    }
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let to_cache = cache_packaged.then(|| bytes.clone());
    let verified = VerifiedModelBytes::verify_async(bytes, &sha256).await?;
    if !is_current() {
        return Err("Model asset request became stale after verification".into());
    }
    let verified = if packaged {
        verified.with_packaged_source()
    } else {
        verified
    };
    if let Some(raw) = to_cache {
        runtime.storage.assets.borrow_mut().insert(sha256, raw);
    }
    Ok(Some(verified))
}

use crate::types::PreviewPcbCaller;

pub(super) struct BoardPreviewTarget<'a> {
    pub(super) request: &'a BoardPreviewRequest,
    pub(super) scope: &'a Scope,
    pub(super) generation: u64,
    pub(super) operation: u64,
    pub(super) revision: u64,
    pub(super) prefix: &'a str,
    pub(super) label: &'a str,
    pub(super) share_pcb_preview: bool,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(super) caller: PreviewPcbCaller,
}

impl Runtime {
    pub(super) async fn execute_and_settle_preview<Id, Snapshot>(
        self: &Rc<Self>,
        slot: &PreviewSlot<Id, Snapshot>,
        lease: &Rc<PreviewLease<Id>>,
        target: BoardPreviewTarget<'_>,
        is_current: Rc<dyn Fn() -> bool>,
        accept: impl FnOnce(PcbPreview, Option<PendingBoardMeshes>) -> Result<Snapshot, String>,
    ) -> Result<(), (bool, String)>
    where
        Id: Clone + PartialEq,
        Snapshot: PreviewSnapshot<Id>,
    {
        let (label, generation) = (target.label, target.generation);
        let result = match target.request {
            BoardPreviewRequest::Authored(prepare) => {
                #[cfg(target_arch = "wasm32")]
                {
                    self.run_authored_preview_wasm(
                        prepare.as_ref(),
                        target.scope,
                        generation,
                        target.share_pcb_preview,
                        target.caller,
                        is_current.clone(),
                    )
                    .await
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.run_preview_pipeline(
                        prepare.as_ref().clone(),
                        target.scope,
                        generation,
                        target.share_pcb_preview,
                        is_current.clone(),
                    )
                    .map(|preview| (preview, None))
                }
            }
            BoardPreviewRequest::Imported { asset, .. } => {
                let request_id = format!("{}-{}-imported", target.prefix, target.operation);
                self.run_imported_board_preview(
                    asset,
                    request_id,
                    target.revision,
                    is_current.clone(),
                )
                .await
                .map(|preview| (preview, None))
            }
        }
        .and_then(|(preview, meshes)| accept(preview, meshes));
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
        let content_fingerprint = pcb_preview_fingerprint(&accepted, &expected_scope)
            .ok_or("Could not fingerprint the accepted Case board preview")?;
        self.prepare_native_case_preview_for_key(NativeCasePreviewKey {
            scope: expected_scope,
            content_fingerprint,
        })
        .await
    }

    pub async fn prepare_native_case_preview_for_key(
        self: &Rc<Self>,
        key: NativeCasePreviewKey,
    ) -> Result<(), String> {
        if self.native_case_preview_key().as_ref() != Some(&key) {
            return Err("The accepted Case preview source changed before preparation".into());
        }
        if self.native_case_preview().is_some() || self.native_case_preview_pending() {
            return Ok(());
        }
        let slot = &self.previews.native_case_preview;
        let accepted = self
            .accepted_snapshot()
            .ok_or("No accepted Case preview source")?;
        let expected_scope = key.scope;
        let content_fingerprint = key.content_fingerprint;
        let (operation, capture) = self.capture_slot(
            &self.previews.native_case_preview,
            &accepted,
            ("case-preview", "Case preview generation identity exhausted"),
            |generation, tok| {
                CasePreviewOwnerIdentity::capture(
                    &accepted,
                    &expected_scope,
                    generation,
                    tok,
                    content_fingerprint,
                )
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
            runtime.owner_is_current(&owner)
                && runtime.previews.native_case_preview.owns(&owner)
                && lease.matches(&owner)
        });
        let target = BoardPreviewTarget {
            request: &capture.request,
            scope: &capture.owner.scope,
            generation: capture.owner.projection_generation,
            operation,
            revision: capture.inputs.0.revision,
            prefix: "case-preview",
            label: "Case",
            share_pcb_preview: !expected_scope.instance_id.as_deref().is_some_and(|id| {
                accepted
                    .document
                    .hardware
                    .as_ref()
                    .is_some_and(|hardware| hardware.is_flipped(id))
            }),
            caller: PreviewPcbCaller::Case,
        };
        let cap = capture.clone();
        match self
            .execute_and_settle_preview(
                &self.previews.native_case_preview,
                &capture.lease,
                target,
                is_current,
                move |preview, meshes| {
                    crate::case_preview::accept_native_preview_with_meshes(cap, preview, meshes)
                },
            )
            .await
        {
            Ok(()) => {
                if let Some(preview) = slot.published() {
                    self.bind_cached_case_models(&preview);
                }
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
        let Ok(_) = self.next_safe_operation("Parts preview operation identity") else {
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
            &capture.sample_scope,
            capture.owner.source_generation,
            false,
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

    pub(super) fn owner_is_current(&self, owner: &CasePreviewOwnerIdentity) -> bool {
        self.previews.native_case_preview.generation() == owner.projection_generation
            && self.native_case_preview_key().is_some_and(|key| {
                // Epoch-insensitive rule: a same-location round trip must not
                // stale published, pending, or failed previews.
                key.scope.same_location(&owner.scope)
                    && owner.content_fingerprint == key.content_fingerprint
            })
    }

    /// Warm CAD preview worker slot 0 for `case_scope` (slots 1..capacity stay lazy).
    pub fn prewarm_case_preview_worker(&self, case_scope: &Scope) {
        #[cfg(target_arch = "wasm32")]
        {
            self.workers.prewarm_case_preview_worker(case_scope);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = case_scope;
        }
    }

    /// Whether the mechanical assembly (and the authored Case board meshes)
    /// for `(accepted, case_scope)` are already warm in cache.
    pub fn has_cached_case_prefetch(
        &self,
        accepted: &AcceptedSnapshot,
        case_scope: &Scope,
    ) -> bool {
        #[cfg(target_arch = "wasm32")]
        if !self.has_prewarmed_mechanical_worker()
            || !self.workers.has_prewarmed_case_preview_worker(case_scope)
        {
            return false;
        }
        if crate::captured_case::try_resolved_mechanical_cached(accepted, case_scope).is_none() {
            return false;
        }
        let has_imported_board = accepted
            .document
            .board_references
            .iter()
            .any(|reference| reference.board_id == case_scope.board_id && reference.enabled);
        if has_imported_board {
            return true;
        }
        // Case reads only prebuilt meshes, flipped halves included. A surfaces
        // preview cached by Layout must not stop the idle prefetch that warms them.
        let Some(cached_fp) = self
            .previews
            .last_prebuilt_board
            .borrow()
            .as_ref()
            .map(|cached| cached.key)
        else {
            return false;
        };
        pcb_preview_fingerprint(accepted, case_scope) == Some(cached_fp)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn prefetch_pcb_preview(self: &Rc<Self>, _accepted: AcceptedSnapshot, _scope: Scope) {
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn prefetch_pcb_preview(self: &Rc<Self>, accepted: AcceptedSnapshot, scope: Scope) {
        if self
            .ensure_accepted_mechanical_project_current(&accepted)
            .is_err()
        {
            return;
        }
        // The prebuilt cache is keyed by content, flip included, and Case never
        // shares it with Layout, so flipped halves prefetch too.
        if self.worker_lanes.preview.has_foreground() {
            return;
        }
        let Some(fingerprint) = pcb_preview_fingerprint(&accepted, &scope) else {
            return;
        };
        if self
            .cached_prebuilt_board(fingerprint, accepted.document.revision)
            .is_some()
        {
            return;
        }
        let Ok(capture) = crate::case_preview::capture_native_preview(
            &accepted,
            &scope,
            1,
            format!("prefetch-pcb-{}", accepted.token.0),
        ) else {
            return;
        };
        let BoardPreviewRequest::Authored(request) = capture.request else {
            return;
        };
        let _ = self
            .prefetch_pcb_preview_in_worker(accepted, *request, Some(capture.content_fingerprint))
            .await;
    }

    pub(in crate::runtime) fn cached_pcb_preview(
        &self,
        cache_key: [u8; 32],
        expected_revision: u64,
    ) -> Option<PcbPreview> {
        let borrowed = self.previews.last_pcb_preview.borrow();
        let (cached, preview) = borrowed.as_ref()?;
        if *cached != cache_key {
            return None;
        }
        let mut preview = preview.clone();
        preview.revision = expected_revision;
        Some(preview)
    }

    /// The cached Case board meshes for `cache_key`, with their metadata rebound
    /// to `expected_revision` like `cached_pcb_preview`.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(in crate::runtime) fn cached_prebuilt_board(
        &self,
        cache_key: [u8; 32],
        expected_revision: u64,
    ) -> Option<(
        PcbPreview,
        Rc<boardstudio_web_host::renderer_host::BoardMeshes>,
    )> {
        let borrowed = self.previews.last_prebuilt_board.borrow();
        let cached = borrowed.as_ref().filter(|cached| cached.key == cache_key)?;
        let mut preview = cached.preview.clone();
        preview.revision = expected_revision;
        Some((preview, cached.board.clone()))
    }

    /// A worker reply may outlive its project. Cache it only for the open one.
    #[cfg(any(target_arch = "wasm32", test))]
    fn worker_preview_for_cache(
        &self,
        accepted: &AcceptedSnapshot,
        expected_revision: u64,
        preview: &PcbPreview,
    ) -> Option<PcbPreview> {
        if preview.revision != expected_revision {
            return None;
        }
        #[cfg(target_arch = "wasm32")]
        let project_current = self.ensure_preview_pcb_project_current(accepted).is_ok();
        #[cfg(not(target_arch = "wasm32"))]
        let project_current = self.with_model(|model| {
            model.lifecycle != Lifecycle::Closed
                && model
                    .accepted
                    .as_ref()
                    .is_some_and(|live| live.session_epoch == accepted.session_epoch)
        });
        project_current.then(|| preview.clone())
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(in crate::runtime) fn cache_worker_pcb_preview(
        &self,
        accepted: &AcceptedSnapshot,
        cache_key: Option<[u8; 32]>,
        expected_revision: u64,
        preview: &PcbPreview,
    ) -> bool {
        let Some(cache_key) = cache_key else {
            return false;
        };
        let Some(preview) = self.worker_preview_for_cache(accepted, expected_revision, preview)
        else {
            return false;
        };
        *self.previews.last_pcb_preview.borrow_mut() = Some((cache_key, preview));
        true
    }

    /// Keep one worker-built Case board, from an idle prefetch or a Case visit.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(in crate::runtime) fn cache_prebuilt_board(
        &self,
        accepted: &AcceptedSnapshot,
        cache_key: [u8; 32],
        expected_revision: u64,
        preview: &PcbPreview,
        board: Rc<boardstudio_web_host::renderer_host::BoardMeshes>,
    ) -> bool {
        let Some(preview) = self.worker_preview_for_cache(accepted, expected_revision, preview)
        else {
            return false;
        };
        *self.previews.last_prebuilt_board.borrow_mut() = Some(super::state::CachedPrebuiltBoard {
            key: cache_key,
            preview,
            board,
        });
        true
    }

    fn prepare_authored_preview(
        &self,
        request: &PrepareExportRequest,
        scope: &Scope,
        source_generation: u64,
        share_pcb_preview: bool,
        is_current: &dyn Fn() -> bool,
    ) -> Result<(Option<[u8; 32]>, Option<PcbPreview>), String> {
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
        if self.with_model(|model| model.lifecycle == Lifecycle::Closed) || !is_current() {
            return Err("Accepted board preview source became stale".into());
        }
        if !share_pcb_preview {
            return Ok((None, None));
        }
        let key = pcb_fingerprint_for_inputs(
            &request.document,
            &scope.board_id,
            &request.contours,
            &request.model_paths,
        );
        let cached = key.and_then(|key| self.cached_pcb_preview(key, request.expected_revision));
        Ok((key, cached))
    }

    fn finish_authored_preview(
        &self,
        expected_revision: u64,
        key: Option<[u8; 32]>,
        preview: PcbPreview,
    ) -> Result<PcbPreview, String> {
        if preview.revision != expected_revision {
            return Err("Core returned a board preview for another revision".into());
        }
        if let Some(key) = key {
            *self.previews.last_pcb_preview.borrow_mut() = Some((key, preview.clone()));
        }
        Ok(preview)
    }

    #[cfg(target_arch = "wasm32")]
    async fn run_authored_preview_wasm(
        self: &Rc<Self>,
        request: &PrepareExportRequest,
        scope: &Scope,
        source_generation: u64,
        share_pcb_preview: bool,
        caller: PreviewPcbCaller,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<(PcbPreview, Option<PendingBoardMeshes>), String> {
        let (key, cached) = self.prepare_authored_preview(
            request,
            scope,
            source_generation,
            share_pcb_preview,
            is_current.as_ref(),
        )?;
        let key = if caller == PreviewPcbCaller::Case {
            key.or_else(|| {
                pcb_fingerprint_for_inputs(
                    &request.document,
                    &scope.board_id,
                    &request.contours,
                    &request.model_paths,
                )
            })
        } else {
            if let Some(preview) = cached {
                return Ok((preview, None));
            }
            key
        };
        let accepted = self
            .accepted_snapshot()
            .ok_or_else(|| "Accepted board preview source became stale".to_owned())?;
        let (preview, meshes) = self
            .resolve_pcb_preview_in_worker(
                accepted,
                request.clone(),
                key,
                caller,
                share_pcb_preview,
                is_current.clone(),
            )
            .await?;
        if self.with_model(|model| model.lifecycle == Lifecycle::Closed) || !is_current() {
            return Err("Accepted board preview source became stale".into());
        }
        if meshes.is_some() {
            return Ok((preview, meshes));
        }
        self.finish_authored_preview(
            request.expected_revision,
            key.filter(|_| share_pcb_preview),
            preview,
        )
        .map(|preview| (preview, None))
    }

    /// One Core request shared by canonical Layout
    /// and the physical Case producer. Source construction and liveness stay with
    /// each workflow; this method owns only the established preview pipeline.
    pub(super) fn run_preview_pipeline(
        &self,
        request: PrepareExportRequest,
        scope: &Scope,
        source_generation: u64,
        share_pcb_preview: bool,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<PcbPreview, String> {
        let (key, cached) = self.prepare_authored_preview(
            &request,
            scope,
            source_generation,
            share_pcb_preview,
            is_current.as_ref(),
        )?;
        if let Some(preview) = cached {
            return Ok(preview);
        }
        let expected_revision = request.expected_revision;
        let preview = {
            let _span = crate::perf::PerfSpan::new("bs:preview_pcb");
            boardstudio_core_artifact::artifact::preview_pcb(request)
                .map_err(|error| error.format_with_diagnostics())?
        };
        self.finish_authored_preview(expected_revision, key, preview)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "scene_preview_tests.rs"]
mod tests;
