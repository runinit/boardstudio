//! Wave 3C lane 3C-1.

use boardstudio_contracts::Pose3;

use crate::PreviewMesh;
use crate::face::FaceMesh;

/// Triangulates every face (outer + holes) and appends world-space
/// triangles (posed once) to `out.positions` / `out.normals`.
pub(crate) fn emit(mesh: &FaceMesh, pose: &Pose3, out: &mut PreviewMesh) -> Result<(), String> {
    let _ = (mesh, pose, out);
    Err("triangulation is not implemented yet (Wave 3C lane 3C-1)".into())
}
