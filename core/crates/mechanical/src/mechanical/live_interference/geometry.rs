use super::lowering::{
    Lowered, LoweredShape, finite_point, is_self_or_pair, lower, support_points, valid_band,
};
use super::*;
use crate::geometry2d::*;
use crate::mechanical::keepouts::{KeepoutKind, edge_distance, mount_radius, mount_z_band};
use boardstudio_contracts::polygon_contains;

/// Z-overlap epsilon, matching `Keepout::intersects_z_range`.
const Z_EPSILON: f64 = 1e-6;
/// Peer-mount spacing beyond touching, matching `move_case_mount`.
const MOUNT_PEER_GAP_MM: f64 = 0.5;

fn z_overlaps(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.1 - Z_EPSILON && a.1 > b.0 + Z_EPSILON
}

fn z_overlap_mid(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0.max(b.0) + a.1.min(b.1)) / 2.0
}

pub(super) fn centroid(points: &[Vec2]) -> Vec2 {
    let mut sum = Vec2 { x: 0.0, y: 0.0 };
    for point in points {
        sum = add(sum, *point);
    }
    if points.is_empty() {
        sum
    } else {
        scale(sum, 1.0 / points.len() as f64)
    }
}

fn closest_on_segment(point: Vec2, from: Vec2, to: Vec2) -> Vec2 {
    let edge = Vec2 {
        x: to.x - from.x,
        y: to.y - from.y,
    };
    let length_sq = edge.x * edge.x + edge.y * edge.y;
    if length_sq <= 0.0 {
        return from;
    }
    let t =
        (((point.x - from.x) * edge.x + (point.y - from.y) * edge.y) / length_sq).clamp(0.0, 1.0);
    add(from, scale(edge, t))
}

/// Closest point on a closed ring to `point`, with its distance.
fn closest_on_ring(ring: &[Vec2], point: Vec2) -> (Vec2, f64) {
    let mut best = (point, f64::INFINITY);
    for (from, to) in ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .take(ring.len())
    {
        let candidate = closest_on_segment(point, *from, *to);
        let gap = distance(point, candidate);
        if gap < best.1 {
            best = (candidate, gap);
        }
    }
    best
}

/// Signed gap between two footprints plus a marker anchor: positive when
/// disjoint (closest-approach distance), negative when overlapping
/// (approximate penetration, `-min_edge_distance_to_boundary`), zero when
/// touching. Exact for circle pairs; documented approximation otherwise.
pub(super) fn signed_gap(
    a_points: &[Vec2],
    a_circle: Option<(Vec2, f64)>,
    b_points: &[Vec2],
    b_circle: Option<(Vec2, f64)>,
) -> (f64, Vec2) {
    if let (Some((a_at, a_radius)), Some((b_at, b_radius))) = (a_circle, b_circle) {
        let center_distance = distance(a_at, b_at);
        let gap = center_distance - (a_radius + b_radius);
        let marker = if center_distance > 1e-12 {
            let direction = scale(
                Vec2 {
                    x: b_at.x - a_at.x,
                    y: b_at.y - a_at.y,
                },
                1.0 / center_distance,
            );
            let a_edge = add(a_at, scale(direction, a_radius));
            let b_edge = add(b_at, scale(direction, -b_radius));
            scale(add(a_edge, b_edge), 0.5)
        } else {
            a_at
        };
        return (gap, marker);
    }
    if let Some((at, radius)) = a_circle {
        let (closest, to_boundary) = closest_on_ring(b_points, at);
        let gap = if polygon_contains(b_points, at) {
            -(to_boundary + radius)
        } else {
            to_boundary - radius
        };
        return (gap, closest);
    }
    if let Some((at, radius)) = b_circle {
        let (closest, to_boundary) = closest_on_ring(a_points, at);
        let gap = if polygon_contains(a_points, at) {
            -(to_boundary + radius)
        } else {
            to_boundary - radius
        };
        return (gap, closest);
    }
    let mut closest_pair = (centroid(a_points), centroid(b_points));
    let mut ring_gap = f64::INFINITY;
    for vertex in a_points {
        let (closest, gap) = closest_on_ring(b_points, *vertex);
        if gap < ring_gap {
            ring_gap = gap;
            closest_pair = (*vertex, closest);
        }
    }
    for vertex in b_points {
        let (closest, gap) = closest_on_ring(a_points, *vertex);
        if gap < ring_gap {
            ring_gap = gap;
            closest_pair = (closest, *vertex);
        }
    }
    let marker = scale(add(closest_pair.0, closest_pair.1), 0.5);
    let inside_a: Vec<Vec2> = a_points
        .iter()
        .copied()
        .filter(|point| polygon_contains(b_points, *point))
        .collect();
    let inside_b: Vec<Vec2> = b_points
        .iter()
        .copied()
        .filter(|point| polygon_contains(a_points, *point))
        .collect();
    // Fast disjoint path: separated rings with no containment cannot overlap.
    if inside_a.is_empty() && inside_b.is_empty() && ring_gap > 0.0 {
        return (ring_gap, marker);
    }
    // Overlap is decided by area, separately from depth: `polygon_contains`
    // counts on-boundary vertices as inside, so shared-edge overlaps would
    // otherwise measure zero depth and read as touching/clear.
    if !overlaps(a_points, b_points) {
        return (ring_gap, marker);
    }
    // Overlapping (positive area): never return a non-negative gap. Depth is
    // measured from strictly interior vertices only; on-boundary vertices
    // (depth ~0) are ignored.
    let mut penetration = f64::INFINITY;
    let mut deepest = marker;
    for (vertices, ring) in [(&inside_a, b_points), (&inside_b, a_points)] {
        for vertex in vertices {
            let depth = edge_distance(ring, *vertex);
            if depth > 1e-9 && depth < penetration {
                penetration = depth;
                deepest = *vertex;
            }
        }
    }
    if !penetration.is_finite() {
        // Shared-edge overlap/containment or a pure edge crossing: fall back
        // to centroid depth when a centroid lies strictly inside.
        for (points, ring) in [(a_points, b_points), (b_points, a_points)] {
            let centre = centroid(points);
            if polygon_contains(ring, centre) {
                let depth = edge_distance(ring, centre);
                if depth > 1e-9 && depth < penetration {
                    penetration = depth;
                    deepest = centre;
                }
            }
        }
    }
    if !penetration.is_finite() {
        // Every sample lies on the boundary (e.g. a full-height strip
        // overlap): report a small negative epsilon, never a clear gap.
        penetration = 1e-6;
    }
    (-penetration, deepest)
}

/// Red/amber classification shared by every check group: overlap is always
/// red; a shortfall is red except where `amber_shortfall` downgrades it
/// (courtyard-only keepouts per §6.2, walls, and siblings).
fn classify(gap: f64, required: f64, amber_shortfall: bool) -> Option<(f64, bool)> {
    if gap < 0.0 {
        Some((required - gap, false))
    } else if gap < required {
        if amber_shortfall {
            Some((-gap, true))
        } else {
            Some((required - gap, false))
        }
    } else {
        None
    }
}

fn blocker_kind(kind: KeepoutKind, is_mount_owner: bool) -> LiveBlockerKind {
    match kind {
        KeepoutKind::SwitchCutout | KeepoutKind::SwitchHousing | KeepoutKind::SwitchPin => {
            LiveBlockerKind::Switch
        }
        KeepoutKind::HotswapSocket => LiveBlockerKind::HotswapSocket,
        KeepoutKind::ComponentBody | KeepoutKind::ModuleVolume => LiveBlockerKind::Component,
        KeepoutKind::Stabilizer => LiveBlockerKind::Stabilizer,
        KeepoutKind::BatteryAndCable => LiveBlockerKind::Battery,
        KeepoutKind::PortAccessCorridor => LiveBlockerKind::Port,
        KeepoutKind::KeycapEnvelope => LiveBlockerKind::KeycapEnvelope,
        KeepoutKind::ExistingHardware => {
            if is_mount_owner {
                LiveBlockerKind::SiblingMount
            } else {
                LiveBlockerKind::Component
            }
        }
    }
}

/// Group 1: snapshot keepouts.
fn check_keepouts(
    snapshot: &LiveClearanceSnapshot,
    lowered: &Lowered,
    hits: &mut Vec<LiveInterference>,
) {
    for shape in &lowered.shapes {
        for entry in &snapshot.keepouts {
            if lowered.ignore_owners.contains(&entry.owner)
                || (shape.ignore_keycap && entry.kind == KeepoutKind::KeycapEnvelope)
                || !z_overlaps(shape.z_band, entry.z_range)
            {
                continue;
            }
            let is_mount_owner = snapshot
                .mounts
                .iter()
                .any(|(mount, _)| mount.id == entry.owner);
            // Mount hardware is reported once, by the sibling group.
            if entry.kind == KeepoutKind::ExistingHardware && is_mount_owner {
                continue;
            }
            // The battery/cable envelope already includes its clearance margin.
            let required = if entry.kind == KeepoutKind::BatteryAndCable {
                0.0
            } else {
                shape.required
            };
            let (shape_min, shape_max) = shape.bounds;
            let (entry_min, entry_max) = entry.bounds;
            let dx = (shape_min.x - entry_max.x).max(entry_min.x - shape_max.x);
            let dy = (shape_min.y - entry_max.y).max(entry_min.y - shape_max.y);
            if dx.max(dy) > required && dx.hypot(dy) > required {
                continue;
            }
            let (gap, marker) =
                signed_gap(&shape.points, shape.circle, &entry.points, entry.circle);
            let Some((deficit_mm, near)) = classify(gap, required, entry.courtyard_only) else {
                continue;
            };
            hits.push(LiveInterference {
                target_id: lowered.target_id.clone(),
                blocker_id: if entry.owner.is_empty() {
                    match entry.kind {
                        KeepoutKind::PortAccessCorridor => "port".into(),
                        _ => "keepout".into(),
                    }
                } else {
                    entry.owner.clone()
                },
                kind: blocker_kind(entry.kind, is_mount_owner),
                deficit_mm,
                near,
                marker_pose: MarkerPose {
                    at: marker,
                    z: z_overlap_mid(shape.z_band, entry.z_range),
                },
            });
        }
    }
}

/// Whether the footprint crosses any solid ring of `contours`, returning an
/// approximate outside penetration and marker when it does.
fn wall_crossing(shape: &LoweredShape, contours: &[Contour]) -> Option<(f64, Vec2)> {
    let mut penetration = 0.0_f64;
    let mut marker = centroid(&shape.points);
    let mut crossed = false;
    for vertex in &shape.points {
        if !inside_outline(*vertex, contours) {
            crossed = true;
            let outside = contours
                .iter()
                .filter(|contour| !contour.hole)
                .map(|contour| edge_distance(&contour.points, *vertex))
                .fold(f64::INFINITY, f64::min);
            if outside.is_finite() && outside >= penetration {
                penetration = outside;
                marker = *vertex;
            }
        }
    }
    if !crossed {
        // All vertices inside can still bridge a concave wall or a corner.
        let bridges = shape
            .points
            .iter()
            .zip(shape.points.iter().cycle().skip(1))
            .take(shape.points.len())
            .any(|(from, to)| {
                contours
                    .iter()
                    .filter(|contour| !contour.hole)
                    .any(|contour| {
                        contour
                            .points
                            .iter()
                            .zip(contour.points.iter().cycle().skip(1))
                            .take(contour.points.len())
                            .any(|(wall_from, wall_to)| {
                                segments_cross(*from, *to, *wall_from, *wall_to)
                            })
                    })
            });
        if bridges {
            let depth = shape
                .points
                .iter()
                .map(|vertex| {
                    contours
                        .iter()
                        .filter(|contour| !contour.hole)
                        .map(|contour| edge_distance(&contour.points, *vertex))
                        .fold(f64::INFINITY, f64::min)
                })
                .fold(f64::INFINITY, f64::min);
            return Some((if depth.is_finite() { depth } else { 0.0 }, marker));
        }
        return None;
    }
    Some((penetration, marker))
}

/// Remaining wall inside `outer`: the minimum footprint-to-wall distance.
/// Corner hits fall out of the tessellated corner arc distance directly.
fn wall_margin(shape: &LoweredShape, outer: &[Contour]) -> (f64, Vec2) {
    let mut margin = f64::INFINITY;
    let mut marker = centroid(&shape.points);
    for contour in outer.iter().filter(|contour| !contour.hole) {
        let (gap, at) = if let Some((center, radius)) = shape.circle {
            let (closest, to_wall) = closest_on_ring(&contour.points, center);
            (to_wall - radius, closest)
        } else {
            let mut ring_gap = f64::INFINITY;
            let mut ring_at = marker;
            for vertex in &shape.points {
                let (closest, gap) = closest_on_ring(&contour.points, *vertex);
                if gap < ring_gap {
                    ring_gap = gap;
                    ring_at = closest;
                }
            }
            for vertex in &contour.points {
                let (closest, gap) = closest_on_ring(&shape.points, *vertex);
                if gap < ring_gap {
                    ring_gap = gap;
                    ring_at = closest;
                }
            }
            (ring_gap, ring_at)
        };
        if gap < margin {
            margin = gap;
            marker = at;
        }
    }
    (margin, marker)
}

/// Group 2: outer walls/corners, interior holes, and (for batteries, whose
/// compiler check requires containment) the base PCB rings. Walls span the
/// full stack, so this group applies no Z band.
fn check_walls(
    snapshot: &LiveClearanceSnapshot,
    lowered: &Lowered,
    target: &DragTarget,
    hits: &mut Vec<LiveInterference>,
) {
    let Some(shape) = lowered.shapes.first() else {
        return;
    };
    let z_mid = (shape.z_band.0 + shape.z_band.1) / 2.0;
    let push_wall = |blocker_id: &str, gap: f64, marker: Vec2, hits: &mut Vec<LiveInterference>| {
        if let Some((deficit_mm, near)) = classify(gap, lowered.wall_required, true) {
            hits.push(LiveInterference {
                target_id: lowered.target_id.clone(),
                blocker_id: blocker_id.into(),
                kind: LiveBlockerKind::CaseWall,
                deficit_mm,
                near,
                marker_pose: MarkerPose {
                    at: marker,
                    z: z_mid,
                },
            });
        }
    };
    if !snapshot.outer.is_empty() {
        if let Some((penetration, marker)) = wall_crossing(shape, &snapshot.outer) {
            push_wall("case-wall", -penetration, marker, hits);
        } else {
            let (margin, marker) = wall_margin(shape, &snapshot.outer);
            if margin.is_finite() {
                push_wall("case-wall", margin, marker, hits);
            }
        }
    }
    for hole in &snapshot.holes {
        let (gap, marker) = signed_gap(&shape.points, shape.circle, hole, None);
        push_wall("case-hole", gap, marker, hits);
    }
    if matches!(target, DragTarget::Battery { .. })
        && !snapshot.base_rings.is_empty()
        && let Some((penetration, marker)) = wall_crossing(shape, &snapshot.base_rings)
    {
        push_wall("case-wall", -penetration, marker, hits);
    }
}

/// Along-track end gap for two supports sharing a snapshot track, when their
/// anchors both fall on it. Zero-length tracks are ignored.
fn track_end_gap(
    snapshot: &LiveClearanceSnapshot,
    a: &MechanicalGasketSupport,
    b: &MechanicalGasketSupport,
) -> Option<f64> {
    let track = snapshot.tracks.iter().find(|track| {
        track.region_id == a.region_id
            && a.region_id == b.region_id
            && a.anchor.is_finite()
            && b.anchor.is_finite()
            && track.start_anchor <= track.end_anchor
            && a.anchor >= track.start_anchor
            && a.anchor <= track.end_anchor
            && b.anchor >= track.start_anchor
            && b.anchor <= track.end_anchor
    })?;
    let axis = Vec2 {
        x: track.end.x - track.start.x,
        y: track.end.y - track.start.y,
    };
    let track_length = distance(track.start, track.end);
    if !track_length.is_finite() || track_length <= 1e-9 {
        return None;
    }
    let direction = scale(axis, 1.0 / track_length);
    let along =
        |at: Vec2| (at.x - track.start.x) * direction.x + (at.y - track.start.y) * direction.y;
    Some((along(a.at) - along(b.at)).abs() - (a.length + b.length) / 2.0)
}

/// Group 3: sibling mounts, gasket supports, and (fallback) battery.
fn check_siblings(
    snapshot: &LiveClearanceSnapshot,
    lowered: &Lowered,
    target: &DragTarget,
    hits: &mut Vec<LiveInterference>,
) {
    let Some(shape) = lowered.shapes.first() else {
        return;
    };
    let target_mount_id = match target {
        DragTarget::Mount { mount, .. } => Some(mount.id.as_str()),
        _ => None,
    };
    for (mount, collection) in &snapshot.mounts {
        if target_mount_id == Some(mount.id.as_str()) || lowered.ignore_owners.contains(&mount.id) {
            continue;
        }
        let Some(radius) = mount_radius(mount) else {
            continue;
        };
        if !finite_point(mount.at) {
            continue;
        }
        let band = mount_z_band(
            mount,
            mount_top(snapshot, mount, *collection),
            snapshot.stack_range,
        );
        let Some(band) = valid_band(band) else {
            continue;
        };
        if !z_overlaps(shape.z_band, band) {
            continue;
        }
        // Both circles resolve analytically inside `signed_gap`, which never
        // reads the polygon points; skip the dead 32-gon allocation.
        let (gap, marker) = signed_gap(&shape.points, shape.circle, &[], Some((mount.at, radius)));
        let required = if target_mount_id.is_some() {
            MOUNT_PEER_GAP_MM
        } else {
            snapshot.clearance
        };
        if let Some((deficit_mm, near)) = classify(gap, required, true) {
            hits.push(LiveInterference {
                target_id: lowered.target_id.clone(),
                blocker_id: mount.id.clone(),
                kind: LiveBlockerKind::SiblingMount,
                deficit_mm,
                near,
                marker_pose: MarkerPose {
                    at: marker,
                    z: z_overlap_mid(shape.z_band, band),
                },
            });
        }
    }
    let target_support = match target {
        DragTarget::GasketSupport { support } => Some(support),
        _ => None,
    };
    for sibling in &snapshot.supports {
        if target_support.is_some_and(|support| is_self_or_pair(support, sibling))
            || lowered.ignore_owners.contains(&sibling.id)
        {
            continue;
        }
        let Some(points) = support_points(snapshot, sibling) else {
            continue;
        };
        let Some(band) = valid_band((sibling.z, sibling.z + sibling.thickness)) else {
            continue;
        };
        if !z_overlaps(shape.z_band, band) {
            continue;
        }
        let (mut gap, marker) = signed_gap(&shape.points, shape.circle, &points, None);
        if let Some(support) = target_support
            && let Some(end_gap) = track_end_gap(snapshot, support, sibling)
        {
            gap = gap.min(end_gap);
        }
        let required = if target_support.is_some() {
            SUPPORT_END_GAP_MM
        } else {
            snapshot.clearance
        };
        if let Some((deficit_mm, near)) = classify(gap, required, true) {
            hits.push(LiveInterference {
                target_id: lowered.target_id.clone(),
                blocker_id: sibling.id.clone(),
                kind: LiveBlockerKind::SiblingGasket,
                deficit_mm,
                near,
                marker_pose: MarkerPose {
                    at: marker,
                    z: z_overlap_mid(shape.z_band, band),
                },
            });
        }
    }
    // The battery normally participates as a snapshot keepout; only fall back
    // to the sibling placement when no such keepout was built.
    if !matches!(target, DragTarget::Battery { .. })
        && !lowered.ignore_owners.iter().any(|id| id == "battery")
        && let Some(battery) = &snapshot.battery
        && !snapshot
            .keepouts
            .iter()
            .any(|entry| entry.kind == KeepoutKind::BatteryAndCable)
    {
        let band = (snapshot.pcb_bottom - battery.size.z, snapshot.pcb_bottom);
        if valid_band(band).is_some() && z_overlaps(shape.z_band, band) {
            let points =
                crate::mechanical::part_geometry::battery_keepout(battery, snapshot.clearance);
            if is_finite_polygon(&points) {
                let (gap, marker) = signed_gap(&shape.points, shape.circle, &points, None);
                if let Some((deficit_mm, near)) = classify(gap, 0.0, true) {
                    hits.push(LiveInterference {
                        target_id: lowered.target_id.clone(),
                        blocker_id: "battery".into(),
                        kind: LiveBlockerKind::Battery,
                        deficit_mm,
                        near,
                        marker_pose: MarkerPose {
                            at: marker,
                            z: z_overlap_mid(shape.z_band, band),
                        },
                    });
                }
            }
        }
    }
}

pub(super) fn evaluate(
    snapshot: &LiveClearanceSnapshot,
    target: &DragTarget,
    extra_ignore: &[String],
) -> Vec<LiveInterference> {
    let Some(mut lowered) = lower(snapshot, target) else {
        return Vec::new();
    };
    lowered.ignore_owners.extend(extra_ignore.iter().cloned());
    let mut hits = Vec::new();
    check_keepouts(snapshot, &lowered, &mut hits);
    check_walls(snapshot, &lowered, target, &mut hits);
    check_siblings(snapshot, &lowered, target, &mut hits);
    hits.retain(|hit| hit.deficit_mm.is_finite() && finite_point(hit.marker_pose.at));
    hits.sort_by(|a, b| {
        b.deficit_mm
            .total_cmp(&a.deficit_mm)
            .then_with(|| a.blocker_id.cmp(&b.blocker_id))
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
    let mut deduped: Vec<LiveInterference> = Vec::with_capacity(hits.len());
    for hit in hits {
        if !deduped.iter().any(|kept: &LiveInterference| {
            kept.target_id == hit.target_id
                && kept.blocker_id == hit.blocker_id
                && kept.kind == hit.kind
        }) {
            deduped.push(hit);
        }
    }
    deduped.truncate(MAX_LIVE_HITS);
    deduped
}
