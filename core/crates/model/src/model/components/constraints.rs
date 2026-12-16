use boardstudio_contracts::Vec2;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ConstraintEndpoint {
    Part {
        #[serde(rename = "partId")]
        part_id: String,
    },
    LinkedMirror {
        #[serde(rename = "pairId")]
        pair_id: String,
        #[serde(rename = "sourcePartId")]
        source_part_id: String,
        #[serde(rename = "mirrorPartId")]
        mirror_part_id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ConstraintRelation {
    /// `offset` is a vector along the board's axes, added to the source position.
    Offset { offset: Vec2, rotation: f64 },
    /// `offset` runs along the source's own axes (ADR-0011).
    PartOffset { offset: Vec2, rotation: f64 },
    /// Reflection across a line with a point on it and its tangent direction in degrees.
    MirrorLine { at: Vec2, angle: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Constraint {
    Framed {
        id: String,
        source: ConstraintEndpoint,
        target: ConstraintEndpoint,
        relation: ConstraintRelation,
    },
}

impl ConstraintEndpoint {
    /// The part id the author sees: the part itself, or the derived mirror half
    /// of a linked endpoint.
    pub fn visible_part_id(&self) -> &str {
        match self {
            Self::Part { part_id } => part_id,
            Self::LinkedMirror { mirror_part_id, .. } => mirror_part_id,
        }
    }
}

impl Constraint {
    /// An offset constraint whose numbers run along `axes`: `Board` builds an `offset`
    /// relation, `Part` builds a `part-offset` relation.
    pub fn offset(
        axes: OffsetAxes,
        id: String,
        source: ConstraintEndpoint,
        target: ConstraintEndpoint,
        offset: Vec2,
        rotation: f64,
    ) -> Self {
        let relation = match axes {
            OffsetAxes::Board => ConstraintRelation::Offset { offset, rotation },
            OffsetAxes::Part => ConstraintRelation::PartOffset { offset, rotation },
        };
        Self::Framed {
            id,
            source,
            target,
            relation,
        }
    }

    pub fn id(&self) -> &str {
        let Self::Framed { id, .. } = self;
        id
    }

    pub fn source(&self) -> &str {
        let Self::Framed { source, .. } = self;
        source.visible_part_id()
    }

    pub fn target(&self) -> &str {
        let Self::Framed { target, .. } = self;
        target.visible_part_id()
    }

    /// Whether this reflects across a line rather than offsetting.
    pub fn is_mirror(&self) -> bool {
        let Self::Framed { relation, .. } = self;
        matches!(relation, ConstraintRelation::MirrorLine { .. })
    }

    /// The axes an offset constraint runs along, or `None` for a mirror.
    pub fn offset_axes(&self) -> Option<OffsetAxes> {
        let Self::Framed { relation, .. } = self;
        match relation {
            ConstraintRelation::Offset { .. } => Some(OffsetAxes::Board),
            ConstraintRelation::PartOffset { .. } => Some(OffsetAxes::Part),
            ConstraintRelation::MirrorLine { .. } => None,
        }
    }

    /// The offset and turn an offset constraint stores, whichever axes they run along, or
    /// `None` for a mirror.
    pub fn offset_numbers(&self) -> Option<(Vec2, f64)> {
        let Self::Framed { relation, .. } = self;
        match relation {
            ConstraintRelation::Offset { offset, rotation }
            | ConstraintRelation::PartOffset { offset, rotation } => Some((*offset, *rotation)),
            ConstraintRelation::MirrorLine { .. } => None,
        }
    }

    /// Whether every stored number is finite.
    pub fn is_finite(&self) -> bool {
        let Self::Framed { relation, .. } = self;
        relation.is_finite()
    }
}

impl ConstraintRelation {
    fn is_finite(&self) -> bool {
        match self {
            Self::Offset { offset, rotation } | Self::PartOffset { offset, rotation } => {
                offset.x.is_finite() && offset.y.is_finite() && rotation.is_finite()
            }
            Self::MirrorLine { at, angle } => {
                at.x.is_finite() && at.y.is_finite() && angle.is_finite()
            }
        }
    }
}

/// The axes an offset constraint's offset runs along: `Board` is `offset`, `Part` is
/// `part-offset`. See ADR-0011.
/// The axes an offset constraint's numbers run along: `Board` is `offset`, `Part` is
/// `part-offset`. See ADR-0011. Mirrors are always `MirrorLine` relations.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OffsetAxes {
    Board,
    Part,
}
