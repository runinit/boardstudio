//! Fast synchronous live interference evaluator for interactive Case & Layout drags.
//!
//! The snapshot is built once per accepted `(scope, revision)` from the exact
//! keepout sequence the compiler uses (`keepouts::build_keepouts`, shared with
//! `MechanicalResolver::prepare_placement`); `evaluate_drag` then runs cheap
//! bounds-rejected 2D + Z-band tests per pointer move with no boolean overlay
//! and no document clone. Live hits are advisory: a red hit (`deficit_mm > 0`)
//! corresponds to a condition the post-commit compiler flags, while amber
//! hits (`near`, `deficit_mm <= 0`) may warn earlier than the compiler.

use crate::mechanical::change::MechanicalMountCollection;
use crate::mechanical::inputs::MechanicalInputs;
use crate::model::*;

mod geometry;
mod lowering;
mod snapshot;
#[cfg(test)]
mod tests;

use geometry::evaluate;
use snapshot::SnapshotKeepout;

/// Maximum number of interference hits returned per `evaluate_drag` call,
/// sorted worst-first by `deficit_mm`.
pub const MAX_LIVE_HITS: usize = 8;

/// Support end gap; mirrors `gasket::internal::TAB_MARGIN`.
const SUPPORT_END_GAP_MM: f64 = 0.5;

/// Built once at gesture Start (or first hover) and reused for every frame.
#[derive(Clone, Debug, Default)]
pub struct LiveClearanceSnapshot {
    keepouts: Vec<SnapshotKeepout>,
    base_rings: Vec<Contour>,
    outer: Vec<Contour>,
    holes: Vec<Vec<Vec2>>,
    supports: Vec<MechanicalGasketSupport>,
    tracks: Vec<MechanicalGasketTrack>,
    mounts: Vec<(Mount, MechanicalMountCollection)>,
    battery: Option<MechanicalBattery>,
    clearance: f64,
    gasket_pad_inner: f64,
    gasket_upper_z: Option<(f64, f64)>,
    minimum_wall: f64,
    settings_tolerance: f64,
    pcb_bottom: f64,
    plate_bottom: f64,
    suspension_top: f64,
    stack_range: (f64, f64),
    travel_down: f64,
    travel_up: f64,
    travel_tolerance: f64,
    tray_driver_radius: Option<f64>,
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

impl LiveClearanceSnapshot {
    /// Normal outward offset (`env.pad_inner`) from `support.at` to the inner
    /// edge of the compiled gasket pad. Pad spans `[pad_inner, pad_inner + width]`
    /// along `support.normal`.
    pub fn gasket_pad_inner_offset(&self) -> f64 {
        self.gasket_pad_inner
    }

    /// Upper gasket pad Z band `(z_min, z_max)` when the gasket style seats an
    /// upper pad above the carrier; `None` when only a lower pad exists.
    pub fn gasket_pad_upper_z(&self, _support: &MechanicalGasketSupport) -> Option<(f64, f64)> {
        self.gasket_upper_z
    }

    /// Evaluate `target` against this snapshot while additionally ignoring the
    /// owner ids in `extra_ignore` (e.g. co-dragged sibling parts in a Layout
    /// group drag so they do not collide with their own pre-drag positions).
    pub fn evaluate_drag_ignoring(
        &self,
        target: &DragTarget,
        extra_ignore: &[String],
    ) -> Vec<LiveInterference> {
        evaluate(self, target, extra_ignore)
    }
}

/// Builds an immutable clearance snapshot from the effective inputs and resolved
/// mechanical assembly for one accepted `(scope, revision)`.
///
/// `document` is the effective document `assembly` was resolved from (already
/// mirrored for a flipped half); `inputs` supplies the resolved configuration,
/// board contours, and pair-linked gasket supports for the same scope. Keepouts
/// come from the compiler's own `build_keepouts` sequence run on a throwaway
/// resolver, so switches, sockets, component/module volumes, stabilizers,
/// battery/cable, port corridors, and existing hardware match the compiler
/// exactly.
pub fn build_live_snapshot(
    document: &ProjectDoc,
    inputs: &MechanicalInputs,
    assembly: &MechanicalAssembly,
) -> LiveClearanceSnapshot {
    snapshot::build_live_snapshot_impl(document, inputs, assembly)
}

/// Evaluates one dragged target against `snapshot`. Sorted worst-first,
/// capped at `MAX_LIVE_HITS`. Empty vec means clear.
///
/// Non-finite or degenerate targets (NaN/inf pose, empty footprint,
/// zero-length track geometry) return an empty vec without panicking.
pub fn evaluate_drag(
    snapshot: &LiveClearanceSnapshot,
    target: &DragTarget,
) -> Vec<LiveInterference> {
    evaluate(snapshot, target, &[])
}

fn sanitized(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

fn mount_top(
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
