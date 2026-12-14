//! Shared constants for internal gasket construction.
pub(super) use crate::mechanical::datums::effective_carrier;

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
// O-ring cord bites the carrier edge by this radial interference per side
// (plan §2.9: 0.25–0.40 mm/side).
pub(super) const O_RING_INTERFERENCE_MM: f64 = 0.3;
// Magnet pocket diametral glue/fit allowance (plan §3.4: Ø3.1 pockets for
// Ø3 mm magnets).
pub(super) const MAGNET_POCKET_ALLOWANCE_MM: f64 = 0.1;
// Minimum solid wall around a magnet pocket and blind roof over one.
pub(super) const MAGNET_MIN_WALL_MM: f64 = 1.0;
// Floor hard-stop boss footprint diameter.
pub(super) const HARD_STOP_DIAMETER_MM: f64 = 6.0;
