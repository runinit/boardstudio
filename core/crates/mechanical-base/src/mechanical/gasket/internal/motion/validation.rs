use super::super::super::shared::*;
use super::travel_cache::{MovingBody, Travel, profile_bounds};
use super::{
    ARC_CHORD_ERROR, BandFolder, Difference, Intersect, Section, Union, Z_EPSILON, ZRange, bands,
    circle, combine, ring_path, section_material,
};
use crate::case::readers::BodyDetails;
use crate::geometry2d::{FloatPath, aabbs_overlap, convex_hull, polygon_path};
use crate::mechanical::profiles::transform_part_points;
use crate::mechanical::tilt::SlopedUnderside;
use crate::model::*;
use boardstudio_contracts::Vec3;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Legacy stock sections for the flat PCB reference slab, rebuilt from the
/// grouped outer and hole contours without a full `case::prepare`. Validated
/// PCB contours group every hole strictly inside exactly one outer ring, so
/// the sections match preparation exactly. Returns `None` for degenerate
/// inputs, letting the caller fall back to preparation and its diagnostics.
fn pcb_stock_sections(pcb: &CaseIR) -> Option<Vec<Section>> {
    if pcb
        .contours
        .iter()
        .any(|contour| !crate::geometry2d::is_finite_polygon(&contour.points))
    {
        return None;
    }
    let (slab_bottom, slab_top) = crate::mechanical::datums::plate_stock_range(&pcb.body);
    if !slab_bottom.is_finite() || !slab_top.is_finite() || slab_top < slab_bottom {
        return None;
    }
    let mut outers: Vec<&Contour> = Vec::new();
    let mut holes: Vec<&Contour> = Vec::new();
    for contour in &pcb.contours {
        if contour.hole {
            holes.push(contour);
        } else {
            outers.push(contour);
        }
    }
    if outers.is_empty() {
        return None;
    }
    // `prepare` rejects overlapping rings; under even-odd fill an overlap
    // would silently turn material back on, so fall back to preparation
    // (and its diagnostics) whenever outers or holes touch each other.
    let rings_overlap =
        |a: &Contour, b: &Contour| crate::geometry2d::overlaps(&a.points, &b.points);
    if outers
        .iter()
        .enumerate()
        .any(|(i, a)| outers[i + 1..].iter().any(|b| rings_overlap(a, b)))
        || holes
            .iter()
            .enumerate()
            .any(|(i, a)| holes[i + 1..].iter().any(|b| rings_overlap(a, b)))
    {
        return None;
    }
    // Resolve each hole's sole owning outer once; anything else (orphan,
    // shared, or crossing a boundary) falls back to preparation.
    let mut owners: Vec<usize> = Vec::with_capacity(holes.len());
    for hole in &holes {
        let mut owner: Option<usize> = None;
        for (index, outer) in outers.iter().enumerate() {
            if crate::geometry2d::polygon_within_contours(
                &hole.points,
                std::slice::from_ref(*outer),
            ) {
                if owner.is_some() {
                    return None;
                }
                owner = Some(index);
            }
        }
        owners.push(owner?);
    }
    let mut sections = Vec::with_capacity(outers.len());
    for (index, outer) in outers.iter().enumerate() {
        let stock = std::iter::once(*outer)
            .chain(
                holes
                    .iter()
                    .zip(&owners)
                    .filter(|(_, owner)| **owner == index)
                    .map(|(hole, _)| *hole),
            )
            .map(|contour| polygon_path(&contour.points))
            .collect::<Vec<_>>();
        sections.push(Section::new(slab_bottom, slab_top, stock, Union));
    }
    Some(sections)
}

struct LegacyBounds {
    base: f64,
    slab_bottom: f64,
    slab_top: f64,
    wall_bottom: f64,
    wall_top: f64,
}

fn append_legacy_region_sections(
    sections: &mut Vec<Section>,
    body: &CaseBody,
    region: &PreparedCaseRegion,
    bounds: &LegacyBounds,
) {
    let stock = std::iter::once(&region.outer)
        .chain(&region.holes)
        .map(|points| polygon_path(points))
        .collect::<Vec<_>>();
    sections.push(Section::new(
        bounds.slab_bottom,
        bounds.slab_top,
        stock.clone(),
        Union,
    ));
    if body.kind != CaseKind::Plate && bounds.wall_top > bounds.wall_bottom {
        let cavities = region
            .cavities
            .iter()
            .map(|p| polygon_path(p))
            .collect::<Vec<_>>();
        if region.holes.is_empty() && !cavities.is_empty() {
            // Zero-overlay wall: with no slab holes the stock is a lone
            // outer ring, so the wall is exactly outer-minus-cavities.
            // Emit the CCW outer plus CW cavities directly (0 overlays)
            // instead of spending a Difference on them; even-odd
            // consumers read this identically, and the orientation is
            // already correct for future NonZero batching.
            let mut wall = Vec::with_capacity(1 + cavities.len());
            wall.push(crate::geometry::ensure_ccw(&stock[0]));
            wall.extend(
                cavities
                    .iter()
                    .map(|cavity| crate::geometry::ensure_cw(cavity)),
            );
            sections.push(Section::new(
                bounds.wall_bottom,
                bounds.wall_top,
                wall,
                Union,
            ));
        } else {
            sections.push(Section::new(
                bounds.wall_bottom,
                bounds.wall_top,
                combine(&stock, &cavities, Difference),
                Union,
            ));
        }
    }
    if let Some(gasket) = &body.gasket {
        let (low, high) = if body.kind == CaseKind::Lid {
            (bounds.wall_bottom, bounds.wall_bottom + gasket.depth)
        } else {
            (bounds.wall_top - gasket.depth, bounds.wall_top)
        };
        sections.extend(region.gaskets.iter().map(|groove| {
            let profile = std::iter::once(&groove.outer)
                .chain(&groove.holes)
                .map(|points| polygon_path(points))
                .collect();
            Section::new(low, high, profile, Difference)
        }));
    }
}

fn collect_legacy_mount_sections(
    sections: &mut Vec<Section>,
    prepared: &PreparedCaseIR,
    body: &CaseBody,
    bounds: &LegacyBounds,
) -> Vec<Section> {
    let mut mount_cuts = Vec::new();
    for mount in prepared.regions.iter().flat_map(|region| &region.mounts) {
        let mut low = bounds.base;
        let mut high = bounds.slab_top.max(bounds.wall_top);
        if let (MountKind::Boss, Some(diameter), Some(height)) =
            (&mount.kind, mount.boss_diameter, mount.height)
        {
            let z = if body.kind == CaseKind::Lid {
                bounds.wall_top - height
            } else {
                bounds.slab_top
            };
            sections.push(
                Section::new(
                    z,
                    z + height,
                    vec![circle(mount.at, diameter / 2.0, true)],
                    Union,
                )
                .support(&mount.id),
            );
            low = low.min(z);
            high = high.max(z + height);
        }
        mount_cuts.push(Section::new(
            low,
            high,
            vec![circle(mount.at, mount.hole_diameter / 2.0, false)],
            Difference,
        ));
    }
    mount_cuts
}

fn append_legacy_feature_sections(
    sections: &mut Vec<Section>,
    details: &BodyDetails<'_>,
    mount_cuts: Vec<Section>,
) {
    for detail in &details.features {
        if let CaseFeature::SupportPrism {
            id,
            points,
            z,
            height,
        } = detail.feature.as_ref()
        {
            sections
                .push(Section::new(*z, z + height, vec![polygon_path(points)], Union).support(id));
        }
    }
    sections.extend(mount_cuts);
    for detail in &details.features {
        let (z, height, profile) = match detail.feature.as_ref() {
            CaseFeature::RoundSeat {
                at,
                z,
                height,
                diameter,
                ..
            } => (*z, *height, vec![circle(*at, diameter / 2.0, false)]),
            CaseFeature::ConicalSeat {
                at,
                z,
                height,
                diameter,
                end_diameter,
                ..
            } => (
                *z,
                *height,
                vec![circle(*at, diameter.min(*end_diameter) / 2.0, false)],
            ),
            CaseFeature::PrismPocket {
                ring, z, height, ..
            } => (*z, *height, vec![ring_path(ring)]),
            CaseFeature::SupportPrism { .. } => continue,
        };
        sections.push(Section::new(z, z + height, profile, Difference));
    }
    sections.extend(details.openings.iter().map(|detail| {
        let opening = &detail.opening;
        Section::new(
            opening.z,
            opening.z + opening.height,
            vec![polygon_path(&opening.points)],
            Difference,
        )
    }));
}

fn legacy_sections(prepared: &PreparedCaseIR) -> Vec<Section> {
    let body = &prepared.body;
    let details = BodyDetails::new(prepared);
    let base = body.z.unwrap_or(0.0);
    let (slab_bottom, slab_top) = crate::mechanical::datums::plate_stock_range(body);
    let wall_height = body.wall_height.unwrap_or(0.0);
    let (wall_bottom, wall_top) = match body.kind {
        CaseKind::Lid => (base, slab_bottom),
        _ => (slab_top, slab_top + wall_height),
    };
    let bounds = LegacyBounds {
        base,
        slab_bottom,
        slab_top,
        wall_bottom,
        wall_top,
    };
    let mut sections = Vec::new();
    for region in &prepared.regions {
        append_legacy_region_sections(&mut sections, body, region, &bounds);
    }
    let mount_cuts = collect_legacy_mount_sections(&mut sections, prepared, body, &bounds);
    append_legacy_feature_sections(&mut sections, &details, mount_cuts);
    sections
}

fn exact_section(op: &BodyOp) -> Option<Section> {
    let (low, high, profile, rule) = match op {
        BodyOp::Extrude {
            outer,
            holes,
            z_min,
            z_max,
            ..
        } => (
            z_min,
            z_max,
            std::iter::once(ring_path(outer))
                .chain(holes.iter().map(ring_path))
                .collect(),
            Union,
        ),
        BodyOp::UnionPrism {
            ring, z_min, z_max, ..
        } => (z_min, z_max, vec![ring_path(ring)], Union),
        BodyOp::SubtractPrism {
            ring, z_min, z_max, ..
        } => (z_min, z_max, vec![ring_path(ring)], Difference),
        BodyOp::UnionCylinder {
            at,
            radius,
            z_min,
            z_max,
            ..
        } => (z_min, z_max, vec![circle(*at, *radius, true)], Union),
        BodyOp::SubtractCylinder {
            at,
            radius,
            z_min,
            z_max,
            ..
        } => (z_min, z_max, vec![circle(*at, *radius, false)], Difference),
        BodyOp::SubtractCone {
            at,
            r_bottom,
            r_top,
            z_min,
            z_max,
            ..
        } => (
            z_min,
            z_max,
            vec![circle(*at, r_bottom.min(*r_top), false)],
            Difference,
        ),
        BodyOp::StepRabbet {
            ring,
            z_min,
            z_max,
            inset,
            ..
        } => {
            let outer = ring_path(ring);
            let inner = crate::geometry::miter_offset_path(&outer, -inset.abs())
                .into_iter()
                .flatten()
                .flatten()
                .collect::<Vec<_>>();
            let profile = if *inset > 0.0 {
                combine(&[outer], &inner, Difference)
            } else {
                inner
            };
            (z_min, z_max, profile, Difference)
        }
        BodyOp::ClipPlane { .. }
        | BodyOp::CrossBore { .. }
        | BodyOp::PerimeterChamfer { .. }
        | BodyOp::SubtractSlopedPocket { .. } => {
            return None;
        }
    };
    let section = Section::new(*low, *high, profile, rule);
    Some(match op {
        BodyOp::UnionPrism { id, .. } | BodyOp::UnionCylinder { id, .. } => section.support(id),
        _ => section,
    })
}

pub fn sections(body: &PreparedCaseIR) -> Vec<Section> {
    if body.body.ops.is_empty() {
        legacy_sections(body)
    } else {
        body.body.ops.iter().filter_map(exact_section).collect()
    }
}

fn keep_half_plane(
    profile: Vec<FloatPath>,
    z: ZRange,
    origin: Vec3,
    normal: Vec3,
) -> Vec<FloatPath> {
    // At the Z endpoint nearest the retained half-space, its XY section
    // encloses every retained slice throughout the band.
    let near_z = if normal.z >= 0.0 { z.low } else { z.high };
    let signed = |[x, y]: [f64; 2]| {
        (x - origin.x) * normal.x + (y - origin.y) * normal.y + (near_z - origin.z) * normal.z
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
            let t = da / (da - db);
            keep.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
        }
    }
    combine(&profile, &[keep], Intersect)
}

fn sculpted_profile(body: &CaseBody, z: ZRange, mut profile: Vec<FloatPath>) -> Vec<FloatPath> {
    for op in &body.ops {
        if profile.is_empty() {
            break;
        }
        match *op {
            BodyOp::ClipPlane { origin, normal, .. } => {
                profile = keep_half_plane(profile, z, origin, normal)
            }
            BodyOp::CrossBore {
                origin,
                axis,
                radius,
                depth,
                ..
            } if axis.z.abs() <= Z_EPSILON => {
                // Only remove the chord guaranteed open throughout the entire
                // band. Ports are separately represented by bounded prisms.
                let dz = (z.low - origin.z).abs().max((z.high - origin.z).abs());
                if dz < radius {
                    let w = (radius * radius - dz * dz).sqrt();
                    let bore = [[0.0, -w], [depth, -w], [depth, w], [0.0, w]].map(|[d, w]| {
                        [
                            origin.x + d * axis.x - w * axis.y,
                            origin.y + d * axis.y + w * axis.x,
                        ]
                    });
                    profile = combine(&profile, &[bore.to_vec()], Difference);
                }
            }
            BodyOp::SubtractSlopedPocket {
                ref ring,
                z_max,
                floor_origin,
                floor_normal,
                ..
            } if z.high <= z_max + Z_EPSILON => {
                let Some(floor) = SlopedUnderside::from_plane(floor_origin, floor_normal) else {
                    continue;
                };
                let path = ring_path(ring);
                let Some(max_floor_z) = path
                    .iter()
                    .map(|&[x, y]| floor.height_at(Vec2 { x, y }))
                    .reduce(f64::max)
                else {
                    continue;
                };
                if z.low >= max_floor_z - Z_EPSILON {
                    profile = combine(&profile, &[path], Difference);
                }
            }
            _ => {}
        }
    }
    profile
}

fn world_band<'a>(
    body: &CaseBody,
    z: ZRange,
    profile: Cow<'a, [FloatPath]>,
) -> (ZRange, Cow<'a, [FloatPath]>) {
    let pose = body.pose;
    if pose.is_identity() {
        return (z, profile);
    }
    let transform = |[x, y]: [f64; 2], z| pose.transform_point(Vec3 { x, y, z });
    let (bottom, top) = (
        transform([0.0, 0.0], z.low).z,
        transform([0.0, 0.0], z.high).z,
    );
    if pose.x_axis.z.abs().max(pose.y_axis.z.abs()) <= Z_EPSILON {
        let footprint = profile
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
        return (
            ZRange::new(bottom.min(top), bottom.max(top)),
            Cow::Owned(footprint),
        );
    }
    // For a tilted attachment, project every prism corner into the world frame.
    // A convex enclosing footprint and height interval keep the check conservative.
    let mut z_world = ZRange::new(f64::INFINITY, f64::NEG_INFINITY);
    let points = profile
        .iter()
        .flatten()
        .flat_map(|&p| [transform(p, z.low), transform(p, z.high)])
        .map(|p| {
            z_world.low = z_world.low.min(p.z);
            z_world.high = z_world.high.max(p.z);
            Vec2 { x: p.x, y: p.y }
        })
        .collect();
    (
        z_world,
        Cow::Owned(vec![polygon_path(&convex_hull(points))]),
    )
}

#[doc(hidden)]
pub fn validate(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    result: &MechanicalAssembly,
    components: &[(String, CaseOpening)],
) -> Result<(), String> {
    // The legacy compiler passes its staging assembly, which has no PCB.
    if result.pcb_reference.is_none() {
        return Ok(());
    }
    validate_final(
        config,
        settings,
        result,
        components,
        &crate::case::prepare(&result.case)?,
        None,
    )
}

fn resolve_travel(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
) -> Result<Travel, String> {
    let default_travel = config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL);
    let mut travel = Travel {
        down: default_travel,
        up: default_travel,
        tolerance: settings.tolerance,
    };
    if let Some(EnclosureArchitecture::Gasket {
        compression: Some(spec),
        ..
    }) = &config.architecture
    {
        travel = Travel {
            down: spec.downward_travel_mm,
            up: spec.upward_travel_mm,
            tolerance: spec.tolerance_mm,
        };
        if ![travel.down, travel.up, travel.tolerance]
            .iter()
            .all(|v| v.is_finite() && *v >= 0.0)
            || !spec.free_thickness_mm.is_finite()
            || spec.free_thickness_mm <= 0.0
            || !(0.0..=1.0).contains(&spec.max_compression_ratio)
            || !(0.0..=spec.max_compression_ratio).contains(&spec.preload_ratio)
        {
            return Err("Gasket travel, tolerance and pad compression limits must be finite and within their physical ranges.".into());
        }
        let allowable = (spec.max_compression_ratio - spec.preload_ratio) * spec.free_thickness_mm;
        let required = travel.down.max(travel.up) + travel.tolerance;
        if required > allowable + Z_EPSILON {
            return Err(format!(
                "Gasket pads exceed their {:.1}% compression limit by {:.3} mm at the travel limit. Reduce travel or preload, or increase pad thickness.",
                100.0 * spec.max_compression_ratio,
                required - allowable
            ));
        }
    } else if settings.support_clearance.unwrap_or(config.clearance) <= 0.0 {
        return Err("PCB-to-support clearance permits rigid contact at the tolerance limit. Choose a positive gap.".into());
    }
    Ok(travel)
}

fn append_board_module_bodies(
    document: &ProjectDoc,
    result: &MechanicalAssembly,
    travel: &Travel,
    moving: &mut Vec<MovingBody>,
) {
    for module in &result.modules {
        let Some(instance) = document.modules.iter().find(|instance| {
            instance.id == module.id && instance.attachment == ModuleAttachment::Board
        }) else {
            continue;
        };
        // Placement volumes are already swept. Start from the resolved
        // nominal module geometry so gasket travel is applied just once.
        for volume in &module.volumes {
            let volume = &volume.geometry;
            moving.push(travel.body(
                module.id.clone(),
                vec![polygon_path(&volume.points)],
                ZRange::new(
                    volume.z - instance.service_clearance,
                    volume.z + volume.height + instance.service_clearance,
                ),
                false,
            ));
        }
        for volume in &module.board {
            let outer = polygon_path(&volume.points);
            let profile = combine(&[outer], &paths(&module.board_holes), Difference);
            moving.push(travel.body(
                module.id.clone(),
                profile,
                ZRange::new(
                    volume.z - instance.service_clearance,
                    volume.z + volume.height + instance.service_clearance,
                ),
                false,
            ));
        }
    }
}

fn collect_moving_bodies(
    config: &MechanicalConfiguration,
    result: &MechanicalAssembly,
    pcb: &CaseIR,
    components: &[(String, CaseOpening)],
    prepared: &PreparedCaseAssemblyIR,
    document: Option<&ProjectDoc>,
    travel: &Travel,
) -> Result<Vec<MovingBody>, String> {
    let is_moving =
        |body: &CaseBody| matches!(body.id.as_str(), "plate" | "plate-foam" | "bottom-foam");
    let mut moving = Vec::new();
    let mut clipper = crate::geometry::OutlineClipper::default();
    for body in prepared.bodies.iter().filter(|body| is_moving(&body.body)) {
        for (band, profile) in bands(&sections(body), &mut clipper) {
            let (z, profile) = world_band(&body.body, band, Cow::Owned(profile));
            moving.push(travel.body(body.body.id.clone(), profile.into_owned(), z, false));
        }
    }
    // The PCB reference is a flat slab with no wall, mounts, or features, so
    // its legacy stock sections rebuild directly from the grouped outer and
    // hole contours without a second full `case::prepare`.
    let pcb_sections = match pcb_stock_sections(pcb) {
        Some(sections) => sections,
        None => {
            let prepared_pcb = crate::case::prepare(&CaseAssemblyIR {
                revision: result.revision,
                bodies: vec![pcb.clone()],
            })?;
            sections(&prepared_pcb.bodies[0])
        }
    };
    for (band, profile) in bands(&pcb_sections, &mut clipper) {
        let (z, profile) = world_band(&pcb.body, band, Cow::Owned(profile));
        moving.push(travel.body(pcb.body.id.clone(), profile.into_owned(), z, false));
    }
    moving.extend(components.iter().map(|(id, volume)| {
        travel.body(
            id.clone(),
            vec![polygon_path(&volume.points)],
            ZRange::new(volume.z, volume.z + volume.height),
            false,
        )
    }));
    if let Some(document) = document
        && let Some(board) = document
            .boards
            .iter()
            .find(|board| board.id == config.board_id)
    {
        moving.extend(keycaps(document, config, board, travel));
        append_board_module_bodies(document, result, travel, &mut moving);
    }
    Ok(moving)
}

fn validate_final(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    result: &MechanicalAssembly,
    components: &[(String, CaseOpening)],
    prepared: &PreparedCaseAssemblyIR,
    document: Option<&ProjectDoc>,
) -> Result<(), String> {
    let pcb = result
        .pcb_reference
        .as_ref()
        .ok_or("The finalized gasket assembly is missing its PCB reference.")?;
    let travel = resolve_travel(config, settings)?;
    let moving =
        collect_moving_bodies(config, result, pcb, components, prepared, document, &travel)?;
    check_case(prepared, &moving, &travel)
}

fn keycaps(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    travel: &Travel,
) -> Vec<MovingBody> {
    let board_parts: HashSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    // First definition wins, exactly like the `find` this replaces.
    let mut definitions: HashMap<&str, &PartDefinition> =
        HashMap::with_capacity(document.definitions.len());
    for definition in &document.definitions {
        definitions
            .entry(definition.id.as_str())
            .or_insert(definition);
    }
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    document
        .parts
        .iter()
        .filter(|part| board_parts.contains(part.id.as_str()))
        .filter_map(|part| {
            let definition = definitions.get(part.definition_id.as_str()).copied();
            let size = part.keycap.or_else(|| definition.and_then(|d| d.keycap))?;
            let part = poses.evaluated_part(part);
            let outline = transform_part_points(&part, &crate::geometry2d::centered_rect(size));
            // Use the mounting plane as the conservative fully depressed skirt
            // datum when a footprint supplies only the plan-view cap dimensions.
            let skirt = config.plate_to_pcb + config.plate_thickness;
            Some(travel.body(
                format!("keycap {}", part.id),
                vec![polygon_path(&outline)],
                ZRange::new(skirt, f64::INFINITY),
                true,
            ))
        })
        .collect()
}

/// Conservative screen for one band of a finalized body: `false` proves no
/// eligible moving footprint touches `profile` (the same AABB and batched
/// NonZero tests `check_case` applies, run on a superset of the material).
fn may_collide(
    body: &CaseBody,
    role: BodyRole,
    band: ZRange,
    profile: &[FloatPath],
    moving: &[MovingBody],
    clipper: &mut crate::geometry::OutlineClipper,
) -> bool {
    let (world_z, world_profile) = world_band(body, band, Cow::Borrowed(profile));
    let Some((wmin, wmax)) = profile_bounds(&world_profile) else {
        return false;
    };
    let footprints: Vec<FloatPath> = moving
        .iter()
        .filter(|part| {
            world_z.overlap(part.swept).has_depth()
                && !(part.keycap && role != BodyRole::TopCase)
                && part
                    .bounds
                    .is_some_and(|(pmin, pmax)| aabbs_overlap(wmin, wmax, pmin, pmax, 0.0))
        })
        .flat_map(|part| {
            part.footprint
                .iter()
                .map(|ring| crate::geometry::ensure_ccw(ring))
        })
        .collect();
    !footprints.is_empty()
        && !clipper
            .overlay_non_zero(world_profile.as_ref(), &footprints, Intersect)
            .is_empty()
}

struct BodyCheckContext<'a> {
    body: &'a CaseBody,
    role: BodyRole,
    sections: &'a [Section],
    has_sculpting: bool,
    travel: &'a Travel,
}

fn body_active_bands(
    body: &CaseBody,
    role: BodyRole,
    sections: &[Section],
    moving: &[MovingBody],
) -> Vec<ZRange> {
    // Lazy Z-bands: compute the sorted Z-breakpoints first and skip
    // `section_material` entirely for bands with zero Z-overlapping moving
    // candidates. Sub-floor bands rarely overlap any swept body, so this
    // eliminates the sub-floor slab material overlays on deep cases.
    let mut levels: Vec<f64> = sections
        .iter()
        .flat_map(|section| [section.z.low, section.z.high])
        .collect();
    levels.sort_unstable_by(f64::total_cmp);
    levels.dedup();
    let pose = body.pose;
    levels
        .windows(2)
        .map(|window| ZRange::new(window[0], window[1]))
        .filter(|band| {
            if !band.has_depth() {
                return false;
            }
            // Conservative world-Z interval for the band without material:
            // exact for identity and Z-extruded poses, unknown for tilted
            // attachments (those keep the full material path below).
            let band_world = if pose.is_identity() {
                Some(*band)
            } else if pose.x_axis.z.abs().max(pose.y_axis.z.abs()) <= Z_EPSILON {
                let (bottom, top) = (
                    pose.transform_point(Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: band.low,
                    })
                    .z,
                    pose.transform_point(Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: band.high,
                    })
                    .z,
                );
                Some(ZRange::new(bottom.min(top), bottom.max(top)))
            } else {
                None
            };
            band_world.is_none_or(|world| {
                moving.iter().any(|part| {
                    !(part.keycap && role != BodyRole::TopCase)
                        && world.overlap(part.swept).has_depth()
                })
            })
        })
        .collect()
}

fn band_batch_collides(
    world_profile: &[FloatPath],
    candidates: &[(usize, ZRange)],
    moving: &[MovingBody],
    clipper: &mut crate::geometry::OutlineClipper,
) -> bool {
    // Single-pass NonZero batch collision test across every candidate
    // footprint: each footprint ring is oriented CCW, so batch-`Intersect`
    // inside means covered-by-at-least-one-footprint, and a batch miss
    // proves every per-part test below would also miss (the sculpted and
    // stop-filtered profiles below are subsets of this base profile, so
    // the batch can only false-positive, never false-negative). On a hit,
    // fall through to the per-part loop so error IDs and Z-deficit
    // reporting stay identical.
    if candidates.len() <= 1 {
        return true;
    }
    let mut batch = Vec::new();
    for &(index, _) in candidates {
        batch.extend(
            moving[index]
                .footprint
                .iter()
                .map(|ring| crate::geometry::ensure_ccw(ring)),
        );
    }
    !clipper
        .overlay_non_zero(world_profile, &batch, Intersect)
        .is_empty()
}

fn check_band_candidate(
    ctx: &BodyCheckContext<'_>,
    band: ZRange,
    world_z: ZRange,
    world_profile: &[FloatPath],
    part: &MovingBody,
    overlap: ZRange,
    clipper: &mut crate::geometry::OutlineClipper,
) -> Result<(), String> {
    let permitted_stop = |section: &Section| {
        section.hard_stop && section.z.high <= part.nominal.low - ctx.travel.down + Z_EPSILON
    };
    // Borrow the shared world profile instead of cloning it per
    // unbatched body; only the stop-filtered and sculpted
    // variants hold owned copies.
    // A floor stop may contact the PCB at full nominal travel.
    // Everything else still needs the complete tolerance reserve.
    let section_owned: Option<Vec<FloatPath>> = (ctx.body.pose.is_identity()
        && part.id == "pcb-reference"
        && ctx.role == BodyRole::BottomCase
        && ctx
            .sections
            .iter()
            .any(|s| permitted_stop(s) && s.z.overlap(band).has_depth()))
    .then(|| {
        section_material(
            ctx.sections.iter().filter(|s| !permitted_stop(s)),
            band,
            clipper,
        )
    });
    let base: &[FloatPath] = section_owned.as_deref().unwrap_or(world_profile);
    let sculpted_owned: Option<Vec<FloatPath>> = ctx
        .has_sculpting
        .then(|| sculpted_profile(ctx.body, overlap, base.to_vec()));
    let profile: &[FloatPath] = sculpted_owned.as_deref().unwrap_or(base);
    if clipper.intersect(profile, &part.footprint).is_empty() {
        return Ok(());
    }
    // Coarsened bodies enclose the exact swept body; re-verify hits
    // against the exact footprint so conservative coarsening can
    // never raise a false positive.
    if part.coarsened
        && let Some(source) = &part.exact_source
        && clipper
            .intersect(
                profile,
                &ctx.travel
                    .build_footprint(source, ctx.travel.tolerance + 2.0 * ARC_CHORD_ERROR, false)
                    .0,
            )
            .is_empty()
    {
        return Ok(());
    }
    let (direction, deficit) = if part.nominal.low >= world_z.high {
        ("downward travel", world_z.high - part.swept.low)
    } else if part.nominal.high <= world_z.low {
        ("upward travel", part.swept.high - world_z.low)
    } else {
        ("the swept range", overlap.high - overlap.low)
    };
    Err(format!(
        "Moving {} collides with {} during {direction} (Z clearance deficit {deficit:.3} mm). Increase case clearance or reduce travel.",
        part.id, ctx.body.id
    ))
}

fn check_case(
    prepared: &PreparedCaseAssemblyIR,
    moving: &[MovingBody],
    travel: &Travel,
) -> Result<(), String> {
    let mut clipper = crate::geometry::OutlineClipper::default();
    for body in &prepared.bodies {
        let role = body.body.effective_role();
        if role.is_soft_element()
            || matches!(
                body.body.id.as_str(),
                "plate" | "plate-foam" | "bottom-foam"
            )
        {
            continue;
        }
        let sections = sections(body);
        let has_sculpting = body.body.pose.is_identity()
            && body.body.ops.iter().any(|op| match *op {
                BodyOp::ClipPlane { .. } => true,
                BodyOp::CrossBore { axis, .. } => axis.z.abs() <= Z_EPSILON,
                BodyOp::SubtractSlopedPocket { .. } => true,
                _ => false,
            });
        let bands = body_active_bands(&body.body, role, &sections, moving);
        let ctx = BodyCheckContext {
            body: &body.body,
            role,
            sections: &sections,
            has_sculpting,
            travel,
        };
        let mut folder = BandFolder::new(&sections, &bands);
        for &band in &bands {
            // Nothing that misses the band's uncut material can hit the cut
            // material, its stop-filtered variant or its sculpted variant
            // (all subsets), so such bands skip their trailing cuts.
            let Some(material) = folder.next_material(&mut clipper, |uncut, clipper| {
                may_collide(&body.body, role, band, uncut, moving, clipper)
            }) else {
                continue;
            };
            if material.is_empty() {
                continue;
            }
            let (world_z, world_profile) = world_band(&body.body, band, Cow::Owned(material));
            let Some((wmin, wmax)) = profile_bounds(&world_profile) else {
                continue;
            };
            let candidates: Vec<(usize, ZRange)> = moving
                .iter()
                .enumerate()
                .filter_map(|(idx, part)| {
                    let overlap = world_z.overlap(part.swept);
                    (overlap.has_depth()
                        && !(part.keycap && role != BodyRole::TopCase)
                        && part
                            .bounds
                            .is_some_and(|(pmin, pmax)| aabbs_overlap(wmin, wmax, pmin, pmax, 0.0)))
                    .then_some((idx, overlap))
                })
                .collect();
            if candidates.is_empty()
                || !band_batch_collides(world_profile.as_ref(), &candidates, moving, &mut clipper)
            {
                continue;
            }
            for (idx, overlap) in candidates {
                check_band_candidate(
                    &ctx,
                    band,
                    world_z,
                    world_profile.as_ref(),
                    &moving[idx],
                    overlap,
                    &mut clipper,
                )?;
            }
        }
    }
    Ok(())
}

impl crate::mechanical::types::MechanicalResolver<'_> {
    pub fn validate_gasket_motion(
        &mut self,
        components: &[(String, CaseOpening)],
        prepared: &PreparedCaseAssemblyIR,
    ) {
        if self.result.generation_blocked
            || !crate::mechanical::types::is_gasket_architecture(self.config)
        {
            return;
        }
        let defaults = crate::mechanical::default_internal_gasket();
        let settings = self.config.internal_gasket.as_ref().unwrap_or(&defaults);
        if let Err(message) = validate_final(
            self.config,
            settings,
            &self.result,
            components,
            prepared,
            Some(self.document),
        ) {
            self.issue("gasket-motion", Severity::Error, &message, vec![]);
        }
    }
}
