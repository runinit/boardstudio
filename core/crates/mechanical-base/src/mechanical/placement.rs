//! Deterministic placement in the material left after reserving fixed interfaces.

use super::battery_fit::{BatteryBlockReason, BatteryFitContext, solve_battery_fit};
use super::keepouts::{Keepout, KeepoutKind, KeepoutMap, edge_distance};
use super::part_geometry::{
    battery_edge_exits, battery_keepout, effective_battery_envelope, effective_battery_keepout,
    mount_hits_battery_access,
};
use super::tilt::SlopedUnderside;
use crate::geometry2d::{
    contour_bounds, distance, points_bounds, polygon_within_contours, ring_edge_lengths,
};
use crate::model::*;
use boardstudio_contracts::polygon_contains;
use std::collections::{HashMap, HashSet};

pub const AUTO_SUSPENSION_PREFIX: &str = "auto-suspension-";
pub const MOUNT_PROPOSAL_PREFIX: &str = "mount-proposal-";

fn grid(contours: &[Contour], inset: f64) -> impl Iterator<Item = Vec2> + '_ {
    contours
        .iter()
        .filter(|ring| !ring.hole)
        .flat_map(move |ring| {
            let (min, max) = points_bounds(&ring.points);
            let samples = move |start: f64, end: f64| {
                let span = end - start - 2.0 * inset;
                let count = (span / 1.25).ceil().clamp(1., 160.) as usize;
                (0..=count)
                    .filter(move |_| span >= 0.)
                    .map(move |i| start + inset + span * i as f64 / count as f64)
            };
            samples(min.y, max.y)
                .flat_map(move |y| samples(min.x, max.x).map(move |x| Vec2 { x, y }))
        })
}

fn axis_samples_with_step(start: f64, end: f64, inset: f64, step: f64) -> Vec<f64> {
    let span = end - start - 2.0 * inset;
    let count = (span / step).ceil().clamp(1., 160.) as usize;
    let mut values: Vec<f64> = (0..=count)
        .filter(|_| span >= 0.)
        .map(|i| start + inset + span * i as f64 / count as f64)
        .collect();
    let mid = (start + end) * 0.5;
    if mid.is_finite() && end > start && !values.iter().any(|&v| (v - mid).abs() <= 1e-6) {
        values.push(mid);
    }
    values
}

fn ring_interior_anchor(ring: &Contour, xs: &[f64], ys: &[f64]) -> Vec2 {
    let (min, max) = points_bounds(&ring.points);
    let center = Vec2 {
        x: (min.x + max.x) * 0.5,
        y: (min.y + max.y) * 0.5,
    };
    if polygon_contains(&ring.points, center) {
        return center;
    }
    let mut best = center;
    let mut best_clear = f64::NEG_INFINITY;
    for &y in ys {
        for &x in xs {
            let pt = Vec2 { x, y };
            if polygon_contains(&ring.points, pt) {
                let clear = edge_distance(&ring.points, pt);
                if clear > best_clear {
                    best_clear = clear;
                    best = pt;
                }
            }
        }
    }
    best
}

fn battery_candidate_positions(
    contours: &[Contour],
    base: Option<&[Contour]>,
    map: &KeepoutMap,
    inset: f64,
    desired_clear: f64,
    near: Option<Vec2>,
    step: f64,
) -> Vec<Vec2> {
    let mut scored: Vec<(f64, Vec2)> = Vec::new();
    let score_rings = base
        .filter(|b| b.iter().any(|r| !r.hole))
        .unwrap_or(contours);
    let contour_rings = SearchRing::collect(contours);
    for ring in contours.iter().filter(|ring| !ring.hole) {
        let (min, max) = points_bounds(&ring.points);
        let xs = axis_samples_with_step(min.x, max.x, inset, step);
        let ys = axis_samples_with_step(min.y, max.y, inset, step);
        let ring_anchor = ring_interior_anchor(ring, &xs, &ys);
        let ring_controller = map
            .controllers()
            .iter()
            .copied()
            .filter(|&c| polygon_contains(&ring.points, c))
            .min_by(|a, b| distance(*a, ring_anchor).total_cmp(&distance(*b, ring_anchor)));
        let target_anchor = match ring_controller {
            Some(ctrl) => Vec2 {
                x: ring_anchor.x * 0.65 + ctrl.x * 0.35,
                y: ring_anchor.y * 0.65 + ctrl.y * 0.35,
            },
            None => ring_anchor,
        };
        let controller_bonus = if ring_controller.is_some() { 10.0 } else { 0.0 };
        let mut emit = |pt: Vec2| {
            if !SearchRing::contains(&contour_rings, pt) {
                return;
            }
            let score = match near {
                Some(user_near) => distance(pt, user_near),
                None => {
                    let wall_clear = score_rings
                        .iter()
                        .filter(|r| !r.hole)
                        .map(|r| edge_distance(&r.points, pt))
                        .fold(f64::INFINITY, f64::min);
                    let wall_penalty = (desired_clear - wall_clear).max(0.0);
                    wall_penalty * 8.0 + distance(pt, target_anchor) - controller_bonus
                }
            };
            scored.push((score, pt));
        };
        emit(ring_anchor);
        for &y in &ys {
            for &x in &xs {
                emit(Vec2 { x, y });
            }
        }
    }
    if let Some(user_near) = near {
        scored.push((0.0, user_near));
    }
    sort_and_dedup_positions(scored)
}

fn sort_and_dedup_positions(mut scored: Vec<(f64, Vec2)>) -> Vec<Vec2> {
    scored.sort_by(|(sa, a), (sb, b)| {
        sa.total_cmp(sb)
            .then(a.x.total_cmp(&b.x))
            .then(a.y.total_cmp(&b.y))
    });
    let mut seen = HashSet::with_capacity(scored.len());
    let mut positions = Vec::with_capacity(scored.len());
    for (_, pt) in scored {
        if seen.insert(quantized(pt)) {
            positions.push(pt);
        }
    }
    positions
}

fn local_refinement_positions(
    contours: &[Contour],
    center: Vec2,
    radius: f64,
    step: f64,
    near: Option<Vec2>,
) -> Vec<Vec2> {
    let contour_rings = SearchRing::collect(contours);
    let steps = (radius / step).ceil().max(1.0) as i32;
    let mut scored = Vec::with_capacity(((2 * steps + 1) * (2 * steps + 1)) as usize + 1);
    let anchor = near.unwrap_or(center);
    scored.push((0.0, center));
    for dy in -steps..=steps {
        for dx in -steps..=steps {
            if dx == 0 && dy == 0 {
                continue;
            }
            let pt = Vec2 {
                x: center.x + f64::from(dx) * step,
                y: center.y + f64::from(dy) * step,
            };
            if SearchRing::contains(&contour_rings, pt) {
                scored.push((distance(pt, anchor), pt));
            }
        }
    }
    sort_and_dedup_positions(scored)
}

fn contour_edge_clearance(contours: &[Contour], pt: Vec2) -> f64 {
    contours
        .iter()
        .map(|ring| edge_distance(&ring.points, pt))
        .fold(f64::INFINITY, f64::min)
}

/// A battery size to fit, searched outward from `near` (or the optimal
/// interior spot per board island when `None`) so a refit stays close to
/// where the user put the cell while automatic placement avoids edges and gaps.
pub struct BatteryFit {
    pub size: Vec3,
    pub cable_width: Option<f64>,
    pub near: Option<Vec2>,
    /// A refit keeps the current yaw preference so the cell rotates with the
    /// board's dominant edge; fresh auto-place leaves it `None`.
    pub preferred_angle_deg: Option<f64>,
    /// Whether the placed cell may recess into a sloped underside wedge.
    pub recess_in_wedge: bool,
    /// Whether the placed cell tilts parallel to the sloped underside (requiring
    /// 8-corner tilted envelope containment during placement search).
    pub follow_underside: bool,
}

/// Folds a yaw into the canonical `(-45, 45]` degree interval used when
/// comparing a cell axis against an outline edge.
fn fold_battery_angle(angle_deg: f64) -> f64 {
    if !angle_deg.is_finite() {
        return 0.0;
    }
    let mut folded = angle_deg.rem_euclid(90.0);
    if folded > 45.0 {
        folded -= 90.0;
    }
    if (folded + 45.0).abs() <= 1e-9 {
        folded = 45.0;
    }
    if folded.abs() <= 1e-9 {
        return 0.0;
    }
    folded
}

/// Candidate battery yaws, best first: the refit preference (or axis-aligned
/// zero) followed by the dominant non-axis-aligned outline edge angles and a
/// 45° fallback. Angles are folded modulo 90° into `(-45, 45]`, and duplicate
/// candidates within 1° collapse so the search never retries the same yaw.
pub fn candidate_battery_angles(contours: &[Contour], fit: &BatteryFit) -> Vec<f64> {
    fn add(candidates: &mut Vec<f64>, candidate: f64) {
        if candidates
            .iter()
            .all(|existing| (existing - candidate).abs() > 1.0)
        {
            candidates.push(candidate);
        }
    }
    let mut candidates: Vec<f64> = Vec::new();
    if fit.near.is_some()
        && let Some(preferred) = fit.preferred_angle_deg.filter(|angle| angle.is_finite())
    {
        add(&mut candidates, fold_battery_angle(preferred));
    }
    add(&mut candidates, 0.0);

    let min_edge = fit.size.x.min(fit.size.y) * 0.6;
    // Bin dominant outline edges by 2.5° and weight by total edge length.
    let mut bins: Vec<(i64, f64, f64)> = Vec::new();
    for ring in contours.iter().filter(|ring| !ring.hole) {
        let points = &ring.points;
        for index in 0..points.len() {
            let a = points[index];
            let b = points[(index + 1) % points.len()];
            let length = distance(a, b);
            if !length.is_finite() || length < min_edge {
                continue;
            }
            let folded = fold_battery_angle((b.y - a.y).atan2(b.x - a.x).to_degrees());
            if folded.abs() <= 2.5 {
                continue;
            }
            let key = (folded / 2.5).round() as i64;
            match bins.iter_mut().find(|(existing, _, _)| *existing == key) {
                Some((_, total, weighted)) => {
                    *total += length;
                    *weighted += length * folded;
                }
                None => bins.push((key, length, length * folded)),
            }
        }
    }
    bins.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut outline_angles = 0;
    for (_, total, weighted) in bins {
        if outline_angles >= 4 {
            break;
        }
        let angle = weighted / total;
        if candidates
            .iter()
            .any(|existing| (existing - angle).abs() <= 1.0)
        {
            continue;
        }
        candidates.push(angle);
        outline_angles += 1;
    }
    if outline_angles < 4 {
        add(&mut candidates, 45.0);
    }
    candidates.truncate(6);
    candidates
}

/// Canonical height inputs prepared by `resolve()` / `outline_prep` so automatic
/// battery placement checks the exact same floor datums, occupied bands, and
/// outer contours as `resolve_battery_and_datums` and `PlacementEvaluator`.
#[derive(Clone, Copy)]
pub struct BatterySearchHeightInputs<'a> {
    pub nominal_floor_z: f64,
    pub occupied_floor_z: f64,
    pub outer_contours: &'a [Contour],
    pub occupied_bands: &'a [(f64, f64)],
}

/// The automatic reference cell: 30 × 20 × 6 mm, else 25 × 15 × 5 mm.
pub fn battery(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    base: Option<&[Contour]>,
    map: &KeepoutMap,
) -> Option<MechanicalBattery> {
    battery_with_height_inputs(config, contours, base, map, None)
}

/// Like [`battery`], supplying compiler-prepared canonical height inputs so
/// tight `max_height_mm` caps never diverge from final assembly resolution.
pub fn battery_with_height_inputs(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    base: Option<&[Contour]>,
    map: &KeepoutMap,
    height_inputs: Option<BatterySearchHeightInputs<'_>>,
) -> Option<MechanicalBattery> {
    [(30., 20., 6.), (25., 15., 5.)]
        .into_iter()
        .find_map(|(x, y, z)| {
            let fit = BatteryFit {
                size: Vec3 { x, y, z },
                cable_width: Some(2.),
                near: None,
                preferred_angle_deg: None,
                recess_in_wedge: true,
                follow_underside: false,
            };
            battery_fit_with_height_inputs(config, contours, base, map, &fit, height_inputs)
        })
}

struct PlacementHeightData {
    limit_mm: f64,
    nominal_floor_z: f64,
    occupied_floor_z: f64,
    min_pocket_floor_mm: f64,
    outer_contours: Vec<Contour>,
    closures: Vec<Mount>,
    gasket_mode: bool,
    occupied_bands: Vec<(f64, f64)>,
}

impl PlacementHeightData {
    fn from_inputs(
        config: &MechanicalConfiguration,
        contours: &[Contour],
        map: &KeepoutMap,
        canonical: Option<BatterySearchHeightInputs<'_>>,
    ) -> Option<Self> {
        let limit_mm = config
            .exterior_profile
            .max_height_mm
            .filter(|limit| limit.is_finite() && *limit > 0.0)?;
        let (nominal_floor_z, occupied_floor_z, occupied_bands, outer_contours) =
            if let Some(inputs) = canonical {
                let outer = if inputs.outer_contours.is_empty() {
                    contours.to_vec()
                } else {
                    inputs.outer_contours.to_vec()
                };
                (
                    inputs.nominal_floor_z,
                    inputs.occupied_floor_z,
                    inputs.occupied_bands.to_vec(),
                    outer,
                )
            } else {
                let mut occupied_bands = vec![(-config.pcb_thickness, 0.0)];
                let mut occupied_floor_z = -config.pcb_thickness;
                let mut port_floor_z = -config.pcb_thickness;
                for entry in map.entries() {
                    if matches!(
                        entry.kind,
                        KeepoutKind::ComponentBody | KeepoutKind::ModuleVolume
                    ) && !entry.courtyard_only
                        && entry.z_range.0.is_finite()
                        && entry.z_range.1.is_finite()
                        && entry.z_range.1 > entry.z_range.0
                    {
                        occupied_bands.push(entry.z_range);
                        occupied_floor_z = occupied_floor_z.min(entry.z_range.0);
                    } else if entry.kind == KeepoutKind::PortAccessCorridor
                        && entry.z_range.0.is_finite()
                        && entry.z_range.0 < -config.pcb_thickness - 1e-6
                    {
                        port_floor_z = port_floor_z.min(entry.z_range.0);
                    }
                }
                let bottom_foam_z = -config.pcb_thickness - config.bottom_foam_thickness;
                let mut nominal_floor_z = bottom_foam_z.min(occupied_floor_z).min(port_floor_z);
                if super::dfm::bottom_rules(config).is_some() {
                    nominal_floor_z = nominal_floor_z.min(-config.pcb_thickness - 2.5);
                }
                let outer_contours = super::types::expanded_outline(
                    contours,
                    config.wall_thickness + config.clearance,
                    0,
                )
                .unwrap_or_else(|_| contours.to_vec());
                (
                    nominal_floor_z,
                    occupied_floor_z,
                    occupied_bands,
                    outer_contours,
                )
            };
        let min_pocket_floor_mm = super::dfm::bottom_rules(config)
            .map_or(1.0, |rules| rules.min_pocket_floor.0)
            .max(1.0);
        let closures = config
            .active_closure_mounts()
            .map(|closure| closure.mount.clone())
            .collect();
        let gasket_mode = super::rules::GasketSpec::of(&config.architecture).is_some();
        Some(Self {
            limit_mm,
            nominal_floor_z,
            occupied_floor_z,
            min_pocket_floor_mm,
            outer_contours,
            closures,
            gasket_mode,
            occupied_bands,
        })
    }

    fn fits(
        &self,
        config: &MechanicalConfiguration,
        contours: &[Contour],
        base: Option<&[Contour]>,
        map: &KeepoutMap,
        battery: &MechanicalBattery,
    ) -> bool {
        let fit = solve_battery_fit(
            &BatteryFitContext {
                config,
                nominal_floor_z: self.nominal_floor_z,
                occupied_floor_z: self.occupied_floor_z,
                min_pocket_floor_mm: self.min_pocket_floor_mm,
                board_contours: contours,
                base_board_contours: base,
                frame_bounds: None,
                outer_contours: &self.outer_contours,
                mounts: &config.mounts,
                closure_mounts: &self.closures,
                gasket_mode: self.gasket_mode,
                occupied_bands: &self.occupied_bands,
            },
            Some(battery),
            map,
        );
        fit.enclosure_height_mm.is_finite()
            && fit.enclosure_height_mm <= self.limit_mm + 1e-6
            && !fit.findings.iter().any(|finding| {
                matches!(
                    finding.reason,
                    BatteryBlockReason::ExceedsMaxHeight { .. }
                        | BatteryBlockReason::BelowBottom
                        | BatteryBlockReason::SandwichLayer(_)
                        | BatteryBlockReason::ClosureReach(_)
                        | BatteryBlockReason::UnknownObstacle { .. }
                )
            })
    }
}

/// The highest-Z, best-scored clear spot for `fit` in either orientation, with
/// its cable exit a short stub past one edge. A spot is clear when the cell and
/// cable envelope stay inside the outline, off every keepout in the battery's z
/// band, and off every stored mount (the same test resolution applies). A PCB
/// with gasket tabs or flex slots also keeps the cell inside its `base`
/// outline, so the cell never claims a tab lobe that the tab's support pocket
/// needs.
pub fn battery_fit(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    base: Option<&[Contour]>,
    map: &KeepoutMap,
    fit: &BatteryFit,
) -> Option<MechanicalBattery> {
    battery_fit_with_height_inputs(config, contours, base, map, fit, None)
}

/// Like [`battery_fit`], using compiler-prepared canonical height inputs when
/// available so auto-placement and final assembly resolution agree under tight
/// `max_height_mm` caps.
pub fn battery_fit_with_height_inputs(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    base: Option<&[Contour]>,
    map: &KeepoutMap,
    fit: &BatteryFit,
    height_inputs: Option<BatterySearchHeightInputs<'_>>,
) -> Option<MechanicalBattery> {
    let margin = config.clearance.max(0.5);
    let pcb_bottom = map.pcb_bottom();
    let mounts: Vec<&Mount> = config
        .mounts
        .iter()
        .chain(config.active_closure_mounts().map(|closure| &closure.mount))
        .collect();
    // On a tabbed PCB, gasket tab pockets extend `ROOT_OVERLAP` (0.6 mm) inward
    // across the base outline edge; keep the battery's keepout clear of that
    // root band so auto-placed cells never trigger `gasket-fit` conflicts.
    let base_margin = margin.max(config.clearance + 0.65);
    let clearance_z = config.clearance.max(0.0);
    let recess_in_wedge = fit.recess_in_wedge
        && config
            .battery
            .as_ref()
            .is_none_or(|battery| battery.recess_in_wedge);
    let follow_underside = fit.follow_underside
        || config
            .battery
            .as_ref()
            .is_some_and(|battery| battery.follow_underside);
    // On a sloped underside the placement floor can drop toward the rear/deep side;
    // rank candidates by the relative floor Z they achieve rather than by the flat
    // `pcb_bottom` alone. `z_front = 0` makes the gain a pure relative measure.
    let wedge = if recess_in_wedge && SlopedUnderside::supports_wedge_recess(config) {
        let (lo, hi) = contour_bounds(contours);
        SlopedUnderside::from_tilt_angles(
            config.exterior_profile.typing_angle_deg,
            config.exterior_profile.tenting_angle_deg,
            lo,
            hi,
            0.0,
        )
    } else {
        None
    };
    let sloped_for_footprint = follow_underside.then_some(wedge.as_ref()).flatten();
    let height_check = PlacementHeightData::from_inputs(config, contours, map, height_inputs);
    let contour_rings = SearchRing::collect(contours);
    let body_clear =
        |at: Vec2, x: f64, y: f64, angle_deg: f64, allow_below_switches: bool| -> Option<f64> {
            let probe = MechanicalBattery {
                at,
                cable_exit: at,
                size: Vec3 {
                    x,
                    y,
                    z: fit.size.z,
                },
                cable_width: fit.cable_width,
                angle_deg: normalize_battery_angle_deg(angle_deg),
                recess_in_wedge,
                follow_underside,
                preset: None,
            };
            let body_points = effective_battery_envelope(&probe, sloped_for_footprint, margin);
            if mounts
                .iter()
                .any(|mount| mount_hits_battery_access(&body_points, mount))
            {
                return None;
            }
            let body_bounds = points_bounds(&body_points);
            if map.overlaps_unknown_under_pcb(&body_points, body_bounds) {
                return None;
            }
            let top = if allow_below_switches {
                map.battery_ceiling_z(&body_points, body_bounds, config.clearance)
            } else {
                pcb_bottom
            };
            if map.overlaps_in_z_range(&body_points, body_bounds, top - fit.size.z, top)
                || map.overlaps_protected_underside(&body_points, body_bounds, top - fit.size.z)
            {
                return None;
            }
            if !polygon_within_contours(&body_points, contours)
                || !base.is_none_or(|b| {
                    polygon_within_contours(
                        &effective_battery_envelope(&probe, sloped_for_footprint, base_margin),
                        b,
                    )
                })
            {
                return None;
            }
            if wedge.is_none()
                && let Some(check) = &height_check
                && !check.fits(config, contours, base, map, &probe)
            {
                return None;
            }
            Some(top)
        };
    let fits_with_top = |battery: &MechanicalBattery, allow_below_switches: bool| -> Option<f64> {
        if !SearchRing::contains(&contour_rings, battery.cable_exit) {
            return None;
        }
        let points = effective_battery_keepout(battery, sloped_for_footprint, margin);
        let bounds = points_bounds(&points);
        if map.overlaps_unknown_under_pcb(&points, bounds) {
            return None;
        }
        let top = if allow_below_switches {
            map.battery_ceiling_z(&points, bounds, config.clearance)
        } else {
            pcb_bottom
        };
        (!mounts
            .iter()
            .any(|mount| mount_hits_battery_access(&points, mount))
            && !map.overlaps_in_z_range(&points, bounds, top - battery.size.z, top)
            && !map.overlaps_protected_underside(&points, bounds, top - battery.size.z)
            && polygon_within_contours(&points, contours)
            && base.is_none_or(|base| {
                polygon_within_contours(
                    &effective_battery_keepout(battery, sloped_for_footprint, base_margin),
                    base,
                )
            })
            && height_check
                .as_ref()
                .is_none_or(|check| check.fits(config, contours, base, map, battery)))
        .then_some(top)
    };
    let Vec3 {
        x: long,
        y: short,
        z,
    } = fit.size;
    let desired_clear = long.min(short) / 2. + margin + 3.0;
    let angles = candidate_battery_angles(contours, fit);
    let max_pass2_top = map
        .entries()
        .iter()
        .filter(|entry| {
            entry.purpose == ObstaclePurpose::Stackable && entry.z_range.0 < pcb_bottom - 1e-6
        })
        .map(|entry| entry.z_range.0 - clearance_z)
        .reduce(f64::max)
        .unwrap_or(pcb_bottom);

    // Exact upper bound on the wedge gain achievable by any battery centered at `at`:
    // because `at` lies inside the convex keepout, `max_height_under_polygon >= height_at(at)`
    // and `sloped_battery_top_offset >= z * cos`, letting branch-and-bound skip positions
    // that cannot even tie `best_floor - 0.1` without running any polygon tests.
    let max_wedge_gain_at = |sloped: &SlopedUnderside, at: Vec2| -> f64 {
        let extra = if follow_underside {
            z * (1.0 - sloped.cos)
        } else {
            0.0
        };
        ((sloped.origin.z - sloped.height_at(at))
            - config.bottom_thickness * (1.0 / sloped.cos - 1.0)
            + extra)
            .max(0.0)
    };

    let search_positions = |positions: &[Vec2],
                            allow_below_switches: bool|
     -> Option<(f64, bool, usize, MechanicalBattery)> {
        let pass_max_top = if allow_below_switches {
            max_pass2_top
        } else {
            pcb_bottom
        };
        // On a sloped underside without a user-near anchor, test the deepest
        // spots first so branch-and-bound prunes the shallow side immediately.
        let sorted_by_depth = wedge.is_some() && fit.near.is_none();
        let mut order: Vec<usize> = (0..positions.len()).collect();
        if let Some(sloped) = &wedge
            && sorted_by_depth
        {
            order.sort_by(|&a, &b| {
                max_wedge_gain_at(sloped, positions[b])
                    .total_cmp(&max_wedge_gain_at(sloped, positions[a]))
                    .then(a.cmp(&b))
            });
        }
        let mut best: Option<(f64, bool, usize, MechanicalBattery)> = None;
        for pos_idx in order {
            let at = positions[pos_idx];
            if let (Some(sloped), Some((best_floor, _, _, _))) = (&wedge, &best) {
                let upper_floor = (pass_max_top - z) + max_wedge_gain_at(sloped, at);
                if upper_floor < *best_floor - 0.1 - 1e-6 {
                    if sorted_by_depth {
                        break;
                    }
                    continue;
                }
            }
            for &angle_deg in &angles {
                for (x, y) in [(long, short), (short, long)] {
                    let Some(body_top) = body_clear(at, x, y, angle_deg, allow_below_switches)
                    else {
                        continue;
                    };
                    // Flat placement keeps the top-only skip guard; wedge scoring
                    // cannot skip an equal-`body_top` spot that may gain more floor.
                    if wedge.is_none()
                        && best
                            .as_ref()
                            .is_some_and(|(best_top, _, _, _)| body_top <= *best_top + 1e-6)
                    {
                        continue;
                    }
                    // Route toward the nearest controller when possible; otherwise
                    // point inward away from the perimeter wall.
                    let mut exits = battery_edge_exits(at, Vec2 { x, y }, angle_deg, 2.0);
                    if let Some(controller) = map.closest_controller(at) {
                        exits.sort_by(|a, b| {
                            distance(*a, controller).total_cmp(&distance(*b, controller))
                        });
                    } else {
                        exits.sort_by(|a, b| {
                            contour_edge_clearance(contours, *b)
                                .total_cmp(&contour_edge_clearance(contours, *a))
                        });
                    }
                    for cable_exit in exits {
                        let battery = MechanicalBattery {
                            at,
                            cable_exit,
                            size: Vec3 { x, y, z },
                            cable_width: fit.cable_width,
                            angle_deg: normalize_battery_angle_deg(angle_deg),
                            recess_in_wedge,
                            follow_underside,
                            preset: None,
                        };
                        let Some(top) = fits_with_top(&battery, allow_below_switches) else {
                            continue;
                        };
                        match &wedge {
                            None => {
                                if !allow_below_switches || top >= max_pass2_top - 1e-6 {
                                    return Some((top, true, pos_idx, battery));
                                }
                                if best
                                    .as_ref()
                                    .is_none_or(|(best_top, _, _, _)| top > *best_top + 1e-6)
                                {
                                    best = Some((top, true, pos_idx, battery));
                                }
                                break;
                            }
                            Some(sloped) => {
                                let gain = if follow_underside {
                                    sloped.sloped_battery_wedge_gain(
                                        &battery,
                                        config.bottom_thickness,
                                    )
                                } else {
                                    let points = battery_keepout(&battery, margin);
                                    sloped.wedge_gain_for_polygon(&points, config.bottom_thickness)
                                };
                                let floor = (top - z) + gain;
                                let axis_aligned = angle_deg == 0.0;
                                let better = best.as_ref().is_none_or(
                                    |(best_floor, best_axis, best_pos, _)| {
                                        if floor > best_floor + 0.1 {
                                            true
                                        } else if (floor - best_floor).abs() <= 0.1 {
                                            if axis_aligned && !best_axis {
                                                true
                                            } else {
                                                axis_aligned == *best_axis && pos_idx < *best_pos
                                            }
                                        } else {
                                            false
                                        }
                                    },
                                );
                                if better {
                                    best = Some((floor, axis_aligned, pos_idx, battery));
                                }
                                break;
                            }
                        }
                    }
                }
            }
        }
        best
    };

    // Coarse-to-fine search: probe on a 4 mm grid (~10x fewer points than 1.25 mm)
    // and refine locally at 1 mm around the coarse winner; fall back to the fine
    // 1.25 mm grid only when the coarse pass finds no clear placement at all.
    let inset = long.min(short) / 2. + margin;
    let coarse_positions =
        battery_candidate_positions(contours, base, map, inset, desired_clear, fit.near, 4.0);
    let mut fine_positions: Option<Vec<Vec2>> = None;

    for allow_below_switches in [false, true] {
        if let Some((coarse_score, coarse_axis, _, coarse_battery)) =
            search_positions(&coarse_positions, allow_below_switches)
        {
            if wedge.is_some() || fit.near.is_some() {
                let local =
                    local_refinement_positions(contours, coarse_battery.at, 4.0, 1.0, fit.near);
                if let Some((ref_score, ref_axis, _, ref_battery)) =
                    search_positions(&local, allow_below_switches)
                {
                    let prefer_refined = if wedge.is_some() {
                        ref_score > coarse_score + 0.1
                            || ((ref_score - coarse_score).abs() <= 0.1 && ref_axis && !coarse_axis)
                    } else {
                        ref_score > coarse_score + 1e-6
                            || ((ref_score - coarse_score).abs() <= 1e-6
                                && fit.near.is_some_and(|n| {
                                    distance(ref_battery.at, n) < distance(coarse_battery.at, n)
                                }))
                    };
                    if prefer_refined {
                        return Some(ref_battery);
                    }
                }
            }
            return Some(coarse_battery);
        }
        let fine = fine_positions.get_or_insert_with(|| {
            battery_candidate_positions(contours, base, map, inset, desired_clear, fit.near, 1.25)
        });
        if let Some((_, _, _, battery)) = search_positions(fine, allow_below_switches) {
            return Some(battery);
        }
    }
    None
}

pub fn target_count(contours: &[Contour]) -> usize {
    let perimeter: f64 = contours
        .iter()
        .filter(|ring| !ring.hole)
        .map(|ring| ring_edge_lengths(ring).1)
        .sum();
    if perimeter < 100. {
        2
    } else if perimeter < 160. {
        3
    } else {
        (2. * (perimeter / 220.).round()).clamp(4., 12.) as usize
    }
}

pub fn radial_wall(config: &MechanicalConfiguration) -> f64 {
    super::dfm::bottom_rules(config)
        .and_then(|rules| rules.boss_radial_wall)
        .map_or(1.9, |(clearance, _)| clearance)
}

fn quantized(at: Vec2) -> (i64, i64) {
    ((at.x * 1000.).round() as i64, (at.y * 1000.).round() as i64)
}

struct Candidate {
    at: Vec2,
    rim: bool,
    clean_upper: bool,
    margin: f64,
}

struct SearchRing<'a> {
    bounds: (Vec2, Vec2),
    contour: &'a Contour,
}

impl<'a> SearchRing<'a> {
    fn collect(contours: &'a [Contour]) -> Vec<Self> {
        contours
            .iter()
            .map(|contour| Self {
                bounds: points_bounds(&contour.points),
                contour,
            })
            .collect()
    }

    fn contains(rings: &[Self], at: Vec2) -> bool {
        let contains = |ring: &Self| {
            let (lo, hi) = ring.bounds;
            // Outside this half-open Y interval, no edge can cross the ray.
            at.y >= lo.y && at.y < hi.y && polygon_contains(&ring.contour.points, at)
        };
        rings
            .iter()
            .any(|ring| !ring.contour.hole && contains(ring))
            && !rings.iter().any(|ring| ring.contour.hole && contains(ring))
    }
}

pub struct MountSearch<'a> {
    pub material: &'a [Contour],
    pub pcb: Option<&'a [Contour]>,
    pub keepouts: &'a KeepoutMap,
    pub clearance: f64,
    pub rim_margin: f64,
    /// When set (for under-PCB Tray standoffs), upper-layer keepouts check this
    /// smaller fastener radius and keycap envelopes are ignored because M2 screws
    /// fasten the PCB underneath the plate and keycaps.
    pub upper_clearance: Option<f64>,
}

impl MountSearch<'_> {
    fn interstice_seeds(&self) -> Vec<Vec2> {
        if self.upper_clearance.is_none() {
            return Vec::new();
        }
        let centers: Vec<Vec2> = self
            .keepouts
            .entries()
            .iter()
            .filter(|entry| entry.kind == KeepoutKind::SwitchHousing)
            .map(|entry| {
                let (min, max) = crate::geometry2d::points_bounds(&entry.points);
                Vec2 {
                    x: (min.x + max.x) * 0.5,
                    y: (min.y + max.y) * 0.5,
                }
            })
            .collect();
        // Pairs only qualify within a 24 mm box, so bucket centers by 24 mm
        // cells and check each center against later centers in its 3x3
        // neighborhood. Candidates re-sort ascending per row, preserving the
        // nested-loop emission order exactly.
        const CELL_MM: f64 = 24.0;
        let cell_of = |at: &Vec2| {
            (
                (at.x / CELL_MM).floor() as i64,
                (at.y / CELL_MM).floor() as i64,
            )
        };
        let mut buckets: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (index, center) in centers.iter().enumerate() {
            buckets.entry(cell_of(center)).or_default().push(index);
        }
        let mut seeds = Vec::new();
        let mut candidates = Vec::new();
        for (i, a) in centers.iter().enumerate() {
            let (cx, cy) = cell_of(a);
            candidates.clear();
            for gx in cx - 1..=cx + 1 {
                for gy in cy - 1..=cy + 1 {
                    if let Some(bucket) = buckets.get(&(gx, gy)) {
                        candidates.extend(bucket.iter().copied().filter(|&j| j > i));
                    }
                }
            }
            candidates.sort_unstable();
            for &j in candidates.iter() {
                let b = &centers[j];
                let dx = (b.x - a.x).abs();
                let dy = (b.y - a.y).abs();
                if (15.0..=24.0).contains(&dx) && (15.0..=24.0).contains(&dy) {
                    let mid = Vec2 {
                        x: (a.x + b.x) * 0.5,
                        y: (a.y + b.y) * 0.5,
                    };
                    for sy in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                        for sx in [-0.5, 0.0, 0.5] {
                            seeds.push(Vec2 {
                                x: mid.x + sx,
                                y: mid.y + sy,
                            });
                        }
                    }
                }
            }
        }
        seeds
    }

    pub fn mounts(
        &self,
        hole_diameter: f64,
        radius: f64,
        count: usize,
        prefix: &str,
    ) -> Vec<Mount> {
        self.search_mounts(
            hole_diameter,
            radius,
            count,
            prefix,
            self.keepouts.occupied_range(),
            self.upper_clearance,
        )
    }

    /// Searches the specified Z span at the full boss radius.
    pub fn mounts_in_z_range(
        &self,
        hole_diameter: f64,
        radius: f64,
        count: usize,
        prefix: &str,
        z_range: (f64, f64),
    ) -> Vec<Mount> {
        let (lo, hi) = z_range;
        if !lo.is_finite() || !hi.is_finite() || lo >= hi {
            return Vec::new();
        }
        self.search_mounts(hole_diameter, radius, count, prefix, z_range, None)
    }

    fn search_mounts(
        &self,
        hole_diameter: f64,
        radius: f64,
        count: usize,
        prefix: &str,
        (z_min, z_max): (f64, f64),
        upper_clearance: Option<f64>,
    ) -> Vec<Mount> {
        let setback = self.clearance.max(0.2);
        let (min, max) = contour_bounds(self.material);
        let center = Vec2 {
            x: (min.x + max.x) / 2.,
            y: (min.y + max.y) / 2.,
        };
        // Hoist per-ring bounds so the scan below prunes rings by AABB before
        // paying for segment-accurate edge distances.
        let material = SearchRing::collect(self.material);
        let pcb_rings = self.pcb.map(SearchRing::collect);
        let edge_min = |cached: &[SearchRing<'_>], at: Vec2| {
            let mut best = f64::INFINITY;
            for ring in cached {
                let (lo, hi) = ring.bounds;
                let dx = if at.x < lo.x {
                    lo.x - at.x
                } else if at.x > hi.x {
                    at.x - hi.x
                } else {
                    0.
                };
                let dy = if at.y < lo.y {
                    lo.y - at.y
                } else if at.y > hi.y {
                    at.y - hi.y
                } else {
                    0.
                };
                if dx * dx + dy * dy > best * best {
                    continue;
                }
                let distance = edge_distance(&ring.contour.points, at);
                if distance < best {
                    best = distance;
                }
            }
            best
        };
        let candidates: Vec<_> = grid(self.material, radius + setback)
            .chain(self.interstice_seeds())
            .filter_map(|at| {
                if !SearchRing::contains(&material, at) {
                    return None;
                }
                // Keepout rejection first: its per-entry AABB prefilter is
                // cheaper than the segment-accurate edge distance below.
                let clears_keepouts = if let Some(upper) = upper_clearance {
                    let pcb_bottom = self.keepouts.pcb_bottom();
                    self.keepouts.clear_circle_in_z_range(
                        at,
                        radius + setback,
                        z_min,
                        pcb_bottom,
                        &[KeepoutKind::KeycapEnvelope],
                    ) && self.keepouts.clear_circle_in_z_range(
                        at,
                        upper,
                        pcb_bottom,
                        z_max,
                        &[KeepoutKind::KeycapEnvelope],
                    )
                } else {
                    self.keepouts
                        .clear_circle_in_z_range(at, radius + setback, z_min, z_max, &[])
                };
                if !clears_keepouts {
                    return None;
                }
                let margin = edge_min(&material, at) - radius;
                if margin + 1e-7 < setback {
                    return None;
                }
                let rim = if let Some(rings) = &pcb_rings {
                    let pcb_edge = edge_min(rings, at);
                    let pcb_inside = SearchRing::contains(rings, at);
                    let rim =
                        margin >= self.rim_margin && !pcb_inside && pcb_edge >= radius + setback;
                    // Leave at least 0.8 mm of solid FR-4 edge web outside the closure hole.
                    const MIN_PCB_EDGE_WEB: f64 = 0.8;
                    if !rim
                        && (!pcb_inside || pcb_edge + 1e-7 < radius + setback + MIN_PCB_EDGE_WEB)
                    {
                        return None;
                    }
                    rim
                } else {
                    false
                };
                let clean_upper = match upper_clearance {
                    Some(_) => {
                        let screw_head = (hole_diameter * 0.5 + 0.9 + setback).max(radius);
                        self.keepouts
                            .clear_circle_in_z_range(at, screw_head, z_min, z_max, &[])
                    }
                    None => true,
                };
                Some(Candidate {
                    at,
                    rim,
                    clean_upper,
                    margin,
                })
            })
            .collect();
        let angle = |at: Vec2| (at.y - center.y).atan2(at.x - center.x);
        let angle_error = |a: f64, b: f64| {
            let delta = (a - b).abs() % std::f64::consts::TAU;
            delta.min(std::f64::consts::TAU - delta)
        };
        let mut desired = count;
        loop {
            let mut selected = Vec::<Mount>::new();
            for slot in 0..desired {
                let ideal = std::f64::consts::TAU * (slot as f64 + 0.5) / desired as f64;
                let spacing = 2. * radius + setback;
                let score = |candidate: &Candidate| {
                    let angular = angle_error(angle(candidate.at), ideal);
                    let bilateral = Vec2 {
                        x: 2. * center.x - candidate.at.x,
                        y: candidate.at.y,
                    };
                    let symmetry = selected
                        .iter()
                        .map(|mount| distance(mount.at, bilateral))
                        .fold(8.0_f64, f64::min);
                    let separation = selected
                        .iter()
                        .map(|mount| distance(mount.at, candidate.at))
                        .fold(25.0_f64, f64::min);
                    -4. * angular + 0.3 * candidate.margin.min(4.) - 0.08 * symmetry
                        + 0.04 * separation
                };
                let Some(best) = candidates
                    .iter()
                    .filter(|candidate| {
                        selected
                            .iter()
                            .all(|mount| distance(mount.at, candidate.at) >= spacing)
                    })
                    .max_by(|a, b| {
                        a.rim
                            .cmp(&b.rim)
                            .then_with(|| a.clean_upper.cmp(&b.clean_upper))
                            .then_with(|| score(a).total_cmp(&score(b)))
                            .then_with(|| quantized(b.at).cmp(&quantized(a.at)))
                    })
                else {
                    break;
                };
                selected.push(Mount {
                    id: format!("{prefix}{}", selected.len() + 1),
                    at: best.at,
                    kind: MountKind::Hole,
                    hole_diameter,
                    boss_diameter: Some(radius * 2.),
                    height: None,
                });
            }
            if selected.len() == desired {
                return selected;
            }
            // Rebalance all sectors after reducing the count, including the gap
            // where the original solution ran out of free positions.
            desired = selected.len();
        }
    }
}

/// Automatic tray standoffs, searched independently per physical PCB region.
///
/// Each closed outline (e.g. each Split 42 half) receives its own 3-4
/// non-collinear floor posts instead of sharing one global cap, so every half
/// is retained even when the halves resolve in a single assembly.
pub fn tray_suspension_mounts(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    keepouts: &KeepoutMap,
) -> Vec<Mount> {
    const HOLE_DIAMETER: f64 = 2.2;
    let setback = config.clearance.max(0.2);
    let nominal_diameter = HOLE_DIAMETER + 2.0 * radial_wall(config);
    // Automatic tray posts must leave enough material around the actual blind
    // seat, whose insert diameter can be larger than the screw clearance hole.
    let receiver_diameter = super::dfm::bottom_rules(config)
        .and_then(|rules| rules.boss_radial_wall)
        .map_or(nominal_diameter, |(wall, _)| {
            super::joints::bottom_receiver_diameter(config, HOLE_DIAMETER) + 2.0 * wall
        });
    let radius = nominal_diameter.max(receiver_diameter) / 2.0;
    let driver_upper = crate::mechanical::types::TRAY_PLATE_DRIVER_HOLE_MM / 2.0
        + crate::mechanical::dfm::minimum_web(config);
    let fallback_upper = HOLE_DIAMETER / 2.0 + setback;
    let mut mounts = Vec::new();
    for (region, ring) in contours.iter().filter(|ring| !ring.hole).enumerate() {
        let material = std::slice::from_ref(ring);
        let target = target_count(material).clamp(3, 4);
        let prefix = format!("{AUTO_SUSPENSION_PREFIX}{region}-");
        let preferred = MountSearch {
            material,
            pcb: None,
            keepouts,
            clearance: config.clearance,
            rim_margin: setback,
            upper_clearance: Some(driver_upper),
        }
        .mounts(HOLE_DIAMETER, radius, target, &prefix);
        if preferred.len() >= 3 {
            mounts.extend(preferred);
        } else {
            let fallback = MountSearch {
                material,
                pcb: None,
                keepouts,
                clearance: config.clearance,
                rim_margin: setback,
                upper_clearance: Some(fallback_upper),
            }
            .mounts(HOLE_DIAMETER, radius, target, &prefix);
            mounts.extend(if preferred.len() >= fallback.len() {
                preferred
            } else {
                fallback
            });
        }
    }
    mounts
}

pub fn closures(
    config: &MechanicalConfiguration,
    pcb: &[Contour],
    material: &[Contour],
    keepouts: &KeepoutMap,
    height: f64,
) -> Vec<Mount> {
    closures_with_cache(config, pcb, material, keepouts, height, None)
}

/// Ordered closure proposals for the caller's project lifetime. The bezel
/// probe (initial + expanded frame) and the final seeding pass use up to
/// three distinct contour/keepout keys per resolve, so a small LRU keeps
/// every repeated search a cache hit without changing suggested mounts.
#[derive(Default)]
pub struct ClosureProposalCache(Vec<(Box<[u64]>, Vec<Mount>)>);

/// Probe (initial + expanded) plus final seeding keys, with one spare slot
/// so an interleaved alternate search does not evict the hot set.
const CLOSURE_CACHE_ENTRIES: usize = 4;

// One MiB of key words per entry (4 MiB for the full LRU): a 625-key board
// contributes ~30k words of keepout/contour data, so the 128 KiB budget
// disabled caching exactly on the largest boards.
const MAX_KEY_WORDS: usize = 1024 * 1024 / size_of::<u64>();

fn point_words(point: Vec2) -> [u64; 2] {
    [point.x.to_bits(), point.y.to_bits()]
}

fn contour_words(contours: &[Contour]) -> impl Iterator<Item = u64> + '_ {
    std::iter::once(contours.len() as u64).chain(contours.iter().flat_map(|ring| {
        [u64::from(ring.hole), ring.points.len() as u64]
            .into_iter()
            .chain(ring.points.iter().copied().flat_map(point_words))
    }))
}

fn keepout_words(entry: &Keepout) -> impl Iterator<Item = u64> + '_ {
    // Match clears_circle: both shapes use the stored bounds, and only the
    // polygon branch reads vertices. The tag and length preserve framing.
    let (lo, hi) = entry.bounds;
    let (center, radius) = entry.circle.unwrap_or_default();
    let (shape, points): (&[_], &[_]) = if entry.circle.is_some() {
        (
            &[1, center.x.to_bits(), center.y.to_bits(), radius.to_bits()],
            &[],
        )
    } else {
        (&[0, entry.points.len() as u64], &entry.points)
    };
    let mut words = [0; 8];
    words[..2].copy_from_slice(&point_words(lo));
    words[2..4].copy_from_slice(&point_words(hi));
    words[4..4 + shape.len()].copy_from_slice(shape);
    words
        .into_iter()
        .take(4 + shape.len())
        .chain(points.iter().copied().flat_map(point_words))
}

pub fn closures_with_cache(
    config: &MechanicalConfiguration,
    pcb: &[Contour],
    material: &[Contour],
    keepouts: &KeepoutMap,
    height: f64,
    cache: Option<&mut ClosureProposalCache>,
) -> Vec<Mount> {
    let search = MountSearch {
        material,
        pcb: Some(pcb),
        keepouts,
        clearance: config.clearance,
        rim_margin: config
            .clearance
            .max(crate::mechanical::dfm::minimum_wall(config)),
        upper_clearance: None,
    };
    let count = target_count(pcb);
    let radial_wall = radial_wall(config);
    let z_range = keepouts.occupied_range();
    // Legacy configurations used M2 clearance. A declared process
    // authorizes the larger tier, with M2 as the compact fallback.
    let tiers: &[f64] = if crate::mechanical::dfm::bottom_process(config).is_some() {
        &[2.7, 2.2]
    } else {
        &[2.2]
    };
    // Closure searches use no upper clearance or ignored kinds. Z affects
    // only membership, via the same tolerant predicate as the XY scan.
    // Keepout owners/kinds never enter proposal scoring or generated IDs.
    let words = || {
        [
            search.clearance.to_bits(),
            search.rim_margin.to_bits(),
            radial_wall.to_bits(),
            height.to_bits(),
            count as u64,
            tiers.len() as u64,
        ]
        .into_iter()
        .chain(contour_words(pcb))
        .chain(contour_words(material))
        .chain(
            keepouts
                .entries()
                .iter()
                .filter(|entry| entry.intersects_z_range(z_range.0, z_range.1))
                .flat_map(keepout_words),
        )
    };
    let store = if let Some(cache) = cache {
        if let Some(hit) = cache
            .0
            .iter()
            .position(|(key, _)| words().eq(key.iter().copied()))
        {
            // Move the hit to the back (most recently used) and return it.
            let entry = cache.0.remove(hit);
            let proposal = entry.1.clone();
            cache.0.push(entry);
            return proposal;
        }
        let len = words().take(MAX_KEY_WORDS + 1).count();
        if len > MAX_KEY_WORDS {
            // Oversized data bypasses allocation and evicts retained proposals.
            cache.0.clear();
            None
        } else {
            Some((cache, len))
        }
    } else {
        None
    };
    let mut best = Vec::new();
    for &hole in tiers {
        let radius = hole / 2. + radial_wall;
        let proposal =
            search.search_mounts(hole, radius, count, MOUNT_PROPOSAL_PREFIX, z_range, None);
        if proposal.len() > best.len() {
            best = proposal;
        }
        if best.len() == count {
            break;
        }
    }
    for mount in &mut best {
        mount.kind = MountKind::Boss;
        mount.height = Some(height);
    }
    if let Some((cache, len)) = store {
        let mut key = Vec::with_capacity(len);
        key.extend(words());
        cache.0.push((key.into_boxed_slice(), best.clone()));
        while cache.0.len() > CLOSURE_CACHE_ENTRIES {
            cache.0.remove(0);
        }
    }
    best
}

pub fn propose_mounts(config: &MechanicalConfiguration, contours: &[Contour]) -> Vec<Mount> {
    MountSearch {
        material: contours,
        pcb: None,
        keepouts: &super::keepouts::KeepoutMap::from_configuration(config),
        clearance: config.clearance,
        rim_margin: config.clearance.max(0.2),
        upper_clearance: None,
    }
    .mounts(3., 3., target_count(contours), MOUNT_PROPOSAL_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry2d::inside_outline;
    use crate::test_support::rectangle;

    #[test]
    fn closure_proposals_match_full_search_across_key_changes() {
        let base = crate::test_support::rigid_configuration("board");
        let pcb = vec![rectangle(0., 0., 45., 32.), rectangle(60., 0., 100., 35.)];
        let material = vec![rectangle(-5., -5., 105., 40.)];
        let (_, top) = KeepoutMap::from_configuration(&base).occupied_range();
        let mut cache = ClosureProposalCache::default();
        let mut previous_key = None;
        for (index, (lower_z, moved, stock, reorder, clearance, height)) in [
            (top - 0.5e-6, false, false, false, 0.3, 6.),
            (top - 0.9e-6, false, false, false, 0.3, 6.),
            (top - 1.1e-6, false, false, false, 0.3, 6.),
            (top - 2.0e-6, false, false, false, 0.3, 6.),
            (top - 2.0e-6, true, false, false, 0.3, 6.),
            (top - 2.0e-6, true, true, false, 0.3, 6.),
            (top - 2.0e-6, true, true, true, 0.3, 6.),
            (top - 2.0e-6, true, true, true, 0.5, 6.),
            (top - 2.0e-6, true, true, true, 0.5, 7.),
            (top - 2.0e-6, true, true, true, 0.5, 7.),
            (top - 0.5e-6, false, false, false, 0.3, 6.),
        ]
        .into_iter()
        .enumerate()
        {
            let mut config = base.clone();
            config.clearance = clearance;
            if index == 9 {
                config.part_processes = Some(vec![MechanicalPartProcess {
                    part_id: "bottom".into(),
                    method: PlateMethod::Printed,
                    material: "PLA".into(),
                    thickness: Some(3.),
                    constraints_version: String::new(),
                    profile: Some(ManufacturingProcessProfile::Jlc3dpFdm),
                }]);
            }
            let mut pcb = pcb.clone();
            let mut material = material.clone();
            if reorder {
                pcb.reverse();
            }
            if stock {
                material[0].points[0].x -= 0.5;
            }
            let mut map = KeepoutMap::from_configuration(&config);
            let edge = if moved { 30. } else { 50. };
            map.add_with_z(
                "coverage",
                KeepoutKind::PortAccessCorridor,
                rectangle(-20., -20., edge, 50.).points,
                (lower_z, top),
            );
            let expected = closures(&config, &pcb, &material, &map, height);
            assert!(!expected.is_empty());
            let actual =
                closures_with_cache(&config, &pcb, &material, &map, height, Some(&mut cache));
            assert_eq!(actual, expected, "ordered proposal at step {index}");
            let key = &cache.0.last().unwrap().0;
            assert_eq!(
                previous_key.as_ref() == Some(key),
                matches!(index, 1 | 3),
                "key at step {index}"
            );
            previous_key = Some(key.clone());
        }

        // Oversized data bypasses allocation and evicts the retained proposal.
        let oversize = Contour {
            hole: true,
            points: vec![Vec2::default(); MAX_KEY_WORDS],
        };
        let map = KeepoutMap::from_configuration(&base);
        assert_eq!(
            closures_with_cache(
                &base,
                std::slice::from_ref(&oversize),
                &[],
                &map,
                6.,
                Some(&mut cache)
            ),
            closures(&base, &[oversize], &[], &map, 6.),
        );
        assert!(cache.0.is_empty());
        assert_eq!(
            closures_with_cache(&base, &pcb, &material, &map, 6., Some(&mut cache)),
            closures(&base, &pcb, &material, &map, 6.),
        );
        assert!(!cache.0.is_empty());
    }

    #[test]
    fn mount_search_preserves_outline_membership_at_ring_bounds() {
        let mut hole = rectangle(2., 3., 6., 8.);
        hole.hole = true;
        let mut touching_hole = rectangle(6., 5., 9., 8.);
        touching_hole.hole = true;
        let contours = [
            rectangle(0., 0., 12., 12.),
            rectangle(20., 2., 32., 10.),
            hole,
            touching_hole,
        ];
        let rings = SearchRing::collect(&contours);
        for x in [-1., 0., 2., 4., 6., 9., 12., 16., 20., 24., 32.] {
            for bound in [0_f64, 2., 3., 5., 8., 10., 12.] {
                for y in [bound.next_down(), bound, bound.next_up()] {
                    let at = Vec2 { x, y };
                    assert_eq!(
                        SearchRing::contains(&rings, at),
                        inside_outline(at, &contours),
                        "{at:?}",
                    );
                }
            }
        }
    }

    #[test]
    fn closure_proposal_cache_retains_four_interleaved_lru_entries() {
        let base = crate::test_support::rigid_configuration("board");
        let pcb = [rectangle(0., 0., 60., 40.)];
        let material = [rectangle(-4., -4., 64., 44.)];
        let map = KeepoutMap::from_configuration(&base);
        let mut cache = ClosureProposalCache::default();

        // Insert 4 distinct heights (A, B, C, D) and verify interleaving hits A without eviction.
        for height in [4.0, 5.0, 6.0, 7.0] {
            let expected = closures(&base, &pcb, &material, &map, height);
            let actual =
                closures_with_cache(&base, &pcb, &material, &map, height, Some(&mut cache));
            assert_eq!(actual, expected);
        }
        assert_eq!(cache.0.len(), 4);
        let key_a = cache.0[0].0.clone();
        let key_b = cache.0[1].0.clone();

        // Touching A promotes it to MRU; inserting E evicts LRU (B), keeping A.
        let _ = closures_with_cache(&base, &pcb, &material, &map, 4.0, Some(&mut cache));
        assert_eq!(cache.0.last().unwrap().0, key_a);
        let _ = closures_with_cache(&base, &pcb, &material, &map, 8.0, Some(&mut cache));
        assert_eq!(cache.0.len(), 4);
        assert!(cache.0.iter().any(|(k, _)| *k == key_a));
        assert!(!cache.0.iter().any(|(k, _)| *k == key_b));
    }

    #[test]
    fn interstice_seeds_match_bruteforce_nested_loop_order() {
        let base = crate::test_support::rigid_configuration("board");
        let mut map = KeepoutMap::from_configuration(&base);
        let coords = [
            (-24.0, -24.0),
            (-4.95, -24.0),
            (14.1, -24.0),
            (-24.0, -4.95),
            (-4.95, -4.95),
            (14.1, -4.95),
            (38.1, 19.05),
            (100.0, 100.0),
        ];
        let mut centers = Vec::new();
        for (idx, (cx, cy)) in coords.into_iter().enumerate() {
            let pts = rectangle(cx - 7.0, cy - 7.0, cx + 7.0, cy + 7.0).points;
            let (min, max) = crate::geometry2d::points_bounds(&pts);
            centers.push(Vec2 {
                x: (min.x + max.x) * 0.5,
                y: (min.y + max.y) * 0.5,
            });
            map.add_with_z(
                &format!("sw-{idx}"),
                KeepoutKind::SwitchHousing,
                pts,
                (0.0, 5.0),
            );
        }
        let search = MountSearch {
            material: &[],
            pcb: None,
            keepouts: &map,
            clearance: 1.0,
            rim_margin: 1.0,
            upper_clearance: Some(1.5),
        };
        let actual = search.interstice_seeds();

        let mut expected = Vec::new();
        for (i, a) in centers.iter().enumerate() {
            for b in centers.iter().skip(i + 1) {
                let dx = (b.x - a.x).abs();
                let dy = (b.y - a.y).abs();
                if (15.0..=24.0).contains(&dx) && (15.0..=24.0).contains(&dy) {
                    let mid = Vec2 {
                        x: (a.x + b.x) * 0.5,
                        y: (a.y + b.y) * 0.5,
                    };
                    for sy in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                        for sx in [-0.5, 0.0, 0.5] {
                            expected.push(Vec2 {
                                x: mid.x + sx,
                                y: mid.y + sy,
                            });
                        }
                    }
                }
            }
        }
        assert!(!expected.is_empty());
        assert_eq!(actual, expected);
    }

    #[test]
    fn battery_placement_skips_unknown_keepouts_and_respects_max_height_mm() {
        let board = [rectangle(0.0, 0.0, 120.0, 60.0)];
        let mut config = crate::test_support::rigid_configuration("board");

        // Left half of the board has an Unknown keepout below a Stackable switch:
        // even though lowering under the switch clears the Z span, Unknown must
        // exclude the left half so placement lands on the clear right half.
        let mut map = KeepoutMap::from_configuration(&config);
        map.add_with_purpose(
            "sw-left",
            KeepoutKind::HotswapSocket,
            ObstaclePurpose::Stackable,
            rectangle(5.0, 5.0, 55.0, 55.0).points,
            (-3.6, -1.6),
        );
        map.add_with_purpose(
            "unk-left",
            KeepoutKind::ComponentBody,
            ObstaclePurpose::Unknown(UnknownObstacleReason::AmbiguousPurpose),
            rectangle(5.0, 5.0, 55.0, 55.0).points,
            (-3.2, -1.6),
        );
        let placed = battery(&config, &board, None, &map).expect("places on clear right half");
        assert!(
            placed.at.x > 55.0,
            "must skip Unknown keepout on left half, got {:?}",
            placed.at
        );

        // With max_height_mm = 15.0 (rigid top=5.0, pcb_bottom=-1.6, bottom_thickness=3.0 =>
        // 5.0 - (-1.6 - 6.0 - 3.0) = 15.6 mm for 6 mm cell; 14.6 mm for 5 mm cell),
        // automatic placement picks the 25x15x5 reference cell instead of 30x20x6.
        let clean_map = KeepoutMap::from_configuration(&config);
        config.exterior_profile.max_height_mm = Some(15.0);
        let fitted_5mm = battery(&config, &board, None, &clean_map)
            .expect("falls back to 5 mm reference cell within max_height_mm");
        assert_eq!(
            fitted_5mm.size,
            Vec3 {
                x: 25.0,
                y: 15.0,
                z: 5.0
            }
        );

        // Tighter than even the 5 mm cell (needs 14.6 mm) returns None.
        config.exterior_profile.max_height_mm = Some(14.0);
        assert!(battery(&config, &board, None, &clean_map).is_none());

        // Shallow Protected control below a neighboring Stackable switch must still block
        // lowered placements on the left half, keeping auto-placement on the clear right half.
        config.exterior_profile.max_height_mm = None;
        let mut protected_map = KeepoutMap::from_configuration(&config);
        protected_map.add_with_purpose(
            "sw-left",
            KeepoutKind::HotswapSocket,
            ObstaclePurpose::Stackable,
            rectangle(5.0, 5.0, 55.0, 55.0).points,
            (-3.6, -1.6),
        );
        protected_map.add_with_purpose(
            "enc-left",
            KeepoutKind::ComponentBody,
            ObstaclePurpose::Protected,
            rectangle(5.0, 5.0, 55.0, 55.0).points,
            (-2.0, -1.6),
        );
        let placed_clear =
            battery(&config, &board, None, &protected_map).expect("avoids protected underside");
        assert!(
            placed_clear.at.x > 55.0,
            "lowering under SW9 must never bypass shallow Protected control on left: {:?}",
            placed_clear.at
        );
    }
}
