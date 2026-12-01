//! Local process screening; these checks are not supplier approval.
use crate::model::{
    Contour, Finding, ManufacturingProcessProfile, MechanicalAssembly, MechanicalConfiguration,
    Mount, Scope, Severity, Vec2,
};
use boardstudio_contracts::polygon_contains;

use crate::case::offset_opening;
use crate::geometry2d::{
    cross, distance, iter_bounds, point_segment_distance, ring_distance, segments_cross,
};
use crate::mechanical::dfm::{self, JLC_VERSION, LEGACY_VERSION};

const EPSILON: f64 = 1e-7;

pub(crate) fn bottom_process(
    config: &MechanicalConfiguration,
) -> Option<ManufacturingProcessProfile> {
    config
        .part_processes
        .iter()
        .flatten()
        .find(|process| process.part_id == "bottom")
        .and_then(|process| process.profile)
}

pub(crate) fn minimum_wall(config: &MechanicalConfiguration) -> f64 {
    dfm::bottom_rules(config)
        .and_then(|rules| rules.min_wall)
        .map_or(0.2, |minimum| minimum.0)
}

pub(crate) fn minimum_web(config: &MechanicalConfiguration) -> f64 {
    dfm::bottom_rules(config).map_or(0.8, |rules| rules.min_web.0)
}

pub fn propose_mounts(config: &MechanicalConfiguration, contours: &[Contour]) -> Vec<Mount> {
    crate::mechanical::propose_mounts(config, contours)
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
    for process in
        config.part_processes.iter().flatten().filter(|process| {
            crate::mechanical::rules::is_mechanical_process_target(&process.part_id)
        })
    {
        if !matches!(
            process.constraints_version.as_str(),
            LEGACY_VERSION | JLC_VERSION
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
    // Internal closures are validated against their case lands by the generator;
    // their independent positions intentionally lie outside the floating plate.
    let internal_closures = config.mount == crate::model::MechanicalMount::Gasket;
    let rigid_mounts = config.mount == crate::model::MechanicalMount::Rigid;
    let monolithic_tray = crate::mechanical::is_monolithic_tray(config);
    let plate_mounts: Vec<_> = config
        .mounts
        .iter()
        .filter(|_| rigid_mounts)
        .chain(
            config
                .closure_mounts
                .iter()
                .flatten()
                .filter(|_| !internal_closures && !monolithic_tray),
        )
        .collect();
    for mount in &plate_mounts {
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
    }
    let all_mounts: Vec<_> = config
        .mounts
        .iter()
        .filter(|_| config.mount != crate::model::MechanicalMount::Gasket)
        .chain(
            config
                .closure_mounts
                .iter()
                .flatten()
                .filter(|_| !internal_closures),
        )
        .collect();
    for (index, mount) in all_mounts.iter().enumerate() {
        let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0;
        for other in all_mounts.iter().skip(index + 1) {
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
    let bounds: Vec<_> = contours.iter().map(|c| contact_bounds(&c.points)).collect();
    for (index, a) in contours.iter().enumerate() {
        for (other, b) in contours.iter().enumerate().skip(index + 1) {
            if !a.hole && !b.hole {
                continue;
            }
            if rings_touch(&a.points, bounds[index], &b.points, bounds[other]) {
                add(
                    format!("intersection:{index}:{other}"),
                    Severity::Error,
                    format!(
                        "Contours {index} and {other} intersect; resolve overlapping openings or openings crossing the plate boundary."
                    ),
                );
            }
        }
    }
    findings
}

fn contact_bounds(points: &[Vec2]) -> Option<(Vec2, Vec2)> {
    // With coordinates bounded by 2^16, each subtraction in the endpoint
    // projection has error below 2^-34 mm. Larger and nonfinite inputs use
    // the original distance loop.
    const MAX_COORDINATE: f64 = 65_536.0;
    let mut bounded = !points.is_empty();
    let bounds = iter_bounds(points.iter().copied().inspect(|point| {
        bounded &= point.x.abs() <= MAX_COORDINATE && point.y.abs() <= MAX_COORDINATE;
    }));
    bounded.then_some(bounds)
}

fn rings_touch(
    a: &[Vec2],
    a_bounds: Option<(Vec2, Vec2)>,
    b: &[Vec2],
    b_bounds: Option<(Vec2, Vec2)>,
) -> bool {
    if let (Some((a_min, a_max)), Some((b_min, b_max))) = (a_bounds, b_bounds) {
        // The extra EPSILON covers rounding of the gap and of p - a - t * (b - a).
        // With t clamped to [0, 1], rounding of t * (b - a) cannot extend the edge.
        let separation = 2.0 * EPSILON;
        let separated = a_min.x - b_max.x > separation
            || b_min.x - a_max.x > separation
            || a_min.y - b_max.y > separation
            || b_min.y - a_max.y > separation;
        if separated {
            let crossing = if a.len() <= b.len() {
                possible_crossing(a, b, b_min, b_max)
            } else {
                possible_crossing(b, a, a_min, a_max)
            };
            if !crossing {
                return false;
            }
        }
    }
    ring_distance(a, b) <= EPSILON
}

fn possible_crossing(a: &[Vec2], b: &[Vec2], b_min: Vec2, b_max: Vec2) -> bool {
    ring_edges(a).any(|(a0, a1)| {
        // The rounded cross product is monotone along each axis. Opposite box
        // corners bound the signs it can produce, even for nearly collinear
        // edges where the stock crossing test can report contact outside the box.
        let (lo_x, hi_x) = if a1.y > a0.y {
            (b_max.x, b_min.x)
        } else {
            (b_min.x, b_max.x)
        };
        let (lo_y, hi_y) = if a1.x < a0.x {
            (b_max.y, b_min.y)
        } else {
            (b_min.y, b_max.y)
        };
        cross(a0, a1, Vec2 { x: lo_x, y: lo_y }) < 0.0
            && cross(a0, a1, Vec2 { x: hi_x, y: hi_y }) > 0.0
            && ring_edges(b).any(|(b0, b1)| segments_cross(a0, a1, b0, b1))
    })
}

fn ring_edges(points: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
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

pub(crate) fn sharp_corner(points: &[Vec2]) -> bool {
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

    #[test]
    fn plate_ring_contact_preserves_the_inclusive_distance_threshold() {
        let edge = [Vec2 { x: 0.0, y: -1.0 }, Vec2 { x: 0.0, y: 1.0 }];
        for (gap, expected) in [
            (0.0, true),
            (EPSILON.next_down(), true),
            (EPSILON, true),
            (EPSILON.next_up(), false),
            (2.0 * EPSILON, false),
            (1.0, false),
        ] {
            let point = [Vec2 { x: gap, y: 0.0 }];
            assert_eq!(
                rings_touch(&edge, contact_bounds(&edge), &point, contact_bounds(&point)),
                expected,
                "gap {gap}"
            );
        }
        assert!(!rings_touch(&edge, contact_bounds(&edge), &[], None));
    }

    #[test]
    fn plate_ring_contact_preserves_rounded_crossing_and_projection() {
        let p = |x, y| Vec2 { x, y };
        let left = [
            p(1.2711039286655674, 0.22214088399654153),
            p(0.7737668942551971, -0.17750428926849937),
        ];
        let right = [
            p(3.337092524848235, 1.8823075584206654),
            p(4.103681026361742, 2.4983151615414947),
        ];
        // Rounding gives the nearly collinear edges opposite signs in both
        // crossing tests even though their x intervals are disjoint.
        assert!(left[0].x < right[0].x && left[1].x < right[0].x);
        let prefixed_left = [p(2.9, 2.0), left[0], left[1]];
        let prefixed_right = [p(3.0, 2.0), right[0], right[1]];
        let long = [p(1e16, 0.0), p(0.0, 0.0)];
        let point = [p(-1.0, 0.0)];
        let nonfinite = [p(f64::NAN, 0.0), point[0]];
        for (a, b, expected) in [
            (left.as_slice(), right.as_slice(), true),
            // The running gap skips the same rounded crossing in this order.
            (prefixed_left.as_slice(), prefixed_right.as_slice(), false),
            // Endpoint projection rounds away the 1 mm gap at this scale.
            (long.as_slice(), point.as_slice(), true),
            (nonfinite.as_slice(), point.as_slice(), true),
        ] {
            assert_eq!(ring_distance(a, b) <= EPSILON, expected);
            assert_eq!(
                rings_touch(a, contact_bounds(a), b, contact_bounds(b)),
                expected
            );
        }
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
