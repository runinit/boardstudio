//! Contextual vertical cross-section projection for battery placement (Plan 09 Phase 4).
//!
//! Computes an exact 1D slice along a deterministic cut line through the active
//! battery cell and its limiting or blocking obstacle (falling back to the
//! steepest underside slope or the battery long axis). Off-cut limiting/blocking
//! obstacles are tracked separately so the UI never pretends an off-plane feature
//! lies on the cut plane, and degenerate/incomplete outlines mark `is_schematic`.

use std::collections::BTreeSet;

use boardstudio_contracts::polygon_contains;

use super::placement_draft::{PlacementDraft, PlacementEvaluation};
use super::types::{LiveClearanceSnapshot, mount_z_band_for_snapshot};
use crate::mechanical::battery_fit::{
    BatteryBlockReason, BatteryFitResult, exceeds_height_limit, format_excess_mm,
    format_mm_for_violation, sandwich_stack_elevations,
};
use crate::mechanical::keepouts::{KeepoutKind, mount_radius};
use crate::mechanical::part_geometry::battery_local_frame;
use crate::model::*;

/// Cut line in board XY coordinates parameterized by signed distance `s` (mm)
/// from `origin` along unit `direction`.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionCutLine {
    pub origin: Vec2,
    pub direction: Vec2,
    pub start_s_mm: f64,
    pub end_s_mm: f64,
    pub target_label: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SectionObstacleRole {
    Stackable,
    Protected,
    Unknown,
    Hardware,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SectionObstacle {
    pub id: String,
    pub label: String,
    pub role: SectionObstacleRole,
    pub s_min_mm: f64,
    pub s_max_mm: f64,
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub is_limiting: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OffCutObstacle {
    pub id: String,
    pub label: String,
    pub role: SectionObstacleRole,
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub cut_plane_offset_mm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SectionSandwichLayer {
    pub name: String,
    pub z_min_mm: f64,
    pub z_max_mm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BatteryVerticalSection {
    pub cut_line: SectionCutLine,
    pub is_schematic: bool,
    pub schematic_reason: Option<String>,
    pub pcb_spans: Vec<(f64, f64)>,
    pub pcb_z_band: (f64, f64),
    pub battery_outline_sz: Vec<(f64, f64)>,
    pub battery_z_band: (f64, f64),
    pub cable_spans_sz: Vec<((f64, f64), (f64, f64))>,
    pub clearance_gap_mm: Option<f64>,
    pub inner_floor_z: f64,
    pub accepted_floor_z: Option<f64>,
    pub deepest_bottom_z: f64,
    pub outer_bottom_profile_sz: Vec<(f64, f64)>,
    pub pocket_floor_profile_sz: Option<Vec<(f64, f64)>>,
    pub sandwich_layers: Vec<SectionSandwichLayer>,
    pub enclosure_top_z: f64,
    pub enclosure_height_mm: f64,
    pub accepted_enclosure_height_mm: Option<f64>,
    pub height_delta_mm: Option<f64>,
    pub max_height_mm: Option<f64>,
    pub obstacles: Vec<SectionObstacle>,
    pub off_cut_obstacles: Vec<OffCutObstacle>,
    pub text_summary: Vec<(String, String)>,
}

#[derive(Clone)]
struct SectionCandidateObstacle {
    id: String,
    label: String,
    role: SectionObstacleRole,
    points: Vec<Vec2>,
    circle: Option<(Vec2, f64)>,
    z_range: (f64, f64),
    is_limiting: bool,
    is_blocker: bool,
    centroid: Vec2,
}

fn polygon_centroid(points: &[Vec2]) -> Option<Vec2> {
    if points.is_empty() {
        return None;
    }
    let (mut sx, mut sy) = (0.0, 0.0);
    let mut area2 = 0.0;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        let cross = a.x * b.y - b.x * a.y;
        area2 += cross;
        sx += (a.x + b.x) * cross;
        sy += (a.y + b.y) * cross;
    }
    if area2.abs() > 1e-9 {
        return Some(Vec2 {
            x: sx / (3.0 * area2),
            y: sy / (3.0 * area2),
        });
    }
    let inv = 1.0 / points.len() as f64;
    Some(Vec2 {
        x: points.iter().map(|p| p.x).sum::<f64>() * inv,
        y: points.iter().map(|p| p.y).sum::<f64>() * inv,
    })
}

fn unit_direction(delta: Vec2) -> Option<Vec2> {
    let len = delta.x.hypot(delta.y);
    (len.is_finite() && len > 0.5).then_some(Vec2 {
        x: delta.x / len,
        y: delta.y / len,
    })
}

fn point_inside_or_near_edge(points: &[Vec2], pt: Vec2, perp: Vec2) -> bool {
    polygon_contains(points, pt)
        || polygon_contains(
            points,
            Vec2 {
                x: pt.x + perp.x * 1e-4,
                y: pt.y + perp.y * 1e-4,
            },
        )
        || polygon_contains(
            points,
            Vec2 {
                x: pt.x - perp.x * 1e-4,
                y: pt.y - perp.y * 1e-4,
            },
        )
}

/// Exact 1D intersection intervals `[s_min, s_max]` of a 2D polygon with the
/// cut line `origin + s * dir`.
pub fn clip_polygon_to_line(points: &[Vec2], origin: Vec2, dir: Vec2) -> Vec<(f64, f64)> {
    if points.len() < 3 || !origin.is_finite() || !dir.is_finite() {
        return Vec::new();
    }
    let perp = Vec2 {
        x: -dir.y,
        y: dir.x,
    };
    let mut hits: Vec<f64> = Vec::new();
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        let da = (a.x - origin.x) * perp.x + (a.y - origin.y) * perp.y;
        let db = (b.x - origin.x) * perp.x + (b.y - origin.y) * perp.y;
        let sa = (a.x - origin.x) * dir.x + (a.y - origin.y) * dir.y;
        let sb = (b.x - origin.x) * dir.x + (b.y - origin.y) * dir.y;
        if (da - db).abs() <= 1e-12 {
            if da.abs() <= 1e-6 {
                hits.push(sa);
                hits.push(sb);
            }
            continue;
        }
        if (da <= 1e-9 && db >= -1e-9) || (da >= -1e-9 && db <= 1e-9) {
            let t = (da / (da - db)).clamp(0.0, 1.0);
            hits.push(sa + t * (sb - sa));
        }
    }
    hits.sort_by(f64::total_cmp);
    hits.dedup_by(|a, b| (*a - *b).abs() <= 1e-5);
    if hits.len() < 2 {
        return Vec::new();
    }
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for pair in hits.windows(2) {
        let s0 = pair[0];
        let s1 = pair[1];
        if s1 - s0 <= 1e-5 {
            continue;
        }
        let s_mid = (s0 + s1) * 0.5;
        let mid = Vec2 {
            x: origin.x + dir.x * s_mid,
            y: origin.y + dir.y * s_mid,
        };
        if point_inside_or_near_edge(points, mid, perp) {
            if let Some(last) = spans.last_mut()
                && last.1 + 1e-5 >= s0
            {
                last.1 = last.1.max(s1);
                continue;
            }
            spans.push((s0, s1));
        }
    }
    spans
}

fn clip_circle_to_line(center: Vec2, radius: f64, origin: Vec2, dir: Vec2) -> Vec<(f64, f64)> {
    if !radius.is_finite() || radius <= 0.0 || !center.is_finite() {
        return Vec::new();
    }
    let perp = Vec2 {
        x: -dir.y,
        y: dir.x,
    };
    let d = (center.x - origin.x) * perp.x + (center.y - origin.y) * perp.y;
    if d.abs() >= radius - 1e-6 {
        return Vec::new();
    }
    let half = (radius * radius - d * d).sqrt();
    let s_mid = (center.x - origin.x) * dir.x + (center.y - origin.y) * dir.y;
    vec![(s_mid - half, s_mid + half)]
}

fn merge_spans(mut spans: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    spans.retain(|(a, b)| a.is_finite() && b.is_finite() && *b - *a > 1e-5);
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (s0, s1) in spans {
        if let Some(last) = merged.last_mut()
            && last.1 + 1e-5 >= s0
        {
            last.1 = last.1.max(s1);
        } else {
            merged.push((s0, s1));
        }
    }
    merged
}

fn subtract_spans(solids: Vec<(f64, f64)>, holes: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut current = merge_spans(solids);
    for &(h0, h1) in holes {
        if h1 - h0 <= 1e-5 {
            continue;
        }
        let mut next = Vec::with_capacity(current.len());
        for (s0, s1) in current {
            if h1 <= s0 + 1e-5 || h0 >= s1 - 1e-5 {
                next.push((s0, s1));
            } else {
                if h0 > s0 + 1e-5 {
                    next.push((s0, h0));
                }
                if h1 < s1 - 1e-5 {
                    next.push((h1, s1));
                }
            }
        }
        current = next;
    }
    current
}

fn contour_spans_along_line(contours: &[Contour], origin: Vec2, dir: Vec2) -> Vec<(f64, f64)> {
    let mut solids = Vec::new();
    let mut holes = Vec::new();
    for contour in contours {
        let clipped = clip_polygon_to_line(&contour.points, origin, dir);
        if contour.hole {
            holes.extend(clipped);
        } else {
            solids.extend(clipped);
        }
    }
    let merged_holes = merge_spans(holes);
    subtract_spans(solids, &merged_holes)
}

fn inclined_battery_outline_sz(
    battery: &MechanicalBattery,
    pose: &Pose3,
    origin: Vec2,
    dir: Vec2,
) -> Vec<(f64, f64)> {
    let hx = battery.size.x * 0.5;
    let hy = battery.size.y * 0.5;
    let hz = battery.size.z * 0.5;
    let corners: [Vec3; 8] = [
        pose.transform_point(Vec3 {
            x: -hx,
            y: -hy,
            z: -hz,
        }),
        pose.transform_point(Vec3 {
            x: hx,
            y: -hy,
            z: -hz,
        }),
        pose.transform_point(Vec3 {
            x: -hx,
            y: hy,
            z: -hz,
        }),
        pose.transform_point(Vec3 {
            x: hx,
            y: hy,
            z: -hz,
        }),
        pose.transform_point(Vec3 {
            x: -hx,
            y: -hy,
            z: hz,
        }),
        pose.transform_point(Vec3 {
            x: hx,
            y: -hy,
            z: hz,
        }),
        pose.transform_point(Vec3 {
            x: -hx,
            y: hy,
            z: hz,
        }),
        pose.transform_point(Vec3 {
            x: hx,
            y: hy,
            z: hz,
        }),
    ];
    let perp = Vec2 {
        x: -dir.y,
        y: dir.x,
    };
    let signed_dist = |p: Vec3| (p.x - origin.x) * perp.x + (p.y - origin.y) * perp.y;
    let proj_s = |p: Vec3| (p.x - origin.x) * dir.x + (p.y - origin.y) * dir.y;

    const EDGES: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    let mut pts: Vec<(f64, f64)> = Vec::new();
    for (ia, ib) in EDGES {
        let a = corners[ia];
        let b = corners[ib];
        let da = signed_dist(a);
        let db = signed_dist(b);
        if da.abs() <= 1e-6 {
            pts.push((proj_s(a), a.z));
        }
        if db.abs() <= 1e-6 {
            pts.push((proj_s(b), b.z));
        }
        if (da > 1e-6 && db < -1e-6) || (da < -1e-6 && db > 1e-6) {
            let t = da / (da - db);
            let p = Vec3 {
                x: a.x + t * (b.x - a.x),
                y: a.y + t * (b.y - a.y),
                z: a.z + t * (b.z - a.z),
            };
            pts.push((proj_s(p), p.z));
        }
    }

    // Deduplicate identical intersection vertices within 1e-4 mm.
    let mut unique: Vec<(f64, f64)> = Vec::with_capacity(pts.len());
    for (s, z) in pts {
        if s.is_finite()
            && z.is_finite()
            && !unique
                .iter()
                .any(|&(us, uz)| (us - s).hypot(uz - z) <= 1e-4)
        {
            unique.push((s, z));
        }
    }
    if unique.len() < 3 {
        return Vec::new();
    }
    let inv = 1.0 / unique.len() as f64;
    let cs = unique.iter().map(|&(s, _)| s).sum::<f64>() * inv;
    let cz = unique.iter().map(|&(_, z)| z).sum::<f64>() * inv;
    unique.sort_by(|a, b| {
        (a.1 - cz)
            .atan2(a.0 - cs)
            .total_cmp(&(b.1 - cz).atan2(b.0 - cs))
    });
    unique
}

fn cable_stub_polygon(battery: &MechanicalBattery) -> Option<Vec<Vec2>> {
    let (x_axis, y_axis) = battery_local_frame(battery.angle_deg);
    let dx = battery.cable_exit.x - battery.at.x;
    let dy = battery.cable_exit.y - battery.at.y;
    let lx = dx * x_axis.x + dy * x_axis.y;
    let ly = dx * y_axis.x + dy * y_axis.y;
    let hx = battery.size.x * 0.5;
    let hy = battery.size.y * 0.5;
    let cx = lx.clamp(-hx, hx);
    let cy = ly.clamp(-hy, hy);
    let seg_x = lx - cx;
    let seg_y = ly - cy;
    let seg_len = seg_x.hypot(seg_y);
    if !seg_len.is_finite() || seg_len <= 1e-4 {
        return None;
    }
    let ux = seg_x / seg_len;
    let uy = seg_y / seg_len;
    let vx = -uy;
    let vy = ux;
    let hw = battery.cable_width.unwrap_or(2.0).max(0.5) * 0.5;
    let local_corners = [
        (cx - vx * hw, cy - vy * hw),
        (lx + ux * hw - vx * hw, ly + uy * hw - vy * hw),
        (lx + ux * hw + vx * hw, ly + uy * hw + vy * hw),
        (cx + vx * hw, cy + vy * hw),
    ];
    Some(
        local_corners
            .into_iter()
            .map(|(x, y)| Vec2 {
                x: battery.at.x + x_axis.x * x + y_axis.x * y,
                y: battery.at.y + x_axis.y * x + y_axis.y * y,
            })
            .collect(),
    )
}

fn collect_candidate_obstacles(
    snapshot: &LiveClearanceSnapshot,
    draft: &PlacementDraft,
    fit: Option<&BatteryFitResult>,
    evaluation: &PlacementEvaluation,
    obstacle_label: &dyn Fn(&str, KeepoutKind) -> String,
) -> Vec<SectionCandidateObstacle> {
    let mut limiting_ids: BTreeSet<&str> = fit
        .map(|f| {
            f.limiting_obstacles
                .iter()
                .map(|o| o.owner_id.as_str())
                .collect()
        })
        .unwrap_or_default();
    let mut blocker_ids: BTreeSet<&str> = BTreeSet::new();
    for obs in &evaluation.obstacles {
        if !obs.near {
            blocker_ids.insert(obs.blocker_id.as_str());
        }
    }
    if let Some(fit) = fit {
        for finding in &fit.findings {
            match &finding.reason {
                BatteryBlockReason::UnknownObstacle { owner_id, .. } => {
                    limiting_ids.insert(owner_id.as_str());
                    blocker_ids.insert(owner_id.as_str());
                }
                BatteryBlockReason::ObstacleIntersection(hit) => {
                    limiting_ids.insert(hit.owner_id.as_str());
                    blocker_ids.insert(hit.owner_id.as_str());
                }
                BatteryBlockReason::MountOverlap(mount_id) => {
                    blocker_ids.insert(mount_id.as_str());
                }
                _ => {}
            }
        }
    }

    let draft_collections = draft.mount_collections();
    let mut active_mounts: Vec<(
        Mount,
        boardstudio_model::mechanical::change::MountCollection,
    )> = snapshot
        .mounts
        .iter()
        .filter(|(_, col)| !draft_collections.contains(col))
        .cloned()
        .collect();
    for col in &draft_collections {
        active_mounts.extend(draft.mounts(*col).into_iter().map(|m| (m, *col)));
    }

    let retired_mounts: BTreeSet<String> = snapshot
        .mounts
        .iter()
        .map(|(m, _)| m.id.clone())
        .filter(|id| !active_mounts.iter().any(|(m, _)| m.id == *id))
        .collect();

    let mut out = Vec::new();
    for entry in &snapshot.keepouts {
        if entry.kind == KeepoutKind::BatteryAndCable
            || (entry.kind == KeepoutKind::ExistingHardware && entry.circle.is_some())
            || retired_mounts.contains(&entry.owner)
        {
            continue;
        }
        let role = match entry.purpose {
            ObstaclePurpose::Stackable => SectionObstacleRole::Stackable,
            ObstaclePurpose::Protected => SectionObstacleRole::Protected,
            ObstaclePurpose::Unknown(_) => SectionObstacleRole::Unknown,
        };
        let centroid = if let Some((c, _)) = entry.circle {
            c
        } else if let Some(c) = polygon_centroid(&entry.points) {
            c
        } else {
            continue;
        };
        let is_limiting = limiting_ids.contains(entry.owner.as_str());
        let is_blocker = blocker_ids.contains(entry.owner.as_str());
        let id = if entry.owner.trim().is_empty() {
            "port".to_owned()
        } else {
            entry.owner.clone()
        };
        out.push(SectionCandidateObstacle {
            label: obstacle_label(&id, entry.kind),
            id,
            role,
            points: entry.points.clone(),
            circle: entry.circle,
            z_range: entry.z_range,
            is_limiting,
            is_blocker,
            centroid,
        });
    }

    for (mount, col) in active_mounts {
        if !mount.at.is_finite() {
            continue;
        }
        let Some(r) = mount_radius(&mount).filter(|r| r.is_finite() && *r > 0.0) else {
            continue;
        };
        let z_range = mount_z_band_for_snapshot(snapshot, &mount, col);
        out.push(SectionCandidateObstacle {
            label: format!("mount {}", mount.id),
            id: mount.id.clone(),
            role: SectionObstacleRole::Hardware,
            points: Vec::new(),
            circle: Some((mount.at, r)),
            z_range,
            is_limiting: limiting_ids.contains(mount.id.as_str()),
            is_blocker: blocker_ids.contains(mount.id.as_str()),
            centroid: mount.at,
        });
    }

    out
}

fn candidate_overlaps_battery_footprint(
    cand: &SectionCandidateObstacle,
    battery_keepout: &[Vec2],
) -> bool {
    if battery_keepout.len() < 3 {
        return false;
    }
    if let Some((center, radius)) = cand.circle {
        polygon_contains(battery_keepout, center)
            || crate::geometry2d::point_ring_distance(center, battery_keepout) <= radius + 0.5
    } else if cand.points.len() >= 3 {
        crate::geometry2d::overlaps(battery_keepout, &cand.points)
            || crate::geometry2d::polygon_distance(battery_keepout, &cand.points) <= 0.5
    } else {
        false
    }
}

fn format_signed_delta_mm(delta: f64, a_mm: f64, b_mm: f64) -> String {
    if !delta.is_finite() {
        return "0.0 mm".to_owned();
    }
    if delta.abs() <= 1e-6 {
        return "0.0 mm".to_owned();
    }
    let mag = if a_mm.is_finite() && b_mm.is_finite() && (a_mm - b_mm).abs() > 1e-6 {
        format_mm_for_violation(delta.abs(), a_mm.max(b_mm), a_mm.min(b_mm))
    } else {
        format_excess_mm(delta.abs())
    };
    if delta < 0.0 {
        format!("-{mag} mm")
    } else {
        format!("+{mag} mm")
    }
}

/// Projects the contextual vertical cross section for the active draft battery.
pub fn project_battery_section(
    snapshot: &LiveClearanceSnapshot,
    draft: &PlacementDraft,
    evaluation: &PlacementEvaluation,
    fit: Option<&BatteryFitResult>,
    obstacle_label: &dyn Fn(&str, KeepoutKind) -> String,
) -> Option<BatteryVerticalSection> {
    let battery = draft.battery()?;
    if !battery.at.is_finite()
        || !battery.size.x.is_finite()
        || !battery.size.y.is_finite()
        || !battery.size.z.is_finite()
    {
        return None;
    }

    let fallback_poly = crate::mechanical::part_geometry::battery_keepout(battery, 0.4);
    let keepout_polygon: &[Vec2] = fit
        .map(|f| f.keepout_polygon.as_slice())
        .filter(|p| p.len() >= 3)
        .unwrap_or(&fallback_poly);
    let battery_z_band = fit.map_or(
        (snapshot.pcb_bottom - battery.size.z, snapshot.pcb_bottom),
        |f| f.physical_z_band,
    );
    let candidates = collect_candidate_obstacles(snapshot, draft, fit, evaluation, obstacle_label);

    // Priority 1: cut toward blocking/limiting obstacle with centroid > 0.5 mm away.
    // Priority 2: steepest underside slope.
    // Priority 3: battery local X axis.
    let target_cand = candidates
        .iter()
        .filter(|c| {
            (c.is_blocker || c.is_limiting)
                && unit_direction(Vec2 {
                    x: c.centroid.x - battery.at.x,
                    y: c.centroid.y - battery.at.y,
                })
                .is_some()
        })
        .min_by(|a, b| {
            b.is_blocker
                .cmp(&a.is_blocker)
                .then_with(|| b.is_limiting.cmp(&a.is_limiting))
                .then_with(|| a.role.cmp(&b.role))
                .then_with(|| {
                    let da = (a.centroid.x - battery.at.x).hypot(a.centroid.y - battery.at.y);
                    let db = (b.centroid.x - battery.at.x).hypot(b.centroid.y - battery.at.y);
                    da.total_cmp(&db)
                })
                .then_with(|| a.id.cmp(&b.id))
        })
        .or_else(|| {
            candidates
                .iter()
                .filter(|c| {
                    candidate_overlaps_battery_footprint(c, keepout_polygon)
                        && unit_direction(Vec2 {
                            x: c.centroid.x - battery.at.x,
                            y: c.centroid.y - battery.at.y,
                        })
                        .is_some()
                })
                .min_by(|a, b| {
                    a.role
                        .cmp(&b.role)
                        .then_with(|| a.z_range.0.total_cmp(&b.z_range.0))
                        .then_with(|| a.id.cmp(&b.id))
                })
        });

    let (direction, target_label) = if let Some(cand) = target_cand
        && let Some(dir) = unit_direction(Vec2 {
            x: cand.centroid.x - battery.at.x,
            y: cand.centroid.y - battery.at.y,
        }) {
        (dir, Some(cand.label.clone()))
    } else if let Some(plane) = fit.and_then(|f| f.resolved_underside_plane.as_ref())
        && plane.normal.x.hypot(plane.normal.y) > 1e-4
    {
        let slope_len = plane.normal.x.hypot(plane.normal.y);
        (
            Vec2 {
                x: -plane.normal.x / slope_len,
                y: -plane.normal.y / slope_len,
            },
            Some("sloped underside".to_owned()),
        )
    } else {
        (
            battery_local_frame(battery.angle_deg).0,
            Some("cell axis".to_owned()),
        )
    };

    let origin = battery.at;
    let pcb_spans = contour_spans_along_line(&snapshot.base_rings, origin, direction);
    let pcb_z_band = (
        snapshot.pcb_bottom,
        snapshot
            .config
            .as_ref()
            .map_or(0.0, |c| snapshot.pcb_bottom + c.pcb_thickness),
    );

    let mut battery_outline_sz = if let Some(pose) = fit.and_then(|f| f.pose.as_ref()) {
        inclined_battery_outline_sz(battery, pose, origin, direction)
    } else {
        let cell_poly = crate::mechanical::part_geometry::battery_envelope(battery, 0.0);
        let cell_spans = clip_polygon_to_line(&cell_poly, origin, direction);
        if let Some(&(s0, s1)) = cell_spans.first() {
            vec![
                (s0, battery_z_band.0),
                (s1, battery_z_band.0),
                (s1, battery_z_band.1),
                (s0, battery_z_band.1),
            ]
        } else {
            Vec::new()
        }
    };

    let cable_spans_sz: Vec<((f64, f64), (f64, f64))> = cable_stub_polygon(battery)
        .map(|poly| {
            clip_polygon_to_line(&poly, origin, direction)
                .into_iter()
                .map(|s_band| (s_band, battery_z_band))
                .collect()
        })
        .unwrap_or_default();

    let (mut start_s_mm, mut end_s_mm) = (0.0_f64, 0.0_f64);
    let mut has_extent = false;
    for &(s0, s1) in &pcb_spans {
        start_s_mm = if has_extent { start_s_mm.min(s0) } else { s0 };
        end_s_mm = if has_extent { end_s_mm.max(s1) } else { s1 };
        has_extent = true;
    }
    for &(s, _) in &battery_outline_sz {
        start_s_mm = if has_extent { start_s_mm.min(s) } else { s };
        end_s_mm = if has_extent { end_s_mm.max(s) } else { s };
        has_extent = true;
    }

    let mut obstacles = Vec::new();
    let mut off_cut_obstacles = Vec::new();
    let mut off_cut_seen: BTreeSet<(String, SectionObstacleRole)> = BTreeSet::new();

    for cand in &candidates {
        let clipped = if let Some((center, radius)) = cand.circle {
            clip_circle_to_line(center, radius, origin, direction)
        } else {
            clip_polygon_to_line(&cand.points, origin, direction)
        };
        let relevant_to_battery = cand.is_limiting
            || cand.is_blocker
            || candidate_overlaps_battery_footprint(cand, keepout_polygon);

        if !clipped.is_empty() {
            for (s0, s1) in clipped {
                let inside_span = !has_extent || (s1 >= start_s_mm - 2.0 && s0 <= end_s_mm + 2.0);
                if relevant_to_battery || inside_span {
                    start_s_mm = if has_extent { start_s_mm.min(s0) } else { s0 };
                    end_s_mm = if has_extent { end_s_mm.max(s1) } else { s1 };
                    has_extent = true;
                    obstacles.push(SectionObstacle {
                        id: cand.id.clone(),
                        label: cand.label.clone(),
                        role: cand.role,
                        s_min_mm: s0,
                        s_max_mm: s1,
                        z_min_mm: cand.z_range.0,
                        z_max_mm: cand.z_range.1,
                        is_limiting: cand.is_limiting,
                    });
                }
            }
        } else if relevant_to_battery && off_cut_seen.insert((cand.id.clone(), cand.role)) {
            let perp = Vec2 {
                x: -direction.y,
                y: direction.x,
            };
            let plane_dist = ((cand.centroid.x - origin.x) * perp.x
                + (cand.centroid.y - origin.y) * perp.y)
                .abs();
            off_cut_obstacles.push(OffCutObstacle {
                id: cand.id.clone(),
                label: cand.label.clone(),
                role: cand.role,
                z_min_mm: cand.z_range.0,
                z_max_mm: cand.z_range.1,
                cut_plane_offset_mm: plane_dist.is_finite().then_some(plane_dist),
            });
        }
    }

    let mut schematic_reasons: Vec<&'static str> = Vec::new();
    let mut final_pcb_spans = pcb_spans;
    if final_pcb_spans.is_empty() {
        schematic_reasons.push("board contours unavailable along cut line");
        let fallback_half = battery.size.x.max(battery.size.y) * 0.65 + 4.0;
        final_pcb_spans = vec![(-fallback_half, fallback_half)];
        start_s_mm = start_s_mm.min(-fallback_half);
        end_s_mm = end_s_mm.max(fallback_half);
        has_extent = true;
    }
    if battery_outline_sz.is_empty() {
        schematic_reasons.push("battery cell misses cut plane");
        let hx = battery.size.x * 0.5;
        battery_outline_sz = vec![
            (-hx, battery_z_band.0),
            (hx, battery_z_band.0),
            (hx, battery_z_band.1),
            (-hx, battery_z_band.1),
        ];
        start_s_mm = start_s_mm.min(-hx);
        end_s_mm = end_s_mm.max(hx);
        has_extent = true;
    }
    if fit.is_none_or(|f| !f.enclosure_height_mm.is_finite() || !f.floor_z.is_finite()) {
        schematic_reasons.push("stack height datums incomplete");
    }
    if !has_extent || end_s_mm - start_s_mm <= 1e-4 {
        start_s_mm = -20.0;
        end_s_mm = 20.0;
    }
    let is_schematic = !schematic_reasons.is_empty();
    let schematic_reason = (!schematic_reasons.is_empty())
        .then(|| format!("Schematic ({})", schematic_reasons.join("; ")));

    let inner_floor_z = fit.map_or(f64::NAN, |f| f.floor_z);
    let schematic_floor_z = fit.map_or_else(|| battery_z_band.0 - 0.5, |f| f.floor_z);
    let schematic_bottom_z =
        schematic_floor_z - snapshot.config.as_ref().map_or(3.0, |c| c.bottom_thickness);
    let bottom_z = fit.map_or(schematic_bottom_z, |f| f.bottom_z);
    let deepest_bottom_z = if is_schematic {
        f64::NAN
    } else {
        fit.map_or(f64::NAN, |f| f.deepest_bottom_z)
    };
    let enclosure_top_z = fit.map_or(f64::NAN, |f| f.enclosure_top_z);
    let enclosure_height_mm = fit.map_or(f64::NAN, |f| f.enclosure_height_mm);

    let outer_bottom_profile_sz = if is_schematic {
        vec![
            (start_s_mm, schematic_bottom_z),
            (end_s_mm, schematic_bottom_z),
        ]
    } else if let Some(plane) = fit.and_then(|f| f.resolved_underside_plane.as_ref()) {
        let p0 = Vec2 {
            x: origin.x + direction.x * start_s_mm,
            y: origin.y + direction.y * start_s_mm,
        };
        let p1 = Vec2 {
            x: origin.x + direction.x * end_s_mm,
            y: origin.y + direction.y * end_s_mm,
        };
        vec![
            (start_s_mm, plane.height_at(p0)),
            (end_s_mm, plane.height_at(p1)),
        ]
    } else {
        vec![(start_s_mm, bottom_z), (end_s_mm, bottom_z)]
    };

    let pocket_floor_profile_sz = fit.and_then(|f| {
        if !f.is_recessed() {
            return None;
        }
        let b_min_s = battery_outline_sz
            .iter()
            .map(|&(s, _)| s)
            .reduce(f64::min)
            .unwrap_or(start_s_mm);
        let b_max_s = battery_outline_sz
            .iter()
            .map(|&(s, _)| s)
            .reduce(f64::max)
            .unwrap_or(end_s_mm);
        if f.sloped {
            let p0 = Vec2 {
                x: origin.x + direction.x * b_min_s,
                y: origin.y + direction.y * b_min_s,
            };
            let p1 = Vec2 {
                x: origin.x + direction.x * b_max_s,
                y: origin.y + direction.y * b_max_s,
            };
            if let (Some(plane), Some(stock)) = (
                f.resolved_underside_plane.as_ref(),
                f.pocket_floor_stock_mm.filter(|s| s.is_finite()),
            ) && plane.cos.abs() > 1e-9
            {
                let z0 = plane.height_at(p0) + stock / plane.cos;
                let z1 = plane.height_at(p1) + stock / plane.cos;
                Some(vec![(b_min_s, z0), (b_max_s, z1)])
            } else if let Some(pose) = f.pose.as_ref()
                && pose.z_axis.z.abs() > 1e-9
            {
                let half_h = battery.size.z * 0.5;
                let c = Vec3 {
                    x: pose.origin.x - pose.z_axis.x * half_h,
                    y: pose.origin.y - pose.z_axis.y * half_h,
                    z: pose.origin.z - pose.z_axis.z * half_h,
                };
                let n = pose.z_axis;
                let z_at = |p: Vec2| c.z - ((p.x - c.x) * n.x + (p.y - c.y) * n.y) / n.z;
                Some(vec![(b_min_s, z_at(p0)), (b_max_s, z_at(p1))])
            } else {
                None
            }
        } else {
            f.datums
                .battery_z
                .is_finite()
                .then(|| vec![(b_min_s, f.datums.battery_z), (b_max_s, f.datums.battery_z)])
        }
    });

    let sandwich_layers = snapshot
        .config
        .as_ref()
        .zip(fit)
        .and_then(|(c, f)| match &c.architecture {
            EnclosureArchitecture::Sandwich { layers } if !layers.is_empty() => {
                let elevs =
                    sandwich_stack_elevations(layers, f.datums.bottom_z, f.datums.plate_bottom);
                Some(
                    layers
                        .iter()
                        .zip(elevs.windows(2))
                        .map(|(l, zs)| SectionSandwichLayer {
                            name: l.name.clone(),
                            z_min_mm: zs[0],
                            z_max_mm: zs[1],
                        })
                        .collect(),
                )
            }
            _ => None,
        })
        .unwrap_or_default();

    let clearance_gap_mm = fit.and_then(|f| {
        (f.battery_ceiling_z.is_finite()
            && battery_z_band.1.is_finite()
            && f.findings.iter().all(|finding| {
                !matches!(
                    finding.reason,
                    BatteryBlockReason::UnknownObstacle { .. }
                        | BatteryBlockReason::ObstacleIntersection(_)
                )
            }))
        .then(|| {
            let ceiling = if f.limiting_obstacles.is_empty() {
                pcb_z_band.0
            } else {
                f.limiting_obstacles
                    .iter()
                    .map(|o| o.z_bottom_mm)
                    .reduce(f64::min)
                    .unwrap_or(f.battery_ceiling_z)
            };
            (ceiling - battery_z_band.1).max(0.0)
        })
    });

    let accepted_enclosure_height_mm = snapshot.accepted_enclosure_height_mm();
    let accepted_floor_z = snapshot.accepted_floor_z();
    let height_delta_mm = accepted_enclosure_height_mm
        .filter(|h| h.is_finite() && enclosure_height_mm.is_finite())
        .map(|accepted| enclosure_height_mm - accepted);
    let max_height_mm = snapshot
        .config
        .as_ref()
        .and_then(|c| c.exterior_profile.max_height_mm);

    let mut text_summary = Vec::new();
    let dir_deg = direction.y.atan2(direction.x).to_degrees();
    text_summary.push((
        "Cut plane".to_owned(),
        match &target_label {
            Some(label) if is_schematic => format!("Schematic ({label}, {dir_deg:.0}°)"),
            Some(label) => format!("{label} ({dir_deg:.0}°)"),
            None if is_schematic => format!("Schematic ({dir_deg:.0}°)"),
            None => format!("{dir_deg:.0}°"),
        },
    ));
    if enclosure_height_mm.is_finite() {
        let height_str = match (accepted_enclosure_height_mm, max_height_mm) {
            (_, Some(limit)) if exceeds_height_limit(enclosure_height_mm, limit) => {
                format_mm_for_violation(enclosure_height_mm, enclosure_height_mm, limit)
            }
            (Some(acc), _) if (enclosure_height_mm - acc).abs() > 1e-6 => format_mm_for_violation(
                enclosure_height_mm,
                enclosure_height_mm.max(acc),
                enclosure_height_mm.min(acc),
            ),
            _ => format!("{enclosure_height_mm:.1}"),
        };
        text_summary.push((
            "Proposed case height".to_owned(),
            format!("{height_str} mm"),
        ));
    }
    if let (Some(delta), Some(acc)) = (height_delta_mm, accepted_enclosure_height_mm) {
        text_summary.push((
            "Height change".to_owned(),
            format_signed_delta_mm(delta, enclosure_height_mm, acc),
        ));
    }
    if let Some(limit) = max_height_mm {
        let limit_str = if enclosure_height_mm.is_finite()
            && exceeds_height_limit(enclosure_height_mm, limit)
        {
            format_mm_for_violation(limit, enclosure_height_mm, limit)
        } else {
            format!("{limit:.1}")
        };
        text_summary.push(("Height limit".to_owned(), format!("{limit_str} mm")));
    }
    if let Some(gap) = clearance_gap_mm {
        text_summary.push((
            "Top clearance".to_owned(),
            format!("{} mm", format_excess_mm(gap).trim_end_matches(".0")),
        ));
    }
    if inner_floor_z.is_finite() {
        text_summary.push(("Inner floor Z".to_owned(), format!("{inner_floor_z:.2} mm")));
    }
    if let Some(acc_floor) = accepted_floor_z.filter(|z| z.is_finite()) {
        text_summary.push(("Accepted floor Z".to_owned(), format!("{acc_floor:.2} mm")));
    }
    if let Some(stock) = fit
        .and_then(|f| f.pocket_floor_stock_mm)
        .filter(|s| s.is_finite())
    {
        text_summary.push(("Pocket floor stock".to_owned(), format!("{stock:.2} mm")));
    }
    if !obstacles.is_empty() {
        let limiting_names: Vec<&str> = obstacles
            .iter()
            .filter(|o| o.is_limiting)
            .map(|o| o.label.as_str())
            .collect();
        let detail = if limiting_names.is_empty() {
            format!("{} intersected", obstacles.len())
        } else {
            format!(
                "{} (limiting: {})",
                obstacles.len(),
                limiting_names.join(", ")
            )
        };
        text_summary.push(("On cut plane".to_owned(), detail));
    }
    if !off_cut_obstacles.is_empty() {
        let names: Vec<&str> = off_cut_obstacles
            .iter()
            .take(4)
            .map(|o| o.label.as_str())
            .collect();
        text_summary.push(("Off cut plane".to_owned(), names.join(", ")));
    }

    Some(BatteryVerticalSection {
        cut_line: SectionCutLine {
            origin,
            direction,
            start_s_mm,
            end_s_mm,
            target_label,
        },
        is_schematic,
        schematic_reason,
        pcb_spans: final_pcb_spans,
        pcb_z_band,
        battery_outline_sz,
        battery_z_band,
        cable_spans_sz,
        clearance_gap_mm,
        inner_floor_z,
        accepted_floor_z,
        deepest_bottom_z,
        outer_bottom_profile_sz,
        pocket_floor_profile_sz,
        sandwich_layers,
        enclosure_top_z,
        enclosure_height_mm,
        accepted_enclosure_height_mm,
        height_delta_mm,
        max_height_mm,
        obstacles,
        off_cut_obstacles,
        text_summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::live_interference::placement_draft::{
        PlacementDraft, PlacementEvaluator, PlacementItem,
    };
    use crate::mechanical::resolve::resolve as resolve_mechanical;
    use crate::test_support::{
        battery, board, framed_sandwich_layers, generator_definition, part_at, part_full, profile,
        rectangle, rigid_configuration, switch_document,
    };

    fn setup_evaluator_and_draft(
        doc: &ProjectDoc,
        contours: &[Contour],
        bat: MechanicalBattery,
    ) -> (PlacementEvaluator, PlacementDraft) {
        let board_contours = [BoardContours {
            board_id: "board".into(),
            contours: contours.to_vec(),
        }];
        let target = crate::mechanical::MechanicalTarget::Board {
            board_id: "board".into(),
        };
        let inputs =
            crate::mechanical::inputs::effective_inputs(doc, &board_contours, &target).unwrap();
        let effective_doc = crate::mechanical::inputs::effective_document(doc, &target)
            .unwrap()
            .0;
        let assembly = resolve_mechanical(&effective_doc, contours);
        let eval = PlacementEvaluator::new(&effective_doc, &inputs, &assembly);
        let mut draft = PlacementDraft::from_accepted(&inputs.configuration, &assembly);
        draft.place(PlacementItem::Battery { battery: bat });
        (eval, draft)
    }

    #[test]
    fn vertical_section_projects_limiting_stackable_socket_and_clean_text() {
        let mut doc = switch_document(
            vec![
                part_at("sw-1", "mx", 70.0, 35.0),
                part_at("sw-2", "mx", 30.0, 35.0),
            ],
            vec![generator_definition(
                "mx",
                "ceoloide/switch_mx",
                serde_json::json!({}),
            )],
        );
        let contours = vec![rectangle(0.0, 0.0, 120.0, 70.0)];
        let mut bat = battery();
        bat.at = Vec2 { x: 70.0, y: 35.0 };
        bat.cable_exit = Vec2 { x: 70.0, y: 52.0 };
        bat.angle_deg = 0.0;
        let cfg = rigid_configuration("board");
        doc.mechanical = Some(cfg);

        let (mut eval, draft) = setup_evaluator_and_draft(&doc, &contours, bat.clone());
        let item_eval = eval.evaluate_item(
            &draft,
            &PlacementItem::Battery {
                battery: bat.clone(),
            },
        );
        let initial_section = eval
            .project_battery_section(&draft, &item_eval)
            .expect("section available");
        let cut_dir = initial_section.cut_line.direction;
        let cut_perp = Vec2 {
            x: -cut_dir.y,
            y: cut_dir.x,
        };

        // 1. Cable exiting perpendicular to the cut line must be omitted from the section.
        let mut perp_cable = bat.clone();
        perp_cable.cable_exit = Vec2 {
            x: perp_cable.at.x + cut_perp.x * 12.0,
            y: perp_cable.at.y + cut_perp.y * 12.0,
        };
        let mut draft_perp = draft.clone();
        draft_perp.place(PlacementItem::Battery {
            battery: perp_cable.clone(),
        });
        let perp_eval = eval.evaluate_item(
            &draft_perp,
            &PlacementItem::Battery {
                battery: perp_cable,
            },
        );
        let section = eval
            .project_battery_section(&draft_perp, &perp_eval)
            .expect("perpendicular cable section");

        assert!(!section.is_schematic);
        assert!(!section.pcb_spans.is_empty());
        assert_eq!(section.battery_outline_sz.len(), 4);
        assert!(section.clearance_gap_mm.is_some());
        assert!(
            section
                .text_summary
                .iter()
                .any(|(k, _)| k == "Proposed case height")
        );
        assert!(
            !section
                .text_summary
                .iter()
                .any(|(k, _)| k == "Height limit"),
            "unset max_height_mm must stay hidden"
        );
        assert!(
            section.cable_spans_sz.is_empty(),
            "cable stub perpendicular to cut plane must be omitted: {:?}",
            section.cable_spans_sz
        );

        // 2. Cable exiting along the cut direction must be intersected.
        let mut along_cable = bat.clone();
        along_cable.cable_exit = Vec2 {
            x: along_cable.at.x + cut_dir.x * 17.0,
            y: along_cable.at.y + cut_dir.y * 17.0,
        };
        let mut draft_cable = draft.clone();
        draft_cable.place(PlacementItem::Battery {
            battery: along_cable.clone(),
        });
        let cable_eval = eval.evaluate_item(
            &draft_cable,
            &PlacementItem::Battery {
                battery: along_cable,
            },
        );
        let section_with_cable = eval
            .project_battery_section(&draft_cable, &cable_eval)
            .expect("cable-intersecting section");
        assert!(
            !section_with_cable.cable_spans_sz.is_empty(),
            "aligned cable stub must be intersected by cut plane"
        );
    }

    #[test]
    fn vertical_section_handles_non_axis_angle_inclined_obb_and_wedge_pocket() {
        let mut doc = ProjectDoc::empty("wedge", "Wedge");
        doc.boards.push(board("board", vec![], 1.6));
        let contours = vec![rectangle(10.0, 20.0, 130.0, 90.0)];
        let mut cfg = rigid_configuration("board");
        cfg.exterior_profile.typing_angle_deg = 8.0;
        doc.mechanical = Some(cfg);

        let mut bat = battery();
        bat.at = Vec2 { x: 70.0, y: 72.0 };
        bat.cable_exit = Vec2 { x: 84.0, y: 82.5 };
        bat.angle_deg = 37.0;
        bat.recess_in_wedge = true;
        bat.follow_underside = true;

        let (mut eval, draft) = setup_evaluator_and_draft(&doc, &contours, bat.clone());
        let item_eval = eval.evaluate_item(
            &draft,
            &PlacementItem::Battery {
                battery: bat.clone(),
            },
        );
        let section = eval
            .project_battery_section(&draft, &item_eval)
            .expect("sloped section");

        assert!(!section.is_schematic);
        let z0 = section.outer_bottom_profile_sz.first().unwrap().1;
        let z1 = section.outer_bottom_profile_sz.last().unwrap().1;
        assert!((z0 - z1).abs() > 0.1, "outer bottom must reflect slope");
        assert!(
            section.battery_outline_sz.len() >= 4,
            "3D OBB plane intersection must form polygon"
        );
        let fit = item_eval.battery_fit.as_ref().expect("sloped fit");
        let plane = fit.resolved_underside_plane.as_ref().expect("plane");
        let stock = fit.pocket_floor_stock_mm.expect("pocket stock");
        let pocket = section
            .pocket_floor_profile_sz
            .as_ref()
            .expect("pocket profile");
        assert_eq!(pocket.len(), 2);
        assert!(
            (pocket[1].1 - pocket[0].1).abs() > 0.05,
            "sloped pocket floor must slope along cut plane: {pocket:?}"
        );
        let cut = &section.cut_line;
        for &(s, pz) in pocket {
            let world = Vec2 {
                x: cut.origin.x + cut.direction.x * s,
                y: cut.origin.y + cut.direction.y * s,
            };
            let expected = plane.height_at(world) + stock / plane.cos;
            assert!(
                (pz - expected).abs() < 1e-5,
                "sloped pocket floor at s={s} must equal solved plane ({expected}), got {pz}"
            );
            assert!(
                pz > plane.height_at(world) + 0.5,
                "pocket floor must lie at least pocket stock above outer underside"
            );
        }
    }

    #[test]
    fn vertical_section_flat_recessed_pocket_uses_battery_z_below_inner_floor() {
        let mut doc = ProjectDoc::empty("flat-pocket", "Flat Pocket");
        doc.boards.push(board("board", vec![], 1.6));
        let contours = vec![rectangle(10.0, 20.0, 130.0, 90.0)];
        let mut cfg = rigid_configuration("board");
        cfg.exterior_profile.typing_angle_deg = 8.0;
        doc.mechanical = Some(cfg);

        let mut bat = battery();
        bat.at = Vec2 { x: 70.0, y: 72.0 };
        bat.cable_exit = Vec2 { x: 84.0, y: 72.0 };
        bat.angle_deg = 0.0;
        bat.recess_in_wedge = true;
        bat.follow_underside = false;

        let (mut eval, draft) = setup_evaluator_and_draft(&doc, &contours, bat.clone());
        let item_eval = eval.evaluate_item(
            &draft,
            &PlacementItem::Battery {
                battery: bat.clone(),
            },
        );
        let fit = item_eval.battery_fit.as_ref().expect("flat pocket fit");
        assert!(fit.recessed_in_wedge && !fit.sloped);
        assert!(fit.floor_z > fit.datums.battery_z + 1e-6);

        let section = eval
            .project_battery_section(&draft, &item_eval)
            .expect("flat recessed section");
        let pocket = section
            .pocket_floor_profile_sz
            .as_ref()
            .expect("flat recessed pocket profile");
        assert_eq!(pocket.len(), 2);
        for &(_, pz) in pocket {
            assert!(
                (pz - fit.datums.battery_z).abs() < 1e-5,
                "flat recessed pocket floor must equal battery_z ({}), got {pz}",
                fit.datums.battery_z
            );
            assert!(pz < section.inner_floor_z - 1e-3);
        }
    }

    #[test]
    fn vertical_section_omits_fabricated_floor_when_fit_missing() {
        let mut doc = ProjectDoc::empty("no-fit", "No Fit");
        doc.boards.push(board("board", vec![], 1.6));
        let contours = vec![rectangle(0.0, 0.0, 120.0, 70.0)];
        doc.mechanical = Some(rigid_configuration("board"));

        let bat = battery();
        let (mut eval, draft) = setup_evaluator_and_draft(&doc, &contours, bat.clone());
        let mut item_eval = eval.evaluate_item(&draft, &PlacementItem::Battery { battery: bat });
        item_eval.battery_fit = None;
        let section = eval
            .project_battery_section(&draft, &item_eval)
            .expect("section without fit");
        assert!(section.is_schematic);
        assert!(!section.inner_floor_z.is_finite());
        assert!(!section.deepest_bottom_z.is_finite());
        assert!(!section.enclosure_top_z.is_finite());
        assert!(
            section
                .text_summary
                .iter()
                .all(|(term, _)| term != "Inner floor Z"),
            "fabricated Inner floor Z must be omitted when fit is missing: {:?}",
            section.text_summary
        );
    }

    #[test]
    fn vertical_section_separates_off_cut_blocking_obstacle_and_reports_schematic_on_degenerate_outline()
     {
        let mut doc = ProjectDoc::empty("offcut", "Offcut");
        doc.boards.push(board(
            "board",
            vec!["mcu-east".into(), "mcu-north".into()],
            1.6,
        ));
        let mut conn_def = crate::test_support::definition("conn", "connector", None);
        conn_def.mechanical_profile = Some(MechanicalPartProfile {
            openings: Some(vec![CaseOpening {
                points: rectangle(-4.0, -4.0, 4.0, 4.0).points,
                z: 0.0,
                height: 3.0,
            }]),
            ..profile("conn")
        });
        doc.definitions.push(conn_def);
        doc.parts.push(part_full(
            "mcu-east",
            "conn",
            "J1",
            54.0,
            35.0,
            0.0,
            Side::Back,
        ));
        doc.parts.push(part_full(
            "mcu-north",
            "conn",
            "J2",
            40.0,
            46.0,
            0.0,
            Side::Back,
        ));
        let mut cfg = rigid_configuration("board");
        let layers = framed_sandwich_layers();
        cfg.architecture = EnclosureArchitecture::Sandwich { layers };
        doc.mechanical = Some(cfg);

        let contours = vec![rectangle(0.0, 0.0, 120.0, 70.0)];
        let mut bat = battery();
        bat.at = Vec2 { x: 40.0, y: 35.0 };
        bat.cable_exit = Vec2 { x: 57.0, y: 35.0 };

        let (mut eval, draft) = setup_evaluator_and_draft(&doc, &contours, bat.clone());
        let item_eval = eval.evaluate_item(
            &draft,
            &PlacementItem::Battery {
                battery: bat.clone(),
            },
        );
        let section = eval
            .project_battery_section(&draft, &item_eval)
            .expect("sandwich section");

        assert!(!section.sandwich_layers.is_empty());
        assert!(
            !section.off_cut_obstacles.is_empty(),
            "orthogonal off-cut blocker must be listed separately: obstacles={:?}",
            section.obstacles
        );

        // Degenerate/empty contours must mark section explicitly as schematic.
        let (mut empty_eval, empty_draft) = setup_evaluator_and_draft(&doc, &[], battery());
        let bare_eval =
            empty_eval.evaluate_item(&empty_draft, &PlacementItem::Battery { battery: battery() });
        let schem = empty_eval
            .project_battery_section(&empty_draft, &bare_eval)
            .expect("schematic fallback");
        assert!(schem.is_schematic);
        assert!(schem.schematic_reason.is_some());
    }

    #[test]
    fn vertical_section_carries_global_deepest_bottom_when_off_cut_corner_is_deeper() {
        let mut doc = switch_document(
            vec![part_at("sw-east", "mx", 76.0, 22.0)],
            vec![generator_definition(
                "mx",
                "ceoloide/switch_mx",
                serde_json::json!({}),
            )],
        );
        let contours = vec![rectangle(0.0, 0.0, 120.0, 90.0)];
        let mut cfg = rigid_configuration("board");
        cfg.exterior_profile.typing_angle_deg = 8.0;
        doc.mechanical = Some(cfg);

        // Front battery with an east limiting/blocking switch at (76, 22) forces an X cut at y = 22,
        // leaving the global rear deepest bottom at y = 90 well below the local cut profile.
        let mut bat = battery();
        bat.at = Vec2 { x: 60.0, y: 22.0 };
        bat.cable_exit = Vec2 { x: 72.0, y: 22.0 };
        bat.angle_deg = 0.0;
        let (mut eval, draft) = setup_evaluator_and_draft(&doc, &contours, bat.clone());
        let item_eval = eval.evaluate_item(&draft, &PlacementItem::Battery { battery: bat });
        let fit = item_eval.battery_fit.as_ref().expect("fit present");
        let section = eval
            .project_battery_section(&draft, &item_eval)
            .expect("section projected");

        let local_min_z = section
            .outer_bottom_profile_sz
            .iter()
            .map(|&(_, z)| z)
            .fold(f64::INFINITY, f64::min);
        assert!(
            section.cut_line.direction.x > 0.9,
            "expected X-dominated cut near y=22 away from rear deepest bottom, got {:?}",
            section.cut_line.direction
        );
        assert!(
            section.deepest_bottom_z < local_min_z - 0.5,
            "global deepest_bottom_z ({}) must be deeper than local X-cut profile min ({local_min_z})",
            section.deepest_bottom_z
        );
        assert!(
            ((section.enclosure_top_z - section.deepest_bottom_z) - section.enclosure_height_mm)
                .abs()
                < 1e-5,
            "height bracket datums must match solved enclosure height: top={}, bottom={}, h={}, fit={}",
            section.enclosure_top_z,
            section.deepest_bottom_z,
            section.enclosure_height_mm,
            fit.enclosure_height_mm
        );
    }

    #[test]
    fn vertical_section_suppresses_deepest_bottom_when_schematic_with_present_fit() {
        let mut doc = ProjectDoc::empty("schematic-fit", "Schematic Fit");
        doc.boards.push(board("board", vec![], 1.6));
        let contours = vec![rectangle(0.0, 0.0, 120.0, 90.0)];
        let mut cfg = rigid_configuration("board");
        cfg.exterior_profile.typing_angle_deg = 8.0;
        doc.mechanical = Some(cfg);

        // Place the battery off the board contours so `battery_fit` is still present with a
        // finite `deepest_bottom_z`, while the projected section falls back to schematic mode.
        let mut bat = battery();
        bat.at = Vec2 { x: 200.0, y: 200.0 };
        bat.cable_exit = Vec2 { x: 212.0, y: 200.0 };
        let (mut eval, draft) = setup_evaluator_and_draft(&doc, &contours, bat.clone());
        let item_eval = eval.evaluate_item(&draft, &PlacementItem::Battery { battery: bat });
        let fit = item_eval.battery_fit.as_ref().expect("fit present");
        let section = eval
            .project_battery_section(&draft, &item_eval)
            .expect("schematic section projected");

        assert!(fit.deepest_bottom_z.is_finite());
        assert!(section.is_schematic);
        assert!(!section.deepest_bottom_z.is_finite());
    }

    #[test]
    fn vertical_section_projects_flat_floor_battery_pocket_with_flat_outer_bottom() {
        let mut doc = ProjectDoc::empty("flat-pocket", "Flat Pocket");
        doc.boards.push(board("board", vec![], 1.6));
        let contours = vec![rectangle(0.0, 0.0, 120.0, 80.0)];
        let mut cfg = rigid_configuration("board");
        cfg.exterior_profile.typing_angle_deg = 0.0;
        cfg.bottom_thickness = 3.0;
        doc.mechanical = Some(cfg);

        let mut bat = battery();
        bat.at = Vec2 { x: 60.0, y: 40.0 };
        bat.cable_exit = Vec2 { x: 75.0, y: 40.0 };
        bat.recess_in_wedge = false;
        bat.recess_in_floor = true;
        let (mut eval, draft) = setup_evaluator_and_draft(&doc, &contours, bat.clone());
        let item_eval = eval.evaluate_item(&draft, &PlacementItem::Battery { battery: bat });
        let fit = item_eval.battery_fit.as_ref().expect("fit present");
        assert!(fit.recessed_in_floor && !fit.recessed_in_wedge);
        let stock = fit.pocket_floor_stock_mm.expect("pocket floor stock");
        assert!(
            (stock - 1.2).abs() < 1e-6,
            "expected 1.2 mm stock, got {stock}"
        );

        let section = eval
            .project_battery_section(&draft, &item_eval)
            .expect("section projected");
        let pocket = section
            .pocket_floor_profile_sz
            .as_ref()
            .expect("flat-floor pocket profile present");
        assert!(pocket.iter().all(|&(_, z)| {
            (z - fit.datums.battery_z).abs() < 1e-6 && z < section.inner_floor_z - 1e-6
        }));
        assert!(
            section
                .outer_bottom_profile_sz
                .iter()
                .all(|&(_, z)| (z - fit.bottom_z).abs() < 1e-6)
        );
        assert!(
            section
                .text_summary
                .iter()
                .any(|(term, val)| term == "Pocket floor stock" && val == "1.20 mm")
        );
    }
}
