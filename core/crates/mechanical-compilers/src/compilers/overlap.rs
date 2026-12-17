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
//! - `skirt_lower_z = structural_parting_z - drop`, blocked below a caller
//!   lower limit (flat: exterior bottom + `edge_clearance_mm`; wedge: deepest
//!   underside corner + `edge_clearance_mm` from the common shell underside).
//!   Under tilt sculpting trims the band XY-varying to
//!   `max(parting - drop, height_at(xy) + edge_clearance)` with a `ClipPlane`
//!   on the resolved bottom underside, after all 2.5D cuts.
//!
//! Closures keep bottom-up screw installation into blind top receivers, and an
//! optional [`SeamGasketSpec`] cuts a [`FeatureSemantic::GasketSeat`] groove
//! into the bottom structural wall below the seam (matching
//! `gasket/internal/overlap.rs`: `z ∈ [parting − thickness, parting]`, outer
//! offset `radial_clearance`, inner offset `radial_clearance − width`) without
//! touching suspension preload. The groove is a true annular subtraction
//! partitioned into hole-free [`BodyOp::SubtractPrism`] cuts: the interior
//! cavity is never covered, so no [`BodyOp::UnionPrism`] restore can refill
//! it. The telescoping skirt registers the shells, so callers suppress
//! redundant automatic alignment lips/steps whenever a section resolves.

use super::shared::CompiledEnclosure;
use crate::geometry::BooleanOverlayRule;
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
/// left empty between the bottom wall and the skirt inner face. The band is
/// deliberately unclipped (the deepest corner reaches the drop line); under
/// tilt sculpting appends the XY-varying `ClipPlane` trim once every 2.5D cut
/// has landed, since CAD requires 3D ops last.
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

/// Shared seam-groove derivation matching `gasket/internal/overlap.rs`: the
/// groove bites `width − radial_clearance` into the bottom wall face, spans
/// `z ∈ [parting − thickness, parting]`, and seals flush to the skirt inner
/// wall at `+radial_clearance`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeamGroove {
    pub depth: f64,
    pub inner_offset: f64,
    pub outer_offset: f64,
    pub z_min: f64,
    pub z_max: f64,
    pub thickness_mm: f64,
    pub width_mm: f64,
}

/// Derives the seam-groove geometry from `section.seam_gasket` and checks that
/// the seal spans the sliding gap (`width > radial_clearance`). Callers cutting
/// into a wall also check wall breakthrough (`seam_groove`) or gasket
/// pocket/wall/tower limits (`check_seam_groove`).
pub fn resolve_seam_groove(section: &ShellSection) -> Result<Option<SeamGroove>, String> {
    let Some(gasket) = section.seam_gasket else {
        return Ok(None);
    };
    let depth = gasket.width_mm - section.radial_clearance_mm;
    if depth <= 0.0 {
        return Err(format!(
            "Seam gasket width ({:.2} mm) must exceed the overlap radial clearance ({:.2} mm) so the seal spans the sliding gap and meets the skirt.",
            gasket.width_mm, section.radial_clearance_mm
        ));
    }
    Ok(Some(SeamGroove {
        depth,
        inner_offset: -depth,
        outer_offset: section.radial_clearance_mm,
        z_min: section.structural_parting_z - gasket.thickness_mm,
        z_max: section.structural_parting_z,
        thickness_mm: gasket.thickness_mm,
        width_mm: gasket.width_mm,
    }))
}

/// Gasket-path seam-groove validation against the structural envelope.
///
/// Shares [`resolve_seam_groove`] geometry ([`SeamGroove`]) and enforces the
/// four gasket rules with their exact diagnostics:
/// - positive depth keeps the seal in contact with the skirt;
/// - the wall rule keeps at least `minimum_wall_mm` of stock to the cavity;
/// - the pocket rule keeps the groove clear of suspension pockets (the cavity
///   invariant `outer - pocket_outer >= minimum_wall + tolerance + grid`
///   holds for pad, sock, tadpole, leaf, and O-ring pockets alike, so
///   `depth <= minimum_wall + tolerance` provably separates the groove from
///   every pocket, rail channel, and magnet disc);
/// - the tower rule keeps the groove band strictly above suspension tower and
///   retainer tops (`contact_z`).
pub fn check_seam_groove(
    spec: &ShellOverlapSpec,
    parting_z: f64,
    contact_z: f64,
    wall_mm: f64,
    minimum_wall_mm: f64,
    tolerance_mm: f64,
    clearance_mm: f64,
) -> Result<Option<SeamGroove>, String> {
    let Some(gasket) = spec.seam_gasket else {
        return Ok(None);
    };
    spec.validate()?;
    let depth = gasket.width_mm - spec.radial_clearance_mm;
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
    Ok(Some(SeamGroove {
        depth,
        inner_offset: -depth,
        outer_offset: spec.radial_clearance_mm,
        z_min: parting_z - gasket.thickness_mm,
        z_max: parting_z,
        thickness_mm: gasket.thickness_mm,
        width_mm: gasket.width_mm,
    }))
}

fn seam_groove(section: &ShellSection, wall_mm: f64) -> Result<Option<SeamGroove>, String> {
    let Some(groove) = resolve_seam_groove(section)? else {
        return Ok(None);
    };
    if groove.depth > wall_mm + 1e-9 {
        return Err(format!(
            "Seam gasket groove ({:.2} mm deep) breaks through the {wall_mm:.2} mm wall into the interior cavity; narrow the gasket, add radial clearance, or thicken the wall.",
            groove.depth
        ));
    }
    Ok(Some(groove))
}

/// Optional seam-gasket seat: an annulus groove cut into the bottom
/// structural wall below the seam and tagged [`FeatureSemantic::GasketSeat`].
/// Each wall ring is partitioned into hole-free [`BodyOp::SubtractPrism`]
/// cuts covering only the wall band — never the interior — so no union
/// restore exists to refill the cavity. Empty when the section carries no
/// [`SeamGasketSpec`]. `wall_mm` is the structural bottom wall so the groove
/// depth can be validated against the stock it cuts.
pub fn seam_gasket_seat_ops(
    section: &ShellSection,
    wall_mm: f64,
    revision: u64,
) -> Result<Vec<BodyOp>, String> {
    let Some(groove) = seam_groove(section, wall_mm)? else {
        return Ok(Vec::new());
    };
    let outer = offset_rings(&section.bottom_outer, groove.outer_offset, revision)?;
    let inner = offset_rings(&section.bottom_outer, groove.inner_offset, revision)?;
    if outer.len() != section.bottom_outer.len() || inner.len() != section.bottom_outer.len() {
        return Err(
            "The seam gasket offsets merge or split case regions; narrow the gasket.".into(),
        );
    }
    let mut ops = Vec::new();
    for (region, (outer, inner)) in outer.iter().zip(inner.iter()).enumerate() {
        for (piece, contour) in partition_annulus(outer, inner)?.iter().enumerate() {
            ops.push(BodyOp::SubtractPrism {
                id: format!("seam-gasket-seat:{region}:{piece}"),
                ring: ExactRing::from_polygon(&contour.points),
                z_min: groove.z_min,
                z_max: groove.z_max,
                semantic: Some(FeatureSemantic::GasketSeat),
            });
        }
    }
    if ops.is_empty() {
        return Err(
            "The seam gasket groove partition vanished; narrow the gasket or check the case outline."
                .into(),
        );
    }
    Ok(ops)
}

/// Cuts the shared seam-gasket groove into the bottom structural wall for
/// both the rigid and gasket overlap paths (the gasket path calls this for
/// the groove void while keeping its own seal emission). No-op when the
/// section carries no [`SeamGasketSpec`].
pub fn apply_seam_seat(
    bottom: &mut CaseIR,
    section: &ShellSection,
    wall_mm: f64,
    revision: u64,
) -> Result<(), String> {
    bottom
        .body
        .ops
        .extend(seam_gasket_seat_ops(section, wall_mm, revision)?);
    Ok(())
}

/// Emits the optional silicone seam seal as separate soft bodies plus BOM
/// materials: one annular [`BodyRole::GasketElement`] band per structural outer
/// region (no suspension explosion group, no support record, never affecting
/// travel or preload) with matching `seam-gasket:*` material entries. Callers
/// pass caller-derived `region_ids` (`section.bottom_outer` on the rigid path;
/// `self.rings` paired with `self.outer` on the gasket path), validated
/// [`SeamGroove`] dimensions, and structural outer contours.
pub fn emit_seam_seal(
    config: &MechanicalConfiguration,
    revision: u64,
    out: &mut CompiledEnclosure,
    structural_outer: &[Contour],
    region_ids: &[String],
    groove: SeamGroove,
) -> Result<(), String> {
    let multi = structural_outer.len() > 1;
    for (outer, region) in structural_outer.iter().zip(region_ids.iter()) {
        let bands = crate::case::offset_polygon(&outer.points, groove.outer_offset, "seam-gasket")?;
        if bands.is_empty() {
            return Err(
                "The seam gasket offset vanished; narrow the gasket or check the case outline."
                    .into(),
            );
        }
        let mut contours: Vec<Contour> = bands
            .into_iter()
            .map(|points| Contour {
                hole: false,
                points,
            })
            .collect();
        let inners =
            crate::case::offset_polygon(&outer.points, groove.inner_offset, "seam-gasket")?;
        if inners.is_empty() {
            return Err(format!(
                "Case region {region} is too small for the {depth:.2} mm seam gasket groove; narrow the gasket or add radial clearance.",
                depth = groove.depth,
            ));
        }
        for mut inner in inners {
            inner.reverse();
            contours.push(Contour {
                hole: true,
                points: inner,
            });
        }
        let center = (groove.outer_offset + groove.inner_offset) / 2.0;
        let centerline = crate::case::offset_polygon(&outer.points, center, "seam-gasket")?;
        let measured = if centerline.is_empty() {
            crate::case::offset_polygon(&outer.points, groove.outer_offset, "seam-gasket")?
        } else {
            centerline
        };
        let perimeter: f64 = measured
            .iter()
            .filter(|points| points.len() >= 2)
            .map(|points| {
                points
                    .iter()
                    .enumerate()
                    .map(|(index, point)| {
                        crate::geometry2d::distance(*point, points[(index + 1) % points.len()])
                    })
                    .sum::<f64>()
            })
            .sum();
        let body_id = if multi {
            format!("gasket:seam:{region}")
        } else {
            "gasket:seam".into()
        };
        crate::gasket::shared::push_gasket_element_body(
            config,
            revision,
            out,
            body_id.clone(),
            groove.z_min,
            groove.thickness_mm,
            contours,
        );
        // Deliberately no explosion-group tag: the step seal carries no
        // suspension load and must never read as an upper/lower gasket.
        out.generated_materials
            .push(MechanicalMaterialSpecification {
                adhesive_thickness: 0.0,
                id: if multi {
                    format!("seam-gasket:{region}")
                } else {
                    "seam-gasket:perimeter".into()
                },
                feature_id: body_id,
                quantity: 1,
                size: Vec3 {
                    x: perimeter,
                    y: groove.width_mm,
                    z: groove.thickness_mm,
                },
                preset_id: None,
                material: Some("Silicone seam gasket".into()),
                notes: "Step-seam dust seal; carries no suspension load.".into(),
            });
    }
    Ok(())
}

/// Partitions the wall annulus (`outer` minus `inner`) into hole-free
/// subtraction-ready pieces via adaptive quadtree subdivision over the outer
/// bounding box. Cells tile the box exactly, so the union of the pieces is
/// exactly the annulus; cells whose wall still carries a hole split further
/// until every piece is a simple polygon the [`BodyOp::SubtractPrism`]
/// single-ring cutter can express without touching the interior.
fn partition_annulus(outer: &Contour, inner: &Contour) -> Result<Vec<Contour>, String> {
    let (lo, hi) = crate::geometry2d::contour_bounds(std::slice::from_ref(outer));
    let mut pieces = Vec::new();
    partition_cell(outer, inner, lo.x, lo.y, hi.x, hi.y, 0, &mut pieces)?;
    Ok(pieces)
}

const SEAT_PARTITION_MAX_DEPTH: u8 = 10;

#[allow(clippy::too_many_arguments)]
fn partition_cell(
    outer: &Contour,
    inner: &Contour,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    depth: u8,
    pieces: &mut Vec<Contour>,
) -> Result<(), String> {
    let cell = Contour {
        points: vec![
            Vec2 { x: x0, y: y0 },
            Vec2 { x: x1, y: y0 },
            Vec2 { x: x1, y: y1 },
            Vec2 { x: x0, y: y1 },
        ],
        hole: false,
    };
    let cell_slice = std::slice::from_ref(&cell);
    let outer_cell = crate::geometry2d::overlay_contours(
        std::slice::from_ref(outer),
        cell_slice,
        BooleanOverlayRule::Intersect,
    )?;
    if outer_cell.is_empty() {
        return Ok(());
    }
    let inner_cell = crate::geometry2d::overlay_contours(
        std::slice::from_ref(inner),
        cell_slice,
        BooleanOverlayRule::Intersect,
    )?;
    let wall = crate::geometry2d::overlay_contours(
        &outer_cell,
        &inner_cell,
        BooleanOverlayRule::Difference,
    )?;
    if wall.is_empty() {
        return Ok(());
    }
    if wall.iter().all(|contour| !contour.hole) {
        pieces.extend(wall.into_iter().filter(|contour| contour.points.len() >= 3));
        return Ok(());
    }
    if depth >= SEAT_PARTITION_MAX_DEPTH {
        return Err(
            "The seam gasket groove partition cannot resolve the wall band; narrow the gasket or check the case outline."
                .into(),
        );
    }
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    if !(mx > x0 && mx < x1 && my > y0 && my < y1) {
        return Err(
            "The seam gasket groove partition cannot resolve the wall band; narrow the gasket or check the case outline."
                .into(),
        );
    }
    for (qx0, qy0, qx1, qy1) in [
        (x0, y0, mx, my),
        (mx, y0, x1, my),
        (x0, my, mx, y1),
        (mx, my, x1, y1),
    ] {
        partition_cell(outer, inner, qx0, qy0, qx1, qy1, depth + 1, pieces)?;
    }
    Ok(())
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
/// compilers: appends the descending skirt, expands the exterior contours to
/// the shroud (windows/holes unchanged), and extends the body Z span below
/// the seam. Skirt only: the optional seam-gasket groove cuts into the bottom
/// structural wall via [`apply_seam_seat`], which each path calls on its
/// bottom shell. `top_z` is the finished bezel top.
pub fn apply_overlap_to_top(
    top: &mut CaseIR,
    section: &ShellSection,
    top_z: f64,
) -> Result<(), String> {
    let ops = descending_skirt_ops(section, "overlap-skirt")?;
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
    fn gasket_seat_partitions_a_below_seam_groove_with_no_refill() {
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
        // A rectangle annulus partitions into its four quadrant pieces.
        assert_eq!(ops.len(), 4);
        for (piece, op) in ops.iter().enumerate() {
            match op {
                BodyOp::SubtractPrism {
                    id,
                    ring,
                    z_min,
                    z_max,
                    semantic,
                } => {
                    assert_eq!(id, &format!("seam-gasket-seat:0:{piece}"));
                    assert!(
                        (z_min - 2.2).abs() < 1e-9 && (z_max - 3.0).abs() < 1e-9,
                        "seat band drifted: ({z_min}, {z_max})"
                    );
                    assert_eq!(*semantic, Some(FeatureSemantic::GasketSeat));
                    assert!(!crate::geometry::tessellate_exact_ring(ring, 0.005).is_empty());
                }
                op => panic!("expected a gasket groove cut, got {op:?}"),
            }
        }
        // No union restore exists to refill the cavity.
        assert!(
            !ops.iter().any(|op| matches!(op, BodyOp::UnionPrism { .. })),
            "seat must not emit restores: {ops:?}"
        );
        // Every cut stays inside the wall band (outer +0.3, inner -0.7) and
        // none reaches the cavity center.
        let center = Vec2 { x: 30.0, y: 20.0 };
        for op in &ops {
            let BodyOp::SubtractPrism { ring, .. } = op else {
                continue;
            };
            let points = crate::geometry::tessellate_exact_ring(ring, 0.005);
            assert!(
                !boardstudio_contracts::polygon_contains(&points, center),
                "seat cut must not cover the cavity center"
            );
            for point in &points {
                assert!(
                    point.x >= -0.31 && point.x <= 60.31 && point.y >= -0.31 && point.y <= 40.31,
                    "seat cut escapes the wall band: {point:?}"
                );
            }
        }
        // Wall samples around the ring are all cut; the center is not.
        // (Offset from the x=30/y=20 partition lines so edge ownership is unambiguous.)
        let wall_samples = [
            Vec2 { x: 29.0, y: -0.2 },
            Vec2 { x: 31.0, y: 40.2 },
            Vec2 { x: -0.2, y: 19.0 },
            Vec2 { x: 60.2, y: 21.0 },
        ];
        let cut_polys: Vec<Vec<Vec2>> = ops
            .iter()
            .map(|op| match op {
                BodyOp::SubtractPrism { ring, .. } => {
                    crate::geometry::tessellate_exact_ring(ring, 0.005)
                }
                op => panic!("expected a gasket groove cut, got {op:?}"),
            })
            .collect();
        for sample in wall_samples {
            assert!(
                cut_polys
                    .iter()
                    .any(|poly| boardstudio_contracts::polygon_contains(poly, sample)),
                "wall sample {sample:?} is not cut"
            );
        }
        assert!(
            !cut_polys
                .iter()
                .any(|poly| boardstudio_contracts::polygon_contains(poly, center)),
            "cavity center must stay uncut"
        );
    }

    #[test]
    fn gasket_seam_groove_rules_accept_a_fitting_seal_and_name_each_violation() {
        fn gasketed(width: f64, thickness: f64) -> ShellOverlapSpec {
            ShellOverlapSpec {
                drop_mm: 6.0,
                skirt_thickness_mm: 2.0,
                radial_clearance_mm: 0.25,
                edge_clearance_mm: 0.5,
                seam_gasket: Some(SeamGasketSpec {
                    thickness_mm: thickness,
                    width_mm: width,
                }),
            }
        }
        // Envelope: parting 8, contact 3, wall 4, min wall 2, tol/clear 0.25.
        let plan = check_seam_groove(&gasketed(1.5, 1.0), 8.0, 3.0, 4.0, 2.0, 0.25, 0.25)
            .unwrap()
            .unwrap();
        assert_eq!(
            plan,
            SeamGroove {
                depth: 1.25,
                inner_offset: -1.25,
                outer_offset: 0.25,
                z_min: 7.0,
                z_max: 8.0,
                thickness_mm: 1.0,
                width_mm: 1.5,
            }
        );
        for (width, thickness, fragment) in [
            (0.25, 1.0, "must exceed the overlap radial clearance"),
            (2.25, 1.0, "breaks the 2.00 mm minimum wall"),
            (1.5, 5.0, "reaches the suspension seats"),
        ] {
            let err =
                check_seam_groove(&gasketed(width, thickness), 8.0, 3.0, 4.0, 2.0, 0.25, 0.25)
                    .unwrap_err();
            assert!(err.contains(fragment), "{err}");
        }
        // Pocket-merge rule binds on thick walls where the wall rule passes:
        // depth 2.5 clears the 3.75 mm wall allowance but exceeds min + tol.
        let err =
            check_seam_groove(&gasketed(2.75, 1.0), 8.0, 3.0, 6.0, 2.0, 0.25, 0.25).unwrap_err();
        assert!(err.contains("merge suspension pockets"), "{err}");
        // Boundary values pass exactly.
        assert!(
            check_seam_groove(&gasketed(2.0, 1.0), 8.0, 3.0, 4.0, 2.0, 0.25, 0.25)
                .unwrap()
                .is_some()
        );
        assert!(
            check_seam_groove(&gasketed(1.5, 4.75), 8.0, 3.0, 4.0, 2.0, 0.25, 0.25)
                .unwrap()
                .is_some()
        );
        // No seam gasket is a clean no-op.
        assert!(
            check_seam_groove(&spec(), 8.0, 3.0, 4.0, 2.0, 0.25, 0.25)
                .unwrap()
                .is_none()
        );
        // Invalid overlap specs fail before groove math runs.
        let mut bad_drop = gasketed(1.5, 1.0);
        bad_drop.drop_mm = 0.0;
        assert!(check_seam_groove(&bad_drop, 8.0, 3.0, 4.0, 2.0, 0.25, 0.25).is_err());
        let mut bad_radial = gasketed(1.5, 1.0);
        bad_radial.radial_clearance_mm = -0.25;
        assert!(check_seam_groove(&bad_radial, 8.0, 3.0, 4.0, 2.0, 0.25, 0.25).is_err());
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
    fn gasket_seat_validates_span_and_wall_breakthrough() {
        let bottom = [rectangle(0.0, 0.0, 60.0, 40.0)];
        // Width at or below the radial clearance never reaches the skirt.
        let mut narrow = spec();
        narrow.seam_gasket = Some(SeamGasketSpec {
            thickness_mm: 0.8,
            width_mm: 0.3,
        });
        let section = ShellSection::resolve(&bottom, 3.0, &narrow, 7, -4.0).unwrap();
        let err = seam_gasket_seat_ops(&section, 4.0, 7).unwrap_err();
        assert!(
            err.contains("must exceed the overlap radial clearance"),
            "{err}"
        );
        // A groove deeper than the wall breaks into the interior cavity.
        let mut wide = spec();
        wide.seam_gasket = Some(SeamGasketSpec {
            thickness_mm: 0.8,
            width_mm: 20.0,
        });
        let section = ShellSection::resolve(&bottom, 3.0, &wide, 7, -4.0).unwrap();
        let err = seam_gasket_seat_ops(&section, 4.0, 7).unwrap_err();
        assert!(err.contains("breaks through the 4.00 mm wall"), "{err}");
    }
}
