//! Layered case and PCB construction. Every operation before topology assembly is planar.
use crate::{ExactModel, MeshBuffers};
use boardstudio_contracts::{
    BodyOp, CaseFeature, CaseKind, ExactRing, FeatureSemantic, MechanicalShape, Mount, MountKind,
    Pose3, PreparedCaseIR, RingSegment, Vec2,
};
use cavalier_contours::polyline::PlineSource;
pub(crate) mod brep;
mod brep3d;
mod contours;
mod pcb;
pub(crate) mod tessellation;
mod topology;
use contours::{Profile, Ring, difference, from_rings, polygon, union};
use std::collections::HashMap;

#[derive(Clone)]
struct Feature {
    id: String,
    ring: Ring,
    low: f64,
    high: f64,
    add: bool,
    cone: Option<([f64; 2], f64, f64)>,
    cutter: Option<Profile>,
}
impl Feature {
    fn radius_at(&self, z: f64) -> f64 {
        self.cone.map_or(0., |(_, r0, r1)| {
            if z == self.high {
                r1
            } else {
                r0 + (r1 - r0) * (z - self.low) / (self.high - self.low)
            }
        })
    }

    fn at(&self, z: f64) -> Ring {
        match self.cone {
            Some((center, _, _)) => circle(center, self.radius_at(z), &self.id),
            None => self.ring.clone(),
        }
    }
}
fn circle(center: [f64; 2], radius: f64, id: &str) -> Ring {
    let mut ring = Ring::new_closed();
    ring.add(center[0] + radius, center[1], 1.0);
    ring.add(center[0] - radius, center[1], 1.0);
    ring.sources
        .fill(Some(contours::Source::Circle(contours::CircleSource {
            id: id.to_owned(),
            center,
            radius,
        })));
    ring
}
fn feature(id: String, ring: Ring, low: f64, height: f64, add: bool) -> Result<Feature, String> {
    let context = format!("Feature '{id}' at z={low}");
    check_values(&context, [low, height, low + height])?;
    check_ring_coordinates(&context, &ring)?;
    if height <= 0. || low + height <= low {
        return Err(format!("Feature '{id}' has invalid height or elevation"));
    }
    contours::validate(&ring).map_err(|e| format!("Feature '{id}': {e}"))?;
    Ok(Feature {
        id,
        ring,
        low,
        high: low + height,
        add,
        cone: None,
        cutter: None,
    })
}
fn circular_feature(
    id: String,
    center: [f64; 2],
    radius: f64,
    low: f64,
    height: f64,
    add: bool,
) -> Result<Feature, String> {
    let ring = circle(center, radius, &id);
    feature(id, ring, low, height, add)
}
fn check_values(context: &str, values: impl IntoIterator<Item = f64>) -> Result<(), String> {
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

fn admissible_coordinate(value: f64) -> bool {
    value.is_finite()
        && value.abs() <= boardstudio_contracts::MAX_COORDINATE_MM.min(f64::from(f32::MAX))
}

fn check_points<'a>(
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

fn check_mount(context: &str, mount: &Mount) -> Result<(), String> {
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

fn check_shape(context: &str, shape: &MechanicalShape) -> Result<(), String> {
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

fn check_exact_ring_points(context: &str, ring: &ExactRing) -> Result<(), String> {
    check_points(context, std::iter::once(&ring.start))?;
    for segment in &ring.segments {
        match segment {
            RingSegment::Line { end } => check_points(context, [end])?,
            RingSegment::Arc { end, center, .. } => check_points(context, [end, center])?,
        }
    }
    Ok(())
}

fn check_pose(context: &str, pose: &Pose3) -> Result<(), String> {
    pose.validate()
        .map_err(|error| format!("{context}: {error}"))
}

fn check_ring_coordinates(context: &str, ring: &Ring) -> Result<(), String> {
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
fn check_coordinates(input: &PreparedCaseIR) -> Result<(), String> {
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
    }
    for op in &body.ops {
        match op {
            BodyOp::Extrude {
                id,
                outer,
                holes,
                z_min,
                z_max,
                ..
            } => {
                let op_ctx = format!("{context}, op '{id}'");
                check_exact_ring_points(&op_ctx, outer)?;
                for hole in holes {
                    check_exact_ring_points(&op_ctx, hole)?;
                }
                check_values(&op_ctx, [*z_min, *z_max])?;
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
                let op_ctx = format!("{context}, op '{id}'");
                check_exact_ring_points(&op_ctx, ring)?;
                check_values(&op_ctx, [*z_min, *z_max])?;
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
                let op_ctx = format!("{context}, op '{id}'");
                check_points(&op_ctx, [at])?;
                check_values(&op_ctx, [*radius, *z_min, *z_max])?;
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
                let op_ctx = format!("{context}, op '{id}'");
                check_points(&op_ctx, [at])?;
                check_values(&op_ctx, [*r_bottom, *r_top, *z_min, *z_max])?;
            }
            BodyOp::StepRabbet {
                id,
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
                let op_ctx = format!("{context}, op '{id}'");
                check_exact_ring_points(&op_ctx, ring)?;
                check_values(&op_ctx, [*z_min, *z_max, *inset])?;
            }
            BodyOp::ClipPlane {
                id, origin, normal, ..
            } => {
                let op_ctx = format!("{context}, op '{id}'");
                check_values(
                    &op_ctx,
                    [origin.x, origin.y, origin.z, normal.x, normal.y, normal.z],
                )?;
            }
            BodyOp::CrossBore {
                id,
                origin,
                axis,
                radius,
                depth,
                ..
            } => {
                let op_ctx = format!("{context}, op '{id}'");
                check_values(
                    &op_ctx,
                    [
                        origin.x, origin.y, origin.z, axis.x, axis.y, axis.z, *radius, *depth,
                    ],
                )?;
            }
        }
    }
    Ok(())
}
/// Minimum solid material between a blind bore end and an exterior face (mm).
const MIN_BLIND_ROOF_MM: f64 = 1.5;

/// Seat semantics whose bores terminate blind inside the receiver stock.
fn is_blind_receiver_semantic(semantic: FeatureSemantic) -> bool {
    matches!(
        semantic,
        FeatureSemantic::HeatSetInsert
            | FeatureSemantic::HeatSetInsertLead
            | FeatureSemantic::TappedHole
    )
}

/// A support prism borrowed from the case body: identity, polygon, base elevation, height.
type SupportOwner<'a> = (&'a str, &'a [Vec2], f64, f64);

/// Builds prepared case geometry without general 3D Booleans.
pub(crate) fn build_layered_case(input: &PreparedCaseIR) -> Result<ExactModel, String> {
    (|| {
        check_coordinates(input)?;
        let model = if !input.body.ops.is_empty() {
            build_ops(input)?
        } else if input.body.pcb_source.is_some() {
            pcb::build(input)?
        } else {
            build_regions(input)?
        };
        Ok(model.with_pose(input.body.pose))
    })()
    .map_err(|error: String| format!("Case body '{}': {error}", input.body.id))
}

fn has_legacy_features(input: &PreparedCaseIR) -> bool {
    let body = &input.body;
    body.pcb_source.is_some()
        || body.gasket.is_some()
        || body.features.as_ref().is_some_and(|f| !f.is_empty())
        || body.openings.as_ref().is_some_and(|o| !o.is_empty())
        || body.mounts.as_ref().is_some_and(|m| !m.is_empty())
        || input
            .regions
            .iter()
            .any(|r| !r.mounts.is_empty() || !r.cavities.is_empty() || !r.gaskets.is_empty())
}

fn is_pure_flat_sheet(input: &PreparedCaseIR) -> bool {
    if input.body.kind != CaseKind::Plate || has_legacy_features(input) {
        return false;
    }
    match input.body.ops.as_slice() {
        [] => !input.regions.is_empty(),
        [BodyOp::Extrude { outer, holes, .. }] => std::iter::once(outer)
            .chain(holes)
            .flat_map(|ring| &ring.segments)
            .all(|segment| matches!(segment, RingSegment::Line { .. })),
        _ => false,
    }
}

pub(super) fn preview_flat_sheet_mesh(
    input: &PreparedCaseIR,
) -> Result<Option<MeshBuffers>, String> {
    if !is_pure_flat_sheet(input) {
        return Ok(None);
    }
    let body = &input.body;
    let preview = || {
        check_coordinates(input)?;
        let pose = (!body.pose.is_identity()).then_some(body.pose);
        let mut mesh = MeshBuffers::default();
        let mut append = |outer: Vec<[f64; 2]>, holes: Vec<Vec<[f64; 2]>>, low, high| {
            let (outer, holes) =
                boardstudio_contracts::normalize_case_profile_region(&outer, &holes)
                    .map_err(|error| format!("case profile {error}"))?;
            // Retain the exact path's f64 contour checks and vertex cleanup.
            let profile = contours::from_normalized_region(&outer, &holes)?;
            for region in &profile {
                let points = |ring: &Ring| {
                    ring.iter_vertexes()
                        .map(|point| spade::Point2::new(point.x, point.y))
                        .collect::<Vec<_>>()
                };
                let rings = std::iter::once(points(region.outer()))
                    .chain(region.holes().iter().map(|hole| {
                        let mut points = points(hole);
                        points.reverse();
                        points
                    }))
                    .collect();
                match tessellation::append_sheet(&mut mesh, rings, low, high, pose) {
                    Ok(()) => {}
                    Err(tessellation::CapError::Constraint(_)) => return Ok(false),
                    Err(tessellation::CapError::Invalid(error)) => return Err(error),
                }
            }
            Ok(true)
        };
        if let [
            BodyOp::Extrude {
                id,
                outer,
                holes,
                z_min,
                z_max,
                ..
            },
        ] = body.ops.as_slice()
        {
            if id.is_empty() {
                return Err("Op id must not be empty".into());
            }
            check_op_span(id, *z_min, *z_max)?;
            // Match exact Extrude's closure tolerance before normalizing its linear rings.
            let vertices = |ring, id: &str, hole| -> Result<Vec<_>, String> {
                Ok(contours::exact_ring_to_ring(ring, id, hole)?
                    .iter_vertexes()
                    .map(|p| [p.x, p.y])
                    .collect())
            };
            let outer = vertices(outer, id, false)?;
            let holes = holes
                .iter()
                .enumerate()
                .map(|(index, ring)| vertices(ring, &format!("{id}:hole{index}"), true))
                .collect::<Result<Vec<_>, _>>()?;
            // Leave ambiguous cap geometry and its diagnostics to the exact builder.
            if !matches!(append(outer, holes, *z_min, *z_max), Ok(true)) {
                return Ok(None);
            }
        } else {
            let (low, _, total) = body_dimensions(input)?;
            let high = low + total;
            let points = |ring: &[Vec2]| ring.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>();
            for region in &input.regions {
                if !append(
                    points(&region.outer),
                    region.holes.iter().map(|hole| points(hole)).collect(),
                    low,
                    high,
                )? {
                    return Ok(None);
                }
            }
        }
        Ok(Some(mesh))
    };
    preview().map_err(|error: String| format!("Case body '{}': {error}", body.id))
}

fn body_dimensions(input: &PreparedCaseIR) -> Result<(f64, f64, f64), String> {
    let body = &input.body;
    let base = body.z.unwrap_or(0.);
    let wall = if body.kind == CaseKind::Plate {
        0.
    } else {
        body.wall_height.unwrap_or(0.)
    };
    let total = body.thickness + wall;
    if !base.is_finite()
        || !body.thickness.is_finite()
        || body.thickness <= 0.
        || !wall.is_finite()
        || wall < 0.
        || !(base + total).is_finite()
        || base + total <= base
    {
        return Err(format!(
            "Case body '{}' has invalid height or elevation",
            body.id
        ));
    }
    Ok((base, wall, total))
}

fn build_regions(input: &PreparedCaseIR) -> Result<ExactModel, String> {
    if input.regions.is_empty() {
        return Err("Case requires at least one prepared region".into());
    }
    let body = &input.body;
    let (base, wall, total) = body_dimensions(input)?;
    // Blind receiver seats (heat-set inserts, tapped holes) terminate inside the
    // stock: their mount drills stay bounded to the seat bore instead of punching
    // through the far exterior face.
    let blind_seats: Vec<(&str, f64, f64, f64, f64)> = body
        .features
        .iter()
        .flatten()
        .filter_map(|item| {
            let (id, at, z, height) = match item {
                CaseFeature::RoundSeat {
                    id, at, z, height, ..
                } => (id, at, z, height),
                CaseFeature::ConicalSeat {
                    id, at, z, height, ..
                } => (id, at, z, height),
                CaseFeature::SupportPrism { .. } => return None,
            };
            body.feature_semantics
                .get(id)
                .copied()
                .filter(|semantic| is_blind_receiver_semantic(*semantic))
                .map(|_| (id.as_str(), at.x, at.y, *z, *z + *height))
        })
        .collect();
    for (id, _, _, lo, hi) in &blind_seats {
        let bottom_roof = *lo - base;
        let top_roof = base + total - *hi;
        let roof = match body.effective_role() {
            boardstudio_contracts::BodyRole::TopCase => top_roof,
            boardstudio_contracts::BodyRole::BottomCase => bottom_roof,
            _ => bottom_roof.max(top_roof),
        };
        if !roof.is_finite() || roof < MIN_BLIND_ROOF_MM {
            return Err(format!(
                "Blind seat '{id}' leaves only {roof:.2} mm of solid roof; blind receivers \
                 require at least {MIN_BLIND_ROOF_MM:.2} mm before an exterior face."
            ));
        }
    }
    let normalized = input
        .regions
        .iter()
        .enumerate()
        .map(|(index, region)| {
            let outer: Vec<_> = region.outer.iter().map(|p| [p.x, p.y]).collect();
            let holes: Vec<Vec<_>> = region
                .holes
                .iter()
                .map(|hole| hole.iter().map(|p| [p.x, p.y]).collect())
                .collect();
            boardstudio_contracts::normalize_case_profile_region(&outer, &holes)
                .map_err(|error| format!("Region {index}: case profile {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut support_owners: Vec<Vec<SupportOwner<'_>>> = vec![Vec::new(); input.regions.len()];
    for item in body.features.iter().flatten() {
        if let CaseFeature::SupportPrism {
            id,
            points,
            z,
            height,
        } = item
        {
            let coords: Vec<_> = points.iter().map(|p| [p.x, p.y]).collect();
            if boardstudio_contracts::support_polygon_has_self_intersection(&coords) {
                return Err(format!(
                    "Support '{id}' polygon must not self-intersect or self-touch"
                ));
            }
            let mut owner = None;
            for (region_index, (exterior, _)) in normalized.iter().enumerate() {
                if boardstudio_contracts::support_polygon_outside_area_below_owner_cutoff(
                    &coords, exterior,
                )
                .map_err(|e| format!("Region {region_index}, support '{id}' at z={z}: {e}"))?
                {
                    if owner.is_some() {
                        return Err(format!(
                            "Support '{id}' must remain inside exactly one case exterior"
                        ));
                    }
                    owner = Some(region_index);
                }
            }
            let Some(owner) = owner else {
                return Err(format!(
                    "Support '{id}' must remain inside exactly one case exterior"
                ));
            };
            support_owners[owner].push((id.as_str(), points.as_slice(), *z, *height));
        }
    }
    let mut model = ExactModel::empty();
    for (region_index, region) in input.regions.iter().enumerate() {
        let (outer, holes) = &normalized[region_index];
        let initial = contours::from_normalized_region(outer, holes)
            .map_err(|error| format!("Region {region_index}: {error}"))?;
        let mut features = Vec::new();
        if body.kind != CaseKind::Plate {
            let cavity_z = if body.kind == CaseKind::Tray {
                base + body.thickness
            } else {
                base
            };
            for (i, c) in region.cavities.iter().enumerate() {
                features.push(feature(
                    format!("cavity-{i}"),
                    contours::cavity_polygon(c, body.cavity_corner_radius)?,
                    cavity_z,
                    wall,
                    false,
                )?);
            }
            for (i, g) in region.gaskets.iter().enumerate() {
                let depth = body
                    .gasket
                    .as_ref()
                    .ok_or("Prepared gasket has no body gasket dimensions")?
                    .depth;
                let z = if body.kind == CaseKind::Tray {
                    base + total - depth
                } else {
                    base
                };
                let fillet = body.gasket.as_ref().and_then(|gasket| {
                    body.cavity_corner_radius
                        .filter(|radius| gasket.width > 2. * radius)
                });
                let mut gasket = feature(
                    format!("gasket-{i}"),
                    contours::cavity_polygon(&g.outer, fillet)?,
                    z,
                    depth,
                    false,
                )?;
                let mut cutter = from_rings(vec![(gasket.ring.clone(), true)])?;
                for hole in &g.holes {
                    cutter = difference(&cutter, &contours::cavity_polygon(hole, fillet)?)
                        .map_err(|error| format!("Gasket 'gasket-{i}': {error}"))?;
                }
                gasket.cutter = Some(cutter);
                features.push(gasket);
            }
        }
        // Preserve authored interleaving; cuts may otherwise widen a later boss hole.
        for m in &region.mounts {
            let mut hole_low = base;
            let mut hole_high = base + total;
            if m.kind == MountKind::Boss {
                let height = m
                    .height
                    .ok_or_else(|| format!("Boss '{}' has no height", m.id))?;
                let diameter = m
                    .boss_diameter
                    .ok_or_else(|| format!("Boss '{}' has no diameter", m.id))?;
                // A case boss must be wider than its hole, matching core's case preparation.
                if !diameter.is_finite() || diameter <= m.hole_diameter {
                    return Err(format!("Boss '{}' must be wider than its hole", m.id));
                }
                let z = if body.kind == CaseKind::Lid {
                    base + wall - height
                } else {
                    base + body.thickness
                };
                hole_low = hole_low.min(z);
                hole_high = hole_high.max(z + height);
                features.push(circular_feature(
                    m.id.clone(),
                    [m.at.x, m.at.y],
                    diameter / 2.,
                    z,
                    height,
                    true,
                )?);
            }
            if !m.hole_diameter.is_finite() || m.hole_diameter <= 0. {
                return Err(format!("Mount '{}' has invalid diameter", m.id));
            }
            // Blind receivers terminate in their bounded seat bore; skip the
            // full-height drill so it never breaks the far exterior face.
            let blind = blind_seats
                .iter()
                .any(|(_, x, y, _, _)| (*x - m.at.x).abs() < 1e-9 && (*y - m.at.y).abs() < 1e-9);
            if blind {
                continue;
            }
            let mut hole = circular_feature(
                m.id.clone(),
                [m.at.x, m.at.y],
                m.hole_diameter / 2.,
                hole_low,
                hole_high - hole_low,
                false,
            )?;
            hole.high = hole_high;
            features.push(hole);
        }
        for &(id, points, z, height) in &support_owners[region_index] {
            features.push(feature(id.to_owned(), polygon(points)?, z, height, true)?);
        }
        for item in body.features.iter().flatten() {
            match item {
                CaseFeature::RoundSeat {
                    id,
                    at,
                    z,
                    height,
                    diameter,
                } => {
                    if !diameter.is_finite() || *diameter <= 0. {
                        return Err(format!("Seat '{id}' has invalid diameter"));
                    }
                    features.push(circular_feature(
                        id.clone(),
                        [at.x, at.y],
                        diameter / 2.,
                        *z,
                        *height,
                        false,
                    )?);
                }
                CaseFeature::ConicalSeat {
                    id,
                    at,
                    z,
                    height,
                    diameter,
                    end_diameter,
                } => {
                    if !diameter.is_finite()
                        || !end_diameter.is_finite()
                        || *end_diameter <= 0.
                        || diameter <= end_diameter
                    {
                        return Err(format!("Conical seat '{id}' has invalid dimensions"));
                    }
                    let mut f = circular_feature(
                        id.clone(),
                        [at.x, at.y],
                        diameter / 2.,
                        *z,
                        *height,
                        false,
                    )?;
                    f.cone = Some(([at.x, at.y], diameter / 2., end_diameter / 2.));
                    features.push(f);
                }
                CaseFeature::SupportPrism { .. } => {}
            }
        }
        let before_openings = features.len();
        for (i, o) in body.openings.iter().flatten().enumerate() {
            features.push(feature(
                format!("opening-{i}"),
                polygon(&o.points)?,
                o.z,
                o.height,
                false,
            )?);
        }
        let (heights, [base, top]) = snap_heights([base, base + total], &mut features);
        let frame = contours::frame(
            initial
                .iter()
                .flat_map(|r| std::iter::once(r.outer()).chain(r.holes().iter()))
                .chain(features.iter().map(|f| &f.ring)),
        )?;
        let apply_features = |mut p: Profile,
                              low: f64,
                              high: f64,
                              z: f64,
                              slice: &[Feature]|
         -> Result<Profile, String> {
            for f in slice {
                if !(low >= f.low && high <= f.high) {
                    continue;
                }
                if f.cone.is_some() {
                    contours::check_contained_cone(&p, f, low, high)
                        .map_err(|e| format!("Conical seat '{}': {e}", f.id))?;
                }
                p = if let Some(cutter) = &f.cutter {
                    contours::subtract_profile(&p, cutter, &frame)
                } else if f.add {
                    union(&p, &f.at(z), &frame)
                } else {
                    difference(&p, &f.at(z))
                }
                .map_err(|e| format!("Region {region_index}, feature '{}' at z={z}: {e}", f.id))?;
            }
            Ok(p)
        };
        let mut bands = Vec::with_capacity(heights.len() - 1);
        let mut before = Vec::new();
        let check_before = before_openings != features.len() && !body.allow_multi_shell;
        let mut profiles = HashMap::<(bool, Vec<bool>), Profile>::new();
        for window in heights.windows(2) {
            let [low, high] = [window[0], window[1]];
            let has_initial = low >= base && high <= top;
            let active: Vec<_> = features
                .iter()
                .map(|f| low >= f.low && high <= f.high)
                .collect();
            let (active_before, active_openings) = active.split_at(before_openings);
            let (before_features, openings) = features.split_at(before_openings);
            let has_cone = before_features
                .iter()
                .zip(active_before)
                .any(|(f, &active)| active && f.cone.is_some());
            let base_profile = || if has_initial { initial.clone() } else { vec![] };
            let mut profile_at = |z, base: Profile, slice, mask: &[bool]| {
                // Cone containment and radii both depend on this band's endpoints.
                if has_cone || !mask.iter().any(|&active| active) {
                    return apply_features(base, low, high, z, slice);
                }
                match profiles.entry((has_initial, mask.to_vec())) {
                    std::collections::hash_map::Entry::Occupied(entry) => Ok(entry.get().clone()),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let profile = apply_features(base, low, high, z, slice)?;
                        Ok(entry.insert(profile).clone())
                    }
                }
            };
            let lower_before = profile_at(low, base_profile(), before_features, active_before)?;
            let upper_before = if has_cone {
                apply_features(base_profile(), low, high, high, before_features)?
            } else {
                lower_before.clone()
            };
            if check_before {
                let mut active = active.clone();
                active[before_openings..].fill(false);
                before.push(topology::Band {
                    low,
                    high,
                    initial: has_initial,
                    active,
                    lower: lower_before.clone(),
                    upper: upper_before.clone(),
                });
            }
            let (lower, upper) = if active_openings.iter().any(|&active| active) {
                if has_cone {
                    for cone in before_features
                        .iter()
                        .zip(active_before)
                        .filter_map(|(f, &active)| (active && f.cone.is_some()).then_some(f))
                    {
                        for (opening, _) in openings
                            .iter()
                            .zip(active_openings)
                            .filter(|&(_, active)| *active)
                        {
                            contours::check_cone_opening(cone, opening, low, high)
                                .map_err(|error| format!("Region {region_index}: {error}"))?;
                        }
                    }
                }
                let lower = profile_at(low, lower_before, openings, &active)?;
                let upper = if has_cone {
                    apply_features(upper_before, low, high, high, openings)?
                } else {
                    lower.clone()
                };
                (lower, upper)
            } else {
                (lower_before, upper_before)
            };
            bands.push(topology::Band {
                low,
                high,
                initial: has_initial,
                active,
                lower,
                upper,
            });
        }
        if !body.allow_multi_shell
            && !before.is_empty()
            && topology::assemble(&before, &features, &frame)?.shells.len() != 1
        {
            return Err(format!(
                "Region {region_index}: features leave disconnected material before openings"
            ));
        }
        let built = topology::assemble(&bands, &features, &frame).map_err(|error| {
            let ids = features
                .iter()
                .map(|feature| feature.id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!("Region {region_index}, features [{ids}]: {error}")
        })?;
        if !body.allow_multi_shell
            && before_openings == features.len()
            && !features.is_empty()
            && built.shells.len() != 1
        {
            return Err(format!(
                "Region {region_index}: features leave disconnected material"
            ));
        }
        model.regions.push(built);
    }
    if model.shells().next().is_none() {
        return Err("Layered case has no material".into());
    }
    Ok(model)
}

enum PreparedOp {
    UnionProfile(Profile),
    UnionRing(Ring),
    SubtractRing(Ring),
    SubtractCone,
    PendingRabbet {
        ring: Ring,
        inner: Profile,
        inset: f64,
    },
    SubtractProfile(Profile),
}

fn check_op_span(id: &str, z_min: f64, z_max: f64) -> Result<(), String> {
    if !admissible_coordinate(z_min) || !admissible_coordinate(z_max) || z_max <= z_min {
        return Err(format!("Op '{id}' has invalid Z span ({z_min}..{z_max})"));
    }
    Ok(())
}

fn build_ops(input: &PreparedCaseIR) -> Result<ExactModel, String> {
    let body = &input.body;
    let ops = &body.ops;
    if ops.is_empty() {
        return Err("Case body has no ops".into());
    }
    if has_legacy_features(input) {
        return Err(
            "Case body cannot combine BodyOp ops with legacy features, openings, mounts, gasket, or pcb_source"
                .into(),
        );
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    fn op_id(op: &BodyOp) -> &str {
        match op {
            BodyOp::Extrude { id, .. }
            | BodyOp::UnionPrism { id, .. }
            | BodyOp::SubtractPrism { id, .. }
            | BodyOp::UnionCylinder { id, .. }
            | BodyOp::SubtractCylinder { id, .. }
            | BodyOp::SubtractCone { id, .. }
            | BodyOp::StepRabbet { id, .. }
            | BodyOp::ClipPlane { id, .. }
            | BodyOp::CrossBore { id, .. } => id.as_str(),
        }
    }
    let is_3d_op = |op: &BodyOp| matches!(op, BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. });
    for op in ops {
        let id = op_id(op);
        if id.is_empty() {
            return Err("Op id must not be empty".into());
        }
        if !seen_ids.insert(id) {
            return Err(format!("Duplicate op id '{id}'"));
        }
    }
    let split = ops.iter().position(is_3d_op).unwrap_or(ops.len());
    if split == 0 {
        return Err(format!(
            "Op '{}' requires a base solid before 3D B-rep operations",
            op_id(&ops[0])
        ));
    }
    if let Some(after) = ops[split..].iter().find(|op| !is_3d_op(op)) {
        return Err(format!(
            "2.5D op '{}' cannot follow 3D B-rep operations",
            op_id(after)
        ));
    }
    let (layered_ops, trailing_3d_ops) = ops.split_at(split);

    let mut features = Vec::with_capacity(layered_ops.len());
    let mut prepared_ops = Vec::with_capacity(layered_ops.len());
    let mut spans = Vec::with_capacity(layered_ops.len());
    let mut frame_rings = Vec::new();
    let mut extrude_outer_rings = Vec::new();
    let mut constrained_unions = Vec::new();

    for op in layered_ops {
        match op {
            BodyOp::Extrude {
                id,
                outer,
                holes,
                z_min,
                z_max,
                ..
            } => {
                if id.is_empty() {
                    return Err("Op id must not be empty".into());
                }
                check_op_span(id, *z_min, *z_max)?;
                let outer_ring = contours::exact_ring_to_ring(outer, id, false)?;
                frame_rings.push(outer_ring.clone());
                extrude_outer_rings.push(outer_ring.clone());
                let mut rings = Vec::with_capacity(1 + holes.len());
                rings.push((outer_ring.clone(), true));
                for (h_idx, hole) in holes.iter().enumerate() {
                    let h = contours::exact_ring_to_ring(hole, &format!("{id}:hole{h_idx}"), true)?;
                    frame_rings.push(h.clone());
                    rings.push((h, false));
                }
                let profile = from_rings(rings).map_err(|e| format!("Extrude '{id}': {e}"))?;
                features.push(Feature {
                    id: id.clone(),
                    ring: outer_ring,
                    low: *z_min,
                    high: *z_max,
                    add: true,
                    cone: None,
                    cutter: None,
                });
                prepared_ops.push(PreparedOp::UnionProfile(profile));
                spans.push([*z_min, *z_max]);
            }
            BodyOp::UnionPrism {
                id,
                ring,
                z_min,
                z_max,
                allow_exterior,
                ..
            } => {
                if id.is_empty() {
                    return Err("Op id must not be empty".into());
                }
                check_op_span(id, *z_min, *z_max)?;
                let ring = contours::exact_ring_to_ring(ring, id, false)?;
                frame_rings.push(ring.clone());
                if !allow_exterior {
                    constrained_unions.push((id.clone(), ring.clone()));
                }
                features.push(Feature {
                    id: id.clone(),
                    ring: ring.clone(),
                    low: *z_min,
                    high: *z_max,
                    add: true,
                    cone: None,
                    cutter: None,
                });
                prepared_ops.push(PreparedOp::UnionRing(ring));
                spans.push([*z_min, *z_max]);
            }
            BodyOp::SubtractPrism {
                id,
                ring,
                z_min,
                z_max,
                ..
            } => {
                if id.is_empty() {
                    return Err("Op id must not be empty".into());
                }
                check_op_span(id, *z_min, *z_max)?;
                let ring = contours::exact_ring_to_ring(ring, id, false)?;
                frame_rings.push(ring.clone());
                features.push(Feature {
                    id: id.clone(),
                    ring: ring.clone(),
                    low: *z_min,
                    high: *z_max,
                    add: false,
                    cone: None,
                    cutter: None,
                });
                prepared_ops.push(PreparedOp::SubtractRing(ring));
                spans.push([*z_min, *z_max]);
            }
            BodyOp::UnionCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                if id.is_empty() {
                    return Err("Op id must not be empty".into());
                }
                check_op_span(id, *z_min, *z_max)?;
                if !radius.is_finite() || *radius <= contours::POSITION_EPS {
                    return Err(format!("UnionCylinder '{id}' radius must be positive"));
                }
                let ring = circle([at.x, at.y], *radius, id);
                contours::validate(&ring).map_err(|e| format!("UnionCylinder '{id}': {e}"))?;
                frame_rings.push(ring.clone());
                features.push(Feature {
                    id: id.clone(),
                    ring: ring.clone(),
                    low: *z_min,
                    high: *z_max,
                    add: true,
                    cone: None,
                    cutter: None,
                });
                prepared_ops.push(PreparedOp::UnionRing(ring));
                spans.push([*z_min, *z_max]);
            }
            BodyOp::SubtractCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                if id.is_empty() {
                    return Err("Op id must not be empty".into());
                }
                check_op_span(id, *z_min, *z_max)?;
                if !radius.is_finite() || *radius <= contours::POSITION_EPS {
                    return Err(format!("SubtractCylinder '{id}' radius must be positive"));
                }
                let ring = circle([at.x, at.y], *radius, id);
                contours::validate(&ring).map_err(|e| format!("SubtractCylinder '{id}': {e}"))?;
                frame_rings.push(ring.clone());
                features.push(Feature {
                    id: id.clone(),
                    ring: ring.clone(),
                    low: *z_min,
                    high: *z_max,
                    add: false,
                    cone: None,
                    cutter: None,
                });
                prepared_ops.push(PreparedOp::SubtractRing(ring));
                spans.push([*z_min, *z_max]);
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
                if id.is_empty() {
                    return Err("Op id must not be empty".into());
                }
                check_op_span(id, *z_min, *z_max)?;
                if !r_bottom.is_finite()
                    || !r_top.is_finite()
                    || *r_bottom <= contours::POSITION_EPS
                    || *r_top <= contours::POSITION_EPS
                    || *r_bottom == *r_top
                {
                    return Err(format!(
                        "SubtractCone '{id}' requires positive distinct r_bottom and r_top"
                    ));
                }
                let max_ring = circle([at.x, at.y], r_bottom.max(*r_top), id);
                let min_ring = circle([at.x, at.y], r_bottom.min(*r_top), id);
                contours::validate(&max_ring).map_err(|e| format!("SubtractCone '{id}': {e}"))?;
                contours::validate(&min_ring).map_err(|e| format!("SubtractCone '{id}': {e}"))?;
                frame_rings.push(max_ring.clone());
                features.push(Feature {
                    id: id.clone(),
                    ring: max_ring,
                    low: *z_min,
                    high: *z_max,
                    add: false,
                    cone: Some(([at.x, at.y], *r_bottom, *r_top)),
                    cutter: None,
                });
                prepared_ops.push(PreparedOp::SubtractCone);
                spans.push([*z_min, *z_max]);
            }
            BodyOp::StepRabbet {
                id,
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
                if id.is_empty() {
                    return Err("Op id must not be empty".into());
                }
                check_op_span(id, *z_min, *z_max)?;
                if !inset.is_finite() || *inset == 0.0 {
                    return Err(format!(
                        "StepRabbet '{id}' inset must be finite and non-zero"
                    ));
                }
                let ring = contours::exact_ring_to_ring(ring, id, false)?;
                let inner = contours::offset_ring(&ring, -inset.abs(), id)?;
                if inner.is_empty() {
                    return Err(format!(
                        "StepRabbet '{id}' inset {inset} collapses the contour"
                    ));
                }
                frame_rings.push(ring.clone());
                for region in &inner {
                    frame_rings.push(region.outer().clone());
                }
                features.push(Feature {
                    id: id.clone(),
                    ring: ring.clone(),
                    low: *z_min,
                    high: *z_max,
                    add: false,
                    cone: None,
                    cutter: None,
                });
                prepared_ops.push(PreparedOp::PendingRabbet {
                    ring,
                    inner,
                    inset: *inset,
                });
                spans.push([*z_min, *z_max]);
            }
            BodyOp::ClipPlane { id, .. } | BodyOp::CrossBore { id, .. } => {
                return Err(format!(
                    "3D op '{id}' cannot appear inside 2.5D layered ops"
                ));
            }
        }
    }

    let heights = snap_spans(&mut spans, false);
    for (feature, &[low, high]) in features.iter_mut().zip(&spans) {
        if high <= low {
            return Err(format!("Op '{}' has collapsed Z span", feature.id));
        }
        feature.low = low;
        feature.high = high;
    }
    let frame = contours::frame(frame_rings.iter())?;

    // Constrained unions (`allow_exterior == false`) must stay inside the 2D footprint
    // formed by the union of all `Extrude` outers in this body.
    if !constrained_unions.is_empty() {
        if extrude_outer_rings.is_empty() {
            return Err(format!(
                "UnionPrism '{}' with allow_exterior=false requires at least one Extrude op",
                constrained_unions[0].0
            ));
        }
        let mut extrude_outers = Vec::new();
        for outer in &extrude_outer_rings {
            extrude_outers = union(&extrude_outers, outer, &frame)?;
        }
        for (id, ring) in constrained_unions {
            let prism = from_rings(vec![(ring, true)])?;
            if !contours::subtract_profile(&prism, &extrude_outers, &frame)?.is_empty() {
                return Err(format!(
                    "UnionPrism '{id}' extends outside body exterior with allow_exterior=false"
                ));
            }
        }
    }

    for (op, feature) in prepared_ops.iter_mut().zip(features.iter_mut()) {
        if let PreparedOp::PendingRabbet { ring, inner, inset } = op {
            let cutter = if *inset > 0.0 {
                let base = from_rings(vec![(ring.clone(), true)])?;
                contours::subtract_profile(&base, inner, &frame)?
            } else {
                inner.clone()
            };
            feature.cutter = Some(cutter.clone());
            *op = PreparedOp::SubtractProfile(cutter);
        }
    }

    let mut bands: Vec<topology::Band> = Vec::with_capacity(heights.len().saturating_sub(1));
    let mut profiles = HashMap::<Vec<bool>, usize>::new();
    for window in heights.windows(2) {
        let [low, high] = [window[0], window[1]];
        let active: Vec<bool> = features
            .iter()
            .map(|f| low >= f.low && high <= f.high)
            .collect();
        let has_cone = features
            .iter()
            .zip(&active)
            .any(|(f, &is_active)| is_active && f.cone.is_some());
        let lower = if has_cone {
            apply_ops(low, high, low, &prepared_ops, &features, &active, &frame)?
        } else if let Some(&index) = profiles.get(&active) {
            bands[index].lower.clone()
        } else {
            let profile = apply_ops(low, high, low, &prepared_ops, &features, &active, &frame)?;
            profiles.insert(active.clone(), bands.len());
            profile
        };
        let upper = if has_cone {
            apply_ops(low, high, high, &prepared_ops, &features, &active, &frame)?
        } else {
            lower.clone()
        };
        bands.push(topology::Band {
            low,
            high,
            initial: false,
            active,
            lower,
            upper,
        });
    }

    let mut built = topology::assemble(&bands, &features, &frame)?;
    if built.shells.is_empty() {
        return Err("Layered case has no material".into());
    }
    if !input.body.allow_multi_shell && built.shells.len() != 1 {
        return Err(format!(
            "Ops produce {} disconnected shells while allow_multi_shell is false",
            built.shells.len()
        ));
    }
    for op in trailing_3d_ops {
        built = brep3d::apply_op(built, op)?;
        if built.shells.is_empty() {
            return Err("Layered case has no material".into());
        }
        if !input.body.allow_multi_shell && built.shells.len() != 1 {
            return Err(format!(
                "Ops produce {} disconnected shells while allow_multi_shell is false",
                built.shells.len()
            ));
        }
    }
    Ok(ExactModel::from_region(built))
}

fn apply_ops(
    low: f64,
    high: f64,
    z: f64,
    ops: &[PreparedOp],
    features: &[Feature],
    active: &[bool],
    frame: &Ring,
) -> Result<Profile, String> {
    let mut p = Vec::new();
    for ((op, f), &is_active) in ops.iter().zip(features).zip(active) {
        if !is_active {
            continue;
        }
        p = match op {
            PreparedOp::UnionProfile(profile) => contours::union_profile(&p, profile, frame),
            PreparedOp::UnionRing(ring) => union(&p, ring, frame),
            PreparedOp::SubtractRing(ring) => difference(&p, ring),
            PreparedOp::SubtractCone => {
                contours::check_contained_cone(&p, f, low, high)
                    .map_err(|e| format!("SubtractCone '{}': {e}", f.id))?;
                difference(&p, &f.at(z))
            }
            PreparedOp::SubtractProfile(cutter) => contours::subtract_profile(&p, cutter, frame),
            PreparedOp::PendingRabbet { .. } => {
                return Err(format!("StepRabbet '{}' was not finalized", f.id));
            }
        }
        .map_err(|e| format!("Op '{}' at z={z}: {e}", f.id))?;
    }
    Ok(p)
}

const Z_EPS: f64 = 1e-7;

fn snap_spans(spans: &mut [[f64; 2]], preserve_first: bool) -> Vec<f64> {
    let mut levels: Vec<_> = spans
        .iter()
        .enumerate()
        .flat_map(|(span, &[low, high])| [(low, span, 0), (high, span, 1)])
        .collect();
    levels.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    let mut heights = Vec::new();
    let mut remaining = levels.as_slice();
    while let Some(&(first, _, _)) = remaining.first() {
        let mut count = 0;
        for group in remaining.chunk_by(|a, b| a.0 == b.0) {
            if group[0].0 - first > Z_EPS
                || group
                    .iter()
                    .any(|&(_, span, end)| end == 1 && spans[span][0] >= first)
            {
                // Distinct ends of an authored positive span cannot share a level.
                break;
            }
            count += group.len();
        }
        let (cluster, rest) = remaining.split_at(count);
        remaining = rest;
        let level = if preserve_first {
            // Preserve the authored body bounds when a feature ends at nearly the same height.
            cluster
                .iter()
                .find(|&&(_, span, _)| span == 0)
                .map_or(first, |entry| entry.0)
        } else {
            first
        };
        heights.push(level);
        for &(_, span, end) in cluster {
            spans[span][end] = level;
        }
    }
    heights
}

fn snap_heights(body: [f64; 2], features: &mut [Feature]) -> (Vec<f64>, [f64; 2]) {
    let mut spans = vec![body];
    spans.extend(features.iter().map(|feature| [feature.low, feature.high]));
    let heights = snap_spans(&mut spans, true);
    for (feature, &[low, high]) in features.iter_mut().zip(&spans[1..]) {
        feature.low = low;
        feature.high = high;
    }
    (heights, spans[0])
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod pcb_tests;
