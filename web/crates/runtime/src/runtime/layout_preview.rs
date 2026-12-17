//! Layout viewer source preparation and model delivery.
use super::*;

/// Only the slot owns delivery. Retained geometry may outlive its lease without
/// pinning meshes that the viewer never adopted.
pub(super) struct PublishedLayout {
    preview: Rc<LayoutPreviewSnapshot>,
    rows: RefCell<Option<ModelDeliveryRows>>,
}

impl From<LayoutPreviewSnapshot> for PublishedLayout {
    fn from(preview: LayoutPreviewSnapshot) -> Self {
        Self {
            preview: Rc::new(preview),
            rows: Default::default(),
        }
    }
}

impl PreviewSnapshot<LayoutSourceIdentity> for PublishedLayout {
    fn source(&self) -> (&LayoutSourceIdentity, &Rc<LayoutSourceLease>) {
        (&self.preview.owner, &self.preview.lease)
    }
}

impl Runtime {
    fn published_layout(
        &self,
        expected: Option<&LayoutPreviewSnapshot>,
    ) -> Option<Rc<PublishedLayout>> {
        self.previews.layout_preview.published_if(|source| {
            let (owner, lease) = source.source();
            lease.matches(owner)
                && expected.is_none_or(|preview| {
                    Rc::ptr_eq(lease, &preview.lease) && owner == &preview.owner
                })
                && self.snapshot_current(owner.snapshot_token, &owner.scope)
        })
    }

    pub fn layout_preview(&self) -> Option<Rc<LayoutPreviewSnapshot>> {
        self.published_layout(None)
            .map(|source| source.preview.clone())
    }

    pub fn layout_preview_pending(&self) -> bool {
        self.previews
            .layout_preview
            .pending_if(|owner| self.snapshot_current(owner.snapshot_token, &owner.scope))
    }

    pub fn layout_preview_error(&self) -> Option<String> {
        self.previews
            .layout_preview
            .current_error(|owner| self.snapshot_current(owner.snapshot_token, &owner.scope))
    }

    #[cfg(test)]
    pub(crate) fn layout_source_generation(&self) -> Option<u64> {
        self.previews
            .layout_preview
            .with_owner(|owner| owner.source_generation)
    }

    /// Rows are published once both board and module delivery have settled,
    /// including an empty result for a terminal batch failure.
    pub fn layout_model_delivery(
        &self,
        preview: &LayoutPreviewSnapshot,
    ) -> Option<ModelDeliveryRows> {
        self.published_layout(Some(preview))?.rows.borrow().clone()
    }

    fn retire_layout_source(&self, generation: u64) {
        if self.previews.layout_preview.retire_generation(generation) {
            self.notify_dirty(DirtySlices::PREVIEWS);
        }
    }

    pub fn reconcile_layout_source_request(&self, expected: Option<(&Scope, SnapshotToken)>) {
        let stale = self.previews.layout_preview.with_owner(|owner| {
            (expected != Some((&owner.scope, owner.snapshot_token)))
                .then_some(owner.source_generation)
        });
        if let Some(generation) = stale.flatten() {
            self.retire_layout_source(generation);
        }
    }

    fn layout_guard(self: &Rc<Self>, lease: Rc<LayoutSourceLease>) -> Rc<dyn Fn() -> bool> {
        self.weak_guard(move |runtime| {
            let owner = lease.identity();
            lease.is_active()
                && runtime.previews.layout_preview.owns(owner)
                && runtime.snapshot_current(owner.snapshot_token, &owner.scope)
        })
    }

    async fn deliver_layout_models(
        self: &Rc<Self>,
        preview: &LayoutPreviewSnapshot,
    ) -> Result<Option<ModelDeliveryRows>, String> {
        let source_is_current = self.layout_guard(preview.lease.clone());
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
            .deliver_board_models(
                &preview.preview.models,
                preview.board_reference.as_ref(),
                &preview.path_assets,
                &preview.document,
            )
            .await;
        if !source_is_current() {
            return Ok(None);
        }
        if !module_placements.is_empty() {
            let module_results = batch
                .deliver_module_placements(&module_placements, &preview.document)
                .await;
            match (&mut rows, module_results) {
                (Some(rows), Some(modules)) => rows.extend(modules),
                (_, None) => return Ok(None),
                (None, Some(modules)) => rows = Some(modules),
            }
        }
        Ok(rows)
    }

    fn settle_layout_models(
        &self,
        expected: &LayoutPreviewSnapshot,
        result: Result<Option<ModelDeliveryRows>, String>,
    ) {
        let Some(source) = self.published_layout(Some(expected)) else {
            return;
        };
        let (rows, error) = match result {
            Ok(Some(rows)) => (rows, None),
            Ok(None) => return,
            Err(error) => (ModelDeliveryRows::default(), Some(error)),
        };
        source.rows.replace(Some(rows));
        if let Some(error) = error {
            self.report(format!("Layout model preview failed: {error}"));
        }
        self.notify_dirty(DirtySlices::PREVIEWS);
    }

    pub async fn prepare_layout_preview(
        self: &Rc<Self>,
        expected_scope: Scope,
        expected_token: SnapshotToken,
        expected_revision: u64,
    ) -> Result<(), String> {
        if self.with_model(|model| model.lifecycle == Lifecycle::Closed) {
            return Err("The project is closed.".into());
        }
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
        self.notify_dirty(DirtySlices::PREVIEWS);

        let target = super::scene_preview::BoardPreviewTarget {
            request: &capture.request,
            scope: &capture.owner.scope,
            generation: capture.owner.source_generation,
            operation,
            revision: capture.document.revision,
            prefix: "layout-preview",
            label: "Layout",
            share_pcb_preview: true,
            caller: crate::types::PreviewPcbCaller::Layout,
        };
        let published = self
            .execute_and_settle_preview(
                &self.previews.layout_preview,
                &capture.lease,
                target,
                self.layout_guard(capture.lease.clone()),
                |preview, _| capture.accept_preview(preview).map(Into::into),
            )
            .await
            .map(|()| self.layout_preview());
        self.notify_dirty(DirtySlices::PREVIEWS);
        if let Some(published) = published.map_err(|(_, error)| error)? {
            let runtime = self.clone();
            self.scheduler.spawn(async move {
                let result = runtime.deliver_layout_models(&published).await;
                runtime.settle_layout_models(&published, result);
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
        boardstudio_core_artifact::artifact::preview_board(&source, revision)
            .map_err(|error| error.format_with_diagnostics())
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
        boardstudio_core_artifact::artifact::preview_board(&source, revision)
            .map_err(|error| error.format_with_diagnostics())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        in_process_support::opened_session, new_native_runtime, project_name_test_support::install,
    };

    #[test]
    fn model_delivery_handoff_waits_for_module_rows_and_settles_batch_errors() {
        let runtime = new_native_runtime();
        let (session, accepted, scope) = opened_session();
        install(&runtime, session);
        let slot = &runtime.previews.layout_preview;

        let publish = || {
            let generation = slot.next_generation("layout source exhausted").unwrap();
            let capture = LayoutSourceCapture::capture(
                &accepted,
                &scope,
                generation,
                format!("layout-{generation}"),
                BTreeMap::new(),
            )
            .unwrap();
            let mut preview = capture
                .accept_preview(PcbPreview {
                    revision: accepted.document.revision,
                    thickness: 1.6,
                    contours: vec![],
                    surfaces: vec![],
                    holes: vec![],
                    models: vec![],
                    diagnostics: vec![],
                })
                .unwrap();
            preview.module_scenes.push(
                serde_json::from_value(serde_json::json!({
                    "id": "daughter", "definitionId": "daughter", "at": {"x": 0, "y": 0},
                    "rotation": 0, "midplaneZ": 1, "flipped": false,
                    "board": [], "volumes": [], "openings": [], "mounts": [], "gates": [],
                    "models": [{
                        "assetId": "step", "offset": {"x": 0, "y": 0, "z": 0},
                        "rotation": {"x": 0, "y": 0, "z": 0}, "scale": {"x": 1, "y": 1, "z": 1}
                    }]
                }))
                .unwrap(),
            );
            slot.begin(capture.lease);
            slot.publish(preview.into(), generation, "retired").unwrap();
            runtime.layout_preview().unwrap()
        };

        let preview = publish();
        assert!(
            runtime.layout_model_delivery(&preview).is_none(),
            "empty PCB models do not settle a module-only preview"
        );
        runtime.settle_layout_models(
            &preview,
            Ok(Some(ModelDeliveryRows {
                failures: vec![crate::model_delivery::ModelFailure {
                    reference: "module-model/daughter/0".into(),
                    reason: "STEP missing".into(),
                }],
                ..Default::default()
            })),
        );
        assert_eq!(
            runtime.layout_model_delivery(&preview).unwrap().failures[0].reference,
            "module-model/daughter/0"
        );

        runtime.retire_layout_source(preview.owner.source_generation);
        assert!(runtime.layout_model_delivery(&preview).is_none());
        let next = publish();
        let status = runtime.status();
        runtime.settle_layout_models(&preview, Err("obsolete batch failure".into()));
        assert!(runtime.layout_model_delivery(&next).is_none());
        assert_eq!(runtime.status(), status);
        runtime.settle_layout_models(&next, Ok(None));
        assert!(runtime.layout_model_delivery(&next).is_none());
        runtime.settle_layout_models(&next, Err("batch failed before publishing".into()));
        let rows = runtime
            .layout_model_delivery(&next)
            .expect("a terminal failure permits canonical handoff");
        assert!(rows.delivered.is_empty());
        assert!(runtime.layout_preview_error().is_none());
        assert!(runtime.status().contains("batch failed before publishing"));
        runtime.close();
        assert!(!next.lease.is_active());
        assert!(runtime.layout_model_delivery(&next).is_none());
    }
}
