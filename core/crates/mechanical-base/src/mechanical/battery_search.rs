//! Unified, deterministic battery candidate ranking shared by automatic
//! placement (`placement::battery_fit`) and explicit interactive search
//! (`PlacementEvaluator::find_best_battery_placement`).

use super::battery_fit::{
    BatteryFitContext, BatteryFitResult, BatteryObstacleQuery, HEIGHT_TOLERANCE_MM,
    flat_floor_pocket_gain_mm, solve_battery_fit, supports_flat_floor_pocket,
};
use super::part_geometry::{
    battery_edge_exits, battery_local_frame, effective_battery_envelope, effective_battery_keepout,
    mount_hits_battery_access,
};
use super::part_mount::{ResolvedPartMount, UnderMcuCorridor};
use super::placement::{
    BatteryFit, SearchRing, battery_candidate_positions, candidate_battery_angles,
    local_refinement_positions, quantized,
};
use super::tilt::SlopedUnderside;
use crate::geometry2d::{
    contour_bounds, distance, point_ring_distance, points_bounds, polygon_within_contours,
    ring_distance,
};
use crate::model::*;
use boardstudio_contracts::polygon_contains;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatteryReferencePose {
    pub at: Vec2,
    pub angle_deg: f64,
    pub cable_exit: Vec2,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BatterySearchOptions {
    pub size: Vec3,
    pub cable_width: Option<f64>,
    pub reference_pose: Option<BatteryReferencePose>,
    pub allowed_angles_deg: Option<Vec<f64>>,
    pub locked_local_exit: Option<Vec2>,
    pub recess_in_wedge: bool,
    pub follow_underside: bool,
    pub recess_in_floor: bool,
    pub search_margin_mm: f64,
    pub preset: Option<String>,
    pub allow_dimension_swap: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RankedBatteryCandidate {
    pub battery: MechanicalBattery,
    pub fit: BatteryFitResult,
    pub known_cable_route_mm: Option<f64>,
    pub in_controller_island: bool,
    pub min_clearance_mm: f64,
    pub displacement_mm: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatterySearchStats {
    pub coarse_positions_tested: usize,
    pub refined_positions_tested: usize,
    pub exact_solves: usize,
    pub feasible_candidates: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BatterySearchOutcome {
    pub best: Option<RankedBatteryCandidate>,
    pub finalists: Vec<RankedBatteryCandidate>,
    pub stats: BatterySearchStats,
}

/// Optional oracle supplying a verified routed cable length for one candidate pose.
pub type KnownCableRouteOracle<'a> = &'a dyn Fn(&MechanicalBattery) -> Option<f64>;

#[derive(Clone)]
struct CoarseEntry {
    battery: MechanicalBattery,
    floor_score: f64,
    in_controller_island: bool,
    clearance_hint: f64,
    displacement: f64,
    angle_slot: usize,
    is_flush: bool,
}

pub type CandidateKey = ((i64, i64), i64, (i64, i64), (i64, i64));

/// Returns the deterministic deduplication/exclusion key for a candidate battery pose.
pub fn battery_candidate_key(battery: &MechanicalBattery) -> CandidateKey {
    (
        quantized(battery.at),
        quant_f(normalize_battery_angle_deg(battery.angle_deg)),
        quantized(battery.cable_exit),
        (quant_f(battery.size.x), quant_f(battery.size.y)),
    )
}

fn quant_f(v: f64) -> i64 {
    if v.is_finite() {
        (v * 1000.0).round() as i64
    } else if v.is_sign_negative() {
        i64::MIN
    } else {
        i64::MAX
    }
}

fn quant_height(v: f64) -> i64 {
    if v.is_finite() {
        (v / HEIGHT_TOLERANCE_MM).round() as i64
    } else if v.is_sign_negative() {
        i64::MIN
    } else {
        i64::MAX
    }
}

fn quant_metric(v: f64) -> i64 {
    if v.is_finite() {
        (v * 100_000.0).round() as i64
    } else if v.is_sign_negative() {
        i64::MIN
    } else {
        i64::MAX
    }
}

fn quant_tenth(v: f64) -> i64 {
    if v.is_finite() {
        (v * 10.0).round() as i64
    } else if v.is_sign_negative() {
        i64::MIN
    } else {
        i64::MAX
    }
}

fn candidate_key(battery: &MechanicalBattery) -> CandidateKey {
    battery_candidate_key(battery)
}

fn deterministic_excluded_centers(excluded: &HashSet<CandidateKey>) -> Vec<Vec2> {
    let mut raw: Vec<(i64, i64)> = excluded.iter().map(|&(xy, _, _, _)| xy).collect();
    raw.sort_unstable();
    raw.dedup();
    let mut excluded_centers: Vec<Vec2> = Vec::with_capacity(raw.len());
    for (kx, ky) in raw {
        let pt = Vec2 {
            x: (kx as f64) / 1000.0,
            y: (ky as f64) / 1000.0,
        };
        if excluded_centers
            .iter()
            .all(|&c| distance(c, pt) >= 4.0 - 1e-6)
        {
            excluded_centers.push(pt);
        }
    }
    excluded_centers
}

fn push_unique_angle(angles: &mut Vec<f64>, candidate: f64) {
    if !candidate.is_finite() {
        return;
    }
    let normalized = normalize_battery_angle_deg(candidate);
    let already_present = angles.iter().any(|&existing| {
        let diff = (existing - normalized).abs().rem_euclid(360.0);
        diff.min(360.0 - diff) <= 1.0
    });
    if !already_present {
        angles.push(normalized);
    }
}

fn resolve_candidate_angles(
    ctx: &BatteryFitContext<'_>,
    options: &BatterySearchOptions,
) -> Vec<f64> {
    if let Some(explicit) = &options.allowed_angles_deg {
        let mut angles = Vec::new();
        for &a in explicit {
            push_unique_angle(&mut angles, a);
        }
        return angles;
    }
    let fit = BatteryFit {
        size: options.size,
        cable_width: options.cable_width,
        near: options.reference_pose.map(|r| r.at),
        preferred_angle_deg: options.reference_pose.map(|r| r.angle_deg),
        recess_in_wedge: options.recess_in_wedge,
        follow_underside: options.follow_underside,
        recess_in_floor: options.recess_in_floor,
    };
    let base = candidate_battery_angles(ctx.board_contours, &fit);
    if options.allow_dimension_swap {
        return base.into_iter().map(normalize_battery_angle_deg).collect();
    }
    let mut expanded = Vec::new();
    if let Some(ref_pose) = options.reference_pose {
        push_unique_angle(&mut expanded, ref_pose.angle_deg);
        push_unique_angle(&mut expanded, ref_pose.angle_deg + 90.0);
        if options.locked_local_exit.is_some() {
            push_unique_angle(&mut expanded, ref_pose.angle_deg + 180.0);
            push_unique_angle(&mut expanded, ref_pose.angle_deg - 90.0);
        }
    }
    for angle in base {
        push_unique_angle(&mut expanded, angle);
        push_unique_angle(&mut expanded, angle + 90.0);
        if options.locked_local_exit.is_some() {
            push_unique_angle(&mut expanded, angle + 180.0);
            push_unique_angle(&mut expanded, angle - 90.0);
        }
    }
    expanded
}

fn candidate_exits(
    at: Vec2,
    size_xy: Vec2,
    angle_deg: f64,
    options: &BatterySearchOptions,
) -> Vec<Vec2> {
    if let Some(local) = options.locked_local_exit {
        let (x_axis, y_axis) = battery_local_frame(angle_deg);
        return vec![Vec2 {
            x: at.x + x_axis.x * local.x + y_axis.x * local.y,
            y: at.y + x_axis.y * local.x + y_axis.y * local.y,
        }];
    }
    let stub_mm = options.reference_pose.map_or(2.0, |ref_pose| {
        let (rx, ry) = battery_local_frame(ref_pose.angle_deg);
        let dx = ref_pose.cable_exit.x - ref_pose.at.x;
        let dy = ref_pose.cable_exit.y - ref_pose.at.y;
        let lx = (dx * rx.x + dy * rx.y).abs();
        let ly = (dx * ry.x + dy * ry.y).abs();
        let beyond = (lx - options.size.x * 0.5).max(ly - options.size.y * 0.5);
        if beyond.is_finite() && beyond > 0.0 {
            beyond.max(2.0)
        } else {
            2.0
        }
    });
    battery_edge_exits(at, size_xy, angle_deg, stub_mm).to_vec()
}

fn horizontal_clearance_mm(
    ctx: &BatteryFitContext<'_>,
    query: &(impl BatteryObstacleQuery + ?Sized),
    keepout_polygon: &[Vec2],
    collision_z_band: (f64, f64),
    pocket_floor_stock_mm: Option<f64>,
    recessed_in_wedge: bool,
) -> f64 {
    let mut best = f64::INFINITY;
    let first = keepout_polygon.first().copied();
    for contour_set in [
        Some(ctx.board_contours),
        ctx.base_board_contours.filter(|_| ctx.gasket_mode),
    ]
    .into_iter()
    .flatten()
    {
        for ring in contour_set
            .iter()
            .filter(|ring| ring.hole || first.is_some_and(|pt| polygon_contains(&ring.points, pt)))
        {
            best = best.min(ring_distance(keepout_polygon, &ring.points));
        }
    }
    for mount in ctx.mounts.iter().chain(ctx.closure_mounts.iter()) {
        let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0;
        let gap = if polygon_contains(keepout_polygon, mount.at) {
            0.0
        } else {
            (point_ring_distance(mount.at, keepout_polygon) - radius).max(0.0)
        };
        best = best.min(gap);
    }
    if !keepout_polygon.is_empty() {
        let bounds = points_bounds(keepout_polygon);
        best = best.min(query.min_obstacle_clearance_mm(keepout_polygon, bounds, collision_z_band));
    }
    if recessed_in_wedge && let Some(stock) = pocket_floor_stock_mm {
        best = best.min((stock - ctx.min_pocket_floor_mm).max(0.0));
    }
    best
}

pub fn cmp_ranked_candidate(
    a: &RankedBatteryCandidate,
    b: &RankedBatteryCandidate,
    reference_angle_deg: Option<f64>,
) -> std::cmp::Ordering {
    let ha = quant_height(a.fit.enclosure_height_mm);
    let hb = quant_height(b.fit.enclosure_height_mm);
    if ha != hb {
        return ha.cmp(&hb);
    }
    let route_key = |route: Option<f64>| match route {
        Some(v) if v.is_finite() => (0u8, quant_metric(v)),
        _ => (1u8, i64::MAX),
    };
    let ra = route_key(a.known_cable_route_mm);
    let rb = route_key(b.known_cable_route_mm);
    if ra != rb {
        return ra.cmp(&rb);
    }
    if a.in_controller_island != b.in_controller_island {
        return b.in_controller_island.cmp(&a.in_controller_island);
    }
    match (
        a.min_clearance_mm.is_finite(),
        b.min_clearance_mm.is_finite(),
    ) {
        (true, false) => return std::cmp::Ordering::Greater,
        (false, true) => return std::cmp::Ordering::Less,
        (true, true) => {
            let ca = quant_metric(a.min_clearance_mm);
            let cb = quant_metric(b.min_clearance_mm);
            if ca != cb {
                return cb.cmp(&ca);
            }
        }
        _ => {}
    }
    let da = quant_metric(a.displacement_mm);
    let db = quant_metric(b.displacement_mm);
    if da != db {
        return da.cmp(&db);
    }
    let pref = normalize_battery_angle_deg(reference_angle_deg.unwrap_or(0.0));
    let is_pref = |cand: &RankedBatteryCandidate| (cand.battery.angle_deg - pref).abs() <= 1e-6;
    is_pref(b)
        .cmp(&is_pref(a))
        .then_with(|| quant_f(a.battery.angle_deg).cmp(&quant_f(b.battery.angle_deg)))
        .then_with(|| quant_f(a.battery.at.x).cmp(&quant_f(b.battery.at.x)))
        .then_with(|| quant_f(a.battery.at.y).cmp(&quant_f(b.battery.at.y)))
        .then_with(|| quant_f(a.battery.cable_exit.x).cmp(&quant_f(b.battery.cable_exit.x)))
        .then_with(|| quant_f(a.battery.cable_exit.y).cmp(&quant_f(b.battery.cable_exit.y)))
        .then_with(|| quant_f(a.battery.size.x).cmp(&quant_f(b.battery.size.x)))
        .then_with(|| quant_f(a.battery.size.y).cmp(&quant_f(b.battery.size.y)))
}

fn search_options_valid(options: &BatterySearchOptions) -> bool {
    [options.size.x, options.size.y, options.size.z]
        .iter()
        .all(|v| v.is_finite() && *v > 0.0)
        && options.cable_width.is_none_or(|w| w.is_finite() && w > 0.0)
}

fn candidate_size_pairs(options: &BatterySearchOptions) -> Vec<(f64, f64)> {
    if options.allow_dimension_swap && (options.size.x - options.size.y).abs() > 1e-6 {
        vec![
            (options.size.x, options.size.y),
            (options.size.y, options.size.x),
        ]
    } else {
        vec![(options.size.x, options.size.y)]
    }
}

fn build_search_candidate(
    options: &BatterySearchOptions,
    at: Vec2,
    cable_exit: Vec2,
    (x, y): (f64, f64),
    angle_deg: f64,
    placement: BatteryPlacement,
) -> MechanicalBattery {
    MechanicalBattery {
        at,
        cable_exit,
        size: Vec3 {
            x,
            y,
            z: options.size.z,
        },
        cable_width: options.cable_width,
        angle_deg,
        recess_in_wedge: options.recess_in_wedge,
        follow_underside: options.follow_underside,
        recess_in_floor: options.recess_in_floor,
        preset: options.preset.clone(),
        placement,
    }
}

fn finish_search_outcome(
    options: &BatterySearchOptions,
    mut stats: BatterySearchStats,
    mut ranked: Vec<RankedBatteryCandidate>,
) -> BatterySearchOutcome {
    let ref_angle = options.reference_pose.map(|r| r.angle_deg);
    stats.feasible_candidates = ranked.len();
    ranked.sort_by(|a, b| cmp_ranked_candidate(a, b, ref_angle));
    let best = ranked.first().cloned();
    BatterySearchOutcome {
        best,
        finalists: ranked,
        stats,
    }
}

/// Evaluates feasible positions, angles, and cable exits in one unified search
/// without early-returning on flush spots when recessed spots below stackable
/// components yield a thinner enclosure.
pub fn search_best_battery_placement(
    ctx: &BatteryFitContext<'_>,
    query: &(impl BatteryObstacleQuery + ?Sized),
    options: &BatterySearchOptions,
    controllers: &[Vec2],
    known_cable_route: Option<KnownCableRouteOracle<'_>>,
) -> BatterySearchOutcome {
    let excluded = HashSet::new();
    search_best_battery_placement_excluding(
        ctx,
        query,
        options,
        controllers,
        known_cable_route,
        &excluded,
    )
}

/// Evaluates feasible positions, angles, and cable exits in one unified search
/// while skipping candidates in `excluded` (used for bounded continuation after
/// full-draft/partner rejection).
pub fn search_best_battery_placement_excluding(
    ctx: &BatteryFitContext<'_>,
    query: &(impl BatteryObstacleQuery + ?Sized),
    options: &BatterySearchOptions,
    controllers: &[Vec2],
    known_cable_route: Option<KnownCableRouteOracle<'_>>,
    excluded: &HashSet<CandidateKey>,
) -> BatterySearchOutcome {
    let mut stats = BatterySearchStats::default();
    if !search_options_valid(options) {
        return BatterySearchOutcome {
            best: None,
            finalists: Vec::new(),
            stats,
        };
    }

    let c = ctx.config;
    let clearance = c.clearance.max(0.0);
    let margin = options.search_margin_mm.max(clearance);
    let base_margin = margin.max(clearance + 0.65);
    let pcb_bottom = query.pcb_bottom();
    let mounts: Vec<&Mount> = ctx.mounts.iter().chain(ctx.closure_mounts.iter()).collect();
    let gasket_clear = c.architecture.gasket_compression().map_or(0.0, |comp| {
        comp.downward_travel_mm.max(0.0) + comp.tolerance_mm.max(0.0)
    });
    let under_pcb_lo = ctx
        .nominal_floor_z
        .min(ctx.occupied_floor_z)
        .min(-c.pcb_thickness - c.bottom_foam_thickness)
        - (options.size.z + gasket_clear);
    let under_pcb_range = (under_pcb_lo, -c.pcb_thickness);

    let wedge = (options.recess_in_wedge && SlopedUnderside::supports_wedge_recess(c))
        .then(|| {
            let (lo, hi) = ctx
                .frame_bounds
                .unwrap_or_else(|| contour_bounds(ctx.outer_contours));
            SlopedUnderside::from_tilt_angles(
                c.exterior_profile.typing_angle_deg,
                c.exterior_profile.tenting_angle_deg,
                lo,
                hi,
                0.0,
            )
        })
        .flatten();
    let sloped_for_footprint = options.follow_underside.then_some(wedge.as_ref()).flatten();
    let flat_gain = if wedge.is_none() && options.recess_in_floor && supports_flat_floor_pocket(c) {
        flat_floor_pocket_gain_mm(c)
    } else {
        0.0
    };

    let contour_rings = SearchRing::collect(ctx.board_contours);
    let non_hole_rings: Vec<&Contour> = ctx
        .board_contours
        .iter()
        .filter(|ring| !ring.hole && ring.points.len() >= 3)
        .collect();
    let controller_ring_mask: Vec<bool> = non_hole_rings
        .iter()
        .map(|ring| {
            controllers
                .iter()
                .any(|&ctrl| polygon_contains(&ring.points, ctrl))
        })
        .collect();
    let prefer_controller_island = options.reference_pose.is_none()
        && non_hole_rings.len() >= 2
        && controller_ring_mask.iter().any(|&has| has)
        && controller_ring_mask.iter().any(|&has| !has);
    let in_controller_island = |pt: Vec2| -> bool {
        prefer_controller_island
            && non_hole_rings
                .iter()
                .zip(controller_ring_mask.iter())
                .any(|(ring, &has_ctrl)| has_ctrl && polygon_contains(&ring.points, pt))
    };
    let angles = resolve_candidate_angles(ctx, options);
    let size_pairs = candidate_size_pairs(options);

    let cheap_eval = |positions: &[Vec2]| -> Vec<CoarseEntry> {
        let mut results = Vec::new();
        for &at in positions {
            for (angle_slot, &angle_deg) in angles.iter().enumerate() {
                for &(x, y) in &size_pairs {
                    let probe = build_search_candidate(
                        options,
                        at,
                        at,
                        (x, y),
                        angle_deg,
                        BatteryPlacement::Manual,
                    );
                    let body_points =
                        effective_battery_envelope(&probe, sloped_for_footprint, margin);
                    if mounts
                        .iter()
                        .any(|mount| mount_hits_battery_access(&body_points, mount))
                    {
                        continue;
                    }
                    if !polygon_within_contours(&body_points, ctx.board_contours)
                        || (ctx.gasket_mode
                            && ctx.base_board_contours.is_some_and(|base| {
                                !polygon_within_contours(
                                    &effective_battery_envelope(
                                        &probe,
                                        sloped_for_footprint,
                                        base_margin,
                                    ),
                                    base,
                                )
                            }))
                    {
                        continue;
                    }
                    let body_bounds = points_bounds(&body_points);
                    if !query
                        .unknown_obstacles_in_ranges(&body_points, body_bounds, &[under_pcb_range])
                        .is_empty()
                    {
                        continue;
                    }
                    let (body_top, _) =
                        query.battery_ceiling_z(&body_points, body_bounds, clearance);
                    if !options.follow_underside
                        && !query
                            .all_overlaps_excluding_battery(
                                &body_points,
                                body_bounds,
                                body_top - options.size.z,
                                body_top,
                            )
                            .is_empty()
                    {
                        continue;
                    }
                    for cable_exit in candidate_exits(at, Vec2 { x, y }, angle_deg, options) {
                        if !SearchRing::contains(&contour_rings, cable_exit) {
                            continue;
                        }
                        let battery = build_search_candidate(
                            options,
                            at,
                            cable_exit,
                            (x, y),
                            angle_deg,
                            BatteryPlacement::Manual,
                        );
                        let keepout_points =
                            effective_battery_keepout(&battery, sloped_for_footprint, margin);
                        if mounts
                            .iter()
                            .any(|mount| mount_hits_battery_access(&keepout_points, mount))
                        {
                            continue;
                        }
                        if !polygon_within_contours(&keepout_points, ctx.board_contours)
                            || (ctx.gasket_mode
                                && ctx.base_board_contours.is_some_and(|base| {
                                    !polygon_within_contours(
                                        &effective_battery_keepout(
                                            &battery,
                                            sloped_for_footprint,
                                            base_margin,
                                        ),
                                        base,
                                    )
                                }))
                        {
                            continue;
                        }
                        let bounds = points_bounds(&keepout_points);
                        if !query
                            .unknown_obstacles_in_ranges(
                                &keepout_points,
                                bounds,
                                &[under_pcb_range],
                            )
                            .is_empty()
                        {
                            continue;
                        }
                        let (top, _) = query.battery_ceiling_z(&keepout_points, bounds, clearance);
                        if !options.follow_underside
                            && !query
                                .all_overlaps_excluding_battery(
                                    &keepout_points,
                                    bounds,
                                    top - options.size.z,
                                    top,
                                )
                                .is_empty()
                        {
                            continue;
                        }
                        let gain = wedge.as_ref().map_or(flat_gain, |sloped| {
                            if options.follow_underside {
                                sloped.sloped_battery_wedge_gain(&battery, c.bottom_thickness)
                            } else {
                                sloped.wedge_gain_for_polygon(&keepout_points, c.bottom_thickness)
                            }
                        });
                        let wall_clear = ctx
                            .board_contours
                            .iter()
                            .filter(|r| r.hole || polygon_contains(&r.points, at))
                            .map(|r| ring_distance(&keepout_points, &r.points))
                            .fold(f64::INFINITY, f64::min);
                        let floor_score = (top - options.size.z) + gain;
                        let displacement = options
                            .reference_pose
                            .map_or(0.0, |ref_pose| distance(at, ref_pose.at));
                        results.push(CoarseEntry {
                            battery,
                            floor_score,
                            in_controller_island: in_controller_island(at),
                            clearance_hint: wall_clear,
                            displacement,
                            angle_slot,
                            is_flush: top >= pcb_bottom - 1e-6,
                        });
                    }
                }
            }
        }
        results
    };

    let inset = options.size.x.min(options.size.y) * 0.5 + margin;
    let desired_clear = inset + 3.0;
    let near = options.reference_pose.map(|r| r.at);
    let coarse_positions = battery_candidate_positions(
        ctx.board_contours,
        ctx.base_board_contours,
        controllers,
        inset,
        desired_clear,
        near,
        4.0,
    );
    stats.coarse_positions_tested = coarse_positions.len();
    let mut ran_fine_grid = false;
    let mut coarse = cheap_eval(&coarse_positions);
    coarse.retain(|entry| !excluded.contains(&candidate_key(&entry.battery)));
    if coarse.is_empty() {
        ran_fine_grid = true;
        let fine_positions = battery_candidate_positions(
            ctx.board_contours,
            ctx.base_board_contours,
            controllers,
            inset,
            desired_clear,
            near,
            1.25,
        );
        stats.coarse_positions_tested += fine_positions.len();
        coarse = cheap_eval(&fine_positions);
        coarse.retain(|entry| !excluded.contains(&candidate_key(&entry.battery)));
    }
    if coarse.is_empty() {
        return BatterySearchOutcome {
            best: None,
            finalists: Vec::new(),
            stats,
        };
    }

    let cmp_coarse_floor = |a: &CoarseEntry, b: &CoarseEntry| {
        quant_metric(b.floor_score)
            .cmp(&quant_metric(a.floor_score))
            .then_with(|| b.in_controller_island.cmp(&a.in_controller_island))
            .then_with(|| quant_metric(b.clearance_hint).cmp(&quant_metric(a.clearance_hint)))
            .then_with(|| quant_metric(a.displacement).cmp(&quant_metric(b.displacement)))
            .then_with(|| a.angle_slot.cmp(&b.angle_slot))
            .then_with(|| quant_f(a.battery.at.x).cmp(&quant_f(b.battery.at.x)))
            .then_with(|| quant_f(a.battery.at.y).cmp(&quant_f(b.battery.at.y)))
            .then_with(|| quant_f(a.battery.cable_exit.x).cmp(&quant_f(b.battery.cable_exit.x)))
            .then_with(|| quant_f(a.battery.cable_exit.y).cmp(&quant_f(b.battery.cable_exit.y)))
            .then_with(|| quant_f(a.battery.size.x).cmp(&quant_f(b.battery.size.x)))
            .then_with(|| quant_f(a.battery.size.y).cmp(&quant_f(b.battery.size.y)))
    };
    let excluded_centers = deterministic_excluded_centers(excluded);
    let away_from_excluded = |pt: Vec2| {
        excluded_centers.is_empty()
            || excluded_centers
                .iter()
                .all(|&c| distance(c, pt) >= 4.0 - 1e-6)
    };
    let mut by_floor = coarse.clone();
    by_floor.sort_by(|a, b| {
        away_from_excluded(b.battery.at)
            .cmp(&away_from_excluded(a.battery.at))
            .then_with(|| cmp_coarse_floor(a, b))
    });

    let mut finalists: Vec<MechanicalBattery> = Vec::new();
    let mut seen: HashSet<CandidateKey> = excluded.clone();
    let mut push_finalist = |battery: &MechanicalBattery| {
        if seen.insert(candidate_key(battery)) {
            finalists.push(battery.clone());
        }
    };

    for entry in by_floor.iter().take(24) {
        push_finalist(&entry.battery);
    }
    if !excluded.is_empty() {
        // After full-draft/partner rejection, sample broadly across the remaining
        // board so continuation does not stall step-by-step inside one large blocked zone.
        let stride = (options.size.x.min(options.size.y) * 0.75).clamp(10.0, 24.0);
        let mut wide_pts = excluded_centers.clone();
        let mut added_wide = 0usize;
        for entry in &by_floor {
            if added_wide >= 24 {
                break;
            }
            if wide_pts
                .iter()
                .all(|&c| distance(c, entry.battery.at) >= stride - 1e-6)
            {
                wide_pts.push(entry.battery.at);
                push_finalist(&entry.battery);
                added_wide += 1;
            }
        }
    }
    for flush_filter in [true, false] {
        for entry in by_floor
            .iter()
            .filter(|e| e.is_flush == flush_filter)
            .take(8)
        {
            push_finalist(&entry.battery);
        }
    }
    for angle_slot in 0..angles.len() {
        if let Some(entry) = by_floor.iter().find(|e| e.angle_slot == angle_slot) {
            push_finalist(&entry.battery);
        }
    }
    if options.reference_pose.is_some() {
        let mut by_disp = coarse.clone();
        by_disp.sort_by(|a, b| {
            away_from_excluded(b.battery.at)
                .cmp(&away_from_excluded(a.battery.at))
                .then_with(|| quant_tenth(b.floor_score).cmp(&quant_tenth(a.floor_score)))
                .then_with(|| quant_metric(a.displacement).cmp(&quant_metric(b.displacement)))
                .then_with(|| cmp_coarse_floor(a, b))
        });
        for entry in by_disp.iter().take(8) {
            push_finalist(&entry.battery);
        }
    }

    // Refine locally around up to 4 spatially distinct coarse seeds.
    let mut seeds: Vec<Vec2> = Vec::new();
    let push_seed = |seeds: &mut Vec<Vec2>, pt: Vec2| {
        if seeds.len() < 4 && seeds.iter().all(|&s| distance(s, pt) >= 4.0 - 1e-6) {
            seeds.push(pt);
        }
    };
    if let Some(top) = by_floor.first() {
        push_seed(&mut seeds, top.battery.at);
    }
    if let Some(recessed) = by_floor.iter().find(|e| !e.is_flush) {
        push_seed(&mut seeds, recessed.battery.at);
    }
    if let Some(flush) = by_floor.iter().find(|e| e.is_flush) {
        push_seed(&mut seeds, flush.battery.at);
    }
    for entry in &by_floor {
        if seeds.len() >= 4 {
            break;
        }
        push_seed(&mut seeds, entry.battery.at);
    }

    let mut refined_pool = Vec::new();
    for seed in seeds {
        let local = local_refinement_positions(ctx.board_contours, seed, 4.0, 1.0, near);
        stats.refined_positions_tested += local.len();
        refined_pool.extend(cheap_eval(&local));
    }
    refined_pool.retain(|entry| !excluded.contains(&candidate_key(&entry.battery)));
    refined_pool.sort_by(cmp_coarse_floor);
    for entry in refined_pool.iter().take(16) {
        push_finalist(&entry.battery);
    }
    for flush_filter in [true, false] {
        for entry in refined_pool
            .iter()
            .filter(|e| e.is_flush == flush_filter)
            .take(6)
        {
            push_finalist(&entry.battery);
        }
    }

    let mut evaluated: HashSet<CandidateKey> = excluded.clone();
    let mut tried_centers: Vec<Vec2> = Vec::new();
    let mut ranked = Vec::new();
    let evaluate_one = |candidate: MechanicalBattery,
                        evaluated: &mut HashSet<CandidateKey>,
                        stats: &mut BatterySearchStats,
                        ranked: &mut Vec<RankedBatteryCandidate>|
     -> bool {
        if !evaluated.insert(candidate_key(&candidate)) {
            return false;
        }
        stats.exact_solves += 1;
        let fit = solve_battery_fit(ctx, Some(&candidate), query);
        if !fit.findings.is_empty() || !fit.enclosure_height_mm.is_finite() {
            return true;
        }
        let min_clearance_mm = horizontal_clearance_mm(
            ctx,
            query,
            &fit.keepout_polygon,
            fit.collision_z_band,
            fit.pocket_floor_stock_mm,
            fit.is_recessed(),
        );
        let known_cable_route_mm = known_cable_route
            .and_then(|f| f(&candidate))
            .filter(|v| v.is_finite() && *v >= 0.0);
        let displacement_mm = options
            .reference_pose
            .map_or(0.0, |ref_pose| distance(candidate.at, ref_pose.at));
        let in_island = in_controller_island(candidate.at);
        ranked.push(RankedBatteryCandidate {
            battery: candidate,
            fit,
            known_cable_route_mm,
            in_controller_island: in_island,
            min_clearance_mm,
            displacement_mm,
        });
        true
    };

    for candidate in finalists {
        if tried_centers
            .iter()
            .all(|&c| distance(c, candidate.at) >= 1.0 - 1e-6)
        {
            tried_centers.push(candidate.at);
        }
        evaluate_one(candidate, &mut evaluated, &mut stats, &mut ranked);
    }

    const MAX_CONTINUATION_EXACT_SOLVES: usize = 128;
    const TARGET_CONTINUATION_FEASIBLE: usize = 12;
    const MAX_FINE_FALLBACK_SOLVES: usize = 64;

    if ranked.is_empty() || (!excluded.is_empty() && ranked.len() < TARGET_CONTINUATION_FEASIBLE) {
        let mut cont_solves = 0usize;
        // Pass 1a: jump across unseen wide regions first so large blocked clusters never
        // exhaust the budget before reaching alternate feasible zones on the board.
        let wide_stride = (options.size.x.min(options.size.y) * 0.75).clamp(8.0, 24.0);
        let mut wide_centers = tried_centers.clone();
        for entry in by_floor.iter() {
            if cont_solves >= MAX_CONTINUATION_EXACT_SOLVES / 2
                || ranked.len() >= TARGET_CONTINUATION_FEASIBLE
            {
                break;
            }
            if evaluated.contains(&candidate_key(&entry.battery)) {
                continue;
            }
            if wide_centers
                .iter()
                .all(|&c| distance(c, entry.battery.at) >= wide_stride - 1e-6)
            {
                wide_centers.push(entry.battery.at);
                if evaluate_one(
                    entry.battery.clone(),
                    &mut evaluated,
                    &mut stats,
                    &mut ranked,
                ) {
                    cont_solves += 1;
                }
            }
        }
        // Pass 1b: explore remaining unseen 4 mm spatial regions (best floor first).
        let mut distinct_centers = tried_centers.clone();
        for entry in by_floor.iter().chain(refined_pool.iter()) {
            if cont_solves >= MAX_CONTINUATION_EXACT_SOLVES
                || ranked.len() >= TARGET_CONTINUATION_FEASIBLE
            {
                break;
            }
            if evaluated.contains(&candidate_key(&entry.battery)) {
                continue;
            }
            if distinct_centers
                .iter()
                .all(|&c| distance(c, entry.battery.at) >= 4.0 - 1e-6)
            {
                distinct_centers.push(entry.battery.at);
                if evaluate_one(
                    entry.battery.clone(),
                    &mut evaluated,
                    &mut stats,
                    &mut ranked,
                ) {
                    cont_solves += 1;
                }
            }
        }
        // Pass 2: sweep remaining unseen coarse/refined candidates if still empty or < target.
        for entry in refined_pool.iter().chain(by_floor.iter()) {
            if cont_solves >= MAX_CONTINUATION_EXACT_SOLVES
                || ranked.len() >= TARGET_CONTINUATION_FEASIBLE
            {
                break;
            }
            if evaluate_one(
                entry.battery.clone(),
                &mut evaluated,
                &mut stats,
                &mut ranked,
            ) {
                cont_solves += 1;
            }
        }
    }

    if !ran_fine_grid && (ranked.is_empty() || !excluded.is_empty()) {
        let fine_positions = battery_candidate_positions(
            ctx.board_contours,
            ctx.base_board_contours,
            controllers,
            inset,
            desired_clear,
            near,
            1.25,
        );
        stats.coarse_positions_tested += fine_positions.len();
        let mut fine_pool = cheap_eval(&fine_positions);
        fine_pool.retain(|entry| !excluded.contains(&candidate_key(&entry.battery)));
        fine_pool.sort_by(|a, b| {
            away_from_excluded(b.battery.at)
                .cmp(&away_from_excluded(a.battery.at))
                .then_with(|| cmp_coarse_floor(a, b))
        });
        let fine_start_len = ranked.len();
        let mut fine_solves = 0usize;
        let mut distinct_centers = tried_centers.clone();
        if !excluded.is_empty() {
            let distant_cap = MAX_FINE_FALLBACK_SOLVES / 2;
            let distant_target = fine_start_len + TARGET_CONTINUATION_FEASIBLE / 2;
            let wide_stride = (options.size.x.min(options.size.y) * 0.75).clamp(8.0, 24.0);
            let mut distant_centers = tried_centers.clone();
            for entry in &fine_pool {
                if fine_solves >= distant_cap || ranked.len() >= distant_target {
                    break;
                }
                if evaluated.contains(&candidate_key(&entry.battery)) {
                    continue;
                }
                if distant_centers
                    .iter()
                    .all(|&c| distance(c, entry.battery.at) >= wide_stride - 1e-6)
                {
                    distant_centers.push(entry.battery.at);
                    distinct_centers.push(entry.battery.at);
                    if evaluate_one(
                        entry.battery.clone(),
                        &mut evaluated,
                        &mut stats,
                        &mut ranked,
                    ) {
                        fine_solves += 1;
                    }
                }
            }
        }
        // When exclusions exist, also sweep highest-scoring off-4 mm fine pockets near
        // excluded coarse centers so narrow clear pockets are never skipped. Compute the
        // Pass 2 target after Pass 1 so distant hits cannot starve nearby fine pockets.
        let nearby_target = if excluded.is_empty() {
            TARGET_CONTINUATION_FEASIBLE
        } else {
            ranked.len() + TARGET_CONTINUATION_FEASIBLE
        };
        let mut nearby_fine = fine_pool;
        if !excluded.is_empty() {
            nearby_fine.sort_by(cmp_coarse_floor);
        }
        for entry in &nearby_fine {
            if fine_solves >= MAX_FINE_FALLBACK_SOLVES || ranked.len() >= nearby_target {
                break;
            }
            if evaluated.contains(&candidate_key(&entry.battery)) {
                continue;
            }
            if distinct_centers
                .iter()
                .all(|&c| distance(c, entry.battery.at) >= 1.25 - 1e-6)
            {
                distinct_centers.push(entry.battery.at);
                if evaluate_one(
                    entry.battery.clone(),
                    &mut evaluated,
                    &mut stats,
                    &mut ranked,
                ) {
                    fine_solves += 1;
                }
            }
        }
        for entry in &nearby_fine {
            if fine_solves >= MAX_FINE_FALLBACK_SOLVES || ranked.len() >= nearby_target {
                break;
            }
            if evaluate_one(
                entry.battery.clone(),
                &mut evaluated,
                &mut stats,
                &mut ranked,
            ) {
                fine_solves += 1;
            }
        }
    }

    finish_search_outcome(options, stats, ranked)
}

/// Resolved search target for an under-controller seat: the controller part
/// id plus its ready mount and corridor.
pub struct UnderControllerSearchTarget<'a> {
    pub part_id: &'a str,
    pub mount: &'a ResolvedPartMount,
    pub corridor: &'a UnderMcuCorridor,
}

/// Searches yaw/exit seats for one cell size inside a socket corridor.
///
/// Unlike [`search_best_battery_placement`], positions come from the corridor
/// interior (bounded grid, deterministic order), each exact solve excludes
/// the controller's own mount occupancy, and corridor fit appends mapped
/// findings; seats rank by the shared [`cmp_ranked_candidate`] with the
/// corridor wall web folded into the clearance signal.
pub fn search_best_under_controller_placement(
    ctx: &BatteryFitContext<'_>,
    query: &(impl BatteryObstacleQuery + ?Sized),
    options: &BatterySearchOptions,
    target: &UnderControllerSearchTarget<'_>,
    known_cable_route: Option<KnownCableRouteOracle<'_>>,
) -> BatterySearchOutcome {
    use super::battery_under_controller as under_controller;

    let mut stats = BatterySearchStats::default();
    if !search_options_valid(options) {
        return BatterySearchOutcome {
            best: None,
            finalists: Vec::new(),
            stats,
        };
    }
    let resolved = under_controller::UnderControllerMount {
        mount: Some(target.mount.clone()),
        corridor: Some(target.corridor.clone()),
        mount_error: None,
        no_corridor: None,
    };
    let clearance = ctx.config.clearance.max(0.0);
    let margin = options.search_margin_mm.max(clearance);
    let (lo, hi) = points_bounds(&target.corridor.polygon_board);
    let mut step = (options.size.x.min(options.size.y) / 4.0).clamp(1.0, 4.0);
    if !step.is_finite() || step <= 0.0 {
        step = 2.0;
    }
    // Bound the grid (positions × angles × exits exact solves stay small).
    while ((hi.x - lo.x) / step).ceil() * ((hi.y - lo.y) / step).ceil() > 64.0 {
        step *= 2.0;
    }
    // The corridor center seats first (maximum wall web), then a bounded
    // grid in deterministic order; near-duplicates of the center collapse.
    let center = Vec2 {
        x: (lo.x + hi.x) / 2.0,
        y: (lo.y + hi.y) / 2.0,
    };
    let mut positions = vec![center];
    let mut grid = Vec::new();
    let mut y = lo.y;
    while y <= hi.y + 1e-9 {
        let mut x = lo.x;
        while x <= hi.x + 1e-9 {
            grid.push(Vec2 { x, y });
            x += step;
        }
        y += step;
    }
    grid.sort_by(|a, b| {
        quant_f(a.x)
            .cmp(&quant_f(b.x))
            .then_with(|| quant_f(a.y).cmp(&quant_f(b.y)))
    });
    for point in grid {
        if distance(point, center) >= 1.0 - 1e-6 {
            positions.push(point);
        }
    }
    stats.coarse_positions_tested = positions.len();
    let contour_rings = SearchRing::collect(ctx.board_contours);
    let angles = resolve_candidate_angles(ctx, options);
    let size_pairs = candidate_size_pairs(options);
    let mut ranked = Vec::new();
    let mut evaluated: HashSet<CandidateKey> = HashSet::new();
    const MAX_UNDER_CONTROLLER_EXACT_SOLVES: usize = 96;
    'search: for at in &positions {
        for angle_deg in &angles {
            for &(x, y) in &size_pairs {
                for cable_exit in candidate_exits(*at, Vec2 { x, y }, *angle_deg, options) {
                    if !SearchRing::contains(&contour_rings, cable_exit) {
                        continue;
                    }
                    let candidate = build_search_candidate(
                        options,
                        *at,
                        cable_exit,
                        (x, y),
                        *angle_deg,
                        BatteryPlacement::UnderController {
                            part_id: target.part_id.into(),
                        },
                    );
                    if !evaluated.insert(candidate_key(&candidate)) {
                        continue;
                    }
                    // Cheap corridor precheck before the exact solve.
                    let sloped = super::battery::sloped_plane_for_battery(ctx.config, &candidate);
                    let envelope = effective_battery_envelope(&candidate, sloped.as_ref(), margin);
                    if under_controller::under_controller_corridor_web_mm(
                        &envelope,
                        target.corridor,
                    ) < -1e-6
                    {
                        continue;
                    }
                    if stats.exact_solves >= MAX_UNDER_CONTROLLER_EXACT_SOLVES {
                        break 'search;
                    }
                    stats.exact_solves += 1;
                    let fit = under_controller::solve_under_controller_fit(
                        ctx,
                        &candidate,
                        query,
                        target.part_id,
                        Some(&resolved),
                    );
                    if !fit.findings.is_empty() || !fit.enclosure_height_mm.is_finite() {
                        continue;
                    }
                    let web = under_controller::under_controller_corridor_web_mm(
                        &fit.envelope_polygon,
                        target.corridor,
                    );
                    let min_clearance_mm = horizontal_clearance_mm(
                        ctx,
                        query,
                        &fit.keepout_polygon,
                        fit.collision_z_band,
                        fit.pocket_floor_stock_mm,
                        fit.is_recessed(),
                    )
                    .min(web);
                    let known_cable_route_mm = known_cable_route
                        .and_then(|f| f(&candidate))
                        .filter(|v| v.is_finite() && *v >= 0.0);
                    ranked.push(RankedBatteryCandidate {
                        battery: candidate,
                        fit,
                        known_cable_route_mm,
                        in_controller_island: false,
                        min_clearance_mm,
                        displacement_mm: options
                            .reference_pose
                            .map_or(0.0, |ref_pose| distance(*at, ref_pose.at)),
                    });
                }
            }
        }
    }
    finish_search_outcome(options, stats, ranked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap};
    use crate::test_support::{rectangle, rigid_configuration};
    use std::cell::Cell;

    fn test_ctx<'a>(
        config: &'a MechanicalConfiguration,
        board: &'a [Contour],
        outer: &'a [Contour],
    ) -> BatteryFitContext<'a> {
        BatteryFitContext {
            config,
            nominal_floor_z: -2.0,
            occupied_floor_z: -1.6,
            min_pocket_floor_mm: 1.0,
            board_contours: board,
            base_board_contours: None,
            frame_bounds: None,
            outer_contours: outer,
            mounts: &config.mounts,
            closure_mounts: &[],
            gasket_mode: false,
            occupied_bands: &[],
        }
    }

    #[test]
    fn recessed_wedge_winner_beats_flush_shallow_spot() {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 8.0;
        let board = [rectangle(0.0, 0.0, 120.0, 70.0)];
        let mut map = KeepoutMap::from_configuration(&config);
        // Rear half is tiled with stackable hotswap sockets (-3.6..-1.6).
        // Front half is switch-free (flush at -1.6) but sits in the shallow chin.
        map.add_with_purpose(
            "SW9",
            KeepoutKind::HotswapSocket,
            ObstaclePurpose::Stackable,
            rectangle(0.0, 32.0, 120.0, 70.0).points,
            (-3.6, -1.6),
        );
        let ctx = test_ctx(&config, &board, &board);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            reference_pose: Some(BatteryReferencePose {
                at: Vec2 { x: 60.0, y: 15.0 },
                angle_deg: 0.0,
                cable_exit: Vec2 { x: 77.0, y: 15.0 },
            }),
            allowed_angles_deg: None,
            locked_local_exit: None,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            search_margin_mm: config.clearance,
            preset: None,
            allow_dimension_swap: false,
        };
        let outcome = search_best_battery_placement(&ctx, &map, &options, map.controllers(), None);
        let best = outcome.best.expect("finds thinner rear wedge candidate");
        let flush_ref = solve_battery_fit(
            &ctx,
            Some(&MechanicalBattery {
                at: Vec2 { x: 60.0, y: 15.0 },
                cable_exit: Vec2 { x: 77.0, y: 15.0 },
                size: options.size,
                cable_width: options.cable_width,
                angle_deg: 0.0,
                recess_in_wedge: true,
                follow_underside: false,
                recess_in_floor: false,
                preset: None,
                placement: BatteryPlacement::Manual,
            }),
            &map,
        );
        assert!(
            best.battery.at.y > 32.0,
            "winner must move under SW9 in deep rear wedge, got {:?}",
            best.battery.at
        );
        assert!(
            best.fit.enclosure_height_mm < flush_ref.enclosure_height_mm - 0.5,
            "recessed rear winner ({}) must beat flush front ({})",
            best.fit.enclosure_height_mm,
            flush_ref.enclosure_height_mm
        );
    }

    #[test]
    fn route_oracle_ties_and_impossible_cap_and_locked_constraints() {
        let mut config = rigid_configuration("board");
        let board = [rectangle(0.0, 0.0, 120.0, 60.0)];
        let map = KeepoutMap::from_configuration(&config);
        let ctx = test_ctx(&config, &board, &board);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            reference_pose: None,
            allowed_angles_deg: None,
            locked_local_exit: Some(Vec2 { x: 17.0, y: 0.0 }),
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            search_margin_mm: 0.5,
            preset: None,
            allow_dimension_swap: false,
        };
        // Route oracle prefers left-pointing or right-side spots without changing height.
        let calls = Cell::new(0usize);
        let route_to_east = |b: &MechanicalBattery| {
            calls.set(calls.get() + 1);
            Some((120.0 - b.cable_exit.x).abs() + (30.0 - b.cable_exit.y).abs())
        };
        let with_route = search_best_battery_placement(
            &ctx,
            &map,
            &options,
            map.controllers(),
            Some(&route_to_east),
        );
        assert!(calls.get() > 0);
        let winner = with_route.best.expect("feasible");
        assert_eq!(winner.battery.angle_deg, 0.0);
        assert!(winner.known_cable_route_mm.is_some());
        assert!((winner.battery.cable_exit.x - (winner.battery.at.x + 17.0)).abs() < 1e-6);

        // Skipping route oracle relies on min_clearance_mm -> centers cleanly & is deterministic.
        let no_route_1 = search_best_battery_placement(&ctx, &map, &options, &[], None);
        let no_route_2 = search_best_battery_placement(&ctx, &map, &options, &[], None);
        assert_eq!(
            no_route_1.best.as_ref().map(|b| &b.battery),
            no_route_2.best.as_ref().map(|b| &b.battery)
        );
        let center_winner = no_route_1.best.expect("center winner");
        assert!(center_winner.known_cable_route_mm.is_none());

        // Over-tight cap makes board impossible.
        config.exterior_profile.max_height_mm = Some(10.0);
        let impossible_ctx = test_ctx(&config, &board, &board);
        let impossible = search_best_battery_placement(&impossible_ctx, &map, &options, &[], None);
        assert!(impossible.best.is_none());
    }

    #[test]
    fn rotated_cable_near_cutout_avoids_hole_by_picking_clear_exit() {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 0.0;
        let mut hole = rectangle(74.0, 26.0, 82.0, 34.0);
        hole.hole = true;
        let board = [rectangle(0.0, 0.0, 120.0, 60.0), hole];
        let map = KeepoutMap::from_configuration(&config);
        let ctx = test_ctx(&config, &board, &board);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            reference_pose: Some(BatteryReferencePose {
                at: Vec2 { x: 56.0, y: 30.0 },
                angle_deg: 15.0,
                cable_exit: Vec2 { x: 74.0, y: 34.0 },
            }),
            allowed_angles_deg: Some(vec![15.0]),
            locked_local_exit: None,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
            search_margin_mm: config.clearance,
            preset: None,
            allow_dimension_swap: false,
        };
        let outcome = search_best_battery_placement(&ctx, &map, &options, &[], None);
        let best = outcome
            .best
            .expect("alternate edge exit clears cutout hole");
        assert!(best.fit.findings.is_empty());
        assert!(best.min_clearance_mm >= config.clearance - 1e-6);
    }

    #[test]
    fn search_benchmark_bounded_candidate_and_solve_counts_on_60_key_board() {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 6.0;
        let board = [rectangle(0.0, 0.0, 285.0, 95.0)];
        let mut map = KeepoutMap::from_configuration(&config);
        for row in 0..5 {
            for col in 0..12 {
                let cx = 25.0 + col as f64 * 19.05;
                let cy = 12.0 + row as f64 * 19.05;
                map.add_with_purpose(
                    &format!("SW_{row}_{col}"),
                    KeepoutKind::HotswapSocket,
                    ObstaclePurpose::Stackable,
                    rectangle(cx - 5.0, cy - 5.0, cx + 5.0, cy + 5.0).points,
                    (-3.6, -1.6),
                );
            }
        }
        let ctx = test_ctx(&config, &board, &board);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            reference_pose: None,
            allowed_angles_deg: None,
            locked_local_exit: None,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            search_margin_mm: 0.5,
            preset: None,
            allow_dimension_swap: true,
        };
        let outcome = search_best_battery_placement(&ctx, &map, &options, &[], None);
        assert!(outcome.best.is_some());
        assert!(
            outcome.stats.exact_solves <= 100,
            "exact solves should stay bounded via cheap pruning: {:?}",
            outcome.stats
        );
    }

    #[test]
    fn symmetric_board_translation_preserves_derived_offset() {
        let config = rigid_configuration("board");
        let map_at = |dx: f64, dy: f64| {
            let mut m = KeepoutMap::from_configuration(&config);
            for row in [0usize, 3] {
                for col in 0..4 {
                    let cx = 20.0 + dx + col as f64 * 19.05;
                    let cy = 10.0 + dy + row as f64 * 19.05;
                    m.add_with_purpose(
                        &format!("pin-{row}-{col}"),
                        KeepoutKind::SwitchPin,
                        ObstaclePurpose::Stackable,
                        rectangle(cx - 2.0, cy - 2.0, cx + 2.0, cy + 2.0).points,
                        (-4.8, -1.6),
                    );
                }
            }
            for row in [1usize, 2] {
                for col in [0usize, 3] {
                    let cx = 20.0 + dx + col as f64 * 19.05;
                    let cy = 10.0 + dy + row as f64 * 19.05;
                    m.add_with_purpose(
                        &format!("pin-{row}-{col}"),
                        KeepoutKind::SwitchPin,
                        ObstaclePurpose::Stackable,
                        rectangle(cx - 2.0, cy - 2.0, cx + 2.0, cy + 2.0).points,
                        (-4.8, -1.6),
                    );
                }
            }
            m
        };
        let board_a = [rectangle(0.0, 0.0, 97.15, 77.15)];
        let board_b = [rectangle(20.0, 15.0, 117.15, 92.15)];
        let map_a = map_at(0.0, 0.0);
        let map_b = map_at(20.0, 15.0);
        let ctx_a = test_ctx(&config, &board_a, &board_a);
        let ctx_b = test_ctx(&config, &board_b, &board_b);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            reference_pose: None,
            allowed_angles_deg: None,
            locked_local_exit: None,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            search_margin_mm: 0.5,
            preset: None,
            allow_dimension_swap: true,
        };
        let a = search_best_battery_placement(&ctx_a, &map_a, &options, &[], None)
            .best
            .expect("fits A");
        let b = search_best_battery_placement(&ctx_b, &map_b, &options, &[], None)
            .best
            .expect("fits B");
        assert!(
            ((b.battery.at.x - a.battery.at.x) - 20.0).abs() < 1e-3,
            "translation by +20.0 mm X must shift placement by +20.0 mm: a={:?}, b={:?}",
            a.battery.at,
            b.battery.at
        );
        assert!(
            ((b.battery.at.y - a.battery.at.y) - 15.0).abs() < 1e-3,
            "translation by +15.0 mm Y must shift placement by +15.0 mm: a={:?}, b={:?}",
            a.battery.at,
            b.battery.at
        );
    }

    #[test]
    fn route_comparator_is_strictly_transitive_across_optional_routes() {
        let config = rigid_configuration("board");
        let board = [rectangle(0.0, 0.0, 120.0, 60.0)];
        let map = KeepoutMap::from_configuration(&config);
        let ctx = test_ctx(&config, &board, &board);
        let make_cand = |x: f64, route: Option<f64>, clearance: f64| {
            let bat = MechanicalBattery {
                at: Vec2 { x, y: 30.0 },
                cable_exit: Vec2 {
                    x: x + 17.0,
                    y: 30.0,
                },
                size: Vec3 {
                    x: 30.0,
                    y: 20.0,
                    z: 6.0,
                },
                cable_width: Some(2.0),
                angle_deg: 0.0,
                recess_in_wedge: false,
                follow_underside: false,
                recess_in_floor: false,
                preset: None,
                placement: BatteryPlacement::Manual,
            };
            let fit = solve_battery_fit(&ctx, Some(&bat), &map);
            RankedBatteryCandidate {
                battery: bat,
                fit,
                known_cable_route_mm: route,
                in_controller_island: false,
                min_clearance_mm: clearance,
                displacement_mm: 0.0,
            }
        };
        let short_route = make_cand(30.0, Some(5.0), 1.0);
        let long_route = make_cand(50.0, Some(10.0), 20.0);
        let unknown_route = make_cand(70.0, None, 10.0);
        let items = [short_route, long_route, unknown_route];
        let perms = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        for p in perms {
            let mut v = [
                items[p[0]].clone(),
                items[p[1]].clone(),
                items[p[2]].clone(),
            ];
            v.sort_by(|a, b| cmp_ranked_candidate(a, b, None));
            assert_eq!(v[0].known_cable_route_mm, Some(5.0));
            assert_eq!(v[1].known_cable_route_mm, Some(10.0));
            assert_eq!(v[2].known_cable_route_mm, None);
            assert!(cmp_ranked_candidate(&v[0], &v[1], None).is_lt());
            assert!(cmp_ranked_candidate(&v[1], &v[2], None).is_lt());
            assert!(cmp_ranked_candidate(&v[0], &v[2], None).is_lt());
        }
    }

    #[test]
    fn follow_underside_recovers_feasible_candidate_when_deepest_wedge_is_blocked_by_protected_obstacles()
     {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 8.0;
        let board = [rectangle(0.0, 0.0, 240.0, 120.0)];
        let mut map = KeepoutMap::from_configuration(&config);
        // Block the entire deepest rear band (y >= 46) with shallow Protected obstacles so
        // `follow_underside` coarse evaluation scores >24 finalists in the blocked rear region,
        // leaving feasible space only in the shallower front band (y < 42).
        for row in 0..8 {
            for col in 0..16 {
                let cx = 12.0 + col as f64 * 14.0;
                let cy = 48.0 + row as f64 * 9.0;
                map.add_with_purpose(
                    &format!("PROT_{row}_{col}"),
                    KeepoutKind::ComponentBody,
                    ObstaclePurpose::Protected,
                    rectangle(cx - 5.0, cy - 3.5, cx + 5.0, cy + 3.5).points,
                    (-5.5, -1.6),
                );
            }
        }
        let ctx = test_ctx(&config, &board, &board);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            reference_pose: None,
            allowed_angles_deg: Some(vec![0.0]),
            locked_local_exit: Some(Vec2 { x: 17.0, y: 0.0 }),
            recess_in_wedge: true,
            follow_underside: true,
            recess_in_floor: false,
            search_margin_mm: config.clearance,
            preset: None,
            allow_dimension_swap: false,
        };
        let outcome = search_best_battery_placement(&ctx, &map, &options, &[], None);
        let best = outcome.best.expect(
            "continuation must discover clear front region despite blocked deepest finalists",
        );
        assert!(best.fit.findings.is_empty());
        assert!(
            best.battery.at.y < 44.0,
            "recovered placement should clear protected band at y>=44.5, got {:?}",
            best.battery.at
        );
    }

    #[test]
    fn excluded_continuation_is_deterministic_across_hashset_iteration_orders() {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 8.0;
        let board = [rectangle(0.0, 0.0, 140.0, 90.0)];
        let map = KeepoutMap::from_configuration(&config);
        let ctx = test_ctx(&config, &board, &board);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            reference_pose: None,
            allowed_angles_deg: Some(vec![0.0]),
            locked_local_exit: Some(Vec2 { x: 17.0, y: 0.0 }),
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            search_margin_mm: config.clearance,
            preset: None,
            allow_dimension_swap: false,
        };
        let initial = search_best_battery_placement(&ctx, &map, &options, &[], None);
        // Build a dense cluster of overlapping (< 4 mm apart) excluded keys near the deepest region.
        let mut keys: Vec<CandidateKey> = initial
            .finalists
            .iter()
            .map(|c| battery_candidate_key(&c.battery))
            .collect();
        for dx in [0.0, 1.0, 2.0, 3.0] {
            for dy in [0.0, 1.0, 2.0] {
                if let Some(first) = initial.best.as_ref() {
                    let mut bat = first.battery.clone();
                    bat.at.x += dx;
                    bat.at.y -= dy;
                    bat.cable_exit.x += dx;
                    bat.cable_exit.y -= dy;
                    keys.push(battery_candidate_key(&bat));
                }
            }
        }
        assert!(keys.len() >= 12);

        let mut baseline_centers = None;
        let mut baseline_best = None;
        for trial in 0..16usize {
            let mut set = HashSet::new();
            let len = keys.len();
            let step = if trial % 2 == 0 { 1 } else { len - 1 };
            let start = (trial * 3) % len;
            for offset in 0..len {
                let idx = (start + offset * step) % len;
                set.insert(keys[idx]);
            }
            let centers = deterministic_excluded_centers(&set);
            let outcome =
                search_best_battery_placement_excluding(&ctx, &map, &options, &[], None, &set);
            let winner = outcome.best.map(|c| c.battery);
            if let Some(ref expected) = baseline_centers {
                assert_eq!(&centers, expected, "centers differed on trial {trial}");
            } else {
                baseline_centers = Some(centers);
            }
            if let Some(ref expected) = baseline_best {
                assert_eq!(&winner, expected, "winner differed on trial {trial}");
            } else {
                baseline_best = Some(winner);
            }
        }
    }

    #[test]
    fn flat_floor_search_avoids_overlapping_weight_bay_and_finds_clear_recessed_spot() {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 0.0;
        config.bottom_thickness = 3.0;
        // Center weight bay blocks centered placements when recess_in_floor = true.
        config.attachments.weights.push(WeightBaySpec {
            id: "center-weight".into(),
            name: "Center Weight".into(),
            exposed: false,
            width: 40.0,
            depth: 40.0,
            thickness: 1.5,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        let board = [rectangle(0.0, 0.0, 140.0, 80.0)];
        let map = KeepoutMap::from_configuration(&config);
        let ctx = test_ctx(&config, &board, &board);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 24.0,
                y: 16.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            reference_pose: Some(BatteryReferencePose {
                at: Vec2 { x: 70.0, y: 40.0 },
                angle_deg: 0.0,
                cable_exit: Vec2 { x: 84.0, y: 40.0 },
            }),
            allowed_angles_deg: Some(vec![0.0]),
            locked_local_exit: Some(Vec2 { x: 14.0, y: 0.0 }),
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: true,
            search_margin_mm: config.clearance,
            preset: None,
            allow_dimension_swap: false,
        };
        let outcome = search_best_battery_placement(&ctx, &map, &options, &[], None);
        let best = outcome
            .best
            .expect("must skip overlapping center weight and find a clear recessed pocket");
        assert!(best.fit.recessed_in_floor);
        assert!(best.fit.findings.is_empty(), "{:?}", best.fit.findings);
        assert!(
            (best.battery.at.x - 70.0).abs() > 25.0 || (best.battery.at.y - 40.0).abs() > 25.0,
            "winner must lie clear of center weight bay: {:?}",
            best.battery.at
        );
    }

    #[test]
    fn flat_floor_cnc_search_avoids_cutter_expanded_mount_and_picks_clear_spot() {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 0.0;
        config.method = PlateMethod::Cnc;
        config.bottom_thickness = 3.0;
        let mut proc =
            crate::mechanical::profiles::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        proc.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        proc.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        config.part_processes = Some(vec![proc]);
        // Mount at (70, 52.3): for centered 24x16 cell at (70, 40) with 0.3 mm clearance and
        // 1.5 mm hole radius -> edge is at 48 + 0.3 = 48.3; mount hole edge is at 52.3 - 1.5 = 50.8
        // (2.5 mm from unexpanded cell, > 0.3 mm keepout, but inside the ~0.928 mm CNC cutter expansion?
        // Place mount at y = 50.1 (radius 1.5 -> inner bore edge 48.6, 0.3 mm past unexpanded keepout 48.3
        // and inside CNC expanded pocket edge ~48.93)).
        config.mounts.push(Mount {
            id: "CNC_GUARD".into(),
            at: Vec2 { x: 70.0, y: 50.1 },
            kind: MountKind::Hole,
            hole_diameter: 3.0,
            boss_diameter: None,
            height: None,
        });
        let board = [rectangle(0.0, 0.0, 140.0, 80.0)];
        let map = KeepoutMap::from_configuration(&config);
        let mut ctx = test_ctx(&config, &board, &board);
        ctx.min_pocket_floor_mm = crate::mechanical::dfm::bottom_rules(&config)
            .map_or(1.0, |r| r.min_pocket_floor.0)
            .max(1.0);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 24.0,
                y: 16.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            reference_pose: Some(BatteryReferencePose {
                at: Vec2 { x: 70.0, y: 40.0 },
                angle_deg: 0.0,
                cable_exit: Vec2 { x: 84.0, y: 40.0 },
            }),
            allowed_angles_deg: Some(vec![0.0]),
            locked_local_exit: Some(Vec2 { x: 14.0, y: 0.0 }),
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: true,
            search_margin_mm: config.clearance,
            preset: None,
            allow_dimension_swap: false,
        };
        let blocked_at_center = solve_battery_fit(
            &ctx,
            Some(&MechanicalBattery {
                at: Vec2 { x: 70.0, y: 40.0 },
                cable_exit: Vec2 { x: 84.0, y: 40.0 },
                size: options.size,
                cable_width: options.cable_width,
                angle_deg: 0.0,
                recess_in_wedge: false,
                follow_underside: false,
                recess_in_floor: true,
                preset: None,
                placement: BatteryPlacement::Manual,
            }),
            &map,
        );
        assert!(blocked_at_center.findings.iter().any(|f| matches!(
            &f.reason,
            crate::mechanical::battery_fit::BatteryBlockReason::MountOverlap(id) if id == "CNC_GUARD"
        )));
        let outcome = search_best_battery_placement(&ctx, &map, &options, &[], None);
        let best = outcome
            .best
            .expect("must skip CNC annulus mount and pick clear recessed placement");
        assert!(best.fit.recessed_in_floor);
        assert!(best.fit.findings.is_empty(), "{:?}", best.fit.findings);
        assert!(
            (best.battery.at.y - 40.0).abs() > 1.0 || (best.battery.at.x - 70.0).abs() > 1.0,
            "winner must move away from CNC_GUARD mount: {:?}",
            best.battery.at
        );
    }

    fn under_controller_search_fixture() -> (
        ProjectDoc,
        crate::mechanical::part_mount::ResolvedPartMount,
        crate::mechanical::part_mount::UnderMcuCorridor,
    ) {
        use crate::mechanical::battery_under_controller::resolve_under_controller_mount;
        use crate::test_support::{switch_document, two_row_controller};
        let (mcu, part) = two_row_controller(
            20.0,
            30.0,
            PcbSocketPreset::FemaleHeader254,
            McuPinPreset::SquareHeaderPin,
        );
        let document = switch_document(vec![part], vec![mcu]);
        let resolved = resolve_under_controller_mount(
            &document,
            "board",
            &document.parts[0],
            &document.definitions[0],
            1.6,
        );
        assert!(resolved.is_ready());
        (
            document,
            resolved.mount.expect("mount"),
            resolved.corridor.expect("corridor"),
        )
    }

    #[test]
    fn under_controller_search_seats_centered_and_ranks_by_corridor_web() {
        let (_document, mount, corridor) = under_controller_search_fixture();
        let config = rigid_configuration("board");
        let board = [rectangle(0.0, 0.0, 60.0, 60.0)];
        let map = KeepoutMap::from_configuration(&config);
        let ctx = test_ctx(&config, &board, &board);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 10.0,
                y: 16.0,
                z: 3.0,
            },
            cable_width: Some(2.0),
            reference_pose: None,
            allowed_angles_deg: Some(vec![0.0]),
            locked_local_exit: None,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
            search_margin_mm: 0.3,
            preset: None,
            allow_dimension_swap: false,
        };
        let target = UnderControllerSearchTarget {
            part_id: "mcu",
            mount: &mount,
            corridor: &corridor,
        };
        let outcome = search_best_under_controller_placement(&ctx, &map, &options, &target, None);
        let best = outcome
            .best
            .expect("the 3 mm cell seats in the 5 mm corridor");
        assert_eq!(
            best.battery.placement,
            BatteryPlacement::UnderController {
                part_id: "mcu".into(),
            }
        );
        let (lo, hi) = points_bounds(&corridor.polygon_board);
        assert_eq!(
            best.battery.at,
            Vec2 {
                x: (lo.x + hi.x) / 2.0,
                y: (lo.y + hi.y) / 2.0,
            },
            "maximum wall web wins",
        );
        assert!(best.fit.findings.is_empty(), "{:?}", best.fit.findings);
        assert!(best.min_clearance_mm > 0.0);
        // Deterministic across runs.
        let rerun = search_best_under_controller_placement(&ctx, &map, &options, &target, None);
        assert_eq!(rerun.best.map(|ranked| ranked.battery), Some(best.battery));
        // A 6 mm cell fits nowhere in the 5 mm corridor.
        let tall = BatterySearchOptions {
            size: Vec3 {
                x: 10.0,
                y: 16.0,
                z: 6.0,
            },
            ..options
        };
        let blocked = search_best_under_controller_placement(&ctx, &map, &tall, &target, None);
        assert!(blocked.best.is_none());
        assert_eq!(blocked.stats.feasible_candidates, 0);
    }

    #[test]
    fn nonzero_origin_37_deg_search_pins_exact_bits() {
        let (_document, mount, corridor) = under_controller_search_fixture();
        let config = rigid_configuration("board");
        let board = [rectangle(13.25, 17.5, 133.25, 97.5)];
        let map = KeepoutMap::from_configuration(&config);
        let ctx = test_ctx(&config, &board, &board);
        let options = BatterySearchOptions {
            size: Vec3 {
                x: 4.0,
                y: 6.0,
                z: 2.0,
            },
            cable_width: Some(2.0),
            reference_pose: None,
            allowed_angles_deg: Some(vec![37.0]),
            locked_local_exit: None,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
            search_margin_mm: 0.3,
            preset: None,
            allow_dimension_swap: true,
        };
        let manual = search_best_battery_placement(&ctx, &map, &options, &[], None)
            .best
            .expect("manual 37 deg candidate");
        let target = UnderControllerSearchTarget {
            part_id: "mcu",
            mount: &mount,
            corridor: &corridor,
        };
        let under = search_best_under_controller_placement(&ctx, &map, &options, &target, None)
            .best
            .expect("under-controller 37 deg candidate");
        assert_eq!(manual.battery.at.x.to_bits(), 0x404aabead054beae);
        assert_eq!(manual.battery.at.y.to_bits(), 0x404cc00000000000);
        assert_eq!(manual.battery.cable_exit.x.to_bits(), 0x404c44d1913ee64f);
        assert_eq!(manual.battery.cable_exit.y.to_bits(), 0x404df42119455beb);
        assert_eq!(manual.battery.size.x.to_bits(), 0x4010000000000000);
        assert_eq!(manual.battery.size.y.to_bits(), 0x4018000000000000);
        assert_eq!(manual.battery.angle_deg.to_bits(), 0x4042800000000000);
        assert_eq!(manual.fit.enclosure_height_mm.to_bits(), 0x4027333333333333);

        assert_eq!(under.battery.at.x.to_bits(), 0x4034000000000000);
        assert_eq!(under.battery.at.y.to_bits(), 0x403f451eb851eb86);
        assert_eq!(under.battery.cable_exit.x.to_bits(), 0x40370252bf2d65cc);
        assert_eq!(under.battery.cable_exit.y.to_bits(), 0x403b46ddd6088873);
        assert_eq!(under.battery.size.x.to_bits(), 0x4010000000000000);
        assert_eq!(under.battery.size.y.to_bits(), 0x4018000000000000);
        assert_eq!(under.battery.angle_deg.to_bits(), 0x4042800000000000);
        assert_eq!(under.fit.enclosure_height_mm.to_bits(), 0x4027333333333333);
        assert_eq!(under.min_clearance_mm.to_bits(), 0x40043799c39bd60c);
    }

    #[test]
    fn under_controller_search_respects_96_solve_cap_and_dimension_swap() {
        let (_document, mount, corridor) = under_controller_search_fixture();
        let config = rigid_configuration("board");
        let board = [rectangle(0.0, 0.0, 60.0, 60.0)];
        let map = KeepoutMap::from_configuration(&config);
        let ctx = test_ctx(&config, &board, &board);
        // Only the swapped (4 x 18 -> 18 x 4? no, 18 x 4 swaps to 4 x 18) cell
        // fits the ~12.7 mm wide corridor.
        let swap_only = BatterySearchOptions {
            size: Vec3 {
                x: 18.0,
                y: 4.0,
                z: 2.0,
            },
            cable_width: Some(2.0),
            reference_pose: None,
            allowed_angles_deg: Some(vec![0.0]),
            locked_local_exit: None,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
            search_margin_mm: 0.3,
            preset: None,
            allow_dimension_swap: true,
        };
        let target = UnderControllerSearchTarget {
            part_id: "mcu",
            mount: &mount,
            corridor: &corridor,
        };
        let swapped = search_best_under_controller_placement(&ctx, &map, &swap_only, &target, None);
        let best = swapped.best.expect("dimension swap must fit corridor");
        assert_eq!(best.battery.size.x, 4.0);
        assert_eq!(best.battery.size.y, 18.0);

        let many = BatterySearchOptions {
            size: Vec3 {
                x: 4.0,
                y: 6.0,
                z: 2.0,
            },
            allowed_angles_deg: Some(vec![0.0, 15.0, 30.0, 45.0, 60.0, 90.0]),
            ..swap_only
        };
        let capped = search_best_under_controller_placement(&ctx, &map, &many, &target, None);
        assert_eq!(capped.stats.exact_solves, 96);
        assert!(capped.best.is_some());
    }
}
