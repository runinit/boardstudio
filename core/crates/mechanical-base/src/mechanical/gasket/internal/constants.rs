//! Shared constants for internal gasket construction.
use super::super::shared::GasketSpec;
use crate::model::*;

pub(super) const MAX_SUPPORTS: usize = 64;
pub(super) const CLOSURE_SPACING_MM: f64 = 120.;
pub(super) const MAX_AUTOMATIC_CLOSURES: usize = 64;
pub(super) const CLOSURE_END_PREFERENCE_MM: f64 = 20.;
pub(super) const TAB_MARGIN: f64 = 0.5;
pub(super) const ROOT_OVERLAP: f64 = 0.6;
pub(super) const SOCK_WALL: f64 = 0.4;
pub(super) const RETAINER_PIN_RADIUS: f64 = 1.0;
pub(super) const LEAF_SLOT_WIDTH: f64 = 1.0;
pub(super) const LEAF_SLOT_INWARD: f64 = 1.0;
// The preparer quantizes both boundaries to 0.001 mm; reserve both roundings.
pub(super) const OFFSET_GRID_ALLOWANCE: f64 = 0.002;
// Default bezel top (from `pcb_top`) for floating-gasket builds without an
// explicit `TwoPieceSpec`: plated frames the switches, plateless sits lower.
pub(super) const PLATED_BEZEL_TOP_MM: f64 = 8.5;
pub(super) const PLATELESS_BEZEL_TOP_MM: f64 = 8.0;
// O-ring cord bites the carrier edge by this radial interference per side
// (plan §2.9: 0.25–0.40 mm/side).
pub(super) const O_RING_INTERFERENCE_MM: f64 = 0.3;
// Magnet pocket diametral glue/fit allowance (plan §3.4: Ø3.1 pockets for
// Ø3 mm magnets).
pub(super) const MAGNET_POCKET_ALLOWANCE_MM: f64 = 0.1;
// Minimum solid wall around a magnet pocket and blind roof over one.
pub(super) const MAGNET_MIN_WALL_MM: f64 = 1.0;
// Synthesized PCB tab contact pad inside the shared canonical tab solid.
pub(super) const SYNTH_TAB_PAD_LENGTH_MM: f64 = 12.0;
pub(super) const SYNTH_TAB_PAD_WIDTH_MM: f64 = 3.0;
// Floor hard-stop boss footprint diameter.
pub(super) const HARD_STOP_DIAMETER_MM: f64 = 6.0;

pub(super) fn effective_carrier(spec: GasketSpec<'_>) -> GasketCarrier {
    if spec.plate_mode == PlateMode::Plateless && spec.style == GasketStyle::ORing {
        GasketCarrier::Pcb
    } else {
        spec.carrier
    }
}
