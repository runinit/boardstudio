//! Overlapping-shell planning boundary for the gasket compiler path.
//!
//! Shell stock resolves through lane C's shared
//! [`ShellSection`](crate::compilers::overlap::ShellSection) (see
//! [`resolve_shell_section`]); seam-groove validation lives in the shared
//! [`check_seam_groove`](crate::compilers::overlap::check_seam_groove).
//! This module keeps the bottom-up driver gate
//! ([`driver_interacts_with_skirt`]) behind the silicone step seal. It never
//! treats the skirt as structural: suspension, screw, magnet, and rail
//! planning keep the structural perimeter as their sole basis, and the bottom
//! tub builds from the preserved structural outer.
//!
//! Coordinator wiring:
//! - `assembly.rs` resolves the shared section from the preserved structural
//!   `self.outer` at its Lane D/C marker, expands the upper band exterior to
//!   `skirt_outer` (interior windows/seats unchanged), and emits
//!   [`descending_skirt_ops`](crate::compilers::overlap::descending_skirt_ops)
//!   before any cuts. It never calls `seam_gasket_seat_ops` or
//!   `apply_overlap_to_top`: their subtract-then-restore disc pair refills the
//!   key window and interior seats over the seat band.
//! - The bottom seam-gasket groove void lands via the parallel lane's shared
//!   `apply_seam_seat(bottom, section, wall_mm, revision)`; the call site is
//!   marked in `assemble_shells` with the resolved section and structural wall
//!   in scope.

use super::super::shared::GasketSettings;
use super::envelope::InternalEnvelope;
use crate::compilers::overlap::{ShellSection, skirt_lower_limit_z};
use crate::mechanical::tilt::ResolvedUnderside;
use crate::model::*;

pub(super) use crate::compilers::overlap::check_seam_groove;

/// Resolve the shared overlapping [`ShellSection`] from the preserved
/// structural bottom perimeter.
///
/// The structural outer passes through unchanged so interior fit and gasket
/// geometry never shrink; the shroud expands outward by
/// `radial_clearance + skirt_thickness` and the skirt drops to
/// `parting - drop`. Drops driving the skirt below the tilted exterior (the
/// deepest wedge corner from the common shell underside, else the flat
/// `bottom_z`) plus `edge_clearance` fail with the maximum admissible drop;
/// sculpting trims the actual skirt stock XY-varying to that offset plane.
pub(super) fn resolve_shell_section(
    spec: &ShellOverlapSpec,
    bottom_outer: &[Contour],
    parting_z: f64,
    bottom_z: f64,
    revision: u64,
    underside: Option<ResolvedUnderside>,
) -> Result<ShellSection, String> {
    let exterior = underside.map_or(bottom_z, |resolved| resolved.z_deepest);
    ShellSection::resolve(
        bottom_outer,
        parting_z,
        spec,
        revision,
        skirt_lower_limit_z(exterior, spec.edge_clearance_mm),
    )
}

/// Whether a bottom-entry driver reaching a screw head at `bottom_z` can meet
/// the descending skirt: only when the skirt drops past the head plane. Shallow
/// drops skip driver-clearance checks entirely.
pub(super) fn driver_interacts_with_skirt(
    skirt_lower_z: f64,
    bottom_z: f64,
    head_height_mm: f64,
) -> bool {
    skirt_lower_z < bottom_z + head_height_mm
}

/// Resolve the gasket-path seam groove against the structural envelope.
///
/// Thin envelope-shaped entry point over the shared
/// [`check_seam_groove`](crate::compilers::overlap::check_seam_groove) so the
/// four validation rules and their diagnostics live in exactly one place.
pub(super) fn resolve_seam_groove(
    spec: &ShellOverlapSpec,
    env: &InternalEnvelope,
    settings: &GasketSettings,
) -> Result<Option<crate::compilers::overlap::SeamGroove>, String> {
    check_seam_groove(
        spec,
        env.parting,
        env.contact,
        env.wall,
        settings.minimum_wall,
        settings.tolerance,
        env.clearance,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::rectangle;

    fn spec(drop: f64, radial: f64) -> ShellOverlapSpec {
        ShellOverlapSpec {
            drop_mm: drop,
            skirt_thickness_mm: 2.0,
            radial_clearance_mm: radial,
            edge_clearance_mm: 0.5,
            seam_gasket: None,
        }
    }

    #[test]
    fn skirt_geometry_follows_the_shared_section_datums() {
        let bottom = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let section = resolve_shell_section(&spec(6.0, 0.25), &bottom, 8.0, -8.0, 7, None).unwrap();
        assert_eq!(section.radial_clearance_mm, 0.25);
        assert_eq!(section.skirt_lower_z, 2.0);
        assert_eq!(section.skirt_band_z(), (2.0, 8.0));
        // Driver checks engage only once the skirt drops past the head plane.
        assert!(!driver_interacts_with_skirt(2.0, -6.0, 1.0));
        assert!(!driver_interacts_with_skirt(-5.0, -6.0, 1.0));
        assert!(driver_interacts_with_skirt(-5.5, -6.0, 1.0));
    }
}
