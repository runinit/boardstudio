//! Feature-to-band evaluation and `BodyOp` preview builder.
use super::super::{
    bands::{PrefixCache, prefix_profile, snap_spans},
    build::blind_magnet_op_roof,
    contours, region,
};
use super::mesh::{Band, mesh_bands};
use super::ring::{
    PreviewRegion, PreviewRing, Profile, Triangle, checked_region, circle_steps, contains,
    disjoint, pair, same_profile,
};
use super::surface::surface_components;
use boardstudio_contracts::{BodyOp, BodyRole, PreparedCaseIR};
use cavalier_contours::polyline::{BooleanOp, BooleanResultInfo, PlineSource};
use std::rc::Rc;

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

#[derive(Clone)]
enum Operation {
    Add(Profile),
    Cut(Profile),
    Bore(PreviewRing),
    Taper(Cone),
}

#[derive(Clone)]
struct FeatureOp {
    span: [f64; 2],
    operation: Operation,
}

enum TaperRegion {
    Skip,
    Owner(Vec<PreviewRing>),
}

fn check_active_cones(
    active_cones: &[ActiveCone],
    ring: &PreviewRing,
    subtract: bool,
) -> Option<()> {
    for cone in active_cones {
        if !cone.permits(ring, subtract)? {
            return None;
        }
    }
    Some(())
}

fn taper_region_holes(
    holes: &[PreviewRing],
    small: &PreviewRing,
    large: &PreviewRing,
    center: [f64; 2],
) -> Option<TaperRegion> {
    let mut keep = vec![];
    for hole in holes {
        if disjoint(hole, large) {
            keep.push(hole.clone());
            continue;
        }
        let overlap = pair(hole, large, BooleanOp::And)?;
        if matches!(overlap.result_info, BooleanResultInfo::Disjoint) {
            keep.push(hole.clone());
        } else if matches!(overlap.result_info, BooleanResultInfo::Pline2InsidePline1)
            || hole.same_path(large)
        {
            // The cone can still belong to a separate material
            // island inside this void, such as a bored boss.
            return Some(TaperRegion::Skip);
        } else if !hole.is_coaxial(center) {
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
    Some(TaperRegion::Owner(keep))
}

fn apply_taper(
    result: &mut Profile,
    active_cones: &mut Vec<ActiveCone>,
    cone: Cone,
    span: [f64; 2],
    band: [f64; 2],
    z: f64,
) -> Option<()> {
    let [r0, r1] = band.map(|end| cone.radius(end, span));
    let small = PreviewRing::circle(cone.center, r0.min(r1), None)?;
    let large = PreviewRing::circle(cone.center, r0.max(r1), None)?;
    check_active_cones(active_cones, &large, false)?;
    let steps = circle_steps(cone.radii[0].max(cone.radii[1]))?;
    let section = PreviewRing::circle(cone.center, cone.radius(z, span), Some(steps))?;
    let mut owner = None;
    let mut overlaps_exterior = false;
    for (i, region) in result.iter().enumerate() {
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
        if let TaperRegion::Owner(keep) =
            taper_region_holes(region.holes(), &small, &large, cone.center)?
            && owner.replace((i, keep)).is_some()
        {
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
    Some(())
}

fn apply(
    mut result: Profile,
    features: &[FeatureOp],
    mask: &[bool],
    band: [f64; 2],
    z: f64,
) -> Option<Profile> {
    let mut active_cones: Vec<ActiveCone> = vec![];
    for (feature, &active) in features.iter().zip(mask) {
        if !active {
            continue;
        }
        match &feature.operation {
            Operation::Add(profile) => {
                for region in profile {
                    for ring in region.rings() {
                        check_active_cones(&active_cones, ring, false)?;
                    }
                    region::union_region_into(&mut result, region.clone()).ok()?;
                }
            }
            Operation::Cut(profile) => {
                for ring in profile.iter().flat_map(PreviewRegion::rings) {
                    check_active_cones(&active_cones, ring, true)?;
                }
                result = region::subtract_profile(&result, profile).ok()?;
            }
            Operation::Bore(ring) => {
                check_active_cones(&active_cones, ring, true)?;
                result = region::difference_profile(&result, ring).ok()?;
            }
            Operation::Taper(cone) => {
                apply_taper(&mut result, &mut active_cones, *cone, feature.span, band, z)?;
            }
        }
    }
    Some(result)
}

fn bands(
    heights: &[f64],
    features: &[FeatureOp],
    profiles: &mut PrefixCache<Profile>,
) -> Option<Vec<Band>> {
    let mut bands: Vec<Band> = vec![];
    for window in heights.windows(2) {
        let [low, high] = [window[0], window[1]];
        let mask: Vec<_> = features
            .iter()
            .map(|f| low >= f.span[0] && high <= f.span[1])
            .collect();
        let first_cone = features
            .iter()
            .zip(&mask)
            .position(|(f, &active)| active && matches!(f.operation, Operation::Taper(_)));
        // Only the active tapers and the features after them need the band endpoints.
        let prefix = prefix_profile(
            profiles,
            false,
            &mask[..first_cone.unwrap_or(mask.len())],
            || Rc::new(Vec::new()),
            |profile, i| {
                apply(profile.clone(), &features[i..=i], &[true], [low, high], low).ok_or(())
            },
        )
        .ok()?;
        let (lower, upper) = if let Some(first) = first_cone {
            let at = |z| {
                apply(
                    (*prefix).clone(),
                    &features[first..],
                    &mask[first..],
                    [low, high],
                    z,
                )
                .map(Rc::new)
            };
            (at(low)?, at(high)?)
        } else {
            if let Some(last) = bands.last_mut()
                && Rc::ptr_eq(&last.lower, &last.upper)
                && (Rc::ptr_eq(&last.lower, &prefix) || same_profile(&last.lower, &prefix))
            {
                last.high = high;
                continue;
            }
            (Rc::clone(&prefix), prefix)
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
        op.validate().ok()?;
        let (low, high, operation) = match op {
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
            } => (z_min, z_max, Operation::Bore(op_ring(ring, id, false)?)),
            BodyOp::UnionCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            }
            | BodyOp::SubtractCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                let ring = PreviewRing::circle([at.x, at.y], *radius, None)?;
                let operation = if matches!(op, BodyOp::UnionCylinder { .. }) {
                    Operation::Add(vec![PreviewRegion::filled(ring)])
                } else {
                    Operation::Bore(ring)
                };
                (z_min, z_max, operation)
            }
            BodyOp::SubtractCone {
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                ..
            } => {
                if r_bottom.min(*r_top) <= contours::POSITION_EPS {
                    return None;
                }
                let cone = Cone {
                    center: [at.x, at.y],
                    radii: [*r_bottom, *r_top],
                };
                PreviewRing::circle(cone.center, r_bottom.max(*r_top), None)?;
                (z_min, z_max, Operation::Taper(cone))
            }
            BodyOp::StepRabbet {
                id,
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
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
                (z_min, z_max, Operation::Cut(cutter))
            }
            BodyOp::ClipPlane { .. }
            | BodyOp::CrossBore { .. }
            | BodyOp::PerimeterChamfer { .. }
            | BodyOp::SubtractSlopedPocket { .. } => return None,
        };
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
    let mut profiles = PrefixCache::new();
    let layers = bands(&heights, &features, &mut profiles)?;
    validate_blind_ops_preview(
        input.body.effective_role(),
        ops,
        &features,
        &heights,
        &layers,
    )?;
    let mut triangles = vec![];
    mesh_bands(&layers, &mut triangles)?;
    surface_components(&triangles, !input.body.allow_multi_shell).then_some(triangles)
}

fn preview_bands_cover_span(
    layers: &[Band],
    pocket: &[PreviewRegion],
    req_lo: f64,
    req_hi: f64,
) -> Option<bool> {
    let required = req_hi - req_lo;
    if !required.is_finite() || required <= 0.0 {
        return Some(false);
    }
    let mut covered = 0.0;
    for band in layers {
        let o_lo = band.low.max(req_lo);
        let o_hi = band.high.min(req_hi);
        if o_hi - o_lo <= 1e-6 {
            continue;
        }
        if !region::subtract_profile(pocket, &band.lower)
            .ok()?
            .is_empty()
            || !region::subtract_profile(pocket, &band.upper)
                .ok()?
                .is_empty()
        {
            return Some(false);
        }
        covered += o_hi - o_lo;
    }
    Some(covered + 1e-6 >= required)
}

fn validate_blind_ops_preview(
    role: BodyRole,
    ops: &[BodyOp],
    features: &[FeatureOp],
    heights: &[f64],
    layers: &[Band],
) -> Option<()> {
    let blind: Vec<(usize, f64)> = ops
        .iter()
        .enumerate()
        .filter_map(|(index, op)| blind_magnet_op_roof(op).map(|roof| (index, roof)))
        .collect();
    if blind.is_empty() {
        return Some(());
    }
    let stock_features: Vec<FeatureOp> = features
        .iter()
        .enumerate()
        .filter(|(index, _)| blind_magnet_op_roof(&ops[*index]).is_none())
        .map(|(_, feature)| feature.clone())
        .collect();
    let mut stock_profiles = PrefixCache::new();
    let stock_layers = bands(heights, &stock_features, &mut stock_profiles)?;
    for (index, min_roof) in blind {
        let feature = &features[index];
        let pocket = match &feature.operation {
            Operation::Bore(ring) => vec![PreviewRegion::filled(ring.clone())],
            Operation::Taper(cone) => vec![PreviewRegion::filled(PreviewRing::circle(
                cone.center,
                cone.radii[0].max(cone.radii[1]),
                None,
            )?)],
            _ => return None,
        };
        let [lo, hi] = feature.span;
        let has_floor = preview_bands_cover_span(layers, &pocket, lo - min_roof, lo)?;
        let has_roof = preview_bands_cover_span(layers, &pocket, hi, hi + min_roof)?;
        let backing_ok = match role {
            BodyRole::BottomCase => has_floor,
            BodyRole::TopCase => has_roof,
            _ => has_floor || has_roof,
        };
        if !backing_ok || !preview_bands_cover_span(&stock_layers, &pocket, lo, hi)? {
            return None;
        }
    }
    Some(())
}
