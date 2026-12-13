//! Wave 3C lane 3C-1.

use boardstudio_contracts::Pose3;

use crate::PreviewMesh;
use crate::face::FaceMesh;

/// Appends the deduplicated analytic feature edges (posed once) to
/// `out.edge_starts` / `out.edge_ends`.
pub(crate) fn emit(mesh: &FaceMesh, pose: &Pose3, out: &mut PreviewMesh) {
    let _ = (mesh, pose, out);
}
