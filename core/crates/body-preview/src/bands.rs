//! Wave 3C lane 3C-1.

use boardstudio_contracts::BodyOp;

use crate::PreviewOptions;
use crate::face::FaceMesh;

/// Sweeps the 2.5D ops (`Extrude`, `UnionPrism`, `SubtractPrism`,
/// `UnionCylinder`, `SubtractCylinder`, `SubtractCone`, `StepRabbet`) plus the
/// profile-level sculpting ops (`PerimeterChamfer`, `SubtractSlopedPocket`)
/// in order into a closed [`FaceMesh`].
pub(crate) fn sweep(ops: &[&BodyOp], options: &PreviewOptions) -> Result<FaceMesh, String> {
    let _ = (ops, options);
    Err("band sweep is not implemented yet (Wave 3C lane 3C-1)".into())
}
