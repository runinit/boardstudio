use super::super::keepouts::KeepoutKind;
use crate::mechanical::tilt::SlopedUnderside;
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

/// Magnetic-closure blocker ids shared by the live evaluator, the placement
/// draft, and UI attribution.
pub const BLOCKER_RAIL_LENGTH: &str = "rail-length";
pub const BLOCKER_RAIL_RUN: &str = "rail-run";
pub const BLOCKER_RAIL_DISCS: &str = "rail-discs";
pub const BLOCKER_POCKET_FLOOR: &str = "pocket-floor";
pub const BLOCKER_POCKET_ROOF: &str = "pocket-roof";
pub const BLOCKER_CLOSURE_SITE: &str = "closure-site";
pub const BLOCKER_CASE_HOLE: &str = "case-hole";

/// Human label for a `LiveBlockerKind::MagneticFit` blocker id.
pub fn magnetic_fit_label(blocker_id: &str) -> &'static str {
    match blocker_id {
        BLOCKER_RAIL_LENGTH => "minimum magnetic rail length",
        BLOCKER_RAIL_RUN => "straight perimeter run",
        BLOCKER_RAIL_DISCS => "circular disc pocket fit",
        BLOCKER_POCKET_FLOOR => "blind pocket floor",
        BLOCKER_POCKET_ROOF => "blind pocket roof",
        _ => "magnetic closure fit",
    }
}

/// Human label for a `LiveBlockerKind::CaseWall` blocker id.
pub fn case_wall_label(blocker_id: &str) -> &'static str {
    match blocker_id {
        BLOCKER_CASE_HOLE => "cutout",
        BLOCKER_CLOSURE_SITE => "closure site",
        _ => "case wall",
    }
}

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
    pub(super) magnetic_rails: Vec<ResolvedMagneticRail>,
    pub(super) closure_spec: Option<CaseClosureSpec>,
    pub(super) magnetic_shell: Option<MagneticShell>,
    /// Compiler-published eligible gasket closure sites (screws or magnets).
    pub(super) closure_sites: Vec<MechanicalClosureSite>,
    pub(super) mounts: Vec<(Mount, MechanicalMountCollection)>,
    /// Typed case region of each region-bound closure mount, keyed by mount id.
    /// Hand-added closures carry no region and may sit on any region's sites.
    pub(super) closure_regions: std::collections::BTreeMap<String, String>,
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
    pub(super) battery_sloped_plane: Option<SlopedUnderside>,
}

/// Magnetic closure datums recovered from the compiled case bodies.
#[derive(Clone, Debug)]
pub(super) struct MagneticShell {
    pub(super) floor: f64,
    pub(super) seam: f64,
    pub(super) roof: f64,
    pub(super) step_interior: Vec<Contour>,
    pub(super) top_cutouts: Vec<Vec<Vec2>>,
    pub(super) gasket_tower: Option<GasketTower>,
    pub(super) gasket_grooves: Vec<CaseOpening>,
    pub(super) magnet_pocket_radius: Option<f64>,
    pub(super) lower_pocket: Option<(f64, f64)>,
    pub(super) upper_pocket: Option<(f64, f64)>,
    pub(super) lower_bar_rounded: bool,
    pub(super) upper_bar_rounded: bool,
}

#[derive(Clone, Debug)]
pub(super) struct GasketTower {
    pub(super) inner: f64,
    pub(super) width: f64,
    pub(super) extra_length: f64,
    pub(super) z_band: (f64, f64),
}

/// Magnetic closure checks use the case compiler's minimum blind floor, roof,
/// and radial septum. Discrete magnets have a fixed 1 mm minimum.
pub(super) fn magnetic_min_wall(snapshot: &LiveClearanceSnapshot) -> f64 {
    match &snapshot.closure_spec {
        Some(CaseClosureSpec::Magnets { .. }) => 1.0,
        Some(CaseClosureSpec::MagneticRails { min_wall_mm, .. }) => *min_wall_mm,
        _ => 0.0,
    }
}

pub(super) fn is_magnet_mount(
    snapshot: &LiveClearanceSnapshot,
    collection: MechanicalMountCollection,
) -> bool {
    collection == MechanicalMountCollection::Closure
        && matches!(snapshot.closure_spec, Some(CaseClosureSpec::Magnets { .. }))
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
    SiblingMagneticRail,
    StepLip,
    Pcb,
    CaseExterior,
    /// A rail or pocket whose own dimensions cannot be built.
    MagneticFit,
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
    MagneticRail {
        rail: ResolvedMagneticRail,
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
