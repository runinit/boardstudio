//! Wave 3C lane 3C-2.

use boardstudio_contracts::Vec3;

use crate::PreviewOptions;
use crate::face::FaceMesh;

/// Keeps `dot(p - origin, normal) <= 0`: clips every face against the
/// half-space and caps the cut with planar faces in the plane.
pub(crate) fn clip_plane(
    mesh: &mut FaceMesh,
    origin: Vec3,
    normal: Vec3,
    options: &PreviewOptions,
) -> Result<(), String> {
    let _ = (mesh, origin, normal, options);
    Err("ClipPlane is not implemented yet (Wave 3C lane 3C-2)".into())
}
