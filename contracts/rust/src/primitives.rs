use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    /// Returns `true` if both coordinates are finite (`!NaN` and `!±∞`).
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Front,
    Back,
}

/// Largest coordinate magnitude, in mm, that Core produces and the CAD kernel accepts.
pub const MAX_COORDINATE_MM: f64 = 1_000_000.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalDrillShape {
    Circle,
    Oval,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum MechanicalShape {
    Line {
        start: Vec2,
        end: Vec2,
        width: Option<f64>,
    },
    Arc {
        start: Vec2,
        mid: Option<Vec2>,
        end: Vec2,
        angle_degrees: Option<f64>,
        width: Option<f64>,
    },
    Circle {
        center: Vec2,
        end: Vec2,
        width: Option<f64>,
    },
    Rectangle {
        start: Vec2,
        end: Vec2,
        width: Option<f64>,
    },
    Polygon {
        points: Vec<Vec2>,
        width: Option<f64>,
    },
    Drill {
        at: Vec2,
        size: Vec2,
        offset: Vec2,
        rotation_degrees: f64,
        shape: MechanicalDrillShape,
        plated: Option<bool>,
    },
}
