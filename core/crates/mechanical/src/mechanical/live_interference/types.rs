use super::super::keepouts::KeepoutKind;
use crate::model::*;
use boardstudio_model::mechanical::change::MechanicalMountCollection;

/// One retained keepout in a snapshot.
#[derive(Clone, Debug)]
pub(super) struct SnapshotKeepout {
    pub(super) owner: String,
    pub(super) kind: KeepoutKind,
    pub(super) points: Vec<Vec2>,
    pub(super) bounds: (Vec2, Vec2),
    pub(super) circle: Option<(Vec2, f64)>,
    pub(super) z_range: (f64, f64),
    pub(super) courtyard_only: bool,
}

/// Maximum number of interference hits returned per `evaluate_drag` call,
/// sorted worst-first by `deficit_mm`.
pub const MAX_LIVE_HITS: usize = 8;

/// Support end gap; mirrors `gasket::internal::TAB_MARGIN`.
pub(super) const SUPPORT_END_GAP_MM: f64 = 0.5;

/// Built once at gesture Start (or first hover) and reused for every frame.
#[derive(Clone, Debug, Default)]
pub struct LiveClearanceSnapshot {
    pub(super) keepouts: Vec<SnapshotKeepout>,
    pub(super) base_rings: Vec<Contour>,
    pub(super) outer: Vec<Contour>,
    pub(super) holes: Vec<Vec<Vec2>>,
    pub(super) supports: Vec<MechanicalGasketSupport>,
    pub(super) tracks: Vec<MechanicalGasketTrack>,
    pub(super) mounts: Vec<(Mount, MechanicalMountCollection)>,
    pub(super) battery: Option<MechanicalBattery>,
    pub(super) clearance: f64,
    pub(super) gasket_pad_inner: f64,
    pub(super) gasket_upper_z: Option<(f64, f64)>,
    /// Compiled gasket style (`None` for non-gasket architectures).
    pub(super) gasket_style: Option<GasketStyle>,
    /// Compiled tadpole stem Z band and explosion group, recovered from the
    /// `gasket:{id}:tadpole-stem` body.
    pub(super) gasket_tadpole_stem: Option<((f64, f64), ExplosionGroup)>,
    pub(super) minimum_wall: f64,
    pub(super) settings_tolerance: f64,
    pub(super) pcb_bottom: f64,
    pub(super) plate_bottom: f64,
    pub(super) suspension_top: f64,
    pub(super) stack_range: (f64, f64),
    pub(super) travel_down: f64,
    pub(super) travel_up: f64,
    pub(super) travel_tolerance: f64,
    pub(super) tray_driver_radius: Option<f64>,
}

/// Classification of the obstacle blocking a dragged item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveBlockerKind {
    /// Switch housing or switch cutout.
    Switch,
    /// Hotswap socket body / clearance.
    HotswapSocket,
    /// MCU, display, or any component/module body.
    Component,
    /// Stabilizer footprint / wire zone.
    Stabilizer,
    /// Battery or cable corridor.
    Battery,
    /// Port access corridor or shell opening.
    Port,
    /// Outer wall, corner radius zone, or cavity wall.
    CaseWall,
    /// Suspension, closure, or tray-standoff mount.
    SiblingMount,
    /// Sibling gasket support or PCB/plate tab.
    SiblingGasket,
    /// Keycap envelope (for targets reaching the plate-top band).
    KeycapEnvelope,
}

/// World-space anchor for the interference marker / viewport callout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkerPose {
    pub at: Vec2,
    pub z: f64,
}

/// Single interference or clearance-shortfall hit produced by `evaluate_drag`.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveInterference {
    pub target_id: String,
    pub blocker_id: String,
    pub kind: LiveBlockerKind,
    /// `> 0`: overlap / shortfall depth in mm (red). `<= 0` with `near == true`:
    /// inside required clearance but not yet touching (amber); magnitude is the
    /// remaining gap.
    pub deficit_mm: f64,
    pub near: bool,
    pub marker_pose: MarkerPose,
}

/// Pending dragged geometry evaluated against a `LiveClearanceSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub enum DragTarget {
    GasketSupport {
        support: MechanicalGasketSupport,
    },
    GasketTab {
        tab_id: String,
        outline: Vec<Vec2>,
        z: (f64, f64),
    },
    Mount {
        mount: Mount,
        collection: MechanicalMountCollection,
    },
    Port {
        opening_id: String,
        points: Vec<Vec2>,
        z: (f64, f64),
    },
    Battery {
        battery: MechanicalBattery,
    },
    Component {
        part_id: String,
        footprint: Vec<Vec2>,
        z: (f64, f64),
    },
}

pub(super) fn sanitized(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

pub(super) fn mount_top(
    snapshot: &LiveClearanceSnapshot,
    mount: &Mount,
    collection: MechanicalMountCollection,
) -> f64 {
    match collection {
        MechanicalMountCollection::Closure => snapshot.plate_bottom,
        MechanicalMountCollection::Suspension => {
            if mount
                .id
                .starts_with(crate::mechanical::placement::MOUNT_PROPOSAL_PREFIX)
            {
                snapshot.plate_bottom
            } else {
                snapshot.suspension_top
            }
        }
    }
}
