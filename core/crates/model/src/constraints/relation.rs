use crate::model::{Pose2, Vec2};

pub use crate::model::ConstraintRelation;

/// A directional relation evaluated between the source and target endpoint views.
impl ConstraintRelation {
    pub fn apply(&self, source: Pose2) -> Result<Pose2, String> {
        self.validate()?;
        validate_pose(source)?;

        let result = match self {
            Self::Offset { offset, rotation } => Pose2 {
                at: Vec2 {
                    x: source.at.x + offset.x,
                    y: source.at.y + offset.y,
                },
                rotation: source.rotation + rotation,
            },
            Self::PartOffset { offset, rotation } => super::follow_pose(
                source,
                Pose2 {
                    at: *offset,
                    rotation: *rotation,
                },
            ),
            // Axis-aligned lines keep the stored solver's arithmetic exactly.
            Self::MirrorLine { at, angle } if *angle == 90.0 => Pose2 {
                at: Vec2 {
                    x: 2.0 * at.x - source.at.x,
                    y: source.at.y,
                },
                rotation: 180.0 - source.rotation,
            },
            Self::MirrorLine { at, angle } if *angle == 0.0 => Pose2 {
                at: Vec2 {
                    x: source.at.x,
                    y: 2.0 * at.y - source.at.y,
                },
                rotation: -source.rotation,
            },
            Self::MirrorLine { at, angle } => {
                let tangent = angle.to_radians();
                let (sin, cos) = tangent.sin_cos();
                let normal_x = -sin;
                let normal_y = cos;
                let from_anchor_x = source.at.x - at.x;
                let from_anchor_y = source.at.y - at.y;
                let signed_distance = normal_x * from_anchor_x + normal_y * from_anchor_y;
                Pose2 {
                    at: Vec2 {
                        x: source.at.x - 2.0 * normal_x * signed_distance,
                        y: source.at.y - 2.0 * normal_y * signed_distance,
                    },
                    rotation: 2.0 * angle - source.rotation,
                }
            }
        };

        validate_pose(result)?;
        Ok(result)
    }

    pub fn validate(&self) -> Result<(), String> {
        let finite = match self {
            Self::Offset { offset, rotation } | Self::PartOffset { offset, rotation } => {
                offset.x.is_finite() && offset.y.is_finite() && rotation.is_finite()
            }
            Self::MirrorLine { at, angle } => {
                at.x.is_finite() && at.y.is_finite() && angle.is_finite()
            }
        };
        if finite {
            Ok(())
        } else {
            Err("Constraint relation contains a non-finite value".into())
        }
    }
}

fn validate_pose(pose: Pose2) -> Result<(), String> {
    if pose.at.x.is_finite() && pose.at.y.is_finite() && pose.rotation.is_finite() {
        Ok(())
    } else {
        Err("Constraint relation received or produced a non-finite pose".into())
    }
}
