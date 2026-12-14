//! Overlapping-shell planning boundary for the gasket compiler path.
//!
//! Wave 2, lanes D/C. Shell stock resolves through lane C's shared
//! [`ShellSection`](crate::compilers::overlap::ShellSection) (see
//! [`resolve_shell_section`]); this module keeps the gasket-side seam:
//! seam-groove validation ([`check_seam_groove`]) against the structural
//! [`InternalEnvelope`], the bottom-up driver gate
//! ([`driver_interacts_with_skirt`]), and the planning record
//! ([`GasketOverlapPlan`]) behind the silicone step seal. It never treats the
//! skirt as structural: suspension, screw, magnet, and rail planning keep the
//! structural perimeter as their sole basis, and the bottom tub builds from the
//! preserved structural outer.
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
//!   `apply_seam_seat(bottom, section, wall_mm, revision)` (bottom groove per
//!   [`SeamGroovePlan`]); the call site is marked in `assemble_shells` with the
//!   resolved section and structural wall in scope.

use super::super::shared::GasketSettings;
use super::envelope::InternalEnvelope;
use crate::compilers::overlap::{ShellSection, skirt_lower_limit_z};
use crate::mechanical::tilt::ResolvedUnderside;
use crate::model::*;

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

/// Outboard offset of the telescoping skirt inner wall from the structural
/// outer perimeter. The skirt outer wall sits a further `skirt_thickness_mm`
/// outboard (lane C exterior dimensions).
pub(super) fn skirt_inner_offset(spec: &ShellOverlapSpec) -> f64 {
    spec.radial_clearance_mm
}

/// Unclipped skirt lower edge: the structural parting minus the drop. Under an
/// underside tilt sculpting trims the band XY-varying to
/// `max(parting - drop, height_at(xy) + edge_clearance)` via a `ClipPlane` on
/// the resolved bottom underside offset by the edge clearance; flat floors
/// never clip.
pub(super) fn skirt_lower_z(parting_z: f64, drop_mm: f64) -> f64 {
    parting_z - drop_mm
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

/// Seam-gasket groove derivation: the groove bites `width - radial_clearance`
/// into the bottom wall face and the seal protrudes flush to the skirt inner
/// wall. Non-positive depth means the gasket never reaches the skirt.
pub(super) fn seam_groove_depth(spec: &ShellOverlapSpec, gasket: &SeamGasketSpec) -> f64 {
    gasket.width_mm - spec.radial_clearance_mm
}

/// Groove band + radial span for an optional [`SeamGasketSpec`], validated
/// against the structural envelope. The band sits at the outer step seam,
/// strictly above the suspension seats, without altering preload.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SeamGroovePlan {
    /// Groove band base Z (`parting - thickness`).
    pub z: f64,
    /// Groove band height (`thickness_mm`).
    pub thickness: f64,
    /// Radial bite into the bottom wall face.
    pub groove_depth: f64,
    /// Groove inner edge as an outboard offset from the structural outer (<= 0).
    pub inner_offset: f64,
    /// Groove outer edge as an outboard offset from the structural outer
    /// (`+radial_clearance`, flush with the skirt inner wall).
    pub outer_offset: f64,
}

/// Validate a seam gasket against the resolved structural envelope.
///
/// - Positive depth keeps the seal in contact with the skirt across the
///   sliding gap.
/// - The wall rule keeps at least `minimum_wall` of stock between the groove
///   and the interior cavity.
/// - The pocket rule keeps the groove clear of suspension pockets: the cavity
///   invariant (`outer - pocket_outer >= minimum_wall + tolerance + grid`)
///   holds for pad, sock, tadpole, leaf, and O-ring pockets alike, so
///   `depth <= minimum_wall + tolerance` provably separates the groove from
///   every pocket, rail channel, and magnet disc (whose cavity reservations
///   add further margin).
/// - The tower rule keeps the groove band strictly above suspension tower and
///   retainer tops (`contact`), which reach the wall face.
#[allow(clippy::too_many_arguments)]
pub(super) fn check_seam_groove(
    spec: &ShellOverlapSpec,
    gasket: &SeamGasketSpec,
    parting_z: f64,
    contact_z: f64,
    wall_mm: f64,
    minimum_wall_mm: f64,
    tolerance_mm: f64,
    clearance_mm: f64,
) -> Result<SeamGroovePlan, String> {
    let depth = seam_groove_depth(spec, gasket);
    if depth <= 0.0 {
        return Err(format!(
            "Seam gasket width ({:.2} mm) must exceed the overlap radial clearance ({:.2} mm) so the seal spans the sliding gap and meets the skirt.",
            gasket.width_mm, spec.radial_clearance_mm
        ));
    }
    if depth > wall_mm - minimum_wall_mm - tolerance_mm {
        return Err(format!(
            "Seam gasket groove ({depth:.2} mm deep) breaks the {minimum_wall_mm:.2} mm minimum wall to the interior cavity; narrow the gasket, add radial clearance, or thicken the wall."
        ));
    }
    if depth > minimum_wall_mm + tolerance_mm {
        return Err(format!(
            "Seam gasket groove ({depth:.2} mm deep) can merge suspension pockets into the wall exterior; narrow the gasket or add radial clearance."
        ));
    }
    if gasket.thickness_mm > parting_z - contact_z - clearance_mm {
        return Err(format!(
            "Seam gasket thickness ({:.2} mm) reaches the suspension seats at {contact_z:.2} mm; thin the gasket so the groove band stays above the suspension.",
            gasket.thickness_mm
        ));
    }
    Ok(SeamGroovePlan {
        z: parting_z - gasket.thickness_mm,
        thickness: gasket.thickness_mm,
        groove_depth: depth,
        inner_offset: -depth,
        outer_offset: spec.radial_clearance_mm,
    })
}

/// Resolved overlap planning for the gasket path: validated spec copy, skirt
/// inner offset/Z, and the optional seam-groove plan. Suspension datums
/// (`contact`, `parting`, `compressed`, travel) pass through untouched.
pub(super) struct GasketOverlapPlan {
    pub spec: ShellOverlapSpec,
    pub skirt_inner_offset: f64,
    pub skirt_lower_z: f64,
    pub seam_groove: Option<SeamGroovePlan>,
}

impl GasketOverlapPlan {
    pub(super) fn resolve(
        spec: &ShellOverlapSpec,
        env: &InternalEnvelope,
        settings: &GasketSettings,
    ) -> Result<Self, String> {
        spec.validate()?;
        let seam_groove = spec
            .seam_gasket
            .as_ref()
            .map(|gasket| {
                check_seam_groove(
                    spec,
                    gasket,
                    env.parting,
                    env.contact,
                    env.wall,
                    settings.minimum_wall,
                    settings.tolerance,
                    env.clearance,
                )
            })
            .transpose()?;
        Ok(Self {
            spec: *spec,
            skirt_inner_offset: skirt_inner_offset(spec),
            skirt_lower_z: skirt_lower_z(env.parting, spec.drop_mm),
            seam_groove,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(drop: f64, radial: f64, gasket: Option<SeamGasketSpec>) -> ShellOverlapSpec {
        ShellOverlapSpec {
            drop_mm: drop,
            skirt_thickness_mm: 2.0,
            radial_clearance_mm: radial,
            edge_clearance_mm: 0.5,
            seam_gasket: gasket,
        }
    }

    fn seam(thickness: f64, width: f64) -> SeamGasketSpec {
        SeamGasketSpec {
            thickness_mm: thickness,
            width_mm: width,
        }
    }

    #[test]
    fn skirt_geometry_follows_the_plan_datums() {
        let spec = spec(6.0, 0.25, None);
        assert_eq!(skirt_inner_offset(&spec), 0.25);
        assert_eq!(skirt_lower_z(8.0, 6.0), 2.0);
        // Driver checks engage only once the skirt drops past the head plane.
        assert!(!driver_interacts_with_skirt(2.0, -6.0, 1.0));
        assert!(!driver_interacts_with_skirt(-5.0, -6.0, 1.0));
        assert!(driver_interacts_with_skirt(-5.5, -6.0, 1.0));
    }

    #[test]
    fn seam_groove_rules_accept_a_fitting_seal_and_name_each_violation() {
        // Envelope: parting 8, contact 3, wall 4, min wall 2, tol/clear 0.25.
        let plan = check_seam_groove(
            &spec(6.0, 0.25, None),
            &seam(1.0, 1.5),
            8.0,
            3.0,
            4.0,
            2.0,
            0.25,
            0.25,
        )
        .unwrap();
        assert_eq!(
            plan,
            SeamGroovePlan {
                z: 7.0,
                thickness: 1.0,
                groove_depth: 1.25,
                inner_offset: -1.25,
                outer_offset: 0.25,
            }
        );
        for (gasket, fragment) in [
            (seam(1.0, 0.25), "must exceed the overlap radial clearance"),
            (seam(1.0, 2.25), "breaks the 2.00 mm minimum wall"),
            (seam(5.0, 1.5), "reaches the suspension seats"),
        ] {
            let err = check_seam_groove(
                &spec(6.0, 0.25, None),
                &gasket,
                8.0,
                3.0,
                4.0,
                2.0,
                0.25,
                0.25,
            )
            .unwrap_err();
            assert!(err.contains(fragment), "{err}");
        }
        // Pocket-merge rule binds on thick walls where the wall rule passes:
        // depth 2.5 clears the 3.75 mm wall allowance but exceeds min + tol.
        let err = check_seam_groove(
            &spec(6.0, 0.25, None),
            &seam(1.0, 2.75),
            8.0,
            3.0,
            6.0,
            2.0,
            0.25,
            0.25,
        )
        .unwrap_err();
        assert!(err.contains("merge suspension pockets"), "{err}");
        // Boundary values pass exactly.
        check_seam_groove(
            &spec(6.0, 0.25, None),
            &seam(1.0, 2.0),
            8.0,
            3.0,
            4.0,
            2.0,
            0.25,
            0.25,
        )
        .unwrap();
        check_seam_groove(
            &spec(6.0, 0.25, None),
            &seam(4.75, 1.5),
            8.0,
            3.0,
            4.0,
            2.0,
            0.25,
            0.25,
        )
        .unwrap();
    }

    #[test]
    fn magnetic_closures_keep_provable_rail_and_pocket_margin_to_any_groove() {
        // Rail channels and magnet discs reserve min_wall + groove_inner_offset
        // + grid outboard; the magnetic step dims bound groove_inner_offset
        // below by 1.0 + 0.0 + 0.4 = 1.4 mm, so any pocket-rule-passing groove
        // keeps at least 1.4 + grid - tolerance of separation.
        for (minimum_wall, tolerance, depth) in
            [(2.0, 0.05, 2.05), (1.0, 0.15, 1.15), (0.8, 0.2, 1.0)]
        {
            let margin = minimum_wall + 1.4 + 0.002 - depth;
            assert!(
                margin > tolerance,
                "wall {minimum_wall} tol {tolerance} depth {depth}: margin {margin}"
            );
        }
    }

    #[test]
    fn invalid_overlap_specs_fail_resolution() {
        let envelope = InternalEnvelope {
            compressed: 1.75,
            front: 0.25,
            o_ring_channel_offset: 0.0,
            rail_inner: 0.25,
            groove_inner_offset: 0.0,
            seam: 8.0,
            pad_inner: 1.0,
            contact: 3.0,
            floor_z: -6.0,
            bottom_z: -8.0,
            length: 4.0,
            boss_depth: 0.0,
            top_height: 4.0,
            boss_radius: 2.0,
            closure_radius: 3.5,
            cavity_offset: 6.0,
            outer_offset: 10.0,
            clearance: 0.25,
            carrier_bottom: 5.0,
            carrier_top: 6.5,
            parting: 8.0,
            wall: 4.0,
            travel_down: 0.125,
        };
        let settings = GasketSettings {
            minimum_wall: 2.0,
            support_clearance: Some(0.25),
            tolerance: 0.25,
            support_count: 4,
            auto_count: false,
            hardware: InternalClosureHardware::default_m2(),
        };
        let mut bad = spec(0.0, 0.25, None);
        assert!(GasketOverlapPlan::resolve(&bad, &envelope, &settings).is_err());
        bad = spec(6.0, -0.25, None);
        assert!(GasketOverlapPlan::resolve(&bad, &envelope, &settings).is_err());
        let ok = GasketOverlapPlan::resolve(
            &spec(6.0, 0.25, Some(seam(1.0, 1.5))),
            &envelope,
            &settings,
        )
        .unwrap();
        assert_eq!(ok.skirt_inner_offset, 0.25);
        assert_eq!(ok.skirt_lower_z, 2.0);
        assert_eq!(ok.seam_groove.unwrap().groove_depth, 1.25);
    }
}
