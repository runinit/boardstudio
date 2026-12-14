//! Shared overlapping/telescoping two-piece shell section (Wave 2 Lane C).
//!
//! Both the rigid two-piece path ([`two_piece`](super::two_piece), covering
//! `TwoPiece`, `TopMount`, `BottomMount`, and `IntegratedPlate`) and the gasket
//! path (Lane D, `Gasket { two_piece: Some(..) }`) resolve one [`ShellSection`]
//! from the structural bottom perimeter:
//!
//! - `bottom_outer` is the structural perimeter required by the interior
//!   cavity, closure bosses, and suspension ledges, preserved unchanged so
//!   interior fit and gasket geometry never shrink;
//! - `skirt_inner = offset(bottom_outer, radial_clearance)` leaves the required
//!   sliding relief gap empty by construction;
//! - `skirt_outer = offset(skirt_inner, skirt_thickness)` is the expanded
//!   exterior shroud carrying real top-owned stock below the seam;
//! - `skirt_lower_z = structural_parting_z - drop`, clipped to a caller
//!   lower limit (flat: exterior bottom + `edge_clearance_mm`; wedge: deepest
//!   underside corner + `edge_clearance_mm`, with XY-varying clipping owned by
//!   Lane E sculpting).
//!
//! Closures keep bottom-up screw installation into blind top receivers, and an
//! optional [`SeamGasketSpec`] cuts a [`FeatureSemantic::GasketSeat`] groove
//! into the bezel stock above the seam without touching suspension preload.
//! The telescoping skirt registers the shells, so callers suppress redundant
//! automatic alignment lips/steps whenever a section resolves.

use crate::mechanical::types::expanded_outline;
use crate::model::*;

/// Resolved overlapping shell cross-section shared by the rigid two-piece and
/// gasket compilers.
#[derive(Clone, Debug, PartialEq)]
pub struct ShellSection {
    /// Structural bottom perimeter (interior authority; never shrunk).
    pub bottom_outer: Vec<Contour>,
    /// Skirt inner face: `offset(bottom_outer, radial_clearance)`.
    pub skirt_inner: Vec<Contour>,
    /// Skirt outer face (expanded exterior shroud).
    pub skirt_outer: Vec<Contour>,
    /// Structural parting line the skirt drops below.
    pub structural_parting_z: f64,
    /// Skirt lower edge (`structural_parting_z - drop_mm`, clipped).
    pub skirt_lower_z: f64,
    pub drop_mm: f64,
    pub radial_clearance_mm: f64,
    pub skirt_thickness_mm: f64,
    pub seam_gasket: Option<SeamGasketSpec>,
}

impl ShellSection {
    /// Resolves the shared section from the structural bottom perimeter.
    ///
    /// `lower_limit_z` is the lowest Z the skirt may reach (see
    /// [`skirt_lower_limit_z`]); drops driving the skirt below it fail with
    /// the maximum admissible drop so callers can clamp sliders exactly.
    pub fn resolve(
        bottom_outer: &[Contour],
        structural_parting_z: f64,
        spec: &ShellOverlapSpec,
        revision: u64,
        lower_limit_z: f64,
    ) -> Result<Self, String> {
        spec.validate()?;
        if !structural_parting_z.is_finite() || !lower_limit_z.is_finite() {
            return Err("The overlap parting line and skirt lower limit must be finite.".into());
        }
        if bottom_outer.is_empty() {
            return Err("The overlap section needs a non-empty structural perimeter.".into());
        }
        let skirt_lower_z = structural_parting_z - spec.drop_mm;
        if skirt_lower_z < lower_limit_z - 1e-9 {
            return Err(format!(
                "Overlap drop {:.2} mm drives the skirt to {skirt_lower_z:.2} mm, below the {:.2} mm lower limit; reduce drop_mm to {:.2} mm or less.",
                spec.drop_mm,
                lower_limit_z,
                (structural_parting_z - lower_limit_z).max(0.0),
            ));
        }
        let skirt_inner = expanded_outline(bottom_outer, spec.radial_clearance_mm, revision)?;
        let skirt_outer = expanded_outline(&skirt_inner, spec.skirt_thickness_mm, revision)?;
        if skirt_inner.len() != bottom_outer.len() || skirt_outer.len() != bottom_outer.len() {
            return Err(
                "The overlap skirt offsets merge or split case regions; adjust radial clearance or skirt thickness."
                    .into(),
            );
        }
        Ok(Self {
            bottom_outer: bottom_outer.to_vec(),
            skirt_inner,
            skirt_outer,
            structural_parting_z,
            skirt_lower_z,
            drop_mm: spec.drop_mm,
            radial_clearance_mm: spec.radial_clearance_mm,
            skirt_thickness_mm: spec.skirt_thickness_mm,
            seam_gasket: spec.seam_gasket,
        })
    }

    /// Z band of real top-owned stock below the seam.
    pub fn skirt_band_z(&self) -> (f64, f64) {
        (self.skirt_lower_z, self.structural_parting_z)
    }

    /// Exterior expansion over the structural perimeter
    /// (`radial_clearance + skirt_thickness`).
    pub fn exterior_expansion_mm(&self) -> f64 {
        self.radial_clearance_mm + self.skirt_thickness_mm
    }
}

/// Lowest Z an overlapping skirt may reach: the bottom exterior (`bottom_z` on
/// flat floors, the deepest wedge corner under tilt) plus `edge_clearance_mm`.
pub fn skirt_lower_limit_z(bottom_exterior_z: f64, edge_clearance_mm: f64) -> f64 {
    bottom_exterior_z + edge_clearance_mm.max(0.0)
}

/// Descending exterior skirt stock: one `{id_prefix}:{i}` ring extrusion per
/// structural contour over `[skirt_lower_z, parting]`, with the sliding gap
/// left empty between the bottom wall and the skirt inner face.
pub fn descending_skirt_ops(
    section: &ShellSection,
    id_prefix: &str,
) -> Result<Vec<BodyOp>, String> {
    let (z_min, z_max) = section.skirt_band_z();
    if z_max <= z_min {
        return Ok(Vec::new());
    }
    if section.skirt_outer.len() != section.skirt_inner.len() {
        return Err("The overlap skirt outer and inner rings no longer pair up.".into());
    }
    Ok(section
        .skirt_outer
        .iter()
        .zip(section.skirt_inner.iter())
        .enumerate()
        .map(|(index, (outer, inner))| BodyOp::Extrude {
            id: format!("{id_prefix}:{index}"),
            outer: ExactRing::from_polygon(&outer.points),
            holes: vec![ExactRing::from_polygon(&inner.points)],
            z_min,
            z_max,
            semantic: None,
        })
        .collect())
}

/// Optional seam-gasket seat: an annulus groove centered on the sliding gap,
/// cut upward into the bezel stock above the seam and tagged
/// [`FeatureSemantic::GasketSeat`]. A subtract/union op pair expresses the
/// annulus (outer disc removed, inner disc restored); empty when the section
/// carries no [`SeamGasketSpec`]. `wall_mm` is the structural bottom wall so
/// the groove width can be validated against the bezel stock it cuts.
pub fn seam_gasket_seat_ops(
    section: &ShellSection,
    wall_mm: f64,
    revision: u64,
) -> Result<Vec<BodyOp>, String> {
    let Some(gasket) = section.seam_gasket else {
        return Ok(Vec::new());
    };
    let center = section.radial_clearance_mm / 2.0;
    let half = gasket.width_mm / 2.0;
    let inner_offset = center - half;
    let outer_offset = center + half;
    if outer_offset > section.exterior_expansion_mm() + 1e-9 {
        return Err(format!(
            "Seam gasket width {:.2} mm reaches past the skirt outer face; narrow it to {:.2} mm or thicken the skirt.",
            gasket.width_mm,
            section.exterior_expansion_mm() * 2.0,
        ));
    }
    if inner_offset < -wall_mm - 1e-9 {
        return Err(format!(
            "Seam gasket width {:.2} mm reaches past the {:.2} mm wall into the bezel window; narrow the gasket.",
            gasket.width_mm, wall_mm,
        ));
    }
    let inner = offset_rings(&section.bottom_outer, inner_offset, revision)?;
    let outer = offset_rings(&section.bottom_outer, outer_offset, revision)?;
    if inner.len() != section.bottom_outer.len() || outer.len() != section.bottom_outer.len() {
        return Err(
            "The seam gasket offsets merge or split case regions; narrow the gasket.".into(),
        );
    }
    let z_min = section.structural_parting_z;
    let z_max = z_min + gasket.thickness_mm;
    let mut ops = Vec::with_capacity(2 * outer.len());
    for (index, (outer, inner)) in outer.iter().zip(inner.iter()).enumerate() {
        ops.push(BodyOp::SubtractPrism {
            id: format!("seam-gasket-seat:{index}"),
            ring: ExactRing::from_polygon(&outer.points),
            z_min,
            z_max,
            semantic: Some(FeatureSemantic::GasketSeat),
        });
        // Ops apply in order: the restore runs after the groove cut, so only
        // the annulus between the discs stays removed.
        ops.push(BodyOp::UnionPrism {
            id: format!("seam-gasket-seat-restore:{index}"),
            ring: ExactRing::from_polygon(&inner.points),
            z_min,
            z_max,
            allow_exterior: false,
            semantic: None,
        });
    }
    Ok(ops)
}

/// Offsets each ring outward (`expanded_outline`) or inward (per-ring erosion,
/// which `expanded_outline` rejects); holes keep their flags.
fn offset_rings(contours: &[Contour], amount: f64, revision: u64) -> Result<Vec<Contour>, String> {
    if amount >= 0.0 {
        return expanded_outline(contours, amount, revision);
    }
    let mut offset = Vec::new();
    for ring in contours {
        offset.extend(
            crate::case::offset_polygon(&ring.points, amount, "seam-gasket-seat")?
                .into_iter()
                .map(|points| Contour {
                    points,
                    hole: ring.hole,
                }),
        );
    }
    if offset.is_empty() {
        return Err("The seam gasket inset leaves no ring.".into());
    }
    Ok(offset)
}

/// Common overlapping top-case finish shared by the rigid two-piece and gasket
/// compilers: appends the descending skirt plus the optional gasket seat,
/// expands the exterior contours to the shroud (windows/holes unchanged), and
/// extends the body Z span below the seam. `wall_mm` is the structural bottom
/// wall; `top_z` the finished bezel top.
pub fn apply_overlap_to_top(
    top: &mut CaseIR,
    section: &ShellSection,
    wall_mm: f64,
    top_z: f64,
    revision: u64,
) -> Result<(), String> {
    let mut ops = descending_skirt_ops(section, "overlap-skirt")?;
    ops.extend(seam_gasket_seat_ops(section, wall_mm, revision)?);
    top.body.ops.extend(ops);
    let mut contours = section.skirt_outer.clone();
    contours.extend(top.contours.iter().filter(|ring| ring.hole).cloned());
    top.contours = contours;
    top.body.z = Some(section.skirt_lower_z);
    top.body.thickness = top_z - section.skirt_lower_z;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::rectangle;

    fn spec() -> ShellOverlapSpec {
        ShellOverlapSpec {
            drop_mm: 4.0,
            skirt_thickness_mm: 2.0,
            radial_clearance_mm: 0.3,
            edge_clearance_mm: 0.5,
            seam_gasket: None,
        }
    }

    fn close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-6,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn section_expands_the_exterior_and_drops_below_the_seam() {
        let bottom = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let section = ShellSection::resolve(&bottom, 3.0, &spec(), 7, -4.0).unwrap();
        assert_eq!(section.bottom_outer, bottom);
        assert_eq!(section.skirt_lower_z, -1.0);
        assert_eq!(section.skirt_band_z(), (-1.0, 3.0));
        assert_eq!(section.exterior_expansion_mm(), 2.3);
        let (inner_lo, inner_hi) = crate::geometry2d::contour_bounds(&section.skirt_inner);
        close(inner_lo.x, -0.3);
        close(inner_lo.y, -0.3);
        close(inner_hi.x, 60.3);
        close(inner_hi.y, 40.3);
        let (outer_lo, outer_hi) = crate::geometry2d::contour_bounds(&section.skirt_outer);
        close(outer_lo.x, -2.3);
        close(outer_lo.y, -2.3);
        close(outer_hi.x, 62.3);
        close(outer_hi.y, 42.3);
    }

    #[test]
    fn drop_below_the_limit_fails_with_the_maximum_drop() {
        let bottom = [rectangle(0.0, 0.0, 60.0, 40.0)];
        // Skirt to exactly the limit is near-full coverage and still valid.
        let edge = ShellSection::resolve(&bottom, 3.0, &spec(), 7, -1.0).unwrap();
        assert_eq!(edge.skirt_lower_z, -1.0);
        let err = ShellSection::resolve(&bottom, 3.0, &spec(), 7, -0.9).unwrap_err();
        assert!(err.contains("reduce drop_mm to 3.90 mm or less"), "{err}");
        assert_eq!(skirt_lower_limit_z(-4.6, 0.5), -4.1);
        assert_eq!(skirt_lower_limit_z(-4.6, -1.0), -4.6);
    }

    #[test]
    fn invalid_specs_and_empty_perimeters_are_rejected() {
        let bottom = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let mut zero_drop = spec();
        zero_drop.drop_mm = 0.0;
        let mut thin_skirt = spec();
        thin_skirt.skirt_thickness_mm = -1.0;
        let mut nan_clearance = spec();
        nan_clearance.radial_clearance_mm = f64::NAN;
        for bad in [zero_drop, thin_skirt, nan_clearance] {
            assert!(ShellSection::resolve(&bottom, 3.0, &bad, 7, -4.0).is_err());
        }
        assert!(ShellSection::resolve(&[], 3.0, &spec(), 7, -4.0).is_err());
        assert!(ShellSection::resolve(&bottom, f64::NAN, &spec(), 7, -4.0).is_err());
    }

    #[test]
    fn skirt_ops_form_one_ring_band_per_contour() {
        let bottom = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let section = ShellSection::resolve(&bottom, 3.0, &spec(), 7, -4.0).unwrap();
        let ops = descending_skirt_ops(&section, "overlap-skirt").unwrap();
        assert_eq!(ops.len(), 1);
        match &ops[0] {
            BodyOp::Extrude {
                id,
                holes,
                z_min,
                z_max,
                ..
            } => {
                assert_eq!(id, "overlap-skirt:0");
                assert_eq!((*z_min, *z_max), (-1.0, 3.0));
                assert_eq!(holes.len(), 1);
            }
            op => panic!("expected a ring extrusion, got {op:?}"),
        }
    }

    #[test]
    fn gasket_seat_cuts_an_annulus_groove_above_the_seam() {
        let bottom = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let section = ShellSection::resolve(&bottom, 3.0, &spec(), 7, -4.0).unwrap();
        assert!(seam_gasket_seat_ops(&section, 4.0, 7).unwrap().is_empty());
        let mut gasketed = spec();
        gasketed.seam_gasket = Some(SeamGasketSpec {
            thickness_mm: 0.8,
            width_mm: 1.0,
        });
        let section = ShellSection::resolve(&bottom, 3.0, &gasketed, 7, -4.0).unwrap();
        let ops = seam_gasket_seat_ops(&section, 4.0, 7).unwrap();
        assert_eq!(ops.len(), 2);
        match &ops[0] {
            BodyOp::SubtractPrism {
                id,
                z_min,
                z_max,
                semantic,
                ..
            } => {
                assert_eq!(id, "seam-gasket-seat:0");
                assert_eq!((*z_min, *z_max), (3.0, 3.8));
                assert_eq!(*semantic, Some(FeatureSemantic::GasketSeat));
            }
            op => panic!("expected a gasket groove, got {op:?}"),
        }
        match &ops[1] {
            BodyOp::UnionPrism {
                id, z_min, z_max, ..
            } => {
                assert_eq!(id, "seam-gasket-seat-restore:0");
                assert_eq!((*z_min, *z_max), (3.0, 3.8));
            }
            op => panic!("expected the groove restore, got {op:?}"),
        }
        // A gasket wider than the wall plus the shroud cannot seat.
        let mut wide = spec();
        wide.seam_gasket = Some(SeamGasketSpec {
            thickness_mm: 0.8,
            width_mm: 20.0,
        });
        let section = ShellSection::resolve(&bottom, 3.0, &wide, 7, -4.0).unwrap();
        assert!(seam_gasket_seat_ops(&section, 4.0, 7).is_err());
    }
}
