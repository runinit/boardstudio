//! Source resolution for mechanical settings, electrical previews and keycap previews.
use super::*;

/// Keycap fit reads board-space parts, matrix membership, legend bindings and
/// the effective switch-family override when a definition supplies no family.
pub fn keycaps_input_fingerprint(snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<[u8; 32]> {
    let captured =
        boardstudio_web_host::cad_jobs::captured_case_inputs_cached(snapshot, scope).ok()?;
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
                boardstudio_core::evaluated_part_pose(document, part),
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

impl Runtime {
    /// Resolve mechanical settings against the exact accepted source and the proposed canonical
    /// document. The proposal carrier exists only for the existing effective-case projection;
    /// it is never installed in Session or any accepted/display authority.
    pub fn resolve_mechanical_settings(
        &self,
        accepted: AcceptedSnapshot,
        scope: Scope,
        proposed: ProjectDoc,
    ) -> Result<(MechanicalAssembly, MechanicalConfiguration), String> {
        self.ensure_keycaps_source_current(&accepted, &scope)?;
        if proposed.id != accepted.document.id
            || proposed.revision != accepted.document.revision
            || proposed.physical_instance_id != accepted.document.physical_instance_id
        {
            return Err(
                "The proposed mechanical settings do not match the accepted board scope.".into(),
            );
        }

        if let Some(id) = &scope.instance_id
            && proposed
                .hardware
                .iter()
                .flat_map(|hardware| &hardware.instances)
                .filter(|instance| instance.id == *id)
                .count()
                > 1
        {
            return Err("The proposed mechanical instance is ambiguous.".into());
        }
        // This temporary carrier lets the established projection apply physical-instance
        // defaults (including wireless battery defaults) without granting it Session authority.
        let proposal_projection_input = AcceptedSnapshot {
            document: std::sync::Arc::new(proposed),
            ..accepted.clone()
        };
        let effective_document = boardstudio_web_host::cad_jobs::captured_case_document(
            &proposal_projection_input,
            &scope,
        )
        .map_err(|error| format!("Could not project proposed mechanical settings: {error:?}"))?;
        let configuration = effective_document
            .mechanical
            .clone()
            .filter(|configuration| configuration.board_id == scope.board_id)
            .ok_or_else(|| {
                "The selected board has no effective mechanical configuration to resolve."
                    .to_owned()
            })?;
        if effective_document.physical_instance_id != scope.instance_id {
            return Err(
                "The effective mechanical document resolved another physical instance.".into(),
            );
        }

        // Physical contours come from the real accepted scene. Its projection performs the
        // required X reflection and winding reversal for flipped instances; never reflect twice.
        let contours = captured_board_contours(&accepted, &scope)
            .map_err(|error| format!("Could not project accepted case contours: {error:?}"))?
            .unwrap_or_default();

        let assembly = boardstudio_core::mechanical::resolve(&effective_document, &contours);
        Ok((assembly, configuration))
    }

    /// Resolve mechanical settings directly against the accepted snapshot without cloning
    /// a proposal document, reusing the cached mechanical resolution.
    pub fn resolve_accepted_mechanical_settings(
        &self,
        accepted: AcceptedSnapshot,
        scope: Scope,
    ) -> Result<(Rc<MechanicalAssembly>, MechanicalConfiguration), String> {
        self.ensure_keycaps_source_current(&accepted, &scope)?;
        boardstudio_web_host::cad_jobs::resolved_mechanical_cached(&accepted, &scope)
            .map_err(|error| format!("Could not resolve accepted mechanical settings: {error:?}"))
    }

    /// Wiring is board-scoped even when a physical instance is selected.
    pub fn resolve_electrical_preview(
        &self,
        accepted: AcceptedSnapshot,
        scope: Scope,
    ) -> Result<ElectricalPlan, String> {
        let mut active_scope = scope.clone();
        active_scope.instance_id = self.with_model(|model| model.active_instance_id.clone());
        if scope.instance_id.is_some()
            || !self.snapshot_current(accepted.token, &active_scope)
            || accepted.scene.revision != accepted.document.revision
        {
            return Err("The accepted PCB wiring source changed.".into());
        }
        self.resolve_export_wiring(&accepted, &scope.board_id, None)
    }

    /// Resolve keycap fit against one accepted canonical board and the matching prepared Case
    /// preview, if the current physical-instance preview belongs to this exact snapshot.
    pub fn resolve_keycaps_preview(
        &self,
        scope: Scope,
        token: SnapshotToken,
        revision: u64,
    ) -> Result<boardstudio_model::model::KeycapResolution, String> {
        self.resolve_keycaps_preview_source(scope, token, revision, false)
    }

    /// Case consumes the selected physical projection; Layout retains the canonical document.
    pub fn resolve_case_keycaps_preview(
        &self,
        scope: Scope,
        token: SnapshotToken,
        revision: u64,
    ) -> Result<boardstudio_model::model::KeycapResolution, String> {
        self.resolve_keycaps_preview_source(scope, token, revision, true)
    }

    fn resolve_keycaps_preview_source(
        &self,
        scope: Scope,
        token: SnapshotToken,
        revision: u64,
        physical_case: bool,
    ) -> Result<boardstudio_model::model::KeycapResolution, String> {
        let accepted = self.keycaps_snapshot(&scope, token, revision)?;
        let cases = self
            .cad_scene()
            .filter(|scene| {
                scene.is_exact()
                    && scene.scope.same_location(&scope)
                    && scene.token == token
                    && scene.prepared.revision == revision
            })
            .map(|scene| scene.prepared.clone());
        let physical_inputs;
        let document = if physical_case {
            // Borrow the cached projection instead of cloning the whole `ProjectDoc`.
            physical_inputs =
                boardstudio_web_host::cad_jobs::captured_case_inputs_cached(&accepted, &scope)
                    .map_err(|error| {
                        format!("Could not capture physical Case keycaps: {error:?}")
                    })?;
            &physical_inputs.0
        } else {
            &accepted.document
        };
        let result = CoreEngine::resolve_keycaps(document, &scope.board_id, cases.as_deref());
        if result.revision != accepted.document.revision {
            return Err("Core resolved keycap fit for another document revision.".into());
        }
        Ok(result)
    }

    fn keycaps_snapshot(
        &self,
        scope: &Scope,
        token: SnapshotToken,
        revision: u64,
    ) -> Result<AcceptedSnapshot, String> {
        self.accepted_snapshot()
            .filter(|accepted| {
                accepted.token == token
                    && accepted.document.revision == revision
                    && self.ensure_keycaps_source_current(accepted, scope).is_ok()
            })
            .ok_or_else(|| "The accepted Keycaps source changed.".into())
    }

    pub(super) fn ensure_keycaps_source_current(
        &self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<(), String> {
        (self.with_model(|model| model.lifecycle != Lifecycle::Closed)
            && self.snapshot_current(accepted.token, scope)
            && accepted.scene.revision == accepted.document.revision)
            .then_some(())
            .ok_or_else(|| "The accepted preview source changed.".into())
    }

    /// Reuse completed meshes when the live input resolves to the same specs.
    pub fn cached_keycaps_cad_preview(
        &self,
        input: &KeycapsPreviewInput,
    ) -> Option<Rc<KeycapsCadPreview>> {
        let preview = self
            .previews
            .cached_keycaps_cad_preview
            .borrow()
            .as_ref()
            .filter(|preview| {
                preview.scope.same_location(&input.scope) && preview.specs == input.specs
            })
            .filter(|_| self.snapshot_current(input.token, &input.scope))
            .cloned()?;
        if preview.scope == input.scope {
            return Some(preview);
        }
        // Same location, newer visit epoch: rebind the stored scope so
        // strict `scope ==` consumers keep accepting the retained preview
        // (bodies are shared `Rc` meshes, so the clone is cheap).
        let mut rebound = (*preview).clone();
        rebound.scope = input.scope.clone();
        let rebound = Rc::new(rebound);
        *self.previews.cached_keycaps_cad_preview.borrow_mut() = Some(rebound.clone());
        Some(rebound)
    }

    /// Build meshes on a scope-owned worker independent of Case generation and STEP export.
    pub async fn request_keycaps_cad_preview(
        self: &Rc<Self>,
        input: KeycapsPreviewInput,
    ) -> Result<Rc<KeycapsCadPreview>, String> {
        if let Some(preview) = self.cached_keycaps_cad_preview(&input) {
            return Ok(preview);
        }
        let accepted = self.keycaps_snapshot(&input.scope, input.token, input.revision)?;
        let job = self.workers.begin_keycaps_preview()?;
        let generation = job.generation;

        let result = {
            let request = async {
                if !job.is_current() {
                    return Err("Keycap CAD preview was cancelled or superseded.".into());
                }
                let worker = self.workers.keycaps_preview_worker(&input.scope)?;
                let ready = job.dispatch_when_ready(worker.ready()).await;
                if let Err(error) = ready {
                    self.workers.retire_failed_keycaps_worker(&worker);
                    return Err(error);
                }
                let identity = super::export_bytes::snapshot_identity(&accepted, &input.scope);
                let result = worker
                    .request_keycaps_preview(
                        format!("keycaps-preview-{generation}"),
                        job.id(),
                        identity,
                        input.specs.clone(),
                    )
                    .await;
                self.workers.retire_failed_keycaps_worker(&worker);
                result
                    .map(|reply| reply.bodies)
                    .map_err(|error| error.to_string())
            };
            #[cfg(any(test, feature = "test-support"))]
            {
                let executor = self.test.keycaps_preview_test_executor.borrow().clone();
                if let Some(executor) = executor {
                    executor(input.clone()).await
                } else {
                    request.await
                }
            }
            #[cfg(not(any(test, feature = "test-support")))]
            request.await
        };

        job.finish()?;
        let bodies = result?;
        // A newer accepted revision can still reuse these exact specs. Only the
        // active job may publish, and callers match the result to current specs.
        if self.scope().as_ref() != Some(&input.scope)
            || self.with_model(|model| model.lifecycle == Lifecycle::Closed)
        {
            return Err("The accepted preview source changed.".into());
        }
        let preview = Rc::new(KeycapsCadPreview {
            generation,
            scope: input.scope.clone(),
            token: input.token,
            revision: input.revision,
            specs: input.specs.clone(),
            bodies,
        });
        *self.previews.cached_keycaps_cad_preview.borrow_mut() = Some(preview.clone());
        Ok(preview)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::test_support::block_on;
    use crate::test_support::{
        in_process_support::opened_session,
        new_native_runtime,
        project_name_test_support::{install, install_memory_persistence, run_pending},
    };

    #[test]
    fn keycap_startup_cancellation_skips_dispatch_and_a_failed_cancel_retires_the_worker() {
        use std::task::{Context, Waker};

        let runtime = new_native_runtime();
        let (_, _, scope) = opened_session();
        let worker = Rc::new(CadWorker::mock(|_| unreachable!()));
        let pool = &runtime.workers;
        pool.inject_keycaps_preview_worker(scope.clone(), worker.clone());

        let starting = pool.begin_keycaps_preview().unwrap();
        let (release, held) = futures_channel::oneshot::channel();
        let mut readiness = std::pin::pin!(starting.dispatch_when_ready(held));
        assert!(
            readiness
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );

        let replacement = pool.begin_keycaps_preview().unwrap();
        assert!(worker.cancellations().is_empty());
        release.send(()).unwrap();
        assert!(block_on(readiness).is_err());

        block_on(replacement.dispatch_when_ready(worker.ready())).unwrap();
        pool.cancel_keycaps_preview_with(|_, id| {
            assert_eq!(id, replacement.id());
            Err("closed transport")
        });
        assert!(!replacement.is_current());
        assert!(worker.is_closed());
        // Native setup fails without an injected worker. Verify the failing slot
        // was retired, rather than just bypassed by the worker getter.
        assert!(pool.keycaps_preview_worker_retired_for_test());
    }

    #[test]
    fn keycaps_preview_reuses_completed_meshes_and_retires_worker_at_close() {
        let runtime = new_native_runtime();
        let (session, accepted, scope) = opened_session();
        install(&runtime, session);
        install_memory_persistence(&runtime);
        let worker = Rc::new(CadWorker::mock(|_| {
            unreachable!("only keycap jobs use this worker")
        }));
        runtime
            .workers
            .inject_keycaps_preview_worker(scope.clone(), worker.clone());
        let calls = Rc::new(Cell::new(0));
        runtime.set_keycaps_preview_executor_test(Rc::new({
            let calls = calls.clone();
            let runtime = Rc::downgrade(&runtime);
            let worker = worker.clone();
            move |input| {
                let current_worker = runtime
                    .upgrade()
                    .unwrap()
                    .workers
                    .keycaps_preview_worker(&input.scope)
                    .unwrap();
                assert!(Rc::ptr_eq(&worker, &current_worker));
                calls.set(calls.get() + 1);
                Box::pin(async { Ok(vec![]) })
            }
        }));
        let input = KeycapsPreviewInput {
            scope,
            token: accepted.token,
            revision: accepted.document.revision,
            specs: vec![],
        };
        let first = block_on(runtime.request_keycaps_cad_preview(input.clone())).unwrap();
        let second = block_on(runtime.request_keycaps_cad_preview(input.clone())).unwrap();
        assert!(Rc::ptr_eq(&first, &second));
        assert_eq!(calls.get(), 1);

        let accepted = runtime
            .commit_with("Advance snapshot with unchanged keycap specs", |_| {
                boardstudio_application::Resolution::submit(
                    vec![],
                    boardstudio_model::model::EditOperation::RenameProject {
                        name: "Keycaps preview reuse".into(),
                    },
                )
            })
            .unwrap();
        let input = KeycapsPreviewInput {
            token: accepted.token,
            revision: accepted.document.revision,
            ..input
        };
        let rebased = block_on(runtime.request_keycaps_cad_preview(input.clone())).unwrap();
        assert!(Rc::ptr_eq(&first, &rebased));
        assert_eq!(calls.get(), 1);

        let mut changed = input.clone();
        changed.specs.push(
            serde_json::from_value(serde_json::json!({
                "id": "key", "reference": "SW1", "profile": "choc", "mount": "choc-v1",
                "row": 0, "size": {"x": 17.5, "y": 16.5}, "topSize": {"x": 14.5, "y": 13.5},
                "height": 3.0, "tilt": 0.0, "dishDepth": 0.5, "spherical": false,
                "wallThickness": 1.0, "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0},
                "side": "front", "z": 3.5, "travel": 1.5, "legend": "A",
                "color": "#ffffff", "legendColor": "#000000"
            }))
            .unwrap(),
        );
        let newer = block_on(runtime.request_keycaps_cad_preview(changed.clone())).unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(newer.specs, changed.specs);
        assert!(runtime.cached_keycaps_cad_preview(&input).is_none());
        assert!(Rc::ptr_eq(
            &runtime.cached_keycaps_cad_preview(&changed).unwrap(),
            &newer
        ));

        // Successful jobs release their cancellation ownership but leave the worker warm.
        let retired = runtime.workers.begin_keycaps_preview().unwrap();
        let retired_id = retired.id();
        block_on(retired.dispatch_when_ready(worker.ready())).unwrap();
        let next = runtime.workers.begin_keycaps_preview().unwrap();
        drop(retired);
        assert!(next.is_current());
        next.finish().unwrap();
        assert_eq!(worker.cancellations(), [retired_id]);
        assert!(!worker.is_closed());

        runtime.close();
        block_on(run_pending(&runtime));
        assert!(worker.is_closed());
        assert!(
            runtime
                .previews
                .cached_keycaps_cad_preview
                .borrow()
                .is_none()
        );
        assert!(runtime.cached_keycaps_cad_preview(&input).is_none());
    }
}
