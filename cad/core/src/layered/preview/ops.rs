//! Feature-to-band evaluation and region/op preview builders.
use super::super::{
    bands::{snap_heights, snap_spans},
    build::{region_features, region_inputs},
    contours,
    feature::Feature,
    region,
    validation::check_op_span,
};
use super::mesh::{Band, mesh_bands};
use super::ring::{
    PreviewRegion, PreviewRing, Profile, Triangle, checked_region, circle_steps, contains,
    disjoint, pair, same_profile,
};
use super::surface::{Components, surface_components};
use boardstudio_contracts::{BodyOp, CaseKind, PreparedCaseIR};
use cavalier_contours::polyline::{BooleanOp, BooleanResultInfo, PlineSource};
use std::{collections::HashMap, rc::Rc};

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
                    region::union_region_into(&mut result, region.clone()).ok()?;
                }
            }
            Operation::Cut(profile) => {
                for ring in profile.iter().flat_map(PreviewRegion::rings) {
                    check(ring, true)?;
                }
                result = region::subtract_profile(&result, profile).ok()?;
            }
            Operation::Bore(ring) => {
                check(ring, true)?;
                result = region::difference_profile(&result, ring).ok()?;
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
                    if disjoint(region.outer(), &large) {
                        continue;
                    }
                    let overlap = pair(region.outer(), &large, BooleanOp::And)?;
                    overlaps_exterior |= !overlap.pos_plines.is_empty();
                    if !matches!(overlap.result_info, BooleanResultInfo::Pline2InsidePline1) {
                        if !overlap.pos_plines.is_empty() {
                            return None;
                        }
                        continue;
                    }
                    let mut keep = vec![];
                    for hole in region.holes() {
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
                            let [hx0, hy0, hx1, hy1] = hole.bounds();
                            let [sx0, sy0, sx1, sy1] = small.bounds();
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
                    *result[i].holes_mut() = holes;
                    active_cones.push(ActiveCone { small, large });
                } else if overlaps_exterior {
                    return None;
                }
            }
        }
    }
    Some(result)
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

pub(super) fn preview_regions(input: &PreparedCaseIR) -> Option<Vec<Triangle>> {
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
                    cutter = region::difference_profile(&cutter, &ring).ok()?;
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

pub(super) fn preview_ops(input: &PreparedCaseIR, ops: &[BodyOp]) -> Option<Vec<Triangle>> {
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
                let inner = region::offset_loops(&ring, ring.pline(), -inset.abs(), |_, pline| {
                    let positive = pline.area() > 0.0;
                    Ok(Some((PreviewRing::new(pline).ok_or(())?, positive)))
                })
                .ok()?;
                if inner.is_empty() {
                    return None;
                }
                let cutter = if *inset > 0. {
                    region::subtract_profile(&[PreviewRegion::filled(ring)], &inner).ok()?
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
            region::union_region_into(&mut footprint, PreviewRegion::filled(ring)).ok()?;
        }
        for ring in constrained {
            if !region::subtract_profile(&[PreviewRegion::filled(ring)], &footprint)
                .ok()?
                .is_empty()
            {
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
                if disjoint(lower.outer(), upper.outer()) {
                    continue;
                }
                if lower.outer().same_path(upper.outer()) {
                    // Strictly interior holes cannot remove the shared outer collar.
                    components.join(id, old);
                    continue;
                }
                let mut overlap = region::intersect_region(lower, upper.outer()).ok()?;
                for hole in upper.holes() {
                    overlap = region::difference_profile(&overlap, hole).ok()?;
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
