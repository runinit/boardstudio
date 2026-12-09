//! Fixtures that build prepared cases the way Core hands them to the kernel, so kernel
//! tests exercise `build_case` and not a second builder.
use crate::{layered::build_layered_case as build_case, profile::ExactModel};
use boardstudio_contracts::{
    BodyOp, CaseBody, CaseFeature, CaseKind, ExactRing, Mount, MountKind, PreparedCaseIR,
    PreparedCaseRegion, RingSegment, Vec2, Vec3,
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
    let kind = match input.kind {
        ProfileKind::Plate => CaseKind::Plate,
        ProfileKind::Tray => CaseKind::Tray,
        ProfileKind::Lid => CaseKind::Lid,
    };
    let plate = input.kind == ProfileKind::Plate;
    let case = PreparedCaseIR {
        revision: 1,
        body: CaseBody {
            id: "fixture".into(),
            name: "Fixture".into(),
            board_id: "board".into(),
            kind,
            thickness: input.thickness,
            clearance: 0.,
            material_id: None,
            z: Some(input.base_z),
            wall_height: (!plate).then_some(input.wall_height),
            wall_thickness: None,
            mounts: None,
            cavity_corner_radius: None,
            pcb_source: None,
            gasket: None,
            features: None,
            openings: None,
            ..CaseBody::default()
        },
        regions: input
            .regions
            .into_iter()
            .map(|region| PreparedCaseRegion {
                outer: region.outer,
                holes: region.holes,
                cavities: vec![],
                gaskets: vec![],
                mounts: vec![],
            })
            .collect(),
    };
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
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
        .map(|(x, y)| Vec2 { x, y })
        .into()
}

/// A through-hole mount at `(x, y)`.
pub fn hole_mount(id: &str, x: f64, y: f64, diameter: f64) -> Mount {
    Mount {
        id: id.into(),
        at: Vec2 { x, y },
        kind: MountKind::Hole,
        hole_diameter: diameter,
        boss_diameter: None,
        height: None,
    }
}

/// A 20x16x4 plate with one central through-hole, the layered-case fixture.
pub fn plate() -> PreparedCaseIR {
    PreparedCaseIR {
        revision: 1,
        body: CaseBody {
            id: "plate".into(),
            name: "Plate".into(),
            board_id: "board".into(),
            kind: CaseKind::Plate,
            thickness: 4.,
            clearance: 0.,
            material_id: None,
            z: None,
            wall_height: None,
            wall_thickness: None,
            mounts: None,
            cavity_corner_radius: None,
            pcb_source: None,
            gasket: None,
            features: None,
            openings: None,
            ..CaseBody::default()
        },
        regions: vec![PreparedCaseRegion {
            outer: rectangle(0., 0., 20., 16.),
            holes: vec![],
            cavities: vec![],
            gaskets: vec![],
            mounts: vec![hole_mount("through-hole", 10., 8., 2.)],
        }],
    }
}

/// A cylindrical `RoundSeat` cutout at `(x, y)` spanning `z..z + height`.
pub fn round_seat(id: &str, x: f64, y: f64, z: f64, height: f64, diameter: f64) -> CaseFeature {
    CaseFeature::RoundSeat {
        id: id.into(),
        at: Vec2 { x, y },
        z,
        height,
        diameter,
    }
}

/// A conical `ConicalSeat` cutout at `(x, y)` spanning `z..z + height`.
pub fn conical_seat(
    id: &str,
    x: f64,
    y: f64,
    z: f64,
    height: f64,
    diameter: f64,
    end_diameter: f64,
) -> CaseFeature {
    CaseFeature::ConicalSeat {
        id: id.into(),
        at: Vec2 { x, y },
        z,
        height,
        diameter,
        end_diameter,
    }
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
    exact_ring(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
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

/// Prepared `BodyOp` case IR fixture.
pub fn ops_case(ops: Vec<BodyOp>, allow_multi_shell: bool) -> PreparedCaseIR {
    PreparedCaseIR {
        revision: 1,
        body: CaseBody {
            id: "ops-body".into(),
            name: "Ops Body".into(),
            board_id: "board".into(),
            kind: CaseKind::Plate,
            ops,
            allow_multi_shell,
            ..CaseBody::default()
        },
        regions: Vec::new(),
    }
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
        semantic: None,
    }
}
