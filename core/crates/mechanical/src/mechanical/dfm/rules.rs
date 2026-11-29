//! Dimensional limits for the versioned JLCPCB capability profiles.

use crate::model::ManufacturingProcessProfile;

#[derive(Clone, Copy)]
pub(crate) struct Minimum(pub(crate) f64, pub(super) f64);

#[derive(Clone, Copy)]
pub(super) struct PocketTool {
    pub(super) radius: Minimum,
    pub(super) depth_to_radius: f64,
}

pub(crate) struct RoutedSlot {
    pub(crate) min_width: f64,
    pub(crate) tolerance: f64,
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
                tolerance: 0.2,
                corner_radius: Minimum(0.5, 0.8),
            }),
            pocket_tool: tool,
        }
    }
}
