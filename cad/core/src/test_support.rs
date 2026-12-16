//! Fixtures that build prepared cases the way Core hands them to the kernel, so kernel
//! tests exercise `build_case` and not a second builder.
use crate::{layered::build_layered_case as build_case, profile::ExactModel};
use boardstudio_contracts::{
    BodyOp, BodyRole, CaseBody, ExactRing, PreparedCaseIR, RingSegment, Vec2, Vec3,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileKind {
    Plate,
    Tray,
    Lid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileRegion {
    pub outer: Vec<Vec2>,
    pub holes: Vec<Vec<Vec2>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileInput {
    pub kind: ProfileKind,
    pub base_z: f64,
    pub thickness: f64,
    pub wall_height: f64,
    pub regions: Vec<ProfileRegion>,
}

/// Builds the plain extrusion of each region through `build_case`.
pub fn build_profile(input: ProfileInput) -> Result<ExactModel, String> {
    let (role, wall) = match input.kind {
        ProfileKind::Plate => (BodyRole::Plate, 0.),
        ProfileKind::Tray => (BodyRole::BottomCase, input.wall_height),
        ProfileKind::Lid => (BodyRole::TopCase, input.wall_height),
    };
    let z_max = input.base_z + input.thickness + wall;
    let multi = input.regions.len() > 1;
    let ops = input
        .regions
        .iter()
        .enumerate()
        .map(|(index, region)| {
            extrude_polygon(
                &format!("region-{index}"),
                &region.outer,
                &region.holes,
                input.base_z,
                z_max,
            )
        })
        .collect();
    let mut case = ops_case(ops, multi);
    case.body.id = "fixture".into();
    case.body.name = "Fixture".into();
    case.body.role = role;
    case.body.thickness = input.thickness;
    case.body.z = Some(input.base_z);
    build_case(&case)
}

/// Axis-aligned bounds of 3D points, shared by the mesh test assertions.
pub fn bounds_of(points: impl IntoIterator<Item = [f64; 3]>) -> [[f64; 3]; 2] {
    let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for point in points {
        for axis in 0..3 {
            bounds[0][axis] = bounds[0][axis].min(point[axis]);
            bounds[1][axis] = bounds[1][axis].max(point[axis]);
        }
    }
    bounds
}

/// Axis-aligned rectangle ring at `(x, y)` with size `w x h`.
pub fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<Vec2> {
    rectangle_bounds(x, y, x + w, y + h)
}

/// Use authored corners directly to avoid rounding a width back into an endpoint.
pub fn rectangle_bounds(x: f64, y: f64, right: f64, top: f64) -> Vec<Vec2> {
    [(x, y), (right, y), (right, top), (x, top)]
        .map(|(x, y)| Vec2 { x, y })
        .into()
}

pub fn rectangle_region(x: f64, y: f64, width: f64, height: f64) -> ProfileRegion {
    ProfileRegion {
        outer: rectangle(x, y, width, height),
        holes: vec![],
    }
}

#[cfg(test)]
pub(crate) fn circle_tracer() -> PreparedCaseIR {
    serde_json::from_str(include_str!(
        "../tests/fixtures/pcb-source/circle-tracer.json"
    ))
    .unwrap()
}

#[cfg(test)]
pub(crate) fn line_arc_tracer() -> PreparedCaseIR {
    serde_json::from_str(include_str!(
        "../tests/fixtures/pcb-source/line-arc-tracer.json"
    ))
    .unwrap()
}

/// A 20x16x4 plate with one central through-hole, the layered-case fixture.
pub fn plate() -> PreparedCaseIR {
    let mut case = ops_case(
        vec![
            extrude("plate", exact_rect(0., 0., 20., 16.), 0., 4.),
            subtract_cylinder("through-hole", 10., 8., 1., 0., 4.),
        ],
        false,
    );
    case.body.id = "plate".into();
    case.body.name = "Plate".into();
    case.body.thickness = 4.;
    case
}

/// Replaces the single occurrence of `before` with `after`, asserting uniqueness.
#[track_caller]
pub fn replace_once(source: &str, before: &str, after: &str) -> String {
    assert_eq!(source.matches(before).count(), 1);
    source.replacen(before, after, 1)
}

/// A plate-profile [`ExactModel`] over `regions` at `base_z..base_z + thickness`.
pub fn plate_model(
    base_z: f64,
    thickness: f64,
    regions: Vec<ProfileRegion>,
) -> Result<ExactModel, String> {
    build_profile(ProfileInput {
        kind: ProfileKind::Plate,
        base_z,
        thickness,
        wall_height: 0.0,
        regions,
    })
}

/// Asserts a builder rejects its input with an error containing every fragment.
/// `context` names the rejected case for the failure message.
#[track_caller]
pub fn assert_rejected_all<T>(result: Result<T, String>, fragments: &[&str], context: &str) {
    match result {
        Ok(_) => panic!("{context}"),
        Err(error) => {
            for fragment in fragments {
                assert!(error.contains(fragment), "{error}");
            }
        }
    }
}

/// Asserts a builder rejects its input with an error containing `fragment`.
/// `context` names the rejected case for the failure message.
#[track_caller]
pub fn assert_rejected<T>(result: Result<T, String>, fragment: &str, context: &str) {
    match result {
        Ok(_) => panic!("{context}"),
        Err(error) => assert!(error.contains(fragment), "{error}"),
    }
}

/// Exact polygon ring from `(x, y)` coordinates.
pub fn exact_ring(points: &[(f64, f64)]) -> ExactRing {
    let vertices: Vec<Vec2> = points.iter().map(|&(x, y)| Vec2 { x, y }).collect();
    ExactRing::from_polygon(&vertices)
}

/// Exact axis-aligned rectangular ring from `(x0, y0)` to `(x1, y1)`.
pub fn exact_rect(x0: f64, y0: f64, x1: f64, y1: f64) -> ExactRing {
    ExactRing::from_polygon(&rectangle_bounds(x0, y0, x1, y1))
}

/// Exact rounded-rectangle ring with corner radius `r`.
pub fn exact_rounded_rect(x0: f64, y0: f64, x1: f64, y1: f64, r: f64) -> ExactRing {
    ExactRing {
        start: Vec2 { x: x0 + r, y: y0 },
        segments: vec![
            RingSegment::Line {
                end: Vec2 { x: x1 - r, y: y0 },
            },
            RingSegment::Arc {
                end: Vec2 { x: x1, y: y0 + r },
                center: Vec2 {
                    x: x1 - r,
                    y: y0 + r,
                },
                ccw: true,
            },
            RingSegment::Line {
                end: Vec2 { x: x1, y: y1 - r },
            },
            RingSegment::Arc {
                end: Vec2 { x: x1 - r, y: y1 },
                center: Vec2 {
                    x: x1 - r,
                    y: y1 - r,
                },
                ccw: true,
            },
            RingSegment::Line {
                end: Vec2 { x: x0 + r, y: y1 },
            },
            RingSegment::Arc {
                end: Vec2 { x: x0, y: y1 - r },
                center: Vec2 {
                    x: x0 + r,
                    y: y1 - r,
                },
                ccw: true,
            },
            RingSegment::Line {
                end: Vec2 { x: x0, y: y0 + r },
            },
            RingSegment::Arc {
                end: Vec2 { x: x0 + r, y: y0 },
                center: Vec2 {
                    x: x0 + r,
                    y: y0 + r,
                },
                ccw: true,
            },
        ],
    }
}

/// Horizontal magnet channel with square or semicircular ends.
pub fn stadium_ring(cx: f64, cy: f64, length: f64, width: f64, rounded: bool) -> ExactRing {
    let radius = width / 2.0;
    if !rounded {
        return exact_rect(
            cx - length / 2.0,
            cy - radius,
            cx + length / 2.0,
            cy + radius,
        );
    }
    let half_straight = ((length - width) / 2.0).max(0.0);
    if half_straight <= 1e-6 {
        let p0 = Vec2 {
            x: cx,
            y: cy + radius,
        };
        let p1 = Vec2 {
            x: cx,
            y: cy - radius,
        };
        let center = Vec2 { x: cx, y: cy };
        return ExactRing {
            start: p0,
            segments: vec![
                RingSegment::Arc {
                    end: p1,
                    center,
                    ccw: true,
                },
                RingSegment::Arc {
                    end: p0,
                    center,
                    ccw: true,
                },
            ],
        };
    }
    let c_neg = Vec2 {
        x: cx - half_straight,
        y: cy,
    };
    let c_pos = Vec2 {
        x: cx + half_straight,
        y: cy,
    };
    let p0 = Vec2 {
        x: c_neg.x,
        y: cy + radius,
    };
    let p1 = Vec2 {
        x: c_neg.x,
        y: cy - radius,
    };
    let p2 = Vec2 {
        x: c_pos.x,
        y: cy - radius,
    };
    let p3 = Vec2 {
        x: c_pos.x,
        y: cy + radius,
    };
    ExactRing {
        start: p0,
        segments: vec![
            RingSegment::Arc {
                end: p1,
                center: c_neg,
                ccw: true,
            },
            RingSegment::Line { end: p2 },
            RingSegment::Arc {
                end: p3,
                center: c_pos,
                ccw: true,
            },
            RingSegment::Line { end: p0 },
        ],
    }
}

/// Prepared `BodyOp` case IR fixture.
pub fn ops_case(ops: Vec<BodyOp>, allow_multi_shell: bool) -> PreparedCaseIR {
    PreparedCaseIR {
        revision: 1,
        body: CaseBody {
            id: "ops-body".into(),
            name: "Ops Body".into(),
            board_id: "board".into(),
            role: BodyRole::Plate,
            ops,
            allow_multi_shell,
            ..CaseBody::default()
        },
        regions: Vec::new(),
    }
}

pub fn extrude_polygon(
    id: &str,
    outer: &[Vec2],
    holes: &[Vec<Vec2>],
    z_min: f64,
    z_max: f64,
) -> BodyOp {
    extrude_holed(
        id,
        ExactRing::from_polygon(outer),
        holes
            .iter()
            .map(|hole| ExactRing::from_polygon(hole))
            .collect(),
        z_min,
        z_max,
    )
}

pub fn extrude(id: &str, outer: ExactRing, z_min: f64, z_max: f64) -> BodyOp {
    extrude_holed(id, outer, vec![], z_min, z_max)
}

pub fn extrude_holed(
    id: &str,
    outer: ExactRing,
    holes: Vec<ExactRing>,
    z_min: f64,
    z_max: f64,
) -> BodyOp {
    BodyOp::Extrude {
        id: id.into(),
        outer,
        holes,
        z_min,
        z_max,
        semantic: None,
    }
}

pub fn union_prism(
    id: &str,
    ring: ExactRing,
    z_min: f64,
    z_max: f64,
    allow_exterior: bool,
) -> BodyOp {
    BodyOp::UnionPrism {
        id: id.into(),
        ring,
        z_min,
        z_max,
        allow_exterior,
        semantic: None,
    }
}

pub fn subtract_prism(id: &str, ring: ExactRing, z_min: f64, z_max: f64) -> BodyOp {
    BodyOp::SubtractPrism {
        id: id.into(),
        ring,
        z_min,
        z_max,
        semantic: None,
    }
}

pub fn union_cylinder(id: &str, x: f64, y: f64, radius: f64, z_min: f64, z_max: f64) -> BodyOp {
    BodyOp::UnionCylinder {
        id: id.into(),
        at: Vec2 { x, y },
        radius,
        z_min,
        z_max,
        semantic: None,
    }
}

pub fn subtract_cylinder(id: &str, x: f64, y: f64, radius: f64, z_min: f64, z_max: f64) -> BodyOp {
    BodyOp::SubtractCylinder {
        id: id.into(),
        at: Vec2 { x, y },
        radius,
        z_min,
        z_max,
        semantic: None,
    }
}

pub fn subtract_cone(
    id: &str,
    x: f64,
    y: f64,
    r_bottom: f64,
    r_top: f64,
    z_min: f64,
    z_max: f64,
) -> BodyOp {
    BodyOp::SubtractCone {
        id: id.into(),
        at: Vec2 { x, y },
        r_bottom,
        r_top,
        z_min,
        z_max,
        semantic: None,
    }
}

pub fn step_rabbet(id: &str, ring: ExactRing, z_min: f64, z_max: f64, inset: f64) -> BodyOp {
    BodyOp::StepRabbet {
        id: id.into(),
        ring,
        z_min,
        z_max,
        inset,
        semantic: None,
    }
}

pub fn clip_plane(id: &str, [ox, oy, oz]: [f64; 3], [nx, ny, nz]: [f64; 3]) -> BodyOp {
    BodyOp::ClipPlane {
        id: id.into(),
        origin: Vec3 {
            x: ox,
            y: oy,
            z: oz,
        },
        normal: Vec3 {
            x: nx,
            y: ny,
            z: nz,
        },
        semantic: None,
    }
}

pub fn cross_bore(
    id: &str,
    [ox, oy, oz]: [f64; 3],
    [ax, ay, az]: [f64; 3],
    radius: f64,
    depth: f64,
) -> BodyOp {
    BodyOp::CrossBore {
        id: id.into(),
        origin: Vec3 {
            x: ox,
            y: oy,
            z: oz,
        },
        axis: Vec3 {
            x: ax,
            y: ay,
            z: az,
        },
        radius,
        depth,
        semantic: None,
    }
}

pub fn perimeter_chamfer(id: &str, size: f64, top: bool) -> BodyOp {
    BodyOp::PerimeterChamfer {
        id: id.into(),
        size,
        top,
        target_normal: None,
        semantic: None,
    }
}

pub fn perimeter_chamfer_with_normal(id: &str, size: f64, top: bool, normal: [f64; 3]) -> BodyOp {
    BodyOp::PerimeterChamfer {
        id: id.into(),
        size,
        top,
        target_normal: Some(Vec3 {
            x: normal[0],
            y: normal[1],
            z: normal[2],
        }),
        semantic: None,
    }
}
