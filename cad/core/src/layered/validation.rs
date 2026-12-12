//! Authored-value validation for layered case construction.
//!
//! Every coordinate, span, and op check lives here so `layered.rs`, `pcb.rs`,
//! and `preview.rs` share one contract before calling planar predicates.
use super::contours::ring::Ring;
use boardstudio_contracts::{
    CaseFeature, CaseKind, CasePcbDrill, MechanicalShape, Mount, Pose3, PreparedCaseIR,
    RingSegment, Vec2,
};

pub(super) fn check_values(
    context: &str,
    values: impl IntoIterator<Item = f64>,
) -> Result<(), String> {
    for value in values {
        if !admissible_coordinate(value) {
            let limit = boardstudio_contracts::MAX_COORDINATE_MM;
            return Err(format!(
                "{context}: value {value} is non-finite or beyond {limit} mm"
            ));
        }
    }
    Ok(())
}

pub(super) fn admissible_coordinate(value: f64) -> bool {
    value.is_finite()
        && value.abs() <= boardstudio_contracts::MAX_COORDINATE_MM.min(f64::from(f32::MAX))
}

pub(super) fn check_points<'a>(
    context: &str,
    points: impl IntoIterator<Item = &'a Vec2>,
) -> Result<(), String> {
    for point in points {
        if ![point.x, point.y].into_iter().all(admissible_coordinate) {
            return Err(format!(
                "{context}: point ({}, {}) is non-finite or beyond {} mm",
                point.x,
                point.y,
                boardstudio_contracts::MAX_COORDINATE_MM
            ));
        }
    }
    Ok(())
}

pub(super) fn check_mount(context: &str, mount: &Mount) -> Result<(), String> {
    let context = format!("{context}, mount '{}'", mount.id);
    check_points(&context, [&mount.at])?;
    check_values(
        &context,
        [mount.hole_diameter]
            .into_iter()
            .chain(mount.boss_diameter)
            .chain(mount.height),
    )
}

pub(super) fn check_pcb_drill(context: &str, drill: &CasePcbDrill) -> Result<(), String> {
    let context = format!("{context}, PCB drill '{}'", drill.id);
    check_points(&context, [&drill.at])?;
    check_values(&context, [drill.diameter])?;
    if !drill.diameter.is_finite() || drill.diameter <= 0. {
        return Err(format!("{context}: diameter must be finite and positive"));
    }
    Ok(())
}

pub(super) fn check_shape(context: &str, shape: &MechanicalShape) -> Result<(), String> {
    match shape {
        MechanicalShape::Line { start, end, width }
        | MechanicalShape::Rectangle { start, end, width }
        | MechanicalShape::Circle {
            center: start,
            end,
            width,
        } => {
            check_points(context, [start, end])?;
            check_values(context, *width)
        }
        MechanicalShape::Arc {
            start,
            mid,
            end,
            angle_degrees,
            width,
        } => {
            check_points(context, [start, end].into_iter().chain(mid))?;
            check_values(context, width.iter().chain(angle_degrees).copied())
        }
        MechanicalShape::Polygon { points, width } => {
            check_points(context, points)?;
            check_values(context, *width)
        }
        MechanicalShape::Drill {
            at,
            size,
            offset,
            rotation_degrees,
            ..
        } => {
            check_points(context, [at, size, offset])?;
            check_values(context, [*rotation_degrees])
        }
    }
}

pub(super) fn check_pose(context: &str, pose: &Pose3) -> Result<(), String> {
    pose.validate()
        .map_err(|error| format!("{context}: {error}"))
}

pub(super) fn check_ring_coordinates(context: &str, ring: &Ring) -> Result<(), String> {
    use cavalier_contours::polyline::PlineSource;
    if let Some(bounds) = ring.extents() {
        check_values(
            context,
            [bounds.min_x, bounds.min_y, bounds.max_x, bounds.max_y],
        )?;
    }
    Ok(())
}

/// Validate authored values before calling planar predicates or building render coordinates.
pub(super) fn check_coordinates(input: &PreparedCaseIR) -> Result<(), String> {
    let body = &input.body;
    let context = "coordinates";
    check_pose(context, &body.pose)?;
    let base = body.z.unwrap_or(0.);
    check_values(
        context,
        [base, body.thickness, body.clearance, base + body.thickness]
            .into_iter()
            .chain(body.wall_height)
            .chain(body.wall_thickness),
    )?;
    if body.kind != CaseKind::Plate {
        check_values(
            context,
            [base + (body.thickness + body.wall_height.unwrap_or(0.))],
        )?;
        if body
            .cavity_corner_radius
            .is_some_and(|radius| !radius.is_finite() || radius <= 0.)
        {
            return Err("cavity corner radius must be finite and positive".into());
        }
    }
    if let Some(gasket) = &body.gasket {
        check_values(
            &format!("{context}, gasket"),
            [gasket.inset, gasket.width, gasket.depth],
        )?;
    }
    for (index, region) in input.regions.iter().enumerate() {
        let context = format!("{context}, region {index}");
        let gaskets = region
            .gaskets
            .iter()
            .flat_map(|g| g.holes.iter().chain([&g.outer]));
        let rings = [&region.outer]
            .into_iter()
            .chain(&region.holes)
            .chain(&region.cavities)
            .chain(gaskets);
        check_points(&context, rings.flatten())?;
        for mount in &region.mounts {
            check_mount(&context, mount)?;
        }
    }
    for mount in body.mounts.iter().flatten() {
        check_mount(context, mount)?;
    }
    for feature in body.features.iter().flatten() {
        let (id, points, z, height) = match feature {
            CaseFeature::SupportPrism {
                id,
                points,
                z,
                height,
            } => (id, points.as_slice(), z, height),
            CaseFeature::PrismPocket {
                id,
                ring,
                z,
                height,
            } => {
                let feature_context = format!("{context}, feature '{id}'");
                check_points(&feature_context, std::iter::once(&ring.start))?;
                for segment in &ring.segments {
                    match segment {
                        RingSegment::Line { end } => check_points(&feature_context, [end])?,
                        RingSegment::Arc { end, center, .. } => {
                            check_points(&feature_context, [end, center])?;
                        }
                    }
                }
                ring.validate()
                    .map_err(|err| format!("{feature_context} invalid ring: {err}"))?;
                check_values(&feature_context, [*z, *height, z + height])?;
                continue;
            }
            CaseFeature::RoundSeat {
                id,
                at,
                z,
                height,
                diameter,
            }
            | CaseFeature::ConicalSeat {
                id,
                at,
                z,
                height,
                diameter,
                ..
            } => {
                check_values(&format!("{context}, feature '{id}'"), [*diameter])?;
                (id, std::slice::from_ref(at), z, height)
            }
        };
        let context = format!("{context}, feature '{id}'");
        check_points(&context, points)?;
        check_values(&context, [*z, *height, z + height])?;
        if let CaseFeature::ConicalSeat { end_diameter, .. } = feature {
            check_values(&context, [*end_diameter])?;
        }
    }
    for (index, opening) in body.openings.iter().flatten().enumerate() {
        let context = format!("{context}, opening-{index}");
        check_points(&context, &opening.points)?;
        check_values(
            &context,
            [opening.z, opening.height, opening.z + opening.height],
        )?;
    }
    if let Some(source) = &body.pcb_source {
        for contour in &source.contours {
            for primitive in &contour.primitives {
                let context = format!(
                    "{context}, PCB contour '{}', primitive '{}'/{}",
                    contour.id, primitive.source_id, primitive.segment_index
                );
                check_shape(&context, &primitive.geometry)?;
                if let Some(support) = &primitive.curve_support {
                    check_points(&context, [&support.center, &support.start_direction])?;
                    check_values(&context, [support.radius_mm, support.sweep_radians])?;
                }
            }
        }
        for slot in &source.slots {
            check_shape(
                &format!("{context}, PCB slot '{}'", slot.id),
                &slot.geometry,
            )?;
        }
        for drill in &source.drills {
            check_pcb_drill(context, drill)?;
        }
    }
    for op in &body.ops {
        op.validate()?;
    }
    Ok(())
}
