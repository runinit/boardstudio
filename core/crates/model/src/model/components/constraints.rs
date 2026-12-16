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
    Offset {
        id: String,
        #[serde(rename = "sourcePartId")]
        source_part_id: String,
        #[serde(rename = "targetPartId")]
        target_part_id: String,
        offset: Vec2,
        rotation: f64,
    },
    /// Like `Offset`, but `offset` runs along the source part's own axes, so a target
    /// held to a turning source keeps its pose in the source's frame. See ADR-0011.
    PartOffset {
        id: String,
        #[serde(rename = "sourcePartId")]
        source_part_id: String,
        #[serde(rename = "targetPartId")]
        target_part_id: String,
        offset: Vec2,
        rotation: f64,
    },
    Mirror {
        id: String,
        #[serde(rename = "sourcePartId")]
        source_part_id: String,
        #[serde(rename = "targetPartId")]
        target_part_id: String,
        axis: MirrorAxis,
        coordinate: f64,
    },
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
    /// An offset constraint whose numbers run along `axes`: `Board` builds `offset`, `Part`
    /// builds `part-offset`.
    pub fn offset(
        axes: OffsetAxes,
        id: String,
        source_part_id: String,
        target_part_id: String,
        offset: Vec2,
        rotation: f64,
    ) -> Self {
        match axes {
            OffsetAxes::Board => Self::Offset {
                id,
                source_part_id,
                target_part_id,
                offset,
                rotation,
            },
            OffsetAxes::Part => Self::PartOffset {
                id,
                source_part_id,
                target_part_id,
                offset,
                rotation,
            },
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Offset { id, .. }
            | Self::PartOffset { id, .. }
            | Self::Mirror { id, .. }
            | Self::Framed { id, .. } => id,
        }
    }

    pub fn source(&self) -> &str {
        match self {
            Self::Offset { source_part_id, .. }
            | Self::PartOffset { source_part_id, .. }
            | Self::Mirror { source_part_id, .. } => source_part_id,
            Self::Framed { source, .. } => source.visible_part_id(),
        }
    }

    pub fn target(&self) -> &str {
        match self {
            Self::Offset { target_part_id, .. }
            | Self::PartOffset { target_part_id, .. }
            | Self::Mirror { target_part_id, .. } => target_part_id,
            Self::Framed { target, .. } => target.visible_part_id(),
        }
    }

    /// Whether this reflects across a coordinate rather than offsetting.
    pub fn is_mirror(&self) -> bool {
        matches!(
            self,
            Self::Mirror { .. }
                | Self::Framed {
                    relation: ConstraintRelation::MirrorLine { .. },
                    ..
                }
        )
    }

    /// The axes an offset constraint runs along, or `None` for a mirror.
    pub fn offset_axes(&self) -> Option<OffsetAxes> {
        match self {
            Self::Offset { .. } => Some(OffsetAxes::Board),
            Self::PartOffset { .. } => Some(OffsetAxes::Part),
            Self::Framed {
                relation: ConstraintRelation::Offset { .. },
                ..
            } => Some(OffsetAxes::Board),
            Self::Framed {
                relation: ConstraintRelation::PartOffset { .. },
                ..
            } => Some(OffsetAxes::Part),
            Self::Mirror { .. }
            | Self::Framed {
                relation: ConstraintRelation::MirrorLine { .. },
                ..
            } => None,
        }
    }

    /// The offset and turn an offset constraint stores, whichever axes they run along, or
    /// `None` for a mirror.
    pub fn offset_numbers(&self) -> Option<(Vec2, f64)> {
        match self {
            Self::Offset {
                offset, rotation, ..
            }
            | Self::PartOffset {
                offset, rotation, ..
            }
            | Self::Framed {
                relation: ConstraintRelation::Offset { offset, rotation },
                ..
            }
            | Self::Framed {
                relation: ConstraintRelation::PartOffset { offset, rotation },
                ..
            } => Some((*offset, *rotation)),
            Self::Mirror { .. }
            | Self::Framed {
                relation: ConstraintRelation::MirrorLine { .. },
                ..
            } => None,
        }
    }

    /// Whether every stored number is finite.
    pub fn is_finite(&self) -> bool {
        match self {
            Self::Offset {
                offset, rotation, ..
            }
            | Self::PartOffset {
                offset, rotation, ..
            } => offset.x.is_finite() && offset.y.is_finite() && rotation.is_finite(),
            Self::Mirror { coordinate, .. } => coordinate.is_finite(),
            Self::Framed { relation, .. } => relation.is_finite(),
        }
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
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OffsetAxes {
    Board,
    Part,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MirrorAxis {
    Vertical,
    Horizontal,
}
