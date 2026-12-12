use crate::model::*;
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub struct ZSpan {
    pub low: f64,
    pub high: f64,
}

impl ZSpan {
    pub(super) fn new(low: f64, high: f64) -> Self {
        Self { low, high }
    }

    pub fn contains(self, z: f64) -> bool {
        self.low < z && z < self.high
    }
}

pub struct Cavity<'a> {
    pub points: Cow<'a, [Vec2]>,
    pub span: ZSpan,
    pub corner_radius: Option<f64>,
}

#[derive(Clone, Copy)]
pub struct RoundSection {
    pub diameter: f64,
    pub span: ZSpan,
}

pub struct MountDetail<'a> {
    pub id: &'a str,
    pub at: Vec2,
    pub bore: Option<RoundSection>,
    pub boss: Option<RoundSection>,
}

pub enum OpFeatureKind<'a> {
    RoundSeat {
        at: Vec2,
        z: f64,
        height: f64,
        diameter: f64,
    },
    ConicalSeat {
        at: Vec2,
        z: f64,
        height: f64,
        diameter: f64,
        end_diameter: f64,
    },
    SupportPrism {
        points: Vec<Vec2>,
        z: f64,
        height: f64,
    },
    PrismPocket {
        ring: &'a ExactRing,
        z: f64,
        height: f64,
    },
}

pub struct OpFeatureDetail<'a> {
    pub id: &'a str,
    pub kind: OpFeatureKind<'a>,
    pub semantic: Option<FeatureSemantic>,
}

pub struct OpeningDetail<'a> {
    pub opening: Cow<'a, CaseOpening>,
    pub semantic: Option<FeatureSemantic>,
}

pub struct RegionDetails<'a> {
    pub outer: Cow<'a, [Vec2]>,
    pub holes: Cow<'a, [Vec<Vec2>]>,
    pub cavities: Vec<Cavity<'a>>,
    pub mounts: Vec<MountDetail<'a>>,
}

/// A through-drill for a mount, read from a `hole:` [`BodyOp::SubtractCylinder`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MountDrill<'a> {
    /// Mount id without the `hole:` op prefix.
    pub id: &'a str,
    pub at: Vec2,
    pub diameter: f64,
}
