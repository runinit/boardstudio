use super::bands::{PrefixCache, prefix_profile, snap_heights, snap_spans};
use super::brep3d;
use super::contours::{self, Profile, Ring, difference, from_rings, polygon, union};
use super::feature::{Feature, circle, circular_feature, feature};
use super::pcb;
use super::tessellation;
use super::topology;
use super::validation::check_coordinates;
use crate::{mesh::MeshBuffers, model::ExactModel};
use boardstudio_contracts::{
    BodyOp, BodyRole, CaseFeature, CaseKind, FeatureSemantic, MountKind, PreparedCaseIR,
    RingSegment, Vec2,
};
use cavalier_contours::polyline::PlineSource;
use std::rc::Rc;

/// Minimum solid material between a blind bore end and an exterior face (mm).
const MIN_BLIND_ROOF_MM: f64 = 1.5;
/// Minimum solid wall/floor/roof for blind magnet rails and pockets (mm).
const MIN_MAGNET_BLIND_WALL_MM: f64 = 1.0;

/// Seat and pocket semantics that terminate blind inside the receiver stock.
fn is_blind_receiver_semantic(semantic: FeatureSemantic) -> bool {
    matches!(
        semantic,
        FeatureSemantic::HeatSetInsert
            | FeatureSemantic::HeatSetInsertLead
            | FeatureSemantic::TappedHole
            | FeatureSemantic::MagnetRail
            | FeatureSemantic::MagnetPocket
    )
}

fn min_blind_roof_for_semantic(semantic: FeatureSemantic) -> f64 {
    match semantic {
        FeatureSemantic::MagnetRail | FeatureSemantic::MagnetPocket => MIN_MAGNET_BLIND_WALL_MM,
        _ => MIN_BLIND_ROOF_MM,
    }
}

fn validate_blind_pocket_containment(
    id: &str,
    semantic: FeatureSemantic,
    role: BodyRole,
    stock_lo: f64,
    stock_hi: f64,
    lo: f64,
    hi: f64,
) -> Result<(), String> {
    let min_roof = min_blind_roof_for_semantic(semantic);
    let bottom_roof = lo - stock_lo;
    let top_roof = stock_hi - hi;
    let roof = match role {
        BodyRole::TopCase => top_roof,
        BodyRole::BottomCase => bottom_roof,
        _ => bottom_roof.max(top_roof),
    };
    if !roof.is_finite() || roof + 1e-9 < min_roof {
        return Err(format!(
            "Blind seat '{id}' leaves only {roof:.2} mm of solid roof; blind receivers \
             require at least {min_roof:.2} mm before an exterior face."
        ));
    }
    if matches!(
        semantic,
        FeatureSemantic::MagnetRail | FeatureSemantic::MagnetPocket
    ) && (lo < stock_lo - 1e-9 || hi > stock_hi + 1e-9)
    {
        return Err(format!(
            "Blind pocket '{id}' ({lo:.2}..{hi:.2} mm) extends outside body stock \
             ({stock_lo:.2}..{stock_hi:.2} mm) without solid roof/floor containment."
        ));
    }
    Ok(())
}

pub(super) fn blind_magnet_op_roof(op: &BodyOp) -> Option<f64> {
    let semantic = match op {
        BodyOp::SubtractPrism { semantic, .. }
        | BodyOp::SubtractCylinder { semantic, .. }
        | BodyOp::SubtractCone { semantic, .. } => (*semantic)?,
        _ => return None,
    };
    matches!(
        semantic,
        FeatureSemantic::MagnetRail | FeatureSemantic::MagnetPocket
    )
    .then(|| min_blind_roof_for_semantic(semantic))
}

fn bands_cover_profile_span(
    bands: &[topology::Band],
    pocket: &Profile,
    req_lo: f64,
    req_hi: f64,
) -> Result<bool, String> {
    let required = req_hi - req_lo;
    if !required.is_finite() || required <= 0.0 {
        return Ok(false);
    }
    let mut covered = 0.0;
    for band in bands {
        let o_lo = band.low.max(req_lo);
        let o_hi = band.high.min(req_hi);
        if o_hi - o_lo <= 1e-6 {
            continue;
        }
        if !contours::subtract_profile(pocket, &band.lower)?.is_empty()
            || !contours::subtract_profile(pocket, &band.upper)?.is_empty()
        {
            return Ok(false);
        }
        covered += o_hi - o_lo;
    }
    Ok(covered + 1e-6 >= required)
}

fn validate_blind_ops_stock(
    role: BodyRole,
    layered_ops: &[BodyOp],
    features: &[Feature],
    heights: &[f64],
    bands: &[topology::Band],
) -> Result<(), String> {
    let blind_ops: Vec<(usize, f64)> = layered_ops
        .iter()
        .enumerate()
        .filter_map(|(index, op)| blind_magnet_op_roof(op).map(|roof| (index, roof)))
        .collect();
    if blind_ops.is_empty() {
        return Ok(());
    }
    let stock_features: Vec<Feature> = features
        .iter()
        .enumerate()
        .filter(|(index, _)| blind_magnet_op_roof(&layered_ops[*index]).is_none())
        .map(|(_, feature)| feature.clone())
        .collect();
    let (stock_bands, _) = sweep_bands(&SweepConfig {
        heights,
        initial: None,
        features: &stock_features,
        before_openings: stock_features.len(),
        check_before: false,
        region_index: None,
    })?;
    for (index, min_roof) in blind_ops {
        let feature = &features[index];
        let pocket = from_rings(vec![(feature.ring.clone(), true)])?;
        let lo = feature.low;
        let hi = feature.high;
        let has_floor = bands_cover_profile_span(bands, &pocket, lo - min_roof, lo)?;
        let has_roof = bands_cover_profile_span(bands, &pocket, hi, hi + min_roof)?;
        let backing_ok = match role {
            BodyRole::BottomCase => has_floor,
            BodyRole::TopCase => has_roof,
            _ => has_floor || has_roof,
        };
        if !backing_ok {
            return Err(format!(
                "Blind seat '{}' leaves insufficient solid roof (< {min_roof:.2} mm) across its footprint.",
                feature.id
            ));
        }
        if !bands_cover_profile_span(&stock_bands, &pocket, lo, hi)? {
            return Err(format!(
                "Blind pocket '{}' ({lo:.2}..{hi:.2} mm) extends outside body stock without solid roof/floor containment.",
                feature.id
            ));
        }
    }
    Ok(())
}

/// A support prism borrowed from the case body: identity, polygon, base elevation, height.
type SupportOwner<'a> = (&'a str, &'a [Vec2], f64, f64);

/// Builds prepared case geometry without general 3D Booleans.
pub fn build_layered_case(input: &PreparedCaseIR) -> Result<ExactModel, String> {
    case_context(input, || {
        check_coordinates(input)?;
        let model = if !input.body.ops.is_empty() {
            build_ops(input)?
        } else if input.body.pcb_source.is_some() {
            pcb::build(input)?
        } else {
            build_regions(input)?
        };
        Ok(model.with_pose(input.body.pose))
    })
}

pub(super) fn case_context<T>(
    input: &PreparedCaseIR,
    build: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    build().map_err(|error| format!("Case body '{}': {error}", input.body.id))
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

pub(super) fn is_pure_flat_sheet(input: &PreparedCaseIR) -> bool {
    if !(input.body.effective_role() == BodyRole::Plate || input.body.kind == CaseKind::Plate)
        || has_legacy_features(input)
    {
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

type BlindSeat<'a> = (&'a str, f64, f64, f64, f64);

pub(super) struct RegionInputs<'a> {
    pub(super) normalized: Vec<boardstudio_contracts::NormalizedProfileRegion>,
    pub(super) support_owners: Vec<Vec<SupportOwner<'a>>>,
    pub(super) blind_seats: Vec<BlindSeat<'a>>,
    pub(super) base: f64,
    pub(super) wall: f64,
    pub(super) total: f64,
}

pub(super) fn region_inputs(input: &PreparedCaseIR) -> Result<RegionInputs<'_>, String> {
    if input.regions.is_empty() {
        return Err("Case requires at least one prepared region".into());
    }
    let body = &input.body;
    let (base, wall, total) = body_dimensions(input)?;
    // Blind receiver seats and magnet pockets terminate inside the stock: their
    // mount drills stay bounded to the seat bore instead of punching through
    // the far exterior face, and every blind pocket keeps solid roof/floor.
    let mut blind_seats: Vec<BlindSeat<'_>> = Vec::new();
    for item in body.features.iter().flatten() {
        let (id, at, z, height) = match item {
            CaseFeature::RoundSeat {
                id, at, z, height, ..
            }
            | CaseFeature::ConicalSeat {
                id, at, z, height, ..
            } => (id, Some(*at), *z, *height),
            CaseFeature::PrismPocket { id, z, height, .. } => (id, None, *z, *height),
            CaseFeature::SupportPrism { .. } => continue,
        };
        let Some(semantic) = body
            .feature_semantics
            .get(id)
            .copied()
            .filter(|semantic| is_blind_receiver_semantic(*semantic))
        else {
            continue;
        };
        validate_blind_pocket_containment(
            id,
            semantic,
            body.effective_role(),
            base,
            base + total,
            z,
            z + height,
        )?;
        if let Some(at) = at {
            blind_seats.push((id.as_str(), at.x, at.y, z, z + height));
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
    Ok(RegionInputs {
        normalized,
        support_owners,
        blind_seats,
        base,
        wall,
        total,
    })
}

pub(super) fn region_features(
    input: &PreparedCaseIR,
    prepared: &RegionInputs<'_>,
    region_index: usize,
    preview: bool,
) -> Result<(Vec<Feature>, usize), String> {
    let body = &input.body;
    let region = &input.regions[region_index];
    let RegionInputs {
        base, wall, total, ..
    } = *prepared;
    let cavity = |points, radius| {
        if preview {
            contours::polygon(points)
        } else {
            contours::cavity_polygon(points, radius)
        }
    };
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
                cavity(c, body.cavity_corner_radius)?,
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
                cavity(&g.outer, fillet)?,
                z,
                depth,
                false,
            )?;
            if !preview {
                let mut cutter = from_rings(vec![(gasket.ring.clone(), true)])?;
                for hole in &g.holes {
                    cutter = difference(&cutter, &contours::cavity_polygon(hole, fillet)?)
                        .map_err(|error| format!("Gasket 'gasket-{i}': {error}"))?;
                }
                gasket.profile = Some(cutter);
            }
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
        let blind = prepared
            .blind_seats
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
    for &(id, points, z, height) in &prepared.support_owners[region_index] {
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
                let mut f =
                    circular_feature(id.clone(), [at.x, at.y], diameter / 2., *z, *height, false)?;
                f.cone = Some(([at.x, at.y], diameter / 2., end_diameter / 2.));
                features.push(f);
            }
            CaseFeature::SupportPrism { .. } => {}
            CaseFeature::PrismPocket {
                id,
                ring,
                z,
                height,
            } => {
                features.push(feature(
                    id.clone(),
                    contours::exact_ring_to_ring(ring, id, false)?,
                    *z,
                    *height,
                    false,
                )?);
            }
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
    Ok((features, before_openings))
}

struct SweepConfig<'a> {
    heights: &'a [f64],
    initial: Option<([f64; 2], &'a Profile)>,
    features: &'a [Feature],
    before_openings: usize,
    check_before: bool,
    region_index: Option<usize>,
}

fn apply_feature(
    p: &Profile,
    f: &Feature,
    [low, high]: [f64; 2],
    z: f64,
    region_index: Option<usize>,
) -> Result<Profile, String> {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = {
        use crate::bench_timing::{Stage, Timer};
        Timer::start(match (f.add, f.profile.is_some()) {
            (true, _) => Stage::Union,
            (false, true) => Stage::Subtract,
            (false, false) => Stage::Difference,
        })
    };
    if f.cone.is_some() {
        let cone_prefix = if region_index.is_some() {
            "Conical seat"
        } else {
            "SubtractCone"
        };
        contours::check_contained_cone(p, f, low, high)
            .map_err(|e| format!("{cone_prefix} '{}': {e}", f.id))?;
    }
    match (&f.profile, f.add) {
        (Some(profile), true) => contours::union_profile(p, profile),
        (Some(profile), false) => contours::subtract_profile(p, profile),
        (None, true) => union(p, &f.at(z)),
        (None, false) => difference(p, &f.at(z)),
    }
    .map_err(|e| match region_index {
        Some(index) => format!("Region {index}, feature '{}' at z={z}: {e}", f.id),
        None => format!("Op '{}' at z={z}: {e}", f.id),
    })
}

fn apply_features(
    mut p: Profile,
    low: f64,
    high: f64,
    z: f64,
    slice: &[Feature],
    region_index: Option<usize>,
) -> Result<Profile, String> {
    for f in slice {
        if low >= f.low && high <= f.high {
            p = apply_feature(&p, f, [low, high], z, region_index)?;
        }
    }
    Ok(p)
}

fn sweep_bands(
    cfg: &SweepConfig<'_>,
) -> Result<(Vec<topology::Band>, Vec<topology::Band>), String> {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::Sweep);
    let mut bands = Vec::with_capacity(cfg.heights.len().saturating_sub(1));
    let mut before = Vec::new();
    // Shared feature prefixes across bands; openings extend the before-openings prefix.
    let mut profiles = PrefixCache::<Profile>::new();
    let (before_features, openings) = cfg.features.split_at(cfg.before_openings);
    for window in cfg.heights.windows(2) {
        let [low, high] = [window[0], window[1]];
        let has_initial = cfg
            .initial
            .is_some_and(|([base, top], _)| low >= base && high <= top);
        let active: Vec<_> = cfg
            .features
            .iter()
            .map(|f| low >= f.low && high <= f.high)
            .collect();
        let (active_before, active_openings) = active.split_at(cfg.before_openings);
        let first_cone = before_features
            .iter()
            .zip(active_before)
            .position(|(f, &active)| active && f.cone.is_some());
        let has_cone = first_cone.is_some();
        let base_profile = || {
            Rc::new(
                cfg.initial
                    .filter(|_| has_initial)
                    .map_or_else(Vec::new, |(_, profile)| profile.clone()),
            )
        };
        // Cone containment and radii depend on the band's endpoints. Only
        // features before the first active cone can share cached profiles.
        let mut cached = |mask: &[bool]| {
            prefix_profile(&mut profiles, has_initial, mask, base_profile, |p, i| {
                apply_feature(p, &cfg.features[i], [low, high], low, cfg.region_index)
            })
        };
        let (lower_before, upper_before) = if let Some(first) = first_cone {
            let prefix = cached(&active_before[..first])?;
            let tail = &before_features[first..];
            let at = |z| {
                apply_features((*prefix).clone(), low, high, z, tail, cfg.region_index).map(Rc::new)
            };
            (at(low)?, at(high)?)
        } else {
            let profile = cached(active_before)?;
            (Rc::clone(&profile), profile)
        };
        if cfg.check_before {
            let mut active = active.clone();
            active[cfg.before_openings..].fill(false);
            topology::push_merged_band(
                &mut before,
                topology::Band {
                    low,
                    high,
                    initial: has_initial,
                    active,
                    lower: lower_before.clone(),
                    upper: upper_before.clone(),
                },
            );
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
                        contours::check_cone_opening(cone, opening, low, high).map_err(
                            |error| match cfg.region_index {
                                Some(index) => format!("Region {index}: {error}"),
                                None => error,
                            },
                        )?;
                    }
                }
            }
            if has_cone {
                let at = |z, profile: &Profile| {
                    apply_features(profile.clone(), low, high, z, openings, cfg.region_index)
                        .map(Rc::new)
                };
                (at(low, &lower_before)?, at(high, &upper_before)?)
            } else {
                let lower = cached(&active)?;
                (lower.clone(), lower)
            }
        } else {
            (lower_before, upper_before)
        };
        topology::push_merged_band(
            &mut bands,
            topology::Band {
                low,
                high,
                initial: has_initial,
                active,
                lower,
                upper,
            },
        );
    }
    Ok((bands, before))
}

fn build_regions(input: &PreparedCaseIR) -> Result<ExactModel, String> {
    let body = &input.body;
    let prepared = region_inputs(input)?;
    let RegionInputs { base, total, .. } = prepared;
    let mut model = ExactModel::empty();
    for (region_index, (outer, holes)) in prepared.normalized.iter().enumerate() {
        let initial = contours::from_normalized_region(outer, holes)
            .map_err(|error| format!("Region {region_index}: {error}"))?;
        let (mut features, before_openings) =
            region_features(input, &prepared, region_index, false)?;
        let (heights, [base, top]) = snap_heights([base, base + total], &mut features);
        let check_before = before_openings != features.len() && !body.allow_multi_shell;
        let (bands, before) = sweep_bands(&SweepConfig {
            heights: &heights,
            initial: Some(([base, top], &initial)),
            features: &features,
            before_openings,
            check_before,
            region_index: Some(region_index),
        })?;
        if !body.allow_multi_shell && !before.is_empty() && !topology::bands_connected_2d(&before)?
        {
            return Err(format!(
                "Region {region_index}: features leave disconnected material before openings"
            ));
        }
        let built = topology::assemble(&bands, &features).map_err(|error| {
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

pub(super) fn layered_and_3d_ops(input: &PreparedCaseIR) -> Result<(&[BodyOp], &[BodyOp]), String> {
    let ops = &input.body.ops;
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
    let is_3d_op = |op: &BodyOp| {
        matches!(
            op,
            BodyOp::ClipPlane { .. }
                | BodyOp::CrossBore { .. }
                | BodyOp::PerimeterChamfer { .. }
                | BodyOp::SubtractSlopedPocket { .. }
        )
    };
    for op in ops {
        let id = op.id();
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
            ops[0].id()
        ));
    }
    if let Some(after) = ops[split..].iter().find(|op| !is_3d_op(op)) {
        return Err(format!(
            "2.5D op '{}' cannot follow 3D B-rep operations",
            after.id()
        ));
    }
    Ok(ops.split_at(split))
}

fn check_shell_count(shell_count: usize, allow_multi_shell: bool) -> Result<(), String> {
    if shell_count == 0 {
        return Err("Layered case has no material".into());
    }
    if !allow_multi_shell && shell_count != 1 {
        return Err(format!(
            "Ops produce {shell_count} disconnected shells while allow_multi_shell is false"
        ));
    }
    Ok(())
}

fn validated_circle(center: [f64; 2], radius: f64, id: &str, label: &str) -> Result<Ring, String> {
    let ring = circle(center, radius, id);
    contours::validate(&ring).map_err(|e| format!("{label} '{id}': {e}"))?;
    Ok(ring)
}

fn lower_body_op(op: &BodyOp) -> Result<Feature, String> {
    op.validate()?;
    let make = |ring, low, high, add, cone, profile| Feature {
        id: op.id().to_owned(),
        ring,
        low,
        high,
        add,
        cone,
        profile,
    };
    match op {
        BodyOp::Extrude {
            id,
            outer,
            holes,
            z_min,
            z_max,
            ..
        } => {
            let outer_ring = contours::exact_ring_to_ring(outer, id, false)?;
            let mut rings = Vec::with_capacity(1 + holes.len());
            rings.push((outer_ring.clone(), true));
            for (h_idx, hole) in holes.iter().enumerate() {
                let h = contours::exact_ring_to_ring(hole, &format!("{id}:hole{h_idx}"), true)?;
                rings.push((h, false));
            }
            let profile = from_rings(rings).map_err(|e| format!("Extrude '{id}': {e}"))?;
            Ok(make(outer_ring, *z_min, *z_max, true, None, Some(profile)))
        }
        BodyOp::UnionPrism {
            id,
            ring,
            z_min,
            z_max,
            ..
        } => {
            let ring = contours::exact_ring_to_ring(ring, id, false)?;
            Ok(make(ring, *z_min, *z_max, true, None, None))
        }
        BodyOp::SubtractPrism {
            id,
            ring,
            z_min,
            z_max,
            ..
        } => Ok(make(
            contours::exact_ring_to_ring(ring, id, false)?,
            *z_min,
            *z_max,
            false,
            None,
            None,
        )),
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
            let add = matches!(op, BodyOp::UnionCylinder { .. });
            let label = if add {
                "UnionCylinder"
            } else {
                "SubtractCylinder"
            };
            if *radius <= contours::POSITION_EPS {
                return Err(format!("{label} '{id}' radius must be positive"));
            }
            let ring = validated_circle([at.x, at.y], *radius, id, label)?;
            Ok(make(ring, *z_min, *z_max, add, None, None))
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
            if *r_bottom <= contours::POSITION_EPS || *r_top <= contours::POSITION_EPS {
                return Err(format!(
                    "SubtractCone '{id}' requires positive distinct r_bottom and r_top"
                ));
            }
            let max_ring =
                validated_circle([at.x, at.y], r_bottom.max(*r_top), id, "SubtractCone")?;
            validated_circle([at.x, at.y], r_bottom.min(*r_top), id, "SubtractCone")?;
            Ok(make(
                max_ring,
                *z_min,
                *z_max,
                false,
                Some(([at.x, at.y], *r_bottom, *r_top)),
                None,
            ))
        }
        BodyOp::StepRabbet {
            id,
            ring,
            z_min,
            z_max,
            inset,
            ..
        } => {
            let ring = contours::exact_ring_to_ring(ring, id, false)?;
            let inner = contours::offset_ring(&ring, -inset.abs(), id)?;
            if inner.is_empty() {
                return Err(format!(
                    "StepRabbet '{id}' inset {inset} collapses the contour"
                ));
            }
            let cutter = if *inset > 0.0 {
                let base = from_rings(vec![(ring.clone(), true)])?;
                contours::subtract_profile(&base, &inner)?
            } else {
                inner
            };
            Ok(make(ring, *z_min, *z_max, false, None, Some(cutter)))
        }
        BodyOp::ClipPlane { id, .. }
        | BodyOp::CrossBore { id, .. }
        | BodyOp::PerimeterChamfer { id, .. }
        | BodyOp::SubtractSlopedPocket { id, .. } => Err(format!(
            "3D op '{id}' cannot appear inside 2.5D layered ops"
        )),
    }
}

fn validate_constrained_unions(layered_ops: &[BodyOp], features: &[Feature]) -> Result<(), String> {
    let mut constrained = layered_ops
        .iter()
        .zip(features)
        .filter_map(|(op, feature)| {
            matches!(
                op,
                BodyOp::UnionPrism {
                    allow_exterior: false,
                    ..
                }
            )
            .then_some(feature)
        })
        .peekable();
    let Some(&first) = constrained.peek() else {
        return Ok(());
    };
    // Constrained unions (`allow_exterior == false`) must stay inside the 2D footprint
    // formed by the union of all `Extrude` outers in this body.
    let mut extrude_outers = Vec::new();
    let mut has_extrude = false;
    for (op, feature) in layered_ops.iter().zip(features) {
        if matches!(op, BodyOp::Extrude { .. }) {
            has_extrude = true;
            extrude_outers = union(&extrude_outers, &feature.ring)?;
        }
    }
    if !has_extrude {
        return Err(format!(
            "UnionPrism '{}' with allow_exterior=false requires at least one Extrude op",
            first.id
        ));
    }
    for feature in constrained {
        let prism = from_rings(vec![(feature.ring.clone(), true)])?;
        if !contours::subtract_profile(&prism, &extrude_outers)?.is_empty() {
            return Err(format!(
                "UnionPrism '{}' extends outside body exterior with allow_exterior=false",
                feature.id
            ));
        }
    }
    Ok(())
}

fn lower_layered_ops(layered_ops: &[BodyOp]) -> Result<(Vec<Feature>, Vec<f64>), String> {
    let mut features = Vec::with_capacity(layered_ops.len());
    let mut spans = Vec::with_capacity(layered_ops.len());
    for op in layered_ops {
        let feature = lower_body_op(op)?;
        spans.push([feature.low, feature.high]);
        features.push(feature);
    }
    let heights = snap_spans(&mut spans, false);
    for (feature, &[low, high]) in features.iter_mut().zip(&spans) {
        if high <= low {
            return Err(format!("Op '{}' has collapsed Z span", feature.id));
        }
        feature.low = low;
        feature.high = high;
    }
    validate_constrained_unions(layered_ops, &features)?;
    Ok((features, heights))
}

fn build_ops(input: &PreparedCaseIR) -> Result<ExactModel, String> {
    let (layered_ops, trailing_3d_ops) = layered_and_3d_ops(input)?;
    let (features, heights) = lower_layered_ops(layered_ops)?;
    let (bands, _) = sweep_bands(&SweepConfig {
        heights: &heights,
        initial: None,
        features: &features,
        before_openings: features.len(),
        check_before: false,
        region_index: None,
    })?;
    validate_blind_ops_stock(
        input.body.effective_role(),
        layered_ops,
        &features,
        &heights,
        &bands,
    )?;

    let mut built = topology::assemble(&bands, &features)?;
    check_shell_count(built.shells.len(), input.body.allow_multi_shell)?;
    for op in trailing_3d_ops {
        built = brep3d::apply_op(built, op)?;
        check_shell_count(built.shells.len(), input.body.allow_multi_shell)?;
    }
    Ok(ExactModel::from_region(built))
}
