//! Host-compatible Case viewer gesture math shared by the viewer and native tests.
//!
//! The `case_viewer` gesture hook owns the mounted presentation; this module is the
//! single production implementation of the pure placement math used on both targets
//! and in native tests. No runtime, signals, or DOM here.
use boardstudio_core_mechanical::mechanical::battery_keepout;
use boardstudio_model::model::{
    MagneticRailProfile, MechanicalBattery, MechanicalGasketSupport, MechanicalGasketTrack, Mount,
    MountKind, ResolvedMagneticRail, Vec2, polygon_contains,
};
use std::collections::BTreeMap;

/// Closed outer contours plus interior holes a mount must respect.
#[derive(Clone, Debug)]
pub struct MountMoveConstraints {
    pub outer: Vec<Vec<Vec2>>,
    pub holes: Vec<Vec<Vec2>>,
}

/// Whether two gasket support sets place every support identically.
pub fn supports_equal_positions(
    a: &[MechanicalGasketSupport],
    b: &[MechanicalGasketSupport],
) -> bool {
    a.len() == b.len()
        && a.iter().all(|support| {
            b.iter()
                .find(|candidate| candidate.id == support.id)
                .is_some_and(|candidate| (support.anchor - candidate.anchor).abs() <= 1e-7)
        })
}

/// Move one gasket support along its track, mirroring its pair when linked.
pub fn move_gasket_support(
    point: Vec2,
    id: &str,
    supports: &[MechanicalGasketSupport],
    tracks: &[MechanicalGasketTrack],
) -> Option<Vec<MechanicalGasketSupport>> {
    let original = supports.iter().find(|support| support.id == id)?;
    let moved = project_gasket(point, original, tracks)?;
    let mut replacements = BTreeMap::from([(id.to_owned(), moved)]);
    if let Some(pair_id) = original.pair_id.as_ref()
        && let Some(axis) = original.mirror_axis
        && !original.unlinked
    {
        let pair = supports.iter().find(|support| support.id == *pair_id)?;
        if !pair.unlinked {
            let moved = replacements.get(id)?;
            let reflected = project_gasket(
                Vec2 {
                    x: 2.0 * axis - moved.at.x,
                    y: moved.at.y,
                },
                pair,
                tracks,
            )?;
            if (reflected.at.x - (2.0 * axis - moved.at.x)).hypot(reflected.at.y - moved.at.y)
                > 0.001
            {
                return None;
            }
            replacements.insert(pair.id.clone(), reflected);
        }
    }
    Some(
        supports
            .iter()
            .map(|support| replacements.get(&support.id).unwrap_or(support).clone())
            .collect(),
    )
}

/// Project one support onto its closest track segment.
pub fn project_gasket(
    point: Vec2,
    support: &MechanicalGasketSupport,
    tracks: &[MechanicalGasketTrack],
) -> Option<MechanicalGasketSupport> {
    let mut best = None;
    let mut best_distance = f64::INFINITY;
    for track in tracks
        .iter()
        .filter(|track| track.region_id == support.region_id)
    {
        let dx = track.end.x - track.start.x;
        let dy = track.end.y - track.start.y;
        let length_squared = dx * dx + dy * dy;
        if length_squared <= f64::EPSILON {
            continue;
        }
        let length = length_squared.sqrt();
        let t = (((point.x - track.start.x) * dx + (point.y - track.start.y) * dy)
            / length_squared)
            .clamp(0.0, 1.0);
        let at = Vec2 {
            x: track.start.x + t * dx,
            y: track.start.y + t * dy,
        };
        let distance = (point.x - at.x).hypot(point.y - at.y);
        if distance >= best_distance {
            continue;
        }
        best_distance = distance;
        let mut next = support.clone();
        next.at = at;
        next.anchor = track.start_anchor + t * (track.end_anchor - track.start_anchor);
        next.tangent = Vec2 {
            x: dx / length,
            y: dy / length,
        };
        next.normal = Vec2 {
            x: dy / length,
            y: -dx / length,
        };
        best = Some(next);
    }
    best
}

/// Move one mount when the point respects the case edge, openings, and peers.
pub fn move_case_mount(
    point: Vec2,
    id: &str,
    mounts: &[Mount],
    constraints: &MountMoveConstraints,
) -> Option<Vec<Mount>> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }
    let original = mounts.iter().find(|mount| mount.id == id)?;
    let radius = mount_radius(original);
    let margin = radius + 0.5;
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    if !constraints
        .outer
        .iter()
        .any(|outer| polygon_contains(outer, point) && edge_distance(point, outer) >= margin)
    {
        return None;
    }
    if constraints
        .holes
        .iter()
        .any(|hole| polygon_contains(hole, point) || edge_distance(point, hole) < margin)
    {
        return None;
    }
    if mounts.iter().any(|other| {
        if other.id == id {
            return false;
        }
        let other_radius = mount_radius(other);
        !other_radius.is_finite()
            || other_radius <= 0.0
            || (point.x - other.at.x).hypot(point.y - other.at.y) < radius + other_radius + 0.5
    }) {
        return None;
    }
    Some(
        mounts
            .iter()
            .map(|mount| {
                if mount.id == id {
                    let mut moved = mount.clone();
                    moved.at = point;
                    moved
                } else {
                    mount.clone()
                }
            })
            .collect(),
    )
}

/// Move the battery cell to `point`, carrying its cable exit along, when the moved
/// cell-and-cable keepout stays inside one outer contour and clear of openings.
///
/// Keepout interference (switch sockets, components) is checked by resolution
/// after the commit, not here.
pub fn move_battery(
    point: Vec2,
    battery: &MechanicalBattery,
    constraints: &MountMoveConstraints,
) -> Option<MechanicalBattery> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }
    let moved = MechanicalBattery {
        at: point,
        cable_exit: Vec2 {
            x: battery.cable_exit.x + point.x - battery.at.x,
            y: battery.cable_exit.y + point.y - battery.at.y,
        },
        ..battery.clone()
    };
    let keepout = battery_keepout(&moved, 0.0);
    let overlaps = |polygon: &[Vec2]| {
        polygon
            .iter()
            .any(|point| polygon_contains(&keepout, *point))
            || keepout
                .iter()
                .any(|point| polygon_contains(polygon, *point))
    };
    let inside = constraints.outer.iter().any(|outer| {
        keepout.iter().all(|point| polygon_contains(outer, *point))
            && !outer.iter().any(|point| polygon_contains(&keepout, *point))
    });
    (inside && !constraints.holes.iter().any(|hole| overlaps(hole))).then_some(moved)
}

/// Mount keep-out radius from its kind and diameters.
pub fn mount_radius(mount: &Mount) -> f64 {
    if mount.kind == MountKind::Boss {
        mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0
    } else {
        mount.hole_diameter / 2.0
    }
}

/// Shortest distance from a point to a closed polygon.
pub fn edge_distance(point: Vec2, polygon: &[Vec2]) -> f64 {
    let mut nearest = f64::INFINITY;
    for index in 0..polygon.len() {
        let a = &polygon[index];
        let b = &polygon[(index + 1) % polygon.len()];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length = dx * dx + dy * dy;
        let t = if length > 0.0 {
            (((point.x - a.x) * dx + (point.y - a.y) * dy) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        nearest = nearest.min((point.x - a.x - t * dx).hypot(point.y - a.y - t * dy));
    }
    nearest
}

const STRAIGHT_RUN_TOLERANCE_MM: f64 = 0.1;

#[derive(Clone, Debug)]
struct RailRun {
    points: Vec<Vec2>,
    start_anchor: f64,
    end_anchor: f64,
    span: f64,
}

impl RailRun {
    fn basis(&self) -> Option<(Vec2, Vec2, Vec2, f64)> {
        let start = *self.points.first()?;
        let end = *self.points.last()?;
        let length = (end.x - start.x).hypot(end.y - start.y);
        if !length.is_finite() || length <= 1e-6 || !self.span.is_finite() || self.span <= 1e-6 {
            return None;
        }
        let tangent = Vec2 {
            x: (end.x - start.x) / length,
            y: (end.y - start.y) / length,
        };
        let normal = Vec2 {
            x: tangent.y,
            y: -tangent.x,
        };
        Some((start, tangent, normal, length))
    }
}

fn merge_rail_runs(a: &RailRun, b: &RailRun) -> Option<RailRun> {
    let start = *a.points.first()?;
    let end = *b.points.last()?;
    let length = (end.x - start.x).hypot(end.y - start.y);
    if !length.is_finite() || length < 1e-6 {
        return None;
    }
    let tangent = Vec2 {
        x: (end.x - start.x) / length,
        y: (end.y - start.y) / length,
    };
    let points: Vec<_> = a
        .points
        .iter()
        .chain(b.points.iter().skip(1))
        .copied()
        .collect();
    if points.iter().any(|p| {
        let x = p.x - start.x;
        let y = p.y - start.y;
        (x * tangent.y - y * tangent.x).abs() > STRAIGHT_RUN_TOLERANCE_MM
            || x * tangent.x + y * tangent.y < -1e-6
            || x * tangent.x + y * tangent.y > length + 1e-6
    }) {
        return None;
    }
    Some(RailRun {
        points,
        start_anchor: a.start_anchor,
        end_anchor: b.end_anchor,
        span: a.span + b.span,
    })
}

fn rail_runs(region_id: &str, tracks: &[MechanicalGasketTrack]) -> Vec<RailRun> {
    let mut runs: Vec<RailRun> = Vec::new();
    for track in tracks.iter().filter(|track| track.region_id == region_id) {
        let span = (track.end.x - track.start.x).hypot(track.end.y - track.start.y);
        if !span.is_finite() || span <= 1e-6 {
            continue;
        }
        let run = RailRun {
            points: vec![track.start, track.end],
            start_anchor: track.start_anchor,
            end_anchor: track.end_anchor,
            span,
        };
        match runs.last().and_then(|last| merge_rail_runs(last, &run)) {
            Some(joined) => {
                runs.pop();
                runs.push(joined);
            }
            None => runs.push(run),
        }
    }
    if runs.len() > 1 {
        let first = &runs[0];
        let wrapped = RailRun {
            points: first.points.clone(),
            start_anchor: first.start_anchor + 1.0,
            end_anchor: first.end_anchor + 1.0,
            span: first.span,
        };
        if let Some(joined) = runs.last().and_then(|last| merge_rail_runs(last, &wrapped)) {
            runs.remove(0);
            runs.pop();
            runs.push(joined);
        }
    }
    runs
}

/// Disc pocket centers along a magnetic rail matching `gasket::internal::magnetic_rails`.
pub fn disc_centers_for(
    channel_center: Vec2,
    tangent: Vec2,
    length: f64,
    channel_width: f64,
    profile: MagneticRailProfile,
) -> Vec<Vec2> {
    match profile {
        MagneticRailProfile::Bar { .. } => Vec::new(),
        MagneticRailProfile::DiscArray { spacing_mm } => {
            if !length.is_finite()
                || !channel_width.is_finite()
                || !spacing_mm.is_finite()
                || length + 1e-9 < channel_width
                || spacing_mm <= 1e-9
            {
                return Vec::new();
            }
            let count = (((length - channel_width + 1e-9) / spacing_mm).floor() as usize) + 1;
            (0..count)
                .map(|index| {
                    let offset = (index as f64 - (count as f64 - 1.0) / 2.0) * spacing_mm;
                    Vec2 {
                        x: channel_center.x + tangent.x * offset,
                        y: channel_center.y + tangent.y * offset,
                    }
                })
                .collect()
        }
    }
}

fn rail_channel_offset(rail: &ResolvedMagneticRail) -> f64 {
    (rail.channel_center.x - rail.at.x) * rail.normal.x
        + (rail.channel_center.y - rail.at.y) * rail.normal.y
}

fn apply_rail_pose(
    rail: &ResolvedMagneticRail,
    run: &RailRun,
    s: f64,
    length: f64,
    channel_offset: f64,
) -> Option<ResolvedMagneticRail> {
    let (start, tangent, normal, line_len) = run.basis()?;
    let frac = (s / run.span).clamp(0.0, 1.0);
    let line_s = frac * line_len;
    let at = Vec2 {
        x: start.x + tangent.x * line_s,
        y: start.y + tangent.y * line_s,
    };
    let channel_center = Vec2 {
        x: at.x + normal.x * channel_offset,
        y: at.y + normal.y * channel_offset,
    };
    let anchor = (run.start_anchor + (run.end_anchor - run.start_anchor) * frac).rem_euclid(1.0);
    let mut next = rail.clone();
    next.anchor = anchor;
    next.at = at;
    next.channel_center = channel_center;
    next.tangent = tangent;
    next.normal = normal;
    next.length = length;
    next.disc_centers = disc_centers_for(
        channel_center,
        tangent,
        length,
        next.channel_width,
        next.profile,
    );
    Some(next)
}

fn current_rail_run<'a>(
    rail: &ResolvedMagneticRail,
    runs: &'a [RailRun],
) -> Option<(&'a RailRun, f64)> {
    let mut best: Option<(f64, &'a RailRun, f64)> = None;
    for run in runs {
        let Some((start, tangent, _, line_len)) = run.basis() else {
            continue;
        };
        let aligned = (tangent.x * rail.tangent.x + tangent.y * rail.tangent.y).abs() > 1.0 - 1e-3;
        let dx = rail.at.x - start.x;
        let dy = rail.at.y - start.y;
        let s_line = (dx * tangent.x + dy * tangent.y).clamp(0.0, line_len);
        let proj = Vec2 {
            x: start.x + tangent.x * s_line,
            y: start.y + tangent.y * s_line,
        };
        let dist =
            (rail.at.x - proj.x).hypot(rail.at.y - proj.y) + if aligned { 0.0 } else { 1000.0 };
        let s = s_line / line_len * run.span;
        if best.is_none_or(|(best_dist, ..)| dist < best_dist) {
            best = Some((dist, run, s));
        }
    }
    best.map(|(_, run, s)| (run, s))
}

/// Move one magnetic rail along straight perimeter runs, clamping ends away from
/// corners and updating `anchor`, `at`, `channel_center`, `tangent`, `normal`,
/// and `disc_centers`.
pub fn move_magnetic_rail(
    point: Vec2,
    rail: &ResolvedMagneticRail,
    tracks: &[MechanicalGasketTrack],
    min_wall_mm: f64,
) -> Option<ResolvedMagneticRail> {
    if !point.is_finite() || !rail.length.is_finite() || rail.length <= 0.0 {
        return None;
    }
    let runs = rail_runs(&rail.region_id, tracks);
    if runs.is_empty() {
        return None;
    }
    let min_wall = min_wall_mm.max(0.0);
    let channel_offset = rail_channel_offset(rail);
    let fits_length = |run: &RailRun| run.span + 1e-6 >= rail.length + 2.0 * min_wall;
    let has_fitting_run = runs.iter().any(fits_length);
    let mut best: Option<(f64, &RailRun, f64)> = None;
    for run in runs
        .iter()
        .filter(|run| !has_fitting_run || fits_length(run))
    {
        let Some((start, tangent, normal, line_len)) = run.basis() else {
            continue;
        };
        let margin = (rail.length / 2.0 + min_wall).min(run.span / 2.0);
        let s_raw = ((point.x - start.x) * tangent.x + (point.y - start.y) * tangent.y) / line_len
            * run.span;
        let s = s_raw.clamp(margin, run.span - margin);
        let line_s = (s / run.span) * line_len;
        let at_cand = Vec2 {
            x: start.x + tangent.x * line_s,
            y: start.y + tangent.y * line_s,
        };
        let ch_cand = Vec2 {
            x: at_cand.x + normal.x * channel_offset,
            y: at_cand.y + normal.y * channel_offset,
        };
        let dist = (point.x - at_cand.x)
            .hypot(point.y - at_cand.y)
            .min((point.x - ch_cand.x).hypot(point.y - ch_cand.y));
        if best.is_none_or(|(best_dist, ..)| dist < best_dist) {
            best = Some((dist, run, s));
        }
    }
    let (_, run, s) = best?;
    apply_rail_pose(rail, run, s, rail.length, channel_offset)
}

/// Valid `(min_mm, max_mm, current_mm)` rail length bounds on its current straight run.
pub fn rail_length_bounds(
    rail: &ResolvedMagneticRail,
    tracks: &[MechanicalGasketTrack],
    min_segment_length_mm: f64,
    min_wall_mm: f64,
) -> Option<(f64, f64, f64)> {
    let runs = rail_runs(&rail.region_id, tracks);
    let (run, _) = current_rail_run(rail, &runs)?;
    let min_len = min_segment_length_mm.max(rail.channel_width).max(0.1);
    let max_len = (run.span - 2.0 * min_wall_mm.max(0.0)).max(min_len);
    Some((min_len, max_len, rail.length))
}

/// Resize a magnetic rail clamped to its straight run bounds, shifting its center
/// minimally when needed so both ends stay clear of corners.
pub fn resize_magnetic_rail(
    rail: &ResolvedMagneticRail,
    length_mm: f64,
    tracks: &[MechanicalGasketTrack],
    min_segment_length_mm: f64,
    min_wall_mm: f64,
) -> Option<ResolvedMagneticRail> {
    if !length_mm.is_finite() || length_mm <= 0.0 {
        return None;
    }
    let runs = rail_runs(&rail.region_id, tracks);
    let (run, s) = current_rail_run(rail, &runs)?;
    let min_wall = min_wall_mm.max(0.0);
    let min_len = min_segment_length_mm.max(rail.channel_width).max(0.1);
    let max_len = (run.span - 2.0 * min_wall).max(min_len);
    let clamped_len = length_mm.clamp(min_len, max_len);
    let half = (clamped_len / 2.0 + min_wall).min(run.span / 2.0);
    let clamped_s = s.clamp(half, run.span - half);
    apply_rail_pose(rail, run, clamped_s, clamped_len, rail_channel_offset(rail))
}

fn subtract_intervals(mut base: Vec<(f64, f64)>, blocked: &[(f64, f64)]) -> Vec<(f64, f64)> {
    if blocked.is_empty() {
        return base;
    }
    let mut sorted = blocked.to_vec();
    sorted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(sorted.len());
    for (s, e) in sorted {
        if !s.is_finite() || !e.is_finite() || e <= s {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && s <= last.1 + 1e-9
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }
    for (bs, be) in merged {
        let mut next = Vec::with_capacity(base.len() + 1);
        for (a, b) in base {
            if be <= a + 1e-9 || bs >= b - 1e-9 {
                next.push((a, b));
            } else {
                if bs > a + 1e-9 {
                    next.push((a, bs));
                }
                if be < b - 1e-9 {
                    next.push((be, b));
                }
            }
        }
        base = next;
    }
    base
}

/// Project an obstacle interval `(center, half_along)` on the same region onto
/// `rail`'s current straight run when it lies on the same side.
pub fn blocked_span_on_rail_run(
    rail: &ResolvedMagneticRail,
    tracks: &[MechanicalGasketTrack],
    obstacle_at: Vec2,
    obstacle_tangent: Vec2,
    half_along: f64,
    pad: f64,
) -> Option<(f64, f64)> {
    let runs = rail_runs(&rail.region_id, tracks);
    let (run, _) = current_rail_run(rail, &runs)?;
    let (start, tangent, normal, line_len) = run.basis()?;
    if (obstacle_tangent.x * tangent.x + obstacle_tangent.y * tangent.y).abs() < 1.0 - 1e-3 {
        return None;
    }
    let dx = obstacle_at.x - start.x;
    let dy = obstacle_at.y - start.y;
    let perp = (dx * normal.x + dy * normal.y).abs();
    if perp > rail.land_width + 2.0 {
        return None;
    }
    let s_mid = (dx * tangent.x + dy * tangent.y) / line_len * run.span;
    let s0 = s_mid - half_along - pad;
    let s1 = s_mid + half_along + pad;
    (s1 > 0.0 && s0 < run.span).then_some((s0, s1))
}

/// Expand a magnetic rail to fill the clear span along its current straight run.
pub fn fill_rail_run(
    rail: &ResolvedMagneticRail,
    tracks: &[MechanicalGasketTrack],
    min_segment_length_mm: f64,
    min_wall_mm: f64,
    blocked_spans: &[(f64, f64)],
) -> Option<ResolvedMagneticRail> {
    let runs = rail_runs(&rail.region_id, tracks);
    let (run, s) = current_rail_run(rail, &runs)?;
    let min_wall = min_wall_mm.max(0.0);
    let min_len = min_segment_length_mm.max(rail.channel_width).max(0.1);
    let max_run_len = (run.span - 2.0 * min_wall).max(min_len);
    let clear = subtract_intervals(vec![(min_wall, run.span - min_wall)], blocked_spans);
    let (a, b) = clear
        .iter()
        .copied()
        .filter(|(a, b)| b - a + 1e-6 >= min_len && s >= *a - 1e-6 && s <= *b + 1e-6)
        .max_by(|(a0, b0), (a1, b1)| (b0 - a0).total_cmp(&(b1 - a1)))
        .or_else(|| {
            clear
                .iter()
                .copied()
                .filter(|(a, b)| b - a + 1e-6 >= min_len)
                .min_by(|(a0, b0), (a1, b1)| {
                    let d0 = if s < *a0 {
                        *a0 - s
                    } else if s > *b0 {
                        s - *b0
                    } else {
                        0.0
                    };
                    let d1 = if s < *a1 {
                        *a1 - s
                    } else if s > *b1 {
                        s - *b1
                    } else {
                        0.0
                    };
                    d0.total_cmp(&d1)
                })
        })?;
    let filled_len = (b - a).clamp(min_len, max_run_len);
    let half = (filled_len / 2.0 + min_wall).min(run.span / 2.0);
    let center_s = ((a + b) / 2.0).clamp(half, run.span - half);
    apply_rail_pose(rail, run, center_s, filled_len, rail_channel_offset(rail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::{Mount, MountKind, Vec2};

    fn outer() -> Vec<Vec2> {
        vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 100.0, y: 0.0 },
            Vec2 { x: 100.0, y: 100.0 },
            Vec2 { x: 0.0, y: 100.0 },
        ]
    }

    fn constraints() -> MountMoveConstraints {
        MountMoveConstraints {
            outer: vec![outer()],
            holes: vec![],
        }
    }

    fn mount(id: &str, x: f64, y: f64) -> Mount {
        Mount {
            id: id.into(),
            at: Vec2 { x, y },
            kind: MountKind::Boss,
            hole_diameter: 2.0,
            boss_diameter: Some(4.0),
            height: Some(5.0),
        }
    }

    #[test]
    fn valid_mount_move_updates_only_the_dragged_mount() {
        let mounts = vec![mount("mount-1", 20.0, 20.0), mount("mount-2", 80.0, 80.0)];
        let moved = move_case_mount(
            Vec2 { x: 30.0, y: 30.0 },
            "mount-1",
            &mounts,
            &constraints(),
        )
        .expect("interior point respects the edge");
        assert_eq!(moved[0].at, Vec2 { x: 30.0, y: 30.0 });
        assert_eq!(moved[1].at, Vec2 { x: 80.0, y: 80.0 });
    }

    #[test]
    fn mount_move_rejects_outside_collisions_and_nonfinite_points() {
        let mounts = vec![mount("mount-1", 20.0, 20.0), mount("mount-2", 30.0, 30.0)];
        // Outside the 100x100 outer contour.
        assert!(
            move_case_mount(
                Vec2 { x: 200.0, y: 200.0 },
                "mount-1",
                &mounts,
                &constraints()
            )
            .is_none()
        );
        // Overlapping the peer mount (radius 2 + 2 + 0.5 keep-out).
        assert!(
            move_case_mount(
                Vec2 { x: 31.0, y: 30.0 },
                "mount-1",
                &mounts,
                &constraints()
            )
            .is_none()
        );
        // Non-finite drag points never move.
        assert!(
            move_case_mount(
                Vec2 {
                    x: f64::NAN,
                    y: 30.0
                },
                "mount-1",
                &mounts,
                &constraints()
            )
            .is_none()
        );
    }

    fn battery() -> MechanicalBattery {
        MechanicalBattery {
            cable_width: Some(2.0),
            size: boardstudio_model::model::Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            at: Vec2 { x: 30.0, y: 30.0 },
            cable_exit: Vec2 { x: 47.0, y: 30.0 },
            preset: None,
        }
    }

    #[test]
    fn battery_move_carries_the_exit_and_rejects_the_edge_and_openings() {
        let moved = move_battery(Vec2 { x: 50.0, y: 60.0 }, &battery(), &constraints())
            .expect("an interior move is accepted");
        assert_eq!(moved.at, Vec2 { x: 50.0, y: 60.0 });
        assert_eq!(moved.cable_exit, Vec2 { x: 67.0, y: 60.0 });
        assert_eq!(moved.size, battery().size);
        // The cable exit would cross the right edge.
        assert!(move_battery(Vec2 { x: 85.0, y: 50.0 }, &battery(), &constraints()).is_none());
        assert!(
            move_battery(
                Vec2 {
                    x: f64::NAN,
                    y: 50.0
                },
                &battery(),
                &constraints()
            )
            .is_none()
        );
        let opening = MountMoveConstraints {
            outer: vec![outer()],
            holes: vec![vec![
                Vec2 { x: 45.0, y: 55.0 },
                Vec2 { x: 55.0, y: 55.0 },
                Vec2 { x: 55.0, y: 65.0 },
                Vec2 { x: 45.0, y: 65.0 },
            ]],
        };
        assert!(move_battery(Vec2 { x: 50.0, y: 60.0 }, &battery(), &opening).is_none());
        assert!(move_battery(Vec2 { x: 30.0, y: 20.0 }, &battery(), &opening).is_some());
    }

    #[test]
    fn gasket_projection_snaps_to_its_region_track() {
        let support = MechanicalGasketSupport {
            id: "gasket-1".into(),
            region_id: "region-1".into(),
            outline_key: "outline-1".into(),
            at: Vec2 { x: 0.0, y: 0.0 },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: 1.0 },
            anchor: 0.0,
            length: 10.0,
            width: 3.0,
            z: 0.0,
            thickness: 2.0,
            placement: None,
            fit_error: None,
            pair_id: None,
            mirror_axis: None,
            unlinked: false,
        };
        let tracks = vec![MechanicalGasketTrack {
            region_id: "region-1".into(),
            start: Vec2 { x: 0.0, y: 0.0 },
            end: Vec2 { x: 100.0, y: 0.0 },
            start_anchor: 0.0,
            end_anchor: 1.0,
        }];
        let moved = move_gasket_support(Vec2 { x: 30.0, y: 5.0 }, "gasket-1", &[support], &tracks)
            .expect("nearby point projects onto the track");
        assert!((moved[0].at.x - 30.0).abs() < 1e-9);
        assert!((moved[0].at.y).abs() < 1e-9);
        // Other regions do not attract the support.
        let other = vec![MechanicalGasketTrack {
            region_id: "region-2".into(),
            start: Vec2 { x: 0.0, y: 0.0 },
            end: Vec2 { x: 100.0, y: 0.0 },
            start_anchor: 0.0,
            end_anchor: 1.0,
        }];
        assert!(project_gasket(Vec2 { x: 30.0, y: 5.0 }, &moved[0], &other).is_none());
    }

    fn test_rail(profile: MagneticRailProfile) -> ResolvedMagneticRail {
        ResolvedMagneticRail {
            id: "r1".into(),
            region_id: "region-1".into(),
            outline_key: "outline-1".into(),
            anchor: 0.65,
            at: Vec2 { x: 60.0, y: 60.0 },
            channel_center: Vec2 { x: 60.0, y: 63.6 },
            tangent: Vec2 { x: -1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: 1.0 },
            length: 20.0,
            channel_width: 3.2,
            pocket_depth: 2.1,
            land_width: 5.2,
            lower_z_band: (-1.1, 1.0),
            upper_z_band: (1.0, 3.1),
            profile,
            disc_centers: disc_centers_for(
                Vec2 { x: 60.0, y: 63.6 },
                Vec2 { x: -1.0, y: 0.0 },
                20.0,
                3.2,
                profile,
            ),
            placement: None,
            pair_id: None,
            mirror_axis: None,
            unlinked: false,
            fit_error: None,
        }
    }

    fn rect_tracks() -> Vec<MechanicalGasketTrack> {
        vec![
            MechanicalGasketTrack {
                region_id: "region-1".into(),
                start: Vec2 { x: 0.0, y: 0.0 },
                end: Vec2 { x: 100.0, y: 0.0 },
                start_anchor: 0.0,
                end_anchor: 0.30,
            },
            MechanicalGasketTrack {
                region_id: "region-1".into(),
                start: Vec2 { x: 100.0, y: 0.0 },
                end: Vec2 { x: 100.0, y: 60.0 },
                start_anchor: 0.30,
                end_anchor: 0.50,
            },
            MechanicalGasketTrack {
                region_id: "region-1".into(),
                start: Vec2 { x: 100.0, y: 60.0 },
                end: Vec2 { x: 50.0, y: 60.0 },
                start_anchor: 0.50,
                end_anchor: 0.65,
            },
            MechanicalGasketTrack {
                region_id: "region-1".into(),
                start: Vec2 { x: 50.0, y: 60.0 },
                end: Vec2 { x: 0.0, y: 60.0 },
                start_anchor: 0.65,
                end_anchor: 0.80,
            },
            MechanicalGasketTrack {
                region_id: "region-1".into(),
                start: Vec2 { x: 0.0, y: 60.0 },
                end: Vec2 { x: 0.0, y: 0.0 },
                start_anchor: 0.80,
                end_anchor: 1.0,
            },
        ]
    }

    #[test]
    fn move_resize_and_fill_magnetic_rail_respect_merged_runs_and_recompute_discs() {
        let tracks = rect_tracks();
        let rail = test_rail(MagneticRailProfile::DiscArray { spacing_mm: 6.0 });
        assert_eq!(rail.disc_centers.len(), 3);

        // Collinear top segments (100->50 + 50->0) merge into one 100 mm run;
        // dragging near left corner clamps s inside [11.0, 89.0] -> x = 11.0 and updates disc_centers.
        let moved = move_magnetic_rail(Vec2 { x: 4.0, y: 63.6 }, &rail, &tracks, 1.0)
            .expect("clamped along merged top run");
        assert!((moved.at.x - 11.0).abs() < 1e-6);
        assert!((moved.at.y - 60.0).abs() < 1e-6);
        assert!((moved.channel_center.y - 63.6).abs() < 1e-6);
        assert!((moved.disc_centers[1].x - 11.0).abs() < 1e-6);
        assert!((moved.disc_centers[1].y - 63.6).abs() < 1e-6);

        // Dragging onto right vertical run switches tangent/normal and disc alignment.
        let right = move_magnetic_rail(Vec2 { x: 103.6, y: 30.0 }, &rail, &tracks, 1.0)
            .expect("switches to right vertical run");
        assert!((right.at.x - 100.0).abs() < 1e-6);
        assert!((right.at.y - 30.0).abs() < 1e-6);
        assert!((right.channel_center.x - 103.6).abs() < 1e-6);
        assert!((right.tangent.y - 1.0).abs() < 1e-6);
        assert!((right.normal.x - 1.0).abs() < 1e-6);
        assert!((right.disc_centers[0].x - 103.6).abs() < 1e-6);

        // Bounds on merged 100 mm top run with 1 mm min_wall -> [15.0, 98.0].
        let (min_len, max_len, curr_len) =
            rail_length_bounds(&moved, &tracks, 15.0, 1.0).expect("bounds");
        assert!((min_len - 15.0).abs() < 1e-6);
        assert!((max_len - 98.0).abs() < 1e-6);
        assert!((curr_len - 20.0).abs() < 1e-6);

        // Resize clamps and shifts center away from left corner so ends stay inside [1, 99].
        let resized = resize_magnetic_rail(&moved, 40.0, &tracks, 15.0, 1.0).expect("resize");
        assert!((resized.length - 40.0).abs() < 1e-6);
        assert!((resized.at.x - 21.0).abs() < 1e-6);
        assert_eq!(resized.disc_centers.len(), 7);

        // Fill run without obstacles expands to 98.0 centered at x = 50.0.
        let filled = fill_rail_run(&moved, &tracks, 15.0, 1.0, &[]).expect("fill full run");
        assert!((filled.length - 98.0).abs() < 1e-6);
        assert!((filled.at.x - 50.0).abs() < 1e-6);

        // Fill run with a blocked span [0, 30] fills clear [30, 99] -> length 69 centered at x = 35.5.
        let filled_clear =
            fill_rail_run(&moved, &tracks, 15.0, 1.0, &[(0.0, 30.0)]).expect("fill clear span");
        assert!((filled_clear.length - 69.0).abs() < 1e-6);
        assert!((filled_clear.at.x - 35.5).abs() < 1e-6);
    }
}
