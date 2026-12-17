//! Independent prepared-stock USB passage validation (Wave 4, Workstream B3).
//!
//! [`verify_prepared_corridor_clear`] proves zero remaining stock inside a swept
//! cable corridor using only finished [`BodyOp`] solids — never cut metadata
//! (`FeatureSemantic`, op `id` prefixes, or `BodyDetails` openings). Each fixed
//! shell (bottom, top, mid layers, side panels, port inserts, seam seals,
//! weights, spacers, badges) contributes its extruded/unioned stock minus its
//! subtracted prisms/cylinders/cones/rabbets, intersected per Z band with the
//! corridor XY. Any surviving material blocks with its body, Z band, and area.
//!
//! Moving bodies (`Plate`, `Foam`) ride the same gasket travel as a
//! board-mounted corridor, so their relative clearance is travel-invariant and
//! [`verify_prepared_corridor_clear`] excludes them; the swept corridor already
//! unions both travel extremes against every fixed shell. Fixed case-mounted
//! corridors (daughterboard bays) carry zero travel but `Plate`/`Foam` still move
//! relative to them, so [`verify_prepared_fixed_corridor_clear`] checks moving
//! stock against the corridor expanded by the inverse motion (up + tolerance
//! below, down + tolerance above) while fixed shells still verify exact — no
//! double-counted board travel, no enlarged fixed-shell apertures.
//!
//! `ClipPlane` trims (tilted overlapping skirts) apply as retained half-spaces;
//! `CrossBore`, `SubtractSlopedPocket`, and `PerimeterChamfer` are conservatively
//! ignored (treated as stock), so exotic sculpting can only false-positive,
//! never false-negative.

use crate::case::band_sweep;
use crate::geometry2d::{FloatPath, OutlineClipper, polygon_path};
use crate::model::*;
use std::borrow::Cow;

const AREA_EPSILON_MM2: f64 = 1e-6;

/// Fixed stock blocking a swept corridor in one prepared body.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedStockBlock {
    pub body_id: String,
    pub z_lo: f64,
    pub z_hi: f64,
    pub area_mm2: f64,
}

impl std::fmt::Display for PreparedStockBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Body '{}' leaves {:.3} mm² of stock at {:.2}..{:.2} mm inside the cable corridor.",
            self.body_id, self.area_mm2, self.z_lo, self.z_hi,
        )
    }
}

/// Whether `role` rides gasket travel relative to a fixed case mount.
///
/// `Plate` and `Foam` move with a board-mounted corridor (same gasket travel),
/// so their relative clearance never changes across extremes; against a fixed
/// daughterboard corridor they sweep the full travel envelope instead.
fn is_moving_stock(role: BodyRole) -> bool {
    matches!(role, BodyRole::Plate | BodyRole::Foam)
}

/// Whether `role` is fixed shell stock a swept corridor must clear.
///
/// Everything except moving `Plate`/`Foam` is fixed and must clear the swept
/// union (moving corridors) or the exact corridor (fixed corridors).
fn is_fixed_stock(role: BodyRole) -> bool {
    !is_moving_stock(role)
}

/// Material XY of `body` inside one Z band, ignoring all cut metadata.
///
/// Only op geometry (`ring`, `at`/`radius`, `z_min`/`z_max`, `inset`) feeds the
/// fold; `semantic` and `id` never do, so a decoy tag or a missing tag cannot
/// change the answer. Sections lower every Z-bounded op once per body and the
/// [`band_sweep::BandFolder`] resumes each band from its longest common
/// prefix, so tessellation and shared overlays run once, not once per band.
fn band_material(
    folder: &mut band_sweep::BandFolder<'_>,
    body: &CaseBody,
    band: band_sweep::ZRange,
    clipper: &mut OutlineClipper,
) -> Vec<FloatPath> {
    let Some(mut material) = folder.next_material(clipper, |_, _| true) else {
        return Vec::new();
    };
    if material.is_empty() {
        return material;
    }
    // Tilted overlapping skirts trim via `ClipPlane` after all 2.5D cuts; apply
    // each retained half-space so trimmed air never reports as stock.
    for op in &body.ops {
        if material.is_empty() {
            break;
        }
        if let BodyOp::ClipPlane { origin, normal, .. } = op {
            material = band_sweep::keep_half_plane(material, band, *origin, *normal);
        }
    }
    material
}

fn shapes_area(shapes: &[FloatPath]) -> f64 {
    // Overlay rings omit the closing vertex and wind holes opposite the exterior.
    shapes
        .iter()
        .map(|ring| boardstudio_contracts::path_signed_area(ring))
        .sum::<f64>()
        .abs()
}

#[test]
fn obstruction_area_closes_offset_rings_and_subtracts_holes() {
    let outer = vec![[30., 20.], [34., 20.], [34., 23.], [30., 23.]];
    let hole = vec![[31., 21.], [31., 22.], [33., 22.], [33., 21.]];
    assert_eq!(shapes_area(&[outer, hole]), 10.0);
}

/// Verifies zero remaining stock inside `corridor` across every fixed prepared body.
///
/// `corridor` is the swept plug opening for a board-mounted (moving) port: it
/// already unions both gasket travel extremes, and `Plate`/`Foam` ride the same
/// travel, so their relative clearance is travel-invariant and they are
/// excluded. Only op geometry feeds the check; a body with no Z overlap, or
/// whose XY stock fully clears the corridor in every band, passes. Free air
/// above an open-top notch, below an open bottom, or in gaps between bodies
/// needs no cut.
pub fn verify_prepared_corridor_clear(
    prepared: &PreparedCaseAssemblyIR,
    corridor: &CaseOpening,
) -> Result<(), PreparedStockBlock> {
    verify_corridor_against_roles(prepared, corridor, (0.0, 0.0, 0.0), false)
}

/// Verifies a fixed case-mounted (daughterboard) corridor: fixed shells must
/// clear the exact corridor, while moving `Plate`/`Foam` stock is checked
/// against the corridor expanded by `travel` (`(down, up, tolerance)` from
/// `effective_gasket_travel`) — up + tolerance below, down + tolerance above.
/// The expansion covers the full relative sweep, so an intrusion present only
/// at a travel extreme still blocks. Board travel is applied exactly once (here,
/// for moving stock only); fixed-shell apertures stay exact.
pub fn verify_prepared_fixed_corridor_clear(
    prepared: &PreparedCaseAssemblyIR,
    corridor: &CaseOpening,
    travel: (f64, f64, f64),
) -> Result<(), PreparedStockBlock> {
    verify_corridor_against_roles(prepared, corridor, travel, true)
}

fn verify_corridor_against_roles(
    prepared: &PreparedCaseAssemblyIR,
    corridor: &CaseOpening,
    travel: (f64, f64, f64),
    include_moving: bool,
) -> Result<(), PreparedStockBlock> {
    if !corridor.z.is_finite() || !corridor.height.is_finite() || corridor.height <= 0.0 {
        return Err(PreparedStockBlock {
            body_id: String::new(),
            z_lo: corridor.z,
            z_hi: corridor.z + corridor.height.max(0.0),
            area_mm2: 0.0,
        });
    }
    if corridor.points.len() < 3 {
        return Err(PreparedStockBlock {
            body_id: String::new(),
            z_lo: corridor.z,
            z_hi: corridor.z + corridor.height,
            area_mm2: 0.0,
        });
    }
    let corridor_xy = vec![crate::geometry::ensure_ccw(&polygon_path(&corridor.points))];
    let mut clipper = OutlineClipper::default();
    // Fixed shells verify against the exact corridor span.
    check_span(
        prepared,
        &corridor_xy,
        corridor.z,
        corridor.z + corridor.height,
        is_fixed_stock,
        &mut clipper,
    )?;
    if include_moving {
        // In the moving stock's rest frame the fixed corridor moves oppositely.
        // A downward plate stroke can bring stock above the port into its path.
        let (down, up, tolerance) = travel;
        let swept_lo = corridor.z - (up.max(0.0) + tolerance.max(0.0));
        let swept_hi = corridor.z + corridor.height + (down.max(0.0) + tolerance.max(0.0));
        check_span(
            prepared,
            &corridor_xy,
            swept_lo,
            swept_hi,
            is_moving_stock,
            &mut clipper,
        )?;
    }
    Ok(())
}

fn check_span(
    prepared: &PreparedCaseAssemblyIR,
    corridor_xy: &[FloatPath],
    corridor_lo: f64,
    corridor_hi: f64,
    eligible: fn(BodyRole) -> bool,
    clipper: &mut OutlineClipper,
) -> Result<(), PreparedStockBlock> {
    for part in &prepared.bodies {
        let body = &part.body;
        if !eligible(body.role) {
            continue;
        }
        // Lower every Z-bounded op once, then split the corridor span at every
        // overlapping section boundary so each band sees one constant op set
        // (motion-validation banding, metadata-free).
        let sections: Vec<band_sweep::Section> = body
            .ops
            .iter()
            .filter_map(band_sweep::exact_section)
            .collect();
        let mut levels = vec![corridor_lo, corridor_hi];
        for section in &sections {
            if section.z.high > corridor_lo + band_sweep::Z_EPSILON
                && section.z.low < corridor_hi - band_sweep::Z_EPSILON
            {
                levels.push(section.z.low.max(corridor_lo));
                levels.push(section.z.high.min(corridor_hi));
            }
        }
        levels.sort_unstable_by(f64::total_cmp);
        levels.dedup();
        let bands: Vec<band_sweep::ZRange> = levels
            .windows(2)
            .map(|pair| band_sweep::ZRange::new(pair[0], pair[1]))
            .filter(|band| band.high - band.low > band_sweep::Z_EPSILON)
            .collect();
        let mut folder = band_sweep::BandFolder::new(&sections, &bands);
        for &band in &bands {
            let material = band_material(&mut folder, body, band, clipper);
            if material.is_empty() {
                continue;
            }
            let (world_z, world) = band_sweep::world_band(body, band, Cow::Owned(material));
            if world.is_empty()
                || world_z.high <= corridor_lo + band_sweep::Z_EPSILON
                || world_z.low >= corridor_hi - band_sweep::Z_EPSILON
            {
                continue;
            }
            let hit = clipper.intersect(world.as_ref(), corridor_xy);
            let shapes: Vec<FloatPath> = hit.into_iter().flatten().collect();
            let area = shapes_area(&shapes);
            if area > AREA_EPSILON_MM2 {
                return Err(PreparedStockBlock {
                    body_id: body.id.clone(),
                    z_lo: world_z.low.max(corridor_lo),
                    z_hi: world_z.high.min(corridor_hi),
                    area_mm2: area,
                });
            }
        }
    }
    Ok(())
}
