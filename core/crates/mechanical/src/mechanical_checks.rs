//! Local process screening; these checks are not supplier approval.
use crate::model::{
    Contour, Finding, MechanicalAssembly, MechanicalConfiguration, Mount, MountKind, PlateMethod,
    Scope, Severity, Vec2,
};
use boardstudio_contracts::polygon_contains;

use crate::case::offset_opening;
use crate::geometry2d::{distance, point_segment_distance, points_bounds as bounds, ring_distance};

const JLC_NPTH_MIN: f64 = 0.5;
const JLC_SLOT_MIN: f64 = 1.0;
const RECOMMENDED_WEB: f64 = 1.0;
const EPSILON: f64 = 1e-7;

pub fn propose_mounts(config: &MechanicalConfiguration, contours: &[Contour]) -> Vec<Mount> {
    propose_mounts_for(config, contours, 3.0, 3.0, None)
}

pub(crate) fn propose_closure_bosses(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    height: f64,
) -> Vec<Mount> {
    use crate::model::ManufacturingProcessProfile::*;
    let process = config
        .part_processes
        .iter()
        .flatten()
        .find(|process| process.part_id == "bottom");
    let radial_wall = match process.and_then(|process| process.profile) {
        Some(Jlc3dpFdm) => 1.2,
        Some(Jlc3dpSla | Jlc3dpMjfSls | JlcCncMetal) => 1.0,
        Some(JlcCncPlastic) => 1.5,
        // Match the legacy 6 mm boss used by closure initialization.
        Some(JlcPcbFr4) | None => 1.9,
    };
    let hole_diameter = 2.2;
    propose_mounts_for(
        config,
        contours,
        hole_diameter,
        hole_diameter / 2.0 + radial_wall,
        Some(height),
    )
}

fn propose_mounts_for(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    hole_diameter: f64,
    radius: f64,
    height: Option<f64>,
) -> Vec<Mount> {
    let mut proposals: Vec<Mount> = vec![];
    let spacing = 2.0 * radius
        + if height.is_some() {
            config.clearance
        } else {
            0.0
        };
    let margin = radius + config.clearance.max(0.2);
    let contour_bounds: Vec<(Vec2, Vec2)> = contours.iter().map(|c| bounds(&c.points)).collect();
    let hole_indices: Vec<usize> = contours
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.hole.then_some(i))
        .collect();
    let occupied_mounts: Vec<(Vec2, f64)> = config
        .mounts
        .iter()
        .chain(config.closure_mounts.iter().flatten())
        .map(|mount| {
            let limit = radius
                + mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0
                + config.clearance;
            (mount.at, limit)
        })
        .collect();
    let battery_box = config.battery.as_ref().map(|battery| {
        (
            battery.at,
            battery.size.x / 2.0 + margin,
            battery.size.y / 2.0 + margin,
        )
    });
    for (outer_idx, contour) in contours.iter().enumerate().filter(|(_, c)| !c.hole) {
        let (min, max) = contour_bounds[outer_idx];
        let columns = (((max.x - min.x) / 2.0).ceil() as usize).clamp(1, 80);
        let rows = (((max.y - min.y) / 2.0).ceil() as usize).clamp(1, 80);
        for at in (0..=rows).flat_map(|row| {
            (0..=columns).map(move |column| Vec2 {
                x: min.x + margin + (max.x - min.x - 2.0 * margin) * column as f64 / columns as f64,
                y: min.y + margin + (max.y - min.y - 2.0 * margin) * row as f64 / rows as f64,
            })
        }) {
            if battery_box
                .is_some_and(|(bat, hx, hy)| (at.x - bat.x).abs() < hx && (at.y - bat.y).abs() < hy)
            {
                continue;
            }
            if occupied_mounts
                .iter()
                .any(|&(mount_at, limit)| distance(mount_at, at) < limit)
            {
                continue;
            }
            if proposals.iter().any(|m| distance(m.at, at) < spacing) {
                continue;
            }
            if !polygon_contains(&contour.points, at)
                || hole_indices.iter().any(|&hi| {
                    let (hmin, hmax) = contour_bounds[hi];
                    at.x >= hmin.x
                        && at.x <= hmax.x
                        && at.y >= hmin.y
                        && at.y <= hmax.y
                        && polygon_contains(&contours[hi].points, at)
                })
            {
                continue;
            }
            let edge_clear = contours
                .iter()
                .zip(&contour_bounds)
                .all(|(c, &(cmin, cmax))| {
                    if at.x < cmin.x - margin
                        || at.x > cmax.x + margin
                        || at.y < cmin.y - margin
                        || at.y > cmax.y + margin
                    {
                        return true;
                    }
                    (0..c.points.len()).all(|i| {
                        point_segment_distance(at, c.points[i], c.points[(i + 1) % c.points.len()])
                            >= margin
                    })
                });
            if edge_clear {
                proposals.push(Mount {
                    id: format!("mount-proposal-{}", proposals.len() + 1),
                    at,
                    kind: if height.is_some() {
                        MountKind::Boss
                    } else {
                        MountKind::Hole
                    },
                    hole_diameter,
                    boss_diameter: Some(2.0 * radius),
                    height,
                });
            }
        }
    }
    // Pick well-separated supports rather than clustering at the first clear corner.
    let mut selected: Vec<Mount> = vec![];
    while !proposals.is_empty() && selected.len() < 4 {
        let index = if selected.is_empty() {
            0
        } else {
            proposals
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| {
                    let min_gap = |mount: &Mount| {
                        selected
                            .iter()
                            .map(|other| distance(mount.at, other.at))
                            .fold(f64::INFINITY, f64::min)
                    };
                    min_gap(a).total_cmp(&min_gap(b))
                })
                .map(|(index, _)| index)
                .unwrap_or(0)
        };
        selected.push(proposals.remove(index));
    }
    selected
}

pub fn apply_allowance(config: &MechanicalConfiguration, assembly: &mut MechanicalAssembly) {
    assembly.nominal_plate_contours = assembly.plate_contours.clone();
    let allowance = config.opening_allowance.unwrap_or(0.0);
    if allowance == 0.0 {
        return;
    }
    let failure = |message: String| Finding {
        id: "mechanical:opening-allowance".into(),
        severity: Severity::Error,
        scope: Scope::Case,
        message,
        target_ids: vec!["plate".into()],
    };
    if !allowance.is_finite() || allowance.abs() > 1.0 {
        assembly.diagnostics.push(failure("Opening allowance must be finite and within ±1 mm. Confirm fit against the profile's functional engagement dimensions.".into()));
        assembly.generation_blocked = true;
        return;
    }
    let mut adjusted = vec![];
    for contour in &assembly.nominal_plate_contours {
        if !contour.hole {
            adjusted.push(contour.clone());
            continue;
        }
        match offset_opening(&contour.points, allowance) {
            Some(points) => adjusted.push(Contour { hole: true, points }),
            None => {
                assembly.diagnostics.push(failure("Opening allowance collapses or splits a functional opening. Reduce the allowance or choose a compatible profile.".into()));
                assembly.generation_blocked = true;
                return;
            }
        }
    }
    assembly.plate_contours = adjusted.clone();
    if let Some(plate) = assembly
        .case
        .bodies
        .iter_mut()
        .find(|entry| entry.body.id == "plate")
    {
        plate.contours = adjusted;
    }
    assembly.diagnostics.push(Finding { id: "mechanical:fit-review".into(), severity: Severity::Warning, scope: Scope::Case, message: format!("An explicit {allowance:+.3} mm radial opening allowance changes nominal functional fit. Verify engagement with a sample; foam retains its nominal exclusions."), target_ids: vec!["plate".into()] });
}

pub fn check(config: &MechanicalConfiguration, contours: &[Contour]) -> Vec<Finding> {
    let mut findings = vec![];
    let mut add = |id: String, severity, message: String| {
        findings.push(Finding {
            id: format!("mechanical:process:{id}"),
            severity,
            scope: Scope::Case,
            message,
            target_ids: vec!["plate".into()],
        })
    };
    for process in config.part_processes.iter().flatten() {
        if !matches!(
            process.constraints_version.as_str(),
            "2026-09-24" | "2026-11-jlc-v1"
        ) {
            add(
                format!("version:{}", process.part_id),
                Severity::Error,
                format!(
                    "Part {} uses unsupported constraints version {}; select a supported process profile before export.",
                    process.part_id, process.constraints_version
                ),
            );
        }
        let disabled_foam = matches!(process.part_id.as_str(), "plate-foam" | "bottom-foam")
            && process.thickness == 0.0
            && expected_layer_thickness(config, &process.part_id) == Some(0.0);
        if process.material.trim().is_empty()
            || !process.thickness.is_finite()
            || (process.thickness <= 0.0 && !disabled_foam)
        {
            add(
                format!("stock:{}", process.part_id),
                Severity::Error,
                format!(
                    "Part {} requires a material and positive stock thickness.",
                    process.part_id
                ),
            );
        }
        let expected_thickness = expected_layer_thickness(config, &process.part_id);
        if expected_thickness.is_some_and(|expected| (process.thickness - expected).abs() > EPSILON)
        {
            add(
                format!("stack-process:{}", process.part_id),
                Severity::Error,
                format!(
                    "Part {} stock thickness disagrees with the resolved stack. Change its stack thickness and regenerate before export.",
                    process.part_id
                ),
            );
        }
        if process.part_id == "plate"
            && ((process.thickness - config.plate_thickness).abs() > EPSILON
                || process.method != config.method)
        {
            add("plate-process".into(), Severity::Error, "The plate process record must match the assembly plate method and thickness; change the shared plate settings to regenerate its geometry.".into());
        }
    }
    if config.method == PlateMethod::PcbFr4 {
        add("constraints".into(), Severity::Info, "JLC PCB capability snapshot 2026-09-24: documented minimum NPTH 0.5 mm, non-plated slot 1.0 mm; slot tolerance ±0.2 mm. Supplier review is required for routing shape and stock selection.".into());
        for mount in &config.mounts {
            if mount.hole_diameter < JLC_NPTH_MIN {
                add(
                    format!("drill:{}", mount.id),
                    Severity::Error,
                    format!(
                        "Mount {} has a {:.3} mm unplated hole; JLC's documented minimum is 0.5 mm.",
                        mount.id, mount.hole_diameter
                    ),
                );
            }
        }
        for (index, contour) in contours.iter().enumerate().filter(|(_, c)| c.hole) {
            let (min, max) = bounds(&contour.points);
            if (max.x - min.x).min(max.y - min.y) + EPSILON < JLC_SLOT_MIN {
                add(
                    format!("slot:{index}"),
                    Severity::Error,
                    format!(
                        "Opening {index} is narrower than JLC's documented 1.0 mm non-plated slot minimum."
                    ),
                );
            }
            if sharp_corner(&contour.points) {
                add(
                    format!("corner:{index}"),
                    Severity::Error,
                    format!(
                        "Opening {index} contains a sharp routed corner. Select a reviewed rounded profile; JLC does not support sharp rectangular routed openings."
                    ),
                );
            }
        }
    }
    if config.method == PlateMethod::Cnc {
        for (index, contour) in contours.iter().enumerate().filter(|(_, c)| c.hole) {
            if sharp_corner(&contour.points) {
                add(
                    format!("cnc-corner:{index}"),
                    Severity::Warning,
                    format!(
                        "Opening {index} has sharp internal corners. Review tool radius or a profile-approved relief without changing switch engagement."
                    ),
                );
            }
        }
    }
    if matches!(config.method, PlateMethod::Printed | PlateMethod::Cnc)
        && config.wall_thickness < 1.0
    {
        add("wall".into(), Severity::Warning, "Walls below 1.0 mm require material and supplier review; 1.0 mm is a screening recommendation, not a documented process limit.".into());
    }
    // Internal closures are validated against their case lands by the generator;
    // their independent positions intentionally lie outside the floating plate.
    let internal_closures =
        config.internal_gasket.is_some() && config.mount == crate::model::MechanicalMount::Gasket;
    let mounts: Vec<_> = config
        .mounts
        .iter()
        .chain(
            config
                .closure_mounts
                .iter()
                .flatten()
                .filter(|_| !internal_closures),
        )
        .collect();
    for (index, mount) in mounts.iter().enumerate() {
        let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0;
        let material = contours
            .iter()
            .filter(|c| !c.hole)
            .any(|c| polygon_contains(&c.points, mount.at))
            && !contours
                .iter()
                .filter(|c| c.hole)
                .any(|c| polygon_contains(&c.points, mount.at));
        let edge_clear = contours.iter().all(|c| {
            (0..c.points.len()).all(|i| {
                point_segment_distance(mount.at, c.points[i], c.points[(i + 1) % c.points.len()])
                    + EPSILON
                    >= radius + config.clearance
            })
        });
        if !material || !edge_clear {
            add(
                format!("mount-material:{}", mount.id),
                Severity::Error,
                format!(
                    "Mount {} does not leave material for its full hole/boss and clearance envelope. Move it away from the edge or opening.",
                    mount.id
                ),
            );
        }
        for other in mounts.iter().skip(index + 1) {
            let other_radius = other.boss_diameter.unwrap_or(other.hole_diameter) / 2.0;
            if distance(mount.at, other.at) < radius + other_radius + config.clearance {
                add(
                    format!("mount-overlap:{}:{}", mount.id, other.id),
                    Severity::Error,
                    format!(
                        "Mounts {} and {} overlap their clearance envelopes. Keep closure screws separate from suspension hardware.",
                        mount.id, other.id
                    ),
                );
            }
        }
    }
    for (index, hole) in contours.iter().enumerate().filter(|(_, c)| c.hole) {
        if !contours.iter().filter(|c| !c.hole).any(|outer| {
            hole.points
                .iter()
                .all(|p| polygon_contains(&outer.points, *p))
        }) {
            add(
                format!("outside:{index}"),
                Severity::Error,
                format!(
                    "Opening {index} lies outside the plate material. Move the component or enlarge the nominal plate outline."
                ),
            );
        }
    }
    for (index, a) in contours.iter().enumerate() {
        for (other, b) in contours.iter().enumerate().skip(index + 1) {
            if !a.hole && !b.hole {
                continue;
            }
            let distance = ring_distance(&a.points, &b.points);
            if distance <= EPSILON {
                add(
                    format!("intersection:{index}:{other}"),
                    Severity::Error,
                    format!(
                        "Contours {index} and {other} intersect; resolve overlapping openings or openings crossing the plate boundary."
                    ),
                );
            } else if distance < RECOMMENDED_WEB {
                add(
                    format!("web:{index}:{other}"),
                    Severity::Warning,
                    format!(
                        "Contours {index} and {other} leave {distance:.3} mm of material. The 1.0 mm web screening recommendation requires material and supplier review."
                    ),
                );
            }
        }
    }
    findings
}

fn expected_layer_thickness(config: &MechanicalConfiguration, part_id: &str) -> Option<f64> {
    match part_id {
        "plate" => Some(config.plate_thickness),
        "bottom" => Some(config.bottom_thickness),
        "plate-foam" => Some(config.plate_foam_thickness),
        "bottom-foam" => Some(config.bottom_foam_thickness),
        _ => None,
    }
}

fn sharp_corner(points: &[Vec2]) -> bool {
    if points.len() < 3 {
        return false;
    }
    (0..points.len()).any(|i| {
        let a = points[(i + points.len() - 1) % points.len()];
        let b = points[i];
        let c = points[(i + 1) % points.len()];
        let u = Vec2 {
            x: a.x - b.x,
            y: a.y - b.y,
        };
        let v = Vec2 {
            x: c.x - b.x,
            y: c.y - b.y,
        };
        let lengths = (u.x * u.x + u.y * u.y).sqrt() * (v.x * v.x + v.y * v.y).sqrt();
        lengths > EPSILON && (u.x * v.x + u.y * v.y) / lengths > -0.5
    })
}

pub fn check_specifications(
    config: &MechanicalConfiguration,
    assembly: &crate::model::CaseAssemblyIR,
) -> Vec<Finding> {
    let mut findings = vec![];
    let mut ids = std::collections::HashSet::new();
    for specification in config.hardware.iter().flatten() {
        let target_exists = assembly.bodies.iter().any(|part| {
            part.body.id == specification.part_id
                && part
                    .body
                    .mounts
                    .iter()
                    .flatten()
                    .any(|mount| mount.id == specification.feature_id)
        });
        if specification.id.trim().is_empty()
            || !ids.insert(specification.id.clone())
            || specification.designation.trim().is_empty()
            || specification.thread.trim().is_empty()
            || !specification.length.is_finite()
            || specification.length <= 0.0
            || specification.quantity == 0
            || !target_exists
        {
            findings.push(Finding {
                id: format!("mechanical:hardware:{}", specification.id),
                severity: Severity::Error, scope: Scope::Case,
                message: "Hardware requires a unique id, designation, thread, positive length and quantity, and an existing mounting feature on the selected generated part.".into(),
                target_ids: vec![specification.part_id.clone(), specification.feature_id.clone()],
            });
        }
    }
    ids.clear();
    for specification in config.critical_fits.iter().flatten() {
        let coordinates = [
            specification.from.x,
            specification.from.y,
            specification.to.x,
            specification.to.y,
        ];
        if specification.id.trim().is_empty()
            || !ids.insert(specification.id.clone())
            || specification.label.trim().is_empty()
            || specification.tolerance.trim().is_empty()
            || coordinates.iter().any(|value| !value.is_finite())
            || distance(specification.to, specification.from) <= EPSILON
            || !assembly
                .bodies
                .iter()
                .any(|part| part.body.id == specification.part_id)
        {
            findings.push(Finding {
                id: format!("mechanical:critical-fit:{}", specification.id),
                severity: Severity::Error, scope: Scope::Case,
                message: "Critical fits require a unique id, label, tolerance, distinct finite dimension endpoints, and an existing generated part.".into(),
                target_ids: vec![specification.part_id.clone()],
            });
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    fn square(x: f64, y: f64, size: f64) -> Vec<Vec2> {
        vec![
            Vec2 { x, y },
            Vec2 { x: x + size, y },
            Vec2 {
                x: x + size,
                y: y + size,
            },
            Vec2 { x, y: y + size },
        ]
    }
    #[test]
    fn detects_crossings_and_remaining_web() {
        assert_eq!(
            ring_distance(&square(0.0, 0.0, 2.0), &square(1.0, 1.0, 2.0)),
            0.0
        );
        assert!(
            (ring_distance(&square(0.0, 0.0, 2.0), &square(2.4, 0.0, 2.0)) - 0.4).abs() < EPSILON
        );
    }
    /// Unoptimized reference for `propose_mounts`: identical acceptance and selection
    /// with no precomputed bounds, hole indices, or mount limits.
    fn naive_propose_mounts(config: &MechanicalConfiguration, contours: &[Contour]) -> Vec<Mount> {
        let mut proposals: Vec<Mount> = vec![];
        let radius = 3.0;
        let margin = radius + config.clearance.max(0.2);
        for contour in contours.iter().filter(|c| !c.hole) {
            let (min, max) = bounds(&contour.points);
            let columns = (((max.x - min.x) / 2.0).ceil() as usize).clamp(1, 80);
            let rows = (((max.y - min.y) / 2.0).ceil() as usize).clamp(1, 80);
            for row in 0..=rows {
                for column in 0..=columns {
                    let at = Vec2 {
                        x: min.x
                            + margin
                            + (max.x - min.x - 2.0 * margin) * column as f64 / columns as f64,
                        y: min.y
                            + margin
                            + (max.y - min.y - 2.0 * margin) * row as f64 / rows as f64,
                    };
                    if let Some(battery) = config.battery.as_ref() {
                        let hx = battery.size.x / 2.0 + margin;
                        let hy = battery.size.y / 2.0 + margin;
                        if (at.x - battery.at.x).abs() < hx && (at.y - battery.at.y).abs() < hy {
                            continue;
                        }
                    }
                    let mut blocked = false;
                    for mount in config
                        .mounts
                        .iter()
                        .chain(config.closure_mounts.iter().flatten())
                    {
                        let limit = radius
                            + mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0
                            + config.clearance;
                        if distance(mount.at, at) < limit {
                            blocked = true;
                            break;
                        }
                    }
                    if blocked {
                        continue;
                    }
                    if proposals
                        .iter()
                        .any(|m: &Mount| distance(m.at, at) < 2.0 * radius)
                    {
                        continue;
                    }
                    if !polygon_contains(&contour.points, at) {
                        continue;
                    }
                    if contours
                        .iter()
                        .filter(|c| c.hole)
                        .any(|hole| polygon_contains(&hole.points, at))
                    {
                        continue;
                    }
                    let mut clear = true;
                    'contours: for c in contours {
                        for i in 0..c.points.len() {
                            if point_segment_distance(
                                at,
                                c.points[i],
                                c.points[(i + 1) % c.points.len()],
                            ) < margin
                            {
                                clear = false;
                                break 'contours;
                            }
                        }
                    }
                    if !clear {
                        continue;
                    }
                    proposals.push(Mount {
                        id: format!("mount-proposal-{}", proposals.len() + 1),
                        at,
                        kind: MountKind::Hole,
                        hole_diameter: 3.0,
                        boss_diameter: Some(6.0),
                        height: None,
                    });
                }
            }
        }
        let mut selected: Vec<Mount> = vec![];
        while !proposals.is_empty() && selected.len() < 4 {
            let index = if selected.is_empty() {
                0
            } else {
                proposals
                    .iter()
                    .enumerate()
                    .max_by(|(_, a), (_, b)| {
                        let min_gap = |mount: &Mount| {
                            selected
                                .iter()
                                .map(|other| distance(mount.at, other.at))
                                .fold(f64::INFINITY, f64::min)
                        };
                        min_gap(a).total_cmp(&min_gap(b))
                    })
                    .map(|(index, _)| index)
                    .unwrap_or(0)
            };
            selected.push(proposals.remove(index));
        }
        selected
    }

    #[test]
    fn propose_mounts_matches_unoptimized_acceptance() {
        use crate::model::{MechanicalBattery, Vec3};
        let mut config = crate::test_support::configuration("board");
        config.clearance = 0.5;
        config.mounts = vec![Mount {
            id: "m1".into(),
            at: Vec2 { x: 8.0, y: 8.0 },
            kind: MountKind::Hole,
            hole_diameter: 3.0,
            boss_diameter: Some(6.0),
            height: None,
        }];
        config.closure_mounts = Some(vec![Mount {
            id: "c1".into(),
            at: Vec2 { x: 30.0, y: 30.0 },
            kind: MountKind::Hole,
            hole_diameter: 2.0,
            boss_diameter: None,
            height: None,
        }]);
        config.battery = Some(MechanicalBattery {
            cable_width: None,
            size: Vec3 {
                x: 10.0,
                y: 6.0,
                z: 3.0,
            },
            at: Vec2 { x: 20.0, y: 20.0 },
            cable_exit: Vec2 { x: 20.0, y: 17.0 },
        });
        let contours = vec![
            Contour {
                hole: false,
                points: square(0.0, 0.0, 40.0),
            },
            Contour {
                hole: true,
                points: square(14.0, 4.0, 6.0),
            },
            Contour {
                hole: false,
                points: square(50.0, 0.0, 20.0),
            },
        ];
        let fast = propose_mounts(&config, &contours);
        assert!(!fast.is_empty());
        assert_eq!(fast, naive_propose_mounts(&config, &contours));
    }
    #[test]
    fn sharp_rectangles_are_distinct_from_tessellated_round_openings() {
        assert!(sharp_corner(&square(0.0, 0.0, 2.0)));
        let round: Vec<_> = (0..64)
            .map(|i| {
                let t = i as f64 * std::f64::consts::TAU / 64.0;
                Vec2 {
                    x: t.cos(),
                    y: t.sin(),
                }
            })
            .collect();
        assert!(!sharp_corner(&round));
    }
}
