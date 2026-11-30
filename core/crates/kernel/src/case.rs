//! Pure case contour preparation for the CAD adapter.
//!
//! Coordinates are quantized to the native i_overlay grid at 1000 units/mm.

use crate::geometry::automatic::fillet_case_ring;
use crate::geometry2d::polygon_path;
use crate::model::{
    CaseAssemblyIR, CaseBody, CaseIR, CaseKind, Contour, PreparedCaseAssemblyIR, PreparedCaseIR,
    PreparedCaseRegion, PreparedGasketRegion, Vec2,
};
use boardstudio_contracts::{
    BodyOp, ExactRing, MAX_COORDINATE_MM, Pose3, RingSegment, normalize_case_profile_region,
    polygon_contains, support_polygon_has_self_intersection,
    support_polygon_outside_area_below_owner_cutoff,
};
use i_overlay::i_float::int::{angle::Angle, point::IntPoint};
use i_overlay::mesh::{
    int::{
        outline::offset::IntOutlineOffset,
        style::{IntLineJoin, IntOutlineStyle},
    },
    math::MathMode,
};
use std::f64::consts::PI;

const SCALE: f64 = 1_000.0;
const MAX_SCALED_COORD: f64 = 1_000_000_000.0;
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
    let regions = if ir.body.clearance == 0.0 {
        group_contours(
            clean_unoffset_contours(&ir.contours, &ir.body.id)?,
            &ir.body.id,
        )?
    } else {
        let input = normalize_contours(&ir.contours, &ir.body.id)?;
        offset_shapes(&input, ir.body.clearance, &ir.body.id, "offset")?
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
            .collect()
    };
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
                let groove_outer = offset_single(&outer, -gasket.inset, &ir.body.id)?;
                let groove_inner =
                    offset_single(&outer, -(gasket.inset + gasket.width), &ir.body.id)?;
                for mut groove in groove_outer {
                    let mut holes: Vec<_> = groove_inner
                        .iter()
                        .filter(|inner| inner.iter().all(|&point| polygon_contains(&groove, point)))
                        .cloned()
                        .collect();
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

pub fn fillet_profile(
    exterior: &[Vec2],
    cuts: &[Vec<Vec2>],
    owner: &[Vec2],
    radius: f64,
    round_exterior: bool,
) -> Option<ProfileRegion> {
    let exterior = polygon_path(exterior);
    let cuts: Vec<_> = cuts.iter().map(|cut| polygon_path(cut)).collect();
    let owner = round_exterior.then(|| polygon_path(owner));
    // The edge clamp handles neighboring corners. Close, nonadjacent edges
    // can still cross, so reduce the radius until the entire profile fits.
    for attempt in 0..8 {
        let radius = radius * 0.5_f64.powi(attempt);
        let outer = if round_exterior {
            fillet_case_ring(&exterior, radius)
        } else {
            exterior.clone()
        };
        let holes: Vec<_> = cuts
            .iter()
            .map(|cut| fillet_case_ring(cut, radius))
            .collect();
        if normalize_case_profile_region(&outer, &holes).is_ok()
            && owner.as_ref().is_none_or(|owner| {
                support_polygon_outside_area_below_owner_cutoff(&outer, owner) == Ok(true)
            })
        {
            let points =
                |path: Vec<[f64; 2]>| path.into_iter().map(|[x, y]| Vec2 { x, y }).collect();
            return Some((points(outer), holes.into_iter().map(points).collect()));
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

fn validate_pose(pose: &Pose3, id: &str) -> Result<(), String> {
    pose.validate()
        .map_err(|error| format!("Case body '{id}' {error}"))
}

fn validate_exact_ring(ring: &ExactRing, body_id: &str, op_id: &str) -> Result<(), String> {
    const RING_TOL: f64 = 1e-5;
    const POS_EPS: f64 = 1e-10;
    if ring.segments.is_empty() {
        return Err(format!(
            "Case body '{body_id}' op '{op_id}' ring has no segments"
        ));
    }
    if !valid_point(ring.start) {
        return Err(format!(
            "Case body '{body_id}' op '{op_id}' ring start is invalid"
        ));
    }
    let mut cur = ring.start;
    let last_idx = ring.segments.len() - 1;
    let is_single = ring.segments.len() == 1;
    for (idx, seg) in ring.segments.iter().enumerate() {
        let end = match *seg {
            RingSegment::Line { end } => end,
            RingSegment::Arc { end, center, .. } => {
                if !valid_point(center) {
                    return Err(format!(
                        "Case body '{body_id}' op '{op_id}' arc center is invalid"
                    ));
                }
                end
            }
        };
        if !valid_point(end) {
            return Err(format!(
                "Case body '{body_id}' op '{op_id}' segment endpoint is invalid"
            ));
        }
        let actual_end = if idx == last_idx {
            if (end.x - ring.start.x).hypot(end.y - ring.start.y) > RING_TOL {
                return Err(format!(
                    "Case body '{body_id}' op '{op_id}' ring is not closed"
                ));
            }
            ring.start
        } else {
            end
        };
        match *seg {
            RingSegment::Line { .. } => {
                if (actual_end.x - cur.x).hypot(actual_end.y - cur.y) <= POS_EPS {
                    return Err(format!(
                        "Case body '{body_id}' op '{op_id}' has degenerate zero-length line"
                    ));
                }
            }
            RingSegment::Arc { center, .. } => {
                let r0 = (cur.x - center.x).hypot(cur.y - center.y);
                let r1 = (actual_end.x - center.x).hypot(actual_end.y - center.y);
                if !r0.is_finite()
                    || !r1.is_finite()
                    || r0 <= POS_EPS
                    || r1 <= POS_EPS
                    || (r0 - r1).abs() > RING_TOL
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{op_id}' arc has invalid or mismatched radii"
                    ));
                }
                if !is_single && (actual_end.x - cur.x).hypot(actual_end.y - cur.y) <= POS_EPS {
                    return Err(format!(
                        "Case body '{body_id}' op '{op_id}' has degenerate arc"
                    ));
                }
            }
        }
        cur = actual_end;
    }
    Ok(())
}

fn validate_body_ops(body: &CaseBody) -> Result<(), String> {
    if body.ops.is_empty() {
        return Ok(());
    }
    let body_id = &body.id;
    if body.pcb_source.is_some()
        || body.gasket.is_some()
        || body.features.as_ref().is_some_and(|f| !f.is_empty())
        || body.openings.as_ref().is_some_and(|o| !o.is_empty())
        || body.mounts.as_ref().is_some_and(|m| !m.is_empty())
    {
        return Err(format!(
            "Case body '{body_id}' cannot combine BodyOp ops with legacy features, openings, mounts, gasket, or pcb_source"
        ));
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    let mut seen_25d = false;
    let mut seen_3d = false;
    let check_span = |op_id: &str, z_min: f64, z_max: f64| -> Result<(), String> {
        if op_id.is_empty() {
            return Err(format!("Case body '{body_id}' op id must not be empty"));
        }
        if !z_min.is_finite()
            || !z_max.is_finite()
            || z_min.abs() > MAX_COORDINATE_MM
            || z_max.abs() > MAX_COORDINATE_MM
            || z_max <= z_min
        {
            return Err(format!(
                "Case body '{body_id}' op '{op_id}' requires finite z_max > z_min"
            ));
        }
        Ok(())
    };
    for op in &body.ops {
        let is_3d = matches!(op, BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. });
        let op_id = match op {
            BodyOp::Extrude { id, .. }
            | BodyOp::UnionPrism { id, .. }
            | BodyOp::SubtractPrism { id, .. }
            | BodyOp::UnionCylinder { id, .. }
            | BodyOp::SubtractCylinder { id, .. }
            | BodyOp::SubtractCone { id, .. }
            | BodyOp::StepRabbet { id, .. }
            | BodyOp::ClipPlane { id, .. }
            | BodyOp::CrossBore { id, .. } => id.as_str(),
        };
        if is_3d {
            if !seen_25d {
                return Err(format!(
                    "Case body '{body_id}' 3D op '{op_id}' requires at least one preceding 2.5D base op"
                ));
            }
            seen_3d = true;
        } else {
            if seen_3d {
                return Err(format!(
                    "Case body '{body_id}' 2.5D op '{op_id}' cannot appear after a 3D op"
                ));
            }
            seen_25d = true;
        }
        if !op_id.is_empty() && !seen_ids.insert(op_id) {
            return Err(format!(
                "Case body '{body_id}' has duplicate op id '{op_id}'"
            ));
        }
        match op {
            BodyOp::Extrude {
                id,
                outer,
                holes,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                validate_exact_ring(outer, body_id, id)?;
                for hole in holes {
                    validate_exact_ring(hole, body_id, id)?;
                }
            }
            BodyOp::UnionPrism {
                id,
                ring,
                z_min,
                z_max,
                ..
            }
            | BodyOp::SubtractPrism {
                id,
                ring,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                validate_exact_ring(ring, body_id, id)?;
            }
            BodyOp::UnionCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            }
            | BodyOp::SubtractCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                if !valid_point(*at)
                    || !radius.is_finite()
                    || *radius <= 0.0
                    || *radius > MAX_COORDINATE_MM
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cylinder requires valid center and positive radius"
                    ));
                }
            }
            BodyOp::SubtractCone {
                id,
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                if !valid_point(*at)
                    || !r_bottom.is_finite()
                    || !r_top.is_finite()
                    || *r_bottom <= 0.0
                    || *r_top <= 0.0
                    || *r_bottom > MAX_COORDINATE_MM
                    || *r_top > MAX_COORDINATE_MM
                    || r_bottom == r_top
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cone requires positive distinct r_bottom and r_top"
                    ));
                }
            }
            BodyOp::StepRabbet {
                id,
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                validate_exact_ring(ring, body_id, id)?;
                if !inset.is_finite() || *inset == 0.0 || inset.abs() > MAX_COORDINATE_MM {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' rabbet inset must be finite and non-zero"
                    ));
                }
            }
            BodyOp::ClipPlane {
                id, origin, normal, ..
            } => {
                if id.is_empty() {
                    return Err(format!("Case body '{body_id}' op id must not be empty"));
                }
                if ![origin.x, origin.y, origin.z]
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE_MM)
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' clip plane origin is invalid"
                    ));
                }
                let norm = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
                if ![normal.x, normal.y, normal.z].iter().all(|v| v.is_finite())
                    || !norm.is_finite()
                    || norm <= 1e-6
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' clip plane normal must be finite and non-zero"
                    ));
                }
            }
            BodyOp::CrossBore {
                id,
                origin,
                axis,
                radius,
                depth,
                ..
            } => {
                if id.is_empty() {
                    return Err(format!("Case body '{body_id}' op id must not be empty"));
                }
                if ![origin.x, origin.y, origin.z]
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE_MM)
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cross-bore origin is invalid"
                    ));
                }
                let norm = (axis.x * axis.x + axis.y * axis.y + axis.z * axis.z).sqrt();
                if ![axis.x, axis.y, axis.z].iter().all(|v| v.is_finite())
                    || !norm.is_finite()
                    || norm <= 1e-6
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cross-bore axis must be finite and non-zero"
                    ));
                }
                if !radius.is_finite()
                    || *radius <= 0.0
                    || *radius > MAX_COORDINATE_MM
                    || !depth.is_finite()
                    || *depth <= 0.0
                    || *depth > MAX_COORDINATE_MM
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cross-bore requires positive finite radius and depth"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn validate_body(ir: &CaseIR) -> Result<(), String> {
    let body = &ir.body;
    let id = &body.id;
    validate_pose(&body.pose, id)?;
    validate_body_ops(body)?;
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
        if let Some(gasket) = &body.gasket
            && (!gasket.inset.is_finite()
                || !gasket.width.is_finite()
                || !gasket.depth.is_finite()
                || gasket.inset < 0.0
                || gasket.width <= 0.0
                || gasket.depth <= 0.0
                || gasket.inset + gasket.width >= thickness
                || gasket.depth >= height)
        {
            return Err(format!(
                "Case body '{id}' gasket groove must fit within the wall rim"
            ));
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
    let distance = scaled_distance(distance, id, label)?;
    let style = outline_style(distance)
        .ok_or_else(|| format!("Case body '{id}' miter offset is unavailable"))?;
    let result = paths
        .outline(&style)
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

// Offset only the outer contours on the shared 0.001 mm grid without building
// a dummy `CaseIR`/`CaseAssemblyIR`/`CaseBody`. Factored from the
// clearance path in `prepare`: normalize once, run one `outline`, and keep
// the first ring of every booleaned shape as an outer contour. Error text
// uses the caller-supplied body `id`, matching `prepare` diagnostics.
pub fn offset_outer_contours(
    contours: &[Contour],
    amount: f64,
    id: &str,
) -> Result<Vec<Contour>, String> {
    if !amount.is_finite() || amount < 0.0 {
        return Err(format!("Case body '{id}' clearance must be non-negative"));
    }
    if amount == 0.0 {
        // Mirror `prepare` at zero clearance: clean, validate, and group,
        // returning the region outers (holes are the caller's passthrough).
        return Ok(group_contours(clean_unoffset_contours(contours, id)?, id)?
            .into_iter()
            .map(|(outer, _)| Contour {
                points: outer,
                hole: false,
            })
            .collect());
    }
    let input = normalize_contours(contours, id)?;
    let shapes = offset_shapes(&input, amount, id, "offset")?;
    Ok(shapes
        .into_iter()
        .filter_map(|shape| {
            shape.first().map(|outer| Contour {
                points: from_path(outer),
                hole: false,
            })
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

fn outline_style(offset: i64) -> Option<IntOutlineStyle<i64>> {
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
mod tests {
    use super::*;
    use crate::model::{CaseBody, Gasket, Mount, MountKind};

    fn area(points: &[Vec2]) -> f64 {
        crate::model::polygon_signed_area(points).abs()
    }

    fn rectangle(x: f64, y: f64, width: f64, height: f64, hole: bool) -> Contour {
        Contour {
            points: vec![
                Vec2 { x, y },
                Vec2 { x: x + width, y },
                Vec2 {
                    x: x + width,
                    y: y + height,
                },
                Vec2 { x, y: y + height },
            ],
            hole,
        }
    }

    fn input(kind: CaseKind, contours: Vec<Contour>) -> CaseIR {
        CaseIR {
            revision: 7,
            body: CaseBody {
                features: None,
                openings: None,
                id: "case-a".into(),
                name: "Case A".into(),
                board_id: "board-a".into(),
                kind,
                thickness: 2.0,
                clearance: 0.0,
                material_id: None,
                z: None,
                wall_height: Some(10.0),
                wall_thickness: Some(2.0),
                mounts: None,
                cavity_corner_radius: None,
                pcb_source: None,
                gasket: None,
                ..CaseBody::default()
            },
            contours,
        }
    }

    fn assembly(body: CaseIR) -> CaseAssemblyIR {
        CaseAssemblyIR {
            revision: 7,
            bodies: vec![body],
        }
    }

    #[test]
    fn zero_clearance_preserves_rectangle_geometry_and_reversed_winding() {
        let mut body = input(
            CaseKind::Plate,
            vec![rectangle(0.0, 0.0, 30.0, 20.0, false)],
        );
        body.contours[0].points.reverse();
        let prepared = prepare(&assembly(body)).unwrap();
        assert_eq!(prepared.bodies[0].regions.len(), 1);
        let outer = &prepared.bodies[0].regions[0].outer;
        assert_eq!(outer.len(), 4);
        assert!((area(outer) - 600.0).abs() < 0.01);

        let fractional = input(
            CaseKind::Plate,
            vec![Contour {
                points: vec![
                    Vec2 {
                        x: 0.0004,
                        y: 0.0007,
                    },
                    Vec2 {
                        x: 10.0004,
                        y: 0.0007,
                    },
                    Vec2 {
                        x: 10.0004,
                        y: 10.0007,
                    },
                    Vec2 {
                        x: 0.0004,
                        y: 10.0007,
                    },
                ],
                hole: false,
            }],
        );
        let output = prepare(&assembly(fractional)).unwrap();
        assert!(
            output.bodies[0].regions[0]
                .outer
                .iter()
                .any(|point| point.x == 0.0004)
        );
    }

    #[test]
    fn tiny_contour_near_coordinate_bound_keeps_its_area_and_winding() {
        let body = input(
            CaseKind::Plate,
            vec![rectangle(999_999.0, 999_999.0, 0.001, 0.001, false)],
        );
        let result = prepare(&assembly(body)).unwrap();
        let outer = &result.bodies[0].regions[0].outer;
        assert_eq!(outer.len(), 4);
        assert!(signed_area_float(outer) > 0.0);
        assert!((signed_area_float(outer) / 2.0 - 1.0e-6).abs() < 1.0e-12);
    }

    #[test]
    fn clearance_offsets_concave_and_sharp_contours_with_bounded_miters() {
        let mut body = input(
            CaseKind::Plate,
            vec![Contour {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 20.0, y: 0.0 },
                    Vec2 { x: 20.0, y: 20.0 },
                    Vec2 { x: 10.1, y: 1.0 },
                    Vec2 { x: 0.0, y: 20.0 },
                ],
                hole: false,
            }],
        );
        body.body.clearance = 1.0;
        let region = &prepare(&assembly(body)).unwrap().bodies[0].regions[0];
        assert!(area(&region.outer) > 210.0);
        assert!(
            region
                .outer
                .iter()
                .all(|point| point.x.abs() < 30.0 && point.y.abs() < 30.0)
        );
    }

    #[test]
    fn holes_and_nested_islands_are_grouped_by_native_shape_output() {
        let mut body = input(
            CaseKind::Plate,
            vec![
                rectangle(0.0, 0.0, 40.0, 40.0, false),
                rectangle(10.0, 10.0, 20.0, 20.0, true),
                rectangle(15.0, 15.0, 10.0, 10.0, false),
            ],
        );
        body.body.clearance = 0.2;
        let prepared = prepare(&assembly(body)).unwrap();
        assert_eq!(prepared.bodies[0].regions.len(), 2);
        let mut regions = prepared.bodies[0].regions.iter().collect::<Vec<_>>();
        regions.sort_by(|a, b| area(&b.outer).total_cmp(&area(&a.outer)));
        assert_eq!(regions[0].holes.len(), 1);
        assert!((area(&regions[0].outer) - 40.4 * 40.4).abs() < 0.1);
        assert!((area(&regions[0].holes[0]) - 19.6 * 19.6).abs() < 0.1);
        assert!(regions[1].holes.is_empty());
        assert!((area(&regions[1].outer) - 10.4 * 10.4).abs() < 0.1);
    }

    #[test]
    fn disjoint_outers_and_collapsing_cavities_are_reported_as_regions() {
        let mut body = input(
            CaseKind::Tray,
            vec![
                rectangle(0.0, 0.0, 8.0, 8.0, false),
                rectangle(20.0, 0.0, 8.0, 8.0, false),
            ],
        );
        body.body.clearance = 0.1;
        body.body.wall_thickness = Some(5.0);
        let prepared = prepare(&assembly(body)).unwrap();
        assert_eq!(prepared.bodies[0].regions.len(), 2);
        assert!(
            prepared.bodies[0]
                .regions
                .iter()
                .all(|region| region.cavities.is_empty())
        );
    }

    #[test]
    fn inward_offset_splits_a_narrow_neck_into_two_cavities() {
        let mut body = input(
            CaseKind::Tray,
            vec![Contour {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 10.0, y: 0.0 },
                    Vec2 { x: 10.0, y: 4.0 },
                    Vec2 { x: 20.0, y: 4.0 },
                    Vec2 { x: 20.0, y: 0.0 },
                    Vec2 { x: 30.0, y: 0.0 },
                    Vec2 { x: 30.0, y: 10.0 },
                    Vec2 { x: 20.0, y: 10.0 },
                    Vec2 { x: 20.0, y: 6.0 },
                    Vec2 { x: 10.0, y: 6.0 },
                    Vec2 { x: 10.0, y: 10.0 },
                    Vec2 { x: 0.0, y: 10.0 },
                ],
                hole: false,
            }],
        );
        body.body.wall_thickness = Some(1.1);
        let prepared = prepare(&assembly(body)).unwrap();
        assert_eq!(prepared.bodies[0].regions.len(), 1);
        assert_eq!(prepared.bodies[0].regions[0].cavities.len(), 2);
    }

    #[test]
    fn gasket_ring_bounds_match_inset_and_width() {
        let mut body = input(CaseKind::Tray, vec![rectangle(0.0, 0.0, 40.0, 30.0, false)]);
        body.body.gasket = Some(Gasket {
            inset: 0.2,
            width: 0.4,
            depth: 1.0,
        });
        let prepared = prepare(&assembly(body)).unwrap();
        let gasket = &prepared.bodies[0].regions[0].gaskets[0];
        assert!((area(&gasket.outer) - 39.6 * 29.6).abs() < 0.1);
        assert_eq!(gasket.holes.len(), 1);
        assert!((area(&gasket.holes[0]) - 38.8 * 28.8).abs() < 0.1);
    }

    #[test]
    fn rounds_tray_corners_and_wide_grooves_within_their_profiles() {
        let mut body = input(CaseKind::Tray, vec![rectangle(0.0, 0.0, 40.0, 30.0, false)]);
        body.body.wall_thickness = Some(6.0);
        body.body.gasket = Some(Gasket {
            inset: 0.5,
            width: 4.0,
            depth: 1.0,
        });
        let sharp = prepare_body(&body).unwrap();
        body.body.cavity_corner_radius = Some(1.5);
        let rounded = prepare_body(&body).unwrap();
        let region = &rounded.regions[0];
        let cavity = &region.cavities[0];
        assert_eq!(region.outer, sharp.regions[0].outer);
        normalize_case_profile_region(&polygon_path(&region.outer), &[polygon_path(cavity)])
            .unwrap();
        let corner = 7.5;
        let mut chords = 0;
        for (a, b) in cavity.iter().zip(cavity.iter().cycle().skip(1)) {
            if [a, b]
                .iter()
                .all(|p| p.x <= corner + 1e-9 && p.y <= corner + 1e-9)
            {
                let midpoint_x = (a.x + b.x) / 2.0;
                let midpoint_y = (a.y + b.y) / 2.0;
                let sagitta = 1.5 - (midpoint_x - corner).hypot(midpoint_y - corner);
                assert!((0.0..=0.005).contains(&sagitta), "{sagitta}");
                chords += 1;
            }
        }
        assert!(chords > 1);
        let gasket = &region.gaskets[0];
        normalize_case_profile_region(
            &polygon_path(&gasket.outer),
            &[polygon_path(&gasket.holes[0])],
        )
        .unwrap();
        let corner_area = 1.5_f64.powi(2) * (1.0 - PI / 4.0);
        let sharp_region = &sharp.regions[0];
        let sharp_gasket = &sharp_region.gaskets[0];
        for (rounded, sharp) in [
            (cavity, &sharp_region.cavities[0]),
            (&gasket.outer, &sharp_gasket.outer),
            (&gasket.holes[0], &sharp_gasket.holes[0]),
        ] {
            assert!(rounded.len() > sharp.len());
            assert!((area(sharp) - area(rounded) - 4.0 * corner_area).abs() < 0.04);
        }
        // The groove stays sharp when its width is at most twice the radius.
        body.body.gasket.as_mut().unwrap().width = 3.0;
        let narrow = prepare_body(&body).unwrap();
        assert_eq!(narrow.regions[0].gaskets[0].outer.len(), 4);
        assert_eq!(narrow.regions[0].gaskets[0].holes[0].len(), 4);
    }

    #[test]
    fn rejects_nonpositive_or_nonfinite_cavity_radius() {
        let mut body = input(CaseKind::Tray, vec![rectangle(0.0, 0.0, 40.0, 30.0, false)]);
        for radius in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            body.body.cavity_corner_radius = Some(radius);
            assert!(
                validate_features_and_openings(&body.body).is_err(),
                "{radius}"
            );
        }
    }

    #[test]
    fn near_straight_vertices_use_the_configured_bevel_cutoff() {
        let mut body = input(
            CaseKind::Plate,
            vec![Contour {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 10.0, y: 0.0 },
                    Vec2 { x: 20.0, y: 0.001 },
                    Vec2 { x: 20.0, y: 10.0 },
                    Vec2 { x: 0.0, y: 10.0 },
                ],
                hole: false,
            }],
        );
        body.body.clearance = 0.2;
        let prepared = prepare(&assembly(body)).unwrap();
        assert_eq!(prepared.bodies[0].regions.len(), 1);
        assert!(
            prepared.bodies[0].regions[0]
                .outer
                .iter()
                .all(|point| point.x.abs() < 21.0)
        );
    }

    #[test]
    fn gasket_grooves_are_nested() {
        let mut body = input(CaseKind::Tray, vec![rectangle(0.0, 0.0, 40.0, 30.0, false)]);
        body.body.gasket = Some(Gasket {
            inset: 0.2,
            width: 0.4,
            depth: 1.0,
        });
        let prepared = prepare(&assembly(body)).unwrap();
        let region = &prepared.bodies[0].regions[0];
        assert_eq!(region.gaskets.len(), 1);
        assert_eq!(region.gaskets[0].holes.len(), 1);
    }

    #[test]
    fn mounts_are_claimed_across_regions_and_unclaimed_authored_mounts_are_rejected() {
        let mut body = input(
            CaseKind::Plate,
            vec![
                rectangle(0., 0., 20., 20., false),
                rectangle(30., 0., 20., 20., false),
            ],
        );
        let hole = |id: &str, x| Mount {
            id: id.into(),
            at: Vec2 { x, y: 5. },
            kind: MountKind::Hole,
            hole_diameter: 2.,
            boss_diameter: None,
            height: None,
        };
        let left = hole("left", 5.);
        let right = hole("right", 35.);
        body.body.mounts = Some(vec![left.clone(), right.clone()]);
        let prepared = prepare_body(&body).unwrap();
        assert_eq!(prepared.regions[0].mounts, std::slice::from_ref(&left));
        assert_eq!(prepared.regions[1].mounts, std::slice::from_ref(&right));

        body.body
            .mounts
            .as_mut()
            .unwrap()
            .push(hole("off-body", 25.));
        let error = prepare_body(&body).unwrap_err();
        for fragment in ["case-a", "off-body", "outside the case exterior"] {
            assert!(error.contains(fragment), "{error}");
        }

        body.body.pcb_source = Some(crate::model::CasePcbSource {
            contours: vec![],
            slots: vec![],
        });
        let imported = prepare_body(&body).unwrap();
        assert_eq!(imported.regions[0].mounts, [left]);
        assert_eq!(imported.regions[1].mounts, [right]);
        assert_eq!(imported.body.mounts, body.body.mounts);
    }

    #[test]
    fn rejects_invalid_profile_topologies_at_zero_clearance() {
        let exterior = rectangle(0.0, 0.0, 20.0, 20.0, false);
        let hole = rectangle(3.0, 3.0, 6.0, 6.0, true);
        let crossed = Contour {
            points: [[0., 0.], [8., 8.], [0., 8.], [6., 0.]]
                .map(|[x, y]| Vec2 { x, y })
                .to_vec(),
            hole: false,
        };
        for (label, contours) in [
            ("crossed exterior", vec![crossed]),
            (
                "partially outside hole",
                vec![exterior.clone(), rectangle(18., 4., 3., 6., true)],
            ),
            (
                "touching hole",
                vec![exterior.clone(), rectangle(0., 4., 3., 6., true)],
            ),
            (
                "overlapping holes",
                vec![
                    exterior.clone(),
                    hole.clone(),
                    rectangle(6., 6., 5., 5., true),
                ],
            ),
            (
                "nested holes",
                vec![exterior, hole, rectangle(4., 4., 1., 1., true)],
            ),
        ] {
            let error = prepare(&assembly(input(CaseKind::Plate, contours))).unwrap_err();
            assert!(error.contains("case-a"), "{label}: {error}");
        }
    }

    #[test]
    fn rejects_crossed_openings_and_mounts_inside_holes_while_keeping_edge_merges() {
        let mut body = input(
            CaseKind::Plate,
            vec![
                rectangle(0., 0., 20., 20., false),
                rectangle(8., 8., 4., 4., true),
            ],
        );
        body.body.mounts = Some(
            [("solid", 4., 4.), ("edge-merge", 7.5, 9.)]
                .map(|(id, x, y)| Mount {
                    id: id.into(),
                    at: Vec2 { x, y },
                    kind: MountKind::Boss,
                    hole_diameter: 2.,
                    boss_diameter: Some(4.),
                    height: Some(3.),
                })
                .to_vec(),
        );
        let prepared = prepare(&assembly(body.clone())).unwrap();
        let mounts = &prepared.bodies[0].regions[0].mounts;
        assert_eq!(mounts.len(), 2);

        body.body.mounts.as_mut().unwrap().push(Mount {
            id: "hole".into(),
            at: Vec2 { x: 9., y: 9. },
            kind: MountKind::Hole,
            hole_diameter: 2.,
            boss_diameter: None,
            height: None,
        });
        assert!(
            prepare(&assembly(body.clone()))
                .unwrap_err()
                .contains("hole")
        );

        body.body.mounts.as_mut().unwrap().pop();
        body.body.openings = Some(vec![crate::model::CaseOpening {
            points: [[0., 0.], [8., 8.], [0., 8.], [6., 0.]]
                .map(|[x, y]| Vec2 { x, y })
                .to_vec(),
            z: -1.,
            height: 2.,
        }]);
        assert!(prepare(&assembly(body)).unwrap_err().contains("opening"));
    }

    #[test]
    fn outer_offset_matches_prepare_clearance_path_without_dummy_ir() {
        let outer = rectangle(0.0, 0.0, 30.0, 20.0, false);
        let offset = offset_outer_contours(std::slice::from_ref(&outer), 1.0, "body").unwrap();
        assert_eq!(offset.len(), 1);
        assert!(!offset[0].hole);
        assert_eq!(offset[0].points.len(), 4);
        // Zero amount cleans/groups like `prepare`; an already-clean ring
        // round-trips unchanged, and negative amounts are rejected.
        let same = offset_outer_contours(std::slice::from_ref(&outer), 0.0, "body").unwrap();
        assert_eq!(same, vec![outer.clone()]);
        assert!(
            offset_outer_contours(std::slice::from_ref(&outer), -1.0, "body")
                .unwrap_err()
                .contains("clearance must be non-negative")
        );
        // The direct path agrees with the prepared clearance region outer.
        let mut body = input(CaseKind::Plate, vec![outer]);
        body.body.clearance = 1.0;
        let prepared = prepare(&assembly(body)).unwrap();
        assert_eq!(offset[0].points, prepared.bodies[0].regions[0].outer);
        assert!(offset_outer_contours(&[], 1.0, "body").is_err());
    }

    #[test]
    fn outer_and_hole_grouping_nests_without_revalidation() {
        let outer = rectangle(0.0, 0.0, 40.0, 40.0, false);
        let hole = rectangle(10.0, 10.0, 20.0, 20.0, true);
        let island = rectangle(15.0, 15.0, 10.0, 10.0, false);
        let grouped =
            group_outer_and_holes(&[outer.clone(), hole.clone(), island.clone()], "body").unwrap();
        assert_eq!(grouped.len(), 2);
        let big = grouped
            .iter()
            .find(|(o, _)| o.len() == 4 && area(o) > 1000.0)
            .unwrap();
        assert_eq!(big.1.len(), 1);
        // Cleaning fixes hole winding to clockwise, reversing the CCW input.
        let mut expected_hole = hole.points.clone();
        expected_hole.reverse();
        assert_eq!(big.1[0], expected_hole);
        let small = grouped
            .iter()
            .find(|(o, _)| o.len() == 4 && area(o) < 1000.0)
            .unwrap();
        assert!(small.1.is_empty());
        // Orphan holes error instead of silently becoming solid material.
        let orphan = rectangle(100.0, 100.0, 5.0, 5.0, true);
        assert!(
            group_outer_and_holes(&[outer, orphan], "body")
                .unwrap_err()
                .contains("hole outside its exterior")
        );
    }

    #[test]
    fn rejects_revision_mismatch_empty_assembly_invalid_geometry_and_out_of_range_coordinates() {
        assert!(
            prepare(&CaseAssemblyIR {
                revision: 1,
                bodies: vec![]
            })
            .unwrap_err()
            .contains("at least one body")
        );
        let mut stale = assembly(input(
            CaseKind::Plate,
            vec![rectangle(0.0, 0.0, 10.0, 10.0, false)],
        ));
        stale.bodies[0].revision += 1;
        assert!(prepare(&stale).unwrap_err().contains("stale revision"));
        let mut invalid = input(
            CaseKind::Plate,
            vec![rectangle(0.0, 0.0, 10.0, 10.0, false)],
        );
        invalid.body.thickness = f64::NAN;
        assert!(
            prepare(&assembly(invalid))
                .unwrap_err()
                .contains("thickness")
        );
        let mut out_of_range = input(
            CaseKind::Plate,
            vec![rectangle(2_000_000.0, 0.0, 10.0, 10.0, false)],
        );
        out_of_range.body.clearance = 0.0;
        assert!(
            prepare(&assembly(out_of_range))
                .unwrap_err()
                .contains("out-of-range")
        );
        let mut huge_wall = input(
            CaseKind::Tray,
            vec![rectangle(0.0, 0.0, 100.0, 100.0, false)],
        );
        huge_wall.body.wall_thickness = Some(1.0e300);
        assert!(
            prepare(&assembly(huge_wall))
                .unwrap_err()
                .contains("derived offset exceeds")
        );
    }

    #[test]
    fn prepares_self_contained_ops_body_with_empty_contours_and_validates_pose_and_ops() {
        use boardstudio_contracts::Vec3;
        let rect_ring = ExactRing::from_polygon(&[
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 20.0, y: 0.0 },
            Vec2 { x: 20.0, y: 16.0 },
            Vec2 { x: 0.0, y: 16.0 },
        ]);
        let ops_body = |ops: Vec<BodyOp>, pose: Pose3| CaseIR {
            revision: 7,
            body: CaseBody {
                id: "ops-case".into(),
                name: "Ops Case".into(),
                board_id: "board-a".into(),
                kind: CaseKind::Tray,
                pose,
                ops,
                ..CaseBody::default()
            },
            contours: vec![],
        };
        let valid_ops = vec![
            BodyOp::Extrude {
                id: "base".into(),
                outer: rect_ring.clone(),
                holes: vec![],
                z_min: 0.0,
                z_max: 4.0,
                semantic: None,
            },
            BodyOp::SubtractCone {
                id: "cone".into(),
                at: Vec2 { x: 10.0, y: 8.0 },
                r_bottom: 1.5,
                r_top: 2.5,
                z_min: 0.0,
                z_max: 4.0,
                semantic: None,
            },
        ];

        // Self-contained ops with empty contours prepares cleanly with empty regions.
        let mut rotated = Pose3::translation(10.0, 20.0, 5.0);
        rotated.x_axis = Vec3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        };
        rotated.y_axis = Vec3 {
            x: -1.0,
            y: 0.0,
            z: 0.0,
        };
        let prepared = prepare(&assembly(ops_body(valid_ops.clone(), rotated))).unwrap();
        assert!(prepared.bodies[0].regions.is_empty());
        assert_eq!(prepared.bodies[0].body.ops.len(), 2);
        assert_eq!(prepared.bodies[0].body.pose, rotated);

        // Non-empty contours with ops still prepares regions.
        let mut with_contours = input(
            CaseKind::Plate,
            vec![rectangle(0.0, 0.0, 20.0, 16.0, false)],
        );
        with_contours.body.ops = valid_ops.clone();
        let prepared_regions = prepare(&assembly(with_contours)).unwrap();
        assert_eq!(prepared_regions.bodies[0].regions.len(), 1);

        // Reject reflected (left-handed) Pose3.
        let mut reflected = Pose3::IDENTITY;
        reflected.z_axis.z = -1.0;
        assert!(
            prepare(&assembly(ops_body(valid_ops.clone(), reflected)))
                .unwrap_err()
                .contains("right-handed")
        );

        // Reject non-orthonormal Pose3 (scaled axis & non-orthogonal).
        let mut scaled = Pose3::IDENTITY;
        scaled.x_axis.x = 2.0;
        assert!(
            prepare(&assembly(ops_body(valid_ops.clone(), scaled)))
                .unwrap_err()
                .contains("unit vectors")
        );
        let mut skewed = Pose3::IDENTITY;
        skewed.y_axis = boardstudio_contracts::Vec3 {
            x: 0.1,
            y: (1.0 - 0.01_f64).sqrt(),
            z: 0.0,
        };
        assert!(
            prepare(&assembly(ops_body(valid_ops.clone(), skewed)))
                .unwrap_err()
                .contains("orthogonal")
        );

        // Reject non-finite Pose3 origin.
        let mut bad_origin = Pose3::IDENTITY;
        bad_origin.origin.x = f64::NAN;
        assert!(
            prepare(&assembly(ops_body(valid_ops, bad_origin)))
                .unwrap_err()
                .contains("origin")
        );

        // Reject invalid ops: inverted Z span, equal cone radii, zero rabbet inset, open ring.
        let bad_z = vec![BodyOp::UnionCylinder {
            id: "bad-z".into(),
            at: Vec2 { x: 0.0, y: 0.0 },
            radius: 1.0,
            z_min: 4.0,
            z_max: 2.0,
            semantic: None,
        }];
        assert!(prepare(&assembly(ops_body(bad_z, Pose3::IDENTITY))).is_err());

        let equal_cone = vec![BodyOp::SubtractCone {
            id: "eq-cone".into(),
            at: Vec2 { x: 0.0, y: 0.0 },
            r_bottom: 2.0,
            r_top: 2.0,
            z_min: 0.0,
            z_max: 2.0,
            semantic: None,
        }];
        assert!(prepare(&assembly(ops_body(equal_cone, Pose3::IDENTITY))).is_err());

        let zero_inset = vec![BodyOp::StepRabbet {
            id: "zero-inset".into(),
            ring: rect_ring.clone(),
            z_min: 0.0,
            z_max: 2.0,
            inset: 0.0,
            semantic: None,
        }];
        assert!(prepare(&assembly(ops_body(zero_inset, Pose3::IDENTITY))).is_err());

        // Reject 3D op before any 2.5D base op, and reject 2.5D op after a 3D op.
        let clip_first = vec![BodyOp::ClipPlane {
            id: "early-clip".into(),
            origin: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            normal: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            semantic: None,
        }];
        assert!(
            prepare(&assembly(ops_body(clip_first, Pose3::IDENTITY)))
                .unwrap_err()
                .contains("preceding 2.5D")
        );

        let extrude_after_clip = vec![
            BodyOp::Extrude {
                id: "base".into(),
                outer: rect_ring.clone(),
                holes: vec![],
                z_min: 0.0,
                z_max: 4.0,
                semantic: None,
            },
            BodyOp::ClipPlane {
                id: "clip".into(),
                origin: Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 2.0,
                },
                normal: Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 1.0,
                },
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "late-hole".into(),
                at: Vec2 { x: 10.0, y: 8.0 },
                radius: 1.5,
                z_min: 0.0,
                z_max: 4.0,
                semantic: None,
            },
        ];
        assert!(
            prepare(&assembly(ops_body(extrude_after_clip, Pose3::IDENTITY)))
                .unwrap_err()
                .contains("cannot appear after a 3D op")
        );

        let open_ring = vec![BodyOp::UnionPrism {
            id: "open".into(),
            ring: ExactRing {
                start: Vec2 { x: 0.0, y: 0.0 },
                segments: vec![
                    RingSegment::Line {
                        end: Vec2 { x: 5.0, y: 0.0 },
                    },
                    RingSegment::Line {
                        end: Vec2 { x: 5.0, y: 5.0 },
                    },
                ],
            },
            z_min: 0.0,
            z_max: 2.0,
            allow_exterior: true,
            semantic: None,
        }];
        assert!(prepare(&assembly(ops_body(open_ring, Pose3::IDENTITY))).is_err());
    }
}
