//! Direct preview of planar bands and trailing half-space cuts.
use super::{
    BodyOp, CaseKind, Feature, MeshBuffers, PreparedCaseIR, Z_EPS,
    bands::canonical_f64_bits,
    brep3d::orthonormal_frame,
    case_context, check_coordinates, check_op_span, contours, is_pure_flat_sheet,
    layered_and_3d_ops, preview_flat_sheet_mesh, region_features, region_inputs, snap_heights,
    snap_spans,
    tessellation::{chord_span, triangulate_planar_rings},
};
use crate::mesh::{Point3, Vector3, place_triangle, push_generated_triangle};
use cavalier_contours::{polyline::*, static_aabb2d_index::StaticAABB2DIndex};
use cgmath::InnerSpace;
use spade::Point2;
use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    f64::consts::{PI, TAU},
    rc::Rc,
};

const PREVIEW_POS_EPS: f64 = 1e-6;
const PREVIEW_DEFLECTION_MM: f64 = 0.15;
const PREVIEW_ANGULAR_RAD: f64 = 0.5;
const JOIN_EPS: f64 = 1e-5;
type Bounds = [f64; 4];
type Profile = Vec<PreviewRegion>;
type Triangle = [Point3; 3];

#[derive(Clone)]
struct PreviewRing(Rc<RingGeometry>);

struct RingGeometry {
    pline: Polyline<f64>,
    bounds: Bounds,
    index: OnceCell<StaticAABB2DIndex<f64>>,
    samples: OnceCell<Option<Vec<SampledSegment>>>,
    circle_steps: Option<usize>,
}

impl PreviewRing {
    fn new(pline: Polyline<f64>) -> Option<Self> {
        Self::with_steps(pline, None)
    }

    fn with_steps(mut pline: Polyline<f64>, circle_steps: Option<usize>) -> Option<Self> {
        if let Some(clean) = pline.remove_repeat_pos(PREVIEW_POS_EPS) {
            pline = clean;
        }
        let area = pline.area();
        if pline.vertex_count() < 2 || !area.is_finite() || area == 0. {
            return None;
        }
        if area < 0. {
            pline.invert_direction_mut();
        }
        let b = pline.extents()?;
        let bounds = [b.min_x, b.min_y, b.max_x, b.max_y];
        if !bounds.into_iter().all(super::admissible_coordinate) {
            return None;
        }
        Some(Self(Rc::new(RingGeometry {
            pline,
            bounds,
            index: OnceCell::new(),
            samples: OnceCell::new(),
            circle_steps,
        })))
    }

    fn polygon(points: impl IntoIterator<Item = [f64; 2]>) -> Option<Self> {
        let mut pline = Polyline::new_closed();
        for [x, y] in points {
            pline.add(x, y, 0.);
        }
        Self::new(pline)
    }

    fn circle(center: [f64; 2], radius: f64, steps: Option<usize>) -> Option<Self> {
        if radius <= contours::POSITION_EPS {
            return None;
        }
        let [x, y] = center;
        let mut pline = Polyline::new_closed();
        pline.add(x + radius, y, 1.);
        pline.add(x - radius, y, 1.);
        Self::with_steps(pline, steps)
    }

    fn same_path(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0.pline.vertex_data == other.0.pline.vertex_data
    }

    fn is_coaxial(&self, center: [f64; 2]) -> bool {
        self.0.pline.iter_segments().all(|(a, b)| {
            if a.bulge == 0. {
                return false;
            }
            let (_, c) = seg_arc_radius_and_center(a, b);
            (c.x - center[0]).hypot(c.y - center[1]) <= PREVIEW_POS_EPS
        })
    }

    fn samples(&self) -> Option<&[SampledSegment]> {
        self.0
            .samples
            .get_or_init(|| sample_polyline(self))
            .as_deref()
    }

    fn index(&self) -> &StaticAABB2DIndex<f64> {
        self.0
            .index
            .get_or_init(|| self.0.pline.create_approx_aabb_index())
    }
}

#[derive(Clone)]
struct PreviewRegion {
    outer: PreviewRing,
    holes: Vec<PreviewRing>,
}

impl PreviewRegion {
    fn filled(outer: PreviewRing) -> Self {
        Self {
            outer,
            holes: vec![],
        }
    }

    fn rings(&self) -> impl Iterator<Item = &PreviewRing> {
        std::iter::once(&self.outer).chain(&self.holes)
    }
}

fn disjoint(a: &PreviewRing, b: &PreviewRing) -> bool {
    let [ax, ay, ax_max, ay_max] = a.0.bounds;
    let [bx, by, bx_max, by_max] = b.0.bounds;
    ax_max + PREVIEW_POS_EPS < bx
        || bx_max + PREVIEW_POS_EPS < ax
        || ay_max + PREVIEW_POS_EPS < by
        || by_max + PREVIEW_POS_EPS < ay
}

fn fits(outer: &PreviewRing, inner: &PreviewRing) -> bool {
    let [ax, ay, ax_max, ay_max] = outer.0.bounds;
    let [bx, by, bx_max, by_max] = inner.0.bounds;
    ax <= bx + PREVIEW_POS_EPS
        && ay <= by + PREVIEW_POS_EPS
        && ax_max + PREVIEW_POS_EPS >= bx_max
        && ay_max + PREVIEW_POS_EPS >= by_max
}

fn pair(a: &PreviewRing, b: &PreviewRing, op: BooleanOp) -> Option<BooleanResult<Polyline<f64>>> {
    let result = a.0.pline.boolean_opt(
        &b.0.pline,
        op,
        &PlineBooleanOptions {
            pos_equal_eps: PREVIEW_POS_EPS,
            collapsed_area_eps: Some(1e-8),
            pline1_aabb_index: Some(a.index()),
        },
    );
    (!matches!(result.result_info, BooleanResultInfo::InvalidInput)).then_some(result)
}

fn contains(outer: &PreviewRing, inner: &PreviewRing) -> Option<bool> {
    if !fits(outer, inner) {
        return Some(false);
    }
    let [left, bottom, right, top] = inner.0.bounds;
    if outer
        .index()
        .query_iter(
            left - PREVIEW_POS_EPS,
            bottom - PREVIEW_POS_EPS,
            right + PREVIEW_POS_EPS,
            top + PREVIEW_POS_EPS,
        )
        .next()
        .is_none()
    {
        return Some(
            outer
                .0
                .pline
                .winding_number(inner.0.pline.vertex_data.first()?.pos())
                != 0,
        );
    }
    Some(matches!(
        pair(outer, inner, BooleanOp::And)?.result_info,
        BooleanResultInfo::Pline2InsidePline1
    ))
}

fn result_rings(rings: Vec<BooleanResultPline<Polyline<f64>>>) -> Option<Vec<PreviewRing>> {
    rings
        .into_iter()
        .map(|item| PreviewRing::new(item.pline))
        .collect()
}

fn assign_holes(outers: Vec<PreviewRing>, holes: Vec<PreviewRing>) -> Option<Profile> {
    let mut regions: Profile = outers.into_iter().map(PreviewRegion::filled).collect();
    for hole in holes {
        let mut owner = None;
        for (i, region) in regions.iter().enumerate() {
            if contains(&region.outer, &hole)? {
                if owner.is_some() {
                    return None;
                }
                owner = Some(i);
            }
        }
        regions[owner?].holes.push(hole);
    }
    Some(regions)
}

/// Union a pair whose material exteriors overlap. Keep only the portions of
/// either side's voids that the other material has not filled.
fn merge_regions(a: &PreviewRegion, b: &PreviewRegion) -> Option<Option<PreviewRegion>> {
    if disjoint(&a.outer, &b.outer) {
        return Some(None);
    }
    for (region, added) in [(a, b), (b, a)] {
        for hole in &region.holes {
            if contains(hole, &added.outer)? {
                return Some(None); // An island inside an owned void.
            }
        }
    }
    let outer = pair(&a.outer, &b.outer, BooleanOp::Or)?;
    if matches!(outer.result_info, BooleanResultInfo::Disjoint) {
        return Some(None);
    }
    let outer_ring = match outer.result_info {
        BooleanResultInfo::Pline2InsidePline1 | BooleanResultInfo::Overlapping => a.outer.clone(),
        BooleanResultInfo::Pline1InsidePline2 => b.outer.clone(),
        _ => {
            let [ring] = result_rings(outer.pos_plines)?.try_into().ok()?;
            ring
        }
    };
    let mut holes = result_rings(outer.neg_plines)?;
    for (region, added) in [(a, b), (b, a)] {
        for hole in &region.holes {
            if disjoint(hole, &added.outer) {
                holes.push(hole.clone());
                continue;
            }
            let trimmed = pair(hole, &added.outer, BooleanOp::Not)?;
            if !trimmed.neg_plines.is_empty() {
                return None;
            }
            holes.extend(result_rings(trimmed.pos_plines)?);
        }
    }
    for a_hole in &a.holes {
        for b_hole in &b.holes {
            if !disjoint(a_hole, b_hole) {
                let overlap = pair(a_hole, b_hole, BooleanOp::And)?;
                holes.extend(result_rings(overlap.pos_plines)?);
            }
        }
    }
    // A clipped void can share edges with the intersection of two voids.
    // Consolidate only when both inputs had holes.
    if !a.holes.is_empty() && !b.holes.is_empty() {
        let mut voids = vec![];
        for hole in holes {
            union_preview(&mut voids, PreviewRegion::filled(hole))?;
        }
        if voids.iter().any(|region| !region.holes.is_empty()) {
            return None;
        }
        holes = voids.into_iter().map(|region| region.outer).collect();
    }
    Some(Some(PreviewRegion {
        outer: outer_ring,
        holes,
    }))
}

fn union_preview(profile: &mut Profile, mut added: PreviewRegion) -> Option<()> {
    let mut i = 0;
    while i < profile.len() {
        if let Some(merged) = merge_regions(&profile[i], &added)? {
            added = merged;
            profile.remove(i);
            i = 0; // The grown exterior may now reach an earlier island.
        } else {
            i += 1;
        }
    }
    profile.push(added);
    Some(())
}

fn difference_region(region: &PreviewRegion, cutter: &PreviewRing) -> Option<Profile> {
    if disjoint(&region.outer, cutter) {
        return Some(vec![region.clone()]);
    }
    if region.outer.same_path(cutter) {
        return Some(vec![]);
    }
    let mut cutter = cutter.clone();
    let mut holes = region.holes.clone();
    let mut i = 0;
    while i < holes.len() {
        if disjoint(&cutter, &holes[i]) {
            i += 1;
            continue;
        }
        let merged = pair(&cutter, &holes[i], BooleanOp::Or)?;
        if matches!(merged.result_info, BooleanResultInfo::Disjoint) {
            i += 1;
            continue;
        }
        if matches!(merged.result_info, BooleanResultInfo::Pline1InsidePline2)
            || cutter.same_path(&holes[i])
        {
            return Some(vec![region.clone()]);
        }
        if !merged.neg_plines.is_empty() {
            return None;
        }
        let [merged_ring] = result_rings(merged.pos_plines)?.try_into().ok()?;
        cutter = merged_ring;
        holes.swap_remove(i);
        i = 0;
    }
    let result = pair(&region.outer, &cutter, BooleanOp::Not)?;
    let outers = result_rings(result.pos_plines)?;
    if outers.is_empty() {
        return Some(vec![]);
    }
    holes.extend(result_rings(result.neg_plines)?);
    if matches!(result.result_info, BooleanResultInfo::Pline2InsidePline1) {
        let [outer] = outers.try_into().ok()?;
        return Some(vec![PreviewRegion { outer, holes }]);
    }
    if matches!(result.result_info, BooleanResultInfo::Disjoint) {
        return Some(vec![region.clone()]);
    }
    assign_holes(outers, holes)
}

fn difference_preview(profile: &[PreviewRegion], cutter: &PreviewRing) -> Option<Profile> {
    let mut result = vec![];
    for region in profile {
        result.extend(difference_region(region, cutter)?);
    }
    Some(result)
}

fn intersect_region(region: &PreviewRegion, ring: &PreviewRing) -> Option<Profile> {
    if disjoint(&region.outer, ring) {
        return Some(vec![]);
    }
    let intersection = pair(&region.outer, ring, BooleanOp::And)?;
    let mut material = assign_holes(
        result_rings(intersection.pos_plines)?,
        result_rings(intersection.neg_plines)?,
    )?;
    for hole in &region.holes {
        if !disjoint(ring, hole) {
            material = difference_preview(&material, hole)?;
        }
    }
    Some(material)
}

fn subtract_preview(a: &[PreviewRegion], b: &[PreviewRegion]) -> Option<Profile> {
    let mut remaining = a.to_vec();
    for cut in b {
        let mut next = vec![];
        for region in remaining {
            next.extend(difference_region(&region, &cut.outer)?);
            for island in &cut.holes {
                next.extend(intersect_region(&region, island)?);
            }
        }
        remaining = next;
    }
    Some(remaining)
}

fn checked_region(outer: PreviewRing, holes: Vec<PreviewRing>) -> Option<PreviewRegion> {
    for (i, hole) in holes.iter().enumerate() {
        if !contains(&outer, hole)? {
            return None;
        }
        for other in &holes[..i] {
            if !disjoint(hole, other)
                && !matches!(
                    pair(hole, other, BooleanOp::And)?.result_info,
                    BooleanResultInfo::Disjoint
                )
            {
                return None;
            }
        }
    }
    Some(PreviewRegion { outer, holes })
}

#[derive(Clone, Copy)]
struct Cone {
    center: [f64; 2],
    radii: [f64; 2],
}

impl Cone {
    fn radius(self, z: f64, [low, high]: [f64; 2]) -> f64 {
        let [r0, r1] = self.radii;
        if z == high {
            r1
        } else {
            r0 + (r1 - r0) * (z - low) / (high - low)
        }
    }
}

struct ActiveCone {
    small: PreviewRing,
    large: PreviewRing,
}

impl ActiveCone {
    fn permits(&self, ring: &PreviewRing, subtract: bool) -> Option<bool> {
        if disjoint(&self.large, ring) {
            return Some(true);
        }
        let overlap = pair(&self.large, ring, BooleanOp::And)?;
        if overlap.pos_plines.is_empty()
            || matches!(overlap.result_info, BooleanResultInfo::Pline1InsidePline2)
        {
            return Some(true);
        }
        Some(subtract && (self.small.same_path(ring) || contains(&self.small, ring)?))
    }
}

enum Operation {
    Add(Profile),
    Cut(Profile),
    Bore(PreviewRing),
    Taper(Cone),
}

struct FeatureOp {
    span: [f64; 2],
    operation: Operation,
}

fn apply(
    initial: &[PreviewRegion],
    features: &[FeatureOp],
    mask: &[bool],
    band: [f64; 2],
    z: f64,
) -> Option<Profile> {
    let mut result = initial.to_vec();
    let mut active_cones: Vec<ActiveCone> = vec![];
    for (feature, &active) in features.iter().zip(mask) {
        if !active {
            continue;
        }
        let check = |ring: &PreviewRing, subtract| {
            for cone in &active_cones {
                if !cone.permits(ring, subtract)? {
                    return None;
                }
            }
            Some(())
        };
        match &feature.operation {
            Operation::Add(profile) => {
                for region in profile {
                    for ring in region.rings() {
                        check(ring, false)?;
                    }
                    union_preview(&mut result, region.clone())?;
                }
            }
            Operation::Cut(profile) => {
                for ring in profile.iter().flat_map(PreviewRegion::rings) {
                    check(ring, true)?;
                }
                result = subtract_preview(&result, profile)?;
            }
            Operation::Bore(ring) => {
                check(ring, true)?;
                result = difference_preview(&result, ring)?;
            }
            Operation::Taper(cone) => {
                let [r0, r1] = band.map(|end| cone.radius(end, feature.span));
                let small = PreviewRing::circle(cone.center, r0.min(r1), None)?;
                let large = PreviewRing::circle(cone.center, r0.max(r1), None)?;
                check(&large, false)?;
                let steps = circle_steps(cone.radii[0].max(cone.radii[1]))?;
                let section =
                    PreviewRing::circle(cone.center, cone.radius(z, feature.span), Some(steps))?;
                let mut owner = None;
                let mut overlaps_exterior = false;
                'regions: for (i, region) in result.iter().enumerate() {
                    if disjoint(&region.outer, &large) {
                        continue;
                    }
                    let overlap = pair(&region.outer, &large, BooleanOp::And)?;
                    overlaps_exterior |= !overlap.pos_plines.is_empty();
                    if !matches!(overlap.result_info, BooleanResultInfo::Pline2InsidePline1) {
                        if !overlap.pos_plines.is_empty() {
                            return None;
                        }
                        continue;
                    }
                    let mut keep = vec![];
                    for hole in &region.holes {
                        if disjoint(hole, &large) {
                            keep.push(hole.clone());
                            continue;
                        }
                        let overlap = pair(hole, &large, BooleanOp::And)?;
                        if matches!(overlap.result_info, BooleanResultInfo::Disjoint) {
                            keep.push(hole.clone());
                        } else if matches!(
                            overlap.result_info,
                            BooleanResultInfo::Pline2InsidePline1
                        ) || hole.same_path(&large)
                        {
                            // The cone can still belong to a separate material
                            // island inside this void, such as a bored boss.
                            continue 'regions;
                        } else if !hole.is_coaxial(cone.center) {
                            return None;
                        } else {
                            // Coaxial cone bores use the exact hole radius instead of the
                            // padded bounding-box fit so preview matches the exact kernel.
                            let [hx0, hy0, hx1, hy1] = hole.0.bounds;
                            let [sx0, sy0, sx1, sy1] = small.0.bounds;
                            let hole_radius = (hx1 - hx0).max(hy1 - hy0) / 2.;
                            let cone_radius = (sx1 - sx0).max(sy1 - sy0) / 2.;
                            if hole_radius > cone_radius {
                                return None;
                            }
                        }
                    }
                    if owner.replace((i, keep)).is_some() {
                        return None;
                    }
                }
                if let Some((i, mut holes)) = owner {
                    holes.push(section);
                    result[i].holes = holes;
                    active_cones.push(ActiveCone { small, large });
                } else if overlaps_exterior {
                    return None;
                }
            }
        }
    }
    Some(result)
}

fn same_profile(a: &[PreviewRegion], b: &[PreviewRegion]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.holes.len() == b.holes.len() && a.rings().zip(b.rings()).all(|(a, b)| a.same_path(b))
        })
}

struct Band {
    low: f64,
    high: f64,
    lower: Rc<Profile>,
    upper: Rc<Profile>,
}

fn bands(
    heights: &[f64],
    initial: Option<([f64; 2], &[PreviewRegion])>,
    features: &[FeatureOp],
    // Features at index >= limit are forced inactive. The pre-opening pass
    // passes the FULL feature list with a limit so its masks have the same
    // length as the full pass's — a sliced list made every shared-cache
    // key miss (Vec<bool> length mismatch).
    limit: usize,
    profiles: &mut HashMap<(bool, Vec<bool>), Rc<Profile>>,
) -> Option<Vec<Band>> {
    let mut bands: Vec<Band> = vec![];
    for window in heights.windows(2) {
        let [low, high] = [window[0], window[1]];
        let base = initial.filter(|([base, top], _)| low >= *base && high <= *top);
        let mask: Vec<_> = features
            .iter()
            .enumerate()
            .map(|(index, f)| index < limit && low >= f.span[0] && high <= f.span[1])
            .collect();
        let cone = features
            .iter()
            .zip(&mask)
            .any(|(f, &active)| active && matches!(f.operation, Operation::Taper(_)));
        let at = |z, mask| {
            apply(
                base.map_or(&[], |(_, profile)| profile),
                features,
                mask,
                [low, high],
                z,
            )
            .map(Rc::new)
        };
        let (lower, upper) = if cone {
            (at(low, &mask)?, at(high, &mask)?)
        } else {
            let profile = match profiles.entry((base.is_some(), mask)) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.get().clone(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let profile = at(low, &entry.key().1)?;
                    entry.insert(profile).clone()
                }
            };
            if let Some(last) = bands.last_mut()
                && Rc::ptr_eq(&last.lower, &last.upper)
                && (Rc::ptr_eq(&last.lower, &profile) || same_profile(&last.lower, &profile))
            {
                last.high = high;
                continue;
            }
            (Rc::clone(&profile), profile)
        };
        bands.push(Band {
            low,
            high,
            lower,
            upper,
        });
    }
    Some(bands)
}

fn region_from_feature(feature: Feature) -> Option<FeatureOp> {
    let operation = if let Some((center, r0, r1)) = feature.cone {
        Operation::Taper(Cone {
            center,
            radii: [r0, r1],
        })
    } else {
        let ring = PreviewRing::new(feature.ring.pline().clone())?;
        if feature.add {
            Operation::Add(vec![PreviewRegion::filled(ring)])
        } else {
            Operation::Bore(ring)
        }
    };
    Some(FeatureOp {
        span: [feature.low, feature.high],
        operation,
    })
}

fn preview_regions(input: &PreparedCaseIR) -> Option<Vec<Triangle>> {
    let prepared = region_inputs(input).ok()?;
    let mut triangles = vec![];
    for (i, (outer, holes)) in prepared.normalized.iter().enumerate() {
        let outer = PreviewRing::polygon(outer.iter().copied())?;
        let holes = holes
            .iter()
            .map(|hole| PreviewRing::polygon(hole.iter().copied()))
            .collect::<Option<_>>()?;
        let initial = [checked_region(outer, holes)?];
        let (mut features, before_openings) = region_features(input, &prepared, i, true).ok()?;
        let (heights, span) = snap_heights(
            [prepared.base, prepared.base + prepared.total],
            &mut features,
        );
        let mut features = features
            .into_iter()
            .map(region_from_feature)
            .collect::<Option<Vec<_>>>()?;
        let region = &input.regions[i];
        if input.body.kind != CaseKind::Plate {
            let gaskets = &mut features[region.cavities.len()..][..region.gaskets.len()];
            for (feature, gasket) in gaskets.iter_mut().zip(&region.gaskets) {
                let Operation::Bore(outer) = &feature.operation else {
                    return None;
                };
                let mut cutter = vec![PreviewRegion::filled(outer.clone())];
                for hole in &gasket.holes {
                    let ring = PreviewRing::new(contours::polygon(hole).ok()?.pline().clone())?;
                    cutter = difference_preview(&cutter, &ring)?;
                }
                feature.operation = Operation::Cut(cutter);
            }
        }
        let stock = Some((span, initial.as_slice()));
        // One shared profile cache: the pre-opening connectivity bands reuse the
        // full pass's `apply` evaluations instead of re-running 2D CSG per Z-span.
        let mut profiles = HashMap::new();
        let layers = bands(&heights, stock, &features, features.len(), &mut profiles)?;
        if !input.body.allow_multi_shell
            && before_openings < features.len()
            && !connected(&bands(
                &heights,
                stock,
                &features,
                before_openings,
                &mut profiles,
            )?)?
        {
            return None;
        }
        let start = triangles.len();
        mesh_bands(&layers, &mut triangles)?;
        let require_single = !input.body.allow_multi_shell && before_openings == features.len();
        if !surface_components(&triangles[start..], require_single) {
            return None;
        }
    }
    Some(triangles)
}

fn op_ring(exact: &boardstudio_contracts::ExactRing, id: &str, hole: bool) -> Option<PreviewRing> {
    PreviewRing::new(
        contours::exact_ring_to_ring(exact, id, hole)
            .ok()?
            .pline()
            .clone(),
    )
}

fn preview_ops(input: &PreparedCaseIR, ops: &[BodyOp]) -> Option<Vec<Triangle>> {
    let mut features = Vec::with_capacity(ops.len());
    let mut extrudes = vec![];
    let mut constrained = vec![];
    for op in ops {
        let (id, low, high, operation) = match op {
            BodyOp::Extrude {
                id,
                outer,
                holes,
                z_min,
                z_max,
                ..
            } => {
                let outer = op_ring(outer, id, false)?;
                let holes = holes
                    .iter()
                    .map(|hole| op_ring(hole, id, true))
                    .collect::<Option<_>>()?;
                extrudes.push(outer.clone());
                (
                    id,
                    z_min,
                    z_max,
                    Operation::Add(vec![checked_region(outer, holes)?]),
                )
            }
            BodyOp::UnionPrism {
                id,
                ring,
                z_min,
                z_max,
                allow_exterior,
                ..
            } => {
                let ring = op_ring(ring, id, false)?;
                if !allow_exterior {
                    constrained.push(ring.clone());
                }
                (
                    id,
                    z_min,
                    z_max,
                    Operation::Add(vec![PreviewRegion::filled(ring)]),
                )
            }
            BodyOp::SubtractPrism {
                id,
                ring,
                z_min,
                z_max,
                ..
            } => (id, z_min, z_max, Operation::Bore(op_ring(ring, id, false)?)),
            BodyOp::UnionCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                let ring = PreviewRing::circle([at.x, at.y], *radius, None)?;
                (
                    id,
                    z_min,
                    z_max,
                    Operation::Add(vec![PreviewRegion::filled(ring)]),
                )
            }
            BodyOp::SubtractCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            } => (
                id,
                z_min,
                z_max,
                Operation::Bore(PreviewRing::circle([at.x, at.y], *radius, None)?),
            ),
            BodyOp::SubtractCone {
                id,
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                ..
            } => {
                if r_bottom == r_top || r_bottom.min(*r_top) <= contours::POSITION_EPS {
                    return None;
                }
                let cone = Cone {
                    center: [at.x, at.y],
                    radii: [*r_bottom, *r_top],
                };
                PreviewRing::circle(cone.center, r_bottom.max(*r_top), None)?;
                (id, z_min, z_max, Operation::Taper(cone))
            }
            BodyOp::StepRabbet {
                id,
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
                if *inset == 0. {
                    return None;
                }
                let ring = op_ring(ring, id, false)?;
                // Cavalier offsets a CCW ring inward for a positive distance.
                let offsets = ring.0.pline.parallel_offset_opt(
                    inset.abs(),
                    &PlineOffsetOptions {
                        handle_self_intersects: false,
                        touching_loop_behavior: TouchingLoopBehavior::Separate,
                        coincident_segment_behavior: CoincidentSegmentBehavior::Discard,
                        ..Default::default()
                    },
                );
                let inner = {
                    // Cavalier reports inward-offset islands and trapped voids as
                    // separate loops. Keep the exact kernel's sign convention
                    // (contours.rs): positive-area loops are material, the rest are
                    // voids owned by an outer loop.
                    let mut outers = vec![];
                    let mut holes = vec![];
                    for pline in offsets {
                        let positive = pline.area() > 0.0;
                        let ring = PreviewRing::new(pline)?;
                        if positive {
                            outers.push(ring);
                        } else {
                            holes.push(ring);
                        }
                    }
                    if outers.is_empty() {
                        return None;
                    }
                    assign_holes(outers, holes)?
                };
                let cutter = if *inset > 0. {
                    subtract_preview(&[PreviewRegion::filled(ring)], &inner)?
                } else {
                    inner
                };
                (id, z_min, z_max, Operation::Cut(cutter))
            }
            BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. } => return None,
        };
        check_op_span(id, *low, *high).ok()?;
        features.push(FeatureOp {
            span: [*low, *high],
            operation,
        });
    }
    if !constrained.is_empty() {
        let mut footprint = vec![];
        for ring in extrudes {
            union_preview(&mut footprint, PreviewRegion::filled(ring))?;
        }
        for ring in constrained {
            if !subtract_preview(&[PreviewRegion::filled(ring)], &footprint)?.is_empty() {
                return None;
            }
        }
    }
    let mut spans: Vec<_> = features.iter().map(|f| f.span).collect();
    let heights = snap_spans(&mut spans, false);
    for (feature, span) in features.iter_mut().zip(spans) {
        feature.span = span;
    }
    let mut profiles = HashMap::new();
    let layers = bands(&heights, None, &features, features.len(), &mut profiles)?;
    let mut triangles = vec![];
    mesh_bands(&layers, &mut triangles)?;
    surface_components(&triangles, !input.body.allow_multi_shell).then_some(triangles)
}

// A solid's bands join through an area of common material at their shared Z.
// Count components without constructing B-rep shells.
fn connected(bands: &[Band]) -> Option<bool> {
    let mut components = Components::default();
    let mut previous: &[PreviewRegion] = &[];
    let mut previous_ids = vec![];
    for band in bands {
        if band.lower.len() != band.upper.len() {
            return None;
        }
        let ids: Vec<_> = band.lower.iter().map(|_| components.add()).collect();
        for (lower, &id) in band.lower.iter().zip(&ids) {
            for (upper, &old) in previous.iter().zip(&previous_ids) {
                if disjoint(&lower.outer, &upper.outer) {
                    continue;
                }
                if lower.outer.same_path(&upper.outer) {
                    // Strictly interior holes cannot remove the shared outer collar.
                    components.join(id, old);
                    continue;
                }
                let mut overlap = intersect_region(lower, &upper.outer)?;
                for hole in &upper.holes {
                    overlap = difference_preview(&overlap, hole)?;
                }
                if !overlap.is_empty() {
                    components.join(id, old);
                }
            }
        }
        previous = &band.upper;
        previous_ids = ids;
    }
    Some(components.count == 1)
}

#[derive(Default)]
struct Components {
    parents: Vec<usize>,
    count: usize,
}

impl Components {
    fn add(&mut self) -> usize {
        let index = self.parents.len();
        self.parents.push(index);
        self.count += 1;
        index
    }

    fn root(&mut self, mut i: usize) -> usize {
        while self.parents[i] != i {
            self.parents[i] = self.parents[self.parents[i]];
            i = self.parents[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let a = self.root(a);
        let b = self.root(b);
        if a != b {
            self.parents[a] = b;
            self.count -= 1;
        }
    }
}

// Shared undirected edges identify boundary components and reject non-manifold
// edge touches (> 2 incident triangles) or corner-only touches (0 shared edges).
type EdgeUse = (usize, u8, i8);
fn surface_components(triangles: &[Triangle], require_single: bool) -> bool {
    let mut components = Components::default();
    let mut edges: HashMap<([u64; 3], [u64; 3]), EdgeUse> =
        HashMap::with_capacity((triangles.len() * 3) / 2);
    let vertex_key = |p: Point3| [p.x, p.y, p.z].map(canonical_f64_bits);
    for triangle in triangles {
        let id = components.add();
        let keys = triangle.map(vertex_key);
        for (a, b) in [(keys[0], keys[1]), (keys[1], keys[2]), (keys[2], keys[0])] {
            // Directed winding must cancel across a shared edge: +1 for a < b,
            // -1 for a > b. Equal orientations mark inverted adjacent triangles.
            let (key, direction) = if a <= b { ((a, b), 1i8) } else { ((b, a), -1) };
            match edges.get_mut(&key) {
                Some(&mut (owner, ref mut uses, ref mut balance)) => {
                    *uses = uses.saturating_add(1);
                    *balance = balance.saturating_add(direction);
                    if *uses > 2 {
                        return false;
                    }
                    components.join(id, owner);
                }
                None => {
                    edges.insert(key, (id, 1, direction));
                }
            }
        }
    }
    // Open cracks leave boundary edges used once; inverted pairs keep two uses
    // but carry a non-zero winding balance.
    if !edges
        .values()
        .all(|&(_, uses, balance)| uses == 2 && balance == 0)
    {
        return false;
    }
    if components.count == 0 || (require_single && components.count != 1) {
        return false;
    }
    if components.count > 1 {
        // Distinct shells sharing a vertex are non-manifold at STL export
        // (brep.rs); reject corner-only contacts the edge map cannot see.
        let mut owner: HashMap<[u64; 3], usize> = HashMap::with_capacity(triangles.len());
        for (i, triangle) in triangles.iter().enumerate() {
            let root = components.root(i);
            for key in triangle.map(vertex_key) {
                match owner.get(&key) {
                    Some(&first) if first != root => return false,
                    Some(_) => {}
                    None => {
                        owner.insert(key, root);
                    }
                }
            }
        }
    }
    let mut volumes = vec![0.; triangles.len()];
    for (i, &[a, b, c]) in triangles.iter().enumerate() {
        let root = components.root(i);
        let o = triangles[root][0];
        volumes[root] += (a - o).dot((b - o).cross(c - o));
    }
    volumes
        .iter()
        .enumerate()
        .all(|(i, &volume)| components.root(i) != i || volume.is_finite() && volume > 0.)
}

#[derive(Clone, Copy)]
struct Arc {
    center: Point2<f64>,
    radius: f64,
    start: f64,
    sweep: f64,
}

impl Arc {
    fn fraction(self, angle: f64) -> f64 {
        let delta = (angle - self.start) * self.sweep.signum();
        delta.rem_euclid(TAU) / self.sweep.abs()
    }
}

struct SampledSegment {
    ends: [Point2<f64>; 2],
    bounds: Bounds,
    arc: Option<Arc>,
    interior: Vec<Point2<f64>>,
}

fn circle_steps(radius: f64) -> Option<usize> {
    if !radius.is_finite() || radius <= 0. {
        return None;
    }
    let chord_span = chord_span(radius, PREVIEW_DEFLECTION_MM);
    let steps = (TAU / PREVIEW_ANGULAR_RAD.min(chord_span)).ceil() as usize;
    let steps = steps.max(12).checked_next_multiple_of(4)?;
    (i32::try_from(steps).is_ok()).then_some(steps)
}

fn distance_squared(a: Point2<f64>, b: Point2<f64>) -> f64 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2)
}

fn sample_polyline(ring: &PreviewRing) -> Option<Vec<SampledSegment>> {
    ring.0
        .pline
        .iter_segments()
        .map(|(a, b)| {
            let ends = [Point2::new(a.x, a.y), Point2::new(b.x, b.y)];
            let bounds = seg_bounding_box(a, b);
            let bounds = [bounds.min_x, bounds.min_y, bounds.max_x, bounds.max_y];
            let mut segment = SampledSegment {
                ends,
                bounds,
                arc: None,
                interior: vec![],
            };
            if a.bulge != 0. {
                let (radius, c) = seg_arc_radius_and_center(a, b);
                let arc = Arc {
                    center: Point2::new(c.x, c.y),
                    radius,
                    start: (a.y - c.y).atan2(a.x - c.x),
                    sweep: 4. * a.bulge.atan(),
                };
                // The angle grid is shared by arcs on the same circle even when a
                // Boolean joins or splits the original arc at a different vertex.
                let steps = ring.0.circle_steps.or_else(|| circle_steps(radius))?;
                let step = TAU / steps as f64;
                let end = arc.start + arc.sweep;
                let first = (arc.start.min(end) / step).ceil() as i32;
                let last = (arc.start.max(end) / step).floor() as i32;
                for i in first..=last {
                    let angle = f64::from(i) * step;
                    let (sin, cos) = angle.sin_cos();
                    let point = Point2::new(c.x + radius * cos, c.y + radius * sin);
                    if ends
                        .iter()
                        .all(|&end| distance_squared(end, point) > PREVIEW_POS_EPS.powi(2))
                    {
                        segment.interior.push(point);
                    }
                }
                if segment.interior.is_empty() && arc.sweep.abs() > PI / 2. {
                    let (sin, cos) = (arc.start + arc.sweep / 2.).sin_cos();
                    segment
                        .interior
                        .push(Point2::new(c.x + radius * cos, c.y + radius * sin));
                }
                segment.arc = Some(arc);
            }
            Some(segment)
        })
        .collect()
}

impl SampledSegment {
    fn interior_fraction(&self, point: Point2<f64>) -> Option<f64> {
        if self
            .ends
            .iter()
            .any(|&end| distance_squared(end, point) <= PREVIEW_POS_EPS.powi(2))
        {
            return None;
        }
        let [a, b] = self.ends;
        let fraction = if let Some(arc) = self.arc {
            let dx = point.x - arc.center.x;
            let dy = point.y - arc.center.y;
            if (dx.hypot(dy) - arc.radius).abs() > JOIN_EPS {
                return None;
            }
            arc.fraction(dy.atan2(dx))
        } else {
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let px = point.x - a.x;
            let py = point.y - a.y;
            if (dx * py - dy * px).abs() > JOIN_EPS * dx.hypot(dy) {
                return None;
            }
            (dx * px + dy * py) / (dx * dx + dy * dy)
        };
        (fraction > 0. && fraction < 1.).then_some(fraction)
    }
}

type Partitions = Vec<Vec<(f64, Point2<f64>)>>;

struct Level {
    z: f64,
    up: Rc<Profile>,
    down: Rc<Profile>,
    partitions: HashMap<*const RingGeometry, Partitions>,
}

impl Level {
    fn new(z: f64, below: &Rc<Profile>, above: &Rc<Profile>) -> Option<Self> {
        let empty = Rc::new(vec![]);
        let (up, down) = if Rc::ptr_eq(below, above) || same_profile(below, above) {
            (Rc::clone(&empty), empty)
        } else if below.is_empty() || above.is_empty() {
            (Rc::clone(below), Rc::clone(above))
        } else {
            (
                Rc::new(subtract_preview(below, above)?),
                Rc::new(subtract_preview(above, below)?),
            )
        };
        let mut rings: HashMap<_, &PreviewRing> = HashMap::new();
        for profile in [below, above, &up, &down] {
            for ring in profile.iter().flat_map(PreviewRegion::rings) {
                rings.insert(Rc::as_ptr(&ring.0), ring);
            }
        }
        let mut points = vec![];
        for ring in rings.values() {
            for segment in ring.samples()? {
                points.push(segment.ends[0]);
                points.extend_from_slice(&segment.interior);
            }
        }
        points.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
        // Canonical XY coordinates are shared by both cap and wall consumers.
        // Keep the first member of each near-duplicate cluster in X order.
        let mut unique = Vec::<Point2<f64>>::with_capacity(points.len());
        for point in points {
            let first = unique.partition_point(|v| v.x < point.x - PREVIEW_POS_EPS);
            if !unique[first..]
                .iter()
                .any(|&v| distance_squared(v, point) <= PREVIEW_POS_EPS.powi(2))
            {
                unique.push(point);
            }
        }
        let near = |point: Point2<f64>| {
            let start = unique.partition_point(|p| p.x < point.x - PREVIEW_POS_EPS);
            unique[start..]
                .iter()
                .take_while(|p| p.x <= point.x + PREVIEW_POS_EPS)
                .copied()
                .find(|&p| distance_squared(point, p) <= PREVIEW_POS_EPS.powi(2))
        };
        let mut partitions = HashMap::with_capacity(rings.len());
        for (key, ring) in rings {
            let samples = ring.samples()?;
            let mut sections = Vec::with_capacity(samples.len());
            for segment in samples {
                let [left, bottom, right, top] = segment.bounds;
                let start = unique.partition_point(|p| p.x < left - JOIN_EPS);
                let [a, b] = segment.ends;
                let a = near(a)?;
                let b = near(b)?;
                if a == b {
                    return None;
                }
                let mut points = vec![(0., a), (1., b)];
                points.extend(
                    unique[start..]
                        .iter()
                        .take_while(|p| p.x <= right + JOIN_EPS)
                        .filter(|p| {
                            p.y >= bottom - JOIN_EPS
                                && p.y <= top + JOIN_EPS
                                && **p != a
                                && **p != b
                        })
                        .filter_map(|&p| segment.interior_fraction(p).map(|t| (t, p))),
                );
                points.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                if points.windows(2).any(|p| p[0].0 == p[1].0) {
                    return None;
                }
                sections.push(points);
            }
            partitions.insert(key, sections);
        }
        Some(Self {
            z,
            up,
            down,
            partitions,
        })
    }

    fn sections(&self, ring: &PreviewRing) -> &[Vec<(f64, Point2<f64>)>] {
        &self.partitions[&Rc::as_ptr(&ring.0)]
    }

    fn caps(&self, triangles: &mut Vec<Triangle>) -> Option<()> {
        for (profile, up) in [(&self.up, true), (&self.down, false)] {
            for region in profile.iter() {
                let points = region
                    .rings()
                    .map(|ring| {
                        self.sections(ring)
                            .iter()
                            .flat_map(|edge| edge[..edge.len() - 1].iter().map(|&(_, point)| point))
                            .collect()
                    })
                    .collect();
                cap_triangles(points, |p| Point3::new(p.x, p.y, self.z), up, triangles)?;
            }
        }
        Some(())
    }
}

fn cap_triangles(
    rings: Vec<Vec<Point2<f64>>>,
    lift: impl Fn(Point2<f64>) -> Point3,
    up: bool,
    triangles: &mut Vec<Triangle>,
) -> Option<()> {
    let points: Vec<_> = rings.iter().flatten().copied().map(lift).collect();
    let faces = triangulate_planar_rings(rings).ok()?;
    if faces.is_empty() {
        return None;
    }
    for indices in faces {
        let mut triangle = indices.map(|i| points[i]);
        if !up {
            triangle.swap(1, 2);
        }
        triangles.push(triangle);
    }
    Some(())
}

fn same_cone(a: &PreviewRing, b: &PreviewRing) -> bool {
    let center = |ring: &PreviewRing| {
        let [x0, y0, x1, y1] = ring.0.bounds;
        [x0.midpoint(x1), y0.midpoint(y1)]
    };
    a.0.circle_steps.is_some()
        && a.0.circle_steps == b.0.circle_steps
        && center(a)
            .into_iter()
            .zip(center(b))
            .all(|(a, b)| (a - b).abs() <= PREVIEW_POS_EPS)
}

fn mesh_bands(bands: &[Band], triangles: &mut Vec<Triangle>) -> Option<()> {
    let empty = Rc::new(vec![]);
    let first = bands.first()?;
    let mut low = Level::new(first.low, &empty, &first.lower)?;
    low.caps(triangles)?;
    for (i, band) in bands.iter().enumerate() {
        let above = bands.get(i + 1).map_or(&empty, |band| &band.lower);
        let high = Level::new(band.high, &band.upper, above)?;
        high.caps(triangles)?;
        if band.lower.len() != band.upper.len() {
            return None;
        }
        for (lower, upper) in band.lower.iter().zip(band.upper.iter()) {
            if lower.holes.len() != upper.holes.len() {
                return None;
            }
            for ((a, b), hole) in lower
                .rings()
                .zip(upper.rings())
                .zip(std::iter::once(false).chain(std::iter::repeat(true)))
            {
                if !(a.same_path(b) || same_cone(a, b)) {
                    return None;
                }
                let lower = low.sections(a);
                let upper = high.sections(b);
                if lower.len() != upper.len() {
                    return None;
                }
                for (lower, upper) in lower.iter().zip(upper) {
                    wall(lower, upper, [low.z, high.z], hole, triangles);
                }
            }
        }
        low = high;
    }
    Some(())
}

fn wall(
    lower: &[(f64, Point2<f64>)],
    upper: &[(f64, Point2<f64>)],
    [low, high]: [f64; 2],
    hole: bool,
    triangles: &mut Vec<Triangle>,
) {
    let at = |p: Point2<f64>, z| Point3::new(p.x, p.y, z);
    let mut i = 0;
    let mut j = 0;
    // Walk both subdivisions in edge order. A junction on one level need
    // not introduce another vertex on the opposite level.
    while i + 1 < lower.len() || j + 1 < upper.len() {
        let a = at(lower[i].1, low);
        let b = at(upper[j].1, high);
        let mut triangle = if let Some(&(t, p)) = lower.get(i + 1)
            && upper.get(j + 1).is_none_or(|&(s, _)| t <= s + 1e-12)
        {
            i += 1;
            [a, at(p, low), b]
        } else {
            j += 1;
            [a, at(upper[j].1, high), b]
        };
        if hole {
            triangle.swap(1, 2);
        }
        triangles.push(triangle);
    }
}

/// Cut-loop vertex welding in the clip plane's own 2D frame.
///
/// Every `node` input lies exactly on the clip plane, so hashing the
/// plane-frame `(u, v)` coordinates needs only a 9-cell neighborhood instead
/// of the 27 cells a raw 3D hash would visit. Join comparisons stay in 3D.
struct ClipBoundary {
    points: Vec<Point3>,
    origin: Point3,
    u: Vector3,
    v: Vector3,
    cells: HashMap<[i64; 2], Vec<usize>>,
    edges: HashSet<(usize, usize)>,
}

impl ClipBoundary {
    fn new(origin: Point3, n: Vector3) -> Self {
        let (u, v) = orthonormal_frame(n);
        Self {
            points: vec![],
            origin,
            u,
            v,
            cells: HashMap::new(),
            edges: HashSet::new(),
        }
    }

    fn frame(&self, point: Point3) -> [f64; 2] {
        let d = point - self.origin;
        [self.u.dot(d), self.v.dot(d)]
    }

    fn node(&mut self, point: Point3) -> usize {
        let [s, t] = self.frame(point);
        let cell = [s, t].map(|v| (v / JOIN_EPS).floor() as i64);
        let [x, y] = cell;
        for x in x - 1..=x + 1 {
            for y in y - 1..=y + 1 {
                if let Some(&index) = self
                    .cells
                    .get(&[x, y])
                    .into_iter()
                    .flatten()
                    .find(|&&i| (self.points[i] - point).magnitude2() <= JOIN_EPS.powi(2))
                {
                    return index;
                }
            }
        }
        let index = self.points.len();
        self.points.push(point);
        self.cells.entry(cell).or_default().push(index);
        index
    }

    fn edge(&mut self, from: usize, to: usize) -> Option<()> {
        if !self.edges.remove(&(to, from)) && !self.edges.insert((from, to)) {
            return None;
        }
        Some(())
    }

    fn loops(self) -> Option<Vec<Vec<Point3>>> {
        let mut outgoing = vec![None; self.points.len()];
        let mut incoming = vec![false; self.points.len()];
        for (from, to) in self.edges {
            if outgoing[from].replace(to).is_some() || std::mem::replace(&mut incoming[to], true) {
                return None;
            }
        }
        let mut rings = vec![];
        for seed in 0..outgoing.len() {
            let Some(mut next) = outgoing[seed].take() else {
                continue;
            };
            let mut ring = vec![self.points[seed]];
            while next != seed {
                ring.push(self.points[next]);
                next = outgoing[next].take()?;
            }
            if ring.len() < 3 {
                return None;
            }
            rings.push(ring);
        }
        Some(rings)
    }
}

enum ClipError {
    Ambiguous,
    Removed,
}

fn clip(triangles: &mut Vec<Triangle>, origin: Point3, normal: Vector3) -> Result<bool, ClipError> {
    let length = normal.magnitude();
    if !length.is_finite() || length <= 1e-12 {
        return Err(ClipError::Ambiguous);
    }
    let n = normal / length;
    let signed = |p| n.dot(p - origin);
    let [min, max] = triangles
        .iter()
        .flatten()
        .copied()
        .map(signed)
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[min, max], d| {
            [min.min(d), max.max(d)]
        });
    if max <= Z_EPS {
        return Ok(false);
    }
    if min >= -Z_EPS {
        return Err(ClipError::Removed);
    }
    let mut boundary = ClipBoundary::new(origin, n);
    let mut kept = Vec::with_capacity(triangles.len());
    for &triangle in triangles.iter() {
        let distances = triangle.map(|p| {
            let d = signed(p);
            if d.abs() <= Z_EPS { 0. } else { d }
        });
        if distances.iter().all(|&d| d < 0.) {
            kept.push(triangle);
            continue;
        }
        if distances.iter().all(|&d| d >= 0.)
            && (distances != [0.; 3]
                || (triangle[1] - triangle[0])
                    .cross(triangle[2] - triangle[0])
                    .dot(n)
                    <= 0.)
        {
            continue;
        }
        let mut polygon = [(origin, None); 4];
        let mut count = 0;
        for i in 0..3 {
            let j = (i + 1) % 3;
            let [a, b] = [triangle[i], triangle[j]];
            let [da, db] = [distances[i], distances[j]];
            if da <= 0. {
                polygon[count] = if da == 0. {
                    let node = boundary.node(a - n * signed(a));
                    (boundary.points[node], Some(node))
                } else {
                    (a, None)
                };
                count += 1;
            }
            if (da < 0. && db > 0.) || (da > 0. && db < 0.) {
                let point = a + (b - a) * (da / (da - db));
                let node = boundary.node(point);
                polygon[count] = (boundary.points[node], Some(node));
                count += 1;
            }
        }
        let polygon = &polygon[..count];
        for i in 0..count {
            if let (Some(a), Some(b)) = (polygon[i].1, polygon[(i + 1) % count].1) {
                if a == b {
                    return Err(ClipError::Ambiguous);
                }
                // Reverse the kept face's oriented cut edge for the cap.
                boundary.edge(b, a).ok_or(ClipError::Ambiguous)?;
            }
        }
        for i in 1..count - 1 {
            kept.push([polygon[0].0, polygon[i].0, polygon[i + 1].0]);
        }
    }
    let rings = boundary.loops().ok_or(ClipError::Ambiguous)?;
    if !rings.is_empty() {
        let (u, v) = orthonormal_frame(n);
        let mut lifted = vec![];
        let rings = rings
            .into_iter()
            .map(|ring| {
                ring.into_iter()
                    .map(|p| {
                        lifted.push(p);
                        let offset = p - origin;
                        Point2::new(u.dot(offset), v.dot(offset))
                    })
                    .collect()
            })
            .collect();
        // Parity groups nested loops into cap material and voids in one pass.
        // Use the original 3D join coordinates to avoid a projection round-trip.
        let faces = triangulate_planar_rings(rings).map_err(|_| ClipError::Ambiguous)?;
        if faces.is_empty() {
            return Err(ClipError::Ambiguous);
        }
        kept.extend(faces.into_iter().map(|face| face.map(|i| lifted[i])));
    }
    *triangles = kept;
    Ok(true)
}

pub(crate) fn build(input: &PreparedCaseIR) -> Result<Option<MeshBuffers>, String> {
    case_context(input, || check_coordinates(input))?;
    if input.body.pcb_source.is_some()
        || input
            .body
            .ops
            .iter()
            .any(|op| matches!(op, BodyOp::CrossBore { .. }))
    {
        return Ok(None);
    }
    if is_pure_flat_sheet(input) {
        return Ok(preview_flat_sheet_mesh(input).ok().flatten());
    }
    let (triangles, clips) = if input.body.ops.is_empty() {
        (preview_regions(input), &[][..])
    } else {
        let Ok((ops, clips)) = layered_and_3d_ops(input) else {
            return Ok(None);
        };
        // The exact B-rep trimmer rejects any ClipPlane that trims a conical
        // surface (brep3d/clip.rs), while the faceted preview would silently
        // succeed. Defer when a trailing plane cuts a cone envelope so preview
        // never disagrees with exact.
        if !clips.is_empty()
            && ops
                .iter()
                .any(|op| matches!(op, BodyOp::SubtractCone { .. }))
        {
            let cones = ops.iter().filter_map(|op| match op {
                BodyOp::SubtractCone {
                    at,
                    r_bottom,
                    r_top,
                    z_min,
                    z_max,
                    ..
                } => Some(([at.x, at.y], r_bottom.max(*r_top), [*z_min, *z_max])),
                _ => None,
            });
            for clip_op in clips {
                let BodyOp::ClipPlane { origin, normal, .. } = clip_op else {
                    continue;
                };
                let length =
                    (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
                if !length.is_finite() || length <= 1e-12 {
                    return Ok(None);
                }
                let n = [normal.x / length, normal.y / length, normal.z / length];
                for ([cx, cy], r_max, [z0, z1]) in cones.clone() {
                    // Sample the cone's bounding cylinder; a straddling plane trims it.
                    let mut min = f64::INFINITY;
                    let mut max = f64::NEG_INFINITY;
                    for sx in [-1., 1.] {
                        for sy in [-1., 1.] {
                            for &z in &[z0, z1] {
                                let d = (cx + sx * r_max - origin.x) * n[0]
                                    + (cy + sy * r_max - origin.y) * n[1]
                                    + (z - origin.z) * n[2];
                                min = min.min(d);
                                max = max.max(d);
                            }
                        }
                    }
                    // Match exact clip's `is_cut` tolerance (`B_REP_EPS`):
                    // preview must defer exactly the straddles exact cuts.
                    if min < -super::brep3d::B_REP_EPS && max > super::brep3d::B_REP_EPS {
                        return Ok(None);
                    }
                }
            }
        }
        (preview_ops(input, ops), clips)
    };
    let Some(mut triangles) = triangles.filter(|triangles| !triangles.is_empty()) else {
        return Ok(None);
    };
    for op in clips {
        let BodyOp::ClipPlane {
            id, origin, normal, ..
        } = op
        else {
            return Ok(None);
        };
        match clip(
            &mut triangles,
            Point3::new(origin.x, origin.y, origin.z),
            Vector3::new(normal.x, normal.y, normal.z),
        ) {
            Ok(changed) => {
                if changed && !surface_components(&triangles, !input.body.allow_multi_shell) {
                    return Ok(None);
                }
            }
            Err(ClipError::Ambiguous) => return Ok(None),
            Err(ClipError::Removed) => {
                return case_context(input, || {
                    Err(format!("ClipPlane '{id}' removes entire solid"))
                });
            }
        }
    }
    let pose = (!input.body.pose.is_identity()).then_some(input.body.pose);
    let mut mesh = MeshBuffers::default();
    mesh.positions.reserve(triangles.len().saturating_mul(9));
    mesh.normals.reserve(triangles.len().saturating_mul(9));
    for triangle in triangles {
        if push_generated_triangle(&mut mesh, place_triangle(triangle, pose)).is_err() {
            return Ok(None);
        }
    }
    Ok(Some(mesh))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> Triangle {
        [
            Point3::new(a[0], a[1], a[2]),
            Point3::new(b[0], b[1], b[2]),
            Point3::new(c[0], c[1], c[2]),
        ]
    }

    /// Closed unit tetrahedron with consistent outward winding.
    fn tetra() -> Vec<Triangle> {
        let (a, b, c, d) = ([0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
        vec![tri(a, c, b), tri(a, b, d), tri(a, d, c), tri(b, c, d)]
    }

    #[test]
    fn closed_tetrahedron_is_a_single_component() {
        assert!(surface_components(&tetra(), true));
    }

    #[test]
    fn open_crack_leaves_boundary_edges() {
        // A lone triangle and a tetrahedron missing one face both leave edges
        // with a single use that the volume check alone cannot always catch.
        assert!(!surface_components(
            &[tri([0., 0., 0.], [1., 0., 0.], [0., 1., 0.])],
            false
        ));
        let mut open = tetra();
        open.pop();
        assert!(!surface_components(&open, true));
        assert!(!surface_components(&open, false));
    }

    #[test]
    fn inverted_adjacent_winding_keeps_two_uses_with_balance() {
        // Flipping one face keeps every edge doubly used but breaks winding
        // cancellation across its three shared edges.
        let mut inverted = tetra();
        inverted[1] = tri([0., 0., 0.], [0., 0., 1.], [1., 0., 0.]);
        assert!(!surface_components(&inverted, true));
        assert!(!surface_components(&inverted, false));
    }

    #[test]
    fn corner_touching_shells_share_no_edge_but_share_a_vertex() {
        // Two tetrahedra meeting at exactly one vertex form two closed shells
        // that are non-manifold at STL export (brep.rs): every edge is doubly
        // used with balanced winding, so only the vertex check can reject them.
        let mut second = tetra();
        for triangle in &mut second {
            for point in triangle {
                // Translation preserves outward winding; B == C'' is the only
                // shared vertex.
                *point = Point3::new(point.x + 1., point.y - 1., point.z);
            }
        }
        let mut touching = tetra();
        touching.extend(second);
        assert!(!surface_components(&touching, false));

        // Disjoint shells stay accepted when multi-shell output is allowed.
        let mut separate = tetra();
        let mut shifted = tetra();
        for triangle in &mut shifted {
            for point in triangle {
                *point = Point3::new(point.x + 10., point.y, point.z);
            }
        }
        separate.extend(shifted);
        assert!(!surface_components(&separate, true));
        assert!(surface_components(&separate, false));
    }
}
