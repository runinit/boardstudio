//! Shared runtime contract for ephemeral live parametric slider previews.
//!
//! Lane 3E-1 implements the worker transport (`MechanicalWorkerFrame::PreviewParametric`
//! over `worker_lanes.mechanical`), while Lane 3E-2 drives `Runtime::request_parametric_preview`
//! from `CaseParametricPreviewController`.

use super::*;
#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
use crate::mechanical_worker::ParametricPreviewResult;
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
use crate::mechanical_worker::{MechanicalWorkerPort, ParametricPreviewJob, WorkerJob, WorkerLane};
pub use boardstudio_core_mechanical::mechanical::preview::MechanicalPreviewPatch;
use boardstudio_model::model::{MechanicalBattery, MechanicalStackLayer, Pose3};
use boardstudio_web_host::cad_jobs::CadBodyMesh;
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
use futures_channel::oneshot;

/// Ephemeral Tier 1 parametric slider preview frame returned by
/// [`Runtime::request_parametric_preview`], mirroring what a `FastPreview`
/// [`CadScene`] needs to patch the live 3D canvas via `BodyPatch::plan`.
#[derive(Clone, Debug, PartialEq)]
pub struct ParametricPreviewFrame {
    /// Target board or physical-instance scope this preview frame belongs to.
    pub scope: Scope,
    /// `ProjectDoc::revision` of the [`AcceptedSnapshot`] the patch was evaluated against.
    pub base_revision: u64,
    /// Monotonic worker/lane sequence number used to discard superseded replies.
    pub seq: u64,
    /// Tier 1 `BodyOp`-tessellated body meshes for incremental `patchBodies` upload.
    pub bodies: Vec<CadBodyMesh>,
    /// Resolved battery envelope after applying the preview patch, if any.
    pub battery: Option<MechanicalBattery>,
    /// Sloped 3D pose of the battery when recessed along a tilted underside; `None` when flat.
    pub battery_pose: Option<Pose3>,
    /// Resolved vertical layer stack (`z` and `thickness`) for battery Z placement and exploded views.
    pub stack: Vec<MechanicalStackLayer>,
    /// Whether preview compilation encountered an error diagnostic blocking valid generation.
    pub blocked: bool,
    /// First blocking diagnostic message from the preview compile, if any.
    pub summary_diagnostic: Option<String>,
}

#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
impl Runtime {
    pub fn set_parametric_preview_executor_test(
        &self,
        executor: Rc<super::state::ParametricPreviewTestExecutor>,
    ) {
        *self.previews.parametric_preview_test_executor.borrow_mut() = Some(executor);
    }
}

impl Runtime {
    pub(super) fn ensure_parametric_preview_source_current(
        &self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<(), String> {
        self.ensure_keycaps_source_current(accepted, scope)?;
        self.with_model(|model| {
            model.lifecycle != Lifecycle::Closed
                && accepted.scene.revision == accepted.document.revision
                && model.accepted.as_ref().is_some_and(|live| {
                    live.token == accepted.token
                        && live.session_epoch == accepted.session_epoch
                        && live.document.revision == accepted.document.revision
                        && live.document.id == accepted.document.id
                        && std::sync::Arc::ptr_eq(&live.document, &accepted.document)
                        && std::sync::Arc::ptr_eq(&live.scene, &accepted.scene)
                })
        })
        .then_some(())
        .ok_or_else(|| "The accepted mechanical source changed.".to_owned())
    }

    #[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
    pub(super) fn ensure_worker_loop<W: MechanicalWorkerPort + 'static, J: WorkerJob + 'static>(
        self: &Rc<Self>,
        lane: fn(&Self) -> &WorkerLane<W, J>,
        mut resolve: impl AsyncFnMut(&Self, &J, bool) -> J::Reply + 'static,
    ) {
        if lane(self).running.replace(true) {
            return;
        }
        let runtime = self.clone();
        crate::platform::spawn_detached(async move {
            let lane = lane(&runtime);
            lane.drain(async |job, foreground| resolve(&runtime, job, foreground).await)
                .await;
            lane.running.set(false);
        });
    }

    /// Evaluate an ephemeral [`MechanicalPreviewPatch`] against `accepted` in
    /// the mechanical worker without mutating `Session::accepted` or Undo history.
    ///
    /// Uses `worker_lanes.mechanical` with latest-wins coalescing (`supersedes = true`).
    pub async fn request_parametric_preview(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        scope: Scope,
        patch: MechanicalPreviewPatch,
    ) -> Result<ParametricPreviewFrame, String> {
        self.ensure_parametric_preview_source_current(&accepted, &scope)?;
        #[cfg(not(any(target_arch = "wasm32", test, feature = "test-support")))]
        {
            let _ = patch;
            Err("Mechanical worker is only available in wasm32.".into())
        }
        #[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
        {
            let seq = self.previews.next_parametric_preview_seq();
            let (reply, receive) = oneshot::channel();
            self.submit_parametric_preview_job(ParametricPreviewJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                patch,
                seq,
                reply,
            });
            let frame = receive
                .await
                .map_err(|_| "parametric preview superseded".to_owned())??;
            self.ensure_parametric_preview_source_current(&accepted, &scope)?;
            if frame.base_revision != accepted.document.revision {
                return Err(format!(
                    "parametric preview stale: reply revision {} != expected {}",
                    frame.base_revision, accepted.document.revision
                ));
            }
            Ok(frame)
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
impl Runtime {
    fn submit_parametric_preview_job(self: &Rc<Self>, job: ParametricPreviewJob) {
        self.previews.test_mechanical_lane.submit(true, job);
        self.ensure_worker_loop(
            |runtime| &runtime.previews.test_mechanical_lane,
            Self::resolve_test_mechanical_lane,
        );
    }

    async fn resolve_test_mechanical_lane(
        &self,
        request: &ParametricPreviewJob,
        _foreground: bool,
    ) -> ParametricPreviewResult {
        self.ensure_parametric_preview_source_current(&request.accepted, &request.scope)?;
        let executor = self
            .previews
            .parametric_preview_test_executor
            .borrow()
            .clone();
        let Some(executor) = executor else {
            return Err("cold: mechanical worker is unavailable natively".into());
        };
        let frame = executor(
            request.accepted.clone(),
            request.scope.clone(),
            request.patch.clone(),
            request.seq,
        )
        .await?;
        self.ensure_parametric_preview_source_current(&request.accepted, &request.scope)?;
        if frame.base_revision != request.accepted.document.revision {
            return Err(format!(
                "parametric preview stale: reply revision {} != expected {}",
                frame.base_revision, request.accepted.document.revision
            ));
        }
        Ok(frame)
    }
}
