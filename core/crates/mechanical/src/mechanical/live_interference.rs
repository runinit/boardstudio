//! Fast synchronous live interference evaluator for interactive Case & Layout drags.
//!
//! The snapshot is built once per accepted `(scope, revision)` from the exact
//! keepout sequence the compiler uses (`keepouts::build_keepouts`, shared with
//! `MechanicalResolver::prepare_placement`); `evaluate_drag` then runs cheap
//! bounds-rejected 2D + Z-band tests per pointer move with no boolean overlay
//! and no document clone. Live hits are advisory: a red hit (`deficit_mm > 0`)
//! corresponds to a condition the post-commit compiler flags, while amber
//! hits (`near`, `deficit_mm <= 0`) may warn earlier than the compiler.

use crate::mechanical::inputs::MechanicalInputs;
use crate::model::*;

pub mod battery_section;
mod geometry;
mod lowering;
pub mod placement_draft;
mod snapshot;
#[cfg(test)]
mod tests;
mod types;

pub use battery_section::{
    BatteryVerticalSection, OffCutObstacle, SectionCutLine, SectionObstacle, SectionObstacleRole,
    SectionSandwichLayer, clip_polygon_to_line, project_battery_section,
};

#[cfg(test)]
use boardstudio_model::mechanical::change::MountCollection;
use geometry::evaluate;
#[cfg(test)]
use types::SnapshotKeepout;
pub use types::{
    BLOCKER_CASE_HOLE, BLOCKER_CLOSURE_SITE, BLOCKER_POCKET_FLOOR, BLOCKER_POCKET_ROOF,
    BLOCKER_RAIL_DISCS, BLOCKER_RAIL_LENGTH, BLOCKER_RAIL_RUN, DragTarget, LiveBlockerKind,
    LiveClearanceSnapshot, LiveInterference, MAX_LIVE_HITS, MarkerPose, case_wall_label,
    magnetic_fit_label,
};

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
/// Degenerate magnetic closures report a fit blocker. Other non-finite or
/// degenerate targets return an empty vec without panicking.
pub fn evaluate_drag(
    snapshot: &LiveClearanceSnapshot,
    target: &DragTarget,
) -> Vec<LiveInterference> {
    evaluate(snapshot, target, &[])
}
