//! Wave 3C lane 3C-2.

use boardstudio_contracts::Vec3;

use crate::PreviewOptions;
use crate::face::FaceMesh;

/// Subtracts a finite cylindrical bore from `origin` along `axis` for
/// `depth` mm.
pub(crate) fn cross_bore(
    mesh: &mut FaceMesh,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    depth: f64,
    options: &PreviewOptions,
) -> Result<(), String> {
    let _ = (mesh, origin, axis, radius, depth, options);
    Err("CrossBore is not implemented yet (Wave 3C lane 3C-2)".into())
}
