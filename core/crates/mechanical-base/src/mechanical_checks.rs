//! Local process screening; these checks are not supplier approval.
use crate::model::{
    BodyRole, Contour, Finding, MechanicalAssembly, MechanicalConfiguration, Mount, Scope,
    Severity, Vec2,
};
use boardstudio_contracts::polygon_contains;

use crate::case::offset_opening;
use crate::geometry2d::{
    cross, distance, iter_bounds, point_segment_distance, regular_polygon, ring_distance,
    ring_edge_segments, segments_cross,
};
use crate::mechanical::dfm::JLC_VERSION;
use crate::mechanical::shell_builder::ShellBuilder;

const EPSILON: f64 = 1e-7;

pub fn propose_mounts(config: &MechanicalConfiguration, contours: &[Contour]) -> Vec<Mount> {
    crate::mechanical::placement::propose_mounts(config, contours)
}

pub fn apply_allowance(config: &MechanicalConfiguration, assembly: &mut MechanicalAssembly) {
    apply_allowance_to(
        config,
        &mut assembly.plate_contours,
        &mut assembly.nominal_plate_contours,
        &mut assembly.case.bodies,
        &mut assembly.diagnostics,
        &mut assembly.generation_blocked,
    );
}

pub fn apply_allowance_to(
    config: &MechanicalConfiguration,
    plate_contours: &mut Vec<Contour>,
    nominal_plate_contours: &mut Vec<Contour>,
    bodies: &mut [crate::model::CaseIR],
    diagnostics: &mut Vec<Finding>,
    generation_blocked: &mut bool,
) {
    *nominal_plate_contours = plate_contours.clone();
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
        diagnostics.push(failure("Opening allowance must be finite and within ±1 mm. Confirm fit against the profile's functional engagement dimensions.".into()));
        *generation_blocked = true;
        return;
    }
    let mut adjusted = vec![];
    for contour in nominal_plate_contours.iter() {
        if !contour.hole {
            adjusted.push(contour.clone());
            continue;
        }
        match offset_opening(&contour.points, allowance) {
            Some(points) => adjusted.push(Contour { hole: true, points }),
            None => {
                diagnostics.push(failure("Opening allowance collapses or splits a functional opening. Reduce the allowance or choose a compatible profile.".into()));
                *generation_blocked = true;
                return;
            }
        }
    }
    *plate_contours = adjusted.clone();
    for plate in bodies
        .iter_mut()
        .filter(|entry| entry.body.role == BodyRole::Plate)
    {
        // The plate keeps exact-shell ops alongside its contours: rebuild a
        // flat plate's extrusions from the adjusted outline, and rewrite a
        // lid-like integrated plate's stock-extrude holes in place, so CAD
        // matches the allowance without losing walls, roof or bosses.
        let result = if plate.body.is_flat_plate() {
            ShellBuilder::rebuild_flat_extrudes(plate, adjusted.clone())
        } else if plate.body.is_lid_shell() {
            ShellBuilder::rewrite_extrude_holes(plate, &adjusted)
        } else {
            continue;
        };
        if let Err(error) = result {
            diagnostics.push(failure(format!(
                "Opening allowance produced plate contours that cannot lower to exact-shell ops ({error}). Reduce the allowance or choose a compatible profile."
            )));
            *generation_blocked = true;
            return;
        }
    }
    diagnostics.push(Finding { id: "mechanical:fit-review".into(), severity: Severity::Warning, scope: Scope::Case, message: format!("An explicit {allowance:+.3} mm radial opening allowance changes nominal functional fit. Verify engagement with a sample; foam retains its nominal exclusions."), target_ids: vec!["plate".into()] });
}

pub fn check(config: &MechanicalConfiguration, contours: &[Contour]) -> Vec<Finding> {
    let mut findings = vec![];
    fn push_finding(
        findings: &mut Vec<Finding>,
        id: String,
        severity: Severity,
        message: String,
        target_ids: Vec<String>,
    ) {
        findings.push(Finding {
            id: format!("mechanical:process:{id}"),
            severity,
            scope: Scope::Case,
            message,
            target_ids,
        });
    }
    for process in
        config.part_processes.iter().flatten().filter(|process| {
            crate::mechanical::rules::is_mechanical_process_target(&process.part_id)
        })
    {
        if process.constraints_version != JLC_VERSION {
            push_finding(
                &mut findings,
                format!("version:{}", process.part_id),
                Severity::Error,
                format!(
                    "Part {} uses unsupported constraints version {}; select a supported process profile before export.",
                    process.part_id, process.constraints_version
                ),
                vec!["plate".into()],
            );
        }
        // An unset thickness is not positive stock (NaN fails every check below).
        let thickness = process.thickness.unwrap_or(f64::NAN);
        let disabled_foam = matches!(process.part_id.as_str(), "plate-foam" | "bottom-foam")
            && thickness == 0.0
            && expected_layer_thickness(config, &process.part_id) == Some(0.0);
        if process.material.trim().is_empty()
            || !thickness.is_finite()
            || (thickness <= 0.0 && !disabled_foam)
        {
            push_finding(
                &mut findings,
                format!("stock:{}", process.part_id),
                Severity::Error,
                format!(
                    "Part {} requires a material and positive stock thickness.",
                    process.part_id
                ),
                vec!["plate".into()],
            );
        }
        let expected_thickness = expected_layer_thickness(config, &process.part_id);
        if expected_thickness.is_some_and(|expected| (thickness - expected).abs() > EPSILON) {
            push_finding(
                &mut findings,
                format!("stack-process:{}", process.part_id),
                Severity::Error,
                format!(
                    "Part {} stock thickness disagrees with the resolved stack. Change its stack thickness and regenerate before export.",
                    process.part_id
                ),
                vec!["plate".into()],
            );
        }
        if process.part_id == "plate"
            && ((thickness - config.plate_thickness).abs() > EPSILON
                || process.method != config.method)
        {
            push_finding(
                &mut findings,
                "plate-process".into(),
                Severity::Error,
                "The plate process record must match the assembly plate method and thickness; change the shared plate settings to regenerate its geometry.".into(),
                vec!["plate".into()],
            );
        }
    }
    // Internal gasket closures and monolithic-tray/two-piece/sandwich outer-shell
    // closures do not fasten through the switch plate and are validated against their
    // own shell/housing lands by each compiler. Only legacy rigid enclosures run closure
    // screws through `plate_contours`.
    let outboard_closures = !matches!(
        config.architecture,
        crate::model::EnclosureArchitecture::Rigid { .. }
    );
    let is_gasket = config.architecture.is_gasket();
    let rigid_mounts = !is_gasket && !config.architecture.is_tray();
    let is_mount_id = |mounts: &[Mount], id: &str| mounts.iter().any(|m| m.id == id);
    let closure_vec: Vec<&Mount> = config
        .active_closure_mounts()
        .map(|closure| &closure.mount)
        .collect();
    let plate_mounts: Vec<_> = config
        .mounts
        .iter()
        .filter(|_| rigid_mounts)
        .chain(closure_vec.iter().copied().filter(|_| !outboard_closures))
        .collect();
    for mount in &plate_mounts {
        let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0;
        let required = radius + config.clearance;
        let in_outer = contours
            .iter()
            .filter(|c| !c.hole)
            .any(|c| polygon_contains(&c.points, mount.at));
        let in_hole = contours
            .iter()
            .filter(|c| c.hole)
            .any(|c| polygon_contains(&c.points, mount.at));
        let min_edge = contours
            .iter()
            .flat_map(|c| {
                (0..c.points.len()).map(|i| {
                    point_segment_distance(
                        mount.at,
                        c.points[i],
                        c.points[(i + 1) % c.points.len()],
                    )
                })
            })
            .fold(f64::INFINITY, f64::min);
        let material = in_outer && !in_hole;
        let edge_clear = min_edge + EPSILON >= required;
        if !material || !edge_clear {
            let collection_hint = if is_mount_id(&config.mounts, &mount.id) {
                "Suspension mounts"
            } else {
                "Closure screws"
            };
            let detail = if in_hole {
                format!(
                    "Mount {} at ({:.1}, {:.1} mm) sits inside a plate cutout/opening (needs {:.2} mm radius incl. clearance). Move or remove it in {collection_hint}.",
                    mount.id, mount.at.x, mount.at.y, required
                )
            } else if !in_outer {
                format!(
                    "Mount {} at ({:.1}, {:.1} mm) lies outside the plate outline (needs {:.2} mm radius incl. clearance). Move it inward or remove stale entries in {collection_hint}.",
                    mount.id, mount.at.x, mount.at.y, required
                )
            } else {
                format!(
                    "Mount {} at ({:.1}, {:.1} mm) leaves {:.2} mm to the nearest plate edge/cutout (needs {:.2} mm = {:.2} mm radius + {:.2} mm clearance; {:.2} mm short). Move or remove it in {collection_hint}.",
                    mount.id,
                    mount.at.x,
                    mount.at.y,
                    min_edge,
                    required,
                    radius,
                    config.clearance,
                    (required - min_edge).max(0.0)
                )
            };
            push_finding(
                &mut findings,
                format!("mount-material:{}", mount.id),
                Severity::Error,
                detail,
                vec![mount.id.clone(), "plate".into()],
            );
        }
    }
    let all_mounts: Vec<_> = config
        .mounts
        .iter()
        .filter(|_| !is_gasket)
        .chain(closure_vec.into_iter().filter(|_| !is_gasket))
        .collect();
    for (index, mount) in all_mounts.iter().enumerate() {
        let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0;
        for other in all_mounts.iter().skip(index + 1) {
            let other_radius = other.boss_diameter.unwrap_or(other.hole_diameter) / 2.0;
            let actual = distance(mount.at, other.at);
            let required = radius + other_radius + config.clearance;
            if actual < required {
                let first_suspension = is_mount_id(&config.mounts, &mount.id);
                let second_suspension = is_mount_id(&config.mounts, &other.id);
                let guidance = if first_suspension == second_suspension {
                    if first_suspension {
                        "Move or remove one of the conflicting suspension mounts in Suspension mounts."
                    } else {
                        "Remove the duplicate/conflicting screw in Closure screws."
                    }
                } else {
                    "Keep closure screws separate from suspension hardware."
                };
                push_finding(
                    &mut findings,
                    format!("mount-overlap:{}:{}", mount.id, other.id),
                    Severity::Error,
                    format!(
                        "Mounts {} ({:.1}, {:.1} mm) and {} ({:.1}, {:.1} mm) overlap by {:.2} mm (center distance {:.2} mm < {:.2} mm required). {guidance}",
                        mount.id,
                        mount.at.x,
                        mount.at.y,
                        other.id,
                        other.at.x,
                        other.at.y,
                        (required - actual).max(0.0),
                        actual,
                        required,
                    ),
                    vec![mount.id.clone(), other.id.clone()],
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
            push_finding(
                &mut findings,
                format!("outside:{index}"),
                Severity::Error,
                format!(
                    "Opening {index} lies outside the plate material. Move the component or enlarge the nominal plate outline."
                ),
                vec!["plate".into()],
            );
        }
    }
    let bounds: Vec<_> = contours.iter().map(|c| contact_bounds(&c.points)).collect();
    for (index, a) in contours.iter().enumerate() {
        for (other, b) in contours.iter().enumerate().skip(index + 1) {
            if !a.hole && !b.hole {
                continue;
            }
            if rings_touch(
                &a.points,
                bounds[index].as_ref(),
                &b.points,
                bounds[other].as_ref(),
            ) {
                push_finding(
                    &mut findings,
                    format!("intersection:{index}:{other}"),
                    Severity::Error,
                    format!(
                        "Contours {index} and {other} intersect; resolve overlapping openings or openings crossing the plate boundary."
                    ),
                    vec!["plate".into()],
                );
            }
        }
    }
    findings
}

struct ContactBounds {
    min: Vec2,
    max: Vec2,
    axis_aligned: bool,
}

fn contact_bounds(points: &[Vec2]) -> Option<ContactBounds> {
    // With coordinates bounded by 2^16, each subtraction in the endpoint
    // projection has error below 2^-34 mm. Larger and nonfinite inputs use
    // the original distance loop.
    const MAX_COORDINATE: f64 = 65_536.0;
    let mut bounded = !points.is_empty();
    let (min, max) = iter_bounds(points.iter().copied().inspect(|point| {
        bounded &= point.x.abs() <= MAX_COORDINATE && point.y.abs() <= MAX_COORDINATE;
    }));
    bounded.then(|| ContactBounds {
        min,
        max,
        axis_aligned: ring_edge_segments(points).all(|(a, b)| a.x == b.x || a.y == b.y),
    })
}

fn rings_touch(
    a: &[Vec2],
    a_bounds: Option<&ContactBounds>,
    b: &[Vec2],
    b_bounds: Option<&ContactBounds>,
) -> bool {
    if let (Some(a_bounds), Some(b_bounds)) = (a_bounds, b_bounds) {
        let (a_min, a_max) = (a_bounds.min, a_bounds.max);
        let (b_min, b_max) = (b_bounds.min, b_bounds.max);
        // The extra EPSILON covers rounding of the gap and of p - a - t * (b - a).
        // With t clamped to [0, 1], rounding of t * (b - a) cannot extend the edge.
        let separation = 2.0 * EPSILON;
        let separated = a_min.x - b_max.x > separation
            || b_min.x - a_max.x > separation
            || a_min.y - b_max.y > separation
            || b_min.y - a_max.y > separation;
        if separated {
            // Axis-aligned edges use a single product for each cross sign.
            // Both straddle tests can pass only if the intervals overlap.
            if a_bounds.axis_aligned && b_bounds.axis_aligned {
                return false;
            }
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
    ring_edge_segments(a).any(|(a0, a1)| {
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
            && ring_edge_segments(b).any(|(b0, b1)| segments_cross(a0, a1, b0, b1))
    })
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

pub fn mount_finding_markers(
    config: &MechanicalConfiguration,
    findings: &[Finding],
) -> Vec<crate::model::FindingMarker> {
    let mut markers = Vec::new();
    for finding in findings {
        let relevant = finding.id.starts_with("mechanical:process:mount-")
            || matches!(
                finding.id.as_str(),
                "mechanical:closure-land" | "mechanical:plate-mount-land"
            );
        if !relevant {
            continue;
        }
        let contours: Vec<Contour> = config
            .mounts
            .iter()
            .chain(config.active_closure_mounts().map(|closure| &closure.mount))
            .filter(|mount| finding.target_ids.iter().any(|id| id == &mount.id))
            .map(|mount| {
                let radius = (mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0
                    + config.clearance)
                    .max(1.5);
                Contour {
                    hole: false,
                    points: regular_polygon(mount.at, radius, radius, 24, true),
                }
            })
            .collect();
        if !contours.is_empty() {
            markers.push(crate::model::FindingMarker {
                finding_id: finding.id.clone(),
                board_id: config.board_id.clone(),
                contours,
            });
        }
    }
    markers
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
                && crate::case::readers::body_mount_drills(&part.body)
                    .iter()
                    .any(|drill| drill.id == specification.feature_id)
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
    use crate::mechanical::dfm::sharp_corner;
    use crate::model::{BodyOp, CaseIR, ExactRing};
    use crate::test_support::{config, rect_points, rectangle};

    fn square(x: f64, y: f64, size: f64) -> Vec<Vec2> {
        rect_points(x, y, x + size, y + size)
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
                rings_touch(
                    &edge,
                    contact_bounds(&edge).as_ref(),
                    &point,
                    contact_bounds(&point).as_ref()
                ),
                expected,
                "gap {gap}"
            );
        }
        assert!(!rings_touch(
            &edge,
            contact_bounds(&edge).as_ref(),
            &[],
            None
        ));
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
                rings_touch(a, contact_bounds(a).as_ref(), b, contact_bounds(b).as_ref()),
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

    #[test]
    fn outboard_two_piece_closures_skip_plate_checks_and_rigid_checks_emit_markers() {
        let plate = [Contour {
            hole: false,
            points: square(0.0, 0.0, 50.0),
        }];
        let mut top_mount = crate::test_support::rigid_configuration("board");
        top_mount.architecture = crate::model::EnclosureArchitecture::TopMount {
            two_piece: crate::model::TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 4.0,
                bezel_overhang: 0.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
                overlap: None,
            },
        };
        top_mount.closure_mounts = Some(vec![crate::model::ClosureMount::new(
            crate::model::ClosureMountKind::Screw,
            Mount {
                id: "outboard-1".into(),
                at: Vec2 { x: 60.0, y: 25.0 },
                kind: crate::model::MountKind::Boss,
                hole_diameter: 2.2,
                boss_diameter: Some(4.8),
                height: Some(8.0),
            },
        )]);
        let top_findings = check(&top_mount, &plate);
        assert!(
            !top_findings
                .iter()
                .any(|f| f.id.starts_with("mechanical:process:mount-material:")),
            "outboard TopMount closures must not be checked against plate contours: {top_findings:?}"
        );

        let mut rigid = crate::test_support::rigid_configuration("board");
        rigid.mounts = vec![
            Mount {
                id: "edge".into(),
                at: Vec2 { x: -2.0, y: 25.0 },
                kind: crate::model::MountKind::Boss,
                hole_diameter: 2.2,
                boss_diameter: Some(5.0),
                height: Some(5.0),
            },
            Mount {
                id: "dup-a".into(),
                at: Vec2 { x: 20.0, y: 20.0 },
                kind: crate::model::MountKind::Boss,
                hole_diameter: 2.2,
                boss_diameter: Some(5.0),
                height: Some(5.0),
            },
        ];
        rigid.closure_mounts = Some(vec![crate::model::ClosureMount::new(
            crate::model::ClosureMountKind::Screw,
            Mount {
                id: "dup-b".into(),
                at: Vec2 { x: 20.5, y: 20.0 },
                kind: crate::model::MountKind::Boss,
                hole_diameter: 2.2,
                boss_diameter: Some(5.0),
                height: Some(5.0),
            },
        )]);
        let findings = check(&rigid, &plate);
        let material_finding = findings
            .iter()
            .find(|f| f.id == "mechanical:process:mount-material:edge")
            .expect("out-of-plate finding");
        assert!(material_finding.target_ids.contains(&"edge".to_owned()));
        assert!(material_finding.message.contains("-2.0, 25.0 mm"));
        let overlap_finding = findings
            .iter()
            .find(|f| f.id == "mechanical:process:mount-overlap:dup-a:dup-b")
            .expect("overlap finding");
        assert!(overlap_finding.target_ids.contains(&"dup-a".to_owned()));
        assert!(overlap_finding.target_ids.contains(&"dup-b".to_owned()));
        let markers = mount_finding_markers(&rigid, &findings);
        assert_eq!(markers.len(), 2, "{markers:?}");
    }

    #[test]
    fn hardware_targets_accept_lowered_mount_drills() {
        use crate::mechanical::plate_case_ir;
        use crate::model::{CaseAssemblyIR, MechanicalHardwareSpecification};

        let mut bottom = plate_case_ir(0, "bottom", "bottom", "board", None, 0.0, vec![]);
        bottom.body.ops.push(BodyOp::SubtractCylinder {
            id: "hole:closure-1".into(),
            at: crate::model::Vec2 { x: 1.0, y: 1.0 },
            radius: 1.1,
            z_min: -6.0,
            z_max: 2.0,
            semantic: None,
        });
        let assembly = CaseAssemblyIR {
            revision: 0,
            bodies: vec![bottom],
        };
        let spec = |feature_id: &str| MechanicalHardwareSpecification {
            id: format!("hw-{feature_id}"),
            part_id: "bottom".into(),
            feature_id: feature_id.into(),
            designation: "M2".into(),
            thread: "M2".into(),
            length: 6.0,
            quantity: 1,
            notes: None,
            tolerance: None,
        };
        let mut cfg = config();
        cfg.hardware = Some(vec![spec("closure-1"), spec("ghost")]);
        let findings = check_specifications(&cfg, &assembly);
        assert!(
            findings
                .iter()
                .all(|f| f.id != "mechanical:hardware:hw-closure-1"),
            "lowered hole: drill satisfies the target: {findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|f| f.id == "mechanical:hardware:hw-ghost"),
            "missing feature still errors: {findings:?}"
        );
    }

    fn plate_with_opening() -> Vec<Contour> {
        vec![
            rectangle(0.0, 0.0, 60.0, 40.0),
            Contour {
                points: square(20.0, 20.0, 10.0),
                hole: true,
            },
        ]
    }

    fn adjusted_plate(plate: CaseIR, allowance: f64) -> MechanicalAssembly {
        let mut assembly = crate::mechanical::profiles::empty_assembly(0, &plate.contours);
        assembly.case.bodies.push(plate);
        let mut cfg = config();
        cfg.opening_allowance = Some(allowance);
        apply_allowance(&cfg, &mut assembly);
        assembly
    }

    #[test]
    fn opening_allowance_rebuilds_plate_extrusions() {
        let plate = ShellBuilder::flat_plate(
            0,
            "plate",
            "plate",
            "board",
            BodyRole::Plate,
            3.5,
            1.5,
            plate_with_opening(),
        )
        .expect("plate shell builds")
        .build();
        let assembly = adjusted_plate(plate, 0.2);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        // The adjusted hole grows by the allowance in both the plate contours
        // and the rebuilt extrusion ops.
        let grown = assembly
            .plate_contours
            .iter()
            .find(|contour| contour.hole)
            .expect("adjusted hole contour");
        let (lo, hi) = crate::geometry2d::iter_bounds(grown.points.iter().copied());
        let width = hi.x - lo.x;
        assert!(width > 10.0, "hole grows: {grown:?}");
        let body = &assembly.case.bodies[0].body;
        let extrusion = body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::Extrude { holes, .. } => Some(holes),
                _ => None,
            })
            .expect("rebuilt plate extrusion");
        assert_eq!(extrusion.len(), 1);
        assert_eq!(assembly.case.bodies[0].contours, assembly.plate_contours);
    }

    #[test]
    fn opening_allowance_preserves_integrated_lid_plate_shell_ops() {
        let contours = plate_with_opening();
        let mut builder = ShellBuilder::multi_band_shell(
            0,
            "plate",
            "plate",
            "board",
            BodyRole::Plate,
            -4.6,
            1.5,
            contours.clone(),
        );
        builder
            .extrude_band("shell-stock", &contours, -4.6, 5.0)
            .expect("shell stock extrudes");
        builder.subtract_prism(
            "cavity:0:0",
            ExactRing::from_polygon(&rectangle(8.0, 8.0, 52.0, 32.0).points),
            -4.6,
            3.5,
            None,
        );
        let plate = builder.build();
        let assembly = adjusted_plate(plate, 0.25);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let body = &assembly.case.bodies[0].body;
        assert!(body.ops.iter().any(|op| matches!(
            op,
            BodyOp::Extrude { id, z_min, z_max, .. }
                if id == "shell-stock:0" && (*z_min - -4.6).abs() < 1e-9 && (*z_max - 5.0).abs() < 1e-9
        )));
        assert!(body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractPrism { id, z_min, z_max, .. }
                if id == "cavity:0:0" && (*z_min - -4.6).abs() < 1e-9 && (*z_max - 3.5).abs() < 1e-9
        )));
        // The allowance must reach the lid plate's stock-extrude holes and
        // its contours, not just the assembly plate contours.
        let stock_holes = body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::Extrude { id, holes, .. } if id == "shell-stock:0" => Some(holes),
                _ => None,
            })
            .expect("shell stock extrude");
        assert_eq!(stock_holes.len(), 1);
        assert_ne!(
            stock_holes[0],
            ExactRing::from_polygon(&[
                Vec2 { x: 20.0, y: 20.0 },
                Vec2 { x: 30.0, y: 20.0 },
                Vec2 { x: 30.0, y: 30.0 },
                Vec2 { x: 20.0, y: 30.0 },
            ]),
            "allowance must grow the stock-extrude hole"
        );
        assert_eq!(assembly.case.bodies[0].contours, assembly.plate_contours);
    }

    #[test]
    fn process_checks_reject_retired_version_and_allow_cut_sheet_current_version() {
        use crate::model::{MechanicalPartProcess, PlateMethod};

        let mut cfg = config();
        cfg.part_processes = Some(vec![
            MechanicalPartProcess {
                part_id: "plate".into(),
                method: PlateMethod::Printed,
                material: "PLA".into(),
                thickness: Some(1.5),
                profile: None,
                constraints_version: "2026-09-24".into(),
            },
            MechanicalPartProcess {
                part_id: "plate-foam".into(),
                method: PlateMethod::CutSheet,
                material: "PORON".into(),
                thickness: Some(1.0),
                profile: None,
                constraints_version: JLC_VERSION.into(),
            },
        ]);
        let findings = check(&cfg, &[rectangle(0.0, 0.0, 50.0, 50.0)]);
        assert!(
            findings.iter().any(|finding| {
                finding.id == "mechanical:process:version:plate"
                    && finding.severity == Severity::Error
            }),
            "retired version must produce an error finding: {findings:?}"
        );
        assert!(
            !findings.iter().any(|finding| {
                finding.id.starts_with("mechanical:process:") && finding.id.ends_with(":plate-foam")
            }),
            "cut sheet with current JLC version and no profile must not error: {findings:?}"
        );
    }
}
