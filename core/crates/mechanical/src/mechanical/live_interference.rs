//! Fast synchronous live interference evaluator for interactive Case & Layout drags.
//!
//! API-freeze stub for Wave H (Lane H1 implements the full evaluator).

use crate::mechanical::change::MechanicalMountCollection;
use crate::mechanical::inputs::MechanicalInputs;
use crate::model::*;

/// Maximum number of interference hits returned per `evaluate_drag` call,
/// sorted worst-first by `deficit_mm`.
pub const MAX_LIVE_HITS: usize = 8;

/// Cached, immutable clearance context for one accepted `(scope, revision)`.
/// Built once at gesture Start (or first hover) and reused for every frame.
#[derive(Clone, Debug, Default)]
pub struct LiveClearanceSnapshot {
    _private: (),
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

/// Build an immutable clearance snapshot from the effective inputs and resolved
/// mechanical assembly for one accepted `(scope, revision)`.
pub fn build_live_snapshot(
    _document: &ProjectDoc,
    _inputs: &MechanicalInputs,
    _assembly: &MechanicalAssembly,
) -> LiveClearanceSnapshot {
    LiveClearanceSnapshot::default()
}

/// Evaluate one dragged target against `snapshot`. Sorted worst-first, capped
/// at `MAX_LIVE_HITS`. Empty vec means clear.
pub fn evaluate_drag(
    _snapshot: &LiveClearanceSnapshot,
    _target: &DragTarget,
) -> Vec<LiveInterference> {
    Vec::new()
}
