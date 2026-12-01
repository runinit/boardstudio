//! Exact-shell lowering shared by the two-piece and sculpting compilers.
use crate::model::*;
use std::collections::BTreeMap;

/// Lower legacy [`CaseFeature`]s to exact-shell [`BodyOp`]s.
///
/// Shared by `two_piece::lower_pending_exact_shells` and `sculpting::ensure_ops_shell` so
/// `SupportPrism`, `RoundSeat`, and `ConicalSeat` lower identically everywhere.
/// Returns an explicit error naming the first feature that cannot lower instead
/// of silently dropping it. Equal-diameter conical seats lower to cylinders.
pub(super) fn lower_legacy_features_to_ops(
    features: &[CaseFeature],
    semantics: &mut BTreeMap<String, FeatureSemantic>,
    ops: &mut Vec<BodyOp>,
) -> Result<(), String> {
    for feature in features {
        match feature {
            CaseFeature::RoundSeat {
                id,
                at,
                z,
                height,
                diameter,
            } => {
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (round-seat) has an invalid Z span ({z} + {height})."
                    ));
                }
                if !diameter.is_finite() || *diameter <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (round-seat) has an invalid diameter ({diameter})."
                    ));
                }
                ops.push(BodyOp::SubtractCylinder {
                    semantic: semantics.remove(id),
                    id: format!("{id}:{}", ops.len()),
                    at: *at,
                    radius: diameter / 2.0,
                    z_min: *z,
                    z_max: z + height,
                });
            }
            CaseFeature::ConicalSeat {
                id,
                at,
                z,
                height,
                diameter,
                end_diameter,
            } => {
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (conical-seat) has an invalid Z span ({z} + {height})."
                    ));
                }
                if !diameter.is_finite()
                    || !end_diameter.is_finite()
                    || *diameter <= 0.0
                    || *end_diameter <= 0.0
                {
                    return Err(format!(
                        "Feature '{id}' (conical-seat) has invalid diameters \
                         ({diameter} -> {end_diameter})."
                    ));
                }
                // `diameter` is the bore at `z`, `end_diameter` at `z + height`.
                let semantic = semantics.remove(id);
                let op_id = format!("{id}:{}", ops.len());
                if diameter == end_diameter {
                    ops.push(BodyOp::SubtractCylinder {
                        id: op_id,
                        at: *at,
                        radius: diameter / 2.0,
                        z_min: *z,
                        z_max: z + height,
                        semantic,
                    });
                } else {
                    ops.push(BodyOp::SubtractCone {
                        id: op_id,
                        at: *at,
                        r_bottom: diameter / 2.0,
                        r_top: end_diameter / 2.0,
                        z_min: *z,
                        z_max: z + height,
                        semantic,
                    });
                }
            }
            CaseFeature::SupportPrism {
                id,
                points,
                z,
                height,
            } => {
                if points.len() < 3 {
                    return Err(format!(
                        "Feature '{id}' (support-prism) needs at least 3 ring points."
                    ));
                }
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (support-prism) has an invalid Z span ({z} + {height})."
                    ));
                }
                ops.push(BodyOp::UnionPrism {
                    semantic: semantics.remove(id),
                    id: format!("{id}:{}", ops.len()),
                    ring: ExactRing::from_polygon(points),
                    z_min: *z,
                    z_max: z + height,
                    allow_exterior: false,
                });
            }
        }
    }
    Ok(())
}
