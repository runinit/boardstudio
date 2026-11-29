//! Dimensional limits for the versioned JLCPCB capability profiles.

use crate::model::{BodyOp, CaseBody, FeatureSemantic, ManufacturingProcessProfile, Vec3};
use std::f64::consts::FRAC_1_SQRT_2;

#[derive(Clone, Copy)]
pub(crate) struct Minimum(pub(crate) f64, pub(super) f64);

#[derive(Clone, Copy)]
pub(super) struct PocketTool {
    pub(super) radius: Minimum,
    pub(super) depth_to_radius: f64,
}

pub(crate) struct RoutedSlot {
    pub(crate) min_width: f64,
    pub(super) corner_radius: Minimum,
}

pub(crate) struct DfmRuleSet {
    pub(crate) min_wall: Option<Minimum>,
    pub(super) min_floor: Minimum,
    pub(crate) min_pocket_floor: Minimum,
    pub(crate) min_web: Minimum,
    pub(crate) min_hole: Minimum,
    pub(crate) boss_radial_wall: Option<(f64, f64)>,
    pub(crate) routed_slot: Option<RoutedSlot>,
    pub(super) pocket_tool: Option<PocketTool>,
}

impl DfmRuleSet {
    pub(crate) fn for_profile(profile: ManufacturingProcessProfile) -> Self {
        use ManufacturingProcessProfile::*;
        let (wall, floor, web, hole, boss, tool) = match profile {
            Jlc3dpFdm => (
                Some(Minimum(0.8, 1.2)),
                Minimum(0.8, 1.2),
                Minimum(0.8, 1.2),
                Minimum(1.0, 1.5),
                Some((1.2, 1.6)),
                None,
            ),
            Jlc3dpSla => (
                Some(Minimum(0.8, 1.0)),
                Minimum(0.8, 1.0),
                Minimum(0.6, 0.8),
                Minimum(0.8, 1.0),
                Some((1.0, 1.2)),
                None,
            ),
            Jlc3dpMjfSls => (
                Some(Minimum(0.8, 1.0)),
                Minimum(0.8, 1.0),
                Minimum(0.6, 0.8),
                Minimum(1.0, 1.5),
                Some((1.0, 1.4)),
                None,
            ),
            JlcCncMetal => (
                Some(Minimum(0.8, 1.0)),
                Minimum(0.8, 1.0),
                Minimum(0.8, 1.0),
                Minimum(1.0, 1.5),
                Some((1.0, 1.0)),
                Some(PocketTool {
                    radius: Minimum(1.0, 1.5),
                    depth_to_radius: 6.0,
                }),
            ),
            JlcCncPlastic => (
                Some(Minimum(1.2, 1.5)),
                Minimum(1.2, 1.5),
                Minimum(1.2, 1.5),
                Minimum(1.2, 1.5),
                Some((1.5, 1.5)),
                Some(PocketTool {
                    radius: Minimum(1.5, 2.0),
                    depth_to_radius: 4.0,
                }),
            ),
            JlcPcbFr4 => (
                None,
                Minimum(0.8, 1.6),
                Minimum(1.0, 1.2),
                Minimum(0.5, 0.5),
                None,
                None,
            ),
        };
        Self {
            min_wall: wall,
            min_floor: floor,
            min_pocket_floor: floor,
            min_web: web,
            min_hole: hole,
            boss_radial_wall: boss,
            routed_slot: (profile == JlcPcbFr4).then_some(RoutedSlot {
                min_width: 1.0,
                corner_radius: Minimum(0.5, 0.8),
            }),
            pocket_tool: tool,
        }
    }
}

fn normalized_z(axis: Vec3) -> Option<f64> {
    let norm = (axis.x * axis.x + axis.y * axis.y + axis.z * axis.z).sqrt();
    (norm.is_finite() && norm > 1e-9).then(|| axis.z / norm)
}

/// Horizontal/angled cross-bores or oblique bevels and typing wedges need
/// multi-setup fixturing or 5-axis CNC machining.
pub(super) fn requires_multi_setup(body: &CaseBody) -> bool {
    if body.feature_semantics.values().any(|semantic| {
        matches!(
            semantic,
            FeatureSemantic::CrossBore | FeatureSemantic::TypingWedge
        )
    }) {
        return true;
    }
    body.ops.iter().any(|op| match op {
        BodyOp::CrossBore { axis, .. } => normalized_z(*axis).is_some_and(|az| az.abs() < 0.99),
        BodyOp::ClipPlane { normal, .. } => {
            normalized_z(*normal).is_some_and(|nz| nz.abs() > 0.001 && nz.abs() < 0.999)
        }
        _ => false,
    })
}

/// Downward-facing clip planes steeper than 45 degrees from vertical (a flat
/// downward ceiling has `normal.z = -1`, so the overhang band is
/// `normal.z < -1/sqrt(2)`) and large horizontal bores need print support or
/// reorientation on the build plate.
pub(super) fn requires_print_support(body: &CaseBody) -> bool {
    body.ops.iter().any(|op| match op {
        BodyOp::ClipPlane { normal, .. } => {
            normalized_z(*normal).is_some_and(|nz| nz < -FRAC_1_SQRT_2)
        }
        BodyOp::CrossBore { axis, radius, .. } => {
            normalized_z(*axis).is_some_and(|az| az.abs() < 0.99) && *radius * 2.0 > 4.0
        }
        _ => false,
    })
}
