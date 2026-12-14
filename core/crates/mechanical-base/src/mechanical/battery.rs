//! Battery space resolution, envelopes, cable exits, and keepouts.

use super::tilt::SlopedUnderside;
use super::types::MechanicalResolver;
use crate::geometry2d::{convex_hull as convex_envelope, inside_outline};
use crate::model::*;

pub struct BatterySpace {
    pub height: f64,
    pub foam_exclusions: Vec<Contour>,
}

struct BatteryFrame {
    x_axis: Vec2,
    y_axis: Vec2,
}

impl BatteryFrame {
    /// Orthonormal local frame for `angle_deg`, with exact `(1, 0), (0, 1)` at zero.
    fn from_angle(angle_deg: f64) -> Self {
        if angle_deg == 0.0 {
            return Self {
                x_axis: Vec2 { x: 1.0, y: 0.0 },
                y_axis: Vec2 { x: 0.0, y: 1.0 },
            };
        }
        let (sin, cos) = angle_deg.to_radians().sin_cos();
        Self {
            x_axis: Vec2 { x: cos, y: sin },
            y_axis: Vec2 { x: -sin, y: cos },
        }
    }

    fn to_world(&self, origin: Vec2, local: Vec2) -> Vec2 {
        Vec2 {
            x: origin.x + self.x_axis.x * local.x + self.y_axis.x * local.y,
            y: origin.y + self.x_axis.y * local.x + self.y_axis.y * local.y,
        }
    }

    fn to_local(&self, delta: Vec2) -> Vec2 {
        Vec2 {
            x: delta.x * self.x_axis.x + delta.y * self.x_axis.y,
            y: delta.x * self.y_axis.x + delta.y * self.y_axis.y,
        }
    }
}

fn oriented_rect_corners(center: Vec2, hx: f64, hy: f64, angle_deg: f64) -> [Vec2; 4] {
    if angle_deg == 0.0 {
        return crate::geometry2d::rect_corners(
            Vec2 {
                x: center.x - hx,
                y: center.y - hy,
            },
            Vec2 {
                x: center.x + hx,
                y: center.y + hy,
            },
        );
    }
    let frame = BatteryFrame::from_angle(angle_deg);
    [
        Vec2 { x: -hx, y: -hy },
        Vec2 { x: hx, y: -hy },
        Vec2 { x: hx, y: hy },
        Vec2 { x: -hx, y: hy },
    ]
    .map(|local| frame.to_world(center, local))
}

pub fn resolve_battery_space(
    resolver: &mut MechanicalResolver<'_>,
    contours: &[Contour],
) -> Option<BatterySpace> {
    let config = resolver.config;
    let battery_height = config.battery_height();
    if config
        .battery
        .as_ref()
        .is_some_and(|battery| !battery.angle_deg.is_finite())
    {
        resolver.issue(
            "battery-angle",
            Severity::Error,
            "Battery yaw must be a finite angle in degrees.",
            vec!["battery".into()],
        );
        return None;
    }
    let mut foam_exclusions = Vec::new();
    if let Some(battery) = &config.battery {
        if [battery.size.x, battery.size.y, battery.size.z]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            resolver.issue(
                "battery-size",
                Severity::Error,
                "Battery dimensions must be positive finite millimetres.",
                vec!["battery".into()],
            );
            return None;
        }
        let sloped = sloped_plane_for_battery(config, battery);
        let envelope = effective_battery_envelope(battery, sloped.as_ref(), config.clearance);
        if ![
            battery.at.x,
            battery.at.y,
            battery.cable_exit.x,
            battery.cable_exit.y,
        ]
        .iter()
        .all(|v| v.is_finite())
            || !crate::geometry2d::polygon_within_contours(&envelope, contours)
        {
            resolver.issue(
                "battery-containment",
                Severity::Error,
                "Battery envelope lies outside the assembly outline.",
                vec!["battery".into()],
            );
        } else if !inside_outline(battery.cable_exit, contours) {
            resolver.issue(
                "battery-exit-containment",
                Severity::Error,
                "Battery cable exit lies outside the assembly outline.",
                vec!["battery".into()],
            );
        }
        let cable_width = battery.cable_width.unwrap_or(2.0);
        if !cable_width.is_finite() || cable_width <= 0.0 {
            resolver.issue(
                "battery-cable-width",
                Severity::Error,
                "Battery cable clearance width must be positive finite millimetres.",
                vec!["battery".into()],
            );
        } else {
            let access = effective_battery_access_envelope(
                battery,
                sloped.as_ref(),
                envelope,
                cable_width,
                config.clearance,
            );
            if !crate::geometry2d::polygon_within_contours(&access, contours) {
                resolver.issue(
                    "battery-cable-containment",
                    Severity::Error,
                    "Battery cable clearance envelope crosses the assembly outline.",
                    vec!["battery".into()],
                );
            }
            for mount in super::rules::all_active_mounts(config) {
                if mount_hits_battery_access(&access, mount) {
                    resolver.issue(
                        &format!("battery-mount:{}", mount.id),
                        Severity::Error,
                        "Mount overlaps the battery access envelope.",
                        vec!["battery".into(), mount.id.clone()],
                    );
                }
            }
            foam_exclusions.push(Contour {
                points: access,
                hole: true,
            });
            resolver.issue(
                "battery-cable-envelope",
                Severity::Info,
                if battery.cable_width.is_none() {
                    "Bottom foam excludes a conservative battery-to-cable envelope using the default 2 mm cable width; review cable fit."
                } else {
                    "Bottom foam excludes a conservative battery-to-cable envelope using the configured cable width."
                },
                vec!["battery".into(), "bottom-foam".into()],
            );
        }
        if let BatteryPlacement::UnderController { part_id } = &battery.placement {
            emit_under_controller_diagnostics(resolver, config, battery, part_id);
        }
        resolver.issue(
            "battery-fit",
            Severity::Warning,
            "Battery envelope and cable exit require mechanical fit review; retention features are not generated.",
            vec!["battery".into()],
        );
    }
    Some(BatterySpace {
        height: battery_height,
        foam_exclusions,
    })
}

/// Battery-local axes `(x_axis, y_axis)` for a yaw in degrees.
///
/// The zero-angle fast path returns the exact world axes so legacy,
/// unrotated cells keep bit-identical geometry.
pub fn battery_local_frame(angle_deg: f64) -> (Vec2, Vec2) {
    let frame = BatteryFrame::from_angle(angle_deg);
    (frame.x_axis, frame.y_axis)
}

/// The cable exit for `battery` after rotating its cell by `next_angle_deg`,
/// keeping the exit rigidly attached to the cell.
pub fn rotated_battery_exit(battery: &MechanicalBattery, next_angle_deg: f64) -> Vec2 {
    let delta = next_angle_deg - battery.angle_deg;
    if delta == 0.0 {
        return battery.cable_exit;
    }
    let rel = Vec2 {
        x: battery.cable_exit.x - battery.at.x,
        y: battery.cable_exit.y - battery.at.y,
    };
    let (sin, cos) = delta.to_radians().sin_cos();
    let rot = crate::geometry2d::rotate_point(rel, sin, cos);
    Vec2 {
        x: battery.at.x + rot.x,
        y: battery.at.y + rot.y,
    }
}

/// The four edge exits a rotated cell evaluates for cable routing, in the
/// placement order: `+x`, `-x`, `+y`, `-y`, each `stub_mm` beyond its edge.
pub fn battery_edge_exits(at: Vec2, size: Vec2, angle_deg: f64, stub_mm: f64) -> [Vec2; 4] {
    let (hx, hy) = (size.x / 2.0, size.y / 2.0);
    let frame = BatteryFrame::from_angle(angle_deg);
    [
        Vec2 {
            x: hx + stub_mm,
            y: 0.0,
        },
        Vec2 {
            x: -hx - stub_mm,
            y: 0.0,
        },
        Vec2 {
            x: 0.0,
            y: hy + stub_mm,
        },
        Vec2 {
            x: 0.0,
            y: -hy - stub_mm,
        },
    ]
    .map(|offset| frame.to_world(at, offset))
}

pub fn battery_envelope(battery: &MechanicalBattery, margin: f64) -> Vec<Vec2> {
    oriented_rect_corners(
        battery.at,
        battery.size.x / 2.0 + margin,
        battery.size.y / 2.0 + margin,
        battery.angle_deg,
    )
    .to_vec()
}

/// Whether a mount's boss (or hole) reaches into a battery access polygon.
pub fn mount_hits_battery_access(access: &[Vec2], mount: &Mount) -> bool {
    let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.;
    boardstudio_contracts::polygon_contains(access, mount.at)
        || crate::geometry2d::point_ring_distance(mount.at, access) < radius
}

/// Whether a mount's boss (or hole) reaches into an exact arc-preserving ring.
pub fn mount_hits_exact_ring(ring: &ExactRing, mount: &Mount) -> bool {
    let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.;
    crate::geometry::exact_ring_contains(ring, mount.at)
        || crate::geometry::point_exact_ring_distance(mount.at, ring) < radius
}

/// The cable exit for `battery` resized to `size`, kept on the same cell edge.
///
/// An exit past one edge keeps its stub length beyond that edge and its offset
/// along it (clamped to the new edge); an exit inside the cell is left alone.
/// Rotated cells clamp in their own local frame and rotate back.
pub fn resized_battery_exit(battery: &MechanicalBattery, size: Vec3) -> Vec2 {
    let offset = Vec2 {
        x: battery.cable_exit.x - battery.at.x,
        y: battery.cable_exit.y - battery.at.y,
    };
    if battery.angle_deg == 0.0 {
        return cell_edge_exit(offset, battery.size, size).map_or(battery.cable_exit, |exit| {
            Vec2 {
                x: battery.at.x + exit.x,
                y: battery.at.y + exit.y,
            }
        });
    }
    let frame = BatteryFrame::from_angle(battery.angle_deg);
    let local_offset = frame.to_local(offset);
    cell_edge_exit(local_offset, battery.size, size)
        .map_or(battery.cable_exit, |exit| frame.to_world(battery.at, exit))
}

/// Cell-local edge clamp shared by axis-aligned and rotated exits.
fn cell_edge_exit(offset: Vec2, old_size: Vec3, new_size: Vec3) -> Option<Vec2> {
    let (hx, hy) = (old_size.x / 2.0, old_size.y / 2.0);
    let (beyond_x, beyond_y) = (offset.x.abs() - hx, offset.y.abs() - hy);
    if beyond_x <= 0.0 && beyond_y <= 0.0 {
        return None;
    }
    let (nx, ny) = (new_size.x / 2.0, new_size.y / 2.0);
    Some(if beyond_x >= beyond_y {
        Vec2 {
            x: offset.x.signum() * (nx + beyond_x),
            y: offset.y.clamp(-ny, ny),
        }
    } else {
        Vec2 {
            x: offset.x.clamp(-nx, nx),
            y: offset.y.signum() * (ny + beyond_y),
        }
    })
}

/// The battery's cell-and-cable keepout polygon, `margin` mm clear of the cell.
pub fn battery_keepout(battery: &MechanicalBattery, margin: f64) -> Vec<Vec2> {
    effective_battery_keepout(battery, None, margin)
}

/// Returns the sloped underside unit plane when `battery` is recessed and configured
/// to follow a supported underside tilt. The orientation and XY projection depend only
/// on tilt angles, so dummy XY bounds are used safely.
pub fn sloped_plane_for_battery(
    config: &MechanicalConfiguration,
    battery: &MechanicalBattery,
) -> Option<SlopedUnderside> {
    (battery.recess_in_wedge
        && battery.follow_underside
        && SlopedUnderside::supports_wedge_recess(config))
    .then(|| {
        SlopedUnderside::from_tilt_angles(
            config.exterior_profile.typing_angle_deg,
            config.exterior_profile.tenting_angle_deg,
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 1.0, y: 1.0 },
            0.0,
        )
    })
    .flatten()
}

/// Offsets a convex 2D polygon outward by `margin` mm via edge-line intersections.
fn expand_convex_polygon(hull: &[Vec2], margin: f64) -> Vec<Vec2> {
    if !margin.is_finite() || margin <= 0.0 || hull.len() < 3 {
        return hull.to_vec();
    }
    let mut pts = Vec::with_capacity(hull.len());
    for &p in hull {
        let duplicate = pts
            .last()
            .is_some_and(|prev: &Vec2| (p.x - prev.x).hypot(p.y - prev.y) <= 1e-9);
        if !duplicate {
            pts.push(p);
        }
    }
    if pts.len() >= 2
        && let (Some(&first), Some(&last)) = (pts.first(), pts.last())
        && (first.x - last.x).hypot(first.y - last.y) <= 1e-9
    {
        pts.pop();
    }
    let n = pts.len();
    if n < 3 {
        return hull.to_vec();
    }
    if boardstudio_contracts::polygon_signed_area(&pts) < 0.0 {
        pts.reverse();
    }
    let mut normals = Vec::with_capacity(n);
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = dx.hypot(dy);
        if len <= 1e-12 {
            return hull.to_vec();
        }
        // CCW edge: outward unit normal points right of `(dx, dy)`.
        normals.push(Vec2 {
            x: dy / len,
            y: -dx / len,
        });
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let v = pts[i];
        let n_prev = normals[(i + n - 1) % n];
        let n_curr = normals[i];
        let det = n_prev.x * n_curr.y - n_prev.y * n_curr.x;
        if det.abs() > 1e-6 {
            let d_prev = n_prev.x * v.x + n_prev.y * v.y + margin;
            let d_curr = n_curr.x * v.x + n_curr.y * v.y + margin;
            out.push(Vec2 {
                x: (d_prev * n_curr.y - n_prev.y * d_curr) / det,
                y: (n_prev.x * d_curr - d_prev * n_curr.x) / det,
            });
        } else {
            out.push(Vec2 {
                x: v.x + n_curr.x * margin,
                y: v.y + n_curr.y * margin,
            });
        }
    }
    out
}

pub(super) fn visit_cell_corners(
    battery: &MechanicalBattery,
    pose: Pose3,
    mut visit: impl FnMut(Vec3),
) {
    let hx = battery.size.x / 2.0;
    let hy = battery.size.y / 2.0;
    let hz = battery.size.z / 2.0;
    for sx in [-1.0, 1.0] {
        for sy in [-1.0, 1.0] {
            for sz in [-1.0, 1.0] {
                let p = pose.transform_point(Vec3 {
                    x: sx * hx,
                    y: sy * hy,
                    z: sz * hz,
                });
                visit(p);
            }
        }
    }
}

/// Exact 2D convex shadow of all 8 corners of a sloped battery cell, expanded by `margin`.
pub fn sloped_battery_envelope(
    battery: &MechanicalBattery,
    sloped: &SlopedUnderside,
    margin: f64,
) -> Vec<Vec2> {
    let pose = sloped.battery_pose_on_floor(battery, 0.0);
    let mut corners = Vec::with_capacity(8);
    visit_cell_corners(battery, pose, |p| corners.push(Vec2 { x: p.x, y: p.y }));
    let hull = convex_envelope(corners);
    expand_convex_polygon(&hull, margin)
}

/// Battery body envelope accounting for underside tilt when `sloped` is active.
pub fn effective_battery_envelope(
    battery: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    margin: f64,
) -> Vec<Vec2> {
    match sloped {
        Some(plane) => sloped_battery_envelope(battery, plane, margin),
        None => battery_envelope(battery, margin),
    }
}

pub(super) fn effective_battery_access_envelope(
    battery: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    mut access_points: Vec<Vec2>,
    cable_width: f64,
    margin: f64,
) -> Vec<Vec2> {
    let clearance = cable_width / 2.0 + margin;
    if let Some(plane) = sloped {
        let local = BatteryFrame::from_angle(battery.angle_deg).to_local(Vec2 {
            x: battery.cable_exit.x - battery.at.x,
            y: battery.cable_exit.y - battery.at.y,
        });
        let posed = plane
            .battery_pose_on_floor(battery, 0.0)
            .transform_point(Vec3 {
                x: local.x,
                y: local.y,
                z: 0.0,
            });
        access_points.extend(oriented_rect_corners(
            Vec2 {
                x: posed.x,
                y: posed.y,
            },
            clearance,
            clearance,
            battery.angle_deg,
        ));
    }
    access_points.extend(oriented_rect_corners(
        battery.cable_exit,
        clearance,
        clearance,
        battery.angle_deg,
    ));
    convex_envelope(access_points)
}

/// Cell-and-cable keepout accounting for underside tilt when `sloped` is active.
pub fn effective_battery_keepout(
    battery: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    margin: f64,
) -> Vec<Vec2> {
    let envelope = effective_battery_envelope(battery, sloped, margin);
    effective_battery_access_envelope(
        battery,
        sloped,
        envelope,
        battery.cable_width.unwrap_or(2.0),
        margin,
    )
}

/// Precise under-controller diagnostics: identity, controller kind,
/// same-board ownership, mount/corridor existence, then corridor fit.
fn emit_under_controller_diagnostics(
    resolver: &mut MechanicalResolver<'_>,
    config: &MechanicalConfiguration,
    battery: &MechanicalBattery,
    part_id: &str,
) {
    use super::battery_under_controller as under;
    let target = match under::resolve_under_controller_target(
        resolver.document,
        &config.board_id,
        part_id,
    ) {
        Ok(target) => target,
        Err(error) => {
            let diagnostic = error.diagnostic(part_id);
            resolver.issue(
                diagnostic.code,
                diagnostic.severity,
                &diagnostic.message,
                diagnostic.targets,
            );
            return;
        }
    };
    let resolved = under::resolve_under_controller_mount(
        resolver.document,
        &config.board_id,
        target.part,
        target.definition,
        config.pcb_thickness,
    );
    if let Some(diagnostic) = under::mount_diagnostic(
        part_id,
        resolved.mount_error.as_ref(),
        resolved.no_corridor.as_ref(),
    ) {
        resolver.issue(
            diagnostic.code,
            diagnostic.severity,
            &diagnostic.message,
            diagnostic.targets,
        );
        return;
    }
    if let (Some(mount), Some(corridor)) = (resolved.mount.as_ref(), resolved.corridor.as_ref()) {
        let check = under::check_under_controller_fit(battery, mount, corridor, config);
        for diagnostic in &check.diagnostics {
            resolver.issue(
                diagnostic.code,
                diagnostic.severity.clone(),
                &diagnostic.message,
                diagnostic.targets.clone(),
            );
        }
    }
}

#[cfg(test)]
mod tests;
