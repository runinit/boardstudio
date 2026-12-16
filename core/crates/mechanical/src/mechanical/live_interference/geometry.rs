use super::lowering::{
    Lowered, LoweredShape, circle_shape, gasket_tower_shape, is_self_or_pair, lower, lower_rail,
    magnet_pocket_geometry, rail_channel_footprint, shape, support_points, tadpole_pin_geometry,
    valid_band,
};
use super::types::{
    BLOCKER_CLOSURE_SITE, BLOCKER_POCKET_FLOOR, BLOCKER_POCKET_ROOF, BLOCKER_RAIL_DISCS,
    BLOCKER_RAIL_LENGTH, BLOCKER_RAIL_RUN, DragTarget, LiveBlockerKind, LiveClearanceSnapshot,
    LiveInterference, MAX_LIVE_HITS, MarkerPose, SUPPORT_END_GAP_MM, is_magnet_mount,
    magnetic_min_wall, mount_z_band_for_snapshot,
};
use crate::geometry2d::*;
use crate::mechanical::keepouts::{KeepoutKind, mount_radius};
use crate::model::*;
use boardstudio_contracts::polygon_contains;
use boardstudio_model::mechanical::change::MountCollection;

/// Z-overlap epsilon, matching `Keepout::intersects_z_range`.
const Z_EPSILON: f64 = 1e-6;
/// Minimum magnetic rail length epsilon, matching compiler `magnetic_rails.rs`.
const RAIL_LENGTH_EPSILON: f64 = 1e-9;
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
        let (closest, to_boundary) = closest_point_on_ring(b_points, at);
        let gap = if polygon_contains(b_points, at) {
            -(to_boundary + radius)
        } else {
            to_boundary - radius
        };
        return (gap, closest);
    }
    if let Some((at, radius)) = b_circle {
        let (closest, to_boundary) = closest_point_on_ring(a_points, at);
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
        let (closest, gap) = closest_point_on_ring(b_points, *vertex);
        if gap < ring_gap {
            ring_gap = gap;
            closest_pair = (*vertex, closest);
        }
    }
    for vertex in b_points {
        let (closest, gap) = closest_point_on_ring(a_points, *vertex);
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
    // Crossing strips can overlap even when neither ring contains a vertex.
    if inside_a.is_empty()
        && inside_b.is_empty()
        && bounds_min_distance(points_bounds(a_points), points_bounds(b_points)) > 0.0
    {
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
            let depth = point_ring_distance(*vertex, ring);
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
                let depth = point_ring_distance(centre, ring);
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

pub(super) fn blocker_kind(kind: KeepoutKind, is_mount_owner: bool) -> LiveBlockerKind {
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

pub(super) fn normalized_keepout_blocker_id(owner: &str, kind: KeepoutKind) -> String {
    if owner.is_empty() {
        match kind {
            KeepoutKind::PortAccessCorridor => "port".into(),
            _ => "keepout".into(),
        }
    } else {
        owner.to_owned()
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
            let ignored_entry = if entry.kind == KeepoutKind::BatteryAndCable {
                lowered.ignore_battery_keepout
            } else {
                lowered.ignore_owners.contains(&entry.owner)
            };
            if ignored_entry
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
            if bounds_min_distance(shape.bounds, entry.bounds) > required {
                continue;
            }
            let (gap, marker) =
                signed_gap(&shape.points, shape.circle, &entry.points, entry.circle);
            let Some((deficit_mm, near)) = classify(gap, required, entry.courtyard_only) else {
                continue;
            };
            hits.push(LiveInterference {
                target_id: lowered.target_id.clone(),
                blocker_id: normalized_keepout_blocker_id(&entry.owner, entry.kind),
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
                .map(|contour| point_ring_distance(*vertex, &contour.points))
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
                        .map(|contour| point_ring_distance(*vertex, &contour.points))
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
            let (closest, to_wall) = closest_point_on_ring(&contour.points, center);
            (to_wall - radius, closest)
        } else {
            let mut ring_gap = f64::INFINITY;
            let mut ring_at = marker;
            for vertex in &shape.points {
                let (closest, gap) = closest_point_on_ring(&contour.points, *vertex);
                if gap < ring_gap {
                    ring_gap = gap;
                    ring_at = closest;
                }
            }
            for vertex in &contour.points {
                let (closest, gap) = closest_point_on_ring(&shape.points, *vertex);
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

/// Structural wall boundary for mounts/lands/battery: the preserved
/// skeleton, excluding the overlap sliding gap. Bare fixtures fall back to
/// the exterior (flush behavior).
fn wall_contours(snapshot: &LiveClearanceSnapshot) -> &[Contour] {
    if snapshot.structural.is_empty() {
        &snapshot.outer
    } else {
        &snapshot.structural
    }
}

/// Group 2: structural walls/corners, interior holes, and (for batteries,
/// whose compiler check requires containment) the base PCB rings. Walls span
/// the full stack, so this group applies no Z band. The exterior shroud feeds
/// only the `CaseExterior` overall-dimensions flag, never the wall boundary.
fn check_walls(
    snapshot: &LiveClearanceSnapshot,
    lowered: &Lowered,
    target: &DragTarget,
    hits: &mut Vec<LiveInterference>,
) {
    let magnetic = magnetic_target(snapshot, target);
    let shapes = if magnetic.is_some() {
        &lowered.shapes[..]
    } else {
        lowered.shapes.get(..1).unwrap_or(&[])
    };
    let exterior = magnetic
        .is_some_and(|(_, at)| !snapshot.outer.is_empty() && !inside_outline(at, &snapshot.outer));
    for shape in shapes {
        let z_mid = (shape.z_band.0 + shape.z_band.1) / 2.0;
        let push_wall =
            |blocker_id: &str, gap: f64, marker: Vec2, hits: &mut Vec<LiveInterference>| {
                if let Some((deficit_mm, near)) = classify(gap, lowered.wall_required, true) {
                    hits.push(LiveInterference {
                        target_id: lowered.target_id.clone(),
                        blocker_id: blocker_id.into(),
                        kind: if exterior && blocker_id == "case-wall" {
                            LiveBlockerKind::CaseExterior
                        } else {
                            LiveBlockerKind::CaseWall
                        },
                        deficit_mm,
                        near,
                        marker_pose: MarkerPose {
                            at: marker,
                            z: z_mid,
                        },
                    });
                }
            };
        let walls = wall_contours(snapshot);
        if !walls.is_empty() {
            if let Some((penetration, marker)) = wall_crossing(shape, walls) {
                push_wall("case-wall", -penetration, marker, hits);
            } else {
                let (margin, marker) = wall_margin(shape, walls);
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

pub(super) fn magnetic_target<'a>(
    snapshot: &LiveClearanceSnapshot,
    target: &'a DragTarget,
) -> Option<(&'a str, Vec2)> {
    match target {
        DragTarget::MagneticRail { rail } => Some((&rail.id, rail.channel_center)),
        DragTarget::Mount { mount, collection } if is_magnet_mount(snapshot, *collection) => {
            Some((&mount.id, mount.at))
        }
        _ => None,
    }
}

fn magnetic_hit(
    target_id: &str,
    blocker_id: &str,
    kind: LiveBlockerKind,
    deficit_mm: f64,
    at: Vec2,
    z: f64,
) -> LiveInterference {
    LiveInterference {
        target_id: target_id.into(),
        blocker_id: blocker_id.into(),
        kind,
        deficit_mm,
        near: false,
        marker_pose: MarkerPose { at, z },
    }
}

/// Flags a gasket closure (screw or magnet) that sits on no eligible closure
/// site: the resolver matches saved closures within `1e-2` mm normal and
/// `0.51` mm tangential of a published site and blocks the build otherwise.
fn check_closure_site(
    snapshot: &LiveClearanceSnapshot,
    target: &DragTarget,
    hits: &mut Vec<LiveInterference>,
) {
    let DragTarget::Mount { mount, collection } = target else {
        return;
    };
    if *collection != MountCollection::Closure || snapshot.closure_sites.is_empty() {
        return;
    }
    let mount_region = snapshot.closure_regions.get(&mount.id);
    let mut best_deficit = f64::INFINITY;
    for site in snapshot
        .closure_sites
        .iter()
        .filter(|site| mount_region.is_none_or(|region| site.region_id == *region))
    {
        let delta = sub(mount.at, site.center);
        let normal_off = (delta.x * site.normal.x + delta.y * site.normal.y).abs();
        let tangent_off = (delta.x * site.tangent.x + delta.y * site.tangent.y).abs();
        if normal_off <= 1e-2 && tangent_off <= 0.51 {
            return;
        }
        let deficit = (normal_off - 1e-2)
            .max(0.0)
            .hypot((tangent_off - 0.51).max(0.0));
        best_deficit = best_deficit.min(deficit);
    }
    let z = snapshot
        .magnetic_shell
        .as_ref()
        .map_or(snapshot.stack_range.0, |shell| shell.seam);
    hits.push(magnetic_hit(
        &mount.id,
        BLOCKER_CLOSURE_SITE,
        LiveBlockerKind::CaseWall,
        if best_deficit.is_finite() {
            best_deficit.max(1e-3)
        } else {
            1.0
        },
        mount.at,
        z,
    ));
}

fn check_magnetic_fit(
    snapshot: &LiveClearanceSnapshot,
    lowered: &Lowered,
    target: &DragTarget,
    hits: &mut Vec<LiveInterference>,
) {
    let Some((id, at)) = magnetic_target(snapshot, target) else {
        return;
    };
    let Some(shell) = &snapshot.magnetic_shell else {
        return;
    };
    let wall = magnetic_min_wall(snapshot);
    if let DragTarget::MagneticRail { rail } = target
        && let Some(CaseClosureSpec::MagneticRails {
            min_segment_length_mm,
            ..
        }) = snapshot.closure_spec
        && rail.length + RAIL_LENGTH_EPSILON < min_segment_length_mm
    {
        hits.push(magnetic_hit(
            id,
            BLOCKER_RAIL_LENGTH,
            LiveBlockerKind::MagneticFit,
            (min_segment_length_mm - rail.length).max(RAIL_LENGTH_EPSILON),
            at,
            shell.seam,
        ));
    }
    let mut fit = |blocker_id, deficit, z| {
        if deficit > Z_EPSILON {
            hits.push(magnetic_hit(
                id,
                blocker_id,
                LiveBlockerKind::MagneticFit,
                deficit,
                at,
                z,
            ));
        }
    };
    let channel = match target {
        DragTarget::MagneticRail { rail } => {
            if matches!(rail.profile, MagneticRailProfile::DiscArray { .. })
                && (rail.disc_centers.is_empty()
                    || rail.disc_centers.iter().any(|at| !at.is_finite()))
            {
                fit(BLOCKER_RAIL_DISCS, rail.channel_width, shell.seam);
            }
            if !rail_on_track(snapshot, rail, wall) {
                fit(BLOCKER_RAIL_RUN, wall, shell.seam);
            }
            fit(
                BLOCKER_POCKET_FLOOR,
                shell.floor + wall - rail.lower_z_band.0,
                rail.lower_z_band.0,
            );
            fit(
                BLOCKER_POCKET_ROOF,
                rail.upper_z_band.1 + wall - shell.roof,
                rail.upper_z_band.1,
            );
            // The compiler reserves the full rectangular channel band, even
            // where a rounded cap or gaps between discs remove less stock.
            shape(rail_channel_footprint(rail, false), rail.upper_z_band, wall)
        }
        DragTarget::Mount { mount, .. } => {
            magnet_pocket_geometry(snapshot, mount, "").and_then(|pocket| {
                fit(
                    BLOCKER_POCKET_FLOOR,
                    shell.floor + wall - pocket.lower_z_band.0,
                    pocket.lower_z_band.0,
                );
                fit(
                    BLOCKER_POCKET_ROOF,
                    pocket.upper_z_band.1 + wall - shell.roof,
                    pocket.upper_z_band.1,
                );
                circle_shape(pocket.at, pocket.pocket_radius, pocket.upper_z_band, wall)
            })
        }
        _ => None,
    };
    if let Some(channel) = channel
        && !shell.step_interior.is_empty()
    {
        let (gap, marker) = wall_crossing(&channel, &shell.step_interior).map_or_else(
            || wall_margin(&channel, &shell.step_interior),
            |(depth, at)| (-depth, at),
        );
        if gap + Z_EPSILON < wall {
            hits.push(magnetic_hit(
                id,
                "step-lip",
                LiveBlockerKind::StepLip,
                wall - gap,
                marker,
                shell.seam,
            ));
        }
    }
    for occupied in &lowered.shapes {
        if occupied.z_band.1 > shell.seam + Z_EPSILON {
            for hole in &shell.top_cutouts {
                let (gap, marker) = signed_gap(&occupied.points, occupied.circle, hole, None);
                if gap < -Z_EPSILON {
                    hits.push(magnetic_hit(
                        id,
                        "case-hole",
                        LiveBlockerKind::CaseWall,
                        -gap,
                        marker,
                        shell.seam,
                    ));
                }
            }
        }
        for groove in &shell.gasket_grooves {
            let groove_band = (groove.z, groove.z + groove.height);
            if z_overlaps(occupied.z_band, groove_band) {
                let (gap, marker) =
                    signed_gap(&occupied.points, occupied.circle, &groove.points, None);
                if gap < -Z_EPSILON {
                    hits.push(magnetic_hit(
                        id,
                        "gasket-track",
                        LiveBlockerKind::SiblingGasket,
                        -gap,
                        marker,
                        z_overlap_mid(occupied.z_band, groove_band),
                    ));
                }
            }
        }
    }
    let Some(land) = lowered.shapes.first() else {
        return;
    };
    for ring in snapshot
        .base_rings
        .iter()
        .filter(|ring| !ring.hole && ring.points.len() >= 3)
    {
        let (gap, marker) = signed_gap(&land.points, land.circle, &ring.points, None);
        if gap < -Z_EPSILON {
            hits.push(magnetic_hit(
                id,
                "pcb",
                LiveBlockerKind::Pcb,
                -gap,
                marker,
                shell.seam,
            ));
        }
    }
}

fn rail_on_track(snapshot: &LiveClearanceSnapshot, rail: &ResolvedMagneticRail, wall: f64) -> bool {
    // Require uninterrupted support under both ends of the land. Tracks are
    // the compiler's original perimeter edges, with adjacent collinear edges
    // allowed to cover one run together.
    let tracks: Vec<_> = snapshot
        .tracks
        .iter()
        .filter(|track| track.region_id == rail.region_id)
        .collect();
    if tracks.is_empty() {
        return snapshot.tracks.is_empty();
    }
    let along = |point: Vec2| {
        let delta = sub(point, rail.at);
        (
            delta.x * rail.tangent.x + delta.y * rail.tangent.y,
            delta.x * rail.normal.x + delta.y * rail.normal.y,
        )
    };
    // Allow the same 0.1 mm of outline jog as the gasket compiler's straight runs.
    let mut spans: Vec<_> = tracks
        .into_iter()
        .filter_map(|track| {
            let (start, start_offset) = along(track.start);
            let (end, end_offset) = along(track.end);
            (start_offset.abs().max(end_offset.abs()) <= 0.1)
                .then_some((start.min(end), start.max(end)))
        })
        .collect();
    spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let end = rail.length / 2.0 + wall;
    let mut covered = -end;
    for (start, stop) in spans {
        if start > covered + Z_EPSILON {
            break;
        }
        covered = covered.max(stop);
        if covered + Z_EPSILON >= end {
            return true;
        }
    }
    false
}

pub(super) fn peer_gaps<'a>(
    a: &'a Lowered,
    b: &'a Lowered,
    required: f64,
) -> impl Iterator<Item = (f64, MarkerPose)> + 'a {
    a.shapes.iter().flat_map(move |shape| {
        b.shapes.iter().filter_map(move |peer| {
            if !z_overlaps(shape.z_band, peer.z_band)
                || bounds_min_distance(shape.bounds, peer.bounds) > required
            {
                return None;
            }
            let (gap, at) = signed_gap(&shape.points, shape.circle, &peer.points, peer.circle);
            Some((
                gap,
                MarkerPose {
                    at,
                    z: z_overlap_mid(shape.z_band, peer.z_band),
                },
            ))
        })
    })
}

pub(super) fn lower_peer(snapshot: &LiveClearanceSnapshot, target: &DragTarget) -> Option<Lowered> {
    let mut peer = lower(snapshot, target)?;
    if let DragTarget::GasketSupport { support } = target {
        peer.shapes.extend(gasket_tower_shape(snapshot, support));
    }
    Some(peer)
}

fn check_magnetic_siblings(
    snapshot: &LiveClearanceSnapshot,
    lowered: &Lowered,
    target: &DragTarget,
    hits: &mut Vec<LiveInterference>,
) {
    // Under O-ring gasket architecture, nominal GasketSupport towers sit on the
    // inner bead inside the O-ring channel and never compete with outboard rails.
    if snapshot.gasket_style == Some(GasketStyle::ORing)
        && matches!(target, DragTarget::GasketSupport { .. })
    {
        return;
    }
    let is_magnetic = magnetic_target(snapshot, target).is_some();
    let mut check = |sibling: Lowered, kind, required| {
        for (gap, marker_pose) in peer_gaps(lowered, &sibling, required) {
            if let Some((deficit_mm, near)) = classify(gap, required, true) {
                hits.push(LiveInterference {
                    target_id: lowered.target_id.clone(),
                    blocker_id: sibling.target_id.clone(),
                    kind,
                    deficit_mm,
                    near,
                    marker_pose,
                });
            }
        }
    };
    let ignored = |id: &String| lowered.ignore_owners.contains(id);
    let wall = magnetic_min_wall(snapshot);
    for rail in &snapshot.magnetic_rails {
        if !ignored(&rail.id)
            && let Some(sibling) = lower_rail(snapshot, rail)
        {
            check(sibling, LiveBlockerKind::SiblingMagneticRail, wall);
        }
    }
    for (mount, collection) in &snapshot.mounts {
        if (is_magnetic || is_magnet_mount(snapshot, *collection))
            && !ignored(&mount.id)
            && let Some(sibling) = lower(
                snapshot,
                &DragTarget::Mount {
                    mount: mount.clone(),
                    collection: *collection,
                },
            )
        {
            check(sibling, LiveBlockerKind::SiblingMount, MOUNT_PEER_GAP_MM);
        }
    }
    if is_magnetic && snapshot.gasket_style != Some(GasketStyle::ORing) {
        for support in &snapshot.supports {
            if !ignored(&support.id)
                && let Some(sibling) = lower_peer(
                    snapshot,
                    &DragTarget::GasketSupport {
                        support: support.clone(),
                    },
                )
            {
                check(sibling, LiveBlockerKind::SiblingGasket, snapshot.clearance);
            }
        }
    }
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
    let is_magnetic = magnetic_target(snapshot, target).is_some();
    let target_mount_id = match target {
        DragTarget::Mount { mount, .. } => Some(mount.id.as_str()),
        _ => None,
    };
    for (mount, collection) in &snapshot.mounts {
        if is_magnetic
            || is_magnet_mount(snapshot, *collection)
            || target_mount_id == Some(mount.id.as_str())
            || lowered.ignore_owners.contains(&mount.id)
        {
            continue;
        }
        let Some(radius) = mount_radius(mount) else {
            continue;
        };
        if !mount.at.is_finite() {
            continue;
        }
        let band = mount_z_band_for_snapshot(snapshot, mount, *collection);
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
        if is_magnetic
            || target_support.is_some_and(|support| is_self_or_pair(support, sibling))
            || lowered.ignore_owners.contains(&sibling.id)
        {
            continue;
        }
        let (sibling_points, sibling_circle) = match tadpole_pin_geometry(snapshot, sibling) {
            Some(pin) => (Vec::new(), Some((pin.pin_at, pin.bulb_radius))),
            None => match support_points(snapshot, sibling) {
                Some(points) => (points, None),
                None => continue,
            },
        };
        let Some(band) = valid_band((sibling.z, sibling.z + sibling.thickness)) else {
            continue;
        };
        if !z_overlaps(shape.z_band, band) {
            continue;
        }
        let (mut gap, marker) =
            signed_gap(&shape.points, shape.circle, &sibling_points, sibling_circle);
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
        && !lowered.ignore_battery_keepout
        && let Some(battery) = &snapshot.battery
        && !snapshot
            .keepouts
            .iter()
            .any(|entry| entry.kind == KeepoutKind::BatteryAndCable)
    {
        let (points, band, _) = super::lowering::battery_keepout_and_band(snapshot, battery);
        if valid_band(band).is_some()
            && z_overlaps(shape.z_band, band)
            && is_finite_polygon(&points)
        {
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

pub(super) fn evaluate(
    snapshot: &LiveClearanceSnapshot,
    target: &DragTarget,
    extra_ignore: &[String],
) -> Vec<LiveInterference> {
    let Some(mut lowered) = lower(snapshot, target) else {
        return magnetic_target(snapshot, target).map_or_else(Vec::new, |(id, at)| {
            vec![magnetic_hit(
                id,
                "magnetic-fit",
                LiveBlockerKind::MagneticFit,
                1.0,
                if at.is_finite() { at } else { Vec2::default() },
                snapshot.stack_range.0,
            )]
        });
    };
    lowered.ignore_owners.extend(extra_ignore.iter().cloned());
    let mut hits = Vec::new();
    check_keepouts(snapshot, &lowered, &mut hits);
    check_walls(snapshot, &lowered, target, &mut hits);
    check_siblings(snapshot, &lowered, target, &mut hits);
    check_magnetic_siblings(snapshot, &lowered, target, &mut hits);
    check_closure_site(snapshot, target, &mut hits);
    check_magnetic_fit(snapshot, &lowered, target, &mut hits);
    hits.retain(|hit| hit.deficit_mm.is_finite() && hit.marker_pose.at.is_finite());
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
