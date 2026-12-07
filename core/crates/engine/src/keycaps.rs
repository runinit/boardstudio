//! Independently designed keycap presets and conservative swept-envelope checks.
//! No KeyV2 source, dimensions, or generated geometry is used here.
use crate::geometry2d::{polygon_distance, ring_distance as edge_distance, segments_cross};
use crate::model::*;
use boardstudio_contracts::polygon_contains;
use boardstudio_core_kernel::case::readers::BodyDetails;
mod edits;
mod spec;
use edits::color_valid;
pub(crate) use edits::{apply_edit, apply_key_edit};

fn finding(id: String, message: String, targets: Vec<String>, severity: Severity) -> Finding {
    Finding {
        id,
        message,
        target_ids: targets,
        severity,
        scope: Scope::Case,
    }
}
pub(crate) fn binding_legend(binding: &str) -> String {
    let Some(code) = binding.strip_prefix("&kp ") else {
        return String::new();
    };
    match code {
        "SPACE" => "Space".into(),
        "ENTER" => "Enter".into(),
        "ESC" => "Esc".into(),
        "BSPC" => "Backspace".into(),
        "TAB" => "Tab".into(),
        "LSHFT" => "Shift".into(),
        "LCTRL" => "Ctrl".into(),
        "LALT" => "Alt".into(),
        "LGUI" => "Super".into(),
        "MINUS" => "-".into(),
        "EQUAL" => "=".into(),
        "LBKT" => "[".into(),
        "RBKT" => "]".into(),
        "BSLH" => "\\".into(),
        "SEMI" => ";".into(),
        "SQT" => "'".into(),
        "COMMA" => ",".into(),
        "DOT" => ".".into(),
        "FSLH" => "/".into(),
        "GRAVE" => "`".into(),
        "UP" => "↑".into(),
        "DOWN" => "↓".into(),
        "LEFT" => "←".into(),
        "RIGHT" => "→".into(),
        value
            if value.len() == 2
                && value.starts_with('N')
                && value.as_bytes()[1].is_ascii_digit() =>
        {
            value[1..].into()
        }
        value => value.into(),
    }
}

pub(crate) struct KeycapProjection {
    pub resolution: KeycapResolution,
    footprints: Vec<[Vec2; 4]>,
}

const CLEARANCE_TOLERANCE: f64 = 1e-7;

struct ClearanceBounds {
    min: Vec2,
    max: Vec2,
}

impl ClearanceBounds {
    fn from_footprint([min, right, max, left]: &[Vec2; 4]) -> Option<Self> {
        // Axis-aligned edges avoid cancellation in the legacy crossing test.
        // Within this coordinate range, roundoff in the axis separation and
        // point-to-segment projection stays well below CLEARANCE_TOLERANCE.
        const LIMIT: f64 = 1_048_576.0;
        (min.x >= -LIMIT
            && min.y >= -LIMIT
            && max.x <= LIMIT
            && max.y <= LIMIT
            && min.x < max.x
            && min.y < max.y
            && right.x == max.x
            && right.y == min.y
            && left.x == min.x
            && left.y == max.y)
            .then_some(Self {
                min: *min,
                max: *max,
            })
    }

    fn separated_from(&self, other: &Self, distance: f64) -> bool {
        other.min.x - self.max.x > distance
            || self.min.x - other.max.x > distance
            || other.min.y - self.max.y > distance
            || self.min.y - other.max.y > distance
    }
}

pub(crate) fn resolve(
    doc: &ProjectDoc,
    board_id: &str,
    cases: Option<&PreparedCaseAssemblyIR>,
) -> KeycapResolution {
    project(doc, board_id, cases).resolution
}

pub(crate) fn project(
    doc: &ProjectDoc,
    board_id: &str,
    cases: Option<&PreparedCaseAssemblyIR>,
) -> KeycapProjection {
    let mut projection = KeycapProjection {
        resolution: KeycapResolution {
            revision: doc.revision,
            specs: vec![],
            findings: vec![],
        },
        footprints: vec![],
    };
    let result = &mut projection.resolution;
    let Some(config) = &doc.keycaps else {
        return projection;
    };
    let Some(board) = doc.boards.iter().find(|b| b.id == board_id) else {
        return projection;
    };
    let defaults = config.boards.get(board_id).cloned().unwrap_or_default();
    if !color_valid(&defaults.color)
        || !color_valid(&defaults.legend_color)
        || !defaults.clearance.is_finite()
        || !(0.0..=5.0).contains(&defaults.clearance)
    {
        result.findings.push(finding(
            format!("keycaps/{board_id}/settings"),
            "Keycap colors must be #RRGGBB and clearance must be 0–5 mm".into(),
            vec![board_id.into()],
            Severity::Error,
        ));
        return projection;
    }
    let ctx = spec::SpecContext {
        doc,
        board,
        config,
        defaults: &defaults,
        bindings: doc
            .hardware
            .as_ref()
            .and_then(|h| h.board(board_id))
            .map(|b| &b.key_bindings),
    };
    for part in doc.parts.iter().filter(|p| board.part_ids.contains(&p.id)) {
        match spec::resolve_key_spec(&ctx, part) {
            Ok(Some(spec)) => result.specs.push(spec),
            Ok(None) => {}
            Err(finding) => result.findings.push(finding),
        }
    }
    if cases.is_some_and(|cases| cases.revision != doc.revision) {
        result.findings.push(finding(
            format!("keycaps/{board_id}/case-pending"),
            "Update the Case preview to check keycaps against the current case revision".into(),
            vec![board_id.into()],
            Severity::Warning,
        ));
    }
    projection.footprints = result.specs.iter().map(envelope).collect();
    let bounds: Vec<_> = projection
        .footprints
        .iter()
        .map(ClearanceBounds::from_footprint)
        .collect();
    let case_details = cases
        .filter(|cases| cases.revision == doc.revision && !result.specs.is_empty())
        .map(|cases| {
            cases
                .bodies
                .iter()
                .map(|case| (&case.body, BodyDetails::new(case)))
                .collect::<Vec<_>>()
        });
    for (i, (a, footprint)) in result.specs.iter().zip(&projection.footprints).enumerate() {
        check_pair_clearance(
            &result.specs,
            &projection.footprints,
            &bounds,
            i,
            defaults.clearance,
            &mut result.findings,
        );
        if let Some(cases) = &case_details {
            check_case_clearance(
                a,
                footprint,
                cases,
                defaults.clearance,
                &mut result.findings,
            );
        }
    }
    projection
}

/// Same-side pairs after `i` whose envelopes are closer than `clearance`.
fn check_pair_clearance(
    specs: &[KeycapSpec],
    footprints: &[[Vec2; 4]],
    bounds: &[Option<ClearanceBounds>],
    i: usize,
    clearance: f64,
    findings: &mut Vec<Finding>,
) {
    let (a, footprint, footprint_bounds) = (&specs[i], &footprints[i], bounds[i].as_ref());
    let broad_phase_distance = clearance + CLEARANCE_TOLERANCE;
    for ((b, other), other_bounds) in specs[i + 1..]
        .iter()
        .zip(&footprints[i + 1..])
        .zip(&bounds[i + 1..])
    {
        if a.side != b.side
            || footprint_bounds
                .zip(other_bounds.as_ref())
                .is_some_and(|(a, b)| a.separated_from(b, broad_phase_distance))
        {
            continue;
        }
        let gap = rectangle_gap(footprint, other);
        if gap + CLEARANCE_TOLERANCE < clearance {
            findings.push(finding(
                format!("keycaps/{}/{}", a.id, b.id),
                format!(
                    "{} and {}: keycap clearance {:.2} mm (required {:.2} mm)",
                    a.reference, b.reference, gap, clearance
                ),
                vec![a.id.clone(), b.id.clone()],
                Severity::Warning,
            ));
        }
    }
}

/// Swept-envelope contacts with case features, then each body's shell.
fn check_case_clearance(
    a: &KeycapSpec,
    footprint: &[Vec2; 4],
    cases: &[(&CaseBody, BodyDetails<'_>)],
    clearance: f64,
    findings: &mut Vec<Finding>,
) {
    let top = a.height + a.top_size.y * 0.5 * a.tilt.to_radians().tan().abs();
    let (min_z, max_z) = if a.side == Side::Front {
        (a.z - a.travel, a.z + top)
    } else {
        (a.z - top, a.z + a.travel)
    };
    for (body, details) in cases {
        for feature in &details.features {
            let (id, points, z, height) = feature_footprint(feature.feature.as_ref());
            if z + height >= min_z
                && z <= max_z
                && polygon_distance(&points, footprint) < clearance.max(1e-6)
            {
                findings.push(finding(
                    format!("keycaps/{}/feature/{id}", a.id),
                    format!(
                        "{}: swept keycap envelope may contact {} / {}",
                        a.reference, body.name, id
                    ),
                    vec![a.id.clone(), body.id.clone()],
                    Severity::Warning,
                ));
            }
        }
        if case_shell_collision(body, details, footprint, min_z, max_z, clearance) {
            findings.push(finding(
                format!("keycaps/{}/case/{}", a.id, body.id),
                format!(
                    "{}: swept keycap envelope may contact {} during {:.1} mm travel",
                    a.reference, body.name, a.travel
                ),
                vec![a.id.clone(), body.id.clone()],
                Severity::Warning,
            ));
        }
    }
}

/// `(id, plan boundary, z, height)` of a case feature's solid.
fn feature_footprint(feature: &CaseFeature) -> (&String, Vec<Vec2>, f64, f64) {
    match feature {
        CaseFeature::SupportPrism {
            id,
            points,
            z,
            height,
        } => (id, points.clone(), *z, *height),
        CaseFeature::PrismPocket {
            id,
            ring,
            z,
            height,
        } => (
            id,
            boardstudio_core_kernel::geometry::tessellate_exact_ring(ring, 0.05),
            *z,
            *height,
        ),
        CaseFeature::RoundSeat {
            id,
            at,
            z,
            height,
            diameter,
        } => (id, round_boundary(*at, *diameter), *z, *height),
        CaseFeature::ConicalSeat {
            id,
            at,
            z,
            height,
            diameter,
            end_diameter,
        } => (
            id,
            round_boundary(*at, diameter.max(*end_diameter)),
            *z,
            *height,
        ),
    }
}
fn case_shell_collision(
    body: &CaseBody,
    details: &BodyDetails<'_>,
    footprint: &[Vec2],
    min_z: f64,
    max_z: f64,
    clearance: f64,
) -> bool {
    let stock = details.stock;
    if stock.high < min_z || stock.low > max_z {
        return false;
    }
    details.regions.iter().any(|region| {
        let in_cavity = body.kind == CaseKind::Tray
            && region.cavities.iter().any(|cavity| {
                cavity.span.low < min_z
                    && cavity.span.high >= stock.high.min(max_z)
                    && polygon_contains_envelope(&cavity.points, footprint, clearance)
            });
        let in_hole = region
            .holes
            .iter()
            .any(|hole| polygon_contains_envelope(hole, footprint, clearance));
        !in_cavity && !in_hole && polygon_distance(&region.outer, footprint) < clearance.max(1e-6)
    })
}

fn envelope(s: &KeycapSpec) -> [Vec2; 4] {
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| {
        crate::geometry::part_to_world(
            Vec2 {
                x: x * s.size.x / 2.0,
                y: y * s.size.y / 2.0,
            },
            &s.pose,
            Side::Front,
        )
    })
}
fn rectangle_gap(a: &[Vec2], b: &[Vec2]) -> f64 {
    // A negative overlap is useful even when the requested clearance is zero.
    let gap = polygon_distance(a, b);
    if gap <= 1e-8 {
        let mut overlap = f64::INFINITY;
        for poly in [a, b] {
            for (p, q) in poly
                .iter()
                .zip(poly.iter().cycle().skip(1))
                .take(poly.len())
            {
                let dx = q.y - p.y;
                let dy = p.x - q.x;
                let length = dx.hypot(dy);
                let project = |r: &[Vec2]| {
                    r.iter()
                        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                            let v = (p.x * dx + p.y * dy) / length;
                            (lo.min(v), hi.max(v))
                        })
                };
                let (a0, a1) = project(a);
                let (b0, b1) = project(b);
                overlap = overlap.min(a1.min(b1) - a0.max(b0));
            }
        }
        -overlap.max(0.0)
    } else {
        gap
    }
}
fn polygon_contains_envelope(poly: &[Vec2], shape: &[Vec2], clearance: f64) -> bool {
    shape.iter().all(|p| polygon_contains(poly, *p))
        && !shape
            .iter()
            .zip(shape.iter().cycle().skip(1))
            .take(shape.len())
            .any(|(&a, &b)| {
                poly.iter()
                    .zip(poly.iter().cycle().skip(1))
                    .take(poly.len())
                    .any(|(&c, &d)| segments_cross(a, b, c, d))
            })
        && edge_distance(poly, shape) + 1e-7 >= clearance
}

fn round_boundary(at: Vec2, diameter: f64) -> Vec<Vec2> {
    let r = diameter / 2.0 / (std::f64::consts::PI / 32.0).cos();
    crate::geometry2d::regular_polygon(at, r, r, 32, true)
}

/// Shared scene markers use the same resolved envelopes as clearance validation.
impl KeycapProjection {
    pub fn finding_markers(&self, board_id: &str, findings: &[Finding]) -> Vec<FindingMarker> {
        if self.footprints.is_empty() {
            return vec![];
        }
        findings
            .iter()
            .filter(|finding| finding.id.starts_with("keycaps/"))
            .filter_map(|finding| {
                let contours: Vec<_> = self
                    .resolution
                    .specs
                    .iter()
                    .zip(&self.footprints)
                    .filter(|(spec, _)| finding.target_ids.contains(&spec.id))
                    .map(|(_, footprint)| Contour {
                        points: footprint.to_vec(),
                        hole: false,
                    })
                    .collect();
                (!contours.is_empty()).then(|| FindingMarker {
                    finding_id: finding.id.clone(),
                    board_id: board_id.into(),
                    contours,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearance_bounds_reject_only_safely_separated_rectangles() {
        let rectangle = |x: f64, y: f64| {
            [(x, y), (x + 18.0, y), (x + 18.0, y + 18.0), (x, y + 18.0)].map(|(x, y)| Vec2 { x, y })
        };
        let origin = rectangle(0.0, 0.0);
        let bounds = ClearanceBounds::from_footprint(&origin).unwrap();
        for clearance in [0.0, 1.5, 5.0] {
            let distance = clearance + CLEARANCE_TOLERANCE;
            let near = rectangle(18.0 + clearance, 0.0);
            let overlap = rectangle(17.0, 0.0);
            for footprint in [near, overlap] {
                let other = ClearanceBounds::from_footprint(&footprint).unwrap();
                assert!(!bounds.separated_from(&other, distance));
            }
            for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                let offset = 18.0 + clearance + 2.0 * CLEARANCE_TOLERANCE;
                let far = rectangle(x * offset, y * offset);
                let other = ClearanceBounds::from_footprint(&far).unwrap();
                assert!(bounds.separated_from(&other, distance));
                assert!(rectangle_gap(&origin, &far) + CLEARANCE_TOLERANCE >= clearance);
            }
        }
        let rotated =
            [(0.0, 0.0), (12.0, 12.0), (0.0, 24.0), (-12.0, 12.0)].map(|(x, y)| Vec2 { x, y });
        let mut malformed = origin;
        malformed[1].x = f64::NAN;
        for footprint in [rotated, [origin[0]; 4], rectangle(1.0e15, 0.0), malformed] {
            assert!(ClearanceBounds::from_footprint(&footprint).is_none());
        }
    }

    #[test]
    fn rotated_gap_and_overlap() {
        let a = vec![
            Vec2 { x: -1.0, y: -1.0 },
            Vec2 { x: 1.0, y: -1.0 },
            Vec2 { x: 1.0, y: 1.0 },
            Vec2 { x: -1.0, y: 1.0 },
        ];
        let b = a
            .iter()
            .map(|p| Vec2 {
                x: p.x + 3.0,
                y: p.y,
            })
            .collect::<Vec<_>>();
        assert!((rectangle_gap(&a, &b) - 1.0).abs() < 1e-9);
        assert!(rectangle_gap(&a, &a) < -1.9);
        let b = vec![
            Vec2 { x: 0.0, y: -2.0 },
            Vec2 { x: 2.0, y: 0.0 },
            Vec2 { x: 0.0, y: 2.0 },
            Vec2 { x: -2.0, y: 0.0 },
        ];
        assert!(rectangle_gap(&a, &b) < 0.0);
    }
    #[test]
    fn concave_cavity_rejects_crossing_edges_even_at_zero_clearance() {
        let cavity = [
            (-2.0, -2.0),
            (2.0, -2.0),
            (2.0, 2.0),
            (0.4, 2.0),
            (0.4, 0.0),
            (-0.4, 0.0),
            (-0.4, 2.0),
            (-2.0, 2.0),
        ]
        .map(|(x, y)| Vec2 { x, y });
        let cap = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| Vec2 { x, y });
        assert!(cap.iter().all(|point| polygon_contains(&cavity, *point)));
        assert!(!polygon_contains_envelope(&cavity, &cap, 0.0));
    }

    #[test]
    fn tray_cavity_exempts_a_swept_keycap_after_lowering() {
        let square = |radius| {
            [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].map(|(x, y)| Vec2 {
                x: x * radius,
                y: y * radius,
            })
        };
        let outer = square(15.);
        let cavity = square(12.);
        let legacy = PreparedCaseIR {
            revision: 0,
            body: CaseBody {
                kind: CaseKind::Tray,
                thickness: 2.,
                wall_height: Some(6.),
                wall_thickness: Some(3.),
                ..CaseBody::default()
            },
            regions: vec![PreparedCaseRegion {
                outer: outer.to_vec(),
                holes: vec![],
                cavities: vec![cavity.to_vec()],
                gaskets: vec![],
                mounts: vec![],
            }],
        };
        let stock = |id: &str, low, high, holes| BodyOp::Extrude {
            id: id.into(),
            outer: ExactRing::from_polygon(&outer),
            holes,
            z_min: low,
            z_max: high,
            semantic: None,
        };
        let pocket = BodyOp::SubtractPrism {
            id: "cavity:0".into(),
            ring: ExactRing::from_polygon(&cavity),
            z_min: 2.,
            z_max: 8.,
            semantic: None,
        };
        let mut lowered = legacy.clone();
        lowered.regions[0].cavities.clear();
        for ops in [
            vec![stock("bottom-stock:0", 0., 8., vec![]), pocket],
            vec![
                stock("sculpt:slab:0", 0., 2., vec![]),
                stock(
                    "sculpt:wall:0",
                    2.,
                    8.,
                    vec![ExactRing::from_polygon(&cavity)],
                ),
            ],
        ] {
            lowered.body.ops = ops;
            let mut ops_only = lowered.clone();
            ops_only.regions.clear();
            for (radius, min_z, collision) in [(9., 3., false), (9., 1., true), (12., 3., true)] {
                for part in [&legacy, &lowered, &ops_only] {
                    assert_eq!(
                        case_shell_collision(
                            &part.body,
                            &BodyDetails::new(part),
                            &square(radius),
                            min_z,
                            9.,
                            0.5
                        ),
                        collision,
                        "radius {radius}, min_z {min_z}",
                    );
                }
            }
        }
    }

    #[test]
    fn legends_follow_binding_with_blank_supported() {
        assert_eq!(binding_legend("&kp N5"), "5");
        assert_eq!(binding_legend("&kp A"), "A");
        assert_eq!(binding_legend("&none"), "");
    }
}
