//! Clearance of vertically swept moving bodies against finalized case material.
use super::*;
use crate::geometry::BooleanOverlayRule::{self, Difference, Intersect, Union};
use crate::geometry2d::{convex_hull, polygon_path, regular_polygon};
use boardstudio_contracts::Vec3;

const Z_EPSILON: f64 = 1e-8;
/// Chord error budget for arc tessellation on both the moving and case
/// sides; `Travel::body` pads by twice this so inscribed arc polygons on
/// either side can never make clearance checks optimistic.
const ARC_CHORD_ERROR: f64 = 0.02;

#[derive(Clone, Copy)]
struct ZRange {
    low: f64,
    high: f64,
}

impl ZRange {
    fn new(low: f64, high: f64) -> Self {
        Self { low, high }
    }

    fn overlap(self, other: Self) -> Self {
        Self::new(self.low.max(other.low), self.high.min(other.high))
    }

    fn has_depth(self) -> bool {
        self.high - self.low > Z_EPSILON
    }
}

struct MovingBody {
    id: String,
    footprint: Vec<FloatPath>,
    bounds: Option<(Vec2, Vec2)>,
    nominal: ZRange,
    swept: ZRange,
    keycap: bool,
}

fn profile_bounds(profile: &[FloatPath]) -> Option<(Vec2, Vec2)> {
    let mut points = profile
        .iter()
        .flatten()
        .map(|&[x, y]| Vec2 { x, y })
        .peekable();
    points.peek()?;
    Some(crate::geometry2d::iter_bounds(points))
}

fn bounds_overlap(a: Option<(Vec2, Vec2)>, b: Option<(Vec2, Vec2)>) -> bool {
    let (Some((a_min, a_max)), Some((b_min, b_max))) = (a, b) else {
        return false;
    };
    a_min.x <= b_max.x && a_max.x >= b_min.x && a_min.y <= b_max.y && a_max.y >= b_min.y
}

fn offset_convex_rectangle(ring: &FloatPath, tolerance: f64) -> Option<FloatPath> {
    // Shared kernel expansion (identical arithmetic); only the 4-vertex
    // `FloatPath` <-> `Vec2` conversion stays local.
    if ring.len() != 4 {
        return None;
    }
    let points: Vec<Vec2> = ring.iter().map(|&[x, y]| Vec2 { x, y }).collect();
    crate::geometry2d::offset_convex_rectangle(&points, tolerance).map(|expanded| {
        expanded
            .into_iter()
            .map(|point| [point.x, point.y])
            .collect()
    })
}

struct Travel {
    down: f64,
    up: f64,
    tolerance: f64,
}

impl Travel {
    fn sweep(&self, z: ZRange) -> ZRange {
        ZRange::new(
            z.low - self.down - self.tolerance,
            z.high + self.up + self.tolerance,
        )
    }

    fn body(
        &self,
        id: String,
        profile: Vec<FloatPath>,
        nominal: ZRange,
        keycap: bool,
    ) -> MovingBody {
        // Arc tessellation inscribes polygons inside true curves on both
        // sides (moving outlines here, case `ring_path` outlines there),
        // each short by up to `ARC_CHORD_ERROR`. Pad by tolerance plus both
        // shortfalls so the effective clearance reserve never drops below
        // `self.tolerance` and checks can never turn optimistic.
        let pad = self.tolerance + 2.0 * ARC_CHORD_ERROR;
        let footprint = if profile.len() == 1
            && let Some(expanded) = offset_convex_rectangle(&profile[0], pad)
        {
            vec![expanded]
        } else {
            let shapes = crate::geometry::overlay(&profile, &Vec::<FloatPath>::new(), Union);
            let offset = if pad > 0.0 {
                crate::geometry::miter_offset_shapes(&shapes, pad).unwrap_or(shapes)
            } else {
                shapes
            };
            offset.into_iter().flatten().collect()
        };
        let bounds = profile_bounds(&footprint);
        MovingBody {
            id,
            footprint,
            bounds,
            nominal,
            swept: self.sweep(nominal),
            keycap,
        }
    }
}

fn combine(a: &[FloatPath], b: &[FloatPath], rule: BooleanOverlayRule) -> Vec<FloatPath> {
    crate::geometry::overlay(&a, &b, rule)
        .into_iter()
        .flatten()
        .collect()
}

struct Section {
    z: ZRange,
    profile: Vec<FloatPath>,
    rule: BooleanOverlayRule,
    hard_stop: bool,
}

impl Section {
    fn new(low: f64, high: f64, profile: Vec<FloatPath>, rule: BooleanOverlayRule) -> Self {
        Self {
            z: ZRange::new(low, high),
            profile,
            rule,
            hard_stop: false,
        }
    }

    fn support(mut self, id: &str) -> Self {
        self.hard_stop = id.starts_with("hard-stop:") || id.starts_with("boss:hard-stop:");
        self
    }
}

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

fn circle(at: Vec2, radius: f64, material: bool) -> FloatPath {
    // 32-segment discs: material discs are circumscribed (radius scaled by
    // 1/cos(pi/32) so polygon edges touch the true circle and material is
    // never underestimated, independent of radius), while cut-out discs
    // stay inscribed (hole underestimated = material overestimated). Both
    // directions keep clearance checks conservative at any radius.
    let radius = if material {
        radius / (std::f64::consts::PI / 32.0).cos()
    } else {
        radius
    };
    polygon_path(&regular_polygon(at, radius, radius, 32, true))
}

fn legacy_sections(prepared: &PreparedCaseIR) -> Vec<Section> {
    let body = &prepared.body;
    let base = body.z.unwrap_or(0.0);
    let (slab_bottom, slab_top) = crate::mechanical::datums::plate_stock_range(body);
    let wall_height = body.wall_height.unwrap_or(0.0);
    let (wall_bottom, wall_top) = match body.kind {
        CaseKind::Lid => (base, slab_bottom),
        _ => (slab_top, slab_top + wall_height),
    };
    let mut sections = Vec::new();
    for region in &prepared.regions {
        let stock = std::iter::once(&region.outer)
            .chain(&region.holes)
            .map(|points| polygon_path(points))
            .collect::<Vec<_>>();
        sections.push(Section::new(slab_bottom, slab_top, stock.clone(), Union));
        if body.kind != CaseKind::Plate && wall_top > wall_bottom {
            let cavities = region
                .cavities
                .iter()
                .map(|p| polygon_path(p))
                .collect::<Vec<_>>();
            sections.push(Section::new(
                wall_bottom,
                wall_top,
                combine(&stock, &cavities, Difference),
                Union,
            ));
        }
    }
    let mut mount_cuts = Vec::new();
    for mount in prepared.regions.iter().flat_map(|region| &region.mounts) {
        let mut low = base;
        let mut high = slab_top.max(wall_top);
        if let (MountKind::Boss, Some(diameter), Some(height)) =
            (&mount.kind, mount.boss_diameter, mount.height)
        {
            let z = if body.kind == CaseKind::Lid {
                wall_top - height
            } else {
                slab_top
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
    for feature in body.features.iter().flatten() {
        if let CaseFeature::SupportPrism {
            id,
            points,
            z,
            height,
        } = feature
        {
            sections
                .push(Section::new(*z, z + height, vec![polygon_path(points)], Union).support(id));
        }
    }
    sections.extend(mount_cuts);
    for feature in body.features.iter().flatten() {
        let (at, z, height, radius) = match feature {
            CaseFeature::RoundSeat {
                at,
                z,
                height,
                diameter,
                ..
            } => (*at, *z, *height, diameter / 2.0),
            CaseFeature::ConicalSeat {
                at,
                z,
                height,
                diameter,
                end_diameter,
                ..
            } => (*at, *z, *height, diameter.min(*end_diameter) / 2.0),
            CaseFeature::SupportPrism { .. } => continue,
        };
        sections.push(Section::new(
            z,
            z + height,
            vec![circle(at, radius, false)],
            Difference,
        ));
    }
    sections.extend(body.openings.iter().flatten().map(|opening| {
        Section::new(
            opening.z,
            opening.z + opening.height,
            vec![polygon_path(&opening.points)],
            Difference,
        )
    }));
    sections
}

fn ring_path(ring: &ExactRing) -> FloatPath {
    use boardstudio_core_kicad_source::sexpr::{arc_subdivision_count, sample_arc};
    use std::f64::consts::TAU;
    let mut from = ring.start;
    let mut points = vec![from];
    for segment in &ring.segments {
        let end = match *segment {
            RingSegment::Line { end } => end,
            RingSegment::Arc { end, center, ccw } => {
                let start = (from.y - center.y).atan2(from.x - center.x);
                let finish = (end.y - center.y).atan2(end.x - center.x);
                let angle = if ccw {
                    (finish - start).rem_euclid(TAU)
                } else {
                    -(start - finish).rem_euclid(TAU)
                };
                let radius = distance(from, center);
                // Coarse arcs: `Travel::body` pads every swept footprint by
                // tolerance + 2 * ARC_CHORD_ERROR, covering this shortfall.
                let count = arc_subdivision_count(angle, radius, ARC_CHORD_ERROR, 2);
                points.extend(
                    sample_arc(center, start, angle, radius, count)
                        .into_iter()
                        .skip(1)
                        .take(count - 1),
                );
                end
            }
        };
        points.push(end);
        from = end;
    }
    points.pop(); // ExactRing includes its start as the final endpoint.
    polygon_path(&points)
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
        BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. } => return None,
    };
    let section = Section::new(*low, *high, profile, rule);
    Some(match op {
        BodyOp::UnionPrism { id, .. } | BodyOp::UnionCylinder { id, .. } => section.support(id),
        _ => section,
    })
}

fn sections(body: &PreparedCaseIR) -> Vec<Section> {
    if body.body.ops.is_empty() {
        legacy_sections(body)
    } else {
        body.body.ops.iter().filter_map(exact_section).collect()
    }
}

/// AABB of float paths in XY, for pruning disjoint boolean operands.
fn paths_bounds_2d(paths: &[FloatPath]) -> Option<([f64; 2], [f64; 2])> {
    let mut points = paths.iter().flatten();
    let first = *points.next()?;
    let mut lo = first;
    let mut hi = first;
    for &point in points {
        lo[0] = lo[0].min(point[0]);
        lo[1] = lo[1].min(point[1]);
        hi[0] = hi[0].max(point[0]);
        hi[1] = hi[1].max(point[1]);
    }
    Some((lo, hi))
}

fn bands(
    sections: &[Section],
    clipper: &mut crate::geometry::OutlineClipper,
) -> Vec<(ZRange, Vec<FloatPath>)> {
    let mut levels = sections
        .iter()
        .flat_map(|s| [s.z.low, s.z.high])
        .collect::<Vec<_>>();
    levels.sort_unstable_by(f64::total_cmp);
    levels.dedup();
    (1..levels.len())
        .filter_map(|index| {
            let band = ZRange::new(levels[index - 1], levels[index]);
            let material = section_material(sections.iter(), band, clipper);
            (!material.is_empty()).then_some((band, material))
        })
        .collect()
}

fn section_material<'a>(
    sections: impl Iterator<Item = &'a Section>,
    band: ZRange,
    clipper: &mut crate::geometry::OutlineClipper,
) -> Vec<FloatPath> {
    let overlapping: Vec<&Section> = sections
        .filter(|section| section.z.overlap(band).has_depth())
        .collect();
    if overlapping.len() == 1
        && overlapping[0].rule == BooleanOverlayRule::Union
        && overlapping[0].profile.len() == 1
    {
        return overlapping[0].profile.clone();
    }
    let mut profile = Vec::new();
    for section in overlapping {
        if profile.is_empty() && section.rule == BooleanOverlayRule::Difference {
            continue;
        }
        if section.rule == BooleanOverlayRule::Difference
            && let (Some((lo, hi)), Some((slo, shi))) =
                (paths_bounds_2d(&profile), paths_bounds_2d(&section.profile))
            && (shi[0] <= lo[0] || slo[0] >= hi[0] || shi[1] <= lo[1] || slo[1] >= hi[1])
        {
            // Subtracting a disjoint cutter is a no-op; skipping it also
            // avoids reordering the accumulated profile through the overlay.
            continue;
        }
        if section.rule == BooleanOverlayRule::Difference {
            profile = clipper
                .difference(&profile, &section.profile)
                .into_iter()
                .flatten()
                .collect();
        } else {
            profile = combine(&profile, &section.profile, section.rule);
        }
    }
    profile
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
            _ => {}
        }
    }
    profile
}

fn world_band(body: &CaseBody, z: ZRange, profile: &[FloatPath]) -> (ZRange, Vec<FloatPath>) {
    let pose = body.pose;
    if pose.is_identity() {
        return (z, profile.to_vec());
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
        return (ZRange::new(bottom.min(top), bottom.max(top)), footprint);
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
    (z_world, vec![polygon_path(&convex_hull(points))])
}

#[cfg(test)]
pub(super) fn validate(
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

    let is_moving =
        |body: &CaseBody| matches!(body.id.as_str(), "plate" | "plate-foam" | "bottom-foam");
    let mut moving = Vec::new();
    let mut clipper = crate::geometry::OutlineClipper::default();
    for body in prepared.bodies.iter().filter(|body| is_moving(&body.body)) {
        for (band, profile) in bands(&sections(body), &mut clipper) {
            let (z, profile) = world_band(&body.body, band, &profile);
            moving.push(travel.body(body.body.id.clone(), profile, z, false));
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
        let (z, profile) = world_band(&pcb.body, band, &profile);
        moving.push(travel.body(pcb.body.id.clone(), profile, z, false));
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
        moving.extend(keycaps(document, config, board, &travel));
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
    check_case(prepared, &moving, &travel)
}

fn keycaps(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    travel: &Travel,
) -> Vec<MovingBody> {
    document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
        .filter_map(|part| {
            let definition = document
                .definitions
                .iter()
                .find(|d| d.id == part.definition_id);
            let size = part.keycap.or_else(|| definition.and_then(|d| d.keycap))?;
            let part = crate::matrix::layout::evaluated_part(document, part);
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

fn check_case(
    prepared: &PreparedCaseAssemblyIR,
    moving: &[MovingBody],
    travel: &Travel,
) -> Result<(), String> {
    let permitted_stop = |section: &Section, part: &MovingBody| {
        section.hard_stop && section.z.high <= part.nominal.low - travel.down + Z_EPSILON
    };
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
                _ => false,
            });
        for (band, material) in bands(&sections, &mut clipper) {
            let (world_z, world_profile) = world_band(&body.body, band, &material);
            let world_bounds = profile_bounds(&world_profile);
            if world_bounds.is_none() {
                continue;
            }
            let candidates: Vec<(usize, ZRange)> = moving
                .iter()
                .enumerate()
                .filter_map(|(idx, part)| {
                    let overlap = world_z.overlap(part.swept);
                    (overlap.has_depth()
                        && !(part.keycap && role != BodyRole::TopCase)
                        && bounds_overlap(world_bounds, part.bounds))
                    .then_some((idx, overlap))
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            let has_stop_sections = body.body.pose.is_identity()
                && role == BodyRole::BottomCase
                && candidates.iter().any(|&(idx, _)| {
                    let part = &moving[idx];
                    part.id == "pcb-reference"
                        && sections
                            .iter()
                            .any(|s| permitted_stop(s, part) && s.z.overlap(band).has_depth())
                });
            // Batch pairwise-disjoint overlapping footprints into a single boolean
            // intersection on un-sculpted bands (`EvenOdd` forbids self-overlapping
            // batch elements), falling back to per-part checks only on hit or overlap.
            let unbatched = if !has_sculpting && !has_stop_sections && candidates.len() > 1 {
                let mut disjoint_batch: Vec<(usize, ZRange)> = Vec::new();
                let mut remainder = Vec::new();
                for &(idx, overlap) in &candidates {
                    let b = moving[idx].bounds;
                    if disjoint_batch
                        .iter()
                        .all(|&(other, _)| !bounds_overlap(b, moving[other].bounds))
                    {
                        disjoint_batch.push((idx, overlap));
                    } else {
                        remainder.push((idx, overlap));
                    }
                }
                if disjoint_batch.len() > 1 {
                    let total_paths: usize = disjoint_batch
                        .iter()
                        .map(|&(idx, _)| moving[idx].footprint.len())
                        .sum();
                    let mut batch = Vec::with_capacity(total_paths);
                    for &(idx, _) in &disjoint_batch {
                        batch.extend(moving[idx].footprint.iter().cloned());
                    }
                    if combine(&world_profile, &batch, Intersect).is_empty() {
                        remainder
                    } else {
                        candidates
                    }
                } else {
                    candidates
                }
            } else {
                candidates
            };
            for (idx, overlap) in unbatched {
                let part = &moving[idx];
                // Borrow the shared world profile instead of cloning it per
                // unbatched body; only the stop-filtered and sculpted
                // variants hold owned copies.
                // A floor stop may contact the PCB at full nominal travel.
                // Everything else still needs the complete tolerance reserve.
                let section_owned: Option<Vec<FloatPath>> = (body.body.pose.is_identity()
                    && part.id == "pcb-reference"
                    && role == BodyRole::BottomCase
                    && sections
                        .iter()
                        .any(|s| permitted_stop(s, part) && s.z.overlap(band).has_depth()))
                .then(|| {
                    section_material(
                        sections.iter().filter(|s| !permitted_stop(s, part)),
                        band,
                        &mut clipper,
                    )
                });
                let base: &[FloatPath] = section_owned.as_deref().unwrap_or(&world_profile);
                let sculpted_owned: Option<Vec<FloatPath>> =
                    has_sculpting.then(|| sculpted_profile(&body.body, overlap, base.to_vec()));
                let profile: &[FloatPath] = sculpted_owned.as_deref().unwrap_or(base);
                if combine(profile, &part.footprint, Intersect).is_empty() {
                    continue;
                }
                let (direction, deficit) = if part.nominal.low >= world_z.high {
                    ("downward travel", world_z.high - part.swept.low)
                } else if part.nominal.high <= world_z.low {
                    ("upward travel", part.swept.high - world_z.low)
                } else {
                    ("the swept range", overlap.high - overlap.low)
                };
                return Err(format!(
                    "Moving {} collides with {} during {direction} (Z clearance deficit {deficit:.3} mm). Increase case clearance or reduce travel.",
                    part.id, body.body.id
                ));
            }
        }
    }
    Ok(())
}

impl crate::mechanical::MechanicalResolver<'_> {
    pub(in crate::mechanical) fn validate_gasket_motion(
        &mut self,
        components: &[(String, CaseOpening)],
        prepared: &PreparedCaseAssemblyIR,
    ) {
        if self.result.generation_blocked
            || !crate::mechanical::compilers::is_gasket_architecture(self.config)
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

pub(super) fn clear_foam(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    result: &mut MechanicalAssembly,
) -> Result<(), String> {
    let travel = config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL) + settings.tolerance;
    // Reserve fit clearance as well as the lateral tolerance used by validation.
    let margin =
        config.clearance.max(settings.tolerance) + settings.tolerance + OFFSET_GRID_ALLOWANCE;
    let supports: Vec<_> = result
        .case
        .bodies
        .iter()
        .filter(|body| matches!(body.body.id.as_str(), "bottom" | "top-case"))
        .flat_map(|body| body.body.features.iter().flatten())
        .filter_map(|feature| match feature {
            CaseFeature::SupportPrism {
                points, z, height, ..
            } => Some((points.clone(), *z, *z + *height)),
            _ => None,
        })
        .collect();
    for foam in result
        .case
        .bodies
        .iter_mut()
        .filter(|body| matches!(body.body.id.as_str(), "plate-foam" | "bottom-foam"))
    {
        let low = foam.body.z.unwrap_or(0.) - travel;
        let high = foam.body.z.unwrap_or(0.) + foam.body.thickness + travel;
        let mut exclusions = Vec::new();
        for (points, bottom, top) in &supports {
            if high > *bottom && low < *top {
                exclusions.extend(expanded_outline(
                    &[Contour {
                        points: points.clone(),
                        hole: false,
                    }],
                    margin,
                    result.revision,
                )?);
            }
        }
        if !exclusions.is_empty() {
            foam.contours = subtract_foam_exclusions(&foam.contours, &exclusions)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle_build() -> (ProjectDoc, Vec<Contour>) {
        let input: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
        ))
        .unwrap();
        (
            serde_json::from_value(input["document"].clone()).unwrap(),
            serde_json::from_value(input["contours"].clone()).unwrap(),
        )
    }

    #[test]
    fn resolution_blocks_a_backside_component_on_a_finalized_daughterboard_boss() {
        use crate::test_support::{definition, part_at, rectangle};
        let (mut document, contours) = rectangle_build();
        document
            .definitions
            .push(definition("socket", "utility", None));
        let mut part = part_at("back-socket", "socket", 39.8, 29.0);
        part.side = Side::Back;
        document.boards[0].part_ids.push(part.id.clone());
        document.parts.push(part);
        let config = document.mechanical.as_mut().unwrap();
        config.profiles.push(
            serde_json::from_value(serde_json::json!({
                "definitionId": "socket",
                "source": "test",
                "cutouts": [],
                "plateToPcb": 5.0,
                "clearanceVolumes": [{
                    "points": rectangle(-0.2, -0.2, 0.2, 0.2).points,
                "z": -4.5,
                "height": 1.0
                }]
            }))
            .unwrap(),
        );
        let clear = crate::mechanical::resolve(&document, &contours);
        assert!(!clear.generation_blocked, "{:?}", clear.diagnostics);

        document
            .mechanical
            .as_mut()
            .unwrap()
            .attachments
            .daughterboard = Some(DaughterboardSpec {
            id: "usb-bay".into(),
            preset: DaughterboardPreset::UnifiedC3,
            width: 36.0,
            depth: 20.0,
            thickness: 0.1,
            offset: Vec2::default(),
        });
        let assembly = crate::mechanical::resolve(&document, &contours);
        assert!(assembly.generation_blocked);
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|finding| finding.id == "mechanical:gasket-motion"
                    && finding.severity == Severity::Error
                    && finding
                        .message
                        .contains("back-socket collides with bottom during downward travel")
                    && finding.message.contains("Z clearance deficit 0.100 mm")),
            "{:?}; bottom: {:?}",
            assembly.diagnostics,
            assembly
                .case
                .bodies
                .iter()
                .find(|body| body.body.id == "bottom")
                .map(|shell| (&shell.body.z, &shell.body.mounts))
        );
    }

    #[test]
    fn negative_z_component_uses_downward_travel_and_tolerance() {
        use crate::test_support::rectangle;
        let (document, contours) = rectangle_build();
        let mut assembly = crate::mechanical::resolve(&document, &contours);
        let floor = assembly
            .case
            .bodies
            .iter_mut()
            .find(|body| body.body.id == "bottom")
            .unwrap();
        // Hold the finalized floor fixed. Normal resolution lowers the floor to
        // fit known components, which would conceal a regression in the sweep.
        floor.body.z = Some(-7.1);
        floor.body.thickness = 2.5;
        let mut config = document.mechanical.clone().unwrap();
        config.gasket_travel = Some(0.5);
        let settings = config.internal_gasket.as_ref().unwrap();
        let mut component = CaseOpening {
            z: -4.5,
            height: 1.0,
            points: rectangle(49.0, 30.0, 51.0, 32.0).points,
        };
        let error = validate(
            &config,
            settings,
            &assembly,
            &[("rear-socket".into(), component.clone())],
        )
        .unwrap_err();
        assert!(
            error.contains("rear-socket collides with bottom during downward travel"),
            "{error}"
        );
        assert!(error.contains("Z clearance deficit 0.450 mm"), "{error}");
        component.z = -4.04;
        validate(
            &config,
            settings,
            &assembly,
            &[("rear-socket".into(), component)],
        )
        .unwrap();
    }

    #[test]
    fn pcb_hard_stop_engages_at_nominal_travel_but_blocks_early_contact() {
        use crate::test_support::rectangle;
        let (document, contours) = rectangle_build();
        let config = document.mechanical.as_ref().unwrap();
        let settings = config.internal_gasket.as_ref().unwrap();
        let mut assembly = crate::mechanical::resolve(&document, &contours);
        let bottom = assembly
            .case
            .bodies
            .iter()
            .position(|body| body.body.id == "bottom")
            .unwrap();
        let support = |top| CaseFeature::SupportPrism {
            id: "hard-stop:0".into(),
            points: rectangle(20.0, 20.0, 24.0, 24.0).points,
            z: -1.8,
            height: top + 1.8,
        };
        assembly.case.bodies[bottom]
            .body
            .features
            .get_or_insert_with(Vec::new)
            .push(support(-1.7));
        validate(config, settings, &assembly, &[]).unwrap();
        *assembly.case.bodies[bottom]
            .body
            .features
            .as_mut()
            .unwrap()
            .last_mut()
            .unwrap() = support(-1.69);
        let error = validate(config, settings, &assembly, &[]).unwrap_err();
        assert!(
            error.contains("pcb-reference collides with bottom during downward travel"),
            "{error}"
        );
    }

    #[test]
    fn switch_plate_excludes_pcb_tab_and_flex_slot() {
        use crate::test_support::part_at;
        let (mut document, contours) = rectangle_build();
        document.outline.push(OutlineFeature::Polygon {
            id: "base".into(),
            anchor_part_id: None,
            points: contours[0].points.clone(),
            operation: Operation::Add,
        });
        let definition = crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|d| {
                d.generator
                    .as_ref()
                    .is_some_and(|g| g.source == "boardstudio/gasket_tab")
            })
            .unwrap();
        document.boards[0].outline_ids.push("base".into());
        document.boards[0].part_ids.push("pcb-tab".into());
        document
            .parts
            .push(part_at("pcb-tab", &definition.id, 25.0, 70.0));
        document.definitions.push(definition);
        document.flex_slots.insert(
            "board".into(),
            vec![FlexSlotSpec {
                id: "flex".into(),
                start: Vec2 { x: 36.0, y: 26.0 },
                end: Vec2 { x: 48.0, y: 26.0 },
                width_mm: 0.8,
                end_radius_mm: 0.4,
            }],
        );
        let (cache, _, _) = crate::geometry::outlines(&document, None, &[]);
        let outline = crate::geometry::resolve_board_outline(&document, &cache, "board").unwrap();
        let assembly = crate::mechanical::resolve(&document, &outline.base_board_contours);
        let pcb = assembly.pcb_reference.as_ref().unwrap();
        // Stay outside the plate carrier's independently generated support ears.
        let tab = Vec2 { x: 25.0, y: 72.0 };
        let slot = Vec2 { x: 42.0, y: 26.0 };
        assert!(inside_outline(tab, &pcb.contours));
        assert!(!inside_outline(tab, &assembly.plate_contours));
        assert!(!inside_outline(slot, &pcb.contours));
        assert!(inside_outline(slot, &assembly.plate_contours));
    }

    #[test]
    fn foam_clears_supports_only_within_its_swept_height() {
        let (mut document, contours) = rectangle_build();
        document.mechanical.as_mut().unwrap().plate_foam_thickness = 3.0;
        document.mechanical.as_mut().unwrap().bottom_foam_thickness = 1.0;
        let config = document.mechanical.as_ref().unwrap();
        let settings = config.internal_gasket.as_ref().unwrap();
        let mut assembly = crate::mechanical::resolve(&document, &contours);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let pcb = assembly.pcb_reference.clone();
        let plate = assembly.plate_contours.clone();
        let square = |x: f64| {
            vec![
                Vec2 { x, y: 20. },
                Vec2 { x: x + 4., y: 20. },
                Vec2 { x: x + 4., y: 24. },
                Vec2 { x, y: 24. },
            ]
        };
        assembly
            .case
            .bodies
            .iter_mut()
            .find(|b| b.body.id == "plate-foam")
            .unwrap()
            .contours
            .push(Contour {
                hole: true,
                points: square(10.),
            });
        assembly
            .case
            .bodies
            .iter_mut()
            .find(|b| b.body.id == "bottom")
            .unwrap()
            .body
            .features
            .as_mut()
            .unwrap()
            .extend([
                CaseFeature::SupportPrism {
                    id: "foam-support".into(),
                    points: square(30.),
                    z: 0.5,
                    height: 1.0,
                },
                CaseFeature::SupportPrism {
                    id: "bottom-foam-support".into(),
                    points: square(40.),
                    z: -2.5,
                    height: 0.5,
                },
                CaseFeature::SupportPrism {
                    id: "travel-only".into(),
                    points: square(60.),
                    z: 3.1,
                    height: 0.1,
                },
                CaseFeature::SupportPrism {
                    id: "above-foam".into(),
                    points: square(50.),
                    z: 4.,
                    height: 0.3,
                },
            ]);
        assert!(
            validate(config, settings, &assembly, &[])
                .unwrap_err()
                .contains("foam")
        );
        clear_foam(config, settings, &mut assembly).unwrap();
        let foam = assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "plate-foam")
            .unwrap();
        assert!(
            foam.contours
                .iter()
                .any(|c| c.hole && c.points.iter().any(|p| p.x < 30. && p.x > 29.))
        );
        assert!(
            !foam
                .contours
                .iter()
                .any(|c| c.hole && c.points.iter().any(|p| p.x > 49. && p.x < 55.))
        );
        assert!(
            foam.contours
                .iter()
                .any(|c| c.hole && c.points.iter().any(|p| (p.x - 10.).abs() < 1e-5))
        );
        assert!(
            foam.contours
                .iter()
                .any(|c| c.hole && c.points.iter().any(|p| p.x < 60. && p.x > 59.))
        );
        let bottom_foam = assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "bottom-foam")
            .unwrap();
        assert!(
            bottom_foam
                .contours
                .iter()
                .any(|c| c.hole && c.points.iter().any(|p| p.x < 40. && p.x > 39.))
        );
        assert_eq!(assembly.pcb_reference, pcb);
        assert_eq!(assembly.plate_contours, plate);
        validate(config, settings, &assembly, &[]).unwrap();
        assembly
            .case
            .bodies
            .iter_mut()
            .find(|b| b.body.id == "bottom")
            .unwrap()
            .body
            .features
            .as_mut()
            .unwrap()
            .push(CaseFeature::SupportPrism {
                id: "pcb-collision".into(),
                points: square(70.),
                z: -1.,
                height: 2.,
            });
        clear_foam(config, settings, &mut assembly).unwrap();
        assert!(
            validate(config, settings, &assembly, &[])
                .unwrap_err()
                .contains("pcb-reference")
        );
    }
}
