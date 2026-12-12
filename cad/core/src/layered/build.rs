use super::bands::{PrefixCache, prefix_profile, snap_spans};
use super::brep3d;
use super::contours::{self, Profile, Ring, difference, from_rings, union};
use super::feature::{Feature, circle};
use super::pcb;
use super::tessellation;
use super::topology;
use super::validation::check_coordinates;
use crate::{mesh::MeshBuffers, model::ExactModel};
use boardstudio_contracts::{BodyOp, BodyRole, FeatureSemantic, PreparedCaseIR, RingSegment};
use cavalier_contours::polyline::PlineSource;
use std::rc::Rc;

/// Minimum solid wall/floor/roof for blind magnet rails and pockets (mm).
const MIN_MAGNET_BLIND_WALL_MM: f64 = 1.0;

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
    .then_some(MIN_MAGNET_BLIND_WALL_MM)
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
    let blind: Vec<(usize, f64)> = layered_ops
        .iter()
        .enumerate()
        .filter_map(|(index, op)| blind_magnet_op_roof(op).map(|roof| (index, roof)))
        .collect();
    if blind.is_empty() {
        return Ok(());
    }
    let stock_features: Vec<Feature> = features
        .iter()
        .enumerate()
        .filter(|(index, _)| blind_magnet_op_roof(&layered_ops[*index]).is_none())
        .map(|(_, feature)| feature.clone())
        .collect();
    let stock_bands = sweep_bands(heights, &stock_features)?;
    for (index, min_roof) in blind {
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

/// Builds prepared case geometry without general 3D Booleans.
pub fn build_layered_case(input: &PreparedCaseIR) -> Result<ExactModel, String> {
    case_context(input, || {
        check_coordinates(input)?;
        let model = if input.body.pcb_source.is_some() {
            pcb::build(input)?
        } else {
            build_ops(input)?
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

/// A body made of one linear `Extrude` (plates, foams, spacers, gasket pads,
/// sandwich layers) is a flat sheet and skips the band sweep.
pub(super) fn is_pure_flat_sheet(input: &PreparedCaseIR) -> bool {
    input.body.pcb_source.is_none()
        && matches!(
            input.body.ops.as_slice(),
            [BodyOp::Extrude { outer, holes, .. }]
                if std::iter::once(outer)
                    .chain(holes)
                    .flat_map(|ring| &ring.segments)
                    .all(|segment| matches!(segment, RingSegment::Line { .. }))
        )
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
        let [
            BodyOp::Extrude {
                id,
                outer,
                holes,
                z_min,
                z_max,
                ..
            },
        ] = body.ops.as_slice()
        else {
            return Ok(None);
        };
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
        Ok(Some(mesh))
    };
    preview().map_err(|error: String| format!("Case body '{}': {error}", body.id))
}

fn apply_feature(
    p: &Profile,
    f: &Feature,
    [low, high]: [f64; 2],
    z: f64,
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
        contours::check_contained_cone(p, f, low, high)
            .map_err(|e| format!("SubtractCone '{}': {e}", f.id))?;
    }
    match (&f.profile, f.add) {
        (Some(profile), true) => contours::union_profile(p, profile),
        (Some(profile), false) => contours::subtract_profile(p, profile),
        (None, true) => union(p, &f.at(z)),
        (None, false) => difference(p, &f.at(z)),
    }
    .map_err(|e| format!("Op '{}' at z={z}: {e}", f.id))
}

fn sweep_bands(heights: &[f64], features: &[Feature]) -> Result<Vec<topology::Band>, String> {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::Sweep);
    let mut bands = Vec::with_capacity(heights.len().saturating_sub(1));
    // Shared feature prefixes across bands.
    let mut profiles = PrefixCache::<Profile>::new();
    for window in heights.windows(2) {
        let [low, high] = [window[0], window[1]];
        let active: Vec<_> = features
            .iter()
            .map(|f| low >= f.low && high <= f.high)
            .collect();
        let first_cone = features
            .iter()
            .zip(&active)
            .position(|(f, &active)| active && f.cone.is_some());
        // Cone containment and radii depend on the band's endpoints. Only
        // features before the first active cone can share cached profiles.
        let mut cached = |mask: &[bool]| {
            prefix_profile(
                &mut profiles,
                false,
                mask,
                || Rc::new(Vec::new()),
                |p, i| apply_feature(p, &features[i], [low, high], low),
            )
        };
        let (lower, upper) = if let Some(first) = first_cone {
            let prefix = cached(&active[..first])?;
            let at = |z| {
                let mut p = (*prefix).clone();
                for (f, &active) in features[first..].iter().zip(&active[first..]) {
                    if active {
                        p = apply_feature(&p, f, [low, high], z)?;
                    }
                }
                Ok::<_, String>(Rc::new(p))
            };
            (at(low)?, at(high)?)
        } else {
            let profile = cached(&active)?;
            (Rc::clone(&profile), profile)
        };
        topology::push_merged_band(
            &mut bands,
            topology::Band {
                low,
                high,
                initial: false,
                active,
                lower,
                upper,
            },
        );
    }
    Ok(bands)
}

pub(super) fn layered_and_3d_ops(input: &PreparedCaseIR) -> Result<(&[BodyOp], &[BodyOp]), String> {
    let ops = &input.body.ops;
    if ops.is_empty() {
        return Err("Case body has no ops".into());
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
    let heights = snap_spans(&mut spans);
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
    let bands = sweep_bands(&heights, &features)?;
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
