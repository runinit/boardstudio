//! Shared runtime contract for ephemeral live parametric slider previews.
//!
//! Lane 3E-1 implements the worker transport (`MechanicalWorkerFrame::PreviewParametric`
//! over `worker_lanes.mechanical`), while Lane 3E-2 drives `Runtime::request_parametric_preview`
//! from `CaseParametricPreviewController`.

use super::*;
pub use boardstudio_core_mechanical::mechanical::preview::MechanicalPreviewPatch;
use boardstudio_model::model::{MechanicalBattery, MechanicalStackLayer, Pose3};
use boardstudio_web_host::cad_jobs::CadBodyMesh;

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

impl Runtime {
    /// Evaluate an ephemeral [`MechanicalPreviewPatch`] against `accepted` in
    /// the mechanical worker without mutating `Session::accepted` or Undo history.
    ///
    /// Stub in Wave 3E-Prep; Wave 3E lane 3E-1 wires this to
    /// `worker_lanes.mechanical` with latest-wins coalescing (`supersedes = true`).
    pub async fn request_parametric_preview(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        scope: Scope,
        patch: MechanicalPreviewPatch,
    ) -> Result<ParametricPreviewFrame, String> {
        let _ = (accepted, scope, patch);
        Err("parametric preview is not wired yet (Wave 3E lane 3E-1)".into())
    }
}
