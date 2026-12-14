//! Deterministic placement in the material left after reserving fixed interfaces.

use super::battery_fit::{
    BatteryFitContext, BatteryFitResult, HEIGHT_TOLERANCE_MM, solve_battery_fit,
};
use super::battery_search::{
    BatteryReferencePose, BatterySearchOptions, RankedBatteryCandidate, cmp_ranked_candidate,
    search_best_battery_placement,
};
use super::keepouts::{Keepout, KeepoutKind, KeepoutMap, edge_distance};
use super::part_geometry::{battery_edge_exits, resized_battery_exit};
use crate::geometry2d::{contour_bounds, distance, points_bounds, ring_edge_lengths};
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

pub(super) fn battery_candidate_positions(
    contours: &[Contour],
    base: Option<&[Contour]>,
    controllers: &[Vec2],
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
        let ring_controller = controllers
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

pub(super) fn local_refinement_positions(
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
    /// Whether solid flat-bottomed cases carve a local interior pocket downward
    /// into spare bottom floor thickness.
    pub recess_in_floor: bool,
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
                recess_in_floor: false,
            };
            battery_fit_with_height_inputs(config, contours, base, map, &fit, height_inputs)
        })
}

struct PreparedFitInputs {
    nominal_floor_z: f64,
    occupied_floor_z: f64,
    min_pocket_floor_mm: f64,
    outer_contours: Vec<Contour>,
    closures: Vec<Mount>,
    gasket_mode: bool,
    occupied_bands: Vec<(f64, f64)>,
}

impl PreparedFitInputs {
    fn from_inputs(
        config: &MechanicalConfiguration,
        contours: &[Contour],
        map: &KeepoutMap,
        canonical: Option<BatterySearchHeightInputs<'_>>,
    ) -> Self {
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
        Self {
            nominal_floor_z,
            occupied_floor_z,
            min_pocket_floor_mm,
            outer_contours,
            closures,
            gasket_mode,
            occupied_bands,
        }
    }
}

fn select_preferred_or_all_candidate(
    pref_best: Option<RankedBatteryCandidate>,
    all_best: Option<RankedBatteryCandidate>,
    pref_angle_deg: f64,
) -> Option<RankedBatteryCandidate> {
    match (pref_best, all_best) {
        (Some(pref_cand), Some(all_cand)) => {
            if cmp_ranked_candidate(&pref_cand, &all_cand, Some(pref_angle_deg)).is_le() {
                Some(pref_cand)
            } else {
                Some(all_cand)
            }
        }
        (Some(pref_cand), None) => Some(pref_cand),
        (None, Some(all_cand)) => Some(all_cand),
        (None, None) => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn in_place_refit_candidate(
    ctx: &BatteryFitContext<'_>,
    map: &KeepoutMap,
    existing: Option<&MechanicalBattery>,
    near: Vec2,
    angle_deg: f64,
    size: Vec3,
    cable_width: Option<f64>,
    recess_in_wedge: bool,
    follow_underside: bool,
    recess_in_floor: bool,
) -> Option<(MechanicalBattery, BatteryFitResult)> {
    let mut exits = Vec::with_capacity(5);
    if let Some(prev) = existing {
        let mut at_near = prev.clone();
        at_near.at = near;
        at_near.cable_exit = Vec2 {
            x: near.x + (prev.cable_exit.x - prev.at.x),
            y: near.y + (prev.cable_exit.y - prev.at.y),
        };
        at_near.angle_deg = angle_deg;
        exits.push(resized_battery_exit(&at_near, size));
    }
    exits.extend(battery_edge_exits(
        near,
        Vec2 {
            x: size.x,
            y: size.y,
        },
        angle_deg,
        2.0,
    ));
    for cable_exit in exits {
        let cand = MechanicalBattery {
            at: near,
            cable_exit,
            size,
            cable_width,
            angle_deg,
            recess_in_wedge,
            follow_underside,
            recess_in_floor,
            preset: None,
            placement: BatteryPlacement::Manual,
        };
        let fit_res = solve_battery_fit(ctx, Some(&cand), map);
        if fit_res.findings.is_empty() && fit_res.enclosure_height_mm.is_finite() {
            return Some((cand, fit_res));
        }
    }
    None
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
/// `max_height_mm` caps and thinner recessed spots below stackable components.
pub fn battery_fit_with_height_inputs(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    base: Option<&[Contour]>,
    map: &KeepoutMap,
    fit: &BatteryFit,
    height_inputs: Option<BatterySearchHeightInputs<'_>>,
) -> Option<MechanicalBattery> {
    let prepared = PreparedFitInputs::from_inputs(config, contours, map, height_inputs);
    let ctx = BatteryFitContext {
        config,
        nominal_floor_z: prepared.nominal_floor_z,
        occupied_floor_z: prepared.occupied_floor_z,
        min_pocket_floor_mm: prepared.min_pocket_floor_mm,
        board_contours: contours,
        base_board_contours: base,
        frame_bounds: None,
        outer_contours: &prepared.outer_contours,
        mounts: &config.mounts,
        closure_mounts: &prepared.closures,
        gasket_mode: prepared.gasket_mode,
        occupied_bands: &prepared.occupied_bands,
    };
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
    let recess_in_floor = fit.recess_in_floor
        || config
            .battery
            .as_ref()
            .is_some_and(|battery| battery.recess_in_floor);
    let reference_pose = fit.near.map(|at| {
        let angle_deg = fit.preferred_angle_deg.unwrap_or(0.0);
        let cable_exit = config
            .battery
            .as_ref()
            .map(|b| Vec2 {
                x: at.x + (b.cable_exit.x - b.at.x),
                y: at.y + (b.cable_exit.y - b.at.y),
            })
            .unwrap_or(at);
        BatteryReferencePose {
            at,
            angle_deg,
            cable_exit,
        }
    });
    let search_margin_mm = config.clearance.max(0.5);
    let mut options = BatterySearchOptions {
        size: fit.size,
        cable_width: fit.cable_width,
        reference_pose,
        allowed_angles_deg: None,
        locked_local_exit: None,
        recess_in_wedge,
        follow_underside,
        recess_in_floor,
        search_margin_mm,
        preset: None,
        allow_dimension_swap: true,
    };
    // Refits with an explicit user pose + yaw keep that location and yaw when
    // valid at the minimum achievable enclosure height; when relocated, both
    // preferred-yaw and unrestricted candidates compete via `cmp_ranked_candidate`
    // while preserving a sole feasible preferred-angle result.
    if let Some(near) = fit.near
        && let Some(pref) = fit.preferred_angle_deg.filter(|a| a.is_finite())
    {
        let normalized_pref = normalize_battery_angle_deg(pref);
        let in_place = in_place_refit_candidate(
            &ctx,
            map,
            config.battery.as_ref(),
            near,
            normalized_pref,
            fit.size,
            fit.cable_width,
            recess_in_wedge,
            follow_underside,
            recess_in_floor,
        );
        options.allowed_angles_deg = Some(vec![normalized_pref]);
        let pref_outcome =
            search_best_battery_placement(&ctx, map, &options, map.controllers(), None);
        options.allowed_angles_deg = None;
        let all_outcome =
            search_best_battery_placement(&ctx, map, &options, map.controllers(), None);
        let searched = select_preferred_or_all_candidate(pref_outcome.best, all_outcome.best, pref);
        return match (in_place, searched) {
            (Some((in_place_bat, in_place_fit)), Some(searched_cand))
                if in_place_fit.enclosure_height_mm
                    <= searched_cand.fit.enclosure_height_mm + HEIGHT_TOLERANCE_MM =>
            {
                Some(in_place_bat)
            }
            (Some((in_place_bat, _)), None) => Some(in_place_bat),
            (_, searched_cand) => searched_cand.map(|cand| cand.battery),
        };
    }
    search_best_battery_placement(&ctx, map, &options, map.controllers(), None)
        .best
        .map(|cand| cand.battery)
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

pub(super) fn quantized(at: Vec2) -> (i64, i64) {
    ((at.x * 1000.).round() as i64, (at.y * 1000.).round() as i64)
}

struct Candidate {
    at: Vec2,
    rim: bool,
    clean_upper: bool,
    margin: f64,
}

pub(super) struct SearchRing<'a> {
    bounds: (Vec2, Vec2),
    contour: &'a Contour,
}

impl<'a> SearchRing<'a> {
    pub(super) fn collect(contours: &'a [Contour]) -> Vec<Self> {
        contours
            .iter()
            .map(|contour| Self {
                bounds: points_bounds(&contour.points),
                contour,
            })
            .collect()
    }

    pub(super) fn contains(rings: &[Self], at: Vec2) -> bool {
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

/// Recover the structural planning basis from exterior shroud dimensions by
/// insetting each exterior outer ring by `radial_clearance_mm +
/// skirt_thickness_mm`, so mount/land/battery planning excludes the sliding
/// gap and skirt wall (Wave 2 lane D; enabler for the Wave 3
/// `LivePlacementContext` structural/exterior split).
///
/// Cutouts that stay strictly inside the inset basis survive; cutouts breaking
/// out (intentional open USB notches, windows) are exterior features and drop.
/// Errors when an outer vanishes or splits, which would change region identity.
pub fn structural_contours_from_exterior(
    exterior: &[Contour],
    radial_clearance_mm: f64,
    skirt_thickness_mm: f64,
) -> Result<Vec<Contour>, String> {
    if !radial_clearance_mm.is_finite()
        || !skirt_thickness_mm.is_finite()
        || radial_clearance_mm < 0.0
        || skirt_thickness_mm < 0.0
    {
        return Err(
            "The shroud inset needs finite nonnegative radial clearance and skirt thickness."
                .into(),
        );
    }
    let inset = radial_clearance_mm + skirt_thickness_mm;
    if inset == 0.0 {
        return Ok(exterior.to_vec());
    }
    let mut structural = Vec::new();
    for ring in exterior.iter().filter(|ring| !ring.hole) {
        let shrunk = crate::case::offset_polygon(&ring.points, -inset, "structural-contours")?
            .into_iter()
            .filter(|points| points.len() >= 3)
            .map(|points| Contour {
                hole: false,
                points,
            })
            .collect::<Vec<_>>();
        if shrunk.len() != 1 {
            return Err(format!(
                "The shroud inset (radial clearance {radial_clearance_mm:.2} mm + skirt {skirt_thickness_mm:.2} mm) removes or splits an exterior region; the structural planning basis keeps region identity."
            ));
        }
        structural.extend(shrunk);
    }
    if structural.is_empty() {
        return Err("The shroud inset needs at least one exterior region.".into());
    }
    for hole in exterior.iter().filter(|ring| ring.hole) {
        if crate::geometry2d::polygon_within_contours(&hole.points, &structural) {
            structural.push(hole.clone());
        }
    }
    Ok(structural)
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

    #[test]
    fn preferred_angle_refit_preserves_sole_fit_and_ranks_equal_height_candidates() {
        let board = [rectangle(0.0, 0.0, 140.0, 80.0)];
        let mut config = crate::test_support::rigid_configuration("board");
        config.clearance = 0.5;
        let mut map = KeepoutMap::from_configuration(&config);
        // Near (35, 40) at 45 deg sits cleanly inside a rotated clear pocket, whereas 0/90 deg
        // fits at (35, 40) are blocked by vertical/horizontal pins so 0/90 must displace or swap.
        // Putting symmetric square battery (size.x == size.y) ensures dimension swap cannot alter 0/90,
        // forcing equal-height alternate yaw (45 deg) to win on lower displacement / higher clearance!
        map.add_with_purpose(
            "pin-n",
            KeepoutKind::ComponentBody,
            ObstaclePurpose::Protected,
            rectangle(31.0, 52.0, 39.0, 56.0).points,
            (-8.0, -1.6),
        );
        map.add_with_purpose(
            "pin-s",
            KeepoutKind::ComponentBody,
            ObstaclePurpose::Protected,
            rectangle(31.0, 24.0, 39.0, 28.0).points,
            (-8.0, -1.6),
        );
        let fit = BatteryFit {
            size: Vec3 {
                x: 24.0,
                y: 24.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            near: Some(Vec2 { x: 35.0, y: 40.0 }),
            preferred_angle_deg: Some(0.0),
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
        };
        let chosen = battery_fit(&config, &board, None, &map, &fit).expect("finds clear placement");
        // Both candidates achieve flat rigid enclosure height, so higher-clearance right-half (0 or 90)
        // or 45-deg placement with strictly better clearance/displacement must rank via cmp_ranked_candidate.
        assert!(
            chosen.at.x > 50.0 || (chosen.angle_deg - 45.0).abs() < 1e-6,
            "equal-height refit must not force blocked preferred pose/angle without ranking: {chosen:?}"
        );

        // Verify direct selector helper preserves (Some(pref), None) and respects cmp_ranked_candidate ties.
        let fit_result = super::super::battery_fit::solve_battery_fit(
            &BatteryFitContext {
                config: &config,
                nominal_floor_z: -2.0,
                occupied_floor_z: -1.6,
                min_pocket_floor_mm: 1.0,
                board_contours: &board,
                base_board_contours: None,
                frame_bounds: None,
                outer_contours: &board,
                mounts: &[],
                closure_mounts: &[],
                gasket_mode: false,
                occupied_bands: &[],
            },
            Some(&chosen),
            &map,
        );
        let pref_cand = RankedBatteryCandidate {
            battery: MechanicalBattery {
                at: Vec2 { x: 90.0, y: 40.0 },
                cable_exit: Vec2 { x: 104.0, y: 40.0 },
                size: fit.size,
                cable_width: fit.cable_width,
                angle_deg: 25.0,
                recess_in_wedge: false,
                follow_underside: false,
                recess_in_floor: false,
                preset: None,
                placement: BatteryPlacement::Manual,
            },
            fit: fit_result.clone(),
            known_cable_route_mm: None,
            in_controller_island: false,
            min_clearance_mm: 2.0,
            displacement_mm: 15.0,
        };
        let better_clear_alt = RankedBatteryCandidate {
            battery: MechanicalBattery {
                at: Vec2 { x: 50.0, y: 40.0 },
                cable_exit: Vec2 { x: 64.0, y: 40.0 },
                size: fit.size,
                cable_width: fit.cable_width,
                angle_deg: 0.0,
                recess_in_wedge: false,
                follow_underside: false,
                recess_in_floor: false,
                preset: None,
                placement: BatteryPlacement::Manual,
            },
            fit: fit_result,
            known_cable_route_mm: None,
            in_controller_island: false,
            min_clearance_mm: 8.0,
            displacement_mm: 5.0,
        };
        // (Some(pref), None) must preserve pref rather than returning None.
        assert_eq!(
            select_preferred_or_all_candidate(Some(pref_cand.clone()), None, 25.0)
                .map(|c| c.battery),
            Some(pref_cand.battery.clone())
        );
        // Equal-height alt with better clearance/displacement beats pref via cmp_ranked_candidate.
        assert_eq!(
            select_preferred_or_all_candidate(
                Some(pref_cand.clone()),
                Some(better_clear_alt.clone()),
                25.0,
            )
            .map(|c| c.battery),
            Some(better_clear_alt.battery)
        );
        // Unobstructed in-place refit at explicit yaw (30 deg) keeps both location and yaw.
        let clean_map = KeepoutMap::from_configuration(&config);
        let in_place_fit = BatteryFit {
            size: fit.size,
            cable_width: fit.cable_width,
            near: Some(Vec2 { x: 60.0, y: 40.0 }),
            preferred_angle_deg: Some(30.0),
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
        };
        let kept = battery_fit(&config, &board, None, &clean_map, &in_place_fit)
            .expect("in-place refit succeeds");
        assert_eq!(kept.at, Vec2 { x: 60.0, y: 40.0 });
        assert_eq!(kept.angle_deg, 30.0);
    }

    #[test]
    fn structural_contours_from_exterior_exclude_the_shroud_gap() {
        let exterior = vec![rectangle(0., 0., 100., 60.)];
        let structural = structural_contours_from_exterior(&exterior, 0.5, 2.0).unwrap();
        assert_eq!(structural.len(), 1);
        let (min, max) = points_bounds(&structural[0].points);
        for (actual, expected) in [(min.x, 2.5), (min.y, 2.5), (max.x, 97.5), (max.y, 57.5)] {
            assert!(
                (actual - expected).abs() < 1e-6,
                "expected {expected}, got {actual}"
            );
        }
        // Cutouts strictly inside survive; cutouts breaking out are exterior
        // features (open USB notches, windows) and drop.
        let mut inside = rectangle(40., 20., 60., 40.);
        inside.hole = true;
        let mut breakout = rectangle(90., 20., 99., 40.);
        breakout.hole = true;
        let exterior = vec![rectangle(0., 0., 100., 60.), inside, breakout];
        let structural = structural_contours_from_exterior(&exterior, 0.5, 2.0).unwrap();
        assert_eq!(structural.len(), 2);
        assert!(structural[1].hole);
        // Zero inset is the identity; vanishing regions and bad inputs fail.
        assert_eq!(
            structural_contours_from_exterior(&exterior, 0.0, 0.0).unwrap(),
            exterior
        );
        assert!(structural_contours_from_exterior(&[rectangle(0., 0., 4., 4.)], 0.5, 2.0).is_err());
        assert!(structural_contours_from_exterior(&exterior, -0.5, 2.0).is_err());
        assert!(structural_contours_from_exterior(&[], 0.5, 2.0).is_err());
        // Multi-region exteriors keep every region.
        let exterior = vec![rectangle(0., 0., 45., 32.), rectangle(60., 0., 100., 35.)];
        let structural = structural_contours_from_exterior(&exterior, 0.5, 2.0).unwrap();
        assert_eq!(structural.len(), 2);
        assert!(structural.iter().all(|ring| !ring.hole));
    }
}
