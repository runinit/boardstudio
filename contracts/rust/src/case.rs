use crate::primitives::{MAX_COORDINATE_MM, MechanicalShape, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BodyRole {
    Plate,
    TopCase,
    BottomCase,
    MidLayer,
    Weight,
    SidePanel,
    Badge,
    PortInsert,
    Foam,
    GasketElement,
    Spacer,
}

impl Default for BodyRole {
    fn default() -> Self {
        Self::Plate
    }
}

impl BodyRole {
    pub fn is_soft_element(self) -> bool {
        matches!(self, Self::Foam | Self::GasketElement)
    }

    pub fn default_label(self) -> &'static str {
        match self {
            Self::Plate => "Plate",
            Self::TopCase => "Top case",
            Self::BottomCase => "Bottom case",
            Self::MidLayer => "Middle frame",
            Self::Weight => "Weight",
            Self::SidePanel => "Side panel",
            Self::Badge => "Badge",
            Self::PortInsert => "Port insert",
            Self::Foam => "Foam",
            Self::GasketElement => "Gasket",
            Self::Spacer => "Spacer",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeatureSemantic {
    HeatSetInsert,
    HeatSetInsertLead,
    TappedHole,
    Counterbore,
    Countersink,
    HexNutPocket,
    AlignmentLip,
    AcousticCavity,
    WeightPocket,
    DaughterboardBay,
    PortCutout,
    GasketSeat,
    ReliefSlot,
    CrossBore,
    ExteriorChamfer,
    TypingWedge,
    DisplayWindow,
    AccessHole,
    MagnetRail,
    MagnetPocket,
    BatteryPocket,
}

/// Right-handed rigid 3D frame locating a body's local XY construction plane in world coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pose3 {
    pub origin: Vec3,
    pub x_axis: Vec3,
    pub y_axis: Vec3,
    pub z_axis: Vec3,
}

impl Pose3 {
    pub const IDENTITY: Self = Self {
        origin: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        x_axis: Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
        y_axis: Vec3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        },
        z_axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
    };

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }

    pub fn translation(x: f64, y: f64, z: f64) -> Self {
        Self {
            origin: Vec3 { x, y, z },
            ..Self::IDENTITY
        }
    }

    /// Transform a point from local body coordinates into world coordinates.
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        Vec3 {
            x: self.origin.x + self.x_axis.x * p.x + self.y_axis.x * p.y + self.z_axis.x * p.z,
            y: self.origin.y + self.x_axis.y * p.x + self.y_axis.y * p.y + self.z_axis.y * p.z,
            z: self.origin.z + self.x_axis.z * p.x + self.y_axis.z * p.y + self.z_axis.z * p.z,
        }
    }

    /// Transform a direction/normal vector from local body coordinates into world coordinates.
    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        Vec3 {
            x: self.x_axis.x * v.x + self.y_axis.x * v.y + self.z_axis.x * v.z,
            y: self.x_axis.y * v.x + self.y_axis.y * v.y + self.z_axis.y * v.z,
            z: self.x_axis.z * v.x + self.y_axis.z * v.y + self.z_axis.z * v.z,
        }
    }

    /// Validate that this pose has a finite in-range origin and a right-handed orthonormal basis.
    pub fn validate(&self) -> Result<(), String> {
        const TOLERANCE: f64 = 1e-6;
        let Vec3 { x, y, z } = self.origin;
        if ![x, y, z]
            .into_iter()
            .all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE_MM)
        {
            return Err(format!(
                "Pose origin must be finite and within {} mm",
                MAX_COORDINATE_MM
            ));
        }
        let dot = |a: Vec3, b: Vec3| a.x * b.x + a.y * b.y + a.z * b.z;
        for axis in [self.x_axis, self.y_axis, self.z_axis] {
            if ![axis.x, axis.y, axis.z].into_iter().all(f64::is_finite)
                || (dot(axis, axis).sqrt() - 1.0).abs() > TOLERANCE
            {
                return Err("Pose axes must be finite unit vectors".into());
            }
        }
        if dot(self.x_axis, self.y_axis).abs() > TOLERANCE
            || dot(self.y_axis, self.z_axis).abs() > TOLERANCE
            || dot(self.z_axis, self.x_axis).abs() > TOLERANCE
        {
            return Err("Pose axes must be mutually orthogonal".into());
        }
        let cross_xy = Vec3 {
            x: self.x_axis.y * self.y_axis.z - self.x_axis.z * self.y_axis.y,
            y: self.x_axis.z * self.y_axis.x - self.x_axis.x * self.y_axis.z,
            z: self.x_axis.x * self.y_axis.y - self.x_axis.y * self.y_axis.x,
        };
        if (dot(cross_xy, self.z_axis) - 1.0).abs() > TOLERANCE {
            return Err("Pose axes must be right-handed".into());
        }
        Ok(())
    }
}

impl Default for Pose3 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// One segment of an exact arc-preserving 2D closed ring.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RingSegment {
    Line { end: Vec2 },
    Arc { end: Vec2, center: Vec2, ccw: bool },
}

/// Closed 2D contour preserving analytic circular arcs without polygonal approximation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExactRing {
    pub start: Vec2,
    pub segments: Vec<RingSegment>,
}

fn valid_point_2d(point: Vec2) -> bool {
    point.x.is_finite()
        && point.y.is_finite()
        && point.x.abs() <= MAX_COORDINATE_MM
        && point.y.abs() <= MAX_COORDINATE_MM
}

fn valid_point_3d(point: Vec3) -> bool {
    [point.x, point.y, point.z]
        .into_iter()
        .all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE_MM)
}

impl ExactRing {
    pub fn from_polygon(points: &[Vec2]) -> Self {
        let Some(&start) = points.first() else {
            return Self::default();
        };
        let mut segments = Vec::with_capacity(points.len());
        for &point in points.iter().skip(1) {
            segments.push(RingSegment::Line { end: point });
        }
        segments.push(RingSegment::Line { end: start });
        Self { start, segments }
    }

    /// Validate that this ring is closed, non-empty, finite/in-range, and free of degenerate segments.
    pub fn validate(&self) -> Result<(), String> {
        const RING_TOL: f64 = 1e-5;
        const POS_EPS: f64 = 1e-10;
        if self.segments.is_empty() {
            return Err("ring has no segments".into());
        }
        if !valid_point_2d(self.start) {
            return Err("ring start is invalid".into());
        }
        let mut cur = self.start;
        let last_idx = self.segments.len() - 1;
        let is_single = self.segments.len() == 1;
        for (idx, seg) in self.segments.iter().enumerate() {
            let end = match *seg {
                RingSegment::Line { end } => end,
                RingSegment::Arc { end, center, .. } => {
                    if !valid_point_2d(center) {
                        return Err("arc center is invalid".into());
                    }
                    end
                }
            };
            if !valid_point_2d(end) {
                return Err("segment endpoint is invalid".into());
            }
            let actual_end = if idx == last_idx {
                if (end.x - self.start.x).hypot(end.y - self.start.y) > RING_TOL {
                    return Err("ring is not closed".into());
                }
                self.start
            } else {
                end
            };
            match *seg {
                RingSegment::Line { .. } => {
                    if (actual_end.x - cur.x).hypot(actual_end.y - cur.y) <= POS_EPS {
                        return Err("has degenerate zero-length line".into());
                    }
                }
                RingSegment::Arc { center, .. } => {
                    let r0 = (cur.x - center.x).hypot(cur.y - center.y);
                    let r1 = (actual_end.x - center.x).hypot(actual_end.y - center.y);
                    if !r0.is_finite()
                        || !r1.is_finite()
                        || r0 <= POS_EPS
                        || r1 <= POS_EPS
                        || (r0 - r1).abs() > RING_TOL
                    {
                        return Err("arc has invalid or mismatched radii".into());
                    }
                    if !is_single && (actual_end.x - cur.x).hypot(actual_end.y - cur.y) <= POS_EPS {
                        return Err("has degenerate arc".into());
                    }
                }
            }
            cur = actual_end;
        }
        Ok(())
    }
}

/// Ordered 2.5D+ CSG operation evaluated sequentially in the body's local frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum BodyOp {
    Extrude {
        id: String,
        outer: ExactRing,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        holes: Vec<ExactRing>,
        z_min: f64,
        z_max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    UnionPrism {
        id: String,
        ring: ExactRing,
        z_min: f64,
        z_max: f64,
        #[serde(default, skip_serializing_if = "is_false")]
        allow_exterior: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    SubtractPrism {
        id: String,
        ring: ExactRing,
        z_min: f64,
        z_max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    UnionCylinder {
        id: String,
        at: Vec2,
        radius: f64,
        z_min: f64,
        z_max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    SubtractCylinder {
        id: String,
        at: Vec2,
        radius: f64,
        z_min: f64,
        z_max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    SubtractCone {
        id: String,
        at: Vec2,
        r_bottom: f64,
        r_top: f64,
        z_min: f64,
        z_max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    /// Stepped alignment lip/rabbet cut along `ring` on `[z_min, z_max]`.
    /// Both signs offset `ring` inward by `|inset|`:
    /// - `inset > 0.0`: subtracts the outer annular strip `ring \ offset(ring, -inset)`,
    ///   leaving an inner raised alignment lip.
    /// - `inset < 0.0`: subtracts the inner pocket `offset(ring, inset)`,
    ///   leaving an outer raised rabbet rim of width `|inset|`.
    StepRabbet {
        id: String,
        ring: ExactRing,
        z_min: f64,
        z_max: f64,
        inset: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    /// Trim the solid against an oriented half-space plane: keeps points `p`
    /// satisfying `dot(p - origin, normal) <= 0.0` (`normal` points outward into
    /// the removed half-space).
    ClipPlane {
        id: String,
        origin: Vec3,
        normal: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    /// Subtract a finite-depth cylindrical bore along an arbitrary 3D axis
    /// starting at `origin` and extending along `axis` for `depth` mm.
    CrossBore {
        id: String,
        origin: Vec3,
        axis: Vec3,
        radius: f64,
        depth: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    /// Continuous 45-degree perimeter chamfer along each shell's outer top or bottom boundary.
    PerimeterChamfer {
        id: String,
        size: f64,
        top: bool,
        /// Optional outward unit normal for selecting a tilted/oblique cap face
        /// (e.g., a sloped underside clipped by `ClipPlane`). When `None`, selects
        /// horizontal `±Z` cap faces (`+Z` if `top`, `-Z` if `!top`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_normal: Option<Vec3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
    /// Subtract a blind vertical-walled pocket from `z_max` down to an arbitrary
    /// downward-facing floor plane (`dot(p - floor_origin, floor_normal) == 0`,
    /// `floor_normal.z < 0`). Every point of `ring` must lie strictly above the floor plane.
    SubtractSlopedPocket {
        id: String,
        ring: ExactRing,
        z_max: f64,
        floor_origin: Vec3,
        floor_normal: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic: Option<FeatureSemantic>,
    },
}

impl BodyOp {
    /// Returns the operation's unique identifier within its body.
    pub fn id(&self) -> &str {
        match self {
            BodyOp::Extrude { id, .. }
            | BodyOp::UnionPrism { id, .. }
            | BodyOp::SubtractPrism { id, .. }
            | BodyOp::UnionCylinder { id, .. }
            | BodyOp::SubtractCylinder { id, .. }
            | BodyOp::SubtractCone { id, .. }
            | BodyOp::StepRabbet { id, .. }
            | BodyOp::ClipPlane { id, .. }
            | BodyOp::CrossBore { id, .. }
            | BodyOp::PerimeterChamfer { id, .. }
            | BodyOp::SubtractSlopedPocket { id, .. } => id.as_str(),
        }
    }

    pub fn id_mut(&mut self) -> &mut String {
        match self {
            BodyOp::Extrude { id, .. }
            | BodyOp::UnionPrism { id, .. }
            | BodyOp::SubtractPrism { id, .. }
            | BodyOp::UnionCylinder { id, .. }
            | BodyOp::SubtractCylinder { id, .. }
            | BodyOp::SubtractCone { id, .. }
            | BodyOp::StepRabbet { id, .. }
            | BodyOp::ClipPlane { id, .. }
            | BodyOp::CrossBore { id, .. }
            | BodyOp::PerimeterChamfer { id, .. }
            | BodyOp::SubtractSlopedPocket { id, .. } => id,
        }
    }

    /// Validate per-operation invariants (id, finite/in-range coordinates, Z spans,
    /// ring closure, positive radii, distinct cone radii, non-zero inset/normals).
    pub fn validate(&self) -> Result<(), String> {
        let check_span = |op_id: &str, z_min: f64, z_max: f64| -> Result<(), String> {
            if op_id.is_empty() {
                return Err("op id must not be empty".into());
            }
            if !z_min.is_finite()
                || !z_max.is_finite()
                || z_min.abs() > MAX_COORDINATE_MM
                || z_max.abs() > MAX_COORDINATE_MM
                || z_max <= z_min
            {
                return Err(format!("op '{op_id}' requires finite z_max > z_min"));
            }
            Ok(())
        };
        let check_ring = |ring: &ExactRing, op_id: &str| -> Result<(), String> {
            ring.validate().map_err(|e| format!("op '{op_id}' {e}"))
        };
        match self {
            BodyOp::Extrude {
                id,
                outer,
                holes,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                check_ring(outer, id)?;
                for hole in holes {
                    check_ring(hole, id)?;
                }
            }
            BodyOp::UnionPrism {
                id,
                ring,
                z_min,
                z_max,
                ..
            }
            | BodyOp::SubtractPrism {
                id,
                ring,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                check_ring(ring, id)?;
            }
            BodyOp::UnionCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            }
            | BodyOp::SubtractCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                if !valid_point_2d(*at)
                    || !radius.is_finite()
                    || *radius <= 0.0
                    || *radius > MAX_COORDINATE_MM
                {
                    return Err(format!(
                        "op '{id}' cylinder requires valid center and positive radius"
                    ));
                }
            }
            BodyOp::SubtractCone {
                id,
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                if !valid_point_2d(*at)
                    || !r_bottom.is_finite()
                    || !r_top.is_finite()
                    || *r_bottom <= 0.0
                    || *r_top <= 0.0
                    || *r_bottom > MAX_COORDINATE_MM
                    || *r_top > MAX_COORDINATE_MM
                    || r_bottom == r_top
                {
                    return Err(format!(
                        "op '{id}' cone requires positive distinct r_bottom and r_top"
                    ));
                }
            }
            BodyOp::StepRabbet {
                id,
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                check_ring(ring, id)?;
                if !inset.is_finite() || *inset == 0.0 || inset.abs() > MAX_COORDINATE_MM {
                    return Err(format!(
                        "op '{id}' rabbet inset must be finite and non-zero"
                    ));
                }
            }
            BodyOp::ClipPlane {
                id, origin, normal, ..
            } => {
                if id.is_empty() {
                    return Err("op id must not be empty".into());
                }
                if !valid_point_3d(*origin) {
                    return Err(format!("op '{id}' clip plane origin is invalid"));
                }
                let norm = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
                if ![normal.x, normal.y, normal.z].iter().all(|v| v.is_finite())
                    || !norm.is_finite()
                    || norm <= 1e-6
                {
                    return Err(format!(
                        "op '{id}' clip plane normal must be finite and non-zero"
                    ));
                }
            }
            BodyOp::CrossBore {
                id,
                origin,
                axis,
                radius,
                depth,
                ..
            } => {
                if id.is_empty() {
                    return Err("op id must not be empty".into());
                }
                if !valid_point_3d(*origin) {
                    return Err(format!("op '{id}' cross-bore origin is invalid"));
                }
                let norm = (axis.x * axis.x + axis.y * axis.y + axis.z * axis.z).sqrt();
                if ![axis.x, axis.y, axis.z].iter().all(|v| v.is_finite())
                    || !norm.is_finite()
                    || norm <= 1e-6
                {
                    return Err(format!(
                        "op '{id}' cross-bore axis must be finite and non-zero"
                    ));
                }
                if !radius.is_finite()
                    || *radius <= 0.0
                    || *radius > MAX_COORDINATE_MM
                    || !depth.is_finite()
                    || *depth <= 0.0
                    || *depth > MAX_COORDINATE_MM
                {
                    return Err(format!(
                        "op '{id}' cross-bore requires positive finite radius and depth"
                    ));
                }
            }
            BodyOp::PerimeterChamfer {
                id,
                size,
                top,
                target_normal,
                ..
            } => {
                if id.is_empty() {
                    return Err("op id must not be empty".into());
                }
                if !size.is_finite() || *size <= 0.0 || *size > MAX_COORDINATE_MM {
                    return Err(format!(
                        "op '{id}' perimeter chamfer size must be finite and positive"
                    ));
                }
                if let Some(n) = target_normal {
                    if !n.x.is_finite() || !n.y.is_finite() || !n.z.is_finite() {
                        return Err(format!(
                            "op '{id}' perimeter chamfer target_normal must be finite"
                        ));
                    }
                    let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
                    if !len.is_finite() || len <= 1e-9 {
                        return Err(format!(
                            "op '{id}' perimeter chamfer target_normal must be non-zero"
                        ));
                    }
                    let nz = n.z / len;
                    let valid_hemisphere = if *top { nz > 0.5 } else { nz < -0.5 };
                    if !valid_hemisphere {
                        return Err(format!(
                            "op '{id}' perimeter chamfer target_normal z must match the {} cap hemisphere",
                            if *top { "top (+Z)" } else { "bottom (-Z)" }
                        ));
                    }
                }
            }
            BodyOp::SubtractSlopedPocket {
                id,
                ring,
                z_max,
                floor_origin,
                floor_normal,
                ..
            } => {
                if id.is_empty() {
                    return Err("op id must not be empty".into());
                }
                check_ring(ring, id)?;
                if !z_max.is_finite() || z_max.abs() > MAX_COORDINATE_MM {
                    return Err(format!(
                        "op '{id}' sloped pocket z_max must be finite and in range"
                    ));
                }
                if !valid_point_3d(*floor_origin) {
                    return Err(format!("op '{id}' sloped pocket floor origin is invalid"));
                }
                let norm = (floor_normal.x * floor_normal.x
                    + floor_normal.y * floor_normal.y
                    + floor_normal.z * floor_normal.z)
                    .sqrt();
                if ![floor_normal.x, floor_normal.y, floor_normal.z]
                    .iter()
                    .all(|v| v.is_finite())
                    || !norm.is_finite()
                    || norm <= 1e-6
                {
                    return Err(format!(
                        "op '{id}' sloped pocket floor normal must be finite and non-zero"
                    ));
                }
                let (nx, ny, nz) = (
                    floor_normal.x / norm,
                    floor_normal.y / norm,
                    floor_normal.z / norm,
                );
                if nz >= -1e-6 {
                    return Err(format!(
                        "op '{id}' sloped pocket floor normal must face downward"
                    ));
                }
                let floor_z = |p: Vec2| {
                    floor_origin.z
                        - ((p.x - floor_origin.x) * nx + (p.y - floor_origin.y) * ny) / nz
                };
                let floor_below_top = |p: Vec2, label: &str| -> Result<(), String> {
                    if floor_z(p) < *z_max - 1e-6 {
                        Ok(())
                    } else {
                        Err(format!(
                            "op '{id}' sloped pocket floor plane at ring {label} must lie strictly below z_max"
                        ))
                    }
                };
                floor_below_top(ring.start, "start")?;
                let uphill_angle = (nx.hypot(ny) > 1e-12).then(|| ny.atan2(nx));
                let mut cur = ring.start;
                for segment in &ring.segments {
                    let end = match *segment {
                        RingSegment::Line { end } => {
                            floor_below_top(end, "endpoint")?;
                            end
                        }
                        RingSegment::Arc { end, center, ccw } => {
                            floor_below_top(end, "endpoint")?;
                            let r0 = (cur.x - center.x).hypot(cur.y - center.y);
                            let r1 = (end.x - center.x).hypot(end.y - center.y);
                            let r = 0.5 * (r0 + r1);
                            let a0 = (cur.y - center.y).atan2(cur.x - center.x);
                            let a1 = (end.y - center.y).atan2(end.x - center.x);
                            let raw_sweep = if ccw {
                                (a1 - a0).rem_euclid(TAU)
                            } else {
                                (a0 - a1).rem_euclid(TAU)
                            };
                            let sweep = if raw_sweep <= 1e-9
                                || (end.x - cur.x).hypot(end.y - cur.y) <= 1e-6
                            {
                                TAU
                            } else {
                                raw_sweep
                            };
                            let sign = if ccw { 1.0 } else { -1.0 };
                            let mid_angle = a0 + sign * 0.5 * sweep;
                            floor_below_top(
                                Vec2 {
                                    x: center.x + r * mid_angle.cos(),
                                    y: center.y + r * mid_angle.sin(),
                                },
                                "arc midpoint",
                            )?;
                            if let Some(peak) = uphill_angle {
                                let offset = if ccw {
                                    (peak - a0).rem_euclid(TAU)
                                } else {
                                    (a0 - peak).rem_euclid(TAU)
                                };
                                if offset <= sweep + 1e-9 {
                                    floor_below_top(
                                        Vec2 {
                                            x: center.x + r * peak.cos(),
                                            y: center.y + r * peak.sin(),
                                        },
                                        "arc extremum",
                                    )?;
                                }
                            }
                            end
                        }
                    };
                    cur = end;
                }
            }
        }
        Ok(())
    }
}

/// USB-C cable overmold/boot envelope override (Workstream B1).
///
/// `None` on [`CableAccessSpec::overmold`] selects the practical default
/// (`13.35 x 7.5 mm`) derived from the USB-IF Type-C Rev 1.2 `12.35 x 6.5 mm`
/// compliance reference plus `0.5 mm`/side clearance before gasket travel.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CableOvermoldSpec {
    pub width_mm: f64,
    pub height_mm: f64,
}

/// Typed USB-C cable access volume for a [`PortInterface`] (Workstream B1).
///
/// `PortInterface` stays the connector datum (receptacle center via `at`,
/// mating axis via `out`); this spec adds the plug nose, overmold/boot,
/// seating offset, and recess limit so Wave 1 can sweep a pluggable insertion
/// path. `None` preserves legacy receptacle-only behavior for TRRS, switches,
/// and custom non-USB ports.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CableAccessSpec {
    /// Plug nose width perpendicular to the mating axis (mm).
    pub plug_nose_width_mm: f64,
    /// Plug nose height along the board normal (mm).
    pub plug_nose_height_mm: f64,
    /// Custom cable overmold/boot envelope; `None` uses the `13.35 x 7.5 mm`
    /// practical default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overmold: Option<CableOvermoldSpec>,
    /// Seating offset from the receptacle face to the overmold shoulder (mm).
    pub seating_offset_mm: f64,
    /// Maximum permitted wall recess depth from the exterior face (mm).
    pub max_recess_mm: f64,
}

impl CableAccessSpec {
    /// Practical USB-C overmold default: USB-IF `12.35 x 6.5 mm` plus
    /// `0.5 mm`/side clearance, before gasket travel.
    pub const DEFAULT_OVERMOLD_WIDTH_MM: f64 = 13.35;
    /// Practical USB-C overmold default height (mm).
    pub const DEFAULT_OVERMOLD_HEIGHT_MM: f64 = 7.5;

    /// Nominal USB-C cable access (plug nose from the receptacle envelope,
    /// default overmold, nominal seating/recess; Wave 1 verifies exact USB-IF
    /// dims against hardware).
    pub fn usb_c_default() -> Self {
        Self {
            plug_nose_width_mm: 9.0,
            plug_nose_height_mm: 3.5,
            overmold: None,
            seating_offset_mm: 6.5,
            max_recess_mm: 12.0,
        }
    }

    /// Effective overmold envelope (custom override or practical default).
    pub fn effective_overmold_mm(self) -> (f64, f64) {
        match self.overmold {
            Some(spec) => (spec.width_mm, spec.height_mm),
            None => (
                Self::DEFAULT_OVERMOLD_WIDTH_MM,
                Self::DEFAULT_OVERMOLD_HEIGHT_MM,
            ),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        for (value, label) in [
            (self.plug_nose_width_mm, "Cable plug nose width"),
            (self.plug_nose_height_mm, "Cable plug nose height"),
            (self.seating_offset_mm, "Cable seating offset"),
            (self.max_recess_mm, "Cable max recess"),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(format!("{label} must be finite and positive."));
            }
        }
        if let Some(overmold) = self.overmold {
            for (value, label) in [
                (overmold.width_mm, "Cable overmold width"),
                (overmold.height_mm, "Cable overmold height"),
            ] {
                if !value.is_finite() || value <= 0.0 {
                    return Err(format!("{label} must be finite and positive."));
                }
            }
        }
        let (over_w, over_h) = self.effective_overmold_mm();
        if over_w + 1e-9 < self.plug_nose_width_mm || over_h + 1e-9 < self.plug_nose_height_mm {
            return Err("Cable overmold envelope must cover the plug nose envelope.".into());
        }
        Ok(())
    }
}

/// Declarative exterior-access port/actuator interface carried by a component definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortInterface {
    pub id: String,
    pub label: String,
    /// Anchor point on the part's local XY footprint plane (mm).
    pub at: Vec2,
    /// Outward exit direction unit vector in the part's local XY frame.
    pub out: Vec2,
    /// Required opening width perpendicular to `out` (mm, including plug/access clearance).
    pub width: f64,
    /// Bottom elevation relative to the PCB mounting surface (mm).
    pub z_bottom: f64,
    /// Vertical height of the required opening (mm).
    pub height: f64,
    /// Corner fillet radius for stadium/rounded-rect cutouts (0.0 for sharp corners).
    #[serde(default)]
    pub corner_radius: f64,
    /// Optional max reach from anchor to exterior wall (defaults to 18.0 mm when None).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_reach: Option<f64>,
    /// Optional typed USB-C cable access volume (Workstream B1). `None`
    /// preserves legacy receptacle-only openings; Wave 1 sweeps the plug +
    /// overmold corridor and fails safely when it cannot fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cable_access: Option<CableAccessSpec>,
}

/// Copper policy for the keepout emitted with a PCB gasket tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TabKeepoutPolicy {
    /// Mechanical clearance only (routing may use the tab neck).
    MechanicalOnly,
    /// Full electrical + mechanical keepout: KiCad rule areas blocking tracks,
    /// vias, copper pours, and footprints across the flex neck and contact pads.
    #[default]
    ElectricalAndMechanical,
}

/// One Poron/sock contact zone on a gasket tab, in footprint-local XY.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GasketContactZone {
    pub id: String,
    pub points: Vec<Vec2>,
}

/// Declarative PCB gasket-tab interface carried by a component definition.
///
/// `BoardStudio:GasketTab` placements resolve through this metadata: the
/// outline composer unions `material_polygon` into the PCB contour (its
/// `-1.0 mm` root overlap keeps the union watertight) and subtracts
/// `root_relief_cutouts`, while the case compiler builds opposed gasket
/// pockets around `contact_pads`. Arc segments preserve tab tip radii and
/// root-relief ends losslessly. All geometry is footprint-local; `outward_normal`
/// is a unit vector in the same frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MountingTabInterface {
    pub local_id: String,
    pub outward_normal: Vec2,
    pub material_polygon: ExactRing,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub root_relief_cutouts: Vec<ExactRing>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contact_pads: Vec<GasketContactZone>,
    #[serde(default)]
    pub keepout_policy: TabKeepoutPolicy,
}

/// Which enclosure face a [`TopInterface`] targets relative to the part's own
/// mounting side (`Top` = same face as the component, `Bottom` = through the
/// opposite/bottom face for pinholes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TopInterfaceFace {
    #[default]
    Top,
    Bottom,
}

impl TopInterfaceFace {
    pub fn is_top(&self) -> bool {
        matches!(self, Self::Top)
    }
}

/// Recessed ledge a top-side part sits in (displays, acrylic windows).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecessSpec {
    pub depth_mm: f64,
    pub ledge_width_mm: f64,
}

/// Declarative top-face interface carried by a component definition.
///
/// Parallel to [`PortInterface`] for parts the enclosure shell must expose or
/// clear (displays with optional acrylic window ledges, top-actuated switches,
/// bottom pinholes).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopInterface {
    pub id: String,
    pub label: String,
    pub body: Vec<Vec2>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aperture: Option<Vec<Vec2>>,
    pub z_bottom: f64,
    pub height: f64,
    #[serde(default)]
    pub max_proud_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recess: Option<RecessSpec>,
    #[serde(default, skip_serializing_if = "TopInterfaceFace::is_top")]
    pub face: TopInterfaceFace,
}

/// PCB-side socket preset for a paired MCU mounting assembly (Workstream A1).
///
/// Each preset carries a nominal above-board seating datum for the MCU board.
/// Legacy [`SocketKind`] variants keep their exact standoffs; new assemblies
/// derive theirs from the PCB preset so saved Z datums never drift.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum PcbSocketPreset {
    /// Mill-Max 315 series (`315-43-112-41-003000` class, 2.54 mm pitch,
    /// 1.80 mm insulator). The 2.41 mm seating datum is a proposed nominal
    /// pending physical measurement verification.
    MillMax315,
    /// 4.5 mm low-profile machined sockets (thin batteries such as 301230
    /// fit between rows).
    LowProfile45,
    /// Standard 2.54 mm female pin header (paired with a square male pin
    /// header strip and retained plastic carrier).
    FemaleHeader254,
    /// Configurable custom socket assembly with explicit housing height and
    /// seating datum above the PCB surface (mm).
    Custom {
        housing_height_mm: f64,
        seating_datum_mm: f64,
    },
}

impl PcbSocketPreset {
    /// Nominal MCU board seating datum above the PCB mounting surface (mm).
    pub fn seating_datum_mm(self) -> f64 {
        match self {
            Self::MillMax315 => 2.41,
            Self::LowProfile45 => 4.5,
            Self::FemaleHeader254 => 5.0,
            Self::Custom {
                seating_datum_mm, ..
            } => seating_datum_mm.max(0.0),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Self::Custom {
            housing_height_mm,
            seating_datum_mm,
        } = *self
        {
            for (value, label) in [
                (housing_height_mm, "Custom socket housing height"),
                (seating_datum_mm, "Custom socket seating datum"),
            ] {
                if !value.is_finite() || value < 0.0 || value > 30.0 {
                    return Err(format!("{label} must be finite and between 0 and 30 mm."));
                }
            }
        }
        Ok(())
    }
}

/// MCU-side mating pin preset for a paired mounting assembly (Workstream A1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum McuPinPreset {
    /// Individual machined round pins (Mill-Max 3302/3320 or cut 0.6 mm pins).
    MachinedRoundPin,
    /// Bare pins or diode legs.
    BarePin,
    /// Standard square male pin header with retained plastic carrier.
    SquareHeaderPin,
    /// Spring pins.
    SpringPin,
    /// Direct solder (no mating pin; pairs with [`SocketKind::Direct`]).
    DirectSolder,
}

/// Vertical socket standoff under an MCU or plug-in module.
///
/// Legacy variants (`Direct`, `MillMaxLow`, `PinHeader`, `Custom`) keep their
/// exact v10 serialization and Z datums. The paired [`SocketKind::Assembly`]
/// variant adds parametric PCB/pin hardware without changing those values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum SocketKind {
    /// Soldered directly to the PCB (0.0 mm standoff).
    #[default]
    Direct,
    /// Low-profile Mill-Max / spring-pin socket (2.5 mm standoff).
    MillMaxLow,
    /// Standard 2.54 mm female pin header socket (5.0 mm standoff).
    PinHeader,
    /// Custom vertical standoff height above the PCB surface (mm).
    Custom { height_mm: f64 },
    /// Paired PCB socket + MCU mating-pin assembly with an explicit seating
    /// datum. Parametric hardware generation lands in Wave 1; Wave 0 resolves
    /// only the Z datum and validates ranges.
    Assembly {
        pcb: PcbSocketPreset,
        mcu_pin: McuPinPreset,
    },
}

impl SocketKind {
    /// Vertical standoff height above the PCB mounting surface in millimetres.
    pub fn standoff_height_mm(self) -> f64 {
        match self {
            Self::Direct => 0.0,
            Self::MillMaxLow => 2.5,
            Self::PinHeader => 5.0,
            Self::Custom { height_mm } => height_mm.max(0.0),
            Self::Assembly { pcb, .. } => pcb.seating_datum_mm(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match *self {
            Self::Custom { height_mm } => {
                if !height_mm.is_finite() || height_mm < 0.0 || height_mm > 30.0 {
                    return Err(
                        "Custom socket height must be finite and between 0 and 30 mm.".into(),
                    );
                }
                Ok(())
            }
            Self::Assembly { pcb, .. } => pcb.validate(),
            _ => Ok(()),
        }
    }
}

/// Stacks a part vertically above another part on the same board (e.g., a
/// `nice!view` display mounted over a socketed `nice!nano` MCU).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartStackSpec {
    pub parent_part_id: String,
    #[serde(default)]
    pub clearance_z_mm: f64,
}

impl PartStackSpec {
    pub fn validate(&self) -> Result<(), String> {
        if self.parent_part_id.trim().is_empty() {
            return Err("Stacked part must name a non-empty parent part id.".into());
        }
        if !self.clearance_z_mm.is_finite()
            || self.clearance_z_mm < 0.0
            || self.clearance_z_mm > 30.0
        {
            return Err("Stack Z clearance must be finite and between 0 and 30 mm.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExplosionGroup {
    TopShell,
    UpperGasket,
    Plate,
    Pcb,
    LowerGasket,
    BottomShell,
}

impl ExplosionGroup {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopShell => "top-shell",
            Self::UpperGasket => "upper-gasket",
            Self::Plate => "plate",
            Self::Pcb => "pcb",
            Self::LowerGasket => "lower-gasket",
            Self::BottomShell => "bottom-shell",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaseBody {
    pub role: BodyRole,
    #[serde(
        rename = "explosionGroup",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub explosion_group: Option<ExplosionGroup>,
    #[serde(default, skip_serializing_if = "Pose3::is_identity")]
    pub pose: Pose3,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ops: Vec<BodyOp>,
    #[serde(rename = "allowMultiShell", default, skip_serializing_if = "is_false")]
    pub allow_multi_shell: bool,
    pub id: String,
    pub name: String,
    #[serde(rename = "boardId")]
    pub board_id: String,
    pub thickness: f64,
    #[serde(rename = "materialId", skip_serializing_if = "Option::is_none")]
    pub material_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcb_source: Option<CasePcbSource>,
}

impl CaseBody {
    /// Whether this body is a flat switch plate (no hanging enclosure walls).
    ///
    /// Rigid integrated plate frames carry `BodyRole::Plate` with walled
    /// shell or cavity ops, so they behave as a lid shell rather than a flat
    /// sheet.
    pub fn is_flat_plate(&self) -> bool {
        self.role == BodyRole::Plate && !self.plate_has_walls()
    }

    /// Whether this body is a lid-like shell whose walls hang below a top
    /// roof slab (`BodyRole::TopCase`, or `BodyRole::Plate` with walls).
    pub fn is_lid_shell(&self) -> bool {
        match self.role {
            BodyRole::TopCase => true,
            BodyRole::Plate => self.plate_has_walls(),
            _ => false,
        }
    }

    fn plate_has_walls(&self) -> bool {
        self.ops.iter().any(|op| match op {
            BodyOp::SubtractPrism { id, .. } => id.starts_with("cavity:"),
            BodyOp::Extrude { z_min, z_max, .. } => {
                z_max.is_finite()
                    && z_min.is_finite()
                    && self.thickness.is_finite()
                    && (*z_max - *z_min) > self.thickness + 1e-6
            }
            _ => false,
        })
    }

    /// Union of `(z_min, z_max)` across this body's finite stock `BodyOp::Extrude` ops.
    pub fn extrude_z_span(&self) -> Option<(f64, f64)> {
        let mut span: Option<(f64, f64)> = None;
        for op in &self.ops {
            if let BodyOp::Extrude { z_min, z_max, .. } = op
                && z_min.is_finite()
                && z_max.is_finite()
                && z_max > z_min
            {
                span = Some(match span {
                    Some((lo, hi)) => (lo.min(*z_min), hi.max(*z_max)),
                    None => (*z_min, *z_max),
                });
            }
        }
        span
    }

    /// Wall-band height derived from stock `BodyOp::Extrude` ops above the floor/roof
    /// slab thickness (returns `0.0` for flat plates or bodies without extrude stock).
    /// Anchors to `self.z` when finite so tilted shells with pre-extended lower stock
    /// (`z_deepest - 1.0`) do not inflate wall height by the clip margin.
    pub fn wall_height_from_ops(&self) -> f64 {
        if self.is_flat_plate() || !self.thickness.is_finite() || self.thickness < 0.0 {
            return 0.0;
        }
        let Some((lo, hi)) = self.extrude_z_span() else {
            return 0.0;
        };
        let base = self.z.filter(|z| z.is_finite()).unwrap_or(lo);
        (hi - (base + self.thickness)).max(0.0)
    }
}

impl Default for CaseBody {
    fn default() -> Self {
        Self {
            role: BodyRole::default(),
            explosion_group: None,
            pose: Pose3::IDENTITY,
            ops: Vec::new(),
            allow_multi_shell: false,
            id: String::new(),
            name: String::new(),
            board_id: String::new(),
            thickness: 0.0,
            material_id: None,
            z: None,
            pcb_source: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CasePcbSource {
    pub contours: Vec<CasePcbSourceContour>,
    pub slots: Vec<CasePcbSlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drills: Vec<CasePcbDrill>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CasePcbDrill {
    pub id: String,
    pub at: Vec2,
    pub diameter: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CasePcbSourceContour {
    pub id: String,
    pub outer_id: Option<String>,
    pub primitives: Vec<CasePcbSourcePrimitive>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CasePcbSourcePrimitive {
    pub source_id: String,
    pub segment_index: u32,
    pub geometry: MechanicalShape,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_support: Option<CasePcbCircularSupport>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CasePcbCircularSupport {
    pub center: Vec2,
    pub radius_mm: f64,
    pub start_direction: Vec2,
    pub sweep_radians: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CasePcbSlot {
    pub id: String,
    pub geometry: MechanicalShape,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Contour {
    pub points: Vec<Vec2>,
    pub hole: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaseIR {
    pub revision: u64,
    pub body: CaseBody,
    pub contours: Vec<Contour>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaseAssemblyIR {
    pub revision: u64,
    pub bodies: Vec<CaseIR>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreparedCaseIR {
    pub revision: u64,
    pub body: CaseBody,
    pub regions: Vec<PreparedCaseRegion>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreparedCaseRegion {
    pub outer: Vec<Vec2>,
    pub holes: Vec<Vec<Vec2>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreparedCaseAssemblyIR {
    pub revision: u64,
    pub bodies: Vec<PreparedCaseIR>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, to_value};

    #[test]
    fn case_body_round_trips_with_typed_role_and_pcb_source() {
        let legacy = json!({
            "id": "tray", "name": "Tray", "boardId": "main", "role": "bottom-case",
            "thickness": 3.0,
            "pcb_source": {"contours": [], "slots": []}
        });
        let body: CaseBody = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(body.role, BodyRole::BottomCase);
        assert!(body.pcb_source.is_some());
        assert_eq!(to_value(&body).unwrap(), legacy);
        assert_eq!(serde_json::from_value::<CaseBody>(legacy).unwrap(), body);
    }

    #[test]
    fn case_body_distinguishes_flat_plates_and_lid_shells() {
        let flat = CaseBody {
            id: "plate".into(),
            role: BodyRole::Plate,
            thickness: 1.5,
            ..CaseBody::default()
        };
        assert!(flat.is_flat_plate());
        assert!(!flat.is_lid_shell());
        assert_eq!(flat.extrude_z_span(), None);
        assert_eq!(flat.wall_height_from_ops(), 0.0);

        let triangle = [
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 10.0, y: 0.0 },
            Vec2 { x: 10.0, y: 10.0 },
        ];
        let integrated_from_cavity = CaseBody {
            id: "plate".into(),
            role: BodyRole::Plate,
            thickness: 1.5,
            ops: vec![BodyOp::SubtractPrism {
                id: "cavity:0:0".into(),
                ring: ExactRing::from_polygon(&triangle),
                z_min: -4.6,
                z_max: 3.5,
                semantic: None,
            }],
            ..CaseBody::default()
        };
        assert!(!integrated_from_cavity.is_flat_plate());
        assert!(integrated_from_cavity.is_lid_shell());
        assert_eq!(integrated_from_cavity.extrude_z_span(), None);
        assert_eq!(integrated_from_cavity.wall_height_from_ops(), 0.0);

        let integrated_from_ops = CaseBody {
            id: "plate".into(),
            role: BodyRole::Plate,
            thickness: 1.5,
            z: Some(-4.6),
            ops: vec![BodyOp::Extrude {
                id: "shell-stock:0".into(),
                outer: ExactRing::from_polygon(&triangle),
                holes: vec![],
                z_min: -4.6,
                z_max: 5.0,
                semantic: None,
            }],
            ..CaseBody::default()
        };
        assert!(!integrated_from_ops.is_flat_plate());
        assert!(integrated_from_ops.is_lid_shell());
        assert_eq!(integrated_from_ops.extrude_z_span(), Some((-4.6, 5.0)));
        assert!((integrated_from_ops.wall_height_from_ops() - 8.1).abs() < 1e-9);

        let tilted_preextended = CaseBody {
            id: "bottom".into(),
            role: BodyRole::BottomCase,
            thickness: 2.0,
            z: Some(-5.0),
            ops: vec![BodyOp::Extrude {
                id: "shell-stock:0".into(),
                outer: ExactRing::from_polygon(&triangle),
                holes: vec![],
                z_min: -6.0,
                z_max: 3.0,
                semantic: None,
            }],
            ..CaseBody::default()
        };
        assert_eq!(tilted_preextended.extrude_z_span(), Some((-6.0, 3.0)));
        assert!((tilted_preextended.wall_height_from_ops() - 6.0).abs() < 1e-9);

        let top_case = CaseBody {
            id: "top-case".into(),
            role: BodyRole::TopCase,
            thickness: 2.0,
            ..CaseBody::default()
        };
        assert!(!top_case.is_flat_plate());
        assert!(top_case.is_lid_shell());
    }

    #[test]
    fn missing_role_fails_instead_of_defaulting_to_plate() {
        // Post-cutover documents must carry a typed `role`: a missing field
        // is a hard deserialization error, never a silent `Plate` fallback.
        // `kind` and legacy `wallHeight` stay ignored unknown fields.
        let legacy = json!({
            "id": "old", "name": "Old", "boardId": "main", "kind": "tray",
            "thickness": 2.0,
            "wallHeight": 12.0, "z": 0.0
        });
        let error = serde_json::from_value::<CaseBody>(legacy).unwrap_err();
        assert!(
            error.to_string().contains("missing field `role`"),
            "omitted role must fail explicitly, got {error}"
        );
    }

    #[test]
    fn legacy_socket_kinds_round_trip_bit_identically() {
        // Wave 0 v10 gate: legacy Direct/MillMaxLow/PinHeader/Custom keep
        // exact serialization and Z datums; new Assembly adds no fields here.
        let cases = [
            (json!({"kind": "direct"}), SocketKind::Direct, 0.0),
            (json!({"kind": "mill-max-low"}), SocketKind::MillMaxLow, 2.5),
            (json!({"kind": "pin-header"}), SocketKind::PinHeader, 5.0),
            (
                json!({"kind": "custom", "heightMm": 3.5}),
                SocketKind::Custom { height_mm: 3.5 },
                3.5,
            ),
        ];
        for (wire, expected, standoff) in cases {
            let parsed: SocketKind = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(parsed, expected);
            parsed.validate().unwrap();
            assert_eq!(parsed.standoff_height_mm(), standoff);
            assert_eq!(to_value(parsed).unwrap(), wire);
        }
    }

    #[test]
    fn socket_assembly_derives_seating_datum_and_validates() {
        let cases = [
            (PcbSocketPreset::MillMax315, 2.41),
            (PcbSocketPreset::LowProfile45, 4.5),
            (PcbSocketPreset::FemaleHeader254, 5.0),
            (
                PcbSocketPreset::Custom {
                    housing_height_mm: 4.0,
                    seating_datum_mm: 3.2,
                },
                3.2,
            ),
        ];
        for (pcb, datum) in cases {
            let assembly = SocketKind::Assembly {
                pcb,
                mcu_pin: McuPinPreset::MachinedRoundPin,
            };
            assembly.validate().unwrap();
            assert_eq!(assembly.standoff_height_mm(), datum);
            let wire = to_value(assembly).unwrap();
            assert_eq!(wire["kind"], "assembly");
            assert_eq!(
                serde_json::from_value::<SocketKind>(wire).unwrap(),
                assembly
            );
        }
        let bad = SocketKind::Assembly {
            pcb: PcbSocketPreset::Custom {
                housing_height_mm: f64::NAN,
                seating_datum_mm: 2.0,
            },
            mcu_pin: McuPinPreset::BarePin,
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn legacy_port_interface_omits_cable_access() {
        // Wave 0 v10 gate: interfaces without `cableAccess` parse to `None`
        // and serialize without the key.
        let legacy = json!({
            "id": "usb-c", "label": "USB-C",
            "at": {"x": 0.0, "y": 16.51}, "out": {"x": 0.0, "y": 1.0},
            "width": 9.0, "zBottom": 1.5, "height": 4.5, "cornerRadius": 1.2,
        });
        let parsed: PortInterface = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(parsed.cable_access, None);
        assert_eq!(to_value(&parsed).unwrap(), legacy);

        let mut with_cable = parsed.clone();
        with_cable.cable_access = Some(CableAccessSpec::usb_c_default());
        with_cable
            .cable_access
            .as_ref()
            .unwrap()
            .validate()
            .unwrap();
        let wire = to_value(&with_cable).unwrap();
        assert!(wire.get("cableAccess").is_some());
        assert_eq!(
            serde_json::from_value::<PortInterface>(wire).unwrap(),
            with_cable
        );

        let mut bad = CableAccessSpec::usb_c_default();
        bad.plug_nose_width_mm = 20.0;
        assert!(bad.validate().is_err());
    }
}
