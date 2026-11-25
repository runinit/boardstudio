//! Layout viewer source preparation and model delivery.
use super::*;

impl Runtime {
    pub fn layout_preview(&self) -> Option<Rc<LayoutPreviewSnapshot>> {
        self.previews
            .layout_preview
            .published_if(|preview| self.layout_source_owner_is_current(&preview.owner))
    }

    pub fn layout_preview_pending(&self) -> bool {
        self.previews
            .layout_preview
            .pending_if(|owner| self.layout_source_owner_is_current(owner))
    }

    pub fn layout_preview_error(&self) -> Option<String> {
        self.previews
            .layout_preview
            .current_error(|owner| self.snapshot_current(owner.snapshot_token, &owner.scope))
    }

    pub fn layout_source_generation(&self) -> Option<u64> {
        self.previews
            .layout_preview
            .with_owner(|owner| owner.source_generation)
    }

    pub fn layout_model_delivery(
        &self,
        preview: &LayoutPreviewSnapshot,
    ) -> Option<ModelDeliveryRows> {
        self.previews
            .layout_model_rows
            .borrow()
            .as_ref()
            .filter(|(owner, _)| {
                owner == &preview.owner
                    && preview.lease.matches(owner)
                    && self.layout_source_owner_is_current(owner)
            })
            .map(|(_, rows)| rows.clone())
    }

    pub fn retire_layout_source(&self, source_generation: u64) {
        if self
            .previews
            .layout_preview
            .retire_generation(source_generation)
        {
            self.previews.layout_model_rows.borrow_mut().take();
            self.changed();
        }
    }

    pub fn reconcile_layout_source_request(&self, expected: Option<(&Scope, SnapshotToken)>) {
        let stale_generation = self
            .previews
            .layout_preview
            .with_owner(|owner| {
                (!expected.is_some_and(|(scope, token)| {
                    owner.scope == *scope && owner.snapshot_token == token
                }))
                .then_some(owner.source_generation)
            })
            .flatten();
        if let Some(generation) = stale_generation {
            self.retire_layout_source(generation);
        }
    }

    pub(super) fn layout_source_owner_is_current(&self, owner: &LayoutSourceIdentity) -> bool {
        self.snapshot_current(owner.snapshot_token, &owner.scope)
            && self.previews.layout_preview.owns(owner)
    }

    pub(super) async fn deliver_layout_models(
        self: &Rc<Self>,
        preview: Rc<LayoutPreviewSnapshot>,
    ) -> Result<(), String> {
        if !self.layout_source_owner_is_current(&preview.owner) {
            return Ok(());
        }
        if self
            .previews
            .layout_model_rows
            .borrow()
            .as_ref()
            .is_some_and(|(owner, _)| owner == &preview.owner)
        {
            return Ok(());
        }
        let guarded = preview.clone();
        let source_is_current = self.weak_guard(move |runtime| {
            runtime.layout_source_owner_is_current(&guarded.owner)
                && guarded.lease.matches(&guarded.owner)
        });
        let batch = self.preview_model_batch(
            &preview.owner.scope,
            preview.owner.snapshot_token,
            preview.document.revision,
            preview.lease.clone(),
            source_is_current.clone(),
        );
        let modules = CoreEngine::resolve_modules(
            &preview.document,
            &preview.owner.scope.board_id,
            Some(preview.preview.thickness),
        )
        .map_err(|message| format!("Mounted-module model resolution failed: {message}"))?;
        if modules.revision != preview.document.revision {
            return Err("Core returned mounted-module models for another revision".into());
        }
        let module_placements = modules.model_placements;
        let mut rows = batch
            .deliver_board_with_bundled(
                &preview.preview.models,
                preview.board_reference.as_ref(),
                &preview.path_assets,
                &preview.document,
            )
            .await?;
        if !source_is_current() {
            return Ok(());
        }
        if !module_placements.is_empty() {
            let module_results = batch
                .deliver_module_placements(&module_placements, &preview.document)
                .await;
            match (&mut rows, module_results) {
                (Some(rows), Some(modules)) => rows.extend(modules),
                (_, None) => return Ok(()),
                (None, Some(modules)) => rows = Some(modules),
            }
        }
        if let Some(rows) = rows
            && source_is_current()
            && self.layout_source_owner_is_current(&preview.owner)
        {
            *self.previews.layout_model_rows.borrow_mut() = Some((preview.owner.clone(), rows));
            self.changed();
        }
        Ok(())
    }

    pub async fn prepare_layout_preview(
        self: &Rc<Self>,
        expected_scope: Scope,
        expected_token: SnapshotToken,
        expected_revision: u64,
    ) -> Result<(), String> {
        let accepted = self.accepted_for_preview(
            &expected_scope,
            expected_token,
            expected_revision,
            "Layout",
        )?;
        if self.layout_preview().is_some() || self.layout_preview_pending() {
            return Ok(());
        }
        self.previews.layout_preview.retire();
        let (operation, capture) = self.capture_slot(
            &self.previews.layout_preview,
            &accepted,
            ("layout-preview", "Layout source generation exhausted"),
            |generation, _| {
                LayoutSourceIdentity::from_accepted(&accepted, &expected_scope, generation)
            },
            |generation, tok| {
                let paths = crate::case_preview::preview_model_paths(&accepted.document);
                LayoutSourceCapture::capture(&accepted, &expected_scope, generation, tok, paths)
            },
        )?;
        self.previews.layout_preview.begin(capture.lease.clone());
        self.previews.layout_model_rows.borrow_mut().take();
        self.changed();

        let (owner, lease) = (capture.owner.clone(), capture.lease.clone());
        let is_current = self.weak_guard(move |runtime| {
            runtime.layout_source_owner_is_current(&owner) && lease.matches(&owner)
        });
        let target = super::scene_preview::BoardPreviewTarget {
            request: &capture.request,
            scope: &capture.owner.scope,
            generation: capture.owner.source_generation,
            operation,
            revision: capture.document.revision,
            prefix: "layout-preview",
            label: "Layout",
        };
        let cap = capture.clone();
        if let Err((_, error)) = self
            .execute_and_settle_preview(
                &self.previews.layout_preview,
                &capture.lease,
                target,
                is_current,
                move |preview| cap.accept_preview(preview),
            )
            .await
        {
            self.changed();
            return Err(error);
        }
        let published = self.layout_preview();
        self.changed();
        if let Some(published) = published {
            let runtime = self.clone();
            spawn_local(async move {
                let weak = Rc::downgrade(&runtime);
                let reporter = runtime.clone();
                crate::model_delivery::settle_layout_model_delivery(
                    published.clone(),
                    runtime.deliver_layout_models(published),
                    move || weak.upgrade().and_then(|r| r.layout_preview()),
                    move |error| reporter.report(format!("Layout model preview failed: {error}")),
                )
                .await;
            });
        }
        Ok(())
    }

    /// Both preview owners use the same SHA-verified asset and Core artifact path.
    /// The caller retains its source-liveness checks.
    pub(super) async fn run_imported_board_preview(
        &self,
        asset: &boardstudio_model::model::Asset,
        request_id: String,
        revision: u64,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<PcbPreview, String> {
        if request_id.is_empty() {
            return Err("Imported board preview request ID must not be empty".into());
        }
        let bytes = self
            .load_preview_document_asset(asset, is_current.clone())
            .await?;
        let source = String::from_utf8(bytes)
            .map_err(|error| format!("Imported board asset is not valid UTF-8: {error}"))?;
        if source.is_empty() {
            return Err("Imported board preview requires its verified accepted asset bytes".into());
        }
        if !is_current() {
            return Err("Imported board preview source changed.".into());
        }
        let request = ArtifactRequest::PreviewBoard {
            id: request_id.clone(),
            source,
            revision,
        };
        self.board_preview(&request, &request_id)
    }

    /// Parse a routed KiCad board for the accepted reference editor before its
    /// bytes and BoardReference are admitted through the normal edit path.
    pub async fn preview_routed_board_source(
        &self,
        request_id: String,
        source: String,
        revision: u64,
    ) -> Result<PcbPreview, String> {
        if request_id.is_empty() {
            return Err("Routed-board preview request identity must not be empty".into());
        }
        self.board_preview(
            &ArtifactRequest::PreviewBoard {
                id: request_id.clone(),
                source,
                revision,
            },
            &request_id,
        )
    }

    pub(super) fn board_preview(
        &self,
        request: &ArtifactRequest,
        request_id: &str,
    ) -> Result<PcbPreview, String> {
        match artifact_reply(request)? {
            ArtifactReply::PreviewBoard { id, result } if id == request_id => Ok(result),
            _ => Err("Core returned an unexpected board preview reply.".into()),
        }
    }

    pub(super) async fn load_preview_document_asset(
        &self,
        asset: &boardstudio_model::model::Asset,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<Vec<u8>, String> {
        if asset.sha256.is_empty() || !is_current() {
            return Err("Imported board asset identity is missing or stale".into());
        }
        let bytes = self
            .load_document_asset(&asset.sha256)
            .await?
            .ok_or_else(|| format!("Imported board asset {} is not stored", asset.id))?;
        if !is_current() {
            return Err("Imported board asset request became stale after loading".into());
        }
        verify_source_digest(asset, &bytes)?;
        self.storage
            .assets
            .borrow_mut()
            .insert(asset.sha256.clone(), bytes.clone());
        Ok(bytes)
    }
}
