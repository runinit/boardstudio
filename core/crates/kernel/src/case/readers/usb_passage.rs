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

use crate::geometry::tessellate_exact_ring;
use crate::geometry2d::{BooleanOverlayRule, FloatPath, OutlineClipper, polygon_path};
use crate::model::*;
use boardstudio_contracts::Vec3;

const Z_EPSILON: f64 = 1e-8;
const AREA_EPSILON_MM2: f64 = 1e-6;
const ARC_CHORD_ERROR_MM: f64 = 0.02;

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

fn ring_path(ring: &ExactRing) -> FloatPath {
    polygon_path(&tessellate_exact_ring(ring, ARC_CHORD_ERROR_MM))
}

fn circle(at: Vec2, radius: f64, material: bool) -> FloatPath {
    // 32-segment discs matching motion validation: material discs are
    // circumscribed (never underestimate stock), cut discs stay inscribed
    // (hole underestimated = stock overestimated). Both stay conservative.
    let radius = if material {
        radius / (std::f64::consts::PI / 32.0).cos()
    } else {
        radius
    };
    polygon_path(&crate::geometry2d::regular_polygon(
        at, radius, radius, 32, true,
    ))
}

fn op_span(op: &BodyOp) -> Option<(f64, f64)> {
    match op {
        BodyOp::Extrude { z_min, z_max, .. }
        | BodyOp::UnionPrism { z_min, z_max, .. }
        | BodyOp::SubtractPrism { z_min, z_max, .. }
        | BodyOp::UnionCylinder { z_min, z_max, .. }
        | BodyOp::SubtractCylinder { z_min, z_max, .. }
        | BodyOp::SubtractCone { z_min, z_max, .. }
        | BodyOp::StepRabbet { z_min, z_max, .. } => Some((*z_min, *z_max)),
        BodyOp::ClipPlane { .. }
        | BodyOp::CrossBore { .. }
        | BodyOp::PerimeterChamfer { .. }
        | BodyOp::SubtractSlopedPocket { .. } => None,
    }
}

/// Material XY of `body` inside `[band_lo, band_hi]`, ignoring all cut metadata.
///
/// Only op geometry (`ring`, `at`/`radius`, `z_min`/`z_max`, `inset`) feeds the
/// fold; `semantic` and `id` never do, so a decoy tag or a missing tag cannot
/// change the answer.
fn band_material(
    body: &CaseBody,
    band_lo: f64,
    band_hi: f64,
    clipper: &mut OutlineClipper,
) -> Vec<FloatPath> {
    let mut material: Vec<FloatPath> = Vec::new();
    for op in &body.ops {
        let Some((lo, hi)) = op_span(op) else {
            continue;
        };
        if hi <= band_lo + Z_EPSILON || lo >= band_hi - Z_EPSILON {
            continue;
        }
        match op {
            BodyOp::Extrude { outer, holes, .. } => {
                let mut shape = vec![crate::geometry::ensure_ccw(&ring_path(outer))];
                for hole in holes {
                    let cutter = crate::geometry::ensure_ccw(&ring_path(hole));
                    shape = clipper
                        .difference(&shape, std::slice::from_ref(&cutter))
                        .into_iter()
                        .flatten()
                        .collect();
                    if shape.is_empty() {
                        break;
                    }
                }
                if !shape.is_empty() {
                    material = clipper
                        .union(&material, &shape)
                        .into_iter()
                        .flatten()
                        .collect();
                }
            }
            BodyOp::UnionPrism { ring, .. } => {
                let shape = vec![crate::geometry::ensure_ccw(&ring_path(ring))];
                material = clipper
                    .union(&material, &shape)
                    .into_iter()
                    .flatten()
                    .collect();
            }
            BodyOp::UnionCylinder { at, radius, .. } => {
                let shape = vec![crate::geometry::ensure_ccw(&circle(*at, *radius, true))];
                material = clipper
                    .union(&material, &shape)
                    .into_iter()
                    .flatten()
                    .collect();
            }
            BodyOp::SubtractPrism { ring, .. } => {
                if material.is_empty() {
                    continue;
                }
                let cutter = crate::geometry::ensure_ccw(&ring_path(ring));
                material = clipper
                    .difference(&material, std::slice::from_ref(&cutter))
                    .into_iter()
                    .flatten()
                    .collect();
            }
            BodyOp::SubtractCylinder { at, radius, .. } => {
                if material.is_empty() {
                    continue;
                }
                let cutter = crate::geometry::ensure_ccw(&circle(*at, *radius, false));
                material = clipper
                    .difference(&material, std::slice::from_ref(&cutter))
                    .into_iter()
                    .flatten()
                    .collect();
            }
            BodyOp::SubtractCone {
                at,
                r_bottom,
                r_top,
                ..
            } => {
                if material.is_empty() {
                    continue;
                }
                let cutter = crate::geometry::ensure_ccw(&circle(*at, r_bottom.min(*r_top), false));
                material = clipper
                    .difference(&material, std::slice::from_ref(&cutter))
                    .into_iter()
                    .flatten()
                    .collect();
            }
            BodyOp::StepRabbet { ring, inset, .. } => {
                if material.is_empty() {
                    continue;
                }
                // Same annular/inner semantics as motion validation: `inset > 0`
                // removes the outer strip, `inset < 0` removes the inner pocket.
                let outer = ring_path(ring);
                let inner = crate::geometry::miter_offset_path(&outer, -inset.abs())
                    .into_iter()
                    .flatten()
                    .flatten()
                    .collect::<Vec<_>>();
                let cutter = if *inset > 0.0 {
                    crate::geometry::overlay(&[outer], &inner, BooleanOverlayRule::Difference)
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                } else {
                    inner
                };
                if !cutter.is_empty() {
                    material = clipper
                        .difference(&material, &cutter)
                        .into_iter()
                        .flatten()
                        .collect();
                }
            }
            BodyOp::ClipPlane { .. }
            | BodyOp::CrossBore { .. }
            | BodyOp::PerimeterChamfer { .. }
            | BodyOp::SubtractSlopedPocket { .. } => {}
        }
        if material.is_empty() {
            // Later unions can still add stock, so keep folding.
        }
    }
    // Tilted overlapping skirts trim via `ClipPlane` after all 2.5D cuts; apply
    // each retained half-space so trimmed air never reports as stock.
    for op in &body.ops {
        if material.is_empty() {
            break;
        }
        if let BodyOp::ClipPlane { origin, normal, .. } = op {
            material = keep_half_plane(material, band_lo, band_hi, *origin, *normal);
        }
    }
    material
}

fn keep_half_plane(
    profile: Vec<FloatPath>,
    band_lo: f64,
    band_hi: f64,
    origin: Vec3,
    normal: Vec3,
) -> Vec<FloatPath> {
    // At the Z endpoint nearest the retained half-space, its XY section
    // encloses every retained slice through the band (motion-validation rule).
    let near_z = if normal.z >= 0.0 { band_lo } else { band_hi };
    let signed = |p: [f64; 2]| {
        (p[0] - origin.x) * normal.x + (p[1] - origin.y) * normal.y + (near_z - origin.z) * normal.z
    };
    if profile.iter().flatten().all(|&p| signed(p) <= 0.0) {
        return profile;
    }
    let (lo, hi) =
        crate::geometry2d::iter_bounds(profile.iter().flatten().map(|&[x, y]| Vec2 { x, y }));
    let rectangle = [[lo.x, lo.y], [hi.x, lo.y], [hi.x, hi.y], [lo.x, hi.y]];
    let mut keep = Vec::new();
    for (a, b) in rectangle
        .into_iter()
        .zip(rectangle.into_iter().cycle().skip(1))
    {
        let (da, db) = (signed(a), signed(b));
        if da <= 0.0 {
            keep.push(a);
        }
        if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            let denom = da - db;
            if denom.abs() > 1e-12 {
                let t = da / denom;
                keep.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
            }
        }
    }
    if keep.len() < 3 {
        return Vec::new();
    }
    crate::geometry::overlay(&profile, &[keep], BooleanOverlayRule::Intersect)
        .into_iter()
        .flatten()
        .collect()
}

fn world_material(
    body: &CaseBody,
    band_lo: f64,
    band_hi: f64,
    material: Vec<FloatPath>,
) -> (f64, f64, Vec<FloatPath>) {
    let pose = body.pose;
    if pose.is_identity() {
        return (band_lo, band_hi, material);
    }
    let transform = |p: [f64; 2], z: f64| {
        pose.transform_point(Vec3 {
            x: p[0],
            y: p[1],
            z,
        })
    };
    let (bottom, top) = (
        transform([0.0, 0.0], band_lo).z,
        transform([0.0, 0.0], band_hi).z,
    );
    if pose.x_axis.z.abs().max(pose.y_axis.z.abs()) <= Z_EPSILON {
        let footprint = material
            .iter()
            .map(|ring| {
                ring.iter()
                    .map(|&p| {
                        let p = transform(p, 0.0);
                        [p.x, p.y]
                    })
                    .collect()
            })
            .collect();
        return (bottom.min(top), bottom.max(top), footprint);
    }
    // Tilted attachments: convex world footprint + world Z interval stay
    // conservative (motion-validation rule).
    let mut z_lo = f64::INFINITY;
    let mut z_hi = f64::NEG_INFINITY;
    let points = material
        .iter()
        .flatten()
        .flat_map(|&p| [transform(p, band_lo), transform(p, band_hi)])
        .map(|p| {
            z_lo = z_lo.min(p.z);
            z_hi = z_hi.max(p.z);
            Vec2 { x: p.x, y: p.y }
        })
        .collect::<Vec<_>>();
    if points.is_empty() || !z_lo.is_finite() || !z_hi.is_finite() {
        return (band_lo, band_hi, Vec::new());
    }
    let hull = crate::geometry2d::convex_hull(points);
    (z_lo, z_hi, vec![polygon_path(&hull)])
}

fn shapes_area(shapes: &[FloatPath]) -> f64 {
    // Overlay rings omit the closing vertex and wind holes opposite the exterior.
    shapes
        .iter()
        .map(|ring| crate::geometry::signed_ring_area(ring))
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
        // Split the corridor span at every op boundary so each band sees one
        // constant op set (motion-validation banding, metadata-free).
        let mut levels = vec![corridor_lo, corridor_hi];
        for op in &body.ops {
            if let Some((lo, hi)) = op_span(op)
                && hi > corridor_lo + Z_EPSILON
                && lo < corridor_hi - Z_EPSILON
            {
                levels.push(lo.max(corridor_lo));
                levels.push(hi.min(corridor_hi));
            }
        }
        levels.sort_unstable_by(f64::total_cmp);
        levels.dedup();
        for pair in levels.windows(2) {
            let (band_lo, band_hi) = (pair[0], pair[1]);
            if band_hi - band_lo <= Z_EPSILON {
                continue;
            }
            let material = band_material(body, band_lo, band_hi, clipper);
            if material.is_empty() {
                continue;
            }
            let (world_lo, world_hi, world) = world_material(body, band_lo, band_hi, material);
            if world.is_empty()
                || world_hi <= corridor_lo + Z_EPSILON
                || world_lo >= corridor_hi - Z_EPSILON
            {
                continue;
            }
            let hit = clipper.intersect(&world, corridor_xy);
            let shapes: Vec<FloatPath> = hit.into_iter().flatten().collect();
            let area = shapes_area(&shapes);
            if area > AREA_EPSILON_MM2 {
                return Err(PreparedStockBlock {
                    body_id: body.id.clone(),
                    z_lo: world_lo.max(corridor_lo),
                    z_hi: world_hi.min(corridor_hi),
                    area_mm2: area,
                });
            }
        }
    }
    Ok(())
}
