//! Host-compatible Case viewer gesture math shared by the viewer and native tests.
//!
//! The `case_viewer` gesture hook owns the mounted presentation; this module is the
//! single production implementation of the pure placement math used on both targets
//! and in native tests. No runtime, signals, or DOM here.
use boardstudio_core_mechanical::geometry2d::{overlaps, polygon_within_contours};
use boardstudio_core_mechanical::mechanical::gasket::{
    StraightRailRun, apply_rail_pose, current_straight_rail_run, rail_channel_offset,
    straight_rail_runs,
};
use boardstudio_core_mechanical::mechanical::rules::{
    GASKET_SUPPORT_LENGTH_STEP_MM, is_standard_gasket_support_length,
};
use boardstudio_core_mechanical::mechanical::{
    SlopedUnderside, effective_battery_keepout, rotated_battery_exit,
};
use boardstudio_model::model::{
    Contour, MAX_COORDINATE_MM, MechanicalBattery, MechanicalGasketSupport, MechanicalGasketTrack,
    Mount, MountKind, ResolvedMagneticRail, Vec2, normalize_battery_angle_deg, polygon_contains,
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

/// Validate a discrete gasket support cut length against Core's 20 mm minimum,
/// 10 mm step, and finite coordinate bounds.
pub fn validate_gasket_support_length(length_mm: f64) -> Result<f64, String> {
    if !length_mm.is_finite()
        || length_mm > MAX_COORDINATE_MM
        || !is_standard_gasket_support_length(length_mm)
    {
        return Err("Cut length must be at least 20 mm in 10 mm increments.".to_owned());
    }
    Ok((length_mm / GASKET_SUPPORT_LENGTH_STEP_MM).round() * GASKET_SUPPORT_LENGTH_STEP_MM)
}

/// Resize one gasket support to `length_mm`, updating its linked pair when linked.
pub fn resize_gasket_support(
    length_mm: f64,
    id: &str,
    supports: &[MechanicalGasketSupport],
) -> Result<Vec<MechanicalGasketSupport>, String> {
    let valid_len = validate_gasket_support_length(length_mm)?;
    let original = supports
        .iter()
        .find(|support| support.id == id)
        .ok_or_else(|| "The selected gasket support is no longer available.".to_owned())?;
    let mut resized = original.clone();
    if (resized.length - valid_len).abs() > 1e-9 {
        resized.length = valid_len;
        resized.fit_error = None;
    }
    let mut replacements = BTreeMap::from([(id.to_owned(), resized)]);
    if !original.unlinked {
        for sibling in supports {
            if sibling.id != original.id
                && !sibling.unlinked
                && (original.pair_id.as_deref() == Some(sibling.id.as_str())
                    || sibling.pair_id.as_deref() == Some(original.id.as_str()))
            {
                let mut pair_resized = sibling.clone();
                if (pair_resized.length - valid_len).abs() > 1e-9 {
                    pair_resized.length = valid_len;
                    pair_resized.fit_error = None;
                }
                replacements.insert(pair_resized.id.clone(), pair_resized);
            }
        }
    }
    Ok(supports
        .iter()
        .map(|support| replacements.get(&support.id).unwrap_or(support).clone())
        .collect())
}

/// Move one gasket support along its track, mirroring its pair when linked.
pub fn move_gasket_support(
    point: Vec2,
    id: &str,
    supports: &[MechanicalGasketSupport],
    tracks: &[MechanicalGasketTrack],
) -> Result<Vec<MechanicalGasketSupport>, String> {
    const MIRROR_TRACK_ERROR: &str = "Mirrored partner has no matching perimeter track here — unlink this gasket to move it independently.";
    if !point.is_finite() {
        return Err("Gasket position must be finite.".to_owned());
    }
    let original = supports
        .iter()
        .find(|support| support.id == id)
        .ok_or_else(|| "The selected gasket support is no longer available.".to_owned())?;
    let moved = project_gasket(point, original, tracks)
        .ok_or_else(|| "No valid gasket perimeter track for this support.".to_owned())?;
    let mut replacements = BTreeMap::from([(id.to_owned(), moved)]);
    if let Some(pair_id) = original.pair_id.as_ref()
        && let Some(axis) = original.mirror_axis
        && !original.unlinked
    {
        let pair = supports.iter().find(|support| support.id == *pair_id).ok_or_else(|| {
            "Mirrored partner gasket support is no longer available — unlink this gasket to move it independently."
                .to_owned()
        })?;
        if !pair.unlinked {
            let moved = replacements
                .get(id)
                .ok_or_else(|| "The selected gasket support is no longer available.".to_owned())?;
            let target_x = 2.0 * axis - moved.at.x;
            let reflected = project_gasket(
                Vec2 {
                    x: target_x,
                    y: moved.at.y,
                },
                pair,
                tracks,
            )
            .ok_or_else(|| MIRROR_TRACK_ERROR.to_owned())?;
            if (reflected.at.x - target_x).hypot(reflected.at.y - moved.at.y) > 0.001 {
                return Err(MIRROR_TRACK_ERROR.to_owned());
            }
            replacements.insert(pair.id.clone(), reflected);
        }
    }
    Ok(supports
        .iter()
        .map(|support| replacements.get(&support.id).unwrap_or(support).clone())
        .collect())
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
        if (next.anchor - support.anchor).abs() > 1e-7 {
            next.fit_error = None;
        }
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

/// Whether the cell-and-cable keepout stays inside the case material and clear
/// of every opening, using Core's exact polygon overlay rather than a
/// vertex-only containment test (an edge can cross the case rim or a slot
/// without any vertex leaving the polygon).
fn battery_fits_constraints(
    battery: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    constraints: &MountMoveConstraints,
) -> bool {
    let keepout = effective_battery_keepout(battery, sloped, 0.0);
    let outer_contours: Vec<Contour> = constraints
        .outer
        .iter()
        .map(|points| Contour {
            points: points.clone(),
            hole: false,
        })
        .collect();
    let inside = polygon_within_contours(&keepout, &outer_contours);
    let hits_hole = constraints
        .holes
        .iter()
        .any(|hole| overlaps(&keepout, hole));
    inside && !hits_hole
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
    move_battery_with_plane(point, battery, None, constraints)
}

/// Translate the battery cell and its cable exit to `point` without contour clipping.
pub fn translate_battery_pose(
    point: Vec2,
    battery: &MechanicalBattery,
) -> Option<MechanicalBattery> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }
    Some(MechanicalBattery {
        at: point,
        cable_exit: Vec2 {
            x: battery.cable_exit.x + point.x - battery.at.x,
            y: battery.cable_exit.y + point.y - battery.at.y,
        },
        ..battery.clone()
    })
}

/// Move the battery cell using its 8-corner tilted XY shadow when `sloped` is active.
pub fn move_battery_with_plane(
    point: Vec2,
    battery: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    constraints: &MountMoveConstraints,
) -> Option<MechanicalBattery> {
    translate_battery_pose(point, battery)
        .filter(|moved| battery_fits_constraints(moved, sloped, constraints))
}

/// Yaw the cell toward `point` around its center, snapping magnetically to the
/// cardinal/diagonal yaws within 1.5 degrees and to whole degrees otherwise.
///
/// `start_angle_offset_deg` is the arm angle subtracted on drag start so the
/// cell does not jump to the pointer. `None` when the pointer is on the cell
/// center or the rotated keepout no longer fits the case.
pub fn rotate_battery(
    point: Vec2,
    start_angle_offset_deg: f64,
    battery: &MechanicalBattery,
    constraints: &MountMoveConstraints,
) -> Option<MechanicalBattery> {
    rotate_battery_with_plane(point, start_angle_offset_deg, battery, None, constraints)
}

/// Yaw the cell and its rigid cable exit around its center without contour clipping.
pub fn rotate_battery_pose(
    point: Vec2,
    start_angle_offset_deg: f64,
    battery: &MechanicalBattery,
) -> Option<MechanicalBattery> {
    if !point.x.is_finite() || !point.y.is_finite() || !start_angle_offset_deg.is_finite() {
        return None;
    }
    let dx = point.x - battery.at.x;
    let dy = point.y - battery.at.y;
    if dx.hypot(dy) <= 1e-6 {
        return None;
    }
    let raw = normalize_battery_angle_deg(dy.atan2(dx).to_degrees() - start_angle_offset_deg);
    let snapped = [0.0, 45.0, -45.0, 90.0, -90.0, 180.0]
        .into_iter()
        .find(|target| normalize_battery_angle_deg(raw - target).abs() <= 1.5)
        .unwrap_or_else(|| normalize_battery_angle_deg(raw.round()));
    let cable_exit = rotated_battery_exit(battery, snapped);
    Some(MechanicalBattery {
        angle_deg: snapped,
        cable_exit,
        ..battery.clone()
    })
}

/// Yaw the battery cell using its 8-corner tilted XY shadow when `sloped` is active.
pub fn rotate_battery_with_plane(
    point: Vec2,
    start_angle_offset_deg: f64,
    battery: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    constraints: &MountMoveConstraints,
) -> Option<MechanicalBattery> {
    rotate_battery_pose(point, start_angle_offset_deg, battery)
        .filter(|rotated| battery_fits_constraints(rotated, sloped, constraints))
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
    let runs = straight_rail_runs(&rail.region_id, tracks);
    if runs.is_empty() {
        return None;
    }
    let min_wall = min_wall_mm.max(0.0);
    let channel_offset = rail_channel_offset(rail);
    let fits_length = |run: &StraightRailRun| run.span + 1e-6 >= rail.length + 2.0 * min_wall;
    let has_fitting_run = runs.iter().any(fits_length);
    let mut best: Option<(f64, &StraightRailRun, f64)> = None;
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
    let runs = straight_rail_runs(&rail.region_id, tracks);
    let (run, _) = current_straight_rail_run(rail, &runs)?;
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
    let runs = straight_rail_runs(&rail.region_id, tracks);
    let (run, s) = current_straight_rail_run(rail, &runs)?;
    let min_wall = min_wall_mm.max(0.0);
    let min_len = min_segment_length_mm.max(rail.channel_width).max(0.1);
    let max_len = (run.span - 2.0 * min_wall).max(min_len);
    let clamped_len = length_mm.clamp(min_len, max_len);
    let half = (clamped_len / 2.0 + min_wall).min(run.span / 2.0);
    let clamped_s = s.clamp(half, run.span - half);
    apply_rail_pose(rail, run, clamped_s, clamped_len, rail_channel_offset(rail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_core_mechanical::mechanical::gasket::magnetic_rail_disc_centers;
    use boardstudio_model::model::{MagneticRailProfile, Mount, MountKind, Vec2};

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
            angle_deg: 0.0,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: boardstudio_model::model::BatteryPlacement::Manual,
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

    fn free_battery() -> MechanicalBattery {
        MechanicalBattery {
            cable_width: Some(2.0),
            size: boardstudio_model::model::Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            at: Vec2 { x: 50.0, y: 50.0 },
            cable_exit: Vec2 { x: 67.0, y: 50.0 },
            angle_deg: 0.0,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: boardstudio_model::model::BatteryPlacement::Manual,
        }
    }

    fn point_at(battery: &MechanicalBattery, angle_deg: f64) -> Vec2 {
        let radians = angle_deg.to_radians();
        Vec2 {
            x: battery.at.x + 30.0 * radians.cos(),
            y: battery.at.y + 30.0 * radians.sin(),
        }
    }

    #[test]
    fn battery_move_rejects_an_opening_edge_crossing_without_vertex_containment() {
        let slot = MountMoveConstraints {
            outer: vec![outer()],
            holes: vec![vec![
                Vec2 { x: 0.0, y: 45.0 },
                Vec2 { x: 100.0, y: 45.0 },
                Vec2 { x: 100.0, y: 47.0 },
                Vec2 { x: 0.0, y: 47.0 },
            ]],
        };
        // The slot cuts through the keepout while its own vertices sit outside
        // it and no keepout vertex lies inside the slot: only edge intersection
        // catches this, not a vertex-only containment test.
        assert!(move_battery(Vec2 { x: 50.0, y: 50.0 }, &free_battery(), &slot).is_none());
        assert!(move_battery(Vec2 { x: 50.0, y: 20.0 }, &free_battery(), &slot).is_some());
    }

    #[test]
    fn battery_rotation_snaps_to_whole_degrees_and_cardinal_diagonals() {
        let battery = free_battery();
        let fine = rotate_battery(point_at(&battery, 10.4), 0.0, &battery, &constraints())
            .expect("a fine yaw fits");
        assert!((fine.angle_deg - 10.0).abs() < 1e-9);
        for (raw, expected) in [
            (44.2, 45.0),
            (-44.2, -45.0),
            (0.8, 0.0),
            (90.8, 90.0),
            (-89.2, -90.0),
            (179.0, 180.0),
        ] {
            let rotated = rotate_battery(point_at(&battery, raw), 0.0, &battery, &constraints())
                .unwrap_or_else(|| panic!("{raw} degrees fits"));
            assert!(
                (rotated.angle_deg - expected).abs() < 1e-9,
                "{raw} -> {}",
                rotated.angle_deg
            );
        }
    }

    #[test]
    fn battery_rotation_carries_the_cable_exit_and_rejects_blocked_orientations() {
        let battery = free_battery();
        let rotated = rotate_battery(point_at(&battery, 90.0), 0.0, &battery, &constraints())
            .expect("a free cell turns a quarter turn");
        assert!((rotated.angle_deg - 90.0).abs() < 1e-9);
        assert!((rotated.cable_exit.x - 50.0).abs() < 1e-9);
        assert!((rotated.cable_exit.y - 67.0).abs() < 1e-9);
        assert!((rotated.at.x - battery.at.x).abs() < 1e-9);
        assert!((rotated.at.y - battery.at.y).abs() < 1e-9);

        // The cell center offers no lever arm.
        assert!(rotate_battery(battery.at, 0.0, &battery, &constraints()).is_none());
        // A cell near the bottom edge cannot turn 90 degrees without leaving the case.
        let near_edge = MechanicalBattery {
            at: Vec2 { x: 30.0, y: 12.0 },
            cable_exit: Vec2 { x: 47.0, y: 12.0 },
            ..battery.clone()
        };
        assert!(
            rotate_battery(Vec2 { x: 30.0, y: 42.0 }, 0.0, &near_edge, &constraints()).is_none()
        );
    }

    #[test]
    fn battery_rotation_subtracts_the_start_angle_offset() {
        let battery = free_battery();
        let rotated = rotate_battery(point_at(&battery, 90.0), 45.0, &battery, &constraints())
            .expect("the offset keeps the turn inside the case");
        assert!((rotated.angle_deg - 45.0).abs() < 1e-9);
    }

    #[test]
    fn move_battery_with_plane_rejects_sloped_uphill_overhang_past_case_edge() {
        // Cell is 20x10x10 mm; flat half-width is 10 mm so center at x=89.5 stays
        // inside [0, 100]. Under +20 deg tenting, the uphill top corner overhangs
        // past x=100, so sloped drag rejects while flat drag allows.
        let cell = MechanicalBattery {
            size: boardstudio_model::model::Vec3 {
                x: 20.0,
                y: 10.0,
                z: 10.0,
            },
            at: Vec2 { x: 50.0, y: 50.0 },
            cable_exit: Vec2 { x: 50.0, y: 44.0 },
            follow_underside: true,
            ..free_battery()
        };
        let sloped = SlopedUnderside::from_tilt_angles(
            0.0,
            20.0,
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 100.0, y: 100.0 },
            0.0,
        )
        .expect("20 deg tenting");
        let target = Vec2 { x: 89.5, y: 50.0 };
        assert!(move_battery(target, &cell, &constraints()).is_some());
        assert!(move_battery_with_plane(target, &cell, Some(&sloped), &constraints()).is_none());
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
            disc_centers: magnetic_rail_disc_centers(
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
    fn disc_array_rail_slide_keeps_disc_pitch() {
        let rail = test_rail(MagneticRailProfile::DiscArray { spacing_mm: 8.0 });
        let target = Vec2 { x: 58.0, y: 63.6 };
        let moved =
            move_magnetic_rail(target, &rail, &rect_tracks(), 1.0).expect("slide on top run");

        assert_eq!(rail.disc_centers[1].x, 60.0);
        assert_eq!(moved.disc_centers.len(), 3);
        assert_eq!(moved.disc_centers[1], target);
        for pair in moved.disc_centers.windows(2) {
            assert_eq!(pair[0].x - pair[1].x, 8.0);
            assert_eq!(pair[0].y, pair[1].y);
        }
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
    }

    #[test]
    fn resize_gasket_support_validates_increments_and_preserves_mirror_link() {
        let s1 = MechanicalGasketSupport {
            id: "left:0".into(),
            region_id: "region-1".into(),
            outline_key: "outline-1".into(),
            at: Vec2 { x: 25.0, y: 0.0 },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: 1.0 },
            anchor: 0.25,
            length: 30.0,
            width: 3.0,
            z: 0.0,
            thickness: 2.0,
            placement: None,
            fit_error: Some("old error".into()),
            pair_id: Some("right:0".into()),
            mirror_axis: Some(50.0),
            unlinked: false,
        };
        let s2 = MechanicalGasketSupport {
            id: "right:0".into(),
            at: Vec2 { x: 75.0, y: 0.0 },
            anchor: 0.75,
            pair_id: Some("left:0".into()),
            ..s1.clone()
        };

        for bad in [f64::NAN, f64::INFINITY, -10.0, 0.0, 10.0, 15.0, 25.0, 1e9] {
            assert!(
                resize_gasket_support(bad, "left:0", &[s1.clone(), s2.clone()]).is_err(),
                "expected {bad} mm to fail validation"
            );
        }

        let linked = resize_gasket_support(40.0, "left:0", &[s1.clone(), s2.clone()])
            .expect("valid linked resize");
        assert_eq!(linked[0].length, 40.0);
        assert_eq!(linked[1].length, 40.0);
        assert!(linked[0].fit_error.is_none());
        assert!(linked[1].fit_error.is_none());

        let mut unlinked_s1 = s1;
        unlinked_s1.unlinked = true;
        let mut unlinked_s2 = s2;
        unlinked_s2.unlinked = true;
        let unlinked = resize_gasket_support(20.0, "left:0", &[unlinked_s1, unlinked_s2])
            .expect("valid unlinked resize");
        assert_eq!(unlinked[0].length, 20.0);
        assert_eq!(unlinked[1].length, 30.0);
    }

    #[test]
    fn move_gasket_support_reports_mirror_track_mismatch_and_allows_unlinked_move() {
        let mut left = MechanicalGasketSupport {
            id: "left:0".into(),
            region_id: "left-region".into(),
            outline_key: "outline-1".into(),
            at: Vec2 { x: 25.0, y: 0.0 },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: 1.0 },
            anchor: 0.25,
            length: 20.0,
            width: 3.0,
            z: 0.0,
            thickness: 2.0,
            placement: None,
            fit_error: None,
            pair_id: Some("right:0".into()),
            mirror_axis: Some(50.0),
            unlinked: false,
        };
        let mut right = MechanicalGasketSupport {
            id: "right:0".into(),
            region_id: "right-region".into(),
            at: Vec2 { x: 75.0, y: 0.0 },
            anchor: 0.75,
            pair_id: Some("left:0".into()),
            ..left.clone()
        };
        // Right track stops at x = 80, so moving left to x = 10 mirrors to x = 90 (off track).
        let tracks = vec![
            MechanicalGasketTrack {
                region_id: "left-region".into(),
                start: Vec2 { x: 0.0, y: 0.0 },
                end: Vec2 { x: 40.0, y: 0.0 },
                start_anchor: 0.0,
                end_anchor: 1.0,
            },
            MechanicalGasketTrack {
                region_id: "right-region".into(),
                start: Vec2 { x: 60.0, y: 0.0 },
                end: Vec2 { x: 80.0, y: 0.0 },
                start_anchor: 0.0,
                end_anchor: 1.0,
            },
        ];

        let err = move_gasket_support(
            Vec2 { x: 10.0, y: 0.0 },
            "left:0",
            &[left.clone(), right.clone()],
            &tracks,
        )
        .expect_err("linked mirror mismatch must fail");
        assert!(err.contains("Mirrored partner"), "{err}");
        assert!(err.contains("unlink"), "{err}");

        let missing_err = move_gasket_support(
            Vec2 { x: 10.0, y: 0.0 },
            "left:0",
            std::slice::from_ref(&left),
            &tracks,
        )
        .expect_err("missing mirror partner must fail");
        assert!(missing_err.contains("no longer available"), "{missing_err}");

        left.unlinked = true;
        right.unlinked = true;
        let unlinked =
            move_gasket_support(Vec2 { x: 10.0, y: 0.0 }, "left:0", &[left, right], &tracks)
                .expect("unlinked move succeeds independently");
        assert!((unlinked[0].at.x - 10.0).abs() < 1e-6);
        assert!((unlinked[1].at.x - 75.0).abs() < 1e-6);
    }
}
