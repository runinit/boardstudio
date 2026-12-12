//! Pure case contour preparation for the CAD adapter.
//!
//! Coordinates are quantized to the native i_overlay grid at 1000 units/mm.

use crate::geometry::automatic::fillet_case_ring;
use crate::geometry2d::polygon_path;
use crate::model::{
    CaseAssemblyIR, CaseBody, CaseIR, CaseKind, Contour, ExactRing, Gasket, PreparedCaseAssemblyIR,
    PreparedCaseIR, PreparedCaseRegion, PreparedGasketRegion, Vec2,
};
use boardstudio_contracts::{
    MAX_COORDINATE_MM, normalize_case_profile_region, polygon_contains,
    support_polygon_has_self_intersection, support_polygon_outside_area_below_owner_cutoff,
};
use i_overlay::core::overlay::IntOverlayOptions;
use i_overlay::i_float::int::{angle::Angle, number::int::IntNumber, point::IntPoint};
use i_overlay::mesh::{
    int::{
        outline::offset::IntOutlineOffset,
        style::{IntLineJoin, IntOutlineStyle},
    },
    math::MathMode,
};
use std::f64::consts::PI;

pub mod readers;

const SCALE: f64 = 1_000.0;
const MAX_SCALED_COORD: f64 = 1_000_000_000.0;
/// Upper bound (in scaled grid units) for the `i32` offset fast path.
///
/// Input coordinates plus 4x miter headroom on the offset must fit below
/// this bound (just under `i32::MAX`), covering ±500 m at `SCALE = 1000`.
/// The `i32` engine uses native 64-bit WASM `i64` cross products instead of
/// the software-emulated 128-bit `__multi3`/`__divti3` the `i64` engine
/// needs on WASM32. Above the bound the caller falls back to `i64`.
const I32_OFFSET_BOUND: f64 = 2_000_000_000.0;
const MITER_LIMIT: f64 = 0.505_360_510_284_157_3;
const MITER_MIN_TURN: f64 = 5.0 * PI / 180.0;

/// Prepare contours and derived shell cuts without mutating engine state.
pub fn prepare(ir: &CaseAssemblyIR) -> Result<PreparedCaseAssemblyIR, String> {
    if ir.bodies.is_empty() {
        return Err("Case assembly requires at least one body".into());
    }

    let mut bodies = Vec::with_capacity(ir.bodies.len());
    for (index, body) in ir.bodies.iter().enumerate() {
        if body.revision != ir.revision {
            return Err(format!("Case assembly body {index} has a stale revision"));
        }
        bodies.push(prepare_body(body)?);
    }

    Ok(PreparedCaseAssemblyIR {
        revision: ir.revision,
        bodies,
    })
}

fn prepare_body(ir: &CaseIR) -> Result<PreparedCaseIR, String> {
    validate_body(ir)?;
    if !ir.body.ops.is_empty() && ir.contours.is_empty() {
        return Ok(PreparedCaseIR {
            revision: ir.revision,
            body: ir.body.clone(),
            regions: Vec::new(),
        });
    }
    let regions = clearance_regions(&ir.contours, ir.body.clearance, &ir.body.id)?;
    if regions.is_empty() {
        return Err(format!(
            "Case body '{}' requires at least one outer contour after clearance",
            ir.body.id
        ));
    }

    for feature in ir.body.features.iter().flatten() {
        if let crate::model::CaseFeature::SupportPrism { id, points, .. } = feature {
            let footprint: Vec<[f64; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
            let owners = regions.iter().enumerate().try_fold(
                0,
                |owners, (region_index, (outer, _))| -> Result<usize, String> {
                    let boundary: Vec<[f64; 2]> = outer.iter().map(|p| [p.x, p.y]).collect();
                    let inside = support_polygon_outside_area_below_owner_cutoff(&footprint, &boundary)
                        .map_err(|error| format!(
                            "Case body '{}' support feature '{id}' region {region_index} has invalid owner geometry: {error}",
                            ir.body.id
                        ))?;
                    Ok(owners + usize::from(inside))
                },
            )?;
            if owners != 1 {
                return Err(format!(
                    "Support feature '{id}' must remain inside one case exterior"
                ));
            }
        }
    }

    let mounts = ir.body.mounts.as_deref().unwrap_or_default();
    let mut claimed_mounts = vec![false; mounts.len()];
    let mut prepared = Vec::with_capacity(regions.len());
    for (outer, holes) in regions {
        let mut cavities = Vec::new();
        let mut gaskets = Vec::new();
        if !matches!(&ir.body.kind, CaseKind::Plate) && ir.body.ops.is_empty() {
            let wall = ir.body.wall_thickness.ok_or_else(|| {
                format!("Case body '{}' is missing its wall thickness", ir.body.id)
            })?;
            cavities = offset_single(&outer, -wall, &ir.body.id)?;
            if let Some(radius) = ir.body.cavity_corner_radius
                && !cavities.is_empty()
                && let Some((_, rounded)) = fillet_profile(&outer, &cavities, &outer, radius, false)
            {
                cavities = rounded;
            }
            if let Some(gasket) = &ir.body.gasket {
                for (mut groove, mut holes) in gasket_profiles(&outer, gasket, &ir.body.id)? {
                    if let Some(radius) = ir.body.cavity_corner_radius
                        && gasket.width > 2.0 * radius
                        && let Some(rounded) = fillet_profile(&groove, &holes, &outer, radius, true)
                    {
                        (groove, holes) = rounded;
                    }
                    gaskets.push(PreparedGasketRegion {
                        outer: groove,
                        holes,
                    });
                }
            }
        }

        let mut region_mounts = Vec::new();
        for (mount, claimed) in mounts.iter().zip(&mut claimed_mounts) {
            if !polygon_contains(&outer, mount.at) {
                continue;
            }
            if ir.body.pcb_source.is_none()
                && holes.iter().any(|hole| polygon_contains(hole, mount.at))
            {
                return Err(format!(
                    "Case body '{}' mount '{}' lies inside a cutout hole",
                    ir.body.id, mount.id
                ));
            }
            *claimed = true;
            region_mounts.push(mount.clone());
        }
        prepared.push(PreparedCaseRegion {
            outer,
            holes,
            cavities,
            gaskets,
            mounts: region_mounts,
        });
    }

    // Imported PCBs retain exact source geometry for the CAD adapter. Their
    // sampled regions may omit drills that CAD classifies against that source.
    if ir.body.pcb_source.is_none()
        && let Some((mount, _)) = mounts
            .iter()
            .zip(claimed_mounts)
            .find(|(_, claimed)| !claimed)
    {
        return Err(format!(
            "Case body '{}' mount '{}' lies outside the case exterior",
            ir.body.id, mount.id
        ));
    }

    Ok(PreparedCaseIR {
        revision: ir.revision,
        body: ir.body.clone(),
        regions: prepared,
    })
}

fn clean_contours<P: PartialEq>(
    contours: &[Contour],
    id: &str,
    convert: impl Fn(Vec2) -> P,
    signed_area: impl Fn(&[P]) -> i8,
) -> Result<Vec<(Vec<P>, bool)>, String> {
    if contours.is_empty() {
        return Err(format!(
            "Case body '{id}' requires at least one outer contour"
        ));
    }
    let mut cleaned = Vec::with_capacity(contours.len());
    for contour in contours {
        let mut points = Vec::with_capacity(contour.points.len());
        for point in &contour.points {
            if !valid_point(*point) {
                return Err(format!(
                    "Case body '{id}' contour contains a non-finite or out-of-range coordinate"
                ));
            }
            let converted = convert(*point);
            if points.last().is_none_or(|last| *last != converted) {
                points.push(converted);
            }
        }
        if points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        let sign = if points.len() < 3 {
            0
        } else {
            signed_area(&points)
        };
        if sign == 0 {
            return Err(format!(
                "Case body '{id}' contour has fewer than three non-collinear points"
            ));
        }
        if (sign > 0) != !contour.hole {
            points.reverse();
        }
        cleaned.push((points, contour.hole));
    }
    if !cleaned.iter().any(|(_, hole)| !hole) {
        return Err(format!(
            "Case body '{id}' requires at least one outer contour"
        ));
    }
    Ok(cleaned)
}

fn clean_unoffset_contours(
    contours: &[Contour],
    id: &str,
) -> Result<Vec<(Vec<Vec2>, bool)>, String> {
    clean_contours(
        contours,
        id,
        |p| p,
        |points| {
            let area = signed_area_float(points);
            if area > 0.0 {
                1
            } else if area < 0.0 {
                -1
            } else {
                0
            }
        },
    )
}

type ProfileRegion = (Vec<Vec2>, Vec<Vec<Vec2>>);
type ExactProfileRegion = (ExactRing, Vec<ExactRing>);

/// Derive the annular rim cuts shared by legacy preparation and BodyOp lowering.
pub fn gasket_profiles(
    exterior: &[Vec2],
    gasket: &Gasket,
    id: &str,
) -> Result<Vec<ProfileRegion>, String> {
    let outer = offset_single(exterior, -gasket.inset, id)?;
    let inner = offset_single(exterior, -(gasket.inset + gasket.width), id)?;
    Ok(outer
        .into_iter()
        .map(|groove| {
            let holes = inner
                .iter()
                .filter(|inner| inner.iter().all(|&point| polygon_contains(&groove, point)))
                .cloned()
                .collect();
            (groove, holes)
        })
        .collect())
}

pub fn fillet_profile(
    exterior: &[Vec2],
    cuts: &[Vec<Vec2>],
    owner: &[Vec2],
    radius: f64,
    round_exterior: bool,
) -> Option<ProfileRegion> {
    fillet_profile_impl(exterior, cuts, owner, radius, round_exterior, false)
        .map(|(sampled, _)| sampled)
}

/// Fillet a profile for BodyOp lowering while keeping the original samples for
/// mechanical checks. Both representations use the radius accepted by the
/// sampled profile's validation.
pub fn fillet_profile_with_arcs(
    exterior: &[Vec2],
    cuts: &[Vec<Vec2>],
    owner: &[Vec2],
    radius: f64,
    round_exterior: bool,
) -> Option<(ProfileRegion, ExactProfileRegion)> {
    let (sampled, exact) =
        fillet_profile_impl(exterior, cuts, owner, radius, round_exterior, true)?;
    Some((sampled, exact?))
}

fn fillet_profile_impl(
    exterior: &[Vec2],
    cuts: &[Vec<Vec2>],
    owner: &[Vec2],
    radius: f64,
    round_exterior: bool,
    keep_arcs: bool,
) -> Option<(ProfileRegion, Option<ExactProfileRegion>)> {
    let input_exterior = exterior;
    let exterior = polygon_path(exterior);
    let cuts: Vec<_> = cuts.iter().map(|cut| polygon_path(cut)).collect();
    let owner = round_exterior.then(|| polygon_path(owner));
    // The edge clamp handles neighboring corners. Close, nonadjacent edges
    // can still cross, so reduce the radius until the entire profile fits.
    for attempt in 0..8 {
        let radius = radius * 0.5_f64.powi(attempt);
        let mut exact_outer = ExactRing::default();
        let mut exact_holes = Vec::new();
        let outer = if round_exterior {
            fillet_case_ring(&exterior, radius, keep_arcs.then_some(&mut exact_outer))
        } else {
            exterior.clone()
        };
        let holes: Vec<_> = cuts
            .iter()
            .map(|cut| {
                let mut exact = ExactRing::default();
                let sampled = fillet_case_ring(cut, radius, keep_arcs.then_some(&mut exact));
                if keep_arcs {
                    exact_holes.push(exact);
                }
                sampled
            })
            .collect();
        if normalize_case_profile_region(&outer, &holes).is_ok()
            && owner.as_ref().is_none_or(|owner| {
                support_polygon_outside_area_below_owner_cutoff(&outer, owner) == Ok(true)
            })
        {
            let points = |path: Vec<[f64; 2]>| {
                path.into_iter()
                    .map(|[x, y]| Vec2 { x, y })
                    .collect::<Vec<_>>()
            };
            let sampled = (
                points(outer),
                holes.into_iter().map(points).collect::<Vec<_>>(),
            );
            let exact = keep_arcs.then(|| {
                if !round_exterior {
                    exact_outer = ExactRing::from_polygon(input_exterior);
                } else if exact_outer.validate().is_err() {
                    exact_outer = ExactRing::from_polygon(&sampled.0);
                }
                for (exact, polygon) in exact_holes.iter_mut().zip(&sampled.1) {
                    if exact.validate().is_err() {
                        *exact = ExactRing::from_polygon(polygon);
                    }
                }
                (exact_outer, exact_holes)
            });
            return Some((sampled, exact));
        }
    }
    None
}

fn group_contours(
    contours: Vec<(Vec<Vec2>, bool)>,
    id: &str,
) -> Result<Vec<ProfileRegion>, String> {
    let (holes, outers): (Vec<_>, Vec<_>) = contours.into_iter().partition(|(_, hole)| *hole);
    let mut regions: Vec<ProfileRegion> = outers
        .into_iter()
        .map(|(outer, _)| (outer, Vec::new()))
        .collect();
    for (hole, _) in holes {
        let parent = regions
            .iter_mut()
            .filter(|(outer, _)| hole.iter().all(|&point| polygon_contains(outer, point)))
            .min_by(|(a, _), (b, _)| area_float(a).total_cmp(&area_float(b)))
            .ok_or_else(|| format!("Case body '{id}' has a hole outside its exterior"))?;
        parent.1.push(hole);
    }
    for (outer, holes) in &regions {
        let holes = holes
            .iter()
            .map(|hole| polygon_path(hole))
            .collect::<Vec<_>>();
        normalize_case_profile_region(&polygon_path(outer), &holes)
            .map_err(|error| format!("Case body '{id}' has an invalid profile: {error}"))?;
    }
    Ok(regions)
}

#[path = "case/validate_ops.rs"]
mod validate_ops;

fn validate_body(ir: &CaseIR) -> Result<(), String> {
    let body = &ir.body;
    let id = &body.id;
    validate_ops::validate_pose(&body.pose, id)?;
    validate_ops::validate_body_ops(body)?;
    let self_contained_ops = !body.ops.is_empty() && ir.contours.is_empty();
    if !body.thickness.is_finite() || (!self_contained_ops && body.thickness <= 0.0) {
        return Err(format!("Case body '{id}' thickness must be positive"));
    }
    if !body.clearance.is_finite() || body.clearance < 0.0 {
        return Err(format!("Case body '{id}' clearance must be non-negative"));
    }
    if body.z.is_some_and(|z| !z.is_finite()) {
        return Err(format!("Case body '{id}' z must be finite"));
    }
    if !self_contained_ops && !matches!(&body.kind, CaseKind::Plate) {
        let (Some(height), Some(thickness)) = (body.wall_height, body.wall_thickness) else {
            return Err(format!(
                "Case body '{id}' tray and lid require wall height and thickness"
            ));
        };
        if !height.is_finite() || !thickness.is_finite() || height <= 0.0 || thickness <= 0.0 {
            return Err(format!(
                "Case body '{id}' wall height and thickness must be positive"
            ));
        }
        if let Some(gasket) = &body.gasket {
            validate_gasket(id, gasket, thickness, height)?;
        }
    }
    validate_features_and_openings(body)?;
    for mount in body.mounts.as_deref().unwrap_or_default() {
        if !valid_point(mount.at) {
            return Err(format!(
                "Case body '{id}' mount '{}' has an invalid coordinate",
                mount.id
            ));
        }
        if !mount.hole_diameter.is_finite() || mount.hole_diameter <= 0.0 {
            return Err(format!(
                "Case body '{id}' mount '{}' hole diameter must be positive",
                mount.id
            ));
        }
        if let crate::model::MountKind::Boss = &mount.kind {
            let (Some(diameter), Some(height)) = (mount.boss_diameter, mount.height) else {
                return Err(format!(
                    "Case body '{id}' boss '{}' requires diameter and height",
                    mount.id
                ));
            };
            if !diameter.is_finite()
                || !height.is_finite()
                || diameter <= mount.hole_diameter
                || height <= 0.0
            {
                return Err(format!(
                    "Case body '{id}' boss '{}' diameter and height must exceed its hole and zero",
                    mount.id
                ));
            }
        }
    }
    Ok(())
}

pub fn validate_gasket(
    id: &str,
    gasket: &Gasket,
    wall_thickness: f64,
    wall_height: f64,
) -> Result<(), String> {
    if !gasket.inset.is_finite()
        || !gasket.width.is_finite()
        || !gasket.depth.is_finite()
        || gasket.inset < 0.0
        || gasket.width <= 0.0
        || gasket.depth <= 0.0
        || gasket.inset + gasket.width >= wall_thickness
        || gasket.depth >= wall_height
    {
        return Err(format!(
            "Case body '{id}' gasket groove must fit within the wall rim"
        ));
    }
    Ok(())
}

/// Validates authored body details independently of the source contours.
pub fn validate_features_and_openings(body: &CaseBody) -> Result<(), String> {
    let id = &body.id;
    if let Some(radius) = body.cavity_corner_radius
        && !(radius.is_finite() && radius > 0.0)
    {
        return Err(format!(
            "Case body '{id}' cavity corner radius must be finite and positive"
        ));
    }
    let mut feature_ids = std::collections::HashSet::new();
    for feature in body.features.iter().flatten() {
        use crate::model::CaseFeature;
        let (feature_id, z, height, valid) = match feature {
            CaseFeature::SupportPrism {
                id,
                points,
                z,
                height,
            } => (
                id,
                *z,
                *height,
                points.len() >= 3
                    && points.iter().all(|p| valid_point(*p))
                    && area_float(points) > 0.000001,
            ),
            CaseFeature::ConicalSeat {
                id,
                at,
                z,
                height,
                diameter,
                end_diameter,
            } => (
                id,
                *z,
                *height,
                valid_point(*at)
                    && diameter.is_finite()
                    && *diameter > 0.
                    && end_diameter.is_finite()
                    && *end_diameter > 0.
                    && *end_diameter < *diameter,
            ),
            CaseFeature::RoundSeat {
                id,
                at,
                z,
                height,
                diameter,
            } => (
                id,
                *z,
                *height,
                valid_point(*at) && diameter.is_finite() && *diameter > 0.,
            ),
            CaseFeature::PrismPocket {
                id,
                ring,
                z,
                height,
            } => (id, *z, *height, ring.validate().is_ok()),
        };
        if feature_id.is_empty()
            || !feature_ids.insert(feature_id)
            || !valid
            || !z.is_finite()
            || !height.is_finite()
            || height <= 0.
        {
            return Err(format!(
                "Case body '{id}' feature '{feature_id}' requires a unique ID and finite positive geometry"
            ));
        }
        if let CaseFeature::SupportPrism { points, .. } = feature {
            let coordinates = points
                .iter()
                .map(|point| [point.x, point.y])
                .collect::<Vec<_>>();
            if support_polygon_has_self_intersection(&coordinates) {
                return Err(format!(
                    "Case body '{id}' support feature '{feature_id}' polygon must not self-intersect or self-touch"
                ));
            }
        }
    }
    for (index, opening) in body.openings.iter().flatten().enumerate() {
        if !opening.z.is_finite()
            || !opening.height.is_finite()
            || opening.height <= 0.0
            || !valid_opening_polygon(&opening.points)
        {
            return Err(format!(
                "Case body '{id}' opening {index} must have a simple finite polygon, finite Z and positive height"
            ));
        }
    }
    Ok(())
}

/// Whether an opening has an in-range simple perimeter with nonzero area.
pub fn valid_opening_polygon(points: &[Vec2]) -> bool {
    points.len() >= 3
        && points.iter().all(|&point| valid_point(point))
        && area_float(points) >= 0.000001
        && !support_polygon_has_self_intersection(&polygon_path(points))
}

fn to_int_point(point: Vec2) -> IntPoint<i64> {
    IntPoint::new(
        (point.x * SCALE).round() as i64,
        (point.y * SCALE).round() as i64,
    )
}

fn to_int_path(points: &[Vec2]) -> Vec<IntPoint<i64>> {
    points.iter().copied().map(to_int_point).collect()
}

fn normalize_contours(contours: &[Contour], id: &str) -> Result<Vec<Vec<IntPoint<i64>>>, String> {
    Ok(clean_contours(
        contours,
        id,
        to_int_point,
        |points| match signed_area_i128(points).cmp(&0) {
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
        },
    )?
    .into_iter()
    .map(|(points, _)| points)
    .collect())
}

fn valid_point(point: Vec2) -> bool {
    point.x.is_finite()
        && point.y.is_finite()
        && point.x.abs() <= MAX_COORDINATE_MM
        && point.y.abs() <= MAX_COORDINATE_MM
}

fn offset_shapes(
    paths: &[Vec<IntPoint<i64>>],
    distance: f64,
    id: &str,
    label: &str,
) -> Result<Vec<Vec<Vec<IntPoint<i64>>>>, String> {
    let scaled = scaled_distance(distance, id, label)?;
    if use_i32_offset(paths, distance) {
        offset_shapes_i32(paths, scaled, id, label)
    } else {
        offset_shapes_i64(paths, scaled, id, label)
    }
}

/// Whether the `i32` offset fast path applies: every input coordinate plus 4x
/// miter headroom on `distance` fits the `i32` grid (`(max_abs_mm +
/// |distance| * 4) * SCALE <= 2e9`). Integer inputs are always finite, so only
/// the bound matters; `scaled_distance` has already rejected non-finite
/// distances by the time this runs.
fn use_i32_offset(paths: &[Vec<IntPoint<i64>>], distance: f64) -> bool {
    let mut max_abs: f64 = 0.0;
    for point in paths.iter().flatten() {
        max_abs = max_abs
            .max(point.x.unsigned_abs() as f64)
            .max(point.y.unsigned_abs() as f64);
        if max_abs > I32_OFFSET_BOUND {
            return false;
        }
    }
    max_abs + distance.abs() * 4.0 * SCALE <= I32_OFFSET_BOUND
}

/// Emit simple rings for CAD: rounded offset edges can meet at a single grid
/// vertex, which must separate rings instead of creating a self-touching profile.
///
/// `i32` offset fast path: identical `SCALE`, `MathMode::Float`,
/// `MITER_LIMIT` and `MITER_MIN_TURN` to the `i64` path, widened back to
/// `i64` so downstream winding and range checks are shared.
fn offset_shapes_i32(
    paths: &[Vec<IntPoint<i64>>],
    scaled: i64,
    id: &str,
    label: &str,
) -> Result<Vec<Vec<Vec<IntPoint<i64>>>>, String> {
    let narrow: Vec<Vec<IntPoint<i32>>> = paths
        .iter()
        .map(|path| {
            path.iter()
                .map(|point| IntPoint::new(point.x as i32, point.y as i32))
                .collect()
        })
        .collect();
    let style = outline_style(scaled as i32)
        .ok_or_else(|| format!("Case body '{id}' miter offset is unavailable"))?;
    let result = narrow
        .outline_custom(&style, IntOverlayOptions::ogc())
        .map_err(|error| format!("Case body '{id}' contour {label} failed: {error}"))?;
    if result.iter().flatten().flatten().any(|point| {
        (point.x as f64).abs() > MAX_SCALED_COORD || (point.y as f64).abs() > MAX_SCALED_COORD
    }) {
        return Err(format!(
            "Case body '{id}' {label} exceeds the supported coordinate range"
        ));
    }
    Ok(result
        .into_iter()
        .map(|shape| {
            shape
                .into_iter()
                .map(|path| {
                    path.into_iter()
                        .map(|point| IntPoint::new(point.x as i64, point.y as i64))
                        .collect()
                })
                .collect()
        })
        .filter(|shape: &Vec<Vec<IntPoint<i64>>>| shape.first().is_some_and(|path| path.len() >= 3))
        .collect())
}

fn offset_shapes_i64(
    paths: &[Vec<IntPoint<i64>>],
    scaled: i64,
    id: &str,
    label: &str,
) -> Result<Vec<Vec<Vec<IntPoint<i64>>>>, String> {
    let style = outline_style(scaled)
        .ok_or_else(|| format!("Case body '{id}' miter offset is unavailable"))?;
    let result = paths
        .outline_custom(&style, IntOverlayOptions::ogc())
        .map_err(|error| format!("Case body '{id}' contour {label} failed: {error}"))?;
    if result.iter().flatten().flatten().any(|point| {
        (point.x as f64).abs() > MAX_SCALED_COORD || (point.y as f64).abs() > MAX_SCALED_COORD
    }) {
        return Err(format!(
            "Case body '{id}' {label} exceeds the supported coordinate range"
        ));
    }
    Ok(result
        .into_iter()
        .filter(|shape| shape.first().is_some_and(|path| path.len() >= 3))
        .collect())
}

/// Offset one opening on the same 0.001 mm grid and bounded miter policy as
/// case preparation, but signed: positive enlarges a hole and negative reduces
/// it without changing its nominal source. Used by mechanical process checks.
pub fn offset_opening(points: &[Vec2], distance: f64) -> Option<Vec<Vec2>> {
    if points.len() < 3 || points.iter().any(|p| !valid_point(*p)) {
        return None;
    }
    let mut path = to_int_path(points);
    let area = signed_area_i128(&path);
    if area == 0 {
        return None;
    }
    if area < 0 {
        path.reverse();
    }
    let style = outline_style((distance * SCALE).round() as i64)?;
    let shapes = path.outline(&style).ok()?;
    if shapes.len() != 1 || shapes[0].len() != 1 || shapes[0][0].len() < 3 {
        return None;
    }
    Some(from_path(&shapes[0][0]))
}

/// Offset one closed polygon on the 0.001 mm grid, returning zero, one, or
/// multiple resulting rings (for collapsed solids or narrow-neck splits).
pub fn offset_polygon(path: &[Vec2], distance: f64, id: &str) -> Result<Vec<Vec<Vec2>>, String> {
    offset_single(path, distance, id)
}

fn offset_single(path: &[Vec2], distance: f64, id: &str) -> Result<Vec<Vec<Vec2>>, String> {
    if distance == 0.0 {
        return Ok(vec![path.to_vec()]);
    }
    let shapes = offset_shapes(&[to_int_path(path)], distance, id, "derived offset")?;
    Ok(shapes
        .into_iter()
        .filter_map(|shape| shape.first().map(|contour| from_path(contour)))
        .collect())
}

/// The clearance path shared by `prepare` and the dummy-free offset helpers:
/// at zero clearance, clean, validate, and group the contours; otherwise
/// normalize once, run one `outline`, and keep the first ring of every
/// booleaned shape as its exterior with the surviving holes. Error text uses
/// the caller-supplied body `id`, matching `prepare` diagnostics.
fn clearance_regions(
    contours: &[Contour],
    amount: f64,
    id: &str,
) -> Result<Vec<ProfileRegion>, String> {
    if !amount.is_finite() || amount < 0.0 {
        return Err(format!("Case body '{id}' clearance must be non-negative"));
    }
    if amount == 0.0 {
        return group_contours(clean_unoffset_contours(contours, id)?, id);
    }
    let input = normalize_contours(contours, id)?;
    Ok(offset_shapes(&input, amount, id, "offset")?
        .into_iter()
        .filter_map(|shape| {
            let outer = shape.first()?;
            Some((
                from_path(outer),
                shape
                    .iter()
                    .skip(1)
                    .filter(|path| signed_area_i128(path) < 0)
                    .map(|path| from_path(path))
                    .collect(),
            ))
        })
        .collect())
}

/// Offset contours outward by an explicit clearance on the shared 0.001 mm
/// grid without building a dummy `CaseIR`/`CaseAssemblyIR`/`CaseBody`.
/// Returns each resulting exterior followed by the holes that survive the
/// offset; holes that collapse disappear and touching exteriors merge.
pub fn offset_contours(
    contours: &[Contour],
    amount: f64,
    id: &str,
) -> Result<Vec<Contour>, String> {
    Ok(clearance_regions(contours, amount, id)?
        .into_iter()
        .flat_map(|(outer, holes)| {
            std::iter::once(Contour {
                points: outer,
                hole: false,
            })
            .chain(
                holes
                    .into_iter()
                    .map(|points| Contour { points, hole: true }),
            )
        })
        .collect())
}

/// Offset only the outer contours; holes are the caller's passthrough.
pub fn offset_outer_contours(
    contours: &[Contour],
    amount: f64,
    id: &str,
) -> Result<Vec<Contour>, String> {
    Ok(clearance_regions(contours, amount, id)?
        .into_iter()
        .map(|(outer, _)| Contour {
            points: outer,
            hole: false,
        })
        .collect())
}

// Group contours into outer/hole regions without a dummy prepared body.
// Rings are cleaned exactly like `prepare` at zero clearance (finite check,
// duplicate/closing points dropped, winding fixed to the hole flag) and an
// orphan hole errors instead of silently vanishing into solid material.
// Only the exact `normalize_case_profile_region` re-validation is skipped,
// so callers must pass already-booleaned, non-self-intersecting outlines.
pub fn group_outer_and_holes(contours: &[Contour], id: &str) -> Result<Vec<ProfileRegion>, String> {
    let cleaned = clean_unoffset_contours(contours, id)?;
    let (holes, outers): (Vec<_>, Vec<_>) = cleaned.into_iter().partition(|(_, hole)| *hole);
    let mut regions: Vec<(Vec<Vec2>, Vec<Vec<Vec2>>)> = outers
        .into_iter()
        .map(|(outer, _)| (outer, Vec::new()))
        .collect();
    for (hole, _) in holes {
        let mut best: Option<usize> = None;
        let mut best_area = f64::INFINITY;
        for (index, (outer, _)) in regions.iter().enumerate() {
            if hole.iter().all(|&point| polygon_contains(outer, point)) {
                let area = area_float(outer);
                if area < best_area {
                    best_area = area;
                    best = Some(index);
                }
            }
        }
        let index =
            best.ok_or_else(|| format!("Case body '{id}' has a hole outside its exterior"))?;
        regions[index].1.push(hole);
    }
    Ok(regions)
}

fn scaled_distance(distance: f64, id: &str, label: &str) -> Result<i64, String> {
    if !distance.is_finite() || distance.abs() * SCALE > MAX_SCALED_COORD {
        return Err(format!(
            "Case body '{id}' {label} exceeds the supported coordinate range"
        ));
    }
    Ok((distance * SCALE).round() as i64)
}

fn outline_style<I: IntNumber>(offset: I) -> Option<IntOutlineStyle<I>> {
    Some(
        IntOutlineStyle::new(offset)
            .math(MathMode::Float)
            .line_join(IntLineJoin::Miter(Angle::from_radians(MITER_LIMIT)?))
            .miter_min_turn(Angle::from_radians(MITER_MIN_TURN)?),
    )
}

fn from_path(path: &[IntPoint<i64>]) -> Vec<Vec2> {
    path.iter()
        .map(|point| Vec2 {
            x: point.x as f64 / SCALE,
            y: point.y as f64 / SCALE,
        })
        .collect()
}

// Exact integer shoelace about the first point: the winding decision must not round.
fn signed_area_i128(path: &[IntPoint<i64>]) -> i128 {
    let Some(origin) = path.first() else { return 0 };
    let (ox, oy) = (origin.x as i128, origin.y as i128);
    let mut area = 0_i128;
    for index in 0..path.len() {
        let a = path[index];
        let b = path[(index + 1) % path.len()];
        area += (a.x as i128 - ox) * (b.y as i128 - oy) - (b.x as i128 - ox) * (a.y as i128 - oy);
    }
    area
}

// Origin-translated so large offsets do not cancel; the shared area sums raw coordinates.
fn signed_area_float(path: &[Vec2]) -> f64 {
    let Some(origin) = path.first() else {
        return 0.0;
    };
    let mut area = 0.0;
    for index in 0..path.len() {
        let a = Vec2 {
            x: path[index].x - origin.x,
            y: path[index].y - origin.y,
        };
        let next = path[(index + 1) % path.len()];
        let b = Vec2 {
            x: next.x - origin.x,
            y: next.y - origin.y,
        };
        area += a.x * b.y - b.x * a.y;
    }
    area
}

fn area_float(path: &[Vec2]) -> f64 {
    signed_area_float(path).abs()
}

#[cfg(test)]
mod tests;
